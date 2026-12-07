#!/usr/bin/env python3
"""Parallel Vercel Sandbox Linux x86_64 benchmark orchestrator for ocloc.

Builds target Linux x86_64 binaries once (or accepts prebuilt binaries), shards
repositories across 1..=8 parallel Vercel Sandboxes using LPT bin-packing,
uploads binaries + an embedded worker harness, runs strictly serial rotated A/B
benchmarks + Peak RSS (/usr/bin/time -v) + JSON parity checks inside each VM,
collects VM CPU/kernel telemetry, tears down all sandboxes on exit/SIGINT, and
aggregates results into Markdown and JSON.

Zero external Python dependencies (stdlib only). Requires `vercel` CLI v68+.

Examples:
  # Dry-run sharding plan for 16 repos across 6 VMs
  ./scripts/benchmark-vercel.py --suite full16 --vms 6 --ref main=main --ref branch=HEAD --dry-run

  # Benchmark main vs current branch on 4 repos across 4 parallel 8-vCPU VMs
  ./scripts/benchmark-vercel.py \\
      --suite medium --vms 4 --vcpus 8 --rounds 5 \\
      --ref main=main --ref branch=perf/git-and-tokens \\
      --workload default --workload tokens --workload rev \\
      --snapshot snap_KlvwbQb3Tt3QR3DiEUxHvWJTz4E1 \\
      --json-out bench-linux.json --markdown-out bench-linux.md

  # Push prebuilt binaries + compare against scc & tokei installed in snapshot
  ./scripts/benchmark-vercel.py \\
      --repo python/cpython@50 --repo torvalds/linux@5 --vms 2 \\
      --binary ocloc=/tmp/ocloc-linux --extra-tool scc=scc --extra-tool tokei=tokei \\
      --workload default --no-check-parity
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

MAX_VMS = 8

# A repository name becomes one directory under the worker's clone root.
SAFE_REPO_NAME = re.compile(r"^[A-Za-z0-9._-]+$")

# Approximate relative clone+scan weights for balanced LPT sharding across VMs.
REPO_CATALOG: dict[str, tuple[str, int]] = {
    "ripgrep": ("https://github.com/BurntSushi/ripgrep", 1),
    "laravel": ("https://github.com/laravel/framework", 2),
    "zed": ("https://github.com/zed-industries/zed", 3),
    "cpython": ("https://github.com/python/cpython", 4),
    "ruff": ("https://github.com/astral-sh/ruff", 4),
    "t3code": ("https://github.com/pingdotgg/t3code", 5),
    "vscode": ("https://github.com/microsoft/vscode", 6),
    "tensorflow": ("https://github.com/tensorflow/tensorflow", 7),
    "kubernetes": ("https://github.com/kubernetes/kubernetes", 7),
    "next.js": ("https://github.com/vercel/next.js", 7),
    "TypeScript": ("https://github.com/microsoft/TypeScript", 8),
    "rust": ("https://github.com/rust-lang/rust", 9),
    "elasticsearch": ("https://github.com/elastic/elasticsearch", 10),
    "bun": ("https://github.com/oven-sh/bun", 10),
    "linux": ("https://github.com/torvalds/linux", 15),
    "llvm-project": ("https://github.com/llvm/llvm-project", 20),
}

SUITES: dict[str, list[str]] = {
    "smoke": ["ripgrep", "cpython"],
    "medium": ["ripgrep", "cpython", "TypeScript", "rust"],
    "ci8": [
        "ripgrep",
        "ruff",
        "t3code",
        "vscode",
        "TypeScript",
        "rust",
        "linux",
        "llvm-project",
    ],
    "full16": list(REPO_CATALOG.keys()),
}

# Built-in workloads. `{bin}` and `{repo}` are substituted by the worker.
# `parity_args` (optional) inserts `--format json` to verify byte-identical JSON.
WORKLOAD_PRESETS: dict[str, dict[str, Any]] = {
    "default": {
        "args": ["{repo}"],
        "parity_args": ["--format", "json", "{repo}"],
        "supports_external": True,
        "min_depth": 1,
    },
    "tokens": {
        "args": ["--tokens", "{repo}"],
        "parity_args": ["--tokens", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 1,
    },
    "rev": {
        "args": ["--rev", "HEAD", "{repo}"],
        "parity_args": ["--rev", "HEAD", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 1,
    },
    "diff1": {
        "args": ["diff", "--base", "HEAD~1", "--head", "HEAD", "{repo}"],
        "parity_args": ["diff", "--base", "HEAD~1", "--head", "HEAD", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 2,
    },
    "diff20": {
        "args": ["diff", "--base", "HEAD~20", "--head", "HEAD", "{repo}"],
        "parity_args": ["diff", "--base", "HEAD~20", "--head", "HEAD", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 21,
    },
    "compare1": {
        "args": ["compare", "HEAD~1", "HEAD", "{repo}"],
        "parity_args": ["compare", "HEAD~1", "HEAD", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 2,
    },
    "hotspots": {
        "args": ["hotspots", "--since-days", "0", "--max-commits", "40", "{repo}"],
        "parity_args": ["hotspots", "--since-days", "0", "--max-commits", "40", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 41,
    },
    "history": {
        "args": ["history", "--max-points", "15", "{repo}"],
        "parity_args": ["history", "--max-points", "15", "--format", "json", "{repo}"],
        "supports_external": False,
        "min_depth": 1,
    },
}


# Embedded worker script uploaded to each Vercel Sandbox.
# Runs strictly serial, rotated rounds with Peak RSS via `/usr/bin/time -v` and
# optional JSON parity checks against the baseline binary.
REMOTE_WORKER_SCRIPT = r'''#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import json
import os
import platform
import re
import shutil
import socket
import statistics
import subprocess
import sys
import time
from pathlib import Path


def cpu_calibration_ms() -> float:
    """Deterministic ~20-40ms CPU loop to spot noisy or throttled VMs."""
    t0 = time.perf_counter()
    x = 0x9E3779B97F4A7C15
    for _ in range(250_000):
        x = (x * 6364136223846793005 + 1442695040888963407) & 0xFFFFFFFFFFFFFFFF
    return round((time.perf_counter() - t0) * 1000.0, 2) if x != 0 else 0.0


def collect_sysinfo(workdir: str) -> dict:
    info = {
        "hostname": socket.gethostname(),
        "kernel": platform.release(),
        "arch": platform.machine(),
        "vcpus": os.cpu_count() or 0,
        "cpu_model": "unknown",
        "cpu_mhz": "unknown",
        "mem_gib": 0.0,
        "fs_type": "unknown",
        "calib_ms": cpu_calibration_ms(),
    }
    try:
        with open("/proc/cpuinfo") as f:
            for line in f:
                if line.startswith("model name") and info["cpu_model"] == "unknown":
                    info["cpu_model"] = line.split(":", 1)[1].strip()
                elif line.startswith("cpu MHz") and info["cpu_mhz"] == "unknown":
                    info["cpu_mhz"] = f"{float(line.split(':', 1)[1].strip()):.1f}"
    except OSError:
        pass
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemTotal:"):
                    kb = int(line.split()[1])
                    info["mem_gib"] = round(kb / (1024 * 1024), 2)
                    break
    except OSError:
        pass
    try:
        out = subprocess.check_output(["df", "-T", workdir], text=True)
        lines = out.strip().splitlines()
        if len(lines) >= 2:
            info["fs_type"] = lines[1].split()[1]
    except Exception:
        pass
    return info


def strip_volatile(obj):
    if isinstance(obj, dict):
        obj.pop("elapsed_seconds", None)
        for v in obj.values():
            strip_volatile(v)
    elif isinstance(obj, list):
        for item in obj:
            strip_volatile(item)
    return obj


def detect_gnu_time() -> str | None:
    for cand in ("/usr/bin/time", shutil.which("time")):
        if not cand or not os.path.exists(cand):
            continue
        try:
            proc = subprocess.run(
                [cand, "-v", "true"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
                check=False,
            )
            if proc.returncode == 0 and "Maximum resident set size" in proc.stderr:
                return cand
        except OSError:
            pass
    return None


def measure_wall_ms(cmd: list[str], env: dict[str, str]) -> float:
    t0 = time.perf_counter()
    subprocess.run(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True)
    return (time.perf_counter() - t0) * 1000.0


def measure_rss_mib(cmd: list[str], env: dict[str, str], time_bin: str | None) -> float | None:
    if not time_bin:
        return None
    proc = subprocess.run(
        [time_bin, "-v"] + cmd,
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        check=True,
    )
    m = re.search(r"Maximum resident set size \(kbytes\):\s*(\d+)", proc.stderr)
    return round(int(m.group(1)) / 1024.0, 2) if m else None


SAFE_REPO_NAME = re.compile(r"^[A-Za-z0-9._-]+$")


def repo_dir_for(workdir: Path, name: str) -> Path:
    """Returns `workdir/name` for a single safe path component, else raises ValueError."""
    if not SAFE_REPO_NAME.match(name) or name in (".", ".."):
        raise ValueError(f"unsafe repository name {name!r}")
    return workdir / name


def remove_repo_dir(workdir: Path, dest: Path) -> None:
    """Deletes `dest` only when it resolves to a direct child of `workdir`."""
    if dest.resolve().parent != workdir.resolve():
        raise ValueError(f"refusing to delete {dest} outside {workdir}")
    shutil.rmtree(dest, ignore_errors=True)


def clone_repo(repo: dict, workdir: Path, dest: Path) -> None:
    if dest.exists():
        remove_repo_dir(workdir, dest)
    depth = repo["depth"]
    cmd = ["git", "clone", "-q"]
    if depth and depth > 0:
        cmd += ["--depth", str(depth)]
    cmd += [repo["url"], str(dest)]
    env = dict(os.environ, GIT_TERMINAL_PROMPT="0")
    subprocess.run(cmd, env=env, check=True)


def main() -> None:
    cfg_path = Path(sys.argv[1])
    out_path = Path(sys.argv[2])
    cfg = json.loads(cfg_path.read_text())

    workdir = Path(cfg["workdir"])
    workdir.mkdir(parents=True, exist_ok=True)
    time_bin = detect_gnu_time()

    base_env = dict(os.environ)
    home = os.path.expanduser("~")
    extra_paths = [
        f"{home}/.cargo/bin",
        f"{home}/.local/bin",
        f"{home}/go/bin",
        "/usr/local/bin",
    ]
    base_env["PATH"] = ":".join(extra_paths + [base_env.get("PATH", "")])
    base_env.update(cfg.get("env", {}))

    sysinfo = collect_sysinfo(str(workdir))
    tools = cfg["tools"]  # list of {label, cmd, is_ocloc}
    baseline_label = cfg["baseline"]
    rounds = int(cfg["rounds"])
    warmup = int(cfg["warmup"])
    rotate = bool(cfg["rotate"])
    check_parity = bool(cfg["check_parity"])

    results = []
    for repo in cfg["repos"]:
        rname = repo["name"]
        repo_dir = repo_dir_for(workdir, rname)
        print(f"[worker] cloning {rname} (depth={repo['depth']})...", flush=True)
        clone_t0 = time.perf_counter()
        clone_repo(repo, workdir, repo_dir)
        clone_secs = round(time.perf_counter() - clone_t0, 2)

        commit = subprocess.check_output(
            ["git", "-C", str(repo_dir), "rev-parse", "--short=10", "HEAD"],
            text=True,
        ).strip()

        repo_entry = {
            "repo": rname,
            "url": repo["url"],
            "depth": repo["depth"],
            "commit": commit,
            "clone_seconds": clone_secs,
            "workloads": {},
        }

        for wl in cfg["workloads"]:
            wname = wl["name"]
            if 0 < repo["depth"] < wl.get("min_depth", 1):
                repo_entry["workloads"][wname] = {
                    "skipped": f"clone depth {repo['depth']} < required {wl['min_depth']}"
                }
                continue

            active_tools = [
                t for t in tools if t["is_ocloc"] or wl.get("supports_external", False)
            ]
            if not active_tools:
                continue

            # Build concrete argv for each tool.
            tool_cmds = {}
            for t in active_tools:
                argv = [t["cmd"]] + [a.replace("{repo}", str(repo_dir)) for a in wl["args"]]
                tool_cmds[t["label"]] = argv

            try:
                # Parity check (for ocloc binaries only).
                parity = {}
                if check_parity and wl.get("parity_args"):
                    ocloc_tools = [t for t in active_tools if t["is_ocloc"]]
                    ref_json = None
                    for t in ocloc_tools:
                        p_argv = [t["cmd"]] + [
                            a.replace("{repo}", str(repo_dir)) for a in wl["parity_args"]
                        ]
                        raw = subprocess.check_output(p_argv, env=base_env, stderr=subprocess.PIPE)
                        parsed = strip_volatile(json.loads(raw))
                        canon = json.dumps(parsed, sort_keys=True)
                        digest = hashlib.sha256(canon.encode()).hexdigest()[:16]
                        if ref_json is None:
                            ref_json = canon
                            parity[t["label"]] = {"ok": True, "sha": digest}
                        else:
                            parity[t["label"]] = {"ok": canon == ref_json, "sha": digest}

                # Warmup (populates OS page cache).
                for _ in range(warmup):
                    for t in active_tools:
                        subprocess.run(
                            tool_cmds[t["label"]],
                            env=base_env,
                            stdout=subprocess.DEVNULL,
                            stderr=subprocess.PIPE,
                            check=True,
                        )

                # Strictly serial rotated timed rounds (zero /usr/bin/time wrapper overhead).
                samples_ms: dict[str, list[float]] = {t["label"]: [] for t in active_tools}
                n_tools = len(active_tools)
                for r in range(rounds):
                    shift = (r % n_tools) if rotate else 0
                    order = active_tools[shift:] + active_tools[:shift]
                    for t in order:
                        ms = measure_wall_ms(tool_cmds[t["label"]], base_env)
                        samples_ms[t["label"]].append(round(ms, 3))

                # Separate 1-shot Peak RSS probe per tool (if GNU /usr/bin/time -v is installed).
                rss_by_tool: dict[str, float | None] = {
                    t["label"]: measure_rss_mib(tool_cmds[t["label"]], base_env, time_bin)
                    for t in active_tools
                }

                wl_out = {"tools": {}, "parity": parity}
                for t in active_tools:
                    lbl = t["label"]
                    ms_list = sorted(samples_ms[lbl])
                    rss_mib = rss_by_tool[lbl]
                    wl_out["tools"][lbl] = {
                        "min_ms": ms_list[0],
                        "median_ms": round(statistics.median(ms_list), 3),
                        "mean_ms": round(statistics.mean(ms_list), 3),
                        "max_ms": ms_list[-1],
                        "samples_ms": samples_ms[lbl],
                        "rss_mib_median": rss_mib,
                        "rss_mib_max": rss_mib,
                    }
                repo_entry["workloads"][wname] = wl_out
                print(f"[worker] done {rname} / {wname}", flush=True)
            except subprocess.CalledProcessError as exc:
                err_msg = (exc.stderr or b"")
                if isinstance(err_msg, bytes):
                    err_msg = err_msg.decode(errors="replace")
                first_line = (err_msg.strip().splitlines() or [f"exit {exc.returncode}"])[0][:160]
                repo_entry["workloads"][wname] = {"error": f"exit {exc.returncode}: {first_line}"}
                print(f"[worker] ERROR {rname} / {wname}: {first_line}", flush=True)
            except (ValueError, OSError) as exc:
                # Non-JSON parity output (json.JSONDecodeError is a ValueError) or a tool
                # that cannot start: record it and keep going so out.json is still written.
                msg = f"{type(exc).__name__}: {exc}"[:160]
                repo_entry["workloads"][wname] = {"error": msg}
                print(f"[worker] ERROR {rname} / {wname}: {msg}", flush=True)

        # Free disk space immediately before cloning the next repo on this VM.
        remove_repo_dir(workdir, repo_dir)
        results.append(repo_entry)

    payload = {
        "sysinfo": sysinfo,
        "baseline": baseline_label,
        "results": results,
    }
    out_path.write_text(json.dumps(payload, indent=2))
    print(f"[worker] wrote {out_path}", flush=True)


if __name__ == "__main__":
    main()
'''


@dataclass
class RepoSpec:
    name: str
    url: str
    depth: int
    weight: int


@dataclass
class BinaryTarget:
    label: str
    source_kind: str  # "ref" | "binary" | "extra"
    source: str       # git ref, local file path, or remote executable name
    is_ocloc: bool = True
    local_linux_path: Path | None = None


@dataclass
class SandboxConfig:
    vcpus: int
    build_vcpus: int
    timeout: str
    region: str
    snapshot: str | None
    project: str | None
    scope: str | None
    token: str | None
    prefix: str
    keep_sandboxes: bool


class SandboxManager:
    """Thread-safe lifecycle tracker ensuring every created sandbox is cleaned up."""

    def __init__(self, cfg: SandboxConfig) -> None:
        self.cfg = cfg
        self._lock = threading.Lock()
        self._active: list[str] = []

    def _scope_args(self) -> list[str]:
        args: list[str] = []
        if self.cfg.project:
            args += ["--project", self.cfg.project]
        if self.cfg.scope:
            args += ["--scope", self.cfg.scope]
        if self.cfg.token:
            args += ["--token", self.cfg.token]
        return args

    def run_cli(
        self,
        subcmd: list[str],
        *,
        capture: bool = True,
        check: bool = True,
        input_bytes: bytes | None = None,
    ) -> subprocess.CompletedProcess:
        # Place --project/--scope/--token right after the subcommand name so they
        # are never swallowed after `--` by `vercel sandbox exec`.
        cmd = ["vercel", "sandbox", subcmd[0]] + self._scope_args() + subcmd[1:]
        return subprocess.run(
            cmd,
            input=input_bytes,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE if capture else None,
            check=check,
        )

    def create(self, name: str, vcpus: int) -> str:
        cmd = [
            "create",
            "--name",
            name,
            "--vcpus",
            str(vcpus),
            "--timeout",
            self.cfg.timeout,
            "--region",
            self.cfg.region,
            "--non-persistent",
        ]
        if self.cfg.snapshot:
            cmd += ["--snapshot", self.cfg.snapshot]
        with self._lock:
            self._active.append(name)
        res = self.run_cli(cmd, check=False)
        if res.returncode != 0:
            with self._lock:
                if name in self._active:
                    self._active.remove(name)
            err = res.stderr.decode(errors="replace").strip()
            raise RuntimeError(f"vercel sandbox create {name} failed: {err}")
        return name

    def copy(self, src: str, dst: str) -> None:
        res = self.run_cli(["copy", src, dst], check=False)
        if res.returncode != 0:
            err = res.stderr.decode(errors="replace").strip()
            raise RuntimeError(f"vercel sandbox copy {src} -> {dst} failed: {err}")

    def exec(
        self,
        name: str,
        command: list[str],
        *,
        sudo: bool = False,
        workdir: str | None = None,
        timeout: str | None = None,
        stream_prefix: str | None = None,
    ) -> str:
        cmd = ["exec"]
        if sudo:
            cmd.append("--sudo")
        if workdir:
            cmd += ["--workdir", workdir]
        if timeout:
            cmd += ["--timeout", timeout]
        cmd += [name, "--"] + command
        if stream_prefix:
            full = ["vercel", "sandbox", "exec"] + self._scope_args() + cmd[1:]
            proc = subprocess.Popen(
                full,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                bufsize=1,
            )
            lines: list[str] = []
            assert proc.stdout is not None
            for line in proc.stdout:
                lines.append(line)
                print(f"[{stream_prefix}] {line}", end="", flush=True)
            rc = proc.wait()
            output = "".join(lines)
            if rc != 0:
                raise RuntimeError(f"exec failed on {name} (exit {rc}):\n{output[-2000:]}")
            return output
        res = self.run_cli(cmd, check=False)
        out = res.stdout.decode(errors="replace")
        if res.returncode != 0:
            err = res.stderr.decode(errors="replace")
            raise RuntimeError(f"exec failed on {name} (exit {res.returncode}):\n{out}\n{err}")
        return out

    def destroy(self, name: str) -> None:
        if self.cfg.keep_sandboxes:
            return
        with self._lock:
            if name in self._active:
                self._active.remove(name)
        self.run_cli(["stop", name], check=False)
        self.run_cli(["remove", name], check=False)

    def destroy_all(self) -> None:
        if self.cfg.keep_sandboxes:
            return
        with self._lock:
            names = list(self._active)
            self._active.clear()
        if not names:
            return
        print(f"\n[cleanup] stopping & removing {len(names)} sandbox(es)...", flush=True)
        self.run_cli(["stop"] + names, check=False)
        self.run_cli(["remove"] + names, check=False)


def _repo_spec(raw: str, default_depth: int) -> RepoSpec:
    depth = default_depth
    spec = raw
    if "@" in spec:
        spec, depth_str = spec.rsplit("@", 1)
        depth = 0 if depth_str.lower() in ("full", "all", "0") else int(depth_str)

    if "=" in spec:
        name, url = spec.split("=", 1)
        weight = REPO_CATALOG.get(name, ("", 6))[1]
        return RepoSpec(name=name, url=url, depth=depth, weight=weight)

    if spec in REPO_CATALOG:
        url, weight = REPO_CATALOG[spec]
        return RepoSpec(name=spec, url=url, depth=depth, weight=weight)

    if "/" in spec and not spec.startswith(("http://", "https://", "git@")):
        name = spec.rsplit("/", 1)[1].removesuffix(".git")
        url = f"https://github.com/{spec}"
        weight = REPO_CATALOG.get(name, ("", 6))[1]
        return RepoSpec(name=name, url=url, depth=depth, weight=weight)

    name = spec.rstrip("/").rsplit("/", 1)[-1].removesuffix(".git")
    return RepoSpec(name=name, url=spec, depth=depth, weight=6)


def parse_repo_spec(raw: str, default_depth: int) -> RepoSpec:
    spec = _repo_spec(raw, default_depth)
    if not SAFE_REPO_NAME.match(spec.name) or spec.name in (".", ".."):
        raise ValueError(
            f"repository name {spec.name!r} from {raw!r} must be one path component of "
            "[A-Za-z0-9._-] (not '.' or '..'); use NAME=URL to choose one"
        )
    if spec.depth < 0:
        raise ValueError(f"clone depth must be >= 0 in {raw!r}")
    return spec


FORMAT_FLAGS = ("--json", "--csv", "--markdown")


def strip_format_args(tokens: list[str]) -> list[str]:
    """Drops output-format options (`--format X`, `--format=X`, `--json`, `--csv`,
    `--markdown`) before a `--` separator; pathspecs after it are kept verbatim."""
    out: list[str] = []
    i = 0
    while i < len(tokens):
        t = tokens[i]
        if t == "--":
            out.extend(tokens[i:])
            break
        if t == "--format":
            i += 2
            continue
        if t.startswith("--format=") or t in FORMAT_FLAGS:
            i += 1
            continue
        out.append(t)
        i += 1
    return out


def parse_workload(raw: str) -> dict[str, Any]:
    if raw in WORKLOAD_PRESETS:
        w = dict(WORKLOAD_PRESETS[raw])
        w["name"] = raw
        return w
    if "=" not in raw:
        known = ", ".join(WORKLOAD_PRESETS.keys())
        raise ValueError(f"Unknown workload {raw!r}. Use one of [{known}] or NAME=CMD_TEMPLATE")
    name, tmpl = raw.split("=", 1)
    tokens = shlex.split(tmpl)
    if tokens and tokens[0] == "{bin}":
        tokens = tokens[1:]
    if "{repo}" not in tokens:
        tokens.append("{repo}")
    subcommands = {"diff", "compare", "history", "hotspots", "tree", "context", "brief", "explain"}
    # Timing keeps the requested format; parity always compares JSON.
    base = strip_format_args(tokens)
    if base and base[0] in subcommands:
        parity_args = [base[0], "--format", "json"] + base[1:]
    else:
        parity_args = ["--format", "json"] + base
    return {
        "name": name,
        "args": tokens,
        "parity_args": parity_args,
        "supports_external": False,
        "min_depth": 1,
    }


def depth_skip_reason(depth: int, workload: dict[str, Any]) -> str | None:
    """Why a clone of `depth` (0 = full) cannot run `workload`, or None if it can."""
    need = workload.get("min_depth", 1)
    if 0 < depth < need:
        return f"clone depth {depth} < required {need}"
    return None


def runnable_pairs(
    repos: list[RepoSpec], workloads: list[dict[str, Any]], targets: list[BinaryTarget]
) -> tuple[list[tuple[str, str]], list[str]]:
    """Splits (repo, workload) pairs into those that will collect samples and skip notes."""
    has_ocloc = any(t.is_ocloc for t in targets)
    has_external = any(not t.is_ocloc for t in targets)
    runnable: list[tuple[str, str]] = []
    skipped: list[str] = []
    for r in repos:
        for w in workloads:
            reason = depth_skip_reason(r.depth, w)
            if reason is None and not (has_ocloc or (has_external and w.get("supports_external"))):
                reason = "no target supports this workload"
            if reason is None:
                runnable.append((r.name, w["name"]))
            else:
                skipped.append(f"{r.name} / {w['name']}: {reason}")
    return runnable, skipped


def shard_repos_lpt(repos: list[RepoSpec], num_vms: int) -> list[list[RepoSpec]]:
    """Longest-Processing-Time-First (LPT) bin packing across `num_vms` workers."""
    n = max(1, min(num_vms, MAX_VMS, len(repos)))
    buckets: list[list[RepoSpec]] = [[] for _ in range(n)]
    loads = [0] * n
    for repo in sorted(repos, key=lambda r: (-r.weight, r.name)):
        idx = min(range(n), key=lambda i: loads[i])
        buckets[idx].append(repo)
        loads[idx] += repo.weight
    return [b for b in buckets if b]


# Untracked top-level directories that never belong in a build archive.
WORKTREE_SKIP_TOP = {"shots", "node_modules", "target"}


def _clean_tarinfo(info: tarfile.TarInfo) -> tarfile.TarInfo:
    """Drops host ownership metadata from archived files."""
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    return info


def create_ref_archive(repo_dir: Path, ref: str, out_tar: Path) -> None:
    """Exports a git ref (or working tree if ref == 'WORKTREE') into a gzipped tarball."""
    if ref.upper() == "WORKTREE":
        # Only tracked and untracked non-ignored files, as Git reports them, so ignored
        # secrets (.env, credentials) and build output never leave this machine.
        listing = subprocess.run(
            ["git", "-C", str(repo_dir), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
            check=True,
            stdout=subprocess.PIPE,
        ).stdout
        rel_paths = sorted(
            p
            for p in set(listing.decode("utf-8", "surrogateescape").split("\0"))
            if p and p.split("/", 1)[0] not in WORKTREE_SKIP_TOP
        )
        with tarfile.open(out_tar, "w:gz") as tf:
            for rel in rel_paths:
                path = repo_dir / rel
                # Deleted tracked files are absent; symlinks and submodule gitlinks are
                # skipped so nothing outside the listed regular files is archived.
                if path.is_symlink() or not path.is_file():
                    continue
                tf.add(path, arcname=rel, recursive=False, filter=_clean_tarinfo)
        return
    subprocess.run(
        ["git", "-C", str(repo_dir), "archive", "--format=tar.gz", "-o", str(out_tar), ref],
        check=True,
    )


def build_refs_in_sandbox(
    mgr: SandboxManager,
    repo_dir: Path,
    ref_targets: list[BinaryTarget],
    cargo_features: str | None,
    no_default_features: bool,
    out_dir: Path,
) -> None:
    """Builds all `--ref` targets once inside a dedicated Linux x86_64 builder sandbox."""
    builder = f"{mgr.cfg.prefix}-build"
    print(
        f"[build] creating Linux x86_64 builder sandbox {builder} ({mgr.cfg.build_vcpus} vCPUs)...",
        flush=True,
    )
    mgr.create(builder, vcpus=mgr.cfg.build_vcpus)
    try:
        # Ensure Rust toolchain exists (instant no-op if present in snapshot).
        setup_sh = (
            "set -euo pipefail; "
            "export PATH=\"$HOME/.cargo/bin:$PATH\"; "
            "if ! command -v cargo >/dev/null 2>&1; then "
            "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal; "
            "fi; "
            "mkdir -p /tmp/ocloc-build /tmp/ocloc-bins; "
            "rustc --version"
        )
        mgr.exec(builder, ["bash", "-lc", setup_sh], stream_prefix="build")

        for target in ref_targets:
            tar_path = out_dir / f"src-{target.label}.tar.gz"
            print(f"[build] archiving ref {target.source} ({target.label})...", flush=True)
            create_ref_archive(repo_dir, target.source, tar_path)
            mgr.copy(str(tar_path), f"{builder}:/tmp/ocloc-build/{tar_path.name}")

            feat_flags = ""
            if no_default_features:
                feat_flags += " --no-default-features"
            if cargo_features:
                feat_flags += f" --features {shlex.quote(cargo_features)}"

            build_sh = (
                f"set -euo pipefail; "
                f"export PATH=\"$HOME/.cargo/bin:$PATH\"; "
                f"rm -rf /tmp/ocloc-build/src && mkdir -p /tmp/ocloc-build/src; "
                f"tar --touch -xzf /tmp/ocloc-build/{tar_path.name} -C /tmp/ocloc-build/src; "
                f"cd /tmp/ocloc-build/src; "
                f"CARGO_TARGET_DIR=/tmp/ocloc-build/target cargo clean --release -p ocloc -p ocloc-core -p ocloc-git 2>/dev/null || true; "
                f"CARGO_TARGET_DIR=/tmp/ocloc-build/target cargo build --release --bin ocloc{feat_flags}; "
                f"cp /tmp/ocloc-build/target/release/ocloc /tmp/ocloc-bins/ocloc-{target.label}; "
                f"sha256sum /tmp/ocloc-bins/ocloc-{target.label}; "
                f"ls -lh /tmp/ocloc-bins/ocloc-{target.label}"
            )
            print(f"[build] compiling {target.label} (fat-LTO --release)...", flush=True)
            mgr.exec(builder, ["bash", "-lc", build_sh], stream_prefix=f"build:{target.label}")

            local_bin = out_dir / f"ocloc-{target.label}"
            mgr.copy(f"{builder}:/tmp/ocloc-bins/ocloc-{target.label}", str(local_bin))
            os.chmod(local_bin, 0o755)
            target.local_linux_path = local_bin
    finally:
        mgr.destroy(builder)


def run_worker_vm(
    worker_idx: int,
    mgr: SandboxManager,
    repos: list[RepoSpec],
    targets: list[BinaryTarget],
    workloads: list[dict[str, Any]],
    baseline: str,
    rounds: int,
    warmup: int,
    rotate: bool,
    check_parity: bool,
    extra_env: dict[str, str],
    tmp_dir: Path,
) -> dict[str, Any]:
    name = f"{mgr.cfg.prefix}-w{worker_idx}"
    repo_names = ", ".join(r.name for r in repos)
    print(f"[{name}] creating ({mgr.cfg.vcpus} vCPUs) for: {repo_names}", flush=True)
    mgr.create(name, vcpus=mgr.cfg.vcpus)
    try:
        # Ensure base directories and python3/git/time exist.
        mgr.exec(
            name,
            [
                "bash",
                "-lc",
                "set -euo pipefail; mkdir -p /tmp/bench/bins /tmp/bench/repos; "
                "command -v python3 >/dev/null && command -v git >/dev/null",
            ],
        )

        # Upload binaries & build worker tool list.
        worker_tools = []
        for t in targets:
            if t.source_kind == "extra":
                worker_tools.append({"label": t.label, "cmd": t.source, "is_ocloc": False})
            else:
                assert t.local_linux_path is not None
                remote_bin = f"/tmp/bench/bins/{t.label}"
                mgr.copy(str(t.local_linux_path), f"{name}:{remote_bin}")
                worker_tools.append({"label": t.label, "cmd": remote_bin, "is_ocloc": True})

        mgr.exec(name, ["bash", "-lc", "chmod +x /tmp/bench/bins/* 2>/dev/null || true"])

        # Write worker script & job config.
        worker_py = tmp_dir / f"worker-{worker_idx}.py"
        worker_py.write_text(REMOTE_WORKER_SCRIPT)
        worker_cfg = tmp_dir / f"cfg-{worker_idx}.json"
        worker_cfg.write_text(
            json.dumps(
                {
                    "workdir": "/tmp/bench/repos",
                    "tools": worker_tools,
                    "baseline": baseline,
                    "rounds": rounds,
                    "warmup": warmup,
                    "rotate": rotate,
                    "check_parity": check_parity,
                    "env": extra_env,
                    "repos": [
                        {"name": r.name, "url": r.url, "depth": r.depth} for r in repos
                    ],
                    "workloads": workloads,
                },
                indent=2,
            )
        )
        mgr.copy(str(worker_py), f"{name}:/tmp/bench/worker.py")
        mgr.copy(str(worker_cfg), f"{name}:/tmp/bench/cfg.json")

        mgr.exec(
            name,
            ["python3", "/tmp/bench/worker.py", "/tmp/bench/cfg.json", "/tmp/bench/out.json"],
            stream_prefix=name,
        )

        local_out = tmp_dir / f"out-{worker_idx}.json"
        mgr.copy(f"{name}:/tmp/bench/out.json", str(local_out))
        data = json.loads(local_out.read_text())
        data["worker"] = name
        return data
    finally:
        mgr.destroy(name)


def render_markdown(
    aggregated: dict[str, Any],
    targets: list[BinaryTarget],
    baseline: str,
) -> str:
    lines: list[str] = []
    meta = aggregated["meta"]
    lines.append("# Linux x86_64 Vercel Sandbox Benchmark Results")
    lines.append("")
    lines.append(
        f"- **VMs:** {meta['vms_used']} parallel ({meta['vcpus']} vCPU, region `{meta['region']}`, "
        f"{meta['rounds']} rotated rounds, {meta['warmup']} warmup)"
    )
    lines.append(f"- **Baseline:** `{baseline}` | **Wall-clock elapsed:** {meta['elapsed_seconds']:.1f}s")
    lines.append("")

    # VM telemetry table (exposes heterogeneous Xeon clocks / throttled VMs).
    lines.append("## Worker VMs")
    lines.append("")
    lines.append("| Worker | CPU | MHz | vCPUs | RAM | FS | Kernel | Calib (ms) | Repos |")
    lines.append("|---|---|---:|---:|---:|---|---|---:|---|")
    for w in aggregated["workers"]:
        s = w["sysinfo"]
        rlist = ", ".join(r["repo"] for r in w["results"])
        lines.append(
            f"| `{w['worker']}` | {s['cpu_model']} | {s['cpu_mhz']} | {s['vcpus']} | "
            f"{s['mem_gib']} GiB | {s['fs_type']} | `{s['kernel']}` | {s['calib_ms']} | {rlist} |"
        )
    lines.append("")

    # Benchmark comparison table.
    tool_labels = [t.label for t in targets]
    others = [lbl for lbl in tool_labels if lbl != baseline]

    lines.append("## Results (Median / Min ms, Peak RSS MiB)")
    lines.append("")
    header = ["Repository", "Workload", f"`{baseline}` (base)"]
    for lbl in others:
        header.append(f"`{lbl}`")
        header.append(f"`{lbl}` vs `{baseline}`")
    header.append("Parity")
    lines.append("| " + " | ".join(header) + " |")
    lines.append("|" + "|".join(["---"] * len(header)) + "|")

    def fmt_cell(stats: dict[str, Any] | None) -> str:
        if not stats:
            return "—"
        rss = f" *({stats['rss_mib_median']:.1f}M)*" if stats.get("rss_mib_median") is not None else ""
        return f"**{stats['median_ms']:.2f}** / {stats['min_ms']:.2f}{rss}"

    for r in aggregated["repos"]:
        for wname, wdata in r["workloads"].items():
            if "skipped" in wdata:
                row = [f"`{r['repo']}`", f"`{wname}`", f"*skipped: {wdata['skipped']}*"]
                row += ["—"] * (len(others) * 2 + 1)
                lines.append("| " + " | ".join(row) + " |")
                continue
            if "error" in wdata:
                row = [f"`{r['repo']}`", f"`{wname}`", f"*error: {wdata['error']}*"]
                row += ["—"] * (len(others) * 2 + 1)
                lines.append("| " + " | ".join(row) + " |")
                continue
            tmap = wdata["tools"]
            base_st = tmap.get(baseline)
            row = [f"`{r['repo']}`", f"`{wname}`", fmt_cell(base_st)]
            for lbl in others:
                st = tmap.get(lbl)
                row.append(fmt_cell(st))
                if base_st and st and st["median_ms"] > 0:
                    sp = base_st["median_ms"] / st["median_ms"]
                    row.append(f"**{sp:.2f}×**")
                else:
                    row.append("—")
            parity = wdata.get("parity", {})
            if not parity:
                p_str = "—"
            elif all(v["ok"] for v in parity.values()):
                p_str = "OK"
            else:
                bad = [k for k, v in parity.items() if not v["ok"]]
                p_str = f"FAIL ({', '.join(bad)})"
            row.append(p_str)
            lines.append("| " + " | ".join(row) + " |")
    lines.append("")
    return "\n".join(lines)


def compute_exit_code(all_repos: list[dict[str, Any]]) -> int:
    """Returns 2 on parity mismatch, 1 on any errored workload or when no workload
    collected a timing sample (all skipped or empty), else 0."""
    parity_failed = any(
        not pv["ok"]
        for r in all_repos
        for w in r.get("workloads", {}).values()
        if isinstance(w, dict)
        for pv in w.get("parity", {}).values()
    )
    if parity_failed:
        return 2
    workload_errored = any(
        "error" in w
        for r in all_repos
        for w in r.get("workloads", {}).values()
        if isinstance(w, dict)
    )
    if workload_errored:
        return 1
    sampled = any(
        tool.get("samples_ms")
        for r in all_repos
        for w in r.get("workloads", {}).values()
        if isinstance(w, dict)
        for tool in w.get("tools", {}).values()
        if isinstance(tool, dict)
    )
    return 0 if sampled else 1


def parse_args(argv: list[str]) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="Parallel Vercel Sandbox Linux x86_64 benchmark orchestrator for ocloc.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    # Binaries / git refs
    p.add_argument(
        "--ref",
        action="append",
        default=[],
        metavar="LABEL=REF",
        help="Git ref (or WORKTREE) to build on Linux once (e.g. main=main, new=HEAD).",
    )
    p.add_argument(
        "--binary",
        action="append",
        default=[],
        metavar="LABEL=PATH",
        help="Prebuilt Linux x86_64 binary to upload directly (skips remote build).",
    )
    p.add_argument(
        "--extra-tool",
        action="append",
        default=[],
        metavar="LABEL=CMD",
        help="Additional tool already present in sandbox/snapshot (e.g. scc=scc, tokei=tokei).",
    )
    p.add_argument("--baseline", help="Label used as baseline for speedup ratios (default: first).")
    p.add_argument("--repo-dir", default=".", help="Local ocloc git repository path for --ref.")
    p.add_argument("--cargo-features", help="Cargo --features passed when building --ref targets.")
    p.add_argument("--no-default-features", action="store_true", help="Build --ref with --no-default-features.")
    p.add_argument("--keep-binaries", help="Directory to copy built Linux binaries into for reuse.")

    # Repositories & workloads
    p.add_argument(
        "--suite",
        choices=sorted(SUITES.keys()),
        help="Built-in repository suite (smoke, medium, ci8, full16).",
    )
    p.add_argument(
        "--repo",
        action="append",
        default=[],
        metavar="SPEC",
        help="Repo to benchmark: catalog name, owner/repo, or name=url[@depth|@full]. Repeatable.",
    )
    p.add_argument(
        "--clone-depth",
        type=int,
        default=1,
        help="Default git clone --depth (0 = full clone; override per repo via @N or @full).",
    )
    p.add_argument(
        "--workload",
        action="append",
        default=[],
        metavar="SPEC",
        help=f"Workload preset ({', '.join(WORKLOAD_PRESETS)}) or NAME=CMD_TEMPLATE. Default: default.",
    )
    p.add_argument("--env", action="append", default=[], metavar="KEY=VALUE", help="Extra env vars for runs.")

    # Timing & parity tuning
    p.add_argument("--rounds", type=int, default=5, help="Timed rotated rounds per workload (default: 5).")
    p.add_argument("--warmup", type=int, default=1, help="Unmeasured warmup rounds per workload (default: 1).")
    p.add_argument("--no-rotate", action="store_true", help="Disable tool-order rotation across rounds.")
    p.add_argument("--no-check-parity", action="store_true", help="Skip JSON parity checks across ocloc binaries.")

    # Vercel Sandbox tuning
    p.add_argument(
        "--vms",
        type=int,
        default=4,
        help=f"Number of parallel worker VMs (1..={MAX_VMS}, default: 4).",
    )
    p.add_argument("--vcpus", type=int, default=8, help="vCPUs per worker VM (default: 8).")
    p.add_argument("--build-vcpus", type=int, default=8, help="vCPUs for the builder VM (default: 8).")
    p.add_argument("--timeout", default="20m", help="Vercel Sandbox session timeout (default: 20m).")
    p.add_argument("--region", default="iad1", help="Vercel Sandbox region (default: iad1).")
    p.add_argument("--snapshot", help="Optional Vercel Sandbox snapshot ID to boot VMs from.")
    p.add_argument("--project", help="Vercel project name or ID.")
    p.add_argument("--scope", help="Vercel team/scope.")
    p.add_argument("--token", help="Vercel auth token (defaults to CLI login / VERCEL_AUTH_TOKEN).")
    p.add_argument("--prefix", help="Sandbox name prefix (default: ocloc-bench-<unix>).")
    p.add_argument("--keep-sandboxes", action="store_true", help="Do not stop/remove VMs after completion.")

    # Output & dry-run
    p.add_argument("--json-out", help="Write full aggregated JSON report to FILE.")
    p.add_argument("--markdown-out", help="Write Markdown summary table to FILE.")
    p.add_argument("--dry-run", action="store_true", help="Print build/sharding plan without launching VMs.")
    return p.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)

    if not (1 <= args.vms <= MAX_VMS):
        sys.exit(f"error: --vms must be between 1 and {MAX_VMS} (got {args.vms})")

    # Parse targets.
    targets: list[BinaryTarget] = []
    for raw in args.ref:
        if "=" not in raw:
            sys.exit(f"error: --ref expects LABEL=REF, got {raw!r}")
        lbl, ref = raw.split("=", 1)
        targets.append(BinaryTarget(label=lbl, source_kind="ref", source=ref, is_ocloc=True))
    for raw in args.binary:
        if "=" not in raw:
            sys.exit(f"error: --binary expects LABEL=PATH, got {raw!r}")
        lbl, path = raw.split("=", 1)
        p = Path(path).resolve()
        if not p.is_file() and not args.dry_run:
            sys.exit(f"error: binary not found: {p}")
        targets.append(
            BinaryTarget(label=lbl, source_kind="binary", source=str(p), is_ocloc=True, local_linux_path=p)
        )
    for raw in args.extra_tool:
        if "=" not in raw:
            sys.exit(f"error: --extra-tool expects LABEL=CMD, got {raw!r}")
        lbl, cmd = raw.split("=", 1)
        targets.append(BinaryTarget(label=lbl, source_kind="extra", source=cmd, is_ocloc=False))

    if not targets:
        sys.exit("error: specify at least one --ref or --binary target")

    labels = [t.label for t in targets]
    if len(set(labels)) != len(labels):
        sys.exit(f"error: duplicate target labels in {labels}")
    baseline = args.baseline or targets[0].label
    if baseline not in labels:
        sys.exit(f"error: --baseline {baseline!r} not in targets {labels}")

    # Parse repositories.
    raw_repos: list[str] = []
    if args.suite:
        raw_repos.extend(SUITES[args.suite])
    raw_repos.extend(args.repo)
    if not raw_repos:
        raw_repos = SUITES["smoke"]
    try:
        repos = [parse_repo_spec(r, args.clone_depth) for r in raw_repos]
        raw_workloads = args.workload or ["default"]
        workloads = [parse_workload(w) for w in raw_workloads]
    except ValueError as exc:
        sys.exit(f"error: {exc}")

    # Fail before any VM starts if no (repo, workload) pair can collect samples.
    runnable, skipped = runnable_pairs(repos, workloads, targets)
    for note in skipped:
        print(f"warning: will skip {note}", file=sys.stderr)
    if not runnable:
        sys.exit(
            "error: every (repo, workload) pair would be skipped, so no samples would be "
            "collected. Raise --clone-depth (0 = full clone) or set a per-repo depth "
            "(REPO@N or REPO@full), or add a target that supports the workload."
        )

    # Parse extra env.
    extra_env: dict[str, str] = {}
    for kv in args.env:
        if "=" not in kv:
            sys.exit(f"error: --env expects KEY=VALUE, got {kv!r}")
        k, v = kv.split("=", 1)
        extra_env[k] = v

    shards = shard_repos_lpt(repos, args.vms)
    prefix = args.prefix or f"ocloc-bench-{int(time.time())}"

    if args.dry_run:
        plan = {
            "prefix": prefix,
            "vcpus": args.vcpus,
            "build_vcpus": args.build_vcpus,
            "region": args.region,
            "timeout": args.timeout,
            "snapshot": args.snapshot,
            "rounds": args.rounds,
            "warmup": args.warmup,
            "rotate": not args.no_rotate,
            "check_parity": not args.no_check_parity,
            "baseline": baseline,
            "targets": [
                {"label": t.label, "kind": t.source_kind, "source": t.source} for t in targets
            ],
            "workloads": [w["name"] for w in workloads],
            "shards": [
                {
                    "worker": f"{prefix}-w{i + 1}",
                    "weight": sum(r.weight for r in shard),
                    "repos": [{"name": r.name, "url": r.url, "depth": r.depth} for r in shard],
                }
                for i, shard in enumerate(shards)
            ],
        }
        print(json.dumps(plan, indent=2))
        return 0

    if not shutil.which("vercel"):
        sys.exit("error: `vercel` CLI not found on PATH")

    sb_cfg = SandboxConfig(
        vcpus=args.vcpus,
        build_vcpus=args.build_vcpus,
        timeout=args.timeout,
        region=args.region,
        snapshot=args.snapshot,
        project=args.project,
        scope=args.scope,
        token=args.token,
        prefix=prefix,
        keep_sandboxes=args.keep_sandboxes,
    )
    mgr = SandboxManager(sb_cfg)

    def handle_sig(signum: int, _frame: Any) -> None:
        print(f"\n[signal {signum}] aborting and cleaning up sandboxes...", flush=True)
        mgr.destroy_all()
        sys.exit(128 + signum)

    signal.signal(signal.SIGINT, handle_sig)
    signal.signal(signal.SIGTERM, handle_sig)

    started = time.perf_counter()
    tmp_dir = Path(tempfile.mkdtemp(prefix="ocloc-vercel-bench-"))
    try:
        ref_targets = [t for t in targets if t.source_kind == "ref"]
        if ref_targets:
            build_refs_in_sandbox(
                mgr=mgr,
                repo_dir=Path(args.repo_dir).resolve(),
                ref_targets=ref_targets,
                cargo_features=args.cargo_features,
                no_default_features=args.no_default_features,
                out_dir=tmp_dir,
            )
            if args.keep_binaries:
                keep_dir = Path(args.keep_binaries)
                keep_dir.mkdir(parents=True, exist_ok=True)
                for t in ref_targets:
                    assert t.local_linux_path is not None
                    shutil.copy2(t.local_linux_path, keep_dir / t.local_linux_path.name)

        print(
            f"\n[fan-out] launching {len(shards)} parallel worker VM(s) "
            f"({args.vcpus} vCPU each, region={args.region})...",
            flush=True,
        )
        worker_outputs: list[dict[str, Any]] = []
        with concurrent.futures.ThreadPoolExecutor(max_workers=len(shards)) as pool:
            futs = {
                pool.submit(
                    run_worker_vm,
                    idx + 1,
                    mgr,
                    shard,
                    targets,
                    workloads,
                    baseline,
                    args.rounds,
                    args.warmup,
                    not args.no_rotate,
                    not args.no_check_parity,
                    extra_env,
                    tmp_dir,
                ): idx + 1
                for idx, shard in enumerate(shards)
            }
            for fut in concurrent.futures.as_completed(futs):
                worker_outputs.append(fut.result())

        worker_outputs.sort(key=lambda w: w["worker"])
        repo_order = {r.name: i for i, r in enumerate(repos)}
        all_repos = [r for w in worker_outputs for r in w["results"]]
        all_repos.sort(key=lambda r: repo_order.get(r["repo"], 999))

        elapsed = time.perf_counter() - started
        aggregated = {
            "meta": {
                "prefix": prefix,
                "vms_used": len(shards),
                "vcpus": args.vcpus,
                "region": args.region,
                "snapshot": args.snapshot,
                "rounds": args.rounds,
                "warmup": args.warmup,
                "rotate": not args.no_rotate,
                "baseline": baseline,
                "elapsed_seconds": round(elapsed, 2),
            },
            "workers": worker_outputs,
            "repos": all_repos,
        }

        md = render_markdown(aggregated, targets, baseline)
        print("\n" + md)

        if args.json_out:
            Path(args.json_out).write_text(json.dumps(aggregated, indent=2) + "\n")
            print(f"[out] wrote JSON: {args.json_out}")
        if args.markdown_out:
            Path(args.markdown_out).write_text(md)
            print(f"[out] wrote Markdown: {args.markdown_out}")

        # Return non-zero if any parity check failed (2) or any workload errored (1).
        return compute_exit_code(all_repos)
    finally:
        mgr.destroy_all()
        shutil.rmtree(tmp_dir, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

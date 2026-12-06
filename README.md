# ocloc

[![CI](https://github.com/adhishthite/ocloc/actions/workflows/ci.yml/badge.svg)](https://github.com/adhishthite/ocloc/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/ocloc.svg)](https://crates.io/crates/ocloc)
[![Docs.rs](https://docs.rs/ocloc/badge.svg)](https://docs.rs/ocloc)
[![License: MIT](https://img.shields.io/crates/l/ocloc.svg)](https://github.com/adhishthite/ocloc/blob/main/LICENSE)
[![MSRV 1.95](https://img.shields.io/badge/MSRV-1.95-orange.svg)](https://github.com/adhishthite/ocloc/blob/main/Cargo.toml)

**The fastest Rust lines-of-code, Git churn, and LLM context-budget CLI.**

`ocloc` (pronounced *"oh-clock"*) combines a SIMD-accelerated byte-level lexer for **196 built-in languages**, pure-Rust Git diff/history/hotspot intelligence (`gix` + `imara-diff`), and built-in LLM token and context-window budgeting—packaged in a single dependency-free native binary with **zero C or OpenSSL toolchains**.

- **Unmistakably #1 fastest across both macOS and Linux**: sweeps **11 / 11** Apple M1 Pro repos (**1.3×–6.8× faster than `scc`**, **1.2×–5.7× faster than `tokei`** — full `torvalds/linux` in **698 ms**, 169.6K-file `llvm-project` in **1.20 s**) and **16 / 16** Linux x86_64 repos (median **3.23× faster than `scc`**, **4.35× faster than `tokei`** — `torvalds/linux` in **236 ms**, `llvm-project` in **417 ms**).
- **Up to 5×–23× lower memory at scale**: scans `torvalds/linux` in **27.1 MiB RAM** on macOS / **13.3 MiB** on Linux (**8.5 MiB** on 2-vCPU CI) vs. `scc` 264 MiB and `tokei` 620 MiB; scans 169.6K-file `llvm-project` in **15.3 MiB** on Linux (**8.9 MiB** on 2-vCPU CI) vs. `scc` 188 MiB / `tokei` 183 MiB.
- **3.3×–5.6× faster than native `git diff --numstat -M`** on 500-file diffs—with true hunk-level code/comment/blank churn, lexical reclassification tracking, and CI exit-code gates.
- **Built for modern AI-assisted and CI workflows**: automatic `Generated`/`Vendored`/`Minified` filtering, **100M+ tokens/sec** context budgeting (`--tokens`, `--budget`, `ocloc context`, `ocloc brief`), `ocloc tree`, `ocloc history`, `ocloc hotspots`, and line-by-line auditing via `ocloc explain`.

![ocloc v2.0 showcase across source summary, directory tree, Git diff, hotspots, and line-by-line explain](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/demo-showcase.png)

---

## Benchmarks

![ocloc v2.0 performance and peak memory benchmarks vs tokei, scc, cloc, and git diff](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/benchmarks.png)

Measured **strictly serially** (5 interleaved rotated rounds, warm cache, Peak RSS via `/usr/bin/time`) comparing `ocloc 2.1.0`, `scc 4.1.0`, and `tokei 15.0.0` on **Apple M1 Pro (macOS arm64, APFS)** and **Linux x86_64 (8-vCPU & 2-vCPU CI runners, XFS)**. Every `ocloc 2.1.0` run is verified **100% bit-for-bit identical** to `ocloc 2.0.0` JSON output.

### Real-World Repositories (`ocloc 2.1.0` — 5-Round Medians)

| Repository | Scale | macOS M1 Pro (`ocloc 2.1.0` vs `scc` / `tokei`) | Linux 8-vCPU (`ocloc 2.1.0` vs `scc` / `tokei`) | Linux 2-vCPU CI (`ocloc 2.1.0` vs `scc`) |
|---|---|---|---|---|
| **`python/cpython`** | 5.3K files | **66.7 ms** *(22.3M)* vs 106 ms / 178 ms | **31.8 ms** *(14.9M)* vs 80 ms / 133 ms | — |
| **`pingdotgg/t3code`** | 9.8K files | **94.8 ms** *(19.0M)* vs 640 ms / 276 ms (**6.8× > `scc`**) | **33.6 ms** *(11.0M)* vs 259 ms / 166 ms (**7.7× > `scc`**) | **172 ms** *(7.6M)* vs 1.49 s (**8.7×**) |
| **`microsoft/TypeScript`** | 42.1K files | **272 ms** *(20.5M)* vs 795 ms / 1.55 s (**2.9× / 5.7×**) | **75.3 ms** *(10.6M)* vs 408 ms / 1.20 s (**5.4× / 15.9×**) | **219 ms** *(7.9M)* vs 700 ms (**3.2×**) |
| **`rust-lang/rust`** | 44.5K files | **289 ms** *(18.4M)* vs 902 ms / 1.01 s (**3.1× / 3.5×**) | **143 ms** *(10.7M)* vs 316 ms / 638 ms (**2.2× / 4.5×**) | **266 ms** *(7.9M)* vs 714 ms (**2.7×**) |
| **`torvalds/linux`** | 85.3K files | **698 ms** *(27.1M)* vs 2.13 s / 2.42 s (**22.9× < `tokei` RAM**) | **236 ms** *(13.3M)* vs 824 ms / 1.08 s (**19.4× < `scc` RAM**) | **907 ms** *(8.5M)* vs 3.23 s (**3.6×**) |
| **`llvm/llvm-project`** | 169.6K files | **1.20 s** *(39.7M)* vs 4.23 s / 4.40 s (**3.5× / 3.7×**) | **417 ms** *(15.3M)* vs 1.84 s / 1.38 s (**4.4× / 3.3×**) | **1.52 s** *(8.9M)* vs 8.13 s (**5.4×**) |

- **Full dual-platform benchmark tables**: See [documentation/BENCHMARKS.md](https://github.com/adhishthite/ocloc/blob/main/documentation/BENCHMARKS.md) for all **11 Apple M1 Pro** repos (`ripgrep`, `laravel`, `zed`, `cpython`, `ruff`, `t3code`, `tensorflow`, `TypeScript`, `rust`, `linux`, `llvm-project`), all **16 Linux 8-vCPU** repos (adding `vscode`, `kubernetes`, `next.js`, `elasticsearch`, `bun`), and all **8 Linux 2-vCPU CI** repos.
- **Line-count parity & noise reduction**: `ocloc --all` totals match `scc` within **0.05%–0.06%** on `cpython` and `elasticsearch`, while default mode automatically separates generated, vendored, and minified noise into a visible footer.
- **Token throughput**: `ocloc --tokens` processes **26.9M tokens** (`cpython`) in **162 ms** and **103.6M tokens** (`elasticsearch`) in **1.29 s**.

### Git Diff & Large-File Throughput

| Workload | `ocloc` | Reference |
|---|---:|---:|
| 500-file Git diff (100A / 200M / 100D / 100R exact) | **20.8 ms** *(16.2 MiB)* | `git diff --numstat -M`: 67.9 ms (**3.26× faster**) |
| 500-file Git diff (100A / 200M / 100D / 100R edited) | **29.2 ms** *(23.8 MiB)* | `git diff --numstat -M`: 163.6 ms (**5.60× faster**) |
| 20 × 5 MB files (100 MB, 4.03M lines) | **24.7 ms** *(**4.05 GB/s**, 7.4 MiB)* | `ocloc v0.5.1`: 72.1 ms *(17.5 MiB)* |
| 50 MB single-line minified JS | **45.8 ms** *(**3.77 MiB**)* | `ocloc v0.5.1`: 105.3 MiB RSS (**−96.4% RAM**) |

---

## Example Output

### Source Summary with Tokens & Classification (`ocloc . --tokens --classify`)

```text
ocloc · Source summary
Language  Files  Blank  Comment  Code   Total  Tokens
────────  ─────  ─────  ───────  ─────  ─────  ───────
Rust      45     763    502      12997  14262  ≈117195
TOML      4      212    1        1538   1751   ≈10336
Markdown  7      253    20       673    946    ≈10069
Shell     6      82     35       555    672    ≈6892
Make      1      47     44       252    343    ≈3237
Total     70     1373   609      16072  18054  ≈148384

Classes
Class      Files  Blank  Comment  Code   Total
─────────  ─────  ─────  ───────  ─────  ─────
Source     49     742    513      11853  13108
Test       8      114    31       1739   1884
Docs       8      258    20       690    968
Config     5      259    45       1790   2094
Generated  2      248    22       2380   2650
Hidden: generated 2 files / 2650 lines; vendored 0 files / 0 lines; minified 0 files / 0 lines (pass --all to include)
```

### Directory Tree Explorer (`ocloc tree . --depth 2 --tokens`)

```text
ocloc · Tree
. ████████████ 100.0%  16072 code / ≈148384 tokens  Rust, TOML, Markdown
├── crates ███████░░░░░  54.6%  8783 code / ≈76217 tokens  Rust, TOML, Markdown
│   ├── ocloc-core █████░░░░░░░  39.3%  6322 code / ≈55837 tokens  Rust, TOML
│   └── ocloc-git ██░░░░░░░░░░  15.3%  2461 code / ≈20380 tokens  Rust, Markdown, TOML
├── src ████░░░░░░░░  30.8%  4950 code / ≈43401 tokens  Rust
│   ├── engine █░░░░░░░░░░░  11.4%  1825 code / ≈15651 tokens  Rust
│   ├── format █░░░░░░░░░░░   9.4%  1508 code / ≈12786 tokens  Rust
│   └── cli █░░░░░░░░░░░   7.2%  1156 code / ≈10951 tokens  Rust
└── tests █░░░░░░░░░░░   4.9%  788 code / ≈8195 tokens  Rust, Python, Bash
```

### Line-by-Line Audit (`ocloc explain src/main.rs`)

```text
Explain: src/main.rs
Rust · extension .rs · Source
4 code · 1 comment · 1 blank · 6 total
    1 │ Code │ use std::process::ExitCode;
    2 │ Blank │ 
    3 │ DocComment │ /// Exit codes: 0 = ok, 1 = error, 2 = policy violation.
    4 │ Code │ fn main() -> ExitCode {
    5 │ Code │     ExitCode::from(ocloc::run(std::env::args_os()))
    6 │ Code │ }
```

---

## Installation

Requires Rust ≥ 1.95 if building from source. Zero C compiler or OpenSSL required.

### Cargo

```bash
# Default build (~5.3 MiB stripped, includes pure-Rust Git intelligence)
cargo install ocloc

# Prebuilt binary via cargo-binstall (no local compilation)
cargo binstall ocloc

# From a local checkout
cargo install --path .

# Scan-only minimal build (~2.5 MiB stripped, excludes Git subcommands)
cargo install --path . --no-default-features

# Include exact OpenAI BPE tokenizers (o200k_base / cl100k_base)
cargo install --path . --features tokens-exact
```

### Homebrew (macOS)

```bash
brew tap adhishthite/ocloc
brew install ocloc
```

### Prebuilt Binaries

Download archives for macOS (`aarch64`, `x86_64`), Linux (`x86_64`, `aarch64`), and Windows (`x86_64`) from [GitHub Releases](https://github.com/adhishthite/ocloc/releases), each accompanied by `SHA256SUMS.txt`.

---

## Usage & Subcommands

### 1. Scanning (`ocloc [PATHS...]`)

```bash
ocloc .                                    # Scan current directory
ocloc src crates tests                     # Scan multiple paths
ocloc . --all                              # Include generated, vendored & minified files
ocloc . --docstrings=code                  # Count Python/Elixir docstrings as code
ocloc . --embedded split                   # Attribute <script>/<style> & fenced blocks to child languages
ocloc . --by-file --sort code --top 20     # Top 20 files by code lines
ocloc . --lang rust,typescript             # Filter by language name (--exclude-lang to exclude)
ocloc . --include '*.rs' --exclude '*_gen*'# Combine glob filters (--ignore-file for custom gitignore)
ocloc . --tokens --budget 200k             # Token estimates & % of context window
ocloc . --tokens=o200k                     # Exact BPE tokens (requires --features tokens-exact)
ocloc . --complexity --classify --dedup    # Branch complexity, class breakdown, deterministic content dedup
ocloc - --lang rust < src/main.rs          # Scan stdin
ocloc . --rev v2.0.0                       # Scan any Git commit or tag without checkout (works on bare repos)
```

### 2. Directory Explorer (`ocloc tree`)

```bash
ocloc tree . --depth 3 --tokens --sort tokens
```

### 3. Git Diff & CI Gates (`ocloc diff` & `ocloc compare`)

All Git operations are 100% read-only—`ocloc` never writes loose objects to `.git/objects` and works from nested subdirectories, detached HEADs, unborn HEADs, annotated tags, and bare repositories.

```bash
# Compare against merge-base with main
ocloc diff --merge-base origin/main

# Compare staged or unstaged changes
ocloc diff --staged --by-file
ocloc diff --working-tree --include-untracked

# Scope diff to specific paths or languages
ocloc diff --base v1.0.0 --head v2.0.0 --lang rust -- src/ crates/

# CI policy gates (exit code 0 = pass, 1 = runtime/usage error, 2 = policy violation)
ocloc diff --merge-base origin/main \
  --max-code-added 800 \
  --max-code-churn 1500 \
  --max-files 40 \
  --max-code-added-lang Rust:500,Python:200 \
  --min-test-ratio 0.2 \
  --fail-on-threshold \
  --format github

# Full inventory comparison between any two revisions
ocloc compare v1.0.0 v2.0.0
```

#### GitHub Actions Example

```yaml
- uses: actions/checkout@v4
  with:
    fetch-depth: 0
- name: PR LOC & Churn Gate
  run: |
    ocloc diff --merge-base origin/${{ github.base_ref }} \
      --by-file --format github \
      --max-code-added 1000 --fail-on-threshold \
      >> "$GITHUB_STEP_SUMMARY"
```

### 4. Repository History & Hotspots (`ocloc history` & `ocloc hotspots`)

```bash
# OID-memoized LOC, language & token trends over time
ocloc history --interval monthly --max-points 12 --tokens
ocloc history --interval weekly --format html -o history.html

# Maintenance hotspots ranked by physical churn × cyclomatic complexity (follows renames backward)
ocloc hotspots --since-days 90 --top 15
```

### 5. LLM Context Budgeting & Agent Brief (`ocloc context` & `ocloc brief`)

```bash
# Pack the highest-priority changed + source files into a 64K context budget
# (measures actual serialized payload framing and reports why files fit or were omitted)
ocloc context --merge-base origin/main --budget 64k --reserve 8k --format json

# Generate a compact (<2K tokens) architectural briefing for coding agents or onboarding
ocloc brief . --format markdown
```

### 6. Auditing, Languages & Completions

```bash
ocloc explain path/to/file.rs --lines 1..50   # Inspect detection rule, class & per-line classification
ocloc languages --search script               # Search all 196 built-in + custom languages
ocloc config --print                          # Print merged user + project configuration
ocloc completions zsh > _ocloc                # Generate bash / zsh / fish / powershell completions
```

---

## Output Formats

Pass `--format <FORMAT>` on any command (legacy `--json`, `--csv`, and `--markdown` aliases are also supported):

| Format | Flag | Notes |
|---|---|---|
| Table | `--format table` *(default)* | Deterministic, TTY-aware color (`NO_COLOR` respected); timing shown only with `--stats` |
| JSON | `--format json` / `--json` | Versioned schema (`schema_version: 2`), lossless UTF-8-safe paths |
| NDJSON | `--format ndjson` | Streaming one JSON record per line (ideal for `jq` / DuckDB) |
| CSV | `--format csv` / `--csv` | RFC-4180 escaped, single consistent schema per invocation |
| Markdown | `--format md` / `--markdown` | PR-ready tables, T-shirt churn badge (`XS`–`XL`), collapsible `<details>` |
| GitHub | `--format github` | Workflow `::error::` annotations for policy violations + Step Summary Markdown |
| HTML | `--format html` | Single-file, offline, zero-CDN interactive treemap & SVG history trend chart |

---

## Configuration (`.ocloc.toml`)

`ocloc` merges `~/.config/ocloc/config.toml` (or `$XDG_CONFIG_HOME/ocloc/config.toml`) → nearest project `.ocloc.toml` (walking up to the Git root) → CLI flags (highest precedence).

```toml
exclude = ["fixtures/**", "*.snap"]
docstrings = "comment"   # "comment" (default) | "code"
embedded = "nested"      # "nested" (default) | "split" | "ignore"
all = false

[diff]
fail_on_threshold = true

[diff.policy]
max_code_added = 1000
max_code_churn = 2500
max_total_changed = 2000
max_files = 50
min_test_ratio = 0.2
max_code_added_lang = ["Rust:600", "TypeScript:600"]

[languages.MyDSL]
category = "programming"
extensions = ["mydsl"]
line_comments = ["//"]
block_comments = [["/*", "*/"]]
```

---

## Notable Defaults

- **Generated, vendored, and minified files** (`Cargo.lock`, `package-lock.json`, `vendor/`, `node_modules/`, `*.pb.go`, `@generated` header comments, minified bundles) are excluded from headline totals and summarized in a footer. Pass `--all` to include them.
- **Python & Elixir docstrings**: statement-position docstrings count as `comment` (and are also tracked in the `doc` sub-count). Assigned triple-quoted strings always count as `code`, and `#` inside triple-quoted strings is never a comment. Pass `--docstrings=code` to count docstrings as code.
- **Git-object reads (macOS)**: in a Git work tree, files that `git status` would call unmodified are read from Git packs instead of being opened, because `open` dominates scan time on macOS. The bytes are identical, so every count is identical. Set `OCLOC_GIT_OBJECTS=0` to turn this off, or `OCLOC_GIT_OBJECTS=1` to turn it on for other Unix systems. See the [architecture guide](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md) for the exact rules.
- **Deterministic output**: tables omit timestamps and timings unless `--stats` is passed, so outputs are diffable and cache-friendly.

---

## Architecture & Contributing

`ocloc` is organized as a 3-crate Cargo workspace:

- [`crates/ocloc-core`](https://github.com/adhishthite/ocloc/blob/main/crates/ocloc-core/README.md) — pure, zero-Git, zero-CLI language registry & SIMD streaming scanner.
- [`crates/ocloc-git`](https://github.com/adhishthite/ocloc/blob/main/crates/ocloc-git/README.md) — pure-Rust `gix` + `imara-diff` diff, snapshot, history, and hotspot engine.
- `src/` — parallel filesystem walker, config loader, policy engine, CLI, and 7 formatters.

See [documentation/ARCHITECTURE.md](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md) for a deep dive into the v2 design and [AGENTS.md](https://github.com/adhishthite/ocloc/blob/main/AGENTS.md) for development, testing, and language-contribution guidelines.

## License

MIT — see [LICENSE](https://github.com/adhishthite/ocloc/blob/main/LICENSE).

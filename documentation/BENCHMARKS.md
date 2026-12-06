# ocloc v2.1.0 — Full Dual-Platform Benchmarks

All benchmarks below were recorded on **`ocloc 2.1.0`** (`--release`, fat LTO, stripped) against **`ocloc 2.0.0`**, **`scc 4.1.0`**, **`tokei 15.0.0`**, and **`cloc 2.12`** (where noted) across **macOS arm64 (Apple M1 Pro, APFS)** and **Linux x86_64 (8-vCPU and 2-vCPU CI runners, XFS)**.

Every `ocloc 2.1.0` run was verified for **100% bit-for-bit JSON counting parity** against `ocloc 2.0.0` across both default and `--all` modes (`totals`, `languages`, `by_class`, `hidden`, and `files_visited` — excluding `elapsed_seconds`).

## Environment & Methodology

- **macOS arm64**: Apple M1 Pro (8 cores, 32 GiB RAM, APFS), strictly serial (zero concurrent builds, tests, or background agents), warm filesystem cache, 5 interleaved rounds with rotated tool order per round, Peak RSS via `/usr/bin/time -l` (`maximum resident set size`, median across 5 rounds).
- **Linux x86_64**: Isolated Vercel Sandbox microVMs — **8-vCPU / 16 GiB** and **2-vCPU / 4 GiB CI-sized** runners (Intel Xeon 2.50–2.90 GHz, XFS), warm page cache, 5 interleaved rotated rounds per repo on the same VM, Peak RSS via `/usr/bin/time -v`.
- **Commands**: `ocloc <dir>`, `ocloc <dir> --all`, `scc <dir>`, `tokei <dir>` (default configuration on each OS: packfile reads enabled on macOS, disabled on Linux).

---

## 1. Apple M1 Pro (macOS arm64, APFS) — v2.1.0 Best-of-5 Suite

*Recorded 2026-12-06 on fresh `--depth 1` clones (one repository cloned, warmed, timed across 5 rotated rounds, verified for exact JSON parity, and deleted at a time).*

| # | Repository | Commit | Files | `ocloc 2.1.0` min / med *(RSS)* | `ocloc 2.0.0` med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | Speedup vs `scc` / `tokei` |
|---:|---|---|---:|---|---|---|---|---|
| 1 | **`BurntSushi/ripgrep`** | `3e85c6c148` | 178 | **13.1 / 13.5 ms** *(10.2 MiB)* | — | 17.6 ms *(25.6 MiB)* | 16.0 ms *(7.5 MiB)* | **1.30×** / **1.19×** |
| 2 | **`laravel/framework`** | `3d734d9102` | 3,324 | **31.4 / 32.0 ms** *(12.1 MiB)* | 79 ms *(9.9 MiB)* | 60.1 ms *(41.3 MiB)* | 85.2 ms *(10.5 MiB)* | **1.88×** / **2.66×** |
| 3 | **`zed-industries/zed`** | `344bcda06a` | 3,866 | **50.3 / 51.2 ms** *(15.7 MiB)* | 83 ms *(13.6 MiB)* | 91.4 ms *(47.6 MiB)* | 124.9 ms *(22.4 MiB)* | **1.79×** / **2.44×** |
| 4 | **`python/cpython`** | `c76d734c1d` | 5,281 | **66.0 / 66.7 ms** *(22.3 MiB)* | 97.1 ms *(19.4 MiB)* | 105.7 ms *(53.4 MiB)* | 178.1 ms *(21.3 MiB)* | **1.58×** / **2.67×** |
| 5 | **`astral-sh/ruff`** | `15c0c8fb2a` | 6,800 | **71.0 / 71.8 ms** *(15.5 MiB)* | 155 ms *(12.6 MiB)* | 120.7 ms *(67.5 MiB)* | 169.4 ms *(56.5 MiB)* | **1.68×** / **2.36×** |
| 6 | **`pingdotgg/t3code`** | `840467d1e6` | 9,799 | **92.6 / 94.8 ms** *(19.0 MiB)* | 146.9 ms *(14.2 MiB)* | 639.6 ms *(105.8 MiB)* | 275.7 ms *(42.6 MiB)* | **6.75×** / **2.91×** |
| 7 | **`tensorflow/tensorflow`** | `8c654095` | 27,504 | **281 / 285 ms** *(20.3 MiB)* | 591 ms *(15.5 MiB)* | 540 ms *(83.7 MiB)* | 613 ms *(36.0 MiB)* | **1.89×** / **2.15×** |
| 8 | **`microsoft/TypeScript`** | `7141cc0b4` | 42,118 | **269 / 272 ms** *(20.5 MiB)* | 1.249 s *(35.5 MiB)* | 795 ms *(116.3 MiB)* | 1.552 s *(61.7 MiB)* | **2.92×** / **5.71×** |
| 9 | **`rust-lang/rust`** | `ef8773cab` | 44,547 | **288 / 289 ms** *(18.4 MiB)* | 1.262 s *(15.1 MiB)* | 902 ms *(108.6 MiB)* | 1.012 s *(101.2 MiB)* | **3.12×** / **3.50×** |
| 10 | **`torvalds/linux`** | `d14d00a5f` | 85,257 | **682 / 698 ms** *(27.1 MiB)* | 1.965 s *(18.8 MiB)* | 2.134 s *(264.0 MiB)* | 2.424 s *(620.4 MiB)* | **3.06×** / **3.47×** *(22.9× < tokei RAM)* |
| 11 | **`llvm/llvm-project`** | `318cddb33` | 169,605 | **1.198 / 1.204 s** *(39.7 MiB)* | 4.421 s *(23.8 MiB)* | 4.234 s *(208.4 MiB)* | 4.395 s *(202.9 MiB)* | **3.52×** / **3.65×** *(5.2× < scc RAM)* |

**macOS headline**: `ocloc 2.1.0` sweeps **11 / 11 repositories** — turning every repo where v2.0.0 trailed (`TypeScript`, `rust-lang/rust`, `tensorflow`, `ruff`, `llvm-project`) into a **1.7×–3.5× win over `scc`** and **2.2×–5.7× win over `tokei`**, scanning the full Linux kernel in **698 ms (27.1 MiB RAM)** and all 169.6K source files of `llvm-project` in **1.20 s (39.7 MiB RAM)** with **100% bit-for-bit JSON parity**.

---

## 2. Linux x86_64 (8-vCPU / 16 GiB) — Full 16-Repository Suite

*Recorded 2026-12-06 on isolated Linux x86_64 VMs (5 interleaved rotated warm-cache rounds per repo; default Linux mode = packfile reads off, exercising bounded inline work-stealing + Unix `openat` sibling opens + `ocloc-core` SIMD/detection fast paths). All **16 / 16** repos verified bit-identical to `ocloc 2.0.0`.*

| # | Repository | `ocloc 2.1.0` min / med *(RSS)* | `ocloc 2.0.0` med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | Speedup vs `2.0.0` / `scc` / `tokei` |
|---:|---|---|---|---|---|---|
| 1 | **`BurntSushi/ripgrep`** | **5.1 / 5.4 ms** *(8.0 MiB)* | 6.0 ms *(7.6 MiB)* | 10.9 ms *(22.6 MiB)* | 9.0 ms *(7.3 MiB)* | **1.11×** / **2.02×** / **1.67×** |
| 2 | **`laravel/framework`** | **10.4 / 11.1 ms** *(8.9 MiB)* | 16.7 ms *(8.5 MiB)* | 26.1 ms *(39.5 MiB)* | 46.2 ms *(10.1 MiB)* | **1.50×** / **2.35×** / **4.16×** |
| 3 | **`zed-industries/zed`** | **19.2 / 19.6 ms** *(10.6 MiB)* | 34.2 ms *(10.4 MiB)* | 60.1 ms *(44.6 MiB)* | 72.9 ms *(18.8 MiB)* | **1.74×** / **3.07×** / **3.72×** |
| 4 | **`python/cpython`** | **29.2 / 31.8 ms** *(14.9 MiB)* | 45.0 ms *(15.1 MiB)* | 79.7 ms *(50.8 MiB)* | 132.6 ms *(20.3 MiB)* | **1.42×** / **2.51×** / **4.17×** |
| 5 | **`astral-sh/ruff`** | **23.4 / 24.5 ms** *(10.0 MiB)* | 37.4 ms *(10.5 MiB)* | 56.5 ms *(65.7 MiB)* | 85.5 ms *(38.4 MiB)* | **1.53×** / **2.31×** / **3.49×** |
| 6 | **`pingdotgg/t3code`** | **31.6 / 33.6 ms** *(11.0 MiB)* | 65.3 ms *(11.4 MiB)* | 259.4 ms *(98.5 MiB)* | 166.0 ms *(30.9 MiB)* | **1.94×** / **7.72×** / **4.94×** |
| 7 | **`microsoft/vscode`** | **60.0 / 61.6 ms** *(11.8 MiB)* | 123.6 ms *(13.0 MiB)* | 209.2 ms *(81.3 MiB)* | 501.2 ms *(44.1 MiB)* | **2.01×** / **3.40×** / **8.14×** |
| 8 | **`tensorflow/tensorflow`** | **70.4 / 73.4 ms** *(11.1 MiB)* | 128.2 ms *(13.0 MiB)* | 300.1 ms *(78.6 MiB)* | 311.3 ms *(36.4 MiB)* | **1.75×** / **4.09×** / **4.24×** |
| 9 | **`kubernetes/kubernetes`** | **59.7 / 59.8 ms** *(12.1 MiB)* | 95.0 ms *(12.6 MiB)* | 192.5 ms *(76.6 MiB)* | 277.9 ms *(52.0 MiB)* | **1.59×** / **3.22×** / **4.65×** |
| 10 | **`vercel/next.js`** | **67.7 / 68.7 ms** *(11.8 MiB)* | 88.4 ms *(11.7 MiB)* | 159.3 ms *(75.3 MiB)* | 263.9 ms *(34.8 MiB)* | **1.29×** / **2.32×** / **3.84×** |
| 11 | **`microsoft/TypeScript`** | **72.8 / 75.3 ms** *(10.6 MiB)* | 109.8 ms *(25.4 MiB)* | 408.0 ms *(120.4 MiB)* | 1.198 s *(55.7 MiB)* | **1.46×** / **5.42×** / **15.91×** |
| 12 | **`rust-lang/rust`** *(2.5 GHz)* | **138.1 / 143.1 ms** *(10.7 MiB)* | 226.9 ms *(13.5 MiB)* | 315.8 ms *(106.8 MiB)* | 638.3 ms *(94.5 MiB)* | **1.59×** / **2.21×** / **4.46×** |
| 13 | **`elastic/elasticsearch`** *(2.5 GHz)* | **163.5 / 166.0 ms** *(10.7 MiB)* | 340.6 ms *(11.9 MiB)* | 537.5 ms *(121.8 MiB)* | 912.9 ms *(60.5 MiB)* | **2.05×** / **3.24×** / **5.50×** |
| 14 | **`torvalds/linux`** | **233.5 / 235.8 ms** *(13.3 MiB)* | 419.8 ms *(14.7 MiB)* | 823.9 ms *(258.0 MiB)* | 1.076 s *(170.0 MiB)* | **1.78×** / **3.49×** / **4.56×** |
| 15 | **`oven-sh/bun`** | **136.2 / 138.6 ms** *(18.6 MiB)* | 220.5 ms *(21.1 MiB)* | 597.8 ms *(123.9 MiB)* | 711.7 ms *(95.7 MiB)* | **1.59×** / **4.31×** / **5.13×** |
| 16 | **`llvm/llvm-project`** | **363.1 / 417.1 ms** *(15.3 MiB)* | 683.9 ms *(19.7 MiB)* | 1.842 s *(187.5 MiB)* | 1.380 s *(183.2 MiB)* | **1.64×** / **4.42×** / **3.31×** |

**Linux 8-vCPU headline**: `ocloc 2.1.0` sweeps **16 / 16 repositories** — median **3.23× faster than `scc`** (up to **7.72×**), median **4.35× faster than `tokei`** (up to **15.91×**), and **10.0–18.6 MiB Peak RSS** across the entire suite (**12×–19× less RAM** than `scc`/`tokei` at scale).

---

## 3. Linux x86_64 (2-vCPU / 4 GiB CI Runners) — 8-Repository Suite

*GitHub Actions–sized 2-vCPU / 4 GiB VMs (5 interleaved rotated warm-cache rounds).*

| Repository | `ocloc 2.1.0` min / med *(RSS)* | `ocloc 2.0.0` med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | Speedup vs `scc` / `tokei` |
|---|---|---|---|---|---|
| **`BurntSushi/ripgrep`** | **7.2 / 7.8 ms** *(6.8 MiB)* | 11.2 ms *(6.4 MiB)* | 20.4 ms *(19.5 MiB)* | 16.1 ms *(6.5 MiB)* | **2.62×** / **2.06×** |
| **`astral-sh/ruff`** | **114.8 / 118.4 ms** *(7.6 MiB)* | 228.7 ms *(7.4 MiB)* | 261.9 ms *(48.6 MiB)* | 384.9 ms *(25.4 MiB)* | **2.21×** / **3.25×** |
| **`pingdotgg/t3code`** | **163.9 / 172.3 ms** *(7.6 MiB)* | 309.2 ms *(7.6 MiB)* | 1.493 s *(82.6 MiB)* | 860.8 ms *(23.7 MiB)* | **8.67×** / **5.00×** |
| **`microsoft/vscode`** | **345.4 / 391.1 ms** *(8.3 MiB)* | 1.189 s *(8.5 MiB)* | 1.094 s *(66.2 MiB)* | 3.864 s *(32.0 MiB)* | **2.80×** / **9.88×** |
| **`microsoft/TypeScript`** | **211.3 / 218.6 ms** *(7.9 MiB)* | 332.4 ms *(22.4 MiB)* | 699.6 ms *(97.6 MiB)* | 1.665 s *(43.5 MiB)* | **3.20×** / **7.62×** |
| **`rust-lang/rust`** | **255.8 / 265.8 ms** *(7.9 MiB)* | 431.8 ms *(8.7 MiB)* | 714.4 ms *(86.6 MiB)* | 847.0 ms *(64.8 MiB)* | **2.69×** / **3.19×** |
| **`torvalds/linux`** | **871.4 / 907.4 ms** *(8.5 MiB)* | 1.707 s *(8.8 MiB)* | 3.228 s *(162.7 MiB)* | 3.842 s *(102.5 MiB)* | **3.56×** / **4.23×** |
| **`llvm/llvm-project`** | **1.210 / 1.515 s** *(8.9 MiB)* | 2.734 s *(11.1 MiB)* | 8.131 s *(159.1 MiB)* | 3.688 s *(143.2 MiB)* | **5.37×** / **2.43×** |

**2-vCPU CI headline**: **8 / 8 sweep**, staying **≤ 8.9 MiB Peak RSS** on every single repository (including `llvm-project` and `torvalds/linux` — **18×–19× less RAM than `scc`**).

---

## 4. Git Diff, Large-File Streaming & Token Throughput

*Recorded on Apple M1 Pro (`--release`, fat LTO, stripped).*

| Workload | `ocloc` | Reference |
|---|---:|---:|
| 500-file Git diff (100A / 200M / 100D / 100R exact) | **20.8 ms** *(16.2 MiB)* | `git diff --numstat -M`: 67.9 ms (**3.26× faster**) |
| 500-file Git diff (100A / 200M / 100D / 100R edited) | **29.2 ms** *(23.8 MiB)* | `git diff --numstat -M`: 163.6 ms (**5.60× faster**) |
| 20 × 5 MB source files (100 MB, 4.03M lines) | **24.7 ms** *(**4.05 GB/s**, 7.4 MiB)* | `ocloc v0.5.1`: 72.1 ms *(17.5 MiB)* |
| 50 MB single-line minified JS | **45.8 ms** *(**3.77 MiB**)* | `ocloc v0.5.1`: 105.3 MiB RSS (**−96.4% RAM**) |
| Token estimation (`cpython`, 26.9M tokens) | **162 ms** *(~166M tok/s)* | — |
| Token estimation (`elasticsearch`, 103.6M tokens) | **1.29 s** *(~80M tok/s)* | — |
| `cloc 2.12` reference (`ripgrep` / `cpython` / `elasticsearch`) | **13.5 ms** / **66.7 ms** / **166 ms (Linux)** | `cloc 2.12`: 1.50 s / 10.6 s / 110.9 s (**110×–668× faster**) |

---

## 5. Why v2.1.0 Is So Much Faster (Architecture Summary)

1. **Stat-validated Git packfile reads on macOS (`ocloc_git::blobs`)**: On macOS APFS, `open()` costs ~20 µs and serializes in the kernel across threads. For unmodified tracked files (verified by the same `lstat` cache behind `git status` plus strict `.gitattributes`/config/`refs/replace`/reftable/racy-git/permission guards), `ocloc` reads the blob via `pread` straight out of `.git/objects/pack` — eliminating 40K–192K per-file `open()` syscalls while keeping 100% full content detection (even on unknown extensions). Default on macOS only (`OCLOC_GIT_OBJECTS=0|1` overrides); on Linux, warm page-cache `openat`+`read` beats zlib inflation.
2. **Bounded inline work-stealing & `openat` sibling cache (`src/engine/scan.rs`)**: Once ~16 files/worker are queued, enumerating threads scan overflow files inline (cutting `TypeScript` RSS from 35.5 → 20.5 MiB on macOS and 25.4 → 10.6 MiB on Linux), reusing a cached parent directory descriptor via `openat` while budgeting both pack FDs and worker FDs against `RLIMIT_NOFILE`.
3. **Pure `ocloc-core` detection, classification & SIMD lexer fast paths**: Allocation-free `PathProbe`, ~61 ns unknown-extension content rejection, top-down `DirClassFlags`, single-pass O(1) minification, byte-LUT openers, lower-trigger SIMD raw-string/template scanning, and inline `Marker::matches`.

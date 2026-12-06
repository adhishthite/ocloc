# ocloc v2.0.0 — Full Benchmark Baselines

All benchmarks below were recorded on **`ocloc 2.0.0`** (`--release`, fat LTO, stripped) against **`scc 4.1.0`**, **`tokei 15.0.0`**, and **`cloc 2.12`** (where noted) to establish a transparent, reproducible baseline — including repositories where `ocloc` wins and repositories where `scc` or `tokei` currently lead.

## Environment & Methodology

- **Hardware**: Apple M1 Pro (8 cores, 32 GiB RAM, macOS arm64)
- **Execution**: Strictly serial (zero concurrent builds, tests, or background agents), warm filesystem cache (full serial warmup pass across all tools before timing)
- **Ordering**: 5 interleaved rounds per repository with rotated tool execution order each round to eliminate ordering bias
- **Memory**: Peak RSS reported via `/usr/bin/time -l` (`maximum resident set size`, median across 5 rounds)
- **Commands**: `ocloc <dir>`, `ocloc <dir> --all`, `scc <dir>`, `tokei <dir>`

---

## 1. Extended 14-Repository Best-of-5 Suite (v2.0.0)

*Recorded 2026-12-06 on fresh `--depth 1` clones (one repository cloned, benchmarked, and cleaned up at a time).*

| # | Repository | Commit | Files | `ocloc` min / med *(RSS)* | `ocloc --all` min / med *(RSS)* | `scc 4.1.0` min / med *(RSS)* | `tokei 15.0.0` min / med *(RSS)* | Median Speed Winner |
|---:|---|---|---:|---|---|---|---|---|
| 1 | **`laravel/framework`** | `3d734d9102` | 3,324 | **75 ms** / **79 ms** *(9.9 MiB)* | **73 ms** / 83 ms *(9.9 MiB)* | 91 ms / 103 ms *(41.4 MiB)* | 136 ms / 175 ms *(11.3 MiB)* | **`ocloc`** |
| 2 | **`zed-industries/zed`** | `ce8287d2db` | 3,867 | **83 ms** / **83 ms** *(13.6 MiB)* | **81 ms** / 85 ms *(13.6 MiB)* | 100 ms / 102 ms *(48.0 MiB)* | 136 ms / 142 ms *(22.4 MiB)* | **`ocloc`** |
| 3 | **`astral-sh/ruff`** | `15c0c8fb2a` | 6,800 | 152 ms / 155 ms *(12.6 MiB)* | 150 ms / 155 ms *(12.7 MiB)* | **138 ms** / **140 ms** *(65.7 MiB)* | 183 ms / 193 ms *(57.2 MiB)* | `scc` *(−15 ms)* |
| 4 | **`pingdotgg/t3code`** | `56ac8dcc4a` | 9,747 | 167 ms / 170 ms *(14.1 MiB)* | **165 ms** / **168 ms** *(13.9 MiB)* | 808 ms / 822 ms *(107.4 MiB)* | 270 ms / 296 ms *(41.6 MiB)* | **`ocloc`** *(4.9× > scc)* |
| 5 | **`microsoft/vscode`** | `971ad2a68a` | 20,745 | **460 ms** / **465 ms** *(16.8 MiB)* | 472 ms / 480 ms *(17.2 MiB)* | 510 ms / 528 ms *(94.9 MiB)* | 829 ms / 848 ms *(61.9 MiB)* | **`ocloc`** *(1.8× > tokei)* |
| 6 | **`tensorflow/tensorflow`** | `52899802e8` | 27,504 | 784 ms / 839 ms *(16.5 MiB)* | 852 ms / 1.193 s *(16.0 MiB)* | **681 ms** / **734 ms** *(83.6 MiB)* | 700 ms / 764 ms *(41.2 MiB)* | `scc` *(−105 ms)* |
| 7 | **`kubernetes/kubernetes`** | `1f1544a35c` | 28,048 | 787 ms / 851 ms *(16.3 MiB)* | **759 ms** / 831 ms *(16.1 MiB)* | 791 ms / **828 ms** *(87.3 MiB)* | 888 ms / 1.174 s *(67.5 MiB)* | `scc` med / **`ocloc`** min *(3 ms tie)* |
| 8 | **`vercel/next.js`** | `ca9ff35a68` | 32,358 | **1.085 s** / **1.201 s** *(13.7 MiB)* | 1.160 s / 1.238 s *(13.6 MiB)* | 1.136 s / 1.388 s *(87.5 MiB)* | 1.414 s / 1.445 s *(40.6 MiB)* | **`ocloc`** |
| 9 | **`microsoft/TypeScript`** | `7141cc0b49` | 42,118 | 1.818 s / 1.847 s *(38.9 MiB)* | 1.919 s / 2.163 s *(39.8 MiB)* | **1.007 s** / **1.103 s** *(123.0 MiB)* | 1.731 s / 1.766 s *(70.8 MiB)* | `scc` *(−744 ms)* |
| 10 | **`rust-lang/rust`** | `50d1ab1707` | 44,547 | 1.736 s / 1.842 s *(14.6 MiB)* | 1.886 s / 2.069 s *(14.5 MiB)* | **1.258 s** / 1.351 s *(119.8 MiB)* | 1.261 s / **1.304 s** *(109.8 MiB)* | `tokei` / `scc` *(−538 ms)* |
| 11 | **`elastic/elasticsearch`** | `76387515b1` | ~53,800 | 1.695 s / **1.748 s** *(14.5 MiB)* | 1.828 s / 1.882 s *(14.0 MiB)* | **1.677 s** / 1.753 s *(124.6 MiB)* | 1.813 s / 1.862 s *(100.7 MiB)* | **`ocloc`** med / `scc` min *(tie)* |
| 12 | **`torvalds/linux`** | `d14d00a5fe` | 85,257 | **2.756 s** / 2.938 s *(19.2 MiB)* | 2.846 s / **2.894 s** *(19.2 MiB)* | 2.993 s / 3.084 s *(269.2 MiB)* | 2.999 s / 3.252 s *(629.6 MiB)* | **`ocloc`** *(32.8× < tokei RAM)* |
| 13 | **`oven-sh/bun`** | `170fef3b6c` | 95,913 | 3.493 s / 3.637 s *(25.7 MiB)* | 3.535 s / 3.733 s *(26.4 MiB)* | **3.487 s** / **3.527 s** *(135.5 MiB)* | 3.594 s / 3.620 s *(110.2 MiB)* | `scc` *(6 ms min / 110 ms med)* |
| 14 | **`llvm/llvm-project`** | `66257f0ded` | 169,600 | 6.225 s / 6.429 s *(25.6 MiB)* | 6.313 s / 6.542 s *(24.3 MiB)* | **5.765 s** / 5.881 s *(212.9 MiB)* | 5.817 s / **5.880 s** *(233.9 MiB)* | `tokei` / `scc` *(−549 ms / −9%)* |

---

## 2. Core 3-Repository Suite (Including `cloc 2.12`)

*Recorded on quiet machine during v2.0.0 release verification.*

| Repository | Commit | Scale | `ocloc` (default) | `ocloc --all` | `tokei 15.0.0` | `scc 4.1.0` | `cloc 2.12` |
|---|---|---|---:|---:|---:|---:|---:|
| **`BurntSushi/ripgrep`** | `3e85c6c148` | 178 files · 76K lines | **11.2 ms** *(8.4 MiB)* | **11.2 ms** *(8.3 MiB)* | 14.4 ms *(7.5 MiB)* | 16.0 ms *(26.2 MiB)* | 1,495 ms *(35.9 MiB)* |
| **`python/cpython`** | `c76d734c1d` | 5.3K files · 3.13M lines | **97.1 ms** *(19.4 MiB)* | **92.6 ms** *(19.0 MiB)* | 202.1 ms *(24.4 MiB)* | 118.4 ms *(54.7 MiB)* | 10,610 ms *(96.8 MiB)* |
| **`elastic/elasticsearch`** | `be75010224` | 53.8K files · 9.64M lines | **1.29 s** *(13.8 MiB)* | **1.33 s** *(14.5 MiB)* | 1.61 s *(94.1 MiB)* | **1.24 s** *(110.6 MiB)* | 110.9 s *(308.5 MiB)* |

---

## 3. Git Diff, Large-File Streaming & Token Throughput

| Workload | `ocloc 2.0.0` | Reference |
|---|---:|---:|
| 500-file Git diff (100A / 200M / 100D / 100R exact) | **20.8 ms** *(16.2 MiB)* | `git diff --numstat -M`: 67.9 ms (**3.26× faster**) |
| 500-file Git diff (100A / 200M / 100D / 100R edited) | **29.2 ms** *(23.8 MiB)* | `git diff --numstat -M`: 163.6 ms (**5.60× faster**) |
| 20 × 5 MB source files (100 MB, 4.03M lines) | **24.7 ms** *(**4.05 GB/s**, 7.4 MiB)* | `ocloc v0.5.1`: 72.1 ms *(17.5 MiB)* |
| 50 MB single-line minified JS | **45.8 ms** *(**3.77 MiB**)* | `ocloc v0.5.1`: 105.3 MiB RSS (**−96.4% RAM**) |
| Token estimation (`cpython`, 26.9M tokens) | **162 ms** *(~166M tok/s)* | — |
| Token estimation (`elasticsearch`, 103.6M tokens) | **1.29 s** *(~80M tok/s)* | — |

---

## 4. Known v2.0.0 Performance Signal (Open Optimization Targets)

Across all 16 repositories:
- **`ocloc` leads on Peak RSS on 15 of 16 repositories**, staying under **26 MiB** even on 169.6K-file `llvm-project` (8.3×–9.1× lower RAM) and **19.2 MiB** on 85.3K-file `torvalds/linux` (14× less than `scc`, **32.8× less than `tokei`**).
- **`ocloc` wins or ties on speed across 10 of 16 repositories**, including `torvalds/linux`, `elastic/elasticsearch`, `vercel/next.js`, `kubernetes/kubernetes`, `microsoft/vscode`, `pingdotgg/t3code` (4.9× faster than `scc`), `python/cpython`, `zed-industries/zed`, `laravel/framework`, and `BurntSushi/ripgrep`.
- **Where v2.0.0 trails (`microsoft/TypeScript`, `rust-lang/rust`, `llvm/llvm-project`, `tensorflow/tensorflow`, `oven-sh/bun`, `astral-sh/ruff`)**: all six are dominated by tens of thousands of tiny compiler test fixtures, unknown-extension baseline files (`.stderr`, `.stdout`, `.types`, `.symbols`, `.errors.txt`), or ambiguous extensions (`.ts`, `.h`). Closing this gap without regressing Peak RSS or lexical accuracy is the primary v2.1 performance target.

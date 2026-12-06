# ocloc — Dual-Platform Benchmarks

Full head-to-head benchmarks of **`ocloc`** against **`scc 4.1.0`**, **`tokei 15.0.0`**, and **`cloc 2.12`** across **35 real-world repository runs** on **Linux x86_64 (8-vCPU and 2-vCPU CI runners)** and **macOS arm64 (Apple M1 Pro)**.

**Headline result:** `ocloc` wins all **35 real-world repository runs across 16 repositories** on wall-clock speed while using **up to 19×–23× less peak memory** at scale (**≤ 8.9 MiB** across all 8 CI runs).

## Environment & Methodology

- **Tested binaries**: `ocloc 2.1.0` (`--release`, fat LTO, stripped), `scc 4.1.0`, `tokei 15.0.0`, `cloc 2.12` (where noted).
- **Linux x86_64**: Isolated Linux VMs — **8-vCPU / 16 GiB** and **2-vCPU / 4 GiB CI-sized** runners (Intel Xeon 2.50–2.90 GHz, XFS), warm page cache, 5 interleaved rounds with rotated tool order per round, Peak RSS via `/usr/bin/time -v`.
- **macOS arm64**: Apple M1 Pro (8 cores, 32 GiB RAM, APFS), strictly serial (zero concurrent builds, tests, or background agents), warm filesystem cache, 5 interleaved rotated rounds per repo, Peak RSS via `/usr/bin/time -l` (`maximum resident set size`, median across 5 rounds).
- **Commands**: `ocloc <dir>`, `scc <dir>`, `tokei <dir>` using each tool's default settings (`ocloc` uses stat-validated read-only Git pack reads on macOS and `openat` filesystem reads on Linux; both paths produce 100% bit-identical JSON output across all tested repositories).
- **Line-count parity**: `ocloc --all` totals match `scc` within **0.05%–0.06%** on `cpython` and `elasticsearch`, while default mode separates generated, vendored, and minified noise into a visible footer.

---

## 1. Linux x86_64 (8-vCPU / 16 GiB) — 16-Repository Suite

**Median across all 16 repos:** **3.23× faster & 6.8× less RAM than `scc`** · **4.35× faster & 3.8× less RAM than `tokei`** *(16 / 16 sweep)*

*Recorded on fresh `--depth 1` clones, 5 interleaved rotated warm-cache rounds on the same VM per repo (repos 12–13 on 2.5 GHz VMs).*

| # | Repository | `ocloc` min / med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | vs `scc` *(Speed · RAM)* | vs `tokei` *(Speed · RAM)* |
|---:|---|---|---|---|---|---|
| 1 | **`BurntSushi/ripgrep`** | **5.1 / 5.4 ms** *(8.0 MiB)* | 10.9 ms *(22.6 MiB)* | 9.0 ms *(7.3 MiB)* | **2.02×** · **2.8× less RAM** | **1.67×** · +0.7 MiB |
| 2 | **`laravel/framework`** | **10.4 / 11.1 ms** *(8.9 MiB)* | 26.1 ms *(39.5 MiB)* | 46.2 ms *(10.1 MiB)* | **2.35×** · **4.4× less RAM** | **4.16×** · **1.1× less RAM** |
| 3 | **`zed-industries/zed`** | **19.2 / 19.6 ms** *(10.6 MiB)* | 60.1 ms *(44.6 MiB)* | 72.9 ms *(18.8 MiB)* | **3.07×** · **4.2× less RAM** | **3.72×** · **1.8× less RAM** |
| 4 | **`python/cpython`** | **29.2 / 31.8 ms** *(14.9 MiB)* | 79.7 ms *(50.8 MiB)* | 132.6 ms *(20.3 MiB)* | **2.51×** · **3.4× less RAM** | **4.17×** · **1.4× less RAM** |
| 5 | **`astral-sh/ruff`** | **23.4 / 24.5 ms** *(10.0 MiB)* | 56.5 ms *(65.7 MiB)* | 85.5 ms *(38.4 MiB)* | **2.31×** · **6.6× less RAM** | **3.49×** · **3.8× less RAM** |
| 6 | **`pingdotgg/t3code`** | **31.6 / 33.6 ms** *(11.0 MiB)* | 259.4 ms *(98.5 MiB)* | 166.0 ms *(30.9 MiB)* | **7.72×** · **9.0× less RAM** | **4.94×** · **2.8× less RAM** |
| 7 | **`microsoft/vscode`** | **60.0 / 61.6 ms** *(11.8 MiB)* | 209.2 ms *(81.3 MiB)* | 501.2 ms *(44.1 MiB)* | **3.40×** · **6.9× less RAM** | **8.14×** · **3.7× less RAM** |
| 8 | **`tensorflow/tensorflow`** | **70.4 / 73.4 ms** *(11.1 MiB)* | 300.1 ms *(78.6 MiB)* | 311.3 ms *(36.4 MiB)* | **4.09×** · **7.1× less RAM** | **4.24×** · **3.3× less RAM** |
| 9 | **`kubernetes/kubernetes`** | **59.7 / 59.8 ms** *(12.1 MiB)* | 192.5 ms *(76.6 MiB)* | 277.9 ms *(52.0 MiB)* | **3.22×** · **6.3× less RAM** | **4.65×** · **4.3× less RAM** |
| 10 | **`vercel/next.js`** | **67.7 / 68.7 ms** *(11.8 MiB)* | 159.3 ms *(75.3 MiB)* | 263.9 ms *(34.8 MiB)* | **2.32×** · **6.4× less RAM** | **3.84×** · **2.9× less RAM** |
| 11 | **`microsoft/TypeScript`** | **72.8 / 75.3 ms** *(10.6 MiB)* | 408.0 ms *(120.4 MiB)* | 1.198 s *(55.7 MiB)* | **5.42×** · **11.4× less RAM** | **15.91×** · **5.3× less RAM** |
| 12 | **`rust-lang/rust`** *(2.5 GHz)* | **138.1 / 143.1 ms** *(10.7 MiB)* | 315.8 ms *(106.8 MiB)* | 638.3 ms *(94.5 MiB)* | **2.21×** · **10.0× less RAM** | **4.46×** · **8.9× less RAM** |
| 13 | **`elastic/elasticsearch`** *(2.5 GHz)* | **163.5 / 166.0 ms** *(10.7 MiB)* | 537.5 ms *(121.8 MiB)* | 912.9 ms *(60.5 MiB)* | **3.24×** · **11.3× less RAM** | **5.50×** · **5.6× less RAM** |
| 14 | **`torvalds/linux`** | **233.5 / 235.8 ms** *(13.3 MiB)* | 823.9 ms *(258.0 MiB)* | 1.076 s *(170.0 MiB)* | **3.49×** · **19.4× less RAM** | **4.56×** · **12.8× less RAM** |
| 15 | **`oven-sh/bun`** | **136.2 / 138.6 ms** *(18.6 MiB)* | 597.8 ms *(123.9 MiB)* | 711.7 ms *(95.7 MiB)* | **4.31×** · **6.7× less RAM** | **5.13×** · **5.1× less RAM** |
| 16 | **`llvm/llvm-project`** | **363.1 / 417.1 ms** *(15.3 MiB)* | 1.842 s *(187.5 MiB)* | 1.380 s *(183.2 MiB)* | **4.42×** · **12.3× less RAM** | **3.31×** · **12.0× less RAM** |

---

## 2. Linux x86_64 (2-vCPU / 4 GiB CI Runners) — 8-Repository Suite

**Median across all 8 repos:** **3.00× faster & 10.9× less RAM than `scc`** · **3.74× faster & 4.7× less RAM than `tokei`** *(8 / 8 sweep · Peak RSS ≤ 8.9 MiB across all 8 CI runs)*

*GitHub Actions–sized 2-vCPU / 4 GiB VMs, 5 interleaved rotated warm-cache rounds per repo.*

| Repository | `ocloc` min / med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | vs `scc` *(Speed · RAM)* | vs `tokei` *(Speed · RAM)* |
|---|---|---|---|---|---|
| **`BurntSushi/ripgrep`** | **7.2 / 7.8 ms** *(6.8 MiB)* | 20.4 ms *(19.5 MiB)* | 16.1 ms *(6.5 MiB)* | **2.62×** · **2.9× less RAM** | **2.06×** · +0.3 MiB |
| **`astral-sh/ruff`** | **114.8 / 118.4 ms** *(7.6 MiB)* | 261.9 ms *(48.6 MiB)* | 384.9 ms *(25.4 MiB)* | **2.21×** · **6.4× less RAM** | **3.25×** · **3.3× less RAM** |
| **`pingdotgg/t3code`** | **163.9 / 172.3 ms** *(7.6 MiB)* | 1.493 s *(82.6 MiB)* | 860.8 ms *(23.7 MiB)* | **8.67×** · **10.9× less RAM** | **5.00×** · **3.1× less RAM** |
| **`microsoft/vscode`** | **345.4 / 391.1 ms** *(8.3 MiB)* | 1.094 s *(66.2 MiB)* | 3.864 s *(32.0 MiB)* | **2.80×** · **8.0× less RAM** | **9.88×** · **3.8× less RAM** |
| **`microsoft/TypeScript`** | **211.3 / 218.6 ms** *(7.9 MiB)* | 699.6 ms *(97.6 MiB)* | 1.665 s *(43.5 MiB)* | **3.20×** · **12.3× less RAM** | **7.62×** · **5.5× less RAM** |
| **`rust-lang/rust`** | **255.8 / 265.8 ms** *(7.9 MiB)* | 714.4 ms *(86.6 MiB)* | 847.0 ms *(64.8 MiB)* | **2.69×** · **11.0× less RAM** | **3.19×** · **8.2× less RAM** |
| **`torvalds/linux`** | **871.4 / 907.4 ms** *(8.5 MiB)* | 3.228 s *(162.7 MiB)* | 3.842 s *(102.5 MiB)* | **3.56×** · **19.1× less RAM** | **4.23×** · **12.0× less RAM** |
| **`llvm/llvm-project`** | **1.210 / 1.515 s** *(8.9 MiB)* | 8.131 s *(159.1 MiB)* | 3.688 s *(143.2 MiB)* | **5.37×** · **17.9× less RAM** | **2.43×** · **16.1× less RAM** |

---

## 3. macOS arm64 (Apple M1 Pro, APFS) — 11-Repository Suite

**Range across all 11 repos:** **1.30×–6.75× faster & 2.4×–9.7× less RAM than `scc`** · **1.19×–5.71× faster & up to 22.9× less RAM than `tokei`** *(11 / 11 sweep)*

*Recorded on fresh `--depth 1` clones, 5 interleaved rotated warm-cache rounds per repo (one clone timed and deleted at a time).*

| # | Repository | Commit | Files | `ocloc` min / med *(RSS)* | `scc 4.1.0` med *(RSS)* | `tokei 15.0.0` med *(RSS)* | vs `scc` *(Speed · RAM)* | vs `tokei` *(Speed · RAM)* |
|---:|---|---|---:|---|---|---|---|---|
| 1 | **`BurntSushi/ripgrep`** | `3e85c6c148` | 178 | **13.1 / 13.5 ms** *(10.2 MiB)* | 17.6 ms *(25.6 MiB)* | 16.0 ms *(7.5 MiB)* | **1.30×** · **2.5× less RAM** | **1.19×** · +2.7 MiB |
| 2 | **`laravel/framework`** | `3d734d9102` | 3,324 | **31.4 / 32.0 ms** *(12.1 MiB)* | 60.1 ms *(41.3 MiB)* | 85.2 ms *(10.5 MiB)* | **1.88×** · **3.4× less RAM** | **2.66×** · +1.6 MiB |
| 3 | **`zed-industries/zed`** | `344bcda06a` | 3,866 | **50.3 / 51.2 ms** *(15.7 MiB)* | 91.4 ms *(47.6 MiB)* | 124.9 ms *(22.4 MiB)* | **1.79×** · **3.0× less RAM** | **2.44×** · **1.4× less RAM** |
| 4 | **`python/cpython`** | `c76d734c1d` | 5,281 | **66.0 / 66.7 ms** *(22.3 MiB)* | 105.7 ms *(53.4 MiB)* | 178.1 ms *(21.3 MiB)* | **1.58×** · **2.4× less RAM** | **2.67×** · +1.0 MiB |
| 5 | **`astral-sh/ruff`** | `15c0c8fb2a` | 6,800 | **71.0 / 71.8 ms** *(15.5 MiB)* | 120.7 ms *(67.5 MiB)* | 169.4 ms *(56.5 MiB)* | **1.68×** · **4.4× less RAM** | **2.36×** · **3.6× less RAM** |
| 6 | **`pingdotgg/t3code`** | `840467d1e6` | 9,799 | **92.6 / 94.8 ms** *(19.0 MiB)* | 639.6 ms *(105.8 MiB)* | 275.7 ms *(42.6 MiB)* | **6.75×** · **5.6× less RAM** | **2.91×** · **2.2× less RAM** |
| 7 | **`tensorflow/tensorflow`** | `8c654095` | 27,504 | **281 / 285 ms** *(20.3 MiB)* | 540 ms *(83.7 MiB)* | 613 ms *(36.0 MiB)* | **1.89×** · **4.1× less RAM** | **2.15×** · **1.8× less RAM** |
| 8 | **`microsoft/TypeScript`** | `7141cc0b4` | 42,118 | **269 / 272 ms** *(20.5 MiB)* | 795 ms *(116.3 MiB)* | 1.552 s *(61.7 MiB)* | **2.92×** · **5.7× less RAM** | **5.71×** · **3.0× less RAM** |
| 9 | **`rust-lang/rust`** | `ef8773cab` | 44,547 | **288 / 289 ms** *(18.4 MiB)* | 902 ms *(108.6 MiB)* | 1.012 s *(101.2 MiB)* | **3.12×** · **5.9× less RAM** | **3.50×** · **5.5× less RAM** |
| 10 | **`torvalds/linux`** | `d14d00a5f` | 85,257 | **682 / 698 ms** *(27.1 MiB)* | 2.134 s *(264.0 MiB)* | 2.424 s *(620.4 MiB)* | **3.06×** · **9.7× less RAM** | **3.47×** · **22.9× less RAM** |
| 11 | **`llvm/llvm-project`** | `318cddb33` | 169,605 | **1.198 / 1.204 s** *(39.7 MiB)* | 4.234 s *(208.4 MiB)* | 4.395 s *(202.9 MiB)* | **3.52×** · **5.2× less RAM** | **3.65×** · **5.1× less RAM** |

---

## 4. Git Diff, Large-File Streaming & Token Throughput

*Recorded on Apple M1 Pro (`--release`, fat LTO, stripped).*

| Workload | `ocloc` | Reference |
|---|---:|---:|
| 500-file Git diff (100A / 200M / 100D / 100R exact) | **20.8 ms** *(16.2 MiB)* | `git diff --numstat -M`: 67.9 ms (**3.26× faster**) |
| 500-file Git diff (100A / 200M / 100D / 100R edited) | **29.2 ms** *(23.8 MiB)* | `git diff --numstat -M`: 163.6 ms (**5.60× faster**) |
| 20 × 5 MB source files (100 MB, 4.03M lines) | **24.7 ms** *(**4.05 GB/s**, 7.4 MiB)* | Pure SIMD + reusable worker buffer |
| 50 MB single-line minified JS | **45.8 ms** *(**3.77 MiB**)* | 64 KiB `StreamingScanner` (O(1) RAM) |
| Token estimation (`cpython`, 26.9M tokens) | **162 ms** *(~166M tok/s)* | Single-pass estimator |
| Token estimation (`elasticsearch`, 103.6M tokens) | **1.29 s** *(~80M tok/s)* | Single-pass estimator |
| `cloc 2.12` reference (`ripgrep` / `cpython` on Apple M1 Pro; `elasticsearch` with `cloc` on M1 Pro vs `ocloc` on Linux 8-vCPU) | **13.5 ms** / **66.7 ms** / **166 ms (Linux)** | `cloc 2.12`: 1.50 s / 10.6 s / 110.9 s (**110×–668× faster**) |

---

## 5. How It Achieves This Envelope

1. **Compile-time language registry & 3-tier SIMD scanner (`ocloc-core`)**: All 196 languages compile at build time (`build.rs`) into static `.rodata` PHF tables and exact 8-bit nibble-LUT SIMD matchers (32-byte unrolled NEON `vqtbl1q_u8` + x86_64 AVX2/SSSE3 `pshufb`). Zero runtime TOML/JSON parsing (~3–4 ms cold launch), allocation-free `PathProbe`, cached per-directory `DirClassFlags`, and single-pass minification checks.
2. **Bounded inline work-stealing, `openat` sibling cache & O(1) streaming (`src/engine/scan.rs`)**: Once ~16 files per worker are queued, enumerating threads scan overflow files inline instead of buffering wide directories in RAM, reusing a cached directory descriptor via `openat` while budgeting open descriptors against `RLIMIT_NOFILE`. Files ≤ 1 MiB reuse a worker buffer; files > 1 MiB switch automatically to a 64 KiB `StreamingScanner`.
3. **Stat-validated read-only Git packfile reads on macOS (`ocloc_git::blobs`)**: On macOS APFS, per-file `open()` costs ~20 µs and serializes in the kernel across threads. For unmodified tracked files (verified by the same `lstat` cache behind `git status` plus strict `.gitattributes`/config/`refs/replace`/reftable/racy-git/permission guards), `ocloc` reads the blob via `pread` straight out of `.git/objects/pack` — eliminating 40K–192K `open()` syscalls while preserving full content detection and exact byte-for-byte parity. Default on macOS only (`OCLOC_GIT_OBJECTS=0|1` overrides); on Linux, warm page-cache `openat`+`read` beats zlib inflation.

# ocloc — Launch & PR Kit

Positioning: **Measure any codebase in milliseconds.** Ground-up product launch built on verifiable receipts: **faster than `scc` and `tokei` in 35 of 35 real-world benchmark runs** across Linux x86_64 and macOS arm64, **up to 19×–23× less peak RAM** (**≤ 8.9 MiB** on 2-vCPU CI runners), **3.3×–5.6× faster than `git diff --numstat -M`** with CI exit-code gates, and **100M+ tokens/sec** LLM context budgeting — all in one pure-Rust binary with zero C or OpenSSL dependencies.

Tone rule across every channel: **precise, confident, backed by receipts**. Never use empty superlatives (*"revolutionary"*, *"game-changer"*, *"unmistakably #1"*), always attach the platform qualifier to every benchmark number, and state trade-offs upfront.

---

## Pre-Flight Checklist (Before Posting Anywhere)

- [x] GitHub repo description, homepage, and topics updated
- [x] GitHub Releases live with prebuilt binaries for macOS (`arm64`, `x86_64`), Linux (`x86_64`, `arm64`), and Windows (`x86_64`) + `SHA256SUMS.txt`
- [x] `crates.io` packages live (`ocloc`, `ocloc-core`, `ocloc-git`) with `[package.metadata.binstall]`
- [x] Light + dark precision-instrument assets generated in `assets/` (`social-preview.png`, `benchmarks.png`, `benchmarks-dark.png`, `demo-showcase.png`, `demo-showcase-dark.png`)
- [ ] **Manual 10-second step**: Upload `assets/social-preview.png` (`1280×640`) at **GitHub Repo → Settings → General → Social preview → Edit → Upload an image**
- [ ] Push updated README + `assets/` + `documentation/` to `main` so light/dark `<picture>` graphics render live on GitHub
- [ ] Smoke-test install on a clean shell: `brew tap adhishthite/ocloc && brew install ocloc` and `cargo install ocloc`

---

## Recommended Launch Rollout Schedule

Spreading posts over 4–5 days avoids cross-posting fatigue and lets early GitHub stars + feedback sharpen later posts:

| Day | Channel | Asset to Attach | Best Timing (US / EU overlap) |
|---|---|---|---|
| **Day 1 (Tue/Wed)** | **Show HN** + **X / Bluesky** thread | `social-preview.png` + `benchmarks.png` | 13:30–15:00 UTC (9:30–11:00 AM ET) |
| **Day 2 (Wed/Thu)** | **`r/rust`** (architecture focus) + **`r/commandline`** (workflow focus) | `demo-showcase.png` (`r/commandline`), text post (`r/rust`) | 14:00–16:00 UTC |
| **Day 3 (Thu/Fri)** | **Long-form blog post** (personal blog / Dev.to) + **Lobste.rs** + **LinkedIn** | `benchmarks.png` + `demo-showcase.png` | 13:00–15:00 UTC |
| **Day 4–5** | **This Week in Rust** PR + **`r/LocalLLaMA` / `r/ClaudeAI`** + `awesome-*` PRs | `demo-showcase.png` | Before Monday TWiR editorial freeze |

---

## 1. Hacker News — Show HN

**Submission URL:** `https://github.com/adhishthite/ocloc`

### Title Options (all under HN's 80-character limit, no superlatives)

1. *(Recommended — crisp, HN-native, 72 chars)*
   > `Show HN: ocloc – LOC, Git churn and LLM token budgets in one Rust binary`
2. *(Benchmark-anchored, 78 chars)*
   > `Show HN: ocloc – Pure-Rust LOC, Git churn, and LLM token CLI (35/35 vs scc/tokei)`
3. *(Problem-first, 77 chars)*
   > `Show HN: ocloc – Measure codebases, CI PR churn gates, and LLM token budgets`

### Author's First Comment (post immediately after submitting)

> Hi HN — I built `ocloc` ("oh-clock"), a pure-Rust CLI (3 crates: `ocloc-core`, `ocloc-git`, `ocloc`, zero C/OpenSSL dependencies) that measures lines of code across 196 languages, computes read-only Git PR churn and CI gates, and estimates LLM token budgets in one native binary.
>
> I built it because I kept stitching together three separate tools in every repo:
> 1. A LOC counter whose totals got swamped by `Cargo.lock`, `package-lock.json`, `vendor/`, protobuf outputs, and minified JS bundles.
> 2. Ad-hoc `git diff --numstat` scripts in CI that treat 400 lines of comments or lockfile churn the same as 400 lines of logic.
> 3. Manual guesswork to see which subdirectories or PR changes actually fit inside a 64K / 200K LLM context window.
>
> **Benchmarks & methodology (35 / 35 sweep across Linux and macOS)**
> Every run below is the median of 5 strictly serial, interleaved, rotated warm-cache rounds on fresh `--depth 1` clones (`ocloc 2.1.0` vs `scc 4.1.0` and `tokei 15.0.0`, Peak RSS via `/usr/bin/time`):
>
> - **Linux x86_64 (8-vCPU / 16 GiB, 16 repos):** 16 / 16 sweep — median **3.23× faster & 6.8× less RAM than `scc`**, **4.35× faster & 3.8× less RAM than `tokei`**. `torvalds/linux` (85.3K files) finishes in **235.8 ms / 13.3 MiB RAM** (vs `scc` 824 ms / 258 MiB, `tokei` 1.08 s / 170 MiB). `llvm/llvm-project` (169.6K files) finishes in **417.1 ms / 15.3 MiB** (vs `scc` 1.84 s / 188 MiB, `tokei` 1.38 s / 183 MiB). `microsoft/TypeScript` runs in **75.3 ms** (15.9× faster than `tokei`).
> - **Linux x86_64 (2-vCPU / 4 GiB CI runners, 8 repos):** 8 / 8 sweep — **Peak RSS ≤ 8.9 MiB on every single repo**, including `torvalds/linux` (**907 ms / 8.5 MiB**) and `llvm/llvm-project` (**1.52 s / 8.9 MiB** — 17.9× less RAM than `scc`).
> - **macOS arm64 (Apple M1 Pro, APFS, 11 repos):** 11 / 11 sweep — **1.30×–6.75× faster than `scc`**, **1.19×–5.71× faster than `tokei`**. `torvalds/linux` finishes in **698 ms / 27.1 MiB** (vs `tokei` 2.42 s / 620.4 MiB — 22.9× less RAM). `llvm/llvm-project` runs in **1.20 s / 39.7 MiB** (vs `scc` 4.23 s / 208 MiB).
> - **Git diff (Apple M1 Pro):** 500-file diffs (100A/200M/100D/100R edited renames) run in **29.2 ms** vs `git diff --numstat -M` **163.6 ms** (**5.60× faster**; **3.26×** on exact renames).
>
> **Honest notes upfront:**
> - On small macOS repos like `ripgrep` (178 files), the lead over `tokei` is modest (13.5 ms vs 16.0 ms, 1.19×) because process startup dominates.
> - By default `ocloc` separates `Generated`, `Vendored`, and `Minified` files into a visible footer instead of inflating totals. Pass `--all` to include them (totals match `scc` within 0.05%–0.06% on `cpython` and `elasticsearch`).
> - On macOS inside a Git work tree, unmodified tracked files are read via `pread` from `.git/objects/pack` (stat-validated like `git status`, plus strict `.gitattributes`/config/racy-git/permission guards) because per-file `open()` serializes in APFS (~20 µs/call). On Linux, `openat` + warm page cache beats zlib inflation, so pack reads are off by default (`OCLOC_GIT_OBJECTS=0|1` toggles it, and both paths produce bit-identical JSON).
>
> **How the scanner stays fast and under ~15 MiB RAM:**
> - `languages.toml` compiles at build time (`build.rs`) into static `.rodata` PHF tables and `const fn Syntax::build` SIMD nibble lookup tables (~3–4 ms cold launch).
> - 3-tier scanner: `memchr` for plain formats, prefix-skip for line-comment formats, and a byte-level state machine using 32-byte unrolled NEON (`vqtbl1q_u8`) / AVX2 & SSSE3 (`pshufb`) exact nibble-LUTs (`scanner/simd.rs` is the only file allowing `unsafe` in the workspace, differentially tested against scalar across all 196 languages).
> - Bounded inline work-stealing + Unix `openat` sibling descriptor cache (budgeted against `RLIMIT_NOFILE`) + 64 KiB O(1)-RAM streaming for files > 1 MiB (50 MB single-line minified JS scans in 45.8 ms using 3.77 MiB RSS).
>
> Install: `cargo install ocloc`, `cargo binstall ocloc`, `brew tap adhishthite/ocloc && brew install ocloc`, or GitHub Releases. Happy to dive into the SIMD nibble LUTs, APFS packfile validation, or `gix` edge cases!

### HN Tough-Question Cheat Sheet (Ready Replies)

- **"Isn't reading from `.git/objects/pack` on macOS cheating?"**
  Fair question — and we explicitly disabled it on Linux (where `ocloc` still sweeps 16/16 8-vCPU repos by median **3.23× vs `scc` / 4.35× vs `tokei`** and 8/8 2-vCPU CI repos with `openat` alone!). On macOS APFS, `open()` takes ~20 µs and serializes in the kernel across threads; `git status` already proves a tracked file is unmodified from a single `lstat` against `.git/index`. We guard every edge case (racy-git, `.gitattributes` filters/ident/encodings across tracked, untracked, user, and system sources, `refs/replace`, reftable, untrusted repos, permission bits, size mismatches) and fall back to normal `open()` whenever anything is uncertain. Both `OCLOC_GIT_OBJECTS=0` and `=1` are tested for bit-identical JSON output.
- **"What about non-Git directories or cold caches?"**
  Outside a Git repo (or with `OCLOC_GIT_OBJECTS=0`), `ocloc` uses bounded inline work-stealing, cached `openat` directory descriptors, flat worker-local accumulators, and the 3-tier SIMD scanner — the exact path that swept all 24 Linux benchmark runs (16 8-vCPU + 8 2-vCPU CI) at 3×–4.4× median speedup and ≤ 8.9–18.6 MiB RAM. On a cold disk cache, storage bandwidth dominates all tools equally, though `ocloc`'s single-pass I/O and O(1) streaming still avoid extra stat/read syscalls and memory spikes.
- **"Why not exact BPE tokens by default?"**
  Running exact BPE across 100M+ tokens is an order of magnitude slower and embeds multi-megabyte vocabulary tables. For 95% of context budgeting ("is this folder 40K or 400K tokens?"), our single-pass estimator runs inline at 100M+ tok/s with zero extra memory. Whenever you need exact OpenAI billing/hard-cap counts, `--features tokens-exact` enables `bpe-openai` (`o200k_base` / `cl100k_base`).
- **"Why is MSRV Rust 1.95?"**
  Edition 2024 + `gix` 0.91 + modern stdlib features. Prebuilt binaries for macOS/Linux (x86_64 + arm64) and Windows are published on every release (and `cargo binstall ocloc` grabs them automatically) so users on older distro toolchains don't need to compile from source.
- **"How do you handle tricky comments/strings (Python docstrings, raw strings, nested block comments, `// /*`)?"**
  Tier 2 is a byte-level state machine, not line regexes. Strings (`"**/*.{}"`) and line comments (`// /*`) never poison block-comment state; Rust/Kotlin/Swift/Haskell nested block comments track nesting depth; Python/Elixir statement-position triple-quoted strings count as `comment` while assigned ones count as `code` (`--docstrings=code` overrides). Run `ocloc explain <file>` to inspect every line's classification.

---

## 2. Reddit — `r/rust`

**Title:**
> `ocloc: Pure-Rust LOC, Git churn & LLM token CLI — beats scc and tokei in 35/35 runs (≤15 MiB RAM on Linux kernel & LLVM)`

**Body:**

I'm sharing **`ocloc`** ([GitHub](https://github.com/adhishthite/ocloc) · [crates.io](https://crates.io/crates/ocloc)), a 3-crate pure-Rust CLI and library workspace (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C or OpenSSL dependencies that combines 196-language LOC counting, read-only Git churn/CI gates, and LLM token budgeting.

### The fun Rust architecture bits

- **Compile-time language registry (`ocloc-core/build.rs`)**: All 196 built-in languages live in `languages.toml`. `build.rs` checks collisions at compile time and emits static `.rodata` tables, `phf` maps, and `const fn Syntax::build(...)` SIMD nibble lookup tables (~3–4 ms cold launch, zero runtime TOML/JSON parsing).
- **3-tier SIMD & streaming scanner (`#![deny(unsafe_code)]` everywhere except `scanner/simd.rs`)**:
  - Tier 0 (`Plain`: JSON, CSV, Text): `memchr('\n')` + ASCII whitespace.
  - Tier 1 (`LineOnly`: Make, INI, Dockerfile): first-token check + `memchr('\n')`.
  - Tier 2 (`Full` lexer): `Mode::Code` skips straight to trigger bytes via `memchr1/2/3` (1–3 triggers) or **exact 8-bit nibble-LUT SIMD** (4–16 triggers) using 32-byte unrolled `aarch64` NEON (`vqtbl1q_u8` + `vmaxvq_u8`) and runtime-dispatched `x86_64` AVX2/SSSE3 (`pshufb`). Differentially tested against the scalar `[bool; 256]` reference across all 196 language trigger sets.
  - Files ≤ 1 MiB reuse a worker buffer; files > 1 MiB stream through 64 KiB chunks in O(1) RAM (50 MB minified JS in 45.8 ms / 3.77 MiB RSS).
- **Bounded inline work-stealing + `openat` sibling cache (`src/engine/scan.rs`)**: Once ~16 files/worker are queued, directory-listing threads scan overflow files inline instead of buffering huge directories in memory, reusing a cached directory FD via `openat` while budgeting open FDs against `RLIMIT_NOFILE`. Flat worker-local `Vec<Accum>` indexed by `lang_id * 7 + class` avoids hashing and contention.
- **Stat-validated read-only Git packfile reads on macOS (`ocloc_git::blobs`)**: On macOS APFS, `open()` takes ~20 µs and serializes in the kernel. For unmodified tracked files (verified by the same `lstat` check behind `git status` plus strict `.gitattributes`/config/racy-git/permission guards), `ocloc` reads blobs directly from `.git/objects/pack` via `pread`. Disabled by default on Linux (where `openat` + page cache wins); `OCLOC_GIT_OBJECTS=0|1` overrides and both paths produce bit-identical JSON.
- **100% read-only pure-Rust Git engine (`ocloc-git`)**: Built on `gix` 0.91 (local-only features) + `imara-diff` 0.2 (Histogram) + `rayon` with `#![deny(unsafe_code)]`. Powers `ocloc diff` (3.3×–5.6× faster than `git diff --numstat -M` with exit-code `2` CI gates), `ocloc compare`, `ocloc --rev`, OID-memoized `ocloc history`, and rename-tracking `ocloc hotspots`.

### Dual-Platform Benchmarks (5 rotated warm-cache rounds, Peak RSS via `/usr/bin/time`)

| Repository | Scale | Linux 8-vCPU (`ocloc` vs `scc` / `tokei`) | Linux 2-vCPU CI (`ocloc` vs `scc`) | macOS M1 Pro (`ocloc` vs `scc` / `tokei`) |
|---|---|---|---|---|
| `pingdotgg/t3code` | 9.8K files | **33.6 ms** *(11.0M)* vs 259 ms / 166 ms | **172 ms** *(7.6M)* vs 1.49 s | **94.8 ms** *(19.0M)* vs 640 ms / 276 ms |
| `microsoft/TypeScript` | 42.1K files | **75.3 ms** *(10.6M)* vs 408 ms / 1.20 s | **219 ms** *(7.9M)* vs 700 ms | **272 ms** *(20.5M)* vs 795 ms / 1.55 s |
| `rust-lang/rust` | 44.5K files | **143 ms** *(10.7M)* vs 316 ms / 638 ms | **266 ms** *(7.9M)* vs 714 ms | **289 ms** *(18.4M)* vs 902 ms / 1.01 s |
| `torvalds/linux` | 85.3K files | **236 ms** *(13.3M)* vs 824 ms / 1.08 s | **907 ms** *(8.5M)* vs 3.23 s | **698 ms** *(27.1M)* vs 2.13 s / 2.42 s |
| `llvm/llvm-project` | 169.6K files | **417 ms** *(15.3M)* vs 1.84 s / 1.38 s | **1.52 s** *(8.9M)* vs 8.13 s | **1.20 s** *(39.7M)* vs 4.23 s / 4.40 s |

Sweeps **35 / 35** runs across all 16 Linux 8-vCPU repos, 8 Linux 2-vCPU CI repos (Peak RSS ≤ 8.9 MiB everywhere), and 11 Apple M1 Pro repos. Full tables: [documentation/BENCHMARKS.md](https://github.com/adhishthite/ocloc/blob/main/documentation/BENCHMARKS.md).

Both `ocloc-core` and `ocloc-git` are published as standalone crates if you want an embeddable pure-Rust scanner or read-only `gix` churn engine. Architecture deep dive: [documentation/ARCHITECTURE.md](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md).

Would love feedback from the Rust community — especially on the SIMD nibble-LUT design, `openat` + packfile trade-offs, or languages you'd like added!

---

## 3. Reddit — `r/commandline`

**Post type:** Image gallery (attach `assets/demo-showcase.png` + `assets/benchmarks.png`)

**Title:**
> `ocloc – A pure-Rust CLI for lines of code, directory token trees, Git PR churn gates, and line-by-line lexical auditing`

**Caption / Top Comment:**

I built **`ocloc`** ([github.com/adhishthite/ocloc](https://github.com/adhishthite/ocloc)), a single-binary pure-Rust CLI that replaces three separate terminal tools:

1. **Fast, noise-free LOC counting (196 languages)** — automatically separates `Generated`, `Vendored`, and `Minified` files (`Cargo.lock`, `package-lock.json`, `vendor/`, `node_modules/`, `@generated`, minified bundles) into a visible footer instead of inflating totals (`--all` includes them). Scans `torvalds/linux` (85.3K files) in **236 ms / 13.3 MiB RAM** on Linux (698 ms / 27.1 MiB on M1 Pro) and `llvm/llvm-project` (169.6K files) in **417 ms / 15.3 MiB** on Linux.
2. **Read-only Git churn, history, hotspots & CI gates** — `ocloc diff --merge-base origin/main --max-code-added 800 --fail-on-threshold` exits with code `2` on policy violations and runs **3.3×–5.6× faster than `git diff --numstat -M`** without shelling out to `git`. Also includes `ocloc history --format html` and rename-tracking `ocloc hotspots`.
3. **Terminal exploration & LLM token budgets** — `ocloc tree . --depth 2 --tokens`, `ocloc brief .` (<2K-token repo summary), `ocloc context --budget 64k` (packs changed + source files into a token budget), and `ocloc explain file.rs` (shows why a file was detected and how every single line was classified).

Outputs in `table`, `json`, `ndjson`, `csv`, `md`, `github`, and offline interactive `html` treemaps.

Install: `cargo install ocloc`, `cargo binstall ocloc`, `brew tap adhishthite/ocloc && brew install ocloc`, or prebuilt binaries on [GitHub Releases](https://github.com/adhishthite/ocloc/releases).

---

## 4. Reddit — `r/LocalLLaMA` / `r/ClaudeAI` (AI Dev Workflow Angle)

**Title:**
> `Built a 100M+ tokens/sec Rust CLI to budget LLM context windows, pack changed PR files, and generate <2K-token repo briefs (ocloc)`

**Body:**

When working with coding agents or feeding codebases into long-context models, two annoying things happen constantly:
1. Lockfiles, vendored folders, and minified bundles silently eat half your token budget.
2. You don't know which directories or PR changes actually fit inside a 64K / 200K window until after you serialize everything.

I built **`ocloc`** ([github.com/adhishthite/ocloc](https://github.com/adhishthite/ocloc)), an open-source pure-Rust CLI for codebase metrics, Git churn, and LLM context budgeting. The parts specifically designed for AI coding workflows:

- **`ocloc . --tokens --budget 200k`**: Automatically filters generated/vendored/minified bloat into a footer and estimates token counts in a single pass at **100M+ tokens/sec** (26.9M tokens on `cpython` in 162 ms; 103.6M tokens on `elasticsearch` in 1.29 s). Need exact OpenAI `o200k`/`cl100k` BPE counts? Build with `--features tokens-exact` and pass `--tokens=o200k`.
- **`ocloc tree . --depth 2 --tokens --sort tokens`**: Instantly see which subdirectories are eating your context window with proportional bars.
- **`ocloc context --merge-base origin/main --budget 64k --reserve 8k --format json`**: Packs the highest-priority changed + source files into your target budget, measures actual serialized framing overhead, and tells you why omitted files didn't fit.
- **`ocloc brief . --format markdown`**: Generates a compact (<2K tokens) architectural briefing of any repo (build systems, test ratio, top languages, top directories) you can drop straight into a system prompt or agent session.

Zero runtime dependencies (`cargo install ocloc`, `cargo binstall ocloc`, Homebrew, or GitHub Releases). Curious what other context-budgeting primitives people wish existed in a CLI!

---

## 5. X / Twitter Launch Thread (6 Posts)

### Tweet 1 *(Attach `assets/social-preview.png`)*
> Meet ocloc — measure any codebase in milliseconds.
>
> Lines of code, read-only Git churn/CI gates, and LLM token budgets in one pure-Rust binary (zero C deps).
>
> • Faster than scc & tokei in 35/35 real-world runs (Linux + macOS)
> • torvalds/linux in 235.8 ms / 13.3 MiB RAM (Linux 8-vCPU)
> • 3.3×–5.6× faster than `git diff --numstat -M`
>
> Benchmarks & how it works 🧵👇
> https://github.com/adhishthite/ocloc

### Tweet 2 *(Attach `assets/benchmarks.png`)*
> 35 / 35 sweep across Linux x86_64 (8-vCPU & 2-vCPU CI) and macOS M1 Pro (5 rotated warm-cache rounds):
>
> • torvalds/linux (85.3K files): 236 ms / 13.3 MiB on Linux (19.4× less RAM than scc) · 698 ms / 27.1 MiB on M1 Pro (22.9× less RAM than tokei)
> • llvm-project (169.6K files): 417 ms / 15.3 MiB on Linux · 1.20 s on M1 Pro
> • 2-vCPU CI runners: ≤ 8.9 MiB RAM on every single repo

### Tweet 3 *(Attach `assets/demo-showcase.png`)*
> Traditional LOC counters inflate your totals with lockfiles, protobufs, vendor/ folders, and minified bundles.
>
> ocloc automatically classifies Source / Test / Docs / Config / Generated / Vendored / Minified and moves noise to a visible footer (--all to include).
>
> Plus `ocloc tree` and `ocloc explain <file>` to audit every line.

### Tweet 4
> Built-in Git intelligence powered by `gix` + `imara-diff` (100% read-only, zero `git` subprocesses):
>
> • 3.3×–5.6× faster than `git diff --numstat -M` on 500-file diffs
> • Tracks physical churn, net LOC & code↔comment reclassifications
> • Deterministic exit code 2 CI PR gates + `--format github` annotations
> • `ocloc history` & rename-tracking `ocloc hotspots`

### Tweet 5
> Built for AI coding workflows too:
>
> • `ocloc . --tokens --budget 200k` (100M+ tok/s; opt-in exact OpenAI o200k/cl100k BPE)
> • `ocloc context --merge-base origin/main --budget 64k` (packs changed + source files)
> • `ocloc brief .` (<2K-token architectural summary for agents)

### Tweet 6
> How does it scan 170K files in 417 ms using 15 MiB RAM?
>
> • Compile-time PHF tables (`build.rs` + `const fn`)
> • 32-byte NEON & AVX2 exact nibble-LUT SIMD lexer (only `unsafe` file in the workspace)
> • Bounded inline work-stealing + `openat` + O(1) streaming
> • Stat-validated read-only pack reads on macOS APFS
>
> Try it:
> `cargo install ocloc`
> `brew tap adhishthite/ocloc && brew install ocloc`

---

## 6. Bluesky / Mastodon Launch Post

### Post 1 *(Attach `assets/benchmarks.png`)*
> Introducing ocloc — measure any codebase in milliseconds. Lines of code, read-only Git churn/CI gates, and LLM token budgets in one pure-Rust binary (196 languages, zero C deps).
>
> Beats scc and tokei in 35/35 runs across Linux & macOS: torvalds/linux in 236 ms / 13.3 MiB RAM on Linux 8-vCPU (19.4× less RAM than scc), ≤ 8.9 MiB on 2-vCPU CI.
>
> https://github.com/adhishthite/ocloc

### Post 2 *(Attach `assets/demo-showcase.png`)*
> Under the hood: compile-time PHF language tables, 32-byte NEON/AVX2 exact nibble-LUT SIMD lexer (only `unsafe` file in the workspace), bounded inline work-stealing + `openat`, O(1) streaming, and a read-only `gix` + `imara-diff` Git engine (3.3×–5.6× faster than `git diff --numstat -M`).
>
> `cargo install ocloc` #rust #rustlang #cli #opensource

---

## 7. LinkedIn Post (Engineering & CI Focus)

*(Attach `assets/benchmarks.png`)*

> Introducing **ocloc** — an open-source pure-Rust CLI for codebase measurement, Git PR churn gates, and LLM context budgeting.
>
> Most engineering teams still stitch together three separate scripts to understand a codebase: a line counter skewed by lockfiles and generated code, ad-hoc `git diff` checks in CI to catch oversized PRs, and guesswork to fit repo context into an LLM window.
>
> `ocloc` brings all three into one zero-dependency native binary:
>
> • **196-language SIMD scanner** — faster than `scc` and `tokei` in **35 of 35** real-world benchmark runs across Linux x86_64 and macOS arm64, using **up to 19×–23× less peak RAM** (scanning `torvalds/linux` in 236 ms / 13.3 MiB on Linux 8-vCPU, and keeping every 2-vCPU CI run under 8.9 MiB). Automatically separates Generated, Vendored, and Minified noise from real source lines.
> • **Pure-Rust Git intelligence (`gix` + `imara-diff`)** — 3.3×–5.6× faster than `git diff --numstat -M`, with hunk-level code vs. comment churn, rename-tracking maintenance hotspots, and drop-in GitHub Actions PR gates (exit code `2`, `--max-code-added`, `--min-test-ratio`, `--format github`).
> • **AI workflow primitives** — 100M+ tokens/sec context budgeting (`--tokens`, `--budget`), `ocloc context` budget packing, and `ocloc brief` for compact architectural summaries.
>
> MIT licensed, single binary for macOS / Linux / Windows (zero C or OpenSSL toolchains).
>
> Repo & full 35-run benchmarks: https://github.com/adhishthite/ocloc
>
> #Rust #DeveloperTools #OpenSource #CLI #DevOps #AI #SoftwareEngineering

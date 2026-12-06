---
title: "Measuring the Linux Kernel in 236 ms and 13 MiB RAM: Inside ocloc"
published: false
description: "How ocloc combines a compile-time PHF language registry, exact nibble-LUT SIMD scanning, bounded inline work-stealing with openat, stat-validated macOS Git packfile reads, pure-Rust gix churn, and 100M+ tok/s LLM context budgeting in one binary."
tags: rust, cli, performance, git, llm
cover_image: https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/social-preview.png
---

# Measuring the Linux Kernel in 236 ms and 13 MiB RAM: Inside `ocloc`

When you want to understand a codebase from the terminal, you usually end up gluing three different tools together:

1. **A line counter whose totals lie by default.** Run a traditional LOC counter on a real repository and `Cargo.lock`, `package-lock.json`, generated protobufs, `vendor/`, and minified JS bundles dominate the numbers. Worse, naïve line-based lexers let `"**/*.{}"` or `// /*` corrupt block-comment state for the rest of a file.
2. **Ad-hoc `git diff --numstat` scripts in CI** that treat 400 lines of doc comments or lockfile churn the same as 400 lines of Rust logic — or force C / `libgit2` / OpenSSL toolchains just to inspect a Git repository.
3. **Guesswork for LLM context windows.** Every time you hand a repository or PR diff to a coding agent, you want to know in milliseconds: *how many tokens is this directory, what is eating the budget, and which changed files fit into 64K tokens?*

[`ocloc`](https://github.com/adhishthite/ocloc) (*"oh-clock"*) combines all three on top of a single pure-Rust lexical engine (`ocloc-core`, `ocloc-git`, `ocloc`) with **196 built-in languages** and **zero C or OpenSSL dependencies**.

Across **35 real-world repository benchmarks** on Linux x86_64 (8-vCPU and 2-vCPU CI runners) and macOS arm64 (Apple M1 Pro), `ocloc` beats both `scc 4.1.0` and `tokei 15.0.0` in **35 of 35 runs**, scanning `torvalds/linux` (85.3K files) in **235.8 ms / 13.3 MiB RAM** on Linux 8-vCPU (**19.4× less RAM than `scc`**) and **698 ms / 27.1 MiB** on M1 Pro (**22.9× less RAM than `tokei`**), while keeping every 2-vCPU CI run at **≤ 8.9 MiB Peak RSS**.

Here is a look under the hood at the five mechanical decisions behind that speed and memory envelope.

---

## 1. Zero-Startup-Cost Language Registry (`build.rs` + PHF + `const fn`)

All **196 built-in languages** live declaratively in `crates/ocloc-core/languages.toml` — covering extensions, compound extensions (`.d.ts`, `.blade.php`), exact filenames (`Makefile`, `Dockerfile`), shebangs, comments, quotes, docstrings, and embedded regions (`<script>`, `<style>`, fenced Markdown blocks).

Instead of parsing TOML or JSON at startup:

- `build.rs` validates extension, filename, and shebang collisions at **compile time** and emits static `.rodata` tables plus `phf` compile-time perfect hash maps.
- `Syntax::build(...)` is a `const fn`, so `rustc` precomputes every language's scanner tier, byte-class sets, and SIMD nibble lookup tables into the binary itself.
- Cold process launch takes ~3–4 ms, and custom user languages in `.ocloc.toml` run through the exact same `Syntax::build` constructor at runtime.

Path probing (`probe_path`) uses a stack-allocated `[u8; 64]` ASCII lowercase buffer — zero heap allocations per file. For extensionless, unknown-extension, or ambiguous files (`.h`, `.m`, `.v`, `.pl`, `.ts`), `ocloc` inspects the already-loaded initial buffer for shebangs, Vim/Emacs modelines, and heuristics without a second `open()` syscall.

---

## 2. The 3-Tier Scanner and Exact Nibble-LUT SIMD

Most bytes in source code are uninteresting to a line counter. When the lexer is in `Mode::Code`, it only needs to stop on a small set of language-specific **trigger bytes** (newlines, comment openers, quote delimiters, and nesting markers).

`ocloc-core` assigns every language a tier at compile time:

1. **Tier 0 (`Plain` — JSON, CSV, Text):** No comments. Just `memchr(b'\n')` + ASCII whitespace checks.
2. **Tier 1 (`LineOnly` — Make, INI, Dockerfile):** Check the first non-whitespace token on a line for a line-comment prefix, then jump straight to `memchr(b'\n')`.
3. **Tier 2 (`Full` — Rust, C/C++, JS/TS, Python, HTML, Markdown, etc.):** A byte-level state machine handling quotes, escapes, raw strings, nested block comments, heredocs, Python/Elixir docstrings, and embedded languages.

Inside Tier 2's `Mode::Code` hot loop, `CodeMatcher` dispatches by trigger-byte count:

- **1–3 trigger bytes:** `memchr`, `memchr2`, or `memchr3`.
- **4–16 trigger bytes:** **Exact 8-bit nibble-LUT SIMD.** Each trigger byte owns a unique bit in `lo_lut[b & 0x0f]` and `hi_lut[b >> 4]`. A byte matches if and only if `(lo_lut[b & 0x0f] & hi_lut[b >> 4]) != 0` — guaranteeing **zero false positives** across up to 8 triggers per pass (or 16 triggers across two LUT pairs):
  - On `aarch64`: 32-byte unrolled NEON (`vqtbl1q_u8` + `vmaxvq_u8` early skip + `vshrn_n_u16::<4>` lane extraction).
  - On `x86_64`: runtime-dispatched AVX2 (`_mm256_shuffle_epi8`) or SSSE3 (`_mm_shuffle_epi8`).
- **>16 triggers (or when `--complexity` needs keyword scanning):** Portable scalar `[bool; 256]` lookup table.

`crates/ocloc-core/src/scanner/simd.rs` is the **only** file in the workspace with `#[allow(unsafe_code)]`; every other crate and module enforces `#![deny(unsafe_code)]`. A differential test suite verifies byte-for-byte equivalence against the scalar reference across **all 196 built-in language trigger sets** and adversarial alignment patterns. On 20 × 5 MB source files (100 MB, 4.03M lines), this hits **4.05 GB/s** in **24.7 ms** using **7.4 MiB RAM**.

---

## 3. Bounded Inline Work-Stealing, `openat`, and ≤ 8.9 MiB Peak RAM

On a 2-vCPU GitHub Actions runner scanning `llvm/llvm-project` (169,605 files), `scc` peaks at **159.1 MiB** and `tokei` at **143.2 MiB**. `ocloc` finishes in **1.52 s** at **8.9 MiB Peak RSS** (**17.9× less RAM than `scc`**). On 8-vCPU Linux scanning `torvalds/linux`, `ocloc` peaks at **13.3 MiB** vs `scc` **258.0 MiB** (**19.4× less**) and `tokei` **170.0 MiB** (**12.8× less**).

Four mechanical choices keep memory nearly flat regardless of repository size:

1. **Bounded inline work-stealing:** Traditional parallel directory walkers push every path in a wide directory onto a shared queue before scanning begins — buffering tens of thousands of paths in RAM (painfully visible on `microsoft/TypeScript`). `ocloc` queues ~16 files per worker for other threads to steal, then scans overflow files **inline on the enumerating thread** while keeping directories in the work-stealing queue.
2. **Unix `openat` sibling descriptor cache + `RLIMIT_NOFILE` budgeting:** A worker scanning consecutive files in the same directory keeps one cached directory descriptor and opens siblings with `openat`, cutting repeated path traversal in the kernel. Before walking, `ocloc` reads `RLIMIT_NOFILE` and budgets pack descriptors, inline scanning, and cached directory FDs so scans never fail under tight descriptor limits.
3. **Hybrid buffered / O(1)-streaming I/O (`WHOLE_MAX = 1 MiB`):** Each worker reuses a single read buffer and shrinks it back to 64 KiB after any read > 256 KiB. Files over 1 MiB automatically switch to `StreamingScanner` over 64 KiB chunks in constant memory — scanning a 50 MB single-line minified JS bundle in **45.8 ms** at **3.77 MiB RSS**.
4. **Flat worker-local accumulators:** Instead of pushing per-file structs onto a shared map or channel, each worker accumulates into a flat `Vec<Accum>` indexed by `lang_id * 7 + class.index()`, merging once on worker exit.

---

## 4. Solving the macOS APFS `open()` Bottleneck

When we profiled `ocloc` on macOS arm64 (Apple M1 Pro, APFS), Linux was flying — but massive repositories like `TypeScript` (42K files), `rust` (45K files), `linux` (85K files), and `llvm-project` (170K files) hit an OS wall: on macOS APFS, per-file `open()` costs ~20 µs and serializes inside the kernel across threads.

In a Git work tree, however, 99%+ of files are unmodified tracked blobs that already sit sequentially in `.git/objects/pack` — and `.git/index` carries the exact stat cache (`lstat` size, mtime, ctime, inode, device) that `git status` trusts.

`ocloc_git::blobs` (pure safe Rust, read-only, Unix-only) uses that insight carefully:

1. Parses `.git/index` once into a compact front-coded lookup table (~50 bytes per tracked file) and maps OIDs to pack offsets with a single sweep over `.idx` files.
2. Checks every file with one `lstat`. If it is cleanly unmodified and readable by the current process (matching owner, group, and permission bits), `ocloc` reads the blob via `pread` on the shared pack descriptor and inflates it into a bounded worker buffer — eliminating 40K–192K APFS `open()` calls.
3. Falls back automatically to normal disk `open()` whenever **anything** is uncertain: modified, untracked, staged, conflicted, racy-git, loose objects, files > 1 MiB, size mismatches (CRLF/LFS), `refs/replace/*`, non-`files` ref backends (reftable), untrusted repos, or any `.gitattributes` / `info/attributes` / `core.attributesFile` / user or system attribute rule that sets `filter`, `ident`, or `working-tree-encoding`.

The bytes fed to the scanner are identical, so every count, classification, token estimate, and `--dedup` hash is **100% bit-for-bit identical** to disk reads. Pack reads are enabled by default **only on macOS** (on Linux, warm page-cache `openat` + `read` beats zlib inflation, so Linux defaults to plain `openat` reads); `OCLOC_GIT_OBJECTS=0|1` overrides either way.

---

## 5. Pure-Rust Git Churn, CI Gates & LLM Context Budgets

`ocloc-git` is `#![deny(unsafe_code)]`, 100% read-only (never writes to `.git/objects`, never shells out to `git`), and built on local-only `gix` 0.91 + `imara-diff` 0.2 (Histogram) + `rayon`:

- **3-way lexical churn (`ocloc diff`)** distinguishes physical hunk churn, inventory net delta, and lexical reclassifications (commenting out code without deleting it), with two-pass rename detection (O(N) exact OID match + bounded line-hash inverted index for edited renames). On 500-file diffs with 100 edited renames, `ocloc diff` runs in **29.2 ms** vs `git diff --numstat -M` **163.6 ms** (**5.60× faster**).
- **Deterministic CI gates** exit with code `2` on threshold violations (`--max-code-added`, `--max-code-churn`, `--min-test-ratio`, `--format github`).
- **OID-memoized `ocloc history`** caches `(ObjectId, LangId)` so unchanged blobs aren't decompressed across commits, and **`ocloc hotspots`** ranks files by `physical churn × cyclomatic complexity` while tracking renames backward.
- **Single-pass `--tokens`** runs at **100M+ tokens/sec** (26.9M tokens on `cpython` in 162 ms; opt-in exact OpenAI `o200k`/`cl100k` BPE via `--features tokens-exact`), powering `ocloc tree`, `ocloc context` budget packing, and `ocloc brief`.

![ocloc live output across count, tree token budget, CI exit-2 diff gate, hotspots, and explain](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/demo-showcase.png)

---

## Benchmarks & Methodology

All benchmarks were measured **strictly serially** (5 interleaved rotated warm-cache rounds on fresh `--depth 1` clones, Peak RSS via `/usr/bin/time`) comparing `ocloc 2.1.0`, `scc 4.1.0`, and `tokei 15.0.0`:

![ocloc speed and peak memory benchmarks against scc and tokei across Linux and macOS](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/benchmarks.png)

| Repository | Scale | Linux 8-vCPU (`ocloc` vs `scc` / `tokei`) | Linux 2-vCPU CI (`ocloc` vs `scc`) | macOS M1 Pro (`ocloc` vs `scc` / `tokei`) |
|---|---|---|---|---|
| **`python/cpython`** | 5.3K files | **31.8 ms** *(14.9M)* vs 80 ms / 133 ms | — | **66.7 ms** *(22.3M)* vs 106 ms / 178 ms |
| **`pingdotgg/t3code`** | 9.8K files | **33.6 ms** *(11.0M)* vs 259 ms / 166 ms | **172 ms** *(7.6M)* vs 1.49 s | **94.8 ms** *(19.0M)* vs 640 ms / 276 ms |
| **`microsoft/TypeScript`** | 42.1K files | **75.3 ms** *(10.6M)* vs 408 ms / 1.20 s | **219 ms** *(7.9M)* vs 700 ms | **272 ms** *(20.5M)* vs 795 ms / 1.55 s |
| **`rust-lang/rust`** | 44.5K files | **143 ms** *(10.7M)* vs 316 ms / 638 ms | **266 ms** *(7.9M)* vs 714 ms | **289 ms** *(18.4M)* vs 902 ms / 1.01 s |
| **`torvalds/linux`** | 85.3K files | **236 ms** *(13.3M)* vs 824 ms / 1.08 s | **907 ms** *(8.5M)* vs 3.23 s | **698 ms** *(27.1M)* vs 2.13 s / 2.42 s |
| **`llvm/llvm-project`** | 169.6K files | **417 ms** *(15.3M)* vs 1.84 s / 1.38 s | **1.52 s** *(8.9M)* vs 8.13 s | **1.20 s** *(39.7M)* vs 4.23 s / 4.40 s |

See [documentation/BENCHMARKS.md](https://github.com/adhishthite/ocloc/blob/main/documentation/BENCHMARKS.md) for all **35 runs** across Linux 8-vCPU (16 repos), Linux 2-vCPU CI (8 repos), and macOS M1 Pro (11 repos).

---

## Try It Out

```bash
# Cargo (pure Rust, zero C/OpenSSL deps)
cargo install ocloc

# Prebuilt binary (no local compilation)
cargo binstall ocloc

# Homebrew (macOS)
brew tap adhishthite/ocloc && brew install ocloc
```

Prebuilt binaries for macOS (`aarch64`, `x86_64`), Linux (`x86_64`, `aarch64`), and Windows (`x86_64`) are available on [GitHub Releases](https://github.com/adhishthite/ocloc/releases).

If you want to explore the internals, read the [Architecture Guide](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md) — or run `ocloc . --tokens --classify` on your own repo and see how much generated code was hiding in your line counts.

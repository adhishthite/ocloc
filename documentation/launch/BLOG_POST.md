---
title: "Building the Fastest* LOC Counter in Pure Rust: SIMD Lexing, 13.8 MiB RAM on Elasticsearch, and Pure-Rust Git Churn"
published: false
description: "How ocloc v2 combines a compile-time PHF language registry, exact nibble-LUT SIMD scanning, O(1)-memory streaming, pure-Rust gix+imara-diff Git churn, and 100M+ tok/s LLM context budgeting in one zero-C-dep binary."
tags: rust, cli, performance, git, llm
cover_image: https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/social-preview.png
---

# Building the Fastest\* LOC Counter in Pure Rust: SIMD Lexing, 13.8 MiB RAM on Elasticsearch, and Pure-Rust Git Churn

*\*Fastest overall on `ripgrep` (11.2 ms) and `cpython` (92.6 ms), fastest pure-Rust LOC CLI across small, large, and huge repos (1.24×–2.18× faster than `tokei`), and 3.3×–5.6× faster than `git diff --numstat -M` on 500-file diffs — while staying within 4% of `scc` on 53.8K-file `elasticsearch` at **8× lower RAM** (13.8 MiB vs. 110.6 MiB).*

When I first wrote [`ocloc`](https://github.com/adhishthite/ocloc) (*"oh-clock"*), it was a straightforward Rust replacement for `cloc`. It worked, it was fast enough for small repos, and it got me started with parallel directory traversal.

Then I actually lived with it on real repositories and noticed three recurring frustrations:

1. **LOC totals lie by default.** Run any traditional line counter on a real repository and lockfiles, protobuf outputs, vendored libraries, and minified JS bundles dominate the numbers. Worse, naïve line-based scanners let `"**/*.{}"` or `// /*` poison block-comment state for the rest of a file.
2. **PR churn and codebase health live in separate scripts.** In CI, I didn't want raw `git diff --numstat` counts that treat 400 lines of doc comments or lockfile churn the same as 400 lines of Rust logic — and I didn't want to pull in `libgit2` / C / OpenSSL toolchains just to inspect a Git repo.
3. **LLM context windows turned token budgeting into a daily CLI need.** Every time I handed a repo or PR diff to a coding agent, I wanted to know in milliseconds: *how many tokens is this directory, what's eating the budget, and which changed files fit into 64K tokens?*

So I rewrote `ocloc` from the ground up as **v2.0.0** — a 3-crate pure-Rust workspace (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C or OpenSSL dependencies. Here is `ocloc` measuring its own v0.5.1 → v2.0.0 rewrite:

```text
$ ocloc diff --base v0.5.1 --head v2.0.0 --summary-only
ocloc · Diff [XL]
A: 48 / M: 10 / D: 18 / R: 1 · Physical churn: 19777 · Net: 12921 · Reclassified: 0
Language  Files  +Code  -Code  Code Net  Churn  Total Net
────────  ─────  ─────  ─────  ────────  ─────  ─────────
JSON      1      0      220    -220      220    -220
Make      1      0      1      -1        1      -1
Markdown  6      339    341    -2        887    -47
Rust      61     12910  2350   10560     16871  11447
TOML      4      1519   15     1504      1744   1714
YAML      2      41     13     28        54     28
Total     77     14809  2940   11869     19777  12921
```

Here is a look under the hood at the architectural choices that made `ocloc` v2 **1.24×–2.18× faster than `tokei`**, **8×–22× lighter on RAM at scale**, and **3.3×–5.6× faster than native `git diff --numstat -M`** on 500-file diffs.

---

## 1. Zero-Startup-Cost Language Registry (`build.rs` + PHF + `const fn`)

`ocloc` ships with **196 built-in languages** defined declaratively in `crates/ocloc-core/languages.toml` — covering extensions, compound extensions (`.d.ts`, `.blade.php`), exact filenames (`Makefile`, `Dockerfile`), shebangs, comments, quotes, docstrings, and embedded regions (`<script>`, `<style>`, fenced Markdown blocks).

Instead of parsing JSON or TOML at startup:

- `build.rs` validates extension, filename, and shebang collisions at **compile time** and emits static `.rodata` tables plus `phf` perfect hash maps.
- `Syntax::build(...)` is a `const fn`, so `rustc` precomputes each language's scanner tier, byte-class sets, and SIMD nibble lookup tables at compile time.
- Cold process launch takes ~3–4 ms, and user-defined languages in `.ocloc.toml` run through the exact same `Syntax::build` constructor at runtime.

Path detection (`detect_path`) uses a stack-allocated `[u8; 64]` ASCII lowercase buffer — zero heap allocations per path. For extensionless or ambiguous files (`.h`, `.m`, `.v`, `.pl`, `.ts`), `detect_with_reason` inspects the already-loaded initial buffer without a second `open()` syscall.

---

## 2. The 3-Tier Scanner and Exact Nibble-LUT SIMD

Most bytes in source code aren't interesting to a LOC counter. When the lexer is in `Mode::Code`, it only needs to stop on a small set of language-specific **trigger bytes** (newlines, comment openers, quote delimiters, and whitespace/nesting markers).

`ocloc-core` precomputes a tier for every language at compile time:

1. **Tier 0 (`Plain` — JSON, CSV, Text):** No comments at all. Just `memchr(b'\n')` + ASCII whitespace checks (~1.85 GB/s per core).
2. **Tier 1 (`LineOnly` — Make, INI, Dockerfile):** Check the first non-whitespace token on a line for a line-comment prefix, then skip straight to `memchr(b'\n')`.
3. **Tier 2 (`Full` — Rust, C/C++, JS/TS, Python, HTML, Markdown, etc.):** A true byte-level state machine handling quotes, escapes, raw strings, nested block comments, heredocs, Python/Elixir docstrings, and embedded languages.

Inside Tier 2's `Mode::Code` hot loop, `CodeMatcher` dispatches based on trigger-byte count:

- **1–3 trigger bytes:** `memchr`, `memchr2`, or `memchr3`.
- **4–16 trigger bytes:** **Exact 8-bit nibble-LUT SIMD.** Each trigger byte gets a unique bit mask in `lo_lut[b & 0x0f]` and `hi_lut[b >> 4]`. A byte matches if and only if `(lo_lut[b & 0x0f] & hi_lut[b >> 4]) != 0` — guaranteeing **zero false positives** across up to 8 triggers per pass (or 16 triggers across two LUT pairs).
  - On `aarch64`, this runs as 32-byte unrolled NEON (`vqtbl1q_u8` + `vmaxvq_u8` early skip + `vshrn_n_u16::<4>` lane extraction).
  - On `x86_64`, it runtime-dispatches to AVX2 (`_mm256_shuffle_epi8`) or SSSE3 (`_mm_shuffle_epi8`).
- **>16 triggers (or when `--complexity` needs keyword scanning):** Portable scalar `[bool; 256]` lookup table.

`crates/ocloc-core/src/scanner/simd.rs` is the **only** file in the entire 3-crate workspace with `#[allow(unsafe_code)]` — every other crate and module enforces `#![deny(unsafe_code)]`. A differential test suite verifies byte-for-byte equivalence between the SIMD matcher and the scalar reference across **every single one of the 196 built-in language trigger sets** plus adversarial alignment patterns.

---

## 3. Why Peak RAM Dropped to 13.8 MiB on Elasticsearch

On `elastic/elasticsearch` (53.8K files, 9.64M lines, 805 MB on disk), `ocloc` peaks at **13.8 MiB RSS** — **6.8× less than `tokei` (94.1 MiB)**, **8.0× less than `scc` (110.6 MiB)**, and **22.4× less than `cloc` (308.5 MiB)**.

Three boring, mechanical decisions drive that number:

1. **Hybrid buffered / O(1)-streaming I/O (`WHOLE_MAX = 1 MiB`):** Each worker thread keeps one reusable read buffer. Files ≤ 1 MiB (99.9% of real source files) read into that buffer and shrink back down if the buffer ever grew past 256 KiB. Any file over 1 MiB automatically switches to `StreamingScanner` over 64 KiB chunks in constant memory. On a 50 MB single-line minified JS bundle, v0.5.1 used 105.3 MiB RSS; v2.0 uses **3.77 MiB** (−96.4%) in 45.8 ms.
2. **Flat worker-local accumulators:** Instead of pushing per-file `String` structs onto a shared map or channel, each `ignore::WalkParallel` worker aggregates into a flat `Vec<Accum>` indexed directly by `lang_id * 7 + class.index()`. Zero hashing, zero contention, and a single merge on worker exit.
3. **`d_type` filtering during traversal:** Using directory entry file types directly avoids redundant `stat()` syscalls, prevents accidental symlink double-counting, and hard-prunes `.git/`, `.hg/`, `.svn/`, and `.jj/` immediately.

---

## 4. Separating Signal from Noise (and Making It Auditable)

Every scanned file is automatically classified into one of seven classes: `Source`, `Test`, `Docs`, `Config`, `Generated`, `Vendored`, or `Minified`.

Lockfiles (`Cargo.lock`, `package-lock.json`), `vendor/`, `node_modules/`, `*.pb.go`, `@generated` / `DO NOT EDIT` headers in the first 10 comment lines, and minified bundles (`avg_line_len >= 255`) are excluded from headline totals and surfaced in a visible footer:

```text
Hidden: generated 2 files / 2650 lines; vendored 0 files / 0 lines; minified 0 files / 0 lines (pass --all to include)
```

On `cpython` and `elasticsearch`, this automatically removes **299K** and **402K** lines of non-authored noise by default — while `--all` brings them right back (matching `scc` within 0.05%–0.06%).

And whenever someone asks *"why did this tool count line 42 as a comment?"*, `ocloc explain <file>` prints the exact detection rule, file class, and line-by-line lexical classification:

```text
$ ocloc explain src/main.rs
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

## 5. Pure-Rust Git Intelligence (`gix` + `imara-diff`)

`ocloc-git` is `#![deny(unsafe_code)]`, 100% read-only (never writes loose objects to `.git/objects`, never shells out to `git`), and pulls only local-only `gix` features — zero C compiler, zero `libgit2`, zero OpenSSL.

For `ocloc diff`, we wanted true **3-way lexical churn** — distinguishing:
- **Physical churn** (lines actually added/removed in hunks),
- **Inventory net** (net code/comment/blank change), and
- **Lexical reclassification** (e.g., commenting out 50 lines of code without deleting them).

How it stays **3.26×–5.60× faster than `git diff --numstat -M`** on 500-file diffs:

- **Typed endpoints** (`Absent | Blob | IndexEntry | WorktreeFile`) prevent cross-endpoint bugs across `--staged`, `--working-tree`, annotated tags, bare repos, and nested subdirectories.
- **Two-pass rename detection:** Pass 1 matches exact OIDs in O(N). Pass 2 uses a bounded line-hash inverted index (`max_postings <= 64`, Dice similarity ≥ 0.50) to catch edited renames without O(N²) quadratic blowups.
- **Parallel packfile reads + Histogram alignment:** Rayon workers clone thread-local `gix` handles, classify both sides through `ocloc-core::scan_lines`, and align hunks with `imara-diff`.

Built on the same read-only engine:
- **CI PR gates** with deterministic exit code `2` on threshold violations (`--max-code-added`, `--max-code-churn`, `--min-test-ratio`, `--max-code-added-lang`, `--format github`).
- **`ocloc history`** with `(ObjectId, LangId)` memoization so unchanged blobs aren't even decompressed from packfiles across commits.
- **`ocloc hotspots`** ranking files by `physical churn × cyclomatic complexity` while tracking renames backward across active `HEAD` lineages.

---

## 6. LLM Context Budgeting Built Into the Same Pass

Token estimation in `ocloc` doesn't require a second scan. When `--tokens` is enabled, a calibrated single-pass estimator runs inline at **100M+ tokens/sec** (26.9M tokens on `cpython` in 162 ms; 103.6M tokens on `elasticsearch` in 1.29 s). If you need exact OpenAI `o200k_base` or `cl100k_base` BPE counts, compile with `--features tokens-exact` and pass `--tokens=o200k`.

On top of that sit three AI-native commands:

- `ocloc tree . --depth 2 --tokens` — proportional Unicode bars showing where code and tokens live.
- `ocloc context --merge-base origin/main --budget 64k --reserve 8k --format json` — packs the highest-priority changed + source files into a token budget, accounting for serialized payload framing and explaining why omitted files didn't fit.
- `ocloc brief . --format markdown` — emits a compact (<2K-token) architectural overview of any repo for coding agents or onboarding.

![ocloc v2.0 showcase across source summary, directory tree, Git diff, hotspots, and line-by-line explain](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/demo-showcase.png)

---

## 7. Benchmarks & Methodology

All benchmarks were measured **strictly serially** (interleaved round-by-round, warm cache, zero concurrent workloads) on an Apple M1 Pro (8 cores, 32 GiB RAM, macOS arm64):

![ocloc v2.0 performance and peak memory benchmarks vs tokei, scc, cloc, and git diff](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/benchmarks.png)

| Repository | Scale | `ocloc` (default) | `ocloc --all` | `tokei 15.0.0` | `scc 4.1.0` | `cloc 2.12` |
|---|---|---:|---:|---:|---:|---:|
| **`BurntSushi/ripgrep`** (`3e85c6c148`) | 178 files · 76K lines | **11.2 ms** *(8.4 MiB)* | **11.2 ms** *(8.3 MiB)* | 14.4 ms *(7.5 MiB)* | 16.0 ms *(26.2 MiB)* | 1,495 ms *(35.9 MiB)* |
| **`python/cpython`** (`c76d734c1d`) | 5.3K files · 3.13M lines | **97.1 ms** *(19.4 MiB)* | **92.6 ms** *(19.0 MiB)* | 202.1 ms *(24.4 MiB)* | 118.4 ms *(54.7 MiB)* | 10,610 ms *(96.8 MiB)* |
| **`elastic/elasticsearch`** (`be75010224`) | 53.8K files · 9.64M lines | **1.29 s** *(13.8 MiB)* | **1.33 s** *(14.5 MiB)* | 1.61 s *(94.1 MiB)* | **1.24 s** *(110.6 MiB)* | 110.9 s *(308.5 MiB)* |

Honest trade-off note: `scc 4.1.0` edges out `ocloc` by ~50 ms on `elasticsearch` wall time (1.24 s vs 1.29 s / 1.33 s `--all`), while using **8× more RAM** (110.6 MiB vs 13.8 MiB). On `ripgrep` and `cpython`, `ocloc` is fastest overall.

---

## Try It Out

```bash
# Cargo (pure Rust, zero C/OpenSSL deps)
cargo install ocloc

# Scan-only minimal build (~2.5 MiB stripped)
cargo install ocloc --no-default-features

# Homebrew (macOS)
brew tap adhishthite/ocloc
brew install ocloc
```

Prebuilt binaries for macOS (`aarch64`, `x86_64`), Linux (`x86_64`, `aarch64`), and Windows (`x86_64`) are available on [GitHub Releases](https://github.com/adhishthite/ocloc/releases).

If you want to explore the internals, check out the full [Architecture Guide](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md) — or run `ocloc . --tokens --classify` on your own repo and see how much generated code was hiding in your line counts.

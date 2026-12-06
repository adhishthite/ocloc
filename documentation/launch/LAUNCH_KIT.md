# ocloc v2.0 — Launch & PR Kit

Positioning: **Bold, verifiable category leader across 3 pillars** — the **fastest** Rust LOC CLI (and fastest overall on `ripgrep` & `cpython`, tied at the top on 53.8K-file `elasticsearch` with 8×–22× lower RAM\*), pure-Rust Git churn & CI gates (3.3×–5.6× faster than `git diff`), and 100M+ tokens/sec LLM context budgeting.

Tone rule across every channel: **confident and sharp, backed by receipts**. Claim "#1 / fastest" where the benchmarks prove it, put the honest asterisk (`*` `scc` edges out wall time by 50 ms on 53.8K-file `elasticsearch` while using 8× more RAM) right in the open, and skip empty buzzwords like *"revolutionary"* or *"game-changer"*.

---

## Pre-Flight Checklist (Before Posting Anywhere)

- [x] GitHub repo description, homepage (`https://crates.io/crates/ocloc`), and 12 topics updated
- [x] `v2.0.0` GitHub Release notes published (all 5 platform binaries + `SHA256SUMS.txt` attached)
- [x] `crates.io` packages live (`ocloc`, `ocloc-core`, `ocloc-git` v2.0.0)
- [x] Visual assets generated in `assets/` (`social-preview.png`, `benchmarks.png`, `demo-showcase.png`)
- [ ] **Manual 10-second step**: Upload `assets/social-preview.png` (`1280×640`) at **GitHub Repo → Settings → General → Social preview → Edit → Upload an image**
- [ ] Push README + `assets/` + `Cargo.toml` changes to `main` so README images render live on GitHub (and verify `raw.githubusercontent.com` URLs load)
- [ ] Smoke-test install on a clean shell: `brew tap adhishthite/ocloc && brew install ocloc` and `cargo install ocloc`

---

## Recommended Launch Rollout Schedule

Spreading posts over 4–5 days prevents cross-posting fatigue and lets early GitHub stars + feedback sharpen later posts:

| Day | Channel | Asset to Attach | Best Timing (US / EU overlap) |
|---|---|---|---|
| **Day 1 (Tue/Wed)** | **Show HN** + **X / Bluesky** thread | `benchmarks.png` + `demo-showcase.png` | 13:30–15:00 UTC (9:30–11:00 AM ET) |
| **Day 2 (Wed/Thu)** | **`r/rust`** (architecture focus) + **`r/commandline`** (workflow focus) | `demo-showcase.png` (r/commandline), text post (r/rust) | 14:00–16:00 UTC |
| **Day 3 (Thu/Fri)** | **Long-form blog post** (personal blog / Dev.to) + **Lobste.rs** + **LinkedIn** | `benchmarks.png` + `demo-showcase.png` | 13:00–15:00 UTC |
| **Day 4–5** | **This Week in Rust** PR + **`r/LocalLLaMA` / `r/ClaudeAI`** + `awesome-*` PRs | `demo-showcase.png` | Before Monday TWiR editorial freeze |

---

## 1. Hacker News — Show HN

**Submission URL:** `https://github.com/adhishthite/ocloc`

### Title Options (all under HN's 80-character limit)

1. *(Recommended — bold & verifiable)*
   > `Show HN: ocloc v2 – The fastest* LOC, Git churn, and LLM token CLI in pure Rust` *(79 chars)*
2. *(Numbers-forward)*
   > `Show HN: ocloc v2 – Fastest Rust LOC CLI (2.2× tokei, 13.8 MiB RAM) + Git churn` *(79 chars)*
3. *(3-pillar hook)*
   > `Show HN: ocloc v2 – Fastest* LOC counter, pure-Rust Git churn, LLM token budgets` *(80 chars)*

### Author's First Comment (post immediately after submitting)

> Hi HN — I'm the author of `ocloc` ("oh-clock"). I just shipped v2.0.0, a ground-up rewrite into a 3-crate pure-Rust workspace (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C or OpenSSL dependencies.
>
> First, addressing the asterisk upfront: on Apple M1 Pro (strictly serial interleaved warm cache), `ocloc` is **fastest overall** on `ripgrep` (11.2 ms) and `cpython` (92.6 ms), **fastest pure-Rust LOC CLI across the board** (1.24×–2.18× faster than `tokei 15.0`), and **3.3×–5.6× faster than native `git diff --numstat -M`** on 500-file diffs. On 53.8K-file `elasticsearch`, `scc 4.1` edges us out by ~50 ms (1.24s vs 1.29s / 1.33s `--all`) while using **8× more RAM** (110.6 MiB vs `ocloc`'s 13.8 MiB). That speed + memory envelope is what we optimized for.
>
> I originally built v0.x as a quick `cloc` alternative, then realized I kept bolting on two other scripts in every repo: one to measure real code churn in PRs (ignoring comments, lockfiles, and reformatting) and another to estimate whether a directory or diff fits into an LLM context window. v2 combines all three on top of one lexical scanner:
>
> **1. Fast, low-memory LOC scanning (196 languages)**
> - `languages.toml` compiles at build time (`build.rs`) into static `.rodata` tables, PHF maps, and precomputed SIMD nibble lookup tables (`const fn Syntax::build`).
> - A 3-tier byte-level scanner dispatches plain formats (JSON/CSV) to `memchr`, line-comment-only formats to a fast prefix check, and full languages to a state machine using 32-byte unrolled NEON (`vqtbl1q_u8`) / AVX2 & SSSE3 (`pshufb`) exact nibble-LUTs. `scanner/simd.rs` is the only file allowing `unsafe` in the workspace and is differentially tested against the scalar reference across all 196 language trigger sets.
> - Files ≤ 1 MiB reuse a worker buffer; files > 1 MiB switch to a 64 KiB `StreamingScanner` with O(1) memory. A 50 MB single-line minified JS file scans in 45.8 ms using 3.77 MiB RSS.
> - On `elastic/elasticsearch` (53.8K files, 9.64M lines, 805 MB on disk, Apple M1 Pro, strictly serial warm cache): `ocloc` finishes in 1.29s (1.33s with `--all`) using **13.8 MiB RAM**, compared to `tokei 15.0` (1.61s, 94.1 MiB), `scc 4.1` (1.24s, 110.6 MiB), and `cloc 2.12` (110.9s, 308.5 MiB). On `python/cpython` (3.13M lines), `ocloc --all` runs in 92.6 ms vs `scc` 118.4 ms and `tokei` 202.1 ms.
> - By default, `ocloc` classifies files into `Source / Test / Docs / Config / Generated / Vendored / Minified` and moves generated/vendored/minified bloat into a visible footer instead of inflating totals (`--all` includes them, matching `scc` within 0.05%–0.06%).
>
> **2. Pure-Rust Git churn, history, hotspots & CI gates (`gix` + `imara-diff`)**
> - 100% read-only (never writes loose objects to `.git/objects`, never shells out to `git`, works on bare repos and annotated tags).
> - Two-pass rename detection (exact OID map + bounded line-hash inverted index) + parallel Rayon workers + `imara-diff` Histogram alignment track physical churn, net delta, and lexical reclassifications (code ↔ comment).
> - On 500-file diffs with 100 edited renames, `ocloc diff` runs in 29.2 ms vs 163.6 ms for `git diff --numstat -M` (5.6× faster), and supports CI threshold exit code `2` (`--max-code-added`, `--max-code-churn`, `--min-test-ratio`, `--format github`).
> - Also includes `ocloc compare`, `ocloc --rev`, OID-memoized `ocloc history`, and rename-tracking `ocloc hotspots`.
>
> **3. LLM context budgeting & codebase auditing**
> - Single-pass `--tokens` estimator runs at 100M+ tokens/sec (opt-in exact OpenAI `o200k`/`cl100k` BPE behind `--features tokens-exact`).
> - `ocloc context --merge-base origin/main --budget 64k` packs the highest-priority changed + source files into a token budget (measuring actual serialized payload framing and reporting why omitted files didn't fit).
> - `ocloc brief` outputs a <2K-token repo briefing; `ocloc tree` gives a proportional Unicode bar explorer; `ocloc explain file.rs` audits detection rules and line-by-line lexical classification.
>
> Install via `cargo install ocloc`, `brew tap adhishthite/ocloc && brew install ocloc`, or prebuilt binaries on GitHub Releases. Happy to answer questions on the SIMD scanner, `gix` edge cases, or benchmark methodology!

### HN Tough-Question Cheat Sheet (Ready Replies)

- **"Why is `scc` 50 ms faster on Elasticsearch?"**
  `scc` is a seriously well-tuned Go tool and beats `ocloc` by ~4% on wall time on `elasticsearch` (1.24s vs 1.29s default / 1.33s `--all`). Where `ocloc` trades ~50 ms of wall time is keeping peak RSS at **13.8 MiB vs `scc`'s 110.6 MiB (8× lower)** by streaming large files in 64 KiB chunks and avoiding per-file allocations/GC heap growth, while being faster than `scc` on `ripgrep` (11.2 ms vs 16.0 ms) and `cpython` (92.6 ms vs 118.4 ms).
- **"Why not exact BPE tokens by default?"**
  Running exact BPE over 100M+ tokens is an order of magnitude slower and embeds multi-megabyte vocabulary tables. For 95% of context budgeting ("is this directory 40K or 400K tokens?"), our single-pass calibrated estimator runs in the same lexical pass at 100M+ tok/s with zero extra memory. Whenever you need exact billing/hard-cap counts, `--features tokens-exact` enables `bpe-openai` (`o200k_base` / `cl100k_base`).
- **"Why is MSRV Rust 1.95?"**
  Edition 2024 + `gix` 0.91 + modern stdlib features. Prebuilt binaries for macOS/Linux (x86_64 + arm64) and Windows are published on every release so users on older distro toolchains don't need to compile from source.
- **"How do you handle tricky comments/strings (Python docstrings, raw strings, nested block comments, `// /*`)?"**
  The Tier 2 scanner is a proper byte-level state machine, not line regexes. Strings (`"**/*.{}"`) and line comments (`// /*`) never poison block-comment state; Rust/Kotlin/Swift/Haskell nested block comments track nesting depth; Python/Elixir statement-position triple-quoted strings count as `comment` (plus `doc` sub-count) while assigned triple-quoted strings count as `code` (override with `--docstrings=code`). And if any file ever looks surprising, `ocloc explain <file>` prints the exact classification of every single line.

---

## 2. Reddit — `r/rust`

**Title:**
> `ocloc v2.0: The fastest Rust LOC counter (2.18× tokei, 13.8 MiB RAM on 54K files), pure-Rust Git churn (gix), and LLM token CLI`

**Body:**

I just released **ocloc v2.0.0** ([GitHub](https://github.com/adhishthite/ocloc) · [crates.io](https://crates.io/crates/ocloc)), a full rewrite of my Rust lines-of-code CLI into a 3-crate pure-Rust workspace (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C/OpenSSL dependencies.

### Architecture highlights (the fun Rust parts)

- **Zero-runtime-parsing language registry (`ocloc-core/build.rs`)**: All 196 built-in languages live in `languages.toml`. `build.rs` validates extension/filename/shebang collisions at compile time and emits static PHF maps plus `const fn Syntax::build(...)` tables — including precomputed SIMD nibble LUTs baked directly into `.rodata` (~3–4 ms cold launch).
- **3-tier SIMD & streaming scanner (`#![deny(unsafe_code)]` everywhere except `scanner/simd.rs`)**:
  - Tier 0 (Plain: JSON, CSV, Text): `memchr('\n')` + ASCII whitespace (~1.85 GB/s per core).
  - Tier 1 (LineOnly: Make, INI, Dockerfile): first-token check + `memchr('\n')`.
  - Tier 2 (Full lexer): `Mode::Code` skips straight to trigger bytes via `memchr1/2/3` (1–3 triggers) or **exact 8-bit nibble-LUT SIMD** (4–16 triggers) using 32-byte unrolled `aarch64` NEON (`vqtbl1q_u8` + `vmaxvq_u8`) and runtime-dispatched `x86_64` AVX2/SSSE3 (`pshufb`). Differentially tested against the scalar `[bool; 256]` reference for every one of the 196 built-in languages.
  - Files ≤ 1 MiB reuse a worker buffer; files > 1 MiB stream through 64 KiB chunks in O(1) RAM (50 MB single-line minified JS scans in 45.8 ms using 3.77 MiB RSS).
- **Zero-hash worker aggregation**: Parallel `ignore::WalkParallel` uses `d_type` directly (no extra `stat()` calls) and aggregates into a flat worker-local `Vec<Accum>` indexed by `lang_id * 7 + class`, merging once on worker exit.
- **100% read-only pure-Rust Git engine (`ocloc-git`)**: Built on `gix` 0.91 (local-only features) + `imara-diff` 0.2 (Histogram) + `rayon` with `#![deny(unsafe_code)]`. Supports `ocloc diff` (physical churn + net + lexical reclassification + 2-pass rename detection + exit-code `2` CI gates), `ocloc --rev`, `ocloc compare`, OID-memoized `ocloc history`, and active-lineage `ocloc hotspots`.
- **Optional feature flags**: `--no-default-features` strips Git for a ~2.5 MiB scan-only binary; `--features tokens-exact` adds exact OpenAI BPE (`o200k`/`cl100k`) alongside the default 100M+ tok/s single-pass estimator.

### Benchmarks (Apple M1 Pro, 8 cores, strictly serial interleaved warm cache)

| Repository | `ocloc` (default) | `ocloc --all` | `tokei 15.0` | `scc 4.1` | `cloc 2.12` |
|---|---:|---:|---:|---:|---:|
| `BurntSushi/ripgrep` (76K lines) | **11.2 ms** *(8.4 MiB)* | **11.2 ms** *(8.3 MiB)* | 14.4 ms *(7.5 MiB)* | 16.0 ms *(26.2 MiB)* | 1,495 ms *(35.9 MiB)* |
| `python/cpython` (3.13M lines) | **97.1 ms** *(19.4 MiB)* | **92.6 ms** *(19.0 MiB)* | 202.1 ms *(24.4 MiB)* | 118.4 ms *(54.7 MiB)* | 10,610 ms *(96.8 MiB)* |
| `elastic/elasticsearch` (53.8K files, 9.64M lines) | **1.29 s** *(13.8 MiB)* | **1.33 s** *(14.5 MiB)* | 1.61 s *(94.1 MiB)* | **1.24 s** *(110.6 MiB)* | 110.9 s *(308.5 MiB)* |

500-file Git diff (100A/200M/100D/100R edited renames): `ocloc diff` **29.2 ms** vs `git diff --numstat -M` **163.6 ms** (**5.60× faster**).

Both `ocloc-core` and `ocloc-git` are published as standalone library crates if you ever want a zero-dep Rust LOC/language scanner or read-only `gix` churn analyzer in your own tool.

Architecture deep dive with Mermaid diagrams: [documentation/ARCHITECTURE.md](https://github.com/adhishthite/ocloc/blob/main/documentation/ARCHITECTURE.md)

Would love feedback from the Rust community — especially on the SIMD nibble-LUT approach, `gix` edge cases, or language definitions you'd like added!

---

## 3. Reddit — `r/commandline`

**Post type:** Image post (attach `assets/demo-showcase.png` + `assets/benchmarks.png` as gallery)

**Title:**
> `ocloc v2.0 – A pure-Rust CLI for lines of code, directory token trees, Git churn/hotspots, and line-by-line lexical auditing`

**Caption / Top Comment:**

I just released `ocloc` v2.0 ([github.com/adhishthite/ocloc](https://github.com/adhishthite/ocloc)), a single-binary CLI that combines three things I use in the terminal every day:

1. **Fast, noise-free LOC counting (196 languages)** — automatically separates `Generated`, `Vendored`, and `Minified` files (`Cargo.lock`, `package-lock.json`, `vendor/`, `node_modules/`, `@generated`, minified bundles) into a footer instead of inflating your stats (`--all` includes them). Scans `cpython` in 92.6 ms and 53.8K-file `elasticsearch` in 1.29 s using 13.8 MiB RAM.
2. **Git churn, history, hotspots & CI gates** — `ocloc diff --merge-base origin/main`, `ocloc diff --staged`, `ocloc history --interval monthly --format html`, and `ocloc hotspots --since-days 90`. Runs 3.3×–5.6× faster than `git diff --numstat -M` without shelling out to `git`.
3. **Terminal exploration & LLM token budgets** — `ocloc tree . --depth 2 --tokens`, `ocloc brief .` (compact repo summary), `ocloc context --budget 64k` (packs changed + source files into a token budget), and `ocloc explain file.rs` (shows why a file was detected and how every single line was classified).

Outputs in `table`, `json`, `ndjson`, `csv`, `md`, `github`, and offline interactive `html` treemap/charts.

Install: `cargo install ocloc`, `brew tap adhishthite/ocloc && brew install ocloc`, or download a prebuilt binary from [GitHub Releases](https://github.com/adhishthite/ocloc/releases).

---

## 4. Reddit — `r/LocalLLaMA` / `r/ClaudeAI` (AI Dev Workflow Angle)

**Title:**
> `Built a 100M+ tokens/sec CLI to budget LLM context windows, pack changed files, and generate <2K-token repo briefs (ocloc v2)`

**Body:**

When working with coding agents or pasting codebases into long-context models, two annoying things happen constantly:
1. Lockfiles, vendored folders, and minified bundles silently eat half your token budget.
2. You don't know which directories or PR changes actually fit inside a 64K / 200K window until after you serialize everything.

I just shipped **ocloc v2.0** ([github.com/adhishthite/ocloc](https://github.com/adhishthite/ocloc)), an open-source pure-Rust CLI for LOC, Git churn, and LLM context budgeting. The parts specifically built for AI coding workflows:

- **`ocloc . --tokens --budget 200k`**: Automatically ignores generated/vendored/minified bloat and estimates token counts in a single pass at **100M+ tokens/sec** (26.9M tokens on `cpython` in 162 ms; 103.6M tokens on `elasticsearch` in 1.29 s). Need exact OpenAI `o200k`/`cl100k` BPE counts? Build with `--features tokens-exact` and pass `--tokens=o200k`.
- **`ocloc tree . --depth 2 --tokens --sort tokens`**: Instantly see which subdirectories are eating your context window with proportional bars.
- **`ocloc context --merge-base origin/main --budget 64k --reserve 8k --format json`**: Packs the highest-priority changed + source files into your target budget, measures actual serialized framing overhead, and tells you why omitted files didn't fit.
- **`ocloc brief . --format markdown`**: Generates a compact (<2K tokens) architectural briefing of any repo (build systems, test ratio, top languages, top directories) you can drop straight into a system prompt or agent session.

Zero runtime dependencies (single native binary via `cargo install ocloc`, Homebrew, or GitHub Releases). Curious what other context-budgeting primitives people wish existed in a CLI!

---

## 5. X / Twitter Launch Thread (6 Posts)

### Tweet 1 *(Attach `assets/social-preview.png`)*
> Meet ocloc v2.0 — the fastest* LOC, Git churn, and LLM context-budget CLI in pure Rust.
>
> • Fastest overall on ripgrep & cpython (up to 2.18× faster than tokei)
> • 13.8 MiB RAM on 53.8K-file Elasticsearch (8×–22× less RAM)
> • 5.6× faster than `git diff --numstat -M`
>
> *Benchmarks + how we built it 🧵👇
> https://github.com/adhishthite/ocloc

### Tweet 2 *(Attach `assets/benchmarks.png`)*
> Speed + memory on real repos (M1 Pro, strictly serial warm cache):
>
> • ripgrep: 11.2 ms (vs tokei 14.4 ms, scc 16.0 ms)
> • cpython (3.13M LOC): 92.6 ms (2.18× faster than tokei)
> • elasticsearch (53.8K files / 805 MB): 1.29s in **13.8 MiB RAM** (vs tokei 94 MiB, scc 111 MiB, cloc 308 MiB)

### Tweet 3 *(Attach `assets/demo-showcase.png`)*
> No more inflated counts from lockfiles or minified bundles:
>
> ocloc classifies Source / Test / Docs / Config / Generated / Vendored / Minified automatically and moves noise into a visible footer (--all to include).
>
> Plus `ocloc tree` and `ocloc explain <file>` to audit every single line.

### Tweet 4
> Built-in Git intelligence powered by `gix` + `imara-diff` (100% read-only, zero `git` subprocesses):
>
> • 3.3×–5.6× faster than `git diff --numstat -M` on 500-file diffs
> • Tracks physical churn, net LOC & code↔comment reclassifications
> • CI PR gates (exit code 2) + `--format github` annotations
> • `ocloc history` & rename-tracking `ocloc hotspots`

### Tweet 5
> Built for AI coding workflows too:
>
> • `ocloc . --tokens --budget 200k` (100M+ tok/s; optional exact OpenAI o200k/cl100k BPE)
> • `ocloc context --merge-base origin/main --budget 64k` (packs changed + source files)
> • `ocloc brief .` (<2K-token repo overview for agents)

### Tweet 6
> How is it that lean?
>
> • Compile-time PHF language tables (`build.rs` + `const fn`)
> • 3-tier scanner w/ 32-byte NEON & AVX2 exact nibble-LUTs (`#![deny(unsafe_code)]` everywhere else)
> • O(1)-RAM 64 KiB streaming for files > 1 MiB
>
> Try it:
> `cargo install ocloc`
> `brew tap adhishthite/ocloc && brew install ocloc`

---

## 6. Bluesky / Mastodon Launch Post

### Post 1 *(Attach `assets/benchmarks.png`)*
> Shipped ocloc v2.0 — the fastest* LOC counter, Git churn/CI gate, and LLM context-budget CLI in pure Rust.
>
> Fastest overall on ripgrep (11.2 ms) & cpython (92.6 ms; 2.18× > tokei), and scans 53.8K-file Elasticsearch in 1.29s using just **13.8 MiB RAM** (vs tokei 94 MiB, scc 111 MiB, cloc 308 MiB).
>
> https://github.com/adhishthite/ocloc

### Post 2 *(Attach `assets/demo-showcase.png`)*
> Under the hood: compile-time PHF tables, 32-byte NEON/AVX2 nibble-LUT SIMD lexer (only `unsafe` file in the workspace), O(1)-RAM streaming for >1 MiB files, and a read-only `gix` + `imara-diff` Git engine that's 3.3×–5.6× faster than `git diff --numstat -M`.
>
> Also ships `ocloc tree`, `hotspots`, `history`, `explain`, `context`, and `brief` in 7 output formats (including offline HTML treemaps).
>
> `cargo install ocloc` #rust #rustlang #cli #opensource

---

## 7. LinkedIn Post (Engineering & CI Focus)

*(Attach `assets/benchmarks.png`)*

> Just shipped **ocloc v2.0** — the fastest* open-source Rust CLI for codebase metrics, Git PR churn gates, and LLM context budgeting.
>
> Most teams still juggle three separate tools for understanding a codebase: a LOC counter that gets skewed by lockfiles and generated code, ad-hoc `git diff` scripts in CI to flag oversized PRs, and manual guesswork to fit repo context into an LLM window.
>
> `ocloc` v2 brings all three into one zero-dependency native binary:
>
> • **196-language SIMD scanner** — 1.24×–2.18× faster than `tokei` and up to **8×–22× lower RAM** at scale (13.8 MiB RSS across Elasticsearch's 53.8K files / 9.64M lines). Automatically separates Generated, Vendored, and Minified noise from real source lines.
> • **Pure-Rust Git intelligence (`gix` + `imara-diff`)** — 3.3×–5.6× faster than `git diff --numstat -M`, with hunk-level code vs. comment churn, rename-tracking maintenance hotspots, and drop-in GitHub Actions PR gates (`--max-code-added`, `--min-test-ratio`, `--format github`).
> • **AI workflow primitives** — 100M+ tokens/sec context budgeting (`--tokens`, `--budget`), `ocloc context` budget packing, and `ocloc brief` for compact architectural summaries.
>
> MIT licensed, single binary for macOS / Linux / Windows (zero C or OpenSSL toolchains).
>
> Repo & benchmarks: https://github.com/adhishthite/ocloc
>
> #Rust #DeveloperTools #OpenSource #CLI #DevOps #AI #SoftwareEngineering

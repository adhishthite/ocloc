# ocloc

[![CI](https://github.com/adhishthite/ocloc/actions/workflows/ci.yml/badge.svg)](https://github.com/adhishthite/ocloc/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/ocloc.svg)](https://crates.io/crates/ocloc)
[![Docs.rs](https://docs.rs/ocloc/badge.svg)](https://docs.rs/ocloc)
[![License: MIT](https://img.shields.io/crates/l/ocloc.svg)](https://github.com/adhishthite/ocloc/blob/main/LICENSE)
[![MSRV 1.95](https://img.shields.io/badge/MSRV-1.95-orange.svg)](https://github.com/adhishthite/ocloc/blob/main/Cargo.toml)

**The fastest Rust lines-of-code, Git churn, and LLM context-budget CLI.**

`ocloc` (pronounced *"oh-clock"*) combines a SIMD-accelerated byte-level lexer for **196 built-in languages**, pure-Rust Git diff/history/hotspot intelligence (`gix` + `imara-diff`), and built-in LLM token and context-window budgeting—packaged in a single dependency-free native binary with **zero C or OpenSSL toolchains**.

- **Fastest overall on `ripgrep` & `cpython`, fastest Rust LOC CLI across the board**: **1.24×–2.18× faster than `tokei`**, **85×–134× faster than `cloc`**, and beats `scc` on small & large repos while staying within 4% on 53.8K-file `elasticsearch` at **8× lower RAM**.
- **Up to 8×–22× lower memory at scale**: scans 805 MB / 53.8K-file `elasticsearch` in **13.8 MiB RAM** (vs. `tokei` 94 MiB, `scc` 111 MiB, `cloc` 308 MiB).
- **3.3×–5.6× faster than native `git diff --numstat -M`** on 500-file diffs—with true hunk-level code/comment/blank churn, lexical reclassification tracking, and CI exit-code gates.
- **Built for modern AI-assisted and CI workflows**: automatic `Generated`/`Vendored`/`Minified` filtering, **100M+ tokens/sec** context budgeting (`--tokens`, `--budget`, `ocloc context`, `ocloc brief`), `ocloc tree`, `ocloc history`, `ocloc hotspots`, and line-by-line auditing via `ocloc explain`.

![ocloc v2.0 showcase across source summary, directory tree, Git diff, hotspots, and line-by-line explain](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/demo-showcase.png)

---

## Benchmarks

![ocloc v2.0 performance and peak memory benchmarks vs tokei, scc, cloc, and git diff](https://raw.githubusercontent.com/adhishthite/ocloc/main/assets/benchmarks.png)

Measured **strictly serially** (interleaved round-by-round, warm cache) on an Apple M1 Pro (8 cores, 32 GiB RAM, macOS arm64) comparing `ocloc 2.0.0`, `tokei 15.0.0`, `scc 4.1.0`, and `cloc 2.12`. Pass `--all` to `ocloc` for an apples-to-apples total including generated, vendored, and minified files.

### Real-World Repositories

| Repository | Scale | `ocloc` (default) | `ocloc --all` | `tokei 15.0.0` | `scc 4.1.0` | `cloc 2.12` |
|---|---|---:|---:|---:|---:|---:|
| **`BurntSushi/ripgrep`** (`3e85c6c148`) | 178 files · 76K lines | **11.2 ms** *(8.4 MiB)* | **11.2 ms** *(8.3 MiB)* | 14.4 ms *(7.5 MiB)* | 16.0 ms *(26.2 MiB)* | 1,495 ms *(35.9 MiB)* |
| **`python/cpython`** (`c76d734c1d`) | 5.3K files · 3.13M lines | **97.1 ms** *(19.4 MiB)* | **92.6 ms** *(19.0 MiB)* | 202.1 ms *(24.4 MiB)* | 118.4 ms *(54.7 MiB)* | 10,610 ms *(96.8 MiB)* |
| **`elastic/elasticsearch`** (`be75010224`) | 53.8K files · 9.64M lines | **1.29 s** *(13.8 MiB)* | **1.33 s** *(14.5 MiB)* | 1.61 s *(94.1 MiB)* | **1.24 s** *(110.6 MiB)* | 110.9 s *(308.5 MiB)* |

- **Line-count parity**: `ocloc --all` totals match `scc` within **0.05%–0.06%** on `cpython` and `elasticsearch`.
- **Noise reduction by default**: On `cpython` and `elasticsearch`, `ocloc`'s default summary automatically separates **299K** and **402K** lines of generated/vendored/minified files into a visible footer.
- **Token throughput**: `ocloc --tokens` processes **26.9M tokens** (`cpython`) in **162 ms** and **103.6M tokens** (`elasticsearch`) in **1.29 s**.
- **Full 16-repo transparent baseline**: See [documentation/BENCHMARKS.md](https://github.com/adhishthite/ocloc/blob/main/documentation/BENCHMARKS.md) for best-of-5 runs across `torvalds/linux` (85.3K files: **#1 fastest at 2.76 s in 19.2 MiB RAM** vs. `scc` 269 MiB / `tokei` 630 MiB), `pingdotgg/t3code` (**4.9× faster than `scc`**), `microsoft/vscode`, `vercel/next.js`, `kubernetes/kubernetes`, `zed-industries/zed`, `laravel/framework`, plus repos where `scc`/`tokei` currently lead (`microsoft/TypeScript`, `rust-lang/rust`, `llvm/llvm-project`, `tensorflow/tensorflow`).

### Git Diff & Large-File Throughput

| Workload | `ocloc 2.0.0` | Reference |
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

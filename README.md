# ocloc v2

**Fast, accurate lines-of-code, Git churn, and LLM context-budget CLI written in pure Rust.**

`ocloc` (pronounced "oh-clock") combines a SIMD-accelerated byte-level lexer for **196 built-in languages**, pure-Rust Git intelligence (`gix` + `imara-diff`), and AI-native token/context budgeting into a single zero-C-dependency binary.

## Key Capabilities

- **Fast & Lean**: Compile-time perfect-hash language tables (~3 ms cold start), single-open thread-local I/O, NEON/AVX2 SIMD `find_any` scanning (>3 GB/s on large files, ~99k files/sec on small files), and O(1)-memory streaming for large files (> 1 MiB).
- **Accurate & Auditable**: Real lexical state machine (strings, raw strings, nested comments, heredocs, docstrings, embedded HTML/Vue/Svelte/Astro/Markdown, UTF-8/UTF-16 BOM, binary skipping, content disambiguation for `.h`/`.m`/`.v`/`.pl`/`.ts`). Audit any file line-by-line with `ocloc explain <file>`.
- **Smart File Classification**: Automatically distinguishes `Source`, `Test`, `Docs`, `Config`, `Generated`, `Vendored`, and `Minified`. Generated, vendored, and minified files are hidden from headline totals by default with a clear footer—pass `--all` to include them (for parity with `tokei`/`cloc`).
- **True Hunk-Level Git Intelligence**: Parallel `ocloc diff` (physical churn + inventory net + reclassification, zero writes to `.git/objects`), `ocloc --rev` & `ocloc compare` (works on bare repos), OID-memoized `ocloc history`, and rename-tracking `ocloc hotspots`.
- **LLM Context & Token Workflows**: Single-pass `--tokens` estimator (`≈`, ~14% overhead), optional exact BPE (`--features tokens-exact`), `--budget 200k`, change-aware `ocloc context`, and <2K-token agent-ready `ocloc brief`.
- **7 Deterministic Formats**: `--format table|json|ndjson|csv|md|html|github` (plus `--json` and `--csv` aliases), including an offline interactive HTML treemap and history trend chart.

## Installation

Requires Rust ≥ 1.95.

```bash
# Default build (includes pure-Rust Git intelligence, zero OpenSSL/C toolchains)
cargo install --path .

# Scan-only minimal build (no Git dependency)
cargo install --path . --no-default-features

# Include exact OpenAI BPE tokenizers (o200k_base / cl100k_base)
cargo install --path . --features tokens-exact
```

## Quick Start

```bash
# Count current repository (hides generated/vendored/minified with a footer)
ocloc .

# Include generated/vendored/minified files and count docstrings as code
ocloc . --all --docstrings=code

# Show token estimates, context budget %, and Source/Test/Docs/Config breakdown
ocloc . --tokens --budget 200k --classify

# Proportional directory tree explorer
ocloc tree . --depth 2 --tokens

# Hunk-accurate Git diff with CI policy gates (exit code 2 on violation, 1 on error)
ocloc diff --merge-base origin/main --max-code-added 800 --max-code-added-lang Rust:500,Python:200 --fail-on-threshold
ocloc diff --staged --format markdown --by-file

# Inspect any commit or tag without checking it out
ocloc --rev v2.0.0 --format json
ocloc compare v1.0.0 v2.0.0

# Repository history trends and churn × complexity hotspots
ocloc history --interval monthly --max-points 12
ocloc hotspots --since-days 90 --top 15

# LLM context-window planner & agent onboarding brief
ocloc context --merge-base origin/main --budget 64k
ocloc brief .

# Audit language detection and per-line classification on any file
ocloc explain src/main.rs --lines 1..40

# Inspect all 196 built-in languages or generate shell completions
ocloc languages --search rust
ocloc completions zsh > _ocloc
```

## Configuration (`.ocloc.toml`)

`ocloc` loads `~/.config/ocloc/config.toml` and project `.ocloc.toml` (CLI flags take highest precedence). Inspect resolved settings with `ocloc config --print`.

```toml
exclude = ["fixtures/**", "*.snap"]
docstrings = "comment" # or "code"
all = false

[diff]
fail_on_threshold = true

[diff.policy]
max_code_added = 1000
max_code_churn = 2500
min_test_ratio = 0.2
max_code_added_lang = ["Rust:600", "TypeScript:600"]

[languages.MyDSL]
extensions = ["mydsl"]
line_comments = ["//"]
block_comments = [["/*", "*/"]]
```

## Development

```bash
cargo test --workspace
cargo test --no-default-features -p ocloc
cargo test --features tokens-exact -p ocloc
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

## License

MIT — see [LICENSE](LICENSE).

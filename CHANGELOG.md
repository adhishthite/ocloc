# Changelog

All notable changes to this project will be documented in this file.

The format is based on Keep a Changelog and adheres to Semantic Versioning.

## [2.1.0] - 2026-12-06

### Added
- `ocloc_git::blobs` (Unix): a stat-validated reader that serves unmodified tracked files from Git packs (`WorktreeBlobs::discover`, `discover_with_max_packs`, `pack_count`, `is_disabled`, `BlobReader`). It is read-only, uses no `git` subprocess, and falls back to normal disk reads whenever content parity cannot be established from the index, pack, and active attribute/config sources (racy entries, filters, line-ending conversion, `refs/replace/*`, non-`files` ref backends such as reftable, untrusted repositories, or low descriptor limits; an already-deleted untracked `.gitattributes` from an earlier checkout is not detectable after the fact).
- `OCLOC_GIT_OBJECTS=0|1` and `ScanConfig::git_objects`: choose between pack reads and plain file reads. The default is on for macOS and off elsewhere.
- Tests for wide directories, overlapping scan roots, symlink following, user-defined language registries, low descriptor limits, and pack reads versus disk reads.

### Changed
- Scans of Git work trees on macOS read unmodified tracked files from packs, paired with bounded inline work stealing, Unix `openat` sibling opens, and `ocloc-core` detection/lexer fast paths. JSON output is bit-identical to plain reads across all tested repositories (6/6 macOS, 16/16 Linux). On Apple M1 Pro (5-round medians): `TypeScript` fell from 1.25 s to 0.27 s (20.5 MiB RSS), `rust-lang/rust` from 1.26 s to 0.29 s, `torvalds/linux` from 1.97 s to 0.70 s, and `llvm/llvm-project` from 4.42 s to 1.20 s. On Linux x86_64 (8-vCPU & 2-vCPU, pack reads off by default), the walker and core fast paths cut median wall time by 30–50% across all 16 repos with 16/16 exact parity.
- Bounded inline work stealing: once about 16 files per worker are queued, the thread that lists a directory scans further files itself, so a wide directory no longer queues every path.
- On Unix, a worker opens consecutive files of one directory with `openat` on a cached directory descriptor. The scan reads `RLIMIT_NOFILE`, caps total open Git pack descriptors across scan roots within the limit, and sizes inline scanning and cached directory descriptors from the remaining budget (`FdPlan`).
- `ocloc-core` fast paths: allocation-free path probe, content detection for both unresolved cases (unknown extension and no extension), per-directory class flags, and a single minification test inside the scan pass. Class results are identical to the previous release (including files that start with a byte-order mark).
- `Registry` is now `Clone` (the user overlay is shared through `Arc`).
- Worker read buffers are shrunk back to 64 KiB after any large read, including failed reads.

### Fixed
- Overlapping scan roots (for example `ocloc /repo /repo/a`) now resolve each file against the deepest root that contains it, so a file cannot be read through a parent root before that root has checked the directory for an untracked `.gitattributes` filter.

## [2.0.0] - 2026-12-06

### Added
- **3-crate pure-Rust workspace** (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C/OpenSSL dependencies (`--no-default-features` builds a 2.5 MiB scan-only binary) and `#![deny(unsafe_code)]` everywhere outside the differentially-tested SIMD scanner kernel.
- **196 built-in languages** compiled at build time into static PHF lookup tables (`languages.toml` + `build.rs`), plus custom user languages in `.ocloc.toml`.
- **Byte-level SIMD-accelerated lexical scanner** (32-byte unrolled NEON `vqtbl1q_u8` + x86_64 AVX2/SSSE3 `pshufb` exact nibble-LUTs): handles strings, raw strings, escapes, nested block comments, heredocs, Python/Elixir docstrings (`--docstrings comment|code`), embedded languages (HTML/Vue/Svelte/Astro/Markdown via `--embedded nested|split|ignore`), UTF-8/UTF-16 BOMs, binary detection, and O(1)-memory streaming for files over 1 MiB (`WHOLE_MAX = 1 MiB`).
- **Automatic file classification**: `Source`, `Test`, `Docs`, `Config`, `Generated`, `Vendored`, and `Minified` (generated/vendored/minified excluded from headline totals with a visible footer; pass `--all` to include).
- **LLM token counting & context budgeting**: single-pass fast `--tokens` estimator (`≈`), optional exact BPE (`--features tokens-exact` for `o200k`/`cl100k`), `--budget`, `ocloc context`, and `ocloc brief`.
- **Next-gen Git intelligence (`gix` + `imara-diff`)**: parallel hunk-accurate `ocloc diff` (physical churn + net + reclassification + two-pass exact-OID / line-hash inverted-index rename detection + CI exit code `2` policy gates), `ocloc --rev`, `ocloc compare`, OID-memoized `ocloc history`, and active-lineage rename-tracking `ocloc hotspots`.
- **New exploration & audit subcommands**: `ocloc tree`, `ocloc explain`, `ocloc languages`, `ocloc config --print`, `ocloc completions`.
- **7 deterministic output formats**: `--format table|json|ndjson|csv|md|html|github` (keeping `--json`, `--csv`, and `--markdown` aliases), including an offline interactive HTML treemap and SVG history trend chart.
- **Cross-platform CI & releases**: multi-OS CI (Linux, macOS, Windows + MSRV 1.95) and Linux ARM64 release artifacts.

### Fixed
- Fixed block-comment state poisoning from string literals (`"**/*.{}"`) and line comments (`// /*`).
- Fixed `--threads` (now wired directly into `ignore::WalkParallel`), `--ignore-file` (proper `.gitignore` semantics), `.git/` pruning, symlink double-counting, `empty_files` accounting, `#!/bin/sh` & `env -S` shebangs, and deterministic `--dedup`.
- Fixed Git diff added-file zeroing, `.git/objects` mutation on `--staged`, subdirectory `--working-tree`, annotated tags, binary files in diffs, UTF-16 diff alignment, and comma-separated `--max-code-added-lang`.

### Changed
- Dropped broken v1 flags (`--ultra`, `--mmap-large`, `--no-mmap`) in favor of automatic hybrid buffered/streaming I/O.
- Bumped MSRV to Rust 1.95.

## [0.5.0] - 2025-09-15

### Changed

- Updated build process and CI workflow optimizations
- Minor improvements to release pipeline

## [0.4.1] - 2025-09-15

### Fixed

- Removed homebrew-ocloc directory from Git tracking to fix CI submodule warnings
- Added homebrew-ocloc to .gitignore to prevent future tracking issues

## [0.4.0] - 2025-09-15

### Added

- Memory-mapping support for large files (>64MB) with automatic fallback
- Ultra-fast mode (`--ultra`/`-u`) that skips comment analysis for maximum speed
- Skip empty files option (`--skip-empty`) to exclude zero-byte files from analysis
- Custom benchmark script with detailed performance metrics
- Enhanced benchmark scripts with configurable runs and comparison tools

### Improved

- Significant performance improvements through memory-mapped I/O for large files
- Optimized analyzer with better buffer reuse and reduced allocations
- More efficient traversal with parallel processing optimizations
- Fixed clippy warnings for better code quality (type complexity, unnecessary clones)

### Changed

- Default behavior now uses memory mapping for files larger than 64MB
- Improved error handling and fallback mechanisms for file reading

## [0.3.1] - 2025-09-15

### Fixed

- Include updated Cargo.lock in the repository to support `--locked` builds in CI.

### Added

- Diff CSV per-file output when `--by-file` is set.
- New flags: `--summary-only`, `--max-total-changed`, `--max-files`, `--fail-on-threshold`.
- JSON now includes `base`/`head` refs with short SHAs; totals include `code_removed`.

### Docs

- README and AGENTS updated for new flags, CSV format, and macOS release notes.

## [0.2.1] - 2025-09-15

### Changed

- Release workflow now publishes macOS-only artifacts (aarch64-apple-darwin, x86_64-apple-darwin).
- CI uses macos-13 for x86_64 builds to avoid cross-compilation issues.

### Docs

- README: add Homebrew install instructions, macOS-only artifact note, CSV diff examples, and rename detection note.
- AGENTS.md: add toolchain requirement (Rust ≥ 1.85) and diff-mode details (per-language thresholds, rename detection, CSV/Markdown outputs).

## [0.2.0] - 2025-09-14

### Added

- Diff mode (`ocloc diff`) with:
  - Range: `--base <rev>`, `--head <rev>`, `--merge-base <rev>`.
  - Index/working: `--staged` (HEAD vs index), `--working-tree` (index vs worktree).
  - Output: `--json`, `--csv`, `--markdown`, with per-file details via `--by-file`.
  - Thresholds: global `--max-code-added <N>` and per-language `--max-code-added-lang LANG:N`.
  - Rename detection (status `R`).
- Makefile helpers: `make diff`, `make diff-json`, `make diff-md` with `BASE`/`HEAD` overrides.
- Enhanced CLI stats and benchmarking.

### Changed

- Language support structure and analyzer improvements; refined table/CSV formatting.

### Tests

- Deterministic integration tests for diff mode, staged/worktree, and renames under `tests/diff_*.rs`.

## [0.1.0] - 2025-09-14

- Initial release
- Core analyzer and language detection
- JSON/CSV/table output
- Parallel traversal and progress bar
- Benchmark scripts and Make targets

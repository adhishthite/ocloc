# Repository Guidelines

## Project Structure & Workspace Layout

`ocloc` v2 is a 3-crate pure-Rust Cargo workspace (Rust edition 2024, MSRV **1.95**):

- `crates/ocloc-core/` — Pure language registry (`languages.toml` + `build.rs` PHF codegen), detection/classification, and 3-tier SIMD/streaming scanner (`#![deny(unsafe_code)]` everywhere except `src/scanner/simd.rs`). Zero filesystem, Git, or CLI dependencies.
- `crates/ocloc-git/` — Pure-Rust Git engine (`gix` + `imara-diff` + `rayon`, `#![deny(unsafe_code)]`): read-only `diff`, `snapshot`/`compare`, OID-memoized `history`, and active-lineage `hotspots`, plus `blobs.rs` (Unix only): a stat-validated reader that serves unmodified tracked files from Git packs, used by the scan engine. Optional via the default-on `git` Cargo feature.
- `src/` — Root `ocloc` CLI & scan engine:
  - `src/engine/` — Parallel walker (`scan.rs`), `tree.rs`, `context.rs`, `brief.rs`, `explain.rs`, and CI `policy.rs`.
  - `src/format/` — Deterministic formatters (`table`, `json`, `ndjson`, `csv`, `markdown`, `github`, `html`).
  - `src/cli/` — `clap` v4 argument parsing and subcommand dispatch.
  - `src/config.rs` — User (`~/.config/ocloc/config.toml`) and project (`.ocloc.toml`) configuration loader.
  - `src/report.rs` — Shared report schema (`schema_version = 2`).
- `tests/` — Integration tests (`tests/engine.rs`, `tests/cli.rs`) and fixtures (`tests/fixtures/`).
- `documentation/` — Architecture guide (`documentation/ARCHITECTURE.md`) and historical v0.x plans (`PLAN1.md`, `PLAN2.md`).

## Build, Test, and Development Commands

- Build: `cargo build` (debug) or `cargo build --release` (fat LTO, stripped).
- While iterating on optimized code, use `make release-dev` (`target/release-dev/ocloc`). It skips fat LTO and rebuilds incrementally. Use `--release` only for benchmarks, final verification, and shipping.
- Feature variants:
  - Scan-only (no Git): `cargo build --release --no-default-features`
  - Exact OpenAI BPE tokenizers: `cargo build --release --features tokens-exact`
- Test everything:
  - `cargo test --workspace`
  - `cargo test --no-default-features -p ocloc`
  - `cargo test --features tokens-exact -p ocloc`
- Lint & format (required before pushing):
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
- Install locally: `cargo install --path .`

## Coding Style & Engineering Guardrails

- Edition: Rust 2024; `rustfmt` defaults; 4-space indentation.
- Keep `ocloc-core` pure (no filesystem/Git/CLI deps) and `ocloc-git` 100% read-only (never write to `.git/objects` and never shell out to `git`).
- In `src/engine/scan.rs`, `WorktreeBlobs::enter_dir` must run for a directory before any `blobs.read` for a file in it or below it. `ignore` guarantees this order (directory callback, then listing, then file work). Do not scan files before their directory callback. Each file resolves to the deepest scan root that contains it.
- Parallel scans must keep working under a low `RLIMIT_NOFILE`: budget open Git pack descriptors (`discover_with_max_packs`) and size inline scanning and cached directory descriptors (`FdPlan`) from the remaining limit, never from the thread count alone.
- Parity rule: `OCLOC_GIT_OBJECTS=0` and `=1` and any `-j` must produce identical JSON (except `elapsed_seconds`), matching the previous release on all single-root and disjoint multi-root scans (overlapping multi-root scans like `ocloc . ./vendor/x` now resolve each file to the deepest containing root so classification is order-independent). The `git_objects` tests in `tests/engine.rs` need the `git` binary on `PATH`.
- No `unsafe` anywhere outside `crates/ocloc-core/src/scanner/simd.rs`, and any SIMD kernel change must keep differential tests against the scalar reference passing for all built-in languages.
- Prefer direct, simple, zero-allocation hot-path code over speculative abstractions.
- Exit codes are part of the CLI contract: `0` = ok, `1` = runtime/usage error, `2` = diff policy violation.

## Adding or Editing a Language

1. Edit `crates/ocloc-core/languages.toml`:
   - Add a `[LanguageName]` entry with `category`, `extensions` (and/or `compound_extensions`, `filenames`, `shebangs`), `line_comments`, `block_comments`, `quotes`, and optional `quirks` / `doc_line` / `doc_block` / `embedded`.
   - `build.rs` validates collisions at compile time and generates static PHF tables and SIMD nibble LUTs automatically.
2. Add unit tests in `crates/ocloc-core/src/lang/` (detection/disambiguation) and `crates/ocloc-core/src/scanner/tests.rs` (comment/string/quirk rules).
3. Run `cargo test -p ocloc-core` (which validates all built-in tables and SIMD equivalence against every language's `code_set`).

## Testing & Benchmarking Hygiene

- Keep integration tests deterministic using `tempfile::tempdir()`; never mutate the host repo or leave temp files behind.
- **Always run performance benchmarks strictly serially** (never concurrently with other builds, tests, or agents) on a clean `--release` binary.

## Commit & Pull Request Guidelines

- Use Conventional Commits: `feat:`, `fix:`, `perf:`, `refactor:`, `test:`, `docs:`, `chore:`.
- Ensure `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and all three test matrices (default, `--no-default-features`, `--features tokens-exact`) pass before pushing.

# ocloc Architecture

This document describes the architecture, data flow, and performance design of `ocloc`.

## Workspace & Crate Boundaries

```mermaid
flowchart TB
    subgraph CLI["ocloc (root crate · binary + library)"]
        direction LR
        Args["src/cli/ (clap v4)"]
        Config["src/config.rs (.ocloc.toml)"]
        Engine["src/engine/ (WalkParallel · tree · context · brief · explain · policy)"]
        Report["src/report.rs (schema_version = 2)"]
        Format["src/format/ (table · json · ndjson · csv · md · github · html)"]
        Args --> Config --> Engine --> Report --> Format
    end

    subgraph Git["ocloc-git (optional feature: git, default on)"]
        direction LR
        Repo["repo.rs (gix ThreadSafeRepository)"]
        Diff["diff.rs (imara-diff Histogram + 2-pass renames)"]
        Snap["snapshot.rs (--rev · compare)"]
        Hist["history.rs (OID cache) & hotspots.rs (active lineage)"]
        Blobs["blobs.rs (stat-validated pack reads · Unix)"]
        Repo --> Diff
        Repo --> Snap
        Repo --> Hist
        Repo --> Blobs
    end

    subgraph Core["ocloc-core (pure · zero fs/git/CLI · #![deny(unsafe_code)] except simd.rs)"]
        direction LR
        Build["languages.toml -> build.rs (PHF maps + const Syntax)"]
        Lang["lang/ (detect · disambiguate · classify)"]
        Scan["scanner/ (3-tier SIMD/SWAR · StreamingScanner · tokens · complexity)"]
        Build --> Lang --> Scan
    end

    BPE["bpe-openai (optional feature: tokens-exact)"]

    Engine --> Core
    Engine -. "feature = git" .-> Git
    Engine -. "feature = tokens-exact" .-> BPE
    Git --> Core
```

```text
ocloc/
├── Cargo.toml                   # Workspace root + `ocloc` binary/library crate
├── crates/
│   ├── ocloc-core/              # Pure embeddable scanner & 196-language registry (no fs, no git, no CLI)
│   │   ├── build.rs             # Compiles languages.toml -> static const tables + PHF maps
│   │   ├── languages.toml       # 196 declarative language definitions
│   │   └── src/
│   │       ├── lang/            # LangId(u16), Syntax, Registry, detect, disambiguate, classify
│   │       └── scanner/         # 3-tier scanner, NEON/AVX2/SSSE3 SIMD find_any, streaming, tokens
│   └── ocloc-git/               # Pure-Rust Git engine (feature `git`, default on)
│       └── src/                 # Typed Endpoints, parallel diff, inverted-index renames, snapshot, history, hotspots, blobs (Unix)
└── src/                         # Root `ocloc` crate: parallel walker, config, policy, CLI, formatters
    ├── engine/                  # scan.rs, tree.rs, context.rs, brief.rs, explain.rs, policy.rs
    ├── format/                  # table, json, ndjson, csv, markdown, github, html
    ├── cli/                     # clap v4 argument parser & subcommand dispatch
    ├── config.rs                # ~/.config/ocloc/config.toml + .ocloc.toml loader
    └── report.rs                # Shared versioned report schema (schema_version = 2)
```

---

## 1. Compile-Time Language Registry (`ocloc-core`)

- All 196 built-in language specifications live in `crates/ocloc-core/languages.toml`.
- `build.rs` validates uniqueness and generates static `.rodata` tables plus `phf` compile-time perfect hash maps for extensions, compound extensions (`.d.ts`, `.blade.php`), exact filenames, shebang interpreters, and case-insensitive language names.
- `Syntax::build` is a `const fn`, so rustc precomputes comment/quote tables, scanner tier, byte-class sets, and SIMD nibble lookup tables at compile time—resulting in zero runtime JSON/TOML parsing (~3–4 ms cold launch).
- User-defined languages from `.ocloc.toml` call the exact same `Syntax::build` at load time and occupy `LangId` values above the built-in range.

### Detection & Classification Pipeline

The scan engine calls these steps once per file, on the bytes it has already loaded:

1. **Path probe** (`probe_path`): zero-allocation stack ASCII case-folding (`[u8; 64]`) checks exact filename, then compound extension, then extension, against the PHF tables and any user overlay. The result is one of `Matched(lang)`, `Ambiguous(ext)`, `Extensionless`, or `UnknownExtension`. Without a user overlay, a simple suffix skips the compound-extension search unless it can end a registered compound extension.
2. **Content detection** on the loaded sample, with no second open and no allocation:
   - `detect_ambiguous` resolves `.h`, `.m`, `.v`, `.pl`, and `.ts` from a modeline or content heuristics.
   - `detect_content` finds shebangs (`#!/bin/sh`, `env -S`, versioned interpreters), Vim/Emacs modelines, and `<?xml` prologs. It runs for **both** `Extensionless` and `UnknownExtension` files, so a shebang script with an unregistered extension is still found. `detect_with_reason` (reason strings for `ocloc explain`) is not on the scan path.
3. **Classification** (`classify_with_dir_flags`): `DirClassFlags` accumulates directory signals (`vendor/`, `node_modules/`, `tests/`, `docs/`) from the scan-root-relative parent. Each worker caches the flags of its last parent directory, so path components are split once per directory, not once per file. The file name supplies lockfile names, `*_test.go`, `*.spec.*`, `.min.`, and generated suffixes. The sample supplies comment-line generation headers (`@generated`, `DO NOT EDIT`, `Code generated by` in the first 10 lines).
4. **Minification** is tested once, inside the scan pass (`scan_text_bytes`, `MinifyStats::is_minified_with_lines`): the lexer already knows the line count, so there is no second pass over the first 16 KiB. The classifier keeps its own sample test for files that start with a byte-order mark and for files that fill the first 64 KiB read, because a mark shifts `bytes / lines` and `main` tested those samples. This keeps every class identical to the previous release. A file already classified as vendored, generated, or minified skips the test, since its class cannot change.

Binary detection (`is_binary`: a NUL in the first 8000 bytes, unless a UTF-16 BOM is present) runs once, on the first read. The scan then calls `scan_text_bytes`, which does not repeat it.

---

## 2. Parallel Filesystem Scan & I/O Pipeline (`src/engine/scan.rs`)

```mermaid
flowchart LR
    Walk["ignore::WalkParallel\n(d_type filter · hard-prune .git/.hg/.svn/.jj)"]
    Queue{"Enough files queued\nfor other workers to steal?"}
    Path["Extension and language filters\n(probe_path)"]
    Clean{"Unmodified tracked file?\n(one lstat vs. Git index · macOS default)"}
    Pack["Read blob from Git pack\n(pread + inflate · no open)"]
    Open["Open file (openat on the cached directory)\nand read up to 64 KiB into worker buffer"]
    Inspect["Detect language and class from path and loaded bytes\n(empty · NUL binary · shebang · modeline · classify)"]
    Branch{"File size <= 1 MiB?"}
    Whole["Read rest into reusable buffer\nscan_text_bytes (shrink if > 256 KiB)"]
    Stream["StreamingScanner\n(64 KiB chunks · O(1) RAM)"]
    Agg["Worker-local flat Vec<Accum>\nindex = lang * 7 + class"]
    Merge["Merge worker totals after traversal\n(+ deterministic --dedup sort)"]
    Out["ScanReport -> Formatter"]

    Walk --> Queue
    Queue -- "No: queue it" --> Path
    Queue -- "Yes: scan it on this thread" --> Path
    Path --> Clean
    Clean -- "No, or not a Git work tree" --> Open --> Inspect
    Clean -- "Yes" --> Pack --> Inspect
    Inspect --> Branch
    Branch -- "Yes (99.9% of files)" --> Whole --> Agg
    Branch -- "No (> 1 MiB)" --> Stream --> Agg
    Agg --> Merge --> Out
```

- Wires `--threads` directly into `ignore::WalkBuilder::threads(n)` (clamped to `1..=256`).
- Uses directory entry file types (`d_type`) instead of `Path::is_file()`, eliminating redundant `stat()` syscalls and preventing accidental symlink following.
- **Bounded inline work stealing.** `ignore` queues every entry of a directory before any of them runs, so a wide directory would buffer all its paths. The scan registers a `filter_entry` predicate, which `ignore` calls on the thread that lists the directory. Once about 16 files per worker are queued, that thread scans further files itself, in the directory it is reading (good locality for `openat`), and drops them from the queue. Directories always stay in `ignore`'s own work-stealing queue.
- **Sibling opens (Unix).** A worker that scans two consecutive files of one directory opens the directory once and opens later siblings with `openat`. Each worker keeps at most one such descriptor. Any failure falls back to an ordinary `open`.
- **Descriptor budget.** A plain walk keeps one descriptor per thread. Inline scanning adds a file next to a directory listing, and the cached directory adds a third. The scan reads `RLIMIT_NOFILE` first and turns off the cached directory when `3 * threads + 32` exceeds the limit, and inline scanning when `2 * threads + 32` does. With a very low limit it behaves like a plain walk, so it never fails a file that a plain walk reads. If an `open` still fails with `EMFILE`, the worker releases its cached directory and retries once.
- **Roots.** Each file belongs to the deepest scan root that contains it, whatever the order of the inputs, so `ocloc /repo /repo/a/b` classifies and resolves a file below `a/b` the same way in both walks. An input listed twice resolves to its first occurrence.
- **Vendored pruning (`--skip-vendored`).** The same `filter_entry` predicate drops a directory below a scan root (depth > 0) whose name is in the vendored list (`DirClassFlags::is_vendored_dir_name`, the one list classification also uses), so `ignore` never lists it. Only directories are pruned: a regular file named `vendor` is scanned. A followed symlink reports its target's type, so a link named `node_modules` to a directory is pruned too. Because classification uses the same names relative to the deepest root, no scanned file is ever classified vendored by its path. `--rev` prunes the same names during the Git tree walk (`visit_tree` returns `Continue(false)`), so vendored tree and blob objects are never read.
- **Buffers.** Each worker reuses one read buffer. It is shrunk back to 64 KiB after any read that grew it past 256 KiB, including a failed read or a failed pack read.
- Each worker aggregates into a flat `Vec<Accum>` indexed by `lang_id * FileClass::COUNT + class.index()`. The scan merges the totals after the traversal.
- When `--dedup` is active, workers collect `(len, xxh3_64)` candidates lock-free, and post-walk deduplication sorts deterministically by `(class_priority, path)` so `Source` always beats `Vendored`/`Generated`.

### Git-Object Read Path (`ocloc_git::blobs`)

On macOS, `open` is the most expensive per-file step of a scan (about 20 µs), and the kernel does not run it in parallel across threads. A scan of a Git work tree avoids it for every file that Git itself would call unmodified:

1. **Once per scan root**: `WorktreeBlobs::discover` parses `.git/index` (versions 2 to 4) into a front-coded path table, then resolves each blob id to a pack offset with one sweep over the pack `.idx` files. It also stores an upper bound of each object's packed length (the distance to the next known object), so one `pread` of that size returns the whole object. It vets every attribute source outside the walked directories (below), including the directories from the work tree root down to the scan root.
2. **Once per directory**: `enter_dir` checks for an untracked `.gitattributes` in the directory. The scan calls it from the directory's walk callback, which `ignore` runs before it lists the directory's entries. A file is scanned only after that listing, inline or on another worker, so `enter_dir` has run for its directory and all directories above it before the file can call `read`.
3. **Once per file**: one `lstat`. The file is read from the pack only if size, mtime, ctime, inode, and device equal the index entry (with nanoseconds when the index has them), and the file has the owner and group of the index file and every read permission bit that the index file has. This is the test behind `git status`, plus a check that this process can open the file (access control lists are not consulted).
4. **Read**: one `pread` on the shared pack descriptor, then zlib inflate. `OFS_DELTA` chains are resolved from one flat buffer that holds every delta of the chain, and two alternating object buffers. The blob size must equal the file size.

The scanner receives the same bytes either way, so counts, classification, `--dedup` hashes, and token counts do not change. Anything uncertain uses the normal `open` path:

- Untracked, modified, staged, conflicted, assume-unchanged, skip-worktree, and intent-to-add entries.
- Racily clean entries (mtime or ctime not older than the index file).
- Loose objects, `REF_DELTA` objects, files over 1 MiB (these are streamed), delta-stored files over 256 KiB, split or sparse indexes, SHA-256 repositories, and repositories without full trust.
- Any size mismatch between blob and file (line-ending conversion, Git LFS pointers).
- Any attribute source that mentions `filter`, `ident`, or `working-tree-encoding` disables the path for the whole scan root: tracked and untracked `.gitattributes`, `.git/info/attributes`, every `core.attributesFile`, the user attributes file, and the system attributes files of common Git installations. So do sources that are not evaluated: `attr.tree`, `GIT_ATTR_SOURCE`, configuration from the environment, and a flagged, staged, or non-regular tracked `.gitattributes`.

Operational notes:

- **Switch**: on by default on macOS, off elsewhere (`open` is cheap on Linux, and inflating a blob costs more than reading the file). `OCLOC_GIT_OBJECTS=0` or `=1` overrides the default. Library callers set `ScanConfig::git_objects`. Builds with `--no-default-features`, and non-Unix targets, compile a stub that never serves a file.
- **Memory**: about 50 bytes per tracked file for the lookup table. Per worker, no decoder buffer keeps more than 64 KiB between reads, so compressed input, the flat delta buffer, and the delta base stay within 192 KiB (enforced by a test), plus the zlib state. Packs are read with `pread`, not mapped, so pack size does not count toward Peak RSS.
- **Read-only and safe**: no `unsafe`, no `git` subprocess, no writes. The module is `cfg(unix)`.
- **Known limits**: a file that the process can `lstat` but cannot read through an access control list is counted from its blob instead of reported as an error. The list of system attributes files is static. A file edited while the scan runs can be counted from either version.

---

## 3. Three-Tier SIMD & Streaming Scanner (`ocloc-core`)

Every scanned file maintains the strict invariants `lines == code + comment + blank` and `doc <= comment`.

```mermaid
flowchart TD
    Input["Input Bytes (&[u8] or 64 KiB Chunk)"] --> Tier{"Syntax::tier\n(precomputed at compile time)"}

    Tier -- "Tier 0: Plain\n(JSON · Text · CSV)" --> Plain["memchr('\\n') + ASCII whitespace\n(~1.85 GB/s per core)"]
    Tier -- "Tier 1: LineOnly\n(Make · INI · Dockerfile)" --> LineOnly["Check first token -> memchr('\\n')"]
    Tier -- "Tier 2: Full\n(Rust · C/C++ · JS/TS · Python · HTML · MD)" --> Full["Byte State Machine"]

    subgraph FullEngine["Tier 2 Hot Loop (Mode::Code Skip Dispatch)"]
        direction LR
        Matcher{"CodeMatcher\n(trigger byte count)"}
        M3["1..=3 triggers\nmemchr / memchr2 / memchr3"]
        M16["4..=16 triggers\nExact Nibble-LUT SIMD\nNEON vqtbl1q_u8 / AVX2 & SSSE3 pshufb"]
        MGen[">16 triggers or --complexity\nScalar [bool; 256] table"]
        Matcher --> M3
        Matcher --> M16
        Matcher --> MGen
    end

    Full --> FullEngine
    FullEngine --> States["Lexical States\nLineComment · BlockComment (nested) · String/Raw · Heredoc · Docstring · Embedded"]
    Plain --> Counts["Counts + optional LineClass[] / Tokens / Complexity"]
    LineOnly --> Counts
    States --> Counts
```

- **`scanner/simd.rs`** is the only `#[allow(unsafe_code)]` file in the workspace (`ocloc-core` enforces `#![deny(unsafe_code)]` everywhere else):
  - 1–3 trigger bytes dispatch to `memchr`/`memchr2`/`memchr3`.
  - 4–8 and 9–16 trigger bytes use **exact 8-bit nibble lookup tables** (each trigger owns a unique bit in `lo_lut[b & 0xf]` and `hi_lut[b >> 4]`, guaranteeing zero false positives):
    - `aarch64`: 32-byte unrolled NEON (`vqtbl1q_u8` + `vmaxvq_u8` early skip + `vshrn_n_u16::<4>` lane extraction).
    - `x86_64`: runtime-dispatched AVX2 (`_mm256_shuffle_epi8`) and SSSE3 (`_mm_shuffle_epi8`) with explicit `0x0f` nibble masking.
    - Other targets / `<16` bytes: portable scalar fallback.
  - Differentially tested against the naive `[bool; 256]` reference across every one of the 196 built-in language `code_set`s and adversarial byte/alignment patterns.
- **Optional single-pass metrics**: fast calibrated LLM token estimation (`--tokens`) and branching complexity (`--complexity`) run in the same pass and incur zero cost when disabled. Exact OpenAI BPE (`o200k_base` / `cl100k_base`) is opt-in behind `--features tokens-exact`.

---

## 4. Pure-Rust Git Intelligence (`ocloc-git`)

```mermaid
flowchart LR
    Open["gix::ThreadSafeRepository\n(read-only · zero .git/objects writes)"]
    Resolve["Resolve & Peel Refs\n(range · merge-base · staged · worktree · tags · bare)"]
    Endpoints["Typed Endpoints\nAbsent | Blob | IndexEntry | WorktreeFile"]
    Rename1["Rename Pass 1\nExact OID HashMap · O(N)"]
    Rename2["Rename Pass 2\nBounded Line-Hash Inverted Index\n(max_postings <= 64 · Dice >= 0.50)"]
    Par["Rayon Parallel Workers\n(.to_thread_local() pack reads)"]
    Classify["Full-File ocloc_core::scan_lines\n(+ UTF-16 BOM decode · skip binary)"]
    Align["imara-diff Histogram Alignment"]
    ThreeWay["3-Way Diff Report\nPhysical Churn · Inventory Net · Reclassification"]
    Policy["CI Policy Evaluator\n(exit 0 ok · 1 err · 2 violation)"]

    Open --> Resolve --> Endpoints --> Rename1 --> Rename2 --> Par --> Classify --> Align --> ThreeWay --> Policy
```

- Built on `gix` 0.91 (local-only features, zero C/OpenSSL/network crates) + `imara-diff` 0.2 (Histogram algorithm) + `rayon`, with `#![deny(unsafe_code)]`.
- **Typed endpoints** guarantee missing sides never fall back to the index or worktree, staged diffs never write to `.git/objects`, `INTENT_TO_ADD`/`SKIP_WORKTREE` flags are respected, annotated tags peel to commits, and worktree paths resolve against `repo.workdir()` regardless of process CWD.
- **OID-memoized history** (`history.rs`): checks the `(ObjectId, LangId) -> FileReport` cache before reading blob bytes on cache hits, avoiding redundant packfile decompression across commits.
- **Active-lineage hotspots** (`hotspots.rs`): seeds active paths from `HEAD` and stages backward rename transitions per commit so renamed files retain historical churn while unrelated deleted predecessors are ignored.

---

## 5. Exit Codes & Compatibility

- `0`: success
- `1`: usage, configuration, I/O, or Git error
- `2`: CI policy threshold violation (`ocloc diff ... --fail-on-threshold`)
- All JSON outputs include `"schema_version": 2`. Legacy v1 flags `--json`, `--csv`, and `--markdown` remain as aliases to `--format`.

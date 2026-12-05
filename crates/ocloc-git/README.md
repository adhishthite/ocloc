# ocloc-git

Read-only, pure-Rust Git inventory, hunk churn, history, and hotspot engine for `ocloc` v2. Built on `gix` 0.91 (local-only features, zero C/OpenSSL dependencies), `imara-diff` 0.2 (Histogram), `rayon`, and `ocloc-core` with `#![deny(unsafe_code)]`. Production code never invokes the `git` executable and never writes to `.git/objects`.

## Public Entry Points

- `compute_diff(path, &DiffOptions, &Registry)` — revision ranges, merge bases, `HEAD` vs. index (including unborn `HEAD`), and index vs. worktree (with optional untracked files).
- `scan_revision(path, rev, &Registry, &ScanOptions, &SnapshotFilter)` — parallel snapshot scan of any commit or annotated tag, including bare repositories.
- `compare_revisions(path, a, b, &Registry, &ScanOptions)` — full inventory comparison between two revisions.
- `compute_history(path, &HistoryOptions, &Registry)` — oldest-first first-parent history sampled by interval or point count, memoizing scanned blobs by `(ObjectId, LangId)` before reading cached blob bytes.
- `compute_hotspots(path, &HotspotOptions, &Registry)` — ranks current `HEAD` files by historical physical churn × current cyclomatic complexity, following active file lineages backward across chained renames while ignoring unrelated deleted predecessors.

## Semantics

- All paths in reports are repository-relative and serialize lossily to valid UTF-8 in JSON. Worktree reads resolve against the repository root even when invoked from a nested subdirectory.
- `INTENT_TO_ADD` (`git add -N`) entries are omitted from staged diffs, `SKIP_WORKTREE` sparse-checkout entries are omitted from worktree diffs, and clean CRLF/LF checkouts produce empty worktree diffs.
- Diff reports separate **physical line churn**, **inventory net delta**, and **lexical reclassification** of unchanged lines. Both sides are scanned in full (with UTF-16 BOM decoding when present) before Histogram line alignment.
- Binary files are tracked in `files_binary_skipped` and never counted as code. Generated, vendored, and minified files remain visible in `by_class`/`by_file` and are excluded from headline totals unless `include_all_classes` is set.
- Rename detection runs in two passes: O(N) exact-OID matching first, followed by a bounded line-hash inverted index (`max_postings <= 64`, Dice similarity `>= 0.50`) for edited renames.

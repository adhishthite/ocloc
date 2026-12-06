# ocloc-git

Read-only, pure-Rust Git inventory, hunk churn, history, and hotspot engine for `ocloc` v2. Built on `gix` 0.91 (local-only features, zero C/OpenSSL dependencies), `imara-diff` 0.2 (Histogram), `rayon`, and `ocloc-core` with `#![deny(unsafe_code)]`. Production code never invokes the `git` executable and never writes to `.git/objects`.

## Public Entry Points

- `compute_diff(path, &DiffOptions, &Registry)` — revision ranges, merge bases, `HEAD` vs. index (including unborn `HEAD`), and index vs. worktree (with optional untracked files).
- `scan_revision(path, rev, &Registry, &ScanOptions, &SnapshotFilter)` — parallel snapshot scan of any commit or annotated tag, including bare repositories.
- `compare_revisions(path, a, b, &Registry, &ScanOptions)` — full inventory comparison between two revisions.
- `compute_history(path, &HistoryOptions, &Registry)` — oldest-first first-parent history sampled by interval or point count, memoizing scanned blobs by `(ObjectId, LangId)` before reading cached blob bytes.
- `compute_hotspots(path, &HotspotOptions, &Registry)` — ranks current `HEAD` files by historical physical churn × current cyclomatic complexity, following active file lineages backward across chained renames while ignoring unrelated deleted predecessors.

- `blobs::WorktreeBlobs::discover(dir, limit)`, `enter_dir(dir, rel)`, and `read(&mut BlobReader, rel, &metadata, max, &mut out)` (Unix only): return the content of a tracked file from its Git pack when one `lstat` proves the file unmodified (the `git status` stat check: size, mtime, ctime, inode, and device, with racily clean entries excluded by mtime and ctime). Used by the `ocloc` scan engine to avoid per-file `open` calls. Returns `None` for anything uncertain, and the caller then reads the file:
  - The file must have the owner and group of `.git/index` and at least its read permission bits, so it is served only if this process could open it.
  - Any attribute source that sets `filter`, `ident`, or `working-tree-encoding` disables the instance: tracked and untracked `.gitattributes` (including the scan root), `info/attributes`, every `core.attributesFile` (relative values are checked against the work tree and the current directory), the user file (`$XDG_CONFIG_HOME/git/attributes`, or `$HOME/.config/git/attributes` when `XDG_CONFIG_HOME` is unset or empty), and system files. Flagged, staged, or non-regular tracked `.gitattributes` entries, `attr.tree`, `GIT_ATTR_SOURCE`, `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`, and repositories without full trust disable it too.
  - Memory: about 50 bytes per tracked file. Delta chains use one flat buffer, and no `BlobReader` buffer keeps more than 64 KiB between reads. Delta-stored blobs and single deltas are capped at 256 KiB, a whole chain at 1 MiB, and attribute blobs at 1 MiB.

## Semantics

- All paths in reports are repository-relative and serialize lossily to valid UTF-8 in JSON. Worktree reads resolve against the repository root even when invoked from a nested subdirectory.
- `INTENT_TO_ADD` (`git add -N`) entries are omitted from staged diffs, `SKIP_WORKTREE` sparse-checkout entries are omitted from worktree diffs, and clean CRLF/LF checkouts produce empty worktree diffs.
- Diff reports separate **physical line churn**, **inventory net delta**, and **lexical reclassification** of unchanged lines. Both sides are scanned in full (with UTF-16 BOM decoding when present) before Histogram line alignment.
- Binary files are tracked in `files_binary_skipped` and never counted as code. Generated, vendored, and minified files remain visible in `by_class`/`by_file` and are excluded from headline totals unless `include_all_classes` is set.
- Rename detection runs in two passes: O(N) exact-OID matching first, followed by a bounded line-hash inverted index (`max_postings <= 64`, Dice similarity `>= 0.50`) for edited renames.

# ocloc-git

Read-only Git inventory and churn for ocloc v2. Uses gix 0.91, imara-diff
0.2 (Histogram), Rayon, and the public ocloc-core scanner API. Production code
never invokes the Git executable and never creates Git objects.

## Public entry points

- `compute_diff(path, &DiffOptions, &Registry)` supports revision ranges,
  merge bases, HEAD/index (including unborn HEAD), and index/worktree.
- `scan_revision(path, rev, &Registry, &ScanOptions, &SnapshotFilter)` scans
  commit and annotated-tag snapshots, including bare repositories.
- `compare_revisions(path, a, b, &Registry, &ScanOptions)` returns full
  snapshots and inventory deltas. Use `compute_diff` for physical churn.
- `compute_history(path, &HistoryOptions, &Registry)` returns oldest-first
  points sampled from first-parent history. `max_points` samples evenly across
  the selected history, retaining endpoints when at least two points are requested.
  Each point exposes cache hits and misses; cache keys are `(blob OID, LangId)`.
- `compute_hotspots(path, &HotspotOptions, &Registry)` ranks current HEAD files
  by historical physical churn times current cyclomatic complexity. It counts
  first-parent changes, includes the root commit against an empty tree, omits
  deleted files, and breaks score ties by churn then path.

All paths in reports are repository-relative. Worktree reads use the repository
root even when discovery starts in a nested directory. Symlinks and submodules
are excluded. Unmerged indexes return an error. Untracked traversal respects Git
ignore rules. Extension filters use extensions without a leading dot. Pathspecs
are relative to the repository root and support Git wildcards and exclusion magic;
attribute pathspecs return an error.

Diff reports distinguish physical added/removed lines, inventory net changes,
and lexical reclassification of unchanged lines. Both sides are scanned in full
before diffing. Unknown text retains physical churn under `Unknown`, while
snapshot/history inventories include only languages detected by the registry.
Binary changes remain in file status counts and contribute no line counts.
Generated, vendored, and minified files remain visible under `by_class` and
`by_file` but are excluded from overall and language totals unless requested.
Language summaries attribute a renamed file to its destination language and retain
both original and destination language/path metadata in `by_file`.

Rename pairing is deterministic, one-to-one, and uses identical contents first,
then a minimum 50% shared-line threshold. This is a line-based similarity metric;
Git's byte-based similarity can choose different pairings in ambiguous cases.
Physical churn uses Histogram line alignment, preserves newline differences and
non-UTF-8 bytes, and can differ from Git's default Myers alignment on ambiguous
repeated-line inputs. Use `git diff --diff-algorithm=histogram` for comparisons.

The Phase 0 core stub detects no languages. Integration tests keep Git invariants
active under that stub and activate language, lexer reclassification, OID cache,
and hotspot inventory assertions when the final registry is available.

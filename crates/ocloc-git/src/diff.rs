use crate::{
    Result, err,
    repo::{self, Endpoint, Entries, GitRefInfo},
};
use imara_diff::{Algorithm, Diff, InternedInput};
use ocloc_core::{Counts, FileClass, LineClass, Registry, ScanOptions};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub enum DiffSource {
    Range {
        base: Option<String>,
        head: Option<String>,
    },
    MergeBase {
        target: String,
        head: Option<String>,
    },
    Staged,
    Worktree {
        include_untracked: bool,
    },
}
impl Default for DiffSource {
    fn default() -> Self {
        Self::Range {
            base: None,
            head: None,
        }
    }
}
#[derive(Debug, Clone)]
pub struct DiffOptions {
    pub source: DiffSource,
    pub scan: ScanOptions,
    pub extensions: Option<HashSet<String>>,
    pub languages: Option<HashSet<String>>,
    pub pathspecs: Vec<String>,
    pub include_by_file: bool,
    pub include_all_classes: bool,
    pub detect_renames: bool,
}
impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            source: DiffSource::default(),
            scan: ScanOptions::default(),
            extensions: None,
            languages: None,
            pathspecs: Vec::new(),
            include_by_file: false,
            include_all_classes: false,
            detect_renames: true,
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HunkDelta {
    pub code_added: u64,
    pub code_removed: u64,
    pub comment_added: u64,
    pub comment_removed: u64,
    pub blank_added: u64,
    pub blank_removed: u64,
    pub total_added: u64,
    pub total_removed: u64,
    pub code_net: i64,
    pub comment_net: i64,
    pub blank_net: i64,
    pub total_net: i64,
    pub churn: u64,
    pub reclassified_to_comment: u64,
    pub reclassified_to_code: u64,
    pub reclassified_lines: u64,
    pub tokens_delta: i64,
    pub complexity_delta: i64,
}
impl HunkDelta {
    pub fn merge(&mut self, other: &Self) {
        macro_rules! add { ($($f:ident),*) => { $(self.$f += other.$f;)* }; }
        add!(
            code_added,
            code_removed,
            comment_added,
            comment_removed,
            blank_added,
            blank_removed,
            total_added,
            total_removed,
            code_net,
            comment_net,
            blank_net,
            total_net,
            churn,
            reclassified_to_comment,
            reclassified_to_code,
            reclassified_lines,
            tokens_delta,
            complexity_delta
        );
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DiffStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}
#[derive(Debug, Clone, Serialize)]
pub struct DiffFileEntry {
    #[serde(serialize_with = "crate::serialize_path::path")]
    pub path: PathBuf,
    #[serde(serialize_with = "crate::serialize_path::optional")]
    pub old_path: Option<PathBuf>,
    #[serde(serialize_with = "crate::serialize_path::optional")]
    pub new_path: Option<PathBuf>,
    pub old_language: Option<String>,
    pub new_language: Option<String>,
    pub language: String,
    pub class: FileClass,
    pub status: DiffStatus,
    pub binary: bool,
    pub delta: HunkDelta,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct DiffLangSummary {
    pub language: String,
    pub files: u64,
    pub delta: HunkDelta,
}
#[derive(Debug, Clone, Serialize)]
pub struct DiffClassSummary {
    pub class: FileClass,
    pub files: u64,
    pub delta: HunkDelta,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct DiffReport {
    pub base: GitRefInfo,
    pub head: GitRefInfo,
    pub files_total: u64,
    pub files_added: u64,
    pub files_modified: u64,
    pub files_deleted: u64,
    pub files_renamed: u64,
    pub files_binary_skipped: u64,
    pub languages: Vec<DiffLangSummary>,
    pub by_class: Vec<DiffClassSummary>,
    pub by_file: Vec<DiffFileEntry>,
    pub totals: HunkDelta,
}
pub fn compute_diff(path: &Path, opts: &DiffOptions, reg: &Registry) -> Result<DiffReport> {
    let shared = repo::open(path)?;
    let r = shared.to_thread_local();
    let (mut old, mut new, base, head) = match &opts.source {
        DiffSource::Range { base, head } => {
            let h = head.as_deref().unwrap_or("HEAD");
            let b = base.clone().unwrap_or_else(|| format!("{h}~1"));
            let a = repo::resolve(&r, &b)?;
            let z = repo::resolve(&r, h)?;
            let (old, new) = repo::tree_diff(&r, Some(a), Some(z))?;
            (old, new, repo::info(&b, Some(a)), repo::info(h, Some(z)))
        }
        DiffSource::MergeBase { target, head } => {
            let h = head.as_deref().unwrap_or("HEAD");
            let z = repo::resolve(&r, h)?;
            let t = repo::resolve(&r, target)?;
            let a = r
                .merge_base(z, t)
                .map_err(err)?
                .ok_or_else(|| err("no common ancestor"))?
                .detach();
            let (old, new) = repo::tree_diff(&r, Some(a), Some(z))?;
            (
                old,
                new,
                repo::info(&format!("merge-base({target},{h})"), Some(a)),
                repo::info(h, Some(z)),
            )
        }
        DiffSource::Staged => {
            let head = r.head().map_err(err)?;
            let a = if head.is_unborn() {
                None
            } else {
                Some(repo::resolve(&r, "HEAD")?)
            };
            (
                repo::tree(&r, a)?,
                repo::index(&r)?,
                repo::info("HEAD", a),
                repo::info("index", None),
            )
        }
        DiffSource::Worktree { include_untracked } => {
            let mut a = repo::worktree_index(&r)?;
            repo::exclude_sparse(&r, &mut a)?;
            let b = repo::worktree(&r, &a, *include_untracked)?;
            (
                a,
                b,
                repo::info("index", None),
                repo::info("worktree", None),
            )
        }
    };
    if !opts.pathspecs.is_empty() {
        let mut matcher = crate::snapshot::PathMatcher::new(&r, &opts.pathspecs)?;
        for entries in [&mut old, &mut new] {
            let mut filtered = Entries::new();
            for (path, endpoint) in std::mem::take(entries) {
                if matcher.matches(&path)? {
                    filtered.insert(path, endpoint);
                }
            }
            *entries = filtered;
        }
    }
    let changes = changes(&shared, old, new, opts.detect_renames)?;
    let rows: Vec<_> = changes
        .par_iter()
        .map_init(
            || shared.to_thread_local(),
            |r, (a, b, status)| analyze(r, a, b, *status, opts, reg),
        )
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    Ok(aggregate(rows, base, head, opts))
}
// Deterministic one-to-one rename pairing: exact contents first, then >=50% shared lines.
pub(crate) fn changes(
    shared: &gix::ThreadSafeRepository,
    old: Entries,
    mut new: Entries,
    renames: bool,
) -> Result<Vec<(Endpoint, Endpoint, DiffStatus)>> {
    let mut candidates = Vec::new();
    let mut deleted = Vec::new();
    for (p, a) in old {
        if let Some(b) = new.remove(&p) {
            let same_oid = match (&a, &b) {
                (
                    Endpoint::Blob { oid: a, .. } | Endpoint::IndexEntry { oid: a, .. },
                    Endpoint::Blob { oid: b, .. } | Endpoint::IndexEntry { oid: b, .. },
                ) => a == b,
                _ => false,
            };
            if !same_oid {
                candidates.push((a, b, DiffStatus::Modified));
            }
        } else {
            deleted.push(a);
        }
    }
    let has_replace = repo::has_object_replacements(&shared.to_thread_local());
    let mut rows = Vec::with_capacity(candidates.len());
    let mut need_compare = Vec::new();
    for (a, b, s) in candidates {
        // Distinct blob/index OIDs always have distinct contents unless a replacement ref
        // remaps one OID onto another object's bytes.
        let distinct_git_objects = !has_replace
            && matches!(
                (&a, &b),
                (
                    Endpoint::Blob { .. } | Endpoint::IndexEntry { .. },
                    Endpoint::Blob { .. } | Endpoint::IndexEntry { .. },
                )
            );
        if distinct_git_objects {
            rows.push((a, b, s));
        } else {
            need_compare.push((a, b, s));
        }
    }
    if !need_compare.is_empty() {
        let verified: Vec<_> = need_compare
            .into_par_iter()
            .map_init(
                || shared.to_thread_local(),
                |r, (a, b, s)| {
                    let before = a.read(r)?;
                    let after = b.read(r)?;
                    let line_endings_only = matches!(
                        (&a, &b),
                        (Endpoint::IndexEntry { .. }, Endpoint::WorktreeFile { .. })
                    ) && !ocloc_core::is_binary(&before)
                        && !ocloc_core::is_binary(&after)
                        && normalized_crlf(&before).eq(normalized_crlf(&after));
                    Ok(if before == after || line_endings_only {
                        None
                    } else {
                        Some((a, b, s))
                    })
                },
            )
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        rows.extend(verified);
    }
    let mut added: Vec<_> = new.into_values().map(Some).collect();
    let mut deleted: Vec<_> = deleted.into_iter().map(Some).collect();
    if renames {
        // BTreeMap endpoints are path ordered. Reverse each bucket so pop() picks
        // the first available path, independent of HashMap iteration order.
        let mut exact = HashMap::<gix::ObjectId, Vec<usize>>::new();
        for (i, endpoint) in added.iter().enumerate().rev() {
            if let Some(oid) = endpoint.as_ref().and_then(endpoint_oid) {
                exact.entry(oid).or_default().push(i);
            }
        }
        for endpoint in &mut deleted {
            if let Some(i) = endpoint
                .as_ref()
                .and_then(endpoint_oid)
                .and_then(|oid| exact.get_mut(&oid))
                .and_then(Vec::pop)
            {
                rows.push((
                    endpoint.take().unwrap(),
                    added[i].take().unwrap(),
                    DiffStatus::Renamed,
                ));
            }
        }
        let remaining_deleted: Vec<_> = deleted
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|e| (i, e)))
            .collect();
        let remaining_added: Vec<_> = added
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|e| (i, e)))
            .collect();
        // Bound blob loading independently of the number of possible pairs.
        if !remaining_deleted.is_empty()
            && !remaining_added.is_empty()
            && remaining_deleted.len() <= 2_000
            && remaining_added.len() <= 2_000
        {
            let load = |entries: &[(usize, &Endpoint)]| -> Result<Vec<_>> {
                if entries.len() > 16 {
                    entries
                        .par_iter()
                        .map_init(
                            || shared.to_thread_local(),
                            |r, (i, e)| {
                                let bytes = e.read(r)?;
                                Ok((*i, LineSignature::new(&bytes)))
                            },
                        )
                        .collect()
                } else {
                    let r = shared.to_thread_local();
                    entries
                        .iter()
                        .map(|(i, e)| {
                            let bytes = e.read(&r)?;
                            Ok((*i, LineSignature::new(&bytes)))
                        })
                        .collect()
                }
            };
            let before = load(&remaining_deleted)?;
            let after = load(&remaining_added)?;
            let mut index = HashMap::<u64, Vec<usize>>::new();
            for (i, (_, signature)) in before.iter().enumerate() {
                for hash in signature.hashes.keys() {
                    index.entry(*hash).or_default().push(i);
                }
            }
            // Common boilerplate cannot seed candidates, but still contributes
            // to the exact multiset similarity of shortlisted pairs.
            let max_postings = 16.max(before.len() / 10).min(64);
            index.retain(|_, postings| postings.len() <= max_postings);
            let mut pairs = Vec::new();
            for (j, b) in &after {
                let mut overlaps = HashMap::<usize, u64>::new();
                for (hash, count) in &b.hashes {
                    if let Some(postings) = index.get(hash) {
                        for &i in postings {
                            let a = &before[i].1;
                            if a.comparable(b) {
                                *overlaps.entry(i).or_default() +=
                                    u64::from((*count).min(a.hashes[hash]));
                            }
                        }
                    }
                }
                let mut best: Vec<_> = overlaps.into_iter().collect();
                best.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                for (i, _) in best.into_iter().take(8) {
                    if let Some(score) = before[i].1.similarity(b) {
                        pairs.push((score, before[i].0, *j));
                    }
                }
            }
            pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            for (_, i, j) in pairs {
                if deleted[i].is_some() && added[j].is_some() {
                    rows.push((
                        deleted[i].take().unwrap(),
                        added[j].take().unwrap(),
                        DiffStatus::Renamed,
                    ));
                }
            }
        }
    }
    rows.extend(
        deleted
            .into_iter()
            .flatten()
            .map(|a| (a, Endpoint::Absent, DiffStatus::Deleted)),
    );
    rows.extend(
        added
            .into_iter()
            .flatten()
            .map(|b| (Endpoint::Absent, b, DiffStatus::Added)),
    );
    Ok(rows)
}
pub(crate) fn analyze(
    r: &gix::Repository,
    old: &Endpoint,
    new: &Endpoint,
    status: DiffStatus,
    opts: &DiffOptions,
    reg: &Registry,
) -> Result<Option<DiffFileEntry>> {
    let path = new
        .path()
        .or_else(|| old.path())
        .expect("one present endpoint");
    // Pathspecs are already applied to `old` and `new` in `compute_diff`.
    if !crate::snapshot::matches_extension(path, &opts.extensions) {
        return Ok(None);
    }
    let a = old.read(r)?;
    let b = new.read(r)?;
    let la = old.path().and_then(|p| reg.detect(p, &a));
    let lb = new.path().and_then(|p| reg.detect(p, &b));
    let old_language = la.map(|l| reg.name(l).to_owned());
    let new_language = lb.map(|l| reg.name(l).to_owned());
    let language = new_language
        .as_ref()
        .or(old_language.as_ref())
        .cloned()
        .unwrap_or_else(|| "Unknown".into());
    if opts
        .languages
        .as_ref()
        .is_some_and(|set| !set.contains(&language))
    {
        return Ok(None);
    }
    let binary = ocloc_core::is_binary(&a) || ocloc_core::is_binary(&b);
    let class = reg.classify_file(
        path,
        if new.path().is_some() { &b } else { &a },
        lb.or(la),
        None,
    );
    let mut row = DiffFileEntry {
        path: path.into(),
        old_path: old.path().map(Path::to_path_buf),
        new_path: new.path().map(Path::to_path_buf),
        old_language,
        new_language,
        language,
        class,
        status,
        binary,
        delta: HunkDelta::default(),
    };
    if binary {
        return Ok(Some(row));
    }
    // Fast path for pure additions and deletions: skip `InternedInput` + Histogram diff
    // when one endpoint is `Absent`.
    if matches!(old, Endpoint::Absent) || matches!(new, Endpoint::Absent) {
        let delta = &mut row.delta;
        if matches!(old, Endpoint::Absent) {
            let (br, added) = scan_one_side(reg, lb, &b, &opts.scan);
            delta.code_added = added.code;
            delta.comment_added = added.comment;
            delta.blank_added = added.blank;
            delta.total_added = added.lines();
            delta.churn = added.lines();
            delta.code_net = br.counts.code as i64;
            delta.comment_net = br.counts.comment as i64;
            delta.blank_net = br.counts.blank as i64;
            delta.total_net = br.counts.lines() as i64;
            delta.tokens_delta = br.tokens as i64;
            delta.complexity_delta = br.complexity as i64;
        } else {
            let (ar, removed) = scan_one_side(reg, la, &a, &opts.scan);
            delta.code_removed = removed.code;
            delta.comment_removed = removed.comment;
            delta.blank_removed = removed.blank;
            delta.total_removed = removed.lines();
            delta.churn = removed.lines();
            delta.code_net = -(ar.counts.code as i64);
            delta.comment_net = -(ar.counts.comment as i64);
            delta.blank_net = -(ar.counts.blank as i64);
            delta.total_net = -(ar.counts.lines() as i64);
            delta.tokens_delta = -(ar.tokens as i64);
            delta.complexity_delta = -(ar.complexity as i64);
        }
        return Ok(Some(row));
    }
    // Unknown text still has physical line churn; only core controls language and lexing.
    let (ar, ac) = scan(reg, la, &a, &opts.scan);
    let (br, bc) = scan(reg, lb, &b, &opts.scan);
    let a_text = diff_text(&a);
    let b_text = diff_text(&b);
    let input = InternedInput::new(a_text.as_ref(), b_text.as_ref());
    let d = Diff::compute(Algorithm::Histogram, &input);
    let delta = &mut row.delta;
    let mut removed = Counts::default();
    let mut added = Counts::default();
    for (i, c) in ac.iter().enumerate() {
        if d.is_removed(i as u32) {
            removed.add_line(*c);
        }
    }
    for (i, c) in bc.iter().enumerate() {
        if d.is_added(i as u32) {
            added.add_line(*c);
        }
    }
    delta.code_added = added.code;
    delta.code_removed = removed.code;
    delta.comment_added = added.comment;
    delta.comment_removed = removed.comment;
    delta.blank_added = added.blank;
    delta.blank_removed = removed.blank;
    delta.total_added = added.lines();
    delta.total_removed = removed.lines();
    delta.churn = added.lines() + removed.lines();
    delta.code_net = br.counts.code as i64 - ar.counts.code as i64;
    delta.comment_net = br.counts.comment as i64 - ar.counts.comment as i64;
    delta.blank_net = br.counts.blank as i64 - ar.counts.blank as i64;
    delta.total_net = br.counts.lines() as i64 - ar.counts.lines() as i64;
    delta.tokens_delta = br.tokens as i64 - ar.tokens as i64;
    delta.complexity_delta = br.complexity as i64 - ar.complexity as i64;
    let unchanged_a = ac
        .iter()
        .enumerate()
        .filter(|(i, _)| !d.is_removed(*i as u32))
        .map(|(_, c)| c);
    let unchanged_b = bc
        .iter()
        .enumerate()
        .filter(|(i, _)| !d.is_added(*i as u32))
        .map(|(_, c)| c);
    for (a, b) in unchanged_a.zip(unchanged_b) {
        if a != b {
            delta.reclassified_lines += 1;
            match b {
                LineClass::Code => delta.reclassified_to_code += 1,
                LineClass::Comment | LineClass::DocComment => delta.reclassified_to_comment += 1,
                _ => {}
            }
        }
    }
    Ok(Some(row))
}
/// Scans a single non-empty side for pure additions or deletions without allocating a
/// per-line `Vec<LineClass>`. Returns `(report, physical_line_counts)`.
fn scan_one_side(
    reg: &Registry,
    lang: Option<ocloc_core::LangId>,
    bytes: &[u8],
    opts: &ScanOptions,
) -> (ocloc_core::FileReport, Counts) {
    if let Some(lang) = lang {
        let report = ocloc_core::scan_bytes(reg, lang, bytes, opts);
        let mut lines = report.counts;
        if opts.embedded == ocloc_core::EmbeddedMode::Split {
            for (_, child_counts) in &report.children {
                lines.merge(child_counts);
            }
        }
        return (report, lines);
    }
    let text = diff_text(bytes);
    let mut counts = Counts::default();
    for line in imara_diff::sources::byte_lines(text.as_ref()) {
        if line.iter().all(u8::is_ascii_whitespace) {
            counts.add_line(LineClass::Blank);
        } else {
            counts.add_line(LineClass::Code);
        }
    }
    let report = ocloc_core::FileReport {
        lang: ocloc_core::LangId(0),
        class: FileClass::Source,
        counts,
        bytes: bytes.len() as u64,
        children: Default::default(),
        tokens: if opts.compute_tokens {
            ocloc_core::estimate_tokens(bytes)
        } else {
            0
        },
        complexity: 0,
        is_binary: false,
        is_minified: false,
    };
    (report, counts)
}

pub(crate) fn scan(
    reg: &Registry,
    lang: Option<ocloc_core::LangId>,
    bytes: &[u8],
    opts: &ScanOptions,
) -> (ocloc_core::FileReport, Vec<LineClass>) {
    if let Some(lang) = lang {
        return ocloc_core::scan_lines(reg, lang, bytes, opts);
    }
    let text = diff_text(bytes);
    let classes: Vec<_> = imara_diff::sources::byte_lines(text.as_ref())
        .map(|line| {
            if line.iter().all(u8::is_ascii_whitespace) {
                LineClass::Blank
            } else {
                LineClass::Code
            }
        })
        .collect();
    let mut counts = Counts::default();
    for class in &classes {
        counts.add_line(*class);
    }
    (
        ocloc_core::FileReport {
            lang: ocloc_core::LangId(0),
            class: FileClass::Source,
            counts,
            bytes: bytes.len() as u64,
            children: Default::default(),
            tokens: if opts.compute_tokens {
                ocloc_core::estimate_tokens(bytes)
            } else {
                0
            },
            complexity: 0,
            is_binary: false,
            is_minified: false,
        },
        classes,
    )
}
fn aggregate(
    mut rows: Vec<DiffFileEntry>,
    base: GitRefInfo,
    head: GitRefInfo,
    opts: &DiffOptions,
) -> DiffReport {
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    let mut report = DiffReport {
        base,
        head,
        ..Default::default()
    };
    let mut langs = BTreeMap::<String, DiffLangSummary>::new();
    let mut classes = BTreeMap::<FileClass, DiffClassSummary>::new();
    for row in &rows {
        report.files_total += 1;
        match row.status {
            DiffStatus::Added => report.files_added += 1,
            DiffStatus::Deleted => report.files_deleted += 1,
            DiffStatus::Modified => report.files_modified += 1,
            DiffStatus::Renamed => report.files_renamed += 1,
        }
        if row.binary {
            report.files_binary_skipped += 1;
            continue;
        }
        let c = classes
            .entry(row.class)
            .or_insert_with(|| DiffClassSummary {
                class: row.class,
                files: 0,
                delta: HunkDelta::default(),
            });
        c.files += 1;
        c.delta.merge(&row.delta);
        if opts.include_all_classes || !row.class.is_excluded_by_default() {
            report.totals.merge(&row.delta);
            let l = langs
                .entry(row.language.clone())
                .or_insert_with(|| DiffLangSummary {
                    language: row.language.clone(),
                    ..Default::default()
                });
            l.files += 1;
            l.delta.merge(&row.delta);
        }
    }
    report.languages = langs.into_values().collect();
    report.by_class = classes.into_values().collect();
    if opts.include_by_file {
        report.by_file = rows;
    }
    report
}

fn endpoint_oid(endpoint: &Endpoint) -> Option<gix::ObjectId> {
    match endpoint {
        Endpoint::Blob { oid, .. } | Endpoint::IndexEntry { oid, .. } => Some(*oid),
        _ => None,
    }
}
fn normalized_crlf(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
    bytes
        .iter()
        .enumerate()
        .filter_map(|(i, &b)| (b != b'\r' || bytes.get(i + 1) != Some(&b'\n')).then_some(b))
}
// Match core's BOM decoding so histogram indices address scan_lines classes.
fn diff_text(bytes: &[u8]) -> Cow<'_, [u8]> {
    let be = if bytes.starts_with(&[0xff, 0xfe]) {
        false
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        true
    } else {
        return Cow::Borrowed(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    };
    let (pairs, trailing) = bytes[2..].as_chunks::<2>();
    let words = pairs.iter().map(|b| {
        if be {
            u16::from_be_bytes([b[0], b[1]])
        } else {
            u16::from_le_bytes([b[0], b[1]])
        }
    });
    let mut text: String = char::decode_utf16(words)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    if !trailing.is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    Cow::Owned(text.into_bytes())
}
struct LineSignature {
    bytes: usize,
    lines: u64,
    hashes: HashMap<u64, u32>,
    binary: bool,
}
impl LineSignature {
    fn new(bytes: &[u8]) -> Self {
        let mut out = Self {
            bytes: bytes.len(),
            lines: 0,
            hashes: HashMap::new(),
            binary: ocloc_core::is_binary(bytes),
        };
        if !out.binary {
            for line in imara_diff::sources::byte_lines(diff_text(bytes).as_ref()) {
                let line = line.trim_ascii();
                if line.is_empty() {
                    continue;
                }
                let mut hash = 0xcbf29ce484222325u64;
                for b in line {
                    hash = (hash ^ u64::from(*b)).wrapping_mul(0x100000001b3);
                }
                *out.hashes.entry(hash).or_default() += 1;
                out.lines += 1;
            }
        }
        out
    }
    fn comparable(&self, other: &Self) -> bool {
        !self.binary
            && !other.binary
            && self.bytes.saturating_mul(2) >= other.bytes
            && other.bytes.saturating_mul(2) >= self.bytes
            && self.lines.saturating_mul(2) >= other.lines
            && other.lines.saturating_mul(2) >= self.lines
            && self.lines + other.lines > 0
    }
    fn similarity(&self, other: &Self) -> Option<f64> {
        if !self.comparable(other) {
            return None;
        }
        let intersection: u64 = self
            .hashes
            .iter()
            .map(|(h, n)| u64::from((*n).min(*other.hashes.get(h).unwrap_or(&0))))
            .sum();
        let score = 2.0 * intersection as f64 / (self.lines + other.lines) as f64;
        (score >= 0.5).then_some(score)
    }
}

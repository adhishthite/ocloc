use crate::{
    Result, err,
    repo::{self, Endpoint, Entries, GitRefInfo},
};
use imara_diff::{Algorithm, Diff, InternedInput};
use ocloc_core::{Counts, FileClass, LineClass, Registry, ScanOptions};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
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
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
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
    let (old, new, base, head) = match &opts.source {
        DiffSource::Range { base, head } => {
            let h = head.as_deref().unwrap_or("HEAD");
            let b = base.clone().unwrap_or_else(|| format!("{h}~1"));
            let a = repo::resolve(&r, &b)?;
            let z = repo::resolve(&r, h)?;
            (
                repo::tree(&r, Some(a))?,
                repo::tree(&r, Some(z))?,
                repo::info(&b, Some(a)),
                repo::info(h, Some(z)),
            )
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
            (
                repo::tree(&r, Some(a))?,
                repo::tree(&r, Some(z))?,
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
            let a = repo::index(&r)?;
            let b = repo::worktree(&r, &a, *include_untracked)?;
            (
                a,
                b,
                repo::info("index", None),
                repo::info("worktree", None),
            )
        }
    };
    let changes = changes(&shared, old, new, opts.detect_renames)?;
    let rows: Vec<_> = changes
        .par_iter()
        .map(|(a, b, status)| {
            let r = shared.to_thread_local();
            analyze(&r, a, b, *status, opts, reg)
        })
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
    let r = shared.to_thread_local();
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
    let mut rows: Vec<_> = candidates
        .into_par_iter()
        .map(|(a, b, s)| {
            let r = shared.to_thread_local();
            Ok(if a.read(&r)? == b.read(&r)? {
                None
            } else {
                Some((a, b, s))
            })
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut added: Vec<_> = new.into_values().map(Some).collect();
    for a in deleted {
        let mut best = None;
        let mut best_score = 0.0;
        if renames {
            let before = a.read(&r)?;
            for (i, b) in added
                .iter()
                .enumerate()
                .filter_map(|(i, b)| b.as_ref().map(|b| (i, b)))
            {
                let after = b.read(&r)?;
                let score = if before == after {
                    1.0
                } else if ocloc_core::is_binary(&before) || ocloc_core::is_binary(&after) {
                    0.0
                } else {
                    let input = InternedInput::new(before.as_slice(), after.as_slice());
                    let d = Diff::compute(Algorithm::Histogram, &input);
                    let n = input.before.len().max(input.after.len());
                    if n == 0 {
                        0.0
                    } else {
                        (input.before.len() as u32 - d.count_removals()) as f64 / n as f64
                    }
                };
                if score >= 0.5 && score > best_score {
                    best = Some(i);
                    best_score = score;
                }
                if score == 1.0 {
                    break;
                }
            }
        }
        if let Some(i) = best {
            rows.push((
                a,
                added[i].take().expect("available rename"),
                DiffStatus::Renamed,
            ));
        } else {
            rows.push((a, Endpoint::Absent, DiffStatus::Deleted));
        }
    }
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
    if !crate::snapshot::matches_path(r, path, &opts.extensions, &opts.pathspecs)? {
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
    let class = ocloc_core::classify_file(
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
    // Unknown text still has physical line churn; only core controls language and lexing.
    let (ar, ac) = scan(reg, la, &a, &opts.scan);
    let (br, bc) = scan(reg, lb, &b, &opts.scan);
    let input = InternedInput::new(a.as_slice(), b.as_slice());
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
pub(crate) fn scan(
    reg: &Registry,
    lang: Option<ocloc_core::LangId>,
    bytes: &[u8],
    opts: &ScanOptions,
) -> (ocloc_core::FileReport, Vec<LineClass>) {
    if let Some(lang) = lang {
        return ocloc_core::scan_lines(reg, lang, bytes, opts);
    }
    let classes: Vec<_> = imara_diff::sources::byte_lines(bytes)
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

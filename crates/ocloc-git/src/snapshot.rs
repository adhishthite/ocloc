use crate::{
    Result, err,
    repo::{self, GitRefInfo},
};
use gix::bstr::ByteSlice;
use ocloc_core::{Counts, FileClass, FileReport, Registry, ScanOptions};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default)]
pub struct SnapshotFilter {
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub exclude_languages: Option<HashSet<String>>,
    pub extensions: Option<HashSet<String>>,
    pub languages: Option<HashSet<String>>,
    pub pathspecs: Vec<String>,
    pub include_all_classes: bool,
    /// Prune vendored directories (`node_modules`, `vendor`, ...) while walking the
    /// revision's tree, before their tree or blob objects are read.
    pub skip_vendored: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct SnapshotFile {
    #[serde(serialize_with = "crate::serialize_path::path")]
    pub path: PathBuf,
    pub language: String,
    pub report: FileReport,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct SnapshotLanguage {
    pub language: String,
    pub files: u64,
    pub counts: Counts,
    pub tokens: u64,
    pub complexity: u64,
}
#[derive(Debug, Clone, Serialize)]
pub struct SnapshotClass {
    pub class: FileClass,
    pub files: u64,
    pub counts: Counts,
    pub tokens: u64,
    pub complexity: u64,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct SnapshotReport {
    pub revision: GitRefInfo,
    pub files: u64,
    pub counts: Counts,
    pub tokens: u64,
    pub complexity: u64,
    pub languages: Vec<SnapshotLanguage>,
    pub by_class: Vec<SnapshotClass>,
    pub by_file: Vec<SnapshotFile>,
}
#[derive(Debug, Clone, Serialize)]
pub struct RevisionComparison {
    pub base: SnapshotReport,
    pub head: SnapshotReport,
    pub delta: crate::HunkDelta,
}
pub(crate) fn matches_extension(path: &Path, extensions: &Option<HashSet<String>>) -> bool {
    extensions.as_ref().is_none_or(|s| {
        path.extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| s.contains(&x.to_ascii_lowercase()))
    })
}
pub(crate) struct PathMatcher(Option<gix::pathspec::Search>);
impl PathMatcher {
    pub(crate) fn new(r: &gix::Repository, patterns: &[String]) -> Result<Self> {
        if patterns.is_empty() {
            return Ok(Self(None));
        }
        let patterns = patterns
            .iter()
            .map(|p| gix::pathspec::parse(p.as_bytes().as_bstr(), Default::default()))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(err)?;
        if patterns.iter().any(|p| !p.attributes.is_empty()) {
            return Err(err("attribute pathspecs are not supported"));
        }
        Ok(Self(Some(
            gix::pathspec::Search::from_specs(patterns, None, r.workdir().unwrap_or(r.git_dir()))
                .map_err(err)?,
        )))
    }
    pub(crate) fn matches(&mut self, path: &Path) -> Result<bool> {
        let Some(search) = &mut self.0 else {
            return Ok(true);
        };
        let rel =
            gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path).map_err(err)?);
        Ok(search
            .pattern_matching_relative_path(rel.as_ref(), Some(false), &mut |_, _, _, _| false)
            .is_some_and(|m| !m.is_excluded()))
    }
}

pub fn scan_revision(
    path: &Path,
    rev: &str,
    reg: &Registry,
    opts: &ScanOptions,
    filter: &SnapshotFilter,
) -> Result<SnapshotReport> {
    let shared = repo::open(path)?;
    let r = shared.to_thread_local();
    let oid = repo::resolve(&r, rev)?;
    let entries: Vec<_> = repo::tree_pruned(&r, Some(oid), filter.skip_vendored)?
        .into_values()
        .collect();
    let mut matcher = PathMatcher::new(&r, &filter.pathspecs)?;
    let entries = entries
        .into_iter()
        .filter_map(|e| match matcher.matches(e.path().expect("blob path")) {
            Ok(true) => Some(Ok(e)),
            Ok(false) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<Vec<_>>>()?;
    let rows = entries
        .par_iter()
        .map(|e| {
            let p = e.path().expect("blob path");
            if !matches_extension(p, &filter.extensions) {
                return Ok(None);
            }
            let r = shared.to_thread_local();
            let bytes = e.read(&r)?;
            let size = bytes.len() as u64;
            if filter.min_size.is_some_and(|min| size < min)
                || filter.max_size.is_some_and(|max| size > max)
            {
                return Ok(None);
            }
            if ocloc_core::is_binary(&bytes) {
                return Ok(None);
            }
            let Some(lang) = reg.detect(p, &bytes) else {
                return Ok(None);
            };
            let language = reg.name(lang).to_owned();
            if filter
                .languages
                .as_ref()
                .is_some_and(|s| !s.contains(&language))
            {
                return Ok(None);
            }
            if filter
                .exclude_languages
                .as_ref()
                .is_some_and(|s| s.contains(&language))
            {
                return Ok(None);
            }
            let mut report = ocloc_core::scan_bytes(reg, lang, &bytes, opts);
            report.class = reg.classify_file(p, &bytes, Some(lang), None);
            Ok(Some(SnapshotFile {
                path: p.into(),
                language,
                report,
            }))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut result = aggregate(repo::info(rev, Some(oid)), rows, filter.include_all_classes);
    if opts.embedded == ocloc_core::EmbeddedMode::Split {
        attribute_children(&mut result, reg, filter.include_all_classes);
    }
    Ok(result)
}
pub(crate) fn aggregate(
    revision: GitRefInfo,
    mut rows: Vec<SnapshotFile>,
    all: bool,
) -> SnapshotReport {
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    let mut out = SnapshotReport {
        revision,
        ..Default::default()
    };
    let mut langs = BTreeMap::<String, SnapshotLanguage>::new();
    let mut classes = BTreeMap::<FileClass, SnapshotClass>::new();
    for row in &rows {
        let r = &row.report;
        let c = classes.entry(r.class).or_insert_with(|| SnapshotClass {
            class: r.class,
            files: 0,
            counts: Counts::default(),
            tokens: 0,
            complexity: 0,
        });
        c.files += 1;
        c.counts.merge(&r.counts);
        c.tokens += r.tokens;
        c.complexity += u64::from(r.complexity);
        if !all && r.class.is_excluded_by_default() {
            continue;
        }
        out.files += 1;
        out.counts.merge(&r.counts);
        out.tokens += r.tokens;
        out.complexity += u64::from(r.complexity);
        let l = langs
            .entry(row.language.clone())
            .or_insert_with(|| SnapshotLanguage {
                language: row.language.clone(),
                ..Default::default()
            });
        l.files += 1;
        l.counts.merge(&r.counts);
        l.tokens += r.tokens;
        l.complexity += u64::from(r.complexity);
    }
    out.languages = langs.into_values().collect();
    out.by_class = classes.into_values().collect();
    out.by_file = rows;
    out
}
pub fn compare_revisions(
    path: &Path,
    a: &str,
    b: &str,
    reg: &Registry,
    opts: &ScanOptions,
) -> Result<RevisionComparison> {
    let shared = repo::open(path)?;
    let r = shared.to_thread_local();
    let oid_a = repo::resolve(&r, a)?;
    let oid_b = repo::resolve(&r, b)?;
    let entries_a = repo::tree(&r, Some(oid_a))?;
    let entries_b = repo::tree(&r, Some(oid_b))?;

    let scan_one = |r: &gix::Repository, e: &repo::Endpoint| -> Result<Option<SnapshotFile>> {
        let p = e.path().expect("blob path");
        let bytes = e.read(r)?;
        if ocloc_core::is_binary(&bytes) {
            return Ok(None);
        }
        let Some(lang) = reg.detect(p, &bytes) else {
            return Ok(None);
        };
        let language = reg.name(lang).to_owned();
        let mut report = ocloc_core::scan_bytes(reg, lang, &bytes, opts);
        report.class = reg.classify_file(p, &bytes, Some(lang), None);
        Ok(Some(SnapshotFile {
            path: p.into(),
            language,
            report,
        }))
    };

    let list_a: Vec<_> = entries_a.values().collect();
    let scanned_a: Vec<Option<SnapshotFile>> = list_a
        .par_iter()
        .map(|e| {
            let r = shared.to_thread_local();
            scan_one(&r, e)
        })
        .collect::<Result<Vec<_>>>()?;

    // Index base results by `(path, oid)` so unchanged files in `b` are never re-read or rescanned.
    let mut base_by_path: std::collections::HashMap<&Path, (gix::ObjectId, Option<usize>)> =
        std::collections::HashMap::with_capacity(list_a.len());
    let mut rows_a = Vec::with_capacity(list_a.len());
    for (e, res) in list_a.iter().zip(scanned_a) {
        let repo::Endpoint::Blob { oid, path } = e else {
            continue;
        };
        let slot = res.map(|row| {
            let idx = rows_a.len();
            rows_a.push(row);
            idx
        });
        base_by_path.insert(path.as_path(), (*oid, slot));
    }

    let mut rows_b = Vec::with_capacity(entries_b.len());
    let mut to_scan_b = Vec::new();
    for e in entries_b.values() {
        if let repo::Endpoint::Blob { oid, path } = e
            && let Some(&(base_oid, slot)) = base_by_path.get(path.as_path())
            && base_oid == *oid
        {
            if let Some(idx) = slot {
                rows_b.push(rows_a[idx].clone());
            }
            continue;
        }
        to_scan_b.push(e);
    }

    if !to_scan_b.is_empty() {
        let fresh_b: Vec<SnapshotFile> = to_scan_b
            .par_iter()
            .map(|e| {
                let r = shared.to_thread_local();
                scan_one(&r, e)
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        rows_b.extend(fresh_b);
    }

    let mut base = aggregate(repo::info(a, Some(oid_a)), rows_a, false);
    let mut head = aggregate(repo::info(b, Some(oid_b)), rows_b, false);
    if opts.embedded == ocloc_core::EmbeddedMode::Split {
        attribute_children(&mut base, reg, false);
        attribute_children(&mut head, reg, false);
    }
    let delta = crate::HunkDelta {
        code_net: head.counts.code as i64 - base.counts.code as i64,
        comment_net: head.counts.comment as i64 - base.counts.comment as i64,
        blank_net: head.counts.blank as i64 - base.counts.blank as i64,
        total_net: head.counts.lines() as i64 - base.counts.lines() as i64,
        tokens_delta: head.tokens as i64 - base.tokens as i64,
        complexity_delta: head.complexity as i64 - base.complexity as i64,
        ..Default::default()
    };
    Ok(RevisionComparison { base, head, delta })
}

pub(crate) fn attribute_children(report: &mut SnapshotReport, reg: &Registry, all: bool) {
    for file in &report.by_file {
        for (lang, counts) in &file.report.children {
            if let Some(class) = report
                .by_class
                .iter_mut()
                .find(|c| c.class == file.report.class)
            {
                class.counts.merge(counts);
            }
            if !all && file.report.class.is_excluded_by_default() {
                continue;
            }
            report.counts.merge(counts);
            let name = reg.name(*lang);
            if let Some(row) = report.languages.iter_mut().find(|row| row.language == name) {
                row.counts.merge(counts);
            } else {
                report.languages.push(SnapshotLanguage {
                    language: name.into(),
                    counts: *counts,
                    ..Default::default()
                });
            }
        }
    }
    report.languages.sort_by(|a, b| a.language.cmp(&b.language));
}

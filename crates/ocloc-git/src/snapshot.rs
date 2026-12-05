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
pub(crate) fn matches_path(
    r: &gix::Repository,
    path: &Path,
    extensions: &Option<HashSet<String>>,
    patterns: &[String],
) -> Result<bool> {
    if extensions.as_ref().is_some_and(|s| {
        !path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| s.contains(&x.to_ascii_lowercase()))
    }) {
        return Ok(false);
    }
    PathMatcher::new(r, patterns)?.matches(path)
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
        Ok(search
            .pattern_matching_relative_path(
                gix::path::into_bstr(path).map_err(err)?.as_ref(),
                Some(false),
                &mut |_, _, _, _| false,
            )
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
    let entries: Vec<_> = repo::tree(&r, Some(oid))?.into_values().collect();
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
            let r = shared.to_thread_local();
            let p = e.path().expect("blob path");
            if !matches_path(&r, p, &filter.extensions, &[])? {
                return Ok(None);
            }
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
    let base = scan_revision(path, a, reg, opts, &SnapshotFilter::default())?;
    let head = scan_revision(path, b, reg, opts, &SnapshotFilter::default())?;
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

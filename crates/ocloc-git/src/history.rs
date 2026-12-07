use crate::{
    Result, err, repo,
    snapshot::{self, SnapshotFile, SnapshotLanguage},
};
use ocloc_core::{Counts, FileClass, FileReport, LangId, PathDetection, Registry, ScanOptions};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

#[derive(Debug, Clone, Copy, Default)]
pub enum HistoryInterval {
    Daily,
    Weekly,
    Monthly,
    #[default]
    EveryCommit,
    Commits(usize),
}
#[derive(Debug, Clone, Default)]
pub struct HistoryOptions {
    pub revision: Option<String>,
    pub interval: HistoryInterval,
    pub max_points: Option<usize>,
    pub scan: ScanOptions,
    pub include_all_classes: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct HistoryPoint {
    pub oid: String,
    pub short_oid: String,
    pub timestamp_secs: i64,
    pub date_iso: String,
    pub files: u64,
    pub counts: Counts,
    pub tokens: u64,
    pub languages: Vec<SnapshotLanguage>,
    pub cache_hits: usize,
    pub cache_misses: usize,
}
pub(crate) fn commits(
    r: &gix::Repository,
    rev: &str,
    limit: Option<usize>,
) -> Result<Vec<(gix::ObjectId, i64, String)>> {
    let shallow = repo::shallow_commits(r)?;
    let mut oid = repo::resolve(r, rev)?;
    let mut out = Vec::new();
    while limit.is_none_or(|n| out.len() < n) {
        let c = r
            .find_object(oid)
            .map_err(err)?
            .peel_to_commit()
            .map_err(err)?;
        let time = c.time().map_err(err)?;
        let date = time
            .format(gix::date::time::format::ISO8601_STRICT)
            .map_err(err)?;
        out.push((oid, time.seconds, date));
        if shallow.contains(&oid) {
            break;
        }
        let Some(parent) = c.parent_ids().next() else {
            break;
        };
        oid = parent.detach();
    }
    Ok(out)
}
pub fn compute_history(
    path: &Path,
    opts: &HistoryOptions,
    reg: &Registry,
) -> Result<Vec<HistoryPoint>> {
    if matches!(opts.interval, HistoryInterval::Commits(0)) {
        return Err(err("commit sampling interval must be positive"));
    }
    let shared = repo::open(path)?;
    let r = shared.to_thread_local();
    let commits = commits(&r, opts.revision.as_deref().unwrap_or("HEAD"), None)?;
    let mut seen = HashSet::new();
    let mut selected: Vec<_> = commits
        .into_iter()
        .enumerate()
        .filter(|(i, (_, ts, date))| match opts.interval {
            HistoryInterval::EveryCommit => true,
            HistoryInterval::Commits(n) => i % n == 0,
            HistoryInterval::Daily => seen.insert(format!("day:{}", &date[..10])),
            HistoryInterval::Weekly => {
                seen.insert(format!("week:{}", (ts + 3 * 86400).div_euclid(7 * 86400)))
            }
            HistoryInterval::Monthly => seen.insert(format!("month:{}", &date[..7])),
        })
        .map(|(_, c)| c)
        .collect();
    if let Some(n) = opts.max_points {
        if n == 0 {
            return Ok(Vec::new());
        }
        if selected.len() > n {
            selected = (0..n)
                .map(|i| {
                    selected[if n == 1 {
                        0
                    } else {
                        i * (selected.len() - 1) / (n - 1)
                    }]
                    .clone()
                })
                .collect();
        }
    }
    let mut cache = HashMap::<(gix::ObjectId, LangId), FileReport>::new();
    let mut binary_oids = HashSet::<gix::ObjectId>::new();
    let mut unknown_content = HashSet::<(gix::ObjectId, std::ffi::OsString)>::new();
    let mut out = Vec::new();
    for (oid, ts, date) in selected {
        let entries: Vec<_> = repo::tree(&r, Some(oid))?.into_values().collect();
        let mut hits = 0;
        let mut misses = 0;
        let mut rows = Vec::new();
        for e in &entries {
            let p = e.path().expect("blob path");
            let repo::Endpoint::Blob { oid, .. } = e else {
                unreachable!()
            };
            if binary_oids.contains(oid) {
                continue;
            }
            let (lang, bytes) = match reg.detect_path(p) {
                PathDetection::Matched(lang) if cache.contains_key(&(*oid, lang)) => (lang, None),
                detection => {
                    let unknown_key = matches!(detection, PathDetection::Unknown)
                        .then(|| (*oid, p.file_name().unwrap_or_default().to_os_string()));
                    if let Some(ref key) = unknown_key
                        && unknown_content.contains(key)
                    {
                        continue;
                    }
                    let bytes = e.read(&r)?;
                    if ocloc_core::is_binary(&bytes) {
                        binary_oids.insert(*oid);
                        continue;
                    }
                    let lang = match detection {
                        PathDetection::Matched(lang) => lang,
                        _ => {
                            let Some(lang) = reg.detect(p, &bytes) else {
                                if let Some(key) = unknown_key {
                                    unknown_content.insert(key);
                                }
                                continue;
                            };
                            lang
                        }
                    };
                    (lang, Some(bytes))
                }
            };
            let mut report = if let Some(report) = cache.get(&(*oid, lang)) {
                hits += 1;
                report.clone()
            } else {
                misses += 1;
                let bytes = bytes.as_deref().expect("uncached blob bytes");
                let mut report = ocloc_core::scan_bytes(reg, lang, bytes, &opts.scan);
                // Cache content-only classification; path rules are applied below.
                report.class = reg.classify_file(Path::new(""), bytes, Some(lang), None);
                cache.insert((*oid, lang), report.clone());
                report
            };
            let path_class = reg.classify_file(p, b"", Some(lang), None);
            report.class = match (path_class, report.class) {
                (FileClass::Vendored, _) => FileClass::Vendored,
                (FileClass::Generated, _) | (_, FileClass::Generated) => FileClass::Generated,
                (FileClass::Minified, _) | (_, FileClass::Minified) => FileClass::Minified,
                (class, _) => class,
            };
            rows.push(SnapshotFile {
                path: p.to_path_buf(),
                language: reg.name(lang).into(),
                report,
            });
        }
        let mut report = snapshot::aggregate(
            repo::info(&oid.to_string(), Some(oid)),
            rows,
            opts.include_all_classes,
        );
        if opts.scan.embedded == ocloc_core::EmbeddedMode::Split {
            snapshot::attribute_children(&mut report, reg, opts.include_all_classes);
        }
        out.push(HistoryPoint {
            oid: oid.to_string(),
            short_oid: oid.to_string()[..7].into(),
            timestamp_secs: ts,
            date_iso: date,
            files: report.files,
            counts: report.counts,
            tokens: report.tokens,
            languages: report.languages,
            cache_hits: hits,
            cache_misses: misses,
        });
    }
    out.reverse();
    Ok(out)
}

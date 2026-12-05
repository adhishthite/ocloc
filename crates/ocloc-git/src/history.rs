use crate::{
    Result, err, repo,
    snapshot::{self, SnapshotFile, SnapshotLanguage},
};
use ocloc_core::{Counts, FileReport, LangId, Registry, ScanOptions};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::RwLock,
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
    let cache = RwLock::new(HashMap::<(gix::ObjectId, LangId), FileReport>::new());
    let mut out = Vec::new();
    for (oid, ts, date) in selected {
        let entries: Vec<_> = repo::tree(&r, Some(oid))?.into_values().collect();
        let jobs = entries
            .par_iter()
            .map(|e| {
                let local = shared.to_thread_local();
                let bytes = e.read(&local)?;
                if ocloc_core::is_binary(&bytes) {
                    return Ok(None);
                }
                let p = e.path().expect("blob path");
                let Some(lang) = reg.detect(p, &bytes) else {
                    return Ok(None);
                };
                let repo::Endpoint::Blob { oid, .. } = e else {
                    unreachable!()
                };
                Ok(Some((p.to_path_buf(), *oid, lang, bytes)))
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let blobs: HashMap<_, _> = jobs
            .iter()
            .map(|(_, oid, lang, bytes)| ((*oid, *lang), bytes.as_slice()))
            .collect();
        let misses = populate_cache(&cache, &blobs, reg, &opts.scan)?;
        let hits = jobs.len() - misses;
        let rows = jobs
            .par_iter()
            .map(|(p, oid, lang, bytes)| {
                let mut report = cache
                    .read()
                    .map_err(err)?
                    .get(&(*oid, *lang))
                    .expect("populated cache")
                    .clone();
                // Classification depends on the path and must never be memoized by OID.
                report.class = ocloc_core::classify_file(p, bytes, Some(*lang), None);
                Ok(SnapshotFile {
                    path: p.clone(),
                    language: reg.name(*lang).into(),
                    report,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let report = snapshot::aggregate(
            repo::info(&oid.to_string(), Some(oid)),
            rows,
            opts.include_all_classes,
        );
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

// A commit supplies each OID/language pair once. Commits are processed in order,
// so parallel workers never scan duplicate keys, and scanning holds no write lock.
fn populate_cache(
    cache: &RwLock<HashMap<(gix::ObjectId, LangId), FileReport>>,
    blobs: &HashMap<(gix::ObjectId, LangId), &[u8]>,
    reg: &Registry,
    opts: &ScanOptions,
) -> Result<usize> {
    let guard = cache.read().map_err(err)?;
    let missing: Vec<_> = blobs
        .iter()
        .filter(|(key, _)| !guard.contains_key(key))
        .collect();
    drop(guard);
    let scanned: Vec<_> = missing
        .par_iter()
        .map(|(key, bytes)| (**key, ocloc_core::scan_bytes(reg, key.1, bytes, opts)))
        .collect();
    let count = scanned.len();
    cache.write().map_err(err)?.extend(scanned);
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oid_cache_scans_each_language_pair_once() {
        let reg = Registry::builtin();
        let lang = reg
            .detect(Path::new("a.rs"), b"fn a() {}\n")
            .unwrap_or(LangId(0));
        let oid = gix::ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
        let blobs = HashMap::from([((oid, lang), b"fn a() {}\n".as_slice())]);
        let cache = RwLock::new(HashMap::new());
        assert_eq!(
            populate_cache(&cache, &blobs, reg, &ScanOptions::default()).unwrap(),
            1
        );
        assert_eq!(
            populate_cache(&cache, &blobs, reg, &ScanOptions::default()).unwrap(),
            0
        );
        assert_eq!(cache.read().unwrap().len(), 1);
    }
}

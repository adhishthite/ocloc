use crate::{
    Result,
    diff::{self, DiffOptions, DiffStatus},
    err, repo,
};
use ocloc_core::{Registry, ScanOptions};
use rayon::prelude::*;
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct HotspotOptions {
    pub since_days: Option<u64>,
    pub max_commits: Option<usize>,
    pub top_n: usize,
    pub scan: ScanOptions,
}
impl Default for HotspotOptions {
    fn default() -> Self {
        Self {
            since_days: Some(90),
            max_commits: Some(1000),
            top_n: 20,
            scan: ScanOptions::default(),
        }
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct HotspotEntry {
    #[serde(serialize_with = "crate::serialize_path::path")]
    pub path: PathBuf,
    pub language: String,
    pub commits: u64,
    pub churn: u64,
    pub code: u64,
    pub complexity: u32,
    pub score: f64,
}
/// Score = physical churn * current cyclomatic complexity. Deleted files are omitted.
pub fn compute_hotspots(
    path: &Path,
    opts: &HotspotOptions,
    reg: &Registry,
) -> Result<Vec<HotspotEntry>> {
    let shared = repo::open(path)?;
    let r = shared.to_thread_local();
    let history = crate::history::commits(&r, "HEAD", opts.max_commits)?;
    let cutoff = opts.since_days.map(|days| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .saturating_sub(days.saturating_mul(86400)) as i64
    });
    let diff_opts = DiffOptions {
        scan: opts.scan,
        ..Default::default()
    };
    let mut touches = HashMap::<PathBuf, (u64, u64)>::new();
    let mut head_alias = HashMap::<PathBuf, PathBuf>::new();
    for (oid, ts, _) in history {
        if cutoff.is_some_and(|c| ts < c) {
            continue;
        }
        let c = r
            .find_object(oid)
            .map_err(err)?
            .peel_to_commit()
            .map_err(err)?;
        let parent = c.parent_ids().next().map(|p| p.detach());
        let changes = diff::changes(
            &shared,
            repo::tree(&r, parent)?,
            repo::tree(&r, Some(oid))?,
            true,
        )?;
        let rows = changes
            .par_iter()
            .map(|(a, b, s)| diff::analyze(&shared.to_thread_local(), a, b, *s, &diff_opts, reg))
            .collect::<Result<Vec<_>>>()?;
        for row in rows.into_iter().flatten().filter(|r| !r.binary) {
            let canonical = head_alias
                .get(&row.path)
                .cloned()
                .unwrap_or_else(|| row.path.clone());
            if row.status == DiffStatus::Renamed
                && let Some(old_path) = row.old_path
            {
                head_alias.insert(old_path, canonical.clone());
            }
            let entry = touches.entry(canonical).or_default();
            entry.0 += 1;
            entry.1 += row.delta.churn;
        }
    }
    let mut scan = opts.scan;
    scan.compute_complexity = true;
    let snapshot = crate::snapshot::scan_revision(path, "HEAD", reg, &scan, &Default::default())?;
    let mut out: Vec<_> = snapshot
        .by_file
        .into_iter()
        .filter_map(|f| {
            let (commits, churn) = touches.get(&f.path).copied()?;
            if f.report.class.is_excluded_by_default() {
                return None;
            }
            Some(HotspotEntry {
                path: f.path,
                language: f.language,
                commits,
                churn,
                code: f.report.counts.code,
                complexity: f.report.complexity,
                score: churn as f64 * f64::from(f.report.complexity),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| b.churn.cmp(&a.churn))
            .then_with(|| a.path.cmp(&b.path))
    });
    out.truncate(opts.top_n);
    Ok(out)
}

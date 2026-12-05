//! LLM context budget planner: ranks files and packs them greedily into a token budget.

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;
use ocloc_core::{FileClass, Registry};
use rayon::prelude::*;

use super::TokenMode;
use super::scan::{ScanConfig, scan};
use crate::report::{ContextItem, ContextManifest, ContextOmission, FileEntry, SCHEMA_VERSION};

#[derive(Debug, Clone)]
pub struct ContextConfig {
    pub budget: u64,
    pub reserve: u64,
    pub tokenizer: TokenMode,
}

/// Files changed in Git, used to rank them first.
#[derive(Debug, Clone, Default)]
pub struct ChangeSet {
    /// Human-readable source, e.g. `git merge-base origin/main`.
    pub label: String,
    /// Canonical absolute paths of changed files that still exist.
    pub paths: HashSet<PathBuf>,
}

fn class_rank(c: FileClass) -> u8 {
    match c {
        FileClass::Source => 0,
        FileClass::Test => 1,
        FileClass::Config => 2,
        FileClass::Docs => 3,
        _ => 4,
    }
}

/// The exact bytes a packed file contributes: `--- path ---\n` + content + `\n`.
pub fn framed(path: &str, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len() + content.len() + 10);
    out.extend_from_slice(b"--- ");
    out.extend_from_slice(path.as_bytes());
    out.extend_from_slice(b" ---\n");
    out.extend_from_slice(content);
    out.push(b'\n');
    out
}

/// Scans `scan_cfg.paths[0]`, ranks files (changed first, then source, test, config,
/// docs), and packs them greedily into `budget - reserve` tokens.
pub fn plan(
    scan_cfg: &ScanConfig,
    reg: &Registry,
    cfg: &ContextConfig,
    changes: Option<&ChangeSet>,
) -> Result<ContextManifest> {
    cfg.tokenizer.ensure_available()?;
    let mut sc = scan_cfg.clone();
    sc.collect_files = true;
    sc.tokens = None;
    let report = scan(&sc, reg)?;

    let is_changed = |f: &FileEntry| {
        changes
            .is_some_and(|ch| std::fs::canonicalize(&f.path).is_ok_and(|p| ch.paths.contains(&p)))
    };
    let mut ranked: Vec<(bool, &FileEntry)> =
        report.by_file.iter().map(|f| (is_changed(f), f)).collect();
    ranked.sort_by(|(ca, a), (cb, b)| {
        cb.cmp(ca)
            .then(class_rank(a.class).cmp(&class_rank(b.class)))
            .then_with(|| a.path.cmp(&b.path))
    });

    let available = cfg.budget.saturating_sub(cfg.reserve);
    let mut used = 0u64;
    let mut included = Vec::new();
    let mut omitted = Vec::new();
    // Reading and tokenizing dominates (exact BPE especially), so do it in parallel;
    // packing below stays sequential and deterministic.
    let costs: Vec<Result<u64, String>> = ranked
        .par_iter()
        .map(|(_, f)| {
            std::fs::read(&f.path)
                .map(|c| cfg.tokenizer.count(&framed(&f.path, &c)))
                .map_err(|e| format!("unreadable: {e}"))
        })
        .collect();
    for ((changed, f), cost) in ranked.into_iter().zip(costs) {
        let tokens = match cost {
            Ok(t) => t,
            Err(reason) => {
                omitted.push(ContextOmission {
                    path: f.path.clone(),
                    tokens: 0,
                    reason,
                });
                continue;
            }
        };
        let remaining = available - used;
        if tokens > remaining {
            omitted.push(ContextOmission {
                path: f.path.clone(),
                tokens,
                reason: format!("needs {tokens} tokens; {remaining} remaining"),
            });
            continue;
        }
        used += tokens;
        let reason = if changed {
            format!("changed ({})", changes.map_or("", |c| c.label.as_str()))
        } else {
            format!("{} file", f.class.as_str())
        };
        included.push(ContextItem {
            path: f.path.clone(),
            language: f.language.clone(),
            class: f.class,
            tokens,
            lines: f.counts.lines(),
            reason,
        });
    }

    let root = scan_cfg
        .paths
        .first()
        .map_or_else(|| ".".to_string(), |p| super::scan::display_path(p));
    Ok(ContextManifest {
        schema_version: SCHEMA_VERSION,
        source: match changes {
            Some(c) => format!("{} ({root})", c.label),
            None => format!("directory {root}"),
        },
        tokenizer: cfg.tokenizer.as_str().to_string(),
        exact: cfg.tokenizer.is_exact(),
        budget: cfg.budget,
        reserved: cfg.reserve,
        available,
        used_tokens: used,
        remaining_tokens: available - used,
        fits: omitted.is_empty(),
        included,
        omitted,
    })
}

/// Collects the files changed by a Git diff source (deleted files are skipped).
#[cfg(feature = "git")]
pub fn git_changes(
    path: &std::path::Path,
    source: ocloc_git::DiffSource,
    label: String,
    reg: &Registry,
) -> Result<ChangeSet> {
    let root = ocloc_git::discover_repo_root(path)?;
    let opts = ocloc_git::DiffOptions {
        source,
        include_by_file: true,
        include_all_classes: true,
        ..Default::default()
    };
    let report = ocloc_git::compute_diff(path, &opts, reg)?;
    let paths = report
        .by_file
        .iter()
        .filter(|f| f.status != ocloc_git::DiffStatus::Deleted)
        .filter_map(|f| std::fs::canonicalize(root.join(&f.path)).ok())
        .collect();
    Ok(ChangeSet { label, paths })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_is_exact() {
        assert_eq!(framed("a.rs", b"fn x() {}"), b"--- a.rs ---\nfn x() {}\n");
    }

    #[test]
    fn ranks_source_before_docs() {
        assert!(class_rank(FileClass::Source) < class_rank(FileClass::Test));
        assert!(class_rank(FileClass::Test) < class_rank(FileClass::Config));
        assert!(class_rank(FileClass::Config) < class_rank(FileClass::Docs));
    }
}

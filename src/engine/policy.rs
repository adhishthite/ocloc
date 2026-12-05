//! Diff policy thresholds (CI gates) evaluated against a Git diff report.

use anyhow::{Result, anyhow, bail};
use ocloc_core::{FileClass, Registry};
use ocloc_git::DiffReport;

use crate::report::PolicyViolation;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Policy {
    pub max_code_added: Option<u64>,
    /// Code lines added + removed.
    pub max_code_churn: Option<u64>,
    /// All physical lines added + removed.
    pub max_total_changed: Option<u64>,
    pub max_files: Option<u64>,
    /// `(canonical language name, max code lines added)`.
    pub max_code_added_lang: Vec<(String, u64)>,
    /// Minimum test code added per source code line added.
    pub min_test_ratio: Option<f64>,
}

impl Policy {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Parses `LANG:N` specs. Each spec may hold several comma-separated entries
/// (`Rust:500,Python:100`). Language names are resolved case-insensitively.
pub fn parse_lang_limits(reg: &Registry, specs: &[String]) -> Result<Vec<(String, u64)>> {
    let mut out: Vec<(String, u64)> = Vec::new();
    for spec in specs {
        for item in spec.split(',').map(str::trim) {
            if item.is_empty() {
                bail!(
                    "invalid --max-code-added-lang {spec:?}: empty entry; expected LANG:N (e.g. Rust:500)"
                );
            }
            let (name, n) = item.rsplit_once(':').ok_or_else(|| {
                anyhow!("invalid --max-code-added-lang {item:?}: expected LANG:N (e.g. Rust:500)")
            })?;
            let n: u64 = n.trim().parse().map_err(|_| {
                anyhow!("invalid --max-code-added-lang {item:?}: {n:?} is not a whole number")
            })?;
            let Some(id) = reg.by_name(name.trim()) else {
                bail!(
                    "invalid --max-code-added-lang {item:?}: unknown language {:?} \
                     (see `ocloc languages`)",
                    name.trim()
                );
            };
            let name = reg.name(id).to_string();
            match out.iter_mut().find(|(l, _)| *l == name) {
                Some(e) => e.1 = n,
                None => out.push((name, n)),
            }
        }
    }
    Ok(out)
}

fn violation(
    rule: &str,
    message: String,
    actual: impl ToString,
    limit: impl ToString,
) -> PolicyViolation {
    PolicyViolation {
        rule: rule.to_string(),
        message,
        actual: actual.to_string(),
        limit: limit.to_string(),
    }
}

pub fn evaluate(report: &DiffReport, policy: &Policy) -> Vec<PolicyViolation> {
    let t = &report.totals;
    let mut out = Vec::new();
    let mut check = |rule: &str, what: &str, actual: u64, limit: Option<u64>| {
        if let Some(limit) = limit
            && actual > limit
        {
            out.push(violation(
                rule,
                format!("{what} {actual} exceeds limit {limit}"),
                actual,
                limit,
            ));
        }
    };
    check(
        "max_code_added",
        "code lines added",
        t.code_added,
        policy.max_code_added,
    );
    check(
        "max_code_churn",
        "code churn",
        t.code_added + t.code_removed,
        policy.max_code_churn,
    );
    check(
        "max_total_changed",
        "total lines changed",
        t.total_added + t.total_removed,
        policy.max_total_changed,
    );
    check(
        "max_files",
        "files changed",
        report.files_total,
        policy.max_files,
    );
    for (lang, limit) in &policy.max_code_added_lang {
        let added = report
            .languages
            .iter()
            .find(|l| l.language == *lang)
            .map_or(0, |l| l.delta.code_added);
        if added > *limit {
            out.push(violation(
                "max_code_added_lang",
                format!("{lang} code lines added {added} exceeds limit {limit}"),
                added,
                limit,
            ));
        }
    }
    if let Some(min) = policy.min_test_ratio {
        let added = |c: FileClass| {
            report
                .by_class
                .iter()
                .find(|s| s.class == c)
                .map_or(0, |s| s.delta.code_added)
        };
        let source = added(FileClass::Source);
        let test = added(FileClass::Test);
        if source > 0 {
            let ratio = test as f64 / source as f64;
            if ratio < min {
                out.push(violation(
                    "min_test_ratio",
                    format!(
                        "test-to-source ratio of new code {ratio:.2} ({test} test / {source} \
                         source lines) is below minimum {min}"
                    ),
                    format!("{ratio:.2}"),
                    min,
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ocloc_git::{DiffClassSummary, DiffLangSummary, HunkDelta};

    fn delta(code_added: u64, code_removed: u64) -> HunkDelta {
        HunkDelta {
            code_added,
            code_removed,
            total_added: code_added + 2,
            total_removed: code_removed,
            ..Default::default()
        }
    }

    fn report() -> DiffReport {
        DiffReport {
            files_total: 3,
            languages: vec![
                DiffLangSummary {
                    language: "Rust".into(),
                    files: 2,
                    delta: delta(120, 10),
                },
                DiffLangSummary {
                    language: "Python".into(),
                    files: 1,
                    delta: delta(30, 0),
                },
            ],
            by_class: vec![
                DiffClassSummary {
                    class: FileClass::Source,
                    files: 2,
                    delta: delta(140, 10),
                },
                DiffClassSummary {
                    class: FileClass::Test,
                    files: 1,
                    delta: delta(10, 0),
                },
            ],
            totals: delta(150, 10),
            ..Default::default()
        }
    }

    #[test]
    fn parses_repeated_and_comma_separated_limits() {
        let reg = Registry::builtin();
        let specs = ["rust:500,Python:100".to_string(), "Go:7".to_string()];
        let got = parse_lang_limits(reg, &specs).unwrap();
        assert_eq!(
            got,
            [
                ("Rust".to_string(), 500),
                ("Python".to_string(), 100),
                ("Go".to_string(), 7)
            ]
        );
    }

    #[test]
    fn rejects_malformed_limits() {
        let reg = Registry::builtin();
        for bad in [
            "Rust",
            "Rust:abc",
            "Rust:-1",
            "Klingon:5",
            "Rust:5,Python",
            "",
            " ",
            ",,",
            "Rust:1,",
            ",Rust:1",
        ] {
            assert!(
                parse_lang_limits(reg, &[bad.to_string()]).is_err(),
                "{bad} should be rejected"
            );
        }
    }

    #[test]
    fn reports_each_violated_rule() {
        let policy = Policy {
            max_code_added: Some(100),
            max_code_churn: Some(1000),
            max_total_changed: Some(150),
            max_files: Some(2),
            max_code_added_lang: vec![("Rust".into(), 100), ("Python".into(), 100)],
            min_test_ratio: Some(0.5),
        };
        let rules: Vec<_> = evaluate(&report(), &policy)
            .into_iter()
            .map(|v| v.rule)
            .collect();
        assert_eq!(
            rules,
            [
                "max_code_added",
                "max_total_changed",
                "max_files",
                "max_code_added_lang",
                "min_test_ratio"
            ]
        );
        assert!(evaluate(&report(), &Policy::default()).is_empty());
    }
}

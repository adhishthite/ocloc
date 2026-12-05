//! One-screen codebase brief: build systems, language mix, test ratio, and hot spots.

use std::path::Path;

use anyhow::Result;
use ocloc_core::{FileClass, Registry};

use super::scan::{ScanConfig, display_path, scan};
use super::tree::build_tree;
use super::{SortBy, TokenMode, sort_files};
use crate::report::{BriefReport, SCHEMA_VERSION};

const TOP_LANGS: usize = 8;
const TOP_DIRS: usize = 10;
const LARGEST: usize = 10;

/// Marker files at the project root and the build system they indicate.
const BUILD_MARKERS: [(&str, &str); 14] = [
    ("Cargo.toml", "Cargo"),
    ("package.json", "npm"),
    ("pyproject.toml", "Python (pyproject)"),
    ("go.mod", "Go modules"),
    ("Makefile", "Make"),
    ("CMakeLists.txt", "CMake"),
    ("Dockerfile", "Docker"),
    ("pom.xml", "Maven"),
    ("build.gradle", "Gradle"),
    ("build.gradle.kts", "Gradle"),
    ("Gemfile", "Bundler"),
    ("mix.exs", "Mix"),
    ("flake.nix", "Nix flake"),
    ("BUILD.bazel", "Bazel"),
];

pub fn detect_build_systems(root: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (file, name) in BUILD_MARKERS {
        if root.join(file).is_file() && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

fn ratio(num: u64, den: u64) -> f64 {
    if den == 0 {
        0.0
    } else {
        num as f64 / den as f64
    }
}

/// Scans `root` and summarizes it.
pub fn brief(scan_cfg: &ScanConfig, root: &Path, reg: &Registry) -> Result<BriefReport> {
    let mut sc = scan_cfg.clone();
    sc.paths = vec![root.to_path_buf()];
    sc.collect_files = true;
    sc.tokens = Some(sc.tokens.unwrap_or(TokenMode::Fast));
    sc.sort = SortBy::Code;
    let report = scan(&sc, reg)?;

    let class_code = |c: FileClass| {
        report
            .by_class
            .iter()
            .find(|s| s.class == c)
            .map_or(0, |s| s.counts.code)
    };
    let t = &report.totals.counts;
    let all_lines = t.lines() + report.hidden.hidden_code_lines();

    let tree = build_tree(root, &report.by_file, 1, SortBy::Code);
    let top_dirs = tree
        .children
        .into_iter()
        .filter(|n| n.is_dir)
        .take(TOP_DIRS)
        .collect();

    let mut largest = report.by_file.clone();
    sort_files(&mut largest, SortBy::Code);
    largest.truncate(LARGEST);

    let mut top_languages = report.languages.clone();
    top_languages.truncate(TOP_LANGS);

    Ok(BriefReport {
        schema_version: SCHEMA_VERSION,
        root: display_path(root),
        total_files: report.totals.files,
        counts: *t,
        bytes: report.totals.bytes,
        tokens: report.totals.tokens,
        tokens_exact: report.tokens_exact,
        test_ratio: ratio(class_code(FileClass::Test), class_code(FileClass::Source)),
        comment_density: ratio(t.comment, t.code + t.comment),
        generated_share: ratio(report.hidden.generated_lines, all_lines),
        build_systems: detect_build_systems(root),
        top_languages,
        top_dirs,
        largest_files: largest,
        hidden: report.hidden,
    })
}

use super::*;
use crate::report::*;
use ocloc_core::{Counts, FileClass};
fn scan() -> ScanReport {
    let counts = Counts {
        code: 12,
        comment: 3,
        blank: 2,
        ..Default::default()
    };
    ScanReport {
        schema_version: 2,
        paths: vec![".".into()],
        languages: vec![LangSummary {
            language: "Rust".into(),
            files: 1,
            counts,
            tokens: 40,
            ..Default::default()
        }],
        by_class: vec![],
        by_file: vec![FileEntry {
            path: "a,\"b\",c\nd.rs".into(),
            language: "Rust".into(),
            class: FileClass::Source,
            counts,
            bytes: 80,
            tokens: 40,
            complexity: 2,
        }],
        hidden: HiddenSummary {
            generated_files: 2,
            generated_lines: 42,
            ..Default::default()
        },
        totals: TotalsSummary {
            files: 1,
            counts,
            tokens: 40,
            ..Default::default()
        },
        stats: ScanStats {
            elapsed_seconds: Some(0.5),
            ..Default::default()
        },
        show_tokens: true,
        tokens_exact: false,
        tokens_budget: Some(100),
        show_complexity: true,
        included_all_classes: false,
        tree: None,
    }
}
#[test]
fn all_formats_are_deterministic() {
    for format in [
        OutputFormat::Table,
        OutputFormat::Json,
        OutputFormat::Ndjson,
        OutputFormat::Csv,
        OutputFormat::Markdown,
        OutputFormat::Html,
        OutputFormat::GitHub,
    ] {
        let r = scan();
        let o = FormatOptions::default();
        let first = render_scan(&r, format, &o);
        assert!(!first.is_empty());
        assert_eq!(first, render_scan(&r, format, &o));
        assert!(!first.contains('\u{1b}'));
    }
}
#[test]
fn table_visibility_tokens_and_stats() {
    let mut r = scan();
    let o = FormatOptions::default();
    let text = render_scan(&r, OutputFormat::Table, &o);
    assert!(text.contains("pass --all to include"));
    assert!(text.contains("≈40"));
    assert!(text.contains("40.0% of budget"));
    assert!(!text.contains("Elapsed"));
    assert!(text.contains("Complexity"));
    r.tokens_exact = true;
    assert!(!render_scan(&r, OutputFormat::Table, &o).contains('≈'));
    r.included_all_classes = true;
    assert!(!render_scan(&r, OutputFormat::Table, &o).contains("pass --all"));
    let stats = render_scan(
        &r,
        OutputFormat::Table,
        &FormatOptions {
            show_stats: true,
            ..o
        },
    );
    assert!(stats.contains("Elapsed: 0.500s"));
    assert!(stats.contains("Files/s"));
    assert!(
        render_scan(&r, OutputFormat::Table, &FormatOptions { color: true, ..o })
            .contains('\u{1b}')
    );
}
#[test]
fn csv_roundtrips_special_paths_with_one_schema() {
    let r = scan();
    let text = render_scan(&r, OutputFormat::Csv, &FormatOptions::default());
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    assert_eq!(&reader.headers().unwrap()[0], "Path");
    let rows = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(&rows[0][0], r.by_file[0].path);
    let text = render_scan(
        &r,
        OutputFormat::Csv,
        &FormatOptions {
            summary_only: true,
            ..Default::default()
        },
    );
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    assert_eq!(&reader.headers().unwrap()[0], "Language");
    assert!(reader.records().all(|r| r.is_ok()));
}
#[test]
fn ndjson_rows_are_valid_and_summary_selects_languages() {
    let r = scan();
    for summary_only in [false, true] {
        let text = render_scan(
            &r,
            OutputFormat::Ndjson,
            &FormatOptions {
                summary_only,
                ..Default::default()
            },
        );
        for line in text.lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert!(row.is_object());
            assert_eq!(row.get("path").is_some(), !summary_only);
        }
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&render_scan(
            &r,
            OutputFormat::Json,
            &Default::default()
        ))
        .unwrap()["schema_version"],
        2
    );
}
#[test]
fn escapes_markdown_html_and_script_data() {
    let mut r = scan();
    r.by_file[0].path = "<script>alert('x')</script>|x\ny.rs".into();
    r.languages[0].language = "Rust|<img src=x>".into();
    let md = render_scan(&r, OutputFormat::Markdown, &Default::default());
    assert!(md.contains("\\|"));
    assert!(md.contains("<br>"));
    assert!(!md.contains("<script>"));
    let html = render_scan(&r, OutputFormat::Html, &Default::default());
    assert!(!html.contains("<script>alert"));
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("\\u003cscript\\u003e"));
    assert!(!html.contains("https://"));
    assert!(html.contains("id=\"viz\""));
    assert!(super::html::escape("\"'&<>").contains("&quot;&#39;&amp;&lt;&gt;"));
}
fn tree_node(name: &str, children: Vec<TreeNode>) -> TreeNode {
    TreeNode {
        name: name.into(),
        path: name.into(),
        is_dir: !children.is_empty(),
        class: None,
        files: 1,
        counts: Counts {
            code: 10,
            ..Default::default()
        },
        bytes: 20,
        tokens: 5,
        complexity: 1,
        top_languages: vec![("Rust".into(), 10)],
        children,
    }
}
#[test]
fn unicode_tree_connectors_and_tokens() {
    let t = tree_node(
        "root",
        vec![
            tree_node("one", vec![tree_node("nested", vec![])]),
            tree_node("two", vec![]),
        ],
    );
    let r = scan();
    let text = render_tree(&t, &r, OutputFormat::Table, &Default::default());
    for part in ["├──", "└──", "│", "█", "%", "≈5", "Rust"] {
        assert!(text.contains(part), "{part}");
    }
    assert!(render_tree(&t, &r, OutputFormat::Html, &Default::default()).contains("id=\"viz\""));
}
#[test]
fn context_explain_languages_brief_all_formats() {
    let c = ContextManifest {
        schema_version: 2,
        source: ".".into(),
        tokenizer: "estimate".into(),
        exact: false,
        budget: 100,
        reserved: 20,
        available: 80,
        used_tokens: 90,
        remaining_tokens: 0,
        fits: false,
        included: vec![],
        omitted: vec![ContextOmission {
            path: "x".into(),
            tokens: 50,
            reason: "budget".into(),
        }],
    };
    let e = ExplainReport {
        schema_version: 2,
        path: "x.rs".into(),
        language: "Rust".into(),
        detection_reason: "extension".into(),
        class: FileClass::Source,
        is_binary: false,
        is_minified: false,
        counts: Counts::default(),
        tokens: 0,
        complexity: 0,
        lines: vec![ExplainLine {
            line_number: 1,
            class: ocloc_core::LineClass::Code,
            text: "fn main() {}".into(),
        }],
    };
    let b = BriefReport {
        schema_version: 2,
        root: "repo".into(),
        total_files: 1,
        counts: Counts::default(),
        bytes: 1,
        tokens: 1,
        tokens_exact: false,
        test_ratio: 0.2,
        comment_density: 0.1,
        generated_share: 0.3,
        build_systems: vec!["Cargo".into()],
        top_languages: vec![],
        top_dirs: vec![],
        largest_files: vec![],
        hidden: HiddenSummary::default(),
    };
    let languages = vec![LanguageListEntry {
        id: 1,
        name: "Rust".into(),
        category: "code".into(),
        extensions: vec!["rs".into()],
        filenames: vec![],
        builtin: true,
    }];
    for f in [
        OutputFormat::Table,
        OutputFormat::Json,
        OutputFormat::Ndjson,
        OutputFormat::Csv,
        OutputFormat::Markdown,
        OutputFormat::GitHub,
        OutputFormat::Html,
    ] {
        for s in [
            render_context(&c, f, &Default::default()),
            render_explain(&e, f, &Default::default()),
            render_brief(&b, f, &Default::default()),
            render_languages(&languages, f, &Default::default()),
        ] {
            assert!(!s.is_empty());
        }
    }
    assert!(render_context(&c, OutputFormat::Table, &Default::default()).contains("over budget"));
    assert!(render_explain(&e, OutputFormat::Table, &Default::default()).contains("    1 │"));
    assert!(render_brief(&b, OutputFormat::Markdown, &Default::default()).contains("Cargo"));
}
#[cfg(feature = "git")]
#[test]
fn git_reports_formats_annotations_and_size_boundaries() {
    let mut r = DiffCliReport {
        schema_version: 2,
        diff: Default::default(),
        violations: vec![PolicyViolation {
            rule: "max".into(),
            message: "bad%\n::error::injected".into(),
            actual: "10".into(),
            limit: "5".into(),
        }],
    };
    r.diff.totals.reclassified_lines = 2;
    let cmp = ocloc_git::RevisionComparison {
        base: Default::default(),
        head: Default::default(),
        delta: Default::default(),
    };
    let points = vec![ocloc_git::HistoryPoint {
        oid: "abcdef123".into(),
        short_oid: "abcdef1".into(),
        timestamp_secs: 0,
        date_iso: "2026-12-05".into(),
        files: 1,
        counts: Counts {
            code: 10,
            ..Default::default()
        },
        tokens: 10,
        languages: vec![],
        cache_hits: 0,
        cache_misses: 0,
    }];
    let entries = vec![ocloc_git::HotspotEntry {
        path: "x|a.rs".into(),
        language: "Rust".into(),
        commits: 3,
        churn: 8,
        code: 2,
        complexity: 1,
        score: 8.0,
    }];
    for f in [
        OutputFormat::Table,
        OutputFormat::Json,
        OutputFormat::Ndjson,
        OutputFormat::Csv,
        OutputFormat::Markdown,
        OutputFormat::GitHub,
        OutputFormat::Html,
    ] {
        for s in [
            render_diff(&r, f, &Default::default()),
            render_compare(&cmp, f, &Default::default()),
            render_history(&points, f, &Default::default()),
            render_hotspots(&entries, f, &Default::default()),
        ] {
            assert!(!s.is_empty());
        }
    }
    let github = render_diff(&r, OutputFormat::GitHub, &Default::default());
    assert!(github.starts_with("::error title=ocloc policy violation::"));
    assert!(github.contains("bad%25%0A::error::injected"));
    assert!(render_diff(&r, OutputFormat::Table, &Default::default()).contains("Reclass"));
    for (churn, size) in [
        (49, "XS"),
        (50, "S"),
        (199, "S"),
        (200, "M"),
        (500, "L"),
        (1500, "XL"),
    ] {
        r.diff.totals.churn = churn;
        assert!(
            render_diff(&r, OutputFormat::Markdown, &Default::default())
                .contains(&format!("[{size}]"))
        );
    }
    assert!(render_history(&points, OutputFormat::Table, &Default::default()).contains('▁'));
    assert!(
        render_history(&points, OutputFormat::Html, &Default::default()).contains("id=\"trend\"")
    );
}

#[test]
fn classification_summary_only_and_terminal_escape_safety() {
    let mut r = scan();
    r.by_class.push(ClassSummary {
        class: FileClass::Source,
        files: 1,
        counts: r.totals.counts,
        bytes: 80,
        tokens: 40,
    });
    r.languages[0].language = "Rust\u{1b}[31m".into();
    let options = FormatOptions {
        show_classify: true,
        summary_only: true,
        ..Default::default()
    };
    let text = render_scan(&r, OutputFormat::Table, &options);
    assert!(text.contains("Classes"));
    assert!(!text.contains("a,"));
    assert!(!text.contains('\u{1b}'));
    let tree = tree_node("bad\u{1b}[31m", vec![]);
    assert!(!render_tree(&tree, &r, OutputFormat::Table, &options).contains('\u{1b}'));
}

#[cfg(feature = "git")]
#[test]
fn diff_file_schema_markdown_details_and_ndjson() {
    let mut r = DiffCliReport {
        schema_version: 2,
        diff: Default::default(),
        violations: vec![],
    };
    let path = "a,\"b\",c\nd.rs";
    r.diff.by_file.push(ocloc_git::DiffFileEntry {
        path: path.into(),
        old_path: None,
        new_path: Some(path.into()),
        old_language: None,
        new_language: Some("Rust".into()),
        language: "Rust".into(),
        class: FileClass::Source,
        status: ocloc_git::DiffStatus::Added,
        binary: false,
        delta: ocloc_git::HunkDelta {
            code_added: 3,
            churn: 3,
            reclassified_lines: 1,
            ..Default::default()
        },
    });
    let csv = render_diff(&r, OutputFormat::Csv, &Default::default());
    let mut reader = csv::Reader::from_reader(csv.as_bytes());
    assert_eq!(&reader.headers().unwrap()[0], "Path");
    let records: Vec<_> = reader.records().collect::<Result<_, _>>().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(&records[0][0], path);
    assert_eq!(&records[0][1], "A");
    let md = render_diff(&r, OutputFormat::Markdown, &Default::default());
    assert!(md.contains("<details><summary>Changed Files</summary>"));
    assert!(md.contains("Reclass"));
    assert!(
        !render_diff(
            &r,
            OutputFormat::Markdown,
            &FormatOptions {
                summary_only: true,
                ..Default::default()
            }
        )
        .contains("<details>")
    );
    let ndjson = render_diff(&r, OutputFormat::Ndjson, &Default::default());
    let row: serde_json::Value = serde_json::from_str(ndjson.trim()).unwrap();
    assert_eq!(row["path"], path);
}

#[test]
fn empty_and_zero_budget_reports_are_renderable() {
    let mut r = scan();
    r.languages.clear();
    r.by_file.clear();
    r.totals = TotalsSummary::default();
    r.tokens_budget = Some(0);
    for f in [
        OutputFormat::Table,
        OutputFormat::Csv,
        OutputFormat::Html,
        OutputFormat::Ndjson,
    ] {
        let text = render_scan(&r, f, &Default::default());
        assert!(!text.contains("NaN"));
        assert!(!text.contains("Infinity"));
    }
    assert_eq!(
        render_languages(&[], OutputFormat::Ndjson, &Default::default()),
        ""
    );
}

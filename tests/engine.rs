//! Engine integration tests over small temporary trees.

use std::fs;
use std::path::{Path, PathBuf};

use ocloc::core::{FileClass, Registry, langs};
use ocloc::engine::context::{ChangeSet, ContextConfig, plan};
use ocloc::engine::scan::{ScanConfig, scan};
use ocloc::engine::{TokenMode, brief, explain};
use ocloc::report::ScanReport;

fn write(root: &Path, name: &str, text: impl AsRef<[u8]>) {
    let p = root.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn cfg(root: &Path) -> ScanConfig {
    ScanConfig {
        paths: vec![root.to_path_buf()],
        collect_files: true,
        ..Default::default()
    }
}

fn run(c: &ScanConfig) -> ScanReport {
    scan(c, Registry::builtin()).unwrap()
}

fn code_of(r: &ScanReport, lang: &str) -> u64 {
    r.languages
        .iter()
        .find(|l| l.language == lang)
        .map_or(0, |l| l.counts.code)
}

fn files(r: &ScanReport) -> Vec<String> {
    let mut v: Vec<String> = r
        .by_file
        .iter()
        .map(|f| {
            Path::new(&f.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    v.sort();
    v
}

const RUST: &str = "// comment\nfn main() {\n    println!(\"hi\");\n}\n\n";

#[test]
fn counts_tree_and_respects_gitignore_without_git() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(r, "src/lib.py", "# c\nx = 1\n");
    write(r, "build/out.rs", RUST);
    write(r, ".gitignore", "build/\n");
    let rep = run(&cfg(r));
    assert_eq!(code_of(&rep, "Rust"), 3);
    assert_eq!(code_of(&rep, "Python"), 1);
    assert_eq!(files(&rep), ["lib.py", "main.rs"]);
    let rust = rep.languages.iter().find(|l| l.language == "Rust").unwrap();
    assert_eq!((rust.counts.comment, rust.counts.blank), (1, 1));
    assert_eq!(rep.totals.files, 2);
}

#[test]
fn ignore_file_uses_gitignore_semantics_and_combines_with_globs() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "a/keep.rs", RUST);
    write(r, "a/drop.rs", RUST);
    write(r, "b/other.rs", RUST);
    write(r, "c/x.py", "x = 1\n");
    // Anchored patterns are relative to the working directory (see tests/cli.rs);
    // unanchored ones and negation work from anywhere.
    let ign = d.path().join("custom.ignore");
    fs::write(&ign, "*.rs\n!keep.rs\n").unwrap();

    let mut c = cfg(r);
    c.ignore_files = vec![ign.clone()];
    assert_eq!(files(&run(&c)), ["keep.rs", "x.py"]);

    c.exclude = vec!["*.py".into()];
    assert_eq!(files(&run(&c)), ["keep.rs"]);

    let mut c = cfg(r);
    c.ignore_files = vec![ign];
    c.include = vec!["*.py".into()];
    assert_eq!(files(&run(&c)), ["x.py"]);

    let mut bad = cfg(r);
    bad.ignore_files = vec![d.path().join("missing.ignore")];
    assert!(scan(&bad, Registry::builtin()).is_err());
}

#[test]
fn ext_and_language_filters() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "a.rs", RUST);
    write(r, "b.py", "x = 1\n");
    write(r, "c.go", "package main\n");
    let mut c = cfg(r);
    c.ext = vec![".RS".into(), "py".into()];
    assert_eq!(files(&run(&c)), ["a.rs", "b.py"]);

    let mut c = cfg(r);
    c.langs = vec![langs::RUST];
    assert_eq!(files(&run(&c)), ["a.rs"]);

    let mut c = cfg(r);
    c.exclude_langs = vec![langs::RUST];
    let rep = run(&c);
    assert_eq!(files(&rep), ["b.py", "c.go"]);
    assert_eq!(rep.stats.files_ignored, 1);
}

#[test]
fn thread_count_does_not_change_results() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..60 {
        write(d.path(), &format!("d{}/f{i}.rs", i % 7), RUST.repeat(i + 1));
    }
    let mut one = cfg(d.path());
    one.threads = 1;
    let mut many = cfg(d.path());
    many.threads = 8;
    let (a, b) = (run(&one), run(&many));
    assert_eq!(a.totals.counts, b.totals.counts);
    assert_eq!(a.totals.files, 60);
    assert_eq!(files(&a), files(&b));
}

#[test]
fn empty_files_are_counted_and_skippable() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "empty.rs", "");
    write(d.path(), "full.rs", RUST);
    let rep = run(&cfg(d.path()));
    assert_eq!(rep.hidden.empty_files, 1);
    assert_eq!(rep.totals.files, 2);

    let mut c = cfg(d.path());
    c.skip_empty = true;
    let rep = run(&c);
    assert_eq!(rep.hidden.empty_files, 1);
    assert_eq!(rep.stats.files_empty, 1);
    assert_eq!(rep.totals.files, 1);
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_by_default() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(outside.path(), "target.rs", RUST);
    write(d.path(), "real.rs", RUST);
    std::os::unix::fs::symlink(outside.path().join("target.rs"), d.path().join("link.rs")).unwrap();
    assert_eq!(files(&run(&cfg(d.path()))), ["real.rs"]);

    let mut c = cfg(d.path());
    c.follow_symlinks = true;
    assert_eq!(files(&run(&c)), ["link.rs", "real.rs"]);
}

#[test]
fn vcs_dirs_are_pruned_even_with_hidden() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, ".git/hooks/x.rs", RUST);
    write(r, ".hg/y.rs", RUST);
    write(r, ".config/z.rs", RUST);
    write(r, "main.rs", RUST);
    assert_eq!(files(&run(&cfg(r))), ["main.rs"]);
    let mut c = cfg(r);
    c.hidden = true;
    c.no_ignore = true;
    assert_eq!(files(&run(&c)), ["main.rs", "z.rs"]);
}

#[test]
fn dedup_counts_identical_content_once() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.rs", RUST);
    write(d.path(), "copy/a.rs", RUST);
    write(d.path(), "b.rs", "fn other() {}\n");
    write(d.path(), "e1.rs", "");
    write(d.path(), "e2.rs", "");
    let mut c = cfg(d.path());
    c.dedup = true;
    let rep = run(&c);
    assert_eq!(rep.hidden.duplicate_files, 1);
    assert_eq!(rep.stats.files_duplicate, 1);
    assert_eq!(code_of(&rep, "Rust"), 4);
    assert_eq!(rep.hidden.empty_files, 2);
}

#[test]
fn dedup_is_deterministic_and_prefers_source_over_vendored() {
    let d = tempfile::tempdir().unwrap();
    let mut code = 0;
    for i in 0..20 {
        let body = format!("fn f{i}() {{}}\n{}", RUST.repeat(i + 1));
        write(d.path(), &format!("src/m{i}.rs"), &body);
        write(d.path(), &format!("vendor/m{i}.rs"), &body);
        code += 1 + 3 * (i as u64 + 1);
    }
    let mut c = cfg(d.path());
    c.dedup = true;
    c.threads = 8;
    let first = run(&c);
    assert_eq!(code_of(&first, "Rust"), code);
    assert_eq!(first.totals.files, 20);
    assert_eq!(first.hidden.duplicate_files, 20);
    assert_eq!(first.hidden.vendored_files, 0);
    for _ in 0..10 {
        let again = run(&c);
        assert_eq!(again.totals.counts, first.totals.counts);
        assert_eq!(again.totals.files, first.totals.files);
        assert_eq!(again.hidden.duplicate_files, first.hidden.duplicate_files);
        assert_eq!(again.hidden.vendored_files, 0);
        assert_eq!(files(&again), files(&first));
    }
}

#[test]
fn huge_thread_count_is_clamped() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a.rs", RUST);
    let mut c = cfg(d.path());
    c.threads = 99_999;
    assert_eq!(code_of(&run(&c), "Rust"), 3);
}

#[test]
fn generated_files_are_hidden_unless_all() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(
        r,
        "src/gen.rs",
        "// @generated by tool\nfn a() {}\nfn b() {}\n",
    );
    write(r, "vendor/dep/lib.rs", RUST);
    let rep = run(&cfg(r));
    assert_eq!(files(&rep), ["main.rs"]);
    assert_eq!(code_of(&rep, "Rust"), 3);
    assert_eq!(rep.hidden.generated_files, 1);
    assert_eq!(rep.hidden.generated_lines, 3);
    assert_eq!(rep.hidden.vendored_files, 1);
    assert_eq!(rep.hidden.vendored_lines, 5);
    assert!(rep.by_class.iter().any(|c| c.class == FileClass::Generated));

    let mut c = cfg(r);
    c.include_all_classes = true;
    let rep = run(&c);
    assert_eq!(rep.totals.files, 3);
    assert_eq!(code_of(&rep, "Rust"), 3 + 2 + 3);
    assert!(rep.included_all_classes);
}

#[test]
fn classification_ignores_ancestors_above_the_scan_root() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("test").join("proj");
    write(&root, "src/a.rs", RUST);
    write(&root, "tests/b.rs", RUST);
    let rep = run(&cfg(&root));
    let class = |name: &str| {
        rep.by_file
            .iter()
            .find(|f| f.path.ends_with(name))
            .unwrap()
            .class
    };
    assert_eq!(class("a.rs"), FileClass::Source);
    assert_eq!(class("b.rs"), FileClass::Test);
}

#[test]
fn multiple_roots_and_explicit_files() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "a/x.rs", RUST);
    write(d.path(), "b/y.rs", RUST);
    write(d.path(), "c/z.py", "x = 1\n");
    let mut c = cfg(d.path());
    c.paths = vec![
        d.path().join("a"),
        d.path().join("b"),
        d.path().join("c/z.py"),
    ];
    assert_eq!(files(&run(&c)), ["x.rs", "y.rs", "z.py"]);

    c.paths = vec![PathBuf::from("/definitely/not/here")];
    assert!(scan(&c, Registry::builtin()).is_err());
}

#[test]
fn large_files_stream_with_identical_counts() {
    let d = tempfile::tempdir().unwrap();
    // ~9.6 MB: above the 8 MiB whole-read limit.
    let body = "fn f() {}\n// note\n\n".repeat(480_000);
    write(d.path(), "big.rs", &body);
    let mut c = cfg(d.path());
    c.tokens = Some(TokenMode::Fast);
    let rep = run(&c);
    let rust = &rep.languages[0];
    assert_eq!(rust.counts.code, 480_000);
    assert_eq!(rust.counts.comment, 480_000);
    assert_eq!(rust.counts.blank, 480_000);
    assert_eq!(rust.bytes, body.len() as u64);
    assert_eq!(rust.tokens, ocloc::core::estimate_tokens(body.as_bytes()));
}

#[cfg(feature = "tokens-exact")]
#[test]
fn large_files_stream_with_exact_whole_file_tokens() {
    let d = tempfile::tempdir().unwrap();
    // ~9.2 MB of 51-byte lines: 64 KiB read boundaries fall inside identifiers.
    let body = "let identifier_alpha_beta = gamma_delta(epsilon);\n".repeat(180_000);
    write(d.path(), "big.rs", &body);
    let mut c = cfg(d.path());
    c.tokens = Some(TokenMode::O200k);
    let rep = run(&c);
    assert_eq!(rep.languages[0].bytes, body.len() as u64);
    assert_eq!(
        rep.languages[0].tokens,
        TokenMode::O200k.count(body.as_bytes())
    );
}

#[test]
fn binary_files_are_reported_not_counted() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "blob.rs", b"fn a() {}\n\0\0\0binary");
    write(d.path(), "ok.rs", RUST);
    let rep = run(&cfg(d.path()));
    assert_eq!(rep.hidden.binary_files, 1);
    assert_eq!(files(&rep), ["ok.rs"]);
}

#[test]
fn context_packs_greedily_with_framing() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(r, "tests/t.rs", RUST);
    write(
        r,
        "docs/guide.md",
        "# Guide\n\n".to_string() + &"word ".repeat(2000),
    );
    let c = cfg(r);
    let main_cost = TokenMode::Fast.count(&ocloc::engine::context::framed(
        &c.paths[0].join("src/main.rs").to_string_lossy(),
        RUST.as_bytes(),
    ));
    let ccfg = ContextConfig {
        budget: 2 * main_cost + 10,
        reserve: 5,
        tokenizer: TokenMode::Fast,
    };
    let m = plan(&c, Registry::builtin(), &ccfg, None).unwrap();
    let inc: Vec<_> = m.included.iter().map(|i| i.path.as_str()).collect();
    assert!(inc[0].ends_with("src/main.rs"), "{inc:?}");
    assert!(inc[1].ends_with("tests/t.rs"), "{inc:?}");
    assert_eq!(m.included[0].tokens, main_cost);
    assert_eq!(m.omitted.len(), 1);
    assert!(m.omitted[0].path.ends_with("guide.md"));
    assert!(!m.fits);
    assert_eq!(m.available, ccfg.budget - 5);
    assert_eq!(m.used_tokens + m.remaining_tokens, m.available);

    // Changed files rank first regardless of class.
    let changes = ChangeSet {
        label: "test".into(),
        paths: [fs::canonicalize(r.join("tests/t.rs")).unwrap()].into(),
    };
    let m = plan(&c, Registry::builtin(), &ccfg, Some(&changes)).unwrap();
    assert!(m.included[0].path.ends_with("tests/t.rs"));
    assert!(m.included[0].reason.starts_with("changed"));
}

#[test]
fn brief_summarizes_project() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "Cargo.toml", "[package]\nname = \"x\"\n");
    write(r, "Makefile", "all:\n\techo hi\n");
    write(r, "src/main.rs", RUST.repeat(4));
    write(r, "tests/it.rs", RUST);
    write(r, "Cargo.lock", "# @generated by cargo\nversion = 3\n");
    let b = brief::brief(&cfg(r), r, Registry::builtin()).unwrap();
    assert_eq!(b.build_systems, ["Cargo", "Make"]);
    assert!((b.test_ratio - 0.25).abs() < 1e-9, "{}", b.test_ratio);
    assert!(b.generated_share > 0.0);
    assert_eq!(b.hidden.generated_files, 1);
    let dirs: Vec<_> = b.top_dirs.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(dirs, ["src", "tests"]);
    assert!(b.largest_files[0].path.ends_with("main.rs"));
    assert!(b.tokens > 0);
}

#[test]
fn explain_classifies_each_line() {
    let d = tempfile::tempdir().unwrap();
    write(
        d.path(),
        "x.py",
        "#!/usr/bin/env python\n\"\"\"Doc.\"\"\"\n\nx = 1  # c\n",
    );
    let p = d.path().join("x.py");
    let rep = explain::explain(&p, Registry::builtin(), Default::default(), None).unwrap();
    assert_eq!(rep.language, "Python");
    assert_eq!(rep.detection_reason, "extension .py");
    let classes: Vec<_> = rep.lines.iter().map(|l| l.class.as_str()).collect();
    assert_eq!(classes, ["comment", "doc", "blank", "code"]);
    assert_eq!(rep.lines[3].text, "x = 1  # c");

    let range = explain::LineRange::parse("2..3").unwrap();
    let rep = explain::explain(&p, Registry::builtin(), Default::default(), Some(range)).unwrap();
    let nums: Vec<_> = rep.lines.iter().map(|l| l.line_number).collect();
    assert_eq!(nums, [2, 3]);
    assert_eq!(rep.counts.code, 1);
}

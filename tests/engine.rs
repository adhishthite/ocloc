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

/// The report as JSON without its elapsed time: equal for equal results.
fn json(mut r: ScanReport) -> serde_json::Value {
    r.stats.elapsed_seconds = None;
    serde_json::to_value(r).unwrap()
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
    // With one worker the flat directory fills the walk queue. Its files
    // must agree with queued files on counts, filters and relative paths.
    for i in 0..140 {
        let dir = if i < 130 { "tests" } else { "vendor" };
        write(d.path(), &format!("{dir}/f{i}.rs"), RUST.repeat(i + 1));
    }
    write(d.path(), "tests/.gitignore", "f0.rs\n!f1.rs\n");
    write(
        d.path(),
        "tests/unknown.suffix",
        "#!/usr/bin/env python3\nx=1\n",
    );
    write(d.path(), "tests/binary.rs", [1, 0, 2]);

    let mut one = cfg(d.path());
    one.threads = 1;
    let mut many = cfg(d.path());
    many.threads = 8;
    let (a, b) = (run(&one), run(&many));
    assert_eq!(a.totals.files, 130);
    assert_eq!(a.hidden.vendored_files, 10);
    assert_eq!(a.hidden.binary_files, 1);
    assert_eq!(json(a), json(b));
}

#[test]
fn wide_directory_preserves_results_across_options_and_threads() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..500 {
        let body = if i % 9 == 0 {
            "fn duplicate() {}\n".to_string()
        } else {
            format!("fn f{i}() {{}}\n")
        };
        write(d.path(), &format!("wide/f{i}.rs"), body);
    }
    // Unknown extensions still get full content detection.
    write(
        d.path(),
        "wide/shebang.mystery",
        "#!/usr/bin/env python3\nx = 1\n",
    );
    write(
        d.path(),
        "wide/modeline.mystery",
        "# vim: set ft=python:\nx = 1\n",
    );
    write(
        d.path(),
        "wide/xml.mystery",
        "<?xml version=\"1.0\"?>\n<root/>\n",
    );
    write(d.path(), "wide/data.rs", [0, 1, 2]);
    write(d.path(), "wide/empty.rs", "");
    write(d.path(), "wide/.hidden.rs", RUST);
    write(d.path(), "wide/.gitignore", "f0.rs\n");
    for (dedup, all) in [(false, false), (true, false), (false, true)] {
        let mut c = cfg(d.path());
        c.dedup = dedup;
        c.hidden = all;
        c.no_ignore = all;
        c.scan.compute_complexity = true;
        c.tokens = Some(TokenMode::Fast);
        c.threads = 1;
        let one = run(&c);
        c.threads = 4;
        let four = run(&c);
        for name in ["shebang.mystery", "modeline.mystery", "xml.mystery"] {
            assert!(files(&one).contains(&name.to_string()), "missing {name}");
        }
        assert_eq!(json(one), json(four));
    }
}

#[test]
fn parallel_scan_uses_the_callers_user_defined_registry() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..80 {
        write(d.path(), &format!("f{i}.zonk"), ";; comment\nvalue\n");
    }
    let reg = Registry::with_user_toml(
        r#"
        [[language]]
        name = "Zonk"
        category = "config"
        extensions = ["zonk"]
        line_comments = [";;"]
    "#,
    )
    .unwrap();
    let mut c = cfg(d.path());
    c.threads = 4;
    let report = scan(&c, &reg).unwrap();
    assert_eq!(report.totals.files, 80);
    assert_eq!(code_of(&report, "Zonk"), 80);
}

#[test]
fn user_defined_registry_sees_unknown_extensions_by_content() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "script.zonk", ";; comment\nvalue\n");
    write(
        d.path(),
        "script.nope",
        "#!/usr/bin/env zonkrun\n;; c\nvalue\n",
    );
    let reg = Registry::with_user_toml(
        r#"
        [[language]]
        name = "Zonk"
        category = "config"
        extensions = ["zonk"]
        interpreters = ["zonkrun"]
        line_comments = [";;"]
    "#,
    )
    .unwrap();
    let report = scan(&cfg(d.path()), &reg).unwrap();
    assert_eq!(report.totals.files, 2);
    assert_eq!(code_of(&report, "Zonk"), 3);
}

#[test]
fn overlapping_roots_use_the_longest_prefix_for_classification() {
    let d = tempfile::tempdir().unwrap();
    write(d.path(), "vendor/project/src/a.rs", RUST);
    let nested = d.path().join("vendor/project");
    for paths in [
        vec![d.path().to_path_buf(), nested.clone()],
        vec![nested.clone(), d.path().to_path_buf()],
    ] {
        let mut c = cfg(d.path());
        c.paths = paths;
        c.include_all_classes = true;
        c.threads = 4;
        let report = run(&c);
        assert_eq!(report.by_file.len(), 2);
        assert!(
            report
                .by_file
                .iter()
                .all(|file| file.class == FileClass::Source)
        );
        assert_eq!(report.hidden.vendored_files, 0);
    }
}

#[cfg(unix)]
#[test]
fn sibling_opens_follow_file_and_directory_symlinks_only_when_requested() {
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(outside.path(), "target.rs", "fn outside() {}\n");
    write(outside.path(), "nested/other.rs", "fn nested() {}\n");
    for i in 0..100 {
        write(d.path(), &format!("f{i}.rs"), RUST);
    }
    symlink(outside.path().join("target.rs"), d.path().join("link.rs")).unwrap();
    symlink(outside.path().join("nested"), d.path().join("linked_dir")).unwrap();
    // A dangling link is no file, with or without following.
    symlink(d.path().join("missing.rs"), d.path().join("dangling.rs")).unwrap();
    for follow in [false, true] {
        let mut c = cfg(d.path());
        c.follow_symlinks = follow;
        c.threads = 1;
        let one = run(&c);
        c.threads = 4;
        let four = run(&c);
        assert_eq!(files(&one).contains(&"link.rs".to_string()), follow);
        assert_eq!(files(&one).contains(&"other.rs".to_string()), follow);
        assert_eq!(json(one), json(four));
    }
}

/// What a scan must report for one file, from the plain per-step API that the scanner's fast
/// paths replace: full path detection, a classification of the 64 KiB sample, and a
/// whole-file scan.
fn reference(reg: &Registry, rel: &str, bytes: &[u8]) -> Option<(String, FileClass, u64, u64)> {
    use ocloc::core::{ScanOptions, is_binary, scan_bytes};

    let sample = &bytes[..bytes.len().min(64 * 1024)];
    if is_binary(sample) {
        return None;
    }
    let lang = reg.detect(Path::new(rel), sample)?;
    let class = reg.classify_file(Path::new(rel), sample, Some(lang), None);
    let r = scan_bytes(reg, lang, bytes, &ScanOptions::default());
    let class = if r.is_minified && !matches!(class, FileClass::Vendored | FileClass::Generated) {
        FileClass::Minified
    } else {
        class
    };
    Some((
        reg.name(lang).to_string(),
        class,
        r.counts.code,
        r.counts.lines(),
    ))
}

#[test]
fn fast_paths_match_the_reference_api_on_hard_cases() {
    const BOM: &[u8] = b"\xEF\xBB\xBF";
    let line = |width: usize| format!("{};\n", "a".repeat(width - 1)).into_bytes();
    let utf16 = |bom: &[u8], big: bool, text: &str| {
        let units = text.encode_utf16().flat_map(|u| {
            if big {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        });
        [bom, &units.collect::<Vec<u8>>()].concat()
    };
    let wide_text = format!("{}\n", "x".repeat(129)).repeat(6);

    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    // A byte-order mark moves a file across the minification threshold.
    for width in [252, 253, 254, 255] {
        for lines in [1, 2, 3, 12] {
            let body = line(width).repeat(lines);
            cases.push((format!("min/plain_{width}_{lines}.css"), body.clone()));
            cases.push((
                format!("min/bom_{width}_{lines}.css"),
                [BOM, &body].concat(),
            ));
            cases.push((format!("min/bom_{width}_{lines}.js"), [BOM, &body].concat()));
            cases.push((format!("min/bom_{width}_{lines}.md"), [BOM, &body].concat()));
        }
    }
    cases.push(("u16/le.js".into(), utf16(b"\xFF\xFE", false, &wide_text)));
    cases.push(("u16/be.py".into(), utf16(b"\xFE\xFF", true, &wide_text)));
    cases.push((
        "u16/crlf.rs".into(),
        utf16(b"\xFF\xFE", false, &RUST.replace('\n', "\r\n")),
    ));
    cases.push(("u16/only_bom.rs".into(), b"\xFF\xFE".to_vec()));
    cases.push(("u16/only_utf8_bom.rs".into(), BOM.to_vec()));
    // Line endings and trailing text.
    cases.push((
        "eol/crlf.rs".into(),
        RUST.replace('\n', "\r\n").into_bytes(),
    ));
    cases.push(("eol/cr.rs".into(), RUST.replace('\n', "\r").into_bytes()));
    cases.push(("eol/tail.rs".into(), b"fn f() {}\n// tail".to_vec()));
    // Embedded languages, with and without a mark.
    let html =
        "<html>\n<script>\n// c\nlet x = 1;\n</script>\n<style>\na { b: c }\n</style>\n</html>\n";
    cases.push(("emb/page.html".into(), html.as_bytes().to_vec()));
    cases.push(("emb/bom.html".into(), [BOM, html.as_bytes()].concat()));
    cases.push(("emb/u16.html".into(), utf16(b"\xFF\xFE", false, html)));
    // Content decides these: scripts, modelines, XML, and no match at all.
    for (name, text) in [
        ("det/script", "#!/bin/sh\n# c\necho hi\n"),
        ("det/script.stderr", "#!/usr/bin/env python3\nx = 1\n"),
        ("det/modeline.zzz", "# vim: set ft=python:\nx = 1\n"),
        ("det/xml.zzz", "\n  <?xml version=\"1.0\"?>\n<a/>\n"),
        ("det/plain.zzz", "just words\n"),
        ("det/empty.zzz", ""),
        ("det/empty.rs", ""),
        ("amb/cpp.h", "class A { public: int x; };\n"),
        (
            "amb/objc.m",
            "#import <Foundation/Foundation.h>\n@implementation A\n@end\n",
        ),
    ] {
        cases.push((name.into(), text.as_bytes().to_vec()));
    }
    cases.push((
        "det/bom_script".into(),
        [BOM, b"#!/bin/sh\necho hi\n"].concat(),
    ));
    // Path classes.
    for name in [
        "vendor/a.rs",
        "x/node_modules/y/a.rs",
        "tests/a.rs",
        "docs/a.rs",
        "src/a_test.go",
        "src/a.min.js",
        "api/x.pb.go",
        "Cargo.lock",
        "tests/a.min.js",
    ] {
        cases.push((name.into(), RUST.as_bytes().to_vec()));
    }
    cases.push((
        "gen/a.go".into(),
        b"// Code generated by protoc-gen-go. DO NOT EDIT.\npackage a\n".to_vec(),
    ));
    // Sizes around the first read and the streaming limit, and a NUL near the binary window.
    for n in [65535, 65536, 65537, 1_048_576, 1_048_577] {
        cases.push((
            format!("size/{n}.rs"),
            RUST.repeat(n / RUST.len() + 1)[..n].into(),
        ));
        cases.push((
            format!("size/bom_{n}.js"),
            [BOM, &b"var a=1;".repeat(n / 8)].concat(),
        ));
        cases.push((
            format!("size/late_{n}.js"),
            [b"x\n".repeat(40_000), b"var a=1;".repeat(n / 8)].concat(),
        ));
    }
    for at in [7999, 8000, 70_000] {
        let mut data = b"fn f() {}\n".repeat(9000);
        data[at] = 0;
        cases.push((format!("bin/nul_{at}.rs"), data));
    }

    let d = tempfile::tempdir().unwrap();
    for (rel, bytes) in &cases {
        write(d.path(), rel, bytes);
    }
    let reg = Registry::builtin();
    for threads in [1, 4] {
        let mut c = cfg(d.path());
        c.include_all_classes = true;
        c.threads = threads;
        let report = run(&c);
        let by_rel: std::collections::HashMap<String, &ocloc::report::FileEntry> = report
            .by_file
            .iter()
            .map(|f| (f.path.replace('\\', "/"), f))
            .collect();
        for (rel, bytes) in &cases {
            let key = d.path().join(rel).to_string_lossy().replace('\\', "/");
            let got = by_rel
                .get(key.trim_start_matches("./"))
                .map(|f| (f.language.clone(), f.class, f.counts.code, f.counts.lines()));
            // The stream scanner reads files over 1 MiB; it must agree with a whole scan.
            assert_eq!(got, reference(reg, rel, bytes), "{rel} (-j {threads})");
        }
    }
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

/// Vendored directories at several depths, plus regular files named like vendored
/// directories, which must never be pruned.
fn vendored_tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(r, "node_modules/react/index.js", "// c\nlet a = 1;\n");
    write(r, "node_modules/react/node_modules/x/x.js", "let x = 1;\n");
    write(r, "packages/app/src/a.rs", RUST);
    write(r, "packages/app/node_modules/dep/b.js", "let b = 2;\n");
    write(r, "third_party/zlib/z.c", "int z;\n");
    write(r, ".venv/lib/site.py", "x = 1\n");
    write(r, "tools/vendor", "#!/bin/sh\necho hi\n");
    write(r, "tools/node_modules", "#!/usr/bin/env python3\nx = 1\n");
    d
}

#[test]
fn skip_vendored_prunes_vendored_directories_at_any_depth() {
    let d = vendored_tree();
    let r = d.path();
    let plain = run(&cfg(r));
    assert_eq!(plain.hidden.vendored_files, 4);
    let mut c = cfg(r);
    c.hidden = true;
    assert_eq!(run(&c).hidden.vendored_files, 5, ".venv with --hidden");

    for hidden in [false, true] {
        for threads in [1, 4] {
            let c = ScanConfig {
                skip_vendored: true,
                hidden,
                threads,
                ..cfg(r)
            };
            let rep = run(&c);
            assert_eq!(rep.hidden.vendored_files, 0);
            assert_eq!(rep.hidden.vendored_lines, 0);
            assert_eq!(
                files(&rep),
                ["a.rs", "main.rs", "node_modules", "vendor"],
                "hidden={hidden} -j {threads}"
            );
            assert_eq!(rep.stats.files_visited, 4);
            assert_eq!(rep.stats.files_errored, 0);
            assert_eq!(code_of(&rep, "Rust"), 6);
            assert_eq!(code_of(&rep, "Shell"), 1);
            assert_eq!(code_of(&rep, "Python"), 1);
            // `--all` has nothing vendored left to include.
            let all = run(&ScanConfig {
                include_all_classes: true,
                ..c.clone()
            });
            assert_eq!(json(all).get("totals"), json(rep).get("totals"));
        }
    }
}

#[test]
fn skip_vendored_still_scans_an_explicit_vendored_root() {
    let d = vendored_tree();
    let r = d.path();
    for root in ["node_modules", "node_modules/react", "third_party"] {
        let c = ScanConfig {
            paths: vec![r.join(root)],
            skip_vendored: true,
            ..cfg(r)
        };
        let rep = run(&c);
        assert!(rep.totals.files > 0, "{root}");
        assert_eq!(rep.hidden.vendored_files, 0, "{root}");
        // Nested vendored directories below the explicit root are still pruned.
        assert!(!files(&rep).contains(&"x.js".to_string()), "{root}");
    }
    // Overlapping roots: the named vendored root is scanned once, the rest is pruned, and
    // input order does not matter.
    let nested = r.join("node_modules/react");
    let mut reports = Vec::new();
    for paths in [
        vec![r.to_path_buf(), nested.clone()],
        vec![nested.clone(), r.to_path_buf()],
    ] {
        let rep = run(&ScanConfig {
            paths,
            skip_vendored: true,
            threads: 4,
            ..cfg(r)
        });
        assert_eq!(
            files(&rep),
            ["a.rs", "index.js", "main.rs", "node_modules", "vendor"]
        );
        assert!(rep.by_file.iter().all(|f| f.class != FileClass::Vendored));
        reports.push(rep.totals.counts);
    }
    assert_eq!(reports[0], reports[1]);
}

/// A vendored directory is pruned before it is listed: an unreadable one is not an error.
#[cfg(unix)]
#[test]
fn skip_vendored_never_lists_pruned_directories() {
    use std::os::unix::fs::PermissionsExt;
    let d = vendored_tree();
    let r = d.path();
    let locked = r.join("node_modules/locked");
    fs::create_dir(&locked).unwrap();
    write(&locked, "secret.js", "let s = 1;\n");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // Root may read any directory: then only the pruned result can be checked.
    let enforced = fs::read_dir(&locked).is_err();
    let plain = run(&cfg(r));
    let pruned = run(&ScanConfig {
        skip_vendored: true,
        ..cfg(r)
    });
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if enforced {
        assert!(plain.stats.files_errored > 0);
    }
    assert_eq!(pruned.stats.files_errored, 0);
    assert_eq!(pruned.hidden.vendored_files, 0);
}

#[cfg(unix)]
#[test]
fn skip_vendored_with_followed_symlinks() {
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let r = d.path();
    write(r, "main.rs", RUST);
    write(outside.path(), "pkg/lib.rs", RUST);
    write(outside.path(), "tool.sh", "#!/bin/sh\necho hi\n");
    // A link named like a vendored directory, to a directory: pruned when followed.
    symlink(outside.path().join("pkg"), r.join("node_modules")).unwrap();
    // A link named like a vendored directory, to a file: a file, never pruned.
    symlink(outside.path().join("tool.sh"), r.join("vendor")).unwrap();
    for threads in [1, 4] {
        let c = ScanConfig {
            follow_symlinks: true,
            skip_vendored: true,
            threads,
            ..cfg(r)
        };
        let rep = run(&c);
        assert_eq!(files(&rep), ["main.rs", "vendor"], "-j {threads}");
        assert_eq!(rep.hidden.vendored_files, 0);
        // Without following, neither link is entered or read.
        let rep = run(&ScanConfig {
            follow_symlinks: false,
            ..c
        });
        assert_eq!(files(&rep), ["main.rs"]);
    }
    // Followed but not skipped: the linked directory is read and classified vendored.
    let rep = run(&ScanConfig {
        follow_symlinks: true,
        ..cfg(r)
    });
    assert_eq!(rep.hidden.vendored_files, 1);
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
    // ~9.6 MB: above the 1 MiB whole-read limit.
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

/// Reading unmodified tracked files from Git packs must not change any result.
///
/// The fixtures do not depend on the machine: `git` runs without user or system
/// configuration. A scan reads the machine's own Git attribute files, though, and one that
/// assigns `filter` (Git LFS) turns pack reads off. Every test here compares results with
/// and without pack reads, so it holds either way.
#[cfg(all(feature = "git", unix))]
mod git_objects {
    use std::fs::File;
    use std::process::Command;
    use std::time::{Duration, SystemTime};

    use ocloc::git::blobs::{Host, WorktreeBlobs};

    use super::*;

    const LIMIT: u64 = 1 << 20;

    fn git(p: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(p)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            // No user attributes file: `/dev/null/...` is not a directory.
            .env("HOME", "/dev/null")
            .env("XDG_CONFIG_HOME", "/dev/null")
            .env("GIT_AUTHOR_DATE", "2026-01-01T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T12:00:00Z")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {err}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn init(p: &Path) {
        git(p, &["init", "-q"]);
        for (key, value) in [
            ("user.email", "test@example.invalid"),
            ("user.name", "Test"),
            ("gc.auto", "0"),
        ] {
            git(p, &["config", key, value]);
        }
    }

    /// Writes a file with an old mtime: Git cannot vouch for an entry as new as its index.
    fn tracked(root: &Path, name: &str, text: impl AsRef<[u8]>) {
        write(root, name, text);
        let old = SystemTime::now() - Duration::from_secs(3600);
        let file = File::options().write(true).open(root.join(name)).unwrap();
        file.set_modified(old).unwrap();
    }

    /// True if pack reads are on for `p` on this machine (not for an isolated one).
    fn host_serves(p: &Path) -> bool {
        WorktreeBlobs::discover(p, LIMIT).is_some()
    }

    /// A packed repository that reaches every read path of the scanner, with one modified
    /// and one untracked file on top.
    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        init(p);
        tracked(p, "src/main.rs", RUST.repeat(3));
        tracked(p, "src/edited.rs", RUST);
        tracked(
            p,
            "lib/util.py",
            "\"\"\"Doc.\"\"\"\n\ndef f():\n    \"\"\"Doc.\"\"\"\n    return 1  # c\n",
        );
        tracked(
            p,
            "web/index.html",
            "<html>\n<script>\n// c\nlet x = 1;\n</script>\n<style>\na { b: c }\n</style>\n</html>\n",
        );
        // Detected from content: a short script, and one longer than the first read.
        tracked(p, "bin/run", "#!/bin/sh\n# c\necho hi\n");
        tracked(
            p,
            "bin/long",
            format!("#!/usr/bin/env python3\n{}", "x = 1  # c\n".repeat(9_000)),
        );
        tracked(p, "notes.unknownext", "plain words\n");
        tracked(p, "data.bin", [0u8, 1, 2, 0, 255, 254, 0, 10]);
        tracked(p, "src/empty.rs", "");
        tracked(
            p,
            "gen/api.pb.go",
            "// Code generated by protoc-gen-go. DO NOT EDIT.\npackage api\n\nfunc F() {}\n",
        );
        tracked(p, "vendor/lib/x.js", "// c\nlet a = 1;\n");
        tracked(
            p,
            "web/app.min.js",
            format!("{}\n", "var a=1;".repeat(2_000)),
        );
        // Whole-file reads above the first read, and a file that is streamed.
        tracked(p, "src/large.rs", RUST.repeat(8_000));
        tracked(p, "src/huge.rs", RUST.repeat(40_000));
        tracked(p, "src/dup_a.rs", RUST.repeat(2));
        tracked(p, "src/dup_b.rs", RUST.repeat(2));
        // Marks and a minification boundary: three lines of 253 characters are minified
        // with a UTF-8 mark and are not without it.
        tracked(
            p,
            "src/bom.css",
            [
                b"\xEF\xBB\xBF".as_slice(),
                &format!("{};\n", "a".repeat(252)).repeat(3).into_bytes(),
            ]
            .concat(),
        );
        // Similar files: Git stores most of them as deltas.
        for i in 0..12 {
            let unique = format!("fn f{i}() {{ let v = {}; }}\n", i * 7919);
            tracked(
                p,
                &format!("similar/s{i:02}.rs"),
                format!("{}{unique}{}", RUST.repeat(40 + i), RUST.repeat(40)),
            );
        }
        git(p, &["add", "-A"]);
        git(p, &["commit", "-qm", "all"]);
        git(p, &["repack", "-adfq", "--depth=50", "--window=50"]);
        // The fixture, not the machine, must allow pack reads.
        let isolated = WorktreeBlobs::discover_with(p, LIMIT, &Host::isolated());
        assert!(
            isolated.is_some(),
            "the fixture must be readable from its pack"
        );

        write(p, "src/edited.rs", RUST.repeat(5));
        write(p, "src/untracked.go", "package x\n\n// c\nfunc F() {}\n");
        d
    }

    fn report(c: &ScanConfig, git_objects: bool) -> serde_json::Value {
        let mut c = c.clone();
        c.git_objects = Some(git_objects);
        json(run(&c))
    }

    #[test]
    fn reading_git_objects_does_not_change_results() {
        let d = repo();
        let p = d.path();
        let base = cfg(p);
        let variants: Vec<(&str, ScanConfig)> = vec![
            ("default", base.clone()),
            (
                "all classes",
                ScanConfig {
                    include_all_classes: true,
                    ..base.clone()
                },
            ),
            (
                "dedup",
                ScanConfig {
                    dedup: true,
                    skip_empty: true,
                    ..base.clone()
                },
            ),
            (
                "tokens",
                ScanConfig {
                    tokens: Some(TokenMode::Fast),
                    scan: ocloc::core::ScanOptions {
                        compute_complexity: true,
                        ..Default::default()
                    },
                    threads: 1,
                    ..base.clone()
                },
            ),
            (
                "languages",
                ScanConfig {
                    langs: vec![langs::PYTHON],
                    ..base.clone()
                },
            ),
            (
                "sizes",
                ScanConfig {
                    min_size: Some(100),
                    max_size: Some(400_000),
                    ..base.clone()
                },
            ),
            (
                "skip vendored",
                ScanConfig {
                    skip_vendored: true,
                    ..base.clone()
                },
            ),
            (
                "subdirectory",
                ScanConfig {
                    paths: vec![p.join("src")],
                    ..base.clone()
                },
            ),
            (
                "several roots",
                ScanConfig {
                    paths: vec![p.join("similar"), p.join("bin"), p.join("src/main.rs")],
                    ..base.clone()
                },
            ),
        ];
        for threads in [1, 4] {
            for (name, c) in &variants {
                let c = ScanConfig {
                    threads,
                    ..c.clone()
                };
                let (on, off) = (report(&c, true), report(&c, false));
                assert!(on == off, "{name} (-j {threads}):\n{on:#}\n---\n{off:#}");
            }
        }

        // The fixture is what the comments say it is.
        let rep = run(&ScanConfig {
            git_objects: Some(true),
            include_all_classes: true,
            ..base
        });
        let rust = rep.languages.iter().find(|l| l.language == "Rust").unwrap();
        // main 3, edited 5, large 8000, huge 40000, dups 2 + 2, and 12 similar files.
        let similar: u64 = (0..12).map(|i| 3 * (80 + i) + 1).sum();
        assert_eq!(rust.counts.code, 3 * (3 + 5 + 8_000 + 40_000 + 4) + similar);
        // The generated file and the untracked file, 2 code lines each.
        assert_eq!(code_of(&rep, "Go"), 4);
        assert_eq!(code_of(&rep, "Python"), 9_002);
        assert_eq!(code_of(&rep, "Shell"), 1);
        assert_eq!(rep.hidden.binary_files, 1);
        assert_eq!(rep.hidden.empty_files, 1);
        assert_eq!(rep.stats.files_errored, 0);
        let bom = rep
            .by_file
            .iter()
            .find(|f| f.path.ends_with("bom.css"))
            .unwrap();
        assert_eq!(bom.class, FileClass::Minified);
        if !host_serves(p) {
            eprintln!("note: this machine's Git attributes turn pack reads off");
        }
    }

    /// A repository whose tracked files differ from their blobs by a filter that keeps the
    /// size (`//` becomes `##` when added), with the `.gitattributes` files named in
    /// `attributes` left untracked. A blob served in place of the file changes the counts:
    /// its comment lines count as code.
    fn filtered_repo(attributes: &[&str], files: &[&str]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        init(p);
        git(p, &["config", "filter.slash.clean", "tr / '#'"]);
        for name in files {
            tracked(p, name, RUST);
        }
        for dir in attributes {
            let path = Path::new(dir).join(".gitattributes");
            write(p, path.to_str().unwrap(), "*.rs filter=slash\n");
        }
        git(p, &["add", "-A"]);
        for dir in attributes {
            let path = Path::new(dir).join(".gitattributes");
            git(p, &["rm", "--cached", "-q", path.to_str().unwrap()]);
        }
        git(p, &["commit", "-qm", "all"]);
        git(p, &["repack", "-adfq"]);
        // The fixture is adversarial: a blob holds other bytes than its file.
        let blob = git(p, &["show", &format!("HEAD:{}", files[0])]);
        assert_eq!(blob.len(), RUST.len());
        assert!(blob.starts_with("## comment"), "{blob}");
        assert!(git(p, &["status", "--porcelain", "--untracked-files=no"]).is_empty());
        d
    }

    #[track_caller]
    fn assert_same_with_and_without_blobs(c: &ScanConfig, what: &str) {
        for threads in [1, 4] {
            let c = ScanConfig {
                threads,
                ..c.clone()
            };
            let (on, off) = (report(&c, true), report(&c, false));
            assert!(on == off, "{what} (-j {threads}):\n{on:#}\n---\n{off:#}");
        }
    }

    /// Adversarial finding 1: `ocloc /repo /repo/a/b`. With first-match root resolution a
    /// file below `a/b` could be read through the tables of `/repo` while the walk of `/repo`
    /// had not yet entered `a`, whose untracked attributes assign a filter.
    #[test]
    fn overlapping_roots_do_not_bypass_untracked_attribute_filters() {
        let files = ["a/b/x.rs", "a/b/y.rs", "a/b/sub/w.rs", "a/c/z.rs", "top.rs"];
        for attributes in [vec!["a"], vec![""], vec!["", "a"], vec!["a/b"]] {
            let d = filtered_repo(&attributes, &files);
            let p = d.path();
            for paths in [
                vec![p.to_path_buf(), p.join("a/b")],
                vec![p.join("a/b"), p.to_path_buf()],
                vec![p.join("a"), p.join("a/b"), p.to_path_buf()],
            ] {
                let c = ScanConfig {
                    paths,
                    include_all_classes: true,
                    ..cfg(p)
                };
                let rep = run(&ScanConfig {
                    git_objects: Some(false),
                    threads: 1,
                    ..c.clone()
                });
                // Read from disk, `//` is a comment: the counts are the ground truth.
                assert!(rep.totals.counts.comment > 0 && rep.totals.counts.code > 0);
                assert_same_with_and_without_blobs(&c, &format!("attributes in {attributes:?}"));
            }
        }
    }

    /// Untracked attributes in a directory below the scan root must turn pack reads off
    /// before any file of that directory is read, also when the walker scans most of a wide
    /// directory itself instead of queueing it.
    #[test]
    fn untracked_attribute_filters_apply_to_files_scanned_inline() {
        let names: Vec<String> = (0..200).map(|i| format!("wide/f{i:03}.rs")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let d = filtered_repo(&["wide"], &names);
        let p = d.path();
        let c = cfg(p);
        let rep = run(&ScanConfig {
            git_objects: Some(false),
            ..c.clone()
        });
        assert_eq!(rep.totals.files, 200);
        assert_eq!(rep.totals.counts.comment, 200);
        for threads in [1, 2, 8] {
            let c = ScanConfig {
                threads,
                ..c.clone()
            };
            let on = report(&c, true);
            assert!(on == report(&c, false), "-j {threads}:\n{on:#}");
        }
    }

    /// Committed `node_modules/` (the case `--skip-vendored` exists for): pack reads and disk
    /// reads agree with pruning on, in every root layout.
    #[test]
    fn skip_vendored_matches_with_and_without_pack_reads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        init(p);
        tracked(p, "src/main.rs", RUST);
        tracked(p, "packages/app/src/a.rs", RUST.repeat(2));
        tracked(p, "tools/vendor", "#!/bin/sh\necho hi\n");
        for i in 0..60 {
            tracked(p, &format!("node_modules/m{i}/index.js"), "let a = 1;\n");
            tracked(
                p,
                &format!("packages/app/node_modules/d{i}/b.js"),
                "let b = 2;\n",
            );
        }
        git(p, &["add", "-A"]);
        git(p, &["commit", "-qm", "all"]);
        git(p, &["repack", "-adfq"]);
        let base = ScanConfig {
            skip_vendored: true,
            ..cfg(p)
        };
        let rep = run(&ScanConfig {
            git_objects: Some(true),
            ..base.clone()
        });
        assert_eq!(files(&rep), ["a.rs", "main.rs", "vendor"]);
        assert_eq!(rep.hidden.vendored_files, 0);
        assert_eq!(rep.stats.files_visited, 3);
        for paths in [
            vec![p.to_path_buf()],
            vec![p.join("node_modules")],
            vec![p.to_path_buf(), p.join("packages/app/node_modules")],
            vec![p.join("packages/app"), p.to_path_buf()],
        ] {
            let c = ScanConfig {
                paths: paths.clone(),
                ..base.clone()
            };
            assert_same_with_and_without_blobs(&c, &format!("{paths:?}"));
        }
    }

    /// Unfiltered tracked files below overlapping roots still count the same either way.
    #[test]
    fn overlapping_roots_read_from_packs_match_disk_reads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        init(p);
        for i in 0..40 {
            tracked(p, &format!("a/b/f{i}.rs"), RUST.repeat(i + 1));
            tracked(p, &format!("a/g{i}.rs"), RUST.repeat(i + 1));
        }
        tracked(p, "a/vendor/v.rs", RUST);
        git(p, &["add", "-A"]);
        git(p, &["commit", "-qm", "all"]);
        git(p, &["repack", "-adfq"]);
        let c = ScanConfig {
            paths: vec![p.to_path_buf(), p.join("a/b")],
            include_all_classes: true,
            ..cfg(p)
        };
        assert_same_with_and_without_blobs(&c, "overlapping roots");
    }

    /// A checkout that honors a replacement writes the replacing blob's bytes (equal size,
    /// other counts) while the index keeps the original OID, so the entry is stat-clean.
    /// Serving the original blob would count a comment line as code. Git applies the custom
    /// namespace through `GIT_REPLACE_REF_BASE`; `gix` through `gitoxide.objects.replaceRefBase`.
    #[test]
    fn replacement_refs_in_any_namespace_turn_pack_reads_off() {
        for base in ["refs/replace/", "refs/custom-replace/"] {
            let d = tempfile::tempdir().unwrap();
            let p = d.path();
            init(p);
            tracked(p, "a.rs", "fn x() {}\n\n");
            git(p, &["add", "-A"]);
            git(p, &["commit", "-qm", "a"]);
            write(p, "other.txt", "// comment\n");
            let other = git(p, &["hash-object", "-w", "other.txt"]);
            std::fs::remove_file(p.join("other.txt")).unwrap();
            git(p, &["repack", "-adq"]);
            let blob = git(p, &["rev-parse", "HEAD:a.rs"]);
            git(p, &["config", "gitoxide.objects.replaceRefBase", base]);
            let name = format!("{base}{}", blob.trim());
            git(p, &["update-ref", &name, other.trim()]);
            std::fs::remove_file(p.join("a.rs")).unwrap();
            let out = Command::new("git")
                .arg("-C")
                .arg(p)
                .args(["checkout", "--", "a.rs"])
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_REPLACE_REF_BASE", base)
                .output()
                .unwrap();
            assert!(out.status.success());
            assert_eq!(std::fs::read(p.join("a.rs")).unwrap(), b"// comment\n");
            // Not racily clean: the index is newer than the checked-out file.
            let index = File::options().write(true).open(p.join(".git/index"));
            let later = SystemTime::now() + Duration::from_secs(3600);
            index.unwrap().set_modified(later).unwrap();
            assert!(
                WorktreeBlobs::discover_with(p, LIMIT, &Host::isolated()).is_none(),
                "{base}"
            );
            assert_same_with_and_without_blobs(&cfg(p), base);
        }
    }
}

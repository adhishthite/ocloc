//! End-to-end CLI tests: exit codes, flag handling, configuration, and Git commands.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const RUST: &str = "// comment\nfn main() {\n    println!(\"hi\");\n}\n";

fn write(root: &Path, name: &str, text: &str) {
    let p = root.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn cmd(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ocloc"));
    c.current_dir(dir)
        .args(args)
        // Keep the developer's own ~/.config/ocloc out of the tests.
        .env("XDG_CONFIG_HOME", dir.join(".no-user-config"))
        .env("NO_COLOR", "1");
    c
}

fn ocloc(dir: &Path, args: &[&str]) -> Output {
    cmd(dir, args).output().unwrap()
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap()
}

fn json(o: &Output) -> Value {
    assert_eq!(code(o), 0, "stderr: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!("{e}: {}", String::from_utf8_lossy(&o.stdout));
    })
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A plain project directory whose `.git` marker bounds the `.ocloc.toml` search.
fn project() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir(d.path().join(".git")).unwrap();
    d
}

#[test]
fn scan_outputs_json_and_exits_zero() {
    let d = project();
    write(d.path(), "src/main.rs", RUST);
    let v = json(&ocloc(d.path(), &[".", "--json", "--by-file"]));
    assert_eq!(v["schema_version"], 2);
    assert_eq!(v["totals"]["counts"]["code"], 3);
    assert_eq!(v["by_file"][0]["path"], "src/main.rs");
    assert_eq!(v["show_tokens"], false);
}

#[test]
fn usage_errors_exit_one_not_two() {
    let d = project();
    assert_eq!(code(&ocloc(d.path(), &["--no-such-flag"])), 1);
    assert_eq!(code(&ocloc(d.path(), &["--json", "--format", "csv"])), 1);
    assert_eq!(code(&ocloc(d.path(), &["--budget", "lots"])), 1);
    assert_eq!(code(&ocloc(d.path(), &["--help"])), 0);
    assert_eq!(code(&ocloc(d.path(), &["missing-dir"])), 1);
    let o = ocloc(d.path(), &["--lang", "klingon"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("unknown language"));
}

#[test]
fn bare_tokens_and_budget() {
    let d = project();
    write(d.path(), "a.rs", RUST);
    let v = json(&ocloc(d.path(), &["--tokens", ".", "--json"]));
    assert_eq!(v["show_tokens"], true);
    assert!(v["totals"]["tokens"].as_u64().unwrap() > 0);
    let v = json(&ocloc(d.path(), &["--budget", "64k", "--json"]));
    assert_eq!(v["tokens_budget"], 64_000);
    assert_eq!(v["show_tokens"], true);
}

#[cfg(not(feature = "tokens-exact"))]
#[test]
fn exact_tokens_without_feature_is_a_clear_error() {
    let d = project();
    let o = ocloc(d.path(), &["--tokens=o200k"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("tokens-exact"), "{}", stderr(&o));
}

#[test]
fn reads_stdin_with_lang() {
    let d = project();
    let mut child = cmd(d.path(), &["-", "--lang", "rust", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(RUST.as_bytes())
        .unwrap();
    let v = json(&child.wait_with_output().unwrap());
    assert_eq!(v["languages"][0]["language"], "Rust");
    assert_eq!(v["totals"]["counts"]["code"], 3);
}

#[test]
fn ignore_file_anchors_patterns_at_the_working_directory() {
    let d = project();
    let r = d.path();
    write(r, "a/keep.rs", RUST);
    write(r, "a/drop.rs", RUST);
    write(r, "b/other.rs", RUST);
    write(r, "custom.ignore", "a/*\n!a/keep.rs\n");
    let v = json(&ocloc(
        r,
        &[
            ".",
            "--ignore-file",
            "custom.ignore",
            "--by-file",
            "--json",
            "--sort",
            "name",
        ],
    ));
    let paths: Vec<_> = v["by_file"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(paths, ["a/keep.rs", "b/other.rs"]);
}

#[test]
fn project_config_supplies_defaults_and_languages() {
    let d = project();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(r, "skip/x.rs", RUST);
    write(r, "s.zonk", ";; c\nzonk\n");
    write(
        r,
        ".ocloc.toml",
        "[defaults]\nexclude = [\"skip/**\"]\n\n[languages.Zonk]\nextensions = [\"zonk\"]\nline_comments = [\";;\"]\n",
    );
    let v = json(&ocloc(r, &["--json"]));
    assert_eq!(v["totals"]["files"], 2);
    let langs: Vec<_> = v["languages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["language"].as_str().unwrap().to_string())
        .collect();
    assert!(langs.contains(&"Zonk".to_string()), "{langs:?}");

    // CLI overrides the configured list.
    let v = json(&ocloc(r, &["--json", "--exclude", "*.zonk"]));
    assert_eq!(v["totals"]["files"], 2);

    let o = ocloc(r, &["config", "--print"]);
    assert_eq!(code(&o), 0);
    assert!(String::from_utf8_lossy(&o.stdout).contains("skip/**"));

    write(r, ".ocloc.toml", "[defaults]\nbogus = true\n");
    let o = ocloc(r, &[]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("bogus"));
}

#[test]
fn output_flag_writes_file() {
    let d = project();
    write(d.path(), "a.rs", RUST);
    let o = ocloc(d.path(), &["a.rs", "--json", "-o", "out.json"]);
    assert_eq!(code(&o), 0);
    assert!(o.stdout.is_empty());
    let v: Value = serde_json::from_slice(&fs::read(d.path().join("out.json")).unwrap()).unwrap();
    assert_eq!(v["totals"]["files"], 1);
}

#[test]
fn subcommands_produce_json() {
    let d = project();
    let r = d.path();
    write(r, "Cargo.toml", "[package]\nname = \"x\"\n");
    write(r, "src/main.rs", RUST);
    write(r, "src/deep/x.rs", RUST);

    let t = json(&ocloc(r, &["tree", "--depth", "1", "--json"]));
    assert_eq!(t["files"], 3);
    assert!(
        t["children"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "src")
    );

    let b = json(&ocloc(r, &["brief", "--json"]));
    assert_eq!(b["build_systems"][0], "Cargo");

    let c = json(&ocloc(
        r,
        &["context", "--budget", "1k", "--reserve", "100", "--json"],
    ));
    assert_eq!(c["available"], 900);
    assert_eq!(c["tokenizer"], "fast");
    assert_eq!(
        code(&ocloc(r, &["context", "--budget", "1k", "--reserve", "2k"])),
        1
    );

    let e = json(&ocloc(
        r,
        &["explain", "src/main.rs", "--lines", "1..2", "--json"],
    ));
    assert_eq!(e["language"], "Rust");
    assert_eq!(e["lines"].as_array().unwrap().len(), 2);

    let l = json(&ocloc(r, &["languages", "--search", "rs", "--json"]));
    assert_eq!(l[0]["name"], "Rust");

    let o = ocloc(r, &["completions", "bash"]);
    assert_eq!(code(&o), 0);
    assert!(String::from_utf8_lossy(&o.stdout).contains("ocloc"));
}

/// `node_modules/` at two depths, unignored, plus a regular file named `vendor`.
fn vendored_project() -> tempfile::TempDir {
    let d = project();
    let r = d.path();
    write(r, "src/main.rs", RUST);
    write(r, "node_modules/react/index.js", "let a = 1;\n");
    write(r, "packages/app/node_modules/dep/b.js", "let b = 2;\n");
    write(r, "tools/vendor", "#!/bin/sh\necho hi\n");
    d
}

#[test]
fn skip_vendored_prunes_and_conflicts_with_all() {
    let d = vendored_project();
    let r = d.path();
    let v = json(&ocloc(r, &["--json", "--by-file"]));
    assert_eq!(v["hidden"]["vendored_files"], 2);

    let v = json(&ocloc(
        r,
        &["--skip-vendored", "--json", "--by-file", "--stats"],
    ));
    assert_eq!(v["hidden"]["vendored_files"], 0);
    assert_eq!(v["totals"]["files"], 2);
    assert_eq!(v["stats"]["files_visited"], 2);
    let paths: Vec<&str> = v["by_file"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"tools/vendor"), "{paths:?}");

    // An explicit vendored root is still scanned.
    let v = json(&ocloc(r, &["--skip-vendored", "--json", "node_modules"]));
    assert_eq!(v["totals"]["files"], 1);
    assert_eq!(v["hidden"]["vendored_files"], 0);

    // Both on the command line is a usage error (1), for every command that has both.
    for args in [
        &["--all", "--skip-vendored"][..],
        &["--skip-vendored", "--all", "--json"],
        &["tree", "--all", "--skip-vendored"],
    ] {
        let o = ocloc(r, args);
        assert_eq!(code(&o), 1, "{args:?}");
        assert!(
            stderr(&o).contains("--skip-vendored cannot be used with --all"),
            "{}",
            stderr(&o)
        );
    }

    // Commands built on scans accept the flag.
    let t = json(&ocloc(r, &["tree", "--skip-vendored", "--json"]));
    assert_eq!(t["files"], 2);
    let c = json(&ocloc(r, &["context", "--skip-vendored", "--json"]));
    assert!(
        c["included"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| !f["path"].as_str().unwrap().contains("node_modules/"))
    );
    let b = json(&ocloc(r, &["brief", "--skip-vendored", "--json"]));
    assert!(b.is_object());

    let o = ocloc(r, &["--help"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains("--skip-vendored"));
}

#[test]
fn skip_vendored_and_all_from_config_yield_to_the_command_line() {
    let d = vendored_project();
    let r = d.path();
    write(r, ".ocloc.toml", "[defaults]\nskip_vendored = true\n");
    let v = json(&ocloc(r, &["--json"]));
    assert_eq!(v["hidden"]["vendored_files"], 0);
    assert_eq!(v["totals"]["files"], 2);
    assert_eq!(v["included_all_classes"], false);
    // CLI `--all` wins over configured `skip_vendored`: vendored files are read and counted.
    let v = json(&ocloc(r, &["--all", "--json"]));
    assert_eq!(v["included_all_classes"], true);
    assert_eq!(v["totals"]["files"], 4);

    write(r, ".ocloc.toml", "[defaults]\nall = true\n");
    let v = json(&ocloc(r, &["--json"]));
    assert_eq!(v["totals"]["files"], 4);
    // CLI `--skip-vendored` wins over configured `all`, and turns it off.
    let v = json(&ocloc(r, &["--skip-vendored", "--json"]));
    assert_eq!(v["included_all_classes"], false);
    assert_eq!(v["totals"]["files"], 2);
    assert_eq!(v["hidden"]["vendored_files"], 0);

    // One file that enables both is rejected.
    write(
        r,
        ".ocloc.toml",
        "[defaults]\nall = true\nskip_vendored = true\n",
    );
    let o = ocloc(r, &["--json"]);
    assert_eq!(code(&o), 1);
    assert!(stderr(&o).contains("cannot both be true"), "{}", stderr(&o));

    // A project layer overrides the user layer's opposite choice.
    let user = r.join(".no-user-config/ocloc");
    fs::create_dir_all(&user).unwrap();
    fs::write(user.join("config.toml"), "[defaults]\nall = true\n").unwrap();
    write(r, ".ocloc.toml", "[defaults]\nskip_vendored = true\n");
    let v = json(&ocloc(r, &["--json"]));
    assert_eq!(v["included_all_classes"], false);
    assert_eq!(v["totals"]["files"], 2);
    let printed = String::from_utf8_lossy(&ocloc(r, &["config", "--print"]).stdout).into_owned();
    assert!(printed.contains("skip_vendored = true"), "{printed}");
    assert!(!printed.contains("all = true"), "{printed}");
}

#[cfg(feature = "git")]
mod git_cmds {
    use super::*;

    fn git(p: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(p)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", "2026-01-01T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T12:00:00Z")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
    }

    /// Two commits: `src/a.rs` with 3 code lines, then 6 more Rust code lines and a new
    /// `src/b.py` with 2 code lines.
    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q"]);
        git(p, &["config", "user.email", "test@example.invalid"]);
        git(p, &["config", "user.name", "Test"]);
        write(p, "src/a.rs", RUST);
        git(p, &["add", "-A"]);
        git(p, &["commit", "-qm", "one"]);
        write(p, "src/a.rs", &format!("{RUST}{RUST}{RUST}"));
        write(p, "src/b.py", "x = 1\ny = 2\n");
        git(p, &["add", "-A"]);
        git(p, &["commit", "-qm", "two"]);
        d
    }

    #[test]
    fn diff_policy_exit_codes() {
        let d = repo();
        let r = d.path();
        // HEAD~1..HEAD adds 6 Rust and 2 Python code lines.
        let v = json(&ocloc(r, &["diff", "--json"]));
        assert_eq!(v["totals"]["code_added"], 8);

        let fail = |args: &[&str]| {
            let mut a = vec!["diff", "--json"];
            a.extend_from_slice(args);
            ocloc(r, &a)
        };
        let o = fail(&["--max-code-added", "5", "--fail-on-threshold"]);
        assert_eq!(code(&o), 2);
        assert!(stderr(&o).contains("max_code_added"));
        let v: Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["violations"][0]["rule"], "max_code_added");

        // Violations without --fail-on-threshold are reported but exit 0.
        assert_eq!(code(&fail(&["--max-code-added", "5"])), 0);
        assert_eq!(
            code(&fail(&["--max-code-added", "8", "--fail-on-threshold"])),
            0
        );

        // Comma-separated and repeated per-language limits.
        let o = fail(&[
            "--max-code-added-lang",
            "Rust:10,Python:1",
            "--fail-on-threshold",
        ]);
        assert_eq!(code(&o), 2);
        assert!(stderr(&o).contains("Python"));
        let o = fail(&[
            "--max-code-added-lang",
            "rust:6",
            "--max-code-added-lang",
            "python:2",
            "--fail-on-threshold",
        ]);
        assert_eq!(code(&o), 0);

        // Malformed specs are errors (1), not policy failures (2).
        for bad in ["Rust", "Rust:x", "Nope:5", ":5"] {
            let o = fail(&["--max-code-added-lang", bad, "--fail-on-threshold"]);
            assert_eq!(code(&o), 1, "{bad}: {}", stderr(&o));
            assert!(
                stderr(&o).contains("--max-code-added-lang"),
                "{}",
                stderr(&o)
            );
        }
        // Empty or trailing-comma specs are rejected (exit 1), never silently disabling a gate.
        for bad in ["", ",,", "Rust:5,"] {
            let o = fail(&["--max-code-added-lang", bad, "--fail-on-threshold"]);
            assert_eq!(code(&o), 1, "{bad}: {}", stderr(&o));
        }

        // No tests were added for 6+2 source lines.
        assert_eq!(
            code(&fail(&["--min-test-ratio", "0.5", "--fail-on-threshold"])),
            2
        );
        assert_eq!(code(&fail(&["--max-files", "1", "--fail-on-threshold"])), 2);
        assert_eq!(
            code(&fail(&["--max-code-churn", "100", "--fail-on-threshold"])),
            0
        );
    }

    #[test]
    fn diff_policy_from_config() {
        let d = repo();
        let r = d.path();
        write(
            r,
            ".ocloc.toml",
            "[diff]\nfail_on_threshold = true\n\n[diff.policy]\nmax_code_added = 1\n",
        );
        assert_eq!(code(&ocloc(r, &["diff"])), 2);
        // CLI limit overrides the configured one.
        assert_eq!(code(&ocloc(r, &["diff", "--max-code-added", "100"])), 0);
    }

    #[test]
    fn diff_sources_and_conflicts() {
        let d = repo();
        let r = d.path();
        write(r, "src/a.rs", "fn changed() {}\n");
        let v = json(&ocloc(r, &["diff", "--working-tree", "--json"]));
        assert_eq!(v["head"]["reference"], "worktree");
        assert_eq!(code(&ocloc(r, &["diff", "--staged", "--working-tree"])), 1);
        let v = json(&ocloc(r, &["diff", "--json", "--", "src/b.py"]));
        assert_eq!(v["totals"]["code_added"], 2);
    }

    #[test]
    fn rev_compare_history_hotspots() {
        let d = repo();
        let r = d.path();
        let v = json(&ocloc(r, &["--rev", "HEAD~1", "--json"]));
        assert_eq!(v["totals"]["counts"]["code"], 3);
        let v = json(&ocloc(r, &["compare", "HEAD~1", "HEAD", "--json"]));
        assert_eq!(v["delta"]["code_net"], 8);
        let v = json(&ocloc(r, &["history", "--json"]));
        assert_eq!(v.as_array().unwrap().len(), 2);
        let o = ocloc(r, &["hotspots", "--since-days", "0", "--json"]);
        json(&o);
    }

    #[test]
    fn skip_vendored_with_committed_node_modules() {
        let d = repo();
        let r = d.path();
        for i in 0..20 {
            write(r, &format!("node_modules/m{i}/index.js"), "let a = 1;\n");
            write(
                r,
                &format!("packages/a/node_modules/d{i}/b.js"),
                "let b = 2;\n",
            );
        }
        write(r, "tools/vendor", "#!/bin/sh\necho hi\n");
        git(r, &["add", "-A"]);
        git(r, &["commit", "-qm", "vendored"]);
        git(r, &["repack", "-adq"]);

        // --rev: pruned during tree traversal.
        let v = json(&ocloc(r, &["--rev", "HEAD", "--json"]));
        assert_eq!(v["hidden"]["vendored_files"], 40);
        let v = json(&ocloc(r, &["--rev", "HEAD", "--skip-vendored", "--json"]));
        assert_eq!(v["hidden"]["vendored_files"], 0);
        assert_eq!(v["stats"]["files_visited"], 3);
        let rev_totals = v["totals"]["counts"].clone();
        assert_eq!(
            code(&ocloc(r, &["--rev", "HEAD", "--skip-vendored", "--all"])),
            1
        );

        // Working tree: pack reads on and off agree, at any thread count, and match --rev.
        let scan = |objects: &str, threads: &str| {
            let o = cmd(
                r,
                &[
                    "--skip-vendored",
                    "--json",
                    "--by-file",
                    "--stats",
                    "-j",
                    threads,
                ],
            )
            .env("OCLOC_GIT_OBJECTS", objects)
            .output()
            .unwrap();
            let mut v = json(&o);
            v["stats"]["elapsed_seconds"] = Value::Null;
            v
        };
        let reference = scan("0", "1");
        assert_eq!(reference["hidden"]["vendored_files"], 0);
        assert_eq!(reference["totals"]["counts"], rev_totals);
        for objects in ["0", "1"] {
            for threads in ["1", "4"] {
                assert_eq!(scan(objects, threads), reference, "{objects} -j {threads}");
            }
        }
    }

    #[test]
    fn context_ranks_changed_files_first() {
        let d = repo();
        let r = d.path();
        write(r, "docs/notes.md", "# Notes\n\nhello\n");
        let v = json(&ocloc(r, &["context", "--working-tree", "--json"]));
        assert!(v["source"].as_str().unwrap().contains("working tree"));
        assert_eq!(v["included"][0]["path"], "docs/notes.md");
        assert!(
            v["included"][0]["reason"]
                .as_str()
                .unwrap()
                .starts_with("changed")
        );
    }

    #[test]
    fn rev_honors_size_lang_exclude_and_embedded_split() {
        let d = repo();
        let r = d.path();
        write(
            r,
            "web/page.html",
            "<div>hi</div>\n<script>\nconst x = 1;\n</script>\n",
        );
        git(r, &["add", "."]);
        git(r, &["commit", "-m", "add html"]);

        // --max-size 1 excludes every file larger than 1 byte
        let v = json(&ocloc(r, &["--rev", "HEAD", "--max-size", "1", "--json"]));
        assert_eq!(v["totals"]["files"], 0);

        // --lang Rust --exclude-lang Rust yields empty result, NOT all languages
        let v = json(&ocloc(
            r,
            &[
                "--rev",
                "HEAD",
                "--lang",
                "Rust",
                "--exclude-lang",
                "Rust",
                "--json",
            ],
        ));
        assert_eq!(v["totals"]["files"], 0);

        // --exclude '*.rs' drops Rust files
        let v = json(&ocloc(r, &["--rev", "HEAD", "--exclude", "*.rs", "--json"]));
        assert!(
            v["languages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|l| l["language"] != "Rust")
        );

        // --embedded split splits JS out of HTML at --rev
        let v = json(&ocloc(
            r,
            &["--rev", "HEAD", "--embedded", "split", "--json"],
        ));
        let langs: Vec<_> = v["languages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["language"].as_str().unwrap())
            .collect();
        assert!(langs.contains(&"HTML"), "{langs:?}");
        assert!(langs.contains(&"JavaScript"), "{langs:?}");
    }
}

/// A scan must not fail files that a plain walk reads when the process has few descriptors.
#[cfg(unix)]
#[test]
fn scan_survives_a_low_descriptor_limit() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..300 {
        write(d.path(), &format!("wide/f{i}.rs"), RUST);
        write(d.path(), &format!("deep/{}/f.rs", "d/".repeat(i % 7)), RUST);
    }
    let scan = |limit: Option<u32>| {
        let script = match limit {
            Some(n) => format!("ulimit -n {n} && exec \"$0\" \"$@\""),
            None => "exec \"$0\" \"$@\"".to_string(),
        };
        let out = Command::new("sh")
            .args(["-c", &script, env!("CARGO_BIN_EXE_ocloc")])
            .args(["--json", "--stats", "-j", "8", "."])
            .current_dir(d.path())
            .env("XDG_CONFIG_HOME", d.path().join(".no-user-config"))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let mut v = json(&out);
        assert_eq!(v["stats"]["files_errored"], 0, "limit {limit:?}");
        v["stats"]["elapsed_seconds"] = Value::Null;
        v
    };
    let free = scan(None);
    for limit in [16, 24, 40, 64] {
        assert_eq!(scan(Some(limit)), free, "ulimit -n {limit}");
    }
}

/// Pack descriptors opened across many roots or many packs must stay inside `RLIMIT_NOFILE`
/// so `OCLOC_GIT_OBJECTS=1` matches `OCLOC_GIT_OBJECTS=0` with zero file errors.
#[cfg(all(feature = "git", unix))]
#[test]
fn packed_multi_root_survives_low_descriptor_limit() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let git = |args: &[&str]| {
        let st = Command::new("git")
            .args(args)
            .current_dir(r)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    let mut roots = Vec::new();
    for i in 0..80 {
        let dir = format!("d{i}");
        write(r, &format!("{dir}/a.rs"), RUST);
        roots.push(dir);
    }
    git(&["add", "-A"]);
    git(&["commit", "-qm", "init"]);
    git(&["repack", "-adq"]);

    let run = |limit: u32, git_objects: &str| {
        let script = format!("ulimit -n {limit} && exec \"$0\" \"$@\"");
        let out = Command::new("sh")
            .args(["-c", &script, env!("CARGO_BIN_EXE_ocloc")])
            .args(["--json", "--stats", "-j", "8"])
            .args(&roots)
            .current_dir(r)
            .env("OCLOC_GIT_OBJECTS", git_objects)
            .env("XDG_CONFIG_HOME", r.join(".no-user-config"))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        let mut v = json(&out);
        assert_eq!(
            v["stats"]["files_errored"], 0,
            "limit={limit} git_objects={git_objects}"
        );
        v["stats"]["elapsed_seconds"] = Value::Null;
        v
    };
    for limit in [48, 64, 96] {
        let off = run(limit, "0");
        let on = run(limit, "1");
        assert_eq!(on, off, "parity mismatch at ulimit -n {limit}");
    }
}

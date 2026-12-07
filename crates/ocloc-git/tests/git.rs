use ocloc_core::{Registry, ScanOptions};
use ocloc_git::*;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn git(p: &Path, args: &[&str]) -> String {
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
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn repo() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    git(d.path(), &["config", "user.email", "test@example.invalid"]);
    git(d.path(), &["config", "user.name", "Test"]);
    d
}
fn write(p: &Path, name: &str, text: impl AsRef<[u8]>) {
    let p = p.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn commit(p: &Path) {
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "test"]);
}
fn diff(p: &Path, source: DiffSource) -> DiffReport {
    compute_diff(
        p,
        &DiffOptions {
            source,
            include_by_file: true,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap()
}
fn range(a: &str, b: &str) -> DiffSource {
    DiffSource::Range {
        base: Some(a.into()),
        head: Some(b.into()),
    }
}
fn object_count(p: &Path) -> usize {
    fs::read_dir(p)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            if p.is_dir() { object_count(&p) } else { 1 }
        })
        .sum()
}
#[test]
fn staged_added_file_does_not_write_objects_or_read_worktree() {
    let d = repo();
    let p = d.path();
    write(p, "old.rs", "fn old() {}\n");
    commit(p);
    write(p, "new.rs", "fn a() {}\nfn b() {}\nfn c() {}\n");
    git(p, &["add", "new.rs"]);
    write(p, "new.rs", "disk content is irrelevant\n");
    let n = object_count(&p.join(".git/objects"));
    let r = diff(p, DiffSource::Staged);
    assert_eq!(r.totals.total_added, 3);
    assert_eq!(r.totals.total_removed, 0);
    assert_eq!(r.totals.total_net, 3);
    assert_eq!(object_count(&p.join(".git/objects")), n);
}
#[test]
fn nested_worktree_paths_use_repository_root() {
    let d = repo();
    let p = d.path();
    write(p, "sub/deep/a.rs", "fn a() {}\n");
    commit(p);
    write(p, "sub/deep/a.rs", "fn a() {}\nfn b() {}\n");
    let r = diff(
        &p.join("sub/deep"),
        DiffSource::Worktree {
            include_untracked: false,
        },
    );
    assert_eq!(r.totals.total_added, 1);
    assert_eq!(r.totals.total_net, 1);
}
#[test]
fn annotated_tags_and_detached_head() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    git(p, &["tag", "-am", "base", "base"]);
    write(p, "a.rs", "fn a() {}\nfn b() {}\n");
    commit(p);
    git(p, &["tag", "-am", "head", "tip"]);
    assert_eq!(diff(p, range("base", "tip")).totals.total_added, 1);
    git(p, &["checkout", "--detach", "-q", "tip"]);
    assert_eq!(diff(p, DiffSource::default()).totals.total_added, 1);
    assert_eq!(diff(p, DiffSource::Staged).files_total, 0);
}
#[test]
fn unborn_head_compares_empty_tree_against_index() {
    let d = repo();
    write(d.path(), "a.rs", "fn a() {}\nfn b() {}\n");
    git(d.path(), &["add", "."]);
    let n = object_count(&d.path().join(".git/objects"));
    let r = diff(d.path(), DiffSource::Staged);
    assert_eq!(r.totals.total_added, 2);
    assert_eq!(r.totals.total_removed, 0);
    assert_eq!(object_count(&d.path().join(".git/objects")), n);
}
#[test]
fn equal_size_rewrite_has_physical_churn() {
    let d = repo();
    let p = d.path();
    write(
        p,
        "a.rs",
        (0..50)
            .map(|i| format!("let old_{i} = {i};\n"))
            .collect::<String>(),
    );
    commit(p);
    write(
        p,
        "a.rs",
        (0..50)
            .map(|i| format!("let new_{i} = {i};\n"))
            .collect::<String>(),
    );
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!(r.totals.total_added, 50);
    assert_eq!(r.totals.total_removed, 50);
    assert_eq!(r.totals.total_net, 0);
}
#[test]
fn binary_addition_is_skipped() {
    let d = repo();
    write(d.path(), "a.rs", "fn a() {}\n");
    commit(d.path());
    write(d.path(), "a.png", b"\x89PNG\r\n\x1a\n\0binary");
    git(d.path(), &["add", "."]);
    let r = diff(d.path(), DiffSource::Staged);
    assert_eq!(r.files_binary_skipped, 1);
    assert_eq!(r.totals.churn, 0);
}
#[test]
fn pure_and_modified_renames() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\nfn b() {}\nfn c() {}\n");
    commit(p);
    git(p, &["mv", "a.rs", "b.rs"]);
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!(r.files_renamed, 1);
    assert_eq!(r.totals.churn, 0);
    assert_eq!(r.by_file[0].status, DiffStatus::Renamed);
    git(p, &["mv", "b.rs", "c.py"]);
    write(p, "c.py", "fn a() {}\nfn b() {}\nfn d() {}\n");
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!(r.files_renamed, 1);
    assert_eq!(r.totals.churn, 2);
    assert_eq!(r.by_file[0].old_path.as_deref(), Some(Path::new("b.rs")));
    assert_eq!(r.by_file[0].new_path.as_deref(), Some(Path::new("c.py")));
}
#[test]
fn numstat_parity_for_add_modify_delete_rename() {
    let d = repo();
    let p = d.path();
    write(p, "mod.rs", "fn a() {}\nfn b() {}\n");
    write(p, "del.rs", "fn delete() {}\n");
    write(p, "move.rs", "fn stay() {}\n");
    commit(p);
    write(p, "mod.rs", "fn a() {}\nfn change() {}\nfn c() {}\n");
    write(p, "add.rs", "fn added() {}\n");
    fs::remove_file(p.join("del.rs")).unwrap();
    git(p, &["mv", "move.rs", "renamed.rs"]);
    commit(p);
    let stat = git(
        p,
        &[
            "diff",
            "--numstat",
            "--diff-algorithm=histogram",
            "HEAD~1",
            "HEAD",
        ],
    );
    let mut added = 0;
    let mut removed = 0;
    for line in stat.lines() {
        let cols: Vec<_> = line.split('\t').collect();
        added += cols[0].parse::<u64>().unwrap();
        removed += cols[1].parse::<u64>().unwrap();
    }
    let r = diff(p, DiffSource::default());
    assert_eq!(
        (r.totals.total_added, r.totals.total_removed),
        (added, removed)
    );
    assert_eq!(
        (
            r.files_added,
            r.files_modified,
            r.files_deleted,
            r.files_renamed
        ),
        (1, 1, 1, 1)
    );
}
#[test]
fn default_base_uses_selected_head() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    write(p, "a.rs", "fn a() {}\nfn b() {}\n");
    commit(p);
    git(p, &["tag", "selected"]);
    write(p, "a.rs", "fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\n");
    commit(p);
    assert_eq!(
        diff(
            p,
            DiffSource::Range {
                base: None,
                head: Some("selected".into())
            }
        )
        .totals
        .total_added,
        1
    );
}
#[test]
fn untracked_nested_files_respect_ignores() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    write(p, ".gitignore", "ignored/\n");
    commit(p);
    write(p, "new/nested/a.rs", "fn b() {}\n");
    write(p, "ignored/a.rs", "fn ignored() {}\n");
    assert_eq!(
        diff(
            p,
            DiffSource::Worktree {
                include_untracked: false
            }
        )
        .files_total,
        0
    );
    let r = diff(
        p,
        DiffSource::Worktree {
            include_untracked: true,
        },
    );
    assert_eq!(r.files_total, 1);
    assert_eq!(r.totals.total_added, 1);
}
#[test]
fn snapshots_history_and_hotspots_are_stub_compatible() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    write(p, "b.rs", "fn b() {}\n");
    commit(p);
    let reg = Registry::builtin();
    let scan = ScanOptions {
        compute_complexity: true,
        compute_tokens: true,
        ..Default::default()
    };
    let snapshot = scan_revision(p, "HEAD", reg, &scan, &Default::default()).unwrap();
    let history = compute_history(
        p,
        &HistoryOptions {
            scan,
            ..Default::default()
        },
        reg,
    )
    .unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].counts, snapshot.counts);
    let comparison = compare_revisions(p, "HEAD~1", "HEAD", reg, &scan).unwrap();
    let hotspots = compute_hotspots(
        p,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        reg,
    )
    .unwrap();
    if reg.detect(Path::new("a.rs"), b"fn a() {}\n").is_some() {
        assert_eq!(snapshot.files, 2);
        assert_eq!(comparison.delta.total_net, 1);
        assert_eq!(history.iter().map(|h| h.cache_misses).sum::<usize>(), 2);
        assert_eq!(history.iter().map(|h| h.cache_hits).sum::<usize>(), 1);
        assert_eq!(hotspots.len(), 2);
        assert!(hotspots.iter().all(|h| h.churn == 1 && h.commits == 1));
    } else {
        assert_eq!(snapshot.files, 0);
        assert!(hotspots.is_empty());
    }
    git(p, &["clone", "--bare", ".", "bare.git"]);
    let bare = scan_revision(&p.join("bare.git"), "HEAD", reg, &scan, &Default::default()).unwrap();
    assert_eq!(bare.counts, snapshot.counts);
}
#[test]
fn filters_and_missing_refs() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    write(p, "src/b.rs", "fn b() {}\n");
    write(p, "x.py", "x = 1\n");
    commit(p);
    let opts = DiffOptions {
        pathspecs: vec!["src/**".into()],
        ..Default::default()
    };
    assert_eq!(
        compute_diff(p, &opts, Registry::builtin())
            .unwrap()
            .files_total,
        1
    );
    assert!(
        compute_diff(
            p,
            &DiffOptions {
                source: range("missing", "HEAD"),
                ..Default::default()
            },
            Registry::builtin()
        )
        .is_err()
    );
    assert!(
        compute_history(
            p,
            &HistoryOptions {
                interval: HistoryInterval::Commits(0),
                ..Default::default()
            },
            Registry::builtin()
        )
        .is_err()
    );
}

#[test]
fn merge_base_uses_common_ancestor() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    git(p, &["branch", "other"]);
    write(p, "a.rs", "fn a() {}\nfn b() {}\n");
    commit(p);
    let r = diff(
        p,
        DiffSource::MergeBase {
            target: "other".into(),
            head: None,
        },
    );
    assert_eq!(r.totals.total_added, 1);
}
#[test]
fn final_newline_and_non_utf8_text_are_physical_changes() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", b"let x = \xff;");
    commit(p);
    write(p, "a.rs", b"let x = \xff;\n");
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!(
        (
            r.totals.total_added,
            r.totals.total_removed,
            r.totals.total_net
        ),
        (1, 1, 0)
    );
}
#[test]
fn full_file_context_reclassifies_unchanged_lines() {
    let d = repo();
    let p = d.path();
    let before = "fn a() {}\nfn b() {}\n";
    write(p, "a.rs", before);
    commit(p);
    write(p, "a.rs", format!("/*\n{before}*/\n"));
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!((r.totals.total_added, r.totals.total_removed), (2, 0));
    if Registry::builtin()
        .detect(Path::new("a.rs"), before.as_bytes())
        .is_some()
    {
        assert_eq!(r.totals.reclassified_to_comment, 2);
        assert_eq!(r.totals.reclassified_lines, 2);
        assert_eq!(r.totals.code_net, -2);
    }
}

#[test]
fn exact_oid_rename_wins_over_earlier_partial_match() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn common() {}\nfn other() {}\n");
    write(p, "b.rs", "fn common() {}\nfn exact() {}\n");
    commit(p);
    fs::remove_file(p.join("a.rs")).unwrap();
    git(p, &["mv", "b.rs", "c.rs"]);
    commit(p);
    let r = diff(p, DiffSource::default());
    assert_eq!(r.files_renamed, 1);
    let renamed = r
        .by_file
        .iter()
        .find(|r| r.status == DiffStatus::Renamed)
        .unwrap();
    assert_eq!(renamed.old_path.as_deref(), Some(Path::new("b.rs")));
    assert_eq!(renamed.new_path.as_deref(), Some(Path::new("c.rs")));
    assert_eq!(renamed.delta.churn, 0);
}

#[test]
fn rename_pathspecs_filter_each_endpoint() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    git(p, &["mv", "a.rs", "b.py"]);
    commit(p);
    for (path, status) in [("a.rs", DiffStatus::Deleted), ("b.py", DiffStatus::Added)] {
        let r = compute_diff(
            p,
            &DiffOptions {
                pathspecs: vec![path.into()],
                include_by_file: true,
                ..Default::default()
            },
            Registry::builtin(),
        )
        .unwrap();
        assert_eq!(r.files_total, 1);
        assert_eq!(r.by_file[0].status, status);
        assert_eq!(r.by_file[0].path, Path::new(path));
    }
}

#[test]
fn intent_to_add_is_absent_from_staged_diff() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    write(p, "b.rs", "fn b() {}\n");
    git(p, &["add", "-N", "b.rs"]);
    assert_eq!(diff(p, DiffSource::Staged).files_total, 0);
}

#[test]
fn crlf_checkout_is_unchanged() {
    let d = repo();
    let p = d.path();
    write(p, ".gitattributes", "*.rs text eol=crlf\n");
    write(p, "a.rs", "fn a() {}\nfn b() {}\n");
    commit(p);
    write(p, "a.rs", "fn a() {}\r\nfn b() {}\r\n");
    assert!(git(p, &["diff", "--name-only"]).is_empty());
    assert_eq!(
        diff(
            p,
            DiffSource::Worktree {
                include_untracked: false
            }
        )
        .files_total,
        0
    );
}

#[test]
fn sparse_unmaterialized_files_are_unchanged() {
    let d = repo();
    let p = d.path();
    write(p, "keep/a.rs", "fn a() {}\n");
    write(p, "omit/b.rs", "fn b() {}\n");
    commit(p);
    git(p, &["sparse-checkout", "set", "keep"]);
    assert!(!p.join("omit/b.rs").exists());
    assert_eq!(
        diff(
            p,
            DiffSource::Worktree {
                include_untracked: false
            }
        )
        .files_total,
        0
    );
}

#[test]
fn utf16_bom_edits_have_one_added_and_removed_line() {
    for be in [false, true] {
        let d = repo();
        let p = d.path();
        let encode = |s: &str| {
            let mut out = if be {
                vec![0xfe, 0xff]
            } else {
                vec![0xff, 0xfe]
            };
            for word in s.encode_utf16() {
                out.extend(if be {
                    word.to_be_bytes()
                } else {
                    word.to_le_bytes()
                });
            }
            out
        };
        write(p, "a.rs", encode("fn a() {}\nfn old() {}\n"));
        commit(p);
        write(p, "a.rs", encode("fn a() {}\nfn new() {}\n"));
        commit(p);
        let r = diff(p, DiffSource::default());
        assert_eq!((r.totals.total_added, r.totals.total_removed), (1, 1));
    }
}

#[test]
fn snapshot_filters_size_and_language() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    write(p, "b.py", "x = 1\n");
    commit(p);
    let scan = |filter| {
        scan_revision(
            p,
            "HEAD",
            Registry::builtin(),
            &ScanOptions::default(),
            &filter,
        )
        .unwrap()
    };
    let small = scan(SnapshotFilter {
        max_size: Some(6),
        ..Default::default()
    });
    assert_eq!(small.files, 1);
    assert_eq!(small.by_file[0].language, "Python");
    let large = scan(SnapshotFilter {
        min_size: Some(7),
        ..Default::default()
    });
    assert_eq!(large.files, 1);
    assert_eq!(large.by_file[0].language, "Rust");
    let excluded = scan(SnapshotFilter {
        exclude_languages: Some(["Rust".into()].into()),
        ..Default::default()
    });
    assert_eq!(excluded.files, 1);
    assert_eq!(excluded.by_file[0].language, "Python");
}

#[test]
fn snapshot_split_includes_embedded_languages() {
    let d = repo();
    write(
        d.path(),
        "a.html",
        "<html>\n<script>\nlet x = 1;\n</script>\n</html>\n",
    );
    commit(d.path());
    let r = scan_revision(
        d.path(),
        "HEAD",
        Registry::builtin(),
        &ScanOptions {
            embedded: ocloc_core::EmbeddedMode::Split,
            ..Default::default()
        },
        &SnapshotFilter::default(),
    )
    .unwrap();
    let child = r
        .languages
        .iter()
        .find(|l| l.language == "JavaScript")
        .unwrap();
    assert_eq!(child.counts.code, 1);
    assert_eq!(child.files, 0);
    assert_eq!(r.files, 1);
    assert_eq!(r.counts.lines(), 5);
    assert_eq!(r.by_class.iter().map(|c| c.counts.lines()).sum::<u64>(), 5);
    assert_eq!(r.languages.iter().map(|l| l.counts.lines()).sum::<u64>(), 5);
}

#[test]
fn large_unrelated_rename_set_is_bounded() {
    let d = repo();
    let p = d.path();
    for i in 0..400 {
        write(
            p,
            &format!("old_{i}.rs"),
            format!("fn old_{i}() {{\nreturn;\n}}\n"),
        );
    }
    commit(p);
    for i in 0..400 {
        fs::remove_file(p.join(format!("old_{i}.rs"))).unwrap();
        write(
            p,
            &format!("new_{i}.rs"),
            format!("fn new_{i}() {{\nreturn;\n}}\n"),
        );
    }
    commit(p);
    let start = std::time::Instant::now();
    let r = diff(p, DiffSource::default());
    let elapsed = start.elapsed();
    assert_eq!(
        (r.files_added, r.files_deleted, r.files_renamed),
        (400, 400, 0)
    );
    assert!(elapsed.as_secs_f64() < 0.5, "diff took {elapsed:?}");
}

#[test]
fn history_duplicate_oids_reuse_cache_and_preserve_path_classes() {
    let d = repo();
    let p = d.path();
    let bytes = "let x = 1;\n".repeat(100_000);
    for i in 0..12 {
        write(p, &format!("a{i}.rs"), &bytes);
    }
    write(p, "vendor/a.rs", &bytes);
    write(p, "tests/a.rs", &bytes);
    commit(p);
    let r = compute_history(p, &HistoryOptions::default(), Registry::builtin()).unwrap();
    assert_eq!(r[0].cache_misses, 1);
    assert_eq!(r[0].cache_hits, 13);
    assert_eq!(r[0].files, 13);
}

#[cfg(unix)]
#[test]
fn non_utf8_git_paths_serialize_in_all_reports() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let d = repo();
    let p = d.path();
    let old = Path::new(OsStr::from_bytes(b"old_\xff.rs"));
    let new = Path::new(OsStr::from_bytes(b"new_\xfe.rs"));
    // macOS filesystems reject non-UTF8 filenames. Build valid Git tree
    // entries through the index so this also exercises Git path decoding.
    write(p, "blob.rs", "fn a() {}\n");
    let oid = git(p, &["hash-object", "-w", "blob.rs"]);
    fs::remove_file(p.join("blob.rs")).unwrap();
    let cacheinfo = |path: &Path| {
        let status = Command::new("git")
            .arg("-C")
            .arg(p)
            .args(["update-index", "--add", "--cacheinfo", "100644", &oid])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    };
    cacheinfo(old);
    git(p, &["commit", "-qm", "old"]);
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(p)
            .args(["update-index", "--force-remove"])
            .arg(old)
            .status()
            .unwrap()
            .success()
    );
    cacheinfo(new);
    git(p, &["commit", "-qm", "new"]);
    let diff = diff(p, DiffSource::default());
    assert_eq!(diff.files_renamed, 1);
    let json = serde_json::to_string(&diff).unwrap();
    assert!(json.contains("old_�.rs") && json.contains("new_�.rs"));
    let snapshot = scan_revision(
        p,
        "HEAD",
        Registry::builtin(),
        &ScanOptions::default(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(snapshot.files, 1);
    assert!(
        serde_json::to_string(&snapshot)
            .unwrap()
            .contains("new_�.rs")
    );
    let hotspots = compute_hotspots(
        p,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap();
    assert_eq!(hotspots.len(), 1);
    assert!(
        serde_json::to_string(&hotspots)
            .unwrap()
            .contains("new_�.rs")
    );
}

#[test]
fn intent_to_add_remains_visible_in_worktree_diff() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    write(p, "b.rs", "fn b() {}\n");
    git(p, &["add", "-N", "b.rs"]);
    let r = diff(
        p,
        DiffSource::Worktree {
            include_untracked: false,
        },
    );
    assert_eq!(r.files_total, 1);
    assert_eq!(r.totals.total_added, 1);
}

#[test]
fn edited_renames_above_twenty_five_thousand_pairs() {
    let d = repo();
    let p = d.path();
    let content = |i: usize, edited: bool| {
        (0..20)
            .map(|line| {
                format!(
                    "let file_{i}_line_{line} = {};\n",
                    usize::from(edited && line == 0)
                )
            })
            .collect::<String>()
    };
    for i in 0..100 {
        write(
            p,
            &format!("deleted_{i}.rs"),
            format!("fn deleted_{i}() {{}}\n"),
        );
        write(p, &format!("before_{i}.rs"), content(i, false));
    }
    commit(p);
    for i in 0..100 {
        fs::remove_file(p.join(format!("deleted_{i}.rs"))).unwrap();
        fs::remove_file(p.join(format!("before_{i}.rs"))).unwrap();
        write(
            p,
            &format!("added_{i}.rs"),
            format!("fn added_{i}() {{}}\nfn extra_{i}() {{}}\n"),
        );
        write(p, &format!("after_{i}.rs"), content(i, true));
    }
    commit(p);
    let start = std::time::Instant::now();
    let r = diff(p, DiffSource::default());
    let elapsed = start.elapsed();
    assert_eq!(
        (r.files_renamed, r.files_added, r.files_deleted),
        (100, 100, 100)
    );
    assert_eq!(
        (
            r.totals.total_added,
            r.totals.total_removed,
            r.totals.total_net
        ),
        (300, 200, 100)
    );
    for row in r
        .by_file
        .iter()
        .filter(|row| row.status == DiffStatus::Renamed)
    {
        let old = row.old_path.as_ref().unwrap().to_str().unwrap();
        let new = row.new_path.as_ref().unwrap().to_str().unwrap();
        assert_eq!(old.strip_prefix("before_"), new.strip_prefix("after_"));
    }
    assert!(elapsed.as_secs_f64() < 0.5, "diff took {elapsed:?}");
}

#[test]
fn hotspots_preserve_churn_across_chained_renames() {
    let d = repo();
    let p = d.path();
    for version in ["old", "new"] {
        write(
            p,
            "a.rs",
            (0..50)
                .map(|i| format!("let {version}_{i} = {i};\n"))
                .collect::<String>(),
        );
        commit(p);
    }
    git(p, &["mv", "a.rs", "b.rs"]);
    commit(p);
    git(p, &["mv", "b.rs", "c.rs"]);
    commit(p);
    let rows = compute_hotspots(
        p,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, Path::new("c.rs"));
    assert_eq!(rows[0].commits, 4);
    assert_eq!(rows[0].churn, 150);
    assert_eq!(rows[0].code, 50);
}

#[test]
fn hotspots_ignore_unrelated_deleted_file_at_same_path() {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn alpha() {}\nfn beta() {}\n");
    write(p, "b.rs", "fn unrelated_one() {}\nfn unrelated_two() {}\n");
    commit(p);
    git(p, &["rm", "b.rs"]);
    commit(p);
    git(p, &["mv", "a.rs", "b.rs"]);
    commit(p);
    let rows = compute_hotspots(
        p,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, Path::new("b.rs"));
    assert_eq!(rows[0].commits, 2);
    assert_eq!(rows[0].churn, 2);
}

#[test]
fn history_and_hotspots_stop_at_shallow_boundary() {
    let origin = repo();
    let op = origin.path();
    write(
        op,
        "untouched.rs",
        "fn huge() {\n    if true {}\n    if true {}\n    if true {}\n}\n",
    );
    for i in 1..=4 {
        write(op, "a.rs", format!("fn f{i}() {{ if true {{}} }}\n"));
        commit(op);
    }

    let shallow_dir = tempfile::tempdir().unwrap();
    let sp = shallow_dir.path().join("shallow");
    let url = format!("file://{}", op.display());
    git(
        shallow_dir.path(),
        &["clone", "--depth", "2", &url, sp.to_str().unwrap()],
    );

    let history = compute_history(&sp, &HistoryOptions::default(), Registry::builtin()).unwrap();
    assert_eq!(history.len(), 2);

    let hotspots = compute_hotspots(
        &sp,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap();
    // Commit 3 is the shallow boundary (missing parent commit 2), so only commit 4 is diffed
    // and `untouched.rs` must not be inflated as if added at the shallow boundary.
    assert_eq!(hotspots.len(), 1);
    assert_eq!(hotspots[0].path, Path::new("a.rs"));
    assert_eq!(hotspots[0].commits, 1);
    assert_eq!(hotspots[0].churn, 2);
}

#[test]
fn paired_tree_diff_handles_file_dir_swaps_and_blob_to_symlink_same_oid() {
    let d = repo();
    let p = d.path();
    write(p, "same/nested.rs", "fn keep() {}\n");
    write(p, "swap", "fn old_file() {}\n");
    write(p, "target.rs", "same/nested.rs");
    commit(p);

    // Replace file `swap` with directory `swap/child.rs`, and replace regular file `target.rs`
    // with a symlink whose target string has the exact same blob OID as the old file.
    git(p, &["rm", "swap", "target.rs"]);
    write(p, "swap/child.rs", "fn new_child() {}\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink("same/nested.rs", p.join("target.rs")).unwrap();
    #[cfg(not(unix))]
    write(p, "target.rs", "fn fallback() {}\n");
    commit(p);

    let r = diff(p, DiffSource::default());
    assert!(
        r.by_file
            .iter()
            .any(|f| f.path == Path::new("swap/child.rs") && f.status == DiffStatus::Added)
    );
    assert!(
        r.by_file
            .iter()
            .any(|f| f.path == Path::new("swap") && f.status == DiffStatus::Deleted)
    );
    #[cfg(unix)]
    assert!(
        r.by_file
            .iter()
            .any(|f| f.path == Path::new("target.rs") && f.status == DiffStatus::Deleted),
        "blob replaced by symlink with identical OID must report as deleted"
    );
    assert!(
        !r.by_file
            .iter()
            .any(|f| f.path == Path::new("same/nested.rs")),
        "unchanged subtree must not appear in diff"
    );
}

#[test]
fn absent_diff_shortcut_handles_embedded_split_and_unknown_text() {
    let d = repo();
    let p = d.path();
    write(p, "seed.rs", "fn seed() {}\n");
    commit(p);

    write(
        p,
        "page.html",
        "<html>\n<script>\nconst x = 1;\n</script>\n</html>\n",
    );
    write(p, "notes.unknownext", "hello\n\nworld\n");
    commit(p);

    let mut opts = DiffOptions {
        include_by_file: true,
        detect_renames: false,
        ..Default::default()
    };
    opts.scan.embedded = ocloc_core::EmbeddedMode::Split;
    opts.scan.compute_tokens = true;
    opts.scan.compute_complexity = true;

    let added = compute_diff(p, &opts, Registry::builtin()).unwrap();
    let html = added
        .by_file
        .iter()
        .find(|f| f.path == Path::new("page.html"))
        .unwrap();
    assert_eq!(html.status, DiffStatus::Added);
    assert_eq!(html.delta.total_added, 5);
    assert_eq!(html.delta.churn, 5);
    assert_eq!(html.delta.code_net, 4);
    assert!(html.delta.tokens_delta > 0);

    let unk = added
        .by_file
        .iter()
        .find(|f| f.path == Path::new("notes.unknownext"))
        .unwrap();
    assert_eq!(unk.delta.code_added, 2);
    assert_eq!(unk.delta.blank_added, 1);
    assert_eq!(unk.delta.total_added, 3);
    assert_eq!(unk.delta.total_net, 3);

    git(p, &["rm", "page.html", "notes.unknownext"]);
    commit(p);
    let deleted = compute_diff(p, &opts, Registry::builtin()).unwrap();
    let html_del = deleted
        .by_file
        .iter()
        .find(|f| f.path == Path::new("page.html"))
        .unwrap();
    assert_eq!(html_del.status, DiffStatus::Deleted);
    assert_eq!(html_del.delta.total_removed, 5);
    assert_eq!(html_del.delta.churn, 5);
    assert_eq!(html_del.delta.code_net, -4);
}

/// Deletes the loose object `oid` so any attempt to read it fails.
fn delete_loose_object(p: &Path, oid: &str) {
    let path = p.join(".git/objects").join(&oid[..2]).join(&oid[2..]);
    fs::remove_file(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

#[test]
fn snapshot_skip_vendored_prunes_subtrees_before_reading_them() {
    let d = repo();
    let p = d.path();
    write(p, "src/main.rs", "fn main() {}\n");
    write(p, "node_modules/react/index.js", "let a = 1;\n");
    write(p, "packages/a/src/lib.rs", "fn a() {}\n");
    write(p, "packages/a/node_modules/dep/b.js", "let b = 2;\n");
    write(p, "third_party/z.c", "int z;\n");
    // Regular files named like vendored directories are not pruned.
    write(p, "tools/vendor", "#!/bin/sh\necho hi\n");
    write(p, "packages/a/node_modules.py", "x = 1\n");
    commit(p);
    let scan = |skip_vendored| {
        scan_revision(
            p,
            "HEAD",
            Registry::builtin(),
            &ScanOptions::default(),
            &SnapshotFilter {
                skip_vendored,
                include_all_classes: true,
                ..Default::default()
            },
        )
    };
    let paths = |r: &SnapshotReport| -> Vec<String> {
        r.by_file
            .iter()
            .map(|f| f.path.to_string_lossy().replace('\\', "/"))
            .collect()
    };

    let all = scan(false).unwrap();
    assert_eq!(all.files, 7, "{:?}", paths(&all));
    let vendored = all
        .by_class
        .iter()
        .find(|c| c.class == ocloc_core::FileClass::Vendored)
        .unwrap();
    assert_eq!(vendored.files, 3);

    let pruned = scan(true).unwrap();
    assert_eq!(
        paths(&pruned),
        [
            "packages/a/node_modules.py",
            "packages/a/src/lib.rs",
            "src/main.rs",
            "tools/vendor",
        ]
    );
    assert!(
        pruned
            .by_class
            .iter()
            .all(|c| c.class != ocloc_core::FileClass::Vendored)
    );

    // Pruning happens before the subtree objects are looked up: with them gone, only the
    // pruned walk still succeeds.
    for tree in [
        "HEAD:node_modules",
        "HEAD:packages/a/node_modules",
        "HEAD:third_party",
    ] {
        let oid = git(p, &["rev-parse", tree]);
        delete_loose_object(p, &oid);
    }
    assert!(scan(false).is_err());
    let after = scan(true).unwrap();
    assert_eq!(paths(&after), paths(&pruned));
    assert_eq!(after.counts, pruned.counts);
}

fn git_stdin(p: &Path, args: &[&str], input: &[u8]) {
    use std::io::Write;
    let mut child = Command::new("git")
        .arg("-C")
        .arg(p)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn deep_object_trees_do_not_overflow_the_stack() {
    // Thousands of nested tree levels exist only as Git objects (never checked out), so the
    // test is independent of filesystem path limits on every platform.
    const DEPTH: usize = 6000;
    let d = repo();
    let p = d.path();
    let deep = format!("{}deep.rs", "d/".repeat(DEPTH));
    let mut stream = Vec::new();
    for (mark, body) in [(1, "fn a() {}\n"), (2, "fn a() {}\nfn b() {}\n")] {
        stream.extend_from_slice(
            format!(
                "commit refs/heads/deep\nmark :{mark}\n\
                 committer Test <test@example.invalid> 1767268800 +0000\ndata 1\nc\n"
            )
            .as_bytes(),
        );
        if mark > 1 {
            stream.extend_from_slice(b"from :1\n");
        }
        stream.extend_from_slice(
            format!("M 100644 inline {deep}\ndata {}\n{body}\n", body.len()).as_bytes(),
        );
    }
    git_stdin(p, &["fast-import", "--quiet"], &stream);
    git(p, &["symbolic-ref", "HEAD", "refs/heads/deep"]);

    let r = diff(p, range("HEAD~1", "HEAD"));
    assert_eq!(r.files_total, 1);
    assert_eq!(r.by_file[0].path, Path::new(&deep));
    assert_eq!(r.by_file[0].status, DiffStatus::Modified);
    assert_eq!(r.totals.total_added, 1);

    let rows = compute_hotspots(
        p,
        &HotspotOptions {
            since_days: None,
            ..Default::default()
        },
        Registry::builtin(),
    )
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, Path::new(&deep));
    assert_eq!(rows[0].commits, 2);
}

/// Points blob `new` at blob `old`'s bytes, so both OIDs read back identical content.
fn replaced_blob_repo(replace_ref_base: Option<&str>) -> TempDir {
    let d = repo();
    let p = d.path();
    write(p, "a.rs", "fn a() {}\n");
    commit(p);
    let old = git(p, &["rev-parse", "HEAD:a.rs"]);
    write(p, "a.rs", "fn a() {}\nfn b() {}\n");
    commit(p);
    let new = git(p, &["rev-parse", "HEAD:a.rs"]);
    assert_eq!(diff(p, range("HEAD~1", "HEAD")).files_total, 1);
    match replace_ref_base {
        None => git(p, &["replace", &new, &old]),
        Some(base) => {
            git(p, &["config", "gitoxide.objects.replaceRefBase", base]);
            git(p, &["update-ref", &format!("{base}{new}"), &old])
        }
    };
    d
}

#[test]
fn replaced_blobs_with_identical_bytes_are_unchanged() {
    for base in [None, Some("refs/custom-replace/")] {
        let d = replaced_blob_repo(base);
        let r = diff(d.path(), range("HEAD~1", "HEAD"));
        assert_eq!(
            r.files_total, 0,
            "replace ref base {base:?}: {:?}",
            r.by_file
        );
    }
}

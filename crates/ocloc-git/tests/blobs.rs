//! `WorktreeBlobs` against real repositories built with the `git` binary.
//!
//! Neither `git` nor the library reads the Git configuration or attribute files of the
//! machine that runs these tests: `git` gets an empty environment for them, and the library
//! gets [`Host::isolated`].
#![cfg(unix)]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use ocloc_git::blobs::{BlobReader, Host, WorktreeBlobs};
use tempfile::TempDir;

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
    for (key, value) in [
        ("user.email", "test@example.invalid"),
        ("user.name", "Test"),
        ("gc.auto", "0"),
        ("pack.threads", "1"),
    ] {
        git(d.path(), &["config", key, value]);
    }
    d
}

/// Gives the file an old mtime. An entry as new as the index file is racily clean, and is
/// never served.
fn age(p: &Path, name: &str) {
    let old = SystemTime::now() - Duration::from_secs(3600);
    let file = File::options().write(true).open(p.join(name)).unwrap();
    file.set_modified(old).unwrap();
}

fn write(p: &Path, name: &str, text: impl AsRef<[u8]>) {
    let path = p.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    age(p, name);
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

fn commit(p: &Path) {
    git(p, &["add", "-A"]);
    git(p, &["commit", "-qm", "test"]);
}

/// Moves every object into one pack.
fn pack(p: &Path) {
    git(p, &["repack", "-adq"]);
}

/// A repository whose files `names` are committed and packed.
fn packed_repo(names: &[&str]) -> TempDir {
    let d = repo();
    for name in names {
        write(d.path(), name, format!("{name}\n"));
    }
    commit(d.path());
    pack(d.path());
    d
}

fn pack_files(p: &Path, extension: &str) -> Vec<PathBuf> {
    fs::read_dir(p.join(".git/objects/pack"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|f| f.extension().is_some_and(|x| x == extension))
        .collect()
}

/// `git verify-pack -v` of the only pack: per object, its delta size (or full size), its
/// depth, and its base.
fn pack_report(p: &Path) -> (String, HashMap<String, (usize, usize, String)>) {
    let idx = pack_files(p, "idx").pop().unwrap();
    let report = git(p, &["verify-pack", "-v", idx.to_str().unwrap()]);
    let objects = report
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (depth, base) = match f.len() {
                5 => (0, String::new()),
                7 => (f[5].parse().ok()?, f[6].to_string()),
                _ => return None,
            };
            Some((f[0].to_string(), (f[2].parse().ok()?, depth, base)))
        })
        .collect();
    (report, objects)
}

/// Deterministic text that does not compress to nothing.
fn text(seed: u64, len: usize) -> String {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut out = String::with_capacity(len + 20);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push_str(&format!("{state:016x}\n"));
    }
    out.truncate(len);
    out
}

fn try_discover(dir: &Path) -> Option<WorktreeBlobs> {
    WorktreeBlobs::discover_with(dir, LIMIT, &Host::isolated())
}

fn discover(dir: &Path) -> WorktreeBlobs {
    try_discover(dir).expect("packed files are served")
}

/// Reads `name` below `root` (the directory `blobs` was discovered for).
fn read(blobs: &WorktreeBlobs, root: &Path, name: &str, max: usize) -> Option<(u64, Vec<u8>)> {
    let md = fs::symlink_metadata(root.join(name)).unwrap();
    let mut out = Vec::new();
    let len = blobs.read(
        &mut BlobReader::default(),
        Path::new(name),
        &md,
        max,
        &mut out,
    )?;
    Some((len, out))
}

fn served(blobs: &WorktreeBlobs, root: &Path, name: &str) -> bool {
    read(blobs, root, name, usize::MAX).is_some()
}

#[track_caller]
fn assert_served(blobs: &WorktreeBlobs, root: &Path, name: &str) {
    let want = fs::read(root.join(name)).unwrap();
    let got = read(blobs, root, name, usize::MAX);
    assert!(got.is_some(), "{name} is not served");
    assert!(got == Some((want.len() as u64, want)), "{name} differs");
}

#[test]
fn serves_clean_packed_files() {
    let d = repo();
    let p = d.path();
    let names = [
        "a.rs",
        "sub/dir/b.txt",
        "empty.txt",
        "big.txt",
        "bin.dat",
        "name with space.txt",
    ];
    write(p, "a.rs", "fn main() {}\n");
    write(p, "sub/dir/b.txt", text(1, 5_000));
    write(p, "empty.txt", "");
    // Packs to more than one pack read.
    write(p, "big.txt", text(2, 300_000));
    write(p, "bin.dat", [0u8, 159, 146, 150, 255, 0, 10]);
    write(p, "name with space.txt", "x\n");
    commit(p);
    // Loose objects only: nothing can be served.
    assert!(try_discover(p).is_none());

    pack(p);
    let blobs = discover(p);
    for name in names {
        assert_served(&blobs, p, name);
    }
    // One reader serves many files.
    let mut reader = BlobReader::default();
    let mut out = Vec::new();
    for name in names.iter().chain(&names) {
        let md = fs::symlink_metadata(p.join(name)).unwrap();
        let len = blobs.read(&mut reader, Path::new(name), &md, usize::MAX, &mut out);
        assert_eq!(len, Some(md.len()), "{name}");
        assert!(out == fs::read(p.join(name)).unwrap(), "{name}");
    }

    // A prefix of the content comes with the full length.
    let big = fs::read(p.join("big.txt")).unwrap();
    let (len, head) = read(&blobs, p, "big.txt", 1000).unwrap();
    assert_eq!(len, big.len() as u64);
    assert!(head == big[..1000]);
    let (len, head) = read(&blobs, p, "a.rs", 4).unwrap();
    assert_eq!((len, head.as_slice()), (13, &b"fn m"[..]));

    // Paths that the index does not have.
    for name in ["sub", "sub/dir", "a.r", "a.rs2"] {
        let md = fs::symlink_metadata(p.join("a.rs")).unwrap();
        let found = blobs.read(&mut reader, Path::new(name), &md, usize::MAX, &mut out);
        assert_eq!(found, None, "{name}");
    }

    // Blobs over the limit are left to the caller.
    let small = WorktreeBlobs::discover_with(p, 1000, &Host::isolated()).unwrap();
    assert!(!served(&small, p, "big.txt"));
    assert_served(&small, p, "a.rs");
}

#[test]
fn changed_files_are_not_served() {
    let d = repo();
    let p = d.path();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
        write(p, name, format!("{name} one\n"));
    }
    commit(p);
    pack(p);
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
        assert_served(&discover(p), p, name);
    }

    // Same size, new content.
    fs::write(p.join("a.txt"), "a.txt ONE\n").unwrap();
    // Same size and mtime, new content: only ctime tells. Wait for the next second,
    // because an index without nanoseconds compares whole seconds.
    let b = p.join("b.txt");
    let mtime = fs::metadata(&b).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(&b, "b.txt ONE\n").unwrap();
    let file = File::options().write(true).open(&b).unwrap();
    file.set_modified(mtime).unwrap();
    drop(file);
    assert_eq!(fs::metadata(&b).unwrap().modified().unwrap(), mtime);
    // Replaced by a symlink to identical content.
    fs::remove_file(p.join("c.txt")).unwrap();
    fs::write(p.join("c.target"), "c.txt one\n").unwrap();
    std::os::unix::fs::symlink("c.target", p.join("c.txt")).unwrap();
    // Untracked.
    fs::write(p.join("new.txt"), "new\n").unwrap();

    let blobs = discover(p);
    for name in ["a.txt", "b.txt", "c.txt", "c.target", "new.txt"] {
        assert!(!served(&blobs, p, name), "{name}");
    }
    assert_served(&blobs, p, "d.txt");

    // Staged content lives in a loose object.
    write(p, "e.txt", "e.txt two\n");
    git(p, &["add", "e.txt"]);
    let blobs = discover(p);
    assert!(!served(&blobs, p, "e.txt"));
    assert_served(&blobs, p, "d.txt");

    // Flags that tell Git not to look at the file.
    git(p, &["update-index", "--assume-unchanged", "d.txt"]);
    git(p, &["update-index", "--skip-worktree", "f.txt"]);
    let blobs = discover(p);
    assert!(!served(&blobs, p, "d.txt"));
    assert!(!served(&blobs, p, "f.txt"));
}

#[test]
fn racily_clean_entries_are_not_served() {
    let d = repo();
    let p = d.path();
    write(p, "old.txt", "old\n");
    // As new as the index: Git cannot tell a later same-size edit from this state.
    fs::write(p.join("fresh.txt"), "fresh\n").unwrap();
    let later = SystemTime::now() + Duration::from_secs(3600);
    let file = File::options()
        .write(true)
        .open(p.join("fresh.txt"))
        .unwrap();
    file.set_modified(later).unwrap();
    drop(file);
    commit(p);
    pack(p);
    let blobs = discover(p);
    assert_served(&blobs, p, "old.txt");
    assert!(!served(&blobs, p, "fresh.txt"));
}

#[test]
fn a_ctime_as_late_as_the_index_is_racy_despite_an_old_mtime() {
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    // The mtime is an hour old (backdated), the ctime is now.
    assert_served(&discover(p), p, "a.txt");
    // Move the index between the two: a same-size edit made after Git recorded the entry,
    // with the mtime restored, would leave every compared field unchanged at whole-second
    // resolution.
    let index = File::options()
        .write(true)
        .open(p.join(".git/index"))
        .unwrap();
    index
        .set_modified(SystemTime::now() - Duration::from_secs(1800))
        .unwrap();
    drop(index);
    assert!(try_discover(p).is_none());
}

#[test]
fn resolves_delta_chains_index_v4_and_subdirectories() {
    let d = repo();
    let p = d.path();
    // Each file differs from its neighbor by one block, so the neighbor is its best base.
    let mut blocks: Vec<String> = (0..40).map(|i| text(i, 2_000)).collect();
    let names: Vec<String> = (0..30).map(|i| format!("src/f{i:02}.txt")).collect();
    for (i, name) in names.iter().enumerate() {
        blocks[i] = text(1_000 + i as u64, 2_000);
        write(p, name, blocks.concat());
    }
    write(p, "top.txt", "top\n");
    commit(p);
    git(p, &["repack", "-adfq", "--depth=50", "--window=50"]);

    // The fixture must exercise chains of odd and even length.
    let (report, objects) = pack_report(p);
    let longest = objects.values().map(|o| o.1).max();
    assert!(longest >= Some(3), "delta chains: {longest:?}\n{report}");

    let blobs = discover(p);
    for name in &names {
        assert_served(&blobs, p, name);
    }
    // A prefix of an object that is stored as a delta.
    for name in &names {
        let want = fs::read(p.join(name)).unwrap();
        let (len, head) = read(&blobs, p, name, 100).unwrap();
        assert_eq!(len, want.len() as u64);
        assert!(head == want[..100], "{name}");
    }

    // Paths are relative to the discovered directory.
    let src = p.join("src");
    let below = discover(&src);
    assert_served(&below, &src, "f00.txt");
    assert_served(&below, &src, "f29.txt");
    assert!(!served(&below, p, "top.txt"));

    // Index version 4 compresses paths.
    git(p, &["update-index", "--index-version", "4"]);
    let blobs = discover(p);
    for name in names.iter().map(String::as_str).chain(["top.txt"]) {
        assert_served(&blobs, p, name);
    }
    assert_served(&discover(&src), &src, "f17.txt");
}

#[test]
fn delta_chains_leave_no_large_buffer_behind() {
    const BLOCK: usize = 8 * 1024;
    // At most 64 KiB per buffer: compressed input, deltas, and base.
    const RETAINED_MAX: usize = 3 * 64 * 1024;
    let d = repo();
    let p = d.path();
    // 24 blocks of 8 KiB. Every file replaces 6 blocks of its predecessor, so every delta
    // inserts about 48 KiB: each delta stays below 64 KiB, a chain of them does not.
    let mut blocks: Vec<String> = (0..24).map(|i| text(i, BLOCK)).collect();
    let names: Vec<String> = (0..12).map(|i| format!("d{i:02}.txt")).collect();
    for (i, name) in names.iter().enumerate() {
        for k in 0..6 {
            let slot = (i * 6 + k) % blocks.len();
            blocks[slot] = text(5_000 + (i * 6 + k) as u64, BLOCK);
        }
        write(p, name, blocks.concat());
    }
    commit(p);
    git(p, &["repack", "-adfq", "--depth=50", "--window=50"]);

    // The fixture must hold a chain whose deltas, each kept in its own buffer of at most
    // 64 KiB, would exceed the bound.
    let (report, objects) = pack_report(p);
    let heaviest = objects
        .keys()
        .map(|start| {
            let (mut sha, mut sum) = (start, 0);
            while let Some((size, depth, base)) = objects.get(sha).filter(|o| o.1 > 0) {
                assert!(*size <= 64 * 1024 && *depth <= 50, "{report}");
                sum += size;
                sha = base;
            }
            sum
        })
        .max();
    assert!(heaviest > Some(RETAINED_MAX), "{heaviest:?}\n{report}");

    let blobs = discover(p);
    let mut reader = BlobReader::default();
    let mut out = Vec::new();
    for name in &names {
        let md = fs::symlink_metadata(p.join(name)).unwrap();
        let len = blobs.read(&mut reader, Path::new(name), &md, usize::MAX, &mut out);
        assert_eq!(len, Some(md.len()), "{name}");
        assert!(out == fs::read(p.join(name)).unwrap(), "{name}");
        let kept = reader.retained_bytes();
        assert!(kept <= RETAINED_MAX, "{name}: {kept} bytes retained");
    }
}

#[test]
fn several_packs_and_loose_objects() {
    let d = repo();
    let p = d.path();
    write(p, "a.txt", text(1, 3_000));
    commit(p);
    git(p, &["repack", "-dq"]);
    write(p, "b.txt", text(2, 3_000));
    commit(p);
    git(p, &["repack", "-dq"]);
    write(p, "c.txt", text(3, 3_000));
    commit(p);
    assert_eq!(pack_files(p, "pack").len(), 2);

    let blobs = discover(p);
    assert_served(&blobs, p, "a.txt");
    assert_served(&blobs, p, "b.txt");
    assert!(!served(&blobs, p, "c.txt"));
}

#[test]
fn content_filters_disable_reads() {
    // Tracked attributes.
    let d = repo();
    let p = d.path();
    write(p, "a.txt", "one\n");
    commit(p);
    pack(p);
    assert_served(&discover(p), p, "a.txt");
    write(p, ".gitattributes", "*.dat filter=nope\n");
    commit(p);
    pack(p);
    assert!(try_discover(p).is_none());

    // Tracked attributes whose working-tree file changed.
    write(p, ".gitattributes", "*.dat -diff\n");
    commit(p);
    pack(p);
    assert_served(&discover(p), p, "a.txt");
    fs::write(p.join(".gitattributes"), "*.dat ident\n").unwrap();
    assert!(try_discover(p).is_none());

    // Repository-wide attributes.
    let d = repo();
    let p = d.path();
    write(p, "a.txt", "one\n");
    write(p, "sub/b.txt", "two\n");
    write(p, "sub/deep/c.txt", "three\n");
    commit(p);
    pack(p);
    fs::create_dir_all(p.join(".git/info")).unwrap();
    fs::write(
        p.join(".git/info/attributes"),
        "*.x working-tree-encoding=UTF-16\n",
    )
    .unwrap();
    assert!(try_discover(p).is_none());
    fs::remove_file(p.join(".git/info/attributes")).unwrap();

    // Untracked attributes above the discovered directory.
    fs::write(p.join("sub/.gitattributes"), "* ident\n").unwrap();
    assert!(try_discover(&p.join("sub/deep")).is_none());

    // Untracked attributes that the walk finds.
    let blobs = discover(p);
    blobs.enter_dir(p, Path::new(""));
    assert_served(&blobs, p, "a.txt");
    blobs.enter_dir(&p.join("sub"), Path::new("sub"));
    for name in ["a.txt", "sub/b.txt", "sub/deep/c.txt"] {
        assert!(!served(&blobs, p, name), "{name}");
    }

    // Anything but a regular file is not read, and counts as unsafe.
    fs::remove_file(p.join("sub/.gitattributes")).unwrap();
    fs::create_dir(p.join("sub/.gitattributes")).unwrap();
    let blobs = discover(p);
    blobs.enter_dir(&p.join("sub"), Path::new("sub"));
    assert!(!served(&blobs, p, "a.txt"));
    fs::remove_dir(p.join("sub/.gitattributes")).unwrap();

    // Harmless untracked attributes change nothing.
    fs::write(p.join("sub/.gitattributes"), "*.txt diff=text\n").unwrap();
    let blobs = discover(p);
    blobs.enter_dir(&p.join("sub"), Path::new("sub"));
    assert_served(&blobs, p, "sub/b.txt");
}

#[test]
fn untracked_attributes_in_the_scan_root_disable_reads() {
    let d = packed_repo(&["a.txt", "sub/b.txt"]);
    let p = d.path();
    let sub = p.join("sub");

    // In the work tree root, scanned as a whole.
    fs::write(p.join(".gitattributes"), "* filter=x\n").unwrap();
    assert!(try_discover(p).is_none());
    fs::remove_file(p.join(".gitattributes")).unwrap();

    // In a subdirectory that is the scan root.
    fs::write(sub.join(".gitattributes"), "* ident\n").unwrap();
    assert!(try_discover(&sub).is_none());
    // From the work tree root, the walk reports it later.
    let blobs = discover(p);
    blobs.enter_dir(&sub, Path::new("sub"));
    assert!(!served(&blobs, p, "sub/b.txt"));

    fs::write(sub.join(".gitattributes"), "*.txt diff\n").unwrap();
    assert_served(&discover(&sub), &sub, "b.txt");
}

#[test]
fn tracked_attributes_that_git_reads_from_the_index_disable_reads() {
    let fresh = || {
        let d = repo();
        write(d.path(), "a.txt", "one\n");
        write(d.path(), ".gitattributes", "*.dat filter=x\n");
        d
    };

    // Sparse checkout: the file is gone, Git reads the index version.
    let d = fresh();
    let p = d.path();
    commit(p);
    pack(p);
    git(p, &["update-index", "--skip-worktree", ".gitattributes"]);
    fs::remove_file(p.join(".gitattributes")).unwrap();
    assert!(try_discover(p).is_none());

    // Harmless file, but the index version is not looked at for these flags.
    for flag in ["--skip-worktree", "--assume-unchanged"] {
        let d = fresh();
        let p = d.path();
        fs::write(p.join(".gitattributes"), "*.dat -diff\n").unwrap();
        age(p, ".gitattributes");
        commit(p);
        pack(p);
        assert_served(&discover(p), p, "a.txt");
        git(p, &["update-index", flag, ".gitattributes"]);
        assert!(try_discover(p).is_none(), "{flag}");
    }

    // Intent to add: the index has no content yet.
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    write(p, ".gitattributes", "*.dat -diff\n");
    git(p, &["add", "-N", ".gitattributes"]);
    assert!(try_discover(p).is_none());

    // A symlink: Git does not follow it in the work tree.
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    write(p, "real.attributes", "*.dat -diff\n");
    std::os::unix::fs::symlink("real.attributes", p.join(".gitattributes")).unwrap();
    commit(p);
    pack(p);
    assert!(try_discover(p).is_none());
}

#[test]
fn user_attributes_follow_git_lookup() {
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    let home = tempfile::tempdir().unwrap();
    let xdg = tempfile::tempdir().unwrap();
    write(home.path(), ".config/git/attributes", "*.dat filter=lfs\n");
    let host = |home: Option<&OsStr>, xdg: Option<&OsStr>| Host {
        home: home.map(Into::into),
        xdg_config_home: xdg.map(Into::into),
        ..Host::isolated()
    };
    let discover = |host: Host| WorktreeBlobs::discover_with(p, LIMIT, &host);
    let home = Some(home.path().as_os_str());

    // `$HOME/.config/git/attributes` when `XDG_CONFIG_HOME` is unset or empty.
    assert!(discover(host(home, None)).is_none());
    assert!(discover(host(home, Some(OsStr::new("")))).is_none());
    // A set `XDG_CONFIG_HOME` replaces it.
    let xdg_set = Some(xdg.path().as_os_str());
    assert_served(&discover(host(home, xdg_set)).unwrap(), p, "a.txt");
    write(xdg.path(), "git/attributes", "* ident\n");
    assert!(discover(host(None, xdg_set)).is_none());

    // Git and `gix` disagree on an empty `HOME`.
    assert!(discover(host(Some(OsStr::new("")), None)).is_none());
    // Configuration or attributes from the environment are not evaluated.
    let overridden = Host {
        env_overrides: true,
        ..Host::isolated()
    };
    assert!(discover(overridden).is_none());
}

#[test]
fn configured_attribute_files_are_vetted() {
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    let home = tempfile::tempdir().unwrap();
    let at_home = Host {
        home: Some(home.path().into()),
        ..Host::isolated()
    };
    let set = |value: &str| git(p, &["config", "core.attributesFile", value]);

    // Relative: Git resolves it against the top of the work tree.
    set("team.attributes");
    write(p, "team.attributes", "*.x filter=x\n");
    assert!(try_discover(p).is_none());
    fs::write(p.join("team.attributes"), "*.x -diff\n").unwrap();
    assert_served(&discover(p), p, "a.txt");
    fs::remove_file(p.join("team.attributes")).unwrap();
    assert_served(&discover(p), p, "a.txt");

    // Absolute.
    let outside = home.path().join("abs.attributes");
    set(outside.to_str().unwrap());
    fs::write(&outside, "* working-tree-encoding=UTF-16\n").unwrap();
    assert!(try_discover(p).is_none());

    // In the home directory, which a missing `HOME` cannot resolve.
    set("~/home.attributes");
    assert_served(
        &WorktreeBlobs::discover_with(p, LIMIT, &at_home).unwrap(),
        p,
        "a.txt",
    );
    fs::write(home.path().join("home.attributes"), "* ident\n").unwrap();
    assert!(WorktreeBlobs::discover_with(p, LIMIT, &at_home).is_none());
    assert!(try_discover(p).is_none());
    git(p, &["config", "--unset", "core.attributesFile"]);
    assert_served(&discover(p), p, "a.txt");

    // Attributes read from a tree.
    git(p, &["config", "attr.tree", "HEAD"]);
    assert!(try_discover(p).is_none());
}

#[test]
fn file_permissions_must_cover_those_of_the_index() {
    let d = repo();
    let p = d.path();
    let names = ["public.txt", "group.txt", "private.txt"];
    for (name, mode) in names.iter().zip([0o644, 0o640, 0o600]) {
        write(p, name, format!("{name}\n"));
        chmod(&p.join(name), mode);
    }
    commit(p);
    pack(p);
    let index = p.join(".git/index");
    let check = |index_mode, want: [bool; 3]| {
        chmod(&index, index_mode);
        let blobs = discover(p);
        for (name, want) in names.iter().zip(want) {
            assert_eq!(
                served(&blobs, p, name),
                want,
                "{name} with index {index_mode:o}"
            );
        }
    };
    // umask 0022: only a world-readable file is readable whoever this process is.
    check(0o644, [true, false, false]);
    // umask 0027: this process is the owner or in the group.
    check(0o640, [true, true, false]);
    // umask 0077: this process is the owner.
    check(0o600, [true, true, true]);
}

#[test]
fn line_ending_conversion_is_caught_by_size() {
    let d = repo();
    let p = d.path();
    write(p, ".gitattributes", "*.txt text eol=crlf\n");
    write(p, "lines.txt", "one\ntwo\n");
    write(p, "bare.txt", "no line ending");
    commit(p);
    // Check out again: Git writes CRLF line endings.
    fs::remove_file(p.join("lines.txt")).unwrap();
    fs::remove_file(p.join("bare.txt")).unwrap();
    git(p, &["checkout", "--", "."]);
    assert_eq!(fs::read(p.join("lines.txt")).unwrap(), b"one\r\ntwo\r\n");
    for name in ["lines.txt", "bare.txt"] {
        age(p, name);
    }
    git(p, &["update-index", "--refresh"]);
    pack(p);

    let blobs = discover(p);
    // The blob holds LF line endings, the file CRLF.
    assert!(!served(&blobs, p, "lines.txt"));
    assert_served(&blobs, p, "bare.txt");
}

#[test]
fn unsupported_layouts_yield_nothing() {
    // Not a repository.
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("a.txt"), "one\n").unwrap();
    assert!(try_discover(d.path()).is_none());

    // A split index keeps most entries in a second file. The entries that stay in the
    // main file must not be served alone.
    let d = repo();
    let p = d.path();
    for i in 0..10 {
        write(p, &format!("a{i}.txt"), format!("{i}\n"));
    }
    commit(p);
    pack(p);
    assert_served(&discover(p), p, "a0.txt");
    git(p, &["update-index", "--split-index"]);
    write(p, "new.txt", "new\n");
    commit(p);
    pack(p);
    assert!(try_discover(p).is_none());
}

#[test]
fn discover_reads_the_process_environment() {
    let d = packed_repo(&["a.txt"]);
    let p = d.path();
    // The Git configuration of this machine may disable reads. What is served is exact.
    if let Some(blobs) = WorktreeBlobs::discover(p, LIMIT) {
        assert_served(&blobs, p, "a.txt");
    }
}

#[test]
fn tilde_double_slash_attributes_file_is_vetted() {
    let d = packed_repo(&["a.rs"]);
    let p = d.path();
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join("evil.attrs"), "*.rs filter=rot13\n").unwrap();
    git(p, &["config", "core.attributesFile", "~//evil.attrs"]);
    let host = Host {
        home: Some(home.path().as_os_str().to_os_string()),
        ..Host::isolated()
    };
    assert!(
        WorktreeBlobs::discover_with(p, LIMIT, &host).is_none(),
        "~//evil.attrs must resolve under $HOME, not /evil.attrs"
    );
}

#[test]
fn relative_home_and_xdg_config_home_disable_reads() {
    let d = packed_repo(&["a.rs"]);
    let rel_xdg = Host {
        xdg_config_home: Some("relative-xdg".into()),
        ..Host::isolated()
    };
    assert!(WorktreeBlobs::discover_with(d.path(), LIMIT, &rel_xdg).is_none());
    let rel_home = Host {
        home: Some("relative-home".into()),
        ..Host::isolated()
    };
    assert!(WorktreeBlobs::discover_with(d.path(), LIMIT, &rel_home).is_none());
}

#[test]
fn non_files_ref_storage_disables_reads() {
    let d = packed_repo(&["a.rs"]);
    let p = d.path();
    assert_served(&discover(p), p, "a.rs");
    git(p, &["config", "extensions.refStorage", "reftable"]);
    assert!(try_discover(p).is_none());
}

#[test]
fn replace_refs_disable_reads() {
    let d = repo();
    let p = d.path();
    write(p, "a.txt", "aaaa\n");
    write(p, "b.txt", "bbbb\n");
    commit(p);
    pack(p);
    assert_served(&discover(p), p, "a.txt");

    let rev_parse = |spec: &str| {
        let out = Command::new("git")
            .args(["rev-parse", spec])
            .current_dir(p)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let a_oid = rev_parse("HEAD:a.txt");
    let b_oid = rev_parse("HEAD:b.txt");
    git(p, &["replace", &a_oid, &b_oid]);
    assert!(try_discover(p).is_none());
}

#[test]
fn max_packs_caps_opened_pack_descriptors() {
    let d = repo();
    let p = d.path();
    write(p, "a.txt", "one\n");
    commit(p);
    git(p, &["repack", "-d", "-q"]);
    write(p, "b.txt", "two\n");
    commit(p);
    git(p, &["repack", "-d", "-q"]);
    for f in ["a.txt", "b.txt"] {
        age(p, f);
    }
    git(p, &["update-index", "--refresh"]);

    let host = Host::isolated();
    assert!(WorktreeBlobs::discover_with_budget_host(p, LIMIT, 0, &host).is_none());
    let capped = WorktreeBlobs::discover_with_budget_host(p, LIMIT, 1, &host)
        .expect("should serve at least one pack under isolated host");
    assert_eq!(capped.pack_count(), 1);
    let full = WorktreeBlobs::discover_with_budget_host(p, LIMIT, 8, &host)
        .expect("should serve both packs under isolated host");
    assert_eq!(full.pack_count(), 2);
}

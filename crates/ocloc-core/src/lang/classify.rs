//! File role classification: vendored, generated, minified, test, docs, config, source.

use std::ffi::OsStr;
use std::path::{Component, Path};
use std::sync::LazyLock;

use memchr::memmem;

use super::{Category, Registry};
use crate::{FileClass, LangId};

const MARKER_WINDOW: usize = 2048;
/// Only the first lines of a file are inspected for a generation notice.
const MARKER_LINES: usize = 10;

/// Inherited directory-level classification signals accumulated while walking a tree.
///
/// Updating this once per directory avoids re-splitting ancestor path components for
/// every file inside that directory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirClassFlags {
    bits: u8,
}

impl DirClassFlags {
    const VENDORED: u8 = 1 << 0;
    const TEST: u8 = 1 << 1;
    const DOCS: u8 = 1 << 2;

    /// Returns updated flags after descending into a child directory named `name`.
    #[inline]
    pub fn enter_dir(self, name: &OsStr) -> Self {
        self.enter_dir_bytes(name.as_encoded_bytes())
    }

    /// Whether a directory named `name` marks everything below it as vendored.
    #[inline]
    pub fn is_vendored_dir_name(name: &OsStr) -> bool {
        Self::is_vendored_dir_bytes(name.as_encoded_bytes())
    }

    /// Whether a directory with raw name bytes `name` marks everything below it as
    /// vendored. This is the one list that both classification and `--skip-vendored`
    /// pruning use.
    #[inline]
    pub fn is_vendored_dir_bytes(name: &[u8]) -> bool {
        matches!(
            name,
            b"vendor"
                | b"vendors"
                | b"node_modules"
                | b"third_party"
                | b"third-party"
                | b"thirdparty"
                | b"Pods"
                | b"Carthage"
                | b"bower_components"
                | b"jspm_packages"
                | b"Godeps"
                | b"site-packages"
                | b"__pypackages__"
                | b".venv"
                | b"venv"
                | b".yarn"
                | b"external"
                | b"deps"
        )
    }

    /// Returns updated flags after descending into a child directory with raw bytes `name`.
    #[inline]
    pub fn enter_dir_bytes(self, name: &[u8]) -> Self {
        if Self::is_vendored_dir_bytes(name) {
            return Self {
                bits: self.bits | Self::VENDORED,
            };
        }
        let bit = match name {
            b"test" | b"tests" | b"__tests__" | b"spec" | b"specs" | b"testdata" | b"test_data"
            | b"__mocks__" | b"e2e" | b"testing" => Self::TEST,
            b"doc" | b"docs" | b"documentation" => Self::DOCS,
            _ => 0,
        };
        Self {
            bits: self.bits | bit,
        }
    }

    /// Raw bitmask representation (3 bits: vendored, test, docs).
    #[inline]
    pub const fn bits(self) -> u8 {
        self.bits
    }

    #[inline]
    pub const fn is_vendored(self) -> bool {
        self.bits & Self::VENDORED != 0
    }

    #[inline]
    pub const fn is_test(self) -> bool {
        self.bits & Self::TEST != 0
    }

    #[inline]
    pub const fn is_docs(self) -> bool {
        self.bits & Self::DOCS != 0
    }
}

#[inline]
fn is_lockfile(lname: &[u8]) -> bool {
    matches!(
        lname,
        b"cargo.lock"
            | b"package-lock.json"
            | b"npm-shrinkwrap.json"
            | b"pnpm-lock.yaml"
            | b"yarn.lock"
            | b"bun.lock"
            | b"bun.lockb"
            | b"deno.lock"
            | b"go.sum"
            | b"poetry.lock"
            | b"pipfile.lock"
            | b"pdm.lock"
            | b"uv.lock"
            | b"composer.lock"
            | b"gemfile.lock"
            | b"podfile.lock"
            | b"mix.lock"
            | b"pubspec.lock"
            | b"flake.lock"
            | b"packages.lock.json"
            | b"gradle.lockfile"
            | b"package.resolved"
            | b"conan.lock"
            | b".terraform.lock.hcl"
            | b"manifest.toml"
    )
}

#[inline]
fn is_generated_suffix(lname: &[u8]) -> bool {
    let Some(&last) = lname.last() else {
        return false;
    };
    match last {
        b'o' => {
            lname.ends_with(b".pb.go")
                || lname.ends_with(b"_generated.go")
                || lname.ends_with(b".gen.go")
        }
        b'h' => lname.ends_with(b".pb.h"),
        b'c' => lname.ends_with(b".pb.cc"),
        b't' => {
            lname.ends_with(b".pb.swift")
                || lname.ends_with(b".g.dart")
                || lname.ends_with(b".freezed.dart")
        }
        b's' => {
            lname.ends_with(b".pb.rs")
                || lname.ends_with(b"_generated.rs")
                || lname.ends_with(b"_pb.js")
                || lname.ends_with(b"_pb.d.ts")
                || lname.ends_with(b"_grpc_pb.js")
                || lname.ends_with(b".g.cs")
                || lname.ends_with(b".designer.cs")
        }
        b'y' => lname.ends_with(b"_pb2.py") || lname.ends_with(b"_pb2_grpc.py"),
        b'i' => lname.ends_with(b"_pb2.pyi"),
        _ => false,
    }
}

static FIND_GENERATED: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"generated"));
static FIND_DO_NOT_EDIT: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"do not edit"));
/// Minified-content heuristic over the first 16 KiB of a file.
#[derive(Debug, Default, Clone, Copy)]
pub struct MinifyStats {
    bytes: usize,
    newlines: usize,
    partial_line: bool,
}

impl MinifyStats {
    pub(crate) const WINDOW: usize = 16 * 1024;
    const AVG_LINE: usize = 255;
    const MIN_FILE: u64 = 256;

    /// Tests a sample of text for minification. `total_bytes` is the file size used
    /// for the minimum-size check. Only the first 16 KiB of `data` are inspected.
    pub fn is_minified_slice(data: &[u8], total_bytes: u64) -> bool {
        Self::is_minified_with_lines(data, total_bytes, None)
    }

    /// Like [`Self::is_minified_slice`], using a known physical line count when
    /// the sample fits in the window. Count one line per LF plus any unterminated
    /// final line. Pass `None` when the count is unavailable.
    pub fn is_minified_with_lines(
        data: &[u8],
        total_bytes: u64,
        known_lines: Option<usize>,
    ) -> bool {
        if total_bytes < Self::MIN_FILE || data.is_empty() {
            return false;
        }
        if data.len() <= Self::WINDOW
            && let Some(lines) = known_lines
        {
            return data.len() / lines.max(1) >= Self::AVG_LINE;
        }

        let mut stats = Self::default();
        stats.feed(data);
        stats.is_minified(total_bytes)
    }

    /// Feeds bytes until `WINDOW` bytes were seen; later calls are no-ops.
    pub(crate) fn feed(&mut self, data: &[u8]) {
        let take = Self::WINDOW.saturating_sub(self.bytes).min(data.len());
        let data = &data[..take];
        if let Some(&last) = data.last() {
            self.bytes += take;
            self.newlines += memchr::memchr_iter(b'\n', data).count();
            self.partial_line = last != b'\n';
        }
    }

    pub(crate) fn is_minified(self, total_bytes: u64) -> bool {
        // The old long-line rule (over 4096 bytes in at most five lines) always
        // meets the average-length threshold, regardless of whitespace.
        let lines = self.newlines + usize::from(self.partial_line);
        total_bytes >= Self::MIN_FILE && self.bytes / lines.max(1) >= Self::AVG_LINE
    }
}

/// Whether minification heuristics apply (prose and tabular data legitimately have long lines).
pub(crate) fn minify_applies(cat: Option<Category>) -> bool {
    !matches!(cat, Some(Category::Prose | Category::Data))
}

/// Default class for a language when no path signal applies.
pub(crate) fn class_for_category(cat: Option<Category>) -> FileClass {
    match cat {
        Some(Category::Prose) => FileClass::Docs,
        Some(Category::Config) => FileClass::Config,
        _ => FileClass::Source,
    }
}

impl Registry {
    /// Classifies a file. `path` should be relative to the scan root so that directories
    /// above the root (e.g. `/home/me/test/`) do not leak into the decision.
    ///
    /// Precedence: `gitattr_hint`, vendored, generated, minified, test, docs, config, source.
    pub fn classify_file(
        &self,
        path: &Path,
        sample: &[u8],
        lang: Option<LangId>,
        gitattr_hint: Option<FileClass>,
    ) -> FileClass {
        if let Some(hint) = gitattr_hint {
            return hint;
        }
        let mut dir_flags = DirClassFlags::default();
        if let Some(parent) = path.parent() {
            for c in parent.components() {
                if let Component::Normal(s) = c {
                    dir_flags = dir_flags.enter_dir(s);
                }
            }
        }
        let name = path.file_name().unwrap_or(OsStr::new(""));
        self.classify_with_dir_flags(name, dir_flags, sample, lang, true)
    }

    /// Classifies a file using precomputed ancestor directory flags.
    ///
    /// When `check_minified_content` is `false`, content-based minification is deferred to
    /// the scanner's single-pass `FileReport::is_minified` flag (avoiding a second scan).
    pub fn classify_with_dir_flags(
        &self,
        file_name: &OsStr,
        dir_flags: DirClassFlags,
        sample: &[u8],
        lang: Option<LangId>,
        check_minified_content: bool,
    ) -> FileClass {
        if dir_flags.is_vendored() {
            return FileClass::Vendored;
        }
        let name = file_name.as_encoded_bytes();
        let mut lower = [0u8; 128];
        let lname: &[u8] = match lower.get_mut(..name.len()) {
            Some(dst) => {
                for (d, s) in dst.iter_mut().zip(name) {
                    *d = s.to_ascii_lowercase();
                }
                dst
            }
            None => b"",
        };
        let cat = lang.and_then(|l| self.category(l));

        if is_generated(lname, sample) {
            return FileClass::Generated;
        }
        if has_dot_segment(lname, b"min")
            || (check_minified_content
                && minify_applies(cat)
                && MinifyStats::is_minified_slice(sample, sample.len() as u64))
        {
            return FileClass::Minified;
        }
        if dir_flags.is_test() || is_test_name(name, lname) {
            return FileClass::Test;
        }
        if cat == Some(Category::Prose) || dir_flags.is_docs() {
            return FileClass::Docs;
        }
        class_for_category(cat)
    }
}

/// Checks whether `hay` contains `.<seg>.` without constructing a `memmem::Finder`.
#[inline]
fn has_dot_segment(hay: &[u8], seg: &[u8]) -> bool {
    let need = seg.len() + 2;
    if hay.len() < need {
        return false;
    }
    let mut pos = 0;
    while let Some(off) = memchr::memchr(b'.', &hay[pos..]) {
        let i = pos + off;
        let rest = &hay[i + 1..];
        if rest.len() > seg.len() && rest.starts_with(seg) && rest[seg.len()] == b'.' {
            return true;
        }
        pos = i + 1;
    }
    false
}

#[inline]
fn is_comment_header_line(l: &[u8]) -> bool {
    match l.first() {
        Some(b'/') => matches!(l.get(1), Some(b'/' | b'*')),
        Some(b'#' | b'*' | b';') => true,
        Some(b'-') => l.get(1) == Some(&b'-'),
        Some(b'<') => l.starts_with(b"<!--"),
        Some(b'@') => l.starts_with(b"@generated"),
        _ => false,
    }
}

/// Stack-allocated ASCII lowercase check for generation notices.
fn line_has_generated_marker(line: &[u8]) -> bool {
    fn check<const N: usize>(line: &[u8]) -> bool {
        let mut buf = [0u8; N];
        let lower = &mut buf[..line.len()];
        lower.copy_from_slice(line);
        lower.make_ascii_lowercase();

        // All notices except "do not edit" contain "generated". Check adjacent
        // bytes at each hit to avoid making another pass for each full notice.
        let generated = &*FIND_GENERATED;
        generated.find_iter(lower).any(|at| {
            let before = &lower[..at];
            let after = &lower[at + generated.needle().len()..];
            before.ends_with(b"@")
                || before.ends_with(b"automatically ")
                || before.ends_with(b"this file is ")
                || after.starts_with(b" by ")
                || (before.ends_with(b"code ") && after.starts_with(b" by"))
                || (before.ends_with(b"auto-") && after.starts_with(b" file"))
        }) || FIND_DO_NOT_EDIT.find(lower).is_some()
    }

    match line.len() {
        0..=9 => false,
        10..=256 => check::<256>(line),
        _ => check::<MARKER_WINDOW>(line),
    }
}

fn is_generated(lname: &[u8], sample: &[u8]) -> bool {
    if is_lockfile(lname) || is_generated_suffix(lname) || has_dot_segment(lname, b"generated") {
        return true;
    }
    let head = &sample[..sample.len().min(MARKER_WINDOW)];
    let mut start = 0usize;
    let mut line_count = 0usize;
    while line_count < MARKER_LINES && start <= head.len() {
        let end = match memchr::memchr(b'\n', &head[start..]) {
            Some(off) => start + off,
            None => head.len(),
        };
        let line = head[start..end].trim_ascii_start();
        if is_comment_header_line(line) && line_has_generated_marker(line) {
            return true;
        }
        if end == head.len() {
            break;
        }
        start = end + 1;
        line_count += 1;
    }
    false
}

fn is_test_name(name: &[u8], lname: &[u8]) -> bool {
    let stem = |n: &[u8]| -> usize { memchr::memrchr(b'.', n).unwrap_or(n.len()) };
    let lstem = &lname[..stem(lname)];
    let cstem = &name[..stem(name)];
    lstem.ends_with(b"_test")
        || lstem.ends_with(b"_spec")
        || lstem.ends_with(b"_tests")
        || (lstem.starts_with(b"test_") && lname.ends_with(b".py"))
        || has_dot_segment(lname, b"spec")
        || has_dot_segment(lname, b"test")
        // JVM / .NET / Swift conventions: FooTest.java, FooTests.cs
        || ((cstem.ends_with(b"Test") || cstem.ends_with(b"Tests")) && cstem.len() > 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::langs::*;

    fn class(path: &str, sample: &str, lang: Option<LangId>) -> FileClass {
        crate::classify_file(Path::new(path), sample.as_bytes(), lang, None)
    }

    #[test]
    fn vendored_paths() {
        for p in [
            "vendor/github.com/x/y.go",
            "web/node_modules/react/index.js",
            "third_party/zlib/inflate.c",
            "ios/Pods/AFNetworking/a.m",
        ] {
            assert_eq!(class(p, "x", Some(GO)), FileClass::Vendored, "{p}");
        }
        assert_eq!(class("src/vendor.rs", "x", Some(RUST)), FileClass::Source);
    }

    #[test]
    fn generated_files() {
        for p in [
            "Cargo.lock",
            "package-lock.json",
            "web/pnpm-lock.yaml",
            "yarn.lock",
            "go.sum",
            "poetry.lock",
            "api/x.pb.go",
            "x_pb2.py",
            "lib/m.g.dart",
            "a/Foo.generated.ts",
        ] {
            assert_eq!(class(p, "x", None), FileClass::Generated, "{p}");
        }
        for header in [
            "// Code generated by protoc-gen-go. DO NOT EDIT.\n",
            "/* @generated */\n",
            "# AUTO-GENERATED FILE\n",
        ] {
            assert_eq!(class("src/a.go", header, Some(GO)), FileClass::Generated);
        }
        let late = format!("{}// DO NOT EDIT\n", "x\n".repeat(2000));
        assert_eq!(class("src/a.go", &late, Some(GO)), FileClass::Source);
        // Past the first 10 lines, or outside a comment line: not a generation notice.
        let line_11 = format!("{}// Code generated by x. DO NOT EDIT.\n", "x\n".repeat(10));
        assert_eq!(class("src/a.go", &line_11, Some(GO)), FileClass::Source);
        let in_code = "let m = \"DO NOT EDIT\";\n";
        assert_eq!(class("src/a.rs", in_code, Some(RUST)), FileClass::Source);
        let doc = "/// Uses an auto-generated help writer.\nfn f() {}\n";
        assert_eq!(class("src/a.rs", doc, Some(RUST)), FileClass::Source);
    }

    #[test]
    fn own_source_is_not_generated() {
        let own = include_str!("classify.rs");
        assert_eq!(
            class("crates/ocloc-core/src/lang/classify.rs", own, Some(RUST)),
            FileClass::Source
        );
    }

    #[test]
    fn minified_files() {
        let one_line = format!("var a=1;{}", "b=a+1;".repeat(100));
        assert_eq!(
            class("a.js", &one_line, Some(JAVASCRIPT)),
            FileClass::Minified
        );
        assert_eq!(
            class("dist/app.min.js", "x", Some(JAVASCRIPT)),
            FileClass::Minified
        );
        assert_eq!(
            class("a.js", "var a = 1;", Some(JAVASCRIPT)),
            FileClass::Source
        );
        let normal = "let x = 1;\n".repeat(100);
        assert_eq!(class("a.js", &normal, Some(JAVASCRIPT)), FileClass::Source);
        let prose = "word ".repeat(200);
        assert_eq!(class("README.md", &prose, Some(MARKDOWN)), FileClass::Docs);
        // One long dense line among short ones is an embedded blob, not minification.
        let mixed = format!("{}\n{}\n", "x".repeat(5000), "y\n".repeat(400));
        assert_eq!(class("a.js", &mixed, Some(JAVASCRIPT)), FileClass::Source);
        let blob = format!(
            "{}DATA = \"{}\"\n{}",
            "import os\n".repeat(10),
            "QUJD".repeat(1100),
            "x = os.getcwd()\n".repeat(9)
        );
        assert_eq!(blob.lines().count(), 20);
        assert!(blob.lines().any(|l| l.len() > 4096));
        assert_eq!(class("a.py", &blob, Some(PYTHON)), FileClass::Source);
        // A few long dense lines still are.
        let few = format!("{}\n{}\n", "x".repeat(5000), "y;".repeat(100));
        assert_eq!(class("a.js", &few, Some(JAVASCRIPT)), FileClass::Minified);
    }

    #[test]
    fn test_files() {
        for p in [
            "tests/integration.rs",
            "pkg/foo_test.go",
            "src/foo_test.rs",
            "test_foo.py",
            "src/__tests__/a.js",
            "src/a.spec.ts",
            "src/a.test.tsx",
            "spec/a_spec.rb",
            "src/FooTest.java",
            "FooTests.cs",
        ] {
            assert_eq!(class(p, "x", None), FileClass::Test, "{p}");
        }
        assert_eq!(class("src/latest.rs", "x", Some(RUST)), FileClass::Source);
        assert_eq!(
            class("src/contest.py", "x", Some(PYTHON)),
            FileClass::Source
        );
    }

    #[test]
    fn docs_config_source() {
        assert_eq!(class("README.md", "# x", Some(MARKDOWN)), FileClass::Docs);
        assert_eq!(
            class("docs/guide.rst", "x", Some(RESTRUCTUREDTEXT)),
            FileClass::Docs
        );
        assert_eq!(class("docs/conf.py", "x", Some(PYTHON)), FileClass::Docs);
        assert_eq!(class("ci.yml", "a: 1", Some(YAML)), FileClass::Config);
        assert_eq!(class("Cargo.toml", "a = 1", Some(TOML)), FileClass::Config);
        assert_eq!(
            class("Dockerfile", "FROM x", Some(DOCKERFILE)),
            FileClass::Config
        );
        assert_eq!(class("Makefile", "all:", Some(MAKE)), FileClass::Config);
        assert_eq!(
            class("src/main.rs", "fn main() {}", Some(RUST)),
            FileClass::Source
        );
    }

    #[test]
    fn gitattr_hint_wins() {
        let c = crate::classify_file(
            Path::new("vendor/x.rs"),
            b"",
            Some(RUST),
            Some(FileClass::Source),
        );
        assert_eq!(c, FileClass::Source);
    }

    #[test]
    fn minify_slice_and_streaming_feed_agree() {
        let cases: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"short\n".to_vec(),
            format!("var a=1;{}", "b=a+1;".repeat(100)).into_bytes(),
            "let x = 1;\n".repeat(100).into_bytes(),
            format!("{}\n{}\n", "x".repeat(5000), "y\n".repeat(400)).into_bytes(),
            format!("{}\n{}\n", "x".repeat(5000), "y;".repeat(100)).into_bytes(),
            format!("{}\n", "x ".repeat(3000)).into_bytes(),
            "a".repeat(20_000).into_bytes(),
        ];
        for data in cases {
            let slice_res = MinifyStats::is_minified_slice(&data, data.len() as u64);
            let physical_lines = if data.is_empty() {
                0
            } else {
                memchr::memchr_iter(b'\n', &data).count() + usize::from(!data.ends_with(b"\n"))
            };
            assert_eq!(
                MinifyStats::is_minified_with_lines(&data, data.len() as u64, Some(physical_lines)),
                slice_res,
                "is_minified_with_lines mismatch for len={} lines={physical_lines}",
                data.len()
            );
            for chunk_size in [1, 7, 64, 513, 4096, 32768] {
                let mut st = MinifyStats::default();
                for ch in data.chunks(chunk_size) {
                    st.feed(ch);
                }
                assert_eq!(
                    st.is_minified(data.len() as u64),
                    slice_res,
                    "len={} chunk={chunk_size}",
                    data.len()
                );
            }
        }
    }

    #[test]
    fn vendored_dir_names() {
        for name in [
            "vendor",
            "node_modules",
            "third_party",
            "Pods",
            ".venv",
            ".yarn",
            "site-packages",
        ] {
            assert!(
                DirClassFlags::is_vendored_dir_name(OsStr::new(name)),
                "{name}"
            );
            assert!(
                DirClassFlags::default()
                    .enter_dir(OsStr::new(name))
                    .is_vendored(),
                "{name}"
            );
        }
        // Exact, case-sensitive names only: no prefixes, suffixes, or other cases.
        for name in [
            "",
            "Vendor",
            "VENDOR",
            "pods",
            "vendor.rs",
            "my_vendor",
            "node_modules2",
            "src",
            "tests",
            "docs",
        ] {
            assert!(
                !DirClassFlags::is_vendored_dir_name(OsStr::new(name)),
                "{name}"
            );
            assert!(
                !DirClassFlags::default()
                    .enter_dir(OsStr::new(name))
                    .is_vendored(),
                "{name}"
            );
        }
    }

    #[test]
    fn dir_class_flags_match_classify_file() {
        let reg = Registry::builtin();
        for path_str in [
            "vendor/pkg/tests/a.go",
            "docs/tests/a.py",
            "tests/docs/a.py",
            "src/a_test.rs",
            "docs/guide.py",
            "src/main.rs",
        ] {
            let p = Path::new(path_str);
            let mut flags = DirClassFlags::default();
            if let Some(parent) = p.parent() {
                for c in parent.components() {
                    if let Component::Normal(s) = c {
                        flags = flags.enter_dir(s);
                    }
                }
            }
            let got = reg.classify_with_dir_flags(
                p.file_name().unwrap(),
                flags,
                b"x = 1\n",
                Some(PYTHON),
                true,
            );
            let want = reg.classify_file(p, b"x = 1\n", Some(PYTHON), None);
            assert_eq!(got, want, "{path_str}");
        }
    }
}

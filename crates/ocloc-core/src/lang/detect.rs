//! Language detection: filename, extension, shebang, modeline, content disambiguation.
//!
//! The path hot path is allocation-free: names are ASCII-lowercased into a stack buffer.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::{LazyLock, OnceLock};

use memchr::memmem;

use super::{ExtHit, Registry, is_compound_tail, langs};
use crate::scanner::simd::CodeMatcher;
use crate::{AmbiguousExt, DetectionResult, LangId, PathDetection, PathProbe};

const NAME_BUF: usize = 64;
const HEAD: usize = 512;

/// ASCII-lowercases `src` into `buf`. Returns `None` if it does not fit or is not UTF-8.
#[inline]
pub(crate) fn lower<'b>(src: &[u8], buf: &'b mut [u8]) -> Option<&'b str> {
    let dst = buf.get_mut(..src.len())?;
    for (d, s) in dst.iter_mut().zip(src) {
        *d = s.to_ascii_lowercase();
    }
    std::str::from_utf8(dst).ok()
}

enum ContentReason<'a> {
    Shebang(&'a str),
    Modeline(Modeline<'a>),
    Xml,
}

struct Modeline<'a> {
    lang: LangId,
    label: &'static str,
    value: &'a [u8],
}

impl Modeline<'_> {
    fn reason(&self) -> String {
        format!(
            "modeline ({}{})",
            self.label,
            String::from_utf8_lossy(self.value)
        )
    }
}

enum PathHit<'k> {
    Filename(LangId),
    Ext(LangId, &'k str),
    Ambiguous(&'static [u16], &'static str),
}

/// Returns `true` if `raw` has a non-empty extension (a `.` after byte 0 and before the last byte).
#[inline]
fn has_nonempty_extension(raw: &[u8]) -> bool {
    match memchr::memrchr(b'.', raw) {
        Some(pos) => pos > 0 && pos + 1 < raw.len(),
        None => false,
    }
}

impl Registry {
    fn path_hit_bytes<'k>(&self, raw: &[u8], buf: &'k mut [u8; NAME_BUF]) -> Option<PathHit<'k>> {
        if raw.is_empty() {
            return None;
        }
        // Names longer than the buffer cannot match a filename entry; keep the tail for
        // extension lookup.
        let fits = raw.len() <= NAME_BUF;
        let tail = &raw[raw.len().saturating_sub(NAME_BUF)..];
        let n = tail.len();
        for (d, s) in buf.iter_mut().zip(tail) {
            *d = s.to_ascii_lowercase();
        }
        let name: &'k [u8] = &buf[..n];
        if fits
            && let Ok(s) = std::str::from_utf8(name)
            && let Some(id) = self.lookup_filename(s)
        {
            return Some(PathHit::Filename(id));
        }

        let last_dot = memchr::memrchr(b'.', name)?;
        // A simple suffix can only lose to an earlier dot if it can end a
        // registered compound extension. Overlays can add arbitrary compounds.
        if let Ok(ext) = std::str::from_utf8(&name[last_dot + 1..])
            && !ext.is_empty()
            && ((!self.has_user_layer() && !is_compound_tail(ext))
                || memchr::memrchr(b'.', &name[..last_dot]).is_none())
        {
            return self.extension_hit(ext);
        }
        self.lookup_ext_from_dots(name)
    }

    /// Longest suffix first: `a.blade.php` tries `blade.php` before `php`.
    fn lookup_ext_from_dots<'k>(&self, name: &'k [u8]) -> Option<PathHit<'k>> {
        for i in memchr::memchr_iter(b'.', name) {
            let Ok(ext) = std::str::from_utf8(&name[i + 1..]) else {
                continue;
            };
            if !ext.is_empty()
                && let Some(hit) = self.extension_hit(ext)
            {
                return Some(hit);
            }
        }
        None
    }

    #[inline]
    fn extension_hit<'k>(&self, ext: &'k str) -> Option<PathHit<'k>> {
        match self.lookup_ext(ext)? {
            ExtHit::One(id) => Some(PathHit::Ext(LangId(id), ext)),
            ExtHit::Ambiguous(cands, key) => Some(PathHit::Ambiguous(cands, key)),
        }
    }

    /// Probes a basename without allocating or inspecting file content.
    ///
    /// Both unresolved variants can still be passed to [`Self::detect_content`].
    pub fn probe_filename(&self, file_name: &OsStr) -> PathProbe {
        let raw = file_name.as_encoded_bytes();
        let mut buf = [0u8; NAME_BUF];
        match self.path_hit_bytes(raw, &mut buf) {
            Some(PathHit::Filename(id) | PathHit::Ext(id, _)) => PathProbe::Matched(id),
            Some(PathHit::Ambiguous(cands, ext)) => PathProbe::Ambiguous(AmbiguousExt {
                default: LangId(cands[0]),
                ext,
            }),
            None => {
                if has_nonempty_extension(raw) {
                    PathProbe::UnknownExtension
                } else {
                    PathProbe::Extensionless
                }
            }
        }
    }

    /// Fast path-only probe distinguishing extensionless files from unknown extensions.
    pub fn probe_path(&self, path: &Path) -> PathProbe {
        match path.file_name() {
            Some(name) => self.probe_filename(name),
            None => PathProbe::Extensionless,
        }
    }

    /// Path-only detection (no I/O).
    pub fn detect_path(&self, path: &Path) -> PathDetection {
        let mut buf = [0; NAME_BUF];
        match self.path_hit_bytes(file_name_bytes(path), &mut buf) {
            Some(PathHit::Filename(id) | PathHit::Ext(id, _)) => PathDetection::Matched(id),
            Some(PathHit::Ambiguous(..)) => PathDetection::Ambiguous,
            None => PathDetection::Unknown,
        }
    }

    /// Resolves an ambiguous extension from an already-loaded sample without allocating.
    pub fn detect_ambiguous(&self, amb: AmbiguousExt, sample: &[u8]) -> LangId {
        let sample = strip_bom(sample);
        self.modeline(sample)
            .map(|hit| hit.lang)
            .or_else(|| disambiguate(amb.ext, sample))
            .unwrap_or(amb.default)
    }

    /// Detects shebangs, modelines and XML prologs without allocating.
    ///
    /// Use for both extensionless files and files with unknown extensions.
    pub fn detect_content(&self, sample: &[u8]) -> Option<LangId> {
        self.content_match(strip_bom(sample)).map(|(id, _)| id)
    }

    fn content_match<'a>(&self, sample: &'a [u8]) -> Option<(LangId, ContentReason<'a>)> {
        if sample.starts_with(b"#!")
            && let Some((id, interpreter)) = self.shebang(sample)
        {
            return Some((id, ContentReason::Shebang(interpreter)));
        }
        if let Some(hit) = self.modeline(sample) {
            return Some((hit.lang, ContentReason::Modeline(hit)));
        }
        sample
            .trim_ascii_start()
            .starts_with(b"<?xml")
            .then_some((langs::XML, ContentReason::Xml))
    }

    /// Full detection without constructing a human-readable reason string.
    pub fn detect(&self, path: &Path, sample: &[u8]) -> Option<LangId> {
        let mut buf = [0; NAME_BUF];
        match self.path_hit_bytes(file_name_bytes(path), &mut buf) {
            Some(PathHit::Filename(id) | PathHit::Ext(id, _)) => Some(id),
            Some(PathHit::Ambiguous(cands, ext)) => Some(self.detect_ambiguous(
                AmbiguousExt {
                    default: LangId(cands[0]),
                    ext,
                },
                sample,
            )),
            None => self.detect_content(sample),
        }
    }

    /// Full detection with a human-readable reason (for `ocloc explain`).
    ///
    /// Order: filename, extension (content disambiguation for ambiguous extensions),
    /// then shebang, modeline, and XML prolog for files without a known name.
    pub fn detect_with_reason(&self, path: &Path, sample: &[u8]) -> DetectionResult {
        let sample = strip_bom(sample);
        let mut buf = [0u8; NAME_BUF];
        let found = |id: LangId, reason: String| DetectionResult {
            lang: Some(id),
            reason,
        };
        match self.path_hit_bytes(file_name_bytes(path), &mut buf) {
            Some(PathHit::Filename(id)) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return found(id, format!("filename {name}"));
            }
            Some(PathHit::Ext(id, ext)) => return found(id, format!("extension .{ext}")),
            Some(PathHit::Ambiguous(cands, ext)) => {
                if let Some(hit) = self.modeline(sample) {
                    return found(hit.lang, hit.reason());
                }
                if let Some(id) = disambiguate(ext, sample) {
                    let reason = format!("content disambiguation (.{ext} -> {})", self.name(id));
                    return found(id, reason);
                }
                let id = LangId(cands[0]);
                return found(
                    id,
                    format!("ambiguous extension .{ext} (default {})", self.name(id)),
                );
            }
            None => {}
        }
        let (lang, reason) = match self.content_match(sample) {
            Some((id, reason)) => {
                let reason = match reason {
                    ContentReason::Shebang(interp) => format!("shebang {interp}"),
                    ContentReason::Modeline(hit) => hit.reason(),
                    ContentReason::Xml => "content <?xml".into(),
                };
                (Some(id), reason)
            }
            None => (
                None,
                "no matching filename, extension, shebang, or modeline".into(),
            ),
        };
        DetectionResult { lang, reason }
    }

    /// Parses `#!` lines: `/bin/sh`, `/usr/bin/env [-S] [-i] [-u NAME] [VAR=VAL ...] interp`.
    /// Returns the language and the interpreter as written.
    pub(crate) fn shebang<'s>(&self, sample: &'s [u8]) -> Option<(LangId, &'s str)> {
        let head = &sample[..sample.len().min(HEAD)];
        let rest = head.strip_prefix(b"#!")?;
        let line = &rest[..memchr::memchr(b'\n', rest).unwrap_or(rest.len())];
        let mut tokens = line
            .split(|b| b.is_ascii_whitespace())
            .filter(|t| !t.is_empty());
        let mut interp = basename(tokens.next()?);
        if interp == b"env" {
            interp = loop {
                let t = tokens.next()?;
                if t == b"-u" || t == b"--unset" {
                    tokens.next();
                } else if t.starts_with(b"-") || t.contains(&b'=') {
                    // -S, -i, --, --split-string, VAR=VAL
                } else {
                    break basename(t);
                }
            };
        }
        let written = std::str::from_utf8(interp).ok()?;
        let mut buf = [0u8; NAME_BUF];
        let key = lower(interp, &mut buf)?;
        if let Some(id) = self.lookup_interpreter(key) {
            return Some((id, written));
        }
        // python3.12 -> python, lua5.1 -> lua
        let stripped = key.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
        if stripped.is_empty() || stripped == key {
            return None;
        }
        self.lookup_interpreter(stripped).map(|id| (id, written))
    }

    /// Vim (`vim: set ft=x`, `filetype=x`) and Emacs (`-*- mode: x -*-`, `-*- x -*-`)
    /// modelines in the first or last 512 bytes.
    fn modeline<'a>(&self, sample: &'a [u8]) -> Option<Modeline<'a>> {
        let head = &sample[..sample.len().min(HEAD)];
        self.modeline_part(head).or_else(|| {
            (sample.len() > HEAD)
                .then(|| self.modeline_part(&sample[sample.len() - HEAD..]))
                .flatten()
        })
    }

    fn modeline_part<'a>(&self, part: &'a [u8]) -> Option<Modeline<'a>> {
        self.emacs_modeline(part)
            .or_else(|| self.vim_modeline(part))
    }

    fn emacs_modeline<'a>(&self, s: &'a [u8]) -> Option<Modeline<'a>> {
        let start = FIND_EMACS.find(s)? + 3;
        let len = FIND_EMACS.find(&s[start..])?;
        let body = &s[start..start + len];
        if memchr::memchr(b'\n', body).is_some() {
            return None;
        }
        let value = match FIND_MODE.find(body) {
            Some(i) => {
                let v = &body[i + 5..];
                &v[..memchr::memchr(b';', v).unwrap_or(v.len())]
            }
            None if memchr::memchr(b':', body).is_none() => body,
            None => return None,
        };
        let value = value.trim_ascii();
        let lang = self.modeline_lang(value)?;
        Some(Modeline {
            lang,
            label: "emacs mode ",
            value,
        })
    }

    fn vim_modeline<'a>(&self, s: &'a [u8]) -> Option<Modeline<'a>> {
        // Every supported field needs '='. Reject plain text before visiting colons.
        memchr::memchr(b'=', s)?;
        // Preserve marker priority and use the first valid occurrence at each rank.
        let mut best = None;
        let mut best_rank = 4;
        for colon in memchr::memchr_iter(b':', s) {
            let (rank, before) = match &s[..colon] {
                [before @ .., b'v', b'i', b'm'] => (0, before),
                [before @ .., b'v', b'i'] => (1, before),
                [before @ .., b'e', b'x'] => (2, before),
                [before @ .., b'V', b'i', b'm'] => (3, before),
                _ => continue,
            };
            if rank >= best_rank || before.last().is_some_and(|b| !b.is_ascii_whitespace()) {
                continue;
            }
            let rest = &s[colon + 1..];
            let line = &rest[..memchr::memchr(b'\n', rest).unwrap_or(rest.len())];
            for key in [&*FIND_FILETYPE, &*FIND_FT, &*FIND_SYNTAX, &*FIND_SYN] {
                if let Some(i) = key.find(line) {
                    let v = &line[i + key.needle().len()..];
                    let end = v
                        .iter()
                        .position(|b| b.is_ascii_whitespace() || *b == b':')
                        .unwrap_or(v.len());
                    let value = &v[..end];
                    if let Some(lang) = self.modeline_lang(value) {
                        best = Some(Modeline {
                            lang,
                            label: "vim ft=",
                            value,
                        });
                        if rank == 0 {
                            return best;
                        }
                        best_rank = rank;
                        break;
                    }
                }
            }
        }
        best
    }

    fn modeline_lang(&self, value: &[u8]) -> Option<LangId> {
        let mut buf = [0u8; NAME_BUF];
        let key = lower(value, &mut buf)?;
        let key = key.strip_suffix("-mode").unwrap_or(key);
        let key = match key {
            "shell-script" | "sh" | "shell" => "shell",
            "cperl" => "perl",
            "c++" | "cpp" => "c++",
            "js" | "js2" => "javascript",
            "makefile-gmake" | "makefile" => "make",
            other => other,
        };
        self.lookup_name(key)
            .or_else(|| match self.lookup_ext(key)? {
                ExtHit::One(id) => Some(LangId(id)),
                ExtHit::Ambiguous(c, _) => Some(LangId(c[0])),
            })
    }
}

#[inline]
fn file_name_bytes(path: &Path) -> &[u8] {
    path.file_name().map_or(b"", OsStr::as_encoded_bytes)
}

static FIND_EMACS: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"-*-"));
static FIND_MODE: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"mode:"));
static FIND_FILETYPE: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"filetype="));
static FIND_FT: LazyLock<memmem::Finder<'static>> = LazyLock::new(|| memmem::Finder::new(b"ft="));
static FIND_SYNTAX: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"syntax="));
static FIND_SYN: LazyLock<memmem::Finder<'static>> = LazyLock::new(|| memmem::Finder::new(b"syn="));

fn basename(path: &[u8]) -> &[u8] {
    match memchr::memrchr(b'/', path) {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

pub(crate) fn strip_bom(s: &[u8]) -> &[u8] {
    s.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(s)
}

#[inline]
fn is_line_start_ws(s: &[u8], i: usize) -> bool {
    let mut k = i;
    while k > 0 {
        k -= 1;
        match s[k] {
            b'\n' => return true,
            b' ' | b'\t' => {}
            _ => return false,
        }
    }
    true
}

// ---- Fast single-pass disambiguators for high-volume extensions (.ts, .h) ------------------

/// Qt Linguist `.ts` XML vs TypeScript.
fn disambiguate_ts(s: &[u8]) -> Option<LangId> {
    for i in memchr::memchr_iter(b'<', s) {
        let rest = &s[i + 1..];
        let hit = match rest.first() {
            Some(b'?') => rest.starts_with(b"?xml"),
            Some(b'!') => rest.starts_with(b"!DOCTYPE TS"),
            Some(b'T') => {
                rest.get(1) == Some(&b'S')
                    && matches!(rest.get(2), Some(b'>' | b' ' | b'\t' | b'\n' | b'\r'))
            }
            _ => false,
        };
        if hit && is_line_start_ws(s, i) {
            return Some(langs::XML);
        }
    }
    None
}

fn is_objc_header(s: &[u8]) -> bool {
    for i in memchr::memchr2_iter(b'@', b'#', s) {
        let rest = &s[i..];
        let hit = if rest[0] == b'#' {
            rest.starts_with(b"#import ")
        } else {
            matches!(rest.get(1), Some(b'i' | b'p' | b'e'))
                && (rest.starts_with(b"@interface")
                    || rest.starts_with(b"@implementation")
                    || rest.starts_with(b"@protocol")
                    || rest.starts_with(b"@end")
                    || rest.starts_with(b"@property"))
        };
        if hit && is_line_start_ws(s, i) {
            return true;
        }
    }
    false
}

const CPP_ANCHOR_SET: [bool; 256] = {
    let mut s = [false; 256];
    s[b':' as usize] = true;
    s[b'<' as usize] = true;
    s[b'x' as usize] = true;
    s[b'v' as usize] = true;
    s
};
const CPP_ANCHOR_MATCHER: CodeMatcher = CodeMatcher::new(&CPP_ANCHOR_SET);

static FIND_CPP_NAMESPACE: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"namespace "));
static FIND_CPP_CLASS: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"class "));
static FIND_CPP_NULLPTR: LazyLock<memmem::Finder<'static>> =
    LazyLock::new(|| memmem::Finder::new(b"nullptr"));

fn is_cpp_header(s: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(off) = CPP_ANCHOR_MATCHER.find(&s[pos..], &CPP_ANCHOR_SET) {
        let i = pos + off;
        let hit = match s[i] {
            b':' => {
                (i >= 3 && s[i - 3..].starts_with(b"std::"))
                    || (i >= 6 && s[i - 6..i] == *b"public")
                    || (i >= 7 && s[i - 7..i] == *b"private")
                    || (i >= 9 && s[i - 9..i] == *b"protected")
            }
            b'<' => {
                (i >= 8 && s[i - 8..i] == *b"template")
                    || (i >= 9
                        && (s[i - 9..i] == *b"template "
                            || (s[i - 9..i] == *b"#include "
                                && (s[i..].starts_with(b"<iostream>")
                                    || s[i..].starts_with(b"<string>")
                                    || s[i..].starts_with(b"<vector>")))))
            }
            b'x' => i >= 6 && s[i - 6..].starts_with(b"constexpr "),
            b'v' => s[i..].starts_with(b"virtual "),
            _ => false,
        };
        if hit {
            return true;
        }
        pos = i + 1;
    }
    FIND_CPP_NAMESPACE.find(s).is_some()
        || FIND_CPP_CLASS.find(s).is_some()
        || FIND_CPP_NULLPTR.find(s).is_some()
}

fn disambiguate_h(s: &[u8]) -> Option<LangId> {
    if is_objc_header(s) {
        return Some(langs::OBJECTIVE_C);
    }
    if is_cpp_header(s) {
        return Some(langs::CPP);
    }
    None
}

// Each priority group initializes independently, with fixed storage for its finders.
struct Patterns<const N: usize> {
    needles: [&'static [u8]; N],
    finders: OnceLock<[memmem::Finder<'static>; N]>,
    line_start: bool,
}

impl<const N: usize> Patterns<N> {
    const fn new(line_start: bool, needles: [&'static [u8]; N]) -> Self {
        Self {
            needles,
            finders: OnceLock::new(),
            line_start,
        }
    }

    fn matches(&self, s: &[u8]) -> bool {
        let finders = self
            .finders
            .get_or_init(|| self.needles.map(memmem::Finder::new));
        if self.line_start {
            finders
                .iter()
                .any(|f| f.find_iter(s).any(|i| is_line_start_ws(s, i)))
        } else {
            finders.iter().any(|f| f.find(s).is_some())
        }
    }
}

static OBJC_M: Patterns<6> = Patterns::new(
    true,
    [
        b"@interface",
        b"@implementation",
        b"@protocol",
        b"#import",
        b"@end",
        b"#include",
    ],
);
static MATLAB_MARKERS: Patterns<6> = Patterns::new(
    true,
    [
        b"function ",
        b"%",
        b"end\n",
        b"end\r",
        b"disp(",
        b"fprintf(",
    ],
);
static VERILOG_MARKERS: Patterns<6> = Patterns::new(
    false,
    [
        b"endmodule",
        b"always @",
        b"posedge",
        b"negedge",
        b"`timescale",
        b"`define",
    ],
);
static COQ_MARKERS: Patterns<9> = Patterns::new(
    true,
    [
        b"Require ",
        b"Theorem ",
        b"Lemma ",
        b"Proof.",
        b"Qed.",
        b"Inductive ",
        b"Definition ",
        b"Fixpoint ",
        b"From ",
    ],
);
static V_MARKERS: Patterns<6> = Patterns::new(
    true,
    [
        b"fn ",
        b"pub fn ",
        b"import ",
        b"module main",
        b"struct ",
        b"mut ",
    ],
);
static PERL_MARKERS: Patterns<6> = Patterns::new(
    false,
    [
        b"use strict",
        b"use warnings",
        b"my $",
        b"#!/usr/bin/perl",
        b"sub ",
        b"print ",
    ],
);
static PROLOG_MARKERS: Patterns<3> = Patterns::new(false, [b":- ", b":-\n", b"?- "]);

const DISAMBIG_WINDOW: usize = 16 * 1024;

pub(crate) fn disambiguate(ext: &str, sample: &[u8]) -> Option<LangId> {
    let s = &sample[..sample.len().min(DISAMBIG_WINDOW)];
    match ext {
        "ts" => disambiguate_ts(s),
        "h" => disambiguate_h(s),
        "m" if OBJC_M.matches(s) => Some(langs::OBJECTIVE_C),
        "m" if MATLAB_MARKERS.matches(s) => Some(langs::MATLAB),
        "v" if VERILOG_MARKERS.matches(s) => Some(langs::VERILOG),
        "v" if COQ_MARKERS.matches(s) => Some(langs::COQ),
        "v" if V_MARKERS.matches(s) => Some(langs::V),
        "pl" if PERL_MARKERS.matches(s) => Some(langs::PERL),
        "pl" if PROLOG_MARKERS.matches(s) => Some(langs::PROLOG),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::langs::*;

    fn reg() -> &'static Registry {
        Registry::builtin()
    }

    fn det(path: &str, content: &str) -> (Option<LangId>, String) {
        let r = reg().detect_with_reason(Path::new(path), content.as_bytes());
        (r.lang, r.reason)
    }

    #[test]
    fn detects_by_extension_filename_and_compound() {
        let r = reg();
        let p = |s: &str| r.detect_path(Path::new(s));
        assert_eq!(p("src/main.rs"), PathDetection::Matched(RUST));
        assert_eq!(p("SRC/MAIN.RS"), PathDetection::Matched(RUST));
        assert_eq!(p("a/Dockerfile"), PathDetection::Matched(DOCKERFILE));
        assert_eq!(p("Makefile"), PathDetection::Matched(MAKE));
        assert_eq!(p("CMakeLists.txt"), PathDetection::Matched(CMAKE));
        assert_eq!(p("x/index.d.ts"), PathDetection::Matched(TYPESCRIPT));
        assert_eq!(p("v/welcome.blade.php"), PathDetection::Matched(BLADE));
        assert_eq!(p("jquery.min.js"), PathDetection::Matched(JAVASCRIPT));
        assert_eq!(p("a.mjs"), PathDetection::Matched(JAVASCRIPT));
        assert_eq!(p("a.cxx"), PathDetection::Matched(CPP));
        assert_eq!(p("a.h"), PathDetection::Ambiguous);
        assert_eq!(p("a.ts"), PathDetection::Ambiguous);
        assert_eq!(p("noext"), PathDetection::Unknown);
        assert_eq!(p(""), PathDetection::Unknown);
        let long = format!("{}.rs", "x".repeat(200));
        assert_eq!(p(&long), PathDetection::Matched(RUST));
    }

    #[test]
    fn reasons_are_human_readable() {
        assert_eq!(det("main.rs", ""), (Some(RUST), "extension .rs".into()));
        assert_eq!(
            det("a/Dockerfile", ""),
            (Some(DOCKERFILE), "filename Dockerfile".into())
        );
        assert_eq!(
            det("run", "#!/usr/bin/python3\n"),
            (Some(PYTHON), "shebang python3".into())
        );
        assert_eq!(
            det("x.h", "class Foo { public: int x; };"),
            (Some(CPP), "content disambiguation (.h -> C++)".into())
        );
        assert_eq!(det("x.h", "int x;\n").0, Some(C));
        assert!(det("x.h", "int x;\n").1.contains("default C"));
        assert_eq!(det("x", "hello").0, None);
    }

    #[test]
    fn shebang_variants() {
        let cases: &[(&str, LangId)] = &[
            ("#!/bin/sh\n", SHELL),
            ("#!/bin/bash\n", BASH),
            ("#! /bin/bash -e\n", BASH),
            ("#!/usr/bin/env bash\n", BASH),
            ("#!/usr/bin/env python3\n", PYTHON),
            ("#!/usr/bin/env python3.12\n", PYTHON),
            ("#!/usr/local/bin/python2.7 -u\n", PYTHON),
            ("#!/usr/bin/env -S python3 -u\n", PYTHON),
            ("#!/usr/bin/env -S VAR=1 OTHER=2 node --flag\n", JAVASCRIPT),
            ("#!/usr/bin/env -i -u HOME ruby\n", RUBY),
            ("#!/usr/bin/env -S uv run --script\n", PYTHON),
            ("#!/usr/bin/env ts-node\n", TYPESCRIPT),
            ("#!/usr/bin/env tsx\n", TYPESCRIPT),
            ("#!/usr/bin/env deno run\n", JAVASCRIPT),
            ("#!/usr/bin/env bun\n", JAVASCRIPT),
            ("#!/usr/bin/perl -w\n", PERL),
            ("#!/usr/bin/env zsh\n", ZSH),
            ("#!/usr/bin/env lua5.1\n", LUA),
            ("\u{feff}#!/bin/sh\n", SHELL),
        ];
        for (src, want) in cases {
            assert_eq!(det("script", src).0, Some(*want), "{src:?}");
        }
        assert_eq!(det("script", "#!/usr/bin/env nonesuch\n").0, None);
        assert_eq!(det("script", "#!\n").0, None);
        assert_eq!(det("script", "# not a shebang\n").0, None);
    }

    #[test]
    fn modelines() {
        assert_eq!(
            det("conf", "# vim: set ft=python :\nx = 1\n").0,
            Some(PYTHON)
        );
        assert_eq!(det("conf", "x\n# vim: filetype=sh\n").0, Some(SHELL));
        assert_eq!(det("conf", "; -*- mode: lisp -*-\n").0, Some(COMMON_LISP));
        assert_eq!(det("conf", "/* -*- C++ -*- */\n").0, Some(CPP));
        assert_eq!(det("x.h", "// -*- C++ -*-\nint x;\n").0, Some(CPP));
        let tail = format!("{}\n# vim: ft=ruby\n", "x\n".repeat(1000));
        assert_eq!(det("conf", &tail).0, Some(RUBY));
        assert_eq!(det("conf", "kiwi: ft=python\n").0, None);
    }

    #[test]
    fn content_disambiguation() {
        assert_eq!(
            det("a.h", "@interface Foo : NSObject\n@end\n").0,
            Some(OBJECTIVE_C)
        );
        assert_eq!(det("a.h", "namespace x { }\n").0, Some(CPP));
        assert_eq!(det("a.h", "#include <stdio.h>\nint f(void);\n").0, Some(C));
        assert_eq!(
            det("a.m", "#import <Foundation/Foundation.h>\n").0,
            Some(OBJECTIVE_C)
        );
        assert_eq!(det("a.m", "% comment\nfunction y = f(x)\n").0, Some(MATLAB));
        assert_eq!(
            det("a.v", "module top(input a);\nendmodule\n").0,
            Some(VERILOG)
        );
        assert_eq!(
            det("a.v", "Theorem t : True.\nProof. auto. Qed.\n").0,
            Some(COQ)
        );
        assert_eq!(det("a.v", "fn main() {\n\tprintln('hi')\n}\n").0, Some(V));
        assert_eq!(det("a.pl", "use strict;\nmy $x = 1;\n").0, Some(PERL));
        assert_eq!(
            det("a.pl", "parent(a, b).\nanc(X) :- parent(X, _).\n").0,
            Some(PROLOG)
        );
        assert_eq!(
            det("a.ts", "<?xml version=\"1.0\"?>\n<TS version=\"2.1\">").0,
            Some(XML)
        );
        assert_eq!(
            det("a.ts", "export const x: number = 1;\n").0,
            Some(TYPESCRIPT)
        );
        assert_eq!(
            det(
                "a.ts",
                "export const run =\n<TState, TResult>(s: TState): TResult => f(s);\n"
            )
            .0,
            Some(TYPESCRIPT)
        );
        assert_eq!(det("a.ts", "<TS>\n</TS>\n").0, Some(XML));
    }

    #[test]
    fn xml_prolog_fallback() {
        assert_eq!(det("data", "<?xml version=\"1.0\"?><a/>").0, Some(XML));
    }

    #[test]
    fn probe_separates_extensionless_from_unknown_extension() {
        let r = reg();
        let p = |s: &str| r.probe_path(Path::new(s));
        assert_eq!(p("src/main.rs"), PathProbe::Matched(RUST));
        assert_eq!(p("x/index.d.ts"), PathProbe::Matched(TYPESCRIPT));
        assert_eq!(p("a.blade.php"), PathProbe::Matched(BLADE));
        assert_eq!(p("a.errors.txt"), PathProbe::Matched(TEXT));
        assert!(matches!(p("a.h"), PathProbe::Ambiguous(_)));
        assert!(matches!(p("a.ts"), PathProbe::Ambiguous(_)));
        assert_eq!(p("noext"), PathProbe::Extensionless);
        assert_eq!(p(".profile"), PathProbe::Extensionless);
        assert_eq!(p("foo."), PathProbe::Extensionless);
        assert_eq!(p(""), PathProbe::Extensionless);
        assert_eq!(p("case_001.types"), PathProbe::UnknownExtension);
        assert_eq!(p("case_001.symbols"), PathProbe::UnknownExtension);
        assert_eq!(p("test.run.stderr"), PathProbe::UnknownExtension);
        assert_eq!(p("foo.snap"), PathProbe::UnknownExtension);
        let long_unknown = format!("{}.unknownext", "x".repeat(200));
        assert_eq!(p(&long_unknown), PathProbe::UnknownExtension);
        let long_known = format!("{}.rs", "x".repeat(200));
        assert_eq!(p(&long_known), PathProbe::Matched(RUST));
    }

    #[test]
    fn probe_pipeline_preserves_content_detection_and_overlay_priority() {
        let overlay = Registry::with_user_toml(
            r#"
[[language]]
name = "Overlay Script"
extensions = ["tar.gz", "ts"]
filenames = ["makefile"]
interpreters = ["overlay"]
aliases = ["overlay"]
"#,
        )
        .unwrap();
        let sniff = |r: &Registry, name: &str, data: &[u8]| match r.probe_filename(OsStr::new(name))
        {
            PathProbe::Matched(lang) => Some(lang),
            PathProbe::Ambiguous(ext) => Some(r.detect_ambiguous(ext, data)),
            PathProbe::Extensionless | PathProbe::UnknownExtension => r.detect_content(data),
        };

        let tail = [vec![b'x'; HEAD + 5], b"\nVim: syn=python".to_vec()].concat();
        for (name, data, expected) in [
            (
                "test.types",
                &b"\xef\xbb\xbf#!/usr/bin/env -S python3.12 -B\nvim: ft=rust"[..],
                PYTHON,
            ),
            ("test.symbols", b"# -*- mode: cperl -*-", PERL),
            ("test.stderr", b" \r\n<?xml", XML),
            ("test.stderr", &tail, PYTHON),
            ("test.h", b"vim: ft=rust\n@interface Foo", RUST),
            ("test.m", b"function x()\n#import C", OBJECTIVE_C),
            ("test.v", b"fn main()\nTheorem foo\nendmodule", VERILOG),
            ("test.pl", b":- p(X)\nuse strict", PERL),
            ("test.d.ts", b"<?xml", TYPESCRIPT),
            ("test.blade.php", b"<?xml", BLADE),
        ] {
            assert_eq!(sniff(reg(), name, data), Some(expected), "{name}");
            assert_eq!(
                reg().detect(Path::new(name), data),
                Some(expected),
                "{name}"
            );
        }

        // An exact name beats its suffix, and a compound extension beats its last segment.
        let lang = overlay.detect_content(b"#!/bin/overlay").unwrap();
        for name in ["MAKEFILE", "download.TAR.GZ", "test.ts", "test.types"] {
            assert_eq!(
                sniff(&overlay, name, b"vim: ft=overlay"),
                Some(lang),
                "{name}"
            );
        }
        // A longer built-in suffix still wins over a short overlay extension.
        assert_eq!(sniff(&overlay, "test.d.ts", b"<?xml"), Some(TYPESCRIPT));
        for suffix in ["pro", "inc", "cls", "fs", "rs", "r", "s", "S"] {
            let name = format!("test.{suffix}");
            let data = b"#!/bin/sh\nvim: ft=rust";
            assert_eq!(
                sniff(reg(), &name, data),
                reg().detect_with_reason(Path::new(&name), data).lang,
                "{name}"
            );
        }
    }

    #[test]
    fn fast_disambiguators_match_every_h_and_ts_pattern() {
        let r = reg();
        let objc_pats = [
            "@interface Foo",
            "  @implementation Foo",
            "\t@protocol P",
            "@end",
            "#import <Foundation/Foundation.h>",
            "  @property int x;",
        ];
        for pat in objc_pats {
            assert_eq!(
                r.detect(Path::new("a.h"), pat.as_bytes()),
                Some(OBJECTIVE_C),
                "objc {pat:?}"
            );
            // Mid-line should NOT match LineStart rule.
            let mid = format!("int x; {pat}\n");
            assert_ne!(
                r.detect(Path::new("a.h"), mid.as_bytes()),
                Some(OBJECTIVE_C),
                "midline objc {pat:?}"
            );
        }
        let cpp_pats = [
            "namespace foo {}",
            "template<typename T>",
            "template <class T>",
            "std::vector<int> v;",
            "public:",
            "private:",
            "protected:",
            "virtual void f();",
            "constexpr int N = 1;",
            "int* p = nullptr;",
            "#include <iostream>",
            "#include <string>",
            "#include <vector>",
            "class Foo {};",
        ];
        for pat in cpp_pats {
            // Test at offset 0 and after 64 bytes of C padding (exercises SIMD + boundary checks).
            for pad in ["", "/* c header comment */\n#ifndef H\n#define H\nint a;\n"] {
                let src = format!("{pad}{pat}\n");
                assert_eq!(
                    r.detect(Path::new("a.h"), src.as_bytes()),
                    Some(CPP),
                    "cpp {src:?}"
                );
            }
        }
        for pat in [
            "<?xml version=\"1.0\"?>",
            "<!DOCTYPE TS>",
            "<TS>",
            "<TS version=\"2.1\">",
            "<TS\tversion=\"2.1\">",
            "<TS\n>",
            "<TS\r\n>",
        ] {
            let indented = format!("  \t{pat}");
            assert_eq!(
                r.detect(Path::new("a.ts"), indented.as_bytes()),
                Some(XML),
                "ts xml {indented:?}"
            );
            let mid = format!("const x = {pat}");
            assert_eq!(
                r.detect(Path::new("a.ts"), mid.as_bytes()),
                Some(TYPESCRIPT),
                "ts midline {mid:?}"
            );
        }
        // Zero-alloc detect agrees with detect_with_reason across ambiguous & content inputs.
        for (path, content) in [
            ("a.h", "// -*- C++ -*-\nint x;\n"),
            ("a.h", "int x;\n"),
            ("a.ts", "export const x = 1;\n"),
            ("script", "#!/usr/bin/env python3\nx = 1\n"),
            ("conf", "# vim: ft=ruby\nx = 1\n"),
        ] {
            assert_eq!(
                r.detect(Path::new(path), content.as_bytes()),
                r.detect_with_reason(Path::new(path), content.as_bytes())
                    .lang,
                "{path} {content:?}"
            );
        }
    }
}

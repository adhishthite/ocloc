//! Language detection: filename, extension, shebang, modeline, content disambiguation.
//!
//! The path hot path is allocation-free: names are ASCII-lowercased into a stack buffer.

use std::path::Path;

use memchr::memmem;

use super::{ExtHit, Registry, langs};
use crate::{DetectionResult, LangId, PathDetection};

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

enum PathHit<'k> {
    Filename(LangId),
    Ext(LangId, &'k str),
    Ambiguous(&'static [u16], &'k str),
}

impl Registry {
    fn path_hit<'k>(&self, path: &Path, buf: &'k mut [u8; NAME_BUF]) -> Option<PathHit<'k>> {
        let raw = path.file_name()?.as_encoded_bytes();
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
        // Longest suffix first: `a.blade.php` tries `blade.php` before `php`.
        for (i, _) in name.iter().enumerate().filter(|(_, b)| **b == b'.') {
            let Ok(ext) = std::str::from_utf8(&name[i + 1..]) else {
                continue;
            };
            if ext.is_empty() {
                continue;
            }
            match self.lookup_ext(ext) {
                Some(ExtHit::One(id)) => return Some(PathHit::Ext(LangId(id), ext)),
                Some(ExtHit::Ambiguous(c)) => return Some(PathHit::Ambiguous(c, ext)),
                None => {}
            }
        }
        None
    }

    /// Path-only detection (no I/O).
    pub fn detect_path(&self, path: &Path) -> PathDetection {
        let mut buf = [0u8; NAME_BUF];
        match self.path_hit(path, &mut buf) {
            Some(PathHit::Filename(id) | PathHit::Ext(id, _)) => PathDetection::Matched(id),
            Some(PathHit::Ambiguous(..)) => PathDetection::Ambiguous,
            None => PathDetection::Unknown,
        }
    }

    pub fn detect(&self, path: &Path, sample: &[u8]) -> Option<LangId> {
        self.detect_with_reason(path, sample).lang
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
        match self.path_hit(path, &mut buf) {
            Some(PathHit::Filename(id)) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return found(id, format!("filename {name}"));
            }
            Some(PathHit::Ext(id, ext)) => return found(id, format!("extension .{ext}")),
            Some(PathHit::Ambiguous(cands, ext)) => {
                if let Some((id, how)) = self.modeline(sample) {
                    return found(id, format!("modeline ({how})"));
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
        if let Some((id, interp)) = self.shebang(sample) {
            return found(id, format!("shebang {interp}"));
        }
        if let Some((id, how)) = self.modeline(sample) {
            return found(id, format!("modeline ({how})"));
        }
        if sample.trim_ascii_start().starts_with(b"<?xml") {
            return found(langs::XML, "content <?xml".to_string());
        }
        DetectionResult {
            lang: None,
            reason: "no matching filename, extension, shebang, or modeline".to_string(),
        }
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
    pub(crate) fn modeline(&self, sample: &[u8]) -> Option<(LangId, String)> {
        let head = &sample[..sample.len().min(HEAD)];
        let tail = &sample[sample.len().saturating_sub(HEAD)..];
        for part in [head, tail] {
            if let Some(found) = self
                .emacs_modeline(part)
                .or_else(|| self.vim_modeline(part))
            {
                return Some(found);
            }
        }
        None
    }

    fn emacs_modeline(&self, s: &[u8]) -> Option<(LangId, String)> {
        let start = memmem::find(s, b"-*-")? + 3;
        let len = memmem::find(&s[start..], b"-*-")?;
        let body = &s[start..start + len];
        if body.contains(&b'\n') {
            return None;
        }
        let value = match memmem::find(body, b"mode:") {
            Some(i) => {
                let v = &body[i + 5..];
                &v[..v.iter().position(|&b| b == b';').unwrap_or(v.len())]
            }
            None if !body.contains(&b':') => body,
            None => return None,
        };
        let value = value.trim_ascii();
        self.modeline_lang(value).map(|id| {
            let v = String::from_utf8_lossy(value);
            (id, format!("emacs mode {v}"))
        })
    }

    fn vim_modeline(&self, s: &[u8]) -> Option<(LangId, String)> {
        for marker in [&b"vim:"[..], b"vi:", b"ex:", b"Vim:"] {
            for at in memmem::find_iter(s, marker) {
                // Must be at line start or after whitespace (avoids matching "kiwi:").
                if at > 0 && !s[at - 1].is_ascii_whitespace() {
                    continue;
                }
                let rest = &s[at + marker.len()..];
                let line = &rest[..memchr::memchr(b'\n', rest).unwrap_or(rest.len())];
                for key in [&b"filetype="[..], b"ft=", b"syntax=", b"syn="] {
                    if let Some(i) = memmem::find(line, key) {
                        let v = &line[i + key.len()..];
                        let end = v
                            .iter()
                            .position(|b| b.is_ascii_whitespace() || *b == b':')
                            .unwrap_or(v.len());
                        let value = &v[..end];
                        if let Some(id) = self.modeline_lang(value) {
                            let v = String::from_utf8_lossy(value);
                            return Some((id, format!("vim ft={v}")));
                        }
                    }
                }
            }
        }
        None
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
                ExtHit::Ambiguous(c) => Some(LangId(c[0])),
            })
    }
}

fn basename(path: &[u8]) -> &[u8] {
    match memchr::memrchr(b'/', path) {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

pub(crate) fn strip_bom(s: &[u8]) -> &[u8] {
    s.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(s)
}

/// How a disambiguation pattern must occur.
#[derive(Clone, Copy)]
enum At {
    Anywhere,
    /// First non-whitespace token of a line.
    LineStart,
}

struct Rule {
    ext: &'static str,
    lang: LangId,
    at: At,
    any: &'static [&'static [u8]],
}

/// Ordered content rules for ambiguous extensions; first match wins, otherwise the
/// `[ambiguous]` default (first candidate) applies.
static RULES: &[Rule] = &[
    Rule {
        ext: "h",
        lang: langs::OBJECTIVE_C,
        at: At::LineStart,
        any: &[
            b"@interface",
            b"@implementation",
            b"@protocol",
            b"@end",
            b"#import ",
            b"@property",
        ],
    },
    Rule {
        ext: "h",
        lang: langs::CPP,
        at: At::Anywhere,
        any: &[
            b"namespace ",
            b"template<",
            b"template <",
            b"std::",
            b"public:",
            b"private:",
            b"protected:",
            b"virtual ",
            b"constexpr ",
            b"nullptr",
            b"#include <iostream>",
            b"#include <string>",
            b"#include <vector>",
            b"class ",
        ],
    },
    Rule {
        ext: "m",
        lang: langs::OBJECTIVE_C,
        at: At::LineStart,
        any: &[
            b"@interface",
            b"@implementation",
            b"@protocol",
            b"#import",
            b"@end",
            b"#include",
        ],
    },
    Rule {
        ext: "m",
        lang: langs::MATLAB,
        at: At::LineStart,
        any: &[
            b"function ",
            b"%",
            b"end\n",
            b"end\r",
            b"disp(",
            b"fprintf(",
        ],
    },
    Rule {
        ext: "v",
        lang: langs::VERILOG,
        at: At::Anywhere,
        any: &[
            b"endmodule",
            b"always @",
            b"posedge",
            b"negedge",
            b"`timescale",
            b"`define",
        ],
    },
    Rule {
        ext: "v",
        lang: langs::COQ,
        at: At::LineStart,
        any: &[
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
    },
    Rule {
        ext: "v",
        lang: langs::V,
        at: At::LineStart,
        any: &[
            b"fn ",
            b"pub fn ",
            b"import ",
            b"module main",
            b"struct ",
            b"mut ",
        ],
    },
    Rule {
        ext: "pl",
        lang: langs::PERL,
        at: At::Anywhere,
        any: &[
            b"use strict",
            b"use warnings",
            b"my $",
            b"#!/usr/bin/perl",
            b"sub ",
            b"print ",
        ],
    },
    Rule {
        ext: "pl",
        lang: langs::PROLOG,
        at: At::Anywhere,
        any: &[b":- ", b":-\n", b"?- "],
    },
    Rule {
        ext: "ts",
        lang: langs::XML,
        at: At::LineStart,
        // `<TS>` / `<TS version=..>`, not a generic list like `<TState, TResult>(`.
        any: &[
            b"<?xml",
            b"<!DOCTYPE TS",
            b"<TS>",
            b"<TS ",
            b"<TS\t",
            b"<TS\n",
            b"<TS\r",
        ],
    },
];

const DISAMBIG_WINDOW: usize = 16 * 1024;

pub(crate) fn disambiguate(ext: &str, sample: &[u8]) -> Option<LangId> {
    let s = &sample[..sample.len().min(DISAMBIG_WINDOW)];
    RULES
        .iter()
        .filter(|r| r.ext == ext)
        .find(|r| r.any.iter().any(|pat| matches_at(s, pat, r.at)))
        .map(|r| r.lang)
}

fn matches_at(s: &[u8], pat: &[u8], at: At) -> bool {
    match at {
        At::Anywhere => memmem::find(s, pat).is_some(),
        At::LineStart => memmem::find_iter(s, pat).any(|i| {
            s[..i]
                .iter()
                .rev()
                .take_while(|&&b| b != b'\n')
                .all(|&b| b == b' ' || b == b'\t')
        }),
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
}

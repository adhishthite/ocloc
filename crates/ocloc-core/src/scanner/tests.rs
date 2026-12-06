//! Accuracy torture cases, encoding handling, embedded regions, and streaming equivalence.

use super::*;
use crate::LineClass;
use crate::lang::langs::*;

fn reg() -> &'static Registry {
    Registry::builtin()
}

fn opts() -> ScanOptions {
    ScanOptions::default()
}

/// Per-line gutter string: `C` code, `/` comment, `D` doc comment, `.` blank.
fn gutter_with(lang: LangId, src: &str, o: ScanOptions) -> String {
    let (report, lines) = crate::scan_lines(reg(), lang, src.as_bytes(), &o);
    let g: String = lines.iter().map(|c| c.gutter_char()).collect();
    if o.embedded == EmbeddedMode::Nested {
        // In nested mode the per-line classes and the totals agree.
        let mut c = Counts::default();
        lines.iter().for_each(|&l| c.add_line(l));
        assert_eq!(c, report.counts, "line classes vs counts for {src:?}");
    }
    g
}

fn gutter(lang: LangId, src: &str) -> String {
    gutter_with(lang, src, opts())
}

fn counts(lang: LangId, src: &[u8]) -> Counts {
    crate::scan_bytes(reg(), lang, src, &opts()).counts
}

fn c(code: u64, comment: u64, doc: u64, blank: u64) -> Counts {
    Counts {
        code,
        comment,
        doc,
        blank,
    }
}

const TRAVERSAL: &str = include_str!("../../tests/fixtures/traversal.rs");

#[test]
fn traversal_rs_counts() {
    // `format!("**/*.{}", ext)` must not open a block comment.
    assert_eq!(counts(RUST, TRAVERSAL.as_bytes()), c(84, 2, 0, 12));
}

#[test]
fn line_comment_hides_block_opener() {
    assert_eq!(gutter(C, "int a; // TODO /*\nint b;\n"), "CC");
    assert_eq!(gutter(C, "// TODO /*\nint b;\n"), "/C");
}

#[test]
fn multiple_block_comments_per_line() {
    assert_eq!(
        gutter(C, "/* a */ /* b */\n/* a */ /* b\nstill */\nx;\n"),
        "///C"
    );
    assert_eq!(gutter(C, "/* a */ int x;\nint y; /* b */\n"), "CC");
}

#[test]
fn nested_vs_flat_block_comments() {
    let src = "/* outer /* inner */ still comment */\nlet x = 1;\n/* a /* b */\nc */\n";
    assert_eq!(gutter(RUST, src), "/C//");
    assert_eq!(gutter(C, "/* /* */ int x;\n"), "C");
    assert_eq!(gutter(HASKELL, "{- a {- b -} c -}\nx = 1\n"), "/C");
}

#[test]
fn strings_hide_comment_markers() {
    let src = "char *s = \"/* not a comment\";\nint y; // real\n\"// x\"\n";
    assert_eq!(gutter(C, src), "CCC");
    assert_eq!(gutter(C, "s = \"a\\\" /* still string\";\n/* c */\n"), "C/");
    // Escaped newline continues a single-line string.
    assert_eq!(gutter(C, "s = \"a \\\n/* in string */\";\n// c\n"), "CC/");
}

#[test]
fn python_docstrings_and_hash_in_strings() {
    let src = r#"def f():
    """Docstring with # hash
    and more.
    """
    x = """not doc # still string
# not a comment
"""
    # real comment
    return r'''raw'''
"#;
    assert_eq!(gutter(PYTHON, src), "CDDDCCC/C");
    let r = crate::scan_bytes(reg(), PYTHON, src.as_bytes(), &opts());
    assert_eq!(r.counts, c(5, 4, 3, 0));

    let code_mode = ScanOptions {
        docstrings: DocstringMode::Code,
        ..opts()
    };
    assert_eq!(gutter_with(PYTHON, src, code_mode), "CCCCCCC/C");
}

#[test]
fn python_docstring_position_rules() {
    let src = "class A:\n    r\"\"\"Raw doc.\"\"\"\n    y = f(\n        \"\"\"arg\"\"\"\n    )\n";
    assert_eq!(gutter(PYTHON, src), "CDCCC");
    assert_eq!(gutter(PYTHON, "\"\"\"Module.\"\"\"\nimport os\n"), "DC");
    assert_eq!(gutter(PYTHON, "x = '''\n# no\n'''\n"), "CCC");
    assert_eq!(gutter(PYTHON, "'''doc''' ; x = 1\n"), "C");
}

#[test]
fn rust_raw_strings_lifetimes_and_chars() {
    let src = r####"let s = r#"/* not " a comment"#;
let t = br##"// x "# y"##;
fn f<'a>(x: &'a str) -> char { '"' }
let c = '\'';
let u = '\u{1F600}';
// done
"####;
    assert_eq!(gutter(RUST, src), "CCCCC/");
    assert_eq!(
        gutter(RUST, "let s = r\"\n// inside raw\n\";\n// out\n"),
        "CCC/"
    );
    assert_eq!(
        gutter(RUST, "'outer: loop { break 'outer; }\n/* c */\n"),
        "C/"
    );
}

#[test]
fn cpp_raw_strings_and_digit_separators() {
    assert_eq!(gutter(CPP, "auto s = R\"d(/* )\" */)d\";\nint x;\n"), "CC");
    assert_eq!(
        gutter(CPP, "auto s = u8R\"(\n// not a comment\n)\";\n// comment\n"),
        "CCC/"
    );
    assert_eq!(gutter(CPP, "int n = 1'000'000; // c\n// d\n"), "C/");
}

#[test]
fn doc_comments() {
    let src =
        "/// doc\n//// not doc\n//! inner doc\n/** block doc */\n/**/\n/*! inner */\n// plain\n";
    assert_eq!(gutter(RUST, src), "D/DD/D/");
    let r = crate::scan_bytes(reg(), RUST, src.as_bytes(), &opts());
    assert_eq!(r.counts, c(0, 7, 4, 0));
    assert!(r.counts.doc <= r.counts.comment);
}

#[test]
fn js_templates_and_regex() {
    let src = "const a = `line1 /* not\n${ \"/*\" + `nested ${x}` } // still template\nend`;\nconst re = /\\/*foo/g; // after regex\nconst d = a / b / c;\n/* real */\n";
    assert_eq!(gutter(JAVASCRIPT, src), "CCCCC/");
    assert_eq!(
        gutter(TYPESCRIPT, "if (x) return /'/.test(s);\n// c\n"),
        "C/"
    );
    assert_eq!(
        gutter(JAVASCRIPT, "let q = 1 / 2; let r = 3 / 4;\n// c\n"),
        "C/"
    );
}

#[test]
fn ruby_perl_shell_quirks() {
    let ruby = "=begin\ncomment block\n=end\nputs <<~EOS\n  # not a comment\n  EOS\n# real\n";
    assert_eq!(gutter(RUBY, ruby), "///CCC/");
    let perl = "my $x = 1;\n=pod\n\nDocs here.\n\n=cut\nprint \"a#b\"; # c\n";
    assert_eq!(gutter(PERL, perl), "C/././C");
    let sh = "echo a#b\ncat <<'EOF'\n# inside heredoc\nEOF\n# comment\n";
    assert_eq!(gutter(SHELL, sh), "CCCC/");
    assert_eq!(gutter(BASH, "cat <<-END\n\t# x\n\tEND\n# y\n"), "CCC/");
    assert_eq!(gutter(RUBY, "arr <<x\n# c\n"), "C/");
}

#[test]
fn misc_language_rules() {
    assert_eq!(gutter(LUA, "--[[ block\n still ]] x = 1\n-- line\n"), "/C/");
    assert_eq!(
        gutter(
            CSHARP,
            "var p = @\"C:\\dir\\\"; // c\nvar q = @\"a\"\"b\";\n"
        ),
        "CC"
    );
    let ex = "defmodule A do\n  @moduledoc \"\"\"\n  Docs.\n  \"\"\"\n  def f, do: \"\"\"\n  not doc\n  \"\"\"\nend\n";
    assert_eq!(gutter(ELIXIR, ex), "CDDDCCCC");
    assert_eq!(gutter(PHP, "#[Attr]\n# comment\n"), "C/");
    assert_eq!(gutter(VIM_SCRIPT, "let s = \"foo\"\n\" comment\n"), "C/");
    assert_eq!(gutter(SQL, "SELECT '--x' FROM t; -- c\n-- d\n"), "C/");
}

#[test]
fn plain_and_line_tiers() {
    assert_eq!(reg().syntax(JSON).tier, crate::lang::syntax::Tier::Plain);
    assert_eq!(reg().syntax(INI).tier, crate::lang::syntax::Tier::LineOnly);
    assert_eq!(gutter(JSON, "{\n\n  \"a\": 1\n}"), "C.CC");
    assert_eq!(gutter(INI, "; c\n[s]\nk=v ; x\n  # c2\n"), "/CC/");
    assert_eq!(gutter(TEXT, "hello\n\n  world\n"), "C.C");
}

#[test]
fn line_endings_and_edges() {
    assert_eq!(gutter(C, "a\r\n\r\n// c\r\n"), "C./");
    assert_eq!(gutter(C, "a\nb"), "CC");
    assert_eq!(gutter(C, ""), "");
    assert_eq!(gutter(C, "\n"), ".");
    assert_eq!(gutter(C, "/* unterminated\n\nstill"), "/./");
    assert_eq!(gutter(RUST, "\"unterminated\nstring"), "CC");
}

#[test]
fn utf8_bom_is_stripped() {
    assert_eq!(gutter(RUST, "\u{feff}// c\nx\n"), "/C");
    assert_eq!(gutter(PYTHON, "\u{feff}\"\"\"doc\"\"\"\n"), "D");
}

fn utf16(s: &str, big_endian: bool) -> Vec<u8> {
    let mut out = if big_endian {
        vec![0xFE, 0xFF]
    } else {
        vec![0xFF, 0xFE]
    };
    for u in s.encode_utf16() {
        out.extend(if big_endian {
            u.to_be_bytes()
        } else {
            u.to_le_bytes()
        });
    }
    out
}

#[test]
fn utf16_is_decoded_not_binary() {
    for be in [false, true] {
        let data = utf16("// c\nlet x = \"é😀\";\n\n", be);
        assert!(!crate::is_binary(&data));
        let r = crate::scan_bytes(reg(), RUST, &data, &opts());
        assert!(!r.is_binary);
        assert_eq!(r.counts, c(1, 1, 0, 1));
        assert_eq!(r.bytes, data.len() as u64);
    }
}

#[test]
fn binary_detection() {
    let data = b"export const x = 1;\0\x01\x02";
    assert!(crate::is_binary(data));
    let r = crate::scan_bytes(reg(), TYPESCRIPT, data, &opts());
    assert!(r.is_binary);
    assert_eq!(r.counts, Counts::default());
    let mut late = vec![b'a'; 9000];
    late.push(0);
    assert!(!crate::is_binary(&late));
}

const HTML_DOC: &str = "<html>\n<!-- comment -->\n<script>\n// js comment\nconst x = 1;\n\n</script>\n<style lang=\"scss\">\n// scss comment\na { color: red; }\n</style>\n</html>\n";

#[test]
fn embedded_html_modes() {
    let nested = crate::scan_bytes(reg(), HTML, HTML_DOC.as_bytes(), &opts());
    assert_eq!(gutter(HTML, HTML_DOC), "C/C/C.CC/CCC");
    assert_eq!(nested.counts, c(8, 3, 0, 1));
    assert_eq!(
        nested.children.to_vec(),
        vec![(JAVASCRIPT, c(1, 1, 0, 1)), (SCSS, c(1, 1, 0, 0))]
    );

    let split = ScanOptions {
        embedded: EmbeddedMode::Split,
        ..opts()
    };
    let r = crate::scan_bytes(reg(), HTML, HTML_DOC.as_bytes(), &split);
    assert_eq!(r.counts, c(6, 1, 0, 0));
    assert_eq!(r.children, nested.children);

    let ignore = ScanOptions {
        embedded: EmbeddedMode::Ignore,
        ..opts()
    };
    assert_eq!(gutter_with(HTML, HTML_DOC, ignore), "C/CCC.CCCCCC");
    assert!(
        crate::scan_bytes(reg(), HTML, HTML_DOC.as_bytes(), &ignore)
            .children
            .is_empty()
    );

    // Same-line script: no child lines; `</SCRIPT>` is case-insensitive.
    let one = "<SCRIPT>var a = 1; // x</SCRIPT>\n<!-- c -->\n";
    assert_eq!(gutter(HTML, one), "C/");
    // Non-JS script types are opaque (parent code), and `<!--` inside does not count.
    let tpl = "<script type=\"text/x-template\">\n<!-- not html -->\n</script>\n";
    assert_eq!(gutter(HTML, tpl), "CCC");
}

#[test]
fn embedded_vue_ts() {
    let src = "<template>\n  <div>{{ msg }}</div>\n</template>\n\n<script setup lang=\"ts\">\n// ts comment\nconst msg: string = \"hi\";\n</script>\n";
    assert_eq!(gutter(VUE, src), "CCC.C/CC");
    let r = crate::scan_bytes(reg(), VUE, src.as_bytes(), &opts());
    assert_eq!(r.children.to_vec(), vec![(TYPESCRIPT, c(1, 1, 0, 0))]);
}

const VUE_MULTILINE_TAGS: &str = "<template>\n  <div/>\n</template>\n<script\n  setup\n  lang=\"ts\"\n>\n// ts comment\nconst a: number = 1;\n</script>\n<style\n  scoped\n  lang=\"scss\"\n>\n// scss comment\na { color: red; }\n</style>\n";

#[test]
fn multiline_script_and_style_open_tags_keep_every_line() {
    let src = VUE_MULTILINE_TAGS;
    let physical = src.matches('\n').count();
    let (r, lines) = crate::scan_lines(reg(), VUE, src.as_bytes(), &opts());
    assert_eq!(r.counts.lines(), physical as u64);
    assert_eq!(
        r.counts.code + r.counts.comment + r.counts.doc + r.counts.blank,
        physical as u64
    );
    assert_eq!(lines.len(), physical);
    assert_eq!(gutter(VUE, src), "CCCCCCC/CCCCCC/CC");
    assert_eq!(
        r.children.to_vec(),
        vec![(TYPESCRIPT, c(1, 1, 0, 0)), (SCSS, c(1, 1, 0, 0))]
    );
}

#[test]
fn complexity_does_not_change_raw_string_counts() {
    let cx = ScanOptions {
        compute_complexity: true,
        ..opts()
    };
    for (lang, src, want) in [
        (
            RUST,
            "let a = br##\"x\n// not \"# a comment\n\"##;\n// real\n",
            c(3, 1, 0, 0),
        ),
        (
            RUST,
            "let b = r#\"x\n/* not a */ comment\"#;\nlet d = cr\"y\";\n// real\n",
            c(3, 1, 0, 0),
        ),
        (
            CPP,
            "auto s = LR\"(x\n/* not a comment */)\";\nauto t = u8R\"d(\n// x\n)d\";\n// real\n",
            c(5, 1, 0, 0),
        ),
    ] {
        let plain = crate::scan_bytes(reg(), lang, src.as_bytes(), &opts());
        let with_cx = crate::scan_bytes(reg(), lang, src.as_bytes(), &cx);
        assert_eq!(plain.counts, want, "plain {src:?}");
        assert_eq!(with_cx.counts, want, "complexity {src:?}");
    }
}

#[test]
fn shifts_and_here_strings_are_not_heredocs() {
    assert_eq!(gutter(BASH, "y=$((1<<WIDTH))\n# c1\n# c2\n"), "C//");
    assert_eq!(gutter(BASH, "read -r a <<<'hello'\n# c1\n"), "C/");
    assert_eq!(
        gutter(PHP, "<?php\n$w = 1<<FLAG;\n// c1\n/* c2 */\n"),
        "CC//"
    );
    // Real heredocs still open: PHP only with `<<<`, shells with `<<`.
    assert_eq!(
        gutter(PHP, "<?php\n$s = <<<EOT\n# x\nEOT;\n// c\n"),
        "CCCC/"
    );
    assert_eq!(gutter(PHP, "<?php\n$s = <<EOT;\n# c\n"), "CC/");
    assert_eq!(gutter(BASH, "cat <<EOF\n# x\nEOF\n# y\n"), "CCC/");
}

const MARKDOWN_DOC: &str = "---\ntitle: x\n# yaml comment\n---\n# Heading\n\n```rust\n// rust comment\nfn main() {}\n```\n\n```\nplain block\n```\n<!-- md comment -->\n";

#[test]
fn embedded_markdown_fences_and_front_matter() {
    assert_eq!(gutter(MARKDOWN, MARKDOWN_DOC), "CC/CC.C/CC.CCC/");
    let r = crate::scan_bytes(reg(), MARKDOWN, MARKDOWN_DOC.as_bytes(), &opts());
    assert_eq!(
        r.children.to_vec(),
        vec![(YAML, c(1, 1, 0, 0)), (RUST, c(1, 1, 0, 0))]
    );
    // A shorter fence does not close a longer one; `~~~` fences and aliases work.
    let src = "````md\n```\nnot closed\n````\n~~~py\n# c\n~~~\n";
    let r = crate::scan_bytes(reg(), MARKDOWN, src.as_bytes(), &opts());
    assert_eq!(
        r.children.to_vec(),
        vec![(MARKDOWN, c(2, 0, 0, 0)), (PYTHON, c(0, 1, 0, 0))]
    );
    // Unterminated fence runs to EOF.
    let r = crate::scan_bytes(reg(), MARKDOWN, b"```js\n// c\nx", &opts());
    assert_eq!(r.children.to_vec(), vec![(JAVASCRIPT, c(1, 1, 0, 0))]);
    assert_eq!(r.counts.lines(), 3);
}

#[test]
fn astro_front_matter_is_typescript() {
    let src = "---\nconst a: number = 1; // c\n---\n<h1>{a}</h1>\n";
    let r = crate::scan_bytes(reg(), ASTRO, src.as_bytes(), &opts());
    assert_eq!(r.children.to_vec(), vec![(TYPESCRIPT, c(1, 0, 0, 0))]);
}

#[test]
fn complexity_and_tokens_are_opt_in() {
    let src = "fn f() {\n    if a && b { } else if c { }\n    for x in y {}\n    while z || w {}\n    // if if if\n    let s = \"if while\";\n}\n";
    let off = crate::scan_bytes(reg(), RUST, src.as_bytes(), &opts());
    assert_eq!((off.complexity, off.tokens), (0, 0));
    let on = ScanOptions {
        compute_complexity: true,
        compute_tokens: true,
        ..opts()
    };
    let r = crate::scan_bytes(reg(), RUST, src.as_bytes(), &on);
    assert_eq!(r.complexity, 6);
    assert_eq!(r.tokens, crate::estimate_tokens(src.as_bytes()));
    assert_eq!(r.counts, off.counts);
    // Markup does not count complexity, but embedded code does.
    let html = "<p>if for while</p>\n<script>\nif (a) {}\n</script>\n";
    assert_eq!(
        crate::scan_bytes(reg(), HTML, html.as_bytes(), &on).complexity,
        1
    );
}

#[test]
fn minified_report_flag() {
    let min = format!("var a=1;{}", "b=a+1;".repeat(100));
    let r = crate::scan_bytes(reg(), JAVASCRIPT, min.as_bytes(), &opts());
    assert!(r.is_minified);
    assert_eq!(r.class, FileClass::Minified);
    let r = crate::scan_bytes(reg(), MARKDOWN, b"# t\n", &opts());
    assert_eq!(r.class, FileClass::Docs);
}

// ---- streaming ---------------------------------------------------------------------------

fn stream(lang: LangId, chunks: &[&[u8]], cap: usize, o: ScanOptions) -> FileReport {
    let mut s = StreamingScanner::with_capacity(reg(), lang, o, cap);
    for ch in chunks {
        s.feed(ch);
    }
    s.finish()
}

/// Tricky fixtures, repeated so they span several streaming buffers.
fn fixtures() -> Vec<(LangId, Vec<u8>)> {
    let rust = format!(
        "{TRAVERSAL}/* a /* nested */ b */\nlet s = r##\"x \"# \"##; let c = '\"'; 'l: loop {{}}\n/// doc\nlet t = \"multi\nline // not\";\n"
    );
    let py = "def f():\n    \"\"\"Doc # x\n    more\"\"\"\n    s = '''a\n# b\n'''  # c\n    return (\n        \"\"\"arg\"\"\")\n";
    let js = "const a = `t ${ `n ${x}` } /* no`;\nconst r = /\\/*x/g; // c\nlet d = a / b;\n/** doc\n * x */\n";
    let ruby = "=begin\nc\n=end\nputs <<~EOS\n  # x\n  EOS\n# y\nx = 'a#b'\n";
    let perl = "my $x = 1;\n=pod\n\nDocs\n=cut\nprint <<\"END\";\n# body\nEND\n";
    let cpp = "auto s = R\"d(/* )\" */)d\";\nint n = 1'000; /* a */ /* b\nc */ x;\n";
    let mut out = vec![
        (RUST, rust.into_bytes()),
        (PYTHON, py.as_bytes().to_vec()),
        (JAVASCRIPT, js.as_bytes().to_vec()),
        (RUBY, ruby.as_bytes().to_vec()),
        (PERL, perl.as_bytes().to_vec()),
        (CPP, cpp.as_bytes().to_vec()),
        (HTML, HTML_DOC.as_bytes().to_vec()),
        (MARKDOWN, MARKDOWN_DOC.as_bytes().to_vec()),
        (JSON, b"{\n  \"a\": [1, 2],\n\n  \"b\": \"x\"\n}\n".to_vec()),
        (INI, b"; c\n[s]\nk = v\n\n# d\n".to_vec()),
        (LUA, b"--[[ a\n b ]] x = 1\n-- c\ns = \"--\"\n".to_vec()),
        (VUE, VUE_MULTILINE_TAGS.as_bytes().to_vec()),
        (
            RUST,
            b"let a = br##\"x\n// \"# y\n\"##; if b {}\n// c\n".to_vec(),
        ),
    ];
    for (_, data) in &mut out {
        let unit = data.clone();
        while data.len() < 1500 {
            data.extend_from_slice(&unit);
        }
    }
    out
}

#[test]
fn streaming_matches_whole_scan_at_every_split() {
    let o = ScanOptions {
        compute_tokens: true,
        compute_complexity: true,
        ..opts()
    };
    let cap = 2 * (LA + LB) + 1;
    for (lang, data) in fixtures() {
        let whole = crate::scan_bytes(reg(), lang, &data, &o);
        for k in 0..=data.len() {
            let got = stream(lang, &[&data[..k], &data[k..]], cap, o);
            assert_eq!(got, whole, "{} split at {k}", reg().name(lang));
        }
    }
}

#[test]
fn streaming_matches_with_tiny_chunks_and_odd_buffers() {
    let o = ScanOptions {
        compute_tokens: true,
        compute_complexity: true,
        ..opts()
    };
    for (lang, data) in fixtures() {
        let whole = crate::scan_bytes(reg(), lang, &data, &o);
        for cap in [577, 640, 777, 1024, STREAM_BUF] {
            for size in [1, 3, 7, 64, 257] {
                let chunks: Vec<&[u8]> = data.chunks(size).collect();
                let got = stream(lang, &chunks, cap, o);
                assert_eq!(got, whole, "{} cap {cap} chunk {size}", reg().name(lang));
            }
        }
    }
}

#[test]
fn streaming_handles_boms_utf16_and_binary() {
    let utf8 = "\u{feff}// c\nx\n".as_bytes();
    let le = utf16("// c\nlet x = \"é😀\";\n", false);
    let be = utf16("/* a\n b */ x\n", true);
    let bin = b"abc\0def\n".to_vec();
    for data in [utf8.to_vec(), le, be, bin] {
        let whole = crate::scan_bytes(reg(), RUST, &data, &opts());
        for k in 0..=data.len() {
            let got = stream(RUST, &[&data[..k], &data[k..]], STREAM_BUF, opts());
            assert_eq!(got, whole, "split at {k} of {data:?}");
        }
        let ones: Vec<&[u8]> = data.chunks(1).collect();
        assert_eq!(stream(RUST, &ones, STREAM_BUF, opts()), whole);
    }
}

#[test]
fn streaming_huge_newline_free_input_uses_constant_memory() {
    const TOTAL: usize = 50 * 1024 * 1024;
    let chunk = vec![b'a'; 64 * 1024];
    // Code, an unterminated string, and an unterminated block comment: one 50 MB line each.
    for (prefix, want) in [
        (&b""[..], LineClass::Code),
        (b"x = \"", LineClass::Code),
        (b"/*", LineClass::Comment),
    ] {
        let mut s = StreamingScanner::new(reg(), JAVASCRIPT, opts());
        s.feed(prefix);
        let mut fed = prefix.len();
        while fed < TOTAL {
            s.feed(&chunk);
            fed += chunk.len();
            assert!(
                s.buf.capacity() <= STREAM_BUF,
                "buffer grew to {}",
                s.buf.capacity()
            );
            assert!(s.decoded.capacity() == 0);
        }
        let r = s.finish();
        let mut want_counts = Counts::default();
        want_counts.add_line(want);
        assert_eq!(r.counts, want_counts);
        assert_eq!(r.bytes, fed as u64);
    }
}

#[test]
fn raw_and_template_triggers_match_scalar_and_streaming_at_buffer_boundary() {
    let rust_cases = [
        "r\"text \\\"\n// comment after raw quote\n",
        "r#\"text \"\n// raw body\n\"#\n// comment\n",
        "br#\"text \"\n// raw body\n\"#\n// comment\n",
        "cr#\"text \"\n// raw body\n\"#\n// comment\n",
        "r##\"text \"#\n// raw body\n\"##\n// comment\n",
        "foo_r\"text \\\"\n// regular string body\n\"\n// comment\n",
        "ifr\"text\"\n// malformed prefix with a legacy complexity count\n",
    ];
    let cpp_cases = [
        "R\"(text \"\n// raw body\n)\"\n// comment\n",
        "R\"delim(text \"\n// raw body\n)delim\"\n// comment\n",
        "u8R\"(text \"\n// raw body\n)\"\n// comment\n",
        "LR\"(text \"\n// raw body\n)\"\n// comment\n",
        "fooR\"(text \"\n// ordinary comment\n",
        "ifR\"(text \"\n// malformed prefix with a legacy complexity count\n",
    ];
    let csharp_cases = [
        "@\"text \"\"\n// verbatim body\n\"\n// comment\n",
        "$@\"text \"\"\n// verbatim body\n\"\n// comment\n",
        "@$\"text \"\"\n// verbatim body\n\"\n// comment\n",
    ];
    let template = [
        "} } { `a ${ { b: `c ${d}` } /* inline */\n// interpolation comment\n } e\n// template text`\n// comment\n",
    ];
    let check = |lang, src: &str, offset: isize| {
        let start = (STREAM_BUF - LA).checked_add_signed(offset).unwrap();
        let mut data = vec![b' '; start];
        data.extend_from_slice(src.as_bytes());
        data.extend_from_slice(b"// trailing comment\n");
        for complexity in [false, true] {
            let o = ScanOptions {
                compute_complexity: complexity,
                compute_tokens: true,
                ..opts()
            };
            let (whole, expected_lines) = crate::scan_lines(reg(), lang, &data, &o);
            let mut scalar = Core::new(reg(), reg().syntax(lang), true, false, complexity);
            let mut out = Out {
                counts: Counts::default(),
                children: SmallVec::new(),
                lines: Some(Vec::new()),
                split: false,
            };
            let (pos, enter) =
                scalar.run_with_search::<true, _>(&data, 0, data.len(), &mut ParentSink(&mut out));
            assert_eq!(pos, data.len());
            assert!(enter.is_none());
            assert_eq!(
                out.lines.unwrap(),
                expected_lines,
                "{lang:?} {src:?} {offset}"
            );
            assert_eq!(out.counts, whole.counts);
            assert_eq!(scalar.complexity, whole.complexity);
            for chunk in [1, 3, 7, 16, 64] {
                let mut scanner = StreamingScanner::new(reg(), lang, o);
                for bytes in data.chunks(chunk) {
                    scanner.feed(bytes);
                }
                assert_eq!(scanner.finish(), whole, "{lang:?} {src:?} {offset} {chunk}");
            }
        }
    };

    for (lang, cases) in [
        (RUST, &rust_cases[..]),
        (CPP, &cpp_cases[..]),
        (CSHARP, &csharp_cases[..]),
        (JAVASCRIPT, &template[..]),
        (TYPESCRIPT, &template[..]),
    ] {
        for src in cases {
            for offset in [-4, -1, 0, 1] {
                check(lang, src, offset);
            }
        }
    }
    for hashes in [31, 32, 33, W - 2, W - 1] {
        let hash = "#".repeat(hashes);
        let src = format!("r{hash}\"start \"\n// body\n\"{hash}\n// comment\n");
        check(RUST, &src, -1);
    }
}

#[test]
fn template_scanner_preserves_saturating_brace_depth() {
    let template = "`a ${{x} y\n// code`\n";
    let shallow = "{".repeat(100) + template;
    let src = "{".repeat(u16::MAX as usize - 1) + template;
    // The inner brace saturates the depth, so the first closing brace ends the interpolation.
    assert_eq!(gutter(JAVASCRIPT, &shallow), "C/");
    assert_eq!(gutter(JAVASCRIPT, &src), "CC");
    let whole = crate::scan_bytes(reg(), JAVASCRIPT, src.as_bytes(), &opts());
    assert_eq!(
        stream(JAVASCRIPT, &[src.as_bytes()], STREAM_BUF, opts()),
        whole
    );
}

#[test]
fn overlay_openers_still_take_precedence_over_lexer_quirks() {
    let registry = Registry::with_user_toml(
        r##"
[[language]]
name = "Overlay"
extensions = ["example"]
line_comments = [" #"]
block_comments = [['r"', "END"]]
strings = ['"']
quirks = ["rust_raw"]
"##,
    )
    .unwrap();
    let lang = registry
        .detect(std::path::Path::new("a.example"), b"")
        .unwrap();
    let data = b" # comment\nr\"first\nsecond\nEND\n";
    let (_, lines) = crate::scan_lines(&registry, lang, data, &opts());
    assert_eq!(lines, [LineClass::Comment; 4]);
}

#[test]
fn prechecked_text_retains_encoding_and_minification_rules() {
    for ending in ["", "\n", "\r\n"] {
        for len in [127, 128, 253, 254, 255, 256, 257, 16_383, 16_384, 16_385] {
            let src = format!("{}{}", "x".repeat(len), ending);
            let bom = [b"\xef\xbb\xbf", src.as_bytes()].concat();
            for data in [utf16(&src, false), utf16(&src, true), src.into_bytes(), bom] {
                let report = crate::scan_bytes(reg(), JAVASCRIPT, &data, &opts());
                assert_eq!(
                    crate::scan_text_bytes(reg(), JAVASCRIPT, &data, &opts(), true),
                    report
                );
                assert!(
                    !crate::scan_text_bytes(reg(), JAVASCRIPT, &data, &opts(), false).is_minified
                );
            }
        }
    }
    // The legacy char-literal heuristic can consume an LF in malformed UTF-8.
    let mut malformed = b"'\xe2\nx'".to_vec();
    malformed.resize(508, b'x');
    let report = crate::scan_bytes(reg(), RUST, &malformed, &opts());
    assert_eq!(report.counts.lines(), 1);
    assert!(!report.is_minified);
}

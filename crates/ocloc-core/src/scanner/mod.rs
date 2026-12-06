//! Byte scanner: three tiers selected per language (plain, line-comment-only, full state
//! machine), embedded-language regions, encoding handling, and O(1)-memory streaming.

mod core;
pub(crate) mod simd;
pub(crate) mod tokens;

use memchr::memchr;
use smallvec::SmallVec;

use self::core::{Core, Enter, LB, RegionEnd, Sink, W, at_line_start, is_fence_line};
use crate::lang::classify::{MinifyStats, class_for_category, minify_applies};
use crate::{
    Counts, DocstringMode, EmbeddedMode, FileClass, FileReport, LangId, LineClass, Registry,
    ScanOptions,
};
use tokens::TokenCounter;

/// Bytes kept unconsumed after `limit` while streaming (`>= W + REGION_MARGIN`).
const LA: usize = 256;
/// Region-end search never hands a child bytes within this distance of a non-final buffer
/// end (a partial `</script` could start there).
const REGION_MARGIN: usize = 16;
/// Streaming buffer size (fixed; independent of input size).
const STREAM_BUF: usize = 64 * 1024;
const _: () = assert!(LA >= W + REGION_MARGIN && STREAM_BUF > 2 * (LA + LB));

const BINARY_WINDOW: usize = 8000;

/// NUL byte in the first 8000 bytes, unless the data starts with a UTF-16 BOM.
pub fn is_binary(sample: &[u8]) -> bool {
    if utf16_bom(sample).is_some() {
        return false;
    }
    memchr(0, &sample[..sample.len().min(BINARY_WINDOW)]).is_some()
}

/// `Some(big_endian)` if `data` starts with a UTF-16 BOM.
fn utf16_bom(data: &[u8]) -> Option<bool> {
    match data {
        [0xFF, 0xFE, ..] => Some(false),
        [0xFE, 0xFF, ..] => Some(true),
        _ => None,
    }
}

// ---- line output ---------------------------------------------------------------------------

struct Out {
    counts: Counts,
    children: SmallVec<[(LangId, Counts); 2]>,
    lines: Option<Vec<LineClass>>,
    split: bool,
}

impl Out {
    fn parent_line(&mut self, c: LineClass) {
        self.counts.add_line(c);
        if let Some(l) = &mut self.lines {
            l.push(c);
        }
    }

    fn child_line(&mut self, lang: Option<LangId>, c: LineClass) {
        let Some(lang) = lang else {
            return self.parent_line(c);
        };
        match self.children.iter_mut().find(|(l, _)| *l == lang) {
            Some((_, counts)) => counts.add_line(c),
            None => {
                let mut counts = Counts::default();
                counts.add_line(c);
                self.children.push((lang, counts));
            }
        }
        if !self.split {
            self.counts.add_line(c);
        }
        if let Some(l) = &mut self.lines {
            l.push(c);
        }
    }
}

struct ParentSink<'a>(&'a mut Out);

impl Sink for ParentSink<'_> {
    fn line(&mut self, c: LineClass) {
        self.0.parent_line(c);
    }
}

struct ChildSink<'a> {
    out: &'a mut Out,
    lang: Option<LangId>,
    first_line: &'a mut bool,
}

impl Sink for ChildSink<'_> {
    fn line(&mut self, c: LineClass) {
        if *self.first_line {
            // The line holding the opening tag belongs to the parent.
            *self.first_line = false;
            self.out.parent_line(LineClass::Code);
        } else {
            self.out.child_line(self.lang, c);
        }
    }
}

// ---- driver --------------------------------------------------------------------------------

struct Child<'r> {
    core: Core<'r>,
    lang: Option<LangId>,
    end: RegionEnd,
    first_line: bool,
}

/// Parent lexer plus at most one active embedded region.
struct Lexer<'r> {
    reg: &'r Registry,
    opts: ScanOptions,
    parent: Core<'r>,
    child: Option<Child<'r>>,
    complexity: u32,
    out: Out,
}

impl<'r> Lexer<'r> {
    fn new(reg: &'r Registry, lang: LangId, opts: ScanOptions, want_lines: bool) -> Self {
        let embed = opts.embedded != EmbeddedMode::Ignore;
        Self {
            reg,
            opts,
            parent: Core::new(
                reg,
                reg.syntax(lang),
                docstrings(opts),
                embed,
                opts.compute_complexity,
            ),
            child: None,
            complexity: 0,
            out: Out {
                counts: Counts::default(),
                children: SmallVec::new(),
                lines: want_lines.then(Vec::new),
                split: opts.embedded == EmbeddedMode::Split,
            },
        }
    }

    /// Processes decisions at positions `p < limit`; returns the first unconsumed position.
    /// `fin` means `buf` ends at end of input.
    fn run(&mut self, buf: &[u8], mut p: usize, limit: usize, fin: bool) -> usize {
        while p < limit {
            let Some(child) = &mut self.child else {
                let (np, enter) = self
                    .parent
                    .run(buf, p, limit, &mut ParentSink(&mut self.out));
                p = np;
                match enter {
                    Some(e) => self.open(e),
                    None => break,
                }
                continue;
            };
            let (seg_end, closed) = region_end(child.end, buf, p, fin);
            let child_limit = limit.min(seg_end);
            if p < child_limit {
                let mut sink = ChildSink {
                    out: &mut self.out,
                    lang: child.lang,
                    first_line: &mut child.first_line,
                };
                p = child.core.run(&buf[..seg_end], p, child_limit, &mut sink).0;
            }
            if !closed || p < seg_end {
                break;
            }
            p = self.close(buf, seg_end);
        }
        p
    }

    fn open(&mut self, e: Enter) {
        let syn = self.reg.syntax(e.lang.unwrap_or(LangId::UNKNOWN));
        self.child = Some(Child {
            core: Core::new(
                self.reg,
                syn,
                docstrings(self.opts),
                false,
                self.opts.compute_complexity,
            ),
            lang: e.lang,
            end: e.end,
            first_line: e.first_line,
        });
    }

    /// Ends the active region at `at`; returns where the parent resumes.
    fn close(&mut self, buf: &[u8], at: usize) -> usize {
        let child = self.child.take().expect("active region");
        self.complexity += child.core.complexity;
        if !child.first_line {
            self.parent.flags = 0;
        }
        match child.end {
            // The parent lexes `</script>` itself.
            RegionEnd::Tag(_) => at,
            // The closing fence line is a parent code line.
            RegionEnd::Fence { .. } => match memchr(b'\n', &buf[at..]) {
                Some(i) => {
                    self.out.parent_line(LineClass::Code);
                    at + i + 1
                }
                None => {
                    self.parent.mark_code();
                    buf.len()
                }
            },
        }
    }

    /// Emits the final unterminated line, if any.
    fn finish(mut self, has_partial_line: bool) -> (Out, u32) {
        if has_partial_line {
            match &mut self.child {
                Some(child) => {
                    let c = child.core.class();
                    ChildSink {
                        out: &mut self.out,
                        lang: child.lang,
                        first_line: &mut child.first_line,
                    }
                    .line(c);
                }
                None => {
                    let c = self.parent.class();
                    self.out.parent_line(c);
                }
            }
        }
        let child_cx = self.child.as_ref().map_or(0, |c| c.core.complexity);
        (
            self.out,
            self.complexity + self.parent.complexity + child_cx,
        )
    }
}

fn docstrings(opts: ScanOptions) -> bool {
    opts.docstrings == DocstringMode::Comment
}

/// Finds where the active region ends, searching from `p`.
/// Returns `(segment_end, closed)`: when `closed`, the region ends exactly at
/// `segment_end`; otherwise the child may consume up to `segment_end` and must wait for
/// more input (or `fin`).
fn region_end(end: RegionEnd, buf: &[u8], p: usize, fin: bool) -> (usize, bool) {
    let len = buf.len();
    let open_end = if fin {
        len
    } else {
        len.saturating_sub(REGION_MARGIN).max(p)
    };
    match end {
        RegionEnd::Tag(name) => {
            let mut i = p;
            while let Some(k) = memchr(b'<', &buf[i..]) {
                let at = i + k;
                let need = at + 2 + name.len();
                if need > len {
                    return if fin { (len, false) } else { (at, false) };
                }
                if buf[at + 1] == b'/' && buf[at + 2..need].eq_ignore_ascii_case(name) {
                    return (at, true);
                }
                i = at + 1;
            }
            (open_end, false)
        }
        RegionEnd::Fence { ch, len: n } => {
            let mut q = if at_line_start(buf, p) {
                p
            } else {
                match memchr(b'\n', &buf[p..]) {
                    Some(i) => p + i + 1,
                    None => return (open_end, false),
                }
            };
            loop {
                if q >= len {
                    return (len, false);
                }
                let w = &buf[q..len.min(q + W)];
                // Decidable once the whole line (or a full window) is visible.
                let complete = fin || w.len() == W || memchr(b'\n', w).is_some();
                if !complete {
                    return (q, false);
                }
                let exact = ch == b'-';
                if is_fence_line(w, ch, n, exact)
                    && (memchr(b'\n', w).is_some() || (fin && q + w.len() == len))
                {
                    return (q, true);
                }
                match memchr(b'\n', &buf[q..]) {
                    Some(i) => q += i + 1,
                    None => return (len, false),
                }
            }
        }
    }
}

// ---- whole-buffer scanning -----------------------------------------------------------------

fn finish_report_minified(
    reg: &Registry,
    lang: LangId,
    out: &Out,
    complexity: u32,
    bytes: u64,
    tokens: u64,
    is_minified: bool,
) -> FileReport {
    let cat = reg.category(lang);
    FileReport {
        lang,
        class: if is_minified {
            FileClass::Minified
        } else {
            class_for_category(cat)
        },
        counts: out.counts,
        bytes,
        children: out.children.clone(),
        tokens,
        complexity,
        is_binary: false,
        is_minified,
    }
}

fn finish_report(
    reg: &Registry,
    lang: LangId,
    out: &Out,
    complexity: u32,
    bytes: u64,
    tokens: u64,
    minify: MinifyStats,
) -> FileReport {
    let cat = reg.category(lang);
    let is_minified = minify_applies(cat) && minify.is_minified(bytes);
    finish_report_minified(reg, lang, out, complexity, bytes, tokens, is_minified)
}

fn binary_report(lang: LangId, bytes: u64) -> FileReport {
    FileReport {
        lang,
        class: FileClass::Source,
        counts: Counts::default(),
        bytes,
        children: SmallVec::new(),
        tokens: 0,
        complexity: 0,
        is_binary: true,
        is_minified: false,
    }
}

pub(crate) fn scan(
    reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
    want_lines: bool,
) -> (FileReport, Vec<LineClass>) {
    scan_inner(reg, lang, data, opts, want_lines, true, true)
}

pub(crate) fn scan_text(
    reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
    check_minify: bool,
) -> FileReport {
    scan_inner(reg, lang, data, opts, false, false, check_minify).0
}

fn scan_inner(
    reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
    want_lines: bool,
    check_binary: bool,
    check_minify: bool,
) -> (FileReport, Vec<LineClass>) {
    let bytes = data.len() as u64;
    if let Some(be) = utf16_bom(data) {
        let mut dec = Utf16 {
            big_endian: be,
            odd: None,
            high: None,
        };
        let mut text = Vec::with_capacity(data.len());
        dec.decode(&data[2..], &mut text);
        dec.finish(&mut text);
        let (mut report, lines) =
            scan_inner(reg, lang, &text, opts, want_lines, true, check_minify);
        report.bytes = bytes;
        return (report, lines);
    }
    if check_binary && is_binary(data) {
        return (binary_report(lang, bytes), Vec::new());
    }
    let body = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let mut lx = Lexer::new(reg, lang, *opts, want_lines);
    lx.parent.enable_outer_template_matcher(body);
    lx.run(body, 0, body.len(), true);
    let emits_physical_lines = lx.parent.emits_physical_lines();
    let (mut out, complexity) = lx.finish(body.last().is_some_and(|&b| b != b'\n'));
    let tokens = if opts.compute_tokens {
        tokens::estimate_tokens(body)
    } else {
        0
    };
    let known_lines = emits_physical_lines.then_some(out.counts.lines() as usize);
    let is_minified = check_minify
        && minify_applies(reg.category(lang))
        && MinifyStats::is_minified_with_lines(body, bytes, known_lines);
    let report = finish_report_minified(reg, lang, &out, complexity, bytes, tokens, is_minified);
    (report, out.lines.take().unwrap_or_default())
}

// ---- streaming -----------------------------------------------------------------------------

/// Incremental UTF-16 to UTF-8 transcoder state.
struct Utf16 {
    big_endian: bool,
    odd: Option<u8>,
    high: Option<u16>,
}

impl Utf16 {
    fn decode(&mut self, chunk: &[u8], out: &mut Vec<u8>) {
        let mut push = |c: char| {
            let mut b = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        };
        let mut iter = chunk.iter().copied();
        loop {
            let (a, b) = match self.odd.take() {
                Some(a) => match iter.next() {
                    Some(b) => (a, b),
                    None => {
                        self.odd = Some(a);
                        return;
                    }
                },
                None => match (iter.next(), iter.next()) {
                    (Some(a), Some(b)) => (a, b),
                    (Some(a), None) => {
                        self.odd = Some(a);
                        return;
                    }
                    _ => return,
                },
            };
            let unit = if self.big_endian {
                u16::from_be_bytes([a, b])
            } else {
                u16::from_le_bytes([a, b])
            };
            match (self.high.take(), unit) {
                (None, 0xD800..=0xDBFF) => self.high = Some(unit),
                (Some(h), 0xDC00..=0xDFFF) => {
                    let cp = 0x10000 + ((u32::from(h) - 0xD800) << 10) + (u32::from(unit) - 0xDC00);
                    push(char::from_u32(cp).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                (h, u) => {
                    if h.is_some() {
                        push(char::REPLACEMENT_CHARACTER);
                    }
                    match u {
                        0xD800..=0xDBFF => self.high = Some(u),
                        _ => push(
                            char::from_u32(u32::from(u)).unwrap_or(char::REPLACEMENT_CHARACTER),
                        ),
                    }
                }
            }
        }
    }

    fn finish(&mut self, out: &mut Vec<u8>) {
        if self.high.take().is_some() || self.odd.take().is_some() {
            out.extend_from_slice("\u{FFFD}".as_bytes());
        }
    }
}

enum Encoding {
    /// Fewer than 3 bytes seen; BOM undecided.
    Undecided,
    Utf8,
    Utf16(Utf16),
}

/// Resumable streaming scanner for very large files, in O(1) memory.
///
/// Uses the same lexer as `scan_bytes` over a fixed-size window (64 KiB buffer plus a small
/// lookahead tail and lookbehind history), so any chunking of the input produces the same
/// report as scanning it whole. There is no line buffer: a single 50 MB line uses the same
/// memory as a short file.
pub struct StreamingScanner<'a> {
    reg: &'a Registry,
    lang: LangId,
    opts: ScanOptions,
    lexer: Lexer<'a>,
    /// `buf[..hist]` is lookbehind history; `buf[hist..]` is unconsumed input.
    buf: Vec<u8>,
    hist: usize,
    head: [u8; 3],
    head_len: usize,
    encoding: Encoding,
    /// Scratch for UTF-16 decoding (bounded by the chunk size, reused).
    decoded: Vec<u8>,
    bytes: u64,
    /// Bytes of (decoded, BOM-stripped) text fed to the lexer.
    text_bytes: u64,
    last: u8,
    binary: bool,
    tokens: Option<TokenCounter>,
    minify: MinifyStats,
    /// Fixed buffer size (`STREAM_BUF`; smaller in tests to exercise chunk boundaries).
    cap: usize,
}

impl<'a> StreamingScanner<'a> {
    pub fn new(reg: &'a Registry, lang: LangId, opts: ScanOptions) -> Self {
        Self::with_capacity(reg, lang, opts, STREAM_BUF)
    }

    fn with_capacity(reg: &'a Registry, lang: LangId, opts: ScanOptions, cap: usize) -> Self {
        assert!(cap > 2 * (LA + LB), "streaming buffer too small");
        Self {
            cap,
            reg,
            lang,
            opts,
            lexer: Lexer::new(reg, lang, opts, false),
            buf: Vec::with_capacity(cap),
            hist: 0,
            head: [0; 3],
            head_len: 0,
            encoding: Encoding::Undecided,
            decoded: Vec::new(),
            bytes: 0,
            text_bytes: 0,
            last: b'\n',
            binary: false,
            tokens: opts.compute_tokens.then(TokenCounter::default),
            minify: MinifyStats::default(),
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        // Raw offset of `chunk[0]` in the input.
        let mut offset = self.bytes;
        self.bytes += chunk.len() as u64;
        if self.binary {
            return;
        }
        let mut chunk = chunk;
        if let Encoding::Undecided = self.encoding {
            let take = (3 - self.head_len).min(chunk.len());
            self.head[self.head_len..self.head_len + take].copy_from_slice(&chunk[..take]);
            self.head_len += take;
            chunk = &chunk[take..];
            offset += take as u64;
            if self.head_len < 3 {
                return;
            }
            self.decide_encoding();
            if self.binary {
                return;
            }
        }
        // Same rule as `is_binary`: NUL in the first 8000 raw bytes (UTF-16 exempt).
        if matches!(self.encoding, Encoding::Utf8) && offset < BINARY_WINDOW as u64 {
            let n = (BINARY_WINDOW as u64 - offset) as usize;
            if memchr(0, &chunk[..chunk.len().min(n)]).is_some() {
                self.binary = true;
                return;
            }
        }
        self.feed_raw(chunk);
    }

    fn decide_encoding(&mut self) {
        let head = self.head;
        let head = &head[..self.head_len];
        match utf16_bom(head) {
            Some(big_endian) => {
                let mut dec = Utf16 {
                    big_endian,
                    odd: None,
                    high: None,
                };
                let mut out = Vec::new();
                dec.decode(&head[2..], &mut out);
                self.encoding = Encoding::Utf16(dec);
                self.push_text(&out);
            }
            None => {
                self.encoding = Encoding::Utf8;
                if memchr(0, head).is_some() {
                    self.binary = true;
                    return;
                }
                self.push_text(head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head));
            }
        }
    }

    fn feed_raw(&mut self, chunk: &[u8]) {
        match &mut self.encoding {
            Encoding::Utf16(dec) => {
                let mut out = std::mem::take(&mut self.decoded);
                out.clear();
                dec.decode(chunk, &mut out);
                self.push_text(&out);
                self.decoded = out;
            }
            _ => self.push_text(chunk),
        }
    }

    /// Appends decoded UTF-8 text, lexing whenever the fixed buffer fills.
    fn push_text(&mut self, mut text: &[u8]) {
        if text.is_empty() {
            return;
        }
        self.text_bytes += text.len() as u64;
        self.last = text[text.len() - 1];
        if let Some(t) = &mut self.tokens {
            t.feed(text);
        }
        self.minify.feed(text);
        while !text.is_empty() {
            let take = (self.cap - self.buf.len()).min(text.len());
            self.buf.extend_from_slice(&text[..take]);
            text = &text[take..];
            if self.buf.len() == self.cap {
                self.process(false);
            }
        }
    }

    fn process(&mut self, fin: bool) {
        let len = self.buf.len();
        let limit = if fin { len } else { len.saturating_sub(LA) };
        if limit <= self.hist {
            return;
        }
        let p = self.lexer.run(&self.buf, self.hist, limit, fin);
        let keep = p.saturating_sub(LB);
        self.buf.drain(..keep);
        self.hist = p - keep;
    }

    pub fn finish(mut self) -> FileReport {
        if let Encoding::Undecided = self.encoding {
            self.decide_encoding();
        }
        if self.binary {
            return binary_report(self.lang, self.bytes);
        }
        if let Encoding::Utf16(dec) = &mut self.encoding {
            let mut out = Vec::new();
            dec.finish(&mut out);
            self.push_text(&out);
        }
        self.process(true);
        let has_partial = self.text_bytes > 0 && self.last != b'\n';
        let (out, complexity) = self.lexer.finish(has_partial);
        let tokens = self.tokens.map_or(0, TokenCounter::finish);
        finish_report(
            self.reg,
            self.lang,
            &out,
            complexity,
            self.bytes,
            tokens,
            self.minify,
        )
    }

    /// Options this scanner was created with.
    pub fn options(&self) -> &ScanOptions {
        &self.opts
    }
}

#[cfg(test)]
mod tests;

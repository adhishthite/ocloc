//! Resumable byte-level lexer for one language region.
//!
//! `Core::run(buf, p, limit, sink)` processes decisions at positions `p < limit` and returns
//! the first unconsumed position. Every decision at `p` reads at most `W` bytes ahead
//! (`buf[p..p + W]`) and `LB` bytes behind. Plain-byte skips (`memchr` jumps) may run to
//! `buf.len()`. The streaming driver keeps `LA >= W + margin` bytes after `limit` and `LB`
//! bytes of history, so splitting the input at any byte yields identical results.

use memchr::{memchr, memchr2, memchr3};

use super::simd::CodeMatcher;
use crate::lang::langs;
use crate::lang::syntax::*;
use crate::{LangId, LineClass, Registry};

/// Maximum lookahead of a single decision.
pub(crate) const W: usize = 128;
/// Maximum lookbehind of a single decision.
pub(crate) const LB: usize = 32;

const TEMPLATE_SET: [bool; 256] = {
    let mut s = [false; 256];
    s[b'`' as usize] = true;
    s[b'\\' as usize] = true;
    s[b'$' as usize] = true;
    s[b'\n' as usize] = true;
    s
};
const TEMPLATE_MATCHER: CodeMatcher = CodeMatcher::new(&TEMPLATE_SET);

const CODE: u8 = 1;
const COMMENT: u8 = 2;
const DOC: u8 = 4;

const HEREDOC_MAX: usize = 32;
const CPP_DELIM_MAX: usize = 16;
const TEMPLATE_DEPTH: usize = 8;

pub(crate) trait Sink {
    fn line(&mut self, class: LineClass);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegionEnd {
    /// `</name` (ASCII case-insensitive), for HTML `<script>`/`<style>`.
    Tag(&'static [u8]),
    /// A line of at least `len` `ch` bytes (Markdown fences, front matter).
    Fence { ch: u8, len: u8 },
}

/// Request to start an embedded region at `at`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Enter {
    pub at: usize,
    /// `None` = unlabeled region (counted as parent code/blank).
    pub lang: Option<LangId>,
    pub end: RegionEnd,
    /// The region starts mid-line; that line belongs to the parent.
    pub first_line: bool,
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Code,
    LineComment,
    Block {
        idx: u8,
        depth: u16,
        doc: bool,
    },
    Str {
        q: u8,
        raw: bool,
    },
    Triple {
        q: u8,
        doc: bool,
    },
    RustRaw {
        hashes: u8,
    },
    CppRaw {
        delim: [u8; CPP_DELIM_MAX],
        len: u8,
    },
    Verbatim,
    Template,
    Regex {
        class: bool,
    },
    Heredoc(Heredoc),
    /// Column-0 delimited comment block (Ruby `=begin`/`=end`, Perl POD to `=cut`).
    ColBlock {
        pod: bool,
        closing: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct Heredoc {
    delim: [u8; HEREDOC_MAX],
    len: u8,
    indent: bool,
    closing: bool,
}

enum Step {
    To(usize),
    Enter(Enter),
}

pub(crate) struct Core<'r> {
    reg: &'r Registry,
    syn: &'r Syntax,
    set: &'r [bool; 256],
    /// Finds the next `set` byte (SIMD where the set is small).
    matcher: CodeMatcher,
    outer_template: bool,
    mode: Mode,
    pub(crate) flags: u8,
    esc_nl: bool,
    skipped_line_break: bool,
    pending_heredoc: Option<Heredoc>,
    pending_region: Option<(Option<LangId>, RegionEnd)>,
    tpl: [u16; TEMPLATE_DEPTH],
    tpl_n: u8,
    brace: u16,
    /// Python bracket depth (docstrings only at depth 0).
    depth: u16,
    docstrings: bool,
    embed: bool,
    cx: bool,
    hooks: bool,
    pub(crate) complexity: u32,
}

#[inline]
pub(crate) fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c')
}

#[inline]
fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

#[inline]
fn window(buf: &[u8], p: usize) -> &[u8] {
    &buf[p..buf.len().min(p + W)]
}

/// `p == 0` is only possible at the true start of input (the driver keeps history).
#[inline]
pub(crate) fn at_line_start(buf: &[u8], p: usize) -> bool {
    p == 0 || buf[p - 1] == b'\n'
}

fn has_non_ws(s: &[u8]) -> bool {
    s.iter().any(|&b| !is_ws(b))
}

fn is_branch_keyword(w: &[u8]) -> bool {
    matches!(
        w,
        b"if"
            | b"elif"
            | b"elsif"
            | b"elseif"
            | b"for"
            | b"foreach"
            | b"while"
            | b"until"
            | b"unless"
            | b"case"
            | b"when"
            | b"catch"
            | b"except"
            | b"rescue"
            | b"guard"
            | b"and"
            | b"or"
    )
}

impl<'r> Core<'r> {
    pub(crate) fn new(
        reg: &'r Registry,
        syn: &'r Syntax,
        docstrings: bool,
        embed: bool,
        complexity: bool,
    ) -> Self {
        let cx = complexity && syn.programming && syn.tier == Tier::Full;
        let embed = embed && syn.embedded != Embedded::None;
        Self {
            reg,
            syn,
            set: syn.code_set(cx),
            matcher: syn.code_matcher(cx),
            outer_template: false,
            mode: Mode::Code,
            flags: 0,
            esc_nl: false,
            skipped_line_break: false,
            pending_heredoc: None,
            pending_region: None,
            tpl: [0; TEMPLATE_DEPTH],
            tpl_n: 0,
            brace: 0,
            depth: 0,
            docstrings,
            embed,
            cx,
            hooks: embed || syn.has(Q_RUBY_BLOCK | Q_POD),
            complexity: 0,
        }
    }

    /// Ignoring braces outside interpolations is equivalent while the absolute
    /// brace depth cannot saturate. Whole-buffer scans can bound it up front.
    pub(crate) fn enable_outer_template_matcher(&mut self, data: &[u8]) {
        if self.syn.builtin
            && self.syn.has(Q_TEMPLATE)
            && !self.cx
            && (data.len() <= u16::MAX as usize
                || memchr::memchr_iter(b'{', data).count() < u16::MAX as usize)
        {
            self.outer_template = true;
            self.matcher = self.syn.outer_code_matcher();
        }
    }

    /// Embedded regions or custom markers can consume newlines outside the
    /// regular line counter. A malformed char literal can also contain an LF.
    pub(crate) fn emits_physical_lines(&self) -> bool {
        self.syn.builtin && !self.embed && !self.skipped_line_break
    }

    pub(crate) fn class(&self) -> LineClass {
        if self.flags & CODE != 0 {
            LineClass::Code
        } else if self.flags & DOC != 0 {
            LineClass::DocComment
        } else if self.flags & COMMENT != 0 {
            LineClass::Comment
        } else {
            LineClass::Blank
        }
    }

    pub(crate) fn mark_code(&mut self) {
        self.flags |= CODE;
    }

    /// Returns `(next_position, region_to_enter)`.
    pub(crate) fn run<S: Sink>(
        &mut self,
        buf: &[u8],
        p: usize,
        limit: usize,
        sink: &mut S,
    ) -> (usize, Option<Enter>) {
        self.run_with_search::<false, S>(buf, p, limit, sink)
    }

    pub(crate) fn run_with_search<const SCALAR: bool, S: Sink>(
        &mut self,
        buf: &[u8],
        p: usize,
        limit: usize,
        sink: &mut S,
    ) -> (usize, Option<Enter>) {
        match self.syn.tier {
            Tier::Full => self.run_full::<SCALAR, S>(buf, p, limit, sink),
            _ => (self.run_simple(buf, p, limit, sink), None),
        }
    }

    // ---- tiers 0 and 1 ------------------------------------------------------------------

    fn run_simple<S: Sink>(
        &mut self,
        buf: &[u8],
        mut p: usize,
        limit: usize,
        sink: &mut S,
    ) -> usize {
        let line_tier = self.syn.tier == Tier::LineOnly;
        while p < limit {
            if self.flags == 0 {
                while p < limit && matches!(buf[p], b' ' | b'\t') {
                    p += 1;
                }
                if p >= limit {
                    break;
                }
                let b = buf[p];
                if b == b'\n' {
                    sink.line(LineClass::Blank);
                    p += 1;
                    continue;
                }
                if is_ws(b) {
                    p += 1;
                    continue;
                }
                self.flags = match line_tier
                    .then(|| self.line_marker(window(buf, p)))
                    .flatten()
                {
                    Some((_, true)) => COMMENT | DOC,
                    Some((_, false)) => COMMENT,
                    None => CODE,
                };
            }
            match memchr(b'\n', &buf[p..]) {
                Some(i) => {
                    sink.line(self.class());
                    self.flags = 0;
                    p += i + 1;
                }
                None => return buf.len(),
            }
        }
        p
    }

    // ---- tier 2 ---------------------------------------------------------------------------

    fn run_full<const SCALAR: bool, S: Sink>(
        &mut self,
        buf: &[u8],
        mut p: usize,
        limit: usize,
        sink: &mut S,
    ) -> (usize, Option<Enter>) {
        let end = buf.len();
        if self.hooks && p < limit && matches!(self.mode, Mode::Code) && at_line_start(buf, p) {
            self.line_start(buf, p);
        }
        while p < limit {
            match self.mode {
                Mode::Code => {
                    let set = self.set;
                    if self.flags & CODE == 0 {
                        // First plain non-whitespace byte makes a code line.
                        while p < limit && !set[buf[p] as usize] {
                            let b = buf[p];
                            p += 1;
                            if !is_ws(b) {
                                self.flags |= CODE;
                                break;
                            }
                        }
                    }
                    if self.flags & CODE != 0 {
                        // The line is code: only `matcher` bytes matter until the next decision.
                        let rest = &buf[p..limit];
                        let hit = if SCALAR {
                            rest.iter().position(|&b| set[b as usize])
                        } else {
                            self.matcher.find(rest, set)
                        };
                        p += hit.unwrap_or(rest.len());
                    }
                    if p >= limit {
                        break;
                    }
                    if buf[p] == b'\n' {
                        p += 1;
                        if let Some(enter) = self.newline(sink, p) {
                            return (p, Some(enter));
                        }
                        if self.hooks && p < limit && matches!(self.mode, Mode::Code) {
                            self.line_start(buf, p);
                        }
                        continue;
                    }
                    match self.code_special(buf, p) {
                        Step::To(np) => p = np,
                        Step::Enter(e) => {
                            // A multi-line opening tag (`<script\n  setup\n>`): every line
                            // but the last is a parent code line; the last one is emitted by
                            // the child's first-line handling.
                            for _ in memchr::memchr_iter(b'\n', &buf[p..e.at]) {
                                sink.line(LineClass::Code);
                            }
                            return (e.at, Some(e));
                        }
                    }
                }
                Mode::LineComment => match memchr(b'\n', &buf[p..]) {
                    // The newline itself is handled in code mode.
                    Some(i) => {
                        p += i;
                        self.mode = Mode::Code;
                    }
                    None => p = end,
                },
                Mode::Block { idx, depth, doc } => {
                    let (open, close) = self.syn.block()[idx as usize];
                    let bits = if doc { COMMENT | DOC } else { COMMENT };
                    let rest = &buf[p..];
                    let found = if self.syn.nested {
                        memchr3(close.first(), open.first(), b'\n', rest)
                    } else {
                        memchr2(close.first(), b'\n', rest)
                    };
                    let f = found.map_or(end, |i| p + i);
                    self.mark(buf, p, f, bits);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    let w = window(buf, p);
                    if w[0] == b'\n' {
                        p += 1;
                        if let Some(enter) = self.newline(sink, p) {
                            return (p, Some(enter));
                        }
                    } else if close.matches(w) {
                        self.flags |= bits;
                        p += close.len();
                        self.mode = if depth <= 1 {
                            Mode::Code
                        } else {
                            Mode::Block {
                                idx,
                                depth: depth - 1,
                                doc,
                            }
                        };
                    } else if self.syn.nested && open.matches(w) {
                        self.flags |= bits;
                        p += open.len();
                        self.mode = Mode::Block {
                            idx,
                            depth: depth.saturating_add(1),
                            doc,
                        };
                    } else {
                        self.flags |= bits;
                        p += 1;
                    }
                }
                Mode::Str { q, raw } => {
                    let rest = &buf[p..];
                    let found = if raw {
                        memchr2(q, b'\n', rest)
                    } else {
                        memchr3(q, b'\\', b'\n', rest)
                    };
                    let f = found.map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    match buf[p] {
                        b'\n' => {
                            p += 1;
                            if let Some(enter) = self.newline(sink, p) {
                                return (p, Some(enter));
                            }
                        }
                        b'\\' => p = self.escape(buf, p, CODE),
                        _ => {
                            self.flags |= CODE;
                            p += 1;
                            self.mode = Mode::Code;
                        }
                    }
                }
                Mode::Triple { q, doc } => {
                    let bits = if doc { COMMENT | DOC } else { CODE };
                    let f = memchr3(q, b'\\', b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, bits);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    match buf[p] {
                        b'\n' => {
                            p += 1;
                            if let Some(enter) = self.newline(sink, p) {
                                return (p, Some(enter));
                            }
                        }
                        b'\\' => p = self.escape(buf, p, bits),
                        _ => {
                            self.flags |= bits;
                            if window(buf, p).starts_with(&[q, q, q]) {
                                p += 3;
                                self.mode = Mode::Code;
                            } else {
                                p += 1;
                            }
                        }
                    }
                }
                Mode::RustRaw { hashes } => {
                    let f = memchr2(b'"', b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    if buf[p] == b'\n' {
                        p += 1;
                        if let Some(enter) = self.newline(sink, p) {
                            return (p, Some(enter));
                        }
                        continue;
                    }
                    self.flags |= CODE;
                    let h = hashes as usize;
                    let w = window(buf, p);
                    if w.len() > h && w[1..=h].iter().all(|&b| b == b'#') {
                        p += 1 + h;
                        self.mode = Mode::Code;
                    } else {
                        p += 1;
                    }
                }
                Mode::CppRaw { delim, len } => {
                    let f = memchr2(b')', b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    if buf[p] == b'\n' {
                        p += 1;
                        if let Some(enter) = self.newline(sink, p) {
                            return (p, Some(enter));
                        }
                        continue;
                    }
                    self.flags |= CODE;
                    let d = &delim[..len as usize];
                    let w = &window(buf, p)[1..];
                    if w.starts_with(d) && w.get(d.len()) == Some(&b'"') {
                        p += 2 + d.len();
                        self.mode = Mode::Code;
                    } else {
                        p += 1;
                    }
                }
                Mode::Verbatim => {
                    let f = memchr2(b'"', b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    if buf[p] == b'\n' {
                        p += 1;
                        if let Some(enter) = self.newline(sink, p) {
                            return (p, Some(enter));
                        }
                    } else if buf.get(p + 1) == Some(&b'"') {
                        p += 2;
                    } else {
                        p += 1;
                        self.mode = Mode::Code;
                    }
                }
                Mode::Template => {
                    let rest = &buf[p..];
                    let hit = if SCALAR {
                        rest.iter().position(|&b| TEMPLATE_SET[b as usize])
                    } else {
                        TEMPLATE_MATCHER.find(rest, &TEMPLATE_SET)
                    };
                    let f = hit.map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    match buf[p] {
                        b'\n' => {
                            p += 1;
                            if let Some(enter) = self.newline(sink, p) {
                                return (p, Some(enter));
                            }
                        }
                        b'\\' => p = self.escape(buf, p, CODE),
                        b'`' => {
                            self.flags |= CODE;
                            p += 1;
                            self.mode = Mode::Code;
                        }
                        _ => {
                            self.flags |= CODE;
                            if buf.get(p + 1) == Some(&b'{') {
                                if (self.tpl_n as usize) < TEMPLATE_DEPTH {
                                    self.tpl[self.tpl_n as usize] = self.brace;
                                    self.tpl_n += 1;
                                    if self.outer_template && self.tpl_n == 1 {
                                        self.matcher = self.syn.code_matcher(false);
                                    }
                                }
                                self.brace = self.brace.saturating_add(1);
                                self.mode = Mode::Code;
                                p += 2;
                            } else {
                                p += 1;
                            }
                        }
                    }
                }
                Mode::Regex { class } => {
                    let b = buf[p];
                    match b {
                        // Unterminated regex: give the newline back to code mode.
                        b'\n' => self.mode = Mode::Code,
                        b'\\' => {
                            self.flags |= CODE;
                            p += if matches!(buf.get(p + 1), Some(b'\n') | None) {
                                1
                            } else {
                                2
                            };
                        }
                        _ => {
                            if !is_ws(b) {
                                self.flags |= CODE;
                            }
                            p += 1;
                            self.mode = match b {
                                b'[' => Mode::Regex { class: true },
                                b']' => Mode::Regex { class: false },
                                b'/' if !class => Mode::Code,
                                _ => self.mode,
                            };
                        }
                    }
                }
                Mode::Heredoc(mut h) => {
                    if !h.closing && at_line_start(buf, p) {
                        let w = window(buf, p);
                        let s = if h.indent { w.trim_ascii_start() } else { w };
                        let d = &h.delim[..h.len as usize];
                        if s.starts_with(d) && !s.get(d.len()).is_some_and(|&b| is_ident(b)) {
                            h.closing = true;
                            self.mode = Mode::Heredoc(h);
                        }
                    }
                    let f = memchr(b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, CODE);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    p += 1;
                    if let Some(enter) = self.newline(sink, p) {
                        return (p, Some(enter));
                    }
                }
                Mode::ColBlock { pod, closing } => {
                    if !closing && at_line_start(buf, p) {
                        let end_marker: &[u8] = if pod { b"=cut" } else { b"=end" };
                        let w = window(buf, p);
                        if w.starts_with(end_marker)
                            && w.get(end_marker.len()).is_none_or(|&b| is_ws(b))
                        {
                            self.mode = Mode::ColBlock { pod, closing: true };
                        }
                    }
                    let f = memchr(b'\n', &buf[p..]).map_or(end, |i| p + i);
                    self.mark(buf, p, f, COMMENT);
                    p = f;
                    if p >= limit {
                        break;
                    }
                    p += 1;
                    if let Some(enter) = self.newline(sink, p) {
                        return (p, Some(enter));
                    }
                }
            }
        }
        (p, None)
    }

    /// Sets `bits` if `buf[from..to]` has non-whitespace (saturating: skips the scan when set).
    #[inline]
    fn mark(&mut self, buf: &[u8], from: usize, to: usize, bits: u8) {
        if self.flags & bits != bits && has_non_ws(&buf[from..to]) {
            self.flags |= bits;
        }
    }

    /// Backslash escape inside a string. An escaped newline continues single-line strings.
    fn escape(&mut self, buf: &[u8], p: usize, bits: u8) -> usize {
        self.flags |= bits;
        match buf.get(p + 1) {
            None => p + 1,
            Some(b'\n') => {
                self.esc_nl = true;
                p + 1
            }
            Some(b'\r') if buf.get(p + 2) == Some(&b'\n') => {
                self.esc_nl = true;
                p + 2
            }
            Some(_) => p + 2,
        }
    }

    /// Ends the current physical line. `next` is the position after the newline.
    fn newline<S: Sink>(&mut self, sink: &mut S, next: usize) -> Option<Enter> {
        sink.line(self.class());
        self.flags = 0;
        match self.mode {
            Mode::Str { raw: false, .. } if !self.syn.multiline_strings && !self.esc_nl => {
                self.mode = Mode::Code;
            }
            Mode::Heredoc(Heredoc { closing: true, .. }) | Mode::ColBlock { closing: true, .. } => {
                self.mode = Mode::Code;
            }
            Mode::Code => {
                if let Some(h) = self.pending_heredoc.take() {
                    self.mode = Mode::Heredoc(h);
                }
            }
            _ => {}
        }
        self.esc_nl = false;
        self.pending_region.take().map(|(lang, end)| Enter {
            at: next,
            lang,
            end,
            first_line: false,
        })
    }

    /// Longest line-comment marker at the start of `w`: `(len, is_doc)`.
    #[inline]
    fn line_marker(&self, w: &[u8]) -> Option<(usize, bool)> {
        let len = self
            .syn
            .line()
            .iter()
            .filter(|m| m.matches(w))
            .map(Marker::len)
            .max()?;
        // A doc marker followed by its own last byte (`////`) is a plain comment.
        let doc = self
            .syn
            .doc_line()
            .iter()
            .any(|d| d.matches(w) && w.get(d.len()) != Some(&d.last_byte()));
        Some((len, doc))
    }

    /// Hooks evaluated at the first byte of a line in code mode.
    fn line_start(&mut self, buf: &[u8], p: usize) {
        let w = window(buf, p);
        if self.syn.has(Q_RUBY_BLOCK)
            && w.starts_with(b"=begin")
            && w.get(6).is_none_or(|&b| is_ws(b))
        {
            self.mode = Mode::ColBlock {
                pod: false,
                closing: false,
            };
            return;
        }
        if self.syn.has(Q_POD) && w.len() > 1 && w[0] == b'=' && w[1].is_ascii_alphabetic() {
            self.mode = Mode::ColBlock {
                pod: true,
                closing: w.starts_with(b"=cut"),
            };
            return;
        }
        if !self.embed {
            return;
        }
        if p == 0 && is_fence_line(w, b'-', 3, true) {
            let lang = match self.syn.embedded {
                Embedded::Markdown => langs::YAML,
                _ => langs::TYPESCRIPT,
            };
            self.pending_region = Some((Some(lang), RegionEnd::Fence { ch: b'-', len: 3 }));
        } else if self.syn.embedded == Embedded::Markdown
            && let Some((ch, len, info)) = fence_open(w)
        {
            let lang = self.fence_lang(info);
            self.pending_region = Some((lang, RegionEnd::Fence { ch, len }));
        }
    }

    fn fence_lang(&self, info: &[u8]) -> Option<LangId> {
        let mut buf = [0u8; 32];
        let key = crate::lang::detect::lower(info, &mut buf)?;
        self.reg
            .lookup_name(key)
            .or_else(|| match self.reg.lookup_ext(key)? {
                crate::lang::ExtHit::One(id) => Some(LangId(id)),
                crate::lang::ExtHit::Ambiguous(c, _) => Some(LangId(c[0])),
            })
    }

    fn code_special(&mut self, buf: &[u8], p: usize) -> Step {
        let w = window(buf, p);
        let b = w[0];
        let syn = self.syn;

        if self.embed
            && b == b'<'
            && syn.embedded == Embedded::Html
            && let Some((len, lang, end)) = html_open_tag(w)
        {
            self.flags |= CODE;
            return Step::Enter(Enter {
                at: p + len,
                lang,
                end,
                first_line: true,
            });
        }

        // Comments: longest marker wins (`--[[` over `--`); line markers carry quirks.
        let openers = syn.openers[b as usize];
        if openers & (OPEN_LINE | OPEN_BLOCK) != 0 {
            let line_ok = openers & OPEN_LINE != 0
                && !(syn.has(Q_COMMENT_AT_LINE_START) && self.flags & CODE != 0)
                && !(syn.has(Q_HASH_NEEDS_SPACE) && p > 0 && !is_ws(buf[p - 1]))
                && !(syn.has(Q_PHP_ATTR) && w.starts_with(b"#["));
            let line = if line_ok { self.line_marker(w) } else { None };
            let block = (openers & OPEN_BLOCK != 0)
                .then(|| {
                    syn.block()
                        .iter()
                        .enumerate()
                        .filter(|(_, (o, _))| o.matches(w))
                        .max_by_key(|(_, (o, _))| o.len())
                })
                .flatten();
            match (line, block) {
                (Some((ll, doc)), b) if b.is_none_or(|(_, (o, _))| o.len() <= ll) => {
                    self.flags |= if doc { COMMENT | DOC } else { COMMENT };
                    self.mode = Mode::LineComment;
                    return Step::To(p + ll);
                }
                (_, Some((idx, (o, c)))) => {
                    let ol = o.len();
                    // `/**/` is an empty comment, not a doc comment.
                    let empty = c.matches(&w[ol..]);
                    let doc = !empty
                        && syn
                            .doc_block()
                            .iter()
                            .any(|d| d.matches(w) && w.get(d.len()) != Some(&d.last_byte()));
                    self.flags |= if doc { COMMENT | DOC } else { COMMENT };
                    self.mode = Mode::Block {
                        idx: idx as u8,
                        depth: 1,
                        doc,
                    };
                    return Step::To(p + ol);
                }
                _ => {}
            }
        }

        // Built-in raw prefixes are ordinary code until the first hash or
        // quote. Looking back one byte keeps Rust's full opener in the
        // original lookahead window even when a stream splits the hash run.
        let fast_raw = syn.builtin && !self.cx;
        if fast_raw {
            if matches!(b, b'#' | b'"')
                && syn.has(Q_RUST_RAW)
                && p > 0
                && buf[p - 1] == b'r'
                && let Some(n) = rust_raw_open(buf, p - 1, window(buf, p - 1), &mut self.mode)
            {
                self.flags |= CODE;
                return Step::To(p - 1 + n);
            }
            if b == b'"' {
                if syn.has(Q_CPP_RAW)
                    && p > 0
                    && buf[p - 1] == b'R'
                    && let Some(n) = cpp_raw_open(buf, p - 1, window(buf, p - 1), &mut self.mode)
                {
                    self.flags |= CODE;
                    return Step::To(p - 1 + n);
                }
                if syn.has(Q_CSHARP_VERBATIM)
                    && (buf[..p].ends_with(b"@") || buf[..p].ends_with(b"@$"))
                {
                    self.flags |= CODE;
                    self.mode = Mode::Verbatim;
                    return Step::To(p + 1);
                }
            }
        }

        if syn.has(Q_ELIXIR_DOC)
            && b == b'@'
            && self.docstrings
            && self.flags & CODE == 0
            && let Some(n) = elixir_doc_open(w)
        {
            self.flags |= COMMENT | DOC;
            self.mode = Mode::Triple { q: b'"', doc: true };
            self.skipped_line_break |= memchr(b'\n', &w[..n]).is_some();
            return Step::To(p + n);
        }

        if openers & OPEN_TRIPLE != 0 && w.starts_with(&[b, b, b]) {
            let doc = self.docstrings
                && syn.has(Q_PYTHON_DOC)
                && self.depth == 0
                && (self.flags & CODE == 0 || python_prefix_only(buf, p));
            self.flags = if doc {
                (self.flags & !CODE) | COMMENT | DOC
            } else {
                self.flags | CODE
            };
            self.mode = Mode::Triple { q: b, doc };
            return Step::To(p + 3);
        }
        if openers & OPEN_QUOTE != 0 {
            self.flags |= CODE;
            self.mode = Mode::Str { q: b, raw: false };
            return Step::To(p + 1);
        }
        if openers & OPEN_RAW != 0 {
            self.flags |= CODE;
            self.mode = Mode::Str { q: b, raw: true };
            return Step::To(p + 1);
        }

        match b {
            b'\'' if syn.has(Q_CHAR_LITERALS) => {
                self.flags |= CODE;
                return Step::To(self.char_literal(w, p));
            }
            b'`' if syn.has(Q_TEMPLATE) => {
                self.flags |= CODE;
                self.mode = Mode::Template;
                return Step::To(p + 1);
            }
            b'r' if !fast_raw && syn.has(Q_RUST_RAW) => {
                if let Some(n) = rust_raw_open(buf, p, w, &mut self.mode) {
                    self.flags |= CODE;
                    return Step::To(p + n);
                }
            }
            b'R' if !fast_raw && syn.has(Q_CPP_RAW) => {
                if let Some(n) = cpp_raw_open(buf, p, w, &mut self.mode) {
                    self.flags |= CODE;
                    return Step::To(p + n);
                }
            }
            b'@' if !fast_raw && syn.has(Q_CSHARP_VERBATIM) => {
                let n = if w.get(1) == Some(&b'"') {
                    2
                } else if w.get(1) == Some(&b'$') && w.get(2) == Some(&b'"') {
                    3
                } else {
                    0
                };
                if n > 0 {
                    self.flags |= CODE;
                    self.mode = Mode::Verbatim;
                    return Step::To(p + n);
                }
            }
            b'<' if syn.has(Q_HEREDOC) => {
                // `1<<WIDTH`, `f()<<X`, `a[i]<<X` are shifts/appends, not heredocs; a `<`
                // before means we are inside a longer `<<<` run.
                let after_operand = p > 0
                    && (buf[p - 1].is_ascii_alphanumeric()
                        || matches!(buf[p - 1], b'_' | b')' | b']' | b'<'));
                if !after_operand && let Some((h, n)) = heredoc_open(w, syn.has(Q_PHP_ATTR)) {
                    self.flags |= CODE;
                    self.pending_heredoc.get_or_insert(h);
                    return Step::To(p + n);
                }
            }
            b'/' if syn.has(Q_REGEX) && regex_allowed(buf, p) => {
                self.flags |= CODE;
                self.mode = Mode::Regex { class: false };
                return Step::To(p + 1);
            }
            b'{' | b'}' | b'(' | b')' | b'[' | b']' => self.bracket(b),
            _ => {}
        }

        if self.cx {
            if is_ident(b) {
                let mut n = w.iter().take_while(|&&c| is_ident(c)).count();
                // Stop before a raw-string `r`/`R` (`br#"`, `LR"(`) so its opener is checked
                // exactly as without complexity.
                let raw_next = match w[n - 1] {
                    b'r' => syn.has(Q_RUST_RAW) && matches!(w.get(n), Some(b'"' | b'#')),
                    b'R' => syn.has(Q_CPP_RAW) && w.get(n) == Some(&b'"'),
                    _ => false,
                };
                if raw_next && n > 1 {
                    n -= 1;
                }
                if is_branch_keyword(&w[..n]) {
                    self.complexity += 1;
                }
                self.flags |= CODE;
                return Step::To(p + n);
            }
            if (b == b'&' || b == b'|') && w.get(1) == Some(&b) {
                self.complexity += 1;
                self.flags |= CODE;
                return Step::To(p + 2);
            }
        }
        self.flags |= CODE;
        Step::To(p + 1)
    }

    fn bracket(&mut self, b: u8) {
        if self.syn.has(Q_TEMPLATE) && (!self.outer_template || self.tpl_n > 0) {
            match b {
                b'{' => self.brace = self.brace.saturating_add(1),
                b'}' => {
                    let n = self.tpl_n as usize;
                    if n > 0 && self.brace == self.tpl[n - 1] + 1 {
                        self.tpl_n -= 1;
                        self.mode = Mode::Template;
                        if self.outer_template && self.tpl_n == 0 {
                            self.matcher = self.syn.outer_code_matcher();
                        }
                    }
                    self.brace = self.brace.saturating_sub(1);
                }
                _ => {}
            }
        }
        if self.syn.has(Q_PYTHON_DOC) {
            self.depth = match b {
                b'{' | b'(' | b'[' => self.depth.saturating_add(1),
                _ => self.depth.saturating_sub(1),
            };
        }
    }

    /// `'a'`, `'\n'`, `'é'` are char literals; `'a` (lifetime), `x'` (prime), `1'000` are code.
    fn char_literal(&mut self, w: &[u8], p: usize) -> usize {
        match w.get(1) {
            Some(b'\\') => {
                self.mode = Mode::Str {
                    q: b'\'',
                    raw: false,
                };
                p + 1
            }
            Some(&c) if c != b'\'' && c != b'\n' => {
                let n = utf8_len(c);
                if w.get(1 + n) == Some(&b'\'') {
                    self.skipped_line_break |= n > 1 && w[2..=n].contains(&b'\n');
                    p + 2 + n
                } else {
                    p + 1
                }
            }
            _ => p + 1,
        }
    }
}

fn utf8_len(lead: u8) -> usize {
    match lead {
        0xF0..=0xF7 => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

/// Python docstring with a one-letter prefix (`r"""`, `u"""`) as the only code on the line.
fn python_prefix_only(buf: &[u8], p: usize) -> bool {
    if p == 0 || !matches!(buf[p - 1], b'r' | b'R' | b'u' | b'U') {
        return false;
    }
    let lo = p.saturating_sub(LB);
    let mut i = p - 1;
    while i > lo {
        match buf[i - 1] {
            b'\n' => return true,
            b' ' | b'\t' => i -= 1,
            _ => return false,
        }
    }
    i == 0
}

/// `@doc """`, `@moduledoc ~S"""`, `@typedoc """` -> bytes consumed through the opening quotes.
fn elixir_doc_open(w: &[u8]) -> Option<usize> {
    let rest = [&b"@moduledoc"[..], b"@typedoc", b"@doc"]
        .iter()
        .find_map(|k| w.strip_prefix(*k))?;
    let trimmed = rest.trim_ascii_start();
    if trimmed.len() == rest.len() {
        return None;
    }
    let sigil = if trimmed.starts_with(b"~S") || trimmed.starts_with(b"~s") {
        2
    } else {
        0
    };
    trimmed[sigil..]
        .starts_with(b"\"\"\"")
        .then(|| w.len() - trimmed.len() + sigil + 3)
}

/// `r"`, `r#"`, `br##"`, `cr"`: enters `RustRaw` and returns the opener length from `p`.
fn rust_raw_open(buf: &[u8], p: usize, w: &[u8], mode: &mut Mode) -> Option<usize> {
    if p > 0 && is_ident(buf[p - 1]) {
        let prefix_ok = matches!(buf[p - 1], b'b' | b'c') && (p < 2 || !is_ident(buf[p - 2]));
        if !prefix_ok {
            return None;
        }
    }
    let hashes = w[1..].iter().take_while(|&&b| b == b'#').count();
    if hashes > u8::MAX as usize || w.get(1 + hashes) != Some(&b'"') {
        return None;
    }
    *mode = Mode::RustRaw {
        hashes: hashes as u8,
    };
    Some(2 + hashes)
}

/// `R"delim(` with optional `u8`/`u`/`U`/`L` prefix.
fn cpp_raw_open(buf: &[u8], p: usize, w: &[u8], mode: &mut Mode) -> Option<usize> {
    if p > 0 && is_ident(buf[p - 1]) {
        let lo = p.saturating_sub(3);
        let start = (lo..p)
            .rev()
            .take_while(|&i| is_ident(buf[i]))
            .last()
            .unwrap_or(p);
        let prefix = &buf[start..p];
        let boundary = start == 0 || !is_ident(buf[start - 1]);
        if !(boundary && matches!(prefix, b"u8" | b"u" | b"U" | b"L")) {
            return None;
        }
    }
    if w.get(1) != Some(&b'"') {
        return None;
    }
    let d = &w[2..];
    let len = d.iter().take(CPP_DELIM_MAX + 1).position(|&b| b == b'(')?;
    if len > CPP_DELIM_MAX
        || d[..len]
            .iter()
            .any(|&b| matches!(b, b' ' | b')' | b'\\' | b'\t' | b'\n' | b'"'))
    {
        return None;
    }
    let mut delim = [0u8; CPP_DELIM_MAX];
    delim[..len].copy_from_slice(&d[..len]);
    *mode = Mode::CppRaw {
        delim,
        len: len as u8,
    };
    Some(3 + len)
}

/// `<<EOF`, `<<-EOF`, `<<~EOF`, `<<'EOF'`, `<<"EOF"`, PHP `<<<EOT`. Returns the heredoc
/// and the opener length. PHP (`php`) only has `<<<`; elsewhere `<<<` is a here-string.
fn heredoc_open(w: &[u8], php: bool) -> Option<(Heredoc, usize)> {
    if w.get(1) != Some(&b'<') || php != (w.get(2) == Some(&b'<')) {
        return None;
    }
    let mut i = if php { 3 } else { 2 };
    let indent = php || matches!(w.get(i), Some(b'-' | b'~'));
    if !php && indent {
        i += 1;
    }
    let quote = match w.get(i) {
        Some(&q @ (b'\'' | b'"')) => {
            i += 1;
            Some(q)
        }
        _ => None,
    };
    let start = i;
    // Unquoted, undashed delimiters must not start lowercase: `arr <<x` is a shift/append.
    let first_ok = |b: u8| {
        b.is_ascii_uppercase()
            || b == b'_'
            || (b.is_ascii_lowercase() && (quote.is_some() || indent))
    };
    if !w.get(i).is_some_and(|&b| first_ok(b)) {
        return None;
    }
    while w.get(i).is_some_and(|&b| is_ident(b)) {
        i += 1;
    }
    let len = i - start;
    if len > HEREDOC_MAX {
        return None;
    }
    if let Some(q) = quote {
        if w.get(i) != Some(&q) {
            return None;
        }
        i += 1;
    }
    let mut delim = [0u8; HEREDOC_MAX];
    delim[..len].copy_from_slice(&w[start..start + len]);
    Some((
        Heredoc {
            delim,
            len: len as u8,
            indent,
            closing: false,
        },
        i,
    ))
}

/// JS regex literal vs division, from the previous significant byte (bounded lookbehind).
fn regex_allowed(buf: &[u8], p: usize) -> bool {
    let w = buf.get(p + 1).copied();
    if matches!(w, Some(b'/' | b'*')) {
        return false;
    }
    let lo = p.saturating_sub(LB);
    let mut i = p;
    while i > lo && is_ws(buf[i - 1]) {
        i -= 1;
    }
    if i == lo {
        return true;
    }
    let c = buf[i - 1];
    if c == b')' || c == b']' || c == b'}' || c == b'"' || c == b'\'' || c == b'`' {
        return false;
    }
    if !(is_ident(c) || c == b'$') {
        return true;
    }
    let mut s = i;
    while s > lo && is_ident(buf[s - 1]) {
        s -= 1;
    }
    let word = &buf[s..i];
    let bounded = s == 0 || (s > lo && !is_ident(buf[s - 1]) && buf[s - 1] != b'.');
    bounded
        && matches!(
            word,
            b"return"
                | b"typeof"
                | b"instanceof"
                | b"in"
                | b"of"
                | b"new"
                | b"delete"
                | b"void"
                | b"throw"
                | b"case"
                | b"do"
                | b"else"
                | b"yield"
                | b"await"
        )
}

/// `<script ...>` / `<style ...>` opening tag (ASCII case-insensitive) fully inside `w`.
fn html_open_tag(w: &[u8]) -> Option<(usize, Option<LangId>, RegionEnd)> {
    let tag: &'static [u8] = [&b"script"[..], b"style"]
        .into_iter()
        .find(|t| w.len() > t.len() + 1 && w[1..=t.len()].eq_ignore_ascii_case(t))?;
    let after = w[tag.len() + 1];
    if !(after == b'>' || is_ws(after)) {
        return None;
    }
    let gt = memchr(b'>', w)?;
    let attrs = &w[tag.len() + 1..gt];
    if attrs.ends_with(b"/") {
        return None;
    }
    let lang = if tag == b"script" {
        let v = attr(attrs, b"lang").or_else(|| attr(attrs, b"type"));
        match v.map(|v| v.to_ascii_lowercase()) {
            None => Some(langs::JAVASCRIPT),
            Some(v) => match v.as_slice() {
                b"ts" | b"tsx" | b"typescript" | b"text/typescript" | b"application/typescript" => {
                    Some(langs::TYPESCRIPT)
                }
                b""
                | b"js"
                | b"jsx"
                | b"javascript"
                | b"module"
                | b"text/javascript"
                | b"application/javascript"
                | b"text/babel" => Some(langs::JAVASCRIPT),
                b"json" | b"application/json" | b"application/ld+json" | b"importmap" => {
                    Some(langs::JSON)
                }
                _ => None,
            },
        }
    } else {
        match attr(attrs, b"lang")
            .map(|v| v.to_ascii_lowercase())
            .as_deref()
        {
            Some(b"scss") => Some(langs::SCSS),
            Some(b"sass") => Some(langs::SASS),
            Some(b"less") => Some(langs::LESS),
            Some(b"stylus" | b"styl") => Some(langs::STYLUS),
            _ => Some(langs::CSS),
        }
    };
    Some((gt + 1, lang, RegionEnd::Tag(tag)))
}

/// Value of `name=...` in a tag's attribute text (quoted or bare).
fn attr<'a>(attrs: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    while let Some(at) = memchr::memmem::find(&attrs[i..], name) {
        let s = i + at;
        i = s + name.len();
        let boundary = s == 0 || is_ws(attrs[s - 1]);
        if !boundary || attrs.get(i) != Some(&b'=') {
            continue;
        }
        let v = &attrs[i + 1..];
        return Some(match v.first() {
            Some(&q @ (b'"' | b'\'')) => {
                let v = &v[1..];
                &v[..memchr(q, v).unwrap_or(v.len())]
            }
            _ => &v[..v.iter().position(|&b| is_ws(b)).unwrap_or(v.len())],
        });
    }
    None
}

/// Opening code fence: up to 3 spaces, >= 3 backticks or tildes, optional info word.
fn fence_open(w: &[u8]) -> Option<(u8, u8, &[u8])> {
    let w = &w[..memchr(b'\n', w).unwrap_or(w.len())];
    let indent = w.iter().take(4).take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let s = &w[indent..];
    let ch = *s.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let n = s.iter().take_while(|&&b| b == ch).count();
    if n < 3 {
        return None;
    }
    let info = s[n..].trim_ascii_start();
    let info = info.strip_prefix(b"{").unwrap_or(info);
    let word_len = info
        .iter()
        .position(|&b| is_ws(b) || matches!(b, b'{' | b'}' | b',' | b'`'))
        .unwrap_or(info.len());
    let word = &info[..word_len];
    if ch == b'`' && s[n..].contains(&b'`') {
        return None;
    }
    Some((ch, n.min(u8::MAX as usize) as u8, word))
}

/// A line of >= `len` `ch` bytes followed only by whitespace. `exact` disallows indentation.
pub(crate) fn is_fence_line(w: &[u8], ch: u8, len: u8, exact: bool) -> bool {
    let indent = if exact {
        0
    } else {
        w.iter().take(4).take_while(|&&b| b == b' ').count()
    };
    if indent > 3 {
        return false;
    }
    let s = &w[indent..];
    let n = s.iter().take_while(|&&b| b == ch).count();
    if n < len as usize {
        return false;
    }
    let line_end = memchr(b'\n', s).unwrap_or(s.len());
    s[n..line_end].iter().all(|&b| is_ws(b))
}

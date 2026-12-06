//! Byte-level lines-of-code engine: language registry and detection, file classification,
//! and a zero-allocation structural scanner (code / comment / doc / blank per line).
#![deny(unsafe_code)]

mod lang;
mod scanner;

use std::path::Path;

pub use lang::classify::{DirClassFlags, MinifyStats};
pub use lang::{Category, LangDef, Registry, langs};
pub use scanner::tokens::estimate_tokens;
pub use scanner::{StreamingScanner, is_binary};

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use thiserror::Error;

/// Compact numeric language identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(transparent)]
pub struct LangId(pub u16);

impl LangId {
    /// Sentinel for "no language"; scans as plain text.
    pub const UNKNOWN: LangId = LangId(u16::MAX);
}

/// High-level file role/classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(u8)]
pub enum FileClass {
    Source = 0,
    Test = 1,
    Docs = 2,
    Config = 3,
    Generated = 4,
    Vendored = 5,
    Minified = 6,
}

impl FileClass {
    pub const COUNT: usize = 7;

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn is_excluded_by_default(self) -> bool {
        matches!(self, Self::Generated | Self::Vendored | Self::Minified)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Test => "test",
            Self::Docs => "docs",
            Self::Config => "config",
            Self::Generated => "generated",
            Self::Vendored => "vendored",
            Self::Minified => "minified",
        }
    }
}

/// Classification of a single physical line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum LineClass {
    Blank = 0,
    Comment = 1,
    DocComment = 2,
    Code = 3,
}

impl LineClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::Comment => "comment",
            Self::DocComment => "doc",
            Self::Code => "code",
        }
    }

    pub const fn gutter_char(self) -> char {
        match self {
            Self::Blank => '.',
            Self::Comment => '/',
            Self::DocComment => 'D',
            Self::Code => 'C',
        }
    }
}

/// Line counts invariant: `lines() == code + comment + blank`, and `doc <= comment`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub code: u64,
    pub comment: u64,
    pub doc: u64,
    pub blank: u64,
}

impl Counts {
    pub const fn lines(&self) -> u64 {
        self.code + self.comment + self.blank
    }

    pub fn merge(&mut self, other: &Counts) {
        self.code += other.code;
        self.comment += other.comment;
        self.doc += other.doc;
        self.blank += other.blank;
    }

    pub fn add_line(&mut self, class: LineClass) {
        match class {
            LineClass::Blank => self.blank += 1,
            LineClass::Comment => self.comment += 1,
            LineClass::DocComment => {
                self.comment += 1;
                self.doc += 1;
            }
            LineClass::Code => self.code += 1,
        }
    }
}

/// How Python/Elixir statement-position docstrings are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DocstringMode {
    #[default]
    Comment,
    Code,
}

/// How embedded languages (HTML `<script>`/`<style>`, Vue, Svelte, Markdown fences) are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EmbeddedMode {
    #[default]
    Nested,
    Split,
    Ignore,
}

/// Per-invocation scanner options (no global state).
#[derive(Debug, Clone, Copy, Default)]
pub struct ScanOptions {
    pub docstrings: DocstringMode,
    pub embedded: EmbeddedMode,
    pub compute_tokens: bool,
    pub compute_complexity: bool,
}

/// Result of scanning a single file's bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReport {
    pub lang: LangId,
    pub class: FileClass,
    pub counts: Counts,
    pub bytes: u64,
    pub children: SmallVec<[(LangId, Counts); 2]>,
    pub tokens: u64,
    pub complexity: u32,
    pub is_binary: bool,
    pub is_minified: bool,
}

/// Result of path-only language detection before reading file content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathDetection {
    Matched(LangId),
    Ambiguous,
    Unknown,
}

/// Opaque handle for an ambiguous extension discovered by [`Registry::probe_filename`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmbiguousExt {
    pub(crate) default: LangId,
    pub(crate) ext: &'static str,
}

impl AmbiguousExt {
    /// Default language when content disambiguation does not match a more specific rule.
    pub const fn default_lang(self) -> LangId {
        self.default
    }
}

/// Fast path-only probe separating extensionless files from unrecognized extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathProbe {
    /// Unambiguously matched a language by exact filename or extension.
    Matched(LangId),
    /// Matched an ambiguous extension (`.h`, `.m`, `.v`, `.pl`, `.ts`).
    Ambiguous(AmbiguousExt),
    /// No match and no non-empty extension (e.g. `deploy`, `.profile`): open for content sniffing.
    Extensionless,
    /// Filename has an unrecognized extension (e.g. `expected.stderr`). Content may still identify it.
    UnknownExtension,
}

/// Result of full detection with human-readable explanation for `ocloc explain`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectionResult {
    pub lang: Option<LangId>,
    pub reason: String,
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid user language config: {0}")]
    InvalidLanguageConfig(String),
}

/// Classifies a file with the built-in registry. See [`Registry::classify_file`].
pub fn classify_file(
    path: &Path,
    sample: &[u8],
    lang: Option<LangId>,
    gitattr_hint: Option<FileClass>,
) -> FileClass {
    Registry::builtin().classify_file(path, sample, lang, gitattr_hint)
}

/// Scans a whole file's bytes. Handles UTF-8/UTF-16 BOMs and binary content.
pub fn scan_bytes(reg: &Registry, lang: LangId, data: &[u8], opts: &ScanOptions) -> FileReport {
    scanner::scan(reg, lang, data, opts, false).0
}

/// Scans a whole file whose bytes have already passed [`is_binary`].
///
/// Still handles UTF-8/UTF-16 BOMs. When `check_minify` is `false` (for files already
/// classified as `Vendored`, `Generated`, or `Minified`), skips the minification check.
pub fn scan_text_bytes(
    reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
    check_minify: bool,
) -> FileReport {
    scanner::scan_text(reg, lang, data, opts, check_minify)
}

/// Like [`scan_bytes`], also returning the class of every physical line (in order,
/// embedded-region lines included).
pub fn scan_lines(
    reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
) -> (FileReport, Vec<LineClass>) {
    scanner::scan(reg, lang, data, opts, true)
}

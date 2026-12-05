#![deny(unsafe_code)]

use std::path::Path;

use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use thiserror::Error;

/// Compact numeric language identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[repr(transparent)]
pub struct LangId(pub u16);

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

/// Language registry (static built-in + optional user TOML overlay).
pub struct Registry {
    _private: (),
}

static BUILTIN_REGISTRY: Registry = Registry { _private: () };

impl Registry {
    pub fn builtin() -> &'static Self {
        &BUILTIN_REGISTRY
    }

    pub fn with_user_toml(_toml_str: &str) -> Result<Self, CoreError> {
        Ok(Self { _private: () })
    }

    pub fn len(&self) -> usize {
        1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn name(&self, _id: LangId) -> &str {
        "Unknown"
    }

    pub fn by_name(&self, _name: &str) -> Option<LangId> {
        None
    }

    pub fn all_languages(&self) -> Vec<(LangId, String)> {
        Vec::new()
    }

    pub fn detect_path(&self, _path: &Path) -> PathDetection {
        PathDetection::Unknown
    }

    pub fn detect(&self, path: &Path, sample: &[u8]) -> Option<LangId> {
        self.detect_with_reason(path, sample).lang
    }

    pub fn detect_with_reason(&self, _path: &Path, _sample: &[u8]) -> DetectionResult {
        DetectionResult {
            lang: None,
            reason: "unimplemented stub".to_string(),
        }
    }
}

pub fn is_binary(sample: &[u8]) -> bool {
    let check_len = sample.len().min(8000);
    memchr::memchr(0, &sample[..check_len]).is_some()
}

pub fn classify_file(
    _path: &Path,
    _sample: &[u8],
    _lang: Option<LangId>,
    gitattr_hint: Option<FileClass>,
) -> FileClass {
    gitattr_hint.unwrap_or(FileClass::Source)
}

pub fn estimate_tokens(data: &[u8]) -> u64 {
    (data.len() as u64).div_ceil(4)
}

pub fn scan_bytes(
    _reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
) -> FileReport {
    let (report, _) = scan_lines(_reg, lang, data, opts);
    report
}

pub fn scan_lines(
    _reg: &Registry,
    lang: LangId,
    data: &[u8],
    opts: &ScanOptions,
) -> (FileReport, Vec<LineClass>) {
    let binary = is_binary(data);
    let mut counts = Counts::default();
    let mut line_classes = Vec::new();
    if !binary && !data.is_empty() {
        for line in data.split(|&b| b == b'\n') {
            if line.is_empty() && data.ends_with(b"\n") {
                continue;
            }
            let cls = if line.iter().all(|b| b.is_ascii_whitespace()) {
                LineClass::Blank
            } else {
                LineClass::Code
            };
            counts.add_line(cls);
            line_classes.push(cls);
        }
    }
    let report = FileReport {
        lang,
        class: FileClass::Source,
        counts,
        bytes: data.len() as u64,
        children: SmallVec::new(),
        tokens: if opts.compute_tokens && !binary {
            estimate_tokens(data)
        } else {
            0
        },
        complexity: 0,
        is_binary: binary,
        is_minified: false,
    };
    (report, line_classes)
}

/// Resumable streaming scanner for very large files (> 8 MiB) in O(1) RAM.
pub struct StreamingScanner<'a> {
    reg: &'a Registry,
    lang: LangId,
    opts: ScanOptions,
    bytes: u64,
    counts: Counts,
}

impl<'a> StreamingScanner<'a> {
    pub fn new(reg: &'a Registry, lang: LangId, opts: ScanOptions) -> Self {
        Self {
            reg,
            lang,
            opts,
            bytes: 0,
            counts: Counts::default(),
        }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        self.bytes += chunk.len() as u64;
        let _ = (self.reg, self.opts);
    }

    pub fn finish(self) -> FileReport {
        FileReport {
            lang: self.lang,
            class: FileClass::Source,
            counts: self.counts,
            bytes: self.bytes,
            children: SmallVec::new(),
            tokens: 0,
            complexity: 0,
            is_binary: false,
            is_minified: false,
        }
    }
}

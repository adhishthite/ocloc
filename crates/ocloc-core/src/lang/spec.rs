//! TOML schema for language definitions.
//!
//! Shared verbatim by `build.rs` (built-in `languages.toml`) and by
//! `Registry::with_user_toml` (user overlays), so both go through the same validation.

use std::collections::BTreeMap;

use serde::Deserialize;

pub const MAX_MARKER_LEN: usize = 15;
pub const MAX_LINE: usize = 4;
pub const MAX_BLOCK: usize = 4;
pub const MAX_DOC_LINE: usize = 4;
pub const MAX_DOC_BLOCK: usize = 4;
pub const MAX_STRINGS: usize = 4;
pub const MAX_RAW: usize = 2;
pub const MAX_TRIPLE: usize = 2;

pub const CATEGORIES: [&str; 5] = ["programming", "markup", "config", "data", "prose"];

/// Quirk names. The index is the bit position in `Syntax::quirks` (see `syntax.rs`).
pub const QUIRKS: [&str; 14] = [
    "rust_raw",
    "cpp_raw",
    "char_literals",
    "python_doc",
    "elixir_doc",
    "template",
    "regex",
    "heredoc",
    "ruby_block",
    "pod",
    "csharp_verbatim",
    "hash_needs_space",
    "php_attr",
    "comment_at_line_start",
];

pub const EMBEDDED: [&str; 2] = ["html", "markdown"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguagesFile {
    #[serde(default, rename = "language")]
    pub languages: Vec<LanguageSpec>,
    #[serde(default)]
    pub ambiguous: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageSpec {
    pub name: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub filenames: Vec<String>,
    #[serde(default)]
    pub interpreters: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub line_comments: Vec<String>,
    #[serde(default)]
    pub block_comments: Vec<[String; 2]>,
    #[serde(default)]
    pub doc_line_comments: Vec<String>,
    #[serde(default)]
    pub doc_block_comments: Vec<String>,
    #[serde(default)]
    pub nested_comments: bool,
    #[serde(default)]
    pub strings: Vec<String>,
    #[serde(default)]
    pub multiline_strings: bool,
    #[serde(default)]
    pub raw_strings: Vec<String>,
    #[serde(default)]
    pub triple_strings: Vec<String>,
    #[serde(default)]
    pub quirks: Vec<String>,
    #[serde(default)]
    pub embedded: Option<String>,
}

fn default_category() -> String {
    "programming".to_string()
}

impl LanguagesFile {
    pub fn parse(src: &str) -> Result<Self, String> {
        toml::from_str(src).map_err(|e| e.to_string())
    }
}

impl LanguageSpec {
    pub fn category_index(&self) -> usize {
        CATEGORIES
            .iter()
            .position(|c| *c == self.category)
            .unwrap_or(0)
    }

    pub fn quirk_bits(&self) -> u32 {
        self.quirks
            .iter()
            .filter_map(|q| QUIRKS.iter().position(|k| k == q))
            .fold(0, |acc, i| acc | (1 << i))
    }

    /// 0 = none, 1 = html, 2 = markdown.
    pub fn embedded_index(&self) -> usize {
        self.embedded
            .as_deref()
            .and_then(|e| EMBEDDED.iter().position(|k| *k == e))
            .map_or(0, |i| i + 1)
    }

    /// Structural validation of a single language definition.
    pub fn validate(&self) -> Result<(), String> {
        let ctx = |msg: String| format!("language {:?}: {msg}", self.name);
        if self.name.trim().is_empty() {
            return Err("language with empty name".to_string());
        }
        if !CATEGORIES.contains(&self.category.as_str()) {
            return Err(ctx(format!("unknown category {:?}", self.category)));
        }
        for q in &self.quirks {
            if !QUIRKS.contains(&q.as_str()) {
                return Err(ctx(format!("unknown quirk {q:?}")));
            }
        }
        if let Some(e) = &self.embedded
            && !EMBEDDED.contains(&e.as_str())
        {
            return Err(ctx(format!("unknown embedded kind {e:?}")));
        }
        for ext in &self.extensions {
            if ext.is_empty() || ext.starts_with('.') || ext.chars().any(|c| c.is_ascii_uppercase())
            {
                return Err(ctx(format!(
                    "extension {ext:?} must be lowercase, non-empty, without a leading dot"
                )));
            }
        }
        for f in self.filenames.iter().chain(&self.interpreters) {
            if f.is_empty() || f.contains('/') {
                return Err(ctx(format!("invalid filename/interpreter {f:?}")));
            }
        }
        let limits = [
            ("line_comments", self.line_comments.len(), MAX_LINE),
            ("block_comments", self.block_comments.len(), MAX_BLOCK),
            (
                "doc_line_comments",
                self.doc_line_comments.len(),
                MAX_DOC_LINE,
            ),
            (
                "doc_block_comments",
                self.doc_block_comments.len(),
                MAX_DOC_BLOCK,
            ),
            ("strings", self.strings.len(), MAX_STRINGS),
            ("raw_strings", self.raw_strings.len(), MAX_RAW),
            ("triple_strings", self.triple_strings.len(), MAX_TRIPLE),
        ];
        for (field, n, max) in limits {
            if n > max {
                return Err(ctx(format!("{field} has {n} entries (max {max})")));
            }
        }
        let markers = self
            .line_comments
            .iter()
            .chain(self.block_comments.iter().flatten())
            .chain(&self.doc_line_comments)
            .chain(&self.doc_block_comments);
        for m in markers {
            if m.is_empty() || m.len() > MAX_MARKER_LEN || !m.is_ascii() || m.contains('\n') {
                return Err(ctx(format!(
                    "marker {m:?} must be 1..={MAX_MARKER_LEN} ASCII bytes without newlines"
                )));
            }
        }
        for d in &self.doc_line_comments {
            if !self.line_comments.iter().any(|l| d.starts_with(l.as_str())) {
                return Err(ctx(format!(
                    "doc line marker {d:?} must start with a line comment marker"
                )));
            }
        }
        for d in &self.doc_block_comments {
            if !self
                .block_comments
                .iter()
                .any(|[o, _]| d.starts_with(o.as_str()))
            {
                return Err(ctx(format!(
                    "doc block marker {d:?} must start with a block comment opener"
                )));
            }
        }
        for q in self.strings.iter().chain(&self.raw_strings) {
            if q.len() != 1 || !q.is_ascii() || q == "\n" || q == "\\" {
                return Err(ctx(format!("string quote {q:?} must be one ASCII byte")));
            }
        }
        for q in &self.raw_strings {
            if self.strings.contains(q) {
                return Err(ctx(format!(
                    "quote {q:?} is in both strings and raw_strings"
                )));
            }
        }
        for t in &self.triple_strings {
            let b = t.as_bytes();
            if b.len() != 3 || b[0] != b[1] || b[1] != b[2] || !t.is_ascii() {
                return Err(ctx(format!(
                    "triple string {t:?} must be 3 identical ASCII bytes"
                )));
            }
        }
        Ok(())
    }
}

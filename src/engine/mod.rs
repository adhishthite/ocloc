//! Filesystem scan engine and the higher-level commands built on it.

pub mod brief;
pub mod context;
pub mod explain;
#[cfg(feature = "git")]
pub mod policy;
pub mod scan;
pub mod tree;

use std::cmp::Ordering;

use anyhow::{Result, bail};
use ocloc_core::Counts;
use serde::{Deserialize, Serialize};

use crate::report::{FileEntry, LangSummary};

/// Token counting mode. `Fast` is the built-in single-pass estimate; the others are exact
/// BPE counts and need the `tokens-exact` feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenMode {
    #[default]
    Fast,
    O200k,
    Cl100k,
}

impl TokenMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::O200k => "o200k",
            Self::Cl100k => "cl100k",
        }
    }

    pub const fn is_exact(self) -> bool {
        !matches!(self, Self::Fast)
    }

    /// Fails when an exact tokenizer is requested but not compiled in.
    pub fn ensure_available(self) -> Result<()> {
        if self.is_exact() && !cfg!(feature = "tokens-exact") {
            bail!(
                "--tokens={0} needs exact BPE tokenizers, which this build does not include. \
                 Reinstall with `cargo install ocloc --features tokens-exact`, or use \
                 `--tokens` for the fast estimate.",
                self.as_str()
            );
        }
        Ok(())
    }

    /// Counts tokens in `data` (invalid UTF-8 is replaced for exact modes).
    pub fn count(self, data: &[u8]) -> u64 {
        match self {
            Self::Fast => ocloc_core::estimate_tokens(data),
            #[cfg(feature = "tokens-exact")]
            Self::O200k => bpe_openai::o200k_base().count(&*String::from_utf8_lossy(data)) as u64,
            #[cfg(feature = "tokens-exact")]
            Self::Cl100k => bpe_openai::cl100k_base().count(&*String::from_utf8_lossy(data)) as u64,
            #[cfg(not(feature = "tokens-exact"))]
            Self::O200k | Self::Cl100k => ocloc_core::estimate_tokens(data),
        }
    }
}

/// Sort key for languages, files, and tree nodes. Every key except `Name` sorts descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    #[default]
    Code,
    Files,
    Blank,
    Comment,
    Total,
    Tokens,
    Complexity,
    Bytes,
    Name,
}

/// Numeric fields shared by every sortable row.
pub(crate) struct SortKey<'a> {
    pub name: &'a str,
    pub files: u64,
    pub counts: &'a Counts,
    pub bytes: u64,
    pub tokens: u64,
    pub complexity: u64,
}

impl SortBy {
    fn metric(self, k: &SortKey) -> u64 {
        match self {
            Self::Code | Self::Name => k.counts.code,
            Self::Files => k.files,
            Self::Blank => k.counts.blank,
            Self::Comment => k.counts.comment,
            Self::Total => k.counts.lines(),
            Self::Tokens => k.tokens,
            Self::Complexity => k.complexity,
            Self::Bytes => k.bytes,
        }
    }

    pub(crate) fn compare(self, a: &SortKey, b: &SortKey) -> Ordering {
        if self == Self::Name {
            return a.name.cmp(b.name);
        }
        self.metric(b)
            .cmp(&self.metric(a))
            .then_with(|| a.name.cmp(b.name))
    }
}

pub(crate) fn lang_key(l: &LangSummary) -> SortKey<'_> {
    SortKey {
        name: &l.language,
        files: l.files,
        counts: &l.counts,
        bytes: l.bytes,
        tokens: l.tokens,
        complexity: l.complexity,
    }
}

pub(crate) fn file_key(f: &FileEntry) -> SortKey<'_> {
    SortKey {
        name: &f.path,
        files: 1,
        counts: &f.counts,
        bytes: f.bytes,
        tokens: f.tokens,
        complexity: u64::from(f.complexity),
    }
}

pub fn sort_languages(langs: &mut [LangSummary], by: SortBy) {
    langs.sort_by(|a, b| by.compare(&lang_key(a), &lang_key(b)));
}

pub fn sort_files(files: &mut [FileEntry], by: SortBy) {
    files.sort_by(|a, b| by.compare(&file_key(a), &file_key(b)));
}

fn split_number(s: &str) -> Result<(f64, String), String> {
    let t = s.trim().replace('_', "");
    let end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, suffix) = t.split_at(end);
    let value: f64 = num.parse().map_err(|_| format!("invalid number {s:?}"))?;
    Ok((value, suffix.trim().to_ascii_lowercase()))
}

fn scaled(value: f64, mult: u64, s: &str) -> Result<u64, String> {
    let v = value * mult as f64;
    if !v.is_finite() || v < 0.0 || v > u64::MAX as f64 {
        return Err(format!("{s:?} is out of range"));
    }
    Ok(v.round() as u64)
}

/// Parses a token count: `64k` = 64,000, `1.5m` = 1,500,000, `200000`.
pub fn parse_count(s: &str) -> Result<u64, String> {
    let (value, suffix) = split_number(s)?;
    let mult = match suffix.as_str() {
        "" => 1,
        "k" => 1_000,
        "m" => 1_000_000,
        "g" | "b" => 1_000_000_000,
        _ => return Err(format!("invalid count {s:?} (expected e.g. 64k, 200k, 1m)")),
    };
    scaled(value, mult, s)
}

/// Parses a byte size with binary units: `512`, `10k`/`10kb`/`10kib`, `2m`, `1g`.
pub fn parse_bytes(s: &str) -> Result<u64, String> {
    let (value, suffix) = split_number(s)?;
    let mult = match suffix.as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1 << 10,
        "m" | "mb" | "mib" => 1 << 20,
        "g" | "gb" | "gib" => 1 << 30,
        _ => return Err(format!("invalid size {s:?} (expected e.g. 512, 10k, 2m)")),
    };
    scaled(value, mult, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_token_budgets() {
        assert_eq!(parse_count("64k"), Ok(64_000));
        assert_eq!(parse_count("200K"), Ok(200_000));
        assert_eq!(parse_count("1m"), Ok(1_000_000));
        assert_eq!(parse_count("1.5m"), Ok(1_500_000));
        assert_eq!(parse_count("128000"), Ok(128_000));
        assert_eq!(parse_count("200_000"), Ok(200_000));
        assert!(parse_count("").is_err());
        assert!(parse_count("k").is_err());
        assert!(parse_count("12x").is_err());
        assert!(parse_count("-5").is_err());
    }

    #[test]
    fn parses_byte_sizes() {
        assert_eq!(parse_bytes("512"), Ok(512));
        assert_eq!(parse_bytes("10k"), Ok(10 * 1024));
        assert_eq!(parse_bytes("2MiB"), Ok(2 * 1024 * 1024));
        assert_eq!(parse_bytes("1g"), Ok(1 << 30));
        assert!(parse_bytes("1t").is_err());
    }

    #[cfg(feature = "tokens-exact")]
    #[test]
    fn exact_tokenizers_count_bpe_tokens() {
        assert_eq!(TokenMode::O200k.count(b"hello world"), 2);
        assert_eq!(TokenMode::Cl100k.count(b"hello world"), 2);
        assert_eq!(TokenMode::O200k.count(b""), 0);
    }

    #[test]
    fn exact_tokens_require_feature() {
        assert!(TokenMode::Fast.ensure_available().is_ok());
        assert_eq!(
            TokenMode::O200k.ensure_available().is_ok(),
            cfg!(feature = "tokens-exact")
        );
    }
}

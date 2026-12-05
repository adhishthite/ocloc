//! `ocloc explain`: per-line classification of one file, with the detection reason.

use std::path::Path;

use anyhow::{Context as _, Result, bail};
use ocloc_core::{FileClass, LangId, Registry, ScanOptions, is_binary, scan_lines};

use crate::report::{ExplainLine, ExplainReport, SCHEMA_VERSION};

/// Inclusive 1-based line range. `end == None` means to end of file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineRange {
    pub start: usize,
    pub end: Option<usize>,
}

impl LineRange {
    /// Parses `10..20`, `10..`, `..20`, `10..=20`, or `10`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let num = |t: &str| -> Result<usize, String> {
            t.trim()
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("invalid line number {t:?} in range {s:?}"))
        };
        let r = match s.split_once("..") {
            None => {
                let n = num(s)?;
                Self {
                    start: n,
                    end: Some(n),
                }
            }
            Some((a, b)) => {
                let b = b.strip_prefix('=').unwrap_or(b);
                Self {
                    start: if a.trim().is_empty() { 1 } else { num(a)? },
                    end: if b.trim().is_empty() {
                        None
                    } else {
                        Some(num(b)?)
                    },
                }
            }
        };
        if r.end.is_some_and(|e| e < r.start) {
            return Err(format!("empty line range {s:?}"));
        }
        Ok(r)
    }

    fn contains(&self, line: usize) -> bool {
        line >= self.start && self.end.is_none_or(|e| line <= e)
    }
}

/// Decodes bytes as the scanner sees them (UTF-16 BOM aware, UTF-8 BOM stripped).
fn decode(data: &[u8]) -> String {
    let utf16 = |be: bool| {
        let units: Vec<u16> = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| {
                if be {
                    u16::from_be_bytes(c)
                } else {
                    u16::from_le_bytes(c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xFF, 0xFE, ..] => utf16(false),
        [0xFE, 0xFF, ..] => utf16(true),
        _ => {
            String::from_utf8_lossy(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data)).into_owned()
        }
    }
}

/// Path used for classification: relative to the working directory when possible, so
/// ancestor directories such as `/tmp/test/` do not change the class.
fn classify_path(path: &Path) -> &Path {
    if path.is_absolute()
        && let Ok(cwd) = std::env::current_dir()
        && let Ok(rel) = path.strip_prefix(&cwd)
    {
        return rel;
    }
    if path.is_absolute() {
        return path.file_name().map_or(path, Path::new);
    }
    path
}

pub fn explain(
    path: &Path,
    reg: &Registry,
    opts: ScanOptions,
    range: Option<LineRange>,
) -> Result<ExplainReport> {
    if path.is_dir() {
        bail!("{} is a directory; explain takes a file", path.display());
    }
    let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let det = reg.detect_with_reason(path, &data);
    let lang = det.lang.unwrap_or(LangId::UNKNOWN);
    let opts = ScanOptions {
        compute_tokens: true,
        compute_complexity: true,
        ..opts
    };
    let (report, classes) = scan_lines(reg, lang, &data, &opts);
    let binary = is_binary(&data);
    let mut class = reg.classify_file(classify_path(path), &data, det.lang, None);
    if report.is_minified && !matches!(class, FileClass::Vendored | FileClass::Generated) {
        class = FileClass::Minified;
    }

    let lines = if binary {
        Vec::new()
    } else {
        let text = decode(&data);
        let mut texts = text.lines();
        classes
            .iter()
            .enumerate()
            .map(|(i, c)| (i + 1, *c, texts.next().unwrap_or("")))
            .filter(|(n, _, _)| range.is_none_or(|r| r.contains(*n)))
            .map(|(line_number, class, t)| ExplainLine {
                line_number,
                class,
                text: t.to_string(),
            })
            .collect()
    };

    Ok(ExplainReport {
        schema_version: SCHEMA_VERSION,
        path: path.display().to_string(),
        language: det
            .lang
            .map_or_else(|| "Unknown".to_string(), |l| reg.name(l).to_string()),
        detection_reason: det.reason,
        class,
        is_binary: binary,
        is_minified: report.is_minified,
        counts: report.counts,
        tokens: report.tokens,
        complexity: report.complexity,
        lines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_line_ranges() {
        let r = |s| LineRange::parse(s);
        assert_eq!(
            r("10..20"),
            Ok(LineRange {
                start: 10,
                end: Some(20)
            })
        );
        assert_eq!(
            r("10..=20"),
            Ok(LineRange {
                start: 10,
                end: Some(20)
            })
        );
        assert_eq!(
            r("5.."),
            Ok(LineRange {
                start: 5,
                end: None
            })
        );
        assert_eq!(
            r("..3"),
            Ok(LineRange {
                start: 1,
                end: Some(3)
            })
        );
        assert_eq!(
            r("7"),
            Ok(LineRange {
                start: 7,
                end: Some(7)
            })
        );
        assert!(r("0").is_err());
        assert!(r("9..2").is_err());
        assert!(r("a..b").is_err());
    }

    #[test]
    fn decodes_utf16() {
        let mut d = vec![0xFF, 0xFE];
        for u in "hi\nyo".encode_utf16() {
            d.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode(&d), "hi\nyo");
    }
}

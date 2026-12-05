//! Single-pass LLM token estimator.
//!
//! Approximates `o200k_base`: a byte-level model of its pre-tokenizer (camelCase words with
//! one leading space/punctuation byte, 3-digit number groups, punctuation runs that absorb
//! trailing newlines, whitespace runs that collapse up to the last newline) plus a length
//! model for BPE splits of long pieces. Resumable at any byte boundary.
//!
//! Calibrated against exact `o200k_base` counts on ~1,400 files (4.4 M tokens): 98.9% of
//! the exact total; Rust, Python, and JavaScript within 1.5%, Go/YAML/Markdown/TypeScript
//! within 7%, JSON about 12% low.

/// Letters a word holds before BPE splits it.
const WORD_BASE: u32 = 6;
/// Extra letters per additional token for long words.
const WORD_STEP: u32 = 4;
/// Punctuation bytes per token.
const PUNCT_STEP: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Start,
    Word {
        len: u32,
        lower: bool,
    },
    Digits {
        len: u32,
    },
    Punct {
        len: u32,
    },
    /// Newlines directly after punctuation (part of the same pre-token).
    PunctNl,
    Ws {
        newline: bool,
        trailing: u32,
    },
    /// Continuation bytes of a 3/4-byte UTF-8 character (counted at its lead byte).
    Wide,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TokenCounter {
    count: u64,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Upper,
    Lower,
    Digit,
    Space,
    Newline,
    Punct,
    WideLead,
    Cont,
}

#[inline]
fn class(b: u8) -> Class {
    match b {
        b'A'..=b'Z' => Class::Upper,
        b'a'..=b'z' | 0xC0..=0xDF => Class::Lower,
        b'0'..=b'9' => Class::Digit,
        b' ' | b'\t' | b'\x0b' | b'\x0c' => Class::Space,
        b'\n' | b'\r' => Class::Newline,
        0x80..=0xBF => Class::Cont,
        0xE0..=0xFF => Class::WideLead,
        _ => Class::Punct,
    }
}

impl Default for TokenCounter {
    fn default() -> Self {
        Self {
            count: 0,
            state: State::Start,
        }
    }
}

impl TokenCounter {
    pub(crate) fn feed(&mut self, data: &[u8]) {
        for &b in data {
            self.byte(b);
        }
    }

    pub(crate) fn finish(mut self) -> u64 {
        self.flush(None);
        self.count
    }

    /// Ends the current piece; `next` is the class that follows (affects whitespace).
    fn flush(&mut self, next: Option<Class>) {
        let t = match self.state {
            State::Start | State::PunctNl | State::Wide => 0,
            State::Word { len, .. } => 1 + len.saturating_sub(WORD_BASE).div_ceil(WORD_STEP),
            State::Digits { len } => len.div_ceil(3),
            State::Punct { len } => len.div_ceil(PUNCT_STEP),
            State::Ws { newline, trailing } => {
                // The last space before a word or punctuation run is its prefix.
                let attaches = matches!(
                    next,
                    Some(Class::Upper | Class::Lower | Class::Punct | Class::WideLead)
                );
                let spaces = if attaches {
                    trailing.saturating_sub(1)
                } else {
                    trailing
                };
                u32::from(newline) + u32::from(spaces > 0)
            }
        };
        self.count += u64::from(t);
        self.state = State::Start;
    }

    #[inline]
    fn byte(&mut self, b: u8) {
        let c = class(b);
        self.state = match (self.state, c) {
            (State::Wide, Class::Cont) => State::Wide,
            (_, Class::Cont) => match self.state {
                // Stray continuation byte: treat as a letter.
                State::Word { len, lower } => State::Word {
                    len: len + 1,
                    lower,
                },
                _ => {
                    self.flush(Some(Class::Lower));
                    State::Word {
                        len: 1,
                        lower: true,
                    }
                }
            },
            (_, Class::WideLead) => {
                self.flush(Some(c));
                self.count += 1;
                State::Wide
            }
            (State::Word { len, lower }, Class::Lower) => State::Word {
                len: len + 1,
                lower: lower || c == Class::Lower,
            },
            (State::Word { len, lower: false }, Class::Upper) => State::Word {
                len: len + 1,
                lower: false,
            },
            // A single punctuation byte before letters is the word's prefix (`.foo`, `_bar`).
            (State::Punct { len: 1 }, Class::Upper | Class::Lower) => State::Word {
                len: 1,
                lower: c == Class::Lower,
            },
            (_, Class::Upper | Class::Lower) => {
                self.flush(Some(c));
                State::Word {
                    len: 1,
                    lower: c == Class::Lower,
                }
            }
            (State::Digits { len }, Class::Digit) => State::Digits { len: len + 1 },
            (_, Class::Digit) => {
                self.flush(Some(c));
                State::Digits { len: 1 }
            }
            (State::Punct { len }, Class::Punct) => State::Punct { len: len + 1 },
            (State::Punct { .. }, Class::Newline) => {
                self.flush(Some(c));
                State::PunctNl
            }
            (State::PunctNl, Class::Newline) => State::PunctNl,
            (_, Class::Punct) => {
                self.flush(Some(c));
                State::Punct { len: 1 }
            }
            (State::Ws { .. }, Class::Newline) => State::Ws {
                newline: true,
                trailing: 0,
            },
            (State::Ws { newline, trailing }, Class::Space) => State::Ws {
                newline,
                trailing: trailing + 1,
            },
            (State::PunctNl, Class::Space) => State::Ws {
                newline: false,
                trailing: 1,
            },
            (_, Class::Newline) => {
                self.flush(Some(c));
                State::Ws {
                    newline: true,
                    trailing: 0,
                }
            }
            (_, Class::Space) => {
                self.flush(Some(c));
                State::Ws {
                    newline: false,
                    trailing: 1,
                }
            }
        };
    }
}

/// Estimates `o200k_base` token count of `data` in one pass.
pub fn estimate_tokens(data: &[u8]) -> u64 {
    let mut t = TokenCounter::default();
    t.feed(data);
    t.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_shapes() {
        assert_eq!(estimate_tokens(b""), 0);
        assert_eq!(estimate_tokens(b"hello"), 1);
        assert_eq!(estimate_tokens(b"hello world"), 2);
        assert_eq!(estimate_tokens(b"getValue"), 2);
        assert_eq!(estimate_tokens(b"1234567"), 3);
        assert_eq!(estimate_tokens(b"a.b"), 2);
    }

    #[test]
    fn resumable_at_every_split() {
        let src =
            "fn main() {\n    let xValue = 12345;\n    // héllo 世界\n\tprintln!(\"{}\", x);\n}\n";
        let whole = estimate_tokens(src.as_bytes());
        for i in 0..=src.len() {
            let mut t = TokenCounter::default();
            t.feed(&src.as_bytes()[..i]);
            t.feed(&src.as_bytes()[i..]);
            assert_eq!(t.finish(), whole, "split at {i}");
        }
    }
}

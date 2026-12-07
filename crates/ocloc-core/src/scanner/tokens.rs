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
//!
//! Compiled at build time into a 37-state pair-stride DFA (two bytes per table lookup) with
//! 4-way interleaved streaming across synchronizing class pairs on buffers >= 2 KiB.

/// Letters a word holds before BPE splits it.
const WORD_BASE: u32 = 6;
/// Extra letters per additional token for long words.
const WORD_STEP: u32 = 4;
/// Punctuation bytes per token.
const PUNCT_STEP: u32 = 3;

const MAX_STATES: usize = 64;
const X4_MIN_LEN: usize = 2048;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Upper = 0,
    Lower = 1,
    Digit = 2,
    Space = 3,
    Newline = 4,
    Punct = 5,
    WideLead = 6,
    Cont = 7,
}

const ALL_CLASSES: [Class; 8] = [
    Class::Upper,
    Class::Lower,
    Class::Digit,
    Class::Space,
    Class::Newline,
    Class::Punct,
    Class::WideLead,
    Class::Cont,
];

const fn classify(b: u8) -> Class {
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

/// Reference token flush for `state` followed by `next`.
const fn flush_tokens(state: State, next: Option<Class>) -> u32 {
    match state {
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
            (if newline { 1 } else { 0 }) + (if spaces > 0 { 1 } else { 0 })
        }
    }
}

/// Exact single-byte reference transition returning `(next_state, emitted_tokens)`.
const fn step_ref(state: State, c: Class) -> (State, u32) {
    match (state, c) {
        (State::Wide, Class::Cont) => (State::Wide, 0),
        (_, Class::Cont) => match state {
            // Stray continuation byte: treat as a letter.
            State::Word { len, lower } => (
                State::Word {
                    len: len + 1,
                    lower,
                },
                0,
            ),
            _ => (
                State::Word {
                    len: 1,
                    lower: true,
                },
                flush_tokens(state, Some(Class::Lower)),
            ),
        },
        (_, Class::WideLead) => (State::Wide, flush_tokens(state, Some(c)) + 1),
        (State::Word { len, .. }, Class::Lower) => (
            State::Word {
                len: len + 1,
                lower: true,
            },
            0,
        ),
        (State::Word { len, lower: false }, Class::Upper) => (
            State::Word {
                len: len + 1,
                lower: false,
            },
            0,
        ),
        // A single punctuation byte before letters is the word's prefix (`.foo`, `_bar`).
        (State::Punct { len: 1 }, Class::Upper | Class::Lower) => (
            State::Word {
                len: 1,
                lower: matches!(c, Class::Lower),
            },
            0,
        ),
        (_, Class::Upper | Class::Lower) => (
            State::Word {
                len: 1,
                lower: matches!(c, Class::Lower),
            },
            flush_tokens(state, Some(c)),
        ),
        (State::Digits { len }, Class::Digit) => (State::Digits { len: len + 1 }, 0),
        (_, Class::Digit) => (State::Digits { len: 1 }, flush_tokens(state, Some(c))),
        (State::Punct { len }, Class::Punct) => (State::Punct { len: len + 1 }, 0),
        (State::Punct { .. }, Class::Newline) => (State::PunctNl, flush_tokens(state, Some(c))),
        (State::PunctNl, Class::Newline) => (State::PunctNl, 0),
        (_, Class::Punct) => (State::Punct { len: 1 }, flush_tokens(state, Some(c))),
        (State::Ws { .. }, Class::Newline) => (
            State::Ws {
                newline: true,
                trailing: 0,
            },
            0,
        ),
        (State::Ws { newline, trailing }, Class::Space) => (
            State::Ws {
                newline,
                trailing: trailing + 1,
            },
            0,
        ),
        (State::PunctNl, Class::Space) => (
            State::Ws {
                newline: false,
                trailing: 1,
            },
            0,
        ),
        (_, Class::Newline) => (
            State::Ws {
                newline: true,
                trailing: 0,
            },
            flush_tokens(state, Some(c)),
        ),
        (_, Class::Space) => (
            State::Ws {
                newline: false,
                trailing: 1,
            },
            flush_tokens(state, Some(c)),
        ),
    }
}

/// Folds unbounded run lengths into a finite canonical set, emitting owed tokens eagerly.
const fn canonicalize(state: State) -> (State, u32) {
    match state {
        State::Word { mut len, lower } => {
            let mut emit = 0;
            while len >= 11 {
                len -= WORD_STEP;
                emit += 1;
            }
            (State::Word { len, lower }, emit)
        }
        State::Digits { mut len } => {
            let mut emit = 0;
            while len >= 4 {
                len -= 3;
                emit += 1;
            }
            (State::Digits { len }, emit)
        }
        State::Punct { mut len } => {
            let mut emit = 0;
            while len >= 7 {
                len -= PUNCT_STEP;
                emit += 1;
            }
            (State::Punct { len }, emit)
        }
        State::Ws { newline, trailing } => (
            State::Ws {
                newline,
                trailing: if trailing > 2 { 2 } else { trailing },
            },
            0,
        ),
        other => (other, 0),
    }
}

const fn state_eq(a: State, b: State) -> bool {
    match (a, b) {
        (State::Start, State::Start)
        | (State::PunctNl, State::PunctNl)
        | (State::Wide, State::Wide) => true,
        (
            State::Word {
                len: l1,
                lower: lo1,
            },
            State::Word {
                len: l2,
                lower: lo2,
            },
        ) => l1 == l2 && lo1 == lo2,
        (State::Digits { len: l1 }, State::Digits { len: l2 })
        | (State::Punct { len: l1 }, State::Punct { len: l2 }) => l1 == l2,
        (
            State::Ws {
                newline: n1,
                trailing: t1,
            },
            State::Ws {
                newline: n2,
                trailing: t2,
            },
        ) => n1 == n2 && t1 == t2,
        _ => false,
    }
}

/// Compile-time pair-stride DFA tables (~14.5 KiB in `.rodata`).
struct Dfa {
    /// Pair transition: `(premultiplied_state | chi[b0] | clo[b1]) -> next_state << 6`.
    next2: [u16; 4096],
    /// Pair emission: `(premultiplied_state | chi[b0] | clo[b1]) -> emitted tokens`.
    emit2: [u8; 4096],
    /// Single-byte transition for odd tail bytes: `(state * 8 + class) -> (emit << 8) | next`.
    t1: [u16; MAX_STATES * 8],
    /// Final flush tokens owed for each DFA state.
    fin: [u8; MAX_STATES],
    /// Byte -> class (0..8).
    class: [u8; 256],
    /// Byte -> `class << 3` (first byte of a pair).
    chi: [u16; 256],
    /// Byte -> `class` (second byte of a pair).
    clo: [u16; 256],
    /// Synchronizing class pairs: `sync[(c0 << 3) | c1] = unique next state` or `u16::MAX`.
    sync: [u16; 64],
}

impl Dfa {
    const fn build() -> Self {
        let mut states = [State::Start; MAX_STATES];
        let mut n = 1usize;
        let mut trans1 = [[(0usize, 0u32); 8]; MAX_STATES];

        let mut i = 0;
        while i < n {
            let mut c = 0;
            while c < 8 {
                let (raw_next, e0) = step_ref(states[i], ALL_CLASSES[c]);
                let (ns, e1) = canonicalize(raw_next);
                let mut found = n;
                let mut k = 0;
                while k < n {
                    if state_eq(states[k], ns) {
                        found = k;
                        break;
                    }
                    k += 1;
                }
                if found == n {
                    assert!(n < MAX_STATES, "token DFA exceeded 64 states");
                    states[n] = ns;
                    n += 1;
                }
                trans1[i][c] = (found, e0 + e1);
                c += 1;
            }
            i += 1;
        }

        let mut next2 = [0u16; 4096];
        let mut emit2 = [0u8; 4096];
        let mut t1 = [0u16; MAX_STATES * 8];
        let mut s = 0;
        while s < n {
            let mut a = 0;
            while a < 8 {
                let (m, e0) = trans1[s][a];
                t1[s * 8 + a] = ((e0 as u16) << 8) | (m as u16);
                let mut b = 0;
                while b < 8 {
                    let (z, e1) = trans1[m][b];
                    let idx = (s << 6) | (a << 3) | b;
                    next2[idx] = (z << 6) as u16;
                    emit2[idx] = (e0 + e1) as u8;
                    b += 1;
                }
                a += 1;
            }
            s += 1;
        }

        // Identify synchronizing class pairs: pairs `(a, b)` that force the exact same
        // destination state regardless of the preceding state.
        let mut sync = [u16::MAX; 64];
        let mut a = 0;
        while a < 8 {
            let mut b = 0;
            while b < 8 {
                let target = trans1[trans1[0][a].0][b].0;
                let mut all_same = true;
                let mut st = 1;
                while st < n {
                    if trans1[trans1[st][a].0][b].0 != target {
                        all_same = false;
                        break;
                    }
                    st += 1;
                }
                if all_same {
                    sync[(a << 3) | b] = target as u16;
                }
                b += 1;
            }
            a += 1;
        }

        let mut fin = [0u8; MAX_STATES];
        let mut k = 0;
        while k < n {
            fin[k] = flush_tokens(states[k], None) as u8;
            k += 1;
        }

        let mut class = [0u8; 256];
        let mut chi = [0u16; 256];
        let mut clo = [0u16; 256];
        let mut b = 0;
        while b < 256 {
            let c = classify(b as u8) as u8;
            class[b] = c;
            chi[b] = (c as u16) << 3;
            clo[b] = c as u16;
            b += 1;
        }

        Self {
            next2,
            emit2,
            t1,
            fin,
            class,
            chi,
            clo,
            sync,
        }
    }

    /// Runs a single pair-stride stream starting from premultiplied state `s` (`state << 6`).
    /// Returns `(emitted_tokens, end_state_index)`.
    #[inline(always)]
    fn run_single(&self, data: &[u8], mut s: usize) -> (u64, usize) {
        let mut count = 0u64;
        let (pairs, rem) = data.as_chunks::<2>();
        for &[b0, b1] in pairs {
            let i = (s | self.chi[b0 as usize] as usize | self.clo[b1 as usize] as usize) & 4095;
            count += u64::from(self.emit2[i]);
            s = self.next2[i] as usize;
        }
        let mut st = s >> 6;
        for &b in rem {
            let e = self.t1[st * 8 + self.class[b as usize] as usize];
            count += u64::from(e >> 8);
            st = (e & 0xff) as usize;
        }
        (count, st)
    }

    /// Finds the first offset `>= from` whose preceding two bytes form a synchronizing class pair.
    #[inline]
    fn find_cut(&self, data: &[u8], from: usize) -> Option<(usize, usize)> {
        let lim = (from + 4096).min(data.len());
        let mut i = from.max(2);
        while i < lim {
            let pair = ((self.class[data[i - 2] as usize] as usize) << 3)
                | self.class[data[i - 1] as usize] as usize;
            let z = self.sync[pair];
            if z != u16::MAX {
                return Some((i, z as usize));
            }
            i += 1;
        }
        None
    }

    /// Runs `data` from `start_state` using 4 interleaved streams when `data.len() >= 2048`.
    #[inline]
    fn run(&self, data: &[u8], start_state: usize) -> (u64, usize) {
        if data.len() < X4_MIN_LEN {
            return self.run_single(data, start_state << 6);
        }
        let q = data.len() / 4;
        let (Some((c1, s1)), Some((c2, s2)), Some((c3, s3))) = (
            self.find_cut(data, q),
            self.find_cut(data, 2 * q),
            self.find_cut(data, 3 * q),
        ) else {
            return self.run_single(data, start_state << 6);
        };
        if !(c1 < c2 && c2 < c3) {
            return self.run_single(data, start_state << 6);
        }

        let slices = [&data[..c1], &data[c1..c2], &data[c2..c3], &data[c3..]];
        let pairs = slices.iter().map(|x| x.len() / 2).min().unwrap_or(0);
        let mut s = [start_state << 6, s1 << 6, s2 << 6, s3 << 6];
        let mut cnt = [0u64; 4];
        let len2 = pairs * 2;
        let (a, b, c, d) = (
            &slices[0][..len2],
            &slices[1][..len2],
            &slices[2][..len2],
            &slices[3][..len2],
        );

        for k in 0..pairs {
            let p0 = 2 * k;
            let p1 = p0 + 1;
            let i0 = (s[0] | self.chi[a[p0] as usize] as usize | self.clo[a[p1] as usize] as usize)
                & 4095;
            let i1 = (s[1] | self.chi[b[p0] as usize] as usize | self.clo[b[p1] as usize] as usize)
                & 4095;
            let i2 = (s[2] | self.chi[c[p0] as usize] as usize | self.clo[c[p1] as usize] as usize)
                & 4095;
            let i3 = (s[3] | self.chi[d[p0] as usize] as usize | self.clo[d[p1] as usize] as usize)
                & 4095;
            cnt[0] += u64::from(self.emit2[i0]);
            cnt[1] += u64::from(self.emit2[i1]);
            cnt[2] += u64::from(self.emit2[i2]);
            cnt[3] += u64::from(self.emit2[i3]);
            s = [
                self.next2[i0] as usize,
                self.next2[i1] as usize,
                self.next2[i2] as usize,
                self.next2[i3] as usize,
            ];
        }

        let mut total = 0u64;
        let mut last = start_state;
        for j in 0..4 {
            let (tail_cnt, st) = self.run_single(&slices[j][len2..], s[j]);
            total += cnt[j] + tail_cnt;
            last = st;
        }
        (total, last)
    }
}

static DFA: Dfa = Dfa::build();

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TokenCounter {
    count: u64,
    state: u8,
}

impl TokenCounter {
    pub(crate) fn feed(&mut self, data: &[u8]) {
        let (delta, next_state) = DFA.run(data, self.state as usize);
        self.count += delta;
        self.state = next_state as u8;
    }

    pub(crate) fn finish(self) -> u64 {
        self.count + u64::from(DFA.fin[self.state as usize])
    }
}

/// Estimates `o200k_base` token count of `data` in one pass.
pub fn estimate_tokens(data: &[u8]) -> u64 {
    let (count, end) = DFA.run(data, 0);
    count + u64::from(DFA.fin[end])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference_estimate(data: &[u8]) -> u64 {
        let mut count = 0u64;
        let mut state = State::Start;
        for &b in data {
            let (next, emit) = step_ref(state, classify(b));
            state = next;
            count += u64::from(emit);
        }
        count + u64::from(flush_tokens(state, None))
    }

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
        assert_eq!(whole, reference_estimate(src.as_bytes()));
        for i in 0..=src.len() {
            let mut t = TokenCounter::default();
            t.feed(&src.as_bytes()[..i]);
            t.feed(&src.as_bytes()[i..]);
            assert_eq!(t.finish(), whole, "split at {i}");
        }
    }

    #[test]
    fn dfa_matches_reference_short_and_long_runs() {
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut next_u32 = || {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (rng >> 33) as u32
        };

        // 5,000 short mixed buffers
        for round in 0..5000usize {
            let len = (round % 97) + 1;
            let v: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next_u32();
                    match r % 10 {
                        0..=3 => b"abcXYZ019 \n\t._-(){}\r"[(r >> 8) as usize % 20],
                        4 => (r >> 8) as u8,
                        5 => b' ',
                        6 => b'a' + ((r >> 8) % 26) as u8,
                        7 => b'0' + ((r >> 8) % 10) as u8,
                        8 => b".,;:!"[(r >> 8) as usize % 5],
                        _ => b'\n',
                    }
                })
                .collect();
            let expected = reference_estimate(&v);
            assert_eq!(estimate_tokens(&v), expected, "short round {round}");
        }

        // Long uniform runs testing folding boundaries
        for (ch, max_len) in [
            (b'a', 2600usize),
            (b'A', 2600),
            (b'1', 2600),
            (b'.', 2600),
            (b' ', 2600),
            (b'\n', 100),
        ] {
            let mut run = vec![ch; max_len];
            assert_eq!(estimate_tokens(&run), reference_estimate(&run));
            run.push(b'x');
            assert_eq!(estimate_tokens(&run), reference_estimate(&run));
        }
    }

    #[test]
    fn dfa_x4_and_random_chunk_splits_match_reference() {
        let mut rng = 0x1234_5678_9abc_def0u64;
        let mut next_u32 = || {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (rng >> 33) as u32
        };

        // 400 large buffers (2 KiB..10 KiB) tested whole AND split into random chunks
        for round in 0..400usize {
            let len = X4_MIN_LEN + (round * 37) % 8192;
            let v: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next_u32();
                    match (r % 16, round % 4) {
                        (_, 3) => (r >> 8) as u8,
                        (0..=8, _) => b'a' + ((r >> 8) % 26) as u8,
                        (9, _) => b' ',
                        (10, _) => b'\n',
                        (11, _) => b'A' + ((r >> 8) % 26) as u8,
                        (12, _) => b'0' + ((r >> 8) % 10) as u8,
                        (13, _) => b"._(){};"[(r >> 8) as usize % 7],
                        (14, 1) => 0xE4,
                        (14, _) => b' ',
                        _ => b"\t\r,=-"[(r >> 8) as usize % 5],
                    }
                })
                .collect();
            let expected = reference_estimate(&v);
            assert_eq!(estimate_tokens(&v), expected, "x4 whole round {round}");

            // Random multi-chunk streaming split (both small & >= X4_MIN_LEN odd/even chunks)
            let mut tc = TokenCounter::default();
            let mut pos = 0;
            while pos < v.len() {
                let step = match next_u32() % 4 {
                    0 => 1 + (next_u32() as usize % 17),
                    1 => 100 + (next_u32() as usize % 511),
                    _ => X4_MIN_LEN + (next_u32() as usize % 2049),
                };
                let end = (pos + step).min(v.len());
                tc.feed(&v[pos..end]);
                pos = end;
            }
            assert_eq!(tc.finish(), expected, "x4 streaming round {round}");
        }
    }
}

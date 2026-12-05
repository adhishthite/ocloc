//! Exact multi-byte search for the code-mode skip: jump to the next byte in a language's
//! `code_set` (the bytes that need a lexer decision).
//!
//! `CodeMatcher::new` runs at compile time for built-in languages and picks:
//! - 1..=3 trigger bytes: `memchr` / `memchr2` / `memchr3` (SIMD in the `memchr` crate).
//! - 4..=8 / 9..=16 trigger bytes: one / two exact nibble lookup tables, checked 16 or 32
//!   bytes per step with NEON (aarch64) or AVX2 / SSSE3 (x86_64, detected at run time).
//! - More than 16 trigger bytes (and the complexity set): the `[bool; 256]` table.
//!
//! Nibble tables: trigger `t[i]` owns bit `i % 8` of table group `i / 8` and sets it in
//! `lo[t & 0xf]` and `hi[t >> 4]`. For a byte `b`, `lo[b & 0xf] & hi[b >> 4]` has bit `i`
//! only if `t[i]` has both nibbles of `b`, i.e. `t[i] == b`. One bit per trigger makes the
//! test exact (no false positives) for any set of up to 8 bytes per group.
#![allow(unsafe_code)]

use memchr::{memchr, memchr2, memchr3};

/// Byte-search strategy for one code set. `Copy` and heap-free (lives in `Syntax`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeMatcher {
    Memchr1(u8),
    Memchr2(u8, u8),
    Memchr3(u8, u8, u8),
    Nibble8(Lut<1>),
    Nibble16(Lut<2>),
    /// Too many trigger bytes for the tables: look up the caller's `[bool; 256]` set.
    Scalar,
}

impl CodeMatcher {
    pub(crate) const fn new(set: &[bool; 256]) -> Self {
        let mut t = [0u8; 16];
        let mut n = 0;
        let mut b = 0;
        while b < 256 {
            if set[b] {
                if n == t.len() {
                    return Self::Scalar;
                }
                t[n] = b as u8;
                n += 1;
            }
            b += 1;
        }
        let t = t.split_at(n).0;
        match n {
            0 => Self::Scalar,
            1 => Self::Memchr1(t[0]),
            2 => Self::Memchr2(t[0], t[1]),
            3 => Self::Memchr3(t[0], t[1], t[2]),
            4..=8 => Self::Nibble8(Lut::new(t)),
            _ => Self::Nibble16(Lut::new(t)),
        }
    }

    /// Index of the first byte of `hay` in the code set. `set` must be the set this matcher
    /// was built from (only `Scalar` reads it).
    #[inline]
    pub(crate) fn find(&self, hay: &[u8], set: &[bool; 256]) -> Option<usize> {
        match self {
            Self::Memchr1(a) => memchr(*a, hay),
            Self::Memchr2(a, b) => memchr2(*a, *b, hay),
            Self::Memchr3(a, b, c) => memchr3(*a, *b, *c, hay),
            Self::Nibble8(lut) => lut.find(hay),
            Self::Nibble16(lut) => lut.find(hay),
            Self::Scalar => hay.iter().position(|&b| set[b as usize]),
        }
    }
}

/// Exact nibble lookup tables for up to `8 * N` trigger bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lut<const N: usize> {
    lo: [[u8; 16]; N],
    hi: [[u8; 16]; N],
}

impl<const N: usize> Lut<N> {
    const fn new(t: &[u8]) -> Self {
        assert!(t.len() <= 8 * N, "too many trigger bytes");
        let mut lut = Self {
            lo: [[0; 16]; N],
            hi: [[0; 16]; N],
        };
        let mut i = 0;
        while i < t.len() {
            let bit = 1 << (i % 8);
            lut.lo[i / 8][(t[i] & 0xf) as usize] |= bit;
            lut.hi[i / 8][(t[i] >> 4) as usize] |= bit;
            i += 1;
        }
        lut
    }

    /// Portable search: inputs shorter than one vector, and targets without a kernel.
    fn find_scalar(&self, hay: &[u8]) -> Option<usize> {
        hay.iter().position(|&b| {
            let (l, h) = ((b & 0xf) as usize, (b >> 4) as usize);
            (0..N).any(|g| self.lo[g][l] & self.hi[g][h] != 0)
        })
    }

    #[inline]
    fn find(&self, hay: &[u8]) -> Option<usize> {
        #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
        if hay.len() >= 16 {
            // SAFETY: NEON is enabled for the whole build (`cfg` above).
            return unsafe { neon::find(self, hay) };
        }
        #[cfg(target_arch = "x86_64")]
        if hay.len() >= 16 {
            if hay.len() >= 32 && std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 support was just detected.
                return unsafe { x86::find_avx2(self, hay) };
            }
            if std::arch::is_x86_feature_detected!("ssse3") {
                // SAFETY: SSSE3 support was just detected.
                return unsafe { x86::find_ssse3(self, hay) };
            }
        }
        self.find_scalar(hay)
    }
}

/// First hit in a `len >= C` byte input, given `first(at)`: the first hit in the `C` bytes
/// at `at`. The last chunk is aligned to the end of the input; it overlaps bytes that already
/// missed, so its first hit is still the first hit overall. `first` sees only `at <= len - C`.
#[inline(always)]
fn chunks<const C: usize>(len: usize, first: impl Fn(usize) -> Option<usize>) -> Option<usize> {
    debug_assert!(len >= C);
    let last = len - C;
    let mut at = 0;
    while at < last {
        if let Some(k) = first(at) {
            return Some(at + k);
        }
        at += C;
    }
    first(last).map(|k| last + k)
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod neon {
    use super::{Lut, chunks};
    use core::arch::aarch64::*;

    /// Requires `hay.len() >= 16`. 32 bytes per step, with a horizontal-max early skip.
    #[target_feature(enable = "neon")]
    pub(super) fn find<const N: usize>(lut: &Lut<N>, hay: &[u8]) -> Option<usize> {
        // SAFETY (all loads): `chunks` only passes `at <= len - C`, so every 16-byte load
        // below stays inside `hay`; the tables are 16-byte arrays.
        let lo = lut.lo.map(|t| unsafe { vld1q_u8(t.as_ptr()) });
        let hi = lut.hi.map(|t| unsafe { vld1q_u8(t.as_ptr()) });
        let hits = |at: usize| {
            let v = unsafe { vld1q_u8(hay.as_ptr().add(at)) };
            // `>> 4` yields 0..=15 for every byte, including 0x80..=0xFF.
            let (l, h) = (vandq_u8(v, vdupq_n_u8(0x0f)), vshrq_n_u8::<4>(v));
            let mut m = vdupq_n_u8(0);
            for g in 0..N {
                m = vorrq_u8(m, vandq_u8(vqtbl1q_u8(lo[g], l), vqtbl1q_u8(hi[g], h)));
            }
            m
        };
        if hay.len() < 32 {
            return chunks::<16>(hay.len(), |at| first_lane(hits(at)));
        }
        chunks::<32>(hay.len(), |at| {
            let (a, b) = (hits(at), hits(at + 16));
            if vmaxvq_u8(vorrq_u8(a, b)) == 0 {
                return None;
            }
            first_lane(a).or_else(|| first_lane(b).map(|k| 16 + k))
        })
    }

    /// Index of the first nonzero lane. Narrowing `u16` lanes by `>> 4` packs each byte lane
    /// into one nibble of a `u64` (lane `j` at bits `4j..4j + 4`).
    #[target_feature(enable = "neon")]
    #[inline]
    fn first_lane(m: uint8x16_t) -> Option<usize> {
        let lanes = vreinterpretq_u16_u8(vtstq_u8(m, m));
        let mask = vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<4>(lanes)));
        (mask != 0).then(|| mask.trailing_zeros() as usize / 4)
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{Lut, chunks};
    use core::arch::x86_64::*;

    /// Requires `hay.len() >= 16`.
    #[target_feature(enable = "ssse3")]
    pub(super) fn find_ssse3<const N: usize>(lut: &Lut<N>, hay: &[u8]) -> Option<usize> {
        // SAFETY (all loads): `chunks` only passes `at <= len - 16`; tables are 16 bytes.
        let lo = lut
            .lo
            .map(|t| unsafe { _mm_loadu_si128(t.as_ptr().cast()) });
        let hi = lut
            .hi
            .map(|t| unsafe { _mm_loadu_si128(t.as_ptr().cast()) });
        let nib = _mm_set1_epi8(0x0f);
        chunks::<16>(hay.len(), |at| {
            let v = unsafe { _mm_loadu_si128(hay.as_ptr().add(at).cast()) };
            // Mask both nibbles: `pshufb` zeroes a lane whose index has bit 7 set.
            let l = _mm_and_si128(v, nib);
            let h = _mm_and_si128(_mm_srli_epi16::<4>(v), nib);
            let mut m = _mm_setzero_si128();
            for g in 0..N {
                let hit = _mm_and_si128(_mm_shuffle_epi8(lo[g], l), _mm_shuffle_epi8(hi[g], h));
                m = _mm_or_si128(m, hit);
            }
            let miss = _mm_movemask_epi8(_mm_cmpeq_epi8(m, _mm_setzero_si128())) as u32;
            let hit = !miss & 0xffff;
            (hit != 0).then(|| hit.trailing_zeros() as usize)
        })
    }

    /// Requires `hay.len() >= 32`. `vpshufb` looks up within each 128-bit half, so the
    /// tables are broadcast to both halves.
    #[target_feature(enable = "avx2")]
    pub(super) fn find_avx2<const N: usize>(lut: &Lut<N>, hay: &[u8]) -> Option<usize> {
        // SAFETY (all loads): `chunks` only passes `at <= len - 32`; tables are 16 bytes.
        let wide = |t: [u8; 16]| {
            _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(t.as_ptr().cast()) })
        };
        let (lo, hi) = (lut.lo.map(wide), lut.hi.map(wide));
        let nib = _mm256_set1_epi8(0x0f);
        chunks::<32>(hay.len(), |at| {
            let v = unsafe { _mm256_loadu_si256(hay.as_ptr().add(at).cast()) };
            let l = _mm256_and_si256(v, nib);
            let h = _mm256_and_si256(_mm256_srli_epi16::<4>(v), nib);
            let mut m = _mm256_setzero_si256();
            for g in 0..N {
                let hit =
                    _mm256_and_si256(_mm256_shuffle_epi8(lo[g], l), _mm256_shuffle_epi8(hi[g], h));
                m = _mm256_or_si256(m, hit);
            }
            let miss = _mm256_movemask_epi8(_mm256_cmpeq_epi8(m, _mm256_setzero_si256())) as u32;
            let hit = !miss;
            (hit != 0).then(|| hit.trailing_zeros() as usize)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LangId, Registry};

    fn naive(hay: &[u8], set: &[bool; 256]) -> Option<usize> {
        hay.iter().position(|&b| set[b as usize])
    }

    /// Every search path available on this machine for `m` (dispatch plus each kernel).
    fn all_paths(m: &CodeMatcher, hay: &[u8], set: &[bool; 256]) -> Vec<Option<usize>> {
        let mut out = vec![m.find(hay, set)];
        match m {
            CodeMatcher::Nibble8(l) => lut_paths(l, hay, &mut out),
            CodeMatcher::Nibble16(l) => lut_paths(l, hay, &mut out),
            _ => {}
        }
        out
    }

    fn lut_paths<const N: usize>(lut: &Lut<N>, hay: &[u8], out: &mut Vec<Option<usize>>) {
        out.push(lut.find_scalar(hay));
        #[cfg(target_arch = "x86_64")]
        {
            if hay.len() >= 16 && std::arch::is_x86_feature_detected!("ssse3") {
                // SAFETY: feature detected.
                out.push(unsafe { x86::find_ssse3(lut, hay) });
            }
            if hay.len() >= 32 && std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: feature detected.
                out.push(unsafe { x86::find_avx2(lut, hay) });
            }
        }
    }

    fn assert_same(m: &CodeMatcher, hay: &[u8], set: &[bool; 256]) {
        let want = naive(hay, set);
        for got in all_paths(m, hay, set) {
            assert_eq!(got, want, "{m:?} on {hay:02x?}");
        }
    }

    /// Differential check of `CodeMatcher::new(set)` against the naive table scan.
    fn check(set: &[bool; 256]) {
        let m = CodeMatcher::new(set);
        let triggers: Vec<u8> = (0..=255).filter(|&b| set[b as usize]).collect();
        let filler: Vec<u8> = (0..=255).filter(|&b| !set[b as usize]).collect();
        if filler.is_empty() || triggers.is_empty() {
            return;
        }
        // No-match background that mixes every non-trigger byte (high-bit bytes included).
        let base: Vec<u8> = (0..200).map(|i| filler[(i * 37) % filler.len()]).collect();
        let mut buf = base.clone();
        for off in [0, 1, 3, 7, 15] {
            for len in 0..=130 {
                let hay = &mut buf[off..off + len];
                assert_same(&m, hay, set);
                for pos in [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, len.wrapping_sub(1)] {
                    if pos >= len {
                        continue;
                    }
                    let t = triggers[(off + len + pos) % triggers.len()];
                    hay[pos] = t;
                    assert_same(&m, hay, set);
                    // A later trigger must not mask the earlier one.
                    hay[len - 1] = triggers[0];
                    assert_same(&m, hay, set);
                    hay.copy_from_slice(&base[off..off + len]);
                }
            }
        }
        // Each trigger as the only hit, at the first and last byte and around lane 16.
        for &t in &triggers {
            for pos in [0, 15, 16, 31, 99] {
                buf[..100].copy_from_slice(&base[..100]);
                buf[pos] = t;
                assert_same(&m, &buf[..100], set);
            }
        }
        // Every byte value 0x00..=0xFF at every lane position, from every start offset.
        let all: Vec<u8> = (0..512).map(|i| i as u8).collect();
        for start in 0..256 {
            assert_same(&m, &all[start..start + 256], set);
        }
    }

    fn set_of(bytes: &[u8]) -> [bool; 256] {
        let mut s = [false; 256];
        bytes.iter().for_each(|&b| s[b as usize] = true);
        s
    }

    #[test]
    fn matches_naive_for_every_builtin_code_set() {
        let reg = Registry::builtin();
        let mut nibble = 0;
        for id in (0..reg.len()).map(|i| LangId(i as u16)) {
            let syn = reg.syntax(id);
            let set = syn.code_set(false);
            assert_eq!(syn.code_matcher(false), CodeMatcher::new(set));
            assert_eq!(syn.code_matcher(true), CodeMatcher::Scalar);
            nibble += matches!(
                CodeMatcher::new(set),
                CodeMatcher::Nibble8(_) | CodeMatcher::Nibble16(_)
            ) as usize;
            check(set);
        }
        assert!(
            reg.len() >= 190 && nibble > 0,
            "{} langs, {nibble} nibble",
            reg.len()
        );
    }

    #[test]
    fn picks_strategy_by_trigger_count() {
        let bytes: Vec<u8> = (0..20).map(|i| 0x80u8.wrapping_add(i * 7)).collect();
        for n in 0..=20 {
            let m = CodeMatcher::new(&set_of(&bytes[..n]));
            let ok = match n {
                1 => matches!(m, CodeMatcher::Memchr1(_)),
                2 => matches!(m, CodeMatcher::Memchr2(..)),
                3 => matches!(m, CodeMatcher::Memchr3(..)),
                4..=8 => matches!(m, CodeMatcher::Nibble8(_)),
                9..=16 => matches!(m, CodeMatcher::Nibble16(_)),
                _ => m == CodeMatcher::Scalar,
            };
            assert!(ok, "{n} triggers -> {m:?}");
        }
    }

    #[test]
    fn matches_naive_for_adversarial_sets() {
        // Shared nibbles, high-bit bytes, and both extremes stress the table encoding.
        let same_hi: Vec<u8> = (0x80..=0x8f).collect();
        let same_lo: Vec<u8> = (0..16).map(|i| (i << 4) | 0x0f).collect();
        let diagonal: Vec<u8> = (0..16).map(|i| (i << 4) | i).collect();
        for bytes in [
            &[0x00, 0x7f, 0x80, 0xff][..],
            &same_hi[..8],
            &same_hi,
            &same_lo[..8],
            &same_lo,
            &diagonal[..9],
            &diagonal,
            b"\n\"'/#*`$",
            b"\n\"'/#*`${}()[]<@",
        ] {
            check(&set_of(bytes));
        }
        // Pseudo-random sets of every size up to 17 bytes.
        let mut x = 0x2545_f491_4f6c_dd1d_u64;
        for n in 1..=17 {
            for _ in 0..4 {
                let bytes: Vec<u8> = (0..n)
                    .map(|_| {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        (x >> 32) as u8
                    })
                    .collect();
                check(&set_of(&bytes));
            }
        }
    }
}

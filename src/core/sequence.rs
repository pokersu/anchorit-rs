//! 归一化后的对齐序列：纯 ASCII 走稠密字节路径，含非 ASCII 时走 Unicode 码点路径。
//!
//! 这是 engine / locate / resolve 三条业务路径共享的序列类型——序列在构造时
//! 一次性完成 ASCII 判定与编码，对齐调用不再重复转换。

use std::sync::OnceLock;

use super::alignment::{
    encode_chars, local_align as local_align_bytes, local_align_unicode, local_align_unicode_masked,
    local_global_align as local_global_align_bytes, local_global_align_unicode,
    make_score_matrix, top_k_ungapped_local_align, top_k_ungapped_local_align_unicode, Alignment,
};
use super::normalize::{score_matrix_strict, ALIGN_ALPHABET_STRICT};

/// Mask sentinel for Unicode sequences (far above any Unicode code point).
const MASK_CP: u32 = u32::MAX;

/// Index of `' '` in `ALIGN_ALPHABET_STRICT` (the alphabet is fixed: a-z, 0-9, space).
const SPACE_BYTE: u8 = 36;

/// Byte value used to mask a position in the ASCII path (one past the alphabet).
fn mask_byte() -> u8 {
    ALIGN_ALPHABET_STRICT.len() as u8
}

fn mask_matrix() -> &'static Vec<Vec<i32>> {
    static M: OnceLock<Vec<Vec<i32>>> = OnceLock::new();
    M.get_or_init(|| {
        let alphabet = format!("{ALIGN_ALPHABET_STRICT}#");
        let mut m = make_score_matrix(&alphabet, 1, -1);
        let mask = alphabet.len() - 1;
        for i in 0..m.len() {
            m[mask][i] = -100;
            m[i][mask] = -100;
        }
        m
    })
}

/// A normalized sequence, pre-encoded for the dense ASCII or Unicode alignment path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seq {
    Ascii(Vec<u8>),
    Unicode(Vec<u32>),
}

impl Seq {
    /// Build from normalized chars (all ASCII -> byte encoding, else code points).
    pub fn from_chars(chars: &[char]) -> Seq {
        if chars.iter().all(|c| c.is_ascii()) {
            Seq::Ascii(encode_chars(chars, ALIGN_ALPHABET_STRICT))
        } else {
            Seq::Unicode(chars.iter().map(|&c| c as u32).collect())
        }
    }

    /// Build from Unicode code points (all ASCII -> byte encoding, else kept as-is).
    pub fn from_cps(cps: &[u32]) -> Seq {
        if cps.iter().all(|&c| c < 0x80) {
            let lut = ascii_lut();
            let mut out = Vec::with_capacity(cps.len());
            for &c in cps {
                let v = lut[c as usize];
                if v == u8::MAX {
                    panic!("character '{}' not in alphabet", char::from_u32(c).unwrap());
                }
                out.push(v);
            }
            Seq::Ascii(out)
        } else {
            Seq::Unicode(cps.to_vec())
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Seq::Ascii(v) => v.len(),
            Seq::Unicode(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn slice(&self, start: usize, end: usize) -> Seq {
        match self {
            Seq::Ascii(v) => Seq::Ascii(v[start..end].to_vec()),
            Seq::Unicode(v) => Seq::Unicode(v[start..end].to_vec()),
        }
    }

    pub fn all_masked(&self) -> bool {
        match self {
            Seq::Ascii(v) => v.iter().all(|&x| x == mask_byte()),
            Seq::Unicode(v) => v.iter().all(|&x| x == MASK_CP),
        }
    }

    pub fn mask_range(&mut self, start: usize, len: usize) {
        match self {
            Seq::Ascii(v) => {
                let mb = mask_byte();
                for i in start..start + len {
                    v[i] = mb;
                }
            }
            Seq::Unicode(v) => {
                for i in start..start + len {
                    v[i] = MASK_CP;
                }
            }
        }
    }

    pub fn is_space(&self, i: usize) -> bool {
        match self {
            Seq::Ascii(v) => v[i] == SPACE_BYTE,
            Seq::Unicode(v) => v[i] == ' ' as u32,
        }
    }

    fn as_cp(&self) -> Vec<u32> {
        match self {
            Seq::Ascii(v) => {
                let alphabet = ALIGN_ALPHABET_STRICT.as_bytes();
                let mb = mask_byte();
                v.iter()
                    .map(|&b| {
                        if b == mb {
                            MASK_CP
                        } else {
                            alphabet[b as usize] as u32
                        }
                    })
                    .collect()
            }
            Seq::Unicode(v) => v.clone(),
        }
    }
}

fn ascii_lut() -> [u8; 256] {
    let mut lut = [u8::MAX; 256];
    for (i, &b) in ALIGN_ALPHABET_STRICT.as_bytes().iter().enumerate() {
        lut[b as usize] = i as u8;
    }
    lut
}

/// Local alignment of two pre-encoded sequences. `masked` selects the scoring
/// used by quote resolution (masked positions score -100).
pub fn local_align(
    a: &Seq,
    b: &Seq,
    masked: bool,
    gap_open: i32,
    gap_extend: i32,
) -> Alignment {
    match (a, b) {
        (Seq::Ascii(x), Seq::Ascii(y)) => {
            let matrix = if masked { mask_matrix() } else { score_matrix_strict() };
            local_align_bytes(x, y, matrix, gap_open, gap_extend)
        }
        _ => {
            let x = a.as_cp();
            let y = b.as_cp();
            if masked {
                local_align_unicode_masked(&x, &y, gap_open, gap_extend)
            } else {
                local_align_unicode(&x, &y, gap_open, gap_extend)
            }
        }
    }
}

/// Local-global alignment (engine's whole-span alignment).
pub fn local_global_align(a: &Seq, b: &Seq, gap_open: i32, gap_extend: i32) -> Alignment {
    match (a, b) {
        (Seq::Ascii(x), Seq::Ascii(y)) => {
            local_global_align_bytes(x, y, score_matrix_strict(), gap_open, gap_extend)
        }
        _ => {
            let x = a.as_cp();
            let y = b.as_cp();
            local_global_align_unicode(&x, &y, gap_open, gap_extend)
        }
    }
}

/// Top-k ungapped local alignments (engine's first-iteration candidate search).
pub fn top_k_ungapped(a: &Seq, b: &Seq, k: usize) -> Vec<Alignment> {
    match (a, b) {
        (Seq::Ascii(x), Seq::Ascii(y)) => {
            top_k_ungapped_local_align(x, y, score_matrix_strict(), k, false, false)
        }
        _ => {
            let x = a.as_cp();
            let y = b.as_cp();
            top_k_ungapped_local_align_unicode(&x, &y, k, false, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_byte_matches_alphabet() {
        assert_eq!(
            SPACE_BYTE,
            ALIGN_ALPHABET_STRICT.as_bytes().iter().position(|&b| b == b' ').unwrap() as u8
        );
    }

    #[test]
    fn ascii_and_unicode_paths_agree() {
        let a = Seq::from_chars(&"the quick brown fox".chars().collect::<Vec<_>>());
        let b = Seq::from_chars(&"a quick brown fox".chars().collect::<Vec<_>>());
        assert!(matches!(a, Seq::Ascii(_)));
        let aln = local_align(&a, &b, false, -2, -2);
        assert_eq!(aln.score, 16);

        let ua = Seq::Unicode("the quick brown fox".chars().map(|c| c as u32).collect());
        let ub = Seq::Unicode("a quick brown fox".chars().map(|c| c as u32).collect());
        let aln_u = local_align(&ua, &ub, false, -2, -2);
        assert_eq!(aln.score, aln_u.score);
    }

    #[test]
    fn masked_ascii_roundtrip_to_cp() {
        let mut s = Seq::from_chars(&"hello".chars().collect::<Vec<_>>());
        s.mask_range(0, 2);
        assert_eq!(s.as_cp()[0], MASK_CP);
        assert_eq!(s.as_cp()[2], 'l' as u32);
        assert!(!s.all_masked());
    }
}

//! Pure-Rust port of seq-smith's alignment core: four alignment strategies
//! (local / global / local-global / overlap) with affine gaps (Gotoh), plus
//! encode/decode/score-matrix and CIGAR / ASCII formatting.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// The kind of a contiguous run inside an alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentType {
    /// Characters present only in B (a gap in A, i.e. insertion in the query).
    AGap,
    /// Characters present only in A (a gap in B, i.e. deletion in the query).
    BGap,
    /// One-to-one character correspondence between the two sequences.
    Match,
}

/// A contiguous run within an alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fragment {
    pub fragment_type: FragmentType,
    pub sa_start: i32,
    pub sb_start: i32,
    pub len: i32,
}

/// Alignment statistics (seq-smith's `AlignmentStats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AlignmentStats {
    pub num_exact_matches: i32,
    pub num_positive_mismatches: i32,
    pub num_negative_mismatches: i32,
    pub num_a_gaps: i32,
    pub num_b_gaps: i32,
}

impl AlignmentStats {
    pub fn len(&self) -> i32 {
        self.num_exact_matches
            + self.num_positive_mismatches
            + self.num_negative_mismatches
            + self.num_a_gaps
            + self.num_b_gaps
    }
}

/// The result of aligning sequence A (reference) against sequence B (query).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alignment {
    pub score: i32,
    pub stats: AlignmentStats,
    pub fragments: Vec<Fragment>,
}

impl Alignment {
    pub fn a_start(&self) -> i32 {
        self.fragments.first().map_or(0, |f| f.sa_start)
    }

    pub fn a_end(&self) -> i32 {
        match self.fragments.last() {
            None => 0,
            Some(f) => {
                if f.fragment_type == FragmentType::AGap {
                    f.sa_start
                } else {
                    f.sa_start + f.len
                }
            }
        }
    }

    pub fn b_start(&self) -> i32 {
        self.fragments.first().map_or(0, |f| f.sb_start)
    }

    pub fn b_end(&self) -> i32 {
        match self.fragments.last() {
            None => 0,
            Some(f) => {
                if f.fragment_type == FragmentType::BGap {
                    f.sb_start
                } else {
                    f.sb_start + f.len
                }
            }
        }
    }
}

// 2-bit 回溯方向：每个 DP cell 只存 4 态方向（而非原 gap 长度编码的 i32）。
// traceback 逐格回溯、合并连续同方向格，语义与跳跃式回溯完全一致。
const DIR_MATCH: u8 = 0; // 对角线匹配
const DIR_GAP_A: u8 = 1; // 竖 gap：消耗 B（query），回溯向上
const DIR_GAP_B: u8 = 2; // 横 gap：消耗 A（reference），回溯向左
const DIR_STOP: u8 = 3; // 局部对齐停止

/// 2-bit 方向矩阵：每字节存 4 个 cell，空间是原 `Vec<Vec<i32>>` 的 1/16。
struct DirMatrix {
    data: Vec<u8>,
    m: usize,
}

impl DirMatrix {
    fn new(n: usize, m: usize) -> Self {
        DirMatrix {
            data: vec![0u8; (n * m + 3) / 4],
            m,
        }
    }

    #[inline]
    fn set(&mut self, col: usize, row: usize, dir: u8) {
        let idx = col * self.m + row;
        let shift = (idx & 3) * 2;
        self.data[idx >> 2] = (self.data[idx >> 2] & !(0b11 << shift)) | (dir << shift);
    }

    #[inline]
    fn get(&self, col: usize, row: usize) -> u8 {
        let idx = col * self.m + row;
        (self.data[idx >> 2] >> ((idx & 3) * 2)) & 0b11
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Local,
    Global,
    LocalGlobal,
    Overlap,
}

// ---------------------------------------------------------------------
// encode / decode / score matrix
// ---------------------------------------------------------------------

pub fn encode(seq: &str, alphabet: &str) -> Vec<u8> {
    seq.chars()
        .map(|c| {
            alphabet
                .find(c)
                .map(|i| i as u8)
                .unwrap_or_else(|| panic!("character '{c}' not in alphabet"))
        })
        .collect()
}

pub fn decode(seq: &[u8], alphabet: &str) -> String {
    seq.iter()
        .map(|&b| alphabet.as_bytes()[b as usize] as char)
        .collect()
}

pub fn make_score_matrix(alphabet: &str, match_score: i32, mismatch_score: i32) -> Vec<Vec<i32>> {
    let n = alphabet.len();
    let mut m = vec![vec![mismatch_score; n]; n];
    for i in 0..n {
        m[i][i] = match_score;
    }
    m
}

pub fn make_score_matrix_with_ambiguous(
    alphabet: &str,
    match_score: i32,
    mismatch_score: i32,
    ambiguous: &str,
    ambiguous_match_score: Option<i32>,
) -> Vec<Vec<i32>> {
    let n = alphabet.len();
    let mut m = vec![vec![mismatch_score; n]; n];
    for i in 0..n {
        m[i][i] = match_score;
    }
    if !ambiguous.is_empty() {
        let ams = ambiguous_match_score
            .expect("ambiguous_match_score and ambiguous must both be provided");
        for ac in ambiguous.chars() {
            assert!(alphabet.contains(ac), "all ambiguous characters must be in the alphabet");
        }
        for i in 0..n {
            let c = alphabet.as_bytes()[i] as char;
            if ambiguous.contains(c) {
                for j in 0..n {
                    m[i][j] = ams;
                    m[j][i] = ams;
                }
            }
        }
    }
    m
}

// ---------------------------------------------------------------------
// align entry points
// ---------------------------------------------------------------------

pub fn local_align(
    a: &[u8],
    b: &[u8],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Alignment {
    align(a, b, matrix, gap_open, gap_extend, Mode::Local)
}

pub fn global_align(
    a: &[u8],
    b: &[u8],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Alignment {
    align(a, b, matrix, gap_open, gap_extend, Mode::Global)
}

pub fn local_global_align(
    a: &[u8],
    b: &[u8],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Alignment {
    align(a, b, matrix, gap_open, gap_extend, Mode::LocalGlobal)
}

pub fn overlap_align(
    a: &[u8],
    b: &[u8],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Alignment {
    align(a, b, matrix, gap_open, gap_extend, Mode::Overlap)
}

pub fn local_align_many(
    a: &[u8],
    bs: &[Vec<u8>],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Vec<Alignment> {
    bs.iter().map(|b| align(a, b, matrix, gap_open, gap_extend, Mode::Local)).collect()
}

pub fn global_align_many(
    a: &[u8],
    bs: &[Vec<u8>],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Vec<Alignment> {
    bs.iter().map(|b| align(a, b, matrix, gap_open, gap_extend, Mode::Global)).collect()
}

pub fn local_global_align_many(
    a: &[u8],
    bs: &[Vec<u8>],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Vec<Alignment> {
    bs.iter().map(|b| align(a, b, matrix, gap_open, gap_extend, Mode::LocalGlobal)).collect()
}

pub fn overlap_align_many(
    a: &[u8],
    bs: &[Vec<u8>],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
) -> Vec<Alignment> {
    bs.iter().map(|b| align(a, b, matrix, gap_open, gap_extend, Mode::Overlap)).collect()
}

// ---------------------------------------------------------------------
// Gotoh affine-gap core
// ---------------------------------------------------------------------

fn gap_cost(len: i32, gap_open: i32, gap_extend: i32) -> i32 {
    if len == 0 {
        0
    } else {
        gap_open + gap_extend * (len - 1)
    }
}

#[inline]
fn match_score(sa: &[u8], sb: &[u8], matrix: &[Vec<i32>], row: usize, col: usize) -> i32 {
    matrix[sa[col] as usize][sb[row] as usize]
}

fn validate(sa: &[u8], sb: &[u8], matrix: &[Vec<i32>], gap_open: i32, gap_extend: i32) {
    assert!(!sa.is_empty() && !sb.is_empty(), "Input sequences cannot be empty.");
    assert!(gap_open < 0 && gap_extend < 0, "Gap penalties must be negative.");
    let n = matrix.len();
    assert!(n > 0 && matrix.iter().all(|r| r.len() == n), "Score matrix must be square.");
}

#[allow(unused_assignments)]
fn align(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    gap_open: i32,
    gap_extend: i32,
    mode: Mode,
) -> Alignment {
    validate(sa, sb, matrix, gap_open, gap_extend);
    let n = sa.len();
    let m = sb.len();

    let mut prev = vec![0i32; m];
    let mut curr = vec![0i32; m];
    let mut hgap_score = vec![0i32; m];
    let mut hgap_pos = vec![0i32; m];
    let mut dir = DirMatrix::new(n, m);

    let mut max_score = 0;
    let mut max_row = 0;
    let mut max_col = 0;

    let global_b = mode == Mode::Global || mode == Mode::LocalGlobal;

    for row in 0..m {
        hgap_pos[row] = -1;
        if global_b {
            let s = gap_cost(row as i32 + 1, gap_open, gap_extend);
            prev[row] = s;
            hgap_score[row] = s + gap_open;
        } else {
            prev[row] = 0;
            hgap_score[row] = gap_open;
        }
    }

    let mut vgap_score = 0i32;
    let mut vgap_pos = 0i32;

    for col in 0..n {
        vgap_pos = -1;
        vgap_score = if mode == Mode::Global {
            gap_cost(col as i32 + 1, gap_open, gap_extend) + gap_open
        } else {
            gap_open
        };

        let mut ms0 = match_score(sa, sb, matrix, 0, col);
        if mode == Mode::Global {
            ms0 += gap_cost(col as i32, gap_open, gap_extend);
        }
        let clip = mode == Mode::Local;
        let (c0_score, c0_dir) =
            compute_cell(ms0, vgap_score, &hgap_score, 0, clip);
        curr[0] = c0_score;
        dir.set(col, 0, c0_dir);
        if mode == Mode::Local && curr[0] >= max_score {
            max_score = curr[0];
            max_row = 0;
            max_col = col;
        }
        update_gaps(
            0,
            col,
            curr[0],
            gap_open,
            gap_extend,
            &mut vgap_score,
            &mut vgap_pos,
            &mut hgap_score,
            &mut hgap_pos,
        );

        for row in 1..m {
            let ms = prev[row - 1] + match_score(sa, sb, matrix, row, col);
            let (score, d) =
                compute_cell(ms, vgap_score, &hgap_score, row, clip);
            curr[row] = score;
            dir.set(col, row, d);
            if mode == Mode::Local && curr[row] >= max_score {
                max_score = curr[row];
                max_row = row;
                max_col = col;
            }
            update_gaps(
                row,
                col,
                curr[row],
                gap_open,
                gap_extend,
                &mut vgap_score,
                &mut vgap_pos,
                &mut hgap_score,
                &mut hgap_pos,
            );
        }

        if mode == Mode::LocalGlobal || mode == Mode::Overlap {
            if curr[m - 1] >= max_score {
                max_score = curr[m - 1];
                max_row = m - 1;
                max_col = col;
            }
        }

        std::mem::swap(&mut prev, &mut curr);
    }

    if mode == Mode::Global {
        max_score = prev[m - 1];
        max_row = m - 1;
        max_col = n - 1;
    }

    if mode == Mode::Overlap {
        for row in 0..m {
            if prev[row] >= max_score {
                max_score = prev[row];
                max_row = row;
                max_col = n - 1;
            }
        }
    }

    let fragments = traceback(&dir, max_col, max_row, mode == Mode::Global, global_b);
    let stats = compute_stats(sa, sb, matrix, &fragments);
    Alignment {
        score: max_score,
        stats,
        fragments,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_cell(
    score: i32,
    vgap_score: i32,
    hgap_score: &[i32],
    row: usize,
    clip: bool,
) -> (i32, u8) {
    let mut score = score;
    let mut dir = DIR_MATCH;
    if score < vgap_score {
        score = vgap_score;
        dir = DIR_GAP_A;
    }
    if score < hgap_score[row] {
        score = hgap_score[row];
        dir = DIR_GAP_B;
    }
    if clip && score < 0 {
        return (0, DIR_STOP);
    }
    (score, dir)
}

#[allow(clippy::too_many_arguments)]
fn update_gaps(
    row: usize,
    col: usize,
    score: i32,
    gap_open: i32,
    gap_extend: i32,
    vgap_score: &mut i32,
    vgap_pos: &mut i32,
    hgap_score: &mut [i32],
    hgap_pos: &mut [i32],
) {
    if score + gap_open >= *vgap_score + gap_extend {
        *vgap_score = score + gap_open;
        *vgap_pos = row as i32;
    } else {
        *vgap_score += gap_extend;
    }
    if score + gap_open >= hgap_score[row] + gap_extend {
        hgap_score[row] = score + gap_open;
        hgap_pos[row] = col as i32;
    } else {
        hgap_score[row] += gap_extend;
    }
}

fn traceback(
    dir: &DirMatrix,
    start_col: usize,
    start_row: usize,
    global_a: bool,
    global_b: bool,
) -> Vec<Fragment> {
    let mut result = Vec::new();
    let mut s_col = start_col as i32;
    let mut s_row = start_row as i32;
    let mut d_kind = DIR_MATCH;

    while s_col >= 0 && s_row >= 0 {
        let d = dir.get(s_col as usize, s_row as usize);
        d_kind = d;
        if d == DIR_STOP {
            break;
        }
        if d == DIR_GAP_A {
            // 竖 gap：消耗 B（query），向上逐格走并合并连续同方向格。
            let mut len = 0;
            while s_row >= 0 && dir.get(s_col as usize, s_row as usize) == DIR_GAP_A {
                s_row -= 1;
                len += 1;
            }
            result.push(Fragment {
                fragment_type: FragmentType::AGap,
                sa_start: s_col + 1,
                sb_start: s_row + 1,
                len,
            });
        } else if d == DIR_GAP_B {
            // 横 gap：消耗 A（reference），向左逐格走并合并连续同方向格。
            let mut len = 0;
            while s_col >= 0 && dir.get(s_col as usize, s_row as usize) == DIR_GAP_B {
                s_col -= 1;
                len += 1;
            }
            result.push(Fragment {
                fragment_type: FragmentType::BGap,
                sa_start: s_col + 1,
                sb_start: s_row + 1,
                len,
            });
        } else {
            // 对角线匹配：对角逐格走并合并连续 Match。
            let mut count = 0;
            loop {
                s_col -= 1;
                s_row -= 1;
                count += 1;
                if s_col < 0 || s_row < 0 {
                    break;
                }
                if dir.get(s_col as usize, s_row as usize) != DIR_MATCH {
                    break;
                }
            }
            result.push(Fragment {
                fragment_type: FragmentType::Match,
                sa_start: s_col + 1,
                sb_start: s_row + 1,
                len: count,
            });
        }
    }

    if d_kind != DIR_STOP {
        if global_b && s_row >= 0 {
            result.push(Fragment {
                fragment_type: FragmentType::AGap,
                sa_start: 0,
                sb_start: 0,
                len: s_row + 1,
            });
        }
        if global_a && s_col >= 0 {
            result.push(Fragment {
                fragment_type: FragmentType::BGap,
                sa_start: 0,
                sb_start: 0,
                len: s_col + 1,
            });
        }
    }

    result.reverse();
    result
}

fn compute_stats(sa: &[u8], sb: &[u8], matrix: &[Vec<i32>], fragments: &[Fragment]) -> AlignmentStats {
    let mut stats = AlignmentStats::default();
    for f in fragments {
        match f.fragment_type {
            FragmentType::Match => {
                for k in 0..f.len {
                    let ca = sa[(f.sa_start + k) as usize];
                    let cb = sb[(f.sb_start + k) as usize];
                    if ca == cb {
                        stats.num_exact_matches += 1;
                    } else if matrix[ca as usize][cb as usize] > 0 {
                        stats.num_positive_mismatches += 1;
                    } else {
                        stats.num_negative_mismatches += 1;
                    }
                }
            }
            FragmentType::AGap => stats.num_a_gaps += f.len,
            FragmentType::BGap => stats.num_b_gaps += f.len,
        }
    }
    stats
}

// ---------------------------------------------------------------------
// CIGAR / ASCII formatting
// ---------------------------------------------------------------------

pub fn generate_cigar(alignment: &Alignment) -> String {
    let mut out = String::new();
    for f in &alignment.fragments {
        let op = match f.fragment_type {
            FragmentType::Match => 'M',
            FragmentType::AGap => 'I',
            FragmentType::BGap => 'D',
        };
        out.push_str(&format!("{}{}", f.len, op));
    }
    out
}

pub fn format_alignment_ascii(
    a: &[u8],
    b: &[u8],
    fragments: &[Fragment],
    alphabet: &str,
) -> (String, String) {
    let sa = decode(a, alphabet);
    let sb = decode(b, alphabet);
    let mut aligned_a = String::new();
    let mut aligned_b = String::new();
    for f in fragments {
        let (as_, bs_) = (f.sa_start as usize, f.sb_start as usize);
        let len = f.len as usize;
        match f.fragment_type {
            FragmentType::Match => {
                aligned_a.push_str(&sa[as_..as_ + len]);
                aligned_b.push_str(&sb[bs_..bs_ + len]);
            }
            FragmentType::AGap => {
                aligned_a.push_str(&"-".repeat(len));
                aligned_b.push_str(&sb[bs_..bs_ + len]);
            }
            FragmentType::BGap => {
                aligned_a.push_str(&sa[as_..as_ + len]);
                aligned_b.push_str(&"-".repeat(len));
            }
        }
    }
    (aligned_a, aligned_b)
}

// ---------------------------------------------------------------------
// top-k ungapped local align
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Candidate {
    score: i32,
    sa_start: i32,
    sb_start: i32,
    len: i32,
}

impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .cmp(&other.score)
            .then(self.sa_start.cmp(&other.sa_start))
            .then(self.sb_start.cmp(&other.sb_start))
    }
}

impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn push_candidate(candidates: &mut BinaryHeap<Candidate>, score: i32, sa_start: i32, sb_start: i32, len: i32) {
    if score > 0 {
        candidates.push(Candidate { score, sa_start, sb_start, len });
    }
}

fn process_diagonal(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    start_row: usize,
    start_col: usize,
    max_len: usize,
    candidates: &mut BinaryHeap<Candidate>,
) {
    let mut curr_score = 0;
    let mut segment_start = 0usize;
    let mut peak_score = 0;
    let mut peak_idx = 0usize;
    for i in 0..max_len {
        let val = matrix[sa[start_col + i] as usize][sb[start_row + i] as usize];
        if curr_score == 0 && val <= 0 {
            continue;
        }
        if curr_score == 0 {
            segment_start = i;
        }
        curr_score += val;
        if curr_score <= 0 {
            push_candidate(
                candidates,
                peak_score,
                (start_col + segment_start) as i32,
                (start_row + segment_start) as i32,
                (peak_idx - segment_start + 1) as i32,
            );
            curr_score = 0;
            peak_score = 0;
        } else if curr_score > peak_score {
            peak_score = curr_score;
            peak_idx = i;
        }
    }
    push_candidate(
        candidates,
        peak_score,
        (start_col + segment_start) as i32,
        (start_row + segment_start) as i32,
        (peak_idx - segment_start + 1) as i32,
    );
}

fn select_top_k(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    mut candidates: BinaryHeap<Candidate>,
    k: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Alignment> {
    let mut result: Vec<Alignment> = Vec::new();
    while result.len() < k {
        let Some(c) = candidates.pop() else { break };
        let sa_end = c.sa_start + c.len;
        let sb_end = c.sb_start + c.len;
        let overlap = result.iter().any(|prev| {
            let f = &prev.fragments[0];
            let p_sa_end = f.sa_start + f.len;
            let p_sb_end = f.sb_start + f.len;
            let overlaps_a = filter_overlap_a && c.sa_start < p_sa_end && sa_end > f.sa_start;
            let overlaps_b = filter_overlap_b && c.sb_start < p_sb_end && sb_end > f.sb_start;
            overlaps_a || overlaps_b
        });
        if !overlap {
            let mut exact = 0;
            let mut pos = 0;
            let mut neg = 0;
            for i in 0..c.len {
                let col = (c.sa_start + i) as usize;
                let row = (c.sb_start + i) as usize;
                if sa[col] == sb[row] {
                    exact += 1;
                } else if matrix[sa[col] as usize][sb[row] as usize] > 0 {
                    pos += 1;
                } else {
                    neg += 1;
                }
            }
            result.push(Alignment {
                score: c.score,
                stats: AlignmentStats {
                    num_exact_matches: exact,
                    num_positive_mismatches: pos,
                    num_negative_mismatches: neg,
                    ..Default::default()
                },
                fragments: vec![Fragment {
                    fragment_type: FragmentType::Match,
                    sa_start: c.sa_start,
                    sb_start: c.sb_start,
                    len: c.len,
                }],
            });
        }
    }
    result
}

pub fn top_k_ungapped_local_align(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    k: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Alignment> {
    assert!(!sa.is_empty() && !sb.is_empty(), "Input sequences cannot be empty.");
    let n = matrix.len();
    assert!(n > 0 && matrix.iter().all(|r| r.len() == n), "Score matrix must be square.");

    let sa_len = sa.len();
    let sb_len = sb.len();
    let mut candidates = BinaryHeap::new();
    for start_col in 0..sa_len {
        let max_len = std::cmp::min(sa_len - start_col, sb_len);
        process_diagonal(sa, sb, matrix, 0, start_col, max_len, &mut candidates);
    }
    for start_row in 1..sb_len {
        let max_len = std::cmp::min(sa_len, sb_len - start_row);
        process_diagonal(sa, sb, matrix, start_row, 0, max_len, &mut candidates);
    }
    select_top_k(sa, sb, matrix, candidates, k, filter_overlap_a, filter_overlap_b)
}

pub fn top_k_ungapped_local_align_many(
    sa: &[u8],
    sbs: &[Vec<u8>],
    matrix: &[Vec<i32>],
    k: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Vec<Alignment>> {
    sbs.iter()
        .map(|b| top_k_ungapped_local_align(sa, b, matrix, k, filter_overlap_a, filter_overlap_b))
        .collect()
}

fn backward_to_kadane_reset(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    origin_row: usize,
    origin_col: usize,
    span_start: usize,
    x_drop: i32,
) -> usize {
    let mut back_sum = 0i32;
    let mut back_max = 0i32;
    let mut new_start = span_start;
    let mut p = span_start;
    while p > 0 {
        p -= 1;
        let val = matrix[sa[origin_col + p] as usize][sb[origin_row + p] as usize];
        back_sum += val;
        if back_sum > back_max {
            back_max = back_sum;
            new_start = p;
        }
        if back_sum < back_max - x_drop {
            break;
        }
    }
    new_start
}

#[allow(clippy::too_many_arguments)]
fn process_span(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    candidates: &mut BinaryHeap<Candidate>,
    origin_row: usize,
    origin_col: usize,
    max_len: usize,
    span_start: usize,
    span_end: usize,
    x_drop: i32,
) -> usize {
    let new_start = backward_to_kadane_reset(sa, sb, matrix, origin_row, origin_col, span_start, x_drop);
    let mut curr_score = 0i32;
    let mut segment_start = new_start;
    let mut peak_score = 0i32;
    let mut peak_idx = new_start;
    for i in new_start..max_len {
        let val = matrix[sa[origin_col + i] as usize][sb[origin_row + i] as usize];
        if curr_score == 0 && val <= 0 {
            continue;
        }
        if curr_score == 0 {
            segment_start = i;
        }
        curr_score += val;
        if curr_score <= 0 {
            push_candidate(
                candidates,
                peak_score,
                (origin_col + segment_start) as i32,
                (origin_row + segment_start) as i32,
                (peak_idx - segment_start + 1) as i32,
            );
            curr_score = 0;
            peak_score = 0;
            if i >= span_end {
                return i + 1;
            }
        } else if curr_score > peak_score {
            peak_score = curr_score;
            peak_idx = i;
        }
    }
    if peak_score > 0 {
        push_candidate(
            candidates,
            peak_score,
            (origin_col + segment_start) as i32,
            (origin_row + segment_start) as i32,
            (peak_idx - segment_start + 1) as i32,
        );
    }
    max_len
}

pub fn top_k_ungapped_local_align_kmer(
    sa: &[u8],
    sb: &[u8],
    matrix: &[Vec<i32>],
    k: usize,
    kmer_size: usize,
    max_hits_per_kmer: usize,
    max_hit_gap: usize,
    min_kmer_hits_per_span: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Alignment> {
    assert!(kmer_size >= 1 && kmer_size <= 8, "kmer_size must be in [1, 8]");
    if min_kmer_hits_per_span == 0 {
        return top_k_ungapped_local_align(sa, sb, matrix, k, filter_overlap_a, filter_overlap_b);
    }
    let sa_len = sa.len();
    let sb_len = sb.len();
    if sa_len < kmer_size || sb_len < kmer_size {
        return Vec::new();
    }

    let kmer_mask: u64 = if kmer_size == 8 { u64::MAX } else { (1u64 << (8 * kmer_size)) - 1 };

    let mut kmer_index: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut rolling = 0u64;
    for i in 0..sa_len {
        rolling = ((rolling << 8) | (sa[i] as u64)) & kmer_mask;
        if i + 1 >= kmer_size {
            kmer_index.entry(rolling).or_default().push(i + 1 - kmer_size);
        }
    }

    let num_diagonals = sa_len + sb_len - 1;
    let diag_offset = sb_len as i64 - 1;
    let mut open_count = vec![0u32; num_diagonals];
    let mut open_start = vec![0usize; num_diagonals];
    let mut open_last = vec![0usize; num_diagonals];
    let mut closed_spans: Vec<(usize, usize, usize, u32)> = Vec::new(); // (diag, start, end, count)

    rolling = 0;
    for i in 0..sb_len {
        rolling = ((rolling << 8) | (sb[i] as u64)) & kmer_mask;
        if i + 1 >= kmer_size {
            let sb_pos = i + 1 - kmer_size;
            if let Some(positions) = kmer_index.get(&rolling) {
                if positions.len() > max_hits_per_kmer {
                    continue;
                }
                for &sa_pos in positions {
                    let diag_idx = (sa_pos as i64 - sb_pos as i64 + diag_offset) as usize;
                    let pos = sa_pos.min(sb_pos);
                    if open_count[diag_idx] == 0 {
                        open_count[diag_idx] = 1;
                        open_start[diag_idx] = pos;
                        open_last[diag_idx] = pos;
                    } else if pos - open_last[diag_idx] > max_hit_gap {
                        closed_spans.push((diag_idx, open_start[diag_idx], open_last[diag_idx], open_count[diag_idx]));
                        open_count[diag_idx] = 1;
                        open_start[diag_idx] = pos;
                        open_last[diag_idx] = pos;
                    } else {
                        open_count[diag_idx] += 1;
                        open_last[diag_idx] = pos;
                    }
                }
            }
        }
    }
    for d in 0..num_diagonals {
        if open_count[d] > 0 {
            closed_spans.push((d, open_start[d], open_last[d], open_count[d]));
        }
    }

    closed_spans.sort_by_key(|s| (s.0, s.1));
    let mut candidates = BinaryHeap::new();
    let mut current_diag = usize::MAX;
    let mut resume_pos = 0usize;
    for span in &closed_spans {
        if (span.3 as usize) < min_kmer_hits_per_span {
            continue;
        }
        if span.0 != current_diag {
            current_diag = span.0;
            resume_pos = 0;
        }
        let span_start = span.1;
        let span_end = span.2;
        if span_start < resume_pos {
            continue;
        }
        let diag = span.0 as i64 - diag_offset;
        let (origin_row, origin_col) = if diag >= 0 { (0usize, diag as usize) } else { ((-diag) as usize, 0usize) };
        let max_len = std::cmp::min(sa_len - origin_col, sb_len - origin_row);
        resume_pos = process_span(
            sa, sb, matrix, &mut candidates, origin_row, origin_col, max_len, span_start, span_end, max_hit_gap as i32,
        );
    }
    select_top_k(sa, sb, matrix, candidates, k, filter_overlap_a, filter_overlap_b)
}

// ---------------------------------------------------------------------
// Unicode generic core (方案 A 规则打分) — for non-ASCII sequences
// ---------------------------------------------------------------------

#[allow(unused_assignments)]
fn align_generic<T: Copy + PartialEq>(
    sa: &[T],
    sb: &[T],
    match_score: impl Fn(T, T) -> i32,
    gap_open: i32,
    gap_extend: i32,
    mode: Mode,
) -> Alignment {
    assert!(!sa.is_empty() && !sb.is_empty(), "Input sequences cannot be empty.");
    assert!(gap_open < 0 && gap_extend < 0, "Gap penalties must be negative.");
    let n = sa.len();
    let m = sb.len();

    let mut prev = vec![0i32; m];
    let mut curr = vec![0i32; m];
    let mut hgap_score = vec![0i32; m];
    let mut hgap_pos = vec![0i32; m];
    let mut dir = DirMatrix::new(n, m);

    let mut max_score = 0;
    let mut max_row = 0;
    let mut max_col = 0;

    let global_b = mode == Mode::Global || mode == Mode::LocalGlobal;

    for row in 0..m {
        hgap_pos[row] = -1;
        if global_b {
            let s = gap_cost(row as i32 + 1, gap_open, gap_extend);
            prev[row] = s;
            hgap_score[row] = s + gap_open;
        } else {
            prev[row] = 0;
            hgap_score[row] = gap_open;
        }
    }

    let mut vgap_score = 0i32;
    let mut vgap_pos = 0i32;

    for col in 0..n {
        vgap_pos = -1;
        vgap_score = if mode == Mode::Global {
            gap_cost(col as i32 + 1, gap_open, gap_extend) + gap_open
        } else {
            gap_open
        };

        let mut ms0 = match_score(sa[col], sb[0]);
        if mode == Mode::Global {
            ms0 += gap_cost(col as i32, gap_open, gap_extend);
        }
        let clip = mode == Mode::Local;
        let (c0_score, c0_dir) =
            compute_cell(ms0, vgap_score, &hgap_score, 0, clip);
        curr[0] = c0_score;
        dir.set(col, 0, c0_dir);
        if mode == Mode::Local && curr[0] >= max_score {
            max_score = curr[0];
            max_row = 0;
            max_col = col;
        }
        update_gaps(
            0,
            col,
            curr[0],
            gap_open,
            gap_extend,
            &mut vgap_score,
            &mut vgap_pos,
            &mut hgap_score,
            &mut hgap_pos,
        );

        for row in 1..m {
            let ms = prev[row - 1] + match_score(sa[col], sb[row]);
            let (score, d) =
                compute_cell(ms, vgap_score, &hgap_score, row, clip);
            curr[row] = score;
            dir.set(col, row, d);
            if mode == Mode::Local && curr[row] >= max_score {
                max_score = curr[row];
                max_row = row;
                max_col = col;
            }
            update_gaps(
                row,
                col,
                curr[row],
                gap_open,
                gap_extend,
                &mut vgap_score,
                &mut vgap_pos,
                &mut hgap_score,
                &mut hgap_pos,
            );
        }

        if mode == Mode::LocalGlobal || mode == Mode::Overlap {
            if curr[m - 1] >= max_score {
                max_score = curr[m - 1];
                max_row = m - 1;
                max_col = col;
            }
        }

        std::mem::swap(&mut prev, &mut curr);
    }

    if mode == Mode::Global {
        max_score = prev[m - 1];
        max_row = m - 1;
        max_col = n - 1;
    }

    if mode == Mode::Overlap {
        for row in 0..m {
            if prev[row] >= max_score {
                max_score = prev[row];
                max_row = row;
                max_col = n - 1;
            }
        }
    }

    let fragments = traceback(&dir, max_col, max_row, mode == Mode::Global, global_b);
    let stats = compute_stats_generic(sa, sb, match_score, &fragments);
    Alignment {
        score: max_score,
        stats,
        fragments,
    }
}

fn compute_stats_generic<T: Copy + PartialEq>(
    sa: &[T],
    sb: &[T],
    match_score: impl Fn(T, T) -> i32,
    fragments: &[Fragment],
) -> AlignmentStats {
    let mut stats = AlignmentStats::default();
    for f in fragments {
        match f.fragment_type {
            FragmentType::Match => {
                for k in 0..f.len {
                    let ca = sa[(f.sa_start + k) as usize];
                    let cb = sb[(f.sb_start + k) as usize];
                    if ca == cb {
                        stats.num_exact_matches += 1;
                    } else if match_score(ca, cb) > 0 {
                        stats.num_positive_mismatches += 1;
                    } else {
                        stats.num_negative_mismatches += 1;
                    }
                }
            }
            FragmentType::AGap => stats.num_a_gaps += f.len,
            FragmentType::BGap => stats.num_b_gaps += f.len,
        }
    }
    stats
}

/// Unicode rule scoring: identical code points score +1, distinct score -1.
fn unicode_match(a: u32, b: u32) -> i32 {
    if a == b { 1 } else { -1 }
}

pub fn local_align_unicode(a: &[u32], b: &[u32], gap_open: i32, gap_extend: i32) -> Alignment {
    align_generic(a, b, unicode_match, gap_open, gap_extend, Mode::Local)
}

pub fn global_align_unicode(a: &[u32], b: &[u32], gap_open: i32, gap_extend: i32) -> Alignment {
    align_generic(a, b, unicode_match, gap_open, gap_extend, Mode::Global)
}

pub fn local_global_align_unicode(a: &[u32], b: &[u32], gap_open: i32, gap_extend: i32) -> Alignment {
    align_generic(a, b, unicode_match, gap_open, gap_extend, Mode::LocalGlobal)
}

/// Mask sentinel for iterated unicode alignment (far above any Unicode code point).
const MASK_CP: u32 = u32::MAX;

fn masked_match(a: u32, b: u32) -> i32 {
    if a == MASK_CP || b == MASK_CP {
        -100
    } else if a == b {
        1
    } else {
        -1
    }
}

pub fn local_align_unicode_masked(a: &[u32], b: &[u32], gap_open: i32, gap_extend: i32) -> Alignment {
    align_generic(a, b, masked_match, gap_open, gap_extend, Mode::Local)
}

fn process_diagonal_generic<T: Copy + PartialEq>(
    sa: &[T],
    sb: &[T],
    match_score: &impl Fn(T, T) -> i32,
    start_row: usize,
    start_col: usize,
    max_len: usize,
    candidates: &mut BinaryHeap<Candidate>,
) {
    let mut curr_score = 0;
    let mut segment_start = 0usize;
    let mut peak_score = 0;
    let mut peak_idx = 0usize;
    for i in 0..max_len {
        let val = match_score(sa[start_col + i], sb[start_row + i]);
        if curr_score == 0 && val <= 0 {
            continue;
        }
        if curr_score == 0 {
            segment_start = i;
        }
        curr_score += val;
        if curr_score <= 0 {
            push_candidate(
                candidates,
                peak_score,
                (start_col + segment_start) as i32,
                (start_row + segment_start) as i32,
                (peak_idx - segment_start + 1) as i32,
            );
            curr_score = 0;
            peak_score = 0;
        } else if curr_score > peak_score {
            peak_score = curr_score;
            peak_idx = i;
        }
    }
    push_candidate(
        candidates,
        peak_score,
        (start_col + segment_start) as i32,
        (start_row + segment_start) as i32,
        (peak_idx - segment_start + 1) as i32,
    );
}

fn select_top_k_generic<T: Copy + PartialEq>(
    sa: &[T],
    sb: &[T],
    match_score: &impl Fn(T, T) -> i32,
    mut candidates: BinaryHeap<Candidate>,
    k: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Alignment> {
    let mut result: Vec<Alignment> = Vec::new();
    while result.len() < k {
        let Some(c) = candidates.pop() else { break };
        let sa_end = c.sa_start + c.len;
        let sb_end = c.sb_start + c.len;
        let overlap = result.iter().any(|prev| {
            let f = &prev.fragments[0];
            let p_sa_end = f.sa_start + f.len;
            let p_sb_end = f.sb_start + f.len;
            let overlaps_a = filter_overlap_a && c.sa_start < p_sa_end && sa_end > f.sa_start;
            let overlaps_b = filter_overlap_b && c.sb_start < p_sb_end && sb_end > f.sb_start;
            overlaps_a || overlaps_b
        });
        if !overlap {
            let mut exact = 0;
            let mut pos = 0;
            let mut neg = 0;
            for i in 0..c.len {
                let col = (c.sa_start + i) as usize;
                let row = (c.sb_start + i) as usize;
                if sa[col] == sb[row] {
                    exact += 1;
                } else if match_score(sa[col], sb[row]) > 0 {
                    pos += 1;
                } else {
                    neg += 1;
                }
            }
            result.push(Alignment {
                score: c.score,
                stats: AlignmentStats {
                    num_exact_matches: exact,
                    num_positive_mismatches: pos,
                    num_negative_mismatches: neg,
                    ..Default::default()
                },
                fragments: vec![Fragment {
                    fragment_type: FragmentType::Match,
                    sa_start: c.sa_start,
                    sb_start: c.sb_start,
                    len: c.len,
                }],
            });
        }
    }
    result
}

pub fn top_k_ungapped_local_align_unicode(
    sa: &[u32],
    sb: &[u32],
    k: usize,
    filter_overlap_a: bool,
    filter_overlap_b: bool,
) -> Vec<Alignment> {
    assert!(!sa.is_empty() && !sb.is_empty(), "Input sequences cannot be empty.");
    let sa_len = sa.len();
    let sb_len = sb.len();
    let mut candidates = BinaryHeap::new();
    for start_col in 0..sa_len {
        let max_len = std::cmp::min(sa_len - start_col, sb_len);
        process_diagonal_generic(sa, sb, &unicode_match, 0, start_col, max_len, &mut candidates);
    }
    for start_row in 1..sb_len {
        let max_len = std::cmp::min(sa_len, sb_len - start_row);
        process_diagonal_generic(sa, sb, &unicode_match, start_row, 0, max_len, &mut candidates);
    }
    select_top_k_generic(sa, sb, &unicode_match, candidates, k, filter_overlap_a, filter_overlap_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789 ";

    fn m(a: i32, b: i32, len: i32) -> Fragment {
        Fragment {
            fragment_type: FragmentType::Match,
            sa_start: a,
            sb_start: b,
            len,
        }
    }

    fn run(fn_name: &str, a: &str, b: &str, mat: i32, mis: i32, go: i32, ge: i32) -> Alignment {
        let matrix = make_score_matrix(ALPHABET, mat, mis);
        let ea = encode(a, ALPHABET);
        let eb = encode(b, ALPHABET);
        match fn_name {
            "local" => local_align(&ea, &eb, &matrix, go, ge),
            "global" => global_align(&ea, &eb, &matrix, go, ge),
            "local_global" => local_global_align(&ea, &eb, &matrix, go, ge),
            "overlap" => overlap_align(&ea, &eb, &matrix, go, ge),
            _ => panic!(),
        }
    }

    #[test]
    fn local_exact() {
        // seq-smith: (5, [Match(0,0,5)], [5,0,0,0,0])
        let aln = run("local", "hello", "hello", 1, -1, -2, -2);
        assert_eq!(aln.score, 5);
        assert_eq!(aln.fragments, vec![m(0, 0, 5)]);
        assert_eq!(aln.stats, AlignmentStats { num_exact_matches: 5, ..Default::default() });
    }

    #[test]
    fn local_drops_flanking_noise() {
        let aln = run("local", "xxhelloyy", "hello", 1, -1, -2, -2);
        assert_eq!(aln.score, 5);
        assert_eq!(aln.fragments, vec![m(2, 0, 5)]);
    }

    #[test]
    fn local_mismatch_preferred_over_gap() {
        // (3, [Match(0,0,5)], [4,0,1,0,0])
        let aln = run("local", "hello", "hallo", 1, -1, -2, -2);
        assert_eq!(aln.score, 3);
        assert_eq!(aln.fragments, vec![m(0, 0, 5)]);
        assert_eq!(aln.stats.num_exact_matches, 4);
        assert_eq!(aln.stats.num_negative_mismatches, 1);
    }

    #[test]
    fn global_gap_fragment() {
        // (1, [Match(0,0,1), BGap(1,1,1), Match(2,1,2)], [3,0,0,0,1])
        let aln = run("global", "acgt", "agt", 1, -1, -2, -2);
        assert_eq!(aln.score, 1);
        assert_eq!(
            aln.fragments,
            vec![
                m(0, 0, 1),
                Fragment { fragment_type: FragmentType::BGap, sa_start: 1, sb_start: 1, len: 1 },
                m(2, 1, 2),
            ]
        );
        assert_eq!(aln.stats.num_b_gaps, 1);
    }

    #[test]
    fn global_leading_gap() {
        // "abc" vs "xyzabc": ( -1, [AGap(0,0,3), Match(0,3,3)], [3,0,0,3,0] )
        let aln = run("global", "abc", "xyzabc", 1, -1, -2, -1);
        assert_eq!(aln.score, -1);
        assert_eq!(
            aln.fragments,
            vec![
                Fragment { fragment_type: FragmentType::AGap, sa_start: 0, sb_start: 0, len: 3 },
                m(0, 3, 3),
            ]
        );
        assert_eq!(aln.stats.num_a_gaps, 3);
    }

    #[test]
    fn local_global_skips_noise() {
        let aln = run("local_global", "xyzabc", "abc", 1, -1, -2, -1);
        assert_eq!(aln.score, 3);
        assert_eq!(aln.fragments, vec![m(3, 0, 3)]);
    }

    #[test]
    fn overlap_aligns_shared() {
        let aln = run("overlap", "abcdef", "defxyz", 1, -1, -2, -1);
        assert_eq!(aln.score, 3);
        assert_eq!(aln.fragments, vec![m(3, 0, 3)]);
    }

    #[test]
    fn affine_gap_open_not_equal_extend() {
        // (4, [Match(2,1,2)]) — expensive gap drops prefix
        let aln = run("local", "acgt", "agt", 2, -1, -3, -1);
        assert_eq!(aln.score, 4);
        assert_eq!(aln.fragments, vec![m(2, 1, 2)]);
    }

    #[test]
    fn encode_decode_roundtrip() {
        let enc = encode("cabd", "abcd");
        assert_eq!(enc, vec![2, 0, 1, 3]);
        assert_eq!(decode(&enc, "abcd"), "cabd");
    }

    #[test]
    fn cigar() {
        let aln = run("global", "acgt", "agt", 1, -1, -2, -2);
        assert_eq!(generate_cigar(&aln), "1M1D2M");
    }

    #[test]
    fn ascii() {
        let matrix = make_score_matrix("acgt", 1, -1);
        let ea = encode("acgt", "acgt");
        let eb = encode("agt", "acgt");
        let aln = global_align(&ea, &eb, &matrix, -2, -2);
        let (aa, ab) = format_alignment_ascii(&ea, &eb, &aln.fragments, "acgt");
        assert_eq!(aa, "acgt");
        assert_eq!(ab, "a-gt");
    }

    fn topk(a: &str, b: &str, k: usize, fa: bool, fb: bool) -> Vec<Alignment> {
        let matrix = make_score_matrix(ALPHABET, 1, -1);
        top_k_ungapped_local_align(&encode(a, ALPHABET), &encode(b, ALPHABET), &matrix, k, fa, fb)
    }

    #[test]
    fn topk_single_hsp() {
        let alns = topk("xxhelloyy", "hello", 1, true, true);
        assert_eq!(alns.len(), 1);
        assert_eq!(alns[0].score, 5);
        assert_eq!(alns[0].fragments, vec![m(2, 0, 5)]);
    }

    #[test]
    fn topk_long_hsp_with_mismatch() {
        let alns = topk("helloworld", "hellowarld", 2, true, true);
        assert_eq!(alns.len(), 1);
        assert_eq!(alns[0].score, 8);
        assert_eq!(alns[0].fragments, vec![m(0, 0, 10)]);
    }

    #[test]
    fn topk_long_match_across_strings() {
        let alns = topk("the quick brown fox", "a quick brown fox", 2, true, true);
        assert_eq!(alns.len(), 1);
        assert_eq!(alns[0].score, 16);
        assert_eq!(alns[0].fragments, vec![m(3, 1, 16)]);
    }

    #[test]
    fn topk_picks_best_occurrence() {
        let alns = topk("aaaabaaaac", "aaaa", 3, true, true);
        assert_eq!(alns.len(), 1);
        assert_eq!(alns[0].score, 4);
        assert_eq!(alns[0].fragments, vec![m(5, 0, 4)]);
    }

    #[test]
    fn topk_no_overlap_filter_returns_more() {
        let alns = topk("aaaa", "aaaa", 3, false, false);
        assert_eq!(alns.len(), 3);
        assert_eq!((alns[0].score, alns[0].fragments[0].sa_start, alns[0].fragments[0].sb_start), (4, 0, 0));
        assert_eq!((alns[1].score, alns[1].fragments[0].sa_start, alns[1].fragments[0].sb_start), (3, 1, 0));
        assert_eq!((alns[2].score, alns[2].fragments[0].sa_start, alns[2].fragments[0].sb_start), (3, 0, 1));
    }

    #[test]
    fn topk_overlap_filter_keeps_best() {
        let alns = topk("aaaa", "aaaa", 3, true, true);
        assert_eq!(alns.len(), 1);
        assert_eq!(alns[0].fragments, vec![m(0, 0, 4)]);
    }

    #[test]
    fn long_gap_fragments() {
        // BGap(len=10)：参考中间 10 个字符被删除，逐格回溯需合并 10 个连续 BGap cell。
        let aln = run("global", "axxxxxxxxxxb", "ab", 2, -1, -3, -1);
        assert_eq!(aln.score, -8);
        assert_eq!(
            aln.fragments,
            vec![
                m(0, 0, 1),
                Fragment { fragment_type: FragmentType::BGap, sa_start: 1, sb_start: 1, len: 10 },
                m(11, 1, 1),
            ]
        );

        // AGap(len=10)：query 中间 10 个字符是插入，逐格回溯需合并 10 个连续 AGap cell。
        let aln = run("global", "ab", "axxxxxxxxxxb", 2, -1, -3, -1);
        assert_eq!(aln.score, -8);
        assert_eq!(
            aln.fragments,
            vec![
                m(0, 0, 1),
                Fragment { fragment_type: FragmentType::AGap, sa_start: 1, sb_start: 1, len: 10 },
                m(1, 11, 1),
            ]
        );
    }

    #[test]
    fn gap_reopens_after_match() {
        // A = "axbxc"，B = "abc"：两个 BGap(len=1) 被 Match(b) 打断，各自重新开 gap。
        let aln = run("global", "axbxc", "abc", 2, -1, -3, -1);
        assert_eq!(aln.score, 0);
        assert_eq!(
            aln.fragments,
            vec![
                m(0, 0, 1),
                Fragment { fragment_type: FragmentType::BGap, sa_start: 1, sb_start: 1, len: 1 },
                m(2, 1, 1),
                Fragment { fragment_type: FragmentType::BGap, sa_start: 3, sb_start: 2, len: 1 },
                m(4, 2, 1),
            ]
        );
    }

    #[test]
    fn unicode_gap_fragments() {
        // 中文 AGap(len=10)：query 中间 10 个"乙"是插入，走 Unicode 路径。
        let b_str = format!("甲{}丙", "乙".repeat(10));
        let a: Vec<u32> = "甲丙".chars().map(|c| c as u32).collect();
        let b: Vec<u32> = b_str.chars().map(|c| c as u32).collect();
        let aln = global_align_unicode(&a, &b, -2, -1);
        assert_eq!(aln.score, -9);
        assert_eq!(
            aln.fragments,
            vec![
                m(0, 0, 1),
                Fragment { fragment_type: FragmentType::AGap, sa_start: 1, sb_start: 1, len: 10 },
                m(1, 11, 1),
            ]
        );
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn kmer_matches_exhaustive() {
        let matrix = make_score_matrix("abcdefghijklmnopqrstuvwxyz0123456789 ", 1, -1);
        let a = encode("the quick brown fox", "abcdefghijklmnopqrstuvwxyz0123456789 ");
        let b = encode("a quick brown fox", "abcdefghijklmnopqrstuvwxyz0123456789 ");
        let exhaustive = top_k_ungapped_local_align(&a, &b, &matrix, 2, true, true);
        let kmer = top_k_ungapped_local_align_kmer(&a, &b, &matrix, 2, 3, 10, 20, 1, true, true);
        assert_eq!(exhaustive, kmer);
    }

    #[test]
    fn many_matches_single() {
        let matrix = make_score_matrix("abcd", 1, -1);
        let a = encode("ac", "abcd");
        let bs = vec![encode("ac", "abcd"), encode("bd", "abcd")];
        let many = local_align_many(&a, &bs, &matrix, -2, -2);
        assert_eq!(many.len(), 2);
        assert_eq!(many[0].score, local_align(&a, &bs[0], &matrix, -2, -2).score);
    }

    #[test]
    fn ambiguous_score_matrix() {
        let m = make_score_matrix_with_ambiguous("abn", 2, -1, "n", Some(0));
        assert_eq!(m[2][0], 0);
        assert_eq!(m[0][2], 0);
        assert_eq!(m[0][0], 2);
    }

    fn cp(s: &str) -> Vec<u32> {
        s.chars().map(|c| c as u32).collect()
    }

    #[test]
    fn unicode_local_align_exact() {
        let a = cp("你好世界");
        let b = cp("你好世界");
        let aln = local_align_unicode(&a, &b, -2, -2);
        assert_eq!(aln.score, 4);
        assert_eq!(
            aln.fragments,
            vec![Fragment { fragment_type: FragmentType::Match, sa_start: 0, sb_start: 0, len: 4 }]
        );
    }

    #[test]
    fn unicode_local_align_drops_noise() {
        let a = cp("xx你好世界yy");
        let b = cp("你好世界");
        let aln = local_align_unicode(&a, &b, -2, -2);
        assert_eq!(aln.score, 4);
        assert_eq!(aln.fragments, vec![Fragment { fragment_type: FragmentType::Match, sa_start: 2, sb_start: 0, len: 4 }]);
    }

    #[test]
    fn unicode_local_global_skips_noise() {
        let a = cp("前言你好世界结语");
        let b = cp("你好世界");
        let aln = local_global_align_unicode(&a, &b, -2, -1);
        assert_eq!(aln.score, 4);
        assert_eq!(aln.fragments, vec![Fragment { fragment_type: FragmentType::Match, sa_start: 2, sb_start: 0, len: 4 }]);
    }
}

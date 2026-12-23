//! 定位核心：units + context/value → 命中列表。
//!
//! 与 FFI/序列化解耦——输入预归一化的 units 和查询，返回细化的 `Match`
//! （location 已按 precise 模式细化为值级），供 `ffi.rs` 和其他 Rust 代码复用。

use crate::core::alignment::Alignment;
use crate::model::{Location, TextUnit};
use crate::core::normalize::{folds_to_space, strict, trim};
use crate::core::sequence::{self, Seq};

const GAP_OPEN: i32 = -2;
const GAP_EXTEND: i32 = -2;

/// 值级细化的默认覆盖率阈值。
/// 0.5 容忍单空格/标点增删这类常见 LLM 改写（一个 gap 扣 2 分对短 value 影响很大）。
pub const DEFAULT_VALUE_COVERAGE: f64 = 0.5;

/// 一个命中：细化的 location（precise 模式下是值级）+ 定位元数据。
#[derive(Debug, Clone)]
pub struct Match {
    pub location: Location,
    pub source_index: i32,
    pub text: String,
    pub score: i32,
    pub coverage: f64,
}

/// 预归一化的 unit：原始 `TextUnit` + 预编码序列 + 码点→原文字节映射 + 在全文中的区间。
struct NormUnit {
    unit: TextUnit,
    seq: Seq,
    /// `seq[i]` -> byte offset into `unit.text` (length `seq.len()+1`, sentinel).
    source_map: Vec<usize>,
    full_start: usize,
    full_end: usize,
}

/// 预归一化的 units + 拼接后的全文序列，供多次查询复用。
pub struct Prepared {
    units: Vec<NormUnit>,
    full: Seq,
}

fn normalize_seq(text: &str) -> Seq {
    let nt = strict(text);
    Seq::from_chars(&trim(&nt).chars)
}

/// Like `normalize_seq`, but keeps leading/trailing spaces and also returns a
/// code-point → source-byte map, so value-level spans can be mapped back to
/// original character offsets.
fn normalize_unit_with_map(text: &str) -> (Vec<u32>, Vec<usize>) {
    let nt = strict(text);
    let leading_fold = text.chars().next().map(folds_to_space).unwrap_or(false);
    if leading_fold {
        let mut cps = Vec::with_capacity(nt.chars.len() + 1);
        cps.push(' ' as u32);
        cps.extend(nt.chars.iter().map(|&c| c as u32));
        // The synthetic leading space has no source char; map it to byte 0.
        let mut map = Vec::with_capacity(nt.source_map.len() + 1);
        map.push(0);
        map.extend(nt.source_map.iter().copied());
        (cps, map)
    } else {
        let cps = nt.chars.iter().map(|&c| c as u32).collect();
        (cps, nt.source_map.clone())
    }
}

/// 局部对齐：两条预编码序列都走共享的 ASCII/Unicode 双路径分派。
fn local_align_auto(a: &Seq, b: &Seq) -> Alignment {
    sequence::local_align(a, b, false, GAP_OPEN, GAP_EXTEND)
}

pub fn prepare_units(units: Vec<TextUnit>) -> Prepared {
    let mut units = units;
    units.sort_by_key(|u| u.source_index);

    let mut full: Vec<u32> = Vec::new();
    let mut norm_units = Vec::new();
    for u in units {
        // Keep the unit's own spaces: inter-word spacing is carried in the text
        // (the caller appends a trailing space when the original has one), so
        // the concatenation must not inject extra separators.
        let (cps, source_map) = normalize_unit_with_map(&u.text);
        if cps.is_empty() {
            norm_units.push(NormUnit {
                unit: u,
                seq: Seq::Ascii(Vec::new()),
                source_map,
                full_start: full.len(),
                full_end: full.len(),
            });
            continue;
        }
        let start = full.len();
        full.extend_from_slice(&cps);
        let end = full.len();
        let seq = Seq::from_cps(&cps);
        norm_units.push(NormUnit { unit: u, seq, source_map, full_start: start, full_end: end });
    }
    // A trailing space on the last unit is a dangling separator; drop it.
    while full.last() == Some(&(' ' as u32)) {
        full.pop();
    }
    Prepared { units: norm_units, full: Seq::from_cps(&full) }
}

/// 遍历与 full 区间 `[start, end)` 重叠的非空 unit。
fn overlapping_units<'a>(
    prepared: &'a Prepared,
    start: usize,
    end: usize,
) -> impl Iterator<Item = &'a NormUnit> {
    prepared.units.iter().filter(move |nu| {
        !nu.seq.is_empty() && nu.full_start < end && nu.full_end > start
    })
}

/// Character-proportional sub-block estimate (bbox backend only).
fn estimate_bbox(location: &Location, total: usize, aln: &Alignment) -> Option<(i32, i32, i32, i32)> {
    let (top, left, bottom, right) = match location {
        Location::BBox { top, left, bottom, right } => (*top, *left, *bottom, *right),
        _ => return None,
    };
    let total = total.max(1) as f64;
    let s = aln.a_start() as f64 / total;
    let e = aln.a_end() as f64 / total;
    let width = (right - left) as f64;
    let vl = left as f64 + s * width;
    let vr = left as f64 + e * width;
    Some((top, vl.round() as i32, bottom, vr.round() as i32))
}

/// 定位一个 `{context, value}` 查询。
///
/// - precise 且有 value：返回 value 覆盖的 unit，location 细化为值级
///   （offset → value 的 char 区间；bbox → 字符比例估算的子框）。
/// - 否则：返回 context 覆盖的 unit（块级 location）。
/// - `fallback_to_context`：当 value 无法可靠定位（覆盖率低于阈值或无命中）时，
///   `true` 退化为 context 的块级结果；`false` 直接返回空结果。
pub fn locate(
    prepared: &Prepared,
    context: &str,
    value: &str,
    precise: bool,
    fallback_to_context: bool,
) -> Vec<Match> {
    locate_with_coverage(
        prepared,
        context,
        value,
        precise,
        DEFAULT_VALUE_COVERAGE,
        fallback_to_context,
    )
}

/// 同 [`locate`]，但值级细化的覆盖率阈值由调用方指定。
pub fn locate_with_coverage(
    prepared: &Prepared,
    context: &str,
    value: &str,
    precise: bool,
    value_coverage: f64,
    fallback_to_context: bool,
) -> Vec<Match> {
    let q = normalize_seq(context);
    let v = normalize_seq(value);
    if q.is_empty() || prepared.full.is_empty() {
        return Vec::new();
    }

    let aln = local_align_auto(&prepared.full, &q);
    if aln.score <= 0 {
        return Vec::new();
    }
    let start = aln.a_start() as usize;
    let end = aln.a_end() as usize;
    // Context coverage, rounded for a clean JSON value; confidence for block-level results.
    let ctx_coverage = (aln.score as f64 / q.len().max(1) as f64 * 1000.0).round() / 1000.0;

    if precise && !v.is_empty() {
        if let Some(matches) = locate_value(prepared, start, end, value, &v, value_coverage) {
            return matches;
        }
        // value 未达覆盖率阈值 / 无命中。
        if !fallback_to_context {
            return Vec::new();
        }
        // fallback_to_context=true：退化为块级。
    }

    // 块级：返回 context 覆盖的所有 unit。
    build_block_matches(prepared, start, end, aln.score, ctx_coverage)
}

/// precise value 级定位：在 context 覆盖区间内定位 value，未命中返回 `None`。
fn locate_value(
    prepared: &Prepared,
    start: usize,
    end: usize,
    value: &str,
    v: &Seq,
    value_coverage: f64,
) -> Option<Vec<Match>> {
    let ctx_slice = prepared.full.slice(start, end);
    if ctx_slice.is_empty() {
        return None;
    }
    let val_aln = local_align_auto(&ctx_slice, v);
    let val_coverage = val_aln.score as f64 / v.len().max(1) as f64;
    if val_coverage < value_coverage {
        return None;
    }
    let raw = raw_exact_units(prepared, start, end, value);
    if raw.len() == 1 {
        return Some(raw);
    }
    if raw.len() > 1 {
        return None;
    }

    let exact = exact_value_units(prepared, start, end, value, v);
    if exact.len() == 1 {
        return Some(exact);
    }
    if exact.len() > 1 {
        return None;
    }

    let v_start = start + val_aln.a_start() as usize;
    let v_end = start + val_aln.a_end() as usize;
    let cov = (val_coverage * 1000.0).round() / 1000.0;
    let matches = build_value_matches(prepared, v_start, v_end, v, val_aln.score, cov);
    if matches.is_empty() { None } else { Some(matches) }
}

/// context 覆盖范围内，原文完整相等（trim 两端空白 + ASCII lowercase，保留
/// 负号/小数点/千分位等标点）的 unit 的命中（第一优先级）。
///
/// 与 [`exact_value_units`] 的区别：这里不经过 strict 归一化，直接比较原文，
/// 因此能区分「42」与「-42」、「4,200.000」与「-4,200.000」这类归一化会丢失
/// 符号/格式信息的差异。忽略空白只用于比较；命中的 location 仍按 value 在原文
/// 中的精确区间细化（Offset → char 区间、BBox → 字符比例子框），不包含两端空白。
fn raw_exact_units(
    prepared: &Prepared,
    start: usize,
    end: usize,
    value: &str,
) -> Vec<Match> {
    let target = value.trim().to_ascii_lowercase();
    if target.is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    for nu in overlapping_units(prepared, start, end) {
        let text = &nu.unit.text;
        let trimmed = text.trim();
        if trimmed.to_ascii_lowercase() != target {
            continue;
        }
        // value 在 unit 原文中的 char 区间（剥离两端空白）。
        let lead_chars = text[..text.len() - text.trim_start().len()].chars().count();
        let val_chars = trimmed.chars().count();

        let mut location = nu.unit.location.clone();
        match &mut location {
            Location::Offset { start: os, end: oe } => {
                *os = lead_chars;
                *oe = lead_chars + val_chars;
            }
            Location::BBox { left, right, .. } => {
                let total = text.chars().count().max(1) as f64;
                let s = lead_chars as f64 / total;
                let e = (lead_chars + val_chars) as f64 / total;
                let width = (*right - *left) as f64;
                let l = *left as f64;
                *left = (l + s * width).round() as i32;
                *right = (l + e * width).round() as i32;
            }
            _ => { /* Cell/Time/Selector：整个 unit，无子区间 */ }
        }
        result.push(Match {
            location,
            source_index: nu.unit.source_index,
            text: text.clone(),
            score: val_chars as i32,
            coverage: 1.0,
        });
    }
    result
}

/// 剥掉 `a` 的前导空格后是否等于 `b`（负数/货币符号等前导 fold 场景）。
fn eq_ignoring_leading_space(a: &Seq, b: &Seq) -> bool {
    let mut s = 0;
    while s < a.len() && a.is_space(s) {
        s += 1;
    }
    &a.slice(s, a.len()) == b
}

/// context 覆盖范围内，归一化后整串 == value 的 unit 的命中（整串相等优先）。
///
/// 这是 value 级定位的启发式补充：当短 value 恰好等于某个 unit 的完整文本时，
/// 优先命中那个 unit，而不是靠对齐区间选到「value 只是其前缀」的相邻 unit。
///
/// 当 value 原文以 fold-to-space 字符开头（负号/货币符号等）时，unit 归一化时
/// 产生的 synthetic 前导空格也应视为 value 的一部分，此时剥掉 unit 前导空格再
/// 比较；否则用严格相等，避免把「:18665020931」误判为「18665020931」。
fn exact_value_units(
    prepared: &Prepared,
    start: usize,
    end: usize,
    value: &str,
    value_seq: &Seq,
) -> Vec<Match> {
    let leading_fold = value.chars().next().map(folds_to_space).unwrap_or(false);
    let mut result = Vec::new();
    for nu in overlapping_units(prepared, start, end) {
        let exact = if leading_fold {
            eq_ignoring_leading_space(&nu.seq, value_seq)
        } else {
            &nu.seq == value_seq
        };
        if exact {
            result.push(Match {
                location: nu.unit.location.clone(),
                source_index: nu.unit.source_index,
                text: nu.unit.text.clone(),
                score: value_seq.len() as i32,
                coverage: 1.0,
            });
        }
    }
    result
}

/// 产出 value 区间 `[v_start, v_end)` 覆盖的所有 unit 的 Match。
///
/// 区间以 full 序列的码点坐标给出；Offset location 细化为 value 在 unit 文本内
/// 的 char 区间，bbox 在单 unit 命中时细化为字符比例子框。
fn build_value_matches(
    prepared: &Prepared,
    v_start: usize,
    v_end: usize,
    value_seq: &Seq,
    score: i32,
    coverage: f64,
) -> Vec<Match> {
    let mut result = Vec::new();
    for nu in overlapping_units(prepared, v_start, v_end) {
        let mut location = nu.unit.location.clone();
        // Offset 值级细化：改写为 value 在 unit 文本内的 char 区间。
        if let Location::Offset { start: os, end: oe } = &mut location {
            let cs = v_start.max(nu.full_start) - nu.full_start;
            let ce = v_end.min(nu.full_end) - nu.full_start;
            if cs < ce {
                let bs = nu.source_map[cs];
                let be = nu.source_map[ce];
                *os = nu.unit.text[..bs].chars().count();
                *oe = nu.unit.text[..be].chars().count();
            }
        }
        result.push(Match {
            location,
            source_index: nu.unit.source_index,
            text: nu.unit.text.clone(),
            score,
            coverage,
        });
    }

    // 单 unit 命中时，把 bbox 细化为 value 的子框。
    if result.len() == 1 {
        if let Some(nu) = overlapping_units(prepared, v_start, v_end).next() {
            let unit_aln = local_align_auto(&nu.seq, value_seq);
            if let Some((top, left, bottom, right)) =
                estimate_bbox(&nu.unit.location, nu.seq.len(), &unit_aln)
            {
                if let Location::BBox { top: t, left: l, bottom: b, right: r } =
                    &mut result[0].location
                {
                    *t = top;
                    *l = left;
                    *b = bottom;
                    *r = right;
                }
            }
        }
    }
    result
}

/// 产出 context 区间 `[start, end)` 覆盖的所有 unit 的块级 Match。
fn build_block_matches(
    prepared: &Prepared,
    start: usize,
    end: usize,
    score: i32,
    coverage: f64,
) -> Vec<Match> {
    overlapping_units(prepared, start, end)
        .map(|nu| Match {
            location: nu.unit.location.clone(),
            source_index: nu.unit.source_index,
            text: nu.unit.text.clone(),
            score,
            coverage,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Prepared {
        prepare_units(vec![
            TextUnit::new("现居地：广州市", Location::Offset { start: 0, end: 7 }, 0),
            TextUnit::new(" 电话：13800138000", Location::Offset { start: 7, end: 20 }, 1),
        ])
    }

    #[test]
    fn uncertain_value_falls_back_to_context_when_enabled() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        let with_fallback = locate(&p, ctx, "完全不存在的值", true, true);
        assert_eq!(with_fallback.len(), 2);
        let without_fallback = locate(&p, ctx, "完全不存在的值", true, false);
        assert!(without_fallback.is_empty());
    }

    #[test]
    fn certain_value_ignores_fallback_flag() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        let a = locate(&p, ctx, "广州市", true, true);
        let b = locate(&p, ctx, "广州市", true, false);
        assert_eq!(a.len(), 1);
        assert_eq!(a.len(), b.len());
        assert_eq!(a[0].location, b[0].location);
        assert_eq!(a[0].source_index, b[0].source_index);
    }

    #[test]
    fn non_precise_or_empty_value_returns_context_regardless_of_fallback() {
        let p = sample();
        let ctx = "现居地：广州市 电话：13800138000";
        assert_eq!(locate(&p, ctx, "广州市", false, false).len(), 2);
        assert_eq!(locate(&p, ctx, "", true, false).len(), 2);
    }

    fn table_cells() -> Prepared {
        prepare_units(vec![
            TextUnit::new(
                "name",
                Location::Cell { sheet: "S".into(), row: 0, col: 0, end_row: 1, end_col: 1 },
                0,
            ),
            TextUnit::new(
                "description",
                Location::Cell { sheet: "S".into(), row: 0, col: 1, end_row: 1, end_col: 2 },
                1,
            ),
            TextUnit::new(
                "jason",
                Location::Cell { sheet: "S".into(), row: 1, col: 0, end_row: 2, end_col: 1 },
                2,
            ),
            TextUnit::new(
                "jason is a coder",
                Location::Cell { sheet: "S".into(), row: 1, col: 1, end_row: 2, end_col: 2 },
                3,
            ),
        ])
    }

    #[test]
    fn exact_value_priority_overrides_tie() {
        let p = table_cells();
        let ctx = "jason jason is a coder";
        // 无 offset：老逻辑靠后 tie 本会选 description（unit 3），
        // 但「整串相等优先」应命中整串 == "jason" 的 name 值（unit 2）。
        let hits = locate(&p, ctx, "jason", true, false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_index, 2);
        assert_eq!(hits[0].coverage, 1.0);
    }

    #[test]
    fn raw_exact_ignores_surrounding_whitespace() {
        // unit 原文尾随空格、value 大小写不同，原文完整相等（trim+lowercase）应命中。
        let p = prepare_units(vec![
            TextUnit::new("Silver ", Location::Offset { start: 0, end: 7 }, 0),
        ]);
        let hits = locate(&p, "Silver", "silver", true, false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_index, 0);
        assert_eq!(hits[0].text, "Silver ");
        assert_eq!(hits[0].coverage, 1.0);
        // 返回的 Offset 应精确到 value（不含尾随空格）。
        assert_eq!(hits[0].location, Location::Offset { start: 0, end: 6 });
    }

    #[test]
    fn raw_exact_distinguishes_sign() {
        // 「42」与「-42」应能区分：value=42 只命中前者。
        let p = prepare_units(vec![
            TextUnit::new("42", Location::Offset { start: 0, end: 2 }, 0),
            TextUnit::new("-42", Location::Offset { start: 2, end: 5 }, 1),
        ]);
        let hits = locate(&p, "42 -42", "42", true, false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_index, 0);
    }

    #[test]
    fn raw_exact_distinguishes_thousands_and_decimal() {
        // 「4,200.000」与「-4,200.000」应能区分。
        let p = prepare_units(vec![
            TextUnit::new("4,200.000", Location::Offset { start: 0, end: 9 }, 0),
            TextUnit::new("-4,200.000", Location::Offset { start: 9, end: 19 }, 1),
        ]);
        let hits = locate(&p, "4,200.000 -4,200.000", "4,200.000", true, false);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_index, 0);
    }
}

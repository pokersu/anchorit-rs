//! 复杂表格定位测试：5 行 × 7 列（name / description / 5 个数字列）。
//!
//! 覆盖：短 value 与相邻字段前缀的消歧、同一行多列相同值、整行全 0、
//! 正负数、千分位。这些断言锁定「整串相等优先」在表格场景的行为。

use anchorit_rs::locate::{locate, prepare_units, Prepared};
use anchorit_rs::model::{Location, TextUnit};

fn cell(row: i32, col: i32) -> Location {
    Location::Cell { sheet: "S".into(), row, col, end_row: row + 1, end_col: col + 1 }
}

fn table() -> Prepared {
    let headers = ["name", "description", "q1", "q2", "q3", "q4", "total"];
    let rows: [[&str; 7]; 5] = [
        ["jason", "jason is a coder", "100", "100", "100", "-50", "1,200"],
        ["alice", "alice likes python", "0", "0", "0", "0", "0"],
        ["bob", "bob shipped dashboard", "-300", "250", "-300", "1,500", "42"],
        ["carol", "carol leads design", "7", "7", "70", "700", "7,000"],
        ["dave", "dave tests code", "999", "999", "999", "999", "999"],
    ];
    let mut units = Vec::new();
    let mut idx = 0;
    for (c, h) in headers.iter().enumerate() {
        units.push(TextUnit::new(*h, cell(0, c as i32), idx));
        idx += 1;
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            units.push(TextUnit::new(*v, cell(r as i32 + 1, c as i32), idx));
            idx += 1;
        }
    }
    prepare_units(units)
}

fn idxs(hits: &[anchorit_rs::locate::Match]) -> Vec<i32> {
    hits.iter().map(|m| m.source_index).collect()
}

const R1: &str = "jason jason is a coder 100 100 100 -50 1,200";
const R2: &str = "alice alice likes python 0 0 0 0 0";
const R3: &str = "bob bob shipped dashboard -300 250 -300 1,500 42";
const R4: &str = "carol carol leads design 7 7 70 700 7,000";
const R5: &str = "dave dave tests code 999 999 999 999 999";

#[test]
fn short_value_prefers_exact_unit_over_prefix() {
    let p = table();
    // value="jason" 是 name 单元格的整串，也是 description 单元格的前缀。
    // 整串相等优先应命中 name（r1,c0），而不是 description。
    assert_eq!(idxs(&locate(&p, R1, "jason", true, false)), vec![7]);
}

#[test]
fn repeated_numeric_value_is_ambiguous() {
    let p = table();
    // "100" 在 q1/q2/q3 三列整串相同 → 歧义，不返回候选。
    assert_eq!(idxs(&locate(&p, R1, "100", true, false)), Vec::<i32>::new());
    // fallback=true：退化成 context 块级（row1 整行）。
    assert_eq!(idxs(&locate(&p, R1, "100", true, true)), vec![7, 8, 9, 10, 11, 12, 13]);
}

#[test]
fn unique_negative_value() {
    let p = table();
    assert_eq!(idxs(&locate(&p, R1, "-50", true, false)), vec![12]);
}

#[test]
fn thousands_separator_value() {
    let p = table();
    // "1,200" 归一化为 "1 200"，整串相等命中 total 列。
    assert_eq!(idxs(&locate(&p, R1, "1,200", true, false)), vec![13]);
}

#[test]
fn all_zero_row() {
    let p = table();
    // row2 的 5 个数字列全是 "0" → 歧义，不返回候选。
    assert_eq!(idxs(&locate(&p, R2, "0", true, false)), Vec::<i32>::new());
    // fallback=true：退化成 context 块级。
    // 已知限制：local-align 裁掉 context 末尾连续重复值，total 列（idx=20）未被覆盖。
    assert_eq!(idxs(&locate(&p, R2, "0", true, true)), vec![14, 15, 16, 17, 18, 19]);
}

#[test]
fn repeated_negative_value_is_ambiguous() {
    let p = table();
    // "-300" 在 q1/q3 两列整串相同 → 歧义，不返回候选。
    assert_eq!(idxs(&locate(&p, R3, "-300", true, false)), Vec::<i32>::new());
    assert_eq!(idxs(&locate(&p, R3, "-300", true, true)), vec![21, 22, 23, 24, 25, 26, 27]);
}

#[test]
fn unique_positive_value() {
    let p = table();
    assert_eq!(idxs(&locate(&p, R3, "250", true, false)), vec![24]);
}

#[test]
fn thousands_separator_value_2() {
    let p = table();
    assert_eq!(idxs(&locate(&p, R3, "1,500", true, false)), vec![26]);
}

#[test]
fn total_value() {
    let p = table();
    assert_eq!(idxs(&locate(&p, R3, "42", true, false)), vec![27]);
}

#[test]
fn repeated_single_digit_value_is_ambiguous() {
    let p = table();
    // "7" 在 q1/q2 两列整串相同 → 歧义，不返回候选。
    assert_eq!(idxs(&locate(&p, R4, "7", true, false)), Vec::<i32>::new());
    assert_eq!(idxs(&locate(&p, R4, "7", true, true)), vec![28, 29, 30, 31, 32, 33, 34]);
}

#[test]
fn thousands_separator_value_3() {
    let p = table();
    assert_eq!(idxs(&locate(&p, R4, "7,000", true, false)), vec![34]);
}

#[test]
fn all_same_value_row_is_ambiguous() {
    let p = table();
    // row5 五列全是 "999" → 歧义，不返回候选。
    assert_eq!(idxs(&locate(&p, R5, "999", true, false)), Vec::<i32>::new());
    assert_eq!(idxs(&locate(&p, R5, "999", true, true)), vec![35, 36, 37, 38, 39, 40, 41]);
}

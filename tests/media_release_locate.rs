//! 模拟 LLM 从 ACME 年报媒体发布（260225-annual-results-2025-media-release）
//! 抽取字段，验证 `ancorit_locate` 能把 value 定位回正确的 bbox。
//!
//! 场景：LLM 给出 `value`（可能轻微改写，如去 `$`）和 `context`（引用原文用于
//! 消歧），本测试断言定位到的 `source_index` 精确命中目标词、`coverage` 为 1.0，
//! 并覆盖「同一 value 多次出现时靠 context 消歧」的情况。

#![cfg(feature = "ffi")]

mod common;
use common::{azure_words_to_units, locate_items, units_to_json};

use serde_json::Value;
use std::fs;

fn fixture_json() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/media_release_2025_layout_result.json"
    );
    fs::read_to_string(path).expect("ACME fixture 缺失")
}

fn build_units_json() -> String {
    let json = fixture_json();
    let units = azure_words_to_units(&json);
    units_to_json(&units)
}

/// 读取程序化生成的「模拟 LLM 抽取」fixture，返回 (field, value, context, expected)。
fn extractions() -> Vec<(String, String, String, Vec<i32>)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/media_release_extractions.json"
    );
    let s = fs::read_to_string(path).expect("media_release_extractions.json 缺失，先跑 scripts/gen_media_release_extractions.py");
    let v: Value = serde_json::from_str(&s).expect("media_release_extractions.json 不是合法 JSON");
    v["extractions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["field"].as_str().unwrap().to_string(),
                e["value"].as_str().unwrap().to_string(),
                e["context"].as_str().unwrap().to_string(),
                e["expected"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_i64().unwrap() as i32)
                    .collect(),
            )
        })
        .collect()
}

fn indices_of(items: &[Value]) -> Vec<i32> {
    items
        .iter()
        .map(|it| it["source_index"].as_i64().unwrap() as i32)
        .collect()
}

/// 断言 precise=1 的定位结果：source_index 精确等于期望，coverage 全为 1.0。
fn assert_precise(units_json: &str, context: &str, value: &str, expected: &[i32]) {
    let items = locate_items(units_json, context, value, 1);
    let idx = indices_of(&items);
    assert_eq!(idx, expected, "value={value:?} context={context:?} 的 source_index 不符");
    assert!(!idx.is_empty(), "value={value:?} 无匹配");
    for it in &items {
        let cov = it["coverage"].as_f64().unwrap_or(0.0);
        assert!((cov - 1.0).abs() < 1e-9, "coverage 应为 1.0，实际 {cov}");
    }
}

// ---------------------------------------------------------------------------
// 数据完整性
// ---------------------------------------------------------------------------

#[test]
fn media_release_word_count_is_stable() {
    // fixture 应有 1701 个词（page 1: 957，page 2: 744），作为 source_index 断言的基线。
    let units = azure_words_to_units(&fixture_json());
    assert_eq!(units.len(), 1701);
}

// ---------------------------------------------------------------------------
// 模拟 LLM 抽取：全年指标
// ---------------------------------------------------------------------------

#[test]
fn media_release_extraction_full_year_metrics() {
    let uj = build_units_json();

    // 集团 CEO 姓名（跨 2 词）
    assert_precise(&uj, "Georges Elhedery, Group CEO, said:", "Georges Elhedery", &[9, 10]);
    // 报告税前利润：LLM 去掉了 $（轻微改写），仍应定位到原文的 $29.9bn
    assert_precise(
        &uj,
        "Reported profit before tax decreased by $2.4bn to $29.9bn",
        "29.9bn",
        &[158],
    );
    // 报告税后利润
    assert_precise(
        &uj,
        "Profit after tax decreased by $1.9bn to $23.1bn",
        "$23.1bn",
        &[178],
    );
    // RoTE（含 notable items）
    assert_precise(&uj, "RoTE in 2025 was 13.3%, compared with 14.6% in 2024", "13.3%", &[336]);
    // RoTE（不含 notable items）
    assert_precise(&uj, "Excluding notable items, RoTE in 2025 was 17.2%", "17.2%", &[349]);
    // 营收
    assert_precise(&uj, "Revenue of $68.3bn increased by $2.4bn or 4%", "$68.3bn", &[362]);
    // 净利息收入 NII
    assert_precise(&uj, "Net interest income ('NII') of $34.8bn was $2.1bn higher", "$34.8bn", &[440]);
    // 净息差 NIM
    assert_precise(&uj, "Net interest margin ('NIM') of 1.59% was 3 basis points", "1.59%", &[555]);
    // 预期信用损失 ECL
    assert_precise(&uj, "ECL were $3.9bn, an increase of $0.4bn", "$3.9bn", &[575]);
    // 营业支出
    assert_precise(&uj, "Operating expenses increased by $3.4bn or 10% to $36.4bn", "$36.4bn", &[690]);
    // CET1 资本比率
    assert_precise(&uj, "Common equity tier 1 ('CET1') capital ratio remained at 14.9%", "14.9%", &[886]);
    // 第四次中期股息
    assert_precise(&uj, "fourth interim dividend of $0.45 per share", "$0.45", &[936]);
    // 全年每股股息
    assert_precise(&uj, "a total of $0.75 per share in respect of 2025", "$0.75", &[944]);
}

// ---------------------------------------------------------------------------
// 模拟 LLM 抽取：第四季度指标（page 2）
// ---------------------------------------------------------------------------

#[test]
fn media_release_extraction_q4_metrics() {
    let uj = build_units_json();

    assert_precise(&uj, "Revenue of $16.4bn increased by $4.8bn or 42%", "$16.4bn", &[101062]);
    assert_precise(&uj, "Reported profit before tax up $4.5bn to $6.8bn", "$6.8bn", &[100970]);
    assert_precise(&uj, "Reported profit after tax up $4.6bn to $5.2bn", "$5.2bn", &[101058]);
    assert_precise(&uj, "ECL down $0.5bn to $0.9bn", "$0.9bn", &[101117]);
    assert_precise(&uj, "Operating expenses increased by $0.7bn or 8% to $9.3bn", "$9.3bn", &[101164]);
}

// ---------------------------------------------------------------------------
// 模拟 LLM 抽取：Outlook 目标（page 2）
// ---------------------------------------------------------------------------

#[test]
fn media_release_extraction_outlook_targets() {
    let uj = build_units_json();

    assert_precise(&uj, "We are targeting a RoTE of 17% or better for 2026", "17%", &[101225]);
    assert_precise(&uj, "We expect banking NII of at least $45bn", "$45bn", &[101335]);
    assert_precise(
        &uj,
        "ECL charges as a percentage of average gross loans to be around 40bps in 2026",
        "40bps",
        &[101359],
    );
    assert_precise(
        &uj,
        "growth in target basis operating expenses of approximately 1%",
        "1%",
        &[101399],
    );
    assert_precise(&uj, "medium-term target range of 14%-14.5%", "14%-14.5%", &[101442]);
}

// ---------------------------------------------------------------------------
// 消歧：同一 value 多次出现，靠 context 区分
// ---------------------------------------------------------------------------

#[test]
fn media_release_disambiguation_repeated_values() {
    let uj = build_units_json();

    // "17%" 出现在 CEO 引述（page 1）和 Outlook 目标（page 2），context 区分二者。
    assert_precise(&uj, "targeting a 17% RoTE or better, excluding notable items", "17%", &[57]);
    assert_precise(&uj, "We are targeting a RoTE of 17% or better for 2026", "17%", &[101225]);

    // "$2.4bn" 在全文出现多次，分别靠 context 定位到三个不同位置。
    assert_precise(&uj, "Reported profit before tax decreased by $2.4bn to $29.9bn", "$2.4bn", &[156]);
    assert_precise(
        &uj,
        "Constant currency profit before tax excluding notable items increased by $2.4bn to $36.6bn",
        "$2.4bn",
        &[268],
    );
    assert_precise(&uj, "Revenue of $68.3bn increased by $2.4bn or 4%", "$2.4bn", &[365]);
}

// ---------------------------------------------------------------------------
// bbox 坐标：定位结果应携带词级 polygon 换算后的坐标（inch × 100）
// ---------------------------------------------------------------------------

#[test]
fn media_release_bbox_coordinates() {
    let uj = build_units_json();

    // "$29.9bn" 所在的词，其 bbox 精确等于 polygon 的 min/max 换算结果。
    let items = locate_items(&uj, "Reported profit before tax decreased by $2.4bn to $29.9bn", "29.9bn", 1);
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it["source_index"].as_i64().unwrap(), 158);
    assert_eq!(it["top"].as_i64().unwrap(), 333);
    assert_eq!(it["left"].as_i64().unwrap(), 345);
    assert_eq!(it["bottom"].as_i64().unwrap(), 347);
    assert_eq!(it["right"].as_i64().unwrap(), 378);

    // 跨词：CEO 姓名两个词的 left 单调递增。
    let items = locate_items(&uj, "Georges Elhedery, Group CEO, said:", "Georges Elhedery", 1);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["left"].as_i64().unwrap(), 58);
    assert_eq!(items[1]["left"].as_i64().unwrap(), 141);
    assert_eq!(items[1]["right"].as_i64().unwrap(), 222);
}

// ---------------------------------------------------------------------------
// 200 字段规模测试：程序化生成的「模拟 LLM 抽取」，遍历断言精确 source_index
// ---------------------------------------------------------------------------

#[test]
fn media_release_llm_extraction_200_fields() {
    let ex = extractions();
    assert!(ex.len() >= 200, "抽取字段数应为 200，实际 {}", ex.len());

    // units 只序列化一次，200 个查询复用同一份 wire JSON。
    let uj = build_units_json();
    for (field, value, context, expected) in &ex {
        let items = locate_items(&uj, context, value, 1);
        let idx: Vec<i32> = items
            .iter()
            .map(|it| it["source_index"].as_i64().unwrap() as i32)
            .collect();
        assert_eq!(
            &idx, expected,
            "字段 {field}: value={value:?} context={context:?} 的 source_index 不符"
        );
        assert!(!idx.is_empty(), "字段 {field}: value={value:?} 无匹配");
        for it in &items {
            let cov = it["coverage"].as_f64().unwrap_or(0.0);
            assert!((cov - 1.0).abs() < 1e-9, "字段 {field} coverage 应为 1.0，实际 {cov}");
        }
    }
}

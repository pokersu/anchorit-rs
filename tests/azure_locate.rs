//! 基于真实 Azure Document Intelligence 词级 OCR 数据的集成测试。
//!
//! fixture 是简历的 layout 结果（1322 个词，含词级 bbox 与字符 span）。
//! 覆盖：词级 unit 精确定位（precise=1）、块级退化为 precise=0 的对比、
//! 同一 value 多次出现时的 context 消歧，以及 bbox 坐标的传递正确性。
#![cfg(feature = "ffi")]

mod common;
use common::{azure_words_to_units, locate_items, units_to_json};

use serde_json::Value;
use std::fs;



// ---------------------------------------------------------------------------
// 测试辅助
// ---------------------------------------------------------------------------

fn fixture_json() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/resume_layout_result.json"
    );
    fs::read_to_string(path).expect("fixture 缺失")
}

fn build_units_json() -> String {
    let json = fixture_json();
    let units = azure_words_to_units(&json);
    units_to_json(&units)
}



fn indices_of(items: &[Value]) -> Vec<i32> {
    items
        .iter()
        .map(|it| it["source_index"].as_i64().unwrap() as i32)
        .collect()
}

/// 断言 precise=1 的定位结果：source_index 列表精确等于期望，coverage 全为 1.0。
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
// 测试
// ---------------------------------------------------------------------------

#[test]
fn azure_word_count_is_stable() {
    // 数据完整性：fixture 应有 1322 个词，作为所有 source_index 断言的基线。
    let units = azure_words_to_units(&fixture_json());
    assert_eq!(units.len(), 1322);
}

#[test]
fn azure_precise_basic_fields() {
    let uj = build_units_json();
    // 姓名（跨 2 词）
    assert_precise(&uj, "陈翔", "陈翔", &[0, 1]);
    // 城市（跨 3 词，context 消歧）
    assert_precise(&uj, "现居地:广州市", "广州市", &[6, 7, 8]);
    // QQ
    assert_precise(&uj, "QQ: 52209021", "52209021", &[10]);
    // 电话：数字在电话行与邮箱行各出现一次，靠 context 消歧到电话行。
    // 这是「词首标点折空格」修复的回归测试（此前误匹配到邮箱 source 20）。
    assert_precise(&uj, "电话:18665020931", "18665020931", &[13]);
    // 年龄
    assert_precise(&uj, "年龄:33", "33", &[17]);
    // 邮箱
    assert_precise(&uj, "邮箱:18665020931@163.com", "18665020931@163.com", &[20]);
}

#[test]
fn azure_precise_company_names() {
    let uj = build_units_json();
    // 英文公司名（跨 3 词，含 . 和括号）
    assert_precise(
        &uj,
        "2021/4-至今 Symbio Systems Inc.(ACME)",
        "Symbio Systems Inc.(ACME)",
        &[28, 29, 30],
    );
    // 中文公司名（跨 12 词）
    assert_precise(
        &uj,
        "Symbio Systems Inc.(ACME) 法本信息技术股份有限公司",
        "法本信息技术股份有限公司",
        &(31..=42).collect::<Vec<_>>(),
    );
    // 成都迈斯科技（跨 6 词）
    assert_precise(&uj, "2020/7-2021/3 成都迈斯科技", "成都迈斯科技", &(129..=134).collect::<Vec<_>>());
    // 广州吉特智能科技有限公司（跨 12 词）
    assert_precise(&uj, "2017/2-2020/6 广州吉特智能科技有限公司", "广州吉特智能科技有限公司", &(216..=227).collect::<Vec<_>>());
    // 广东荷叶科技有限公司（跨 10 词）
    assert_precise(&uj, "2015/4-2017/1 广东荷叶科技有限公司", "广东荷叶科技有限公司", &(330..=339).collect::<Vec<_>>());
}

#[test]
fn azure_precise_projects() {
    let uj = build_units_json();
    // page 2 的项目（source_index >= 100000）
    assert_precise(&uj, "2022/12-至今 ACME Smart Workbench", "ACME Smart Workbench", &[100407, 100408, 100409]);
    assert_precise(&uj, "2021/4-2022/11 ACME Global QTrack System", "ACME Global QTrack System", &[100810, 100811, 100812, 100813]);
    assert_precise(&uj, "2020/7-2021/3 天府银行云金融存款业务系统", "天府银行云金融存款业务系统", &(101166..=101178).collect::<Vec<_>>());
}

#[test]
fn azure_precise_disambiguation() {
    let uj = build_units_json();
    // 同一 value 多次出现，靠 context 区分。

    // 数字 18665020931 同时出现在电话行(13)与邮箱行(20)
    assert_precise(&uj, "电话:18665020931", "18665020931", &[13]);
    assert_precise(&uj, "邮箱:18665020931@163.com", "18665020931", &[20]);

    // 岗位 Java 开发工程师 多次出现，context 含前一段工作经历，定位到第二段
    assert_precise(
        &uj,
        "2020/7-2021/3 成都迈斯科技(天府银行项目) 工作岗位: Java 开发工程师",
        "Java 开发工程师",
        &(148..=153).collect::<Vec<_>>(),
    );

    // 日期 2020/7-2021/3 出现两次：工作经历(128) vs 项目经历(101165)
    assert_precise(&uj, "2020/7-2021/3 成都迈斯科技", "2020/7-2021/3", &[128]);
    assert_precise(&uj, "2020/7-2021/3 天府银行云金融存款业务系统", "2020/7-2021/3", &[101165]);
}

#[test]
fn azure_block_vs_precise() {
    let uj = build_units_json();
    // precise=0 返回块级（context 覆盖的全部 unit），precise=1 只返回 value 所在词。

    // 电话：块级返回「电话:18665020931」3 词，词级只返回「:18665020931」1 词
    let block = locate_items(&uj, "电话:18665020931", "18665020931", 0);
    assert_eq!(indices_of(&block), vec![11, 12, 13]);

    // 城市：块级返回「现居地:广州市」7 词，词级只返回「广州市」3 词
    let block = locate_items(&uj, "现居地:广州市", "广州市", 0);
    assert_eq!(indices_of(&block), vec![2, 3, 4, 5, 6, 7, 8]);

    // 公司英文：块级包含日期前缀，词级只含公司 3 词
    let block = locate_items(&uj, "2021/4-至今 Symbio Systems Inc.(ACME)", "Symbio Systems Inc.(ACME)", 0);
    assert_eq!(indices_of(&block), vec![25, 26, 27, 28, 29, 30]);
}

#[test]
fn azure_bbox_coordinates() {
    let uj = build_units_json();

    // 电话：bbox 坐标精确等于词 polygon 的换算结果（inch*100 四舍五入）
    let items = locate_items(&uj, "电话:18665020931", "18665020931", 1);
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it["source_index"].as_i64().unwrap(), 13);
    assert_eq!(it["top"].as_i64().unwrap(), 173);
    assert_eq!(it["left"].as_i64().unwrap(), 326);
    assert_eq!(it["bottom"].as_i64().unwrap(), 191);
    assert_eq!(it["right"].as_i64().unwrap(), 430);

    // 姓名：两个词各自的 bbox（陈、翔相邻，left 单调递增）
    let items = locate_items(&uj, "陈翔", "陈翔", 1);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["left"].as_i64().unwrap(), 91);
    assert_eq!(items[1]["left"].as_i64().unwrap(), 144);
    assert_eq!(items[1]["right"].as_i64().unwrap(), 180);

    // 城市：三个词，bbox 水平连续
    let items = locate_items(&uj, "现居地:广州市", "广州市", 1);
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["text"].as_str().unwrap(), "广");
    assert_eq!(items[1]["text"].as_str().unwrap(), "州");
    assert_eq!(items[2]["text"].as_str().unwrap(), "市");
}

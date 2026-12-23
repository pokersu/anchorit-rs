//! Field-extraction demo: source units (TextUnit) + LLM-extracted value/context
//! -> the value's Location, across all five backends.
//!
//! Run: cargo run --example field_extraction
//!
//! The point of this example: `locate` is backend-agnostic. It only ever reads
//! `unit.text`; the `Location` (BBox / Time / Cell / Selector / Offset) is
//! opaque to the aligner and is simply handed back when a unit matches.

use anchorit_rs::core::alignment::local_align_unicode;
use anchorit_rs::model::{Location, TextUnit};
use anchorit_rs::core::normalize::{strict, trim};

/// Normalize text into a code-point sequence for alignment.
fn cps(text: &str) -> Vec<u32> {
    trim(&strict(text)).chars.iter().map(|&c| c as u32).collect()
}

/// Find the best-matching unit for `context` and return its Location + score.
///
/// This is the whole "anchoring kernel": for each unit, local-align the
/// context inside it; keep the highest score. The Location type is irrelevant.
fn locate(units: &[TextUnit], context: &str) -> Option<(Location, i32)> {
    let q = cps(context);
    let mut best: Option<(Location, i32)> = None;
    for unit in units {
        let t = cps(&unit.text);
        if t.is_empty() || q.is_empty() {
            continue;
        }
        let score = local_align_unicode(&t, &q, -2, -2).score;
        if best.as_ref().map_or(true, |(_, s)| score > *s) {
            best = Some((unit.location.clone(), score));
        }
    }
    best
}

/// A simulated LLM extraction result: a field with its value and verbatim context.
struct Field {
    name: &'static str,
    value: &'static str,
    context: &'static str,
}

fn main() {
    // 1. OCR / image: Location::BBox
    println!("== OCR (BBox) ==");
    let ocr = vec![
        TextUnit::new("张三", Location::BBox { top: 72, left: 58, bottom: 110, right: 137 }, 0),
        TextUnit::new(
            "现居地：广州市 电话：13800138000",
            Location::BBox { top: 120, left: 52, bottom: 165, right: 418 },
            0,
        ),
    ];
    let fields = vec![
        Field { name: "姓名", value: "张三", context: "张三" },
        Field { name: "城市", value: "广州市", context: "现居地：广州市 电话：13800138000" },
    ];
    for f in &fields {
        if let Some((loc, score)) = locate(&ocr, f.context) {
            println!("  {} = {:?}  ->  {:?}  (score {})", f.name, f.value, loc, score);
        }
    }

    // 2. Audio/video subtitles: Location::Time (milliseconds)
    println!("\n== 字幕 (Time) ==");
    let subs = vec![
        TextUnit::new("大家好，欢迎来到今天的分享", Location::Time { start_ms: 0, end_ms: 5000 }, 0),
    ];
    let f = Field { name: "开场", value: "欢迎", context: "大家好，欢迎来到今天的分享" };
    if let Some((loc, score)) = locate(&subs, f.context) {
        println!("  {} = {:?}  ->  {:?}  (score {})", f.name, f.value, loc, score);
    }

    // 3. Spreadsheet: Location::Cell
    println!("\n== 表格 (Cell) ==");
    let sheet = vec![
        TextUnit::new(
            "合同总金额",
            Location::Cell { sheet: "Sheet1".into(), row: 0, col: 0, end_row: 1, end_col: 1 },
            0,
        ),
        TextUnit::new(
            "100万",
            Location::Cell { sheet: "Sheet1".into(), row: 0, col: 1, end_row: 1, end_col: 2 },
            0,
        ),
    ];
    let f = Field { name: "金额", value: "100万", context: "100万" };
    if let Some((loc, score)) = locate(&sheet, f.context) {
        println!("  {} = {:?}  ->  {:?}  (score {})", f.name, f.value, loc, score);
    }

    // 4. Tree/HTML: Location::Selector
    println!("\n== 树 (Selector) ==");
    let tree = vec![
        TextUnit::new("第三章 违约责任", Location::Selector("body > section#ch3 > h2".into()), 0),
    ];
    let f = Field { name: "章节", value: "违约责任", context: "第三章 违约责任" };
    if let Some((loc, score)) = locate(&tree, f.context) {
        println!("  {} = {:?}  ->  {:?}  (score {})", f.name, f.value, loc, score);
    }

    // 5. Plain text: Location::Offset
    println!("\n== 纯文本 (Offset) ==");
    let text = vec![
        TextUnit::new("The quick brown fox jumps over the lazy dog", Location::Offset { start: 0, end: 43 }, 0),
    ];
    let f = Field { name: "主语", value: "fox", context: "quick brown fox" };
    if let Some((loc, score)) = locate(&text, f.context) {
        println!("  {} = {:?}  ->  {:?}  (score {})", f.name, f.value, loc, score);
    }
}

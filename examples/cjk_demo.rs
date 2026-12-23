//! CJK end-to-end demo: PaddleOCR output (Chinese resume) -> anchored Markdown.
use anchorit_rs::annotate::annotate;
use anchorit_rs::annotate::engine;
use anchorit_rs::model::{Location, TextUnit};
use serde_json::Value;

fn paddleocr_to_units(json: &str) -> Vec<TextUnit> {
    let v: Value = serde_json::from_str(json).expect("invalid paddleocr json");
    let mut units = Vec::new();
    for doc in v["documents"].as_array().into_iter().flatten() {
        let meta = &doc["metadata"];
        let page = meta["page_number"].as_i64().unwrap_or(1) - 1;
        let Some(blocks) = meta["blocks"].as_array() else {
            continue;
        };
        let mut max_x = 1.0f64;
        let mut max_y = 1.0f64;
        for b in blocks {
            let bb = &b["bbox"];
            max_x = max_x
                .max(bb["x"].as_f64().unwrap_or(0.0) + bb["width"].as_f64().unwrap_or(0.0));
            max_y = max_y
                .max(bb["y"].as_f64().unwrap_or(0.0) + bb["height"].as_f64().unwrap_or(0.0));
        }
        for b in blocks {
            let text = b["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            let bb = &b["bbox"];
            let x = bb["x"].as_f64().unwrap_or(0.0);
            let y = bb["y"].as_f64().unwrap_or(0.0);
            let w = bb["width"].as_f64().unwrap_or(0.0);
            let h = bb["height"].as_f64().unwrap_or(0.0);
            let loc = Location::BBox {
                top: (y / max_y * 1000.0).round() as i32,
                left: (x / max_x * 1000.0).round() as i32,
                bottom: ((y + h) / max_y * 1000.0).round() as i32,
                right: ((x + w) / max_x * 1000.0).round() as i32,
            };
            units.push(TextUnit::new(text, loc, page as i32));
        }
    }
    units
}

fn main() {
    let ocr = r#"{"documents":[
      {"metadata":{"page_number":1,"blocks":[
        {"text":"张三","bbox":{"x":58,"y":72,"width":79,"height":38}},
        {"text":"现居地：广州市 电话：13800138000 年龄：33 QQ：12345678 邮箱：example@example.com","bbox":{"x":52,"y":120,"width":366,"height":45}},
        {"text":"工作经历","bbox":{"x":52,"y":191,"width":66,"height":20}},
        {"text":"2021/4-至今 Symbio Systems Inc.(ACME) 工作岗位：Java开发工程师","bbox":{"x":16,"y":225,"width":481,"height":17}},
        {"text":"法本信息技术股份有限公司 工作描述：","bbox":{"x":16,"y":242,"width":270,"height":31}},
        {"text":"1、负责智能信息处理平台的设计与搭建 2、负责LLM项目研发与落地 3、负责日常疑难杂症的排查及修复","bbox":{"x":16,"y":275,"width":187,"height":44}},
        {"text":"4、参与应用架构设计及性能优化 5、负责项目 GCP 上云","bbox":{"x":16,"y":435,"width":510,"height":51}}
      ]}}
    ]}"#;

    let markdown = "# 张三\n\n现居地：广州市 · 电话：13800138000 · 年龄：33\n邮箱：example@example.com\n\n## 工作经历\n\n### 2021/4-至今 · Symbio Systems Inc.(ACME) · Java开发工程师\n\n法本信息技术股份有限公司\n\n1. 负责智能信息处理平台的设计与搭建\n2. 负责LLM项目研发与落地\n3. 负责日常疑难杂症的排查及修复\n4. 参与应用架构设计及性能优化\n5. 负责项目 GCP 上云\n";

    let units = paddleocr_to_units(ocr);
    println!("=== PaddleOCR blocks: {} ===\n", units.len());
    let spans = engine::align(markdown, &units, 0.5, 0.9);
    println!("=== aligned spans: {} / {} ===\n", spans.len(), units.len());
    let annotated = annotate::annotate(markdown, &spans);
    println!("{annotated}");
}

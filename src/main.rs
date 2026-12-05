use anchorit_rs::annotate;
use anchorit_rs::engine;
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
            max_x =
                max_x.max(bb["x"].as_f64().unwrap_or(0.0) + bb["width"].as_f64().unwrap_or(0.0));
            max_y =
                max_y.max(bb["y"].as_f64().unwrap_or(0.0) + bb["height"].as_f64().unwrap_or(0.0));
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
    // Complete PaddleOCR result (English resume), translated from the original
    // Chinese resume, preserving the block structure and bounding boxes.
    let ocr = r#"{"documents":[
      {"metadata":{"page_number":1,"blocks":[
        {"text":"Chen Xiang","bbox":{"x":58,"y":72,"width":79,"height":38}},
        {"text":"Location Guangzhou Phone 18665020931 Age 33 Email 18665020931@163.com","bbox":{"x":52,"y":120,"width":366,"height":45}},
        {"text":"Work Experience","bbox":{"x":52,"y":191,"width":120,"height":20}},
        {"text":"2021/4-Present Symbio Systems Inc HSBC Role Java Engineer","bbox":{"x":16,"y":225,"width":481,"height":17}},
        {"text":"1 Built the intelligent information processing platform 2 Led LLM project development and delivery","bbox":{"x":16,"y":275,"width":300,"height":44}},
        {"text":"4 Application architecture design and performance tuning 5 GCP cloud migration","bbox":{"x":16,"y":435,"width":510,"height":51}}
      ]}},
      {"metadata":{"page_number":2,"blocks":[
        {"text":"Project Experience","bbox":{"x":29,"y":83,"width":93,"height":23}},
        {"text":"2022/12-Present HSBC Smart Workbench Role Java Engineer","bbox":{"x":14,"y":132,"width":553,"height":89}},
        {"text":"Smart Workbench is an enterprise platform for automated information extraction from unstructured documents","bbox":{"x":14,"y":225,"width":553,"height":34}},
        {"text":"Architecture design and full lifecycle ownership as core developer","bbox":{"x":13,"y":263,"width":473,"height":13}},
        {"text":"Core module development and maintenance","bbox":{"x":13,"y":280,"width":304,"height":13}},
        {"text":"DevOps and stability with containerized operations and CI/CD","bbox":{"x":13,"y":298,"width":547,"height":13}},
        {"text":"2021/4-2022/11 HSBC Global QTrack System","bbox":{"x":13,"y":384,"width":482,"height":13}},
        {"text":"QTrack serves HSBC internal business email and IM processing with 50k messages per hour","bbox":{"x":11,"y":422,"width":556,"height":152}}
      ]}},
      {"metadata":{"page_number":3,"blocks":[
        {"text":"2017/9-2020/6 Warehouse Robot Dispatch System swarm","bbox":{"x":14,"y":86,"width":552,"height":32}},
        {"text":"Intelligent warehouse robot dispatch replacing manual operations","bbox":{"x":14,"y":126,"width":427,"height":10}},
        {"text":"Developed the workstation backend and robot communication module","bbox":{"x":14,"y":180,"width":443,"height":65}},
        {"text":"Optimized task dispatch strategy using weighted scoring across multiple conditions","bbox":{"x":14,"y":251,"width":538,"height":45}},
        {"text":"2017/2-2017/10 Intelligent Warehouse Management System","bbox":{"x":14,"y":317,"width":477,"height":15}},
        {"text":"Built SpringCloud microservices for orders outbound and inventory","bbox":{"x":14,"y":342,"width":548,"height":85}}
      ]}},
      {"metadata":{"page_number":4,"blocks":[
        {"text":"Skills","bbox":{"x":45,"y":90,"width":78,"height":21}},
        {"text":"Distributed microservices","bbox":{"x":16,"y":158,"width":144,"height":15}},
        {"text":"AI engineering and LLM application development","bbox":{"x":16,"y":179,"width":220,"height":15}},
        {"text":"Multi-language development Java Python Rust","bbox":{"x":16,"y":200,"width":250,"height":13}},
        {"text":"Docker and Kubernetes container orchestration","bbox":{"x":15,"y":218,"width":217,"height":16}},
        {"text":"Education","bbox":{"x":54,"y":403,"width":71,"height":22}},
        {"text":"2019-2023 South China Normal University Computer Science Bachelor","bbox":{"x":15,"y":438,"width":529,"height":18}},
        {"text":"Self Evaluation","bbox":{"x":32,"y":495,"width":92,"height":24}},
        {"text":"Optimistic responsible with strong learning ability and execution","bbox":{"x":16,"y":535,"width":486,"height":32}}
      ]}}
    ]}"#;

    // LLM-normalized Markdown for the same resume.
    let markdown = "# Chen Xiang\n\nLocation: Guangzhou · Phone: 18665020931 · Age: 33\nEmail: 18665020931@163.com\n\n## Work Experience\n\n### 2021/4-Present · Symbio Systems Inc. (HSBC) · Java Engineer\n1. Built the intelligent information processing platform.\n2. Led LLM project development and delivery.\n3. Application architecture design and performance tuning.\n4. GCP cloud migration.\n\n## Project Experience\n\n### 2022/12-Present · HSBC Smart Workbench\nSmart Workbench is an enterprise platform for automated information extraction from unstructured documents.\n\n### 2021/4-2022/11 · HSBC Global QTrack System\nQTrack serves HSBC internal business email and IM processing with 50k messages per hour.\n\n### 2017/9-2020/6 · Warehouse Robot Dispatch System (swarm)\nIntelligent warehouse robot dispatch replacing manual operations.\n\n### 2017/2-2017/10 · Intelligent Warehouse Management System\nBuilt SpringCloud microservices for orders, outbound and inventory.\n\n## Skills\nDistributed microservices · AI engineering and LLM application development · Multi-language development (Java, Python, Rust) · Docker and Kubernetes.\n\n## Education\n2019-2023 South China Normal University, Computer Science, Bachelor.";

    let units = paddleocr_to_units(ocr);
    println!("=== PaddleOCR blocks: {} ===\n", units.len());
    let spans = engine::align(markdown, &units, 0.5, 0.9);
    println!("=== aligned spans: {} / {} ===\n", spans.len(), units.len());
    let annotated = annotate::annotate(markdown, &spans);
    println!("{annotated}");
}

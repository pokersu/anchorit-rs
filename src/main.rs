use anchorit_rs::annotate;
use anchorit_rs::backend::spreadsheet;
use anchorit_rs::backend::time_series;
use anchorit_rs::engine;
use anchorit_rs::resolve;

fn main() {
    // Whisper-style STT JSON: timestamped transcript segments.
    let whisper_json = r#"{
        "segments": [
            {"text": "welcome everyone to the quarterly review", "start": 0.0, "end": 3.2},
            {"text": "we shipped the new dashboard last week", "start": 3.2, "end": 6.5},
            {"text": "next quarter we focus on mobile", "start": 6.5, "end": 9.0}
        ]
    }"#;

    // The LLM normalized the transcript: punctuation added, wording kept.
    let derived = "Welcome, everyone, to the quarterly review. We shipped the new dashboard last week. Next quarter, we focus on mobile.";

    let units = time_series::from_whisper(whisper_json).expect("parse whisper json");

    // Align source units onto the derived text, then inject data-location spans.
    let spans = engine::align(derived, &units, 0.5, 0.9);
    let annotated = annotate::annotate(derived, &spans);
    println!("=== time-anchored text ===\n{annotated}\n");

    println!("=== aligned spans ===");
    for s in &spans {
        println!(
            "  [{:?}] {} -> {}",
            s.unit.location,
            &derived[s.start..s.end],
            s.unit.text
        );
    }
    println!();

    println!("=== resolve quotes ===");
    for quote in [
        "the new dashboard last week",
        "focus on mobile",
        "quarterly review",
    ] {
        let res = resolve::resolve(&annotated, &[quote]);
        let locs = res.get(quote).cloned().unwrap_or_default();
        println!("  \"{quote}\" -> {:?}", locs);
    }

    // Demonstrate a non-temporal backend too.
    let cells_json = r#"[
        {"sheet": "S", "row": 0, "col": 0, "text": "revenue"},
        {"sheet": "S", "row": 1, "col": 0, "text": "q3 revenue grew"}
    ]"#;
    let cells = spreadsheet::from_cells(cells_json).expect("parse cells");
    let md = "Revenue\n\nQ3 revenue grew.";
    let cell_anchored = annotate::annotate(md, &engine::align(md, &cells, 0.5, 0.9));
    println!("\n=== spreadsheet demo ===\n{cell_anchored}");
}

use anchorit_rs::annotate;
use anchorit_rs::engine;
use anchorit_rs::model::{Location, TextUnit};
use anchorit_rs::resolve;

fn main() {
    // Core-only demo: no backend involved — construct TextUnits directly.
    let units = vec![
        TextUnit::new(
            "welcome everyone to the quarterly review",
            Location::Time {
                start_ms: 0,
                end_ms: 3200,
            },
            0,
        ),
        TextUnit::new(
            "we shipped the new dashboard last week",
            Location::Time {
                start_ms: 3200,
                end_ms: 6500,
            },
            1,
        ),
        TextUnit::new(
            "next quarter we focus on mobile",
            Location::Time {
                start_ms: 6500,
                end_ms: 9000,
            },
            2,
        ),
    ];

    let markdown = "Welcome, everyone, to the quarterly review. We shipped the new dashboard last week. Next quarter, we focus on mobile.";

    let spans = engine::align(markdown, &units, 0.5, 0.9);
    let annotated = annotate::annotate(markdown, &spans);
    println!("=== time-anchored text ===\n{annotated}\n");

    println!("=== resolve quotes ===");
    for quote in [
        "the new dashboard last week",
        "focus on mobile",
        "quarterly review",
    ] {
        let res = resolve::resolve(&annotated, &[quote]);
        println!(
            "  \"{quote}\" -> {:?}",
            res.get(quote).cloned().unwrap_or_default()
        );
    }
}

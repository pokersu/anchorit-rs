//! Spreadsheet backend: cell records -> `TextUnit` with `Cell` locations.

use serde_json::Value;

use crate::model::{Location, TextUnit};

/// Cell records: `[{"sheet","row","col","text",("endRow","endCol")}]`, 0-indexed.
pub fn from_cells(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    let root: Value = serde_json::from_str(json)?;
    #[derive(Clone)]
    struct Cell {
        sheet: String,
        row: i32,
        col: i32,
        end_row: i32,
        end_col: i32,
        text: String,
    }
    let mut cells = Vec::new();
    if let Some(items) = root.as_array() {
        for item in items {
            let text = item.get("text").and_then(|t| t.as_str()).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let sheet = item.get("sheet").and_then(|s| s.as_str()).unwrap_or("Sheet1").to_string();
            let row = item.get("row").and_then(|r| r.as_i64()).unwrap_or(0) as i32;
            let col = item.get("col").and_then(|c| c.as_i64()).unwrap_or(0) as i32;
            let end_row = item.get("endRow").and_then(|r| r.as_i64()).map(|v| v as i32).unwrap_or(row + 1);
            let end_col = item.get("endCol").and_then(|c| c.as_i64()).map(|v| v as i32).unwrap_or(col + 1);
            cells.push(Cell { sheet, row, col, end_row, end_col, text: text.to_string() });
        }
    }
    cells.sort_by(|a, b| {
        a.sheet.cmp(&b.sheet).then(a.row.cmp(&b.row)).then(a.col.cmp(&b.col))
    });
    let mut units = Vec::new();
    for (i, c) in cells.iter().enumerate() {
        units.push(TextUnit::new(
            c.text.clone(),
            Location::Cell {
                sheet: c.sheet.clone(),
                row: c.row,
                col: c.col,
                end_row: c.end_row,
                end_col: c.end_col,
            },
            i as i32,
        ));
    }
    Ok(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_row_then_col() {
        let units = from_cells(
            r#"[{"sheet":"S","row":1,"col":0,"text":"b1"},{"sheet":"S","row":0,"col":1,"text":"a2"},{"sheet":"S","row":0,"col":0,"text":"a1"}]"#,
        )
        .unwrap();
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].text, "a1");
        assert_eq!(units[1].text, "a2");
        assert_eq!(units[2].text, "b1");
    }
}

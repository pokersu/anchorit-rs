//! Core data model: generalized Location, TextUnit, and anchorite-compatible types.

/// A half-open `[start, end)` byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Span { start, end }
    }

    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// A generalized position in a source, covering five structural dimensions.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// Time range (audio/video/subtitles), milliseconds.
    Time { start_ms: i64, end_ms: i64 },
    /// Visual bounding box (PDF/TIFF/image OCR), 0-1000 normalized.
    BBox {
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
    },
    /// Spreadsheet cell / range, 0-indexed half-open rows/cols.
    Cell {
        sheet: String,
        row: i32,
        col: i32,
        end_row: i32,
        end_col: i32,
    },
    /// Tree-structure node path (CSS selector / XPath).
    Selector(String),
    /// Plain-text character offset range.
    Offset { start: usize, end: usize },
}

impl Location {
    pub fn kind(&self) -> &'static str {
        match self {
            Location::Time { .. } => "time",
            Location::BBox { .. } => "bbox",
            Location::Cell { .. } => "cell",
            Location::Selector(_) => "selector",
            Location::Offset { .. } => "offset",
        }
    }
}

/// FFI wire format for `Location`: internally tagged with `kind` (snake_case),
/// using the field names the Java/FFI callers already expect (`selector`,
/// `offset_start`/`offset_end`). Defined once here so `ffi.rs` can flatten
/// `Location` into unit structs instead of duplicating every variant.
#[cfg(feature = "ffi")]
mod ffi_serde {
    use serde::de::Error as DeError;
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    use super::Location;

    impl Serialize for Location {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let len = match self {
                Location::Time { .. } => 3,
                Location::BBox { .. } => 6,
                Location::Cell { .. } => 7,
                Location::Selector(_) => 2,
                Location::Offset { .. } => 3,
            };
            let mut map = serializer.serialize_map(Some(len))?;
            match self {
                Location::Time { start_ms, end_ms } => {
                    map.serialize_entry("kind", "time")?;
                    map.serialize_entry("start_ms", start_ms)?;
                    map.serialize_entry("end_ms", end_ms)?;
                }
                Location::BBox { top, left, bottom, right } => {
                    map.serialize_entry("kind", "bbox")?;
                    map.serialize_entry("top", top)?;
                    map.serialize_entry("left", left)?;
                    map.serialize_entry("bottom", bottom)?;
                    map.serialize_entry("right", right)?;
                }
                Location::Cell { sheet, row, col, end_row, end_col } => {
                    map.serialize_entry("kind", "cell")?;
                    map.serialize_entry("sheet", sheet)?;
                    map.serialize_entry("row", row)?;
                    map.serialize_entry("col", col)?;
                    map.serialize_entry("end_row", end_row)?;
                    map.serialize_entry("end_col", end_col)?;
                }
                Location::Selector(selector) => {
                    map.serialize_entry("kind", "selector")?;
                    map.serialize_entry("selector", selector)?;
                }
                Location::Offset { start, end } => {
                    map.serialize_entry("kind", "offset")?;
                    map.serialize_entry("offset_start", start)?;
                    map.serialize_entry("offset_end", end)?;
                }
            }
            map.end()
        }
    }

    impl<'de> Deserialize<'de> for Location {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let value = Value::deserialize(deserializer)?;
            let obj = value
                .as_object()
                .ok_or_else(|| D::Error::custom("location must be a JSON object"))?;
            let kind = obj
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| D::Error::custom("location is missing string field `kind`"))?;

            let field = |name: &str| -> Result<&Value, D::Error> {
                obj.get(name).ok_or_else(|| {
                    D::Error::custom(format!("location `{kind}` is missing field `{name}`"))
                })
            };
            let i64_of = |name: &str| -> Result<i64, D::Error> {
                field(name)?.as_i64().ok_or_else(|| {
                    D::Error::custom(format!("location field `{name}` must be an integer"))
                })
            };
            let i32_of = |name: &str| -> Result<i32, D::Error> {
                let v = i64_of(name)?;
                i32::try_from(v).map_err(|_| {
                    D::Error::custom(format!("location field `{name}` out of i32 range"))
                })
            };
            let usize_of = |name: &str| -> Result<usize, D::Error> {
                let v = i64_of(name)?;
                usize::try_from(v).map_err(|_| {
                    D::Error::custom(format!("location field `{name}` out of range"))
                })
            };
            let str_of = |name: &str| -> Result<String, D::Error> {
                field(name)?.as_str().map(str::to_owned).ok_or_else(|| {
                    D::Error::custom(format!("location field `{name}` must be a string"))
                })
            };

            match kind {
                "time" => Ok(Location::Time {
                    start_ms: i64_of("start_ms")?,
                    end_ms: i64_of("end_ms")?,
                }),
                "bbox" => Ok(Location::BBox {
                    top: i32_of("top")?,
                    left: i32_of("left")?,
                    bottom: i32_of("bottom")?,
                    right: i32_of("right")?,
                }),
                "cell" => Ok(Location::Cell {
                    sheet: str_of("sheet")?,
                    row: i32_of("row")?,
                    col: i32_of("col")?,
                    end_row: i32_of("end_row")?,
                    end_col: i32_of("end_col")?,
                }),
                "selector" => Ok(Location::Selector(str_of("selector")?)),
                "offset" => Ok(Location::Offset {
                    start: usize_of("offset_start")?,
                    end: usize_of("offset_end")?,
                }),
                other => Err(D::Error::custom(format!("unknown location kind: {other}"))),
            }
        }
    }
}

/// A text fragment from a source, paired with its location and reading order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextUnit {
    pub text: String,
    pub location: Location,
    pub source_index: i32,
}

impl TextUnit {
    pub fn new(text: impl Into<String>, location: Location, source_index: i32) -> Self {
        TextUnit {
            text: text.into(),
            location,
            source_index,
        }
    }
}

/// A source unit aligned to a character range in the derived text.
#[derive(Debug, Clone, PartialEq)]
pub struct AlignedSpan {
    pub unit: TextUnit,
    pub start: usize,
    pub end: usize,
    pub score: i32,
    pub coverage: f64,
}

/// anchorite-compatible `Anchor`: text + page + bounding boxes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub text: String,
    pub page: i32,
    pub boxes: Vec<Location>,
}

/// anchorite-compatible `SpanAnchor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanAnchor {
    pub span: Span,
    pub page: i32,
    pub box_: Location,
}

/// anchorite-compatible `StrippedMarkdown`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrippedMarkdown {
    pub plain_text: String,
    pub validation_map: Vec<ValidationSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationSpan {
    pub start: usize,
    pub end: usize,
    pub location: Location,
}

/// anchorite-compatible `MarkdownSegment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownSegment {
    pub text: String,
    pub page: Option<i32>,
    pub md_start: usize,
    pub md_end: usize,
}

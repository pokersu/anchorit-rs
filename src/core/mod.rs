//! 算法核心层：归一化、序列编码、对齐。
//!
//! 这是两条业务线（定位 `locate` / 全文对齐 `engine`）共享的底层算法原语，
//! 无业务语义，可独立复用：
//!
//! - `alignment`：Smith-Waterman / Gotoh 对齐引擎（最底层）。
//! - `normalize`：文本归一化（NFKD、小写、标点折叠、source_map）。
//! - `sequence`：归一化文本 → 可对齐序列（ASCII 字节 / Unicode 码点）。

pub mod alignment;
pub mod normalize;
pub mod sequence;

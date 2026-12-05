# 支持所有语言（Unicode）的方案

## 1. 现状与问题

当前归一化（`normalize.rs` 的 `nfkd_alnum`）只保留 ASCII 字母数字 `[a-z0-9]`，其他字符（CJK 中文、日文假名、西里尔、阿拉伯文等）在 NFKD 分解后被**丢弃**，归一化结果为空串，`align` 直接跳过。

根因是两层设计假设，都来自 seq-smith 原版：

1. **归一化字母表固定**：`ALIGN_ALPHABET_STRICT = "a-z0-9 "`（36 字符）
2. **1 字节编码**：`encode(char) -> byte` 把字符映射到字母表索引，score matrix 是 36×36 稠密矩阵

## 2. 目标

归一化后保留所有语言的"有对齐价值的字符"（Unicode 字母 + 数字），使中文简历、日文、阿拉伯文等文本也能与 LLM 生成的 Markdown 对齐。

## 3. 方案 A：规则打分（推荐，最小改动）

**放弃稠密字母表，改用 Unicode code point + 规则打分。**

### 归一化（`normalize.rs`）

`nfkd_alnum` 的过滤条件从"ASCII 字母数字"改为"Unicode 字母或数字"：

```rust
// 旧：lower.is_ascii_alphanumeric()
// 新：
d.is_alphabetic() || d.is_numeric()
```

保留 NFKD 分解、combining-mark 零宽度、空格折叠等其余逻辑不变。`ALIGN_ALPHABET` 常量、`encode`/`decode`/`score_matrix` 不再需要。

### 对齐序列类型（`alignment.rs`）

`&[u8]` → `&[u32]`（Unicode code point），波及：

- `align` / `traceback` / `compute_stats` 的 `sa`/`sb` 类型
- `match_score` 退化为 `if sa[col] == sb[row] { match } else { mismatch }`（不再查矩阵）
- `top_k` / `kmer` 的 `process_diagonal`/`process_span` 同理

### kmer 滚动哈希

`(rolling << 8) | byte` → `(rolling << 32) | cp`，`u64` → `u128`，`kmer_size` 上限从 8 降到 4。

### 优点 / 缺点

- ✅ 改动最小（约 300 行），语义清晰
- ✅ 英文 golden test 应保持通过（code point 相等语义与 byte 相等一致）
- ❌ 失去 ambiguous 软匹配矩阵（当前未用到）
- ❌ 内存 4 倍、kmer 上限降为 4

## 4. 方案 B：动态字母表 + 稀疏矩阵（保留模糊匹配）

归一化时**动态构建字母表**（首次遇到的 Unicode 字符分配 u16 索引），score matrix 用稀疏 `HashMap<(u16,u16),i32>`。

- ✅ 保留 ambiguous 软匹配能力，`encode`/`decode` 语义不变
- ❌ 改动更大（约 500 行），字母表构建状态需在线程间共享（OnceLock/全局），kmer 仍受 u16 影响
- 适合"未来需要繁简体/全角半角/形近字软匹配"的场景

## 5. 改动清单（方案 A）

| 文件 | 改动 |
|---|---|
| `normalize.rs` | `nfkd_alnum` 过滤条件；删除 `ALIGN_ALPHABET`/`encode`/`score_matrix` 依赖 |
| `alignment.rs` | `u8`→`u32`；`match_score` 改规则；`make_score_matrix` 可保留（兼容）或标记废弃 |
| `engine.rs` | 传 `&[u32]` 序列（`NormalizedText.bytes` → `Vec<u32>`） |
| `ffi.rs` | 无改动（输入仍是 JSON 字符串） |
| 测试 | 英文 golden 保持不变；新增中文/日文/阿拉伯文对齐测试 |

## 6. 验证

1. 英文 golden test（14 个对照 seq-smith）必须全过 → 证明无回归
2. 新增多语言测试：中文 `"陈翔"` 对齐、日文、阿拉伯文，断言 span 正确
3. PaddleOCR 中文简历端到端：OCR block → align → 带 bbox 的 Markdown

## 7. 推荐路线

1. **先改 Rust 版方案 A**（改动最小、迭代快），英文 golden 全过
2. 用中文简历验证端到端
3. 同步 Java 版（`SeqSmith`/`TextNormalizer` 同样改 `byte`→`int` + 规则打分）
4. 若将来需要软匹配，再升级方案 B

---

**关键决策点**：方案 A 与方案 B 的差异只在"是否保留 score matrix 的软匹配能力"。当前项目没有用 ambiguous，方案 A 足够；方案 A 的规则打分本质就是"方案 B 稀疏矩阵的特例"（相同 +1、不同 -1），后续升级不冲突。

## 8. 实现状态（已完成）

双路径方案已落地（Rust 版），英文路径保持 1:1 无回归：

- **`normalize.rs`**：`nfkd_alnum` 保留 Unicode 字母数字（`is_alphanumeric()`），`NormalizedText` 改为存 `Vec<char>` + `is_ascii_only()`。
- **`alignment.rs`**：新增泛型 Gotoh 核心 `align_generic<T>`（`T=u8` 查稠密矩阵 / `T=u32` 规则打分 `相同=+1、不同=-1`），及 `local/global/local_global/top_k_ungapped` 的 `_unicode` 入口和带 mask 哨兵的 `local_align_unicode_masked`。
- **`engine.rs`**：`DocumentFragment`/`AnchorFragment` 改存 `Vec<char>`，`align_local_global`/`align_top_k` 按"两侧都 ASCII→byte 矩阵，否则→u32 规则"分叉。
- **`resolve.rs`**：`RSeq` 抽象（Ascii/Vec<u8> vs Unicode/Vec<u32>）封装 mask 逻辑，quote 解析同样双路径。
- **验证**：60 测试（核心）与 71 测试（`--features backend`）全绿；新增 CJK 对齐/quote 测试；`examples/cjk_demo.rs` 中文简历 7 块对齐 4 块（未对齐项为措辞差异，非 Unicode 问题）。

**待办**：Java 版（`anchorit-java` 的 `SeqSmith`/`TextNormalizer`）同步同样的 `byte`→`int` 规则打分 + 双路径。

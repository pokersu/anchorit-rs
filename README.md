# anchorit-rs

> **一句话**：这个库能把「LLM 改写/提取出来的文字」定位回「原始文档里的具体坐标」，
> 让你在 PDF、图片、音视频、表格上**高亮** LLM 说的那句话原本在哪。

---

## 目录

- [一、先用大白话搞懂它是干嘛的](#一先用大白话搞懂它是干嘛的)
- [二、一个完整例子（输入是什么、输出是什么）](#二一个完整例子输入是什么输出是什么)
- [三、核心名词表（不懂的词先查这里）](#三核心名词表不懂的词先查这里)
- [四、代码地图（想找某段逻辑去哪看）](#四代码地图想找某段逻辑去哪看)
- [五、数据是怎么流动的](#五数据是怎么流动的)
- [六、算法原理（深入版）](#六算法原理深入版)
- [七、从零开始跑起来](#七从零开始跑起来)
- [八、API 速查表](#八api-速查表)
- [九、目录结构](#九目录结构)
- [十、扩展点与扩展性](#十扩展点与扩展性)
- [十一、三个核心功能的工作机制](#十一三个核心功能的工作机制)
- [十二、完整调用链（从入口到底层）](#十二完整调用链从入口到底层)

---

## 一、先用大白话搞懂它是干嘛的

### 问题背景

想象你要处理一份扫描的 PDF（比如一份合同、一张简历）：

1. **OCR**（光学字符识别）把图片里的文字抠出来，顺便告诉你每个字/每行在页面上的
   **坐标**（`bbox`，包围盒，就是"这段文字在页面的哪个矩形区域"）。
2. 你把文字喂给 **LLM**（大语言模型），让它整理、提取、改写——比如从简历里提取
   "姓名、电话、工作经历"。
3. 现在你想在 UI 上**高亮** LLM 提取出的"电话"在 PDF 里的位置。

**问题来了**：LLM 经常改写文字（`Java开发工程师` 被写成 `Java Engineer`、删掉标点、
合并句子）。文字一变，OCR 给你的坐标就对不上了——你没法直接查"这个改写后的词原来
在哪"。

**这个库解决的就是这件事**：它靠「文本对齐」的算法，把 LLM 产出的文字**重新找回到
原始文档的坐标**上。

### 一个类比

把原始文档想成一本**带页码的书**：

- OCR = 给书里每个词都标了页码（精确到行、列）。
- LLM = 把书**重新抄写/改写**成了一份新稿子（改措辞、删废话、合并段落）。
- 这个库 = 一个"校对员"，它拿着 LLM 的新稿子，找出新稿子里每一句**原本对应原书的
  哪一页哪一行**。

有了这个对应关系，UI 才能把新稿子上的话，高亮回原书的对应位置。

---

## 二、一个完整例子（输入是什么、输出是什么）

这是最直观的理解方式。假设一份简历 OCR 后得到这些「文本块 + 坐标」：

```json
[
  {"text": "张三",              "bbox": {"x":58, "y":72,  "width":79,  "height":38}},
  {"text": "现居地：广州市 电话：13800138000", "bbox": {"x":52, "y":120, "width":366, "height":45}}
]
```

LLM 从这份简历里提取出了字段，其中一个是：

```json
{"value": "13800138000", "context": "现居地：广州市 电话：13800138000"}
```

- `value`：LLM 认为的「电话」这个字段的值
- `context`：LLM 引用的一句原文（用来消歧，因为文档里可能有很多重复的词）

**这个库做的事**：拿着 `context` 去上面那些文本块里「对齐」，找到匹配的那一块，
把它的坐标返回：

```json
{"top":120, "left":52, "bottom":165, "right":418, "score":3,
 "text": "现居地：广州市 电话：13800138000"}
```

于是 UI 就可以在 PDF 的 `(52,120)` 到 `(418,165)` 这个矩形上画高亮框。

**关键点**：LLM 只负责输出文字，坐标是这个库用**确定性的对齐算法**算出来的——
不是让 LLM 猜坐标（LLM 猜坐标会出错、会幻觉）。

---

## 三、核心名词表（不懂的词先查这里）

| 名词 | 大白话解释 | 代码位置 |
|---|---|---|
| **OCR** | 光学字符识别：从图片/PDF 里提取文字 + 位置 | 本项目不做 OCR，只处理 OCR 的结果 |
| **bbox** | bounding box 包围盒：文字在页面上的矩形坐标 `(x, y, width, height)` 或 `(top, left, bottom, right)` | `src/model.rs` 的 `Location::BBox` |
| **Location** | 泛化的「位置」：不一定是像素框，还可能是时间戳、单元格、树节点、字符偏移 | `src/model.rs:26` |
| **TextUnit** | 一段文本 + 它的位置 + 阅读顺序，是「源数据」的最小单位 | `src/model.rs:64` |
| **归一化 (normalize)** | 把文字「洗干净」再比较：去掉标点、统一大小写、全角转半角，让 `USD:1,234` 和 `usd 1 234` 能对上 | `src/normalize.rs` |
| **对齐 (align)** | 找出「两段文字哪里对应」的算法 | `src/alignment.rs` |
| **anchor / 锚点** | 带坐标的文本块，被「锚」到目标文本上的意思 | `src/model.rs` 的 `Anchor` |
| **Smith-Waterman** | 一种经典的「局部对齐」算法，能在长文本里找短片段的最佳匹配 | `src/alignment.rs` 的 `align_generic` |
| **Gotoh** | Smith-Waterman 的改进版，能更精细地处理「缺几个字」的情况 | 同上 |
| **双路径** | 纯英文走一条快速路，含中文等走另一条路，保证都能对齐 | `src/alignment.rs` 的 `*_unicode` 函数 |

---

## 四、代码地图（想找某段逻辑去哪看）

> 行号是「约数」，代码改动后可能漂移；**函数名是稳定的**，用编辑器搜函数名最可靠。

### 4.1 源文件总览（每个文件一句话）

| 文件 | 干什么的 | 何时改它 |
|---|---|---|
| `src/model.rs` | 数据模型：`Location`、`TextUnit`、`Span`、`Anchor` | 想加一种新的「位置」类型 |
| `src/normalize.rs` | 文本归一化 | 想让某些字符比较时被忽略/保留 |
| `src/alignment.rs` | 对齐算法内核（最核心） | 想改对齐的打分、gap、策略 |
| `src/engine.rs` | 迭代对齐：把 OCR 块锚到整篇 markdown | 想改全文对齐流程 |
| `src/annotate.rs` | 坐标注入/移除：在 markdown 里插入 `<span data-location>` | 想改输出格式 |
| `src/resolve.rs` | 引用解析：验证/定位一段 quote | 想做「LLM 幻觉检测」 |
| `src/range_ops.rs` | 区间运算（合并、相减、求交） | 一般不用动 |
| `src/markdown.rs` | markdown 工具（分片、页标记） | 想改文档切分方式 |
| `src/ffi.rs` | C ABI 导出：给 Java 等语言调用 | 想加/改对外接口 |
| `src/backend/` | 5 种数据格式的解析器（OCR/音视频/表格/树/纯文本） | 想支持新的源数据格式 |

### 4.2 核心功能 → 精确位置

**① 「对齐」到底在哪实现？**

- 所有对齐策略的入口：`src/alignment.rs`
  - `local_align`（第 168 行附近）—— 局部对齐，最常用
  - `global_align`、`local_global_align`、`overlap_align` —— 另三种策略
- 真正的算法核心（DP 递推）：`align_generic<T>`（第 982 行附近）—— 泛型版，
  同时服务「英文 byte 路径」和「Unicode 路径」
- 回溯（把分数矩阵翻译成"哪里匹配、哪里缺字"）：`traceback`（第 459 行附近）
- 打分统计：`compute_stats` / `compute_stats_generic`

**② 「归一化」在哪？**

- `src/normalize.rs`
  - `nfkd_alnum`（第 77 行）—— 单个字符的 NFKD 分解 + 过滤
  - `strict`（第 115 行）—— 整段文本归一化（标点折成空格）
  - `loose`（第 161 行）—— 标点直接丢弃
  - `trim`（第 199 行）—— 去掉首尾空格

**③ 「全文对齐」（把整篇 OCR 锚到 markdown）在哪？**

- `src/engine.rs`
  - `align_core`（第 467 行）—— 总入口，迭代循环
  - `compute_candidate_alignments`（第 208 行）—— 算每个块的候选匹配
  - `assign_high_confidence_spans`（第 244 行）—— 第一轮高置信度筛选
  - `assign_spans`（第 338 行）—— 具体分配 + 顺序一致性
  - `process_iteration`（第 411 行）—— 单轮迭代

**④ 「对外接口」（给 Java 调）在哪？**

- `src/ffi.rs`，4 个 `pub extern "C" fn`：
  - `ancorit_annotate`（第 125 行）—— 全文对齐 + 坐标注入
  - `ancorit_locate`（第 326 行）—— 单个 context/value 定位
  - `ancorit_locate_many`（第 368 行）—— 批量定位
  - `ancorit_free`（第 142 行）—— 释放内存

**⑤ 「数据模型」（Location 长什么样）在哪？**

- `src/model.rs`
  - `Location` 枚举（第 26 行）—— 5 种位置类型
  - `TextUnit`（第 64 行）—— 文本 + 位置
  - `Anchor`（第 82 行）—— 带多个 bbox 的锚点

**⑥ 「引用解析」（验证 LLM 说的对不对）在哪？**

- `src/resolve.rs`
  - `is_quote_grounded`（第 223 行）—— 某句引用是否真的在原文里（幻觉检测）
  - `locate_quote_span`（第 263 行）—— 引用在原文的哪段
  - `resolve_quote`（第 311 行）—— 引用对应哪些 bbox

---

## 五、数据是怎么流动的

以「LLM 提取字段 → 定位 bbox」为例，追踪一次完整调用：

```
① 源数据准备（上层/调用方）
   OCR JSON ──解析──▶ Vec<TextUnit>（每个含 text + bbox）
                        │
② 进入 FFI（src/ffi.rs: ancorit_locate）
   解析 units JSON ──▶ Vec<TextUnit>
                        │
③ 预归一化（prepare_units）
   每个 unit 的 text ──normalize──▶ Vec<u32>（code point 序列，缓存复用）
                        │
④ 定位（locate_one）
   对每个 unit：
     context 归一化 ──▶ local_align(unit.cps, context.cps)  ← Smith-Waterman
        ├─ 分数不够 → 跳过这个 unit
        └─ 分数够   → 记录这个 unit 的 Location + score
                        │
⑤ 排序 + 过滤
   按 score 降序；保留「完整匹配」或最佳
                        │
⑥ 序列化返回
   Vec<LocatedUnit> ──serde_json──▶ JSON 字符串 ──CString──▶ 返回给 Java
```

**核心就三步**：归一化 → 对齐 → 拿匹配到的 Location。中间的 `Location` 是什么类型
（bbox/时间/单元格）对齐算法完全不关心，它只看文本。

---

## 六、算法原理（深入版）

> 本章假定读者没学过序列比对，从「问题是什么」讲到「每一行代码在算什么」。
> 所有公式都能在 `src/alignment.rs` 的 `align_generic`、`compute_cell`、
> `update_gaps`、`traceback` 里对号入座。

### 6.1 归一化：字符级的「清洗」到底做了什么

目标：让「表面不同、本质相同的文字」在比较前变成同一个样子。核心在
`src/normalize.rs` 的 `nfkd_alnum`，对**每个字符**做：

```
字符 c ──NFKD 分解──▶ 若干个「基础字符 + 组合符」
                       │
                       ├─ 是字母/数字 → 转小写，保留
                       ├─ 是组合符    → 丢弃（零宽）
                       └─ 其他标点    → strict 折成一个空格 / loose 丢弃
```

**为什么是 NFKD 而不是别的？** Unicode 规范化有几种形式，区别在「把多少视觉差异抹掉」：

| 形式 | 作用 | 例子 |
|---|---|---|
| NFC | 组合成最短形式 | `e + ́` → `é` |
| NFD | 完全拆开 | `é` → `e + ́` |
| **NFKD** | 拆开 + **兼容性**折叠 | `ﬁ`→`f+i`、`Ａ`→`A`、`²`→`2`、`ｶ`→`カ` |

只有 NFKD 会把「连字、全角、上标、假名变体」这些**视觉等价但编码不同**的字符统一
成 ASCII 基础字符——这正是 OCR/LLM 文本里最常见的差异来源。

**字符级演算例子**（`nfkd_alnum` 的逐字符结果）：

```
'Ａ' (全角A)  → NFKD → 'A'          → 小写 'a'       → 保留
'ﬁ' (连字)    → NFKD → 'f' 'i'       → 'f' 'i'        → 保留
'²' (上标2)   → NFKD → '2'          → '2'            → 保留
'é' (预组合)  → NFKD → 'e' + '◌́'    → 'e'（◌́ 是组合符，丢弃）
'陈' (中文)   → NFKD → '陈'（无分解）→ '陈'           → 保留
':'           → NFKD → ':'          → 非字母数字      → strict 折空格
```

**两个刻意的设计决定**：

1. **用 `to_ascii_lowercase` 而不是 `to_lowercase`**：`to_lowercase` 会把 `İ` 变成
   两个字符 `i̇`，引入一对多映射；`to_ascii_lowercase` 只影响 `A-Z`，一对一，简单可靠。
2. **组合符按「零宽」丢弃**：`é` 拆成 `e + ◌́` 后，那个上撇本身不是独立字符，若不当
   零宽处理会被误当成「一个空格」（strict 模式），导致 `café` 和 `cafe` 对不上。
   `is_mark()` 判断（`unicode_categories` crate 提供）就是为此。

---

### 6.2 对齐内核：Smith-Waterman / Gotoh

这是整个库的心脏，在 `src/alignment.rs` 的 `align_generic<T>`（约第 982 行）。

#### 6.2.1 问题定义

给两个序列 `sa`（目标/参考）和 `sb`（查询），找它们的「最佳对应关系」，允许：

- 字符**对上**（匹配或替换）
- 字符**跳过**（gap，即其中一个序列缺了字符）

每个操作有分数，目标是**总分最大**。

#### 6.2.2 打分模型

```
匹配：相同字符    +1
替换：不同字符    -1
gap： 缺字符      -2（开启），每多缺一个再 -2（延伸）
```

#### 6.2.3 三状态递推（Gotoh 的标准形式）

设 `sa` 长 `n`（用列 `i` 走），`sb` 长 `m`（用行 `j` 走）。三个状态：

```
H(i,j) = max(
    H(i-1,j-1) + s(saᵢ, sbⱼ),     ① 匹配/替换：两个字符对上
    E(i,j),                        ② A 里缺字符（gap in A → 消耗 B）
    F(i,j),                        ③ B 里缺字符（gap in B → 消耗 A）
)

E(i,j) = max(
    H(i,j-1) + go,                 新开 gap（连续缺字的第一笔，罚得重）
    E(i,j-1) + ge,                 延伸 gap（连缺的后续，罚得轻）
)

F(i,j) = max(
    H(i-1,j) + go,                 新开 gap
    F(i-1,j) + ge,                 延伸
)
```

**affine gap 的意义**：连续缺 10 个字符罚 `go + 9·ge = -2 + 9·(-2) = -20`；而分开缺
10 次罚 `10·go = -20`。当 `ge` 比 `go` 轻时，算法会「倾向把缺口连成一片」——这符合
真实文本的删除/插入规律（一整段被删掉，而不是零散缺字）。

#### 6.2.4 本项目的实现：三个状态压成两个滚动数组

`align_generic` 不显式存 `E`/`F` 两张表，而是用两个「gap 分数 + 位置」数组等价实现
（见 `compute_cell` 约第 407 行、`update_gaps` 约第 420 行）：

```
vgap_score / vgap_pos   沿行方向（B/query）的 gap 最佳值  → 对应 GapA
hgap_score / hgap_pos   沿列方向（A/reference）的 gap     → 对应 GapB
```

`compute_cell` 对每个格子做三路取最大：

```
score = H(i-1,j-1) + s(...)            ← 先算「匹配」
if score < vgap_score: score = vgap; dir = -(len)   ← 走「A 缺」更好
if score < hgap_score[row]: score = hgap; dir = +(len) ← 走「B 缺」更好
if clip && score < 0: score = 0; dir = STOP          ← 仅 local 模式归零
```

`dir` 是回溯用的「方向指针」：`0`=匹配，`正数`=B 缺（GapB 长度），`负数`=A 缺（GapA
长度），`i32::MIN`=停止。

#### 6.2.5 一个完整演算（global 模式，`ACGT` vs `AGT`）

取 `gap_open = -2, gap_extend = -2`，`match = +1, mismatch = -1`。

初始化（global 模式，`global_b = true`）：第一行按「连续 gap」累加：

```
prev[0..2] = [-2, -4, -6]        ← sb 的前 j 个字符都「缺」的代价
hgap_score  = [-4, -6, -8]       ← 再叠加一次 gap_open
```

逐列填充（只列关键格子）：

```
列 0（sa='A'）:
  (0,0): 'A' 对 'A' → 1                    ← dir = 0（匹配）
  (0,1): 'A' 对 'G' → 替换 -1，但走 GapA（A 缺）更优 → 最终 dir = -1
  (0,2): 同理，走 GapA → dir = -1

列 1（sa='C'）:
  (1,0): 最优是「C 相对 B 缺」→ 走 GapB → dir = +1
  ...

列 3（sa='T'）:
  (3,2): 'T' 对 'T' → 匹配，最终分 = 1
```

从右下角 `(3,2)` 回溯（`traceback`，约第 459 行）：

```
dir(3,2)=0（匹配）→ 吃掉 sa='T', sb='T'
dir(2,1)=0（匹配）→ 吃掉 sa='G', sb='G'
dir(1,0)=+1（GapB len 1）→ 只吃掉 sa='C'（B 里没有 C）
dir(0,0)=0（匹配）→ 吃掉 sa='A', sb='A'
```

回溯出的 fragments（与单元测试 `global_gap_fragment` 一致）：

```
Match(0,0,1)    A 对 A
BGap(1,1,1)     C（只在 A，B 缺）
Match(2,1,2)    GT 对 GT
总分 = 1 - 2 + 2 = 1
```

#### 6.2.6 四种模式：差别只在边界条件

「找最佳对应」这个骨架是同一个，四种模式只改四处边界（见 `align_generic` 里
`mode` 分支）：

| | local | global | local_global | overlap |
|---|---|---|---|---|
| 第一行/列初始化 | 全 0 | 连续 gap 累加 | 行累加、列 0 | 行 0、列累加 |
| 负分处理 | **归零**（clip） | 保留 | 保留 | 保留 |
| 最佳分追踪 | 全局最大格 | 右下角 | 每列末行 | 末列各行 |
| 语义 | 两端自由 | 两端强制 | 查询端强制 | 首尾重叠 |

**local 归零的直觉**：Smith-Waterman 允许「从任意位置开始匹配」，所以一旦累计分变
负，就说明「前面的对不上，从这里重新开始」——这就是它能从 `"xxHELLOyy"` 里精确捞出
`"HELLO"` 的原因。

#### 6.2.7 复杂度与空间优化

- 时间：`O(n × m)`——填满 `n` 列 × `m` 行的格子。
- 空间：`O(m)`——只保留「当前列 + 上一列」两个数组（`prev`/`curr`），不存整张表。
  代价是回溯要靠 `dir`（`O(n × m)` 的方向矩阵）——这是「时间换空间」的取舍，方向矩阵
  只存 `i32`，比存分数表省不了多少，但换来了 `dir` 可以直接驱动回溯。

---

### 6.3 双路径 Unicode：为什么中文也能对齐

归一化产出的是「字符序列」。对齐前按是否纯 ASCII 分两条路（`src/ffi.rs` 的
`prepare_units` + `locate_one`，以及 `src/alignment.rs` 的 `*_unicode` 函数）：

**纯 ASCII 路径（byte 版）**：

```
字符 ──encode──▶ 36 字母表索引（a-z = 0..25，0-9 = 26..35，空格 = 36）
打分 = 查稠密矩阵 matrix[sa[i]][sb[j]]
```

矩阵是 36×36 预计算表，对角线 `+1`、其余 `-1`（`make_score_matrix`）。**好处**：与原版
anchorite 逐字节一致，最快；**局限**：只能表示 ASCII，中文会被丢弃。

**含非 ASCII 路径（Unicode 版）**：

```
字符 ──▶ u32 code point（'陈' = 0x9648 等）
打分 = 规则函数：a == b ? +1 : -1
```

规则打分本质是「矩阵打分」的特例——一个无穷大的矩阵，对角线 `+1`、其余 `-1`。两条路
共享同一个 `align_generic<T>` 泛型核心，只是 `T` 和打分函数不同。详见
[`docs/unicode-support.md`](docs/unicode-support.md)。

---

### 6.4 top-k 无 gap 对齐 + kmer 加速

全文对齐第一轮要「快速」筛选，于是用了不允许 gap 的简化版
（`top_k_ungapped_local_align`，约第 751 行）。

**对角线扫描**：一条对角线 = 「sa 和 sb 固定错位」的所有格子。对每条对角线从左到右
扫，用 **Kadane 算法**求最大子段和：

```
curr += score(sa[i], sb[i])
if curr <= 0: 重置，记下刚才的峰值段
if curr > peak: 更新峰值
```

峰值段就是这条对角线上的「最佳无 gap 连续匹配」，push 进候选堆，取前 k 个。

**kmer 加速**（`top_k_ungapped_local_align_kmer`，约第 875 行）：长文档里逐对角线扫
太慢。先用「k 个字符的滚动哈希」给 `sa` 建索引，只有「哈希命中的对角线」才值得扫，
其余直接跳过：

```
rolling = (rolling << 8 | byte) & mask     ← 滚动哈希，8 位一字节
kmer_index[hash] → 出现位置列表
```

---

### 6.5 迭代对齐：五道闸门逐级把关

`src/engine.rs` 的 `align_core`（约第 467 行）不是一把梭，而是「先严后宽」的多轮收敛。
五个过滤条件（常量在 `engine.rs` 顶部）：

| 闸门 | 精确条件 | 拒绝什么 |
|---|---|---|
| **uniqueness**（第 1 轮） | `top2.score ≥ top1.score × 0.5` | 有歧义：块在文本里不止一个高分位置 |
| **min_overlap**（第 1 轮） | `best.stats.len() < 0.9 × 块长度` | 覆盖不足：只匹配上一小半 |
| **MATCH_FRACTION**（第 2+ 轮） | `精确匹配字符数 < 0.9 × 块长度` | 大部分字符没精确对上 |
| **order consistency** | 块的 span 违反 `source_index` 顺序 | 阅读顺序错乱（第 3 块跑到第 1 块前面） |
| **new coverage** | `新覆盖字符数 < 0.9 × 块长度` | 位置已被前面的块占了 |

流程：第 1 轮用「无 gap 快速 + uniqueness + min_overlap」锁定独一无二的块；第 2 轮起
用「允许 gap 的 local_global」处理剩下的；每轮分配后把已用位置标记为 covered，直到
没有新分配为止。

**为什么这么设计**：先「严格快速」处理简单块，再用「宽容慢速」处理难的（重复的、被
改写的），在速度与召回之间取平衡。uniqueness 阈值 0.5 是刻意的保守——宁可漏标，不可
标错（一个错的高亮比一个漏的高亮更糟）。

---

---

## 七、从零开始跑起来

### 7.1 环境要求

- Rust 工具链（`cargo`、`rustc`，edition 2024）
- （可选）Java 21 + Maven，用于 FFI 调用示例
- （可选）Docker + mingw，用于交叉编译 Linux/Windows 库

### 7.2 构建与测试

```bash
cd anchorit-rs

cargo build                # 默认编译（annotate + ffi 全功能）
cargo test                 # 跑单元测试（60 个）
cargo test --features backend   # 含后端解析器（71 个）

# 只编「字段提取」的精简版（不编全文对齐链）
cargo build --no-default-features --features ffi
```

### 7.3 跑示例（最快的上手方式）

```bash
# 1. 字段提取：5 种位置类型都演示一遍
cargo run --example field_extraction

# 2. 真实 OCR 文件：LLM 字段提取 → bbox（需准备一个 OCR JSON）
cargo run --example real_extraction -- /path/to/ocr.json

# 3. 单个字段值 → bbox
cargo run --example lookup -- /path/to/ocr.json 广州市

# 4. 中文简历端到端
cargo run --example cjk_demo
```

> 没有 OCR 文件也能跑 `field_extraction`——它用的是内置的示例数据。

### 7.4 编译三平台动态库（给 Java 用）

```bash
./scripts/build-libs.sh            # macOS + Linux(docker) + Windows(mingw)
./scripts/build-libs.sh macos      # 只编 macOS
```

产物在 `libs/`，并自动刷新 `../anchorit-java/libanchorit_rs.dylib`。

---

## 八、API 速查表

### 8.1 Rust 内部 API

**对齐**（`src/alignment.rs`）：

```rust
use anchorit_rs::alignment::*;

local_align(&a, &b, matrix, gap_open, gap_extend)       // 局部
global_align(&a, &b, matrix, gap_open, gap_extend)      // 全局
local_global_align(&a, &b, matrix, gap_open, gap_extend) // 半全局
top_k_ungapped_local_align(&a, &b, matrix, k, fa, fb)    // 前 k 个无 gap 匹配
local_align_unicode(&a, &b, gap_open, gap_extend)        // Unicode 局部
```

**归一化**（`src/normalize.rs`）：

```rust
strict("Hello, World!")   // → NormalizedText（标点折成空格）
loose("Hello, World!")    // → NormalizedText（标点丢弃）
trim(&nt)                 // → 去首尾空格
```

**全文对齐**（`src/engine.rs`）：

```rust
engine::align(&markdown, &units, uniqueness_threshold, min_overlap) // → Vec<AlignedSpan>
```

**引用解析**（`src/resolve.rs`）：

```rust
resolve::is_quote_grounded(text, quote)       // 引用是否真实（幻觉检测）
resolve::locate_quote_span(text, quote)       // 引用在哪段
resolve::resolve_quote(markdown, spans, quote) // 引用对应哪些 bbox
```

### 8.2 FFI 对外 API（给 Java 等语言）

```c
char* ancorit_annotate(const char* markdown, const char* units_json);
char* ancorit_locate(const char* units_json, const char* context, const char* value, uint8_t precise, uint8_t fallback_to_context);
char* ancorit_locate_with_coverage(const char* units_json, const char* context, const char* value, uint8_t precise, double value_coverage, uint8_t fallback_to_context);
char* ancorit_locate_many(const char* units_json, const char* queries_json);
void  ancorit_free(char* s);
```

units 格式（backend 无关，OCR 适配器在调用方）：

```json
[{"text":"张三","kind":"bbox","top":72,"left":58,"bottom":110,"right":137,"source_index":0}]
```

#### text 字段的输入要求（词级 unit 必须遵守）

`locate` 会把所有 unit 的 `text` 拼成一整篇「全文」，再用 context/value 去对齐。拼接
**不再自动在词间加空格**——词间分隔由调用方编码进 `text` 本身。这带来三条硬性约定：

1. **词间空格写进前一个词的末尾**。原文档里若「电话」和「13800138000」之间有空格，
   适配器应产出 `"电话 "`（尾随空格）+ `"13800138000"`，而不是 `"电话"` + `"13800138000"`。
   判断方式：下一词的 span 起点与本词 span 终点之间的字符里含空格，就给本词补一个尾随空格。

2. **词首标点会被折成一个前导空格**。`normalize_unit` 做 NFKD、小写、字母数字保留、
   标点折空格（与 context/value 的归一化一致），并对词首标点（如 `":13800138000"` 的冒号）
   额外补一个前导空格，保证它和 context 里同样的标点（`"电话:13800138000"` 的冒号折空格）结果一致：

   ```text
   unit    text=":13800138000"   → 归一化  " 13800138000"
   context "电话:13800138000"    → 归一化  "电话 13800138000"   ← 中间冒号折空格
   ```

3. **全文拼接不注入分隔符**。`prepare_units` 把各 unit 的归一化结果直接首尾相接（末尾
   多余空格会被去掉），空格完全由约定 1 的尾随空格和约定 2 的前导空格提供。

若不遵守约定 1（词间不加尾随空格），中文这种无空格分词的语言里相邻词会粘连成
`电话13800138000`，与 context 的 `电话 13800138000`（标点折空格）对不齐，导致定位漂移。

---

## 九、目录结构

```
anchorit-rs/
├── src/
│   ├── lib.rs          # 模块声明 + feature gate（想加/拆模块改这里）
│   ├── model.rs        # 数据模型：Location/TextUnit/Span/Anchor
│   ├── normalize.rs    # 文本归一化
│   ├── alignment.rs    # 对齐内核（最核心）
│   ├── engine.rs       # 迭代对齐
│   ├── annotate.rs     # 坐标注入/移除
│   ├── resolve.rs      # 引用解析
│   ├── range_ops.rs    # 区间运算
│   ├── markdown.rs     # markdown 工具
│   ├── ffi.rs          # C ABI 导出
│   ├── main.rs         # 英文简历演示 bin（需 annotate feature）
│   └── backend/        # 5 种后端解析器（可选 feature）
├── examples/           # 6 个可运行示例（上手看这里）
├── scripts/build-libs.sh  # 三平台编译脚本
├── libs/               # 预编译三平台动态库
├── docs/unicode-support.md # 多语言支持方案
└── Cargo.toml          # 依赖 + feature 定义
```

---

## 十、扩展点与扩展性

这个库被设计成「内核稳定、外围可插拔」。下面是所有可扩展的点和具体改法。

### 10.1 扩展点总览

| 扩展点 | 想做什么 | 改哪里 | 难度 |
|---|---|---|---|
| 新增 Location 类型 | 支持新的「位置」概念（页码/地图坐标/…） | `model.rs` + `ffi.rs` + `annotate.rs` | 中 |
| 新增 backend 解析器 | 支持新的源数据格式 | `backend/` 新增一个模块 | 低 |
| 自定义打分规则 | 形近字/同义词「软匹配」 | `alignment.rs` 的 `make_score_matrix_with_ambiguous` | 低 |
| 自定义归一化 | 繁简转换、术语折叠 | `normalize.rs` 的 `nfkd_alnum` | 低 |
| 调整对齐/过滤参数 | 提高召回率、收紧精度 | `engine.rs`/`resolve.rs` 顶部常量 | 极低 |
| 新增 FFI 函数 | 给 Java 加新接口 | `ffi.rs` | 低 |
| 新增 feature | 门控一组新能力 | `Cargo.toml` + `lib.rs` | 低 |
| Java 侧 OCR 适配器 | 支持 Azure/Google OCR | `anchorit-java` 的 `com.ancorit.ocr` | 低 |

---

### 10.2 新增一种 Location 类型（最完整的扩展示例）

假设要支持「地图坐标」这种新位置。需要改 **3 个文件、7 处**。以
`Location::GeoPoint { lat: f64, lng: f64 }` 为例，逐步演示。

**第 1 步：定义变体** —— `src/model.rs` 的 `Location` 枚举（约第 26 行）：

```rust
pub enum Location {
    Time { start_ms: i64, end_ms: i64 },
    BBox { top: i32, left: i32, bottom: i32, right: i32 },
    Cell { sheet: String, row: i32, col: i32, end_row: i32, end_col: i32 },
    Selector(String),
    Offset { start: usize, end: usize },
    GeoPoint { lat: f64, lng: f64 },   // ← 新增
}

impl Location {
    pub fn kind(&self) -> &'static str {
        match self {
            // ...
            Location::GeoPoint { .. } => "geo",   // ← 新增 kind 名
        }
    }
}
```

**第 2 步：FFI 出入参** —— `src/ffi.rs`（4 处）：

```rust
// ① FfiUnit 输入结构加字段
struct FfiUnit {
    // ... 现有字段
    #[serde(default)] lat: f64,
    #[serde(default)] lng: f64,
}

// ② to_location 解析（约第 60 行）
fn to_location(u: &FfiUnit) -> Location {
    match u.kind.as_str() {
        // ...
        "geo" => Location::GeoPoint { lat: u.lat, lng: u.lng },   // ← 新增
        other => panic!("unknown location kind: {other}"),
    }
}

// ③ LocatedUnit 输出结构加字段
struct LocatedUnit {
    // ...
    #[serde(skip_serializing_if = "Option::is_none")] lat: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")] lng: Option<f64>,
}

// ④ to_located 序列化（约第 220 行）
fn to_located(location: &Location, ...) -> LocatedUnit {
    // ... match location 里加
    Location::GeoPoint { lat, lng } => { u.lat = Some(*lat); u.lng = Some(*lng); }
}
```

**第 3 步：annotate 的序列化** —— `src/annotate.rs`（2 处）：

```rust
// encode_location（约第 31 行）
match loc {
    // ...
    Location::GeoPoint { lat, lng } => format!("geo:{lat},{lng}"),   // ← 新增
}

// parse_location（约第 45 行）
match kind {
    // ...
    "geo" => Location::GeoPoint {   // ← 新增
        lat: parts[0].parse().unwrap(),
        lng: parts[1].parse().unwrap(),
    },
}
```

**改完验证**：`cargo test`——编译器会报「match 未穷尽」的错误，帮你找出所有漏改的
match 分支。这是 Rust 枚举的一个好处：新增变体后，所有 `match Location` 的地方都会
编译报错，一个都不会漏。

> 提示：`engine.rs` 和 `resolve.rs` 里有几处 `Location::BBox` 是「值级 bbox 估算」
> 专用（如 `estimate_bbox`），新增非 bbox 类型时它们用 `else`/`_` 分支自动跳过，不用改。

---

### 10.3 新增一种 backend 解析器

backend 只做一件事：把某种源数据格式解析成 `Vec<TextUnit>`。新增一个格式只需：

**第 1 步**：在 `src/backend/` 新建文件，比如 `src/backend/geo.rs`：

```rust
//! Geo backend: 地图 POI 数据 → TextUnit(GeoPoint)。
use crate::model::{Location, TextUnit};

/// 输入 [{ "text": "...", "lat": 23.1, "lng": 113.3 }, ...]
pub fn from_pois(json: &str) -> Result<Vec<TextUnit>, serde_json::Error> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let mut units = Vec::new();
    for (i, item) in v.as_array().unwrap_or(&vec![]).iter().enumerate() {
        let text = item["text"].as_str().unwrap_or("");
        if text.is_empty() { continue; }
        units.push(TextUnit::new(
            text,
            Location::GeoPoint {
                lat: item["lat"].as_f64().unwrap_or(0.0),
                lng: item["lng"].as_f64().unwrap_or(0.0),
            },
            i as i32,
        ));
    }
    Ok(units)
}
```

**第 2 步**：在 `src/backend/mod.rs` 注册一行：

```rust
pub mod geo;   // ← 新增
```

**第 3 步**：确认 `Cargo.toml` 的 `backend` feature 已含 `dep:serde_json`（已含），
完事。其余对齐、定位、注释逻辑全部自动复用，不用改。

---

### 10.4 自定义打分规则（软匹配 / 形近字 / 同义词）

默认是「相同 +1、不同 -1」的硬打分。若想让「形近字」「全角/半角」「同义词」之间也
有部分分（软匹配），用现成的 `make_score_matrix_with_ambiguous`
（`src/alignment.rs`，约第 133 行）：

```rust
// 让字母表里的 'n' 与任意字符「软匹配」得 0 分（而不是 -1）
let matrix = make_score_matrix_with_ambiguous("abn", 2, -1, "n", Some(0));
// matrix[2][0] == 0，matrix[0][2] == 0，matrix[0][0] == 2
```

`ambiguous` 参数指定「模糊字符集」，`ambiguous_match_score` 是它与任何字符匹配时的
分数。适合「OCR 常把 0/O、1/l 认混」这类场景。要更深的自定义（任意字符对任意分数），
直接改 `make_score_matrix` 或绕过矩阵用 `*_unicode` 的规则打分函数。

---

### 10.5 自定义归一化

想加「繁简转换」「专业术语折叠」等，改 `src/normalize.rs` 的 `nfkd_alnum`（约第 77
行）。它是对**单个字符**的处理，返回该字符贡献的归一化结果：

```rust
pub fn nfkd_alnum(c: char) -> String {
    // 示例：把繁体「陳」归一化成简体「陈」，让繁简能对齐
    // （在 NFKD 分解后、字母数字过滤前加一步映射即可）
}
```

`strict`/`loose` 都会调用它，改一处全局生效。

---

### 10.6 调整对齐/过滤参数

不需要写代码，改常量即可。所有「魔法数字」集中在两个文件顶部：

**`src/engine.rs`（全文对齐）**：

```rust
const GAP_OPEN: i32 = -2;              // gap 开启惩罚
const GAP_EXTEND: i32 = -2;            // gap 延伸惩罚
const MATCH_FRACTION: f64 = 0.9;       // 精确匹配字符占比下限
const NEW_COVERAGE_FRACTION: f64 = 0.9; // 新覆盖占比下限
```

`align`/`align_anchors` 的 `uniqueness_threshold`、`min_overlap` 是**函数参数**，调用
方直接传，不用改常量。

**`src/resolve.rs`（引用解析）**：

```rust
const MIN_SCORE: i32 = 15;       // 低于此分的引用判定「未命中」
const WARN_COVERAGE: f64 = 0.5;  // 覆盖低于此值警告
const FAIL_COVERAGE: f64 = 0.3;  // 覆盖低于此值判「幻觉」
```

> 调参方向：想「宁可多标」→ 放宽（`uniqueness_threshold` 调大、`MATCH_FRACTION` 调
> 小）；想「宁可漏标」→ 收紧。之前讨论过的 `uniqueness=0.5` 就是「保守」的体现。

---

### 10.7 新增 FFI 导出函数

给 Java 加一个新接口，在 `src/ffi.rs` 照葫芦画瓢加一个 `pub extern "C" fn`，复用
`cstr_to_string` / `parse_units` / `json_to_c_string` 三个 helper：

```rust
#[unsafe(no_mangle)]
pub extern "C" fn ancorit_my_new_api(ptr: *const c_char) -> *mut c_char {
    let Some(input) = (unsafe { cstr_to_string(ptr) }) else {
        return std::ptr::null_mut();
    };
    // ... 处理 ...
    json_to_c_string(&result)
}
```

Java 侧在 `NativeAncorit` 加对应的 `downcallHandle` + 包装方法。

---

### 10.8 新增 feature

在 `Cargo.toml` 加一行 feature，在 `lib.rs` 用 `#[cfg(feature = "...")]` 门控模块：

```toml
[features]
my_feature = ["dep:some_optional_dep"]
```

```rust
// lib.rs
#[cfg(feature = "my_feature")]
pub mod my_module;
```

参考现有 `annotate`/`ffi`/`backend` 的组织方式。

---

### 10.9 Java 侧新增 OCR 适配器

`anchorit-java` 的 `com.ancorit.ocr.PaddleOcr` 是「上层适配器」的范本：把某个 OCR
引擎的 JSON 转成通用 units。新增 Azure/Google 适配器，复制它改成对应格式即可，FFI
层完全不用动——这正是「backend 无关」分层带来的好处。

---

---

## 十一、三个核心功能的工作机制

`annotate`、`locate`、`locate value` 估算 是用户最直接接触的三个功能。下面把每个
「输入 → 内部步骤 → 输出」讲透。

---

### 11.1 `annotate`：如何把坐标「注入」进文本

**作用**：给一段 markdown 文本，在指定字符区间插入 `<span>` 标签，把坐标信息「缝」
进文本里。

**输入 / 输出**：

```
输入：markdown = "Hello world. Goodbye."
      spans    = [ (0..11, bbox1), (13..20, bbox2) ]

输出："<span data-location="bbox:10,10,20,200">Hello world</span>.
       <span data-location="bbox:30,10,40,200">Goodbye</span>."
```

**内部步骤**（`src/annotate.rs` 的 `annotate_core`）：

```
① 找数学公式块（$...$ / $$...$$）
   记录它们的位置，避免把 LaTeX 公式从中间拆开

② 对每个 span 生成两个「插入点」：
   起始位置 → 插入 <span data-location="...">
   结束位置 → 插入 </span>

③ 若 span 与某个数学块重叠 → 把 span 边界「外扩」到整个数学块
   （否则会把 $x^2$ 拆成两半）

④ 对全部插入点排序（关键难点，见下）

⑤ 从后往前逐个 insert_str 插入
```

**④ 排序规则（处理嵌套/重叠的核心）**：

多个 span 可能嵌套（`<span>外<span>内</span>外</span>`）或部分重叠。直接按位置顺序
插入会插错。规则是：

1. **位置降序**：从文本末尾往开头插。这样先插入的标签不会改变后面标签的位置。
2. **同一位置，闭合标签靠左**：`</span>` 要插在 `<span>` 的「左边」（即先处理），
   否则同级嵌套会错位。
3. **长度规则**：长的 span 在外层、短的在内层（长闭合先、短开启先）。
4. **索引兜底**：完全相同位置时按原始顺序，先见的是外层。

这些规则让「任意嵌套/重叠的 span」都能正确开闭，不会产生 `<span><span>...</span>`
没闭合的情况。

**反向操作 `strip`**：把带标签的文本还原，同时产出 `validation_map`——记录每个 span
在纯文本里的 `(start, end, Location)`。用正则找 `<span>`/`</span>`，维护一个栈：遇
`<span>` 入栈，遇 `</span>` 出栈并记录区间。`resolve`（引用解析）就靠这个 map 把
quote 反查回坐标。

**代码位置**：`annotate` 入口约第 203 行、`annotate_core` 排序约第 107 行、`strip`
约第 222 行。

---

### 11.2 `locate`：如何把 context/value 定位回坐标

**作用**：给定源数据（units，每个含 text + 坐标）+ LLM 提取的 `context`（和可选
`value`），找出「context 匹配了哪个 unit」，返回它的坐标。

**输入 / 输出**：

```
输入：units   = [ {text:"张三", bbox1}, {text:"现居地：广州市 电话：…", bbox2}, ... ]
      context = "现居地：广州市 电话：13800138000"
      value   = "13800138000"（可选）

输出（不传 value → context 的块级 bbox）：
       [{kind:"bbox", source_index:0, score:22, coverage:0.92, text:"现居地：广州市 电话：…",
         top:120, left:52, bottom:165, right:418}]

输出（传 value → value 的精确子框，直接作为 top/left/bottom/right 返回）：
       [{kind:"bbox", source_index:0, score:3, coverage:1.0, text:"现居地：广州市 电话：…",
         top:120, left:76, bottom:165, right:93}]
```

**内部步骤**（`src/ffi.rs` 的 `locate_one`，约第 270 行）：

```
① 归一化：context → q，value → v（都是 code point 序列）

② 预归一化 units 一次（prepare_units）：按 source_index 排序，把所有 unit 的归一化
   文本拼接成「全文序列」，并记录每个 unit 在全文里的字符区间 [full_start, full_end)
   （批量时全部 query 复用）

③ 一次全文对齐：local_align(全文, context) → 得到 context 在全文里的 [start, end)
   —— 这是唯一一次对齐；局部对齐天然支持「单 unit」「跨任意数量 unit」「部分匹配」

④ 区间归属：遍历 units，找出 [start, end) 覆盖的所有 unit
   （full_start < end 且 full_end > start），返回它们的块级 Location

⑤ 若开启精确估算（`precise`）且 value 非空：在覆盖的 unit 里找 value **覆盖率
   ≥ 0.8** 的那个（不是要求完整匹配，容忍轻微改写），对它做字符比例估算，并**用
   value 的精确子框替换块级 bbox 返回**（context 只是消歧辅助，value 才是最终目标）；
   若 value 也跨 unit 无法精确定位，则退化为返回 context 的块级 bbox。若未开启
   `precise`，则**始终返回块级 bbox**
```

**为什么 context 对齐到「全文」而不是「单个 unit」**：`value` 很短（如 "USD"、"电话"），
在文档里会撞上很多次；`context` 是 LLM 引用的一句原文，更长、更独特。把 context 对齐
到全文，一次就锁定了「它覆盖了哪些块」，既解决 value 的歧义，又天然支持 context 跨
多个块（OCR 常在行边界切块，context 很容易跨块）。

**代码位置**：`locate_one` 约第 300 行、`prepare_units` 约第 169 行。

---

### 11.3 `locate value` 估算：如何「估算」子框

**背景**：块级 OCR 只给你「整块」的 bbox（比如整行 `现居地：广州市 电话：…` 一个框），
它不知道「广州市」这三个字在这个框里的精确像素位置。但 UI 高亮往往想只框「广州市」，
于是用「字符比例」估算它在块内的位置。

**核心公式**（`src/ffi.rs` 的 `estimate_bbox`，约第 280 行）：

```
value 在块内归一化序列的位置 = [aln.a_start(), aln.a_end())
块内字符总数                = total

value 起始比例 s = a_start / total
value 结束比例 e = a_end   / total

value_left  = block.left + s × block.width
value_right = block.left + e × block.width
value_top / value_bottom = 直接抄 block 的（假设单行）
```

**一个具体数字例子**（真实简历里的「广州市」）：

```
块文本归一化后 63 个字符，广州市 3 个字符位于 [4, 7)
s = 4/63 = 0.0635，e = 7/63 = 0.1111
块 bbox：left=52, width=366

value_left  = 52 + 0.0635 × 366 = 76
value_right = 52 + 0.1111 × 366 = 93   （宽度约 17px）
```

**核心假设与误差**：

估算只基于一个假设：**字符在块内水平均匀分布**（第 i 个字符位于块的 `i/total` 处）。
这个假设在以下情况会失真（详见之前「字体」讨论）：

- 中英文数字混排：全角汉字 1em、半角数字约 0.5em，字符序 ≠ 像素序
- 归一化丢了标点：冒号、`@`、`.` 占真实宽度，却不在归一化序列里
- 多行块：水平映射完全失效（`value_top/bottom` 直接抄块，不再切行）

**什么时候用它**：当 OCR 只有块级 bbox、又想要「比整块更细」的高亮时，用它做
**粗定位**（框个大概）。要精确到词级，唯一可靠的是让 OCR 出词级 bbox——那时
`estimate_bbox` 这步就退役了，改成「value 对齐到哪个词，直接拿词 bbox」。

**代码位置**：`estimate_bbox` 约第 280 行，只在 `value` 非空且 unit 是 `BBox` 类型时
被 `locate_one` 调用；估算结果直接作为返回的 `top/left/bottom/right`（不再是附加字段）。

**返回语义**（受 `precise` 开关控制）：

| precise | value | 返回 |
|---|---|---|
| true | 非空且完整落在某 unit | value 的精确子框（单个） |
| true | 非空但不确定（覆盖率不足 / 跨 unit / 无命中） | `fallback_to_context=true`：退化返回 context 覆盖的块级 bbox；`false`：返回空结果 |
| true | 空 | context 覆盖的块级 bbox |
| false | 任意 | context 覆盖的块级 bbox（不做估算） |

批量接口（`ancorit_locate_many`）的每个 query 也有独立的 `precise` 字段（默认 false）
和 `fallback_to_context` 字段（默认 true，保持旧行为；显式传 false 时 value 不确定
则返回空 matches 数组）。

每个结果都带 **`coverage`** 字段（匹配分数 ÷ 目标归一化长度，0~1）：块级结果是
context 的覆盖率，精确子框是 value 的覆盖率。调用方可据此设置信度阈值（如
`coverage < 0.7` 判「低置信、可能不准」）。

---

---

## 十二、三个核心功能的完整调用链（从入口到底层算法）

这一章把三个功能「从最外层入口 → 中间层 → 最底层对齐算法」的**每一跳**串起来，
标出每层干了什么、传了什么、返回什么。行号是「约数」，以函数名为准。

---

### 12.1 `annotate` 的完整调用链

```
ancorit_annotate(markdown, units_json)                    [ffi.rs:125，FFI 入口]
│
├─ cstr_to_string()           读取两个 C 字符串参数
├─ parse_units(units_json)    JSON 数组 → Vec<TextUnit>    [ffi.rs:88]
│
├─ engine::align(markdown, units, 0.5, 0.9)  ★ 关键：先做全文对齐  [engine.rs:559]
│    │
│    └─ align_core(...)        迭代对齐引擎                  [engine.rs:467]
│         ├─ make_document_fragments  按 <!--page--> 切分文档 [engine.rs:158]
│         ├─ process_iteration        多轮循环                [engine.rs:411]
│         │    ├─ compute_candidate_alignments  算候选        [engine.rs:208]
│         │    │    ├─ top_k_ungapped_local_align（第 1 轮无 gap）
│         │    │    └─ local_global_align（后续轮允许 gap）
│         │    └─ assign_spans          分配 + 五道闸门过滤   [engine.rs:338]
│         └─ 返回 Vec<AlignedSpan>（每个 unit → markdown 字符区间）
│
├─ annotate::annotate(markdown, spans)   ★ 再注入标签      [annotate.rs:203]
│    │
│    └─ annotate_core(...)               [annotate.rs:107]
│         ├─ 找数学公式块
│         ├─ encode_location(Location) → "bbox:…"/"time:…"  [annotate.rs:31]
│         ├─ 每个 span 生成 <span> 和 </span> 两个插入点
│         ├─ 排序（嵌套/重叠规则）
│         └─ 从后往前插入
│
└─ json_to_c_string()          序列化成 C 字符串返回给调用方
```

**关键洞察**：`annotate` 内部是**两步**——先 `engine::align` 把每个 unit 对齐到
markdown 的字符区间（这是「对齐」），再 `annotate::annotate` 把坐标标签插进这些区间
（这是「注入」）。所以 annotate 的底层算法**走的是 engine 的迭代对齐**，不是单次
local_align。

**它触达的最底层**：`align_generic`（Gotoh 递推，`alignment.rs:982`）+
`normalize::strict`（`normalize.rs:115`）。

---

### 12.2 `locate` 的完整调用链

```
ancorit_locate(units_json, context, value)                [ffi.rs:326，FFI 入口]
│
├─ cstr_to_string() × 3       读取三个 C 字符串参数
├─ parse_units(units_json)    JSON → Vec<TextUnit>
│
├─ prepare_units(units)       ★ 预归一化 + 全文拼接：TextUnit → Prepared  [ffi.rs:169]
│    └─ 按 source_index 排序，归一化每个 unit，拼成 full 序列，记录每个 unit 的区间
│         └─ strict(text) + trim(...)                       [normalize.rs]
│
├─ locate_one(prepared, context, value)   ★ 核心定位          [ffi.rs:300]
│    │
│    ├─ normalize_cps(context) → q、normalize_cps(value) → v
│    │
│    ├─ local_align_unicode(full, q)  ★ 一次全文对齐   [alignment.rs:1150]
│    │    └─ align_generic(...)  → Gotoh 递推            [alignment.rs:982]
│    │         └─ compute_cell / update_gaps / traceback
│    │
│    ├─ 区间归属：遍历 units，[start,end) 覆盖的 unit → to_located(Location)
│    │
│    └─ value 定位（可选）：覆盖 unit 里 value 完整匹配的那个 → estimate_bbox
│
└─ json_to_c_string()          返回 JSON 数组
```

**关键洞察**：`locate` 是**轻量路径**——它**不经过 engine**，直接调底层的
`local_align_unicode`（单次 Smith-Waterman）。这也是为什么它被拆成独立的 `ffi`
feature、不依赖 `annotate`：它只碰 `alignment + normalize + model` 三个核心模块。

---

### 12.3 `locate value` 估算的完整调用链

`estimate_bbox` 不是独立入口，它是 `locate_one` 的**最后一步**，复用前面已经算好的
对齐结果（不重复对齐）：

```
locate_one 内部（value 非空且 unit 是 BBox 时）：
│
├─ local_align_unicode(unit.cps, value) → aln        ← 前面已算好（对齐结果）
│
└─ estimate_bbox(unit.location, total, &aln)         [ffi.rs:280]
     │
     ├─ 从 unit.location 取出 BBox{top,left,bottom,right}
     ├─ total = unit.cps.len()（归一化后字符总数）
     ├─ s = aln.a_start() / total   ← value 起始字符比例
     ├─ e = aln.a_end()   / total   ← value 结束字符比例
     ├─ value_left  = left + s × (right - left)
     ├─ value_right = left + e × (right - left)
     └─ 返回 (top, value_left, bottom, value_right)
```

**关键洞察**：估算**没有触发新的对齐**——`aln` 是 `locate_one` 里 `local_align_unicode`
算出来的，`estimate_bbox` 只是拿 `aln.a_start()/a_end()`（value 在块内归一化序列里的
字符区间）做一次**线性比例映射**。整个「估算」就是两行乘除法，代价可忽略。

---

### 12.4 三者对比：谁走「重路径」，谁走「轻路径」

| | annotate | locate | locate value 估算 |
|---|---|---|---|
| 是否经过 engine | ✅ 是（迭代对齐） | ❌ 否 | ❌ 否（复用 locate 的结果） |
| 底层对齐次数 | 多轮（每轮多次 local_align） | 1 次（全文对齐） | 0 次（复用） |
| 依赖模块 | alignment+normalize+engine+annotate | alignment+normalize+model | 无额外依赖 |
| feature | 需 `annotate` | 只需 `ffi` | 随 locate 一起 |
| 适用场景 | 整篇文档对齐+注释 | 字段/片段定位 | 块内子框粗定位 |

一句话：**annotate 走「对齐整篇 → 注入标签」的重流程；locate 走「直接单次对齐」
的轻流程；value 估算只是 locate 结果上的一次廉价乘除。**

---

---

## 附：feature 一览（控制编译哪些部分）

| feature | 编译什么 | 适用场景 |
|---|---|---|
| （默认）`annotate` + `ffi` | 全功能 | 完整使用 |
| 只 `ffi` | 核心 + FFI 的 locate | 只做字段提取 |
| `backend` | 加 5 种后端解析器 | 要处理音视频/表格/树等 |
| 全部关闭 | 只核心对齐算法 | 当纯算法库用 |

```bash
cargo build --no-default-features --features ffi      # 只 locate
cargo build --no-default-features --features backend  # 只算法 + 后端
```

---

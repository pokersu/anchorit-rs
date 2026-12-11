#!/usr/bin/env python3
"""生成 ACME 年报媒体发布的「模拟 LLM 抽取」测试数据。

从 Azure layout 结果中程序化提取 200 个 (value, context) 字段对，并**独立**用
word span 计算每个字段的期望 source_index（不依赖 anchorit 的对齐算法），
作为 tests/media_release_locate.rs 的正确性 oracle。

context 策略：真实 LLM 抽取时 context 通常是引用的一句话。因此对归一化后
很短（<=3 字符，如 "4%"→"4"、"ECL"→"ecl"）的 value，用「最小唯一词窗口」作
context，避免超长 context 里短 value 对齐歧义；长 value 用所在整段。

用法：python3 scripts/gen_media_release_extractions.py
"""

import json
import os
import re

DOC = os.path.join("tests", "fixtures", "media_release_2025_layout_result.json")
OUT = os.path.join("tests", "fixtures", "media_release_extractions.json")
TARGET = 200

d = json.load(open(DOC))
content = d["content"]

# 与 tests/common/mod.rs 的 azure_words_to_units 保持一致的 source_index 计算。
words = []
for page in d["pages"]:
    pn = page["pageNumber"] - 1  # 0-based
    for w in page["words"]:
        words.append({"off": w["span"]["offset"], "len": w["span"]["length"], "page": pn})
words.sort(key=lambda w: (w["page"], w["off"]))
for gi, w in enumerate(words):
    w["source_index"] = w["page"] * 100000 + gi


def normalized_len(value):
    """近似 anchorit 归一化后的长度：只保留字母数字。"""
    return len(re.sub(r"[^0-9A-Za-z]", "", value))


def norm_text(s):
    """近似 anchorit 的 strict+trim：小写、非字母数字折叠为单个空格、trim。"""
    return re.sub(r"\s+", " ", re.sub(r"[^0-9a-z]", " ", s.lower())).strip()


norm_content = norm_text(content)


def focused_context(value, abs_vpos, vlen):
    """为短 value 生成最小唯一词窗口：前后各扩 n 词，直到窗口**归一化后**在全文唯一。"""
    nval = norm_text(value)
    if not nval:
        return None
    covered = [
        i
        for i, w in enumerate(words)
        if w["off"] < abs_vpos + vlen and w["off"] + w["len"] > abs_vpos
    ]
    if not covered:
        return None
    lo, hi = covered[0], covered[-1]
    for n in range(1, 12):
        s = max(0, lo - n)
        e = min(len(words) - 1, hi + n)
        cstart = words[s]["off"]
        cend = words[e]["off"] + words[e]["len"]
        ctx = content[cstart:cend].replace("\n", " ").strip()
        nctx = norm_text(ctx)
        if nctx and norm_content.count(nctx) == 1 and nctx.count(nval) == 1:
            return ctx
    return None


def expected_for(ctx, value):
    """独立 oracle：value 在 ctx 内唯一出现时，返回覆盖它的词的 source_index 列表。

    唯一性按**归一化后**判断，与 anchorit 的匹配语义一致（原始字符串含 `-`、标点等
    归一化后会折叠，不能作为消歧依据）。
    """
    nctx = norm_text(ctx)
    nval = norm_text(value)
    if not nctx or not nval:
        return None
    if norm_content.count(nctx) != 1 or nctx.count(nval) != 1:
        return None
    if content.count(ctx) != 1 or ctx.count(value) != 1:
        return None
    abs_vpos = content.find(ctx) + ctx.find(value)
    vlen = len(value)
    idx = [
        w["source_index"]
        for w in words
        if w["off"] < abs_vpos + vlen and w["off"] + w["len"] > abs_vpos
    ]
    return sorted(set(idx)) if idx else None


# chunk（逻辑行）的字符范围，用于长 value 取所在整段。
chunk_ranges = []
pos = 0
for chunk in content.split("\n"):
    chunk_ranges.append((chunk.strip(), pos, pos + len(chunk)))
    pos += len(chunk) + 1


def chunk_of(abs_pos):
    for chunk, s, e in chunk_ranges:
        if s <= abs_pos < e:
            return chunk
    return None


# 基础类型：正则从原文提取（value 是 content 的精确子串）。
patterns = [
    ("amt", r"\$\d+(?:\.\d+)?(?:bn|m)"),
    ("bps", r"\d+\s?bps|\d+\s+basis\s+points"),
    ("pct", r"\d+(?:\.\d+)?%"),
    ("date", r"\d{1,2}\s+[A-Z][a-z]+\s+20\d{2}"),
    ("quarter", r"4Q2[45]"),
    ("year", r"\b20\d{2}\b"),
    ("acro", r"\b(?:RoTE|CET1|RWAs|BoCom|ACME|CEO|CIB|CRE|ECL|EPS|IWPB|NII|NIM|UK)\b"),
]

# 多词专有名词 / 业务术语。
phrases = [
    "Georges Elhedery", "ACME Holdings plc", "Bank of Communications", "Hang Seng Bank",
    "International Wealth and Premier Banking", "Wholesale Transaction Banking",
    "Corporate and Institutional Banking", "Premier Banking", "Investment Distribution",
    "Foreign Exchange", "Markets Treasury", "commercial real estate", "structural hedge",
    "Annual Report and Accounts", "Group financial targets", "medium-term target range",
    "net interest income", "net interest margin", "banking NII", "operating expenses",
    "profit before tax", "profit after tax", "customer lending", "customer accounts",
    "risk-weighted assets", "capital ratio", "dividend payout ratio",
    "target basis operating expenses", "expected credit losses", "credit impairment charges",
    "constant currency", "notable items", "organisational simplification", "trading book",
    "legacy securities", "foreign currency translation", "margin compression", "funding costs",
    "deposit balance", "defaulted exposures", "non-residential properties",
    "average gross loans", "held for sale", "policy rates", "planning range",
    "cost discipline", "organic capital generation", "Group CEO", "transaction banking",
    "fourth interim dividend", "per share", "basis points", "percentage points",
    "reserve recycling losses", "dilution and impairment losses", "legal provisions",
    "business disposals", "structural hedge at higher yields", "reinvestment",
    "net favourable impact", "net adverse impact", "cost growth target",
    "revenue growth", "earnings per share", "material notable items",
]

candidates = []
seen = set()  # (value, context) 去重


def add_candidate(kind, value, abs_vpos):
    vlen = len(value)
    if normalized_len(value) <= 3:
        ctx = focused_context(value, abs_vpos, vlen)
    else:
        chunk = chunk_of(abs_vpos)
        ctx = chunk if chunk else None
    if ctx is None:
        return
    if (value, ctx) in seen:
        return
    exp = expected_for(ctx, value)
    if exp is None:
        return
    seen.add((value, ctx))
    candidates.append((abs_vpos, kind, value, ctx, exp))


# 正则候选：在整个 content 上 finditer，abs_vpos 即 value 绝对位置。
for kind, pat in patterns:
    for m in re.finditer(pat, content):
        add_candidate(kind, m.group(0), m.start())

# 短语候选。
for phrase in phrases:
    for m in re.finditer(re.escape(phrase), content):
        add_candidate("phrase", phrase, m.start())

candidates.sort(key=lambda c: c[0])
selected = candidates[:TARGET]

fields = []
for i, (_, kind, value, ctx, exp) in enumerate(selected):
    fields.append(
        {
            "field": f"{kind}_{i + 1:03d}",
            "value": value,
            "context": ctx,
            "expected": exp,
        }
    )

os.makedirs(os.path.dirname(OUT), exist_ok=True)
with open(OUT, "w") as f:
    json.dump({"total": len(fields), "extractions": fields}, f, ensure_ascii=False, indent=2)

print(f"候选总数: {len(candidates)}")
print(f"选取字段: {len(fields)}")
print(f"输出: {OUT}")

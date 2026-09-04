# NEKOS MVP Technical Design

## 1. 目标

NEKOS 是持久化角色扮演 Runtime。当前 MVP 优先验证模型在完整对话上下文中的实际表现，不提前构造世界状态提取或压缩流水线。

核心数据是 append-only turn transcript：用户原始输入、Simulator 最终回应、模型建议选项和该轮结束时间。

## 2. Turn 管线

```text
Session + Scene Context + Character Canon + Timestamped Transcript
                              │
                              ▼
                         Simulator
                              │
                 elapsed_minutes + narrative + options
                              │
                  ┌───────────┴───────────┐
                  │                       │
          deterministic format      optional Renderer
                  │                       │
                  └───────────┬───────────┘
                              ▼
                     atomic turn commit
```

Simulator 输入包含：

1. session 主控人物；
2. Character Canon；
3. Scene Context；
4. 沿当前 turn chain 排序的完整历史 transcript；
5. 当前时间；
6. 本轮原始用户输入。

Simulator 输出：

```text
elapsed_minutes: u32
narrative: string
options: [{ input }]
```

Simulator 不输出绝对时间、timeline、canonical event 或 reconstructed state。

## 3. 时间

Session 保存 `initial_time`。每个已提交 turn 保存一个 RFC 3339 `end_time`。

Simulator 只返回本轮经过的完整分钟数 `elapsed_minutes`；Runtime 用上一轮 `end_time`（首轮使用 `initial_time`）机械加算得到新 `end_time`。因此模型无法输出非法格式、倒退时间或连续时间标记。

构造下一轮上下文时，每轮 transcript 显示为：

```markdown
### 时间：2026-09-03T12:03:00+09:00

用户：
嘉祥：午饭吃什么？

模拟器：
巧克力：*竖起耳朵*巧克力也想一起去！
```

## 4. 玩家控制

每个 Session 必须保存一个非空 `player_character`。它在整个 Session 中由用户独占控制，并由 fork 继承。

用户输入中明确控制的其他人物只在本轮同样由用户控制。Simulator 不在 resolved turn 中复述这些输入，只生成环境和其他人物的新反应。用户原始文字由 Runtime 直接归档，因此不要求模型复制。

## 5. Scene

Scene 是不可变的起始上下文：

```toml
version = 1
id = "la-soleil-noon"
title = "La Soleil 的中午"
current_time = "2026-09-03T12:00:00+09:00"
character_canon = "..."
context = """
### 时间：...

世界：...
"""
```

Scene 不伪装成 turn，没有 request ID、usage 或 options。Session 从 Scene 继承 current time、context 和 canon，首轮 transcript 仍为空。

## 6. Persistence

活跃表：

```text
scenes
sessions
session_last_turns
turns
narrative_outputs
character_canon
config
```

成功 turn 在单个 SQLite `IMMEDIATE` transaction 中写入：

1. `turns`（parent、sequence、原始 user input、end time、usage）；
2. `narrative_outputs`（最终 narrative 与 options）；
3. `session_last_turns`。

提交时必须重新核对 session last turn 是否仍等于生成开始时的 parent，避免并发生成覆盖。

## 7. Fork

`fork_before(T)` 创建新 Session，并令其 last turn 指向 T 的前一个 chain turn。新 Session 继承主控人物、Scene、Character Canon 和边界时间。T 及其后继不属于新分支。

首轮前 fork 的 last turn 为 NULL，当前时间为原 Session initial time。

## 8. Search

当前搜索仅对当前 chain 中的原始 user input 与最终 narrative 做字面 substring 匹配。它不分词、不模糊匹配、不做语义检索。

## 9. 暂不实现

当前明确不实现：

* timeline/event extraction；
* derived world state；
* compaction；
* retrieval augmentation；
* 自动摘要；
* 背景异步任务。

这些能力只在完整 transcript 的实测数据证明有必要后重新设计。旧数据库中的 timeline/compacted-state 表由 migration 折叠必要 Scene Context 后删除；已有 turn/user input/narrative 保留。

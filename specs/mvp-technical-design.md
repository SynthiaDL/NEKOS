# Persistent Generative RP Runtime：MVP Technical Design

## 1. Scope

本文定义第一版最小可运行实现。产品与 Agent 语义以 [design-draft.md](design-draft.md) 为准；本文只决定当前程序怎样承载这些语义。

MVP 假设：

* 单机、单进程 CLI。
* 一个 session 只有一名真人和一个 frontend。
* 同一 session 的请求串行执行。
* 正常 turn 依次调用 Simulator 和 Renderer。
* 不实现 Web、聊天平台 Adapter、Capability Plugin、多人协作或独立 Entity/Cognition 子系统。
* Renderer 使用非流式生成；完整输出成功后才提交和显示。

## 2. Runtime

MVP 技术栈：

```text
Rust 2024
Tokio
Reqwest
Serde
SQLite
tracing
```

单个 Runtime 进程包含：

```text
CLI
Turn Orchestrator
Simulator Client
Renderer Client
Context Builder
SQLite Storage
```

Simulator 和 Renderer 是逻辑职责，可以使用同一模型或不同模型；MVP 不为它们建立独立进程或通用 IPC。

## 3. CLI

CLI 维护当前 session，并支持：

```text
:new
:load <session>
:fork <turn>
:debug state
:debug history
:quit
```

单次用户输入可以批量包含多个人物的台词、行动和任意数量的 World Events。`[...]` 标记 World Events，并作为 canonical reality 交给 Simulator；`*...*` 标记人物动作或情感；未标记且带人物归属的文本表示台词。Runtime 原样提交整段混合输入，不再为整条输入指定互斥的 kind。动态选项以编号显示；一个选项可以包含同样的混合输入，选择编号会逐字提交其保存的 input。

`:debug` 命令只读，不创建 turn。其他观察、回忆和查询都走正常 turn。

## 4. Turn Flow

```text
CLI input
   ↓
allocate request_id / turn_id
   ↓
load Compacted State + time/Event timeline + Character Canon
   ↓
Simulator
   ↓
Simulator Result + Resolved Turn
   ↓
Renderer
   ↓
complete Narrative Output
   ↓
single SQLite transaction
   ↓
print output and options
```

Simulator Result 是 Runtime 内部提交所需的结果，至少包含本轮由时间标记和 canonical events 交错组成的 timeline，以及 Resolved Turn。Resolved Turn 的语义仍严格限制为：

* 有序的 presentation beats，每个 beat 是计划角色台词、resolved 人物动作或计划旁白；
* beats 中至少包含一条计划角色台词；
* 可选用户选项。

由程序消费的模型输出必须能够确定性解析。具体采用 JSON Schema、typed tool output 或其他明确语法仍由 [design-open-questions.md](design-open-questions.md) 决定。

Renderer 只接收 Resolved Turn 和必要的风格上下文。角色实际说出的原句以 Renderer 最终输出为准。

## 5. Simulator State

MVP 不建立独立 World State Store 和 Cognition Store。当前 Reality 与角色 cognition 共同存在于一份自然语言 Simulator State 中：

```text
钥匙在厨房抽屉里。
香草知道钥匙在那里。
桂仍然认为钥匙在嘉祥手中。
```

活动状态表示为：

```text
Compacted State
+ Uncompacted Timeline
```

Simulator Archive 是永久 append-only 历史；Compacted State 是为普通 turn 提供稳定 working set 的当前状态投影。

## 6. In-world Time

世界时间以 RFC 3339 格式记录。Simulator 直接输出由 `TIME` 和 `EVENT` 交错组成的有序 timeline；一个 `TIME` 作用到下一个 `TIME`，timeline 初始继承输入 context 末尾的时间。本轮最后一个有效 `TIME` 是 turn 的 `end_time`，也允许其后没有 Event；若本轮没有时间标记，则 `end_time` 继承上轮。具体推进多久由 Simulator prompt 约束，并由 Simulator 根据叙事语义决定。

每个 Simulator timeline entry 保存：

```text
turn_id
entry_index
entry_type (`time` 或 `event`)
value
```

entry 按 turn sequence 和 entry index 排序。Session 不重复保存当前时间；Runtime 从 `last_turn_id` 对应 turn 的 `end_time` 推导。Reality、cognition 与 in-world time 在同一个 turn transaction 中提交。

## 7. SQLite Storage

MVP 使用单个 SQLite database 作为 application file format 和 canonical storage container。自然语言内容保存为 `TEXT`；SQLite schema 不表示 RP ontology。

最小逻辑表：

```text
sessions
turns
session_last_turns
simulator_timeline_entries
narrative_outputs
compacted_states
character_canon
config
```

必要关系：

```text
turns.parent_turn_id
turns.turn_sequence
turns.end_time
simulator_timeline_entries.entry_index
compacted_states.through_turn_id
sessions.parent_session_id
sessions.parent_session_last_turn_id
```

默认配置：

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
```

SQLite 管理的 database、WAL 和 shared-memory 文件必须作为一个整体管理，不得由 Runtime 手工改写或删除。

## 8. Atomic Commit

模型调用在 SQLite write transaction 之外完成，避免在网络请求期间持有写锁。Simulator 与 Renderer 都成功后，Runtime 开启一个短事务并一次性写入：

```text
turn
Simulator Timeline Entries
Narrative Output
turn end_time
session last turn
usage metadata
```

只有 `COMMIT` 成功后，该 turn 才形成可见历史和 fork boundary。提交失败时整轮失败，不显示 Renderer 输出，也不留下部分 canonical state。

同一 `turn_id` 最多提交一次；同一 `request_id` 的重发返回已有结果或继续原 attempt，不创建第二个 turn。

## 9. Parallel Worlds

`:fork <turn>` 创建新 session，并记录 parent session 以及从父分支继承的最后一个 turn；如果目标是父分支的第一个 turn，该值为 `NULL`。新 session 的初始 `last_turn_id` 指向这个继承边界。

构造 fork context 时，Runtime 读取不晚于该边界的最近 Compacted State，再追加到边界为止的 Simulator Timeline。父 session 不被修改，两个 session 此后分别追加自己的 turn。

## 10. Compaction

Context Builder 在下一轮请求前估算 context draft；达到配置 threshold 时执行 major compaction：

```text
old Compacted State
+ Uncompacted Timeline through turn T
→ new Compacted State through turn T
```

新 Compacted State 同时包含当前 Reality 和角色 cognition。Runtime 直接将 compaction 边界的 turn ID、sequence 和 `in_world_time` 记录在 Compacted State 上；Compaction 模型只返回重建后的 state，不回显这些边界 metadata。Compaction 不修改 Character Canon，也不删除 Simulator Archive。

MVP 保留所有旧 Compacted State，不进行 compacted-state garbage collection。这样 fork 可以从不晚于目标边界的最近 Compacted State 重建状态。

Compaction 失败时继续使用旧 Compacted State 和原 epoch，不修改 canonical state。由于不存在通用 semantic validator，MVP 只能进行机械检查；进一步验收语义仍是开放问题。

## 11. Failure Handling

自动重试：

* transient API error；
* rate limit；
* malformed deterministic output；
* required field 缺失；
* 非法 tool call。

不自动重试：

* 模型 `refusal`；
* Simulator semantic error；
* Renderer semantic error；
* OOC；
* Compaction 遗漏。

Simulator 或 Renderer refusal、Renderer 未完整生成以及任何提交前失败都会使整个 turn 失败。CLI 显示错误，但不保存为世界事实或 Narrative History。

## 12. MVP Verification

第一版至少验证：

* 正常 turn 同时写入两个 Archive 并更新 session last turn；
* Renderer 失败时没有任何 turn 数据提交；
* 重复 `request_id` 不产生重复 turn；
* 进程在 SQLite commit 前后退出时，恢复结果分别为旧状态或完整新状态；
* fork 不包含目标错误 turn，并继承正确 `in_world_time`；
* Compaction 后普通 turn 使用新 Compacted State，Archive 原文保持不变；
* debug 命令不创建 turn。

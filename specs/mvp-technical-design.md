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

普通输入解释为用户所扮演角色的台词或行动。使用产品约定的显式世界操作形式时，该输入作为 absolute world override 交给 Simulator。动态选项以编号显示，选择编号等价于提交对应的高层意图。

`:debug` 命令只读，不创建 turn。其他观察、回忆和查询都走正常 turn。

## 4. Turn Flow

```text
CLI input
   ↓
allocate request_id / turn_id
   ↓
load Simulator Snapshot + epoch Events + Character Canon + in_world_tick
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

Simulator Result 是 Runtime 内部提交所需的结果，至少包含本轮 canonical events、Simulator State 变化、时间推进和 Resolved Turn。Resolved Turn 的语义仍严格限制为：

* 至少一条计划角色台词；
* 可选计划旁白；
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
Simulator Snapshot
+ current epoch Simulator Events
```

Simulator Archive 是永久 append-only 历史；Snapshot 是为普通 turn 提供稳定 working set 的当前状态投影。

## 6. In-world Time

每个 session 保存一个时间原点和当前 `in_world_tick`。一个 tick 等于 15 分钟。

每个 Simulator Event 保存：

```text
turn_id
event_index
in_world_tick
natural_language_text
```

同一 tick 内按 turn sequence 和 event index 排序。Reality、cognition 与 in-world time 在同一个 turn transaction 中提交。

## 7. SQLite Storage

MVP 使用单个 SQLite database 作为 application file format 和 canonical storage container。自然语言内容保存为 `TEXT`；SQLite schema 不表示 RP ontology。

最小逻辑表：

```text
sessions
turns
session_heads
simulator_events
narrative_outputs
simulator_snapshots
character_canon
config
```

必要关系：

```text
turns.parent_turn_id
turns.turn_sequence
simulator_events.event_index
simulator_events.in_world_tick
simulator_snapshots.through_turn_id
sessions.parent_session_id
sessions.fork_boundary_turn_id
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
Simulator Events
Narrative Output
current in_world_tick
session head
usage metadata
```

只有 `COMMIT` 成功后，该 turn 才形成可见历史和 fork boundary。提交失败时整轮失败，不显示 Renderer 输出，也不留下部分 canonical state。

同一 `turn_id` 最多提交一次；同一 `request_id` 的重发返回已有结果或继续原 attempt，不创建第二个 turn。

## 9. Parallel Worlds

`:fork <turn>` 创建新 session，并记录 parent session 和 fork boundary。新 session 的初始 head 指向目标 turn 之前的边界。

构造 fork context 时，Runtime 读取不晚于该边界的最近 Snapshot，再追加到边界为止的 Simulator Events。父 session 不被修改，两个 session 此后分别追加自己的 turn。

## 10. Compaction

Context Builder 在下一轮请求前估算 context draft；达到配置 threshold 时执行 major compaction：

```text
old Simulator Snapshot
+ epoch Simulator Events through turn T
→ new Simulator Snapshot through turn T
```

新 Snapshot 同时包含当前 Reality 和角色 cognition，并保留当前 `in_world_tick`。Compaction 不修改 Character Canon，也不删除 Simulator Archive。

MVP 保留所有旧 Snapshot，不进行 snapshot garbage collection。这样 fork 可以从不晚于目标边界的最近 Snapshot 重建状态。

Compaction 失败时继续使用旧 Snapshot 和原 epoch，不修改 canonical state。由于不存在通用 semantic validator，MVP 只能进行机械检查；进一步验收语义仍是开放问题。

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

* 正常 turn 同时写入两个 Archive 并移动 session head；
* Renderer 失败时没有任何 turn 数据提交；
* 重复 `request_id` 不产生重复 turn；
* 进程在 SQLite commit 前后退出时，恢复结果分别为旧状态或完整新状态；
* fork 不包含目标错误 turn，并继承正确 `in_world_tick`；
* Compaction 后普通 turn 使用新 Snapshot，Archive 原文保持不变；
* debug 命令不创建 turn。

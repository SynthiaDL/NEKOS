# Persistent Generative RP Runtime：Future Plans

本文记录明确不属于第一版范围、但未来可能加入的能力。这里的内容不构成当前 Runtime 的实现要求。

## Capability 与程序化局部规则

未来可以允许世界临时进入由程序规则控制的局部系统，例如：

* D&D combat。
* 安科骰子与 RNG。
* 经济模拟。
* NPC schedule。
* pathfinding。
* 小于 15 分钟的高精度时间、复杂日历与程序化时间调度规则。
* 其他物理或数值模拟。

整个 RP 世界不需要因此整体结构化。程序只在自身规则域内提供确定性结果，开放语义仍由 Simulator 处理。

例如角色开始一局 D&D 时，攻击、伤害和行动顺序可以由规则程序决定；外层 RP 世界仍由 Simulator 维护谁在玩、谁掷出了什么骰子、角色如何反应以及游戏结束后的互动。

原则是：

> 能被可靠程序化求解的局部问题可以交给程序；开放语义长尾仍留给 Simulator。

## Agent 集成

Capability 可以作为 Simulator 的工具存在：

```text
Simulator
    ↓
Capability
    ↓
deterministic result
    ↓
Simulator
    ↓
natural-language world event
```

Capability 在自身规则域内拥有局部 deterministic authority，但显式用户世界操作仍拥有绝对 authority。

## Plugin 与部署

官方高性能 Capability 可以作为 Rust crate 在 Runtime 进程内运行。第三方、不可信或跨语言 Capability 可以运行在独立进程，并通过可序列化、版本化且语义明确的接口通信。

可能的 transport 包括：

```text
in-process call
stdio
Unix socket
WebSocket
HTTP
gRPC
```

第三方扩展不应依赖 Rust ABI。

## Retry、Side Effects 与隔离

Runtime 可以向 Capability 提供 turn ID、operation ID 和幂等调用框架，但第三方 Capability 是否正确避免重复执行以及处理外部副作用，取决于具体实现质量；Runtime 不保证其实际效果具有幂等性。

未来实现前仍需决定：

1. Capability 的确定性结果与 Simulator 输出不一致时，采用拒绝、重试还是纠正流程。
2. 如何区分纯计算工具和具有外部副作用的工具，并定义提交、撤销与重放规则。
3. 第三方 Capability 的文件、网络、密钥、CPU、内存、执行时间和子进程权限。

## Archive Search Index

第一版直接扫描 SQLite 中的 canonical Archive `TEXT`，不建立额外全文索引。

当单个 session 的可搜索 Archive `TEXT` 接近 64 MiB，或历史检索延迟 p95 超过 100 ms 时，可以评估增加 SQLite FTS5。64 MiB 中文与混合文本大致对应一千万级 canonical token，远超第一版需要优先优化的规模。

FTS5 只作为可删除、可重建的派生索引；Simulator Archive 和 Narrative Archive 中的原始 `TEXT` 继续作为 canonical source of truth。索引损坏、tokenizer 升级或 schema 迁移时，应能从 canonical Archive 完整重建。

全文索引只改善关键词、短语和部分 substring 检索速度，不提供通用语义检索或历史冲突裁决。

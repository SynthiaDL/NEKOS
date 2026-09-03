# Persistent Generative RP Runtime：待明确问题

本文记录正式设计文档尚未决定、但会影响实现的问题。这里不预设答案；决定后应将结论写回 `design-draft.md` 或 `mvp-technical-design.md` 的对应章节，并从本文移除。

## 数据表示

1. **程序接口具体格式**
    已确定 Resolved Turn 和其他由程序消费的模型输出必须支持确定性解析以及 required field 的机械检查；仍需选择 JSON Schema、typed tool output 或其他明确语法。

## 运行与恢复

2. **Compaction 语义验收**
    已确定在下一轮 context draft 达到配置 threshold 时触发；输入截止到某个已提交 turn，Reality 与角色 cognition 一起生成新 Compacted State，旧 Compacted State 和 Simulator Archive 均保留，失败时继续使用旧 Compacted State 与原 epoch。仍需决定在没有通用 semantic validator 的前提下，除格式完整、截止 turn、`in_world_time` 等机械检查外，是否以及如何验收新 Compacted State 的语义完整性。

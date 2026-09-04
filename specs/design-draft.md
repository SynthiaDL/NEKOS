# NEKOS Design Draft

## Product direction

NEKOS 是一个由用户推动、角色与世界长期连续存在的持久角色扮演 Runtime。它不以固定大纲的自动小说生成为目标；故事来自用户输入、人物反应与累积历史形成的 emergent narrative。

当前设计选择 transcript-first：先用最少管线验证实际角色扮演质量，再根据真实失败样本增加派生状态、检索或压缩能力。

## Authority

* 用户输入中的 `[...]` 是用户声明的世界事实。
* `*...*` 是人物动作或情绪。
* 带人物名的其余文字是对白。
* Session 的主控人物始终只由用户控制。
* 用户在某轮明确书写的其他人物动作或对白，在该轮也由用户控制。
* Simulator 解析环境及其他人物的后续反应，但不复述或改写用户控制的内容。

Character Canon 描述人物身份、经历、关系、认知边界和行为倾向。它约束 Simulator 与可选 Renderer，但不能由模型输出修改。

## Persistent history

每个 turn 原子保存：

* 原始 user input；
* 最终 Simulator/Renderer response；
* 建议选项；
* 该轮 end time；
* usage；
* parent turn 和 sequence。

下一轮 Simulator 直接看到按时间组织的完整 transcript。历史是 append-only，并沿 Session 的 last-turn parent chain 解释。

## Time

世界时间不与现实时间同步。Session 有 RFC 3339 initial time；每个 turn 有一个 end time。

Simulator 返回 `elapsed_minutes`，Runtime 机械计算 end time。模型不直接生成绝对时间。这使时间、排序、fork 边界和事务一致性都跟随 turn。

## Scene

Scene 是可复用、不可变的起始上下文，由 current time、自然语言 context 和可选 Character Canon 组成。context 可以用多个时间标题表达此前发生的事情，但它不是逐轮派生 timeline，也不伪装成用户 turn。

## Fork

Fork 在一个 turn 之前创建新 Session。新 Session 继承该边界以前的 transcript、时间、Scene、Canon 和主控人物；父 Session 不受影响。父子随后沿各自 last-turn chain 继续。

## Presentation

Simulator 直接输出最终 narrative 和建议选项：

```text
人物名：*动作*对白
```

Renderer 是 opt-in，只能改进措辞、人物口吻、节奏和 option label，不能增加事实、行动、因果或认知，也不能改写 option input。

## Deliberately deferred

目前不维护 timeline、canonical event、world-state snapshot 或 compaction。它们曾导致 Simulator 同时承担表演与数据库事件提取，降低了实际生成质量。

当完整 transcript 在真实使用中达到上下文上限或出现回忆失败时，再用收集到的 session 数据回答：

* 哪些历史必须逐字保留；
* 哪些状态值得结构化；
* 哪种 retrieval 能稳定改善回忆；
* compaction 应如何验收而不产生 state drift。

在此之前不凭空设计额外 pipeline。

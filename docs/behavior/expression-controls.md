# 模型专属表达识别与频率控制

ExpressionTasks 将台词分类与程序统计解耦：模型按配置识别台词特征，程序负责验证证据、统计已提交历史并决定是否触发修复。它仅检查人物台词，不识别动作或旁白，也不承担事实、人设或剧情审校。写作提醒见[写作与审校](writing-and-review.md)，正文桥段重复由[重复修正](repetition.md)处理。

## 配置与扩展

[review.toml](../../review.toml) 中的 `[[expression_tasks]]` 声明稳定唯一的 `id`、`enabled`、`writer_model`、`instructions_files`、`ruleset_file` 和 `context`；[runtime.toml](../../runtime.toml) 的 `expression_tasks.<id>` 为每个实例提供独立的识别模型及完整客户端参数。两个文件的实例集合须完全一致；禁用任务不准备客户端，但仍校验规则集与 Writer 模型匹配。

Writer 模型与识别模型分别独立配置，切换 Writer 时显式选择对应规则集。每个任务独立声明 prompt 与上下文，同一任务批量识别其启用规则。新增类别、人物范围、统计组或调整算法参数仅需修改配置，新增输入数据类型或决策算法则需修改代码。

规则集为显式 `version = 2` JSON，包含 `speakers`、`aliases` 和 `rules`。每条规则声明 `id`、`enabled`、`actors`、`definition`、`repair`、`decision`。人物与组成员须明确列出；`speakers` 使用与规划名册一致的规范人物主名（如“水无月时雨”），正文短称（如“时雨”）通过 `aliases` 映射至规范名，不可覆盖正式名。启动校验会拒绝缺项、未知字段、重复 ID、无效成员、非法窗口或非法概率。

`context` 独立声明 `scene`、`recent_turns`（`0` 表示不附带近期正文）、`include_target_narrative`（是否附带目标回合完整正文）和 `world`（`none` 或 `review`，后者使用[精简审查投影](../architecture/runtime-architecture.md#审查的历史方向投影)）。人物指南仅通过 `instructions_files` 显式引用。

## 分类与缓存

识别单位为“规则 × 人物 × 回合”，同一人物同轮的多段台词合并为一个样本。模型按 `rules` 返回 `rule_id` 与 `results`（每条含 `actor`、`turn`、`present`、`evidence`）。每次请求仅标注一个目标回合（标记为 `current`），历史请求的真实回合 ID 由程序维护。命中结果（`present = true`）必须引用该人物本回合台词的连续原文片段，未命中结果（`present = false`）的 `evidence` 必须为空；未知、缺失、重复的 rule/actor/turn 以及跨人物引用均拒绝。

所有统计组窗口的样本取并集，目标回合台词仅发送一份，各规则明确列出待标人物，未发言人物不计入样本。规则定义不因历史频率而改变，模型也不参与概率计算或修复决策。

缓存由 [ExpressionTasks persistence](../../src/components/expression_tasks/persistence.rs) 管理，使用 `nekos.expression-tasks/v1/…` 命名空间。缓存键包含任务、识别客户端配置指纹、识别指令、人物与别名、规则定义及上下文配置（阈值与修复文案不参与计算）；无稳定 `cache_identity` 的自定义客户端不读写缓存。每条缓存还绑定实际输入来源指纹，修改正文、场景、语境或世界投影后须重新识别。

历史缺失标签按目标回合分别补识别，仅附带当时可得的此前正文与该回合已保存的世界投影（若要求世界投影但目标存档不存在则直接报错）。当前初稿的标签仅在正文未改动且成功提交到预期回合时才写入缓存；返修后文本发生变化时丢弃旧标签，后续按已提交事实补识别。由于当前请求与提交后历史请求的语境可能不同，同一回合可能会在后续补识别中再次触发一次识别。

## 回合统计与修复

`always` 模式在当前命中时直接要求修复，不做历史统计。`frequency` 模式在配置中显式声明 `personal`（`disabled` 或 `enabled` 参数）和 `groups`（`[]` 表示无追加组）。加载时 `personal` 按规则 `actors` 展开为单成员组，运行时统一按组处理（生成组与具名组使用不同的类型标识，同名不冲突）。

每组独立声明 `id`、`actors`、`horizon`、`speaking_turn_window`、`minimum_samples`、`allowed_hits`、`probability_step`、`eligibility`：

- `horizon` 与审校历史选择共用同一类型（`"full"` 表示完整历史，`1..=1000` 表示先将检索范围限定在最近若干剧情回合），再从中取最近 `speaking_turn_window` 个**至少一名组员实际发言的已提交回合**。
- 同轮多人发言只计一个样本，至少一名组员命中计一次命中；未命中但有人发言的回合正常占窗口并挤出旧命中，全组沉默的回合不占窗口。`minimum_samples` 与 `allowed_hits` 均不得超过 `speaking_turn_window`。
- `eligibility` 为 `current_member` 或 `historical_occurrence`（后者仅对本人在该组窗口历史中也曾命中的成员施加组概率）。

各组达到 `minimum_samples` 后，触发概率为 `min(1, max(历史命中次数 - allowed_hits, 0) × probability_step)`（历史计数不含当前候选）；否则概率为 0。多个适用组分别计算后取最大概率，同一边界/任务/人物/规则只抽签一次。仅当随机抽中禁止（`forbid`）且当前命中时才要求修复；若抽中禁止但当前未命中，该禁止结果仍作为返修保留约束，防止返修其他问题时新引入该表达。

修复文案直接来自规则定义，引用当前人物原句，不将规则转嫁给其他角色或要求未命中人物补演。Workflow 并行调度表达任务、独立审校与重复修正，并统一合并修订要求；表达抽签在同轮返修时不重抽。

## 推荐配置与验证

完整推荐配置维护在 [Argon 规则集](../../prompts/review/argon-expression-rules.json)：前三类使用个人频率控制（调度类另有全员组），技术腔使用香草个人窗口，揭短为 `always`。单位统一为组内发言回合，多人组不按同轮命中人数累加；触发频率尚待真实会话校准。

配置重构的动因、迁移版本与取舍见[表达任务配置决策](../decisions/expression-task-configuration-proposal.md)，当前配置契约见[配置与装配](../architecture/configuration.md)。

离线验证覆盖配置/绑定边界、个人与组回合计数、沉默窗口、重叠组、分类覆盖与证据、历史语境隔离、缓存失效以及动态实例触发返修（Mock 客户端测试仅验证协议与调度，实际误报率、自然度与延迟需线上实测）。离线识别工具 `expression_task_probe` 复用生产请求构造与输出校验，不访问玩法数据库，详见[工具说明](../../tools/README.md)。

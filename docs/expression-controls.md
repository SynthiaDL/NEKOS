# 模型专属表达识别与频率控制

ExpressionTasks 将台词分类和程序统计分开：模型按配置识别，程序验证证据、统计已提交历史、确定是否修复。当前不识别动作或旁白，不承担事实、人设或剧情审校，也不补演缺失的关系表现。正文桥段重复仍由 [重复修正](repetition.md) 独立处理。

## 配置与扩展

[review.toml](../review.toml) 的 `[[expression_tasks]]` 声明稳定唯一 ID、enabled、writer_model、instructions_files、question_file、ruleset_file 和 context；[runtime.toml](../runtime.toml) 的 `expression_tasks.<id>` 为每个实例提供独立的识别模型及完整客户端参数。两个文件的实例集合须一致；禁用任务不准备客户端，但仍校验完整规则及 Writer 模型匹配。自定义 Orchestrator 装配只接受启用任务的精确客户端集合。

Writer 模型身份和识别模型身份分别指定。切换 Writer 时显式选择针对该模型的完整规则集，禁止按模型家族猜测、默认继承或自动回退。每个任务独立声明 prompt 和上下文；同一任务批量识别其启用规则，不按规则名称分流。新增类别、人物范围、统计组、既有算法参数或另一个识别任务仅需配置；新输入数据类型或新决策算法仍需代码变更。

规则集为显式 version 2 JSON，包含 speakers、aliases、rules。每条规则声明 id、enabled、actors、definition、repair、decision。人物和组成员明确列出；空名单不代表全员。speakers 直接使用与规划名册一致的规范人物名（如“水无月时雨”），正文短称（如“时雨”）通过 aliases 指向已声明规范人物名，不允许覆盖正式名；启动校验要求 speakers 直接属于规划人物名册。缺项、未知字段、重复 ID、无效成员、窗口和概率在启动时拒绝。

context 独立声明 scene、recent_turns、include_target_narrative 和 world。recent_turns=0 表示不加近期正文；include_target_narrative 控制是否附带目标回合完整正文；world 为 none 或 review，后者使用 [精简审查投影](runtime-architecture.md#审查的历史方向投影)。人物指南仅通过 instructions_files 显式引用。纯分类 prompt 不包含综合审校或提案否决职责。

## 分类与缓存

单位为“规则 × 人物 × 回合”，同人同轮多段台词合为一个样本。模型按 rules 返回 rule_id/results，每个 result 为 actor、turn、present、evidence。每次请求只标一个目标回合，用 current 标记；历史请求的真实回合身份由程序保存，不让模型重新关联。肯定结果必须引用该人物本回合台词的连续原文片段；否定结果 evidence 为空。未知、缺失、重复的 rule/actor/turn 以及跨人物证据均拒绝。

所有统计组窗口的样本取并集，目标回合中的台词只发送一份，各规则明确列出待标人物。沉默人物不产生阴性样本。规则定义不因历史频率而改变；模型不决定概率或修复。

缓存由 [ExpressionTasks persistence](../src/components/expression_tasks/persistence.rs) 管理，使用 `nekos.expression-tasks/v1/…` 新命名空间。指纹包含任务、识别客户端配置身份、识别指令、人物与别名、定义及上下文配置；阈值和修复文案不进入识别身份。没有稳定 cache_identity 的自定义客户端不复用或写识别缓存。每条缓存另绑定实际输入来源指纹；修改正文、场景、语境或世界投影后重新识别，不能只凭回合 ID 复用。

历史缺失标签按目标回合分别补识别，只附当时可得的此前正文和该回合已保存世界投影，不把未来剧情带入旧台词分类。要求世界投影但目标存档不存在时明确失败，不以当前状态代替。缓存覆盖不全时重新识别该回合所需标签。当前初稿的标签只有在正文未改变并成功提交到预期回合时才缓存；返修后不同正文的标签丢弃，后续按已提交事实补识别。当前请求与提交后历史请求的语境不同也可能导致一次补识别，不声称每个回合永远只识别一次。

## 回合统计与修复

`always` 对当前命中直接要求修复，无历史统计。`frequency` 在配置文件中显式声明 personal 和 groups：personal 为 disabled 或 enabled 的完整参数；groups=[] 表示不追加具名组。加载时 personal 按规则 actors 展开为单成员组，运行时只保留组，采样和概率计算没有个人专用分支。生成组和具名组使用不同的类型身份，即使名称相同也不会冲突。

每组独立声明 id、actors、horizon、speaking_turn_window、minimum_samples、allowed_hits、probability_step、eligibility。horizon 与审校历史选择共用同一类型表示：`"full"` 表示完整历史，`1..=1000` 正整数表示先将可检索范围限制在最近若干剧情回合；再从该范围取最近 speaking_turn_window 个**至少一名组员实际发言的已提交回合**。同轮多人发言只计一个样本，至少一名组员命中就计一次命中。同轮多人命中不叠加，未命中但有人发言的回合正常占窗口并挤出旧命中；全组沉默的回合不占窗口。minimum_samples 和 allowed_hits 均不得超过 speaking_turn_window。单成员组自然得到个人发言回合统计。

eligibility 为 current_member 或 historical_occurrence。后者只对本人在该组窗口历史中也曾命中的成员施加组概率；前者无需该历史条件。全员只是一个明确列出所有人物的组，双子等局部组使用相同代码。组成员必须属于规则 actors，可有重叠组。

各范围达到 minimum_samples 后，概率为 `min(1, max(历史命中次数 - allowed_hits, 0) × probability_step)`，否则为零。适用组分别计算，取最大概率；同一边界/任务/人物/规则只抽一次，不因多个组叠加抽签。历史计数不含当前候选。只有抽到禁止且当前命中才要求修复；否则禁止结果可作为返修保留约束，避免修其他问题时新引入该表达。

修复文案来自规则，引用当前人物原句，不把相同功能转交别的角色，不要求未命中的人物补演。workflow 并行安排表达请求、独立审校与重复修正，统一记录识别/决定阶段并合并修订要求；表达组件不自行进入返修循环，返修仍经 verification 和 continuity。表达抽签在同轮返修时不重抽。

## 当前初始参数与迁移

完整推荐配置只维护在 [Argon 规则集](../prompts/review/argon-expression-rules.json)。前三类使用个人频率控制，调度另有全员组；技术腔使用香草个人窗口，揭短为 always。迁移保留原有窗口与额度的数字作为初始值，但单位统一改为组内发言回合，多人组也不再按同轮命中人数累加，不能视为与旧方案等效；触发频率尚待真实会话校准。

配置初始在 runtime v5 / review v3 引入任务实例和对应模型映射（删除旧 expression_frequency、expression_style、expression_style_monitor、expression_frequency_recognition、expression_style_recognition 段），并在 review v4 / 规则集 v2 将 context 的 `candidate` 改为 `include_target_narrative`，把规则参数统一为 `horizon`（`"full"` 或 `1..=1000`）、`speaking_turn_window`、`allowed_hits`、`probability_step`，同时将规范人物名对齐至 `"水无月时雨"`。旧字段与旧版本拒绝，不静默保留兼容别名。显式 groups 也须补齐 horizon；当前推荐组明确使用 `"full"`，不从 personal 继承。规则和 prompt 使用独立文件，旧标签保存在旧命名空间，不按新协议读取；正文及世界存档不迁移。新抽签命名空间改变新运行随机序列，不复现旧逐轮结果。

验证包含配置/绑定边界、个人与组回合计数、沉默窗口、重叠组、分类覆盖与证据、历史语境隔离、缓存失效以及动态实例触发返修。假客户端测试验证协议和调度，不能证明合并后的误报率、自然度或延迟改善。离线识别工具 `expression_task_probe` 使用生产请求构造和输出校验，不访问玩法数据库；具体参数见 [工具说明](../tools/README.md)。

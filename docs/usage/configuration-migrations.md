# 配置迁移参考

本文保留已采用的旧配置转换说明。当前版本及完整字段约束以[配置与装配](../architecture/configuration.md)和跟踪的 TOML 文件为准；旧文件不会因本文列出转换步骤而被运行时自动接受。跨版本升级须完成所有相关字段调整，不能把中间版本示例当作当前完整配置。

## 配置文件与窗口归属

旧版本及旧配置结构不再接受。迁移至 runtime v4 时：删除 `prompt_config`，完整声明 `planning_config`、`writing_config`、`review_config`；把原 `[workflow]` 移入 runtime；原 `[planner]` 和 `[drama_designer]` 移入 planning，原 `[writer]` 和 `[revision]` 移入 writing v1，原 `[corrector]` 的内容移入 review v2 的根表。review 的审校列表及 `[revision_continuity]` 中的 `name` 改为 `id`，保留原文本值；review v1 及 `name` 字段明确拒绝，不提供别名。

迁移 planning v1 至 v2 时，把 `[drama_designer.input_windows]` 整表移到 `[planner.input_windows]`，并声明 `version = 2`；各功能的窗口值保持原值。Background 的输入范围属于规划配置，可独立于 Drama 运行。writing 继续声明 `version = 1`，review 继续声明 `version = 2`。若文件目录改变，显式调整相对资源路径。原 `prompts.toml` 已移除，不保留旧入口或兼容解析。模型绑定和后端表的形状不变。

## 普通 Opening 退出

runtime v6 → v7、planning v5 → v6：将普通 opening、opening_review、opening_revision 的客户端及功能配置改为 comedy、comedy_review、comedy_revision，opening_review_enabled 改为 comedy_review_enabled，opening_comedy 改为 facet_comedy；prompt 改用 `prompts/planning/comedy*.md`。旧配置明确拒绝，不推断或继承新功能设置。业务策略是新 facet 各自抽签、同轮合并生成，未命中不再调用普通 Opening。

## Planner Metrics 退出

移除 Planner Metrics 后，删除 runtime 的 `[planning.metrics]`、planning 的 `planner.instructions_files.metrics`、`planner.input_windows.metrics`，以及 `intervention.window`、`minimum_samples`、`persona_pressure`。旧字段明确拒绝；其他功能配置不继承或替代 Metrics 设置。配置版本保持原值，完整配置随代码更新；存档另按 v20 规则迁移。

## 表达任务迁移：runtime v5 / review v3

现有两个固定表达入口已由可配置任务实例替代；旧 runtime v4 / review v2 不能直接加载。runtime 删除 expression_frequency 和 expression_style，新增完整 `expression_tasks.<id>` 模型绑定；review 删除旧频率/风格及 recognition 段，新增 `[[expression_tasks]]`。字段、按回合统计、组规则、缓存与初始参数以 [表达控制](../behavior/expression-controls.md) 为权威说明。每个任务及每条规则的配置均完整显式，不继承另一实例。禁用仍加载并校验规则资源与 Writer 模型匹配，但不准备模型客户端。

## 后续功能演进

表达任务、后端隔离、外生环境、独立 Options 与喜剧双模态的采用范围和版本转换分别见[设计决策索引](../decisions/README.md)。业务存档版本及加载转换另见[存储迁移参考](storage-migrations.md)，不与配置版本混用。

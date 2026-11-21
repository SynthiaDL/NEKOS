# 配置迁移参考

本文记录已采用的历史配置升级路径。当前版本及完整字段约束以[配置与装配](../architecture/configuration.md)和仓库中的 TOML 文件为准；运行时仅接受当前版本的配置格式，跨版本升级须完成所有相关字段调整。

## 配置文件与窗口归属

旧版本及旧配置结构均已停止支持。迁移至 `runtime v4` 时：删除 `prompt_config`，显式声明 `planning_config`、`writing_config`、`review_config`；将原 `[workflow]` 移入 runtime，原 `[planner]` 与 `[drama_designer]` 移入 planning，原 `[writer]` 与 `[revision]` 移入 writing v1，原 `[corrector]` 内容移入 review v2 根表。review 的审校列表及 `[revision_continuity]` 中的 `name` 改为 `id` 并保留原文本值（`review v1` 及 `name` 字段均会报错）。

迁移 `planning v1` 至 `v2` 时，将 `[drama_designer.input_windows]` 整表移至 `[planner.input_windows]` 并声明 `version = 2`（各功能窗口值保持不变，Background 输入范围可独立于 Drama 运行）；`writing` 声明 `version = 1`，`review` 声明 `version = 2`。若文件目录调整，须同步修正相对资源路径。原 `prompts.toml` 已移除，模型绑定与后端表结构保持不变。

## 普通 Opening 退出

`runtime v6 → v7`、`planning v5 → v6`：将普通 `opening`、`opening_review`、`opening_revision` 的客户端及功能配置改为 `comedy`、`comedy_review`、`comedy_revision`，`opening_review_enabled` 改为 `comedy_review_enabled`，`opening_comedy` 改为 `facet_comedy`；prompt 改用 `prompts/planning/comedy*.md`。新策略下各新 facet 各自抽签、同轮合并生成，未命中时不再调用普通 Opening。

## Planner Metrics 退出

移除 Planner Metrics 时，删除 runtime 中的 `[planning.metrics]`、planning 中的 `planner.instructions_files.metrics`、`planner.input_windows.metrics`，以及 `intervention.window`、`minimum_samples`、`persona_pressure`。配置版本号保持不变，存档另按 v20 规则迁移。

## 表达任务迁移：runtime v5 / review v3

两个固定表达入口已替换为可配置任务实例（旧 `runtime v4` / `review v2` 无法加载）：runtime 删除 `expression_frequency` 与 `expression_style`，新增独立的 `expression_tasks.<id>` 模型绑定；review 删除旧频率/风格及 recognition 段，新增 `[[expression_tasks]]`。字段、回合统计、组规则、缓存与初始参数见[表达控制](../behavior/expression-controls.md)。禁用状态下仍校验规则资源与 Writer 模型匹配，但不准备模型客户端。

## 审校世界状态开关与共享基线作用域：review v5 → v6 → v7

`review v5 → v6`：为每项 `[[audits]]` 新增必填字段 `world`（`"none"` 或 `"review"`），用于显式控制该审校是否接收世界状态与提案目录。

`review v6 → v7`：为 `[verification]`、`[revision_continuity]` 与每项 `[[audits]]` 新增必填字段 `task_instructions_files`（列表，无独立尾部任务指令时写 `[]`）与 `ephemeral_base_scope`（`"none"` 或共享基线作用域名，如 `"review_full"`），用于在支持 `ephemeral fork` 的后端上共享长历史前缀并保持各任务配置独立（旧 `review v6` 会直接报错）。

## 后续功能演进

业务存档版本及离线迁移见[存储迁移参考](storage-migrations.md)。

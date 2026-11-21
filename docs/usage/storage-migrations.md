# 存储迁移参考

本文记录仍受支持的历史布局与业务文档转换步骤。当前格式与读写契约以[持久化](../architecture/persistence.md)为准，数据库升级的操作步骤见[迁移工具](../../storage-migrate/README.md)；所有历史转换由该工具显式完成，主程序只读取当前格式。

## v8 持久化基线与 CLI 审计列

数据库基线 v8（`migrate_v7_to_v8`）为 `generation_stages` 表新增三个可空审计列：`cli_version TEXT`（外部 CLI 版本号）、`instructions_bytes INTEGER`（系统指令字节数）与 `session_reused INTEGER`（物理会话是否复用标记）。`v7 → v8` 迁移为历史阶段行统一保留 `NULL`（不伪造未知历史值）；当前业务文档格式为 Planning v28 与 Narrative v2，升级流程与备份规则与下述基线迁移一致。

## v7 持久化基线与 v27 规划状态

数据库基线 v7 要求全部当前读集完成显式迁移，不能仅升级表结构。Planning v16–v26 转为 v27，Narrative v1 转为 v2，已有 v2 中省略的时间字段与历史 `Usage` 缺失统计字段也会规范化。即使数据库布局已是最新，`check` 仍会检查数据升级需求。

Planning v27 删除了历史活动重核标记及模型协议。待复核活动默认拒绝迁移，只有显式传入 `--reset-unverified-activities` 才清空其活动与场景记录并保留已识别游标；工具会报告有损重置，迁移前备份保留原始数据。已确认活动不受影响。

v16–v18 的关系基线原取每个可见提交边界。迁移时会根据升级前快照及 parent 链，为继承这些旧状态的提交边界物化当前文档以保持原读取结果（涵盖历史祖先、多层 fork、空 fork 与初始文档，tombstone 不填补），这可能增加数据库体积。

升级会失效旧准备结果、后端原生会话/前缀缓存、ExpressionTasks 标签缓存及已退役的 balance 派生数据；Options、正文、Writer 原生响应及诊断会保留。`Usage` 缺字段补零仅保留兼容语义。工具检查范围、备份与事务限制见[持久化](../architecture/persistence.md#版本与迁移)。

## SQLite 历史布局与数据修复

- **布局 v6**：为 `generation_attempts` 表增加非空列 `kind TEXT NOT NULL`（无 SQL 默认值，插入时显式传入 `"turn"` 或 `"options"`；`v5 → v6` 迁移在备份后为历史记录回填 `'turn'`）。
- **布局 v5**：为 `generation_stages` 表增加可空列 `input TEXT`，记录模型调用阶段的动态 `request.input` 文本（不含静态 `instructions`、`schema` 与 `logical_context` 历史消息）；本地诊断/抽签阶段及从 v4 迁移的历史阶段保持为 `NULL`。
- **布局 v4**：将准备结果表 `activity_planner_steps(run_key, step_index, request_json, output_json)` 收敛为单键 `prepared_results(run_key, request_json, output_json)`（对 v2/v3 旧库保留 `step_index = 0` 的结果），并将 `scenes.in_world_time` 重命名为 `scenes.initial_time`、`generation_stages.provider` 重命名为 `generation_stages.backend`。
- **布局 v3**：将 `initial_documents` 和 `commit_documents` 中的 `nekos.world` 标识统一改为 `nekos.planning`（涵盖所有分支、初始状态及 tombstone；若同一边界同时存在新旧标识，唯一键冲突会使事务回滚）。
- **布局 v2**：删除 `scenes.character_canon` 列和会话 `character_canon` 表（显式 v1 旧库在最终事务中删除这两处数据、清空旧准备结果及会话/前缀缓存，再依次完成 v3 与 v4 转换；移除的文本可从迁移前备份恢复）。

历史转换按原有顺序与事务边界执行，并通过具名 marker 避免重复运行。迁移整体不保证单事务原子性；若某阶段失败，应保留错误信息与完整备份再排查恢复。已知历史转换包括：

- `component-documents-v1`：将已有数据导入 `initial_documents`、`commit_documents` 并保留原版本。
- `canonical-scene-layout-v1`：备份并重建场景布局，校验外键并原子记录 marker。
- `narrative-newlines-and-history-v1`：转换旧正文中的字面换行转义，备份受影响原文及原生 Writer 响应并使相关历史/缓存失效（不删除远端 provider 会话或缓存）。

当原生响应与终稿不一致时不能恢复进活跃 Writer 历史；缺失原生响应时可由已提交正文构建历史。若需恢复旧文本，须先停止 runtime 并备份数据库，再在事务中恢复选定 narrative 文档并使对应原生响应与缓存失效。

验证入口：[迁移工具](../../storage-migrate)、[document_migration](../../tests/document_migration.rs)、[history_migration](../../tests/history_migration.rs)、[runtime commit](../../tests/runtime/commit.rs)、[runtime history](../../tests/runtime/history.rs)。历史数据库 fixture 独立构建旧布局并经显式迁移后验证可见性。

## 早期规划状态转换

历史 v16 规划状态迁移将历史否决记录的逗号拼接 `source` 转为 `sources` 列表（仅在 `storage-migrate` 中处理，若旧标签本身含逗号则按历史编码拆分）；Opening/Setup/Payoff 的归档 JSON 结构保持不变，加载后提案变体同时持有对应内容及所有者。

v16 → v17 在离线转换时移除内部抽签历史、未选中计数、拓扑调整与方向的拓扑标志，保留人物侧面实际出现、压力、事件、hook、live 方向及其 opening、标识和来源链。可靠的旧双人/多人活动按事实投影到 `activities` 并保留已知计时；没有可靠时长的旧结构不生成估计值。

旧版重复证据游标仅存在于历史迁移链中，并在 v20 移除。

## 独立关系取向状态

v17 → v18 在离线工具中增加 `relationships` 状态，保存已检查正文进度、每组未实际实现机会数、证据游标，以及绑定提交轮次的一次性选择和诊断。初始正文进度与已推进轮次取实际可见提交边界，累计和选择为空；初始文档无提交元数据时使用既有 gameplay 窗口及识别进度推导基线。

v18 须显式包含该字段（缺失或损坏时拒绝默默恢复）；关系计数与最终正文共用提交事务，fork 仅继承可见祖先状态。旧选择仅对其绑定轮次的 Writer/Review 投影可见，重放或继续会话时不自动延续。

## v19 活动保护与方向记账迁移

v18 → v19 移除方向和 facet 的人物硬保护字段：已展开方向转入 `ended` 历史集合，保留原方向、来源标识、逐项表现证据和未落实项；未展开的 pending 提案仍待处理。实际事件、愿望、承诺与原始正文均不改写。

由于旧活动可能将提出请求误记为实际开始，该转换步骤会标记 `activities.recheck_required`；该中间字段随后在 v27 转换中默认拒绝或按 `--reset-unverified-activities` 处理，新产物不包含该字段。

## v20 移除 Planner Metrics

v19 → v20 删除 `metrics`、`window_turns`、`persona_evidence_floor` 与 `persona_evidence_watermarks`，清空旧调度 `last_trace`。由于旧 `pressure` 混合了基础贡献与重复贡献，此处一次性重置为零，此后累计值正常保留。事件、hooks、方向及来源、活动计时、facet 出现记录、独立关系计数与历史正文均保持不变。

## v21 方向命名收敛、侧面快照精简与候选 ID 规范化

v20 → v21 在离线迁移工具中完成三项语义对齐：

1. 将 `directions`、`pending_allocation.direction` 与 `ended[].direction` 中的内嵌核心键 `episode` 重命名为 `direction`，将 `replaced[].episode_id` 及 `last_trace.assessment.reviews[].episode_id` 重命名为 `direction_id`（v21 解码对上述结构体启用 `deny_unknown_fields`）。
2. `Selection.facet` 收窄为不含抽样池 `profiles` 的 `SelectedFacet`，剥离已存档 selection 与 `last_trace.realizations` 中冗余内嵌的 `facet.profiles`。
3. 将历史实验批次前缀（`four_facets:*`、`next_five:*`、`chocola:*`）及三段式双向后缀（`azuki_coconut:*:*`、`maple_cinnamon:*:*`）统一重映射为 `<actor>_<counterpart>:<slug>`，覆盖已存档方向 selection、`last_trace` 以及 `relationships.choice` / `relationships.trace`。

## v22 普通 Opening 退役

v21 → v22 在离线转换时清除 live directions 的普通 opening，保留人物、facet/scale、人物特质、来源与 evidence，实际事件、历史方向归档、伏笔与 payoff 不变。同时删除 `pending_allocation` 字段，若旧快照仍有待安装分配则显式转为无引子方向（遇到重复 ID、占用冲突或非法分配时拒绝迁移）。

## v23 结构化喜剧切入点与旧 Opening 清理

v22 → v23 将规划状态文档升级至 **v23**（v16–v22 链式迁入，v15 及更早版本拒绝）：

1. 清除旧快照 `drama.directions[].opening` 与 `drama.ended[].direction.opening` 中的旧版 `Opening` 载荷（统一置为 `null`），保留各方向的 `core`、人物、侧面、人物特质、证据与退出记录。
2. 过滤移除 `drama.creative.proposal_rejections` 中仅针对旧版 `kind == "opening"` 的历史否决归档条目，保留所有 `setup` 与 `payoff` 否决记录、实际事件及伏笔 hook。
3. 领域类型仅保留当前字段（方向使用 `ComedyOpening`，`Payoff` 继续使用 `Opening`），严格拒绝格式损坏或缺失必填字段的旧快照。

## v24 反应式吐槽与连续笑点状态

v23 → v24 将规划状态文档升级至 **v24**（v16–v23 链式迁入，v15 及更早版本拒绝）：

1. 为 `drama.creative` 显式补齐初始状态：`reactive_cooldown_remaining = 0`、`selected_comedy_beat = null`、`running_gag = null`、`ended_running_gags = []`，保留既有方向、实际事件、伏笔、人物特质与提案拒绝记录。
2. `v24` 反序列化通过 `TryFrom` 严格校验 `selected_comedy_beat` 与 `running_gag`（含状态枚举、`actors`、`prior_beats`、`end_reason`）的完整性与一致性。

## v25 环境多样性状态

v24 → v25 将规划状态文档升级至 **v25**（v16–v24 通过 `migrate_v24_to_v25` 链式迁入，v15 及更早版本拒绝；该步不改变表列，但仍须显式运行 `nekos-storage-migrate`）：

1. 为 `drama.creative` 显式初始化环境多样性状态：`environment_pressure = 0.0`、`environment_cooldown_remaining = 0`、`selected_environment = null`、`pending_environment_review = null`、`recent_realized_environments = []`，保留既有方向、实际事件、伏笔、`RunningGag`、人物特质、关系计数与提案拒绝记录。
2. `v25` 反序列化通过 `TryFrom` 严格校验有限非负 `environment_pressure`、`selected_environment` 非空白字段及 `1..=2` 条 `sensory_details`。

## v26 双模态喜剧节拍与反应式冷却移除

v25 → v26 将规划状态文档升级至 **v26**（v16–v25 通过 `migrate_v25_to_v26` 链式迁入，v15 及更早版本拒绝；该步不改变表列，但仍须显式运行 `nekos-storage-migrate`）：

1. 移除 `drama.creative.reactive_cooldown_remaining`（同步从 `CreativeState` 移除该字段）。
2. 对 `drama.creative.selected_comedy_beat`：读取并移除外层布尔 `"closing_beat"`，将内嵌 `opening` 的 `"mode"` 设为 `"closing"`（`closing_beat == true`）或 `"volley"`（`closing_beat == false`），并将 `"sample_line"` 重命名为 `"key_line"`。
3. 对 `drama.directions[].opening`、`drama.ended[].direction.opening` 以及 `drama.creative.proposal_rejections[].original.content`（当 `kind` 为 `"opening"` | `"reactive_comedy"` | `"comedy_escalation"` 时）：将 `"sample_line"` 重命名为 `"key_line"`，按 `gag_premise` 是否为非 `null` 字符串确定性写入 `"mode": "volley"` 或 `"closing"`（原非空字符串 `"foil_or_ally"` 保留为字符串）；缺失必需字段或类型非法时返回 `IncompatiblePlanningState`。
4. `v26` 反序列化启用严格 `#[serde(deny_unknown_fields)]`，并在 `TryFrom` 中校验 `mode`、`gag_premise` 及非空白字段的不变量（存量历史含前缀台词经无损迁移后允许保留）。

## v28 待机人物愿望状态

`v27 → v28`（`migrate_v27_to_v28`，链式支持 `v16–v27`，`v15` 及更早版本拒绝；不改变 SQLite 表列，但主程序只读 v28）：

1. 为 `drama.creative` 显式初始化待机人物愿望状态：`wishes = []`、`selected_wish = null`、`wish_pressure = 0.0`、`wish_cooldown_remaining = 0`、`last_wish_generation_turn = null`，同时保留全部既有方向、实际事件、伏笔、`RunningGag`、环境状态、人物特质、关系计数与否决档案。
2. `v28` 反序列化启用严格 `#[serde(deny_unknown_fields)]`，并校验有限非负 `wish_pressure`、非空白愿望字段、`wish` 不超过 55 字以及 `selected_wish` 与 `wishes` 状态的一致性。

## v29 伏笔空候选退避状态

`nekos.planning` 文档从 `v28` 迁移至 `v29`：

1. 为 `drama.creative.hooks` 中每条已有伏笔补齐 `payoff_backoff_until_turn: null`（空候选退避截止回合号）；
2. `v29` 校验每条 hook 的 `payoff_backoff_until_turn` 为 `null` 或非负整数，避免返回空候选的 ready hook 在后续回合连续独占调度槽位。

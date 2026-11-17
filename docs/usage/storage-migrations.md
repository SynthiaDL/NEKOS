# 存储迁移参考

本文记录仍受支持的历史布局与业务文档转换。旧字段只描述迁移输入，当前格式和读写契约以[持久化](../architecture/persistence.md)为准。数据库升级的执行步骤见[迁移工具](../../storage-migrate/README.md)；所有历史转换由该工具显式完成，主程序只读取当前格式。

## v7 持久化基线与 v27 规划状态

数据库基线 v7 要求全部当前读集完成显式迁移，不能只升级表结构。Planning v16–v26 转为 v27，Narrative v1 转为 v2；已有 v2 的省略时间字段与历史 Usage 缺失统计字段也会规范化。`check` 报告数据升级需求，即使数据库基线已经当前也不跳过数据检查。

Planning v27 删除历史活动重核标记及模型协议。待复核活动默认拒绝迁移，只有显式传入 `--reset-unverified-activities` 才清空其活动/场景记录并保留识别水位；工具报告有损重置，迁移前备份保留原始数据。已确认活动不清空。后续正常识别不补完历史迁移，也不能引用被移除的延续索引。

v16–v18 的关系基线原本取每个可见提交边界。迁移根据升级前快照及 parent 链，为继承这些旧状态的提交边界物化当前文档，以保持原读取结果；历史祖先、多层 fork、空 fork 与初始文档一并处理，tombstone 不填补。这可能增加数据库体积。

升级失效准备结果、后端原生会话/前缀缓存、ExpressionTasks 标签缓存及退役 balance 派生数据；Options、正文、Writer 原生响应及诊断保留。用量缺字段补零只保留原兼容语义，不等于恢复未知真实计量。工具检查范围、备份与事务限制见[持久化](../architecture/persistence.md#版本与迁移)。下面各节仅描述离线工具内部的历史转换步骤，最终产物统一为当前版本。

## SQLite 历史布局与数据修复

布局 v6 为 `generation_attempts` 表增加非空列 `kind TEXT NOT NULL`（无 SQL 默认值，插入时显式传入 `"turn"` 或 `"options"`；`nekos-storage-migrate` 的 `v5 → v6` 迁移在备份后为历史记录回填 `'turn'`）。
布局 v5 为 `generation_stages` 表增加可空列 `input TEXT`，记录模型调用阶段的动态 `request.input` 文本（不含静态 `instructions`、`schema` 与 `logical_context` 历史消息），本地诊断/抽签阶段以及从 v4 迁移的历史阶段保持为 `NULL`。
布局 v4 将准备结果表 `activity_planner_steps(run_key, step_index, request_json, output_json)` 收敛为单键 `prepared_results(run_key, request_json, output_json)`（对 v2/v3 旧库保留 `step_index = 0` 的准备结果），并将 `scenes.in_world_time` 重命名为 `scenes.initial_time`、`generation_stages.provider` 重命名为 `generation_stages.backend`。布局 v3 将 `initial_documents` 和 `commit_documents` 中的 `nekos.world` 标识统一改为 `nekos.planning`，涵盖所有分支、初始状态及 tombstone；payload、文档版本和提交关系保持不变。转换由离线迁移工具在最终事务中执行，runtime 只读写当前标识与列名，不做双名称回退。若同一边界同时存在新旧文档标识，唯一键冲突使事务回滚，不覆盖任一记录。迁移前自动备份，失败不发布新版标记；重复执行当前版本不再转换。

布局 v2 已移除 `scenes.character_canon` 列和会话 `character_canon` 表。显式 v1 旧库由独立工具在最终事务中删除这两处数据、清空旧准备结果及会话/前缀缓存，再依次完成 v3 文档标识转换与 v4 表列收敛，检查布局与外键后升级为当前版本；不重跑未标版本旧库的历史导入。backend 会话和前缀缓存随上下文变化清空时不删除远端资源。场景其他字段、会话关联及文档保留，移除的文本可从迁移前完整备份中恢复。

历史转换保留原有顺序与各阶段的事务边界，具名 marker 避免重复执行。迁移整体不保证单个事务原子性；失败时可能已有前序阶段完成，应保留错误和完整备份，再检查数据库状态或从备份恢复。已知历史转换包括：

- `component-documents-v1` 将已有数据导入 `initial_documents`、`commit_documents`，保留其版本。旧业务表仍是历史数据；导入不代表旧世界版本变为受支持。
- `canonical-scene-layout-v1` 备份并重建场景布局，检查外键并原子记录 marker。日常导入只有当前布局一种写法。
- `narrative-newlines-and-history-v1` 转换旧正文中的字面换行转义，备份受影响原文及原生 Writer 响应，并使相关历史/缓存失效。合法字面反斜杠也可能受影响，因此备份是恢复依据；marker 防止再次运行迁移时重复转换。不会在远端删除 provider 会话或缓存。

原生响应与终稿不一致时不能恢复进活跃 Writer 历史；缺失原生响应时可以由已提交正文构建历史。若需恢复旧文本，应先停止 runtime 并备份数据库，再在事务中恢复选定 narrative 文档、使相应原生响应及派生/会话缓存失效，保留迁移 marker。具体表结构和迁移行为以源码与迁移测试为准。

验证入口：[迁移工具](../../storage-migrate)、[document_migration](../../tests/document_migration.rs)、[history_migration](../../tests/history_migration.rs)、[runtime commit](../../tests/runtime/commit.rs)、[runtime history](../../tests/runtime/history.rs)。历史数据库 fixture 独立建立旧布局，先显式迁移，再由 runtime 验证文档、正文历史及分支可见性；不通过新库生成历史表来模拟旧库。

## 早期规划状态转换

历史 v16 规划状态迁移还将历史否决记录的逗号拼接 `source` 转为 `sources` 列表。该转换集中在 `storage-migrate` 的 Planning 转换模块；当前内存记录和模型输出不经过兼容归一化。已存在的旧字符串只能按其历史编码拆分，无法恢复旧标签本身含逗号时的歧义；新记录按完整标签保存。Opening/Setup/Payoff 的归档 JSON 形状保持不变，加载后提案变体同时持有对应内容及所有者，不能独立设置相互冲突的 kind 与内容。

v16 → v17 在离线转换时移除内部抽签历史、未选中计数、拓扑调整和方向的拓扑标志。人物侧面实际出现、压力、事件、hook、live 方向及其 opening、身份和来源链保留。可靠的旧双人/多人活动按事实投影到 `activities`，保留已知计时，但不再按组合建立连续性；没有可靠时长的旧结构不生成活动估计。新模型输出只接受显式的上一活动引用，不走历史兼容转换。

旧版重复证据水位仅在历史迁移链中存在，v20 会移除；当前状态不再读取或维护这些字段。显式迁移在备份后更新历史文档，不等待下一次正常提交。

## 独立关系取向状态

v17 → v18 在离线工具中增加 `relationships` 状态，保存已检查正文进度、每组未实际实现机会数与证据水位，以及绑定提交轮次的一次性选择和诊断。v16 先沿用上述历史修复，再增加此状态。新功能的初始正文进度和已推进轮次取实际可见提交边界，累计和选择为空，不将启用前的全部历史倒算为未表现机会。初始文档无提交元数据时使用既有 gameplay 窗口及识别进度推导基线，不读取诊断标签。

v18 必须显式包含该字段，损坏或缺失不得按空状态默默恢复；v17 仍不执行 v16 的历史形状规范化。迁移同步更新所有文档的版本和 payload，SQLite 基线在最终事务结束时更新。关系计数与最终正文共用现有提交事务，fork 只继承其可见祖先状态。旧选择只有其绑定轮次的 Writer/Review 投影可见，不能因重放或继续会话自动延续。


## v19 活动保护与方向记账迁移

v18 → v19 移除方向和 facet 的人物硬保护字段。已展开方向转入现有 `ended` 历史集合，保留原方向、来源身份、逐项表现证据和未落实项；未展开的 pending 提案仍待处理。不把归档解释为对象已参与或请求已满足，不改写实际事件、愿望、承诺和原始正文。v16/v17 先经过既有版本迁移，再进入此步骤。历史诊断仅用于追溯，不作为迁移事实推断依据。

旧活动可能把提出请求误当作实际开始。历史转换步骤会标记 `activities.recheck_required`；该标记仅存在于迁移器的中间形状，随后由 v27 转换默认拒绝或按显式 reset 选项处理，绝不交给主程序下一轮模型复核。新产物不包含该字段。已确认活动的正常连续观察与计时规则不变。

## v20 移除 Planner Metrics

v19 → v20 删除 `metrics`、`window_turns`、`persona_evidence_floor` 与 `persona_evidence_watermarks`，清空旧调度 `last_trace`。旧 `pressure` 同时含基础和重复贡献，无法可靠拆分，因此一次重置为零；此后累计值正常保留，当前 v20+ 加载不会再清零。事件、hooks、方向及来源、活动计时、facet 出现记录、独立关系计数与历史正文均不修改。v16/v17/v18 先经过既有迁移再进入本步骤。该步不增删表列，文档转换仍必须通过显式迁移提交。

## v21 方向命名收敛、侧面快照精简与候选 ID 规范化

以下为历史迁移步骤；当前版本随后继续执行 v22 迁移。

v20 → v21 在离线迁移工具中完成三项语义对齐：

1. 将 `directions`、`pending_allocation.direction` 与 `ended[].direction` 中的内嵌核心键 `episode` 重命名为 `direction`，并将 `replaced[].episode_id` 及 `last_trace.assessment.reviews[].episode_id` 重命名为 `direction_id`；模型输入 brief 与 Events `reviews[].direction_id` 同步使用 `direction` / `direction_id`，当前 v21 解码对上述结构体启用 `deny_unknown_fields`。
2. `Selection.facet` 收窄为不含抽样池 `profiles` 的 `SelectedFacet`，迁移时剥离已存档 selection 与 `last_trace.realizations` 中冗余内嵌的 `facet.profiles`。
3. 将历史实验批次前缀（`four_facets:*`、`next_five:*`、`chocola:*`）及三段式双向后缀（`azuki_coconut:*:*`、`maple_cinnamon:*:*`）统一重映射为 `<actor>_<counterpart>:<slug>`，覆盖已存档方向 selection、`last_trace` 以及 `relationships.choice` / `relationships.trace`。v16/v17/v18/v19 先经过既有迁移链，再进入本步骤。

## v22 普通 Opening 退役

v21 → v22 在离线转换时清除 live directions 的普通 opening，保留人物、facet/scale、角色化、来源与 evidence；实际事件、历史方向归档、伏笔与 payoff 不变。删除 pending_allocation 字段；若旧快照仍有待安装分配，将它明确转成无引子的方向。重复 ID、占用冲突或不合法分配拒绝迁移，不静默丢弃选角。迁移不访问当前配置、不重新抽签，既有压力与冷却保留；下一次正常调度继续按当前配置记账。

该中间版本继续沿离线迁移链升级为当前格式。

## v23 结构化喜剧包袱核与旧 Opening 清理

v22 → v23 将规划状态文档升级至 **v23**（v16–v22 在离线工具内链式迁入，v15 及更早继续明确拒绝）：

1. 清除旧快照 `drama.directions[].opening` 与 `drama.ended[].direction.opening` 中的旧版 `Opening` 载荷（统一置为 `null`），完整保留各方向的 `core`、人物、侧面、角色化、证据与退出记录。
2. 过滤移除 `drama.creative.proposal_rejections` 中仅针对旧版 `kind == "opening"` 的历史否决归档条目，完整保留所有 `setup` 与 `payoff` 否决记录、实际事件及伏笔 hook。
3. 领域类型只保留当前字段（方向使用 `ComedyOpening`，`Payoff` 继续使用 `Opening`），不捏造虚假包袱字段，对格式损坏或缺失必填字段的旧快照继续以 `IncompatiblePlanningState` 明确拒绝；最终在显式迁移事务中写入当前版本。

## v24 反应式吐槽与多拍连续回状态

v23 → v24 将规划状态文档升级至 **v24**（v16–v23 在离线工具内链式迁入，v15 及更早继续明确拒绝）：

1. 为 `drama.creative` 显式补齐反应式吐槽与多拍连续回初始状态：`reactive_cooldown_remaining = 0`、`selected_comedy_beat = null`、`running_gag = null`、`ended_running_gags = []`，完整保留既有方向、实际事件、伏笔、角色化与提案拒绝记录。
2. 当前 `v24` 反序列化通过 `TryFrom` 严格校验 `selected_comedy_beat` 与 `running_gag`（含状态枚举、`actors`、`prior_beats`、`end_reason`）的字段完整性与一致性，拒绝残缺或矛盾快照；历史提交在显式迁移事务中升级。

## v25 外生环境多样性状态

v24 → v25 将规划状态文档升级至 **v25**（v16–v24 在离线工具内通过 `migrate_v24_to_v25` 链式迁入，v15 及更早继续明确拒绝；该步不改变表列，但仍须显式运行 `nekos-storage-migrate`）：

1. 为 `drama.creative` 显式初始化外生环境多样性状态：`environment_pressure = 0.0`、`environment_cooldown_remaining = 0`、`selected_environment = null`、`pending_environment_review = null`、`recent_realized_environments = []`，完整保留既有方向、实际事件、伏笔、`RunningGag`、角色化、关系计数与提案拒绝记录。
2. 当前 `v25` 反序列化通过 `TryFrom` 严格校验有限非负 `environment_pressure`、`selected_environment` 非空白字段及 `1..=2` 条 `sensory_details`，拒绝残缺或矛盾快照；历史提交在显式迁移事务中升级。

## v26 双模态喜剧节拍与反应式冷却移除

v25 → v26 将规划状态文档升级至 **v26**（v16–v25 在离线工具内通过 `migrate_v25_to_v26` 链式迁入，v15 及更早继续明确拒绝；该步不改变表列，但仍须显式运行 `nekos-storage-migrate`）：

1. 移除 `drama.creative.reactive_cooldown_remaining`（同步从 `CreativeState` 移除反应式冷却字段）。
2. 对 `drama.creative.selected_comedy_beat`：读取并移除外层布尔 `"closing_beat"`，将其内嵌 `opening` 的 `"mode"` 设为 `"closing"`（当 `closing_beat == true`）或 `"volley"`（当 `closing_beat == false`），并将 `"sample_line"` 重命名为 `"key_line"`。
3. 对 `drama.directions[].opening`、`drama.ended[].direction.opening` 以及 `drama.creative.proposal_rejections[].original.content`（当 `kind` 为 `"opening"` | `"reactive_comedy"` | `"comedy_escalation"` 时）：将 `"sample_line"` 重命名为 `"key_line"`，并按 `gag_premise` 是否为非 `null` 字符串确定性写入 `"mode": "volley"` 或 `"closing"`（原非空字符串 `"foil_or_ally"` 保留为字符串）；缺失必需字段或类型非法时返回 `IncompatiblePlanningState`。
4. 当前 `v26` 反序列化启用严格 `#[serde(deny_unknown_fields)]`（不使用 `#[serde(alias)]`），并在 `TryFrom` 中校验 `mode` 与 `gag_premise` 及非空白字段的域不变量（存量历史含前缀台词经无损迁移后允许保留）；历史提交在显式迁移事务中升级为当前版本。

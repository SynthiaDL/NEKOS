# 持久化与分支边界

[contracts/persistence.rs](../src/contracts/persistence.rs) 定义 `Boundary`、`Document`、`CommitBatch`、`CommitReceipt` 和 `CommitStore`。存储实现见 [storage/](../src/storage/)，业务文档由所属组件编码，归属见下节。

## 业务读写归属

业务读写使用显式接收 `&Storage` 的自由函数，按数据与操作的拥有者组织：

| 模块 | 职责 |
| --- | --- |
| [Planning persistence](../src/components/planning/persistence.rs) | 规划状态文档标识、编码与 v26 加载、v16/v17/v18/v19/v20/v21/v22/v23/v24/v25 迁移 |
| [Writing persistence](../src/components/writing/persistence.rs) | 正文（v2 写入与 v1→v2 迁移）与 Writer 原生响应编解码、历史响应读取 |
| [Options persistence](../src/components/options/persistence.rs) | 建议选项 `nekos.options`（v1）按边界存取与分叉继承复制 |
| [ExpressionTasks persistence](../src/components/expression_tasks/persistence.rs) | 标签缓存命名空间与编解码 |
| [Scenes persistence](../src/components/scenes/persistence.rs) | 将已检查场景转换为存储记录并导入 |
| [Sessions](../src/components/sessions.rs) | 使用 Planning 编码产物初始化会话、在分支前检查目标边界的世界 |
| [Context persistence](../src/components/context/persistence.rs) | 组装剧情上下文 `StoryContext`（会话信息、正文历史、当前时间与场景前情），固定捕获的会话头读取 |
| [Turns persistence](../src/components/turns/persistence.rs) | 组合各组件编码产物与提交身份、调用原子提交并重建回合结果 |

已移除统一的 `Repository` 对象：它只持有存储引用，没有绑定会话、读取边界或额外状态，却集中拥有各组件的数据编码。仅改名或把方法集中改成自由函数仍不能明确职责；合并进 `Storage` 则会使通用数据库操作依赖业务类型。因此组件专属逻辑归属组件，跨组件组装分别归属 Sessions、Context 和 Turns；[共享持久化错误](../src/components/persistence.rs) 只保留错误分类与来源，不收纳业务操作。

Workflow 仍拥有调用顺序与提交时机。SQL、事务、分支链、文档继承与 tombstone 留在 Storage；此次内部接口拆分不改变文档 kind、schema 版本、数据库布局、请求幂等、缓存身份及失败原子性。调用方包含 CLI、workflow、组件及测试，使用同一套自由函数，无旧对象适配入口。验证覆盖上下文加载、分支隔离、缺失或不兼容文档、提交冲突与幂等、Writer 历史及 ExpressionTasks 缓存。

## 请求身份

`Orchestrator::run_turn` 要求调用方显式传入 `request_id: &str`，不自动生成请求身份。同一 session 内重试同一逻辑请求应复用 ID；已有完成结果时返回原结果，新请求应使用新 ID。ID 的幂等作用域是 `(session_id, request_id)`。CLI 在每次执行回合命令时生成新的 UUID；再次输入命令视为新请求。每次实际生成尝试的 `attempt_id` 仍由 workflow 单独生成，以区分同一请求的不同尝试。

## 文档与原子提交

存储接受 `Document<DocumentChecked>`，其不透明 envelope 已检查 kind 非空及显式 schema version 为正，不解释世界、Drama 或 ExpressionTasks。编码或数据库读取将显式 envelope 字段装配为 `Document<Unchecked>`，再转换为已检查状态一次；写入批次只额外检查 kind 重复及事务边界，不重复检查单个 envelope。Planning 定义 `nekos.planning`，Writing 定义 `nekos.narrative` 和 `nekos.response.writer`，各自负责文档编解码及加载校验。新部件可增加文档，不要求存储理解其结果类型。

一个批次原子保存所有文档，检查预期 head 和 context revision，推进分支并完成 attempt。相同请求重复提交返回原收据，不能替换原文档。失败不保存半批规划状态。诊断、准备结果、物理会话状态和可重算派生缓存有各自用途，不等同于已提交剧情。

场景文件在加载边界从 `SceneFile<Unchecked>` 转换为 `SceneFile<SceneChecked>`，检查版本、标识、时间与正文。Scenes 的导入函数消费已检查场景，不再次验证文件。文档和场景直接持有私有字段，检查后通过 getter 读取，通过 `into_parts()` 消费式拆解；从拆出的字段重新构造时仍只能得到未检查输入。状态标签不进入 JSON/TOML，外部文件及 tombstone 的编码语义保持原有契约。完整 typestate 约束见 [运行时架构](runtime-architecture.md#已验证状态的传递)。

## 读取必须固定边界

读取使用 `Boundary { session_id, head, context_revision }`，不能仅按 session 和文档名取“最新值”。例如父分支在 A 后分成 B 与 C：固定在 B 的读取只能看到 A→B 上的文档，不能读到 C 的更新，父分支后续的 D 也不能渗入旧边界。

文档允许稀疏更新：当前提交没写某文档时，沿所选 parent 链继承；tombstone 明确停止继承。空分支的初始文档在 fork 时复制。正文历史也按选定 head 的 parent 链读取，包含分支之前的共同历史。业务上下文变更由 context revision 参与冲突检查，不能在生成中途换成新配置上下文继续提交。

Fork 继承该边界已有的方向、事件、hooks 和拒绝反馈，不继承其他分支后来的状态。增加文档的部件也必须遵守同一读取及提交约束。

读取整数时使用目标无符号类型的范围检查：stage index、请求次数、耗时、重试等待、回合序号和 context revision 的负数或超出目标类型范围的值会使读取失败，不截断、绕回或将负数归零。诊断耗时写入 SQLite 时仍按现有方式将超出 `i64` 的值饱和至 `i64::MAX`；此策略不用于读取修复。

## 版本与迁移

布局 v6 为 `generation_attempts` 表增加非空列 `kind TEXT NOT NULL`（无 SQL 默认值，插入时显式传入 `"turn"` 或 `"options"`；`nekos-storage-migrate` 的 `v5 → v6` 迁移在备份后为历史记录回填 `'turn'`）。
布局 v5 为 `generation_stages` 表增加可空列 `input TEXT`，记录模型调用阶段的动态 `request.input` 文本（不含静态 `instructions`、`schema` 与 `logical_context` 历史消息），本地诊断/抽签阶段以及从 v4 迁移的历史阶段保持为 `NULL`。
布局 v4 将准备结果表 `activity_planner_steps(run_key, step_index, request_json, output_json)` 收敛为单键 `prepared_results(run_key, request_json, output_json)`（对 v2/v3 旧库保留 `step_index = 0` 的准备结果），并将 `scenes.in_world_time` 重命名为 `scenes.initial_time`、`generation_stages.provider` 重命名为 `generation_stages.backend`。布局 v3 将 `initial_documents` 和 `commit_documents` 中的 `nekos.world` 标识统一改为 `nekos.planning`，涵盖所有分支、初始状态及 tombstone；payload、文档版本和提交关系保持不变。转换由离线迁移工具在最终事务中执行，runtime 只读写当前标识与列名，不做双名称回退。若同一边界同时存在新旧文档标识，唯一键冲突使事务回滚，不覆盖任一记录。迁移前自动备份，失败不发布新版标记；重复执行当前版本不再转换。

规划状态当前写入 v26，读取 v16–v25 时在组件边界迁移；v15 及更早世界明确拒绝。历史形状规范化与版本升级集中在 [state/migrate.rs](../src/components/planning/state/migrate.rs)，领域类型只保留当前字段。模型输出走当前契约校验，不经过存档规范化。

SQLite 布局迁移由独立 workspace 包 [storage-migrate](../storage-migrate/README.md) 的 `nekos-storage-migrate` 执行。运行时打开空库时直接建立当前布局；打开已有数据库时先检查布局，旧布局、未知布局和较新版本均明确拒绝，不在启动时迁移。旧库需停止所有访问它的 runtime，再显式运行工具。普通读写只使用当前布局，不向旧业务表镜像写入。

[storage-schema/](../storage-schema/) 统一维护当前 SQL 布局和布局版本；runtime 与迁移工具共同依赖它，工具不依赖业务 runtime。当前 SQLite `user_version` 为 6，与规划状态文档 v26 各自演进。新库不建立已退出日常使用的历史业务表；迁移后的旧库保留转换所需的历史业务表、具名 marker 和已有备份，不能用“是否存在历史表”代替版本检查。

`nekos.narrative` 文档当前写入 v2（仅含 `{ elapsed_minutes, narrative }`，启用 `deny_unknown_fields`）；读取 v1 历史存档时在 `Writing persistence` 边界通过 `migrate_v1_to_v2` 丢弃已退役的 `options` 字段，不原地改写旧库。建议选项单独编码为 `nekos.options`（v1，包含 `player_character`、`player_hint`、`attempt_id` 与 `options`），存放于 `derived_documents` 的 `"nekos.options"` 命名空间，按当前 `Boundary` 与 `player_character` 隔离读写；`:fork` / `:fork --before` 在分叉点存在同角色选项时通过 `copy_options_for_fork` 复制到新分支起始边界，后续父子分支各自重刷互不干扰。

布局 v2 已移除 `scenes.character_canon` 列和会话 `character_canon` 表。显式 v1 旧库由独立工具在最终事务中删除这两处数据、清空旧准备结果及会话/前缀缓存，再依次完成 v3 文档标识转换与 v4 表列收敛，检查布局与外键后升级为当前版本；不重跑未标版本旧库的历史导入。backend 会话和前缀缓存随上下文变化清空时不删除远端资源。场景其他字段、会话关联及文档保留，移除的文本可从迁移前完整备份中恢复。

当前版本标记由新库初始化或工具成功迁移时写入。打开当前库时检查必要表及列是否可查询，不重新推断历史版本，也不重建或修复约束定义；外部手工修改 DDL 后保留版本标记不属于受保证的兼容范围。

工具的 `check --database FILE` 只读检查已有库，不创建缺失文件；`apply --database FILE` 只处理已有且受支持的旧库，在修改前建立相邻的一致完整数据库备份，完成当前布局与外键检查后写入当前布局版本。当前库无需重复迁移；未知或较新布局明确拒绝。工具不读取模型配置，也不调用模型。

历史转换保留原有顺序与各阶段的事务边界，具名 marker 避免重复执行。迁移整体不保证单个事务原子性；失败时可能已有前序阶段完成，应保留错误和完整备份，再检查数据库状态或从备份恢复。已知历史转换包括：

- `component-documents-v1` 将已有数据导入 `initial_documents`、`commit_documents`，保留其版本。旧业务表仍是历史数据；导入不代表旧世界版本变为受支持。
- `canonical-scene-layout-v1` 备份并重建场景布局，检查外键并原子记录 marker。日常导入只有当前布局一种写法。
- `narrative-newlines-and-history-v1` 转换旧正文中的字面换行转义，备份受影响原文及原生 Writer 响应，并使相关历史/缓存失效。合法字面反斜杠也可能受影响，因此备份是恢复依据；marker 防止再次运行迁移时重复转换。不会在远端删除 provider 会话或缓存。

原生响应与终稿不一致时不能恢复进活跃 Writer 历史；缺失原生响应时可以由已提交正文构建历史。若需恢复旧文本，应先停止 runtime 并备份数据库，再在事务中恢复选定 narrative 文档、使相应原生响应及派生/会话缓存失效，保留迁移 marker。具体表结构和迁移行为以源码与迁移测试为准。

验证入口：[迁移工具](../storage-migrate/)、[document_migration](../tests/document_migration.rs)、[history_migration](../tests/history_migration.rs)、[runtime commit](../tests/runtime/commit.rs)、[runtime history](../tests/runtime/history.rs)。历史数据库 fixture 独立建立旧布局，先显式迁移，再由 runtime 验证文档、正文历史及分支可见性；不通过新库生成历史表来模拟旧库。

历史 v16 规划状态加载还将历史否决记录的逗号拼接 `source` 转为 `sources` 列表。该转换集中在 `components/planning/state/migrate.rs`；当前内存记录和模型输出不经过兼容归一化。已存在的旧字符串只能按其历史编码拆分，无法恢复旧标签本身含逗号时的歧义；新记录按完整标签保存。Opening/Setup/Payoff 的归档 JSON 形状保持不变，加载后提案变体同时持有对应内容及所有者，不能独立设置相互冲突的 kind 与内容。

## 内部命名与准备结果

准备结果通过 `load_prepared_result` 读取，通过 `insert_prepared_result_if_absent` 写入；写入返回数据库中的胜出结果，保留并发插入的首个胜者及请求内容冲突检查。后端会话与前缀缓存记录定义在 `contracts::backend`，数据库仍保存相同记录。

内部 Rust 名称保留的存档字段：`appearances_through_turn` 序列化为 `appearances_through`，activities 的 `recognized_through_turn` 为 `through`，`replacement_direction_id` 为 `by`，`CreativeState.selected_payoff` 在内存中以一个 `SelectedPayoff` 同时保存 hook ID 与 opening，文件仍编码为 `selected_payoff` / `payoff_opening`；两者只出现一项时拒绝解码。`setup_attempted_event_ids` 保留 `setup_attempted`。`Direction.core`（`direction`）、`Replacement.direction_id`（`direction_id`）、`SceneRecord.initial_time`（`scenes.initial_time`）及 `GenerationStage.backend`（`generation_stages.backend`）已与存档及 SQL 字段一致。

生成尝试在内存中使用正交的 `kind: AttemptKind::{Turn, Options}` 与 `AttemptStatus::{Running, Completed, Duplicate, Failed { error }, Cancelled}` 以及 `linked_turn_id: Option<String>`，SQL 与 JSON 映射 `kind` / `status` / `error` / `linked_turn_id` 列或字段。`AttemptKind::Turn` 下，`completed` / `duplicate` 要求非空 `linked_turn_id`，`running` / `failed` / `cancelled` 要求 `linked_turn_id == None`；`AttemptKind::Options` 下，所有允许状态（`running` / `completed` / `failed` / `cancelled`）均要求 `linked_turn_id == None` 且拒绝 `duplicate`，完成更新使用 `WHERE id = ?1 AND kind = 'options' AND linked_turn_id IS NULL`。未知状态或类型、失败却没有错误、非失败却附带错误均在边界拒绝；失败写入与取消写入遵循 `WHERE id = ?1 AND linked_turn_id IS NULL`，绝不会覆盖已关联回合的提交记录。`GenerationAttempt` 读取 `created_at` 与 `finished_at` 秒级时间戳，供 CLI 展示耗时与启动时间。Session 的分支来源使用 `Option<ForkOrigin { session_id, head }>`；head 自身可为空以支持从首回合前分支，不能在没有父 session 时携带父回合。UUIDv7 统一使用末 8 位随机十六进制字符作为交互短 ID。原 SQL 与 JSON 字段仍由存储边界映射。

文档查找内部通过 `Invisible | Visible(Option<Row>)` 区分无权限边界与可见查询结果；对外仍分别返回 `TurnNotFound` 或文档有无。无记录、tombstone 与 JSON null 的继承含义保持独立。

v16 → v17 在读取时移除内部抽签历史、未选中计数、拓扑调整和方向的拓扑标志。人物侧面实际出现、压力、事件、hook、live 方向及其 opening、身份和来源链保留。可靠的旧双人/多人活动按事实投影到 `activities`，保留已知计时，但不再按组合建立连续性；没有可靠时长的旧结构不生成活动估计。新模型输出只接受显式的上一活动引用，不走历史兼容转换。

旧版重复证据水位仅在历史迁移链中存在，v20 会移除；当前状态不再读取或维护这些字段。迁移不原地重写旧文档，新状态随下一次正常提交保存。

回合提交接收 Turns 组件的 `PreparedTurn`，其中正文时间已按 Planning 提供的结算时间检查。规划快照保留在 `PlanningCommit` 内部，由其编码为规划状态文档；workflow 只组合准备结果与提交身份，调用 Turns 的持久化函数，由一次 `Storage::commit_batch` 保证正文、世界及用量原子可见。


### 独立关系取向状态

v17 → v18 只在 Planning 存储读取边界增加 `relationships` 状态，保存已检查正文进度、每组未实际实现机会数与证据水位，以及绑定提交轮次的一次性选择和诊断。v16 先沿用上述历史修复，再增加此状态。新功能的初始正文进度和已推进轮次取实际可见提交边界，累计和选择为空，不将启用前的全部历史倒算为未表现机会。离线无提交元数据解码使用既有 gameplay 窗口及识别进度推导基线，不读取诊断标签。

v18 必须显式包含该字段，损坏或缺失不得按空状态默默恢复；v17 仍不执行 v16 的历史形状规范化。迁移不重写原始文档、不改变 SQLite 布局，新状态在下一次正常提交保存。关系计数与最终正文共用现有提交事务，fork 只继承其可见祖先状态。旧选择只有其绑定轮次的 Writer/Review 投影可见，不能因重放或继续会话自动延续。


## v19 活动保护与方向记账迁移

v18 → v19 移除方向和 facet 的人物硬保护字段。已展开方向转入现有 `ended` 历史集合，保留原方向、来源身份、逐项表现证据和未落实项；未展开的 pending 提案仍待处理。不把归档解释为对象已参与或请求已满足，不改写实际事件、愿望、承诺和原始正文。v16/v17 先经过既有版本迁移，再进入此步骤。历史诊断仅用于追溯，不作为迁移事实推断依据。

旧活动可能把提出请求误当作实际开始。迁移显式设置 `activities.recheck_required`，首轮 Interaction 获得旧边界记录及当前分支的历史正文，通过独立 `activity_recheck` 重核后再处理新增轮次。重核确认同一活动及其真实起点才保留旧起点；无法确认时真实起点保持未知，另以 `observed_at` 保存已确认连续观察的计时下界，后续延续不重置这个下界。它只用于活动许可，不伪称实际开始时间。无标记却返回重核，或需要重核却未提供结果，均拒绝；校验失败不提交部分状态。

新字段及 ReviewStatus 契约直接进入请求输入、schema 和 prompt；准备缓存键包含这些内容，因此不会复用旧识别响应。迁移发生在 Planning 加载边界，不修改 SQLite 布局，也不原地改写历史文档；下一次正常提交保存新状态。失败、取消和分支继承继续遵守原有事务及可见边界。

## v20 移除 Planner Metrics

v19 → v20 删除 `metrics`、`window_turns`、`persona_evidence_floor` 与 `persona_evidence_watermarks`，清空旧调度 `last_trace`。旧 `pressure` 同时含基础和重复贡献，无法可靠拆分，因此一次重置为零；此后累计值正常保留，当前 v20+ 加载不会再清零。事件、hooks、方向及来源、活动计时、facet 出现记录、独立关系计数与历史正文均不修改。v16/v17/v18 先经过既有迁移再进入本步骤。数据库结构不变，无需原地更新历史提交。

## v21 方向命名收敛、侧面快照精简与候选 ID 规范化

以下为历史迁移步骤；当前版本随后继续执行 v22 迁移。

v20 → v21 在 Planning 加载边界完成三项语义对齐：

1. 将 `directions`、`pending_allocation.direction` 与 `ended[].direction` 中的内嵌核心键 `episode` 重命名为 `direction`，并将 `replaced[].episode_id` 及 `last_trace.assessment.reviews[].episode_id` 重命名为 `direction_id`；模型输入 brief 与 Events `reviews[].direction_id` 同步使用 `direction` / `direction_id`，当前 v21 解码对上述结构体启用 `deny_unknown_fields`。
2. `Selection.facet` 收窄为不含抽样池 `profiles` 的 `SelectedFacet`，迁移时剥离已存档 selection 与 `last_trace.realizations` 中冗余内嵌的 `facet.profiles`。
3. 将历史实验批次前缀（`four_facets:*`、`next_five:*`、`chocola:*`）及三段式双向后缀（`azuki_coconut:*:*`、`maple_cinnamon:*:*`）统一重映射为 `<actor>_<counterpart>:<slug>`，覆盖已存档方向 selection、`last_trace` 以及 `relationships.choice` / `relationships.trace`。v16/v17/v18/v19 先经过既有迁移链，再进入本步骤。

## v22 普通 Opening 退役

v21 → v22 在读取边界清除 live directions 的普通 opening，保留人物、facet/scale、角色化、来源与 evidence；实际事件、历史方向归档、伏笔与 payoff 不变。删除 pending_allocation 字段；若旧快照仍有待安装分配，将它明确转成无引子的方向。重复 ID、占用冲突或不合法分配拒绝迁移，不静默丢弃选角。迁移不访问当前配置、不重新抽签，既有压力与冷却保留；下一次正常调度继续按当前配置记账。

旧数据库不批量改写，session 正常读写逐步采用 v22。

## v23 结构化喜剧包袱核与旧 Opening 清理

v22 → v23 将规划状态文档升级至 **v23**（v16–v22 在 Planning 加载边界链式迁入，v15 及更早继续明确拒绝）：

1. 清除旧快照 `drama.directions[].opening` 与 `drama.ended[].direction.opening` 中的旧版 `Opening` 载荷（统一置为 `null`），完整保留各方向的 `core`、人物、侧面、角色化、证据与退出记录。
2. 过滤移除 `drama.creative.proposal_rejections` 中仅针对旧版 `kind == "opening"` 的历史否决归档条目，完整保留所有 `setup` 与 `payoff` 否决记录、实际事件及伏笔 hook。
3. 领域类型只保留当前字段（方向使用 `ComedyOpening`，`Payoff` 继续使用 `Opening`），不捏造虚假包袱字段，对格式损坏或缺失必填字段的旧快照继续以 `IncompatiblePlanningState` 明确拒绝；也不原地批量改写用户 SQLite 数据库，随下一次正常提交逐步写入新版本。

## v24 反应式吐槽与多拍连续回状态

v23 → v24 将规划状态文档升级至 **v24**（v16–v23 在 Planning 加载边界链式迁入，v15 及更早继续明确拒绝）：

1. 为 `drama.creative` 显式补齐反应式吐槽与多拍连续回初始状态：`reactive_cooldown_remaining = 0`、`selected_comedy_beat = null`、`running_gag = null`、`ended_running_gags = []`，完整保留既有方向、实际事件、伏笔、角色化与提案拒绝记录。
2. 当前 `v24` 反序列化通过 `TryFrom` 严格校验 `selected_comedy_beat` 与 `running_gag`（含状态枚举、`actors`、`prior_beats`、`end_reason`）的字段完整性与一致性，拒绝残缺或矛盾快照；不原地改写 SQLite 历史提交行，随下一次正常提交逐步写入 v24。

## v25 外生环境多样性状态

v24 → v25 将规划状态文档升级至 **v25**（v16–v24 在 Planning 加载边界通过 `migrate_v24_to_v25` 链式迁入，v15 及更早继续明确拒绝；SQLite 表结构不变，无需运行 `nekos-storage-migrate`）：

1. 为 `drama.creative` 显式初始化外生环境多样性状态：`environment_pressure = 0.0`、`environment_cooldown_remaining = 0`、`selected_environment = null`、`pending_environment_review = null`、`recent_realized_environments = []`，完整保留既有方向、实际事件、伏笔、`RunningGag`、角色化、关系计数与提案拒绝记录。
2. 当前 `v25` 反序列化通过 `TryFrom` 严格校验有限非负 `environment_pressure`、`selected_environment` 非空白字段及 `1..=2` 条 `sensory_details`，拒绝残缺或矛盾快照；不原地批量改写历史提交行，随下一次正常回合原子提交逐步写入 v25。

## v26 双模态喜剧节拍与反应式冷却移除

v25 → v26 将规划状态文档升级至 **v26**（v16–v25 在 Planning 加载边界通过 `migrate_v25_to_v26` 链式迁入，v15 及更早继续明确拒绝；SQLite 表结构不变，无需运行 `nekos-storage-migrate`）：

1. 移除 `drama.creative.reactive_cooldown_remaining`（同步从 `CreativeState` 移除反应式冷却字段）。
2. 对 `drama.creative.selected_comedy_beat`：读取并移除外层布尔 `"closing_beat"`，将其内嵌 `opening` 的 `"mode"` 设为 `"closing"`（当 `closing_beat == true`）或 `"volley"`（当 `closing_beat == false`），并将 `"sample_line"` 重命名为 `"key_line"`。
3. 对 `drama.directions[].opening`、`drama.ended[].direction.opening` 以及 `drama.creative.proposal_rejections[].original.content`（当 `kind` 为 `"opening"` | `"reactive_comedy"` | `"comedy_escalation"` 时）：将 `"sample_line"` 重命名为 `"key_line"`，并按 `gag_premise` 是否为非 `null` 字符串确定性写入 `"mode": "volley"` 或 `"closing"`（原非空字符串 `"foil_or_ally"` 保留为字符串）；缺失必需字段或类型非法时返回 `IncompatiblePlanningState`。
4. 当前 `v26` 反序列化启用严格 `#[serde(deny_unknown_fields)]`（不使用 `#[serde(alias)]`），并在 `TryFrom` 中校验 `mode` 与 `gag_premise` 及非空白字段的域不变量（存量历史含前缀台词经无损迁移后允许保留）；不原地批量改写历史提交行，随下一次正常回合原子提交逐步写入 v26。

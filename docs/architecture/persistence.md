# 持久化与分支边界

[contracts/persistence.rs](../../contracts/src/persistence.rs) 定义了 `Boundary`、`Document`、`CommitBatch`、`CommitReceipt` 和 `CommitStore`。底层存储实现位于 [storage/](../../storage/src)，各业务文档由所属组件负责编码。

## 业务读写归属

业务读写使用显式接收 `&Storage` 的自由函数，按数据与操作的拥有者组织：

| 模块 | 职责 |
| --- | --- |
| [Planning persistence](../../src/components/planning/persistence.rs) | 规划状态文档标识、编码与 v27 严格加载 |
| [Writing persistence](../../src/components/writing/persistence.rs) | 正文（仅 v2 读写）与 Writer 原生响应编解码、历史响应读取 |
| [Options persistence](../../src/components/options/persistence.rs) | 建议选项 `nekos.options`（v1）按边界存取与分叉继承复制 |
| [ExpressionTasks persistence](../../src/components/expression_tasks/persistence.rs) | 标签缓存命名空间与编解码 |
| [Scenes persistence](../../src/components/scenes/persistence.rs) | 将已检查场景转换为存储记录并导入 |
| [Sessions](../../src/components/sessions.rs) | 使用 Planning 编码产物初始化会话、在分支前检查目标边界的世界状态 |
| [Context persistence](../../src/components/context/persistence.rs) | 组装剧情上下文 `StoryContext`（会话信息、正文历史、当前时间与场景前情），按固定边界读取会话头 |
| [Turns persistence](../../src/components/turns/persistence.rs) | 组合各组件编码产物与提交标识、执行原子提交并重建回合结果 |

[共享持久化错误](../../src/components/persistence.rs)仅保留错误分类与来源，不包含业务操作。Workflow 负责调用顺序与提交时机；SQL、事务、分支链、文档继承与 tombstone 保留在 Storage 层。CLI、workflow、组件及测试共用同一套自由函数，验证覆盖上下文加载、分支隔离、缺失或不兼容文档、提交冲突与幂等、Writer 历史及 ExpressionTasks 缓存。

## 请求标识

`Orchestrator::run_turn` 要求调用方显式传入 `request_id: &str`，不自动生成。同一 session 内重试同一逻辑请求应复用同一 ID（已有完成结果时直接返回原结果），新请求应使用新 ID，幂等作用域为 `(session_id, request_id)`。CLI 在每次执行回合命令时生成新的 UUID。每次实际生成尝试的 `attempt_id` 仍由 workflow 单独生成，以区分同一请求的不同尝试。

## 文档与原子提交

存储层接收 `Document<DocumentChecked>`，其 envelope 已校验 `kind` 非空且显式 `schema_version` 为正数，但不解释世界、Drama 或 ExpressionTasks 等业务载荷。编码或数据库读取时先将显式 envelope 字段装配为 `Document<Unchecked>`，再一次性转换为已检查状态；写入批次仅额外检查 `kind` 重复及事务边界。Planning 定义 `nekos.planning`，Writing 定义 `nekos.narrative` 和 `nekos.response.writer`，各自负责文档编解码及加载校验。

一个提交批次原子保存所有文档，检查预期 `head` 和 `context_revision`，推进分支并完成 attempt。相同请求重复提交返回原收据，不替换原文档；提交失败时不保存部分规划状态。诊断记录、准备结果、物理会话状态与可重算派生缓存各自独立保存，与已提交剧情隔离。

场景文件在加载边界从 `SceneFile<Unchecked>` 转换为 `SceneFile<SceneChecked>`，校验版本、标识、时间与正文。Scenes 导入函数按值接收已检查场景，不重复校验。文档和场景直接持有私有字段，校验后通过 getter 读取，并通过 `into_parts()` 拆解；从拆出的字段重新构造时会回到未检查状态。状态标签不进入 JSON/TOML，外部文件与 tombstone 编码语义不变。完整 typestate 约束见[已验证状态的传递](runtime-architecture.md#已验证状态的传递)。

## 读取必须固定边界

读取必须基于 `Boundary { session_id, head, context_revision }`，不能仅按 session 和文档名取“最新值”。例如父分支在提交 A 后分出 B 与 C，固定在 B 的读取只能看到 `A → B` 链上的文档，无法看到 C 的更新，父分支后续的 D 也不会影响旧边界。

文档支持稀疏更新：当前提交未写入某文档时，沿所选 parent 链向上继承；tombstone 显式终止继承。空分支的初始文档在 fork 时复制。正文历史同样按选定 `head` 的 parent 链读取，包含分支前的共同历史。业务上下文变更通过 `context_revision` 参与冲突检查，防止生成中途切换配置上下文后继续提交。

Fork 会继承该边界已有的方向、事件、hooks 和拒绝反馈，不继承其他分支后来的状态。

读取整数时按目标无符号类型执行范围检查：`stage index`、请求次数、耗时、重试等待、回合序号和 `context_revision` 出现负数或超出范围时直接报错，不做截断、回绕或归零。诊断耗时写入 SQLite 时仍将超出 `i64` 的值饱和至 `i64::MAX`。

## 版本与迁移

所有历史持久数据的转换由独立的 [storage-migrate](../../storage-migrate/README.md) 工具执行。主程序组件只读取当前格式：Planning v27、Narrative v2、完整 `Usage` 与带显式 `owner_id` 的后端会话记录。遇到旧版本或缺少必需字段时直接拒绝。采用依据及取舍见[显式迁移决策](../decisions/explicit-data-migration-proposal.md)。

[storage-schema/](../../storage-schema) 维护当前 SQL 布局和数据库持久化基线，当前 `user_version` 为 7，与 Planning 文档版本独立演进。空库由 runtime 初始化；旧库、未知布局及未来版本在启动时拒绝，提示停止所有访问者并运行迁移工具。启动检查保持业务中立，不每次扫描全部历史文档；组件在实际读取时严格校验当前格式。

迁移工具会检查全部 initial/commit 文档及持久统计，而不仅看当前 session head 或 SQLite 版本号。`check` 为只读命令，用于区分布局基线与数据升级需求，报告旧记录与问题位置；`apply` 对已更新版本标记的库仍会检查数据，确认所有数据均已是最新格式后才跳过。工具返回的 `Current` 状态表示数据符合声明的格式检查范围，完整业务语义仍由各组件在读取时校验。

Planning v16–v26 的历史转换逻辑仅保留在迁移工具内，不支持 v15 及更早版本。v16–v18 依赖可见提交边界的关系基线，升级时会先按旧 parent 链解析，并在需要的提交边界物化当前状态以保留稀疏继承和 fork 的原读取结果（这可能增加物理文档行数）；缺失状态与 tombstone 不会被填为新世界。

旧活动的 `recheck_required=true` 无法离线核实，默认迁移会拒绝。显式传入 `--reset-unverified-activities` 可清空待复核活动与场景投影（保留已识别游标并报告记录位置），但会丢失连续性与计时依据，后续仅识别新增轮次；原始数据可从备份恢复。v27 已移除该标记及 Interaction 的历史重核协议，已确认活动不受重置影响。

Narrative v1 迁移至 v2 时会移除已退役的内嵌 options；已有 v2 中省略的 `elapsed_minutes` 按零值语义显式补齐，当前 v2 始终写出该字段。旧 `Usage` 中缺失的缓存写入、可见输出和推理 token 数显式补 0（保留已有数值），该操作与当前模型 provider 协议中处理外部可缺字段的逻辑相互独立。

升级会显式失效旧准备结果、后端会话/前缀缓存、受影响的 ExpressionTasks 缓存及已退役的 balance 派生状态，但不删除远端资源。Options、Writer 原生响应（含 `thought signature`）、正文和尝试诊断会保留。遇到未知 NEKOS 业务 `kind` 或未来版本直接拒绝，其他命名空间的通用文档原样保留并报告未验证。历史业务表、具名 marker 与备份作为恢复证据保留，不属于 runtime 当前读集。

写入前使用 SQLite backup API 生成包含已提交 WAL 的完整备份。最终事务内完成布局升级、业务转换、统计补齐与缓存失效，检查通过后再写入版本标记；失败则回滚该事务并报告备份路径。无版本旧库的前序历史导入仍可能分事务提交，因此整个命令并非单事务原子。执行迁移前须停止所有 runtime 和其他写入者；当库已是最新格式时，重复执行 `apply` 不会修改文档、清理新缓存或新增备份。操作步骤与逐版本转换见[迁移参考](../usage/storage-migrations.md)。

建议选项单独编码为 `nekos.options`（v1），按 `Boundary` 与 `player_character` 隔离保存；fork 时复制分叉点同角色选项，父子分支后续各自独立。

## 内部命名与准备结果

准备结果通过 `load_prepared_result` 读取，通过 `insert_prepared_result_if_absent` 写入；并发插入时保留首个写入成功的结果并检查请求内容冲突。后端会话与前缀缓存记录定义在 `contracts::backend`，数据库保存相同记录。

内部 Rust 名称与存档字段映射如下：`appearances_through_turn` 序列化为 `appearances_through`，activities 的 `recognized_through_turn` 为 `through`，`replacement_direction_id` 为 `by`，`setup_attempted_event_ids` 为 `setup_attempted`。`CreativeState.selected_payoff` 在内存中以 `SelectedPayoff` 同时保存 hook ID 与 opening，文件仍编码为 `selected_payoff` 和 `payoff_opening`（两者只出现一项时拒绝解码）。`Direction.core`（`direction`）、`Replacement.direction_id`（`direction_id`）、`SceneRecord.initial_time`（`scenes.initial_time`）及 `GenerationStage.backend`（`generation_stages.backend`）均已与存档及 SQL 字段一致。

生成尝试在内存中通过正交的 `kind: AttemptKind::{Turn, Options}`、`status: AttemptStatus::{Running, Completed, Duplicate, Failed { error }, Cancelled}` 以及 `linked_turn_id: Option<String>` 表示，SQL 与 JSON 对应 `kind`、`status`、`error`、`linked_turn_id`。约束如下：

- `AttemptKind::Turn`：`completed` / `duplicate` 要求非空 `linked_turn_id`，`running` / `failed` / `cancelled` 要求 `linked_turn_id == None`。
- `AttemptKind::Options`：所有允许状态（`running` / `completed` / `failed` / `cancelled`）均要求 `linked_turn_id == None` 且拒绝 `duplicate`，完成更新使用 `WHERE id = ?1 AND kind = 'options' AND linked_turn_id IS NULL`。
- 边界校验：未知状态或类型、失败却缺少错误、非失败却附带错误均拒绝；失败与取消写入遵循 `WHERE id = ?1 AND linked_turn_id IS NULL`，不会覆盖已关联回合的提交记录。

`GenerationAttempt` 读取秒级时间戳 `created_at` 与 `finished_at`，供 CLI 展示耗时与启动时间。Session 的分支来源使用 `Option<ForkOrigin { session_id, head }>`；`head` 可为空以支持从首回合前分支，但无父 session 时不可携带父回合。UUIDv7 统一取末 8 位随机十六进制字符作为交互短 ID。

文档查找内部通过 `Invisible | Visible(Option<Row>)` 区分无权限边界与可见查询结果；对外分别返回 `TurnNotFound` 或文档是否存在。无记录、tombstone 与 JSON null 各自的继承语义保持独立。

回合提交接收 Turns 组件的 `PreparedTurn`，其中正文时间已按 Planning 提供的结算时间校验。规划快照保留在 `PlanningCommit` 内部并由其编码为规划状态文档；workflow 只组合准备结果与提交标识并调用 Turns 的持久化函数，通过一次 `Storage::commit_batch` 保证正文、世界与用量原子可见。

## 独立关系取向状态

`relationships` 保存已检查正文进度、每组未实际实现机会数、证据游标，以及绑定提交轮次的一次性选择与诊断。关系计数与最终正文共用提交事务，fork 仅继承可见祖先状态。旧选择仅对其绑定轮次的 Writer/Review 投影可见，不会在重放或继续会话时自动延续。历史版本的初始化基线见[迁移参考](../usage/storage-migrations.md#独立关系取向状态)。

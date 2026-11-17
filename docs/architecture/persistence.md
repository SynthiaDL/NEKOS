# 持久化与分支边界

[contracts/persistence.rs](../../src/contracts/persistence.rs) 定义 `Boundary`、`Document`、`CommitBatch`、`CommitReceipt` 和 `CommitStore`。存储实现见 [storage/](../../src/storage)，业务文档由所属组件编码，归属见下节。

## 业务读写归属

业务读写使用显式接收 `&Storage` 的自由函数，按数据与操作的拥有者组织：

| 模块 | 职责 |
| --- | --- |
| [Planning persistence](../../src/components/planning/persistence.rs) | 规划状态文档标识、编码与 v27 严格加载 |
| [Writing persistence](../../src/components/writing/persistence.rs) | 正文（仅 v2 读写）与 Writer 原生响应编解码、历史响应读取 |
| [Options persistence](../../src/components/options/persistence.rs) | 建议选项 `nekos.options`（v1）按边界存取与分叉继承复制 |
| [ExpressionTasks persistence](../../src/components/expression_tasks/persistence.rs) | 标签缓存命名空间与编解码 |
| [Scenes persistence](../../src/components/scenes/persistence.rs) | 将已检查场景转换为存储记录并导入 |
| [Sessions](../../src/components/sessions.rs) | 使用 Planning 编码产物初始化会话、在分支前检查目标边界的世界 |
| [Context persistence](../../src/components/context/persistence.rs) | 组装剧情上下文 `StoryContext`（会话信息、正文历史、当前时间与场景前情），固定捕获的会话头读取 |
| [Turns persistence](../../src/components/turns/persistence.rs) | 组合各组件编码产物与提交身份、调用原子提交并重建回合结果 |

已移除统一的 `Repository` 对象：它只持有存储引用，没有绑定会话、读取边界或额外状态，却集中拥有各组件的数据编码。仅改名或把方法集中改成自由函数仍不能明确职责；合并进 `Storage` 则会使通用数据库操作依赖业务类型。因此组件专属逻辑归属组件，跨组件组装分别归属 Sessions、Context 和 Turns；[共享持久化错误](../../src/components/persistence.rs) 只保留错误分类与来源，不收纳业务操作。

Workflow 仍拥有调用顺序与提交时机。SQL、事务、分支链、文档继承与 tombstone 留在 Storage；组件边界不改变文档 kind、schema 版本、数据库布局、请求幂等、缓存身份及失败原子性。调用方包含 CLI、workflow、组件及测试，使用同一套自由函数，无旧对象适配入口。验证覆盖上下文加载、分支隔离、缺失或不兼容文档、提交冲突与幂等、Writer 历史及 ExpressionTasks 缓存。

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

所有历史持久数据转换由独立 [storage-migrate](../../storage-migrate/README.md) 工具执行。组件只读取当前格式：Planning v27、Narrative v2、完整 Usage 与带显式 owner_id 的后端会话记录。旧版本或缺少必需字段时拒绝，不默认补齐、不在下一轮模型调用中继续迁移。采用依据及取舍见[显式迁移决策](../decisions/explicit-data-migration-proposal.md)。

[storage-schema/](../../storage-schema) 维护当前 SQL 布局和数据库持久化基线，当前 `user_version` 为 7，与 Planning 文档版本分别演进。空库由 runtime 初始化；已有旧库、未知布局及未来版本在启动时拒绝，提示停止所有访问者并运行迁移工具。启动 gate 保持业务中立，不每次扫描全部历史文档；组件在实际读取时严格检查当前格式，伪造版本标记也不会触发隐式修复。

迁移工具检查全部 initial/commit 文档及持久统计，而非只看当前 session head 或 SQLite 版本。`check` 只读，区分布局基线与数据升级需求，报告旧记录和问题位置；`apply` 对当前标记的库也检查数据，完全当前才跳过。工具 Current 的含义限于声明的格式检查范围，完整当前业务语义仍由组件检查；任意现场数据并不因版本号合格就成为已验证业务事实。

Planning v16–v26 的历史算法只在迁移工具内，v15 及更早不支持。v16–v18 依赖可见提交边界的关系基线，先按升级前 parent 链解析，在需要的提交边界物化当前状态，保留稀疏继承和 fork 的原读取结果；这可能增加物理文档行。缺失状态和 tombstone 不会被填成新世界。

旧活动的 `recheck_required=true` 无法离线确认真假，默认迁移拒绝。显式 `--reset-unverified-activities` 仅清空待复核活动/场景投影，保留识别水位并报告记录位置；连续性和计时依据会丢失，后续只识别新增轮次，不能称为已经复核。原始数据可从备份恢复。v27 移除该标记和 Interaction 的历史重核协议，已确认活动不受重置影响。

Narrative v1 转换到 v2，移除已退役的内嵌 options；已有 v2 中省略的 elapsed_minutes 也按既有零值语义显式补齐，当前 v2 始终写出该字段。旧 Usage 中缺失的缓存写入、可见输出和推理 token 数显式补 0，保留已有数值；历史未知量补零不代表恢复了真实计量。当前模型 provider 协议的可缺字段由外部协议解析处理，与本地存档兼容分开。

升级显式失效旧准备结果、后端会话/前缀缓存、受影响的 ExpressionTasks 缓存及退役 balance 派生状态，不删除远端资源。Options、Writer 原生响应（含 thought signature）、正文和尝试诊断保留。未知 NEKOS 业务 kind/未来版本拒绝，其他命名空间的通用文档原样保留并报告未验证。历史业务表、具名 marker 与备份作为恢复证据保留，不属于 runtime 当前读集。

写入前使用 SQLite backup API 生成包含已提交 WAL 的完整备份。最终事务内完成布局升级、业务转换、统计补齐与缓存失效，通过检查后最后写版本标记；失败回滚该事务并报告备份路径。无版本旧库的前序历史导入仍可能分事务提交，整个命令不承诺单事务原子。停止所有 runtime 和其他写入者是执行前提。完全当前时重复 apply 不改文档、不清理新缓存、不新增备份。操作步骤和逐版本转换见[迁移参考](../usage/storage-migrations.md)。

建议选项单独编码为 `nekos.options`（v1），按 `Boundary` 与 player_character 隔离保存；fork 复制分叉点同角色选项，父子分支后续独立。此类当前数据生成和复制不属于历史迁移。

## 内部命名与准备结果

准备结果通过 `load_prepared_result` 读取，通过 `insert_prepared_result_if_absent` 写入；写入返回数据库中的胜出结果，保留并发插入的首个胜者及请求内容冲突检查。后端会话与前缀缓存记录定义在 `contracts::backend`，数据库仍保存相同记录。

内部 Rust 名称保留的存档字段：`appearances_through_turn` 序列化为 `appearances_through`，activities 的 `recognized_through_turn` 为 `through`，`replacement_direction_id` 为 `by`，`CreativeState.selected_payoff` 在内存中以一个 `SelectedPayoff` 同时保存 hook ID 与 opening，文件仍编码为 `selected_payoff` / `payoff_opening`；两者只出现一项时拒绝解码。`setup_attempted_event_ids` 保留 `setup_attempted`。`Direction.core`（`direction`）、`Replacement.direction_id`（`direction_id`）、`SceneRecord.initial_time`（`scenes.initial_time`）及 `GenerationStage.backend`（`generation_stages.backend`）已与存档及 SQL 字段一致。

生成尝试在内存中使用正交的 `kind: AttemptKind::{Turn, Options}` 与 `AttemptStatus::{Running, Completed, Duplicate, Failed { error }, Cancelled}` 以及 `linked_turn_id: Option<String>`，SQL 与 JSON 映射 `kind` / `status` / `error` / `linked_turn_id` 列或字段。`AttemptKind::Turn` 下，`completed` / `duplicate` 要求非空 `linked_turn_id`，`running` / `failed` / `cancelled` 要求 `linked_turn_id == None`；`AttemptKind::Options` 下，所有允许状态（`running` / `completed` / `failed` / `cancelled`）均要求 `linked_turn_id == None` 且拒绝 `duplicate`，完成更新使用 `WHERE id = ?1 AND kind = 'options' AND linked_turn_id IS NULL`。未知状态或类型、失败却没有错误、非失败却附带错误均在边界拒绝；失败写入与取消写入遵循 `WHERE id = ?1 AND linked_turn_id IS NULL`，绝不会覆盖已关联回合的提交记录。`GenerationAttempt` 读取 `created_at` 与 `finished_at` 秒级时间戳，供 CLI 展示耗时与启动时间。Session 的分支来源使用 `Option<ForkOrigin { session_id, head }>`；head 自身可为空以支持从首回合前分支，不能在没有父 session 时携带父回合。UUIDv7 统一使用末 8 位随机十六进制字符作为交互短 ID。原 SQL 与 JSON 字段仍由存储边界映射。

文档查找内部通过 `Invisible | Visible(Option<Row>)` 区分无权限边界与可见查询结果；对外仍分别返回 `TurnNotFound` 或文档有无。无记录、tombstone 与 JSON null 的继承含义保持独立。

回合提交接收 Turns 组件的 `PreparedTurn`，其中正文时间已按 Planning 提供的结算时间检查。规划快照保留在 `PlanningCommit` 内部，由其编码为规划状态文档；workflow 只组合准备结果与提交身份，调用 Turns 的持久化函数，由一次 `Storage::commit_batch` 保证正文、世界及用量原子可见。

## 独立关系取向状态

`relationships` 保存已检查正文进度、每组未实际实现机会数与证据水位，以及绑定提交轮次的一次性选择和诊断。关系计数与最终正文共用提交事务，fork 只继承可见祖先状态。旧选择只有其绑定轮次的 Writer/Review 投影可见，不能因重放或继续会话自动延续。历史版本的初始化基线见[迁移参考](../usage/storage-migrations.md#独立关系取向状态)。

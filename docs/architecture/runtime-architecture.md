# 运行时架构

NEKOS 的业务演进主要集中在 workflow、业务组件和命令行交互；模型调用与持久存储提供稳定的通用契约，使新增业务任务通常无需修改各 backend 或数据库实现。本文描述当前实现，后续扩展与契约调整遵守[开发规则](../development.md)。

## 职责与依赖

| 部分 | 当前实现 | 职责 |
| --- | --- | --- |
| Workflow 编排 | [orchestrator/](../../src/orchestrator) | 阶段依赖、并发、超时控制、业务返修预算、诊断记录与最终提交 |
| 业务组件 | [components/](../../src/components) | 输入选择、prompt/schema 定义、结果解释、领域不变量与单项能力执行 |
| 模型调用 | [inference/](../../inference/src) | 通用结构化请求、provider 协议、原生响应、会话与缓存管理 |
| 持久化 | [storage/](../../storage/src) 与 [contracts/persistence.rs](../../contracts/src/persistence.rs) | 提交、分支、版本化不透明文档、诊断、准备结果及后端状态 |
| 命令行 | [cli/](../../src/cli) | 参数入口、客户端装配、REPL 与结果展示；通用配置解析在 `config/` |

组件通过各自的持久化自由函数将领域对象编码为存储文档（函数显式接收 `&Storage`，详见[持久化](persistence.md#业务读写归属)）。这些函数依赖中立存储契约，不含 SQL 或 provider 协议；`Storage` 不附带业务方法。`contracts/` 保存共享的持久化、usage 与中立后端会话/缓存记录，Storage 不依赖 inference。

数据库布局与历史升级独立于业务 runtime：轻量包 [storage-schema/](../../storage-schema) 维护当前 SQL 与 SQLite 布局版本，runtime 仅初始化空库及校验已有库；[storage-migrate/](../../storage-migrate/README.md) 负责历史布局识别、升级与备份，通过独立命令运行，不依赖 runtime 或模型配置（迁移规则见[持久化](persistence.md#版本与迁移)）。

实验入口、artifact DTO、变体开关与输出报告位于 [`tools/`](../../tools/README.md)。工具直接复用生产模块中的请求构造、schema、领域校验与中立传输；隔离 Designer 的请求封装在工具侧。

运行时装配指 CLI 在启动时将用户配置转换为客户端和角色绑定，再构造 `Orchestrator`。每项功能的配置在 `runtime.toml` 显式声明，workflow 直接使用按功能建立的客户端绑定。

## 每个 session 由一个前台进程持有

前台进程是选中某个 session、可以接受玩家输入并启动该 session 预热的进程。在同一文件数据库内，以完整 session ID 为单位取得数据库旁的 `.session-<会话 ID>.lock` 操作系统独占锁。新建和分叉在发布目标 ID 前取得所有权。进程内的前台、生成和收尾任务共享同一个文件句柄，最后一个持有者退出后释放。锁文件应留在原位。从选中 session 到切换或退出，包含等待读入命令的空闲期，进程持续持锁。不同 session（包括各自有独立 ID 的分支）可以同时运行。查看会话列表、离线读取已提交记录无需占用前台。

第二个进程尝试选中已占用的 session 时立即返回占用结果，CLI 向 stderr 打印一次中文警告。启动自动选中失败时停在“未选择会话”；显式切换失败时保留原会话和重试上下文。用户可以选择其他 session，或者等原进程退出后再次加载。竞争失败的进程在目标 session 上不会启动预热、创建 attempt 或调用模型。交互和管道输入遵守同一规则。

前台所有权通过 workflow 的会话入口取得，REPL、直接运行回合及使用真实存档产生生成副作用的工具共用此契约。后台任务随所属前台持有租约，切换或正常退出时先取消并收尾，再释放旧 session。进程异常退出由操作系统释放文件锁，残留的锁文件可以继续使用。SQLite 的边界比较与提交、进程内调度和进程内物理会话锁继续负责各自的正确性。

只打印警告后放行，两个前台仍能覆盖对方待结算的草稿。仅给各个模型调用加锁，覆盖不到草稿完成至回合结算之间的间隔。按数据库整体独占会阻碍不同 session 并行。验收使用两个真实进程，分别验证同一 session 只有一方成功、失败方无生成副作用、不同 session 可同时使用、切换失败保留原会话，以及正常退出和强制结束后可重新取得所有权。

## Cargo 包边界

`nekos-contracts` 持有中立契约；`nekos-storage` 依赖 `contracts` 与 `storage-schema`；`nekos-inference` 依赖 `contracts` 与 `storage`（用于原生会话与缓存持久化）。上述三个底层包均不依赖业务主包 `nekos`，由 Cargo 依赖图在编译期强制约束单向依赖。主包包含 `components`、`orchestrator`、`config` 与 CLI 可执行文件；`tools` 直接依赖所需包。业务组件内部的所有权边界通过 Rust 可见性、契约测试与代码审查维护。

## 组件所有权与公开契约

Planning 的持久聚合状态为 `PlanningState`，定义在 [planning/state](../../src/components/planning/state/mod.rs)。它保存后台人物事实、识别进度、Drama 提案及调度状态（其中的创作方向属于待演出提案，而非已发生事实）。正文与场景上下文分别由所属组件维护，Planning 存档标识为 `nekos.planning`。

各业务组件完整拥有其业务模型、状态转换、校验、配置与执行实现：事件生命周期、选角、方向与创作状态归 Planning；正文与表达风格归 Writing；按需建议选项归 Options；表达分类与频率规则归 ExpressionTasks；场景导入归 Scenes；回合完成与时间合法性归 Turns。

Workflow 仅通过组件的公开契约组合能力，负责阶段依赖、并发、业务返修预算与最终原子提交。Workflow 可读取组件公开的业务决定，但不访问组件内部状态布局，也不直接执行提案否决、生命周期变更或时间校验规则：

- Planning 提供私有快照的计划产物、反馈应用操作及类型化只读视图；
- Review 输出反馈，Planning 决定其对计划的影响；
- Writing 与 Review 各自渲染模型输入；
- Turns 校验完成时间并准备提交产物，workflow 决定调用持久化提交的时机。

跨组件复用优先通过拥有者公开的操作、结果或只读视图实现。确有共同语义的回合上下文与组件错误契约在 `components/context.rs` 与 `components/error.rs` 显式共享，共享存储契约位于 `contracts/`。

## 独立建议选项（Options）

Options 是独立的按需辅助组件，由 workflow 调度并记录只读生成尝试，不随正文回合自动执行。业务输入、认知边界与结果接受契约见[按需建议选项](../behavior/options.md)，命令见[CLI](../usage/cli.md#会话命令)，持久化边界见[持久化](persistence.md)。

## 控制流归属

控制流分为两层：

- **Workflow**：决定调用哪些能力、先后与并发关系、返修停止条件以及最终提交时机。
- **业务组件**：决定如何完成单项能力，包括输入历史选择、输出解码、语义校验、局部协议纠错与接受条件。传输级失败处理由 inference 负责。

业务返修与协议纠错分开计数：例如无效的 proposal 引用由组件内部纠正，不重复选角、不创建新的 gameplay attempt，也不消耗 Writer 业务返修预算。Workflow 可决定停止重试，但不能重新定义结果合法性。

## 一轮执行

1. `plan_world` 组织背景、人物、互动、事件、门控与输入约束等独立识别任务；不依赖 `current_input` 的纯后验识别任务（`Persona`、`Interaction`、`Events`、`Relationships`）与空闲后台待机愿望蓄水（`prewarm_wish_generation`，仅在池未满且冷却允许时触发）可在交互式 REPL 等待用户输入的阅读间隙提前预热。预热以独立 `AttemptKind::Prewarm` 对每个已返回的模型调用记录输入、用量和指标（蓄水结果另记录本地 `drama_wish_seed` 阶段并绑定来源祖先与主控人物暂存内存：只要生成时的历史前缀仍在当前已提交历史链上且主控人物未变，未就绪的愿望不会被快速推进的回合中止，而会留在槽位中等待后续任一兼容回合或后续分叉分支原子合入 `WorldPlanningSession`，绝不阻塞回合执行；仅在切换到不兼容历史/会话、修改主控人物或显式丢弃时清理）。愿望预热在槽位无兼容在途/就绪条目时领取令牌并登记结果通道；生成完成后通知调用方已发布，回合提交或放弃后再完成审计收尾。同一提交边界的正文 attempt 按任务和请求输入接手已完成或在途的识别预热响应，复用阶段的用量为零。正文 attempt 接手识别预热时若发现缓存边界不匹配，会立即释放旧条目并触发异步清理。采用识别预热的回合与预热任务共享同一后端会话租约，提交后两者的物理会话均推进到新边界；失败、取消、切换分支/会话或预热被替换时清理未采用的会话且不污染原边界；并发结果保留各自诊断，完成后原子组装至临时状态。人物特质判断在选角后按实际候选收窄；仅在需要时执行 comedy、setups 或 payoff 创作。
2. `TurnNarrativePipeline::generate` 生成本轮故事正文：先生成初稿，再并发运行已配置的审校、单次重复修正与 ExpressionTasks 识别，并按显式预算执行 Writer 返修。重复修正单次合并逐人物的两种判断，仅提供局部 `SOFT` 调整授权，不在返修后重跑。每次返修后并发执行终验（`verification`）与连续性检查（`continuity`），两者均须通过，其中 `continuity` 提供最终经过时间。
3. 外层 attempt 生命周期一次性原子提交终稿、规划状态文档、usage 与请求标识。生成、审校或提交失败时不推进 gameplay head，已记录的诊断与准备结果保留。

`TurnNarrativePipeline` 由外层 workflow 显式注入初稿、返修、审校、终验、返修连续性检查以及可选的重复修正与 ExpressionTasks 客户端引用；各功能绑定独立，正文流程不持有完整 `Clients`，也不依赖 Planning 客户端类型。

[turn_narrative/](../../src/orchestrator/turn_narrative) 划分为 `draft`、`audit`、`revision` 与 `verification` 阶段；workflow 的 `NarrativeTurn` 固定调用上下文与本轮随机流。业务能力分属 [Writing](../../src/components/writing)、[Review](../../src/components/review) 与 [ExpressionTasks](../../src/components/expression_tasks)：

- Planning 的 `PlanReview` 按值接收暂存计划，持有提案目录与否决记录，负责校验反馈归属并合并应用调整；审校完成后返回调整后的计划与本轮新反馈供 workflow 提交。
- Review 的 `ReviewWorldContext` 委托上述操作，显式调用 Writing 与 Review 各自的世界输入渲染器并附上提案否决指导，同时为 ExpressionTasks 提供不含计时与否决包装的 `ReviewView` JSON。
- `RevisionState` 保存后续候选与验证反馈，首轮直接借用固定原稿。
- Writing 使用各自的初稿与返修输入契约，接收 workflow 传入的候选与修复要求并构造模型请求。

共享的 [`components::context`](../../src/components/context.rs) 提供 `TurnContext`、`HistorySelection`、已提交文本渲染与调用权限构造；各能力独立选择历史窗口、准备模型输入并拥有自身决策。`WorldInputs` 保存类型化背景与时间契约，由 Writing 与 Review 各自渲染为模型输入。

`AttemptTrace` 统一记录阶段序号、诊断与用量（诊断事件与准备结果重放不计入模型用量）。并发调用不共享可变 trace，结果由编排层收集，且在传播失败前保留已成功的并行任务结果。

正文审校编排的 `audit_draft` 并发调度 audits、ExpressionTasks 与重复修正。单个表现任务的历史与当前识别批次即使部分失败，也会保留已完成调用的输出、动态输入、完整用量与耗时；按请求顺序遇到首个错误后停止接受标签与写缓存（不执行策略判断，也不生成提交缓存），同时继续收集其余已完成调用的诊断。Audits 按完成顺序记录诊断，表现任务按配置顺序记录诊断；记录操作失败立即传播，记录完成后按 `audits → 表现任务 → 重复修正` 的顺序传播执行错误。返修循环通过 `check_revision` 并发运行终验与连续性检查，先按 `终验 → 连续性` 顺序保存成功输出再传播调用错误；`RevisionState::assess` 由 Review 拥有，负责结果接受、计时与反馈合并，workflow 负责返修预算与重试决定。

## 显式语义

决定程序行为的语义必须由类型或字段表达，字符串仅用于承载内容、标识与展示名称：

- `PlanningTask` 选择能力、结果契约与配置的客户端；`lane` 仅用于历史隔离与诊断。
- `AuditId` 标识审校实例，`AuditTask` 独立表达结果契约与业务语义；`continuity` 的权威性来自任务类型本身（配置要求恰好存在一项 continuity）。
- `RecognitionResult` 拥有独立的 `Persona`、`Interaction`、`Events`、`Relationships` 与 `Coupling` 变体；`Characterizations` 使用独立的选角后结果契约。组装时拒绝重复及缺失的必要部件，并在克隆状态上原子应用。
- `PlanningRequest` 在渲染前声明所选已提交回合序号，再绑定到固定上下文的 turn ID；缺失或重复选择直接报错。
- 领域判断在内部保留强类型结构，仅在调用边界渲染。调度、抽签与提交严格使用明确业务输入，不依赖诊断 JSON、lane 名称或修复文本反推业务状态。

互斥选择及其专属数据在内部通过枚举变体直接持有（如必须成对存在的 payoff ID 与 opening 合并为 `Option<SelectedPayoff>`），而不再通过标签加独立可选字段交叉表达。外部协议的平铺 JSON 保留在所属边界的 wire DTO 中，解码时校验字段组合后构造内部变体，序列化时从变体投影回有效 wire 格式。存档的旧格式转换集中在独立 `storage-migrate` 工具中。

需要遍历变体的纯枚举通过 `strum::VariantArray` 派生完整列表。规划任务的 prompt 与输入窗口子集由 `PlanningTask` 上穷尽匹配的语义方法筛选。`Span` 按从短到长的声明顺序校验时间表，默认分钟数按具体变体穷尽匹配。

运行态配置归属各业务组件；`StartupConfig<State>` 私有持有配置，Orchestrator 直接持有各业务配置，组件仅接收自身所需参数（详见[配置与装配](configuration.md)）。创作请求通过私有 `CreativeStepSettings` 具名视图读取候选数、事件窗口、历史窗口、超时与指令；配置自省的 `DebugConfigInfo` 使用具名对象表达绑定与任务设置，仅用于只读展示，不进入模型请求、缓存键或存档。

请求构造与输出解码保持强类型：[规划请求](../../src/components/planning/planner/requests.rs)由各功能直接选择输入、历史范围与结果 schema。输出 schema 保留 wire 的存在性与可空性（如事件 `block_new_reason` 必须存在，无禁止理由时返回 `null`）。Characterization 在选角前仅准备原提交边界的最小独立快照、指令与候选，选角收窄后再渲染请求；隔离 probe 的完整 offered-pool 请求显式复用同一快照渲染器。模型输入中的世界、hook 与否决反馈通过显式投影排除诊断与被拒绝的旧创作文本。

在协议、持久化和诊断边界可保留动态 JSON，但在进入业务判断前须按契约解码为明确类型。`LogicalContext::json_snapshot` 仅是组件选定路径后的通用传输分区，不决定业务权限；统一列表中的可选字段允许缺失，已绑定的固定字段在纠错重绑时须保持一致。需要重放的 provider 原生消息内容（含 `thoughtSignature` 等扩展字段）原样保留，业务判断不依赖其内部含义。

## 已验证状态的传递

内部接受边界广泛采用泛型 typestate：拥有契约的模块通过按值转换的方法将未检查状态转为已检查或可应用状态。数据和状态字段在拥有校验与接受操作的模块内保持私有（如启动配置、Drama 配置和完成回合分别置于私有子模块），防止同级模块通过结构体字面量或字段修改伪造状态。已检查状态仅提供只读访问，不实现 `Deserialize` 或可变解引用；外部 wire/配置/存档 DTO 反序列化后始终处于未检查状态，需要编辑时须显式转回 `Unchecked`，修改后重新校验。

| 边界 | 状态转换与保留内容 |
| --- | --- |
| Drama 与 Planning 配置 | `DramaConfig<Unchecked> → DramaConfig<ConfigChecked>` 固定已检查名册；`PlanningConfig<Unchecked> → PlanningConfig<ConfigChecked>`（别名 `CheckedPlanningConfig`）同时固定规划名册、窗口、指令及可选 Drama 配对 |
| Writing、Review、Options 与 workflow 配置 | `WritingConfig`、`ReviewConfig`、`OptionsConfig`、`WorkflowConfig` 统一经 `<Unchecked> → <ConfigChecked>` 转为不可变已检查状态（别名 `Checked*Config`），Review 保留由显式任务确定的唯一 Continuity 绑定，表达任务经 `TaskConfig<Unchecked> → TaskConfig<TaskChecked>` 一次性校验后进入 Review 与运行期 |
| 规划识别 | `Background`、`Recognition` 的已检查状态保留背景预览、appearance/activity/creative 更新、必需角色集合与规范化方向 review |
| 世界推进 | `WorldUpdate<UpdatePending> → WorldUpdate<UpdateReady> → apply`；单项识别的已检查结果在聚合内构造私有 `PreparedAdvance`，绑定快照与推进上下文 |
| 选角后人物特质 | `DrawVerdicts<Unchecked> → DrawVerdicts<DrawChecked>`，保留实际候选检查与规划边界标识 |
| 审校反馈 | `ReviewResult<T, Unchecked> → ReviewResult<T, FeedbackChecked>`，携带 `Rejections<RejectionsChecked>`；proposal 引用在目录边界解析一次 |
| 正文草稿与审校 | `TurnDraft<Unchecked> → TurnDraft<DraftChecked>`（别名 `CheckedTurnDraft`）在 Writer 接受边界一次性校验非空与玩家越界；审校、终验、`PreparedTurn` 与持久化写入仅接收已检查草稿 |
| 建议选项与存储 | `OptionSet<Unchecked> → OptionSet<OptionsChecked>` 在生成边界一次性校验并归一化；`StoredOptions<Unchecked> → StoredOptions<StoredChecked>` 区分读库边界校验与写入信任，写库接口仅接收已检查值 |
| 配置装配 | `StartupConfig<Unchecked> → StartupConfig<StartupChecked> → StartupConfig<StartupReady>`、`OrchestratorAssembly<..., Unchecked> → OrchestratorAssembly<..., AssemblyChecked>` 共用跨组件名册与客户端绑定校验；完整不可变配置保存绑定状态，`PreparedBinding` 不重复完整配置；独立客户端通过 `prepare_client` 一次完成检查与准备 |
| 通用调用与输出 | `Invocation<Unchecked> → Invocation<OptionsChecked>` 固定有效选项；`SchemaValue<Unchecked> → SchemaValue<SchemaChecked>` 保留所检查 schema，解码不重验 |
| 持久化与场景 | `Document<Unchecked> → Document<DocumentChecked>`、`SceneFile<Unchecked> → SceneFile<SceneChecked>`、`GenerationAttempt<Unchecked> → GenerationAttempt<AttemptChecked>`，存储写入与 Scenes 导入仅接收已检查值 |

启动配置、客户端设置与准备结果、场景、文档及隔离 Designer 输入均直接持有私有字段，需要批量 getter 的边界使用 `accessory::Accessors` 配合封闭状态约束控制访问。`ClientConfig` 允许读写，读取不代表校验通过；`PreparedClient` 不可原地修改，不持有或借用整份后端配置。

`StructuredRequest` 负责检查前构造，`Invocation<OptionsChecked>::request()` 公开已检查请求的只读引用；`ReviewResult<T, FeedbackChecked>` 通过 `value()` 与 `into_parts()` 提供结果与已解析反馈。`Recognition`、`WorldUpdate` 与 `DirectionReview` 的不同状态持有不同数据，通过聚合、`apply` 或 `advance` 推进。

状态标签仅表达检查种类，不单独代表运行时上下文有效：规划状态还绑定不可变快照与背景标识，接受世界、安装创作状态或人物特质结果会更新边界标识，过期结果无法应用至新状态。`PlanReview` 按值持有不可克隆的 `ProposalCatalog`，审校结果保存目录标识与已解析提案，合并时直接比对标识。`DirectionReview<ReviewPending> → DirectionReview<ReviewChecked>` 保留已计算证据，并在所属 aggregate 内应用。

规划识别、聚合接受与 `PreparedAdvance` 构造集中在私有 `planner::assembly` 模块中；生产路径、外部聚合输入与算法测试共用同一单项识别接受入口。`DrawVerdicts` 的结果与边界标识在识别模块内私有保存。`PlannedWorld` 的创建、审阅与提交操作由聚合所有者持有；创作状态安装仅接收创作模块拥有的不透明对象。`PreparedTurn` 的构造与正文时间校验位于私有 `turns::prepared` 模块。

边界检查按契约层次独立执行：单项合法性、聚合完整性、存储并发边界与 provider 协议各自校验。准备缓存中的 JSON 从外部边界重新进入校验；CLI provider 规范化 schema 与业务原始 schema 各自独立校验。

## 错误边界

各层通过各自的 `Error` / `Result` 表达契约：

- `inference`：区分调用选项、传输、provider 协议、会话缺失与模型响应失败；
- `storage`：区分数据库故障、提交冲突与记录缺失；
- `components::error`：表达业务校验失败；
- `config`：汇总配置解析与校验错误；
- `components::persistence`：共享业务持久化错误类型，保留存储、文档与领域错误来源；
- 文档编解码使用不依赖数据库的 `DocumentError`，`CommitStore` 通过关联类型声明实现错误。

需要决定恢复或拒绝行为的调用方必须在转换前匹配所属边界的强类型错误，不扫描诊断文字。HTTP 重试资格、超时排除与退避由 HTTP 调用层决定；原生会话缺失仅在确认输入未被接受时重建一次；协议纠错由业务组件处理；提交冲突不自动重放业务生成。

当剩余处理仅为错误传播、诊断记录或用户展示时，组件执行、workflow、CLI 与工具使用 `anyhow` 汇总错误并保留完整原因链（REPL 展示完整原因链并在单次命令失败后继续运行）。

## 模型调用边界

[StructuredRequest](../../inference/src/types.rs) 承载指令、schema、输入、调用选项与可选 `LogicalContext`。业务组件直接通过 `StructuredClient` 调用通用 inference 并解码为自身结果类型。

`ModelOutput` 区分值、usage、metrics 与附加上下文，原生模型响应通过可选 `ModelContent` 保留，供需要签名或原生消息历史的组件使用。Writer 选择完整的已提交逻辑历史，`native_history` 处理原生字段与跨 attempt 签名，通用 inference 管理物理会话。

`StructuredClient` 的结构化调用与 `Runtime` 执行入口按值接收请求；选项包装器修改自身持有的请求，执行边界构造不可变的 `Invocation`，transport 借用该 `Invocation`。通用 `execute_typed` 在客户端返回后检查输出并解码。Writer、Review、ExpressionTasks 各自拥有请求构造与解码入口，直接接收通用 `StructuredClient`。Review 由显式 `AuditTask` 选择对应 wire schema 与结果解码：普通与人物审校使用 `AuditWire`，连续性审校使用 `ContinuityAuditWire`（额外要求非空 `u32` 分钟数，缺失、`null`、负数及超范围均拒绝），终验复用 `AuditWire` 并在解码边界将 `requires_revision` 映射为 `VerificationResult.passed`（`!requires_revision`），从而与同构审校共享输出 schema 前缀缓存。`tools` 中的 claim ledger 扩展复用生产 `audit_schema(task)` 与 `decode_audit(task, value)`。

Provider 缓存机制由 inference 维护。各任务按业务契约选择输出 schema；schema、指令或 lane 变化均可能影响缓存命中。

Planning 的客户端容器、执行器与选项包装器通过泛型按值持有或借用客户端。工厂显式构造持有 runtime 与可选存储的 `InferenceClient`，Orchestrator 持有并借用该实例以保留原生命周期所有者。独立调用需要持久会话复用时，须显式构造带存储的 `InferenceClient` 或使用客户端工厂。

`History` 与 `Snapshot` 表达逻辑上下文需求；物理会话是否复用由 backend 策略、配置指纹与状态决定。`lane` 仅标识作用域。`StructuredClient::cache_identity()` 默认为 `None`（自定义客户端不启用持久准备缓存）；内置客户端提供不含凭据的配置指纹，准备键包含客户端标识、请求名、指令、schema、有序输入、缓存边界与调用选项。

## 扩展方式

新增业务能力时，在组件中定义输入与可序列化结果、构造通用请求并校验结果，然后在 workflow 接入依赖、预算与诊断记录；需要持久状态时由所属组件编码新文档并加入同一提交批次，读取时固定 `Boundary`（见[持久化](persistence.md)）。新增业务能力本身不要求修改每个 backend 或给 SQLite 增加领域字段；仅当扩展模型协议或事务语义时才需修改对应底层包。

验证入口：[组件边界](../../tests/component_boundaries.rs)、[通用结构化调用](../../tests/structured_calls.rs)、[推理](../../tests/inference.rs)、[运行时](../../tests/runtime.rs)、[存储文档迁移](../../tests/document_migration.rs)。

## 规划与审校的接受边界

`WorldPlanningSession` 在生命周期内不可变借用 `CheckedPlanningConfig` 中可选的 `DramaConfig`，持有已校验的名册、窗口与按会话渲染的指令。已提交上下文按值移入 session，规划结束后随计划归还 workflow 供审校借用。Session 通过只读 `state()` 暴露临时规划状态；创作组件消费准备过程并产出不借用上下文的 `CreativeUpdate`，再经显式入口安装。

背景与单项识别分别转换为 `Background<BackgroundChecked>` 与 `Recognition<RecognitionChecked>`。识别的待检查状态为 `RecognitionPending`，校验后在 `CheckedRecognition` 变体中保存结果与派生状态，所属快照与背景标识独立保留（单项识别不推进方向或选角）。聚合消费这些状态，校验缺失、重复、所属快照、背景标识与批次完整性后推进临时规划状态，生成仅包含待应用世界、识别输出、抽样 seed、本轮决定与原边界标识的 `WorldUpdate<UpdateReady>`；`apply` 校验原规划边界有效后原子应用。外部完整 DTO `WorldPlanningUpdate` 通过 `WorldUpdate::new(...).prepare(...)` 进入同一路径。

关闭规划以 `Option<PlannedWorld>` 表示；`PlanReview` 提供提案目录（含 `environment:<id>:turn-<n>` 与 `wish:<id>:turn-<n>`）、反馈操作及 `WritingView`（含可选只读 `environment_proposal` 与 `wish_proposal`）和 `ReviewView`。`PreparedTurn` 通过 `PlanningCommit` 的公开时间契约校验正文计时，Turns 的持久化函数按值接收准备好的内容与 Planning 文档编码产物。

`PlanningCallExecutor` 的两阶段接口支持并发发起调用，并在背景完成后执行依赖背景的语义校验。识别与创作共用相同的 schema/语义校验、局部协议纠错与竞争结果保存路径；`PreparedOutput` 独立携带来源，重放以 `local/prepared_cache` 记录且用量为零。创作调用的超时由 workflow 统一控制。

模型审校由 `auditing::audit` 执行，单项请求接收 `AuditConfig` 与具名 `AuditInput`；`auditing::verify` 与 `auditing::check_revision_continuity` 分别接收 `VerificationConfig` 与 `SingleReviewConfig`。ExpressionTasks 负责按规则、人物与回合的识别、来源绑定缓存及统计决策，Review 将其结构化决策转换为 `Finding`。

Review 内的[重复修正](../behavior/repetition.md)拥有独立的 `RepetitionConfig`、请求、逐人物结果与接受边界，使用独立客户端调用通用 inference。Planning 的 [`RepetitionView`](../../src/components/planning/output.rs) 仅投影当前写作方向、关系取向、事实与本轮提案引用（`pending_opening_references()` 覆盖 `reactive_comedy:*`、`comedy_escalation:*`、`environment:*` 与 `wish:*`）。已检查反馈保留来源与 `EditableScope`，以 `AuthorizedAdjustment` Finding 合并。workflow 仅在初稿后安排这一次调用并记录诊断。

各能力在调用边界渲染指令。历史范围保留 `HistorySelection::Full | Recent { turns }`，正文选择与权威边界使用同一规则；ExpressionTasks 为每个目标回合分别选择同期上下文，不以当前正文回填历史标签。Persona 始终仅使用已提交证据。

`DramaState` 保持单一原子聚合。`CreativeState` 的事件记录、hook 生命周期与本轮选择在临时值上组合后一次应用，内部失败时丢弃暂存值。Hook 候选接受先完成覆盖与数量检查，再追加结果。方向生命周期组合为 `DirectionCore`；普通选角统一消耗活动、场合与转移许可。

业务验证仅在调用期间借用已提交正文，不在准备对象中重复持有完整正文。审校结果在记录诊断后按值转为 Finding；返修判定拒绝时归还同一候选，固定原稿始终保留给终验。ExpressionTasks 仅针对配置窗口内的目标准备识别请求，候选标签仅在同一正文提交时保存。Writer 解码按值接收正文字符串，仅在修正转义换行时重建文本。

Drama 的 `appearances` 由 `prepare_appearances` 校验完整输入后仅复制窗口保留数据；不可用角色在 facet 候选构造前排除，场景无限制时直接借用原 eligibility。协议与持久化类型的手写序列化直接借用字段，避免 `serde(into)` 隐式克隆聚合；只读 JSON 解码直接借用 `Value`。

## Planning 内部职责

Planning 聚合持有完整临时状态，各领域模块提供明确结果。业务优先级与生命周期见[Drama 规划](../behavior/planning-and-casting.md)，修改流程见[开发规则](../development.md#planning-的后续演进)。

`advance_round_state` 通过显式分支表达本轮创作目标优先级，`draw_reactive_comedy` 负责 Reactive 的门控、抽签与诊断，仅在前序目标均未选中且允许创作时调用（普通方向推进先于目标选择执行）。

| 部分 | 规则负责人 | 传递的结果 |
| --- | --- | --- |
| 识别接受 | 所属任务校验合法性、证据与来源；聚合校验完整性及方向与实际事件的一致性 | 已检查事实及更新 |
| 本轮决策 | `drama/advance` 负责推进顺序与创作优先级；候选视图承载限制，算法负责抽样，`drama/lifecycle` 负责分配约束 | `RoundDecision`：事件设计许可与 Comedy/Payoff 目标 |
| 创作 | `creative` 根据决定生成、筛选、审校与修订 | 绑定 session 当前边界与创作准备标识的结果 |
| 状态应用 | `drama/lifecycle` 安装分配、更新生命周期、维护占用、历史与否决来源 | 完整临时计划 |
| Workflow | 调用顺序、并发、超时控制、诊断记录与最终提交 | 可提交终稿与计划 |

分配准备通过可变借用绑定目标状态；创作使用完整临时快照，`CreativeUpdate` 在应用前校验来源边界，成功后更新边界标识（跨 session、过期或重复应用均失败且不改状态）。准备标识不进入模型请求、缓存或存档。人物特质在选角后更新同一计划，创作随后读取已选中的方向。

Planning 的边界、背景接受、创作准备、修订版本与提案目录各自使用具名 ID 类型。进程内 `AtomicU64`（`Relaxed` 顺序）负责生成唯一编号，复制 ID 保留原值，接受状态变化时分配新 ID；编号不进入请求、缓存与存档，计数空间耗尽时直接报错。

独立关系取向同样归属 Planning 聚合：所属识别任务提供已检查的候选机会与新正文实现批次；关系状态操作负责证据记录、机会累计、组间选择与单次抽取。Workflow 仅在普通人物特质识别之后调用该操作。该功能不借用普通选角压力或 Direction 生命周期，Writer 与 Review 消费绑定本轮的明确取向。完整规则与配置见[人物特质与关系取向](../behavior/relationships.md#独立关系取向)与[配置设计](configuration.md)。

### 审查的历史方向投影

`ReviewView` 保留全部实际事件（包括已结束事件）、伏笔、否决反馈、当前方向与活动状态。已结束方向仅针对实际事件的 `source_direction` 提供 `retired_direction_references`（包含被引用方向的 ID、退出类型、退出回合及 `actor`/`facet_id`），不发送历史侧面全文、旧 opening、实现记录或调度理由。

审查输入不携带出场计数及其进度、调度压力、冷却、决策时间或 `setup_attempted` 内部记录；这些数据仍完整保存在 Planning 状态中供调度与生成逻辑使用。

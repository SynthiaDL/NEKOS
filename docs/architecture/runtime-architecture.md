# 运行时架构

NEKOS 的变化主要发生在 workflow、业务部件和命令行交互。模型调用与持久存储提供稳定的通用契约，使新增业务任务通常无需修改每个 backend 或数据库实现。

本文描述当前实现。后续扩展、契约调整及例外处理遵守 [开发规则](../development.md)；具体文件布局与阶段数量可以随需求演进。

## 职责与依赖

| 部分 | 当前实现 | 职责 |
| --- | --- | --- |
| Workflow 编排 | [orchestrator/](../../src/orchestrator) | 阶段依赖、并发、截止时间、业务返修预算、诊断记录和最终提交 |
| 业务部件 | [components/](../../src/components) | 输入选择、prompt/schema、结果解释、领域不变量和单项能力的执行 |
| 模型调用 | [inference/](../../inference/src) | 通用结构化请求、provider 协议、原生响应、会话与缓存 |
| 持久化 | [storage/](../../storage/src) 与 [contracts/persistence.rs](../../contracts/src/persistence.rs) | 提交、分支、版本化不透明文档、诊断、准备结果及后端状态 |
| 命令行 | [cli/](../../src/cli) | 参数入口、客户端装配、REPL 与结果展示；通用配置解析在 `config/` |

组件通过各自的持久化自由函数将领域对象编码为存储文档，函数显式接收 `&Storage`；具体归属见 [持久化](persistence.md#业务读写归属)。这些函数依赖中立存储，不含 SQL 或 provider 协议；`Storage` 不附带业务便捷方法。`contracts/` 保存共享的持久化、usage 和中立后端会话/缓存记录；Storage 不依赖 inference。

数据库布局与历史升级独立于业务 runtime。轻量包 [storage-schema/](../../storage-schema) 持有当前 SQL 和 SQLite 布局版本，runtime 仅初始化空库及检查已有库；[storage-migrate/](../../storage-migrate/README.md) 持有历史布局识别、升级和备份操作，通过显式命令运行，不依赖 runtime 或模型配置。规划状态 v16–v26 至 v27、旧正文、统计记录与受影响缓存都由该工具处理；组件只读取当前格式，不增加已移除世界版本的支持。

这一拆分让历史业务数据转换退出中立 storage 的启动路径。当前布局由共同包维护，避免工具复制 SQL 后与 runtime 漂移，也避免工具反向依赖整个 runtime。只增加 CLI 包装但继续由 `Storage::open` 迁移，无法形成显式升级边界；将维护工具放入现有实验 `nekos-tools` 则会改变其不打开 gameplay 数据库的约定，因此单独建包。提交原子性、分支 parent 链及 tombstone 语义保持不变；迁移的操作限制与验证见 [持久化](persistence.md#版本与迁移)。

实验入口及其文件路径、artifact DTO、变体开关和输出报告位于 [`tools/`](../../tools/README.md)。工具依赖生产能力；主项目不保存仅供工具使用的来源或实验状态。可复用的业务请求、schema、领域校验和中立传输继续由所属生产模块维护，工具通过这些入口调用。隔离 Designer 的请求封装在工具侧；生产创作管线自行选择历史和业务输入，两者共用候选接受规则。

运行时装配指把用户配置转换成客户端和角色分配，再构造 `Orchestrator`。它是 CLI 的启动工作；每项功能的配置在 `runtime.toml` 明确声明，workflow 使用按功能建立的客户端绑定。

## Cargo 包边界

`nekos-contracts` 持有中立契约；`nekos-storage` 依赖 contracts 与 storage-schema；`nekos-inference` 依赖 contracts 与 storage，后者用于原生会话和缓存持久化。三个包均不依赖业务主包 `nekos`，Cargo 依赖图约束这个方向。主包保留 components、orchestrator、config，以及 CLI binary；tools 直接依赖使用到的包。

这次拆分把已有基础设施边界交给编译器约束，替代仅靠目录约定的隔离。只移动目录不能阻止反向引用；逐个拆业务组件则会扩大公共接口和装配成本，因此暂不采用。业务组件内部所有权仍由可见性、契约测试和审查维护。调用方全部使用新包路径，不保留旧模块重导出。

拆分保持配置、模型请求、缓存身份、存档格式及提交语义，不需要数据迁移，也不承诺构建速度提升。验证覆盖 workspace 调用方、各包单元与文档测试、跨包持久化/推理/运行时测试及 CLI 进程协议。

## 组件所有权与公开契约

Planning 的持久聚合状态命名为 `PlanningState`，定义在 [planning/state](../../src/components/planning/state/mod.rs)。它保存后台人物事实、识别进度、Drama 提案及调度状态；其中的创作方向不等于已经发生的事实，也不构成完整世界数据库。正文和场景上下文分别由所属组件维护。存档标识为 `nekos.planning`；迁移边界见 [持久化](persistence.md#版本与迁移)。

已采用按能力归属的组件组织。此前横向拆分模型与执行代码，使 workflow 及消费者需要进入世界/Drama 状态应用反馈；因此每个组件完整拥有其业务模型、状态转换、校验、配置和执行实现；内部模块按实际复杂度组织。事件生命周期、选角、方向与创作状态归 Planning，正文与表达风格归 Writing，按需建议选项归 Options，表达分类和频率规则归 ExpressionTasks，场景导入归 Scenes，回合完成和时间合法性归 Turns。

Workflow 只依据组件的公开契约组合能力，负责依赖、并发、业务返修预算及最终原子提交。它可以读取明确公开的业务决定，但不访问组件内部状态布局，不直接执行提案否决、生命周期变化或时间合法性规则。Planning 提供私有快照的计划产物、反馈应用操作和消费者所需的类型化只读视图；Review 输出反馈，Planning 决定其对计划的影响；Writing 与 Review 分别渲染自己的模型输入。回合组件校验完成时间并准备提交产物，workflow 决定何时调用 Turns 的持久化函数提交。

复用首先在所属组件内部处理。其他组件使用拥有者公开的操作、结果或视图；多个调用方不改变所有权。确有共同语义的回合上下文与组件错误契约在 `components/context.rs`、`components/error.rs` 显式共享，不将各能力配置、prompt 或策略合并。共享存储契约仍在 `contracts/`。各组件的持久化函数使用所属组件的存档类型编码文档，不使存储后端依赖业务类型。

考虑过只移动目录、继续公开可变快照，或保留顶层 domain 并增加重导出；这些方案不能消除 workflow 和其他消费者对内部状态的了解，故本次同时迁移调用契约，不保留旧路径兼容层。组件边界不要求统一 trait、运行引擎或不可解释的动态结果，也不隐藏 workflow 需要独立调度的创作与审校步骤。

迁移保持模型请求与 schema、配置取值、抽样身份、协议纠错及业务返修预算、存档来源与失败原子性。验证包含调用方及工具编译、跨目录/快照反馈拒绝、反馈视图与事实保留、时间越界拒绝、分支与提交冲突及完整离线回归；依赖检查确保 workflow 不重新进入组件内部模型。

## 独立建议选项（Options）

Options 是独立的按需辅助组件，由 workflow 调度并记录只读生成尝试，不随正文回合自动执行。业务输入、认知边界和结果接受契约见[按需建议选项](../behavior/options.md)；命令见[CLI](../usage/cli.md#会话命令)，持久化边界见[持久化](persistence.md)。

## 控制流归属

控制流在两层都存在。Workflow 决定调用哪些能力、先后及并发关系、何时停止返修、何时提交。部件决定如何完成一个能力，包括输入历史、输出解码、语义校验、局部协议纠错和接受条件。传输级失败处理由 inference 负责。

业务返修与协议纠错分开计数。例如无效的 proposal 引用由部件纠正，不重复选角、不创建新的 gameplay attempt，也不消耗一次 Writer 业务返修。Workflow 可决定停止重试，但不能重定义某个结果是否合法。当前没有引入 DSL、脚本执行引擎或通用 Step 接口。

## 一轮执行

1. `plan_world` 组织背景、人物、互动、事件等独立识别任务；并发结果保留各自诊断，完成后原子组装到临时状态。角色化判断在选角后按实际候选收窄。仅在需要时执行 comedy、setups 或 payoff 创作。
2. `TurnNarrativePipeline::generate` 生成当前轮故事正文：先生成 draft，并发运行配置的审校，按配置并行执行单次重复修正、配置的 ExpressionTasks 识别，按显式预算进行 Writer 返修。重复修正一次合并逐人物的两种判断，只提供 SOFT 调整授权，不在返修后重跑。每次返修后的 verification 和 continuity 并发执行；两者必须通过，continuity 提供最终经过时间，不以去重未完全落实为失败理由。
3. 外层 attempt 生命周期一次提交终稿、规划状态文档、usage 和请求身份。生成、审校或提交失败不推进 gameplay head；已记录诊断和准备结果可保留。

`TurnNarrativePipeline` 由外层 workflow 显式注入初稿、返修、审校、验证、返修连续性检查以及可选重复修正、ExpressionTasks 的客户端引用；各功能绑定独立，正文流程不持有完整 `Clients`，也不依赖 Planning 客户端类型。

[turn_narrative/](../../src/orchestrator/turn_narrative) 分为 draft、audit、revision 和 verification 阶段；workflow 的 `NarrativeTurn` 固定调用上下文和本轮抽样身份。业务能力分属 [Writing](../../src/components/writing)、[Review](../../src/components/review)、[ExpressionTasks](../../src/components/expression_tasks)。Planning 的 `PlanReview` 按值接收暂存计划，拥有提案目录身份、否决记录，负责检查反馈归属、合并并应用调整；审校完成后消费式返回同一份调整后的计划和本轮新反馈，供 workflow 提交，不再另存完整计划副本并重新应用反馈；Review 的 `ReviewWorldContext` 委托这些操作，显式调用 Writing 与 Review 各自的世界输入渲染器并为两方附上提案否决指导，同时为 ExpressionTasks 提供不带计时与否决包装的 `ReviewView` JSON；`RevisionState` 保留后续候选和验证反馈，首轮直接借用固定原稿；Writing 使用自己的初稿/返修输入契约，workflow 将候选和修复要求传入，Writing 自行构造模型请求。

共享的 [`components::context`](../../src/components/context.rs) 提供 `TurnContext`、`HistorySelection`、已提交文本渲染和调用 authority 构造。它只携带上下文与身份；各能力独立选择历史窗口、准备模型输入并拥有自身决策。`WorldInputs` 保留类型化背景和时间契约，Writing 与 Review 分别将这些数据渲染为自己的模型输入。

`AttemptTrace` 统一记录阶段序号、诊断与用量。诊断事件和准备结果重放不新增模型用量。并发调用不共享可变 trace；结果由编排层收集记录，成功的兄弟任务结果在传播失败前也应保留。

正文审校编排的 `audit_draft` 显式安排 audits、ExpressionTasks 和重复修正的并发；具名记录操作分别保存已返回的表现任务结果和重复修正结果。单个表现任务的历史与当前识别批次即使部分失败，也携带已完成调用的输出、动态输入、完整用量和耗时；语义接受或缓存写入失败不抹去该调用的诊断。按请求顺序遇到首个错误后停止接受标签和写缓存，不执行策略判断、不产生候选提交缓存，但继续收集其余已完成调用的诊断。Audits 继续按完成顺序落诊断，表现任务结果按配置顺序落诊断；记录操作失败立即传播，记录完成后按 audits、表现任务、重复修正的顺序传播执行错误。返修循环通过 `check_revision` 并发运行终验和连续性检查，先按终验、连续性的顺序保存成功输出，再传播调用错误并返回具名检查结果；`RevisionState::assess` 仍由 Review 拥有，负责接受、计时和反馈合并，workflow 保留返修预算及重试决定。

## 显式语义

影响行为的意义必须由类型或字段表达，字符串只承载内容、标识和展示名称。

- `PlanningTask` 选择能力与结果契约，也用于查找其明确配置的客户端。lane 用于历史隔离及诊断，不能用来猜 schema 或任务种类。
- `AuditId` 标识一个审校实例，review 的 `id` 和客户端表键在配置边界解析为该类型；同一 `AuditTask` 可有多个不同 ID 的实例。`AuditTask` 独立表达结果契约和业务语义；continuity 的权威来自任务类型，不来自 ID 文本、列表位置或 prompt 内容。配置要求恰好一项 continuity。
- `RecognitionResult` 有独立 Persona、Interaction、Events、Relationships 和 Coupling 变体；Characterizations 使用独立的选角后结果契约。组装拒绝重复及缺失的必要部件，在克隆状态上原子应用，不通过拼接 JSON 字段隐式继承默认值。
- `PlanningRequest` 在渲染前声明所选已提交回合序号，再绑定到固定上下文的 turn ID。缺失或重复选择应报错，workflow 不扫描 prompt JSON 猜历史权限。
- 领域判断保留结构化数据，调用边界再渲染。不要通过搜索修复说明、lane 名称或诊断 trace 恢复业务状态。JSON 适合协议、存储和诊断边界，内部决策优先使用类型。

选择及其专属数据在内部由一个枚举变体持有，不再用标签与独立可选字段交叉表达。配置后端、对象关系、提案内容和创作计划各自拥有其变体；必须一起存在的 payoff ID 与 opening 合为 `Option<SelectedPayoff>`。`Option` 与 `Result` 也用于表达有无或成功失败，无需为独立选项强造互斥分支。各领域细节见 [Drama](../behavior/planning-and-casting.md)，配置见 [配置设计](configuration.md)，存储与缓存分别见 [持久化](persistence.md) 和 [后端](backends.md)。

创作准备的 `OpeningPlan` 与已选产物分开表达：`SelectedOpening` 保留 preparation/revision 身份，私有 `SelectedContent` 的每个变体共同持有该类计划所需数据与对应 opening（或环境候选）。选择时直接构造合法变体，完成时穷尽匹配，不再交叉匹配两个独立枚举；审校与返修从该产物读取任务、在场人物、侧面抽签和候选投影。模型请求、schema、存档字段及跨准备/过期返修拒绝规则保持不变。

外部协议的平铺 JSON 可以保留在所属边界的 wire DTO 中。解码检查相关字段组合，再构造内部变体；序列化从变体投影回有效 wire 形状。引用、文本、范围、快照身份和状态转换合法性仍由各接受边界验证。存档的已知旧形状只由独立 migrate 工具转换，不作为当前模型结果的兼容入口。

当前需要遍历变体的无数据枚举通过 `strum::VariantArray` 派生完整列表：任务与后端配置校验、审校 schema 测试、状态统计、默认表现规模和时间跨度校验不另维护枚举清单。规划任务的 prompt 和输入窗口子集由 `PlanningTask` 上穷尽匹配的语义方法筛选；调用顺序和带期望结果的测试用例仍显式表达。`Span` 的声明顺序为从短到长，时间表按此顺序校验；默认分钟值按具体变体穷尽匹配，不通过列表位置绑定。

运行态配置类型随 Planning、Writing、Review、ExpressionTasks 和 workflow 的职责归属各模块；`StartupConfig<State>` 直接私有持有各项配置，各业务模块拥有自己的文件契约、prompt 来源和策略加载，`config/` 只提供通用文件读取、TOML 解码与启动装配。Orchestrator 直接持有各项业务配置，组件只接收自身所需的配置或参数。模型绑定、prompt 来源、上下文窗口与创作数量按功能独立配置，详见 [配置与装配](configuration.md)。

创作请求通过私有 `CreativeStepSettings` 具名视图读取各功能独立的候选数、事件窗口、历史窗口、超时与指令，不用位置元组传递。配置自省的 `DebugConfigInfo` 使用具名模型绑定、审校绑定、任务绑定与重复检查设置；这些只读展示数据不共享或继承生产配置。其 Rust 字段及序列化结果均按名称表达（绑定为 `backend`/`model` 对象，任务为 `id`/`enabled`/`binding` 对象），CLI 中文展示保持原有格式；它们不进入模型请求、缓存身份或存档。存储阶段读取以私有具名行承接 SQL 字段，整数范围检查仍在数据库读取边界，Usage JSON 解码仍在外层完成，数据库布局和错误分类不变。

审查中发现字符串判断时，先查它是否在代替缺失契约。不要机械地把所有文字改成 enum；对真正影响行为的语义建立契约。测试应能独立改变标签、顺序和 lane 而不改变业务含义。

请求构造与输出解码分别保持业务类型。[规划请求](../../src/components/planning/planner/requests.rs) 由各功能直接选择输入、历史范围和对应结果 schema，不再从完整 background/drama 请求裁剪字段。输出 schema 保留原 wire 的存在性与可空性：例如事件 `block_new_reason` 必须出现，但没有禁止理由时显式返回 `null`。Characterization 在选角前只准备原提交边界的最小拥有型快照、独立指令及候选，包括所选历史、方向、开放事件和公共输入；候选收窄后才首次渲染请求，不预先构造完整请求再覆盖。隔离 probe 的完整 offered-pool 请求显式调用同一快照渲染器；creative 同样保留类型化选角与 payload。模型输入中的世界、hook 和否决反馈通过显式投影排除诊断及被拒绝的旧创作文本，不递归扫描 JSON 字段形状来识别业务对象。

在协议、持久化和诊断边界，可以保留动态 JSON；进入业务判断前，应按所属契约解码为明确类型。`inference/` 使用 JSON 表示 schema 和 provider 原生消息，`storage/` 与持久化契约保存不透明的文档载荷；业务组件也可保留无效模型响应，用于局部协议纠错。这些用途不表示可以从 JSON 字段形状或渲染文本推断业务任务与控制流。

`LogicalContext::json_snapshot` 是组件明确选择路径后的通用传输分区，不据此决定业务权限；统一列表中的可选字段允许缺失，已绑定的固定字段在纠错重绑时必须保持一致。

- 保存需要重放的 provider 原生消息内容，包括 `thoughtSignature` 等扩展字段；业务判断不依赖这些字段的内部含义。请求由调用契约构造，不要求整份 raw request 原样落库。
- 对已知旧存档格式的专门转换集中在独立 migrate 工具；主程序只按当前存档契约解码、校验；不得用存档兼容转换宽松接受当前模型输出。
- 调度、抽签和提交使用明确的业务输入，不得通过读取诊断 JSON 决定行为，也不得将诊断内容纳入抽签种子。

## 已验证状态的传递

内部接受边界采用泛型 typestate：拥有契约的模块通过消费式方法把未检查状态转换为已检查或可应用状态。数据和状态字段在拥有检查与接受操作的模块内保持私有；启动配置、Drama 配置和完成回合分别放在私有子模块，使 loader、领域实现和时间工具等 sibling 模块不能通过结构体字面量或修改字段伪造状态。已检查状态只提供只读访问，不实现 `Deserialize` 或可变解引用。外部 wire/配置/存档 DTO 保持原形状，反序列化只能得到未检查输入。需要编辑时显式取得未检查输入或消费为 `Unchecked`，修改后重新进入检查边界；旧证明不会随输入传递。

| 边界 | 状态转换与保留内容 |
| --- | --- |
| Drama 与 Planning 配置 | `DramaConfig<Unchecked> → DramaConfig<ConfigChecked>` 固定已检查名册；`CheckedPlanningConfig` 同时固定规划名册、窗口、指令及可选 Drama 的配对 |
| Writing、Review 与 workflow 配置 | 各自原始配置消费为不可变 `Checked*Config`，Review 保留由显式任务确定的唯一 Continuity 绑定；执行时不重验静态配置 |
| 规划识别 | `Background`、`Recognition` 的检查状态保留背景预览、appearance/activity/creative 更新、必需角色集合和已规范化方向 review；聚合直接使用这些结果 |
| 世界推进 | `WorldUpdate<UpdatePending> → WorldUpdate<UpdateReady> → apply`；单项识别的已检查结果在聚合内构造私有 `PreparedAdvance`，绑定快照和推进上下文 |
| 选角后角色化 | `DrawVerdicts<Unchecked> → DrawVerdicts<DrawChecked>`，保留实际候选检查和规划边界身份 |
| 审校反馈 | `ReviewResult<T, Unchecked> → ReviewResult<T, FeedbackChecked>`，携带 `Rejections<RejectionsChecked>`；proposal 引用在目录边界解析一次，合并保留解析结果 |
| 配置装配 | `StartupConfig<Unchecked> → StartupConfig<StartupChecked> → StartupConfig<StartupReady>`；完整不可变配置保存绑定证明，启动准备结果为不重复完整配置的 `PreparedBinding`；独立客户端的 `PreparedClient` 由 `prepare_client` 在同一操作内检查并准备 |
| 通用调用与输出 | `Invocation<Unchecked> → Invocation<OptionsChecked>` 固定有效选项；`SchemaValue<Unchecked> → SchemaValue<SchemaChecked>` 保留所检查 schema，解码不重验 |
| 持久化与场景 | `Document<Unchecked> → Document<DocumentChecked>`、`SceneFile<Unchecked> → SceneFile<SceneChecked>`，存储写入和 Scenes 导入只接收已检查值 |

启动配置、客户端设置与准备结果、场景、文档和隔离 Designer 输入直接持有私有字段，不再通过公开的数据包装和通用 `Deref` 暴露内部布局。`ClientConfig` 始终是未检查输入，允许读取和修改设置；读取不代表绑定有效。`PreparedClient` 不可原地修改、不实现 `Deserialize`，也不持有或借用整份后端配置；绑定检查归属及取舍见[配置装配](configuration.md#装配与持久状态)。需要批量 getter 的边界使用 `accessory::Accessors`，以所属模块的封闭状态约束限制访问；可配置参数仍由各功能独立持有，宏只复用访问代码。启动配置仅在 Ready 状态于库内部消费式拆解，`Orchestrator::from_startup` 接收完整聚合以保留绑定证明；自定义客户端经 `Orchestrator::new` 一次验证完整绑定；文档和场景在各自 Checked 状态拆解供持久化使用。文件解码使用私有 wire 辅助类型，状态不进入外部格式。

独立请求和模型结果仍保留各自契约：`StructuredRequest` 负责检查前的调用构造，`Invocation<OptionsChecked>::request()` 才公开已检查请求的只读引用；`ReviewResult<T, FeedbackChecked>` 通过只读 `value()` 和消费式 `into_parts()` 提供结果与已解析反馈。它们不提供未检查状态的通用解引用。Drama 直接拥有私有配置数据和已验证名册，只提供不可变借用；`SchemaValue`、`Rejections`、`DrawVerdicts`、`PreparedAdvance`、`Background` 继续保留所属 schema、目录、规划边界或快照。`Recognition`、`WorldUpdate` 和 `DirectionReview` 的不同状态持有不同数据，消费仍通过聚合、`apply` 或 `advance`，不增加绕过身份检查的通用拆解接口。

状态标签表达检查种类，不能独自证明运行时上下文相同。规划证明还绑定不可变快照及具体背景的身份；接受世界、安装创作状态或角色化结果会更换边界身份，过期结果不能应用到新状态。`PlanReview` 按值持有不可克隆的 `ProposalCatalog`，目录直接拥有提案列表，只向消费者提供不可变借用。审校证明保存目录身份及已解析提案，不延长目录生命周期；合并时只比较身份，不重新检查引用。内部 `PreparedAdvance` 持有单项接受结果组装的快照与借用上下文，推进时不能替换它们。方向 review 使用 `DirectionReview<ReviewPending> → DirectionReview<ReviewChecked>` 保留已计算证据，应用只在所属 aggregate 内执行。

规划识别、聚合接受和 `PreparedAdvance` 的构造集中在私有 `planner::assembly` 所有者内；准备路径直接复用单项识别保存的证据，领域推进只消费该对象。生产、外部聚合输入与算法测试均经过单项识别接受入口，不另维护独立 assessment 校验路径；测试只准备显式上下文和输入，不复制业务检查。`DrawVerdicts` 的结果与边界身份在识别模块内私有保存，消费时在该模块检查规划边界，不能从 sibling 取出证明并替换结果。`PlannedWorld` 与反馈、审阅和提交操作也由聚合所有者持有，只有合法的规划完成操作能创建它；规划 session 的构造、状态更新与完成操作同置该所有者，请求渲染模块通过只读接口取数，不能先伪造 session 再完成。创作状态安装消费创作模块拥有的不透明对象，不接受裸 `DramaState`。不提供接受裸快照的包装工厂。`PreparedTurn` 的构造和正文时间校验位于私有 `turns::prepared` 模块。

边界检查按契约区分：单项合法性、聚合完整性、存储并发边界以及 provider 协议不是同一项检查。准备缓存中的 JSON 从外部边界重新进入检查；同一次调用得到的检查状态在内部保留。CLI provider 规范化 schema 和业务原始 schema 可能不同，两者仍各自检查。typestate 不用于删除这些独立约束，也不持久化进存档。隔离工具的输入 DTO 和检查状态由 `tools` 持有，候选接受仍复用生产领域校验。

验证包括跨规划快照、跨背景、过期世界更新和跨 proposal 目录的拒绝测试，以及编译失败示例，确保未检查输入不能直接应用或构造客户端、已检查配置不能原地修改或重复转换、序列化数据不能伪造检查状态。这些状态检查保持抽样输入、事务与重试预算；配置版本及迁移以 [配置设计](configuration.md) 为准，规划状态存档为 v27，v16–v26 通过独立 migrate 工具升级。

## 错误边界

各层通过自己的 `Error` / `Result` 表达契约：`inference` 区分调用选项、传输、provider 协议、会话缺失及模型响应失败；`storage` 区分数据库故障、提交冲突和记录缺失；组件的 `components::error` 表达业务校验失败；`config` 汇总配置解析与校验；`components::persistence` 仅共享业务持久化错误类型，保留存储、文档和领域错误来源。文档编解码使用不依赖数据库的 `DocumentError`，通用 `CommitStore` 通过关联类型声明实现的错误。

需要决定恢复或拒绝行为的调用方，在转换前匹配所属边界的类型，不扫描诊断文字。HTTP 重试资格、超时排除和退避由 HTTP 调用层决定；错误类型不提供全局 `is_retryable()`。原生会话缺失仍只允许在确认输入未被接受时重建一次。协议纠错由业务部件处理校验结果，提交冲突不自动重放业务生成。

当剩余处理只有失败传播、诊断记录或用户展示时，组件执行、workflow、CLI 和工具使用 `anyhow` 汇总错误；根 `Error` / `Result` 是该诊断类型的导出，不再枚举所有层的失败。转换和添加上下文保留原始原因链；恢复逻辑不依靠从汇总错误反向猜测类型。REPL 展示完整原因链，单次命令失败后继续输入。函数文档优先说明调用方需要据此采取行动的失败条件，不要求为所有传播错误补齐 `# Errors`。

错误分类保持重试预算、缓存降级条件、会话清理和原子提交行为；验证使用离线 HTTP/CLI fixture、存储冲突及 workflow 失败测试，不调用真实模型。

## 模型调用边界

[StructuredRequest](../../inference/src/types.rs) 承载指令、schema、输入、调用选项和可选 `LogicalContext`。业务组件直接通过 `StructuredClient` 调用通用 inference，并解码为自己的结果类型；backend 不理解 Writer、Audit 或新增业务结果。

`ModelOutput` 区分值、usage、metrics 和附加上下文。原生模型响应通过可选 `ModelContent` 保留，供需要签名或原生消息历史的部件使用。没有原生内容的后端无需伪造。Writer 选择完整的已提交逻辑历史，`native_history` 处理原生字段与跨 attempt 签名；通用 inference 管理物理会话。

`StructuredClient` 的结构化调用及 `Runtime` 执行入口按值接收请求；选项包装器修改自身拥有的请求，执行边界构造不可变的已检查 `Invocation`，transport 借用它。HTTP 渲染将当前输入及 cache key 作为明确参数传入，不为替换这些字段复制整个调用。通用 `execute_typed` 保留所需 schema 与名称，在客户端返回后检查输出并解码。结构化输出解码消费已有 JSON，保留原 usage、metrics 和附加上下文，无需复制完整响应。文本输入可借用原字符串；拼接分段输入时才分配新字符串。Writer 的选项通过 `WriterOptions` 具名字段显式传递，各项选择独立。Writer、Review、ExpressionTasks 分别拥有请求构造和解码入口，直接接收通用 `StructuredClient`，不另设按业务角色划分的客户端 trait 或 Adapter 对象。业务请求、schema、语义校验和结果转换仍归所属组件；测试通过通用 inference 边界提供替身。统一配置工厂装配 `ConfiguredClient<InferenceClient>`，各功能配置互不继承。Review 由显式 `AuditTask` 选择自己拥有的 wire schema 和结果解码，所有 provider 使用相同的任务契约。普通与人物审校使用 `AuditWire`，连续性审校使用独立的 `ContinuityAuditWire`；两者共享审校字段，后者额外要求非空 `u32` 分钟数，缺失、`null`、负数及超范围值均拒绝。其他审校 schema 不包含时间字段；终验保留独立 `VerificationWire`，以 `passed` 表达结论。claim ledger 的 schema 扩展和诊断位于 `tools`，复用生产 `audit_schema(task)` 与 `decode_audit(task, value)`；先校验扩展 schema，再由 wire 解码允许该 schema 接受的工具字段。内部结果仍统一为 `AuditResult` / `VerificationResult`，持久化格式不变，无需存档或数据库迁移。

Provider 的缓存机制由 inference 保持。各任务按业务契约选择输出 schema；schema、指令或 lane 改变都可能影响缓存复用。统一 wire 格式不承诺原缓存命中率或用量收益，真实收益须单独测量。`tests/live_api.rs` 中重复审校的付费 ignored 测试使用同一任务、指令、schema、lane 及足够长的共享前缀检查缓存，不把跨任务调用当作缓存保证。

Planning 的客户端容器、执行器和选项包装器通过泛型按值持有或借用客户端，生产路径不擦除 `StructuredClient` 的具体类型；装配和测试边界见[配置装配](configuration.md#装配与持久状态)。工厂显式构造持有 runtime 和可选存储的 `InferenceClient`，Orchestrator 持有并借用该实例及其 runtime，保留原生命周期所有者，不隐式提取 backend 或重建 runtime。独立调用需要持久会话复用时，也须显式构造带存储的 `InferenceClient` 或使用客户端工厂。底层 `Arc<dyn Backend>` 继续支持后端选择、transport 共享和取消后的后台清理。CLI transport 直接拥有仅随整个后端共享的 RPC、worker 池和认证状态，通过 `InferenceClient` 提供结构化调用；内部资源的独立生命周期见[CLI 后端的共享实例](backends.md#cli-后端的共享实例)。

History 与 Snapshot 表达逻辑上下文需求；物理会话是否复用由 backend 策略、配置指纹和状态决定。lane 标识作用域，不授予业务事实权威。会话失败、取消、提交通知及缓存规则见 [后端](backends.md)。

`StructuredClient::cache_identity()` 默认 `None`，自定义客户端因此不启用持久准备缓存。内置客户端提供不含凭据的配置指纹。准备键包括客户端身份、请求名、指令、schema、有序输入及缓存边界、调用选项；显式选项覆盖已配置默认值。更换模型或契约不能误用旧准备结果。

## 扩展方式

新增业务能力时，在部件中定义输入和可序列化结果、构造通用请求并验证结果，然后在 workflow 接入依赖、预算和记录。需要持久状态时，由所属组件编码新的文档并加入同一个提交批次，读取时使用固定 `Boundary`，详见 [持久化](persistence.md)。

新增能力本身不要求给每个 backend 加方法，或给 SQLite 增加领域字段。新增模型协议或改变事务语义才涉及这两层自己的扩展。共享抽象应从真实重复中提取；当前不引入预设 workflow 图或插件注册表。

配置版本和升级步骤以 [配置设计与迁移](configuration.md) 为准，世界版本为 v27。旧配置形状拒绝；历史存储形状升级集中在独立 migrate 工具，不能用于宽松接受模型输出。当前执行 API 各自只有一种契约，没有按 lane 推断任务的兼容入口。

验证入口：[组件边界](../../tests/component_boundaries.rs)、[通用结构化调用](../../tests/structured_calls.rs)、[推理](../../tests/inference.rs)、[运行时](../../tests/runtime.rs)、[存储文档迁移](../../tests/document_migration.rs)。离线测试验证接线与不变量，不证明模型输出的文学质量。

## 规划和审校的接受边界

`WorldPlanningSession` 在生命周期内不可变借用 `CheckedPlanningConfig` 中可选的已检查 `DramaConfig`，拥有执行所需的名册、窗口和按会话渲染的指令；这些静态条件已在配置边界检查。Background 的请求和窗口无需 Drama 配置，禁用 Drama 在已检查聚合中表示为 `None`。已提交上下文按值移入 session，规划结束后随计划归还给 workflow，供审校继续借用，避免为规划复制完整历史和指令配置。它以只读 `state()` 暴露临时规划状态；创作部件消费准备过程，产出不借用上下文的封闭 `CreativeUpdate`，再通过明确的应用入口安装创作状态。背景和单项识别分别转换为 `Background<BackgroundChecked>` 与 `Recognition<RecognitionChecked>`。识别的待检查状态为 `RecognitionPending`；检查后仅在同一个 `CheckedRecognition` 变体中保存该任务的结果和对应派生状态，所属快照及背景身份独立保留。单项识别不推进方向、不执行选角。聚合消费这些状态，只检查缺失、重复、所属快照、背景身份及完整批次的指标就绪等条件，在临时规划状态上完成一次推进，产生只拥有待应用世界、识别输出、抽样 seed、本轮决定和原边界身份的 `WorldUpdate<UpdateReady>`，不复制整份 session 的历史与配置；`apply` 消费它并检查原规划边界仍有效，失败不改变原状态。外部完整 DTO `WorldPlanningUpdate` 从 `WorldUpdate::new(...).prepare(...)` 进入同一路径。关闭规划用 `Option<PlannedWorld>` 表示；已规划产物封装私有 snapshot 和 inputs。`PlanReview` 提供提案目录（含 `environment:<id>:turn-<n>`）、反馈操作及 `WritingView`（含可选只读 `environment_proposal`）/ `ReviewView`，消费者不访问规划状态。`PreparedTurn` 通过 `PlanningCommit` 的公开时间契约检查正文计时，Turns 的持久化函数消费准备好的内容与 Planning 的文档编码产物；workflow 不拆解快照。

`PlanningCallExecutor` 的两阶段接口支持先并发调用、后依赖背景完成语义校验。识别和创作复用相同的 schema/语义校验、局部协议纠错和竞争结果保存路径；`PreparedOutput` 独立携带来源，重放以 `local/prepared_cache` 记录且不新增用量。整个创作能力调用的 deadline 由 workflow 包围，组件不隐藏截止时间策略。

模型审校由 `auditing::audit` 执行，单项请求只接收 `AuditConfig` 与具名 `AuditInput`；`auditing::verify` 与 `auditing::check_revision_continuity` 各自只接收所需的 `VerificationConfig` 或 `SingleReviewConfig`。ExpressionTasks 拥有按规则/人物/回合的识别、来源绑定缓存及个人/组统计决定；Review 将结构化决定转换为 Finding，不执行其专属统计或拼写修复文案。

Review 内的 [重复修正](../behavior/repetition.md) 拥有独立的 `RepetitionConfig`、请求、逐人物结果与语义接受边界，使用独立客户端直接调用通用 inference。Planning 的 [`RepetitionView`](../../src/components/planning/output.rs) 只投影当前写作方向、关系取向、事实和本轮提案引用（`pending_opening_references()` 覆盖 `reactive_comedy:*`、`comedy_escalation:*` 与 `environment:*`），不含抽签计数或诊断；Review 不访问 Planning 内部状态。已检查反馈保留来源与 `EditableScope`，以 `AuthorizedAdjustment` Finding 合并；无需扫描反馈文字或 lane 恢复权限。workflow 只安排初稿后的这一次调用并记录诊断，返修和最终提交仍由原有预算及边界负责。

各能力调用时才渲染自己的指令。历史范围保留 `HistorySelection::Full | Recent { turns }`，正文选择和 authority 使用同一选择规则；ExpressionTasks 为每个目标回合分别选择同期上下文和 authority，不用当前正文回填过去标签。Full 只表示完整已提交历史。Persona 始终只使用已提交证据，Characterization 的开关不改变其输入范围。

`DramaState` 保持一个原子 aggregate。`CreativeState` 的事件账本、hook 生命周期和本轮选择在临时拥有值上组合后一次应用；内部消费式操作在失败时丢弃暂存值，对外可变入口仍保持失败不改状态。Hook 候选接受先完成覆盖与数量检查，后续筛选和抽签不再返回错误，因此在该检查后直接追加结果。方向的生命周期组合称为 `DirectionCore`。普通选角消费活动、场合和转移许可，不再存在拓扑重复调度路径。Planner Metrics 重复加压已移除；选择历史和未选中计数不再影响权重，侧面降重只使用正文实际出现。

业务验证只在调用期间借用已提交正文，不在识别与创作准备对象中重复持有完整正文。审校结果在记录诊断后按值转为 Finding；返修判定在拒绝时归还同一候选，固定原稿始终留给 verification。ExpressionTasks 仅为配置窗口需要的目标准备识别请求，历史缓存绑定来源；候选标签仅在同一正文提交时保存。Writer 解码消费已有正文字符串，仅在需要修正转义换行时重建文本。

Drama 的 appearances 统一由 `prepare_appearances` 先验证完整输入，再只复制窗口保留的数据；不可用角色在 facet 候选构造前排除，场景没有施加实际限制时借用原 eligibility。以上准备仍保持输入顺序、抽样种子与失败不改状态的边界。诊断序列化产生的拥有型字符串直接移入存储记录，协议纠错序列化借用被拒绝的 JSON；需要独立拥有的状态快照、schema 证明和诊断结果仍由原所有者保存。

协议与持久化类型的手写序列化直接借用字段，避免 `serde(into)` 在序列化时隐式克隆聚合；反序列化继续通过所属 wire 转换校验。文档和后端的只读 JSON 解码直接借用 `Value`，返回值仍要求完全拥有。所有这些所有权调整保持 wire 字段、空值/省略、确定性抽签和提交失败语义；schema 证明、独立诊断内容及后台清理所需的共享句柄仍由各自所有者保留。

## Planning 内部职责

Planning 聚合持有完整临时状态，领域模块提供明确结果，不另建通用规则引擎。各模型任务继续独立拥有配置、prompt 与客户端绑定。业务优先级和生命周期的唯一说明见 [Drama 规划](../behavior/planning-and-casting.md)，修改流程见 [开发规则](../development.md#planning-的后续演进)。

`advance_round_state` 用显式分支呈现本轮创作目标优先级，Reactive 的门控、抽签和诊断由私有 `draw_reactive_comedy` 完成，仅在前序目标均未选中且允许创作时调用。普通方向推进仍先于目标选择执行；提取操作不改变抽样域、随机调用次数、压力与冷却更新或 trace 字段。

| 部分 | 规则负责人 | 传递的结果 |
| --- | --- | --- |
| 识别接受 | 所属任务检查合法性、证据、来源；聚合检查完整性及方向与实际事件的一致性 | 已检查事实及更新 |
| 本轮决策 | `drama/advance` 负责推进顺序与创作优先级；候选视图承载限制，算法负责抽样，`drama/lifecycle` 负责分配约束 | `RoundDecision`：事件设计许可和 Comedy/Payoff 目标身份 |
| 创作 | `creative` 根据决定生成、筛选、审校和修订 | 绑定 session 当前边界及创作准备身份的结果 |
| 状态应用 | `drama/lifecycle` 安装分配、更新生命周期、维护占用、历史与否决来源 | 完整临时计划 |
| Workflow | 调用顺序、并发、截止时间、诊断记录与最终提交 | 可提交终稿和计划 |

分配准备通过独占借用绑定目标状态，字段私有，安装消费准备结果；创作使用完整临时快照，`CreativeUpdate` 应用先检查来源边界，成功后更换边界身份。跨 session、过期或重复应用失败且状态不变。准备身份不进入模型请求、缓存或存档。角色化在选角后更新同一计划，创作此后才读取被决定选中的方向，避免复制尚未角色化的方向。

Planning 的边界、背景接受、创作准备、修订版本和提案目录使用各自的命名 ID 类型。进程内 `AtomicU64` 只负责生成唯一编号，复制 ID 保留身份、接受状态变化时分配新 ID；计数器采用 Relaxed 顺序，不承担状态同步。编号不进入请求、缓存和存档，计数空间耗尽时明确失败，不回绕复用。业务数据的共享所有权仍由其自身契约决定。


独立关系取向同样归 Planning 聚合：所属识别任务提供已检查的当前候选机会和新正文实现批次；关系状态操作负责证据消费、机会累计、组间选择和一次抽取。Workflow 只在普通角色化之后调用该操作，继续拥有并发、截止时间和最终提交。该功能不借用普通选角压力或 Direction 生命周期，Writer/Review 消费的是绑定本轮的明确取向，不扫描诊断来恢复业务语义。完整规则及配置分别见 [Drama](../behavior/relationships.md#独立关系取向)、[配置设计](configuration.md)。

### 审查的历史方向投影

`ReviewView` 保留全部实际事件（包括已结束事件）、伏笔及否决反馈、当前方向和活动状态。已结束方向只为实际事件的 `source_direction` 提供 `retired_direction_references`：保留被引用方向的 ID、退出类型、退出回合及 actor/facet_id 身份，不发送历史侧面全文、旧 opening、实现记录或调度理由。该索引不表示当前创作要求，方向退出也不证明互动已结束。

审查输入不携带出场计数及其进度、调度压力、冷却、决策时间或 `setup_attempted` 生成记账。以上数据仍完整保存在 Planning 状态中，由原有调度及生成逻辑使用；Planner 的创作投影保持不变。此处只精简审查数据契约，不按 completed 状态丢弃事件事实，不改变历史窗口、线程轮换或人物调度。

# 运行时架构

NEKOS 的变化主要发生在 workflow、业务部件和命令行交互。模型调用与持久存储提供稳定的通用契约，使新增业务任务通常无需修改每个 backend 或数据库实现。

本文描述当前实现。后续扩展、契约调整及例外处理遵守 [开发规则](development.md)；具体文件布局与阶段数量可以随需求演进。

## 职责与依赖

| 部分 | 当前实现 | 职责 |
| --- | --- | --- |
| Workflow 编排 | [orchestrator/](../src/orchestrator/) | 阶段依赖、并发、截止时间、业务返修预算、诊断记录和最终提交 |
| 业务部件 | [components/](../src/components/) 与 [domain/](../src/domain/) | 输入选择、prompt/schema、结果解释、领域不变量和单项能力的执行 |
| 模型调用 | [inference/](../src/inference/) | 通用结构化请求、provider 协议、原生响应、会话与缓存 |
| 持久化 | [storage/](../src/storage/) 与 [contracts/persistence.rs](../src/contracts/persistence.rs) | 提交、分支、版本化不透明文档、诊断、准备结果及后端状态 |
| 命令行 | [cli/](../src/cli/) | 参数入口、客户端装配、REPL 与结果展示；通用配置解析在 `config/` |

[repository/](../src/repository/) 将领域对象编码为存储文档，提供世界状态、正文、标签和场景操作。它依赖中立存储，不含 SQL 或 provider 协议；`Storage` 不附带业务便捷方法。`contracts/` 只保存共享的持久化和 usage 契约。

运行时装配指把用户配置转换成客户端和角色分配，再构造 `Orchestrator`。它是 CLI 的启动工作；每项功能的配置在 `runtime.toml` 明确声明，workflow 使用按功能建立的客户端绑定。

## 控制流归属

控制流在两层都存在。Workflow 决定调用哪些能力、先后及并发关系、何时停止返修、何时提交。部件决定如何完成一个能力，包括输入历史、输出解码、语义校验、局部协议纠错和接受条件。传输级失败处理由 inference 负责。

业务返修与协议纠错分开计数。例如无效的 proposal 引用由部件纠正，不重复选角、不创建新的 gameplay attempt，也不消耗一次 Writer 业务返修。Workflow 可决定停止重试，但不能重定义某个结果是否合法。当前没有引入 DSL、脚本执行引擎或通用 Step 接口。

## 一轮执行

1. `plan_world` 组织背景、人物、互动、事件和指标识别；并发结果保留各自诊断，完成后原子组装到临时状态。角色化判断在选角后按实际候选收窄。仅在需要时执行 opening、setups 或 payoff 创作。
2. `generate_reviewed` 生成 draft，并发运行配置的审校，按配置并行执行 Balance 与独立 Voice 识别，按显式预算进行 Writer 返修。每次返修后的 verification 和 continuity 并发执行；两者必须通过，continuity 提供最终经过时间。
3. 外层 attempt 生命周期一次提交终稿、世界文档、usage 和请求身份。生成、审校或提交失败不推进 gameplay head；已记录诊断和准备结果可保留。

[review/](../src/orchestrator/review/) 分为 draft、audit、revision 和 verification 阶段；业务操作在 [components/review/](../src/components/review/)。`ReviewTurn` 固定所选已提交上下文，`ReviewFeedback` 保存临时 proposal 调整，`RevisionState` 保留候选和验证反馈，到调用模型时才渲染文本。

`AttemptTrace` 统一记录阶段序号、诊断与用量。诊断事件和准备结果重放不新增模型用量。并发调用不共享可变 trace；结果由编排层收集记录，成功的兄弟任务结果在传播失败前也应保留。

## 显式语义

影响行为的意义必须由类型或字段表达，字符串只承载内容、标识和展示名称。

- `PlanningTask` 选择能力与结果契约，也用于查找其明确配置的客户端。lane 用于历史隔离及诊断，不能用来猜 schema 或任务种类。
- `AuditTask` 在配置边界显式解码。审校名称只是唯一标签；continuity 的权威来自任务类型，不来自名称、列表位置或 prompt 内容。配置要求恰好一项 continuity。
- `RecognitionResult` 有独立 Persona、Interaction、Events、Metrics、Characterizations 和 Coupling 变体。组装拒绝重复及缺失的必要部件，在克隆状态上原子应用，不通过拼接 JSON 字段隐式继承默认值。
- `PlanningRequest` 在渲染前声明所选已提交回合序号，再绑定到固定上下文的 turn ID。缺失或重复选择应报错，workflow 不扫描 prompt JSON 猜历史权限。
- 领域判断保留结构化数据，调用边界再渲染。不要通过搜索修复说明、lane 名称或诊断 trace 恢复业务状态。JSON 适合协议、存储和诊断边界，内部决策优先使用类型。

模型绑定、prompt 来源、上下文窗口与创作数量按功能独立配置，详见 [配置与装配](configuration.md)。

审查中发现字符串判断时，先查它是否在代替缺失契约。不要机械地把所有文字改成 enum；对真正影响行为的语义建立契约。测试应能独立改变标签、顺序和 lane 而不改变业务含义。

请求构造与输出解码分别保持业务类型。[规划请求](../src/components/planning/planner/requests.rs) 由各功能直接选择输入、历史范围和对应结果 schema，不再从完整 background/drama 请求裁剪字段。输出 schema 保留原 wire 的存在性与可空性：例如事件 `block_new_reason` 必须出现，但没有禁止理由时显式返回 `null`；Metrics 只在就绪时调用，返回指标不能为 `null`。Characterization 收窄保留原提交边界的类型化快照，再渲染最终候选；creative 同样保留类型化选角与 payload。模型输入中的世界、hook 和否决反馈通过显式投影排除诊断及被拒绝的旧创作文本，不递归扫描 JSON 字段形状来识别业务对象。

在协议、持久化和诊断边界，可以保留动态 JSON；进入业务判断前，应按所属契约解码为明确类型。`inference/` 使用 JSON 表示 schema 和 provider 原生消息，`storage/` 与持久化契约保存不透明的文档载荷；业务组件也可保留无效模型响应，用于局部协议纠错。这些用途不表示可以从 JSON 字段形状或渲染文本推断业务任务与控制流。

`LogicalContext::json_snapshot` 是组件明确选择路径后的通用传输分区，不据此决定业务权限；统一列表中的可选字段允许缺失，已绑定的固定字段在纠错重绑时必须保持一致。

- 保存需要重放的 provider 原生消息内容，包括 `thoughtSignature` 等扩展字段；业务判断不依赖这些字段的内部含义。请求由调用契约构造，不要求整份 raw request 原样落库。
- 对已知旧存档格式的专门转换集中在加载边界，转换后按当前存档契约解码、校验；不得用存档兼容转换宽松接受当前模型输出。
- 调度、抽签和提交使用明确的业务输入，不得通过读取诊断 JSON 决定行为，也不得将诊断内容纳入抽签种子。

## 错误边界

各层通过自己的 `Error` / `Result` 表达契约：`inference` 区分调用选项、传输、provider 协议、会话缺失及模型响应失败；`storage` 区分数据库故障、提交冲突和记录缺失；`domain` 表达领域校验失败；`config` 汇总配置解析与校验；`repository` 保留存储、文档和领域错误来源。文档编解码使用不依赖数据库的 `DocumentError`，通用 `CommitStore` 通过关联类型声明实现的错误。

需要决定恢复或拒绝行为的调用方，在转换前匹配所属边界的类型，不扫描诊断文字。HTTP 重试资格、超时排除和退避由 HTTP 调用层决定；错误类型不提供全局 `is_retryable()`。原生会话缺失仍只允许在确认输入未被接受时重建一次。协议纠错由业务部件处理校验结果，提交冲突不自动重放业务生成。

当剩余处理只有失败传播、诊断记录或用户展示时，组件执行、workflow、CLI 和工具使用 `anyhow` 汇总错误；根 `Error` / `Result` 是该诊断类型的导出，不再枚举所有层的失败。转换和添加上下文保留原始原因链；恢复逻辑不依靠从汇总错误反向猜测类型。REPL 展示完整原因链，单次命令失败后继续输入。函数文档优先说明调用方需要据此采取行动的失败条件，不要求为所有传播错误补齐 `# Errors`。

错误分类保持重试预算、缓存降级条件、会话清理和原子提交行为；验证使用离线 HTTP/CLI fixture、存储冲突及 workflow 失败测试，不调用真实模型。

## 模型调用边界

[StructuredRequest](../src/inference/types.rs) 承载指令、schema、输入、调用选项和可选 `LogicalContext`。业务 adapter 用通用调用并解码为自己的结果类型；backend 不理解 Writer、Audit 或新增业务结果。

`ModelOutput` 区分值、usage、metrics 和附加上下文。原生模型响应通过可选 `ModelContent` 保留，供需要签名或原生消息历史的部件使用。没有原生内容的后端无需伪造。Writer 选择完整的已提交逻辑历史，`writer_context` 处理原生字段与跨 attempt 签名；通用 inference 管理物理会话。

History 与 Snapshot 表达逻辑上下文需求；物理会话是否复用由 backend 策略、配置指纹和状态决定。lane 标识作用域，不授予业务事实权威。会话失败、取消、提交通知及缓存规则见 [后端](backends.md)。

`StructuredClient::cache_identity()` 默认 `None`，自定义客户端因此不启用持久准备缓存。内置客户端提供不含凭据的配置指纹。准备键包括客户端身份、请求名、指令、schema、有序输入及缓存边界、调用选项；显式选项覆盖已配置默认值。更换模型或契约不能误用旧准备结果。

## 扩展方式

新增业务能力时，在部件中定义输入和可序列化结果、构造通用请求并验证结果，然后在 workflow 接入依赖、预算和记录。需要持久状态时，通过 repository 编码新的文档并加入同一个提交批次，读取时使用固定 `Boundary`，详见 [持久化](persistence.md)。

新增能力本身不要求给每个 backend 加方法，或给 SQLite 增加领域字段。新增模型协议或改变事务语义才涉及这两层自己的扩展。共享抽象应从真实重复中提取；当前不引入预设 workflow 图或插件注册表。

当前 runtime 配置为 v1、prompt 配置为 v17，世界版本仍为 v16。旧配置形状拒绝；已知 v16 存储形状的规范化集中在加载边界，不能用于宽松接受模型输出。当前执行 API 各自只有一种契约，没有按 lane 推断任务的兼容入口。

验证入口：[组件边界](../tests/component_boundaries.rs)、[通用结构化调用](../tests/structured_calls.rs)、[推理](../tests/inference.rs)、[运行时](../tests/runtime.rs)、[存储文档迁移](../tests/document_migration.rs)。离线测试验证接线与不变量，不证明模型输出的文学质量。

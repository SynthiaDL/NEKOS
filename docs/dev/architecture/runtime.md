# 运行时与配置架构

NEKOS 将业务演进集中在 workflow、业务组件与 CLI；模型调用（`inference`）与持久化（`storage`）保持业务中立，使新增业务能力通常无需修改各 backend 或 SQLite 布局。本文描述高层次边界与装配契约，全局图解见[系统全貌导览](../overview.md)，修改约束见[开发规则](../development.md)。

## 职责与 Cargo 包边界

| 层级 | 代码入口 | 职责 |
| --- | --- | --- |
| Workflow 编排 | [src/orchestrator/](../../../src/orchestrator) | 阶段依赖、并发、超时、业务返修预算、诊断收集与原子提交 |
| 业务组件 | [src/components/](../../../src/components) | 领域模型、输入/历史选择、prompt/schema、语义校验、局部协议纠错与业务持久化编解码 |
| 配置装配 | [src/config/](../../../src/config) | 启动配置解析、跨组件一致性校验与客户端准备 |
| 二进制应用与前端 | [src/bin/nekos/](../../../src/bin/nekos)、[web/](../../../web) | 启动装配、共享交互层（`session/`）、命令行与终端（`cli/`）、HTTPS 服务（`web/`）及独立浏览器前端 |
| 通用推理 | [inference/](../../../inference/src) | 结构化请求、provider 协议、原生消息、物理会话与前缀缓存 |
| 中立存储 | [storage/](../../../storage/src) | 原子提交、分支链、版本化不透明文档、诊断、准备结果与后端状态 |
| 共享契约与布局 | [contracts/](../../../contracts/src)、[storage-schema/](../../../storage-schema) | 跨包中立契约与当前 SQLite 布局 |
| 离线迁移与隔离 | [storage-migrate/](../../../storage-migrate/README.md)、[windows-isolation/](../../../windows-isolation) | 显式历史库升级；Windows Job Object / DACL 隔离（隔离 `unsafe`，核心 crate `unsafe_code = "forbid"`） |
| 实验工具 | [tools/probes/](../../../tools/probes/README.md) | 离线/对照探测工具，复用生产请求构造、schema 与校验 |

编译期单向依赖：`nekos-contracts` ← `nekos-storage`（依赖 `storage-schema`）← `nekos-inference` ← 主包 `nekos`。底层三包均不依赖任何业务类型；`Storage` 不附带业务方法，各组件通过显式接收 `&Storage` 的自由函数完成业务文档读写。

## 组件所有权与控制流分层

各业务组件完整拥有自身的模型、状态转换、配置与校验边界：
- 事件/选角/方向/创作归 [Planning](../../../src/components/planning)；
- [ADV](web.md#adv-立绘分镜) 组件负责分页、空间目录、背景与立绘演出记录，workflow 负责并行调度和原子提交。
- 正文与风格归 [Writing](../../../src/components/writing)；
- 审校/终验/重复修正归 [Review](../../../src/components/review)；
- 表达识别与频率统计归 [ExpressionTasks](../../../src/components/expression_tasks)；
- 按需建议选项归 [Options](../../../src/components/options)；
- 场景文件边界校验、导入与发现归 [Scenes](../../../src/components/scenes.rs)（若正文首个非空行包含 `### 时间：…` 标题，强制校验其与 `initial_time` 一致，导入为初始会话上下文）；
- 回合完成、世界时间单调推进校验与历史读回归 [Turns](../../../src/components/turns)；
- 共用的回合上下文与错误类型放在 `components/context.rs` 与 `components/error.rs`。

控制流严格分为两层：

- **Workflow** 决定能力调用顺序、并发组合、超时、业务返修预算与最终提交时机，但不访问组件内部状态布局，也不自行执行提案否决、状态机推进或时间校验。
- **业务组件** 决定单项能力的输入投影、输出解码、语义验收与局部协议纠错（例如无效提案引用在组件内纠错，不重抽选角、不建新 attempt、也不消耗 Writer 业务返修预算）。传输重试归 `inference`。

## 每个 Session 由一个前台进程持有

同一文件数据库内，选中某个 session 的前台进程在数据库旁以 `.session-<session-id>.lock` 获取操作系统独占文件锁（新建与分叉在发布目标 ID 前获锁），持续持有至切换会话或退出（包含等待玩家输入的空闲期）。锁文件留在原位，进程异常退出由 OS 自动释放。不同 session（含各自独立 ID 的分支）可并发运行；只读列表或离线审计不占用前台锁。

**为何采用按 session 的 OS 文件锁**：仅打警告无法阻止双前台互相覆盖待结算草稿；仅锁单次模型调用覆盖不到草稿完成至结算的间隔；全库独占会阻碍不同 session 并行。

当另一进程尝试选中已占用 session 时立即失败并在 `stderr` 打印一次中文警告，不启动预热、不创建 attempt、不调用模型：启动自动选中失败时停在未选择状态，显式切换失败时保留原会话与重试上下文。同进程独立打开已占用存档同样返回占用错误。前台显式传递租约给推理与预热任务。切换或正常退出时先取消、收齐在途调用并回收活 worker，再释放文件锁。内存库的所有克隆共享该库的占用状态。

## 当前会话的内存快照

选中会话时，前台对象独占[快照缓存](../../../src/orchestrator/session_cache.rs)，在同一提交边界装入对话、场景、规划状态、初稿模型的回放历史和当前建议选项。后台取得只读快照。前台按边界复用缓存，切换目标加载成功后才发布目标快照。独立读者从固定提交边界读取数据库，只向自己的调用方返回结果。

回合、主控角色和建议选项的业务写入通过同一入口串行执行。回合事务确认新增后，使用回执与已验收终稿追加历史。重复请求返回原结果。选项事务可以在同一边界独立替换建议；更换主控时按新修订读取选项。写入等待期间保留任务自己的快照，并撤下待更新的缓存项。写入被中断时，下次读取从数据库恢复。回合编排、预热取消、后端会话与诊断仍由各自的生命周期管理。

## 一轮执行与交互预热

一轮正式正文回合分为三个主阶段，并配合空闲期预热（完整流程图见[系统全貌导览](../overview.md#2-一轮回合的端到端生命周期)）：

1. **交互空闲预热**：在 REPL 等待输入间隙，以独立 `AttemptKind::Prewarm` 提前执行不依赖 `current_input` 的纯后验识别任务（`Persona`、`Interaction`、`Events`、`Relationships`）、共享显式前缀（通过 `PrefixGroup` 预热审校项与 `Background` 的 Codex / Antigravity 基线会话）与草稿历史预热（Antigravity 纯已提交规范基线增量推进 / Claude 会话），以及前台出入核对与待机愿望蓄水。
   - 唯一前台会话对象持有各路预热任务，正文、选项、换主控和切档通过该对象进入。正文接管边界和动态输入匹配的后验识别结果。玩家提交回合时，若匹配的识别项已交付请求超时，前台单独补跑该项一次；原超时留在预热尝试，补跑计入前台尝试。提交时仍在途的识别项由前台继续等待。其后到达的超时、补跑失败、其他匹配调用失败或交付通道异常关闭均使本轮失败，玩家可显式重试。识别与愿望交付后，后台即可退出，前台根据提交、放弃或兼容分支移交的结果结算预热尝试。回放阶段用量为零，尝试用量只计一次。详见[交互预热所有权决策](../decisions/session-and-cli-ownership.md#交互预热的唯一前台所有权与超时补跑)。
   - 规划可与 Writer 预热并行，到初稿调用时才等待已登记的历史预热及其清理。预热失败后初稿按需冷建。审校与 `Background` 按各自 `PrefixGroup` 分别等待共享前缀准备完成，再并发扇出。切档和退出时先取消旧任务并等待收尾。
   - 待机愿望蓄水暂存内存，只要其来源祖先仍在当前已提交历史链上且主控角色未变，就不会因玩家快速推进而被中止，而是等待后续兼容回合原子合入。REPL 切换会话时取消尚未完成的旧任务。已生成且与目标分支兼容的愿望移交给新会话，原预热尝试完成只读结算并释放源会话锁。前台出入核对和事件维护沿用识别预热的交付与计量。
2. **世界规划**。有新终稿时并行核对现场与事件，先应用出入场，再核验连续笑点参与者、终稿演出和伏笔变化。现场核对失败时，仅保留并行事件调用的回执，不纠错、不写入准备缓存。事件准备结果绑定现场核对请求的唯一缓存结果，任一调用缺少稳定身份时不持久复用这组事件结果。人物、关系和活动请求按核对后的名单生成，只接管动态输入仍匹配的预热结果。随后后台推进与本轮现场判断并行。基调、互动对象、环境时机和愿望评估共享一次模型调用及其纠错、计量和缓存。各项返回后依据校验过的终态独立投放人物与剧情，按需落定特质、关系和主创作。详见[规划](../behavior/planning.md)。
3. **正文生成与审校（`TurnNarrativePipeline`）**：生成初稿 → 并发执行各项审校、单次重复修正与 ExpressionTasks → 若需返修则按预算修订，每次修订后并发执行终验、返修连续性检查和已启用的 [ADV 演出](web.md#adv-立绘分镜)。两项检查均须通过，由连续性审校提供最终经过时间。无需返修时，初稿通过审校后才启动演出。审校与终验诊断按确定性顺序落盘，ADV 回执随调用完成逐次写入，传播错误前先保留已完成并行任务的诊断。
4. **可选演出与原子提交**。终稿确定后只接收该稿的演出结果。一次性提交终稿、规划状态文档、可选演出记录、用量与请求标识。启用的演出必须通过[各自的验收和纠错](web.md#adv-立绘分镜)。提交前取消或任一阶段返回未处理的错误时，gameplay head 保持不变，已记录的诊断与准备缓存保留。

[Options](../../../src/components/options) 独立于正文管线，由用户按需触发，记录只读 `AttemptKind::Options` 尝试，不推进世界状态。

## 显式语义、状态传递与错误边界

- **显式语义**：程序分支由强类型枚举或字段驱动（如 `PlanningTask`、`AuditTask`、`AuditId`、互斥结果变体），禁止从 lane 名、展示标签或 prompt 文本反推。面向模型的世界投影与否决反馈严格剥离内部调度字段与已拒绝旧文案，各组件可见性由 [tests/projection_matrix.rs](../../../tests/projection_matrix.rs) 守卫。
- **已验证状态传递**：所有外部输入、配置、模型输出、持久化文档与跨组件装配统一遵守[校验边界与泛型 typestate](../development.md#校验边界与状态类型)（`T<Unchecked> → T<Checked>`）。状态标签只证明校验种类，不单独代表运行时边界仍有效——规划状态与审校反馈还额外绑定不可克隆的边界/目录标识，防止过期或跨分支产物误用。
- **错误边界**：`inference`、`storage`、`config`、`components::error`、`components::persistence` 各自维护强类型错误枚举。需要决定恢复、重建或拒绝行为的调用方必须匹配强类型错误，不扫描错误文本；仅做传播、诊断记录或终端展示的顶层路径使用 `anyhow` 保留完整原因链。

## 显式配置与装配

启动配置选择一个作品入口，并按作品标识显式绑定数据库。作品入口相对自身定位开局、署名、演出清单及各功能配置。更换入口并重启即可切换作品，切换时保留各自的数据库。现有 La Soleil 的场景、角色、图片标识和存档路径保持不变。后端管理命令只解析主机连接，不打开作品资源。

[启动校验](../../../src/config/load/databases.rs)在创建存档目录或打开数据库前核对同一配置内的全部作品绑定。已有文件按文件系统身份比较，未创建的文件按最近已有目录的身份和剩余路径比较。相对路径、绝对路径、目录链接或硬链接指向同一存档时拒绝启动。Windows 上尚未创建的路径按不区分大小写比较。多份启动配置之间仍需自行保证存档隔离。

[作品目录](../../../content/nekopara/)按维护用途分开指南、名册、关系目录、专属指令和演出素材。组件独立声明引用顺序，同一份名单可以由多项功能显式引用，策略和范围仍由每项功能决定。作品元数据在启动边界校验，随当前运行实例和回放快照共享，避免跨作品共用进程全局目录。

| 文件 | 归属内容 |
| --- | --- |
| [作品入口](../../../content/nekopara/pack.toml) | 作品标识、默认主控、场景目录、作品声明、各功能配置与演出资源 |
| [runtime.toml](../../../runtime.toml) | 启动路径、日志过滤、基础设施后端（`llm_backends.*`）、各功能独立模型绑定、ADV 判景与分镜、[独立出图](web.md#独立出图队列)与 `[workflow]` 调度策略 |
| [planning.toml](../../../content/nekopara/planning.toml) | 规划指令、近距合同与协议纠错提示词、历史压缩策略、Drama 选角/活动/关系/创作策略 |
| [writing.toml](../../../content/nekopara/writing.toml) | 初稿与返修的历史策略、指令、回合提醒、世界边界/任务/返修提示词与写作策略 |
| [review.toml](../../../content/nekopara/review.toml) | 各项审校（含唯一 `continuity`、`world` 可见性、历史策略与 `prefix_scope`）、运行时审校/返修提示词、终验、重复修正与 ExpressionTasks |
| [options.toml](../../../content/nekopara/options.toml) | 按需建议选项的开关、数量、历史策略、纠错预算与指令 |

> **语义 prompt 与代码格式边界**：带业务语义的指令、近距规则提醒与返修/纠错文案分别保存在[通用指令](../../../prompts)和[作品目录](../../../content/nekopara)并由对应组件 TOML 显式引用；Rust 代码仅保留章节标题、JSON/Markdown 拼装骨架与字面占位符替换（不引入模板引擎），面向模型的 `#[derive(JsonSchema)]` 类型不通过 `///` 文档注释向 schema 泄漏内部工程说明。

关键装配约束：

1. **启动入口与零隐式覆盖**：CLI 仅接受 `--config` 或 `NEKOS_CONFIG`；不自动读取 `.env`。相对路径统一相对于声明它的配置文件解析。
2. **只增前缀、显式 `HistoryPolicy` 与后端无关 `prefix_scope`**：所有带对话历史的功能统一使用按回合追加的规范前缀，不再逐轮滑动截断（避免每轮破坏前缀缓存），而是按功能显式配置 `history`（`Full` 永不压缩，或 `Compact { compaction_limit, retain_turns }` 在触发 Compaction 后回收至保留尾窗）；审校、终验、返修连续性与 `Background` 等支持跨调用复用前缀的功能显式声明后端无关的 `prefix_scope`（`"none"` 私有或具名共享作用域），由底层 `CacheStrategy` 与 `PrefixGroup` 适配具体共享方式（详见[模型后端](backends.md)）。
3. **启动期快速失败与跨配置校验**：配置文件解析、跨组件名册一致性、后端启用状态、各启用后端的模型上下文窗口与告警/错误比例（覆盖全部启用功能的模型）、模型选项合法性（各后端按标签严格 `deny_unknown_fields` 解码）、历史策略跨配置约束——包括每个启用功能的 `compaction_limit` 严格低于所绑定模型的上下文错误阈值、带逻辑分析窗口的功能满足 `retain_turns >= 逻辑窗口`（如 `persona`/`characterizations` 的 `metric_window`、`relationships` 的 `opportunity_window`、`repetition` 的 `replay_window`、`expression_tasks` 的 `recent_turns`），以及共享同一非 `"none"` `prefix_scope` 的各阶段 `history` 策略完全一致——与所有已启用客户端的 transport 准备，全部在**打开数据库之前**完成；已禁用后端须仅保留 `enabled = false`；已禁用可选业务功能保留 TOML 静态字段与基础范围校验，但跳过外部资源文件加载、跨组件名册/模型绑定校验与客户端准备（重新启用时恢复全量严格校验）。
4. **独立客户端与缓存身份**：每个功能拥有独立 `backend:model` 与选项绑定，互不继承；支持同一后端复用共享受管环境/常驻进程而不耦合业务配置。内置客户端的 `cache_identity` 包含不含凭据的配置、环境与认证代际指纹，确保切换模型、profile 或可执行文件路径后旧会话与准备缓存自动失效；凭据永不进入 Git、`:debug config` 或错误诊断。
5. **缓存与压缩可观察性**：`:debug config` 脱敏展示各启用后端的 `cache_strategy` 与各功能的 `history` / `prefix_scope`；`AttemptTrace` 与落盘阶段元数据记录每步的 `cache_strategy`、`prefix_cache_key` 与 `compacted`；离线审计 [tools/probes/src/db_audit.rs](../../../tools/probes/src/db_audit.rs) 汇总缓存策略与压缩分布、区分计划内压缩与异常冷建，并核对 `delta_bytes / 3` 估算漂移。
6. **后端环境隔离**：仅支持 `antigravity`、`codex_app_server` 与 `claude_code` 三个 CLI 后端。启用的 CLI 后端须显式配置互不重叠的 `profile_dir`、`work_dir`（位于 Git/VCS 仓库外且祖先不含对应后端会无界扫描或隐式加载的配置标记）与 `allowed_exceptions`。隔离边界与例外审批见[模型后端](backends.md)与[后端隔离决策](../decisions/backend-isolation.md)。

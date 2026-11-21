# 模型后端

后端实现位于 [inference/backends/](../../inference/src/backends)。本文描述 NEKOS 对各模型后端的协议适配与运行机制；具体模型的可用性、平台约束及上游 CLI 行为需在实际使用环境中验证。

## 统一契约

业务组件向 `StructuredClient` 提交指令、输入、schema、调用选项及可选逻辑上下文，并解析返回值。后端负责实现 provider 协议、usage 与 metrics 统计、可选原生内容及会话管理，不根据 Writer 或审校 ID 分派业务 schema。

[通用 inference](../../inference/src/lib.rs) 按 backend 策略管理物理会话与前缀缓存，持久化配置指纹及 `clean`、`pending`、`in_flight`、`stale` 等状态。逻辑历史或快照由业务组件选定，后端不能扩大其事实来源权限；即使原生会话在物理上保留了历史消息，也不代表旧候选或旧状态仍然有效。

当配置、上下文或原生历史不兼容时，必须重建会话；调用失败或取消后的残缺输出不可继续复用。会话状态在运行时使用 `ConversationState` 枚举，在存储边界保留 `clean`/`pending`/`in_flight`/`stale` 编码，遇到未知状态直接拒绝。仅当明确确认会话不存在且尚未发送本次输入时才允许重建一次；模型已接收输入后的不确定失败不自动重放。不同 lane 相互独立，单个 lane 的失败清理不影响其他活跃 lane。

前台调用、预热、回合结算和取消清理使用同一个物理会话键加锁。文件数据库通过[前台进程所有权](runtime-architecture.md#每个-session-由一个前台进程持有)排除其他进程；同一进程内的物理会话各自串行，显式缓存的查询、续租和创建共用缓存键上的互斥锁。writer 和审校预热取得会话锁后先核对当前已提交边界，过期任务直接结束。ACK 返回后复核后端身份，身份变化时执行失效清理。更换预热边界或退出 REPL 会取消旧任务，退出时等待已启动的句柄清理。

整轮 attempt 由 `SessionReuseCleanupGuard` 提供取消时的清理保护。Workflow 显式通知提交结果：本轮提交成功时传入 turn ID，失败或复用已有结果时传入 `None`。对于 `ContextKind::History` lane，Workflow 可在提交收尾时通过 `HistoryLaneOutcome` 显式声明后续复用策略：未触发修订的常规回合通过 `Reconcile` 将持久会话的期望历史摘要对齐到精简后的已提交历史（下轮由 CLI 后端按增量协议同步，不触发全量 spill）；触发修订的回合通过 `Invalidate` 立即将物理会话标为 `stale` 并关闭句柄，确保被审稿打回的初稿不残留在后续物理会话中。通过 `guard.finish(...).await`（或 `finish_with_history(...).await`）消费守卫并等待各 Runtime 收尾后解除清理保护；通知失败仅记录警告，未完成的 `pending` 上下文会在下次调用时重建。若未调用 `finish` 或在等待收尾期间被取消，`Drop` 会在运行时仍可用时启动后台失效清理。

可复用 `Snapshot` 的输入阈值在发送前检查，计算方式为：上次物理输入量加上本次完整快照的预计追加量。追加量取“历史增长估计”与“当前冷请求估计”的较大值（后者按首轮实测输入 tokens 与字符数的比例估算当前请求，包含固定指令，因此较为保守）。这样在首轮之后增长样本仍为零、或当前快照突然增大时，不会仅因上次输入低于阈值而继续复用。`History` 仍按已有增长估计判断；基于缓存成本的会话轮换公式在首轮 `Snapshot` 尚无观测增长时按本次载荷（不含固定指令）字符占比估算单轮增量，当最优复用方案相比每次重建的净省幅低于 `10%` 时返回周期 `1`（直接重建，避免长历史快照为极微弱省幅把上下文翻倍）。该估算不做精确分词，也不截断权威输入。离线回归测试覆盖第二次快照达到阈值、低于阈值继续复用以及快照增大后重建三种场景。

lane 锁注册表由整个进程共享，条目仅保留弱引用。准备推理调用时，会话复用路径取得 lane 锁。活跃调用与等待者共享同一把锁，后续查找会清理已无持有者的键。

会话记录统一写入 SQLite `Storage`（离线测试或无盘探测工具可使用 `Storage::open_in_memory()`）。attempt 收尾在取得 lane 锁后重新读取当前记录，核对 invocation ID 和 attempt ID 后才关闭句柄或写回状态；等待期间已由其他调用接管的记录会被跳过。

有效调用选项在配置覆盖解析完成后，通过 `Invocation<Unchecked>::check()` 转换为 `Invocation<OptionsChecked>`。Runtime、session 准备和 backend 共享同一份已校验状态；backend 仅额外检查自身的能力限制，不重复通用选项检查。直接 HTTP/Codex 调用也先经过此转换。业务原始 schema 校验产生 `SchemaValue<SchemaChecked>`，规划执行器将其保留至类型解码阶段；provider 规范化后的 schema 属于不同的协议约束，不能替代原始 schema。详见[已验证状态的传递](runtime-architecture.md#已验证状态的传递)。

缓存准备返回 `Delivery::Inline { messages }` 或 `Cached { name, tail }`，并将同一个变体传给 `Backend::generate`。逻辑消息合并为保序引用视图；投递与显式缓存接口直接借用完整视图或其尾部，不深拷贝原生消息。完整历史与未缓存尾部必须与对应的缓存键绑定传递；Gemini 在最终 HTTP 编码时展开缓存名与 `tail`，其他后端遇到 `Cached` 直接拒绝。缓存前缀标识、到期与续租检查以及创建失败后的完整历史回退仍由通用缓存层负责。HTTP 输入在无需组合固定字段或历史时直接借用原值，需要组合时才分配内存；仅用于持久会话复用的完成历史摘要也只在复用路径构造。

OpenAI Responses 的内容项在协议边界按 `type` 解码为 `output_text`、`refusal` 或未知变体；已知变体缺少对应载荷时直接报错，未知内容类型则忽略。

## CLI 后端的共享实例

Codex、Claude 与 Antigravity 的共享单位是完成装配的后端资源与（参数相同的）transport 实例：启动装配阶段按启用的后端只准备一次 `PreparedEnvironment`、`CodexRpc`（`app-server` 常驻进程）或 `HttpPool`（HTTP 连接池），相同 `(BackendSettings, model)` 的功能复用同一 `Arc<dyn Backend>`，不同模型的 Codex 功能仍共享同一 `CodexRpc`；调用方通过 `Arc<dyn Backend>` 共享同一份配置与运行状态，再由 `InferenceClient` 提供结构化调用接口；三个具体 CLI transport 不实现 `Clone` 或 `StructuredClient`。构造 `InferenceClient::new(backend, storage)` 始终显式传入 `Storage`（不需要落盘时使用 `Storage::open_in_memory()`）。克隆已有客户端会保持同一 Runtime 生命周期；独立构造客户端则会建立新的 Runtime 实例，两者不可混用。

Codex 直接持有 `Rpc`，Claude 与 Antigravity 直接持有 worker 池的 `Mutex`，Claude 直接持有认证 `OnceCell`。由于这些字段没有独立于 backend 的持有者，transport 值本身无需再套一层 `Arc`。池内的 worker 槽、Codex 进程与专用 RPC 写入任务、诊断缓冲区、工作目录与文件准备锁仍各自保留同步与持有关系；HTTP 连接池继续由 `reqwest::Client` 管理。

配置指纹仍由后端按原有字段计算；CLI 的结构化调用统一经过通用 Runtime 的上下文投递、选项校验、会话与取消清理流程。Codex 不再提供绕过 Runtime 的直接调用入口。并发握手、认证复用、共享句柄释放、会话复用和取消恢复由后端测试及 `backend_sessions` 离线测试覆盖。

Codex 的 RPC 写入任务逐帧写入 stdio。调用取消后，已开始的帧会写至换行并 flush；写入失败或超时会关闭该管道，下次调用重建进程。

## CLI 后端

| 后端 | 实现 | NEKOS 的协议与隔离 |
| --- | --- | --- |
| Claude Code | [claude_code.rs](../../inference/src/backends/claude_code.rs) | `stream-json`、system prompt 文件及 JSON schema；独立进程组/Job Object 隔离；空工具与严格 MCP；仅接受 `StructuredOutput` 结构化返回 |
| Antigravity | [antigravity.rs](../../inference/src/backends/antigravity.rs) | `stream-json`、自定义精简 Agent 和 JSON schema；独立进程组/Job Object 隔离；仅保留结构化返回的 `finish`，禁用业务工具、subagent、继承 MCP 及命令执行 |
| Codex app-server | [codex_app_server.rs](../../inference/src/backends/codex_app_server.rs) | RPC thread/turn 生命周期、独立进程组/Job Object 隔离、`drop` 时发送异步 `turn/interrupt`、结构化结果与独立 lane，支持会话恢复与轮换 |

Claude 与 Antigravity 的共享进程协议工具位于 [cli.rs](../../inference/src/backends/cli.rs)。遇到意外工具调用、模型不匹配、缺失结构化结果或无效 JSON 时直接失败，不会自动切换模型或 backend。Unix 平台下，所有 CLI 后端子进程均配置独立进程组（`process_group(0)`）；Windows 平台下通过独立 `nekos-windows-isolation` crate（保持核心 crate `unsafe_code = "forbid"`）使用 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 与 `TerminateJobObject`）结合 `CREATE_NEW_PROCESS_GROUP`（非交互推理另设 `CREATE_NO_WINDOW`）隔离并回收进程树，防止终端按下 `Ctrl+C` 时信号波及共享常驻进程或遗留子进程（Windows 真实 CLI 隔离能力待实测）；生成取消时，Codex 通过 `TurnInterruptGuard` 发送 `turn/interrupt` 协议通知上游中断本轮生成。

底层传输与握手细节（逐次 RPC 启停、上下文指纹准备、原生会话初始化与清理等）统一使用 `tracing::debug!`；编排与业务里程碑使用 `tracing::info!`。日常使用时推荐在 `runtime.toml` 中设置 `logging.filter = "nekos=warn"`。

Claude 与 Antigravity 的工作目录通过共享所有权管理，直到最后一个 worker 或文件准备任务释放后才删除。文件准备与清理在阻塞任务中执行，同一目录的准备任务持锁串行运行；取消等待不会提前删除仍在写入的目录，也不会让旧准备任务覆盖新文件，同一路径在延迟清理前被复用时也不会被旧清理任务误删。两种流式 CLI 的工作目录名含进程实例标识。worker 池按原生句柄定位 slot，关闭前在目标 slot 内核对当前句柄。跨进程恢复沿用 provider 原生句柄，后端确认原会话缺失时按既有规则冷建。

Codex 专用推理进程在启动参数和 thread 配置中均显式设置 `skills.bundled.enabled=false`，同时在 thread 中禁止 skill 指令注入。启动参数必须在 `initialize` 之前生效，以防多个功能进程及其他 Codex 版本并发刷新共享的 `CODEX_HOME/skills/.system` 缓存。该策略应用于专属 `CODEX_HOME` 内的推理进程，与个人 Codex 状态隔离，各功能仍使用独立的模型与推理设置。

Codex app-server 在 `initialize` 响应和 `initialized` 通知完成后才向并发调用公开进程。初始化失败或取消会释放尚未公开的进程，后续调用可重新初始化。最后一个进程持有者释放时终止 reader 与子进程；若运行时仍可执行任务，则等待并回收子进程。

### Codex `ephemeral fork` 共享基线线程与设计取舍

对于长历史 `Snapshot` 审校（在 `review.toml` 中显式配置 `ephemeral_base_scope` 与 `task_instructions_files`），`codex-app-server` 支持按 `(session_id, base_scope, instructions 指纹, schema 指纹)` 维护共享 `base thread`，并在每次调用时通过 `thread/fork`（`ephemeral: true`、`excludeTurns: true`、`config: zero_tool_config()`）派生用完即弃的短命会话，仅发送本轮动态输入与专项规则：

- **为何使用轻量 `turn/start` ACK 同步 `base thread`，而非 `thread/inject_items`**：在 `codex-cli 0.171.0` (`gpt-6.1-sol`) 133k+ 真实长历史实测中，`thread/inject_items` 注入的历史在 fork 尾部换用不同专项规则时服务端历史缓存命中率为 `0%`（仅命中 `baseInstructions`）；而通过常规 `turn/start` 轻量 ACK（`effort = "low"`）增量同步 `base thread` 后，同轮不同专项 fork 与跨轮 `+1 turn` 增量同步均稳定达到 **97%–99.8%** 历史缓存命中，且不向 `base thread` 污染任何审校结论或旧初稿。
- **为何按 `outputSchema` 分组维护独立 `base thread`，而非合并 `AuditWire` 与 `ContinuityAuditWire`**：上游服务端在切换 `outputSchema` 时会打断前缀缓存，但 `AuditWire`（3 字段，不含 `elapsed_minutes`）与 `ContinuityAuditWire`（4 字段，必填 `elapsed_minutes`）各自表达了明确的任务输出契约。通过在 `inference` 层将 `schema` 指纹纳入 `base thread` 作用域键，既守住了“非连续性审校不暴露 `elapsed_minutes`”的业务边界，又让同 schema 审校（`provenance_authority` + `interaction_continuity` + `verification` 共享 `AuditWire`，其中 `verification` 在解码边界将 `requires_revision` 映射为 `passed = !requires_revision`；`continuity_reality` + `revision_continuity` 共享 `ContinuityAuditWire`）各自自动共享热基线线程。
- 同一基线从读取持久记录、同步历史到收到 `thread/fork` 返回的子线程 ID，全程持有独占锁。子线程开始推理前释放锁，因此下一项审校可以推进基线。此锁只协调同一进程内的调用。跨进程所有权覆盖整个前台会话。
- 同步进行中取消或超时时，同步任务持锁收尾。若 `thread/start` 已发出，任务先接收返回的句柄，再归档并将记录标为 `Stale`。清理完成后其他调用才能使用该基线键。若进程被强制终止，后续调用按当前历史重建遗留的 `InFlight` 记录。
- 失败、取消或分支切换时：单次 fork 取消不影响已提交的 `base thread`（`attempt_id = None`）；若 `context_revision` 或历史前缀指纹变化，或重启后 `resume` 丢失会话，自动按当前权威历史冷重建一次 `base thread`。其他不支持 `ephemeral fork` 的后端自动忽略 `base_scope`，退回常规快照路径。
- 后台预热：回合提交后的 `prewarm` 阶段会按去重后的 `(backend, model, base_scope, instructions, schema)` 并发调用 `Runtime::prewarm_ephemeral_base`，提前完成共享 `base thread` 的轻量增量 ACK，使下一轮 `writer_draft` 落地后审校直接复用到最新基线句柄并发起 `thread/fork`。前台审校在同一把锁下按需同步。

### Claude Code

先在终端运行 `nekos --config runtime.toml backend auth claude-code login`，并通过同一入口的 `status` 检查登录状态。适配器要求本机 `claude.ai` 登录，不支持 API key、云供应商或网关认证。子进程会清空继承环境，仅使用该 backend 专属的 HOME 与配置路径，不复制个人登录 token。

在 `runtime.toml` 的 `llm_backends.claude_code` 中显式启用后端并声明 `bin`，为每项选用 Claude 的功能分别填写 backend、model 和推理选项（详见[显式配置](configuration.md)）。适配器基于 Claude Code 2.1.296+ 的认证状态及结构化协议实现。`effort` 由适配器及上游模型校验，不隐式降级；当前不支持显式禁用 thinking、`max_output_tokens` 及应用层显式 `cache_key`。

`Snapshot` 判定调用新建物理会话，`History` 在原生前缀兼容时可复用；配置、分支、历史改变或调用失败时由权威输入重建。普通 `Snapshot` 不进行成本轮换；可复用历史会话的硬阈值由 `llm_backends.claude_code.rotation_input_limit` 显式设置（示例为 `128000`）。该阈值不会截断完整历史。

### Antigravity

先使用 `nekos --config runtime.toml backend auth antigravity login` 在专属环境完成人工登录。在 `runtime.toml` 的 `llm_backends.antigravity` 中显式启用后端并声明 `bin` 及各功能的模型和 `effort`，不做模型替换。子进程会清空继承环境，再设置专属的 `HOME`、`XDG`、`TMPDIR` 和显式 `PATH`，避免其他 HTTP 后端的环境变量影响认证来源。

Agent 启用 `excludeDefaultComponents` 与独立临时工作目录，关闭 slash commands，仅允许 `finish` 作为结构化返回协议，不修改用户全局配置。运行中出现非 `finish` 工具或 subagent 事件按失败处理。

结果读取只取成功返回中的 `structured_output`，不解析包含工具展示文本的 `response`。针对本机 `agy 1.4.5` 出现的 `finish` 元数据泄漏到结构化结果的问题，适配层会在校验前移除顶层 `toolAction` 和 `toolSummary`，但保留调用方 schema 的 `properties` 中显式声明的同名字段；不会递归删除嵌套字段或过滤其他未知字段。处理后的结果仍严格按原业务 schema 校验，并用于后续参考历史。

当 `History` 的完整历史、增量同步或 `Snapshot` 的参考上下文超过内联字节阈值时，参考数据转入 Agent 文件承载；`History` 在不超限时保持增量同步，超限则冷启动重建，`Snapshot` 参考数据变化时重建会话。若当前请求自身仍超限则直接报错，不静默截断。具体阈值与消息构造以实现为准。

当 `writer_draft` 的 `History` 会话缺失或已失效（例如上一轮触发返修后被标记为 `Stale`）时，REPL 空闲期可通过 `Orchestrator::prewarm_writer_draft` -> `Runtime::prewarm_history` 在后台以轻量 ACK 预热新会话并对齐至当前已提交历史（不将 ACK 写入参考历史）；若已有可复用会话，或前台草稿正处于待结算的 `Pending` 状态，则直接跳过。

### 外部 CLI 版本范围与探测

[version.rs](../../inference/src/backends/version.rs) 为各外部 CLI 后端维护内置已验证语义化版本范围（左闭右开）：

| 后端 | 已验证版本范围 |
| --- | --- |
| `claude-code` | `>=2.1.303, <2.2.0` |
| `antigravity` | `>=1.5.12, <1.6.0` |
| `codex-app-server` | `>=0.166.0, <0.167.0` |

CLI 后端在启动或首次使用时，在同一受管环境内通过异步单次探测（`OnceCell`，超时 10 秒，不发送模型请求）执行 `--version` 并解析 `X.Y.Z` 版本号。版本检查采用**仅警告（warn-only）**策略：当检测到版本号超出已验证范围、输出无法解析或探测失败时，仅记录 `tracing::warn!` 而不硬阻塞正常执行。探测结果与对应版本范围会展示在 `backend inspect` 与 `:debug config` 中；解析出的 CLI 版本（连同 `instructions_bytes`、`session_reused`）也会随阶段元数据持久化到 `generation_stages` 供离线审计。

### 超时与计量

CLI 单轮生成超时由各后端配置显式声明（`llm_backends.<backend>.turn_timeout_seconds >= 1`；Antigravity 另通过 `init_timeout_seconds >= 1` 单独约束冷启动等待 `init` 事件的时限，避免卡在 OAuth 或初始化阶段耗尽整轮等待），完整调用超时在单轮/启动超时基础上额外预留 60 秒开销，清理最多等待 5 秒；Codex RPC 超时为 30 秒，收到成功正文后最多额外等待 `usage` 2 秒。收到其他事件不会无限延长超时；缺失计量明细时保留缺失状态。

Codex app-server 在 `read_turn` 期间监听匹配当前 `turnId` 的 `"error"` 通知并记录 `tracing::warn!`：当 `willRetry == false`，或 `willRetry == true` 且 `codexErrorInfo` 属于 `serverOverloaded`、`policyCapacityUnavailable`、`rateLimitExceeded`、`usageLimitExceeded`、`sessionBudgetExceeded`、`unauthorized`、`modelNotFound`、`badRequest`、`contextWindowExceeded` 等已知不可恢复/长退避错误时立即失败返回，并由 `TurnInterruptGuard` 触发 `turn/interrupt` 中断上游重试等待。

Claude 仅计入当次 `result.usage`，不重复计入跨会话累计 `modelUsage`；物理上下文轮换计数与单次计费量分开统计。Antigravity 按 step 去重计量，恢复时不把旧累计值再次落库。

Codex 与 Antigravity 的基于缓存成本的会话轮换，是依据配置的缓存价格比、干净输入估计与增长量计算的输入成本近似，且硬输入阈值优先。它只针对输入成本估算，不包含输出成本、延迟或订阅额度，也不执行自动历史压缩。硬输入阈值（`history_input_limit` 与 `snapshot_input_limit`）按 `(backend, model)` 确定：Codex 的 500k 上下文模型（`gpt-6.1-sol`、`gpt-6.2-sol`、`gpt-6.1-terra`）使用 `450_000`，其余 Codex 模型及 Antigravity 使用 `256_000`。算法及持久状态见 [inference.rs](../../inference/src/lib.rs) 和 [sessions.rs](../../inference/src/sessions.rs)。

极小的合法缓存价格比可能使计算出的成本轮换周期超出 `u64` 范围；此时不设置成本轮换周期，仅硬输入阈值生效。

## HTTP 后端

HTTP transport 统一使用显式网络设置，不继承环境代理、系统 CA 和 TLS 密钥日志环境变量。四个后端分别声明直连或代理模式（见[配置](configuration.md#后端环境与网络配置)），统一使用内置根证书且始终启用主机名与证书链验证。配置指纹包含有效网络设置，Gemini 另包含显式绑定地址。

[http/mod.rs](../../inference/src/backends/http/mod.rs) 提供 Gemini、OpenAI、OpenRouter 和 DeepSeek（OpenAI 兼容协议）适配，各角色允许选用的后端由参数类型定义。凭据环境变量名、base URL 及重试次数在 `runtime.toml` 各自的 `llm_backends.<backend>` 表中显式声明，OpenRouter provider 在各功能的调用配置中分别指定且固定使用，不自动回退到其他 provider。

连接超时为 10 秒；Gemini、OpenAI 和 OpenRouter 的完整请求超时为 120 秒，DeepSeek 为 300 秒（均包含读取响应正文）。超时不自动重试；其他可重试错误设有有限次数与退避上限。每次请求的显式选项会覆盖已配置的默认值，不支持的选项在发送前直接报错。缓存句柄与原生响应属于通用 inference 数据，不暴露为业务角色专用接口。

## 验证

离线测试包括：[claude_code](../../tests/claude_code.rs)、[antigravity](../../tests/antigravity.rs)、[codex_app_server](../../tests/codex_app_server.rs)、[backend_sessions](../../tests/backend_sessions.rs)、[openrouter](../../tests/openrouter.rs)。真实兼容性、延迟、缓存与 token 对照通过[工具](../../tools/README.md)显式运行，原始输出保存在 `worklog/`。

### 缺失会话诊断

CLI 的缺失会话适配保留在各自后端。Claude 的 `result` 事件会使用通用的 `error_during_execution`，具体缺失原因位于 `errors` 和 `stderr`，仅凭 `subtype` 不足以触发重建；适配器严格匹配 `No conversation found with session ID: <请求的 ID>`，避免把其他错误中的 `"not found"` 误判为会话丢失。Antigravity 可能在警告请求的会话不存在后输出另一个会话的 `init`；适配器会拒绝 ID 不匹配的会话，且仅在尚未发送本次输入时将明确缺失诊断转换为可恢复状态。支持的错误文本模式及其反例由后端内的分类测试维护，重建一次及不重放已接受输入由 `tests/backend_sessions.rs` 验证。

上述两种协议格式已在空 `stdin` 的本机缺失会话检查中验证；未命中特定缺失诊断的错误继续按失败处理，不扩大自动恢复范围。

## provider 隔离与 CLI 执行边界

OpenAI 兼容的 HTTP transport 统一使用 `OpenAiClient`，通过互斥的 OpenAI、OpenRouter（具名 route）和 DeepSeek 模式表达协议差异；切换模式会同步替换协议、标识、角色编码和 HTTP 超时策略，防止配置冲突。请求编码与发送重试解耦；未设置 `max_output_tokens` 时不发送 `max_tokens` 或 `max_output_tokens`。

Claude 与 Antigravity 各自维护独立的 worker 准备与事件收集流程，共用同一套 worker 池管理。worker 在整个 `await` 与取消期间从池中取出并由调用栈持有，仅在成功完成后归还，取消时触发 kill-on-drop。各 provider 的事件状态机保持独立。

Antigravity 的 `CollectionState` 私有同步操作负责 `init` 会话校验、step 状态与去重计量、结构化结果接受及最终用量选择；`collect_events` 负责异步读行、初始化回调、发送输入与终止循环。`init` 校验在持久化回调成功后才置位 `initialized` 并发送输入；结果校验要求本轮 `finish`，参考响应仅保存通过 schema 检查后的载荷，同一 `step index` 的后续用量会覆盖旧值，恢复期间缺少 step 用量时不重计累计值。

审校请求会移除末尾空的 `input part`，同时保留实际共享输入的缓存边界。识别与创作的准备缓存重放保留来源标记，诊断记录使用 `local/prepared_cache`，用量为零。

CLI transport 通过通用的 `SessionEvents::initialized` 回调记录原生会话，并在持久化完成后才发送输入；同一事件接口直接传入协议收集器。

认证入口通过 profile 级的跨进程锁（`authentication/lock`）串行执行 `login`/`logout`，状态查询、版本检查（`inspect`）、Claude 认证探测与推理启动（均通过 `PreparedEnvironment::spawn` 在持共享锁期间完成身份校验与受管启动）则持共享锁以与凭据变更互斥。认证状态持久化在 `authentication/state.json`（含 `identity` 与 `pending` 标记）：认证开始前原子置位 `pending = true` 并轮换 `identity`；仅当认证子进程正常退出（`status.success()`）且进程组/Job Object 内全部后代退出后，才完成第二次 `identity` 轮换并清除 `pending`，非零退出、异常中断或强杀均保留 `pending = true`，后续准备与生成将拒绝使用该 profile，须重新执行同一 profile 的 `login`/`logout` 成功收尾恢复。认证期间拒绝准备新客户端，已有客户端在调用前和接受模型结果前会校验标识，失效客户端会清理进程并停止准备缓存重放。认证完成后需重启 NEKOS，过程不修改剧情存档。

CLI 可执行文件标识纳入实际目标路径与平台元数据。Unix 使用设备号、inode 和纳秒级变更时间，Windows 另校验文件的 XXH3-128 内容摘要；同路径替换、原地更新（含保留大小与时间戳的替换）或 symlink 目标变化均会使旧客户端失效，新客户端重新建立标识。该检查不覆盖启动脚本间接加载的依赖文件。Windows 平台启动 `.cmd`/`.bat` 批处理启动器前会校验 `cmd.exe` 8,191 字符命令行上限，超限时显式报错。

认证进程的状态查询与注销限时 30 秒，人工登录不设超时。Windows 启动线程通过临时调试连接保护挂起的子进程，绑定 Job Object 后解除连接，再恢复线程。父进程在绑定前意外退出时，Windows 会终止仍附着的子进程（交互式登录保留 `CREATE_NEW_PROCESS_GROUP`）。Unix 向整个进程组发送终止信号并回收直接子进程；Windows 认证收尾终止 Job 并等待其活动进程数归零。版本和认证状态探测在直接子进程退出后清理整组，取消等待时由进程组或 Job 守卫回收后代；清理失败会导致命令失败并保留未完成标记。外部共享 keyring（Linux D-Bus Secret Service / Windows Credential Manager）的账号变更不受本机制监视，token 自动刷新也不等同于账号切换。

# 模型后端

后端实现位于 [inference/backends/](../../inference/src/backends)。本页描述 NEKOS 的适配行为；具体模型是否可用、平台约束和上游 CLI 变化需在使用时验证，不以过去一次实验的结果作为兼容保证。

## 统一契约

部件向 `StructuredClient` 提交指令、输入、schema、选项及可选逻辑上下文，解释返回值。后端负责 provider 协议、usage、metrics、可选原生内容和会话能力，不根据 Writer 或审校 ID分派业务 schema。

[通用 inference](../../inference/src/lib.rs) 依 backend 策略管理物理会话与缓存，持久化配置身份及 clean、pending、in-flight、stale 等状态。固定逻辑历史/快照由部件选择，后端不能扩大其事实权限；原生会话物理上保留消息不意味着旧候选仍有效。

配置、上下文或原生历史不兼容时重建。失败或取消不能继续复用半截输出。会话状态在运行时使用 `ConversationState` 枚举，在存储边界保留 `clean/pending/in_flight/stale` 编码，未知状态明确拒绝。只有明确确认会话不存在且尚未接受输入时才允许重建一次；模型接受输入后的不明确失败不自动重放。不同 lane 独立隔离，失败清理不能重启其他活跃 lane。

整轮 attempt 由 `SessionReuseCleanupGuard` 保持取消兜底。Workflow 显式决定提交通知：本次提交成功传入 turn ID，失败或复用已有提交结果传入 `None`。消费 guard 的 `finish(...).await` 等待各 Runtime 收尾后解除兜底；通知失败只记录警告，未完成的 pending context 在下次调用重建。未调用 finish 或等待收尾期间被取消时，Drop 在运行时仍可用的情况下启动后台失效清理。

可复用 Snapshot 的输入阈值在发送前检查：上次物理输入加上本次完整快照的预计追加量。追加量取历史增长估计与当前冷请求估计的较大值；后者按首轮实测输入 tokens 与首轮字符数的比例估算当前请求，包含固定指令，因此偏保守。这样首轮之后增长样本仍为零、或当前快照突然增大时，也不会仅因上次输入低于阈值而继续复用。History 仍按已有增长估计判断；经济轮换公式保持不变。此估算不做精确分词，不截断权威输入，也不能保证单次冷请求本身低于阈值。离线回归覆盖第二次快照达到阈值、低于阈值继续复用和快照增大后重建。

lane 锁注册表仅保留弱引用；活跃调用和等待者共享同一把锁，后续查找清理已无持有者的键，避免已结束会话永久累积。

有效调用选项在配置覆盖解析完成后，通过 `Invocation<Unchecked>::check()` 进入 `Invocation<OptionsChecked>`。Runtime、session 准备和 backend 传递同一检查状态；backend 仅另查自己的能力限制，不重复通用选项检查。直接 HTTP/Codex 调用也先经过此转换。业务原始 schema 检查产生 `SchemaValue<SchemaChecked>`，规划执行器保留它到类型解码；provider 规范化 schema 属于不同协议约束，不能代替原始 schema。详见 [状态传递](runtime-architecture.md#已验证状态的传递)。

缓存准备以 `Delivery::Inline { messages }` 或 `Cached { name, tail }` 返回投递选择，并将同一个变体传到 `Backend::generate`。逻辑消息合并为保持顺序的引用视图；投递及显式缓存接口借用完整视图或其尾部，不深拷贝原生消息。完整历史与未缓存尾部不能脱离缓存身份单独传递；Gemini 在最终 HTTP 编码时展开缓存名和 tail，其他后端明确拒绝 Cached。缓存前缀身份、到期与续租检查、创建失败后的完整历史投递仍由通用缓存层负责。HTTP 输入无需组合固定字段或历史时借用原值，需要组合时才分配；仅用于持久会话复用的完成历史摘要也只在复用路径构造。

OpenAI Responses 的内容项在协议边界按 `type` 解码为 output_text、refusal 或未知变体；已知变体缺少对应载荷明确失败，未知内容类型继续忽略。

## CLI 后端的共享实例

Codex、Claude 与 Antigravity 的共享单位是完成装配的整个 backend。调用方用 `Arc<dyn Backend>` 共享同一配置及运行状态，再通过 `InferenceClient` 提供结构化调用；三个具体 CLI transport 不实现 `Clone` 或 `StructuredClient`。独立调用也显式构造 `InferenceClient::new(backend, None)`，需要持久会话时传入存储。克隆已有客户端保持其 Runtime 的生命周期身份；独立构造客户端则建立新的 Runtime 身份，不可用后者代替前者。

Codex 直接拥有 `Rpc`，Claude 与 Antigravity 直接拥有 worker 池的 `Mutex`，Claude 直接拥有认证 `OnceCell`。这些字段没有独立于 backend 的拥有者，因此不再为 transport 值克隆增加一层 `Arc`。池内的 worker 槽、Codex 进程及 stdin、诊断缓冲区、工作目录与文件准备锁仍有各自的持有者，保留相应共享与同步。HTTP 连接池继续由 `reqwest::Client` 管理。

配置指纹仍由后端按原有字段计算；CLI 的结构化入口统一经过通用 Runtime 的上下文投递、选项校验、会话和取消清理。Codex 不再保留无逻辑上下文时绕过 Runtime 的直接调用入口。并发握手、认证复用、共享句柄释放、会话复用和取消恢复分别由后端及 `backend_sessions` 离线测试验证。

## CLI 后端

| 后端 | 实现 | NEKOS 的协议与隔离 |
| --- | --- | --- |
| Claude Code | [claude_code.rs](../../inference/src/backends/claude_code.rs) | stream-json、system prompt 文件及 JSON schema；独立进程组隔离；空工具和严格 MCP；仅接受 `StructuredOutput` 结构化返回 |
| Antigravity | [antigravity.rs](../../inference/src/backends/antigravity.rs) | stream-json、自定义精简 Agent 和 JSON schema；独立进程组隔离；仅保留结构化返回的 `finish`，禁用业务工具、subagent、继承 MCP 及命令执行 |
| Codex app-server | [codex_app_server.rs](../../inference/src/backends/codex_app_server.rs) | RPC thread/turn 生命周期、独立进程组隔离、drop 时发送异步 `turn/interrupt`、结构化结果和独立 lane，会话恢复与轮换 |

Claude 与 Antigravity 的共享进程协议工具位于 [cli.rs](../../inference/src/backends/cli.rs)。意外工具调用、模型不匹配、缺失结构化结果或无效 JSON 明确失败，不切换模型或 backend。Unix 平台下，所有 CLI 后端子进程均显式配置独立进程组（`process_group(0)`），防止终端用户按下 `Ctrl+C` 产生的前景进程组信号直接杀死共享常驻进程；生成取消时，Codex 通过 `TurnInterruptGuard` 发送 `turn/interrupt` 协议通知上游服务端中断本轮生成。

为减少日常交互日志干扰，底层传输与握手细节（逐次 RPC 启停、上下文指纹准备、原生会话初始化与清理等）统一归入 `tracing::debug!` 级别；编排与业务里程碑保持为 `tracing::info!`。日常使用时推荐 `runtime.toml` 设置 `logging.filter = "nekos=warn"`。

Claude 与 Antigravity 的工作目录由共享所有权管理，最后一个 worker 或文件准备任务释放后才删除。文件准备与清理进入阻塞任务，同一目录的准备任务持锁串行执行；取消等待不会提前删除仍在写入的目录，也不会让旧准备任务覆盖后来的文件。同一路径在延迟清理前被重新使用时不会被旧清理任务删除。工作目录路径及原生恢复身份保持稳定。

Codex 专用推理进程在启动参数和 thread 配置中均显式设置 `skills.bundled.enabled=false`，thread 继续禁止 skill 指令注入。启动参数必须先于 `initialize` 生效，避免多个功能进程及其他 Codex 版本并发刷新共享的 `CODEX_HOME/skills/.system` 缓存。此策略继续用于专属 CODEX_HOME 内的推理进程；该目录与个人 Codex 状态分开，各功能仍使用独立模型与推理设置。

Codex app-server 在 `initialize` 响应和 `initialized` 通知完成后才向并发调用公开进程。初始化失败或取消会释放尚未公开的进程，后续调用可以重新初始化。最后一个进程持有者释放时终止 reader 和子进程；运行时仍可执行任务时，等待并回收子进程。

### Claude Code

先在终端运行 `nekos --config runtime.toml backend auth claude-code login`，用同一入口的 `status` 检查。适配器要求本机 `claude.ai` 登录，不接受 API key、云供应商或网关认证。子进程清空继承环境，使用该 backend 的专属 HOME/配置路径，不复制个人登录 token。通过 `backend auth claude-code login` 在专属环境登录。

在 `runtime.toml` 的 `llm_backends.claude_code` 中显式启用后端并声明 `bin`，并为每项选用 Claude 的功能分别填写 backend、model 和推理选项。字段见 [显式配置](configuration.md)。适配器依赖 Claude Code 2.1.296+ 所用的认证状态及结构化协议；这不是对所有后续 CLI 版本的兼容承诺。effort 由适配器及上游模型校验，不隐式降级。显式禁用 thinking、`max_output_tokens` 和应用显式 `cache_key` 不受支持。

Snapshot 判定调用新建物理会话，History 在原生前缀兼容时可复用。配置/分支/历史改变或失败时由权威输入重建。普通 Snapshot 不进行经济轮换；可复用历史会话的硬阈值由 `llm_backends.claude_code.rotation_input_limit` 显式设置；示例为 128000。阈值不会截断完整历史，也不保证冷启动输入能装入上游上下文。

### Antigravity

先使用 `nekos --config runtime.toml backend auth antigravity login` 在专属环境完成人工登录。在 `runtime.toml` 的 `llm_backends.antigravity` 中显式启用后端并声明 `bin` 及各功能的模型/effort；不作模型替换。子进程清空继承环境，再设置专属 HOME、XDG、TMPDIR 和显式 PATH，避免其他 HTTP 后端的 key 改变认证来源。

Agent 使用 `excludeDefaultComponents`，独立临时工作目录，关闭 slash commands，仅允许 `finish` 作为结构化返回协议。不会修改用户全局配置；上游环境包装、账号策略及 hooks 仍可能存在，不能据此声称完全等同于裸 API。启动工具列表不是实际权限的可靠证明；运行中的非 finish 工具或 subagent 事件按失败处理。

只读取成功结果的 `structured_output`，不解析包含工具展示文本的 `response`。本机 `agy 1.4.5` 出现 finish 元数据泄漏到结构化结果的情况；适配层在校验前移除顶层 `toolAction`、`toolSummary`，但保留调用方 schema 的 `properties` 显式声明的同名字段。不会递归删除嵌套字段或过滤其他未知字段；处理后的结果仍严格按原业务 schema 校验，并用于后续参考历史。

`History` 的完整历史或增量同步、以及 `Snapshot` 的参考上下文超过适配器的内联字节阈值时，均将参考数据转入 Agent 文件承载；`History` 在不超限时保持增量同步，同步增量超限则冷启动重建，`Snapshot` 参考数据变化时重建会话。当前请求自身仍超限则报错，不静默截断。实际阈值与消息构造以实现为准。

### 期限与计量

CLI 生成 turn 期限 120 秒，完整调用 180 秒，清理最多 5 秒；Codex RPC 30 秒，成功正文后最多额外等待 usage 2 秒。收到其他事件不能无限延长期限。缺少计量明细不伪造精确数字。

Claude 计入当次 `result.usage`，不重复计入跨会话累计 `modelUsage`；物理上下文轮换计数与整次计费量分开。Antigravity 按 step 去重计量，恢复时不把旧累计值再次落库。缓存命中不保证延迟下降；还需看总输入及实际发送量。

Codex/Antigravity 的经济轮换是依据配置的缓存价格比、干净输入估计与增长量计算的输入成本近似，硬输入阈值优先。不是订阅额度或完整费用公式；不包含输出成本及延迟，也不执行自动历史压缩。算法及持久状态见 [inference.rs](../../inference/src/lib.rs) 和 [sessions.rs](../../inference/src/sessions.rs)。

极小的合法缓存价格比可能使经济轮换周期超出 `u64` 计数范围；此时不设置经济周期，硬输入阈值仍生效，不通过饱和转换或加法溢出生成错误周期。

## HTTP 后端

HTTP transport 统一使用显式网络设置，关闭环境代理、系统 CA 和 TLS 密钥日志环境变量继承。四个后端分别声明直连或代理，以及内置根证书或内置根证书加指定 PEM CA；配置契约见 [配置](configuration.md#后端环境与网络配置)。主机名与证书链验证始终启用。配置身份包含有效网络设置及 CA 内容，Gemini 另包含显式绑定地址。

[http/mod.rs](../../inference/src/backends/http/mod.rs) 提供 Gemini、OpenAI、OpenRouter 和 DeepSeek（OpenAI 兼容协议）适配；CLI 允许哪些角色选择它们由参数类型定义。凭据环境变量名、base URL 及重试次数在 `runtime.toml` 各自的 `llm_backends.<backend>` 表中显式声明，OpenRouter provider 在各功能的调用配置中分别给出。OpenRouter 固定所选 provider，不自动回退到另一 provider。

连接期限 10 秒；Gemini、OpenAI 和 OpenRouter 完整请求 120 秒，DeepSeek 为 300 秒，均包括读取正文。超时不自动重试；其他可重试错误有有限次数和退避上限。每次请求的显式选项覆盖已配置默认；不支持的选项在发送前明确失败。缓存句柄与原生响应属于通用 inference 数据，不泄漏为业务角色专用接口。

## 验证

离线测试：[claude_code](../../tests/claude_code.rs)、[antigravity](../../tests/antigravity.rs)、[codex_app_server](../../tests/codex_app_server.rs)、[backend_sessions](../../tests/backend_sessions.rs)、[openrouter](../../tests/openrouter.rs)。fake CLI 只模拟协议，不证明真实上游版本的能力。

真实兼容性、延迟、缓存及 token 对照通过 [工具](../../tools/README.md) 显式运行，原始输出放在 worklog；不要把一次测量写成通用保证。

### 缺失会话诊断

CLI 的缺失会话适配保留在各自后端。Claude 的 `result` 事件可使用通用 `error_during_execution`，具体缺失原因仍在 `errors` 和 stderr；仅凭这个 subtype 不能授权重建。适配匹配 `No conversation found with session ID: <请求的 ID>`，不将其他模型或工具的 “not found” 当成会话丢失。Antigravity 可警告请求的会话不存在后输出另一个会话的 init；适配仍拒绝 ID 不匹配，且只在尚未发送本次输入时将明确缺失诊断转换为恢复类型。支持的文本形状及其反例由后端内的分类测试维护，恢复一次及不重放已接受输入由 `tests/backend_sessions.rs` 验证。

本机空 stdin 的缺失会话检查确认了上述两种协议形状，没有发送模型输入；这是适配依据，不保证其他 CLI 版本的错误文字稳定。没有特定缺失诊断的错误继续按失败处理，不扩大恢复条件。

## provider 身份与 CLI 执行边界

兼容 HTTP transport 统一使用 `OpenAiClient`，通过互斥的 OpenAI、OpenRouter（具名 route）和 DeepSeek 模式表达协议差异；切换模式同时替换协议、身份、角色编码和 HTTP 超时策略，不能叠加冲突开关。请求编码与发送重试分开；`max_output_tokens` 未设置时不发送 `max_tokens` 或 `max_output_tokens`。

Claude 与 Antigravity 分别持有自身的 worker 准备和事件收集过程，共用已存在的 worker 池管理。具名生成请求承载调用输入；worker 在整个 await/取消期间从池中取出并由调用栈持有，仅成功完成后归还，取消仍触发 kill-on-drop。各 provider 的事件状态机保持独立。

Antigravity 的 `CollectionState` 私有同步操作负责 init 身份校验、step 状态与去重计量、结构化结果接受及最终用量选择；`collect_events` 负责异步读行、初始化回调、发送输入和终止循环。init 校验不会提前设置 `initialized`，仍在持久化回调成功后置位并发送输入；结果仍需本轮 finish，参考响应只保存通过 schema 检查后的载荷，同一 step index 的后续用量覆盖旧值，恢复缺少 step 用量时不重计累计值。此拆分不改变 worker 出池/归还、取消销毁或缺失会话恢复边界。

审校请求删除末尾空 input part，保留实际共享输入的缓存边界。该变化会改变相关请求/准备指纹，旧缓存不再等价；不将旧请求指纹映射到新请求。识别与创作准备重放均保留来源，诊断使用 `local/prepared_cache`，用量为零。

CLI transport 通过通用 `SessionEvents::initialized` 回调记录原生会话，初始化事件在发送输入前等待持久化完成。相同事件接口直接传入协议收集器；失败清理仍由 transport 和 Runtime 各自负责，取消时的后台回收及会话失效规则保持不变。

认证入口以 profile 的跨进程锁串行执行 login/logout；状态查询持共享锁，与凭据变更互斥。认证开始前创建 `authentication/pending` 标记并轮换 profile 身份。正常收尾须显式完成第二次身份轮换并移除标记，任一步失败都返回错误；不依赖 Drop 报告成功。异常中断或强杀后标记保留，普通准备和生成拒绝使用该 profile，必须重新执行同一 profile 的 login/logout 恢复。认证期间拒绝准备新客户端，已有客户端在调用前和接受模型结果前检查身份；失效客户端清理进程、停止准备缓存重放。认证完成后需重启 NEKOS，不修改剧情存档。

CLI binary 身份纳入实际目标路径及文件的设备、inode、大小、mtime/ctime（含纳秒）；同路径替换、原地更新或 symlink 目标变化会使旧客户端失效，新客户端使用新身份。该检查不代表版本能力认证，也不覆盖启动脚本间接加载的依赖文件。真实版本范围仍需实测。

认证进程的状态查询、注销限时 30 秒，人工登录不设此期限。结束、超时和取消均清理独立进程组并回收直接子进程；清理失败使命令失败，凭据变更保持未完成标记。进程组清理不保证终止主动脱离该进程组的上游服务。外部共享 keyring 的账号变更不受本机制监视，token 自动刷新也不等同于账号切换。

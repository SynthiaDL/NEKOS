# 模型后端

后端实现位于 [inference/backends/](../src/inference/backends/)。本页描述 NEKOS 的适配行为；具体模型是否可用、平台约束和上游 CLI 变化需在使用时验证，不以过去一次实验的结果作为兼容保证。

## 统一契约

部件向 `StructuredClient` 提交指令、输入、schema、选项及可选逻辑上下文，解释返回值。后端负责 provider 协议、usage、metrics、可选原生内容和会话能力，不根据 Writer 或审校名称分派业务 schema。

[通用 inference](../src/inference/mod.rs) 依 backend 策略管理物理会话与缓存，持久化配置身份及 clean、pending、in-flight、stale 等状态。固定逻辑历史/快照由部件选择，后端不能扩大其事实权限；原生会话物理上保留消息不意味着旧候选仍有效。

配置、上下文或原生历史不兼容时重建。失败或取消不能继续复用半截输出。会话状态在运行时使用 `ConversationState` 枚举，在存储边界保留 `clean/pending/in_flight/stale` 编码，未知状态明确拒绝。只有明确确认会话不存在且尚未接受输入时才允许重建一次；模型接受输入后的不明确失败不自动重放。不同 lane 独立隔离，失败清理不能重启其他活跃 lane。

## CLI 后端

| 后端 | 实现 | NEKOS 的协议与隔离 |
| --- | --- | --- |
| Claude Code | [claude_code.rs](../src/inference/backends/claude_code.rs) | stream-json、system prompt 文件及 JSON schema；空工具和严格 MCP；仅接受 `StructuredOutput` 结构化返回 |
| Antigravity | [antigravity.rs](../src/inference/backends/antigravity.rs) | stream-json、自定义精简 Agent 和 JSON schema；仅保留结构化返回的 `finish`，禁用业务工具、subagent、继承 MCP 及命令执行 |
| Codex app-server | [codex_app_server.rs](../src/inference/backends/codex_app_server.rs) | RPC thread/turn 生命周期、结构化结果和独立 lane，会话恢复与轮换 |

Claude 与 Antigravity 的共享进程协议工具位于 [cli.rs](../src/inference/backends/cli.rs)。意外工具调用、模型不匹配、缺失结构化结果或无效 JSON 明确失败，不切换模型或 backend。

### Claude Code

先在终端完成 `claude auth login`，用 `claude auth status` 检查。适配器要求本机 `claude.ai` 登录，不接受 API key、云供应商或网关认证。子进程清除认证覆盖环境变量，保留 CLI 读取登录所需的 HOME/配置路径，不复制登录 token。

在 `runtime.toml` 的基础设施中声明 `claude_bin`，并为每项选用 Claude 的功能分别填写 backend、model 和推理选项。字段见 [显式配置](configuration.md)。适配器依赖 Claude Code 2.1.296+ 所用的认证状态及结构化协议；这不是对所有后续 CLI 版本的兼容承诺。effort 由适配器及上游模型校验，不隐式降级。显式禁用 thinking、`max_output_tokens` 和应用显式 `cache_key` 不受支持。

Snapshot 判定调用新建物理会话，History 在原生前缀兼容时可复用。配置/分支/历史改变或失败时由权威输入重建。普通 Snapshot 不进行经济轮换；可复用历史会话的硬阈值由 `infrastructure.claude_rotation_input_limit` 显式设置；示例为 128000。阈值不会截断完整历史，也不保证冷启动输入能装入上游上下文。

### Antigravity

先使用 `agy` 完成本机登录。在 `runtime.toml` 声明 `antigravity_bin` 及各功能的模型/effort；不作模型替换。子进程移除 `GEMINI_API_KEY` 和 `OPENAI_API_KEY`，避免其他 HTTP 后端的 key 改变认证来源。

Agent 使用 `excludeDefaultComponents`，独立临时工作目录，关闭 slash commands，仅允许 `finish` 作为结构化返回协议。不会修改用户全局配置；上游环境包装、账号策略及 hooks 仍可能存在，不能据此声称完全等同于裸 API。启动工具列表不是实际权限的可靠证明；运行中的非 finish 工具或 subagent 事件按失败处理。

完整历史超过适配器的内联字节阈值时，冷启动使用 Agent 参考数据承载历史；后续保持增量同步。同步增量超限则冷启动重建，当前请求自身超限则报错，不静默截断。实际阈值与消息构造以实现为准。

### 期限与计量

CLI 生成 turn 期限 120 秒，完整调用 180 秒，清理最多 5 秒；Codex RPC 30 秒，成功正文后最多额外等待 usage 2 秒。收到其他事件不能无限延长期限。缺少计量明细不伪造精确数字。

Claude 计入当次 `result.usage`，不重复计入跨会话累计 `modelUsage`；物理上下文轮换计数与整次计费量分开。Antigravity 按 step 去重计量，恢复时不把旧累计值再次落库。缓存命中不保证延迟下降；还需看总输入及实际发送量。

Codex/Antigravity 的经济轮换是依据配置的缓存价格比、干净输入估计与增长量计算的输入成本近似，硬输入阈值优先。不是订阅额度或完整费用公式；不包含输出成本及延迟，也不执行自动历史压缩。算法及持久状态见 [inference.rs](../src/inference/mod.rs) 和 [sessions.rs](../src/inference/sessions.rs)。

## HTTP 后端

[http.rs](../src/inference/backends/http.rs) 提供 Gemini、OpenAI、OpenRouter 和 DeepSeek（OpenAI 兼容协议）适配；CLI 允许哪些角色选择它们由参数类型定义。凭据环境变量名及 base URL 在 `runtime.toml` 的基础设施中显式声明，OpenRouter provider 在各功能的调用配置中分别给出。OpenRouter 固定所选 provider，不自动回退到另一 provider。

连接期限 10 秒；Gemini、OpenAI 和 OpenRouter 完整请求 120 秒，DeepSeek 为 300 秒，均包括读取正文。超时不自动重试；其他可重试错误有有限次数和退避上限。每次请求的显式选项覆盖已配置默认；不支持的选项在发送前明确失败。缓存句柄与原生响应属于通用 inference 数据，不泄漏为业务角色专用接口。

## 验证

离线测试：[claude_code](../tests/claude_code.rs)、[antigravity](../tests/antigravity.rs)、[codex_app_server](../tests/codex_app_server.rs)、[backend_sessions](../tests/backend_sessions.rs)、[openrouter](../tests/openrouter.rs)。fake CLI 只模拟协议，不证明真实上游版本的能力。

真实兼容性、延迟、缓存及 token 对照通过 [工具](../tools/README.md) 显式运行，原始输出放在 worklog；不要把一次测量写成通用保证。

### 缺失会话诊断

CLI 的缺失会话适配保留在各自后端。Claude 的 `result` 事件可使用通用 `error_during_execution`，具体缺失原因仍在 `errors` 和 stderr；仅凭这个 subtype 不能授权重建。适配匹配 `No conversation found with session ID: <请求的 ID>`，不将其他模型或工具的 “not found” 当成会话丢失。Antigravity 可警告请求的会话不存在后输出另一个会话的 init；适配仍拒绝 ID 不匹配，且只在尚未发送本次输入时将明确缺失诊断转换为恢复类型。支持的文本形状及其反例由后端内的分类测试维护，恢复一次及不重放已接受输入由 `tests/backend_sessions.rs` 验证。

本机空 stdin 的缺失会话检查确认了上述两种协议形状，没有发送模型输入；这是适配依据，不保证其他 CLI 版本的错误文字稳定。没有特定缺失诊断的错误继续按失败处理，不扩大恢复条件。

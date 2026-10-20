# 模型后端

后端实现位于 [inference/backends/](../src/inference/backends/)。本页描述 NEKOS 的适配行为；具体模型是否可用、平台约束和上游 CLI 变化需在使用时验证，不以过去一次实验的结果作为兼容保证。

## 统一契约

部件向 `StructuredClient` 提交指令、输入、schema、选项及可选逻辑上下文，解释返回值。后端负责 provider 协议、usage、metrics、可选原生内容和会话能力，不根据 Writer 或审校名称分派业务 schema。

[通用 inference](../src/inference/mod.rs) 依 backend 策略管理物理会话与缓存，持久化配置身份及 clean、pending、in-flight、stale 等状态。固定逻辑历史/快照由部件选择，后端不能扩大其事实权限；原生会话物理上保留消息不意味着旧候选仍有效。

配置、上下文或原生历史不兼容时重建。失败或取消不能继续复用半截输出。只有明确确认会话不存在且尚未接受输入时才允许重建一次；模型接受输入后的不明确失败不自动重放。不同 lane 独立隔离，失败清理不能重启其他活跃 lane。

## CLI 后端

| 后端 | 实现 | NEKOS 的协议与隔离 |
| --- | --- | --- |
| Claude Code | [claude_code.rs](../src/inference/backends/claude_code.rs) | stream-json、system prompt 文件及 JSON schema；空工具和严格 MCP；仅接受 `StructuredOutput` 结构化返回 |
| Antigravity | [antigravity.rs](../src/inference/backends/antigravity.rs) | stream-json、自定义精简 Agent 和 JSON schema；仅保留结构化返回的 `finish`，禁用业务工具、subagent、继承 MCP 及命令执行 |
| Codex app-server | [codex_app_server.rs](../src/inference/backends/codex_app_server.rs) | RPC thread/turn 生命周期、结构化结果和独立 lane，会话恢复与轮换 |

Claude 与 Antigravity 的共享进程协议工具位于 [cli.rs](../src/inference/backends/cli.rs)。意外工具调用、模型不匹配、缺失结构化结果或无效 JSON 明确失败，不切换模型或 backend。

### Claude Code

先在终端完成 `claude auth login`，用 `claude auth status` 检查。适配器要求本机 `claude.ai` 登录，不接受 API key、云供应商或网关认证。子进程清除认证覆盖环境变量，保留 CLI 读取登录所需的 HOME/配置路径，不复制登录 token。

设置 `NEKOS_CLAUDE_BIN` 和所选角色的 `*_BACKEND=claude-code`，同时显式给该角色设置 Claude 模型，避免沿用其他 provider 的模型默认值。参数详见 [.env.example](../.env.example) 与 [args.rs](../src/cli/args.rs)。适配器依赖 Claude Code 2.1.296+ 所用的认证状态及结构化协议；这不是对所有后续 CLI 版本的兼容承诺。effort 由适配器及上游模型校验，不隐式降级。显式禁用 thinking、`max_output_tokens` 和应用显式 `cache_key` 不受支持。

Snapshot 判定调用新建物理会话，History 在原生前缀兼容时可复用。配置/分支/历史改变或失败时由权威输入重建。普通 Snapshot 不进行经济轮换；可复用历史会话的硬阈值由 `NEKOS_CLAUDE_ROTATION_INPUT_LIMIT` 设置，默认 128000。阈值不会截断完整历史，也不保证冷启动输入能装入上游上下文。

### Antigravity

先使用 `agy` 完成本机登录。设置 `NEKOS_ANTIGRAVITY_BIN` 及各角色的模型/effort；不作模型替换。子进程移除 `GEMINI_API_KEY` 和 `OPENAI_API_KEY`，避免其他 HTTP 后端的 key 改变认证来源。

Agent 使用 `excludeDefaultComponents`，独立临时工作目录，关闭 slash commands，仅允许 `finish` 作为结构化返回协议。不会修改用户全局配置；上游环境包装、账号策略及 hooks 仍可能存在，不能据此声称完全等同于裸 API。启动工具列表不是实际权限的可靠证明；运行中的非 finish 工具或 subagent 事件按失败处理。

完整历史超过适配器的内联字节阈值时，冷启动使用 Agent 参考数据承载历史；后续保持增量同步。同步增量超限则冷启动重建，当前请求自身超限则报错，不静默截断。实际阈值与消息构造以实现为准。

### 期限与计量

CLI 生成 turn 期限 120 秒，完整调用 180 秒，清理最多 5 秒；Codex RPC 30 秒，成功正文后最多额外等待 usage 2 秒。收到其他事件不能无限延长期限。缺少计量明细不伪造精确数字。

Claude 计入当次 `result.usage`，不重复计入跨会话累计 `modelUsage`；物理上下文轮换计数与整次计费量分开。Antigravity 按 step 去重计量，恢复时不把旧累计值再次落库。缓存命中不保证延迟下降；还需看总输入及实际发送量。

Codex/Antigravity 的经济轮换是依据配置的缓存价格比、干净输入估计与增长量计算的输入成本近似，硬输入阈值优先。不是订阅额度或完整费用公式；不包含输出成本及延迟，也不执行自动历史压缩。算法及持久状态见 [inference.rs](../src/inference/mod.rs) 和 [sessions.rs](../src/inference/sessions.rs)。

## HTTP 后端

[http.rs](../src/inference/backends/http.rs) 提供 Gemini、OpenAI、OpenRouter 和 DeepSeek（OpenAI 兼容协议）适配；CLI 允许哪些角色选择它们由参数类型定义。API key、base URL、OpenRouter provider 设置见 [.env.example](../.env.example) 与 [args.rs](../src/cli/args.rs)（含 `DEEPSEEK_API_KEY` 和 `NEKOS_DEEPSEEK_API_BASE`）。OpenRouter 固定所选 provider，不自动回退到另一 provider。

连接期限 10 秒；Gemini、OpenAI 和 OpenRouter 完整请求 120 秒，DeepSeek 为 300 秒，均包括读取正文。超时不自动重试；其他可重试错误有有限次数和退避上限。每次请求的显式选项覆盖已配置默认；不支持的选项在发送前明确失败。缓存句柄与原生响应属于通用 inference 数据，不泄漏为业务角色专用接口。

## 验证

离线测试：[claude_code](../tests/claude_code.rs)、[antigravity](../tests/antigravity.rs)、[codex_app_server](../tests/codex_app_server.rs)、[backend_sessions](../tests/backend_sessions.rs)、[openrouter](../tests/openrouter.rs)。fake CLI 只模拟协议，不证明真实上游版本的能力。

真实兼容性、延迟、缓存及 token 对照通过 [工具](../tools/README.md) 显式运行，原始输出放在 worklog；不要把一次测量写成通用保证。

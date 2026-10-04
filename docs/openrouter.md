# OpenRouter

Writer 和 v11 Planner 可以分别选择 OpenRouter 后端。当前 Writer、Planner 和 Event Designer 默认使用 Antigravity；Corrector 默认使用 Codex app-server 的 `gpt-6.1-sol`。新增事件、伏笔与回收创作由独立 Event Designer 处理，默认不需要 API key；仅显式选择 NEKOS_EVENT_DESIGNER_BACKEND=gemini 时需提供 GEMINI_API_KEY。

```dotenv
OPENROUTER_API_KEY=...
NEKOS_WRITER_BACKEND=openrouter
NEKOS_WRITER_MODEL=deepseek/deepseek-v4.1-flash
NEKOS_WRITER_REASONING_EFFORT=none
NEKOS_PLANNER_BACKEND=openrouter
NEKOS_PLANNER_MODEL=deepseek/deepseek-v4.1-flash
NEKOS_PLANNER_REASONING_EFFORT=none
NEKOS_OPENROUTER_PROVIDER=io-net
```

默认地址为 `https://openrouter.ai/api/v1`，可通过 `NEKOS_OPENROUTER_API_BASE` 覆盖。请求固定到配置的 provider，禁用 provider fallback，并要求支持所用请求参数。Writer 可用 `NEKOS_WRITER_OPENROUTER_PROVIDER` 单独覆盖 provider，不影响 Planner。

Writer 使用严格 JSON Schema 输出。Planner 的业务 schema 由 `BackgroundPlanner` 提供，通过通用 `StructuredClient` 发送；Chat Completions 使用 JSON mode，并将完整 schema 写入输出契约。返回值经过本地 schema 和业务校验。

OpenRouter Writer 发送 inline 完整上下文，不创建 Gemini 显式缓存。`anthropic/*` Writer 会发送顶层 `cache_control: {"type":"ephemeral"}`；cached tokens 和 cache write tokens 记录到 usage。

HTTP 客户端超时为 120 秒。OpenRouter 请求超时后不自动重试，以避免重复提交仍在上游运行的请求。其他可重试错误受 `NEKOS_MAX_ATTEMPTS` 限制。

切换回 Gemini 时设置 `NEKOS_WRITER_BACKEND=gemini`、`NEKOS_WRITER_MODEL` 和 `GEMINI_API_KEY`。Planner 的选择独立，使用 `NEKOS_PLANNER_*`。Corrector 当前支持 OpenAI、Codex app-server 和 Antigravity。完整调用边界与配置迁移见 [runtime-architecture.md](runtime-architecture.md)。

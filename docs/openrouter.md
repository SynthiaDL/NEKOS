# OpenRouter / io.net

Writer 和 Director 默认通过 OpenRouter 调用 `deepseek/deepseek-v4.1-flash`，并将请求固定到 io.net：

```dotenv
OPENROUTER_API_KEY=...
NEKOS_WRITER_BACKEND=openrouter
NEKOS_WRITER_MODEL=deepseek/deepseek-v4.1-flash
NEKOS_WRITER_REASONING_EFFORT=none
NEKOS_DIRECTOR_BACKEND=openrouter
NEKOS_DIRECTOR_MODEL=deepseek/deepseek-v4.1-flash
NEKOS_DIRECTOR_REASONING_EFFORT=none
NEKOS_ACTIVITY_PLANNER_BACKEND=gemini
NEKOS_ACTIVITY_PLANNER_MODEL=gemini-3.8-flash
NEKOS_ACTIVITY_PLANNER_THINKING_ENABLED=false
NEKOS_OPENROUTER_PROVIDER=io-net
```

默认 API 地址为 `https://openrouter.ai/api/v1`，可通过
`NEKOS_OPENROUTER_API_BASE` 覆盖。程序发送 `provider.only=["io-net"]`、
`allow_fallbacks=false` 和 `require_parameters=true`；io.net 不可用或不支持请求参数时，
本轮会明确失败，不会静默切换到其他提供商。

Writer 可通过 `NEKOS_WRITER_OPENROUTER_PROVIDER` 单独覆盖 provider，而不影响 Director。
例如临时用 Claude Opus 4.6 测试 Writer 风格：

```dotenv
NEKOS_WRITER_MODEL=anthropic/claude-opus-4.6
NEKOS_WRITER_OPENROUTER_PROVIDER=anthropic
```

Writer 使用 OpenRouter 原生 `json_schema` structured output，并设置 `strict=true`；本地
反序列化和业务校验仍作为第二层保护。`require_parameters=true` 会拒绝不支持该参数的
provider，而不会静默降级为非结构化输出。

OpenRouter Writer 使用 inline 完整上下文。应用不会调用 Gemini 的显式缓存 API。
使用 `anthropic/*` Writer 模型时，请求会携带顶层
`cache_control: {"type":"ephemeral"}`，由 OpenRouter/Anthropic 自动维护随对话增长的
prompt cache；其他模型不会收到这个 Anthropic 专用参数。上游返回的 cached tokens 和
cache write tokens 都会记录到 usage 与 Writer 完成日志。

Activity Planner 可以独立于 Director 选择后端；推荐使用 Gemini，以保留复杂状态机
约束的稳定性。OpenRouter 请求预算为 Director 8K、Writer 16K tokens；请求在
2 分钟客户端超时后不会自动重试，以避免仍在上游运行的请求被重复提交。

## 切回 Gemini

```dotenv
GEMINI_API_KEY=...
NEKOS_WRITER_BACKEND=gemini
NEKOS_WRITER_MODEL=gemini-3.8-flash
NEKOS_DIRECTOR_BACKEND=gemini
NEKOS_DIRECTOR_MODEL=gemini-3.8-flash
```

API key 只按实际选择的后端校验。Corrector 的后端、模型和 API key 配置不受此次接入影响。

# Claude Code 后端

`claude-code` 是可选的本机 CLI 后端；Writer、Corrector、Planner、Drama Assessment、Background Planner 和 Event Designer 均可独立选择。Rust 直接管理常驻 `claude -p` 子进程，不需要 Python/Node.js SDK 桥接。现有默认后端不变。

## 登录和配置

安装 Claude Code **2.1.296 或更新版本**，先在终端执行 `claude auth login`，再用 `claude auth status` 确认 `authMethod` 为 `claude.ai`。后端启动时检查本机登录身份；本版不支持 API key、云供应商或网关认证。NEKOS 不读取、复制或修改登录 token。

切换某个角色时，必须同时显式设置该角色的 Claude 模型；CLI 参数或环境变量均可。原有 Gemini/GPT 默认模型不会被自动替换。

```dotenv
NEKOS_CLAUDE_BIN=claude
NEKOS_CLAUDE_ROTATION_INPUT_LIMIT=128000
NEKOS_WRITER_BACKEND=claude-code
NEKOS_WRITER_MODEL=sonnet
NEKOS_WRITER_REASONING_EFFORT=low
NEKOS_CORRECTOR_BACKEND=claude-code
NEKOS_CORRECTOR_MODEL=sonnet
NEKOS_CORRECTOR_REASONING_EFFORT=medium
NEKOS_PLANNER_BACKEND=claude-code
NEKOS_PLANNER_MODEL=sonnet
NEKOS_PLANNER_REASONING_EFFORT=medium
NEKOS_BACKGROUND_PLANNER_BACKEND=claude-code
NEKOS_BACKGROUND_PLANNER_MODEL=sonnet
NEKOS_BACKGROUND_PLANNER_REASONING_EFFORT=medium
NEKOS_DRAMA_ASSESSMENT_BACKEND=claude-code
NEKOS_DRAMA_ASSESSMENT_MODEL=sonnet
NEKOS_DRAMA_ASSESSMENT_REASONING_EFFORT=medium
NEKOS_EVENT_DESIGNER_BACKEND=claude-code
NEKOS_EVENT_DESIGNER_MODEL=sonnet
NEKOS_EVENT_DESIGNER_REASONING_EFFORT=low
```

也支持 `--claude-bin`、`--claude-rotation-input-limit` 和原有各角色 CLI 参数。effort 接受 `low`、`medium`、`high`、`xhigh`、`max`，具体模型是否支持由 CLI 判断；不会自动降级。省略 `*_THINKING_ENABLED` 使用后端默认；显式 `false`、`max_output_tokens` 和应用管理的 `cache_key` 不受支持并在调用前失败。Writer 的显式 `thinking_enabled=false` 也会失败；使用 `true` 表示允许后端按 Claude effort 执行。组件不接触显式缓存句柄。

## 传输和隔离

调用使用 `--input-format stream-json --output-format stream-json --verbose`。独立系统指令文件通过 `--system-prompt-file` 加载；历史和本轮输入经 stdin 传入，中文长历史不会被适配层截断。JSON Schema 通过 `--json-schema` 提供。

`--safe-mode`、空 `--setting-sources`、空 `--tools`、空且严格的 MCP 配置、`--no-chrome` 和 `--disable-slash-commands` 隔离个人/项目定制和业务工具。**不使用 `--bare`**，因为它会跳过本机 OAuth。管理员策略仍由 CLI 执行；如果策略使认证来源改变或启用了额外工具，后端拒绝继续。

子进程清除 `ANTHROPIC_*`、`CLAUDE_CODE_USE_*`、`CLAUDE_CODE_OAUTH_*` 等认证覆盖变量，并保留 HOME 和 CLAUDE_CONFIG_DIR，让 CLI 自行读取已有本机登录。初始化工具列表及 assistant 工具调用只能出现 `StructuredOutput`。这个内部工具是结构化结果返回通道，不是 workspace 操作。

每轮核对 session ID 和初始化模型，只接收成功 result 的 `structured_output`，再经 Rust schema 校验及类型转换；不把普通 assistant 文本当作业务 JSON。不兼容的 CLI 参数、认证、模型或协议明确失败，不切换其他后端。

## 会话和失败恢复

普通判定和 Corrector 每次新建物理 session/进程，调用结束即关闭。它们可命中远端跨 session 前缀缓存，但不会累加旧请求。固定背景与目录以有标签的 system 参考数据块承载；组件选好的历史和本轮动态输入随后传递，后端不能扩大历史窗口。

Writer 通过通用 `inference::Runtime` 按实际业务 session、lane、上下文版本、模型及指令/schema 指纹隔离。只有完整权威历史与已承载历史的原生前缀一致时才续用。回撤、分支、指令/schema 变化、失败或取消会重建。提交后的用户记录与签名规范化可能使前缀变化；此时从完整已提交历史重建。同次修订保留必要的 provider 原生字段。

通用 `backend_conversations` 表持久化 Writer 的初始化、in-flight、pending、clean 和 stale 状态。业务层通知提交/失败/取消；后端不查询剧情判断审校有效性，不发送 tombstone 冒充删除历史。旧 Corrector 记录仅留作诊断，迁移后不会恢复旧句柄。不同 lane 可并行；新建会话的判定和审校不受原生会话复用锁限制。异常或取消会销毁对应进程，避免复用消费到一半的输出流。按作用域建立稳定工作目录以支持进程重启后的恢复；仅当 CLI 证明尚未初始化且会话不存在时，从同一权威上下文重建一次。模型已接受输入后的失败不重放。

生成期限 120 秒，完整调用期限 180 秒（包括锁等待），清理最多 5 秒。未通过的正文和 gameplay 状态不提交。

## 计量和轮换

`result.usage` 是当次请求总量；`modelUsage` 跨会话累计，不重复计入。输入包含普通输入、缓存读取和缓存写入；总 tokens 为输入加输出。隐藏推理和可见输出仅在 CLI 提供 thinking 明细时填写，缺失不推算。结构化修正产生的内部模型请求包含在当次 usage 中。

兼容 Writer 会话的物理上下文大小使用最后一次内部模型请求的实际输入计数（可用时来自 `usage.iterations`），与费用总量分开。硬轮换阈值默认 128000，可用 `NEKOS_CLAUDE_ROTATION_INPUT_LIMIT` 调整。普通判定和审校每次新建，不执行经济轮换；Codex 的经济系数由其独立配置。阈值不保证完整冷启动历史能装入模型上下文，超长权威历史仍可能被 CLI 拒绝，后端不会截断。

## 验证和诊断

离线测试：`cargo test --test claude_code --test backend_sessions --test inference`。覆盖新建/复用策略、作用域隔离、失败与取消、轮换、全历史和原生字段、独立计量、迁移以及显式缓存等价性。

真实连续上下文回放使用 `planner_latency_probe --backend claude-code --model claude-opus-5-5 --effort medium --continuous`，保存每轮完整输入、校验结果、用量和日志。该回放不修改游戏数据库，不会自动切换生产模型；控制追加的已提交文本仅用于速度/缓存测试，不是完整生产调度回放。

找不到 binary 时检查 `NEKOS_CLAUDE_BIN`；认证失败运行 `claude auth status` / `claude auth login`；未知参数请更新 CLI。出现无效 JSON、缺失 structured_output 或意外工具时，当前调用失败并弃用 worker，可从 NEKOS 权威状态重新发起请求。

官方参考：[CLI 参数](https://code.claude.com/docs/en/cli-reference)、[认证](https://code.claude.com/docs/en/authentication)、[结构化输出](https://code.claude.com/docs/en/agent-sdk/structured-outputs)。

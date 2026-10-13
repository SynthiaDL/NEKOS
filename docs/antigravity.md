# Antigravity CLI 后端

Writer、Corrector、Planner 和 Event Designer 均支持 `antigravity`；Writer／Event Designer 默认使用 Antigravity Flash Low，Drama 的 interaction、persona 和 events 判定默认使用 Codex app-server 的 `gpt-6.1-sol`（medium），分别通过 `NEKOS_PLANNER_*` 与 `NEKOS_DRAMA_ASSESSMENT_*` 配置，后台行动默认使用 Codex app-server 的 `gpt-6.1-sol`（medium），通过 `NEKOS_BACKGROUND_PLANNER_*` 独立配置，Corrector 默认使用 Codex app-server 的 `gpt-6.1-sol`（medium）。Antigravity 使用本机 `agy` 的已缓存登录身份，不需要 Python SDK 或 API key；子进程移除 `GEMINI_API_KEY` 和 `OPENAI_API_KEY`，避免项目 `.env` 中其他后端的 key 改变认证来源。用户全局配置和登录文件不作修改。原 API 和 Codex 后端仍可显式选择。

## 配置

首先在终端运行 `agy` 完成登录，通过 `agy models` 获取当前账号可用的模型 slug。最低实测版本为 **1.2.16**；更早版本未验证，后端依赖 stream-json stdin、自定义 Markdown Agent、`--json-schema` 及 conversation 恢复协议。

下面是显式将所有角色切至 Antigravity 的可选配置（Corrector 默认仍为 Codex app-server）。后台与 Drama 判定使用独立客户端；新增事件、伏笔与回收创作由独立 Event Designer 处理，通过 NEKOS_EVENT_DESIGNER_BACKEND 选择 antigravity 或 gemini，不跟随 Writer 后端。

```dotenv
NEKOS_ANTIGRAVITY_BIN=agy
NEKOS_WRITER_BACKEND=antigravity
NEKOS_WRITER_MODEL=gemini-3.8-flash-low
NEKOS_WRITER_REASONING_EFFORT=low
NEKOS_CORRECTOR_BACKEND=antigravity
NEKOS_CORRECTOR_MODEL=gemini-3.8-flash-medium
NEKOS_CORRECTOR_REASONING_EFFORT=medium
NEKOS_PLANNER_BACKEND=antigravity
NEKOS_BACKGROUND_PLANNER_BACKEND=antigravity
NEKOS_BACKGROUND_PLANNER_MODEL=gemini-3.8-flash-medium
NEKOS_BACKGROUND_PLANNER_REASONING_EFFORT=medium
NEKOS_PLANNER_MODEL=gemini-3.8-flash-medium
NEKOS_PLANNER_REASONING_EFFORT=medium
NEKOS_DRAMA_ASSESSMENT_BACKEND=antigravity
NEKOS_DRAMA_ASSESSMENT_MODEL=gemini-3.8-flash-medium
NEKOS_DRAMA_ASSESSMENT_REASONING_EFFORT=medium
NEKOS_EVENT_DESIGNER_BACKEND=antigravity
NEKOS_EVENT_DESIGNER_MODEL=gemini-3.8-flash-low
NEKOS_EVENT_DESIGNER_REASONING_EFFORT=low
```

也支持对应的 CLI 参数，如 `--writer-backend antigravity --writer-model gemini-3.8-flash-low --writer-reasoning-effort low` 和 `--antigravity-bin /absolute/path/to/agy`。model 必须明确给出；effort 接受 `low`、`medium`、`high`、`xhigh`、`max`，是否支持某个组合最终由 CLI 决定。`none` 不作隐式转换。应使用相匹配的模型 effort slug；启动事件的模型不匹配就失败，不作模型替换。现有 Gemini 专用 thinking 开关不会覆盖 Antigravity 的模型/effort 配置。

## Prompt 和工具边界

进程启动时在 NEKOS 管理的临时工作目录生成 `.agents/agents/nekos-inference.md`，正文为当前角色的应用指令。Agent 设置 `excludeDefaultComponents: true`、`tools: [finish]`、`inheritMcp: false`、`subagent: false`、空 skills/plugins/MCP 列表和 `commandExecutionPolicy: "off"`；请求使用 `--disable-slash-commands`。

**finish 是 CLI 的结构化返回协议。** 实测 `tools: []` 能限制文件读取并直接生成文本 JSON，但与 `--json-schema` 组合时没有可靠的结构化返回，且观察到额外生成和 `manage_task` 调用。仅保留 finish 后能够正常返回 `structured_output`，未观察到外部工具调用。NEKOS 只解析并再次校验 `structured_output`；`response` 包含 finish 的 `toolAction`/`toolSummary` 等协议字段，不作为业务结果。

后端在角色指令末尾追加输出协议：角色 prompt 中的“不使用工具／不得调用工具”不包含作为结构化返回通道的 finish；必须按工具参数 schema 提交非空 JSON 对象，不输出空函数调用。该说明只存在于 Antigravity 适配层，其他后端的角色指令不受影响。Corrector 配置指纹随协议更新，旧会话会重建。此说明消除指令冲突，但不能保证模型不会生成格式错误的调用；CLI 报出的 `Malformed function call` 仍按失败处理，不提交游戏状态，也不在发送输入后自动重试。

**1.2.16 的 `init.tools` 是启动事件报告的工具列表，未准确反映自定义 Agent 的工具限制。** 空 tools、仅 view_file、仅 finish 三种 Agent 都报告了同样的 60 个工具；对照读取测试中只有 view_file Agent 读到了随机文件内容。因此不按该列表拒绝启动。运行时出现任何 finish 之外的工具调用或子代理事件都会终止该调用，并作失败处理。事件拒绝是异常检测，不能保证阻止一个已开始执行的上游异常工具。

CLI 从 1.2.1 起支持 `excludeDefaultComponents: true`，用于关闭默认 prompt 段落和内置工具，之后仅显式加回 finish；[官方更新记录](https://www.antigravity.google/docs/changelog) 明确说明 post-invocation hooks 仍保留。环境信息、消息包装、账号侧约束及内部运行步骤尚无完整导出和逐项计量，因此不能宣称完全移除所有平台输入。空工作目录排除了 NEKOS 仓库中的开发规则，但不等于隔离全局定制；`--disable-slash-commands` 关闭显式展开。NEKOS 不改写用户全局配置。启动时会提示这一边界。这种调用接近结构化推理接口，但不等同于裸模型 API。

初次测试（未设置 `excludeDefaultComponents`）：2026-10-04 在本机 `agy 1.2.16`、`gemini-3.8-flash-low`、`effort=low` 上测试了四个全新会话。沿用其他精简 Agent 配置，自定义正文仅为 `Return only {"ok":true}.`（24 字符），用户消息为 `Go.`（3 字符）；极小 schema 为 103 字符。CLI 日志显示 `mcp_servers`、`user_rules`、`skills` prompt section 均为空。以下均取第一轮模型生成的输入计量，包含缓存读取；本次缓存读取均为零。

| 测试 | 第一轮输入 tokens | 整次调用累计输入 tokens |
| --- | ---: | ---: |
| 空工具，无 schema | 1956 | 1956 |
| 仅 finish，极小 schema | 2170 | 2170 |
| 同配置重复测试 | 2170 | 4860 |
| 仅 finish，schema，正文另加 1000 个 ` alpha` 及说明 | 3176 | 3176 |

这说明未关闭默认组件时，极短应用请求仍有约 **2000 input tokens 的基础开销**；该结果不是进一步裁剪的下限。其中包含平台 prompt、环境信息、消息包装，以及结构化模式的 finish/schema 协议；CLI 未导出完整模型请求，无法把它们逐项拆开，也不能把 1956 或 2170 直接称为“不可删除 system prompt 的精确长度”。结构化与无结构化两组差值为 214 tokens，正文加长组增加 1006 tokens。重复测试中 CLI 自动追加一次内部输入并再次生成，第二轮输入为 2690 tokens，因此调用累计为 4860；这不是初始 prompt 变长。该结果只代表本机当前版本和配置，不构成所有模型或账号的固定上限。原始事件、日志和复现实验脚本保存在 `/tmp/nekos-agy-prompt-probe/`；临时目录可能被清理。

后续对照只增加 `excludeDefaultComponents: true`，其余模型、指令、用户消息、schema 和会话方式均保持一致：

| 配置 | 关闭前第一轮输入 tokens | 关闭后第一轮输入 tokens |
| --- | ---: | ---: |
| 空工具，无 schema | 1956 | 554 |
| 仅 finish，极小 schema | 2170 | 761 |

第一轮分别减少 1402 / 1409 tokens（约 72% / 65%）。两组均成功，结构化组仍返回正确的 `structured_output`，未出现 finish 之外的工具调用。结构化组自动补了一轮生成，第二轮输入为 1100，整次累计输入为 1861。剩余 554 / 761 包含应用输入和 CLI 协议及上下文，不代表纯 system prompt 的精确长度，也未证明是绝对下限。原始数据在 `/tmp/nekos-agy-prompt-excluded/`，复现脚本为 `/tmp/nekos-agy-prompt-probe/probe-excluded.py`。后端现已启用该开关，并更新 Corrector 配置指纹以重建旧会话。

## 会话、提交和计量

Planner、Writer 和 Event Designer 在各自 transport 内复用常驻 stream-json 进程和 conversation；相同 Agent 指令、schema 和 effort 的连续请求保持同一 PID。任一配置变化时重建进程。Planner 和 Event Designer 的每条请求按独立推理处理，只使用当前提供的权威上下文；CLI 本身仍保留历史，这种隔离依赖模型遵循指令。Event Designer 的 opening/setups/payoff 不复用 Writer 或审校线程，仍沿用准备缓存、超时和事务边界。

Writer 首轮发送完整参考历史；后续通过 `NEKOS_WRITER_HISTORY_SYNC` 指定保留的消息前缀、废弃的旧尾部及新增消息，然后发送当前输入。正常修订已由 conversation 保留初稿输入和响应，因此只发送同步标记与最新修复输入，不重发完整历史。终稿提交后，下一次生成将旧候选、修订指令替换为 NEKOS 提供的已提交回合和最终响应；历史或设定发生变化时也按实际公共前缀同步。CLI 的旧消息仍物理存在，哪些内容可作为故事上下文由最新权威同步协议限定，依赖模型遵循指令。每次成功响应之后才更新本地同步游标；失败、取消、配置变化或程序重启后从权威输入完整重建。

Writer 显式复用 conversation，不使用应用管理的显式 token cache。结构化结果日志包含 `process_id`、`conversation_id`、`conversation_reused` 和实际发送的 `sent_input_bytes`。conversation 复用不保证 `cache_read_tokens` 非零；应同时检查总输入和实际发送量，避免把重复历史带来的 cached tokens 增长当成优化。

本机 CLI 1.3.3 实测会静默截断过长的用户文本；失败 attempt `01a129f7-aed4-7bb1-957a-02b931cada73` 的实际模型输入出现 `<truncated 44856 bytes>`，修复说明位于被截掉的尾部。多个 text content 项会先合并，不能绕过截断。Writer 冷启动所需历史超过 128,000 字节安全上限时，将完整历史作为 JSON 引用参考数据放入临时 Agent 上下文，当前请求单独作为用户消息；后续仍按增量同步，不因完整历史变长而逐轮重建 Agent。如果一次历史替换增量超限，则冷启动重建完整权威上下文。当前输入加同步协议本身超限时明确报错，避免静默缺失。

Corrector 按 session/lane 复用明确的 conversation ID，同一 lane 串行、不同专项并行；同一 lane 的兼容请求复用常驻 CLI 进程和管道；不同 lane 使用独立进程，保持并行。模型和 schema 在进程内固定，配置变化或会话轮换时重建。每个 transport 以 32 个槽位为保留上限（并发活动槽位不会被驱逐，可临时超出），回收旧槽位时终止对应空闲进程。SQLite 线程记录按后端隔离；已有记录迁移为 `codex-app-server`，切换后端不会把 Codex thread ID 交给 Antigravity，或反向恢复。

终稿提交仍由 Rust 和 SQLite 决定。提交后的 canonical marker 和失败候选的 tombstone 在下一次生成请求中发送，保留全历史/滑窗 lane 的权威 turn ID 范围，不额外调用模型完成同步。同步状态在生成成功前不视为已消费。进行中的请求记录为 `in_flight`；中断或进程重启后重建干净会话，即使属于同一个 attempt。配置指纹变化及经济/硬上限轮换也从 NEKOS 的权威输入重建；轮换规则沿用 [Codex 说明](codex-thread-rotation.md)。

会话确实丢失时，仅在 **发送任何用户输入之前** 检测到 CLI 的明确 conversation-not-found 诊断后，重建并请求一次。结果不明确的错误、超时和缺少终稿均不重试，避免重复执行生成。

优先按 `step_index` 去重并累加本次 DONE step 的 usage，避免恢复会话后将累计计量再次落库。CLI 将缓存读取单列，NEKOS 的总输入计量包含该缓存部分。隐藏 thinking 计入总输出，visible output 为两者之差。缺失字段保持零并告警；若恢复会话缺少逐步用量，整次计量保持零并告警，不把历史累计用量当成本次用量。

单轮读取的绝对期限为 120 秒，完整调用（含锁等待）为 180 秒。收到并校验成功的 result 后立即返回，保留 stdin 和 stdout，不等待进程退出；因此进程收尾不会再把有效结果改判为失败。失败时终止对应子进程，终止和诊断收集各最多等待 5 秒；外部取消时通过 kill-on-drop 终止，数据库的 in-flight 状态防止复用半截历史。客户端释放时终止其保留的进程。不会为一个 lane 的错误重启其他 lane。

## 验证

```bash
cargo test --test antigravity --test codex_app_server
# 使用本机登录及额度的真实小规模验收：
cargo test --test antigravity live_writer_and_corrector_resume -- --ignored --nocapture
```

协议测试使用 fake_agy，覆盖连续多轮 PID 复用、schema 变化重建、Agent/参数、历史、schema、逐步计量去重、失败退出、禁止工具、会话恢复、候选失效、终稿同步、并行 lane、进程取消及后端切换。真实验收验证 Writer 的 finish 结构化输出和 Corrector 的 conversation 恢复。

官方参考：[headless 协议](https://www.antigravity.google/docs/cli/headless/)、[自定义 Agent](https://www.antigravity.google/docs/subagents/)、[init.tools 调查更正](https://github.com/google-antigravity/antigravity-cli/issues/958)。

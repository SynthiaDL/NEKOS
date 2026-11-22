# 进阶配置与取舍指南

NEKOS 的所有开关、模型绑定和玩法策略都显式写在根目录的 5 个配置文件中，程序**不会**在代码里偷偷补默认值，也不会在功能之间隐式继承配置：

| 文件 | 负责什么 |
| --- | --- |
| [runtime.toml](../../runtime.toml) | 数据库路径、日志级别、AI 后端连接配置、**全部 28 个功能槽位的模型分配**、返修轮数上限 |
| [planning.toml](../../planning.toml) | 剧情规划：角色名单、历史窗口、活动释放曲线、选角/搭档倾向、喜剧/伏笔/环境/愿望节奏 |
| [writing.toml](../../writing.toml) | 初稿与返修的提示词、回合提醒（台词密度等）与思考设置 |
| [review.toml](../../review.toml) | 审校项清单（连续性、人设、来源权威、自称等）、重复修正窗口、模型专属表达控制 |
| [options.toml](../../options.toml) | `:options` 建议选项的开关、条数与上下文窗口 |

> **如何查阅精确字段**：本文专注于**解释设计取舍与调参方向**；具体字段名、版本号和完整合法值直接以仓库跟踪的上述 5 份 `.toml` 文件为准。启动时 NEKOS 会在打开数据库前完成全量校验，写错字段或漏填项会直接给出精确的文件名和字段提示。

---

## 1. 选哪种 AI 后端：CLI 订阅后端 vs HTTP API 后端

[runtime.toml](../../runtime.toml) 中的 `[llm_backends.*]` 支持两类共 7 种后端：

| 维度 | CLI 后端（`antigravity` / `codex_app_server` / `claude_code`） | HTTP API 后端（`gemini` / `openai` / `openrouter` / `deepseek`） |
| --- | --- | --- |
| **计费与账号** | 走对应客户端的订阅/账号额度，适合已有订阅的重度长游玩用户 | 按 token 计费，只需一个环境变量 API Key，上手最简单 |
| **长会话缓存效率** | **极高**。特别是 `codex_app_server` 支持 `ephemeral fork` 共享基线，100k+ 长历史多路审校缓存命中率可达 97%–99.8%；`antigravity` 支持空闲期预热写作会话 | 依赖各厂商 HTTP 缓存机制；直连无状态请求更简单，但长会话多路全量审校的输入费用更高 |
| **网络与代理** | 暂不支持单独配置代理与自定义 CA | 每个后端可显式声明 `proxy = "none"` 或代理 URL，禁用环境代理隐式继承，内置根证书校验 |
| **隔离与运维** | 需独立 `profile_dir`、`work_dir`（**必须在 Git 仓库外且祖先不含个人 CLI 配置**）、显式 `execution_path` 并单独执行 `backend auth login` | 只需导出环境变量，无本地登录态维护成本 |

**几个容易踩坑的配置规则**：
- **禁用后端**：必须只写一行 `enabled = false`，**不能**保留注释以外的其他字段。
- **`allowed_exceptions`（仅 CLI 后端）**：默认推荐 `[]`。只有当你所用的 CLI 强制依赖系统密钥环（`shared-keyring`）或机器/组织级策略目录（`managed-settings`）时，才显式列入对应名称；启用 `shared-keyring` 后 `backend auth logout` 会被安全拒绝。
- **OpenRouter 供应商固定**：`openrouter` 要求每个功能槽位显式指定 `provider`，不做静默自动切换，防止模型质量悄悄漂移。

---

## 2. 如何给 28 个功能槽位选模型（质量 / 速度 / 成本平衡）

打开 [runtime.toml](../../runtime.toml) 时，你会看到从 `[draft]` 到 `[options]` 共 28 个模型槽位。你不需要逐个死记，只需按**四个能力层级**来规划预算：

| 层级 | 包含的槽位 | 对体验的影响 | 选型建议 |
| --- | --- | --- | --- |
| **1. 文笔与创意核心** | `draft`、`revision`、`planning.comedy`、`planning.reactive_comedy`、`planning.comedy_escalation`、`planning.environment_design`、`planning.wish_generation`、`planning.comedy_revision` | 直接决定正文质感、角色口吻、笑点灵气与小企划的有趣程度 | **把最好的文笔模型用在这里**。其中 `wish_generation` 在空闲期后台运行，几乎不增加你等待的体感延迟。 |
| **2. 逻辑与审校守门** | 5 项 `audits.*`、`verification`、`revision_continuity`、`repetition`、`expression_tasks.*` | 决定时间线是否合理、是否替玩家说话、是否穿帮、是否复读 | 偏好**规则遵循强、长上下文稳定**的模型（如 `codex-app-server` + `gpt-6.1-sol`）。多路审校并发执行，用支持共享长历史基线的后端性价比最高。 |
| **3. 世界状态识别** | `planning.background`、`persona`、`interaction`、`events`、`characterizations`、`relationships`、`input_constraints` | 决定系统对“谁在场、谁在忙什么、哪件事完结了”的理解准不准 | 需稳定输出结构化判断。注意其中 `persona`、`interaction`、`events`、`relationships` 会在你打字的空闲期自动预热，体感延迟很低。 |
| **4. 轻量门控与辅助** | `planning.coupling`、`reactive_gate`、`environment_gate`、`wish_gate`、`planning.setups`、`planning.payoff`、`options` | 主要是快速判断“这轮适不适合插话/出环境/收伏笔”或生成候选选项 | **最适合换快且便宜的小模型**，能明显缩短每轮主路径等待时间且对文笔影响最小。 |

### 如何把多模型收束为“单 API Key”配置

如果你只想用一个服务（例如只用 OpenAI、Gemini 或 DeepSeek）：
1. 在 `[llm_backends.*]` 中只保留该后端为 `enabled = true`，其余全部设为 `enabled = false`。
2. 把全部 28 个槽位的 `backend` 改为该后端名称（如 `"openai"` / `"gemini"` / `"deepseek"`），再按层级挑 1–2 个型号（例如第 1、2 层用主力模型，第 3、4 层用轻量快速模型）。
3. 注意 CLI 后端与 HTTP 后端的选项字段不同：
   - **CLI 后端**使用 `reasoning_effort` 与 `thinking = "backend" | "enabled"`；
   - **HTTP 后端**使用 `thinking_enabled`（布尔或按后端支持）与 `max_output_tokens`（具体可参考各后端报错提示，启动前会立刻校验）。

### 两个重要联动提醒

1. **更换 `draft` 模型与 `expression_tasks` 的关系**：[review.toml](../../review.toml) 中的 `[[expression_tasks]]`（例如默认的 `argon_expression`）带有 `writer_model = "gemini-4-argon-low"` 字段，专门用来抑制特定写手模型的口癖。如果你换了别的写手模型，该项会自动跳过或你可将其 `enabled = false`，也可以按新模型的口癖编写自己的规则集。
2. **思考强度（`reasoning_effort` / `thinking`）取舍**：调高思考等级通常能减少审校漏报和返修次数，但会直接拉长单轮等待时间与推理 token 消耗。一般建议对审校类用 `medium`，对门控和初稿用 `low`，再根据返修率微调。

---

## 3. 质量、延迟与费用的全局开关

如果你想明显**加快出字速度或降低单轮费用**，可以从下面几个杠杆按影响由小到大调整：

- **`[workflow].max_revision_rounds`**（[runtime.toml](../../runtime.toml)）：默认 `3`。
  - 降到 `1`：只允许返修一次，极大降低极端长尾耗时，适合轻量闲聊；
  - 保持 `2–3`：连续性、人设与去重质量最稳，适合长篇主线。
- **审校历史窗口 `history_window`**（[review.toml](../../review.toml)）：
  - `"full"` 能防跨几十轮的长期设定穿帮，但若不用支持共享基线的后端（如纯 HTTP API），长会话输入费用会随回合线性增长；如果预算敏感，可将非核心审校改为滑窗数字（如 `8` 或 `12`），只保留 `continuity_reality` 和 `provenance_authority` 为 `"full"`。
  - 注意：`[[audits]]` 中必须**恰好保留一项** `task = "continuity"`（它负责计算本轮经过的剧情时间）。
- **关闭单项辅助能力**（各自有显式 `enabled` 开关）：
  - `review.toml` → `[repetition].enabled`：关闭可省一次大窗口调用，但长游玩中角色互动桥段会更容易套路化；
  - `options.toml` → `enabled`：不常用 `:options` 时关闭即可（注意 `:options` 本身是按需触发的，不敲命令就不花钱）；
  - `planning.toml` → `[drama_designer]` 下的 `facet_comedy` / `reactive_comedy` / `comedy_escalation` / `environment` / `wish` / `[relationship_characterizations]`：每一项都可以独立关闭，关闭后既不调用对应模型也不占用编排耗时。
  - `drama_designer.event_designer.comedy_review_enabled`：默认 `false`（关闭前置喜剧审校，统一交由正文后的审校把关），开启会多一次额外模型调用，一般不建议开启。

---

## 4. 调节故事节奏与叙事风格（`planning.toml`）

当你想让角色**更主动 / 更安静**、**更闹腾 / 更日常**时，重点调整 [planning.toml](../../planning.toml) 中的以下几组参数：

- **角色主动找事的频率**：
  - `turn_pressure`、`minutes_per_pressure` 与 `probability_divisor` 共同决定“积攒多少回合与剧情时间后触发一次普通选角”。**减小 `probability_divisor` 或增大 `turn_pressure`** 会让角色更频繁主动发起新动向；增大 `intervention.cooldown_turns` 或减小 `max_direction_actors` 会让场面更克制、专注。
- **互动黏性（打断/放手速度）**：
  - `activity_time.ordinary_activity_release_rate`（普通 NPC 互动）与 `player_activity_release_rate`（有玩家参与的互动，默认更低以保护你正在聊的事）控制角色多快结束当前活动去干别的事。调小释放率会让一段对话/活动更持久，调大会让场面流动更快。
- **多人组合与搭档倾向**：
  - `cast_size_weights`（`single` / `pair` / `trio`）决定单人行动、两人互动、三人小团体的比例；
  - `counterpart_selection.mode` 可选等权（`uniform`）或核心搭档偏置（`core_partner_bias`，在场人多时适当提高指定搭档的互动概率，防止固定搭档在人海里永远碰不到一起）。
- **喜剧、环境与角色愿望的戏份**：
  - 喜欢轻松吐槽：调高 `facet_comedy.probability`、`reactive_comedy.probability`，或适当放宽 `comedy_escalation` 的 `soft_beats` / `hard_max_beats`；
  - 喜欢场景小插曲与奇趣事件：调整 `environment` 的 `entry_probability`、`offbeat_probability` 与 `cooldown_turns`；
  - 喜欢角色自己琢磨长线小企划：调整 `wish` 的 `target_pool_size`、`surface_cooldown_turns` 与 `probability_divisor`。
- **可复现性（`sampling_seed`）**：
  - 默认 `"branch"` 表示每条分叉线各自有稳定的随机流（适合正常游玩）；做对比测试想复现完全相同的抽签结果时，可改为固定整数种子。

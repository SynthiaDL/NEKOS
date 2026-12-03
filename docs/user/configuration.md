# 进阶配置与取舍指南

NEKOS 的所有开关、模型绑定和玩法策略都显式写在根目录的 5 个配置文件中，程序**不会**在代码里偷偷补默认值，也不会在功能之间隐式继承配置：

| 文件 | 负责什么 |
| --- | --- |
| [runtime.toml](../../runtime.toml) | 数据库路径、日志级别、AI 后端连接配置、**各功能槽位的模型分配**、返修轮数上限 |
| [planning.toml](../../planning.toml) | 剧情规划：角色名单、历史策略、活动释放曲线、选角/搭档倾向、喜剧/伏笔/环境/愿望节奏 |
| [writing.toml](../../writing.toml) | 初稿与返修的历史策略、提示词、回合提醒（台词密度等）与思考设置 |
| [review.toml](../../review.toml) | 审校项清单（连续性、人设、来源权威、自称等）、历史与前缀共享策略、重复修正窗口、模型专属表达控制 |
| [options.toml](../../options.toml) | `:options` 建议选项的开关、条数与历史策略 |

> **如何查阅精确字段**：本文专注于**解释设计取舍与调参方向**；具体字段名、版本号和完整合法值直接以仓库跟踪的上述 5 份 `.toml` 文件为准。启动时 NEKOS 会在打开数据库前完成全量校验，写错字段或漏填项会直接给出精确的文件名和字段提示。

---

## 1. 受支持的 AI 后端选型

[runtime.toml](../../runtime.toml) 中的 `[llm_backends.*]` 支持三个本地 CLI 后端：

| 维度 | `antigravity`（`agy`） | `codex_app_server`（`codex`） | `claude_code`（`claude`） |
| --- | --- | --- | --- |
| **适用定位** | 适合主力写作与创意生成，以及轻量门控与背景识别 | 适合多路并发审校、连续性守门与共享长历史基线的任务 | 适合替代写作或审校槽位的单会话增量调用 |
| **长会话缓存机制** | 单会话增量追加（`single_session_only`），支持空闲期预热写作初稿历史，长历史按固定分代将不可变冷前缀落盘到代理提示并单轮同步活尾部，兼容跨平台输入上限并保留跨会话前缀缓存 | 跨调用共享前缀基线 + 瞬态 fork 扇出（`explicit_cross_session`），多路审校并发复用同一段已同步历史；私有线性快照直接单线程增量追加 | 单会话增量追加（`single_session_only`），支持空闲期预热写作初稿历史 |
| **认证子命令** | 支持 `backend auth antigravity login`（当前暂无独立 `status` / `logout`） | 支持 `login` / `status` / `logout` | 支持 `login` / `status` / `logout` |

**几个容易踩坑的配置规则**：
- **禁用后端**：必须只写一行 `enabled = false`，**不能**保留注释以外的其他字段。
- **独立目录与隔离约束**：每个启用的后端都需显式配置 `profile_dir`、`work_dir` 与 `execution_path`。其中 `work_dir` **必须在 Git/VCS 仓库外且祖先不含对应后端会读取的特殊配置标记**，且与同后端 `profile_dir` 互不重叠；不同后端的 `profile_dir` 亦不可重叠（推荐放在用户独占目录如 `~/.local/state/nekos/work/<后端>` 而非 `/tmp`）。各后端暂不支持单独配置代理与自定义 CA。
- **`allowed_exceptions`**：默认推荐 `[]`。只有当你所用的 CLI 强制依赖系统密钥环（`shared-keyring`）或机器/组织级策略目录（`managed-settings`）时，才显式列入对应名称；启用 `shared-keyring` 后 `backend auth logout` 会被安全拒绝。
- **模型上下文窗口与告警/拦截线**：每个启用的后端都必须在 [runtime.toml](../../runtime.toml) 中显式填写告警比例、错误拦截比例以及所有启用槽位所用模型的上下文窗口大小（程序不会内置猜测值）。单步输入接近告警线时会在回合结束后提醒并继续运行；达到错误线或被模型拒绝时会立即中止本轮而不提交半成品，便于及时调低历史压缩上限（`compaction_limit`）或调整历史策略。后端未返回单步用量时，调试视图保留最近一次有效观测。

---

## 2. 如何给各功能槽位选模型（质量 / 速度 / 成本平衡）

打开 [runtime.toml](../../runtime.toml) 时，你会看到从 `[draft]` 到 `[options]` 的全部功能槽位（其中 `audits.*` 与 `expression_tasks.*` 随 [review.toml](../../review.toml) 增减）。你不需要逐个死记，只需按**四个能力层级**来规划预算：

| 层级 | 包含的槽位 | 对体验的影响 | 选型建议 |
| --- | --- | --- | --- |
| **1. 文笔与创意核心** | `draft`、`revision`、`planning.comedy`、`planning.comedy_revision` | 直接决定正文质感、角色口吻与多候选喜剧灵气 | **把最好的文笔模型用在这里**。`comedy_revision` 仅在开启前置喜剧审校时生效。 |
| **2. 逻辑与审校守门** | 各项 `audits.*`、`verification`、`revision_continuity`、`repetition`、`expression_tasks.*`、`planning.comedy_review`（默认关闭） | 决定时间线是否合理、是否替玩家说话、是否穿帮、是否复读 | 偏好**规则遵循强、长上下文稳定**的模型（如 `codex-app-server` + `gpt-6.2-sol`）。多路审校并发执行，用支持共享长历史基线的后端性价比最高。 |
| **3. 世界状态识别** | `planning.background`、`persona`、`interaction`、`events`、`characterizations`、`relationships`、`input_constraints` | 决定系统对“谁在场、谁在忙什么、哪件事完结了”的理解准不准 | 需稳定输出结构化判断。其中 `persona`、`interaction`、`events`、`relationships` 会在你打字时提前运行。如果本轮采用的识别任务失败，界面会报告该错误，可以输入 `:retry` 重试。 |
| **4. 轻量门控与辅助** | `planning.coupling`、`reactive_gate`、`environment_gate`、`wish_gate`、`planning.reactive_comedy`、`planning.comedy_escalation`、`planning.environment_design`、`planning.wish_generation`、`planning.setups`、`planning.payoff`、`options` | 主要是快速判断“这轮适不适合插话/出环境/收伏笔”、生成反应式吐槽/连续笑点推进、客观现场环境与人物小愿望、后台扫描新伏笔或生成候选选项 | **最适合换快且便宜的小模型**；其中 `planning.setups` 与 `planning.wish_generation` 在回合提交后的空闲期异步运行，其余门控与结构化辅助任务改用小模型能明显缩短体感延迟且对文笔影响最小。 |

### 如何把多后端收束为“单一 CLI 后端”配置

如果你只想使用其中一个 CLI（例如只启用 `codex_app_server`、`antigravity` 或 `claude_code`）：
1. 在 `[llm_backends.*]` 中只保留目标后端为 `enabled = true`（补全该后端的 `bin`、超时、`model_context_windows` 与 `environment`），其余后端全部改为仅保留一行 `enabled = false`。
2. 把各启用功能槽位的 `backend` 改为对应名称（`"antigravity"` / `"codex-app-server"` / `"claude-code"`），并按上表层级挑选合适模型，全部槽位统一显式填写 `reasoning_effort` 与 `thinking = "backend" | "enabled"`（若漏写或填写不支持的字段，启动前会立即报错定位）。
3. 确保该后端的 `model_context_windows` 覆盖了所有启用槽位用到的模型名；若更换了 `[draft].model`，请按下方提醒同步处理 `review.toml` 中的 `[[expression_tasks]]`。

### 两个重要联动提醒

1. **更换 `draft` 模型与 `expression_tasks` 的关系**：[review.toml](../../review.toml) 中声明的每一条 `[[expression_tasks]]`（例如默认的 `argon_expression`）都带有 `writer_model` 字段，**启动时会无条件校验其与 `[draft].model` 严格一致（即使设为 `enabled = false` 也会校验）**。如果你换了别的写手模型，必须同步修改 `writer_model`（并按需设为 `enabled = false`），或同时从 [review.toml](../../review.toml) 与 [runtime.toml](../../runtime.toml) 中移除该表达任务；也可以按新模型的口癖编写自己的规则集。
2. **思考强度（`reasoning_effort` / `thinking`）取舍**：调高思考等级通常能减少审校漏报和返修次数，但会直接拉长单轮等待时间与推理 token 消耗。一般建议对审校类用 `medium`，对门控和初稿用 `low`，再根据返修率微调。

---

## 3. 质量、延迟与费用的全局开关

如果你想明显**加快出字速度或降低单轮费用**，可以从下面几个杠杆按影响由小到大调整：

- **`[workflow].max_revision_rounds`**（[runtime.toml](../../runtime.toml)）：默认 `3`。
  - 降到 `1`：只允许返修一次，极大降低极端长尾耗时，适合轻量闲聊；
  - 保持 `2–3`：连续性、人设与去重质量最稳，适合长篇主线。
- **各功能的历史策略 `history` 与前缀共享 `prefix_scope`**（位于 [planning.toml](../../planning.toml)、[writing.toml](../../writing.toml)、[review.toml](../../review.toml) 与 [options.toml](../../options.toml)）：
  - 为了在长游玩中尽量保持缓存前缀稳定，NEKOS 不再使用每轮裁掉最早一轮的滑窗，而是对每个功能显式配置 `history`，支持两种写法：
    - `history = "full"`：永不压缩，始终保留从开局起的全部已提交历史。能防跨几十轮的长期设定穿帮与在场/时间线漂移，适合初稿、返修、建议选项、背景更新以及 `continuity_reality` / `provenance_authority` 等核心审校。
    - `history = { compaction_limit = 50000, retain_turns = 8 }`：平时持续只增追加以最大化前缀缓存命中；当单步输入接近/达到 `compaction_limit`（token 数）或长时间空闲导致缓存可能过期时，自动一次性压缩并仅保留最近 `retain_turns` 轮，再继续增量增长。预算或额度敏感时，可将非核心审校或 `[planner.background]` 从 `"full"` 改为带 `compaction_limit` / `retain_turns` 的压缩策略，只保留 `continuity_reality` 和 `provenance_authority` 为 `"full"`。
  - **前缀共享分组 `prefix_scope`**（[review.toml](../../review.toml) 的审校/终验/返修连续性，以及 [planning.toml](../../planning.toml) 的 `[planner.background]`）：填具名分组（如 `"review_full"`、`"background_full"`）时，支持跨调用共享前缀的后端（`codex_app_server`）会自动合并准备并复用同一份历史前缀；填 `"none"` 则保持该任务独立压缩与缓存（例如默认使用短上下文独立压缩的 `self_reference` 与 `stable_character`）。
  - **启动期自动校验规则**：
    - 相同非 `"none"` `prefix_scope` 下的所有任务**必须配置完全一致的 `history` 策略**；若想把原先位于 `"review_full"` 组内的某项审校改为压缩策略，必须同步将其 `prefix_scope` 改为 `"none"`（或单独的共享组名），否则启动时会直接报错拦截；
    - 每个启用功能的 `compaction_limit` 必须小于该槽位所用模型的上下文错误上限；
    - 带有近期逻辑分析范围的任务（如重复修正的 `replay_window`、人设/特质的 `metric_window`、关系的 `opportunity_window`、表达任务的 `recent_turns`），其 `retain_turns` 不得小于对应的分析范围。
  - 注意：`[[audits]]` 中必须**恰好保留一项** `task = "continuity"`（它负责计算本轮经过的剧情时间）。
- **关闭单项辅助能力**（各自有显式 `enabled` 开关）：
  - `review.toml` → `[repetition].enabled`：关闭可省一次大窗口调用，但长游玩中角色互动桥段会更容易套路化；
  - `options.toml` → `enabled`：不常用 `:options` 时关闭即可（注意 `:options` 本身是按需触发的，不敲命令就不花钱）；
  - `planning.toml` → `[drama_designer.event_designer.*]` 下的 `facet_comedy` / `reactive_comedy` / `comedy_escalation` / `environment` / `wish`，以及顶层的 `[relationship_characterizations]`：每一项都可以独立设为 `enabled = false`，关闭后既不准备对应客户端、也不产生该项的模型调用耗时。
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
- **喜剧、伏笔、环境与角色愿望的戏份**：
  - 喜欢轻松吐槽：调高 `facet_comedy.probability`、`reactive_comedy.probability`，或适当放宽 `comedy_escalation` 的 `soft_beats` / `hard_max_beats`；
  - 控制长线伏笔池规模：调整 `setups.max_active_hooks` 控制活跃伏笔数量上限（满池时空闲期自动暂停新增伏笔扫描，待回收或失效后恢复）；
  - 喜欢场景小插曲与奇趣事件：调整 `environment` 的 `entry_probability`、`offbeat_probability` 与 `cooldown_turns`；
  - 喜欢角色自己琢磨长线小企划：调整 `wish` 的 `target_pool_size`、`surface_cooldown_turns` 与 `probability_divisor`。
- **可复现性（`sampling_seed`）**：
  - 默认 `"branch"` 会绑定到根会话 ID 与已提交回合（适合正常游玩，且同一分叉点在相同输入下可复现首轮抽签）；若想在不同新会话间复现相同的 Drama 随机流，可改为任意非空**字符串**种子（例如 `"seed-1"`，注意须为字符串而非整数）。

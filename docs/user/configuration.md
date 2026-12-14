# 进阶配置与取舍指南

NEKOS 的所有开关、模型绑定和玩法策略都显式写在根目录的 5 个配置文件中，程序**不会**在代码里偷偷补默认值，也不会在功能之间隐式继承配置：

| 文件 | 负责什么 |
| --- | --- |
| [runtime.toml](../../runtime.toml) | 数据库路径、日志级别、AI 后端连接配置、**各功能槽位的模型分配**、返修轮数上限 |
| [planning.toml](../../planning.toml) | 剧情规划：角色名单、历史策略、活动释放曲线、选角/搭档倾向、喜剧/伏笔/环境/愿望节奏 |
| [writing.toml](../../writing.toml) | 初稿与返修的历史策略、提示词与回合提醒（台词密度等） |
| [review.toml](../../review.toml) | 审校项清单（连续性、人设、来源权威、自称等）、历史与前缀共享策略、重复修正窗口、模型专属表达控制 |
| [options.toml](../../options.toml) | `:options` 建议选项的开关、条数与历史策略 |

> **如何查阅精确字段**：本文专注于**解释设计取舍与调参方向**；具体字段名、版本号和完整合法值直接以仓库跟踪的上述 5 份 `.toml` 文件为准。启动时 NEKOS 会在打开数据库前完成全量校验，写错字段或漏填项会直接给出精确的文件名和字段提示。

---

## 1. 受支持的 AI 后端选型

[runtime.toml](../../runtime.toml) 中的 `[llm_backends.*]` 支持三个本地 CLI 后端：

| 维度 | `antigravity`（`agy`） | `codex_app_server`（`codex`） | `claude_code`（`claude`） |
| --- | --- | --- | --- |
| **适用定位** | 适合主力写作、日常创意与轻量门控 | 适合多路并发审校、连续性守门与需要共享长历史基线的识别任务 | 适合替代写作或审校槽位的单会话增量调用 |
| **长会话缓存特点** | 基于 ACP 常驻进程池支持跨调用共享前缀基线与并发 fork 扇出；写作链路维护独立纯已提交规范基线并在每轮派生瞬态草稿/返修分支（支持空闲预热推进且返修不污染基线）；私有线性任务单会话增量追加（需 `agy` 支持 ACP `session/fork`，即 v1.5.23+） | 支持跨调用共享同一段长历史基线并并发扇出，多路审校可共同复用已同步历史；独立线性任务则单会话增量追加 | 单会话增量追加，支持空闲期预热写作初稿历史（不支持跨会话共享前缀基线） |
| **认证子命令** | 支持 `backend auth antigravity login`（当前暂无独立 `status` / `logout`） | 支持 `login` / `status` / `logout` | 支持 `login` / `status` / `logout` |

Antigravity 在首次生成前完成工具握手，每次请求按该功能的推理强度运行。上游拒绝配置的强度时，本次调用会报错。

**几个容易踩坑的配置规则**：
- **禁用后端**：必须只写一行 `enabled = false`，**不能**保留注释以外的其他字段。
- **独立目录与隔离约束**：每个启用的后端都需显式配置 `profile_dir` 与 `work_dir`。其中 `work_dir` **必须在 Git/VCS 仓库外且祖先不含对应后端会读取的特殊配置标记**，且与同后端 `profile_dir` 互不重叠；不同后端的 `profile_dir` 亦不可重叠（推荐放在用户独占目录如 `~/.local/state/nekos/work/<后端>` 而非 `/tmp`）。各后端暂不支持单独配置代理与自定义 CA。
- **`allowed_exceptions`**：默认推荐 `[]`。只有当你所用的 CLI 强制依赖系统密钥环（`shared-keyring`）或机器/组织级策略目录（`managed-settings`）时，才显式列入对应名称；启用 `shared-keyring` 后 `backend auth logout` 会被安全拒绝。
- **模型上下文窗口与告警/拦截线**：每个启用的后端都必须在 [runtime.toml](../../runtime.toml) 中显式填写告警比例、错误拦截比例以及所有启用槽位所用模型的上下文窗口大小（程序不会内置猜测值）。单步输入接近告警线时会在回合结束后提醒并继续运行；达到错误线或被模型拒绝时会立即中止本轮而不提交半成品，便于及时调低历史压缩上限（`compaction_limit`）或调整历史策略。后端未返回单步用量时，调试视图保留最近一次有效观测。

---

## 2. 各功能槽位的任务性质与后端分工

> **先说结论：默认配置即是当前最佳体验基线。** [runtime.toml](../../runtime.toml) 中默认的双后端与模型搭配，是和整套提示词、角色口吻、喜剧尺度以及审校严苛度整体磨合出来的。如果环境与额度允许，建议直接保持默认分配；本节帮助你理解每个槽位究竟吃什么能力，以便在确需切换后端或做局部调整时心里有数。

打开 [runtime.toml](../../runtime.toml) 时，你会看到从 `[draft]` 到 `[options]` 的全部功能槽位（其中 `audits.*` 与 `expression_tasks.*` 随 [review.toml](../../review.toml) 增减）。按**任务本身的性质与能力需求**（而非预算高低），它们分为四类：

| 任务类别 | 包含的槽位 | 核心能力需求 | 选型要点 |
| --- | --- | --- | --- |
| **长篇正文与返修** | `draft`、`revision` | 自然文笔、角色声线稳定、日常感、不套话，以及返修时按审校意见精准改写而不毁语感 | **与提示词耦合最深，直接决定全部阅读体验**；优先选用文笔自然、角色感最强的模型。 |
| **短篇创意与台词构思** | `planning.comedy`、`comedy_revision`、`reactive_comedy`、`comedy_escalation`、`environment_design`、`wish_generation`、`options` | 日常幽默分寸、懂角色性格与关系、想象力具体不套路，且不编造前文没发生的事 | 同样依赖角色感与语感（并非“无所谓文笔的杂项”）。其中喜剧类包袱核（`planning.comedy`、`reactive_comedy`、`comedy_escalation`）最吃喜剧灵气与角色分寸；`comedy_revision` 仅在开启前置喜剧审校时生效。 |
| **严格规则守门与事实识别** | 各项 `audits.*`、`verification`、`revision_continuity`、`repetition`、`expression_tasks.*`、`planning.comedy_review`（默认关闭）；以及 `planning.background`、`persona`、`interaction`、`events`、`characterizations`、`relationships` | 强规则遵循、客观事实核验、长上下文抗漂移与稳定结构化输出 | **审校与状态识别吃的是同一种能力**——既不能放水漏报，也不能脑补乱误报。多路审校并发执行且共用长历史，配在支持共享前缀基线的后端（如 `codex_app_server`）最合适。若本轮采用的识别任务失败，界面会报错并可输入 `:retry` 重试。 |
| **高频轻量门控** | `turn_tone`、`environment_gate`、`wish_gate`、`planning.coupling`（默认关闭） | 快速、克制、稳定的基调与互动对象识别、放行判断 | 不负责写台词也不产出创意，只需按规则稳妥判断本轮基调及“这轮适不适合放行”。 |

### 如何把多后端收束为“单一 CLI 后端”配置

如果手头只有其中一个 CLI 工具，可以将默认双后端收束为单后端运行（属于受限环境下的兼容取舍，角色口吻、审校尺度与多路并发缓存效率可能不如默认双后端）：
1. 在 `[llm_backends.*]` 中只保留目标后端为 `enabled = true`（补全该后端的 `bin`、超时、`model_context_windows` 与 `environment`），其余后端全部改为仅保留一行 `enabled = false`。
2. 把各启用功能槽位的 `backend` 改为对应名称（`"antigravity"` / `"codex-app-server"` / `"claude-code"`），对照上表的任务性质挑选合适模型，并确保全部槽位显式填写 `reasoning_effort`（若漏写或填写不支持的字段，启动前会立即报错定位）。
3. 确保该后端的 `model_context_windows` 覆盖了所有启用槽位用到的模型名；若更换了 `[draft].model` 且启用了表达控制任务，请按下方提醒同步处理 [review.toml](../../review.toml) 中的 `[[expression_tasks]]`。

### 更换写手模型时的联动提醒

开启规划时，请在 [planning.toml](../../planning.toml) 中为初稿模型的完整名称单独声明介入策略。可以分别控制人物选角与关系取向、主动剧情、后台核对旧事项的机会。人物可以在原话题里自然表现，剧情也可同时安排一件新事。关闭主动剧情仍允许进行中的笑点正常收尾。人物和后台核对可以单独调低。配置缺失或数值越界会在启动时报告，不会套用另一位写手的偏好。更新旧配置时请对照新版示例，同时更新运行与规划配置、[人物特质目录](../../prompts/drama-characterizations.json)和配套提示词。伏笔切入已交由正文模型处理，请移除旧的独立回收模型与创作参数，保留退避设置。


[review.toml](../../review.toml) 中声明的每一条 `[[expression_tasks]]`（例如默认的 `argon_expression`）都带有 `writer_model` 字段；**启用时（`enabled = true`）**启动校验会强制要求其与 `[draft].model` 严格一致，并校验规则集与对应客户端绑定。如果你换了别的写手模型，只需保持该任务为 `enabled = false`（即可跳过模型、名册与规则集校验），或同步修改 `writer_model` 并按新模型的口癖编写自己的规则集。

---

## 3. 速度、成本与降级取舍

提速与省额度应与上一节的“任务性质”分开看：很多看起来槽位不少的任务并不在你的在线等待路径上，而直接把关键模型换弱又往往会引发返修暴增，反而更慢更费。

### 先看哪些槽位真正在影响等待与消耗

- **空闲期后台预热（通常不增加发送后的等待）**：`persona`、`interaction`、`events`、`relationships`、`wish_generation` 和前台出入核对会在你看字或打字的间隙提前运行。没有预热结果时，提交后可能需等待补做。后台依据人物实际所知安排行动。
- **按需或条件触发（并非每轮都跑）**：`options` 只有输入 `:options` 才触发；`revision`、`verification`、`revision_continuity` 仅在初稿未通过审校时触发；`planning.comedy_review` / `comedy_revision` / `coupling` 默认关闭；伏笔回收由正文模型自行寻找切入方式，主动发起的人物意愿可以直接抽取，依赖既有事实的意愿仍会核验。每轮独立创作任务（`comedy`、`reactive_comedy`、`comedy_escalation`、`environment_design`）至多触发一项。
- **每轮在线必跑的关键路径**：`background`、`turn_tone`、各 `*_gate`（开启且满足触发前提时） → `draft` → 并发 `audits.*` + `repetition`。

### 优先用“不换模型”的配置杠杆（副作用最小）

在不破坏默认提示词与模型磨合的前提下，可以按以下顺序调节速度与额度开销：

- **`[workflow].max_revision_rounds`**（[runtime.toml](../../runtime.toml)）：默认 `3`。
  - 降到 `1`：只允许返修一次，可显著削减极端长尾耗时，适合轻量闲聊；
  - 保持 `2–3`：连续性、人设与去重质量最稳，适合长期连续游玩。
- **各功能的历史策略 `history` 与前缀共享 `prefix_scope`**（位于 [planning.toml](../../planning.toml)、[writing.toml](../../writing.toml)、[review.toml](../../review.toml) 与 [options.toml](../../options.toml)）：
  - 为了在长游玩中尽量保持缓存前缀稳定，NEKOS 不再使用每轮裁掉最早一轮的滑窗，而是对每个功能显式配置 `history`，支持两种写法：
    - `history = "full"`：永不压缩，始终保留从开局起的全部已提交历史。能防跨几十轮的长期设定穿帮与在场/时间线漂移，适合初稿、返修、建议选项、背景更新以及 `continuity_provenance` / `interaction_continuity` 等核心审校。
    - `history = { compaction_limit = 50000, retain_turns = 8 }`：平时持续只增追加以最大化前缀缓存命中；当单步输入接近/达到 `compaction_limit`（token 数）或长时间空闲导致缓存可能过期时，自动一次性压缩并仅保留最近 `retain_turns` 轮，再继续增量增长。预算或额度敏感时，可将非核心审校或 `[planner.background]` 从 `"full"` 改为带 `compaction_limit` / `retain_turns` 的压缩策略，只保留 `continuity_provenance` 和 `interaction_continuity` 为 `"full"`。
  - **前缀共享分组 `prefix_scope`**（[review.toml](../../review.toml) 的审校/终验/返修连续性，以及 [planning.toml](../../planning.toml) 的 `[planner.background]`）：填具名分组（如默认的 `"review_full"`、`"review_self_reference"`、`"review_stable_character"`、`"background_full"`）时，支持跨调用共享前缀的后端（`codex_app_server` 与 `antigravity`）会自动合并准备并复用同一份历史前缀（并纳入空闲预热）；填 `"none"` 则保持该任务独立压缩且不参与共享预热。
  - **启动期自动校验规则**：
    - 相同非 `"none"` `prefix_scope` 下的所有任务**必须配置完全一致的 `history` 策略**；若想把原先位于 `"review_full"` 等共享组内的某项审校改为其他历史策略，必须同步将其 `prefix_scope` 改为 `"none"`（或单独的分组名），否则启动时会直接报错拦截；
    - 每个启用功能的 `compaction_limit` 必须小于该槽位所用模型的上下文错误上限；
    - 带有近期逻辑分析范围的任务（如重复修正的 `replay_window`、人设/特质的 `metric_window`、关系的 `opportunity_window`、表达任务的 `recent_turns`），其 `retain_turns` 不得小于对应的分析范围。
  - 注意：`[[audits]]` 中必须**恰好保留一项** `task = "continuity"`（它负责计算本轮经过的剧情时间）。
- **关闭不需要的单项辅助能力**（各自有显式 `enabled` 开关）：
  - `review.toml` → `[repetition].enabled`：关闭可省一次大窗口调用，但长游玩中角色互动桥段会更容易套路化；
  - `options.toml` → `enabled`：不常用 `:options` 时关闭即可（注意 `:options` 本身是按需触发的，不敲命令就不花钱）；
  - `planning.toml` → `[drama_designer.event_designer.*]` 下的 `facet_comedy` / `reactive_comedy` / `comedy_escalation` / `environment` / `wish`，以及顶层的 `[relationship_characterizations]`：每一项都可以独立设为 `enabled = false`，关闭后既不准备对应客户端、也不产生该项的模型调用耗时。
  - `drama_designer.event_designer.comedy_review_enabled`：默认 `false`（关闭前置喜剧审校，统一交由正文后的审校把关），开启会多一次额外模型调用，一般不建议开启。
- **谨慎调整思考强度（`reasoning_effort`）**：调高思考等级会拉长等待与推理消耗；但反过来，把**审校或状态识别**的思考强度压得过低，往往会因为漏报或误报反而触发更多轮返修，不一定真的省钱或省时。一般建议对审校与识别保持 `medium`，对门控与初稿保持 `low`，再结合实际返修率微调。

### 如果仍需为部分槽位换更轻快的模型（按体验副作用排序）

1. **优先动高频轻量门控**（`planning.coupling`、`turn_tone`、各 `*_gate`）：它们在每轮关键路径上、又不产正文或创意，换快模型收益最直接、副作用最小。
2. **其次动聚焦型短篇创意与空闲后台槽位**（如 `wish_generation`、`environment_design`、`options`）：篇幅短、目标单一，可以用响应更快的同系轻量模型做速度/成本平衡（默认配置已按此思路分配，把正文与喜剧包袱核 `planning.comedy`、`reactive_comedy`、`comedy_escalation` 留在主力文笔模型上）。
3. **尽量不要降级两类核心槽位**：**正文写手**（`draft`、`revision`）直接决定呈现质感且与提示词深度耦合；**核心连续性审校与事实识别**（`continuity_provenance`、`interaction_continuity`、`verification`、`background`、`events`）一旦能力不足，轻则时间线与在场错乱，重则频繁误报把整轮拖进返修循环。

---

## 4. 调节日常节奏与互动风格（`planning.toml`）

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
  - 伏笔分为活跃和定时休眠两类。只有明确约好的时间才用于定时，睡前或忙完之后等条件随剧情判断。各池分别限制新增，旧事项即使休眠也可被改口或完成。人物可以想起先前的邀请并主动来问你。拒绝原来的安排后，如果对方另提时间，新提议仍等你答复。
  - 喜欢场景小插曲与奇趣事件：调整 `environment` 的 `entry_probability`、`offbeat_probability` 与 `cooldown_turns`；
  - 喜欢角色自己琢磨长线小企划：调整 `wish` 的 `target_pool_size`、`surface_cooldown_turns` 与 `probability_divisor`。
- **可复现性（`sampling_seed`）**：
  - 默认 `"branch"` 会绑定到根会话 ID 与已提交回合（适合正常游玩，且同一分叉点在相同输入下可复现首轮抽签）；若想在不同新会话间复现相同的 Drama 随机流，可改为任意非空**字符串**种子（例如 `"seed-1"`，注意须为字符串而非整数）。

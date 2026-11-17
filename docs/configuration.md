# 显式配置与装配

配置按所有者组织：[runtime.toml](../runtime.toml) 声明启动、基础设施、各功能模型绑定及 `[workflow]` 调度策略；[planning.toml](../planning.toml) 声明规划和 Drama 的指令来源与策略；[writing.toml](../writing.toml) 分别声明初稿和返修的指令来源与写作策略；[review.toml](../review.toml) 声明审校、终验、重复修正、ExpressionTasks 的指令来源与策略；[options.toml](../options.toml) 声明按需建议选项的指令来源与生成策略。所有文件提供完整取值，运行时不继承其他功能，也不补齐缺失配置。

## 启动与来源

```sh
cargo run -- --config runtime.toml
# 或显式选择环境变量入口
NEKOS_CONFIG=runtime.toml cargo run
```

CLI 只选择配置文件，不再提供旧的 Writer、Corrector、Planner 等角色参数。旧配置字段和旧参数明确报错，没有兼容别名。程序不自动读取 `.env`，也不再使用旧的 `NEKOS_WRITER_*` 等角色环境变量。需要本地凭据文件时，由启动脚本显式导出；可参照 [.env.example](../.env.example)。

启动配置不再提供 `character_canon`；该旧字段作为未知字段明确拒绝。场景上下文由 scene 提供，空白 `:new` 不携带额外设定。

`runtime.toml` 为 v11，planning 为 v8，writing 为 v3，review 为 v5（表达规则集 JSON 为 v2，场景文件为 v2）；世界存档为 v26（v16–v25 在读取边界迁移），options 为 v1。配置版本与世界版本独立演进。数据库和 `planning_config`、`writing_config`、`review_config`、`options_config` 路径相对于 runtime 文件；每个业务配置的指令、提醒和目录路径相对于声明它的业务配置文件。`workflow.max_revision_rounds` 只在 runtime 声明，不由任何 prompt 文件加载。

[RuntimeConfigFile](../src/config/load.rs) 将文件解析与凭据解析分开。凭据通过各 HTTP 后端的 `api_key_env` 明确引用环境变量，真实值不写入 Git，也不进入 Debug 或错误诊断。未启用功能不要求其 HTTP 凭据。配置来源只用于错误诊断：加载失败的错误链携带已知配置文件路径、字段或功能绑定；凭据缺失时报告 `api_key_env` 实际指定的变量名；直接解析内存字符串只报告字段/位置，不虚构文件路径。底层 I/O、TOML 和 inference 错误保留在错误链中。配置不进行隐式覆盖或继承。

成功加载的 `StartupConfig` 不保存通用来源表。当前没有生产查询需求，因此不维护手写字段清单，也不采用逐字段记录或派生宏自动记录；来源上下文在错误产生和文件加载边界附加。可用凭据只保留值；缺失凭据由携带实际环境变量名的错误值表示，只有使用该后端时才触发，供启动校验和实验工具共用。错误值保存定位信息，可用值不保留环境变量来源。可用凭据和缺失凭据的表示不随本次文件拆分改变。

## 功能模型绑定

`draft`、`revision`、`verification`、`revision_continuity`、`repetition`、`expression_tasks.<id>` 分别声明模型调用配置；`audits.<id>` 与 review 配置中 `[[audits]].id` 一一对应。`id` 是稳定的审校实例标识，运行态通过 [`AuditId`](../src/components/review/audit_id.rs) 表达；审校语义由独立的 `AuditTask` 决定。同一任务类型可以配置多项审校，每项拥有独立的 ID、prompt、窗口和模型绑定。

`AuditId` 在配置表键、review 字段和工具选择入口解析时拒绝空串或纯空白，保留其余文本原值，不自动裁剪或改写。审校列表拒绝重复 ID；启动装配要求审校 ID 与客户端表键完全匹配，缺失或多余绑定均报错。内部客户端映射使用 `BTreeMap<AuditId, …>`，到日志、lane 和反馈文本边界才显式渲染为字符串。`PlanningTask` 则同时唯一标识规划能力及其单份客户端绑定，因此规划映射仍按任务枚举索引。

`planning` 下分别配置 `background`、`persona`、`interaction`、`events`、`reactive_gate`、`environment_gate`、`characterizations`、`relationships`、`coupling`、`setups`、`comedy`、`payoff`、`comedy_review`、`comedy_revision`、`reactive_comedy`、`comedy_escalation` 和 `environment_design`。没有 Persona→Assessment→Planner 回退，也没有 Designer 或 Corrector 模型组的间接继承。修改一项绑定不会修改另一项。

`ClientConfig` 只表示未检查的客户端设置，直接私有持有模型名与 `BackendSettings`，提供只读 getter、显式构造、消费式拆解及修改入口；读取设置不代表后端已通过校验。`PreparedClient` 表示已经校验并完成 transport 构造的客户端，只提供只读设置和通用客户端装配入口；需要编辑时消费为 `into_config()`，修改后重新准备。各后端变体拥有适用的选项：CLI 变体携带独立的 `CliSettings`，thinking 仅可为 `Backend` 或 `Enabled`，不携带输出上限；Gemini 变体携带 `HttpSettings` 而没有 reasoning effort；OpenAI、OpenRouter 和 DeepSeek 各自携带 effort 与 HTTP 选项，只有 OpenRouter 携带 provider。相同的设置类型用于复用实现，各功能仍保存各自的完整值。非空 `model`、适用后端的 `reasoning_effort` 与 OpenRouter `provider` 在启动校验与准备或独立客户端工厂边界检查。

文件态模型配置（`runtime v11`）按所选 `backend` 标签分派严格结构体解码（均启用 `deny_unknown_fields`），每项功能只声明并校验该后端实际适用的全部字段，不把单一后端专有参数（如 OpenRouter 的 `provider`）耦合进其余后端，也不用 `0` 混同“不支持输出上限”与“不设输出上限”：

| `backend` 标签值 | 必须显式写出的适用字段 | 明确拒绝的不适用字段 |
| --- | --- | --- |
| `"claude-code"` / `"antigravity"` / `"codex-app-server"` | `backend`、`model`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"`） | `provider`、`max_output_tokens` 及其他未知字段 |
| `"gemini"` | `backend`、`model`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | `reasoning_effort`、`provider` 及其他未知字段 |
| `"openai"` / `"deepseek"` | `backend`、`model`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | `provider` 及其他未知字段 |
| `"openrouter"` | `backend`、`model`（非空白）、`provider`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | 其他未知字段 |

`thinking = "backend"` 表示该客户端不强制覆盖调用选项，由显式请求选项或后端协议处理；HTTP 后端 `max_output_tokens = "unlimited"` 明确表示不发送输出上限选项，不能用省略字段或 `0` 代替。Writer 当前请求的 thinking 开关另在各自的 Writer prompt 设置中明确给出；客户端显式 thinking 设置优先于该请求设置，不要把两者理解为其他功能的默认值。`RuntimeConfigFile`、独立 `ClientConfig` 反序列化以及 `tools/` 中的客户端配置解码统一经过该按标签分派边界；旧 `runtime v5`、缺失当前 `backend` 适用字段、或残留不适用他端字段均在启动副作用前明确报错并保留文件路径与字段定位，不换模型、不降级，也不静默忽略多余字段。

LLM 后端连接配置由 `LlmBackendsConfig` 汇总，按 `llm_backends.claude_code`、`antigravity`、`codex_app_server`、`gemini`、`openai`、`openrouter`、`deepseek` 分组，各自拥有独立类型和完整设置。HTTP 后端的 `max_attempts` 分别配置，即使值相同也不共享或继承。功能模型选择仍由各自的 `ClientConfig` 声明。

每个后端表都必须显式提供布尔值 `enabled`。禁用时只允许 `enabled = false`，不要求连接设置，也不读取该后端的凭据环境变量；启用时填写 `enabled = true` 和完整连接设置，缺失或未知字段均报错。启用态同时校验连接参数合法性：CLI 后端要求非空白 `bin`，`codex_app_server.cache_read_ratio` 须为 `[0, 1]` 内的有限浮点数；HTTP 后端要求非空白 `api_base` 与 `max_attempts >= 1`，Gemini 的 `proxy` 须明确为 `"none"` 或非空白有效代理 URL。文件解析后，禁用后端表示为 `None`，启用后端表示为 `Some`。只对启用功能所选后端要求可用配置和实际凭据；选到禁用后端会在启动校验时明确失败，不自动启用、切换或回退。已启用但未使用的 HTTP 后端仍解析其显式设置与凭据来源，实际凭据可为空。

[runtime.toml](../runtime.toml) 提供各后端的推荐设置，默认只启用当前功能使用的 Antigravity 和 Codex；实验选择其他后端前须显式启用其完整设置。禁用不等于从功能模型绑定中删除 backend 字段。

进程日志独立使用 `[logging]` 的 `filter`。文件态 `LoggingConfigFile` 保留字符串，`resolve` 将其解析一次后存入运行态 `LoggingConfig.filter`（`EnvFilter`）；CLI 和工具入口直接使用已解析的过滤器初始化日志设施。无效过滤表达式在配置加载时定位到 `logging.filter`。日常交互推荐设置为 `logging.filter = "nekos=warn"`，避免底层传输日志与实时进度行重复；调试或排障时可设置为 `nekos=info` 或 `nekos=debug`。

旧版本及旧配置结构不再接受。迁移至 runtime v4 时：删除 `prompt_config`，完整声明 `planning_config`、`writing_config`、`review_config`；把原 `[workflow]` 移入 runtime；原 `[planner]` 和 `[drama_designer]` 移入 planning，原 `[writer]` 和 `[revision]` 移入 writing v1，原 `[corrector]` 的内容移入 review v2 的根表。review 的审校列表及 `[revision_continuity]` 中的 `name` 改为 `id`，保留原文本值；review v1 及 `name` 字段明确拒绝，不提供别名。

迁移 planning v1 至 v2 时，把 `[drama_designer.input_windows]` 整表移到 `[planner.input_windows]`，并声明 `version = 2`；各功能的窗口值保持原值。Background 的输入范围属于规划配置，可独立于 Drama 运行。writing 继续声明 `version = 1`，review 继续声明 `version = 2`。若文件目录改变，显式调整相对资源路径。原 `prompts.toml` 已移除，不保留旧入口或兼容解析。模型绑定和后端表的形状不变。

当前 `[drama_designer.event_designer.facet_comedy]` 显式填写 `enabled` 与 `probability`，完整推荐值见 [planning.toml](../planning.toml)。概率必须有限且在 `[0,1]` 内，关闭也不省略字段。每个在 [drama-facets.json](../prompts/drama-facets.json) 中显式声明 `comedy_eligible = true` 的新 actor/facet 独立抽取（`comedy_eligible: bool` 为必填字段，不提供隐式默认值），不表示每回合或正文喜剧成功率。禁用 `facet_comedy` 时 `comedy`、`comedy_review`、`comedy_revision` 不装配客户端；`comedy_review_enabled = false` 时仅跳过 `comedy_review` 与 `comedy_revision`；`setups`/`payoff` 独立。抽取、前置对象解锁、重试与提案范围见 [喜剧机会](drama-designer.md#facet-喜剧机会)。

runtime v6 → v7、planning v5 → v6：将普通 opening、opening_review、opening_revision 的客户端及功能配置改为 comedy、comedy_review、comedy_revision，opening_review_enabled 改为 comedy_review_enabled，opening_comedy 改为 facet_comedy；prompt 改用 `prompts/planning/comedy*.md`。旧配置明确拒绝，不推断或继承新功能设置。业务策略是新 facet 各自抽签、同轮合并生成，未命中不再调用普通 Opening。

runtime v7 → v8、planning v6 → v7：[runtime.toml](../runtime.toml) 新增独立的 `[planning.reactive_gate]`、`[planning.reactive_comedy]` 与 `[planning.comedy_escalation]` 模型绑定；[planning.toml](../planning.toml) 在 `[planner.instructions_files]` 与 `[planner.input_windows]` 新增 `reactive_gate`，并在 `[drama_designer.event_designer]` 下新增独立的 `reactive_comedy`（`enabled`、`probability`、`candidate_count >= 1`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`；原 `cooldown_turns` 已随双模态演进移除，[planning.toml](../planning.toml) 推荐 `candidate_count = 1`）与 `comedy_escalation`（`enabled`、`soft_beats >= 2`、`hard_max_beats >= soft_beats`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`）配置表。当 `drama_designer.enabled = false` 或 `reactive_comedy.enabled = false` 时不装配 `reactive_gate` 与 `reactive_comedy` 客户端；当 `drama_designer.enabled = false` 或 `comedy_escalation.enabled = false` 时不装配 `comedy_escalation` 客户端；禁用态仍校验完整配置文件字段，不继承 `comedy` 或其他任务配置。

迁移 planning v2 至 v3 时，显式增加 `[relationship_characterizations]` 的 `enabled`、`base_probability`、`missed_probability_step`、`candidate_catalog_file`、`group_catalog_file`；完整推荐值（包含调低后的 `base_probability = 0.0` 与 `missed_probability_step = 0.02`）见 [planning.toml](../planning.toml)。同时增加 `planner.instructions_files.relationships`、`planner.input_windows.relationships`，以及 runtime 中独立的 `[planning.relationships]` 模型绑定。关系候选目录与旧角色化目录可引用同一公共数据文件，但来源分别声明、独立加载，不继承旧功能配置；有向动机组、正文实现定义及候选归属维护在所选 group 目录中。禁用须显式声明，不能以缺少配置代替。该能力可在普通 Drama 关闭时独立运行。

`[drama_designer]` 显式声明 `characterization_preference_probability`（有限浮点数，范围 `[0, 1]`，推荐值 `0.65` 见 [planning.toml](../planning.toml)），即使 `characterizations_enabled = false` 或 `drama_designer.enabled = false` 也不可省略，校验失败或缺失即拒绝；详见 [Drama 规划](drama-designer.md#characterization)。

迁移 writing v1 至 v2、planning v4 至 v5、review v3 至 v5、表达规则集 v1 至 v2 及场景 v1 至 v2 时，对齐文件字段与运行态契约并消除冗余死字段：
- [writing.toml](../writing.toml)（`version = 2`）：`[writer]` 改为与 runtime 对齐的 `[draft]`，`options_enabled` 改为 `suggested_options_enabled`，`revision_thought_signatures` 改为 `retain_attempt_thought_signatures`，拒绝空串或纯空白 `turn_reminder_file`（关闭提醒只写 `"none"`）。
- [planning.toml](../planning.toml)（`version = 5`）：`[planner.input_windows]` 紧随 `[planner]` 声明；`catalog_file` 改为 `facet_catalog_file`，位置数组 `cast_weights` 改为具名表 `cast_size_weights = { single = …, pair = …, trio = … }`，`verbal_facets` 改为 `strong_coupling_allowed_facets`；`[drama_designer.event_designer.{review,revision}]` 改为与 runtime 对齐的 `opening_review`、`opening_revision`，并使用独立的无 `candidate_count` 配置结构；拒绝空白 `sampling_seed`；活动耦合与开场审校/返修指令统一迁入 `prompts/planning/`。
- [review.toml](../review.toml)（`version = 5`）与规则集（`version = 2`）：`[revision_continuity]` 仅声明 `instructions_files`、`history_window`，拒绝无效的 `id` 与冗余 `task`（同时禁止 `[[audits]].id` 复用保留来源名 `revision_continuity` 或 `verification`）；`[repetition]` 的 `episode_window` 改为 `replay_window`；`[expression_tasks.context]` 的 `candidate` 改为 `include_target_narrative`；规则集 JSON 将 `speakers` 及规则 `actors` 统一为规范人物主名（如 `"水无月时雨"`，短称 `"时雨"` 由 `aliases` 映射），历史范围统一采用与 Review 一致的 `"full"` 或 `1..=1000` 正整数，并将 `window`、`allowance`、`step` 分别改为 `speaking_turn_window`、`allowed_hits`、`probability_step`。
- 场景文件 `scenes/*.toml`（`version = 2`）：静态起始时刻字段由 `current_time` 改为 `initial_time`，若 `context` 首行带有 `### 时间：…` 标题则必须与 `initial_time` 严格一致。

`runtime v9 → v10`、`writing v2 → v3`、新增 `options v1`：
- [writing.toml](../writing.toml) 升至 `version = 3`，移除 `[draft]` 与 `[revision]` 中的内联选项开关 `suggested_options_enabled`（旧开关及 `v2` 配置明确拒绝）。
- [options.toml](../options.toml)（`version = 1`）独立声明按需建议选项配置：`enabled: bool`、`option_count: usize`（`1..=8`）、`history_window`（`HistorySelection`，`"full"` 或 `1..=1000`）、`recent_events: usize`、`thinking_enabled: bool`、`protocol_repair_attempts: usize`（`0..=3`）与 `instructions_files`。
- [runtime.toml](../runtime.toml) 升至 `version = 10`，新增必填 `options_config` 与独立 `[options]` 客户端绑定。即使 `options.enabled = false`，启动仍加载并校验 `options.toml` 与指令文件，但不检查或准备 `[options]` 客户端；`enabled = true` 时在 `StartupConfig::check` 与 `Orchestrator::new` 校验并准备 `[options]` 客户端。

runtime v10 → v11、planning v7 → v8：[runtime.toml](../runtime.toml) 升至 `version = 11`，在 `[planning]` 下新增独立的 `[planning.environment_gate]` 与 `[planning.environment_design]` 模型绑定；[planning.toml](../planning.toml) 升至 `version = 8`，在 `[planner.instructions_files]` 与 `[planner.input_windows]` 新增 `environment_gate`，并在 `[drama_designer.event_designer]` 下新增独立的 `environment` 配置表（`enabled`、`entry_probability`、`offbeat_probability`、`turn_pressure`、`minute_cap`、`minutes_per_pressure`、`probability_divisor`、`cooldown_turns`、`dedup_window`、`candidate_count >= 1`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`，启用 `deny_unknown_fields`）。其中 `entry_probability` 与 `offbeat_probability` 须为 `[0, 1]` 内有限浮点数，`turn_pressure >= 0.0`、`minute_cap >= 0.0`、`minutes_per_pressure > 0.0`、`probability_divisor > 0.0`、`dedup_window >= 1`。当 `drama_designer.enabled = false` 或 `event_designer.environment.enabled = false` 时，启动仍完整校验 `planning.toml` 字段与指令文件存在性，但不检查、不装配 `environment_gate` 与 `environment_design` 的客户端及凭据；旧 `runtime v10` 与 `planning v7` 明确报错拒绝。

迁移 review v4 至 v5：v4 要求每项 Review 功能（`[verification]`、`[revision_continuity]`、`[[audits]]`、`[repetition]`、`[[expression_tasks]]`）在 `instructions_files` 之外另设 `question_file`，该文件作为 `StructuredRequest.developer_instructions` 单独发送。v5 删除 `question_file` 与该请求字段：每项功能只有一份 `instructions_files` 所得的 `instructions`，本次专项检查并入该功能自己的 prompt 末尾（`prompts/review/<function>.md`，各功能仍独立声明、不共享 Review 基础 prompt，仅 `prompts/nekopara-shared-sequence-guide.md` 作为领域共同来源被显式引用）。`question_file` 或 v4 版本号一律被拒绝，不做兼容读取。各 backend 不再发送独立的开发者消息：Responses 与 Chat Completions 请求只含 `instructions`/system 与用户输入，Gemini 的 `systemInstruction` 直接取 `instructions`，CLI 类 backend 的指令拼接不再包含该段，`codex-app-server` 的 `developerInstructions` 固定为 `Return only the structured result. No tools.`；前缀缓存与会话指纹、expression task 缓存身份相应不再包含 question。

该合并以 `codex-app-server`（`gpt-6.1-sol`，`reasoning_effort = "medium"`、`thinking = "backend"`）做过单因素 A/B：分离（`instructions` + 开发者消息）与合并（`instructions + "\n\n" + question`，开发者消息为空）使用相同 wire 输入与 schema，覆盖 8 项 Review 功能的真实通过/失败案例，其中 5 个失败案例各重复 3 次，共 26 对。布尔判定一致 23/26（88.5%），`continuity_reality` 的 `elapsed_minutes` 4/4 一致，`proposal_rejections` 20/20 一致；输入 token 完全相同，平均延迟 13.6 s 对 13.2 s。3 对分歧出现在 `provenance_authority`（A、B 各为 2/3 判失败，对称）与 `interaction_continuity`（A 3/3、B 2/3）两个本身边界性的失败案例，未见阈值系统性漂移。样本小、仅覆盖该 backend/模型，不足以证明其他 backend 上等价；`interaction_continuity` 的 B 侧漏判（1/3）属尚未排除的风险，若后续实测有系统性漏判再调整该 prompt。

## Prompt 与上下文

每个功能的 `instructions_files` 显式列出其输入来源。共同人物指南可作为共同知识被逐项引用；没有全局指令自动拼接，也不再从合并 prompt 按 Markdown 标题提取任务。提案否决协议分别维护在各项审校、终验和返修后 continuity 自身的指令文件中；运行时不检查文本是否包含某段共享指令，也不自动补入。识别任务的输出和证据范围说明同样位于各自的规划指令文件。规划指令位于 [prompts/planning/](../prompts/planning/)，审校、终验及 ExpressionTasks 指令位于 [prompts/review/](../prompts/review/)。

各项审校、终验及返修后 continuity 的 `history_window` 独立配置：`"full"` 表示完整已提交历史，正整数表示最近回合窗口。ExpressionTasks 每个实例显式声明独立的 context、prompt、Writer 模型及规则集，与 runtime 的 `expression_tasks.<id>` 精确对应。个人与组统计窗口是不同于模型近期正文窗口的规则参数，见 [表达控制](expression-controls.md)。

重复修正由 review 文件中独立的 `[repetition]` 显式声明 `enabled`、`actors`、`instructions_files`、`recent_window`、`focus_window` 和 `replay_window`；完整推荐取值只在 [review.toml](../review.toml) 维护。人物名单须非空、无重复且不得包含空白名（启用规划时须属于规划人物名册），窗口满足 `1 <= focus_window <= recent_window <= replay_window <= 1000`。禁用仍需完整配置并校验资源与窗口，但不准备或调用客户端；启用须有 runtime 的独立 `[repetition]` 绑定。缺失字段或残留旧 `episode_window` 明确拒绝；不继承其他审校、表达识别或 Planning 的设置。该功能没有 ExpressionTasks 的 `writer_model` 或 ruleset 绑定。保护条件、证据与 SOFT 返修契约见 [正文重复修正](repetition.md)。

`planner.input_windows` 分别定义各规划功能的近期上下文，由 `PlanningConfig` 持有。`0` 明确表示不额外添加近期正文。未处理事件、互动记录属于必要输入，不会为了满足近期窗口而被截掉；事件任务的 `event_turns` 始终只标记尚未识别的事实，额外上下文不会扩大处理范围。Persona 的证据始终只来自已提交历史；开关 Characterization 不会加入本轮输入或改变该能力的证据范围。内部选择历史不再参与权重；仅正文实际侧面出现次数由 `intervention.diversity.appearance_window` 控制窗口。

Comedy、Setups、Payoff 各有指令、候选数量、近期事件数、历史窗口及期限（其中 Comedy 允许返回 `0..=candidate_count` 条 `ComedyOpening` 候选，[planning.toml](../planning.toml) 推荐 `candidate_count = 3`、`comedy_review_enabled = false`）；Comedy review 和 Comedy revision 处理选定的一份 `ComedyOpening`，各自独立声明指令、近期事件数、历史窗口及期限，不声明无效的 `candidate_count`（返修请求固定单条修订）。[runtime.toml](../runtime.toml) 中 `[planning.comedy]` 与 `[planning.comedy_revision]` 各自独立显式绑定模型，不通过继承耦合。Comedy 候选数不改变 Setups 或 Payoff。Workflow 的 Writer 返修预算由 `workflow.max_revision_rounds` 明确给出，范围为 1..10。

Relationships 的近期机会、正文实现 backlog 与当前玩家约束各有明确输入用途：当前输入只检查本轮独立关系取向的禁止条件，不扩充正文证据；新提交正文批次独立于近期窗口完整处理。禁令由该功能自己识别，普通 Drama 关闭时仍适用。

各功能自身的 `enabled` 开关及 workflow 条件决定是否执行；配置缺失不会被当作关闭开关。表达风格禁用、无回合提醒及按分支抽样分别以 `enabled = false`、`turn_reminder_file = "none"`、`sampling_seed = "branch"` 明确表示。

ExpressionTasks 在 review 文件的每个实例中显式声明 enabled、精确匹配初稿模型的 writer_model、context、prompt 来源和完整 ruleset_file。规则集为完整 JSON，路径相对于 review 文件。禁用仍检查完整规则集，运行时不发出调用；不存在模型家族推断或配置继承。参数与迁移见[表达控制](expression-controls.md)。Writer 独立表达签抽签已移除，写作配置仍不接受 `[writer.expression_styles]`；人物指南的 Expression style 描述继续作为显式加载的输入。

## 装配与持久状态

加载返回 [StartupConfig<StartupChecked>](../src/config/startup.rs)，已检查功能绑定及各启用客户端的设置和后端依赖。完整启动配置同时私有持有后端连接配置和客户端设置，检查后只提供只读访问，`StartupChecked` 保存整组绑定的证明，不复制后端配置或保存另一组已检查客户端。`prepare()` 消费该状态，使用聚合内已经一起检查过的设置创建每个启用功能的 transport，将成功准备的客户端消费式拆成原配置与 `PreparedBinding`，返回 `StartupConfig<StartupReady>`。完整 `ClientConfig` 只在启动配置中保留一份，原只读 getter 在 Ready 状态仍可使用；`ClientBindings` 只持有不可编辑的 transport 及装配所需调用选项。准备不重复执行同一绑定校验；transport 构造仍可因其自身资源或协议约束失败。全部成功后 CLI 才打开数据库：空库直接初始化为当前布局，已有库须通过当前布局检查，旧库需先用[独立迁移工具](../storage-migrate/README.md)升级。随后 `Orchestrator::from_startup(storage, ready)` 消费完整 Ready 聚合，将已准备客户端装配为 `ConfiguredClient<InferenceClient>` 并保留配置与绑定的配套保证，不再次检查名册、窗口、指令或绑定表。Ready 不向库调用方提供可编辑拆解；`bindings()` 只读展示准备结果。这些客户端复用 transport，不丢弃并重建，不依赖 Clap `Args`，也不再次读取全局环境。启用功能缺少客户端会在启动检查时明确失败，禁用功能不检查或准备其客户端。

独立工具使用[客户端工厂](../src/config/client.rs) `prepare_client(config: ClientConfig, backends: &LlmBackendsConfig) -> Result<PreparedClient>`，在同一操作内完成所选绑定的校验与 transport 构造，不要求准备其他功能。`ClientConfig` 与 `PreparedClient` 都不持有或借用整份后端配置；后者独立拥有准备结果，后端配置可在工厂返回后释放。`PreparedClient` 和启动绑定的 `build_structured` 消费自身，将已有 transport 移交通用客户端；Review 与其他结构化调用使用同一装配入口，不按 provider 返回业务格式；需要独立复用已准备的单客户端时，由调用方显式克隆它。两条路径复用配置模块内部的校验和构造实现，未经校验的 transport 构造不对外公开。单客户端不再提供独立的检查状态或 `check → prepare` 链。直接使用启动聚合中未修改的配置时，工具通过 `StartupConfig<StartupChecked>::prepare_selected_client(StartupClient)` 选择能力，在同一不可变聚合内复用检查保证，只构造所选 transport；选择已禁用能力或未知审校 ID 会报错。实验修改模型、后端或选项后重新调用独立工厂，旧检查保证不随修改传递。

该证明归属调整已采用：整组启动绑定由完整且不可变的启动配置证明；独立绑定在一次操作内检查并准备。将 `Arc` 改成 `Rc` 仍会让单客户端保存不属于它的整份装配上下文；让它借用后端配置会引入配置聚合自引用或迫使后端所有者上提；把公开的单客户端检查和 `prepare(backends)` 分开则允许两步使用不同的后端配置。因此选择删除客户端中间检查状态，保留完整启动配置与已准备客户端的边界。此变化只涉及内部 Rust 装配接口及其 CLI、工具和测试调用方，不改变配置文件、模型设置、凭据与错误定位契约；transport 自身为线程共享使用的 `Arc` 不受影响。

[Clients<W, R, P>](../src/orchestrator/clients.rs) 将具体功能绑定到客户端，按值持有 Writer、Review 与 Planning 的泛型客户端，调用时只借用，无需这些客户端实现 `Clone` 或套外层 `Arc`。Planning 的工厂返回 `ConfiguredClient<InferenceClient>`，选项包装器也按值持有内部客户端；不同模型与 backend 仍使用同一种外层类型。Workflow 调度时直接选择该绑定，诊断记录实际使用的 backend/model。自定义库客户端通过 `Orchestrator::new` 装配，显式提供已检查业务配置与各项绑定；此边界一次检查所有已启用 Planning 任务（包括尚未执行的创作任务）、审校 ID 的完整匹配、重复修正人物名册归属，以及启用 ExpressionTasks 的客户端及其识别目录的人物归属。成功后配置与绑定由 Orchestrator 私有持有，每轮直接使用。`with_planning_client` 只插入或替换客户端，不移除已验证的必要绑定。离线 fixture 的异构 Planning 替身由测试自己的包装器统一，响应队列、调用记录及并发同步状态的共享留在测试侧；测试未覆盖的 Planning 能力显式绑定一调用就失败的替身，不能掩盖意外调用。ExpressionTasks 的 trait object 由 `Clients` 通过 `Box<dyn StructuredClient>` 独立持有，正文流程只接收不可变借用；底层 transport 的共享仍由 inference 生命周期决定。

Draft 与 revision 可使用不同模型。跨模型时，仅以可见文本传递消息，不复用原生签名；提交的原生响应归属于实际生成终稿的模型。世界读取、准备结果和最终提交仍遵守原有分支与事务边界。

本次接口迁移已同时更新生产配置、受影响测试和工具。历史模型测量不作为新配置的质量保证；未执行真实模型调用。REPL 的命令解析、执行和展示边界见 [命令行交互](cli.md)。

## 运行态配置与加载边界

运行态类型按职责归属：[`PlanningConfig`](../src/components/planning/config/mod.rs) 属于规划部件；[`WritingConfig`](../src/components/writing/config/mod.rs) 属于写作部件；[`ReviewConfig`、`AuditConfig`、`SingleReviewConfig` 与 `VerificationConfig`](../src/components/review/config/mod.rs) 及 [`RepetitionConfig`](../src/components/review/repetition.rs) 属于审校部件；[`TaskConfig`](../src/components/expression_tasks/config.rs) 属于 ExpressionTasks 部件；[`WorkflowConfig`](../src/orchestrator/config.rs) 属于编排层。`ReviewConfig` 保留本轮审校流程所需的重复修正及 ExpressionTasks 配置集合，表达任务的类型及加载边界仍由各能力自己拥有。领域目录及领域校验由所属组件内部模块持有。

共享的 [`TurnContext` 和 `HistorySelection`](../src/components/context.rs) 只表达已提交上下文、调用身份和明确的历史选择，不保存某项能力的模型设置、输入窗口或抽签策略。各能力选择自身输入；单项 `audit_request` 只接收 `AuditConfig` 和具名 `AuditInput`，`auditing::verify` 与 `auditing::check_revision_continuity` 只接收各自的 `VerificationConfig` 与 `SingleReviewConfig`。独立调用审校或写作无需准备 ExpressionTasks 配置。

[`StartupConfig<State>`](../src/config/startup.rs) 直接私有持有各项配置，构造 `Unchecked` 时逐项显式提供启动、业务与基础设施设置；构造时接收各所有者已经检查的业务配置，`check()` 只检查识别目录、关系对象与规划人物名册的跨配置约束以及功能客户端绑定。只有 `StartupChecked` 和 `StartupReady` 提供只读 getter，Ready 仅在库内部消费式拆解后交给 Orchestrator，CLI 通过 `Orchestrator::from_startup` 转移完整聚合。启动配置及其状态转换定义在私有 `config::startup` 子模块，文件加载器只能通过 `new → check` 构造；不能在 sibling 模块中用结构体字面量替换状态标签。Drama 配置及共享载荷同样集中在私有 `drama::config` 子模块，其它领域模块通过只读 getter 使用已检查配置。功能启用由规划模块的显式判定函数计算，启动配置仅提供调用入口。Orchestrator 持有已检查 workflow、Planning、初稿、返修和审校配置；Drama 与规划名册的配对证明由 Planning 自己保存。禁用 Drama 时加载结果为 `None`，不读取 Drama 的目录或指令资源；Background 使用规划自身的窗口和指令运行。

[`config::load`](../src/config/load.rs) 只负责入口选择和启动装配；[`config::files`](../src/config/files.rs) 只提供通用文件读取和 TOML 解码。规划文件契约与加载位于 [`components::planning::config::file`](../src/components/planning/config/file.rs)，写作文件契约与加载位于 [`components::writing::config::file`](../src/components/writing/config/file.rs)，审校文件聚合加载位于 [`components::review::config::file`](../src/components/review/config/file.rs)，ExpressionTasks 的 prompt 和规则加载位于 [`expression_tasks::config`](../src/components/expression_tasks/config.rs)。各模块声明自己的来源、窗口、开关和参数；所属组件接收解码数据并校验自己的领域规则。人物占位符替换及显式指令来源组合复用 [`components::prompt`](../src/components/prompt.rs)，没有自动追加的全局来源。

`RuntimeConfigFile::resolve(path, environment)` 读取其明确引用的三份业务文件，调用各所有者的加载入口，再装配启动配置。文件 DTO 在加载边界消费式转换；Planning 的联合解析在一份 DTO 内拆出各自独立的规划与 Drama 配置，Writing 的只读资源加载借用原 DTO，Review 的解析移动各项独立设置。成功配置只保留启动和执行需要的数据，不为工具保存业务文件来源路径。离线 Persona 和 Drama 的 `--config` 选择 planning 文件，Review 后端对比必须显式提供 `NEKOS_REVIEW_CONFIG` 选择 review 文件，工具自行加载，不从启动配置取回来源，其他生产重放通过 `NEKOS_CONFIG` 选择 runtime。各模块的文件 DTO 只位于加载边界，不作为业务执行时的全局配置包传递。

规划执行入口接收不可变的 `CheckedPlanningConfig`，它一起保存规划设置及可选的 `DramaConfig<ConfigChecked>`。`PlanningConfigFile::resolve_checked` 在文件加载边界检查名册、独立输入窗口、Drama 配对和所有启用任务的指令存在性；`WorldPlanningSession::new` 不再每轮检查这些静态条件，也不接受另一份可任意替换的指令表。角色占位符仍按当前会话在请求准备时渲染。需要独立编辑规划输入的工具使用原始配置加载接口，编辑后通过 `CheckedPlanningConfig::new` 重新检查。`DramaConfig` 直接拥有私有配置数据，`ConfigChecked` 独立拥有验证所绑定的人物名单，通过 getter 提供不可变借用；`CheckedPlanningConfig` 长期持有已检查配置，每轮 `WorldPlanningSession` 借用其中的 Drama 配置。需要独立副本时显式深克隆；编辑先消费为 `Unchecked`，重新 `check()` 才能取得人物名册证明，编辑副本不影响原配置。通用状态转换与不可变性约束见 [运行时架构](runtime-architecture.md#已验证状态的传递)。

运行态 Rust 名称与外部配置文件字段在当前版本（runtime v11、planning v8、writing v3、review v5）及 options v1 保持明确对应：如 `BackendSettings::OpenRouter { provider, … }` 对应文件中的 `backend = "openrouter"` 与 `provider`，`max_output_tokens = "unlimited"` 解析为 `None` 并在所有 HTTP provider 请求中省略输出上限字段；完整示例继续是所有值的权威来源。


Writing、Review 与 workflow 的原始配置分别经 `check()` 转为 `CheckedWritingConfig`、`CheckedReviewConfig` 与 `CheckedWorkflowConfig`；文件加载器直接返回相应的已检查形式。它们私有保存配置，只允许只读访问，不实现 `Deserialize` 或可变解引用；需要修改时消费为 `into_unchecked()`，改动后重新检查。启动聚合与执行管线继续使用这些已检查值，不重复验证写作指令、审校问题与窗口、表达任务参数或返修预算。Review 在配置边界依据显式 `AuditTask::Continuity` 绑定唯一审校位置，完整且有序的审校结果按该绑定取时间，不每轮重新扫描或检查数量；经过时间的模型值仍按结果契约校验。表达任务配置由 CheckedReviewConfig 的不可变边界持有；识别来源指纹与标签缓存的约束见[表达控制](expression-controls.md)。

静态配置检查只覆盖配置与绑定本身。存档兼容性、当前会话边界与时间、模型输出和原子提交继续在各自边界检查；最终 `CallOptions` 可以由本次请求改变，因此 inference 仍在每次调用时检查合并后的选项及后端适用性。transport 的独立构造入口继续验证自身资源和协议要求。这一调整不改变配置文件版本、模型设置、独立功能的配置值、抽样身份、存档格式或业务返修预算。

## 其他配置迁移

Facet 目录不再接受 `planner_interruptible`；方向和 Persona 活跃 facet 不产生人物硬保护。目录随运行时契约一并迁移，旧字段在当前配置中拒绝，历史存档仅在版本迁移边界移除。既有活动时间档位保持原值；activity_time 必须另显式配置 ordinary_activity_release_rate 和 player_activity_release_rate，两者均为有限正数且互不继承。推荐值分别为 1.0 和 0.5；小于1放开更慢，大于1更快，最大时长不变，场合不受其影响。缺失新参数的旧配置明确拒绝，不提供静默缺省。活动计时在存档迁移中保持不变。具体提案与活动规则见 [Drama 规划](drama-designer.md)。

移除 Planner Metrics 后，删除 runtime 的 `[planning.metrics]`、planning 的 `planner.instructions_files.metrics`、`planner.input_windows.metrics`，以及 `intervention.window`、`minimum_samples`、`persona_pressure`。旧字段明确拒绝；其他功能配置不继承或替代 Metrics 设置。配置版本保持原值，完整配置随代码更新；存档另按 v20 规则迁移。

## 表达任务迁移：runtime v5 / review v3

现有两个固定表达入口已由可配置任务实例替代；旧 runtime v4 / review v2 不能直接加载。runtime 删除 expression_frequency 和 expression_style，新增完整 `expression_tasks.<id>` 模型绑定；review 删除旧频率/风格及 recognition 段，新增 `[[expression_tasks]]`。字段、按回合统计、组规则、缓存与初始参数以 [表达控制](expression-controls.md) 为权威说明。每个任务及每条规则的配置均完整显式，不继承另一实例。禁用仍加载并校验规则资源与 Writer 模型匹配，但不准备模型客户端。

## CLI 环境隔离（runtime v9）

启用的 CLI 后端必须提供独立 `environment` 表：`profile_dir`、`work_dir`、`execution_path`、`allowed_exceptions` 均为必填。路径相对于 runtime 文件解析，执行路径必须非空。profile 与工作目录不得重叠，不同 backend 的 profile 不得重叠；工作目录的祖先不得包含 Git 仓库、Claude/Codex/Gemini 配置目录或 AGENTS.md/CLAUDE.md。完整示例见 runtime.toml。

CLI 从清空的环境启动，仅设置受管 HOME、XDG、TMPDIR、PATH 和对应 backend 的配置目录变量。profile 持久身份参与 backend 缓存身份；持久目录不随 worker 清理。Linux 下目录必须为私有权限，受管目录禁止符号链接。旧 v8 配置拒绝加载，迁移后必须在专属环境重新登录。

`allowed_exceptions` 接受 Claude/Codex 的 `managed-settings`，以及仅用于 Linux Antigravity 的 `shared-keyring`。后者仅显式传入 `DBUS_SESSION_BUS_ADDRESS`，不继承整套环境；缺少该变量报错，共享凭据下拒绝注销。检测到 `/etc/claude-code` 或 `/etc/codex` 而未声明机器策略例外时拒绝启动及复用。例外始终显示为部分隔离；实际版本与登录路径未经验证时不宣称完全隔离。CLI 暂未提供显式代理/CA 注入设置，清空环境后也不会继承这些变量。

四个 HTTP 后端各自必填 `proxy` 与 `tls`：`proxy = "none"` 表示直连，否则为显式代理 URL；`tls = { mode = "builtin" }` 使用编译进程序的根证书，`tls = { mode = "builtin-and-file", path = "…" }` 额外加载 PEM CA，路径相对于 runtime 文件。空 CA 文件拒绝，不能关闭证书或主机名验证。代理、根证书及额外 CA 内容参与配置身份；代理认证值不出现在配置 Debug 或解析错误中。配置变更需重新装配客户端。

CLI profile 的认证互斥、未完成标记及恢复流程见 [后端](backends.md) 与 [命令行](cli.md#后端专属环境操作)。程序文件更新会使已有客户端身份失效，需重新装配；文件身份检查不等于真实 CLI 能力认证。

# 显式配置与装配

配置按所有者组织：[runtime.toml](../../runtime.toml) 声明启动、基础设施、各功能模型绑定及 `[workflow]` 调度策略；[planning.toml](../../planning.toml) 声明规划与 Drama 的指令来源和策略；[writing.toml](../../writing.toml) 声明初稿与返修的指令来源和写作策略；[review.toml](../../review.toml) 声明审校、终验、重复修正与 ExpressionTasks 的指令来源和策略；[options.toml](../../options.toml) 声明按需建议选项的指令来源和生成策略。所有配置文件均显式给出完整取值，运行时不继承其他功能设置，也不自动补齐缺失项。

旧配置升级步骤见[配置迁移参考](../usage/configuration-migrations.md)。

## 启动与来源

```sh
cargo run -- --config runtime.toml
# 或通过环境变量指定配置文件
NEKOS_CONFIG=runtime.toml cargo run
```

CLI 仅接收配置文件路径，不再提供旧的 Writer、Corrector、Planner 等角色参数；旧配置字段与旧环境变量（如 `NEKOS_WRITER_*`）均直接报错。程序不自动读取 `.env`，需要本地凭据文件时由启动脚本显式导出（参照 [.env.example](../../.env.example)）。启动配置不再支持 `character_canon`，场景上下文统一由 scene 提供，空白 `:new` 会话不携带额外设定。

当前契约版本如下（旧世界存档须先通过独立 migrate 工具升级，主程序只读取当前版本）：

| 契约 | 当前版本 |
| --- | --- |
| `runtime.toml` | 13 |
| `planning.toml` | 10 |
| `writing.toml` | 3 |
| `review.toml` | 7 |
| `options.toml` | 1 |
| `prompts/review/argon-expression-rules.json` | 2 |
| `scenes/*.toml` | 2 |
| planning state | 28 |
| SQLite user_version | 8 |

配置版本与世界版本独立演进。数据库以及 `planning_config`、`writing_config`、`review_config`、`options_config` 路径相对于 runtime 配置文件解析；各业务配置的指令、提醒和目录路径相对于声明它的业务配置文件解析。`workflow.max_revision_rounds` 仅在 runtime 配置中声明。

[RuntimeConfigFile](../../src/config/load.rs) 将文件解析与凭据解析分离。凭据通过各 HTTP 后端的 `api_key_env` 显式引用环境变量，真实值不写入 Git、Debug 输出或错误诊断；未启用的功能不要求提供对应 HTTP 凭据。配置加载失败的错误链包含已知配置文件路径、字段名或功能绑定（从内存字符串解析时仅报告字段与位置）；凭据缺失时报告 `api_key_env` 指定的变量名，底层 I/O、TOML 和 inference 错误均保留在错误链中。

成功加载的 `StartupConfig` 不保留全局配置来源映射表，来源上下文在文件加载与错误边界附加。可用凭据仅保留其值；缺失凭据则以携带环境变量名的错误值表示，并在实际使用该后端时触发报错。

## 功能模型绑定

`draft`、`revision`、`verification`、`revision_continuity`、`repetition`、`expression_tasks.<id>` 分别声明独立的模型调用配置；`audits.<id>` 与 review 配置中的 `[[audits]].id` 一一对应。`id` 是稳定的审校实例标识，运行态通过 [`AuditId`](../../src/components/review/audit_id.rs) 表达；审校语义由独立的 `AuditTask` 决定。同一任务类型可配置多项审校，每项拥有独立的 ID、prompt、窗口与模型绑定。

`AuditId` 在解析时拒绝空串或纯空白，保留其余文本原值；审校列表拒绝重复 ID，启动装配要求审校 ID 与客户端表键完全匹配。内部客户端映射使用 `BTreeMap<AuditId, …>`，仅在日志、lane 与反馈文本边界转换为字符串。`PlanningTask` 同时唯一标识规划能力及其单份客户端绑定，规划映射按任务枚举索引。

`planning` 下分别配置 `background`、`persona`、`interaction`、`events`、`reactive_gate`、`environment_gate`、`wish_gate`、`input_constraints`、`characterizations`、`relationships`、`coupling`、`setups`、`comedy`、`payoff`、`comedy_review`、`comedy_revision`、`reactive_comedy`、`comedy_escalation`、`environment_design` 和 `wish_generation`。各任务相互独立，修改任一绑定不影响其他任务。

`ClientConfig` 表示未校验的客户端设置，私有持有模型名与 `BackendSettings`，提供只读 getter、显式构造、拆解及修改入口。`PreparedClient` 表示已校验并完成 transport 构造的客户端，仅提供只读访问与通用客户端装配入口；需要修改时通过 `into_config()` 转回 `ClientConfig`，修改后须重新准备。各后端变体携带各自适用的选项：

- CLI 变体携带 `CliSettings`，`thinking` 仅可为 `Backend` 或 `Enabled`，无输出上限字段。
- Gemini 变体携带 `HttpSettings`，无 `reasoning_effort`。
- OpenAI、OpenRouter 和 DeepSeek 携带 `reasoning_effort` 与 `HttpSettings`，其中仅 OpenRouter 携带 `provider`。

非空 `model`、适用后端的 `reasoning_effort` 与 OpenRouter `provider` 在启动校验、准备或独立客户端工厂边界检查。

文件态模型配置（`runtime v11`）按所选 `backend` 标签分派至严格结构体解码（均启用 `deny_unknown_fields`）：

| `backend` 标签值 | 必须显式写出的适用字段 | 明确拒绝的不适用字段 |
| --- | --- | --- |
| `"claude-code"` / `"antigravity"` / `"codex-app-server"` | `backend`、`model`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"`） | `provider`、`max_output_tokens` 及其他未知字段 |
| `"gemini"` | `backend`、`model`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | `reasoning_effort`、`provider` 及其他未知字段 |
| `"openai"` / `"deepseek"` | `backend`、`model`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | `provider` 及其他未知字段 |
| `"openrouter"` | `backend`、`model`（非空白）、`provider`（非空白）、`reasoning_effort`（非空白）、`thinking`（`"backend"` \| `"enabled"` \| `"disabled"`）、`max_output_tokens`（正整数或 `"unlimited"`） | 其他未知字段 |

`thinking = "backend"` 表示客户端不覆盖调用选项，由请求选项或后端默认行为处理；HTTP 后端的 `max_output_tokens = "unlimited"` 表示不发送输出上限字段，不可用省略字段或 `0` 代替。Writer 当前请求的 thinking 开关另在 Writer prompt 设置中给出，客户端显式 thinking 设置优先。`RuntimeConfigFile`、独立 `ClientConfig` 反序列化以及 `tools/` 中的配置解码均经过该分派边界；遇到旧版格式、缺失字段或多余字段时在启动副作用前直接报错，不自动降级或替换模型。

LLM 后端连接配置由 `LlmBackendsConfig` 汇总，按 `llm_backends.claude_code`、`antigravity`、`codex_app_server`、`gemini`、`openai`、`openrouter`、`deepseek` 分组，各自拥有独立类型和完整设置（HTTP 后端的 `max_attempts` 也分别配置）。

每个后端表均须显式提供布尔值 `enabled`：

- `enabled = false`：禁止填写连接设置，也不读取该后端的凭据环境变量，解析后表示为 `None`。若某启用功能绑定了已禁用后端，启动校验直接报错。
- `enabled = true`：须填写完整连接设置，解析后表示为 `Some`。CLI 后端要求非空白 `bin` 及正整数 `turn_timeout_seconds`（Antigravity 另须显式填写正整数 `init_timeout_seconds`；`codex_app_server.cache_read_ratio` 须为 `[0, 1]` 内的有限浮点数）；HTTP 后端要求非空白 `api_base` 与 `max_attempts >= 1`，Gemini 的 `proxy` 须为 `"none"` 或有效代理 URL。已启用但未使用的 HTTP 后端仍会解析其设置与凭据来源，实际凭据可为空。

[runtime.toml](../../runtime.toml) 提供各后端的推荐配置（默认启用当前功能使用的 Antigravity 和 Codex）。禁用某后端时，功能模型绑定中仍保留其 `backend` 字段。

进程日志使用 `[logging]` 的 `filter`。文件态 `LoggingConfigFile` 在 `resolve` 时一次性解析为 `LoggingConfig.filter`（`EnvFilter`），无效过滤表达式在加载时报错。日常交互推荐设置为 `logging.filter = "nekos=warn"`，调试时可设为 `nekos=info` 或 `nekos=debug`。

### Drama 与关系配置边界

- **Facet 喜剧**：`[drama_designer.event_designer.facet_comedy]` 显式填写 `enabled` 与 `probability`（`[0, 1]` 有限浮点数，推荐值见 [planning.toml](../../planning.toml)）。[drama-facets.json](../../prompts/drama-facets.json) 中显式声明 `comedy_eligible = true` 的新 actor/facet 会独立触发抽取。禁用 `facet_comedy` 时不装配 `comedy`、`comedy_review`、`comedy_revision` 客户端；`comedy_review_enabled = false` 时仅跳过 `comedy_review` 与 `comedy_revision`；`setups`/`payoff` 保持独立。详见[喜剧机会](../behavior/creative.md#facet-喜剧机会)。
- **反应式吐槽与连续笑点**：[runtime.toml](../../runtime.toml) 配置 `[planning.reactive_gate]`、`[planning.reactive_comedy]` 与 `[planning.comedy_escalation]` 绑定；[planning.toml](../../planning.toml) 在 `[planner.instructions_files]` 与 `[planner.input_windows]` 配置 `reactive_gate`，并在 `[drama_designer.event_designer]` 下配置 `reactive_comedy`（`enabled`、`probability`、`candidate_count >= 1`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`）与 `comedy_escalation`（`enabled`、`soft_beats >= 2`、`hard_max_beats >= soft_beats`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`）。禁用 `drama_designer` 或对应功能时不装配相应客户端，但仍校验配置文件字段。
- **独立关系取向**：`[relationship_characterizations]` 显式声明 `enabled`、`base_probability`、`missed_probability_step`、`candidate_catalog_file`、`group_catalog_file`（推荐值见 [planning.toml](../../planning.toml)），并配备独立的 `planner.instructions_files.relationships`、`planner.input_windows.relationships` 与 `[planning.relationships]` 模型绑定。关系候选目录与普通人物特质目录可引用同一数据文件，但各自独立声明与加载；该能力可在普通 Drama 关闭时独立运行。
- **人物特质偏好概率**：`[drama_designer]` 显式声明 `characterization_preference_probability`（`[0, 1]` 有限浮点数，推荐值 `0.65`），即使相关功能禁用也不可省略。详见[人物特质与关系取向](../behavior/relationships.md#characterization)。
- **环境多样性**：[runtime.toml](../../runtime.toml) 配置 `[planning.environment_gate]` 与 `[planning.environment_design]` 模型绑定；[planning.toml](../../planning.toml) 配置 `environment_gate` 指令与窗口，并在 `[drama_designer.event_designer]` 下配置 `environment` 表（`enabled`、`entry_probability`、`offbeat_probability`、`turn_pressure`、`minute_cap`、`minutes_per_pressure`、`probability_divisor`、`cooldown_turns`、`dedup_window`、`candidate_count >= 1`、`recent_events`、`history_window`、`timeout_seconds >= 1`、`instructions_files`）。禁用时不装配客户端与凭据，但仍校验配置字段与指令文件存在性。
- **待机人物愿望**：[runtime.toml](../../runtime.toml) 独立配置 `[planning.wish_generation]` 与 `[planning.wish_gate]` 模型绑定；[planning.toml](../../planning.toml)（v10）在 `[planner.instructions_files]` 与 `[planner.input_windows]` 配置 `wish_gate`，并在 `[drama_designer.event_designer.wish]` 下显式配置 `enabled`、`target_pool_size >= 1`、`max_dormant_wishes >= target_pool_size`、`max_dormant_turns >= 1`、`max_unperformed_attempts >= 1`、`generation_cooldown_turns`、`surface_cooldown_turns`、`dedup_window >= 1`、`turn_pressure`、`minute_cap`、`minutes_per_pressure`、`probability_divisor`、`recent_events`、`history_window`、`timeout_seconds >= 1` 与 `instructions_files`，同时在独立子表 `[drama_designer.event_designer.wish.partner_selection]` 声明搭档选择策略（`uniform` 或 `core_partner_bias`，均独立必填 `include_player` 与 `allow_solo`，不继承 `intervention.counterpart_selection`）。[drama-facets.json](../../prompts/drama-facets.json) 为每条 facet 显式必填 `wish_eligible: bool`。禁用时不装配客户端，但仍校验全部配置字段、配对与指令文件。
- **普通选角对象偏置**：`[drama_designer.intervention.counterpart_selection]` 显式选择 `mode = "uniform"` 或 `mode = "core_partner_bias"`。`uniform` 仅含 `mode`；`core_partner_bias` 必填 `partner_pairs`（每项为两个名册内人物，不允许自配对、重复配对或一对多，空表表示不指定核心对象）、`include_player` 与 `core_share`（严格位于 `(0, 0.5)` 且最多六位小数，加载时转换为约分整数比例并校验总权重不溢出 `u64`）。启用时 `DramaConfig::check` 会在名册边界建立双向索引；概率公式见[普通选角](../behavior/planning-and-casting.md)。
- **按需建议选项**：[options.toml](../../options.toml)（`version = 1`）独立声明 `enabled`、`option_count`（`1..=8`）、`history_window`（`"full"` 或 `1..=1000`）、`recent_events`、`thinking_enabled`、`protocol_repair_attempts`（`0..=3`）与 `instructions_files`。`runtime.toml` 配置 `options_config` 与 `[options]` 绑定；即使 `enabled = false`，启动仍校验 `options.toml` 与指令文件，但不准备 `[options]` 客户端。

## Prompt 与上下文

各功能的 `instructions_files` 显式列出输入来源。共同人物指南可作为共享数据源被显式引用；运行时不自动拼接全局指令，也不从合并文件按标题提取片段。提案否决协议分别维护在各项审校、终验与返修连续性检查的指令文件中；识别任务的输出与证据范围说明位于各自的规划指令文件中。规划指令位于 [prompts/planning/](../../prompts/planning)，审校、终验及 ExpressionTasks 指令位于 [prompts/review/](../../prompts/review)。

各项审校、终验及返修连续性检查的 `history_window` 独立配置（`"full"` 表示完整已提交历史，正整数表示最近回合数），并显式声明 `task_instructions_files`（附加在共享上下文与待审候选之后的专项任务指令，不需要时写 `[]`）及 `ephemeral_base_scope`（`"none"` 或共享基线作用域名称，如 `"review_full"`，用于支持 `ephemeral fork` 的后端按 `instructions` 与 `schema` 指纹共享已提交历史前缀）；每项 `[[audits]]` 还显式声明 `world`（`"none"` 或 `"review"`），决定是否向该审校附加世界状态与提案目录。`codex-app-server` 的 `developerInstructions` 固定为 `Return only the structured result. No tools.`。ExpressionTasks 每个实例显式声明独立的 `context`、`prompt`、精确匹配初稿模型的 `writer_model` 及规则集，与 runtime 的 `expression_tasks.<id>` 精确对应。个人与组统计窗口属于规则参数，详见[表达控制](../behavior/expression-controls.md)。

重复修正由 review 文件中的 `[repetition]` 显式声明 `enabled`、`actors`（非空、无重复、无空白，启用规划时须属于名册）、`instructions_files`、`recent_window`、`focus_window` 和 `replay_window`（满足 `1 <= focus_window <= recent_window <= replay_window <= 1000`）。禁用时仍校验配置与资源，但不装配客户端。保护条件与 SOFT 返修契约见[正文重复修正](../behavior/repetition.md)。

`planner.input_windows` 分别定义各规划功能的近期上下文窗口（`0` 表示不额外添加近期正文）。未处理事件与互动记录属于必要输入，不会因窗口限制被截断；事件任务的 `event_turns` 始终只标记尚未识别的事实。Persona 证据始终仅来自已提交历史，不受 Characterization 开关影响；侧面降重仅使用实际正文出现次数（由 `intervention.diversity.appearance_window` 控制窗口）。

Comedy、Setups、Payoff 各自独立配置指令、候选数、近期事件数、历史窗口与超时时间。Payoff（[planning.toml](../../planning.toml) v11）另显式配置 `empty_backoff_turns`（返回空候选 `[]` 后的单 hook 退避轮数，推荐 `3`）与 `ordinary_priority_pressure`（大于 `0` 的有限浮点数，普通抽签压力达到该阈值时优先于 Payoff，推荐 `6.0`），允许返回 `0..=candidate_count` 条候选；Comedy 允许返回 `0..=candidate_count` 条 `ComedyOpening` 候选（推荐值见 [planning.toml](../../planning.toml)）。`opening_review`（`comedy_review`）与 `opening_revision`（`comedy_revision`）处理单条选定的 `ComedyOpening`，不配置 `candidate_count`。Workflow 的 Writer 返修预算由 `workflow.max_revision_rounds` 声明，范围为 `1..=10`。

Relationships 的近期机会、正文实现待办与当前玩家约束各有明确用途：当前输入仅检查本轮独立关系取向的禁止条件，新提交正文批次独立于近期窗口完整处理。

各功能是否执行由自身的 `enabled` 开关及 workflow 条件决定。禁用表达风格、关闭回合提醒与按分支固定抽样分别以 `enabled = false`、`turn_reminder_file = "none"`、`sampling_seed = "branch"` 显式表示。

## 装配与持久状态

加载配置后返回 [StartupConfig<StartupChecked>](../../src/config/startup.rs)，其中已校验功能绑定、客户端设置与后端依赖，并私有持有后端连接配置与客户端设置。调用 `prepare()` 会基于同一份已校验配置为每个启用功能创建 transport，并将成功准备的客户端拆分为原配置与 `PreparedBinding`，返回 `StartupConfig<StartupReady>`。完整 `ClientConfig` 仅在启动配置中保留一份，`ClientBindings` 仅持有不可编辑的 transport 与调用选项。全部准备成功后 CLI 才打开数据库（初始化空库或校验已有库布局）。随后 `Orchestrator::from_startup(storage, ready)` 将已准备客户端装配为 `ConfiguredClient<InferenceClient>`，不重复校验名册、窗口、指令或绑定表，也不依赖 Clap `Args`。

独立工具使用[客户端工厂](../../src/config/client.rs) `prepare_client(config: ClientConfig, backends: &LlmBackendsConfig) -> Result<PreparedClient>`，在单次操作内完成指定绑定的校验与 transport 构造。`ClientConfig` 与 `PreparedClient` 均不持有或借用整份后端配置。若实验工具直接使用启动配置中未修改的绑定，可通过 `StartupConfig<StartupChecked>::prepare_selected_client(StartupClient)` 仅构造所选 transport；若修改了模型、后端或选项，须重新调用 `prepare_client`。

[Clients<W, R, P>](../../src/orchestrator/clients.rs) 按值持有 Writer、Review 与 Planning 的泛型客户端，调用时仅借用。Planning 工厂返回 `ConfiguredClient<InferenceClient>`；`Orchestrator::new` 在库调用边界一次性校验所有已启用 Planning 任务、审校 ID 匹配、重复修正名册归属及 ExpressionTasks 配置与名册归属，之后由 Orchestrator 私有持有。`with_planning_client` 仅插入或替换客户端。ExpressionTasks 的 trait object 由 `Clients` 通过 `Box<dyn StructuredClient>` 持有，正文流程仅接收不可变借用。

Draft 与 revision 可使用不同模型；跨模型时仅传递可见文本，不复用原生签名，提交的原生响应归属于实际生成终稿的模型。REPL 命令解析、执行与展示边界见[命令行交互](../usage/cli.md)。

## 运行态配置与加载边界

运行态配置类型按职责归属各组件：

- [`PlanningConfig`](../../src/components/planning/config/mod.rs)（规划）、[`WritingConfig`](../../src/components/writing/config/mod.rs)（写作）、[`ReviewConfig` / `AuditConfig` / `SingleReviewConfig` / `VerificationConfig`](../../src/components/review/config/mod.rs) 与 [`RepetitionConfig`](../../src/components/review/repetition.rs)（审校与重复修正）、[`TaskConfig`](../../src/components/expression_tasks/config.rs)（ExpressionTasks）、[`WorkflowConfig`](../../src/orchestrator/config.rs)（编排层）。
- 共享的 [`TurnContext` 与 `HistorySelection`](../../src/components/context.rs) 仅表达已提交上下文、调用标识与历史范围选择，不携带模型设置、输入窗口或抽签策略。

[`StartupConfig<State>`](../../src/config/startup.rs) 在私有 `config::startup` 子模块中定义状态转换，构造 `Unchecked` 时接收各组件已校验的业务配置，`check()` 负责跨配置的名册一致性与客户端绑定校验。`StartupChecked` 与 `StartupReady` 仅提供只读访问。Drama 配置集中在私有 `drama::config` 子模块，禁用 Drama 时加载结果为 `None`，不读取 Drama 目录或指令资源。

[`config::load`](../../src/config/load.rs) 负责入口选择与启动装配，[`config::files`](../../src/config/files.rs) 提供文件读取与 TOML 解码，各组件的配置文件契约与领域校验位于各自模块（[`components::planning::config::file`](../../src/components/planning/config/file.rs)、[`components::writing::config::file`](../../src/components/writing/config/file.rs)、[`components::review::config::file`](../../src/components/review/config/file.rs)、[`expression_tasks::config`](../../src/components/expression_tasks/config.rs)）。人物占位符替换与指令来源组合复用 [`components::prompt`](../../src/components/prompt.rs)。

`RuntimeConfigFile::resolve(path, environment)` 读取引用的业务配置文件并调用各组件加载入口。文件 DTO 仅存在于加载边界，不向运行期传递。离线 Persona/Drama 工具通过 `--config` 指定 planning 文件，Review 后端对比工具通过 `NEKOS_REVIEW_CONFIG` 指定 review 文件，其他生产重放工具通过 `NEKOS_CONFIG` 指定 runtime 文件。

规划执行入口接收不可变的 `CheckedPlanningConfig`（包含规划设置及可选的 `DramaConfig<ConfigChecked>`）。`PlanningConfigFile::resolve_checked` 在加载边界完成名册、输入窗口、Drama 配对与指令存在性检查，`WorldPlanningSession::new` 不再每轮重复检查。需要编辑规划输入的工具可先将配置转回 `Unchecked`，修改后通过 `CheckedPlanningConfig::new` 重新校验。Writing、Review 与 workflow 配置同样在加载边界转为不可变的 `CheckedWritingConfig`、`CheckedReviewConfig` 与 `CheckedWorkflowConfig`（修改时通过 `into_unchecked()` 转回再重检）。Review 在配置边界依据 `AuditTask::Continuity` 绑定唯一连续性审校位置，运行时直接按该位置读取经过时间。

静态配置检查仅覆盖配置与绑定本身；存档兼容性、会话边界、模型输出与原子提交在各自边界校验，`CallOptions` 则由 inference 在每次调用时结合后端能力校验。

## 活动许可配置

Facet 目录不接受 `planner_interruptible`，方向与 Persona 活跃 facet 不产生人物硬保护。`activity_time` 须显式配置 `ordinary_activity_release_rate` 与 `player_activity_release_rate`（均为有限正数，推荐值分别为 `1.0` 和 `0.5`；小于 1 放开更慢，大于 1 更快，最大时长不变，场合不受影响）。已确认活动计时在存档迁移中保留，待复核旧活动处理见[存储迁移](../usage/storage-migrations.md)，活动规则见[Drama 规划](../behavior/planning-and-casting.md)。

## 后端环境与网络配置

启用的 CLI 后端须提供独立的 `environment` 表，必填 `profile_dir`、`work_dir`、`execution_path`（非空）与 `allowed_exceptions`（路径相对于 runtime 文件解析）。`profile_dir` 与工作目录不可重叠，不同 backend 的 `profile_dir` 不可重叠，工作目录祖先不可包含 Git 仓库、Claude/Codex/Gemini 配置目录或 `AGENTS.md`/`CLAUDE.md`。

CLI 子进程从清空的环境启动，仅注入受管的 `HOME`、`XDG`、`TMPDIR`、`PATH` 及对应 backend 的配置目录变量。`profile_dir` 路径参与 backend 缓存键计算，且不随 worker 清理。Linux 下受管目录须为私有权限且禁止符号链接。

`allowed_exceptions` 支持 Claude/Codex 的 `managed-settings` 以及仅用于 Linux Antigravity 的 `shared-keyring`（后者仅显式透传 `DBUS_SESSION_BUS_ADDRESS`，缺失时报错且共享凭据下拒绝注销）。检测到 `/etc/claude-code` 或 `/etc/codex` 而未声明机器策略例外时拒绝启动及复用。所有例外在状态中均标示为部分隔离。

四个 HTTP 后端各自必填 `proxy`（`"none"` 表示直连，或显式代理 URL），并统一使用内置根证书、禁用环境代理，验证证书链与主机名。代理配置参与配置指纹计算，代理认证信息不出现在 Debug 输出或报错中；CLI 后端通过清空环境不继承外部代理，不单独配置 `proxy` 或 `tls`。

CLI profile 的认证互斥、未完成标记及恢复流程见[模型后端](backends.md)与[命令行](../usage/cli.md#后端专属环境操作)。程序可执行文件更新会使已有客户端标识失效，须重新装配客户端。

# 显式配置与装配

当前配置分为 [runtime.toml](../runtime.toml)（启动、基础设施及各功能模型调用）和 [prompts.toml](../prompts.toml)（prompt 来源与业务策略）。两份文件提供完整取值；运行时不继承其他功能，也不补齐缺失配置。

## 启动与来源

```sh
cargo run -- --config runtime.toml
# 或显式选择环境变量入口
NEKOS_CONFIG=runtime.toml cargo run
```

CLI 只选择配置文件，不再提供旧的 Writer、Corrector、Planner 等角色参数。旧配置字段和旧参数明确报错，没有兼容别名。程序不自动读取 `.env`，也不再使用旧的 `NEKOS_WRITER_*` 等角色环境变量。需要本地凭据文件时，由启动脚本显式导出；可参照 [.env.example](../.env.example)。

`runtime.toml` 的版本为 3，prompt 配置为 17；世界存档仍为 v16。配置版本与世界版本各自演进。路径相对于声明它的配置文件解析：数据库和 prompt 配置路径相对于 runtime 文件，prompt/目录路径相对于 prompt 配置文件。

[RuntimeConfigFile](../src/config/load.rs) 将文件解析与凭据解析分开。凭据通过各 HTTP 后端的 `api_key_env` 明确引用环境变量，真实值不写入 Git，也不进入 Debug 或错误诊断。未启用功能不要求其 HTTP 凭据。配置来源只用于错误诊断：加载失败的错误链携带已知配置文件路径、字段或功能绑定；凭据缺失时报告 `api_key_env` 实际指定的变量名；直接解析内存字符串只报告字段/位置，不虚构文件路径。底层 I/O、TOML 和 inference 错误保留在错误链中。配置不进行隐式覆盖或继承。

成功加载的 `StartupConfig` 不保存通用来源表。当前没有生产查询需求，因此不维护手写字段清单，也不采用逐字段记录或派生宏自动记录；来源上下文在错误产生和文件加载边界附加。可用凭据只保留值；缺失凭据由携带实际环境变量名的错误值表示，只有使用该后端时才触发，供启动校验和实验工具共用。错误值保存定位信息，可用值不保留环境变量来源。此变更不改变 runtime v3 文件格式。

## 功能模型绑定

`draft`、`revision`、`verification`、`revision_continuity`、`balance`、`voice` 分别声明模型调用配置；`audits.<name>` 与 prompt 配置中的审校名称一一对应。名称用于配置身份，审校语义仍由显式 `task` 决定。

`planning` 下分别配置 `background`、`persona`、`interaction`、`events`、`metrics`、`characterizations`、`coupling`、`setups`、`opening`、`payoff`、`opening_review` 和 `opening_revision`。没有 Persona→Assessment→Planner 回退，也没有 Designer 或 Corrector 模型组的间接继承。修改一项绑定不会修改另一项。

每项模型配置明确写出 backend、model、reasoning_effort、thinking、provider 和 max_output_tokens。`thinking` 为 `enabled`、`disabled` 或 `backend`；后者表示该客户端不强制覆盖调用选项，由显式请求选项或后端协议处理。`provider = ""` 表示该功能没有 OpenRouter provider；选择 OpenRouter 时必须填写。`max_output_tokens = 0` 明确表示不发送输出上限选项。不支持的选项报错，不换模型或降级。

Writer 当前请求的 thinking 开关另在各自的 Writer prompt 设置中明确给出；客户端显式 thinking 设置优先于该请求设置。不要把两者理解为其他功能的默认值。Gemini 的 `reasoning_effort` 必须明确为 `"none"`，使用 thinking 设置；不能填写一个会被忽略的 effort。其他选项的适用范围以具体后端契约为准。

LLM 后端连接配置由 `LlmBackendsConfig` 汇总，按 `llm_backends.claude_code`、`antigravity`、`codex_app_server`、`gemini`、`openai`、`openrouter`、`deepseek` 分组，各自拥有独立类型和完整设置。HTTP 后端的 `max_attempts` 分别配置，即使值相同也不共享或继承。功能模型选择仍由各自的 `ClientConfig` 声明。

每个后端表都必须显式提供布尔值 `enabled`。禁用时只允许 `enabled = false`，不要求连接设置，也不读取该后端的凭据环境变量；启用时填写 `enabled = true` 和完整连接设置，缺失或未知字段均报错。文件解析后，禁用后端表示为 `None`，启用后端表示为 `Some`。只对启用功能所选后端要求可用配置和实际凭据；选到禁用后端会在启动校验时明确失败，不自动启用、切换或回退。已启用但未使用的 HTTP 后端仍解析其显式设置与凭据来源，实际凭据可为空。

[runtime.toml](../runtime.toml) 提供各后端的推荐设置，默认只启用当前功能使用的 Antigravity 和 Codex；实验选择其他后端前须显式启用其完整设置。禁用不等于从功能模型绑定中删除 backend 字段。

进程日志独立使用 `[logging]` 的 `filter`。文件态 `LoggingConfigFile` 保留字符串，`resolve` 将其解析一次后存入运行态 `LoggingConfig.filter`（`EnvFilter`）；CLI 和工具入口直接使用已解析的过滤器初始化日志设施。无效过滤表达式在配置加载时定位到 `logging.filter`。

旧版本及旧配置结构不再接受。迁移至版本 3 时：将日志移至 `logging.filter`；将后端连接字段移至各自后端表，去掉字段名的后端前缀（如 `codex_bin` → `llm_backends.codex_app_server.bin`）；将原来共享的 `max_attempts` 分别显式填写到各启用 HTTP 后端；每个后端明确填写 `enabled`，禁用表移除其余字段。

## Prompt 与上下文

每个功能的 `instructions_files` 显式列出其输入来源。共同人物指南可作为共同知识被逐项引用；没有全局指令自动拼接，也不再从合并 prompt 按 Markdown 标题提取任务。提案否决协议分别维护在各项审校、终验和返修后 continuity 自身的指令文件中；运行时不检查文本是否包含某段共享指令，也不自动补入。识别任务的输出和证据范围说明同样位于各自的规划指令文件。规划指令位于 [prompts/planning/](../prompts/planning/)，审校、终验及 Balance 指令位于 [prompts/review/](../prompts/review/)。

各项审校、终验及返修后 continuity 的 `history_window` 独立配置：`"full"` 表示完整已提交历史，正整数表示最近回合窗口。Balance 识别拥有自己的近期窗口；Voice 与 Balance 的频率统计窗口也分别配置。Voice 的模型绑定为 `runtime.toml` 的 `[voice]`，指令和识别问题在 `corrector.voice_recognition` 明确声明；它不再是人物审校的返回字段，也不要求配置某项 character 审校。

规划的 `intervention.window` 只定义指标统计所需范围；`input_windows` 分别定义各功能的近期上下文。`0` 明确表示不额外添加近期正文。未处理事件、互动记录和指标证据属于必要输入，不会为了满足近期窗口而被截掉；事件任务的 `event_turns` 始终只标记尚未识别的事实，额外上下文不会扩大处理范围。Actor 抽取历史与 facet 抽取历史分别由 `actor_history_window`、`facet_history_window` 控制。

Opening、Setups、Payoff、Opening review 和 Opening revision 各有指令、候选数量、近期事件数、历史窗口及期限。Review/revision 处理已经选定的一项 opening，候选数量必须为 1。Opening 的候选数量不再改变 Setups 或 Payoff。Workflow 的 Writer 返修预算由 `workflow.max_revision_rounds` 明确给出，范围为 1..10。

各功能自身的 `enabled` 开关及 workflow 条件决定是否执行；配置缺失不会被当作关闭开关。表达风格禁用、无回合提醒及按分支抽样分别以 `enabled = false`、`turn_reminder_file = "none"`、`sampling_seed = "branch"` 明确表示。

启用 Voice 且初稿包含可识别的香草发言时，会增加一次独立的 Voice 模型调用，与审校和 Balance 并行。没有相应发言则不调用。频率判断仍由原有领域规则完成；拆分改变模型调用数量，不代表识别质量已经实测改善。

## 装配与持久状态

加载返回 [StartupConfig<StartupChecked>](../src/config/mod.rs)，已检查功能绑定及各启用客户端的配置，并固定 backend 配置作用域。`prepare()` 消费该状态，构造并保留每个启用功能的 transport，返回 `StartupConfig<StartupReady>`；全部成功后 CLI 才创建或迁移数据库，再将已准备客户端装配为业务 adapter。装配不再次检查同一配置或丢弃并重建 transport，不依赖 Clap `Args`，也不再次读取全局环境。[客户端工厂](../src/config/client.rs)供 CLI 和工具复用；实验修改裸 `ClientSettings` 后需要重新 `check → prepare`。启用功能缺少客户端会明确失败。

[Clients](../src/orchestrator/clients.rs) 将具体功能绑定到客户端。Workflow 调度时直接选择该绑定，诊断记录实际使用的 backend/model。库调用方也须显式提供各项绑定；测试中复用同一个 double 属于 fixture 的明确安排，不是生产 fallback。

Draft 与 revision 可使用不同模型。跨模型时，仅以可见文本传递消息，不复用原生签名；提交的原生响应归属于实际生成终稿的模型。世界读取、准备结果和最终提交仍遵守原有分支与事务边界。

本次接口迁移已同时更新生产配置、受影响测试和工具。历史模型测量不作为新配置的质量保证；未执行真实模型调用。REPL 的命令解析、执行和展示边界见 [命令行交互](cli.md)。

## 运行态配置与加载边界

`BehaviorConfig` 表达按功能独立的运行态策略和指令；`ReviewConfig` 分别持有 audits、verification、Voice 和 Balance 设置。`load_from_str(source, base_dir)` 会解析文件并解析外部来源，名称明确表达 I/O。Balance 和表达目录的文件读取、相对路径与来源错误在 `config::catalogs` 完成，domain 接收已解码目录并校验领域规则。启动绑定由 `StartupConfig<Unchecked>::check()` 检查自身持有的配置，路径字段称为 `prompt_config_path`；功能启用判断属于 `BehaviorConfig`。Drama 配置在 prompt 加载边界与人物名册一起转换为 `DramaConfig<ConfigChecked>`，orchestrator 接收该状态，只确认名册与其 planner 一致，不重新验证单项配置。通用状态转换与不可变性约束见 [运行时架构](runtime-architecture.md#已验证状态的传递)。

内部 Rust 名称改变不改变配置文件形状：例如 `suggested_options_enabled` 对应原 `options_enabled`，`cast_size_weights` 对应原 `cast_weights`，`openrouter_provider` 对应原 `provider`。配置版本仍为 v17/runtime v3；完整示例继续是所有值的权威来源。零输出上限解析为 None，在所有 HTTP provider 请求中均不发送上限字段。

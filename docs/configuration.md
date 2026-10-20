# 显式配置与装配

当前配置分为 [runtime.toml](../runtime.toml)（启动、基础设施及各功能模型调用）和 [prompts.toml](../prompts.toml)（prompt 来源与业务策略）。两份文件提供完整取值；运行时不继承其他功能，也不补齐缺失配置。

## 启动与来源

```sh
cargo run -- --config runtime.toml
# 或显式选择环境变量入口
NEKOS_CONFIG=runtime.toml cargo run
```

CLI 只选择配置文件，不再提供旧的 Writer、Corrector、Planner 等角色参数。旧配置字段和旧参数明确报错，没有兼容别名。程序不自动读取 `.env`，也不再使用旧的 `NEKOS_WRITER_*` 等角色环境变量。需要本地凭据文件时，由启动脚本显式导出；可参照 [.env.example](../.env.example)。

`runtime.toml` 的版本为 1，prompt 配置为 17；世界存档仍为 v16。配置版本与世界版本各自演进。路径相对于声明它的配置文件解析：数据库和 prompt 配置路径相对于 runtime 文件，prompt/目录路径相对于 prompt 配置文件。

[RuntimeFile](../src/config/load.rs) 将文件解析与凭据解析分开。凭据通过 `*_api_key_env` 明确引用环境变量，真实值不写入 Git，也不进入 Debug 或来源记录。未启用功能不要求其 HTTP 凭据。配置来源记录文件路径、字段或环境变量名。

## 功能模型绑定

`draft`、`revision`、`verification`、`revision_continuity`、`balance`、`voice` 分别声明模型调用配置；`audits.<name>` 与 prompt 配置中的审校名称一一对应。名称用于配置身份，审校语义仍由显式 `task` 决定。

`planning` 下分别配置 `background`、`persona`、`interaction`、`events`、`metrics`、`characterizations`、`coupling`、`setups`、`opening`、`payoff`、`opening_review` 和 `opening_revision`。没有 Persona→Assessment→Planner 回退，也没有 Designer 或 Corrector 模型组的间接继承。修改一项绑定不会修改另一项。

每项模型配置明确写出 backend、model、reasoning_effort、thinking、provider 和 max_output_tokens。`thinking` 为 `enabled`、`disabled` 或 `backend`；后者表示该客户端不强制覆盖调用选项，由显式请求选项或后端协议处理。`provider = ""` 表示该功能没有 OpenRouter provider；选择 OpenRouter 时必须填写。`max_output_tokens = 0` 明确表示不发送输出上限选项。不支持的选项报错，不换模型或降级。

Writer 当前请求的 thinking 开关另在各自的 Writer prompt 设置中明确给出；客户端显式 thinking 设置优先于该请求设置。不要把两者理解为其他功能的默认值。Gemini 的 `reasoning_effort` 必须明确为 `"none"`，使用 thinking 设置；不能填写一个会被忽略的 effort。其他选项的适用范围以具体后端契约为准。

基础设施设置在 `infrastructure` 声明。provider 凭据、API 地址、CLI binary、HTTP 重试次数及后端轮换参数属于共同设施；模型与功能策略不放进这组。日志过滤也明确由 `log_filter` 给出。

## Prompt 与上下文

每个功能的 `instructions_files` 显式列出其输入来源。共同人物指南可作为共同知识被逐项引用；没有全局指令自动拼接，也不再从合并 prompt 按 Markdown 标题提取任务。提案否决协议分别维护在各项审校、终验和返修后 continuity 自身的指令文件中；运行时不检查文本是否包含某段共享指令，也不自动补入。识别任务的输出和证据范围说明同样位于各自的规划指令文件。规划指令位于 [prompts/planning/](../prompts/planning/)，审校、终验及 Balance 指令位于 [prompts/review/](../prompts/review/)。

各项审校、终验及返修后 continuity 的 `history_window` 独立配置：`"full"` 表示完整已提交历史，正整数表示最近回合窗口。Balance 识别拥有自己的近期窗口；Voice 与 Balance 的频率统计窗口也分别配置。Voice 的模型绑定为 `runtime.toml` 的 `[voice]`，指令和识别问题在 `corrector.voice_recognition` 明确声明；它不再是人物审校的返回字段，也不要求配置某项 character 审校。

规划的 `intervention.window` 只定义指标统计所需范围；`input_windows` 分别定义各功能的近期上下文。`0` 明确表示不额外添加近期正文。未处理事件、互动记录和指标证据属于必要输入，不会为了满足近期窗口而被截掉；事件任务的 `event_turns` 始终只标记尚未识别的事实，额外上下文不会扩大处理范围。Actor 抽取历史与 facet 抽取历史分别由 `actor_history_window`、`facet_history_window` 控制。

Opening、Setups、Payoff、Opening review 和 Opening revision 各有指令、候选数量、近期事件数、历史窗口及期限。Review/revision 处理已经选定的一项 opening，候选数量必须为 1。Opening 的候选数量不再改变 Setups 或 Payoff。Workflow 的 Writer 返修预算由 `workflow.max_revision_rounds` 明确给出，范围为 1..10。

各功能自身的 `enabled` 开关及 workflow 条件决定是否执行；配置缺失不会被当作关闭开关。表达风格禁用、无回合提醒及按分支抽样分别以 `enabled = false`、`turn_reminder_file = "none"`、`sampling_seed = "branch"` 明确表示。

启用 Voice 且初稿包含可识别的香草发言时，会增加一次独立的 Voice 模型调用，与审校和 Balance 并行。没有相应发言则不调用。频率判断仍由原有领域规则完成；拆分改变模型调用数量，不代表识别质量已经实测改善。

## 装配与持久状态

装配接收 [StartupConfig](../src/config/mod.rs)，不依赖 Clap `Args`，也不再次读取全局环境。[客户端工厂](../src/config/client.rs)供 CLI 和工具复用。启动先验证配置及选项、检查 transport 构造，再创建或迁移数据库；启用功能缺少客户端会明确失败。

[Clients](../src/orchestrator/clients.rs) 将具体功能绑定到客户端。Workflow 调度时直接选择该绑定，诊断记录实际使用的 backend/model。库调用方也须显式提供各项绑定；测试中复用同一个 double 属于 fixture 的明确安排，不是生产 fallback。

Draft 与 revision 可使用不同模型。跨模型时，仅以可见文本传递消息，不复用原生签名；提交的原生响应归属于实际生成终稿的模型。世界读取、准备结果和最终提交仍遵守原有分支与事务边界。

本次接口迁移已同时更新生产配置、受影响测试和工具。历史模型测量不作为新配置的质量保证；未执行真实模型调用。REPL 的命令解析、执行和展示边界见 [命令行交互](cli.md)。

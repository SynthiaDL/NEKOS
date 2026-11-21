# 命令行与交互

[args.rs](../../src/cli/args.rs) 仅解析 `--config` 与 `NEKOS_CONFIG`；[config/](../../src/config) 负责读取完整配置、解析凭据来源及校验；[startup.rs](../../src/cli/startup.rs) 校验启动配置、打开存储、构建客户端与 runtime 并进入 REPL；[repl/](../../src/cli/repl) 提供交互界面。配置与 transport 构造错误在打开数据库前检查。

```sh
cargo run -- --config runtime.toml
```

模型调用及基础设施设置在 [runtime.toml](../../runtime.toml)，prompt 与领域策略在 [planning.toml](../../planning.toml)、[writing.toml](../../writing.toml)、[review.toml](../../review.toml)、[options.toml](../../options.toml)。各功能独立配置，程序不自动读取 `.env`。字段语义、禁用条件及来源见[配置与装配](../architecture/configuration.md)。

选中会话后，本进程持有该 session 的前台所有权，等待输入时同样有效。其他进程选中它会立即在 stderr 收到中文占用警告；启动自动选中失败时可以继续选择，显式切换失败会保留当前会话和重试上下文。不同 session 可并行。升级到此版本前应先退出仍访问同一数据库的旧版前台。详见[会话所有权](../architecture/runtime-architecture.md#每个-session-由一个前台进程持有)。

## 数据库升级

主程序启动仅初始化空库或打开当前 SQLite 布局；遇到旧持久化基线会报错并提示运行迁移工具。升级前需停止所有访问目标数据库的 runtime，并使用显式文件路径执行检查与迁移：

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
cargo run -- --config runtime.toml
```

迁移工具独立于 `--config` / `NEKOS_CONFIG`，不加载模型或 runtime 设置。`check` 只读检查数据库；`apply` 在修改受支持旧库前保存完整备份，仅当所有数据均符合当前格式时跳过（即使 SQLite 布局已是最新，仍会检查旧 payload）。待复核旧活动默认拒绝迁移，显式传入 `apply --reset-unverified-activities` 可清空这些活动投影并保留已识别游标（原始数据保留在备份中）。备份、恢复及支持范围见[迁移工具说明](../../storage-migrate/README.md)，布局版本与世界版本的区别见[持久化](../architecture/persistence.md#版本与迁移)。

## 交互代码边界

REPL 的[入口循环](../../src/cli/repl/mod.rs)协调以下模块：

- [command.rs](../../src/cli/repl/command.rs)：将冒号命令经 `shlex` 分词后交给 `clap` 解码，普通文本直接作为回合输入，不访问 runtime 或终端。解析错误和帮助由入口交给展示层输出，不进入执行器，也不终止交互循环。
- [execute.rs](../../src/cli/repl/execute.rs)：通过 `current_session_id` 保存当前选中的会话 ID（提供同名只读方法），执行命令并调用持久化自由函数及 workflow，通过 [result.rs](../../src/cli/repl/result.rs) 返回结构化事件和错误。仅在选择、新建或分支成功后切换当前会话。
- [terminal.rs](../../src/cli/repl/terminal.rs)：管理 readline、输入历史、提示符和标准流，并将执行结果渲染为终端文字，不访问 runtime；格式化函数接收指定的输出和错误流以便测试。
- [files.rs](../../src/cli/repl/files.rs)：负责场景文件查找、Markdown 导出格式化及导出文件写入。[drama_debug.rs](../../src/cli/repl/drama_debug.rs) 仅格式化已提交的 Drama 数据。

新增命令时需分别定义输入、执行结果与展示，不在执行函数内打印消息，也不把终端展示放入 workflow 或业务组件。一次命令在后续步骤失败前已完成的效果仍作为事件保留（例如场景已导入但新建会话失败）。命令失败与生成失败显式区分，两者均不终止输入循环；输出流自身写入失败时则向上传播错误。

## 会话命令

| 命令 | 含义 |
| --- | --- |
| `:session list` | 列出所有会话及其轮次、场景、分叉来源与时间 |
| `:session new [scene-id]` | 新建空白会话或从指定场景新建会话 |
| `:session load <session-id>` | 加载指定会话（支持 UUIDv7 末 8 位短 ID） |
| `:scene list`、`:scene load <path>` | 列出或加载场景（场景相对 `--config` 目录的 `scenes/` 发现） |
| `:options [hint...]` | 按需为当前会话边界独立生成建议选项（支持多词方向提示与第 0 轮调用；覆盖同轮旧选项，支持 `Ctrl+C` 取消） |
| `:choose [--edit\|-e] <N>` | 选择当前边界的建议选项（从 1 开始）；默认直接回显并推进回合，加 `--edit` 在交互式终端预填至下一输入行供微调 |
| `:retry` | 在当前会话边界未变时，重试上一次失败或被取消的正文回合或 `:options` 请求 |
| `:player`、`:player <name>` | 查看或设置主控角色 |
| `:fork [turn]` | 在当前 `HEAD` 或指定回合（含）建立分支会话（`0` 表示空分支） |
| `:fork --before <turn>` | 在指定回合之前建立分支（排除该回合） |
| `:continue` | 无新增玩家台词地继续推进一轮 |
| `:export [--force] <path>` | 导出当前分支已提交正文（自动创建父目录，`--force` 允许覆盖） |
| `:debug state` | 查看当前会话状态摘要、上下文统计与边界修订号 |
| `:debug context` | 查看场景前情全文 |
| `:debug config` | 查看脱敏生效配置与模型绑定（不含凭据） |
| `:debug lanes` | 查看当前会话物理后端会话状态与 Token 统计 |
| `:debug options [json]` | 查看固定在当前边界的建议选项摘要（含 attempt 短 ID、玩家提示及简注）或原始 JSON |
| `:debug planning [background\|relationships\|json]` | 查看规划摘要或指定子视图 |
| `:debug drama [draw\|history\|json\|show <id>]` | 查看戏剧演进状态或单项详情 |
| `:debug history [--limit <N>\|--all\|--turn <turn>]` | 查看回合历史（头部含关联 attempt 短 ID） |
| `:debug attempts [--limit <N>\|--all] [--kind <turn\|options\|prewarm>] [--status <status>]` | 查看生成尝试记录（展示 `kind` 与 `cache_write` 汇总） |
| `:debug attempt [id] [--turn <turn>] [--kind <turn\|options\|prewarm>] [--stage <filter>] [--input]` | 查看单次尝试详情（无参默认取最近一条 `turn` 尝试） |
| `:help`、`:help <command>`、`:<command> --help` | 查看自动生成的命令帮助 |
| `:quit` | 退出 |

交互式预热的模型用量及输入可通过 `:debug attempt --kind prewarm --input` 查询。正文尝试中的 `*_prewarm_replay` 阶段记录采用的响应，阶段用量为零。已提交回合的用量汇总包含实际采用的预热调用。

冒号命令使用 shell 风格的参数分词（空格分隔参数，支持单引号、双引号和反斜杠转义，如 `:export "my session.md"`、`:player '山田 太郎'`），但不执行变量展开、通配符、命令替换或 shell 命令。路径中的反斜杠可用单引号保留（如 `:export 'C:\notes\session.md'`），以 `-` 开头的参数用 `--` 分隔（如 `:export -- -notes.md`）。帮助信息写入标准输出，解析错误写入标准错误。

普通文本是本轮玩家输入，不做命令分词；纯数字输入（如 `"1"`）保留为普通台词，选择选项必须显式输入 `:choose <N>`。以单个 `:` 开头的台词可通过 `::` 转义（如 `::你好` 发送 `:你好`），行尾单个 `\` 支持跨行续行。终端基于 `rustyline` 提供内存态 Tab 补全（命令、子命令、场景短 ID、会话短 ID 与文件路径），历史记录不写入磁盘。

### 标准流边界与中断机制

- **标准流分离**：`tracing` 日志与模型传输进度（`TurnProgress`）写入 `stderr`；非交互式（`stdin` 为非 TTY 管道或脚本输入）时，隐藏启动横幅与 `session> ` 行提示符，使 `stdout` 仅输出命令与正文结果。
- **`Ctrl+C` 中断与子进程隔离**：CLI 后端子进程（`codex app-server`、`agy`、`claude`）在 Unix 下运行于独立进程组（`process_group(0)`），在 Windows 下绑定至 Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `TerminateJobObject`）并设置 `CREATE_NEW_PROCESS_GROUP`（非交互推理另设 `CREATE_NO_WINDOW`），防止终端中断信号波及后台常驻进程并在超时或取消时回收整棵进程树（Windows 真实 CLI 隔离能力待实测）。生成期间首次按 `Ctrl+C` 取消当前回合，向存储记录 `AttemptStatus::Cancelled` 并失效物理复用会话后返回提示符；清理等待期间收到第二次 `Ctrl+C` 立即退出。非 TTY 下收到中断在完成取消落库后退出进程。一旦进入本地 `commit_turn` 事务，提交将完整执行而不中断。
- **短 ID 与回合选择器**：UUIDv7 采用末 8 位随机十六进制字符作为短 ID，避免同一分钟内前缀碰撞。Session、Turn 与 Attempt 统一通过“精确匹配 → 唯一前缀/后缀匹配 → 多重匹配报错”规则解析。回合支持从 1 开始的数字（`1..=N`）、`#N` 或短 ID。
- **会话恢复回显**：启动加载、`:session load` 及 `:fork` 成功后回显会话状态头、最近 1 轮正文（0 轮会话显示场景标题）及当前边界匹配的建议选项。

### `:debug` 视图说明

- **选角与关系调试**：`:debug config` 展示普通对象采样的策略、采样搭档配对、是否包含当前会话玩家及核心对象权重占比；`:debug drama draw` 与 `:debug attempt --stage drama_draw` 用中文解释各对象的核心资格来源、占比公式应用情况及忙碌折算前后权重（采样配对不表示故事关系，详见[普通选角](../behavior/planning-and-casting.md)）。独立关系取向的累计、证据游标与本轮选择可在 `:debug planning relationships` 查看；attempt 中的 `relationship_characterizations` 为模型识别，`relationship_draw` 为本地抽签诊断，与 `drama_draw` 相互独立。
- **喜剧、环境与愿望配置摘要**：`:debug config` 脱敏展示 `facet_comedy` 开关与概率、`comedy_eligible` 统计、`comedy.candidate_count`、`comedy_review_enabled`、`reactive_gate`、`reactive_comedy`、`comedy_escalation`（启用、`soft_beats`、`hard_max_beats`）、`environment_gate`、`environment_design`、`environment` 的绑定与参数摘要，以及 `wish_generation`、`wish_gate`、`wish` 开关、蓄水池容量/寿命/尝试上限、冷却与压力参数、`wish_eligible` 统计和独立 `wish.partner_selection` 策略（含 `allow_solo`）。
- **Drama 与 Attempt 详情**：`:debug drama`（含 `draw`、`show`、`json`）以中文标签展示待展开的 `ComedyOpening`（模式 `收束包袱 (closing)` / `传球加码 (volley)`、触发由头、喜剧机制、接招/帮腔及 `key_line`）、`FacetComedyDraw.eligible`、当轮待展开的 `selected_comedy_beat`、当前活跃/待核验的 `RunningGag` 及近期已结束 `RunningGag`，环境压力、冷却剩余轮数、当轮 `selected_environment`（触发口、偏离度档位、`condition` 现场实况与 `sensory_details` 感官锚点）、环境待核验状态与 `recent_realized_environments`，以及人物愿望压力、浮现冷却剩余轮数、上次生成轮次、当轮待展开 `selected_wish`（`ActNow` / `MentionAhead`）和蓄水池/近期归档愿望列表（`show <id>` 可查单个愿望含 `why_now` 详情）。`:debug attempt` 同时展示 `reactive_gate`、`reactive_comedy`、`comedy_escalation`、`environment_gate`、`environment_design`、`drama_wish_gate`、`drama_wish_generation`（记录在 `AttemptKind::Prewarm` 中）与本地 `drama_wish_seed`（`wish-seed-v1`）的模型调用阶段与抽签/门控诊断，并在存在时展示各阶段的 `cli_version`、`instructions_bytes` 与 `session_reused` 审计元数据。

空白行会被忽略；`:continue` 将空输入送入同一规划、生成、审校和提交管线，不代表玩家采取动作或同意建议。每次新命令生成新的请求标识，重复调用幂等性由 `(session_id, request_id)` 控制。

`:scene list` 扫描相对于 `--config` 所在目录的 `scenes/` TOML 文件；`:session new [scene-id]` 在已导入场景中找不到 ID 时执行相同扫描。扫描按路径排序并检查所有候选文件；单个文件或目录项读取失败时，向错误流报告路径及原因并继续处理其余有效场景；无法打开场景目录则直接报错。显式 `:scene load <path>` 的加载错误直接使命令失败。场景扫描、文件加载与导出写入均在阻塞任务中执行。

## 导出

`:export session.md` 将当前 session 的提交历史保存为 UTF-8 Markdown，按 parent 链包含 fork 前共同历史，排除其他分支。内容包含回合序号、世界终点时间、玩家输入（空输入显示 `(continue)`）和最终正文，不包含 draft、审校、选项和模型日志（空会话导出零回合标题）。

相对路径基于工作目录；包含空格时需加引号或转义（如 `:export "exports/my session.md"`）。命令会自动创建缺失的父目录；目标文件已存在且未传 `--force` 时拒绝覆盖。导出仅读取已存储数据，不调用模型。分支与世界版本限制见[持久化](../architecture/persistence.md)，模型调用行为见[模型后端](../architecture/backends.md)。

## 后端专属环境操作

`nekos --config runtime.toml backend inspect <backend>` 用于检查后端配置：HTTP 后端展示脱敏网络策略；CLI 后端展示 profile、工作目录、允许例外，并在同一受管环境中运行 `--version`（超时 10 秒，不发送模型请求；检查会创建尚不存在的专属目录），同时展示实测版本号、是否命中内置已验证版本范围（已验证/未验证/无法解析/探测失败）及对应 semver 范围。未完成真实兼容验证时显示“未验证”，存在允许例外时显示“部分隔离”。`:debug config` 同步展示运行中后端的脱敏环境、网络策略及 CLI 已验证/未验证版本范围状态摘要。

`backend auth <backend> login|status|logout` 在相同受管环境中执行上游认证入口，不装配业务客户端或打开剧情数据库（CLI backend 标识为 `claude-code`、`codex-app-server`、`antigravity`）。登录要求交互终端：Unix 下认证子进程取得终端前台权并在退出时归还；Windows 下直接继承当前控制台（无 `tcsetpgrp`），仍绑定 Job Object 以便在超时或 `Ctrl+C` 时清理进程树。Codex 使用文件凭据存储；Claude 保留 `claude.ai` 登录；Antigravity 的 `login` 打开上游交互界面供人工登录，`status`/`logout` 无专用入口且会直接报错；显式启用共享 keyring 时拒绝 `logout`。

`login`/`logout` 在调用上游前会使旧客户端标识失效，同一 profile 的并发认证会立即被拒绝；状态查询与凭据变更互斥。查询与注销限时 30 秒，人工登录不限时。退出、取消和超时均清理子进程组（Unix）或 Job Object 进程树（Windows）。认证收尾会检查标识轮换是否成功，失败返回非零退出码。

若认证异常退出、被强杀或收尾失败，profile 会保留 `authentication/pending` 标记，普通客户端准备及生成将拒绝使用该 profile。此时可通过 `backend inspect` 查看阻塞原因，或通过 `backend auth <backend> status` 查询状态，并重新执行 `login`/`logout` 正常收尾以恢复，随后重启 NEKOS。持久会话及 backend 标识通过固定在 Boundary 上的 `:debug lanes` 查询。

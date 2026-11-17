# 命令行与交互

[args.rs](../../src/cli/args.rs) 只解析 `--config` / `NEKOS_CONFIG`；[config/](../../src/config) 负责读取完整配置、解析凭据来源及校验，[startup.rs](../../src/cli/startup.rs) 校验启动配置、打开存储、构建客户端与 runtime 并进入 REPL，[repl/](../../src/cli/repl) 提供交互。配置及 transport 构造错误在打开数据库前检查。

```sh
cargo run -- --config runtime.toml
```

模型调用及基础设施设置在 [runtime.toml](../../runtime.toml)，prompt 与领域策略在 [planning.toml](../../planning.toml)、[writing.toml](../../writing.toml)、[review.toml](../../review.toml)、[options.toml](../../options.toml)。各功能独立配置，没有旧角色组、默认补齐或 Persona 继承。程序不自动读取 `.env`。字段语义、禁用条件及来源见 [配置设计](../architecture/configuration.md)。

## 数据库升级

启动只初始化空库或打开当前 SQLite 布局；已有旧持久化基线会明确报错并提示迁移工具；组件也只读取当前文档和记录格式。停止所有访问目标数据库的 runtime，使用显式文件路径检查和升级后再启动：

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
cargo run -- --config runtime.toml
```

工具独立于 `--config` / `NEKOS_CONFIG`，不加载模型及 runtime 设置。`check` 不创建或修改数据库；`apply` 在修改受支持旧库前保存完整备份，完全通过当前数据格式检查才跳过；布局已当前仍会检查旧 payload。待复核旧活动默认拒绝迁移；显式 `apply --reset-unverified-activities` 会清空这些活动投影并保留水位，原数据保留在备份中，工具报告受影响位置。备份、失败恢复及支持范围见 [迁移工具说明](../../storage-migrate/README.md)，布局版本与世界版本的区别见 [持久化](../architecture/persistence.md#版本与迁移)。

## 交互代码边界

REPL 的 [入口循环](../../src/cli/repl/mod.rs) 只连接以下职责：

- [command.rs](../../src/cli/repl/command.rs) 将冒号命令经 `shlex` 分词后交给 `clap` 解码，普通文本直接作为回合输入，不访问 runtime 或终端。解析错误和帮助由入口交给展示层输出，不进入执行器，也不结束交互循环。
- [execute.rs](../../src/cli/repl/execute.rs) 通过 `current_session_id` 字段保存当前选中的会话 ID，并由同名方法提供只读访问；执行命令，调用各组件的持久化自由函数及 workflow，通过 [result.rs](../../src/cli/repl/result.rs) 返回结构化事件和失败。只有选择、新建或分支成功后才切换当前会话。
- [terminal.rs](../../src/cli/repl/terminal.rs) 管理 readline、输入历史、提示符和标准流，并将执行结果渲染为终端文字，不访问 runtime；格式化函数接收指定的输出和错误流，便于直接测试。
- [files.rs](../../src/cli/repl/files.rs) 承担场景文件查找、Markdown 导出格式化及导出文件写入。[drama_debug.rs](../../src/cli/repl/drama_debug.rs) 只格式化已提交的 Drama 数据。

新增命令时分别定义输入、执行结果与展示，不在执行函数内打印消息，也不把终端展示放入 workflow 或业务部件。一次命令在后续步骤失败前已完成的效果仍作为事件保留，例如场景已导入但新建会话失败。命令失败与生成失败显式区分，后者保留原有“未提交”的提示；两者都不会终止输入循环。输出流自身写入失败则向上传播，避免继续执行但丢失反馈。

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
| `:debug attempts [--limit <N>\|--all] [--kind <turn\|options>] [--status <status>]` | 查看生成尝试记录（展示 `kind` 与 `cache_write` 汇总） |
| `:debug attempt [id] [--turn <turn>] [--kind <turn\|options>] [--stage <filter>] [--input]` | 查看单次尝试详情（无参默认取最近一条 `turn` 尝试） |
| `:help`、`:help <command>`、`:<command> --help` | 查看自动生成的命令帮助 |
| `:quit` | 退出 |

冒号命令使用 shell 风格的参数分词：空格分隔参数，单引号、双引号和反斜杠用于引用或转义；带空格的参数必须引用或转义，例如 `:export "my session.md"`、`:player '山田 太郎'`。不执行变量、通配符、命令替换或 shell 命令。路径中的反斜杠可用单引号保留，例如 `:export 'C:\notes\session.md'`；以 `-` 开头的参数用 `--` 分隔，例如 `:export -- -notes.md`。未闭合引号、缺失必填参数、多余参数及未知命令会报错；帮助写入标准输出，解析错误写入标准错误。

普通文本是本轮玩家输入，不做命令分词。纯数字输入（如 `"1"`）保留为普通台词，不隐式触发建议选项；选择选项必须显式输入 `:choose <N>`。以单个 `:` 开头的台词可通过 `::` 转义（例如输入 `::你好` 发送台词 `:你好`）。支持行尾单个 `\` 跨行续行输入。终端支持基于 `rustyline` 的内存态 Tab 补全（命令、子命令、场景短 ID、会话短 ID 与文件路径），历史记录不写磁盘。

### 标准流边界与中断机制

- **标准流分离**：`tracing` 日志与模型传输进度（`TurnProgress`）写入 `stderr`；非交互式（`stdin` 为非 TTY 管道/脚本输入）时，静默启动 Banner 与 `session> ` 行提示符，使 `stdout` 仅承载纯净的命令与正文输出。
- **`Ctrl+C` 中断与子进程隔离**：Unix 下 CLI 后端子进程（`codex app-server`、`agy`、`claude`）运行于独立进程组（`process_group(0)`），防止终端中断信号击穿整个进程树。生成正文期间首次按 `Ctrl+C` 取消当前回合，向存储记录 `AttemptStatus::Cancelled` 并失效物理复用会话后返回提示符；清理等待期间收到第二次 `Ctrl+C` 立即退出。非 TTY 下收到中断在完成取消落库后退出进程。一旦进入本地 `commit_turn` 事务，提交将原子跑完而不半途撕裂。
- **短 ID 与回合选择器**：UUIDv7 采用末 8 位随机十六进制字符作为短 ID，避免同一分钟内前缀碰撞。Session、Turn 与 Attempt 统一通过“精确匹配 → 唯一前缀/后缀匹配 → 多重匹配报错”规则解析。回合支持 1 进位数字（`1..=N`）、`#N` 或短 ID。
- **会话恢复回显**：启动加载、`:session load` 及 `:fork` 成功后回显会话状态头、最近 1 轮正文（0 轮会话显示场景标题）及当前边界匹配的建议选项。

`:debug config` 同时展示普通对象采样的策略、采样搭档配对、是否包含当前会话玩家和每个核心对象的命名权重占比；`:debug drama draw` 与 `:debug attempt --stage drama_draw` 用中文解释各对象的核心资格来源、是否实际应用占比公式、忙碌折算前后权重。采样配对不表示人物的故事关系，具体规则见[普通选角](../behavior/planning-and-casting.md)。

独立关系角色化的累计、证据水位和本轮选择可在 `:debug planning` 的 `relationships` 中查看；attempt 的 `relationship_characterizations` 是模型识别，`relationship_draw` 是本地抽签诊断，包含合法组、累计变化、概率与骰点。它们与普通选角的 `drama_draw` 分开，不能只从后者判断本轮有没有关系取向安排。`:debug config` 脱敏展示 `facet_comedy` 开关与概率、具备喜剧资格的侧面统计（`comedy_eligible` 计数）、`comedy.candidate_count`、`comedy_review_enabled`、`reactive_gate`、`reactive_comedy`（启用、概率、候选数，已移除机械冷却）、`comedy_escalation`（启用、`soft_beats`、`hard_max_beats`）以及 `environment_gate`、`environment_design`、`environment`（启用、`entry_probability`、`offbeat_probability`、中途压力参数、`cooldown_turns`、`dedup_window`、`candidate_count`）的绑定与参数摘要；`:debug drama`（含 `draw`、`show`、`json`）以中文标签展示待展开的 `ComedyOpening`（模式 `收束包袱 (closing)` / `传球加码 (volley)`、触发由头、后台喜剧机制、接招/帮腔含 `无（单人）`、按模式区分的 `收尾包袱句`/`核心发球句` `key_line`）、`FacetComedyDraw.eligible`（具备喜剧资格）、当轮待展开的独立 `selected_comedy_beat`（区分反应式吐槽与连续回加码/收束拍）、当前活跃/待核验 `RunningGag`（起源、前提、参与人物、已演拍数、软硬上限、历拍摘要）、近期已结束 `RunningGag`（已收束 / 已放弃及原因），以及当前环境压力、环境冷却剩余轮数、当轮待展开的 `selected_environment`（触发口、偏离度档位、`condition` 现场实况与 `sensory_details` 感官锚点）、环境待核验状态与 `recent_realized_environments` 近期已落地环境列表；`:debug attempt` 亦展示 `reactive_gate`、`reactive_comedy`、`comedy_escalation`、`environment_gate`、`environment_design` 的模型调用阶段与门控/双节奏/偏离度抽签诊断。

普通文本是本轮玩家输入，不做命令分词。空白行忽略；`:continue` 将空输入送入同一规划、生成、审校和提交管线，不代表玩家采取动作、同意建议或默认继续先前计划。重复调用的幂等由请求身份控制，新的继续命令是新的请求。

`:scene list` 扫描相对于 `--config` 所在目录的 `scenes/` TOML 文件；`:session new [scene-id]` 在已导入场景中找不到 ID 时执行相同扫描。扫描按路径排序并检查所有候选文件，即使已找到目标场景也继续检查。单个文件读取或解析失败、单个目录项读取失败时，向错误流报告路径及原因并继续；有效场景仍可列出、导入及新建会话。无法打开场景目录则作为命令失败报告。显式 `:scene load <path>` 的加载错误直接使该命令失败。

场景扫描、文件加载和导出写入在阻塞任务中执行，避免占用异步运行时的工作线程。

## 导出

`:export session.md` 将当前 session 的提交历史保存为 UTF-8 Markdown，按 parent 链包含 fork 前共同历史，排除其他分支。内容为回合序号、世界终点时间、玩家输入和最终正文；空输入显示 `(continue)`，不包含 draft、审校、选项和模型日志。空会话导出零回合标题。

相对路径基于工作目录；包含空格时需加引号或转义，例如 `:export "exports/my session.md"`。自动创建缺失的父目录；若目标文件已存在且未提供 `--force`，操作被拒绝以防止误覆盖；添加 `--force` 允许覆盖已有文件。导出仅访问已存储数据，不调用模型。

配置或持久化语义变化必须同时检查本页；分支和世界版本限制见 [持久化](../architecture/persistence.md)，模型调用行为见 [后端](../architecture/backends.md)。

## 后端专属环境操作

`nekos --config runtime.toml backend inspect <backend>` 查看后端配置。四个 HTTP 后端展示脱敏网络策略；CLI 展示 profile、工作目录、允许例外，并在同一受管环境运行 `--version`（10 秒期限，不发送模型请求）。检查会创建尚不存在的专属目录。未完成真实兼容验证时显示“未验证”，允许例外时显示“部分隔离”。`:debug config` 同步展示运行中后端的脱敏环境与网络摘要。

`backend auth <backend> login|status|logout` 在相同受管环境执行上游认证入口，不装配业务客户端或打开剧情数据库。CLI backend 使用 `claude-code`、`codex-app-server`、`antigravity` 标识。登录要求交互终端；Unix 下认证子进程取得终端前台权，退出时归还。Codex 使用文件凭据存储；Claude 保留 claude.ai 登录。Antigravity 的 login 打开上游交互界面供人工登录后退出，status/logout 尚无经验证的专用入口，明确报错。显式共享 keyring 时拒绝 logout，避免影响个人 CLI。

login/logout 在调用上游前使旧客户端身份失效，同一 profile 的并发认证会立即拒绝；状态查询与凭据变更互斥。查询和注销限时 30 秒，人工登录不限时。退出、取消和超时清理子进程组。认证收尾会显式检查身份轮换是否成功，失败返回非零退出状态。

若认证异常退出、被强杀或收尾失败，profile 保留 `authentication/pending` 标记，普通客户端准备及生成拒绝使用。`backend inspect` 在错误输出中解释当前阻塞原因；可执行 `backend auth <backend> status` 查询，但查询不解除阻塞。重新执行 login/logout 并正常收尾后恢复，随后重启 NEKOS。不要手工删除标记来绕过恢复。机器 profile 状态属于当前运维状态，持久会话及 backend 身份仍通过 Boundary 固定的 `:debug lanes` 查询。

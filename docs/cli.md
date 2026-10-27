# 命令行与交互

[args.rs](../src/cli/args.rs) 只解析 `--config` / `NEKOS_CONFIG`；[config/](../src/config/) 负责读取完整配置、解析凭据来源及校验，[startup.rs](../src/cli/startup.rs) 校验启动配置、打开存储、构建客户端与 runtime 并进入 REPL，[repl/](../src/cli/repl/) 提供交互。配置及 transport 构造错误在打开数据库前检查。

```sh
cargo run -- --config runtime.toml
```

模型调用及基础设施设置在 [runtime.toml](../runtime.toml)，prompt 与领域策略在 [planning.toml](../planning.toml)、[writing.toml](../writing.toml)、[review.toml](../review.toml)。各功能独立配置，没有旧角色组、默认补齐或 Persona 继承。程序不自动读取 `.env`。字段语义、禁用条件及来源见 [配置设计](configuration.md)。

## 数据库升级

启动只初始化空库或打开当前 SQLite 布局；已有旧库会明确报错并提示迁移工具。停止所有访问目标数据库的 runtime，使用显式文件路径检查和升级后再启动：

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
cargo run -- --config runtime.toml
```

工具独立于 `--config` / `NEKOS_CONFIG`，不加载模型及 runtime 设置。`check` 不创建或修改数据库；`apply` 在修改受支持旧库前保存完整备份，已是当前布局则跳过。备份、失败恢复及支持范围见 [迁移工具说明](../storage-migrate/README.md)，布局版本与世界版本的区别见 [持久化](persistence.md#版本与迁移)。

## 交互代码边界

REPL 的 [入口循环](../src/cli/repl/mod.rs) 只连接以下职责：

- [command.rs](../src/cli/repl/command.rs) 将冒号命令经 `shlex` 分词后交给 `clap` 解码，普通文本直接作为回合输入，不访问 runtime 或终端。解析错误和帮助由入口交给展示层输出，不进入执行器，也不结束交互循环。
- [execute.rs](../src/cli/repl/execute.rs) 通过 `current_session_id` 字段保存当前选中的会话 ID，并由同名方法提供只读访问；执行命令，调用各组件的持久化自由函数及 workflow，通过 [result.rs](../src/cli/repl/result.rs) 返回结构化事件和失败。只有选择、新建或分支成功后才切换当前会话。
- [terminal.rs](../src/cli/repl/terminal.rs) 管理 readline、输入历史、提示符和标准流，并将执行结果渲染为终端文字，不访问 runtime；格式化函数接收指定的输出和错误流，便于直接测试。
- [files.rs](../src/cli/repl/files.rs) 承担场景文件查找、Markdown 导出格式化及导出文件写入。[drama_debug.rs](../src/cli/repl/drama_debug.rs) 只格式化已提交的 Drama 数据。

新增命令时分别定义输入、执行结果与展示，不在执行函数内打印消息，也不把终端展示放入 workflow 或业务部件。一次命令在后续步骤失败前已完成的效果仍作为事件保留，例如场景已导入但新建会话失败。命令失败与生成失败显式区分，后者保留原有“未提交”的提示；两者都不会终止输入循环。输出流自身写入失败则向上传播，避免继续执行但丢失反馈。

## 会话命令

| 命令 | 含义 |
| --- | --- |
| `:new` 或 `:new <scene-id>` | 新建空白会话或从指定场景新建会话 |
| `:scene list`、`:scene load <path>` | 列出或加载场景 |
| `:load`、`:load <session-id>` | 列出或加载会话 |
| `:player`、`:player <name>` | 查看或设置玩家人物 |
| `:fork <turn-id>` | 在指定回合之前建立分支（该回合不继承） |
| `:continue` | 无新增玩家动作地继续生成一轮 |
| `:export <path>` | 导出当前分支已提交正文 |
| `:debug state/planning/drama/context/history/attempts` | 检查状态、上下文及诊断 |
| `:debug drama [draw|history|json|<id>]`、`:debug attempt [id]` | 查看定向诊断 |
| `:help`、`:help <command>`、`:<command> --help` | 查看自动生成的命令帮助 |
| `:quit` | 退出 |

冒号命令使用 shell 风格的参数分词：空格分隔参数，单引号、双引号和反斜杠用于引用或转义；带空格的参数必须引用或转义，例如 `:export "my session.md"`、`:player '山田 太郎'`。不执行变量、通配符、命令替换或 shell 命令。路径中的反斜杠可用单引号保留，例如 `:export 'C:\notes\session.md'`；以 `-` 开头的参数用 `--` 分隔，例如 `:export -- -notes.md`。未闭合引号、缺失必填参数、多余参数及未知命令会报错；帮助写入标准输出，解析错误写入标准错误。

独立关系角色化的累计、证据水位和本轮选择可在 `:debug planning` 的 `relationships` 中查看；attempt 的 `relationship_characterizations` 是模型识别，`relationship_draw` 是本地抽签诊断，包含合法组、累计变化、概率与骰点。它们与普通选角的 `drama_draw` 分开，不能只从后者判断本轮有没有关系取向安排。

普通文本是本轮玩家输入，不做命令分词。空白行忽略；`:continue` 将空输入送入同一规划、生成、审校和提交管线，不代表玩家采取动作、同意建议或默认继续先前计划。重复调用的幂等由请求身份控制，新的继续命令是新的请求。

`:scene list` 扫描 `scenes/` 中的 TOML 文件；`:new <scene-id>` 在已导入场景中找不到 ID 时执行相同扫描。扫描按路径排序并检查所有候选文件，即使已找到目标场景也继续检查。单个文件读取或解析失败、单个目录项读取失败时，向错误流报告路径及原因并继续；有效场景仍可列出、导入及新建会话。无法打开场景目录则作为命令失败报告。显式 `:scene load <path>` 的加载错误直接使该命令失败。

场景扫描、文件加载和导出写入在阻塞任务中执行，避免占用异步运行时的工作线程。

## 导出

`:export session.md` 将当前 session 的提交历史保存为 UTF-8 Markdown，按 parent 链包含 fork 前共同历史，排除其他分支。内容为回合序号、世界终点时间、玩家输入和最终正文；空输入显示 `(continue)`，不包含 draft、审校、选项和模型日志。空会话导出零回合标题。

相对路径基于工作目录；包含空格时需加引号或转义，例如 `:export "exports/my session.md"`。父目录须已存在，文件已存在则失败，不覆盖。导出仅访问已存储数据，不调用模型。

配置或持久化语义变化必须同时检查本页；分支和世界版本限制见 [持久化](persistence.md)，模型调用行为见 [后端](backends.md)。

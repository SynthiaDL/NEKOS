# CLI 契约与交互架构

本文维护命令行入口、REPL 交互契约、标准流隔离、中断语义与交互代码分层（面向玩家的日常命令指南见[游玩手册](../../user/playing.md)）。应用入口位于 [src/bin/nekos/main.rs](../../../src/bin/nekos/main.rs)，命令行参数与终端实现位于 [src/bin/nekos/cli/](../../../src/bin/nekos/cli)（入口参数见 [args.rs](../../../src/bin/nekos/cli/args.rs)），启动装配位于 [src/bin/nekos/startup.rs](../../../src/bin/nekos/startup.rs)，终端与 Web 共用的界面无关交互内核位于 [src/bin/nekos/session/](../../../src/bin/nekos/session)。

[Web 服务](web.md)与终端共用命令解析、执行结果、前台独占和预热流程。

## 启动装配与场景发现

- **启动顺序**：配置解析、跨组件校验与全部已启用客户端的 transport 构造都在打开数据库之前完成（详见[运行时与配置架构](runtime.md#显式配置与装配)）。不自动读取 `.env`。
- **场景发现与会话快照**：自动扫描当前作品指定的场景目录中的 `.toml` 场景文件；`:session new <scene_id>` 与 `:session new --file <path>` 每次均从磁盘实时加载并校验最新场景文件，将场景快照直接写入新会话（已有会话及分叉永久保留建档时的原始快照）。
- **单前台独占锁**：选中 session 时获取 OS 独占文件锁（见[会话所有权](runtime.md#每个-session-由一个前台进程持有)）；冲突时在 `stderr` 打印一次中文警告，不启动预热或模型调用。
- **旧库拒绝策略**：遇到旧版数据库直接拒绝启动，提示停止进程并运行 [nekos-storage-migrate](../../../storage-migrate/README.md)。

## REPL 交互契约

完整命令、子命令与 `--flag` 以 `:help` / `:<command> --help` 自动生成帮助为准，按职责分为四组：

- **会话与分支**：`:session list|new|load`、`:scene list`、`:player`、`:fork`、`:export`、`:quit`
- **推进与重试**：普通台词、`:continue`、`:retry`（仅当 `Boundary` 未变时重试上次失败或取消的正文/`:options` 请求）
- **按需建议选项**：`:options [hint...]`、`:choose [--edit|-e] <N>`（纯数字输入始终作为普通台词，不隐式触发选选项）
- **自省与调试**：`:debug state|context|config|lanes|options|planning|drama|history|attempts|attempt`（默认高信噪比中文摘要，按需支持子视图或 `json`；交互预热记录在 `--kind prewarm`）。`:debug config` 展示脱敏后端环境、生效的后端缓存策略（`cache_strategy`）、模型上下文策略与各功能 `history`/`prefix_scope`；`:debug lanes` 标出所选会话的提交与上下文修订，仅显示属于该边界的物理会话及其最近一次有效输入占当前配置窗口的比例，尚无观测时显示未知；`:debug attempt` 展示各阶段单步上下文占用、`cache_strategy`/`prefix_cache_key`/`compacted` 元数据以及上下文告警/超限拦截诊断。

核心交互契约：

- **词法与转义**：冒号命令由 `shlex` + `clap` 解析，支持引号与反斜杠转义，不做 shell 变量或通配符展开。`#` 在命令中按字面保留，不能用来引入注释。`-` 开头的参数用 `--` 分隔。普通文本永不做命令猜测。单 `:` 开头的玩家台词用 `::` 转义，行尾 `\` 续行，空白行忽略。
- **标准流与非 TTY 边界**：`stdout` 仅输出命令与回合结果（`stdin` 非 TTY 时隐藏启动横幅与提示符）；`tracing` 日志、警告、错误与 `TurnProgress` 进度（`stderr` 为交互终端时逐行打印）全部输出到 `stderr`。回合或 `:options` 完成后，若存在接近模型上下文上限的阶段，在 `stderr` 输出聚合中文告警（后台空闲预热仅记日志与诊断，不打断输入；被前台采纳时随本次摘要提示）；因上下文超限中止时在 `stderr` 附带可操作排查提示。
- **短 ID 与选择器**：Session、Turn 与 Attempt 统一支持 UUIDv7 末 8 位 `short_id`，按“精确匹配 → 唯一前缀/后缀 → 歧义报错”解析。回合从 1 开始编号，`#N` 只按无符号十进制序号解析，越界时不会匹配 ID 或回退到最新回合。带前导零的多位裸数字保留短 ID 语义。`0` 和 `#0` 表示开场，可用于空分叉，不能用于重试出图。
- **恢复回显与导出**：新建、加载、启动恢复或分叉后回显状态头、最近 1 轮正文（0 轮场景会话显示场景标题与场景前情）及当前边界建议选项。`:export` 仅读已提交历史按 parent 链导出 UTF-8 Markdown，自动建父目录，默认不覆盖已存在文件（`--force` 覆盖）。
- **`Ctrl+C` 中断安全**：生成期首次 `Ctrl+C` 取消当前回合、清理物理会话并落盘 `AttemptStatus::Cancelled` 后返回提示符（非 TTY 则退出）；清理等待期第二次 `Ctrl+C` 立即退出；一旦进入本地 `commit_turn` 事务则完整提交不中断。

## 后端环境与认证子命令契约

- `nekos --config <path> backend inspect <backend>`：不打开剧情数据库，输出脱敏隔离策略、生效的 `cache_strategy`，并在受管环境内探测 CLI `--version`（未实测显示“未验证”，含例外显示“部分隔离”）。
- `nekos --config <path> backend auth <backend> login|status|logout`：在受管环境执行上游认证（CLI 标识 `claude-code`、`codex-app-server`、`antigravity`，其中 `antigravity` 当前仅支持 `login`、不支持 `status`/`logout`；登录需交互终端；`shared-keyring` 下拒绝 `logout`）。认证变更会使已有客户端失效，完成后需重启 NEKOS；异常中断留下的 `authentication/pending` 状态契约见[模型后端](backends.md#认证生命周期可执行文件指纹与版本探测)。

## 交互代码四层边界

| 模块 | 职责与禁区 |
| --- | --- |
| [command.rs](../../../src/bin/nekos/session/command.rs) | 纯冒号命令分词与 `clap` 解码，不接触 runtime、持久化或终端。 |
| [execute.rs](../../../src/bin/nekos/session/execute.rs) | 维护选中会话并调用持久化与 workflow，返回结构化事件与错误，不直接打印或调用 `process::exit`。 |
| [render.rs](../../../src/bin/nekos/session/render.rs) | 终端与 Web 共用的纯 `Write` 文本/调试渲染，不依赖 `rustyline` 或 TTY。 |
| [terminal.rs](../../../src/bin/nekos/cli/terminal.rs) | 负责终端循环、`rustyline` 内存态 `ReplHelper` 补全与 `stdout`/`stderr` 控制。 |
| [selector.rs](../../../src/bin/nekos/session/selector.rs) | 统一 UUIDv7 短 ID 与实体选择器解析。 |

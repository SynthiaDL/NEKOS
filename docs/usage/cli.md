# 命令行与交互

入口参数位于 [src/cli/args.rs](../../src/cli/args.rs)，启动装配在 [src/cli/startup.rs](../../src/cli/startup.rs)，REPL 交互实现在 [src/cli/repl/](../../src/cli/repl)。配置校验与客户端 transport 构造在打开数据库前完成。

## 启动与数据库升级

```sh
cargo run -- --config runtime.toml
# 或通过环境变量指定
NEKOS_CONFIG=runtime.toml cargo run
```

程序不自动读取 `.env`（HTTP 凭据参照 [.env.example](../../.env.example) 外部导出）。选中 session 后本进程持续持有该 session 的前台独占锁（详见[会话所有权](../architecture/runtime.md#每个-session-由一个前台进程持有)）；若其他进程已占用，立即在 `stderr` 打印中文警告且不触发预热或模型调用。

遇到旧版数据库时，主程序会拒绝启动。先停止所有访问该库的进程，再用独立迁移工具检查与升级（详见 [storage-migrate/README.md](../../storage-migrate/README.md)）：

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
```

## REPL 交互契约

完整命令、子命令与 `--flag` 以 `:help` / `:<command> --help` 自动生成帮助为准，按用途分为四组：

- **会话与分支**：`:session list|new|load`、`:scene list|load`、`:player`、`:fork`、`:export`、`:quit`
- **推进与重试**：直接输入普通台词、`:continue`（无新增玩家台词推进一轮）、`:retry`（边界未变时重试上次失败或取消的正文/`:options` 请求）
- **按需建议选项**：`:options [hint...]`、`:choose [--edit|-e] <N>`（纯数字输入始终作为普通台词，不隐式触发选选项）
- **自省与调试**：`:debug state|context|config|lanes|options|planning|drama|history|attempts|attempt`（默认中文摘要，按需支持子视图或 `json`；交互预热记录在 `--kind prewarm`）

关键交互规则：

- **词法与转义**：冒号命令由 `shlex` + `clap` 解析（支持引号与反斜杠转义，不做 shell 变量/通配符展开，`-` 开头参数用 `--` 分隔）；普通文本永不做命令猜测。以单 `:` 开头的玩家台词用 `::` 转义，行尾 `\` 支持续行，空白行忽略。
- **标准流与非 TTY**：`stdout` 仅输出命令与回合结果（`stdin` 非 TTY 时隐藏启动横幅与提示符）；`tracing` 日志、`TurnProgress` 进度、警告与错误全部输出到 `stderr`。
- **短 ID 与选择器**：Session、Turn 与 Attempt 统一支持 UUIDv7 末 8 位短 ID，按“精确匹配 → 唯一前缀/后缀 → 歧义报错”解析；回合同时支持从 1 开始的序号与 `#N`。
- **恢复回显与导出**：加载或分支成功后回显状态头、最近 1 轮正文（0 轮显示场景标题）及当前边界建议选项。`:export` 仅读取已提交历史按 parent 链导出 UTF-8 Markdown，自动建父目录，默认不覆盖已存在文件（`--force` 覆盖）。
- **`Ctrl+C` 中断安全**：生成期首次 `Ctrl+C` 取消当前回合、清理物理会话并落盘 `AttemptStatus::Cancelled` 后返回提示符（非 TTY 则退出）；清理等待期第二次 `Ctrl+C` 立即退出；一旦进入本地 `commit_turn` 事务则完整提交不中断。

## 后端环境与认证操作

```sh
nekos --config runtime.toml backend inspect <backend>
nekos --config runtime.toml backend auth <backend> login|status|logout
```

- `backend inspect` 不打开剧情数据库，展示脱敏网络/隔离策略，并对 CLI 后端在受管环境内探测 `--version` 与内置已验证版本范围匹配状态（未实测显示“未验证”，含例外显示“部分隔离”）。
- `backend auth` 在同一受管环境执行上游认证（CLI 标识为 `claude-code`、`codex-app-server`、`antigravity`；登录需交互终端；共享 keyring 下拒绝 `logout`）。认证变更会使已有客户端失效，完成后需重启 NEKOS。
- 若认证中途异常中断或强杀，profile 会保留 `authentication/pending` 阻塞后续使用；可通过 `backend inspect` / `status` 查看，重新完整执行一次 `login`/`logout` 收尾恢复。

## 交互代码边界

- [command.rs](../../src/cli/repl/command.rs)：纯冒号命令分词与 `clap` 解码，不接触 runtime 或终端。
- [execute.rs](../../src/cli/repl/execute.rs)：维护选中会话并调用持久化与 workflow，返回结构化事件与错误，不直接打印或 `process::exit`。
- [terminal.rs](../../src/cli/repl/terminal.rs)：负责渲染、`rustyline` 内存态 Tab 补全与标准流控制。
- [selector.rs](../../src/cli/repl/selector.rs)：统一短 ID 与实体选择器解析。

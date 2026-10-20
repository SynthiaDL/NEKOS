# 命令行与交互

[args.rs](../src/cli/args.rs) 解析参数与环境变量，[validation.rs](../src/cli/validation.rs) 校验组合，[assembly.rs](../src/cli/assembly.rs) 构建客户端与 runtime，[repl/](../src/cli/repl/) 提供交互。模型、凭据及不支持选项的配置错误在打开数据库前检查。

配置示例见 [.env.example](../.env.example)，prompt 与领域开关见 [prompts.toml](../prompts.toml)。运行 `cargo run -- --help` 查看当前参数，不在文档中复制所有默认模型。Persona 可显式覆盖；不覆盖时使用 Assessment 分配。

## 会话命令

| 命令 | 含义 |
| --- | --- |
| `:new` 或 `:new <canon>` | 新建会话，可设置补充事实 |
| `:scene list`、`:scene load <path>` | 列出或加载场景 |
| `:load`、`:load <session-id>` | 列出或加载会话 |
| `:player`、`:player <name>` | 查看或设置玩家人物 |
| `:fork <turn-id>` | 在指定回合之前建立分支（该回合不继承） |
| `:canon`、`:canon <text>`、`:canon load <path>` | 查看、替换或加载补充事实 |
| `:continue` | 无新增玩家动作地继续生成一轮 |
| `:export <path>` | 导出当前分支已提交正文 |
| `:debug state/world/drama/context/history/attempts` | 检查状态、上下文及诊断 |
| `:debug drama <actor>`、`:debug attempt [id]` | 查看定向诊断 |
| `:quit` | 退出 |

普通文本是本轮玩家输入。空白行忽略；`:continue` 将空输入送入同一规划、生成、审校和提交管线，不代表玩家采取动作、同意建议或默认继续先前计划。重复调用的幂等由请求身份控制，新的继续命令是新的请求。

## 导出

`:export session.md` 将当前 session 的提交历史保存为 UTF-8 Markdown，按 parent 链包含 fork 前共同历史，排除其他分支。内容为回合序号、世界终点时间、玩家输入和最终正文；空输入显示 `(continue)`，不包含 draft、审校、选项和模型日志。空会话导出零回合标题。

相对路径基于工作目录，允许空格而不加外层引号。父目录须已存在，文件已存在则失败，不覆盖。导出仅访问已存储数据，不调用模型。

配置或持久化语义变化必须同时检查本页；分支和世界版本限制见 [持久化](persistence.md)，模型调用行为见 [后端](backends.md)。

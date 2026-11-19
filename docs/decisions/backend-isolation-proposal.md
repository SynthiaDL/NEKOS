# LLM 后端配置与状态隔离提案

状态：用户已于 2026-11-15 阅读并批准，实施中。以下为目标契约，不代表已全部实现；当前已实现行为以 [后端](../architecture/backends.md) 和 [配置](../architecture/configuration.md) 为准。

> 阅读语境：本文是已批准、尚未完成的设计决策，保留目标契约、具名例外和验收条件；具体已实现范围与未完成项见“当前实施状态”。不得把批准等同于完整交付；当前行为以状态说明链接的维护文档为准。

## 需求与边界

NEKOS 当前按功能独立配置模型，按 backend 独立配置连接，但 CLI 仍使用个人 HOME、配置目录或认证服务，HTTP 客户端也未统一关闭环境代理。目标是使用户日常 CLI 设置、项目指令、环境变量及会话不再隐式影响 NEKOS。

用户选择的边界为配置与状态隔离，每个 backend 一份专属登录；不引入容器或操作系统文件访问沙箱。Linux 是首个验收平台，现同步扩展至原生 Windows（`x86_64-pc-windows-msvc`）；在完成真实 Windows CLI 实测前，Windows 隔离能力仍标记为待实测。同一操作系统用户仍可能访问其他目录，不把此方案描述为安全沙箱。账号侧服务策略也不能由本机配置消除。

## 已批准的规则变更及具体例外

[开发规则](../development.md) 要求配置来源显式且不隐式继承。本提案默认继续执行该规则，但允许 CLI backend 显式声明以下有限例外：

| 例外 | 具体需要与影响 | 仍须保证 |
| --- | --- | --- |
| `shared-keyring` | CLI 可能依赖系统 keyring（Linux D-Bus Secret Service、Windows Credential Manager / DPAPI），无法证明独立目录内登录使用独立凭据。允许访问该 backend 的系统凭据服务；认证、刷新及注销状态可能与个人 CLI 耦合。 | 不复制个人配置，不继承个人会话；不得将状态标成完全隔离。不能保证独立注销时拒绝 logout。 |
| `managed-settings` | CLI 可能强制读取机器或组织策略（如 Linux `/etc/...`，Windows 注册表 `HKLM/HKCU\SOFTWARE\Policies\ClaudeCode`、`%ProgramFiles%\ClaudeCode` 策略文件及 `%ProgramData%\codex` / `%ProgramData%\OpenAI\Codex`），无法经启动参数关闭。允许该类外部策略影响有效配置。 | 不允许个人 settings、skills、MCP、hooks 或环境变量因此被一并继承；仍执行 NEKOS 的请求与结果契约检查。 |

这两项是具名、显式、长期可选的兼容边界，不是静默回退或临时豁免。各 backend 只接受经其适配器确认适用的变体；不得使用任意字符串或 `allow_all`。推荐配置为 `allowed_exceptions = []`，只有用户在配置中显式选择例外才允许使用。批准本提案不等于为当前运行环境自动启用例外。

关闭例外后，若环境无法满足严格条件则失败，不复用按例外启动的进程或会话。未知环境标记为未验证，不能用例外把未知的全部外部行为视为可信。上游无法提供足够隔离能力时明确报告不支持。

替代方案及取舍：仅增加 env_remove 黑名单无法覆盖新增变量；仅更换 HOME 不能覆盖 keyring 与机器策略；复制个人登录会耦合凭据格式和刷新；逐功能独立登录增加维护负担；容器或独立 OS 用户超出本次选择的部署边界。严格拒绝所有不支持的后端会影响现有 CLI 可用性，因此用户选择允许上述具名例外。

## CLI 启动及目录契约

每个启用的 CLI backend 显式声明 `profile_dir`、执行搜索路径、代理与 CA 设置、`allowed_exceptions`。不同 backend 保存完整独立值，复用类型不继承配置。禁用表继续只接受 `enabled = false`。路径相对于 runtime 文件解析。

profile 中区分持久 HOME、配置、缓存、状态和临时工作目录；Unix 目录权限为 0700、Windows 使用受保护 NTFS DACL（仅当前用户、`SYSTEM`、`Administrators`）并检查 `FILE_ATTRIBUTE_REPARSE_POINT` 拒绝符号链接/联接点逃逸，凭据文件限制为当前用户访问。拒绝不同 backend 使用相同或重叠 profile，拒绝受管目录经符号链接或重解析点逃出 profile。不修改或清理用户个人目录。工作目录必须避免通过祖先路径发现仓库指令；验证配置向上查找行为，不能仅依靠 cwd 在 `.nekos/` 下便声称独立。

profile 持有原子创建的随机持久身份。进程退出保留登录、原生会话及身份；仅按现有共享所有权规则清理临时文件。创建和加载身份需处理多进程竞争，配置校验完成后才创建运行目录。profile 生命周期与临时 WorkingDirectory 生命周期分开。

inference 层统一构造所有 CLI Command：解析并固定 binary 绝对路径；清空继承环境；设置专属 HOME、XDG、临时路径及显式执行搜索路径；按后端编码代理与 CA 参数。不得修改 NEKOS 主进程的环境。禁止任意环境透传，认证检查、登录与推理共用相同构造入口。Unix 保留 `process_group(0)`，Windows 通过 Job Object 与 `CREATE_NEW_PROCESS_GROUP`（非交互/推理另设 `CREATE_NO_WINDOW`）实现超时和取消时的进程树回收。

### Windows 平台隔离适配

针对原生 Windows（`x86_64-pc-windows-msvc`），遵循以下平台契约，且真实 Windows CLI 隔离能力在完成实测前保持“待实测”：

- **进程树与 `unsafe` 边界**：通过独立 crate `nekos-windows-isolation` 封装 Win32 调用，使核心 crate 保持 `unsafe_code = "forbid"`。子进程以 `CREATE_SUSPENDED` + `CREATE_NEW_PROCESS_GROUP`（非交互及推理调用另设 `CREATE_NO_WINDOW`）启动，在首条用户代码执行前绑定启用 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Job Object 再恢复线程；绑定前由启动线程的临时调试连接负责异常退出清理；认证收尾显式终止 Job 并等待活动进程数归零，取消等待时关闭 Job 句柄触发内核回收。交互式 `login` 直接继承当前控制台（无 `tcsetpgrp`），仅清除 `CREATE_NO_WINDOW` 而保留 `CREATE_NEW_PROCESS_GROUP` 与 Job Object 绑定，以便在 `Ctrl+C` 或退出时完整清理进程树。
- **环境清空与路径重定向**：执行 `env_clear()` 后仅保留最小固定 OS 运行时白名单（`SystemRoot`、`WINDIR`、`COMSPEC`、`PATHEXT`、`NUMBER_OF_PROCESSORS`、`PROCESSOR_ARCHITECTURE`），并将 `USERPROFILE`、`APPDATA`、`LOCALAPPDATA`、`TEMP`、`TMP`、`HOME` 及 `XDG_*` 重定向至专属 profile 目录。
- **目录权限与重解析点**：新建受管目录通过 `CreateDirectoryW` 原子携带受保护 NTFS DACL（`SE_DACL_PROTECTED`，仅授权当前用户、`SYSTEM`、`Administrators`）；已有目录经 `FILE_FLAG_OPEN_REPARSE_POINT` 句柄校验非重解析点、合法 owner、`SE_DACL_PROTECTED` 及当前用户完整继承权限。写入 prompt 和启动推理进程期间持有受管工作目录链的目录句柄，禁止同时重命名或转换为重解析点；文件内容先写入同目录的新文件，再原子替换目标目录项；路径重叠与项目祖先检查覆盖物理规范化路径与大小写别名，原始配置中的 `..` 在规范化前即拒绝。
- **可执行文件解析与批处理限长**：按 `.exe`、`.com`、`.cmd`、`.bat` 顺序解析可执行文件，忽略并拒绝无扩展名的 POSIX sh 垫片脚本（含绝对路径）；Windows 程序修订指纹纳入 SHA-256 文件摘要。经 `.cmd`/`.bat` 批处理启动器传递参数时在恢复挂起进程前读取实际编码后的 UTF-16 命令行并校验 `cmd.exe` 8,191 字符上限并显式报错。
- **跨平台例外路径**：`shared-keyring` 在 Windows 对应 Windows Credential Manager / DPAPI（不检查 `DBUS_SESSION_BUS_ADDRESS`）；在当前未引入独立 OS 用户的边界下，省略 `shared-keyring` 不会阻止 Windows 进程访问当前用户的 Credential Manager / DPAPI，`inspect` 与运行摘要显式标明该边界，真实独立凭据仍待实测。`managed-settings` 在 Windows 对应 Claude Code 注册表策略（`HKLM/HKCU\SOFTWARE\Policies\ClaudeCode` 的 `Settings` 值）与 `%ProgramFiles%\ClaudeCode` 下的策略文件（`managed-settings.json`、`managed-mcp.json`、`managed-settings.d\*.json`，不把空目录或已废弃的 `%ProgramData%\ClaudeCode` 误判为策略），以及 Codex 的 `%ProgramData%\codex` / `%ProgramData%\OpenAI\Codex`。

- Codex：专属 CODEX_HOME，显式文件凭据存储；app-server 启动 cwd 与 thread cwd 均受管，继续禁用工具、Apps、MCP 和 skills 注入。
- Claude：专属 CLAUDE_CONFIG_DIR 与 HOME；保留 safe mode、空 settings 来源及严格 MCP。保留 claude.ai 认证契约，不以 bare 模式改为 API key。
- Antigravity：专属 HOME 与受管 cwd，保留精简 Agent；验证实际目录及认证落点，不依赖未经验证的目录环境变量。需 keyring 时按具名例外处理。

版本兼容性通过适配器维护已验证能力范围；未知版本不自动承诺严格隔离。登录只能使用上游支持入口，NEKOS 不解析或复制个人 token。独立登录允许相同账号，但不承诺账号配额或服务端状态独立。

## HTTP 与配置身份

四个 HTTP backend 分别显式声明直连或指定代理 URL；统一关闭 reqwest 自动代理后应用配置。TLS 统一使用内置根证书，不读取环境证书路径，不允许跳过证书验证。代理 URL 中的认证信息和凭据值不得出现在 Debug、错误链或配置输出中。

HTTP 继续只读取各自 api_key_env 指定的凭据。生产及工具的独立构造路径均使用相同网络设置构造器，不能保留绕过显式网络配置的便捷入口。

backend 身份纳入 profile 身份、规范化路径、隔离策略版本、例外、有效网络配置及影响行为的配置内容摘要；不纳入 token 内容。旧物理会话和准备缓存不再兼容，从现有权威输入重建；不迁移个人会话，不删除剧情存档。

## CLI 与可观察性

新增顶层 `backend auth <backend> login|status|logout` 与 `backend inspect <backend>`。这些命令读取完整配置，但只准备所选 backend，不要求其他功能登录，也不初始化剧情数据库。普通启动行为继续由现有入口负责。

登录交互由终端层管理：使用上游认证专用入口，必须启动 TUI 的 backend 仅供人工完成登录，不自动发送生成输入。非 TTY 下不挂起等待交互；给出明确中文错误。共享 keyring 下无法独立注销时拒绝 logout。认证变更使已有进程及物理会话身份失效，不把 token 刷新等同于更换账号。

`backend inspect` 与 `:debug config` 展示 backend、binary、版本、profile、配置与认证存储方式、网络策略和例外。状态区分已验证隔离、部分隔离、未验证及不支持；允许例外的 backend 始终显示部分隔离。不得以静态 fake CLI 测试代替真实兼容验证。慢检查提供终端中立进度，诊断去 stderr，结果输出到 stdout。

持久会话元数据沿用 Boundary 固定的 debug lanes 入口，补充可理解的隔离身份信息。运维 profile 状态属于机器状态，由 inspect 查询，不能伪装为某个历史 Boundary 的状态。实现中如需新增持久字段，同时完成存储迁移和对应调试视图。

## 迁移、验证和完成标准

runtime v8 升至 v9，完整迁移 src、tools、tests、runtime 示例和相关维护文档；旧配置明确拒绝。当前启用后端切换到专属 profile 后需要重新登录，不自动访问旧登录。未启用后端不创建目录或读取凭据。

验证至少包括：

1. fake CLI 注入个人配置、指令、API key、代理及 IDE 环境，断言所有启动路径只接收声明环境，cwd 和配置目录一致；凭据值不得出现在断言失败或诊断中。
2. profile 重叠、符号链接、权限错误、并发初始化、认证缺失、例外适用性及未知版本处理。
3. 不同 profile 会话隔离、旧身份失效、并发 lane、恢复、取消及临时文件清理；退出后登录状态保留。
4. 本地 HTTP 服务验证环境代理不起作用、显式代理生效；四种后端均覆盖统一构造入口。
5. CLI 命令、帮助、中文错误、配置脱敏、非 TTY 输出、进度与现有 debug lanes 的兼容。
6. 针对实际 CLI 版本观察配置查找、认证存储和文件访问，验证个人目录及项目指令未被读取；明确机器策略和 keyring 的实际边界。真实登录需人工参与，自动测试不发送付费模型请求。

代码和配置实施后，把已验证契约整合到 backends.md、configuration.md、cli.md，更新工具说明与配置示例。没有完成真实 CLI 验证的后端不得宣布已实现完全隔离。本文的规则例外已获批准；实际启用仍必须由配置逐项声明。

## 当前实施状态

已实现：CLI 专属 profile、清空环境的统一启动入口、仓库外工作目录约束、runtime v9、认证/inspect 命令、具名例外接线、HTTP 独立代理及内置根证书、认证变更身份失效、运行态 debug 摘要。认证已补齐跨进程互斥、持久未完成标记、显式收尾错误及超时/取消进程组清理；程序文件修订进入身份并在复用前检查。HTTP 关闭环境代理与系统 CA 继承，保持证书链和主机名验证。离线测试覆盖污染环境、显式代理、认证期间旧结果拒绝及配置脱敏；fake CLI 仅证明本地契约。Windows（`x86_64-pc-windows-msvc`）已扩展独立 `nekos-windows-isolation` crate（Job Object、`CREATE_NEW_PROCESS_GROUP`/`CREATE_NO_WINDOW`、NTFS DACL 与重解析点检查、Windows 可执行文件解析及环境白名单/目录重定向，核心 crate 保持 `unsafe_code = "forbid"`）。外部 CLI 已实现内置已验证 semver 版本范围检查与异步单次 warn-only `--version` 探测，`backend inspect` 与 `:debug config` 已展示已验证/未验证版本状态与范围，且 `generation_stages` 已持久化 `cli_version`、`instructions_bytes` 与 `session_reused` 审计元数据。

尚未完成：Windows 平台真实 CLI 隔离能力实测（当前仍为待实测）、已登录生成路径的完整文件访问与端到端隔离验证、Antigravity 独立凭据/keyring 实测，以及 CLI 显式代理/CA 注入。当前所有 CLI 的隔离状态仍保持“未验证”或“部分隔离”，不能宣布完整提案交付或严格隔离已认证。真实测试需要用户在专属环境登录；HTTP 真实服务联调另需各 provider 的 API key。

沙箱会短暂向 `/tmp` 注入配置目录，触发预期的祖先检查拒绝；测试可在沙箱外并指定 `TMPDIR=/var/tmp` 执行。运行配置使用新的 `nekos-isolated-*` 工作目录名，避免复用旧 transport 创建的非私有目录；不会自动修改旧目录权限。

2026-11-15 对本机 Claude Code 2.1.303 的无模型请求认证状态检查进行了文件访问跟踪：即使指定 `--safe-mode --setting-sources ""`，当 cwd 位于仓库内部时仍打开祖先仓库的 `.claude/settings.local.json`。这证明仅设置专属 HOME 和配置目录不足以满足“不得读取个人或项目配置”的验收条件；不能由该次检查推断其内容实际改变了模型请求。实施时须将启动 cwd 放在仓库树外，并重新验证祖先扫描。该检查没有登录或发送模型请求，不构成生成路径的兼容认证。

同日完成只改变 cwd 的对照：两组均使用 `/tmp` 下相同的空 HOME、CLAUDE_CONFIG_DIR、XDG 目录及清空后重建的环境，执行相同的 `--safe-mode --setting-sources "" auth status`。仓库内 cwd 组成功打开仓库 `.claude/settings.local.json` 三次（包含路径元数据句柄）；仓库外 cwd 组没有访问 NEKOS 路径，也没有访问个人 `~/.claude`。两组均返回未登录。仓库外仍尝试查找 `/etc/claude-code` 下的组织配置，本机这些路径不存在。因此采用仓库外启动 cwd 可消除本次观察到的仓库配置读取，但不能据此宣称组织策略、已登录认证或生成路径已完全隔离。该结果约束后续目录实现，不代表 CLI 隔离已完成。

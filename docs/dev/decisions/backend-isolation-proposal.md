# LLM 后端配置与状态隔离决策

状态：用户已于 2026-11-15 批准，主体机制已实现，部分平台/端到端真实 CLI 隔离仍在验收中。当前已实现契约见[运行时与配置架构](../architecture/runtime.md#显式配置与装配)、[模型后端](../architecture/backends.md)与[CLI 契约与交互架构](../architecture/cli.md#后端环境与认证子命令契约)。

## 需求与边界

目标是阻止用户个人 CLI 配置、项目指令、环境变量、个人会话与系统代理隐式影响 NEKOS，并为每个启用的 CLI backend 维护一份独立登录。

本方案选定**配置与状态隔离**边界，不引入容器或独立 OS 用户沙箱（同一操作系统用户仍可访问其他目录，账号侧服务策略也不能靠本机配置消除）。首个验收平台为 Linux，并已同步扩展至原生 Windows（`x86_64-pc-windows-msvc`）。

## 已批准的规则例外与取舍

[开发规则](../development.md)要求配置来源显式且不隐式继承。为兼顾上游 CLI 的实际机制，允许 CLI backend 在配置中显式声明以下两项长期可选的具名例外（默认推荐 `allowed_exceptions = []`，禁止任意字符串或 `allow_all`）：

| 例外 | 需要与影响 | 仍须保证 |
| --- | --- | --- |
| `shared-keyring` | 上游 CLI 可能依赖系统凭据库（Linux D-Bus Secret Service / Windows Credential Manager & DPAPI），认证/刷新/注销可能与个人 CLI 耦合 | 不复制个人配置、不继承个人会话；状态必须标为“部分隔离”；无法独立注销时拒绝 `logout` |
| `managed-settings` | 上游 CLI 可能强制读取机器/组织策略（如 Linux `/etc/claude-code`、`/etc/codex`；Windows 注册表与 `%ProgramFiles%`/`%ProgramData%` 对应策略路径） | 不得连带继承个人 settings、skills、MCP、hooks 或环境变量；仍严格执行 NEKOS 请求与结果契约 |

**否决的替代方案**：
- 仅维护 `env_remove` 黑名单：无法覆盖上游新增变量；
- 仅替换 `HOME`：挡不住系统 keyring、机器策略与仓库祖先配置扫描；
- 复制个人登录 token：耦合上游内部凭据格式与刷新状态；
- 按功能逐个独立登录：运维负担过高；
- 容器 / 独立 OS 用户：超出当前桌面部署边界；
- 彻底拒绝所有依赖 keyring/策略的 CLI：会破坏可用性，故以显式具名例外折中。

## 关键实证：为何工作目录必须在仓库外

2026-11-15 对本机 Claude Code 2.1.303 进行无模型请求的 `auth status` 文件访问跟踪（两组使用相同的空 `HOME`/`CLAUDE_CONFIG_DIR`/`XDG` 与清空后环境，并传 `--safe-mode --setting-sources ""`，仅改变 `cwd`）：
- `cwd` 在仓库内时，仍三次打开仓库祖先路径的 `.claude/settings.local.json`；
- `cwd` 移出仓库树后，既未访问 NEKOS 仓库路径，也未访问个人 `~/.claude`（仍会探测 `/etc/claude-code` 组织策略目录）。

据此确立硬约束：**所有 CLI 后端的 `work_dir` 及其祖先不得包含 Git 仓库或个人/项目 CLI 配置目录**。

## 未完成验收项

以下事项在完成真实环境实测前，所有 CLI 后端对外仍保持“未验证”或“部分隔离”，不得宣称完成严格隔离认证：

1. Windows（`x86_64-pc-windows-msvc`）真实 CLI 隔离、Job Object 进程树回收与 Credential Manager/DPAPI 独立凭据边界实测；
2. 已登录生成路径的完整文件访问跟踪与端到端隔离审计；
3. Antigravity 独立凭据/keyring 实测；
4. CLI 后端显式代理与 CA 注入支持（当前仅 HTTP 后端支持独立代理配置）。

注：沙箱测试环境若向 `/tmp` 注入临时配置目录，会按预期触发祖先检查拒绝；验证时可在沙箱外指定 `TMPDIR=/var/tmp`。

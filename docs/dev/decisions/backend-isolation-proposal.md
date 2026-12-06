# LLM 后端配置与状态隔离决策

状态：初版于 2026-11-15 批准并实现；2026-11-27 修订（`work_dir` 按后端精确祖先边界与二进制变更解耦）已获用户批准并同步实施，部分平台/端到端真实 CLI 隔离仍在验收中。当前已实现契约见[运行时与配置架构](../architecture/runtime.md#显式配置与装配)、[模型后端](../architecture/backends.md)与[CLI 契约与交互架构](../architecture/cli.md#后端环境与认证子命令契约)。

## 已批准修订（2026-12-06）：从启动环境定位 CLI

Windows 上的 VS Code 扩展升级会改变 Codex 可执行文件的目录。终端已经能运行后端时，逐后端维护另一份搜索路径仍会导致启动失败。通配符还需要在多个已安装版本中选取一个；固定绝对路径则仍须随安装位置更新。

2026-12-06 批准采用启动终端的 PATH。入口与辅助程序共用同一搜索顺序，因此同名程序由启动者的环境选择。有效目录变化纳入后端缓存身份。隔离边界见[模型后端](../architecture/backends.md)。

Windows 发布版已用实际 Antigravity 和 Codex 完成版本探测，并用替身验证辅助程序查找；Linux 原生复验仍待完成。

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

据此确立基础约束：**所有 CLI 后端的 `work_dir` 必须位于 Git/VCS 仓库树外**（具体按后端精确边界见下文 2026-11-27 修订记录）。

## 未完成验收项

以下事项在完成真实环境实测前，所有 CLI 后端对外仍保持“未验证”或“部分隔离”，不得宣称完成严格隔离认证：

1. Windows（`x86_64-pc-windows-msvc`）真实 CLI 隔离、Job Object 进程树回收与 Credential Manager/DPAPI 独立凭据边界实测；
2. 已登录生成路径的完整文件访问跟踪与端到端隔离审计；
3. Antigravity 独立凭据/keyring 实测；
4. CLI 后端显式代理与 CA 注入支持（当前暂未支持）。

注：若将 `work_dir` 放在 `/tmp` 等全局共享目录且其他进程/沙箱向 `/tmp` 注入 `.git`，仍会按预期在启动或新 `spawn` 时触发祖先检查拒绝；推荐改用用户独占目录（如 `~/.local/state/nekos/work/<backend>`，避免与 `/tmp` 冲突）。

---

## 2026-11-27 修订记录：`work_dir` 按后端祖先边界精化与二进制变更解耦

状态：用户已于 2026-11-27 批准并实施。

### 动机与实证（2026-11-24 ~ 2026-11-27 `strace`）

初版跨后端 6 项统一祖先黑名单（含 `.claude`/`.codex`/`.gemini`）封死了整个 `$HOME` 目录树，迫使配置退到 `1777` 全局共享的 `/tmp`，并在每次常驻进程 RPC 热路径重扫祖先，导致无关进程瞬态创建的 `/tmp/.git` 在回合中途直接报错中断；同时遗漏了 `agy` 会无视 `.git` 向上扫描的 `.codeium.y*ml` 与非 Git VCS 根。另一方面，将 `binary_revision`（含 Unix `st_ctime` 与 Windows 热路径全文件 XXH3-128）绑入调用前/后硬熔断与会话缓存键，导致上游 CLI（280–315 MB）后台自动打补丁（如本机实测 `agy 1.5.16 → 1.5.18`）或硬链接/属性元数据抖动时丢弃已完成响应、强制重启 NEKOS 并无故作废热会话缓存。

在本机真实 CLI（`codex-cli 0.171.0`、`agy 1.5.16`/`1.5.18`、`claude 2.1.303`）上，使用与 NEKOS 完全一致的清空环境与正式参数做多线程行拼接 `strace -f -e trace=file,process` 对照实测：

| 场景（`cwd = <parent>/sub/work`） | `codex`（现状参数，完整 RPC 至建连前） | `codex`（加 `project_root_markers=[]` + `project_doc_max_bytes=0` + `GIT_CEILING_DIRECTORIES`） | `agy 1.5.18`（NEKOS 独立 profile，认证后 `init` + 1 轮真实 `gemini-3.8-flash-low` turn） | `claude 2.1.303`（`--safe-mode --setting-sources ""`，发 1 条消息至本地鉴权失败前） |
| --- | --- | --- | --- | --- |
| **祖先有真实 `.git` + 全量项目配置/skills/rules** | 打开祖先 `.codex/config.toml`（未信任禁用），**实际加载并启用**祖先 `.agents/skills/*` 与 `.codex/skills/*`；派生 8 次 `git` | **零打开祖先文件**，无项目配置层，`skills = []` | **打开**祖先 `AGENTS.md`、`GEMINI.md`、`.agents/rules/*`、`.agent/rules/*`、`.agents/agents/*`、`.agents/hooks.json`、`.agents/skills/*`、`.agent/skills/*`、`.gemini/config.json`、`.git/*`；派生 `git merge-base` | 打开祖先 `.claude/settings.local.json` 与 `.git/*`；派生 7 次 `git` |
| **祖先有全量 `.claude`/`.codex`/`.gemini`/`.agents`/`AGENTS.md`/`CLAUDE.md`/`GEMINI.md`，无 `.git`** | **零打开、零 `stat` 命中、零 `git`** | **零打开、零 `stat` 命中、零 `git`** | **零打开、零 `git`**（但若祖先存在 `.codeium.yaml` 则**无视 `.git` 直接打开**并可能破坏自定义 agent 加载） | **零打开**（仅 `statx` 祖先 `.claude/skills`，未打开内部文件） |
| **真实 `$HOME` 子目录**（`$HOME/.cache/.../work`，`$HOME` 含个人 `.claude`/`.codex`/`.gemini`、无 `.git`） | **零打开、零 `stat` 命中 `$HOME/.*`** | — | **零打开、零 `stat` 命中 `$HOME/.*`**（真实 turn 成功返回） | **零打开**（仅 `statx` `$HOME/.claude/skills`） |
| **脏祖先 + `work/` 内空 `git init` 哨兵** | 零打开祖先（仍对 `work/` 跑 `git`） | — | 截断 `.agents`/`.agent`/`.gemini`/`.git`，仍向上探测 `.codeium.y*ml` 与 `.hg`/`.jj`/`.citc`/`.repo` | 截断 `.claude/settings.local.json`，仍穿透打开祖先 `.git/info/exclude` |

### 采纳决策与否决的替代方案

- **按后端精确收敛祖先边界与纵深屏蔽**：所有 CLI 后端禁止祖先含 `.git`；`antigravity` 额外禁止 `.hg`/`.jj`/`.citc`/`.repo` 与 `.codeium.yaml`/`.codeium.yml`/`codeium.yaml`/`codeium.yml`；`claude-code` 在完成已登录实测前保守禁止祖先含 `.claude/skills` 与 `.git`；不再因 `$HOME` 根目录存在个人 `.claude`/`.codex`/`.gemini` 封杀非 VCS 用户独占目录。`codex-app-server` 叠加 `project_root_markers = []`、`project_doc_max_bytes = 0`（并移除上游已废弃的 `orchestrator_skills`/`tools.view_image`）与 `GIT_CEILING_DIRECTORIES` 纵深屏蔽。祖先检查在启动解析与新建子进程时执行，不在已运行常驻进程的每次 RPC 热路径重扫外部目录。
- **认证轮换与二进制变更解耦**：认证状态（`authentication/state.json` 的 `identity`/`pending`）与 `managed-settings` 强硬检查完全保持不变；二进制变更改为轻量元数据观测（Unix 去掉 `st_ctime`，Windows 去掉 `attributes` 与热路径全文件 XXH3），不再触发硬熔断或丢弃已完成响应，观测到变化时记录 `tracing::warn!` 并自动刷新 `--version` 探测；会话缓存键绑定解析后的可执行文件路径而不绑定易抖动文件元数据。
- **否决的替代方案**：
  - 仅把默认 `work_dir` 换到 `/var/tmp` 或 `/run/user/$UID`：`/var/tmp` 仍为全局共享目录，`/run/user/$UID` 不跨平台，且仍漏检 `.codeium.y*ml` 并封杀 `$HOME`；
  - 在 `work_dir` 内建空 `.git` 截断哨兵：无法彻底阻断 `claude`（穿透 `.git/info/exclude`）与 `agy`（无界 `.codeium.y*ml` 与非 Git VCS）；
  - Linux `bwrap` / mount namespace：引入外部依赖且不兼容原生 Windows 与受限容器（本机实测 `unshare -Ur -m` 权限受限失败）；
  - 保留二进制变更硬熔断或跨重启按精确文件元数据作废会话缓存：上游后台自动补丁仍会无故中断运行或清空热会话，不兼容场景由现有 `missing_session` 与协议严格校验兜底。


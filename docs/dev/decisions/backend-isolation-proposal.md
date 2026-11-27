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

---

## 修订提案（待批准，2026-11-27）：`work_dir` 祖先边界精化与二进制变更解耦

> [!IMPORTANT]
> 本节为规则修订提案，**尚未实施**，需等待用户明确批准后再修改核心不变量、架构文档、默认配置与代码。

### 1. 涉及的规则与具体需求

本提案涉及两项现有边界的修订：

1. **核心不变量 [I-10](../invariants.md) 中的 `work_dir` 祖先约束与检查时机**（对应 [backends.md](../architecture/backends.md#共享实例与进程隔离) 与 [runtime.md](../architecture/runtime.md#显式配置与装配)）：
   - 现状对所有 CLI 后端统一禁止 `work_dir` 任意祖先存在 6 个固定标记（`.git`、`.claude`、`.codex`、`.gemini`、`AGENTS.md`、`CLAUDE.md`），且在每次调用前的 `check_identity()`（包含已运行的常驻 `codex app-server` 每次 RPC）都会重扫整条祖先链。
   - **实际冲突**：正常开发机 `$HOME` 下通常存在个人 `.claude`/`.codex`/`.gemini`，导致整个 `$HOME` 树全部不可用，被迫把 `work_dir` 放在全机 `1777` 共享的 `/tmp` 下；而任意外部测试/工具在 `/tmp` 中瞬态创建 `/tmp/.git`，就会在回合运行中途（如已耗时 80 秒）直接触发 `InvalidConfiguration` 熔断整轮推理。同时，6 项固定表反而漏掉了 `agy` 实际会无视 `.git` 一路向上扫描的 `.codeium.yaml` 等标记。
2. **[backends.md](../architecture/backends.md#认证生命周期可执行文件指纹与版本探测) 中的“可执行文件身份与运行期硬失效”契约**：
   - 现状将 `binary_revision`（Unix 含 `st_ctime`，Windows 含 `attributes` 与每次检查全文件 XXH3-128 哈希）塞进 `check_identity()` 的调用前/后硬熔断，并直接编入客户端 `identity`（会话缓存键）。
   - **实际问题**：上游 CLI（`agy`、`codex`、`claude`，单文件 280–315 MB）会在后台原地自动打补丁（如本机 `agy 1.5.16 → 1.5.18`）；无内容元数据抖动（`st_ctime` / 硬链接增删 / Windows `attributes`）亦会触发误报；热路径强熔断不仅会锁死运行中 NEKOS 逼用户重启，还会在调用成功后直接丢弃已完成、已计费的合法响应，并在 Windows 热路径引入重复数百 MB 全文件读取开销。

### 2. 2026-11-24 ~ 2026-11-27 实证数据（`strace`）

在本机真实版本（`codex-cli 0.171.0`、`agy 1.5.16` & `1.5.18`、`claude 2.1.303`）上，使用与 NEKOS 完全一致的清空环境（`env -i`、独立 `HOME`/`XDG_*`/`TMPDIR`/`CODEX_HOME`/`CLAUDE_CONFIG_DIR`）与正式调用参数，经多线程行拼接 `strace -f -e trace=file,process` 对照实测：

| 场景（`cwd = <parent>/sub/work`） | `codex`（现状参数，完整 `initialize`→`config/read`→`thread/start`→`skills/list`→`turn/start` 至建连前） | `codex`（加 `project_root_markers=[]` + `project_doc_max_bytes=0` + `GIT_CEILING_DIRECTORIES`） | `agy 1.5.18`（NEKOS 独立 profile，完整认证后 `init` + 1 轮真实 `gemini-3.8-flash-low` turn） | `claude 2.1.303`（`--safe-mode --setting-sources ""`，发 1 条 `stream-json` 消息至本地鉴权失败前） |
| --- | --- | --- | --- | --- |
| **A：祖先有真实 `.git` + 全量项目配置/skills/rules** | 打开祖先 `.codex/config.toml`（未信任被禁用），**实际加载并启用**祖先 `.agents/skills/*` 与 `.codex/skills/*`；派生 8 次 `git` | **零打开祖先文件**（`opened = []`），无项目配置层，`skills = []` | **打开**祖先 `AGENTS.md`、`GEMINI.md`、`.agents/rules/*`、`.agent/rules/*`、`.agents/agents/*`、`.agents/hooks.json`、`.agents/skills/*`、`.agent/skills/*`、`.gemini/config.json`、`.git/*`；派生 `git merge-base` | 打开祖先 `.claude/settings.local.json` 与 `.git/*`；派生 7 次 `git` |
| **B：祖先有全量 `.claude`/`.codex`/`.gemini`/`.agents`/`AGENTS.md`/`CLAUDE.md`/`GEMINI.md`，但无 `.git`** | **零打开、零 `stat` 命中、零 `git`** | **零打开、零 `stat` 命中、零 `git`** | **零打开、零 `git`**（但若祖先存在 `.codeium.yaml` 则**无视 `.git` 直接打开**并可能破坏自定义 agent 加载） | **零打开**（仅 `statx` 祖先 `.claude/skills`，未打开内部文件） |
| **真实 `$HOME` 子目录**（`$HOME/.cache/.../work`，`$HOME` 实际含 `.claude`/`.codex`/`.gemini`、无 `.git`） | **零打开、零 `stat` 命中 `$HOME/.*`** | — | **零打开、零 `stat` 命中 `$HOME/.*`**（真实 turn 成功返回） | **零打开**（仅 `statx` `$HOME/.claude/skills`） |
| **D：脏祖先 + `work/` 内空 `git init` 哨兵** | 零打开祖先（仍对 `work/` 跑 `git`） | — | 截断 `.agents`/`.agent`/`.gemini`/`.git`，但仍向上探测 `.codeium.y*ml` 与 `.hg`/`.jj`/`.citc`/`.repo` | 截断 `.claude/settings.local.json`，但仍穿透打开祖先 `.git/info/exclude` |

*(另观察到：`codex 0.171.0` 启动期持续警告 NEKOS 传入的两个已失效配置项 `orchestrator_skills` 与 `tools.view_image`；本机 `unshare -Ur -m` 权限受限失败，而 `bwrap` 可用。)*

### 3. 评估过的替代方案与未采用理由

- **仅将默认 `work_dir` 换为 `/var/tmp` 或 `/run/user/$UID`，不改 I-10**：`/var/tmp` 仍是 `1777` 全局共享目录；`/run/user/$UID` 在无 systemd 容器/WSL/Windows 不通用；且仍漏检 `agy` 无界扫描的 `.codeium.y*ml`，也仍封杀整个 `$HOME`。
- **在 `work_dir` 内放空 `.git` 截断哨兵**：对 `claude` 仍会穿透读祖先 `.git/info/exclude` 并激活 `git` 行为；对 `agy` 仍无法阻止 `.codeium.y*ml` 与非 Git VCS 探测；对 `codex` 会激活对 `work/` 的 `git` 子进程调用。
- **改用 Linux `bwrap` / mount namespace 做文件系统根隔离**：引入外部二进制依赖，受限容器和原生 Windows 无法复用，超出原决策选定的桌面部署边界。
- **保留 `binary_revision` 运行期硬熔断，仅去除 `ctime` 与 Windows 热路径哈希**：上游 CLI 后台原地自动补丁更新（如 `agy 1.5.16 → 1.5.18`）仍会随机丢弃已完成响应并锁死运行中的 NEKOS 进程。
- **取消运行期硬熔断，但跨重启缓存键仍绑定精确二进制元数据（选项 B）**：每次后台小版本自动更新仍会导致重启后无故作废全部热会话缓存；若某次上游升级确实破坏旧会话兼容性，现有 `missing_session` 与协议严格校验已可兜底冷重建。

### 4. 拟议新边界、影响范围与失败行为变化

#### 4.1 `work_dir` 祖先边界与纵深屏蔽
- **按后端精确收敛祖先禁区**（替换当前跨后端一刀切 6 项表）：
  - **所有 CLI 后端**：禁止 `work_dir` 任意祖先包含 `.git`（保持禁止放在 Git 仓库内）；
  - **`antigravity`**：额外禁止任意祖先包含其他 VCS 根（`.hg`、`.jj`、`.citc`、`.repo`）与无视 VCS 向上扫描的配置文件（`.codeium.yaml`、`.codeium.yml`、`codeium.yaml`、`codeium.yml`）；
  - **`claude-code`**：因未登录实测中无 `.git` 时仍观察到 `statx` 祖先 `.claude/skills`，在完成已登录实测确认前对 `claude-code` 保守禁止祖先存在 `.claude/skills`（及 `.git`）；
  - **不再仅因 `$HOME` 存在个人 `.claude`/`.codex`/`.gemini` 根目录而封杀整个用户目录**，使默认/推荐 `work_dir` 可迁出 `/tmp`，落入用户独占目录（如 Linux `~/.local/state/nekos/work/<backend>`，Windows `%LOCALAPPDATA%\nekos\work\<backend>`）。
- **后端主动屏蔽（纵深防御）**：`codex-app-server` 在启动 `-c` 与线程 RPC 覆盖中显式加入 `project_root_markers = []`、`project_doc_max_bytes = 0`（并清理被忽略的 `orchestrator_skills`、`tools.view_image`），同时在受管进程环境注入 `GIT_CEILING_DIRECTORIES` 指向 `work_dir` 父级，防止外部目录意外出现 `.git` 时发生泄露。
- **检查时机分层**：启动期 `resolve()` / `prepare()` 与每次实际 `spawn()` 新 CLI 子进程时校验祖先边界；已启动的常驻进程（如 `codex app-server`）在 `check_identity()` 热路径中不再为每次 RPC 重扫外部目录树。

#### 4.2 认证轮换与二进制变更解耦（选项 A）
- **认证状态（`authentication/state.json` 的 `identity` 与 `pending`）与 `managed-settings` 例外检查**：**保持完全不变**——调用前/后继续硬校验，认证变更或中断 `pending` 立刻丢弃并发结果并拒绝复用旧进程和旧会话。
- **二进制变更降级为轻量观测与平滑刷新**：
  - 轻量元数据指纹：Unix 去掉 `st_ctime`（仅比较规范路径 `target`、`dev`、`ino`、`size`、`mtime`）；Windows 去掉 `attributes` 与热路径全文件 XXH3-128 哈希（仅比较 `target`、`size`、`last_write_time`）。
  - **不再**触发 `InvalidConfiguration("后端程序已更新，请重新启动 NEKOS")`，**绝不**因磁盘二进制替换丢弃已完成的有效响应，不再强制重启 NEKOS。
  - 当新 `spawn` 或显式状态检查观测到磁盘可执行文件元数据变化时：更新观测指纹、记录 `tracing::warn!`、触发重新探测一次 `--version` 以刷新 `:debug config` 与后续 `AttemptTrace.cli_version`；后续新建子进程自然运行新二进制，已运行中的常驻进程不受中断。
  - **会话缓存键（`PreparedEnvironment.identity`）**：不再包含易抖动的文件 `inode`/`mtime`/`ctime` 或内容摘要，仅绑定策略版本、后端名、解析后的可执行文件路径（不跟随自动更新 symlink 目标）、profile 认证代际与隔离配置（遵循选项 A）。

#### 4.3 保持不变的核心不变量与影响范围
- **保持不变**：环境变量 `env_clear()` 白名单注入、独立 `HOME`/`XDG`/`TMPDIR`/`CODEX_HOME`/`CLAUDE_CONFIG_DIR`、认证跨进程互斥与崩溃 `pending` 锁、无符号链接/重解析点逃逸、`profile_dir` 与 `work_dir` 互不重叠及跨后端 `profile_dir` 互不重叠、进程树隔离、核心 crate `unsafe_code = "forbid"`、`I-9` 逻辑事实边界与协议严格失败契约。
- **拟改动范围**：
  - 文档与规则：[invariants.md](../invariants.md)（I-10）、[backends.md](../architecture/backends.md)、[runtime.md](../architecture/runtime.md)、[configuration.md](../../user/configuration.md)、[maintenance.md](../../user/maintenance.md) 与本决策记录；
  - 实现与配置：`inference/src/backends/environment.rs`、`inference/src/backends/codex_app_server.rs`、`inference/src/backends/antigravity.rs`、`inference/src/backends/claude_code.rs`、`inference/src/backends/version.rs`、`runtime.toml` 及对应单测/集成测试（`tests/configuration.rs`、`tests/backend_auth_epoch.rs` 等）。

### 5. 验证方式

1. 离线测试：`cargo test -p nekos-inference` 与 `cargo test --test configuration --test backend_auth_epoch --test repo_hygiene`，覆盖按后端祖先检查（含非 VCS `$HOME` 允许、`.codeium.yaml` / `.hg` / `.jj` / `.git` 拦截）、`codex` 新增零工具/防发现参数、`st_ctime` 变化与原地替换二进制不再锁死或丢弃响应且自动重探测 `--version`，以及认证轮换仍严格丢弃并发结果并拒绝复用。
2. 真实环境验证：在迁出 `/tmp` 的 `work_dir` 下执行 `./run.sh backend inspect antigravity` 与 `codex-app-server`，并通过 `strace` 抽检确认零祖先配置打开。


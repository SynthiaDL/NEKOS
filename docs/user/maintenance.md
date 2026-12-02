# 存档维护、升级与常见问题排查

---

## 1. 存档位置与安全备份

默认存档文件位于 [runtime.toml](../../runtime.toml) 中 `database` 指定的路径（默认 `.nekos/nekos_v3.sqlite3`）。

手动备份时请先**正常退出所有 NEKOS 进程**，再复制 `.sqlite3` 文件（若旁边存在同名的 `-wal` 和 `-shm` 文件，请确保全部进程已退出后再一并处理，不要在运行中直接拷文件）。

---

## 2. 旧版数据库升级

NEKOS 不会在启动时悄悄改写旧版存档。当你升级程序版本后，如果启动时提示数据库格式过旧，请按以下两步显式升级：

1. **先关闭所有正在运行的 NEKOS 窗口**。
2. 运行独立迁移工具先检查、再升级（将路径替换为你的实际数据库路径）：

```sh
# 发布包
./bin/nekos-storage-migrate check --database ./.nekos/nekos_v3.sqlite3
./bin/nekos-storage-migrate apply --database ./.nekos/nekos_v3.sqlite3

# 从源码运行
cargo run -p nekos-storage-migrate -- check --database ./.nekos/nekos_v3.sqlite3
cargo run -p nekos-storage-migrate -- apply --database ./.nekos/nekos_v3.sqlite3
```

**升级安全保障**：
- `check` 为纯只读检查，不会改动文件。
- `apply` 在写入前会自动在原库旁边生成一份包含已提交 WAL 的完整备份（`<原文件名>.pre-migration-<时间戳>-<序号>.sqlite3`），最终事务失败时会回滚该事务。无版本旧库的早期升级阶段可能已经提交；要恢复升级前的完整状态，请关闭所有连接，保留故障现场，并使用报错中列出的备份恢复。
- 升级会保留你的全部正文历史、分支、建议选项与诊断记录，但会清理旧的临时推理缓存（下次游玩时自动重建）。
- 若 `check` 提示极早期存档中存在**无法离线核实的旧活动记录**（`recheck_required`），默认会拒绝升级以保护数据；确认可以丢弃该部分待复核活动状态（旧数据仍保存在自动备份中）后，可追加 `--reset-unverified-activities` 重新执行 `apply`。

---

## 3. CLI 后端环境检查与登录维护

如果使用 `antigravity`、`codex-app-server` 或 `claude-code` 等 CLI 后端，日常可通过以下两条命令管理受管环境与账号状态：

```sh
# 查看后端隔离配置与 CLI 版本状态（不打开剧情数据库，不泄露密钥）
./run.sh backend inspect antigravity
./run.sh backend inspect codex-app-server

# 登录 / 查看状态 / 注销（以 codex-app-server 为例；claude-code 用法相同）
./run.sh backend auth codex-app-server login
./run.sh backend auth codex-app-server status
./run.sh backend auth codex-app-server logout

# Antigravity 当前仅支持独立登录（暂无经验证的独立 status / logout 命令）
./run.sh backend auth antigravity login
```

**注意事项**：
- 登录或注销成功后，正在运行中的 NEKOS 客户端会立即失效，**请重启 NEKOS**。
- 如果认证中途终端被强行关闭或崩溃，隔离目录会保留“认证未完成（`pending`）”保护锁以防半截凭据被使用；重新完整运行一次 `backend auth <后端> login` 或 `logout` 即可自动解除。
- 外部 CLI 可执行文件在后台自动更新或原地升级时，运行中的 NEKOS 不会中断当前回合或要求重启，而是记录警告日志并自动重新探测版本（后续新建子进程会使用新版程序），不因版本号更新而阻止运行。

---

## 4. 常见启动与运行报错速查

| 报错现象 | 常见原因 | 解决方法 |
| --- | --- | --- |
| 提示找不到环境变量 / 缺失 API Key | NEKOS 不自动加载 `.env` 文件 | 按 [.env.example](../../.env.example) 在当前终端 `export KEY=...`（PowerShell 用 `$env:KEY="..."`）后再启动 |
| 提示找不到 `agy` / `codex` / `claude` | [runtime.toml](../../runtime.toml) 中 `execution_path` 仍是默认的 `/home/dev/.local/bin` | 用 `which <命令>` 查出真实目录，更新对应后端的 `execution_path` |
| 提示 `work_dir` 不合法 / 祖先包含 Git 仓库或 CLI 配置 | 为防止项目规则或配置串味，CLI 工作目录禁止放在 Git/VCS 仓库内，以及存在 `.codeium.yaml`（Antigravity）或 `.claude/skills`（Claude Code）等祖先标记的目录下 | 将 `work_dir` 改为仓库外的用户独占目录（如 Linux `~/.local/state/nekos/work/<backend>`、Windows `%LOCALAPPDATA%\nekos\work\<backend>`；若使用 Claude Code 且主目录存在 `.claude/skills`，可改用 `/run/user/$UID/nekos-work/claude-code` 等不含该祖先的路径），避免放在 `/tmp` 等全局共享目录；与同后端 `profile_dir` 互不重叠（不同后端的 `profile_dir` 也不可重叠，建议 `work_dir` 同样按后端分开） |
| 提示 `disabled backend must only specify enabled = false` | 禁用某个后端时保留了多余字段 | 删掉或注释掉该段下除 `enabled = false` 之外的所有键 |
| 提示当前会话已被占用 | 已有另一个 NEKOS 窗口选中了同一个存档 | 关闭另一个窗口，或在当前窗口切换其他存档 / `:fork` 新分支 |
| 提示数据库版本不匹配 | 程序升级后存档仍是旧布局 | 停止所有 NEKOS 进程，按上文第 2 节运行 `nekos-storage-migrate apply` |
| 回合中途超时或网络报错 | 上游服务波动、CLI 后端超过 `turn_timeout_seconds` 或创意规划超过 `timeout_seconds` | 存档不受影响；输入 `:retry` 重试。若使用 CLI 后端可按需调大 [runtime.toml](../../runtime.toml) 对应后端的 `turn_timeout_seconds`（HTTP 后端无此项）；若超时在创意规划阶段可调整 [planning.toml](../../planning.toml) 对应段的 `timeout_seconds` |
| 启动时提示模型缺少上下文窗口或比例配置不合法 | 启用后端未声明全部启用槽位所用模型的上下文上限，或告警比例未严格小于错误比例 | 在 [runtime.toml](../../runtime.toml) 对应后端下补齐缺失模型的上下文窗口大小，并确保 `0 < 告警比例 < 错误比例 <= 1` |
| 回合出现上下文告警，或因上下文超限被拦截 | 长会话累积历史或全量审校单步输入接近/达到配置上限 | 存档未受损；运行 `:debug lanes` 与 `:debug attempt` 查看具体占用最高的阶段，可按需在 [runtime.toml](../../runtime.toml) 换用更大上下文窗口的模型、在 [planning.toml](../../planning.toml) / [review.toml](../../review.toml) / [options.toml](../../options.toml) 调低 `history` 的压缩上限（`compaction_limit`）或改为压缩策略，或使用 `:fork` 开启新分支 |

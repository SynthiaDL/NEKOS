# NEKOS（Linux GNU 预编译发布包）

本分发包适用于 `x86_64-unknown-linux-gnu` 环境，开箱包含可执行程序、完整配置、人物提示词、内置日常场景与离线用户文档。

---

## 目录结构

- `run.sh`：便捷启动脚本（自动传入 `--config "$DIR/runtime.toml"`）
- `bin/nekos`：主程序
- `bin/nekos-storage-migrate`：旧版存档数据库升级工具
- `docs/user/`：离线用户文档（强烈建议从 [快速开始](docs/user/quickstart.md) 读起）
- `runtime.toml`、`planning.toml`、`writing.toml`、`review.toml`、`options.toml`：各模块显式配置
- `prompts/`：人物指南与创意目录
- `scenes/`：内置日常场景（`la-soleil-*`）
- `.env.example`：API Key 环境变量名示例

---

## 三步开始游玩

### 1. 准备 AI 账号（二选一）

- **方式 A：使用已有订阅的命令行工具（默认配置 `antigravity` / `codex_app_server`）**
  1. 确保本机已安装 `agy` 与 `codex`（或其他你启用的 CLI）。
  2. 检查 `runtime.toml` 中的 `execution_path`：默认包含 `/home/dev/.local/bin`，若当前用户名不是 `dev` 或工具在其他目录，请改为实际目录。
  3. 在隔离环境中登录一次：
     ```sh
     ./run.sh backend inspect antigravity
     ./run.sh backend auth antigravity login
     ./run.sh backend auth codex-app-server login
     ```

- **方式 B：使用 API Key（`gemini` / `openai` / `openrouter` / `deepseek`）**
  1. 在 `runtime.toml` 中禁用不需要的 CLI 后端（仅保留 `enabled = false`），启用目标 HTTP 后端，并将各功能段落改为对应后端与模型；若更换了 `[draft].model`，请同步在 `review.toml` 中更新或移除 `[[expression_tasks]]`（及 `runtime.toml` 对应段），详见 [进阶配置与取舍](docs/user/configuration.md)。
  2. 在终端导出对应 API Key（参考 `.env.example`，程序不自动读取 `.env`）。

### 2. 启动程序

```sh
./run.sh
```

### 3. 选择场景开始第一场故事

进入交互界面后输入：

```text
:scene list
:session new la-soleil-friday
```

随后直接输入你的动作与台词即可推进故事；不知怎么接话时输入 `:options` 获取建议，退出输入 `:quit`。

---

## 更多文档与常用命令

- **[5 分钟快速开始](docs/user/quickstart.md)**
- **[日常游玩手册](docs/user/playing.md)**（建议选项、存档与分叉回档、Markdown 导出、快捷键）
- **[进阶配置与取舍](docs/user/configuration.md)**（模型分层搭配、降本提速与故事节奏调参）
- **[自定义场景与设定](docs/user/custom-scenes.md)**
- **[存档维护与报错排查](docs/user/maintenance.md)**

```sh
# 查看命令行帮助
./run.sh --help

# 升级旧版存档数据库（执行前请先关闭所有 NEKOS 进程）
./bin/nekos-storage-migrate check --database ./.nekos/nekos_v3.sqlite3
./bin/nekos-storage-migrate apply --database ./.nekos/nekos_v3.sqlite3
```

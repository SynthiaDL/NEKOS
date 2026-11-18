# NEKOS (Linux GNU Distribution)

本分发包适用于 `x86_64-unknown-linux-gnu` 环境，包含可执行文件、当前完整配置、`prompts/` 与日常场景 `scenes/`。

## 目录结构

- `bin/nekos`：主程序
- `bin/nekos-storage-migrate`：离线 SQLite 数据库迁移工具
- `run.sh`：便捷启动脚本（显式传入 `--config "$DIR/runtime.toml"`）
- `runtime.toml`、`planning.toml`、`writing.toml`、`review.toml`、`options.toml`：显式运行时与各模块配置
- `prompts/`：完整提示词与目录数据
- `scenes/`：日常场景定义
- `.env.example`：HTTP 后端 API Key 环境变量示例

## 运行前准备

### 1. 若使用 CLI 后端（默认 `antigravity` / `codex_app_server`）

1. 确保目标机器已安装对应 CLI（如 `agy`、`codex` 或 `claude`）。
2. 检查 `runtime.toml` 中对应后端的 `execution_path`：
   - 仓库默认配置包含 `/home/dev/.local/bin`；若当前系统用户名不是 `dev` 或 CLI 安装在其他目录（例如 `~/.local/bin`、`/usr/local/bin`），请将 `execution_path` 修改为实际所在目录。
3. 在隔离环境中完成一次认证：
   ```sh
   ./run.sh backend inspect antigravity
   ./run.sh backend auth antigravity login
   ./run.sh backend auth codex-app-server login
   ```

### 2. 若使用 HTTP 后端（`gemini` / `openai` / `openrouter` / `deepseek`）

1. 在 `runtime.toml` 中将对应 `[llm_backends.<name>]` 的 `enabled = false` 替换为完整配置。
2. 按 `.env.example` 显式导出对应环境变量（程序不会自动读取 `.env`）。

## 启动与常用命令

```sh
# 启动交互式 REPL
./run.sh

# 查看帮助
./run.sh --help

# 检查或升级已有 SQLite 数据库（升级前先停止所有 runtime 进程）
./bin/nekos-storage-migrate check --database ./.nekos/nekos_v3.sqlite3
./bin/nekos-storage-migrate apply --database ./.nekos/nekos_v3.sqlite3
```

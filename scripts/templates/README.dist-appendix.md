---

## 本发布包目录

- 根目录的启动脚本自动加载随包配置。Windows 在 PowerShell 中运行 `.\run.cmd --help`，Linux 运行 `./run.sh --help`。
- `bin/`：主程序和旧版存档数据库升级工具（用法见[存档维护与排错](docs/user/maintenance.md)）
- `docs/user/`：离线用户文档（首次游玩请直接从[快速开始](docs/user/quickstart.md)读起）
- `runtime.toml`、`planning.toml`、`writing.toml`、`review.toml`、`options.toml`：显式配置文件（首次使用请按[快速开始](docs/user/quickstart.md)确认后端程序位于启动终端的 PATH 中）
- `prompts/`、`scenes/`：内置《NEKOPARA》La Soleil 人物提示词与日常场景
- `scripts/`：局域网手机模式证书签发脚本（用法见[手机游玩](docs/user/mobile.md)）

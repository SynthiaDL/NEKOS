---

## 本发布包目录（Linux GNU `x86_64`）

- `run.sh`：便捷启动脚本（自动传入 `--config "$DIR/runtime.toml"`，可用 `./run.sh --help` 查看帮助）
- `bin/nekos`：主程序
- `bin/nekos-storage-migrate`：旧版存档数据库显式升级工具（用法见[存档维护与排错](docs/user/maintenance.md)）
- `docs/user/`：离线用户文档（首次游玩请直接从[快速开始](docs/user/quickstart.md)读起）
- `runtime.toml`、`planning.toml`、`writing.toml`、`review.toml`、`options.toml`：显式配置文件（首次使用请按[快速开始](docs/user/quickstart.md)检查 `runtime.toml` 中的 `execution_path`）
- `prompts/`、`scenes/`：内置《NEKOPARA》La Soleil 人物提示词与日常场景

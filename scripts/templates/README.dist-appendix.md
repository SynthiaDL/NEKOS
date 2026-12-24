---

## 本发布包目录

- 根目录的启动脚本自动加载随包配置。Windows 在 PowerShell 中运行 `.\run.cmd --help`，Linux 运行 `./run.sh --help`。
- `bin/`：主程序和旧版存档数据库升级工具（用法见[存档维护与排错](docs/user/maintenance.md)）
- `docs/user/`：离线用户文档（首次游玩请直接从[快速开始](docs/user/quickstart.md)读起）
- [启动配置](runtime.toml)选择作品和存档。[作品入口](content/nekopara/pack.toml)指向各功能配置、开局和演出资源。
- [作品说明](content/nekopara/NOTICE.md)和[自定义场景与设定](docs/user/custom-scenes.md)介绍本作和切换方式。
- `scripts/`：Web 服务证书签发脚本（用法见[浏览器游玩](docs/user/web.md)）

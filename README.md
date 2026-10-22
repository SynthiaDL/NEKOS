# NEKOS

持久化的生成式角色扮演运行时，使用 Rust 实现规划、生成、审校与分支提交。

## 运行

配置入口为 [runtime.toml](runtime.toml)，分别引用规划、写作和审校的 [planning.toml](planning.toml)、[writing.toml](writing.toml)、[review.toml](review.toml)。完成所选 CLI 后端的登录，或按 [.env.example](.env.example) 显式导出 HTTP 凭据；程序不自动读取 `.env`。

```sh
cargo run -- --help
cargo run -- --config runtime.toml
```

已有旧版数据库需先停止 runtime，并显式运行 [数据库迁移工具](storage-migrate/README.md)；启动不再自动升级旧库。空库直接初始化为当前布局。

模型调用会使用所配置账号或 API 的额度。各功能的模型分工和可选后端以配置文件及配置文档为准。

## 开发

```sh
cargo test
cargo test -p nekos-tools
cargo test -p nekos-storage-schema -p nekos-storage-migrate
cargo clippy --workspace --all-targets
```

默认 workspace 成员为主程序；实验工具在独立的 `nekos-tools` 包中，数据库维护在 `nekos-storage-migrate` 包中，当前 SQLite 布局由 `nekos-storage-schema` 共享。工具用途、离线导出方式和付费调用参数见 [工具说明](tools/README.md)。场景输入见 [scenes](scenes/README.md)。

当前设计和使用约定见 [文档索引](docs/README.md)。临时实验及 agent 的 session 记录放在本地 `worklog/`，不进入 Git。

# NEKOS

持久化的生成式角色扮演运行时，使用 Rust 实现规划、生成、审校与分支提交。

## 运行

配置入口见 [runtime.toml](runtime.toml) 与 [prompts.toml](prompts.toml)。完成所选 CLI 后端的登录，或按 [.env.example](.env.example) 显式导出 HTTP 凭据；程序不自动读取 `.env`。

```sh
cargo run -- --help
cargo run -- --config runtime.toml
```

模型调用会使用所配置账号或 API 的额度。默认角色分工和可选后端以 CLI 参数定义及配置示例为准。

## 开发

```sh
cargo test
cargo test -p nekos-tools
cargo clippy --workspace --all-targets
```

默认 workspace 成员为主程序；实验工具在独立的 `nekos-tools` 包中。工具用途、离线导出方式和付费调用参数见 [工具说明](tools/README.md)。场景输入见 [scenes](scenes/README.md)。

当前设计和使用约定见 [文档索引](docs/README.md)。临时实验及 agent 的 session 记录放在本地 `worklog/`，不进入 Git。

# NEKOS

持久化的生成式角色扮演运行时，使用 Rust 实现规划、生成、审校与分支提交。

## 运行

配置入口为 [runtime.toml](runtime.toml)，分别引用规划、写作、审校与按需选项的 [planning.toml](planning.toml)、[writing.toml](writing.toml)、[review.toml](review.toml) 与 [options.toml](options.toml)。完成所选 CLI 后端的登录，或按 [.env.example](.env.example) 显式导出 HTTP 凭据；程序不自动读取 `.env`。

```sh
cargo run -- --help
cargo run -- --config runtime.toml
```

已有旧版数据库需先停止 runtime，并显式运行 [数据库迁移工具](storage-migrate/README.md)；启动不再自动升级旧库。空库直接初始化为当前布局。

模型调用会使用所配置账号或 API 的额度。各功能的模型分工和可选后端以跟踪的 TOML 配置文件为准。

## 开发

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

默认 workspace 成员为主程序，完整回归使用 `--workspace`。中立契约、存储和推理分别位于 `nekos-contracts`、`nekos-storage`、`nekos-inference`，依赖关系见[运行时与配置架构](docs/architecture/runtime.md#职责与-cargo-包边界)；实验工具在独立的 `nekos-tools` 包中，数据库维护在 `nekos-storage-migrate` 包中，当前 SQLite 布局由 `nekos-storage-schema` 共享。工具用途、离线导出方式和付费调用参数见 [工具说明](tools/README.md)。场景输入见 [scenes](scenes/README.md)。

当前设计和使用约定见 [文档索引](docs/README.md)。临时实验及 agent 的 session 记录放在本地 `worklog/`，不进入 Git。

## 打包与分发（Linux GNU）

仅支持 `x86_64-unknown-linux-gnu`。运行以下命令构建并打包发布归档（包含 release 二进制、完整配置、`prompts/` 与 `la-soleil-*` 场景，产物输出至 `dist/`）：

```sh
bash scripts/package-linux-gnu.sh
```

发布构建只编译 `nekos` 和 `nekos-storage-migrate` 两个可执行文件。Windows 和 Linux 工作流均运行完整 workspace 测试，测试构建保留回溯所需的文件名和行号，测试失败后也允许保存 Cargo 依赖缓存。

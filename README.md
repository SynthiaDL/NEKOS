# NEKOS

一个在命令行运行的**多角色日常群像互动程序**，默认内置《NEKOPARA》La Soleil 的猫娘日常设定与场景——让你和一群各有脾气与小念头的角色一起过轻松热闹的日常，彼此搭腔接梗、长回合也不易崩人设或复读，并支持随时旁观、分叉回档与 Markdown 导出。

---

## 我想开始游玩（用户文档）

无需了解大模型原理或 Rust 开发，按顺序阅读即可上手（预编译发布包解压后通过 `./run.sh` 启动，源码运行方式见快速开始）：

- **[快速开始（5 分钟跑通）](docs/user/quickstart.md)**：配置受支持的本地 AI 命令行工具（Antigravity / Codex / Claude Code），开启第一段日常
- **[日常游玩手册](docs/user/playing.md)**：写台词与动作、`:options` 灵感建议、`:fork` 时光分叉与 `:export` 导出
- **[进阶配置与取舍](docs/user/configuration.md)**：默认基线与槽位分工、提速省额取舍与日常节奏调参
- **[自定义场景与设定](docs/user/custom-scenes.md)**：编写新场景文件，或替换角色名单、提示词与配置以迁移到其他日常群像题材
- **[存档维护与排错](docs/user/maintenance.md)**：备份存档、显式升级旧版数据库与常见报错处理

> 提示：模型调用会消耗你所配置的账号额度；程序通过独立隔离环境调用本地 CLI，不自动读取 `.env`。

<!-- nekos:dist-readme-end -->

---

## 我想了解架构或参与开发（开发者文档）

先看**系统全貌**与**核心不变量**，再按专题查阅文档索引：

- **[系统全貌导览](docs/dev/overview.md)**：Crate 分层图、一轮回合端到端流程图、核心术语表与扩展配方
- **[核心不变量总表](docs/dev/invariants.md)**：人类开发者与 Coding Agent 必须守住的 12 条红线与守卫手段
- **[开发规则与设计变更](docs/dev/development.md)**：改动归属、泛型 Typestate 边界、显式配置与审批流程
- **[完整文档导航](docs/README.md)**：架构、业务行为、内置内容规范、设计决策与参考数据总索引

```sh
# 默认 workspace 成员为主程序，完整回归请使用 --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
```

其他模块入口：离线数据库迁移工具见 [storage-migrate/README.md](storage-migrate/README.md)，离线实验与审计工具见 [tools/README.md](tools/README.md)，内置场景见 [scenes/README.md](scenes/README.md)。本地实验与 agent 会话笔记放在 `worklog/`（不进入 Git）。

---

## 打包与分发（Linux GNU）

仅支持 `x86_64-unknown-linux-gnu`。以下命令会构建并打包发布归档（包含 release 二进制、完整配置、`prompts/`、`la-soleil-*` 场景与离线用户文档 `docs/user/`，产物输出至 `dist/`）：

```sh
bash scripts/package-linux-gnu.sh
```

发布构建只编译 `nekos` 和 `nekos-storage-migrate` 两个可执行文件。Windows 和 Linux CI 工作流均运行完整 workspace 测试。

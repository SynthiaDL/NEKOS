# NEKOS

一个在命令行运行的**多角色日常群像互动程序**，可搭配独立的《NEKOPARA》作品包，体验 La Soleil 的日常——让你和一群各有脾气与小念头的角色一起过轻松热闹的日常，彼此搭腔接梗、长回合也不易崩人设或复读，并支持随时旁观、分叉回档与 Markdown 导出。

[作品说明](content/nekopara/NOTICE.md) · [安装与切换作品](docs/user/custom-scenes.md#切换作品)

## 许可范围

NEKOS 引擎、通用工具和通用提示词采用 [Apache License 2.0](LICENSE)。

**《NEKOPARA》作品包**（`content/nekopara/`）适用[作品包有限使用许可](content/nekopara/LICENSE.md)，允许个人非商业游玩、备份和自用修改。原作及其他第三方权利由各自的权利人保留，本项目不授予这些权利。

---

## 我想开始游玩（用户文档）

无需了解大模型原理或 Rust 开发，按顺序阅读即可上手。先解压适合系统的引擎包，再将同版本的作品 ZIP 解压到启动脚本所在目录。Windows 在 PowerShell 中运行 `.\run.cmd`，Linux 运行 `./run.sh`。

- **[快速开始（5 分钟跑通）](docs/user/quickstart.md)**：配置受支持的本地 AI 命令行工具（Antigravity / Codex / Claude Code），开启第一段日常
- **[日常游玩手册](docs/user/playing.md)**：写台词与动作、`:options` 灵感建议、`:fork` 时光分叉与 `:export` 导出
- **[浏览器游玩](docs/user/web.md)**：用电脑、平板或手机打开配对链接，也可扫码连接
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

从源码构建主程序需要 Node.js 22.18 或更高版本。首次检出或前端锁文件变化后，在仓库根目录执行 `npm ci --ignore-scripts`。Cargo 会自动构建并嵌入 Web 客户端，发行包不依赖 Node.js。详见[Web 服务构建与验证](docs/dev/architecture/web.md#构建与验证)。

```sh
# 默认 workspace 成员为主程序，完整回归请使用 --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
```

其他模块入口：离线数据库迁移工具见 [storage-migrate/README.md](storage-migrate/README.md)，离线实验与审计工具见 [tools/probes/README.md](tools/probes/README.md)（工具总览见 [tools/README.md](tools/README.md)），内置场景见 [content/nekopara/scenes/README.md](content/nekopara/scenes/README.md)。本地实验与 agent 会话笔记放在 `worklog/`（不进入 Git）。

---

## 独立 ADV 预览

安装前端依赖后，在仓库根目录运行 `node scripts/adv-preview.ts`，打开终端显示的本机地址。可预览两个日常开局共用的[背景包](content/nekopara/assets/backgrounds/manifest.json)，也可以离线回放已有分页。操作与数据入口见 [ADV 视图](src/cli/repl/web/frontend/adv/README.md)。当前预览不会启动模型或修改游戏存档。

## 打包与分发

在 Windows 或 Linux 准备 Python 3.11 及以上版本。两个平台分别产出引擎包和通用的作品 ZIP。引擎只包含程序、迁移工具、启动和证书脚本、通用提示词与许可证。作品包包含启动配置、离线游玩文档、角色与场景、[背景素材](content/nekopara/assets/backgrounds/review.md)和[立绘清单](content/nekopara/assets/characters/v1/manifest.json)列出的八张 PNG。旧内部版立绘、参考图、评测和制作资料不发布。两套打包脚本都可加 `--engine-only` 在没有作品目录时单独构建引擎。

```sh
bash scripts/package-linux-gnu.sh
```

Windows（MSVC、Python 3.11 或更高版本）：

```powershell
python scripts/package-windows.py
```

GitHub Actions 的 **CI and Release** 工作流会在 Pull Request 及 `main` 分支推送时运行 Linux 与 Windows 全量工作区测试；手动触发工作流会在测试通过后构建并上传双平台引擎包、通用作品包与 `.sha256` Artifacts；推送 `v*` 标签时，双平台均通过后会自动创建草稿（Draft）GitHub Release 并挂载双平台压缩包与 `.sha256` 校验文件。

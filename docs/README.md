# 文档导航

NEKOS 文档按读者角色严格分为**用户文档（`docs/user/`）**与**开发者文档（`docs/dev/`）**两套体系；`worklog/` 仅保存本地实验、原始输出与临时结论，不作为维护文档依据。

---

## 使用 NEKOS（面向玩家与进阶用户）

| 你要做什么 | 从这里开始 |
| --- | --- |
| 用浏览器配对游玩、配置证书与安装到主屏幕 | [浏览器游玩](user/web.md) |
| 零基础首次安装、配置 AI 来源并跑通第一场故事 | [快速开始](user/quickstart.md) |
| 掌握对话写法、建议选项、存档切换、分叉回档与导出 | [日常游玩手册](user/playing.md) |
| 理解不同后端/模型分工与质量、速度、费用、节奏的取舍 | [进阶配置与取舍](user/configuration.md) |
| 编写自己的开局场景或定制角色与提示词 | [自定义场景与设定](user/custom-scenes.md)、[内置场景说明](../content/nekopara/scenes/README.md) |
| 备份存档、升级旧版数据库、管理登录态或排查报错 | [存档维护与排错](user/maintenance.md) |

---

## 参与开发与维护（面向开发者与 Coding Agent）

新开发者与 Agent 推荐阅读顺序：**[系统全貌导览](dev/overview.md) → [核心不变量总表](dev/invariants.md) → [开发规则](dev/development.md)**，再按需查阅专题：

| 你要做什么 | 从这里开始 |
| --- | --- |
| 一页掌握 Crate 依赖、端到端回合流程、核心术语与扩展配方 | [系统全貌导览](dev/overview.md) |
| 改动前核对全系统不可打破的 12 条红线与守卫方式 | [核心不变量总表](dev/invariants.md) |
| 审查改动时复核错误路径、判定严重度和编写验收断言 | [正确性审查清单](dev/correctness-review.md) |
| 明确改动归属、Typestate 校验边界、显式配置与审批流程 | [开发规则与设计变更](dev/development.md) |
| 判断桌面、平板和手机的设计取舍，设计共享控件并复核浏览器截图 | [设备定位](dev/frontend.md#设备定位与设计取舍) · [前端设计与验收规范](dev/frontend.md) |
| 理解组件所有权、单 session 锁、控制流分层与启动装配 | [运行时与配置架构](dev/architecture/runtime.md) |
| 理解 Web 服务权限、并发与测试 | [Web 服务](dev/architecture/web.md) |
| 理解 CLI 交互契约、标准流边界、中断安全与四层代码分层 | [CLI 契约与交互架构](dev/architecture/cli.md) |
| 理解事务、分支边界、幂等提交与显式迁移契约 | [持久化与分支边界](dev/architecture/persistence.md)、[迁移工具](../storage-migrate/README.md) |
| 理解模型后端协议、隔离边界、`CacheStrategy`、Compaction 状态机与 `PrefixGroup` | [模型后端](dev/architecture/backends.md) |
| 理解识别、选角、人物特质、独立关系与人物、剧情分路调度 | [规划、选角与创作](dev/behavior/planning.md) |
| 理解正文生成、审校返修、重复修正、表达控制与建议选项 | [写作、审校与辅助生成](dev/behavior/writing-and-review.md) |
| 维护内置 Nekopara 人物指南、原作证据库与专项回归评测 | [人物指南与来源](dev/content/characters.md)、[实验与评估](dev/content/evaluation.md) |
| 运行离线探测（含 ADV 判景/分镜）、存档只读审计与原作证据校验 | [探测、回放与离线审计](../tools/probes/README.md) · [工具总览](../tools/README.md) |
| 预览角色立绘、讨论标注、分层试画、生成与选择底稿（离线美术工具） | [立绘工作台与独立预览](../tools/character/README.md) · [工作台决策](../tools/character/DECISIONS.md) |
| 查看运行时、后端隔离、资源所有权与动态资源校验决策 | [后端隔离](dev/decisions/backend-isolation.md)、[存档租约与资源所有权](dev/decisions/session-and-cli-ownership.md)、[本地动态待机与驱动校验](dev/decisions/emote-idle-assets.md) |
| 查看规划调度、人物动机、喜剧与待机愿望的机制决策 | [现场与调度](dev/decisions/planning-settlement-and-scheduling.md)、[主动动机与回收切入](dev/decisions/characterization-and-payoff-writer.md)、[喜剧首拍与连续笑点](dev/decisions/comedy-writer-and-running-gag.md)、[待机人物愿望](dev/decisions/character-wish.md) |

---

## 目录职责与单一权威源原则

| 目录 | 定位与落位规则 |
| --- | --- |
| `docs/user/` | 面向最终用户与进阶配置者的指南（不假设 LLM/Rust 背景，随发布包一并分发） |
| `docs/dev/` 顶层 | 跨模块通用入口与工程/验收规范（`overview.md`、`invariants.md`、`development.md`、`correctness-review.md`、`frontend.md`） |
| `docs/dev/architecture/` | 核心运行时、模型后端、持久化、CLI 与 Web 服务的架构和契约 |
| `docs/dev/behavior/` | 叙事引擎核心业务行为（规划、选角、写作、审校、表达控制与建议选项） |
| `docs/dev/content/` | 内置内容包（NEKOPARA）人物指南编写规范、通用评估方法与回归场景索引 |
| `docs/dev/decisions/` | 核心引擎架构与机制的现行决策记录（按主题归口，不收外围工具文档或已退役空壳） |
| `docs/reference/` | 结构化来源证据库等参考数据（由 `cargo run -p nekos-tools --bin evidence` 校验） |
| `tools/<tool>/`、`storage-migrate/`、`content/<pack>/` | 独立外围工具的操作手册与自身决策（如 [tools/probes/README.md](../tools/probes/README.md)、[tools/character/README.md](../tools/character/README.md)、[DECISIONS.md](../tools/character/DECISIONS.md)）及作品专属美术/场景说明，就近随所属目录维护，不塞入 `docs/dev/` |

**单一权威源（SSOT）原则**：文档只维护代码里无法直接读出的信息——用户操作流程、配置取舍、系统全貌、架构边界、业务不变量、设计决策与运维警告。凡代码、配置或命令帮助能直接回答的细节，均不抄入 Markdown：

- 完整配置项、字段范围与推荐值以[作品入口](../content/nekopara/pack.toml)、[runtime.toml](../runtime.toml)、[planning.toml](../content/nekopara/planning.toml)、[writing.toml](../content/nekopara/writing.toml)、[review.toml](../content/nekopara/review.toml)、[options.toml](../content/nekopara/options.toml) 和 [prompts/](../prompts) 为准；
- 精确版本号、结构体/typestate 枚举与内部模块清单以源码为准；
- CLI 完整参数与 `:debug` 输出格式以 `--help` / `:help` 和实际输出为准；
- 逐版本历史升级逻辑以 [storage-migrate](../storage-migrate/README.md) 源码与 Git 历史为准；
- 跨组件世界投影的“应见 / 禁见”边界以 [tests/projection_matrix.rs](../tests/projection_matrix.rs) 为准。

其他辅助入口：工具总览见 [tools/README.md](../tools/README.md)，探测与审计工具见 [tools/probes/README.md](../tools/probes/README.md)，立绘工作台见 [tools/character/README.md](../tools/character/README.md)，数据库迁移见 [storage-migrate/README.md](../storage-migrate/README.md)，作品包见 [NEKOPARA](../content/nekopara/README.md)，内置场景见 [场景说明](../content/nekopara/scenes/README.md)。

---

## 维护规则

1. **受众边界清晰**：`docs/user/` 禁止引入内部 Rust 结构体、源码路径或仅开发版存在的相对链接（确保随发布包独立可读）；开发者契约与实现边界统一维护在 `docs/dev/`。
2. **同步更新**：修改架构边界、业务不变量、配置原则或用户可见契约时，在同一提交更新对应文档；不把文档拆成“实现流水账”反复同步。
3. **一处权威**：每项设计或规则只在所属主题维护，其他文档链接过去；避免同一能力横向扩散到多份文档各自复述。
4. **实验与决策分离**：实验记录与临时结论放本地 `worklog/<日期>-<主题>/`；采纳后仅将长期决策、最小依据与限制提炼进对应维护文档（单次定向回放实证附在所属规范或决策旁，不往[实验与评估](dev/content/evaluation.md)堆叠跨子系统日志），维护文档不得依赖本地 `worklog/` 才能读懂。
5. **提案收口、合并优先与退役清理**：`docs/dev/decisions/` 中的提案在实施后应移除 `-proposal` 后缀并收敛为纯决策记录，删去与现行架构/行为文档重叠的结构体草稿、字段清单、现行契约与实施计划，只保留动机、否决方案、实证依据及尚未关闭的例外/验收项。同一主题的后续修订优先并入既有决策并按主题重排，不另开短小碎片或在文首/文末叠补丁；退役或被取代的微决策提炼尚有价值的教训后直接删除（历史留存 Git），不留空壳。
6. **导航与目录边界守卫**：`docs/user/` 与 `docs/dev/` 下的每份维护文档都须在本文建立导航链接，且 `docs/dev/` 仅允许顶层与 `architecture/`、`behavior/`、`content/`、`decisions/` 四个子目录（由 [tests/repo_hygiene.rs](../tests/repo_hygiene.rs) 校验）；新增独立外围工具文档时遵循上表就近归位。

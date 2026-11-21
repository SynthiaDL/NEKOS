# 文档导航

`docs/` 维护设计契约、架构边界、运行不变量与已采纳的设计决策；`worklog/` 保存本地实验、原始输出与临时结论，不作为当前要求。开发前先读[开发规则](development.md)，理解系统先读[运行时与配置架构](architecture/runtime.md)。

## 按任务查阅

| 你要做什么 | 从这里开始 |
| --- | --- |
| 启动、使用 REPL、查看诊断、导出或后端认证 | [命令行与交互](usage/cli.md) |
| 理解组件所有权、依赖边界、控制流与显式配置原则 | [运行时与配置架构](architecture/runtime.md)、[开发规则](development.md) |
| 理解事务、分支边界、幂等提交与显式升级契约 | [持久化与分支边界](architecture/persistence.md)、[迁移工具](../storage-migrate/README.md) |
| 理解模型后端协议、隔离边界、会话复用与 `ephemeral fork` 取舍 | [模型后端](architecture/backends.md) |
| 理解识别、选角、人物特质、独立关系与创作提案调度 | [规划、选角与创作](behavior/planning.md) |
| 理解正文生成、审校返修、重复修正、表达控制与建议选项 | [写作、审校与辅助生成](behavior/writing-and-review.md) |
| 编写人物指南、查询与校验原作来源证据 | [人物编写与来源查询](authoring/characters.md) |
| 设计实验或判断结论能否采纳 | [评估原则](authoring/evaluation.md) |
| 查看已采纳架构决策的背景、否决方案与规则例外 | [后端隔离决策](decisions/backend-isolation-proposal.md)、[待机人物愿望决策](decisions/character-wish-proposal.md) |

## 文档职责与粒度边界

根目录保留本文和[开发规则](development.md)，其余按职责分目录维护：

| 目录 | 内容 |
| --- | --- |
| `architecture/` | 系统边界、组件所有权、显式配置原则、持久化契约、后端机制 |
| `behavior/` | 业务心智模型、阶段协作与调度权衡 |
| `usage/` | CLI 使用、交互边界与日常运维入口 |
| `authoring/` | 人物指南编写原则、原作来源查询与评估方法 |
| `decisions/` | 轻量设计决策记录（背景、实证依据、否决方案、已批准例外与未完成验收项） |
| `reference/` | 结构化来源证据库等参考数据（由 `cargo run -p nekos-tools --bin evidence` 校验） |

**单一权威源原则**：文档只维护代码里无法直接读出的信息——架构边界、业务不变量、设计取舍、实证依据与运维警告。凡代码、配置或命令帮助能直接回答的细节，均不抄入 Markdown：

- 完整配置项、字段范围与推荐值以 [runtime.toml](../runtime.toml)、[planning.toml](../planning.toml)、[writing.toml](../writing.toml)、[review.toml](../review.toml)、[options.toml](../options.toml) 和 [prompts/](../prompts) 为准；
- 精确版本号、结构体/typestate 枚举、内部模块清单与已验证 CLI semver 范围以源码为准；
- CLI 完整参数与 `:debug` 输出格式以 `--help` / `:help` 和实际输出为准；
- 逐版本历史升级逻辑以 [storage-migrate](../storage-migrate/README.md) 源码与 Git 历史为准；
- 跨组件世界投影的“应见 / 禁见”边界以 [tests/projection_matrix.rs](../tests/projection_matrix.rs) 为准。

其他辅助入口：实验工具见 [tools/README.md](../tools/README.md)，数据库迁移见 [storage-migrate/README.md](../storage-migrate/README.md)，专项场景见 [scenes/README.md](../scenes/README.md)，凭据示例见 [.env.example](../.env.example)。

## 维护规则

1. **同步更新**：修改架构边界、业务不变量、配置原则或用户可见契约时，在同一提交更新对应文档；不把文档拆成“实现流水账”反复同步。
2. **一处权威**：每项设计或规则只在所属主题维护，其他文档链接过去；避免同一能力横向扩散到多份文档各自复述。
3. **实验与决策分离**：实验记录与临时结论放本地 `worklog/<日期>-<主题>/`；采纳后仅将长期决策、最小依据与限制提炼进 `docs/`，维护文档不得依赖本地 `worklog/` 才能读懂。
4. **提案收口**：`decisions/` 中的提案在实施后应收敛为纯决策记录，移除与当前实现重叠的结构体草稿、字段清单与实施计划，只保留动机、否决方案、实证依据及尚未关闭的例外/验收项。

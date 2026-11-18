# 文档导航

`docs/` 维护当前设计、运行契约和已采纳依据；`worklog/` 保存本地实验、原始输出和临时结论，不作为当前要求。开发前先读[开发规则](development.md)，理解系统先读[运行时架构](architecture/runtime-architecture.md)。

## 按任务查阅

| 你要做什么 | 从这里开始 |
| --- | --- |
| 启动、继续会话、查看诊断或导出正文 | [命令行与交互](usage/cli.md) |
| 修改模型、prompt 来源、窗口或功能开关 | [配置与装配](architecture/configuration.md)，具体值以跟踪的 TOML 文件为准 |
| 理解组件所有权、执行顺序与扩展边界 | [运行时架构](architecture/runtime-architecture.md)、[开发规则](development.md) |
| 查人物为何被选中、为何触发某种互动 | [规划与选角](behavior/planning-and-casting.md)、[人物特质与关系取向](behavior/relationships.md) |
| 查喜剧、连续回、事件、伏笔或环境变化 | [创作与提案](behavior/creative.md) |
| 查正文生成、返修、重复与表达控制 | [写作与审校](behavior/writing-and-review.md) |
| 查建议选项的输入和生成边界 | [按需建议选项](behavior/options.md) |
| 查分支、事务、存档或升级 | [持久化](architecture/persistence.md)、[存储迁移参考](usage/storage-migrations.md) |
| 查后端会话、缓存、隔离或认证 | [模型后端](architecture/backends.md) |
| 编写人物指南、核对原作依据 | [人物编写](authoring/characters.md)、[人物来源查询](authoring/character-evidence.md) |
| 设计实验或判断结论能否采纳 | [评估原则](authoring/evaluation.md) |
| 了解方案为什么这样选、哪些旧方案被替代 | [设计决策索引](decisions/README.md) |

## 文档职责

根目录只保留本文和[开发规则](development.md)，其余按职责查阅：

| 目录 | 内容 |
| --- | --- |
| `architecture/` | 组件职责、配置装配、持久化契约、后端机制 |
| `behavior/` | 规划选角、人物特质与关系、创作、写作审校、建议选项 |
| `usage/` | CLI 使用、配置升级、存储迁移 |
| `authoring/` | 人物指南编写、来源查询、评估方法 |
| `decisions/` | 已采纳设计的动因、取舍、验证限制和后续替代关系 |
| `reference/` | 结构化来源证据等参考资料 |

当前行为只在所属主题维护，其他文档链接过去。迁移文档中的旧字段不是当前契约；决策记录说明采用时的理由，不要求按提案演进顺序阅读当前实现。[来源证据库](reference/characterization-evidence.json)由 `cargo run -p nekos-tools --bin evidence` 查询和校验。

## 配置与外部入口

完整配置以 [runtime.toml](../runtime.toml)、[planning.toml](../planning.toml)、[writing.toml](../writing.toml)、[review.toml](../review.toml)、[options.toml](../options.toml) 和 [prompts/](../prompts) 为权威来源，不在文档中复制整份配置或 prompt。

实验工具见 [tools/README.md](../tools/README.md)，数据库升级命令见 [storage-migrate/README.md](../storage-migrate/README.md)，场景格式与目录见 [scenes/README.md](../scenes/README.md)，凭据来源示例见 [.env.example](../.env.example)。

## 维护规则

1. 修改接口、行为或配置时，在同一提交边界更新受影响的文档。实现与说明一起供 review；不要累计到下一次文档清理。
2. 文档描述当前行为，并说明关键取舍和限制。已移除功能的历史过程从 Git 历史查询，不继续混在当前说明里。
3. 实验先写到 `worklog/<日期>-<主题>/`，短期交接也放这里。不要在 `docs/` 或 `analysis/` 新建 session 报告。
4. 采纳实验结论时，提炼决策、理由、适用条件与尚未验证的部分；需要支撑长期决策的最小证据也必须进入 Git。持久文档不能依赖某台机器上的报告才能读懂。
5. 可复用的测试和工具 fixture 仍放各自目录。原作证据可以持久保存；完整模型响应、重复 prompt 快照和逐次测量留在 worklog。
6. 只有本地文件不需要迁移保证。worklog 无清理义务，也不作为产品规范；缺失 worklog 不应影响构建、测试或理解当前设计。

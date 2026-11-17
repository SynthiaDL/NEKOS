# 文档索引与维护约定

仓库区分持久文档和 worklog。持久文档解释当前实现、设计约束与已采纳的证据，随代码进入 Git。`worklog/` 是被忽略的本地目录，保存 agent 的 session 笔记、短期跨 session 交接、实验输入输出、测量及临时结论，可以过时，无需定期清理。

后续开发如何定位改动、演进接口及处理规则例外，见 [开发规则与设计变更](development.md)。

## 当前文档

已批准并实施：[外生环境多样性（Environment Diversity）设计提案](environment-diversity-proposal.md)；当前契约见 [Drama 规划](drama-designer.md#外生环境多样性environment-diversity)、[配置设计与迁移](configuration.md)、[运行时架构](runtime-architecture.md)、[持久化](persistence.md#v25-外生环境多样性状态)、[正文重复修正](repetition.md) 与 [命令行](cli.md)。

已批准并实施：[建议选项（Options）独立重设计提案](options-redesign-proposal.md)；当前契约见 [配置设计与迁移](configuration.md)、[持久化](persistence.md)、[运行时架构](runtime-architecture.md) 与 [命令行](cli.md)。

已批准、实施中：[LLM 后端配置与状态隔离提案](backend-isolation-proposal.md)。

已批准并实施：[双模态喜剧节拍与跨阶段输入投影去重提案](comedy-climax-and-projection-proposal.md)；当前契约见 [Drama 规划](drama-designer.md#facet-喜剧机会)、[持久化](persistence.md#v26-双模态喜剧节拍与反应式冷却移除)、[正文重复修正](repetition.md)、[配置设计与迁移](configuration.md) 与 [命令行](cli.md)。

已批准并实施（部分规则已由上述双模态与冷却移除方案更新）：[反应式吐槽入口与多拍连续回加码机制提案](reactive-multibeat-comedy-proposal.md)；当前契约见 [Drama 规划](drama-designer.md#facet-喜剧机会) 与 [正文重复修正](repetition.md)。

已批准并实施的喜剧包袱核与侧面资格方案：[结构化喜剧包袱核、侧面喜剧资格与泛化对象解锁提案](comedy-beat-proposal.md)；当前契约见 [Drama 规划](drama-designer.md#facet-喜剧机会)。

已批准的迁移及取舍：[普通 Opening 删除与 facet 喜剧迁移方案](facet-comedy-proposal.md)；当前契约见 [Drama 规划](drama-designer.md#facet-喜剧机会)。

已批准的表达任务重构与取舍：[模型专属表达识别任务配置提案](expression-task-configuration-proposal.md)；当前契约见[表达控制](expression-controls.md)。

已实施的设计与取舍：[活动保护与方向记账简化提案](activity-protection-proposal.md)。

已批准的跨功能变更及取舍见 [Planning 简化设计](planning-simplification-proposal.md)：移除 Planner 重复加压、拓扑及内部选择降重、表达控制配置化。

| 文档 | 内容 | 应随哪些变化更新 |
| --- | --- | --- |
| [开发规则](development.md) | 后续改动归属、契约演进、验证及规则变更流程 | 开发约定或架构约束的调整 |
| [配置设计与迁移](configuration.md) | 完整配置、Planning v3 窗口归属、功能加载与装配 | 配置契约、装配及配置版本 |
| [运行时架构](runtime-architecture.md) | 五块职责、独立业务组件、控制流归属与类型边界 | 模块依赖、workflow、组件或调用契约 |
| [持久化](persistence.md) | 提交边界、分支读取、版本与迁移 | 文档存取、事务、分支、数据库迁移 |
| [Drama 规划](drama-designer.md) | 识别、选角、方向、事件与创作 | 规划阶段、领域约束、抽样与 creative 生命周期 |
| [人物表现平衡](expression-controls.md) | 可配置表达任务、人物回合识别、统计组及压制 | 识别类别、窗口、修订接线 |
| [正文重复修正](repetition.md) | 单次逐人物作用与完整桥段判断、规划保护及 SOFT 返修 | 重复输入、保护范围、反馈及 workflow 接线 |
| [台词密度](line-density.md) | 回合提醒的作用与边界 | Writer 提醒及其注入方式 |
| [后端](backends.md) | CLI/HTTP 协议、会话复用、失败与计量 | 传输、认证、会话策略、超时 |
| [命令行](cli.md) | 配置装配、会话与分支、调试自省、流边界与中断、导出 | CLI 参数、命令、调试视图与交互语义 |
| [人物指南编写](authoring/characters.md) | 事实与演出层次、分类、证据 | 人物指南结构、候选及原作解释 |
| [评估原则](authoring/evaluation.md) | 可复现实验、质量维度、结论边界 | 评估方法、采纳标准 |
| [角色化来源证据](reference/characterization-evidence.json) | 当前候选、facet 与指南解释的原作摘录（通过 `nekos-tools` 的 `evidence` 命令查询与维护） | 对应候选、facet 或指南解释及其证据 |

实验工具的参数和输入约束维护在 [tools/README.md](../tools/README.md)，独立数据库迁移命令维护在 [storage-migrate/README.md](../storage-migrate/README.md)，场景数据维护在 [scenes/README.md](../scenes/README.md)。具体模型、基础设施设置见 [runtime.toml](../runtime.toml)；prompt、目录与推荐值以 [planning.toml](../planning.toml)、[writing.toml](../writing.toml)、[review.toml](../review.toml)、[prompts/](../prompts/) 和 [.env.example](../.env.example) 为准，避免在多份文档中维护副本。

## 维护规则

1. 修改接口、行为或配置时，在同一提交边界更新受影响的文档。实现与说明一起供 review；不要累计到下一次文档清理。
2. 文档描述当前行为，并说明关键取舍和限制。已移除功能的历史过程从 Git 历史查询，不继续混在当前说明里。
3. 实验先写到 `worklog/<日期>-<主题>/`，短期交接也放这里。不要在 `docs/` 或 `analysis/` 新建 session 报告。
4. 采纳实验结论时，提炼决策、理由、适用条件与尚未验证的部分；需要支撑长期决策的最小证据也必须进入 Git。持久文档不能依赖某台机器上的报告才能读懂。
5. 可复用的测试和工具 fixture 仍放各自目录。原作证据可以持久保存；完整模型响应、重复 prompt 快照和逐次测量留在 worklog。
6. 只有本地文件不需要迁移保证。worklog 无清理义务，也不作为产品规范；缺失 worklog 不应影响构建、测试或理解当前设计。

本次整理前的 `analysis/` 及旧 `docs/`、`specs/` 原文已保留到本地 worklog。它们不属于当前设计入口。

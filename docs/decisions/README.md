# 已采纳的设计决策

本目录保留已批准方案的需要、取舍、采纳依据和验证限制。它是历史决策导航；当前实现、配置与操作契约从 [文档索引](../README.md) 进入。记录中的模型、参数、版本、文件位置与“现行”“拟议”等措辞属于各自采用时的语境，不能据此覆盖当前维护文档。已批准但未完成的方案也明确保留实施边界。

## 决策导航

| 决策 | 状态与历史语境 | 后续演进及当前入口 |
| --- | --- | --- |
| [显式持久数据迁移](explicit-data-migration-proposal.md) | 已批准并实施；历史数据转换统一由离线工具执行 | 取舍与验证见方案；当前见[持久化](../architecture/persistence.md)与[迁移说明](../usage/storage-migrations.md) |
| [Planning 简化](planning-simplification-proposal.md) | 已采用并实现；退出 Planner 重复加压、内部选择降重和拓扑调度，表达控制配置化 | 表达任务继续由下述专属任务方案演进；当前见 [Drama 规划](../behavior/planning-and-casting.md)、[表达控制](../behavior/expression-controls.md) |
| [活动保护与方向记账](activity-protection-proposal.md) | 已批准并实现；区分意愿与实际活动，简化方向记账，并采用玩家活动独立释放速度 | 当前见 [Drama 规划](../behavior/planning-and-casting.md)、[配置](../architecture/configuration.md)及[持久化](../architecture/persistence.md) |
| [模型专属表达识别任务配置](expression-task-configuration-proposal.md) | 已批准并实施；以独立任务实例替代固定表达识别入口 | 承接 Planning 简化中的表达控制配置化；当前见 [表达控制](../behavior/expression-controls.md)与[配置](../architecture/configuration.md) |
| [普通 Opening 删除与 facet 喜剧迁移](facet-comedy-proposal.md) | 已批准并实施；普通 Opening 退役，喜剧引子独立于普通方向 | 喜剧引子随后由结构化包袱核及双模态方案演进；当前见 [Drama 规划](../behavior/creative.md#facet-喜剧机会) |
| [结构化喜剧包袱核与侧面资格](comedy-beat-proposal.md) | 已批准并实施；采用单拍包袱核、显式资格及泛化对象解锁，当时不含反应式与多拍机制 | 后续由反应式与多拍方案扩展，并由双模态方案更新包袱字段及投影；当前见 [Drama 规划](../behavior/creative.md#facet-喜剧机会) |
| [反应式吐槽与多拍连续回](reactive-multibeat-comedy-proposal.md) | 已批准并实施；引入反应式入口及 RunningGag 生命周期 | 包袱字段、输入投影、候选数和机械冷却后来由双模态方案更新；旧参数与验证要求保留为历史语境，当前见 [Drama 规划](../behavior/creative.md#facet-喜剧机会) |
| [双模态喜剧节拍与输入投影去重](comedy-climax-and-projection-proposal.md) | 已批准并实施；承接前两项喜剧方案，采用 closing / volley 并移除反应式机械冷却 | 当前见 [Drama 规划](../behavior/creative.md#facet-喜剧机会)、[正文重复修正](../behavior/repetition.md)及[持久化](../architecture/persistence.md) |
| [外生环境多样性](environment-diversity-proposal.md) | 已批准并实施；环境门控、开放候选及分档抽签的采纳依据与限制 | 当前见 [Drama 规划](../behavior/creative.md#外生环境多样性environment-diversity)、[配置](../architecture/configuration.md)及[持久化](../architecture/persistence.md) |
| [建议选项独立重设计](options-redesign-proposal.md) | 已批准并实施；选项独立组件、只读尝试和边界继承的取舍 | 当前见 [运行时架构](../architecture/runtime-architecture.md)、[配置](../architecture/configuration.md)、[持久化](../architecture/persistence.md)及[命令行](../usage/cli.md) |
| [LLM 后端配置与状态隔离](backend-isolation-proposal.md) | 2026-11-15 已批准，实施中；目标契约不等于完整交付，真实 CLI 能力认证等仍未完成 | 具体进展和限制见记录的“当前实施状态”；当前行为见 [后端](../architecture/backends.md)与[配置](../architecture/configuration.md) |

## 阅读证据与限制

各记录保留原有实验样本、取舍和验证边界。验证计划不是已完成验证的证明；离线契约测试也不等同文学质量、长期体感或真实服务兼容性认证。后续方案仅替代其明确指出的部分，不据此推断整份早期决策作废。原始实验输出和临时笔记属于本地 worklog，无需维护，也不作为本目录的阅读前提。

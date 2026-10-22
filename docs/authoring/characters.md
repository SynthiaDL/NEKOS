# 人物指南、事实与来源

当前固定人物指南由 Writer 与 Corrector 共享，正文维护在 [nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)。场景事实通过 scene 的 `context` 提供。本文维护编写原则，不复制完整人物 prompt。

## 层次

| 层次 | 回答的问题 |
| --- | --- |
| 世界与人物事实 | 什么成立：身份、经历、关系、能力、已知信息 |
| 人物演出指南 | 在什么条件下，这个人通常如何行动和说话 |
| Scene 与已提交状态 | 此刻何处、谁在场、什么已发生、哪些活动仍持续 |

这是作者的语义分类，不要求给每一层另造运行时加载器。当前没有独立 World Facts 加载层；共同事实按现有指南和 Scene 表达。

事实与演出不能只靠句法区分。“她从小照顾妹妹，所以总在妹妹出错后批评她”既携带历史，也暗示可循环执行的剧情模板。编写时应拆开历史事实、当前关系与有触发条件的行动倾向，防止旧事件变为每轮必演义务。

## 人物分类

- Traits：跨情境的稳定倾向。
- Goals：人物自己想获得的东西，区别于作者分配的职责。
- Relationship：与特定对象的关系及其条件性表达。
- Self-model：她怎样理解自己，希望别人怎样看她。
- Action tendencies：在具体条件下常用的行动策略，不保证总发生或成功。
- Expression style：称呼、措辞、句长、语气与外显方式。
- Appraisal priors：面对新事物时先注意、重视或误解什么，为陌生情境提供判断方向。

能力不自动意味着欲望或管理义务；人物会做某件事，不等于应替全场做。稳定性格也不等于表面动作要高频复现。关系与共同情感成立，不要求每轮斗嘴、偏爱、脸红或固定配对。

有效指南描述条件、动机与可选策略，例如“想证明可靠，受质疑时更用力而可能紧张”，而不是“搬东西必定出错”。不要为了修一次输出添加孤立禁令，也不要给人物不断增加“稳定表现”。

## 原作证据与生产目录

[drama-facets.json](../../prompts/drama-facets.json) 定义 facet， [drama-characterizations.json](../../prompts/drama-characterizations.json) 定义生产候选、条件及权重。运行接线见 [Drama](../drama-designer.md)。生产措辞只在这些文件维护。

[characterization-evidence.json](../reference/characterization-evidence.json) 保存当前候选及已采纳 facet 解释对应的来源 ID、原作行号、摘录和解释边界。它不参与运行时加载，不保存模型响应、逐次采样状态或重复的生产文案。证据路径中的 `raw_transcripts/` 标识本地原作数据；摘录已嵌入，阅读证据无需拥有整份本地语料。

来源可以支持人物动机与解释，但不证明该表现的原作频率，不自动支持生成文案的每个细节，也不证明默认权重或生产质量。改变候选或 facet 解释时，在同一提交中检查来源映射是否仍成立；新增断言须有证据或明确标为未验证解释。

源语料 → 候选规律 → 反例与语境复核 → 评估 → 采纳，是分析过程；完整过程放 worklog，采纳结果和必要证据进入 Git。评价方法见 [evaluation](evaluation.md)。

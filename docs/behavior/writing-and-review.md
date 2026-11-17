# 写作与审校

Writer 生成初稿；表达任务、独立审校和重复修正检查正文，workflow 统一合并返修要求并执行终验。各功能的配置、证据与权限独立。

| 主题 | 当前契约 |
| --- | --- |
| 台词生成提醒 | 本文下节 |
| 表达类别识别、统计与概率修复 | [表达控制](expression-controls.md) |
| 近期互动作用与完整桥段重复的 SOFT 修正 | [正文重复修正](repetition.md) |
| 已提交回合的建议选项（按需单独运行） | [建议选项](options.md) |
| 规划方向、提案与提交 | [规划与选角](planning-and-casting.md)、[创作与提案](creative.md) |

## 台词密度

Writer 的 [turn reminder](../../prompts/nekopara-writer-turn-reminder.md) 采用短句、一句一个意思的口语约束，减少一次发言中追加解释、转折和总结的倾向。相连的感叹、玩笑、请求和回应仍可共同构成一次开口，不恢复“一次开口只做一件事”的功能限制；有交流需要的理由可以简短说出。具体请求内容仍须保留，不为缩短台词而退回抽象动机标签。动作与旁白不受这条台词约束限制。

初稿与返修分别通过 `[draft].turn_reminder_file` 和 `[revision].turn_reminder_file` 配置各自的提醒，在 Writer 当前请求中追加，见 [Writing 部件](../../src/components/writing/mod.rs) 和 [配置加载](../../src/components/writing/config/file.rs)。它与共享人物指南职责不同：人物指南说明人物的动机与表达方式，回合提醒强调本轮生成时容易漂移的写作约束。

这是一条当前采用的写作策略，不是固定字数上限，也不保证所有模型都能保持自然度。短句仍可能机械、重复或承担无必要的场面调度。效果评估应同时看原始 draft 与最终文本，区分 Writer 遵循提醒和 Review 事后修订，见 [评估原则](../authoring/evaluation.md)。逐次统计与模型对照放在本地 worklog。

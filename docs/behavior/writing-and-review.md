# 写作与审校

Writer 生成初稿；表达任务、独立审校和重复修正检查正文，workflow 统一合并返修要求并执行终验。各功能的配置、证据与权限相互独立。

| 主题 | 当前契约 |
| --- | --- |
| 台词生成提醒 | 本文下节 |
| 表达类别识别、统计与概率修复 | [表达控制](expression-controls.md) |
| 近期互动作用与完整桥段重复的 SOFT 修正 | [正文重复修正](repetition.md) |
| 已提交回合的建议选项（按需单独运行） | [建议选项](options.md) |
| 规划方向、提案与提交 | [规划与选角](planning-and-casting.md)、[创作与提案](creative.md) |

## 台词密度

Writer 的 [turn reminder](../../prompts/nekopara-writer-turn-reminder.md) 采用短句、一句一个意思的口语约束，减少单次发言中追加解释、转折和总结的倾向。相连的感叹、玩笑、请求和回应仍可共同构成一次开口，有交流需要的理由也可简短说出；具体请求内容须保留，动作与旁白不受此约束限制。

初稿与返修分别通过 `[draft].turn_reminder_file` 和 `[revision].turn_reminder_file` 配置各自提醒，在 Writer 当前请求中追加（见 [Writing 组件](../../src/components/writing/mod.rs)与[配置加载](../../src/components/writing/config/file.rs)）。与共享人物指南的区别在于：人物指南说明人物的动机与表达方式，回合提醒强调本轮生成时容易漂移的写作约束。

该提醒属于写作策略而非固定字数上限。评估效果时应同时对比原始初稿与最终文本，区分 Writer 遵循提醒与 Review 事后修订的效果（见[评估原则](../authoring/evaluation.md)），统计与对照结果记录在本地 `worklog/`。

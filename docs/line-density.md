# 台词密度

Writer 的 [turn reminder](../prompts/nekopara-writer-turn-reminder.md) 要求台词使用视觉小说的口语密度：句子短，一句一个意思，一次开口通常只做一件事，避免补理由、复述已知现场和堆叠修饰。动作与旁白不受这条台词约束限制。

初稿与返修分别通过 `[writer].turn_reminder_file` 和 `[revision].turn_reminder_file` 配置各自的提醒，在 Writer 当前请求中追加，见 [Writing 部件](../src/components/review/writing.rs) 和 [配置加载](../src/components/review/config/writing.rs)。它与共享人物指南职责不同：人物指南说明人物的动机与表达方式，回合提醒强调本轮生成时容易漂移的写作约束。

这是一条当前采用的写作策略，不是固定字数上限，也不保证所有模型都能保持自然度。短句仍可能机械、重复或承担无必要的场面调度。效果评估应同时看原始 draft 与最终文本，区分 Writer 遵循提醒和 Corrector 事后修订，见 [评估原则](authoring/evaluation.md)。逐次统计与模型对照放在本地 worklog。

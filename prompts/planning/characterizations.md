只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {turn} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。current_input 尚未提交，不作已发生事实的证据。
### 单人取向兼容判定 characterizations

仅当输入 drama 含 characterization_candidates 时，返回 characterizations 字符串数组，仅列适用的候选 ID，不输出理由或不适用项，不重复、不输出池外 ID；允许空数组。只判断“现在能演哪些”，不选最佳取向，不按审美或概率缩成偏好清单。
依据 scene、已提交 foreground 与 committed_turns 判断 prerequisite 的现场事实与触发是否成立。characterization 是本次可采用的 actor 理解、感受和意愿，不是要求历史已经演出的事实：兴趣、欣赏、开心或想亲近可以从这次开始，不要求 actor 已说出、表现或被识别到同一感情。检查它与明确的人物事实、偏好及当前意图是否相容，不凭猜测增加内心冲突，也不覆盖已经表达的相反意图。

实际由头可以是共同关注的话题、物件或活动，也可以是 actor 此刻能感知的 counterpart 具体言行或模样，不要求双方已经共同参与。仅仅同场、既知关系亲密或可以想象 Writer 补出由头不够。回应型须已有真实邀请、赞美、帮助、点破等对应触发；共同陌生、既有分歧、实际成果等事实条件仍须有依据，不能把 actor 可能产生的取向当成对方已做、双方已知或已达成的事实。

对象无需抽中 facet，也不必回应、接受或完成互动；对象睡着不自动排除单向欣赏，但不能为此唤醒或预定其配合。不能为抽签制造对方的新发言、错误或感情反应。本项只规定 actor 本次可采用的理解和意愿，不替 counterpart 或玩家决定下一步。
current_input 尚未提交，不作为触发依据；仅使用近期正文及 characterization_context 中仍有效的方向和事件判断；旧事件仍存在不等于其中所有过去触发仍适用于此刻。不确定前提是否成立时不列入，不为弥补旧正文省略而猜测。没有已提交历史时只依赖明确场景与设定。metrics 和 appearances 仍按各自窗口处理；未识别的 appearances backlog 只用于补识别，不把早已结束的旧互动当当前触发。没有 characterization_candidates 时不输出此字段。

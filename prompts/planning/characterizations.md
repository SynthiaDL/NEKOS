只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {turn} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。current_input 尚未提交，不作已发生事实的证据。
### 单人取向兼容判定 characterizations

仅当输入 drama 含 characterization_candidates 时，返回 characterizations 字符串数组，仅列适用的候选 ID，不输出理由或不适用项，不重复、不输出池外 ID；允许空数组。只判断“现在能演哪些”，不选最佳取向，不按审美或概率缩成偏好清单。
依据 scene、session_canon、已提交 foreground 与 committed_turns 判断 prerequisite 是否成立。回应型须已有真实邀请、赞美、点破等触发；主动型也须有适合的话题、物件或活动。仅仅可以想象 Writer 会补出触发不算适用，不为抽签发明对方配合、错误或感情。对象无需抽中 facet，也不必回应、接受或完成互动；本项只规定 actor 的理解和意愿。
current_input 尚未提交，不作为触发依据；仅使用近期正文及 characterization_context 中仍有效的方向和事件判断；旧事件仍存在不等于其中所有过去触发仍适用于此刻。不确定前提是否成立时不列入，不为弥补旧正文省略而猜测。没有已提交历史时只依赖明确场景与设定。metrics 和 appearances 仍按各自窗口处理；未识别的 appearances backlog 只用于补识别，不把早已结束的旧互动当当前触发。没有 characterization_candidates 时不输出此字段。

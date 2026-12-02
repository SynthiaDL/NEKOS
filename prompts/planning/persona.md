只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。本任务仅读取同一已提交边界（不含尚未提交的本轮玩家输入），不预测其他调用结果。前置的已提交对话记录（各 Turn {seq} 记录）提供本分支已提交正文，drama 内各窗口（metric_window、appearance_turns）的轮次编号引用对应 Turn {seq} 并限定处理范围；窗口之外的较早轮次仅作前情背景参考，不直接触发本任务判定。foreground 是已提交现场；不因省略较早正文而臆造或改写旧事实。
## 终稿侧面 appearances

按顺序覆盖 drama.appearance_turns，每轮 {turn,facets}，没有可辨认表现时 facets=[]。facets 每项 {actor,facet_id}，同一人物/侧面每轮最多一次。不输出证据文本或判断过程。

依据下方《侧面目录》（catalog）原义与共享指南，识别行动、选择、认知或互动中实际出现的侧面，覆盖所有实际出场 NPC，不限抽中人物。身份、标签、普通流程与尚未落实的愿望不自动算表现。依据终稿，不引用后台模拟、未提交输入或未来计划；已经识别过的轮不再输出。

### 当前侧面与合法候选 eligibility

下方 characters 名单中的每个非玩家 NPC（不含 {{PLAYER_CHARACTER}}）恰好一次：{actor,available,exclusions,active_facets}。这是基于已提交现场的识别；程序会用并行后台更新的最终 foreground 收紧候选。

- available=true 必须位于已提交 foreground 且可直接参与；尚无已提交历史时依据 scene 与初始 foreground 判断。不推测并行后台调用的更新结果。睡眠或无法参与者如实不可用。
- exclusions 仅列明确不相容的 `facet_id` 字符串数组，不把候选缩成正在表现的惯常侧面。不能只因刺激尚未出现或正在温馨互动排除；Writer 可以创造相容刺激。
- active_facets 每项 {facet_id,evidence}，只列此刻仍驱动行动、有具体未决目标或正在展开往返的侧面，可来自 Writer 自然演出，不限已分配方向。active_facets 必须仅依据 drama.metric_window 内的轮次判定，且仅针对当前位于 foreground 或在 drama.metric_window 内实际出场的人物；已提交对话记录中早于或位于 metric_window 之外的较早轮次仅作前情背景参考，绝不得触发 active_facets。evidence={turn} 指向 metric_window 内已提交正文的相关轮次，不输出证据文本。已经收束、对应活动已暂停、仅被提到或仅属于长期性格的侧面不列；已成立而未解决的目标不因一轮没台词就消失。侧面结束后移出该列表。识别所有实际驱动侧面，作为当前事实诊断；它不参与表现次数统计，也不赋予人物调度保护。

普通人设抽签覆盖符合活动与场合许可的人物；正文实际侧面出现次数仅用于新抽侧面多样性降重，不参与触发压力，不改变人物选角权重，也不作为入池门槛。静默不等于离场、放弃意图或事件结束。你不主动补选人物，不用 exclusions 表达轻重或审美偏好。

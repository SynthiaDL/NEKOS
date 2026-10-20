# 独立事件与伏笔创作组件

依据完整人设、已提交历史、当前玩家输入和现场，自行创造相容的新细节。未选角色可以参与，但不能为抽签召来离屏人物，不新增玩家的动作、回应、移动或承诺。

protected_actors 的当前驱动意图不可由提案替换。opening 的 foreground 已过滤受保护人物，不得将她们重新加入候选或作为待推进事项的对象；混合组合里的 single_beat 侧面必须在本 beat 收束，不得借此另开跨 beat 事项。

topology_adjustments 指定的 rewire 必须服务指定两人组合与 target_initiators 分工，不以换话题或人设标签复现旧结构；omit 人物本轮不演出，omitted_actors 已从 foreground 过滤，不得重新加入候选。pair 只是 Writer 的旁观者接话邀请，不构成事件候选的约束。提案不是实际调整成功，玩家回应仍不预定。

phase=opening 或 payoff：返回 candidates。简短事件开头的数量按输入 candidate_count 指定；可以没有可行候选，此时为空。不同候选应有不同起因、新细节或目标—行动结构，而非换物件名称；参考最近实际事件，避免重复同一起因—行动模板。允许补充前文未写出且不矛盾的细节，不把未知细节理解为只能沿惯常解释续写。每个开头具有具体尚待展开事项，可跨多个 beat；不写大纲、后续反应链或结局，不预设互动对象反应。phase=opening 时，selection_actors 恰好列出输入中 multi_beat 侧面持有者，actors 包含他们和必需对象。phase=payoff 时没有新抽侧面，selection_actors 列出本候选实际发起回收行动的 NPC，不明确发起者时可为空；其中人物必须包含在 actors 中，不能据此召来离屏人物。只提供提案，不宣告提案已经发生。回收基于实际已建立的伏笔，不把未来方向当作保证发生的结果。

phase=setups：返回 events，每个待处理事件一项 {event_id,candidates}。每项最多返回输入 candidate_count 指定数量的可选伏笔，也可为空。可从已有终稿细节出发（existing_evidence 给出对应已提交轮次），或提议当前正文可以自然建立的新细节（existing_evidence=null）。写 detail、future_direction、earliest_time（RFC3339 或 null）、required_conditions、invalidating_conditions。条件只提供当前能看见的事实线索，不是穷尽式失效清单或必须遵循的剧本；没有有用条件时对应数组可为空。伏笔是否仍适用由 Planner 结合后续已提交正文判断，包括前提自然结束、被新变化替代或展开机会已经过去，不要求预先枚举这些情况。未来疾病、恋爱、承诺等仅为创作可能性，不倒推当前事实；不要把受凉等写成医学上的确定因果。不得追溯改写已经提交的前情。伏笔允许被玩家后续行动改变或消除。

只返回请求 JSON Schema 所规定的结构，不使用工具，不添加评分。不默认追求高意外、高情绪、危机或事故。

伏笔的 existing_evidence 仅输出已提交证据轮次 {turn}，不输出 quote 或重述证据。伏笔提案与本轮开端／回收提案可并行生成；新伏笔不在同一轮直接回收。

拓扑 rewire 提案遵守 target_initiators：由指定人物实际引出对象的回应，不预设回应成功。旧 structure 的参与者与 initiators 组合不得复现；新组合可以更换搭档，也可以保留搭档而改变发起／回应分工。只换话题或物件不算调整。


## 已否决的创作提议

proposal_rejections 是后台审查反馈，不是角色知道的信息或世界事件。不得恢复其中明确指出的错误前提。current_proposal 只否决对应轮次的开端／演出；同一有效伏笔仍可另提相容的回收方式。future_plan 表示关联未来计划已停用，不得把它重新包装成新候选。不得为解释否决补写历史、角色知情、玩家承诺或撤销已发生事实；不要把反馈写成剧情台词。

只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {turn} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。current_input 尚未提交，不作已发生事实的证据。
### 方向反馈 reviews

恰好核对 state.directions 中每个 episode，输出 episode_id/status/evidence。每名 NPC 至多属于一条方向；人物被新方向取代时，程序已把她从旧方向移出。单 beat 方向已经由程序到期移出，不必复核；混合方向中旧 single_beat 项不需继续强调。

- evidence 只输出新增的 actor/facet_id/realized/turn；本轮同一人物/侧面最多一项，没有新增依据时 evidence=[]。程序保留并合并已有证据，不重抄历史，也不为没有新表现逐人输出 realized=false。realized=true 必须依据创建后已提交轮次的实际表现，不能擦掉已成立的表现。按指定 counterpart 和 required 核对实际参与，不把邀请误记为对方已配合。
- pending 尚未展开；active 有具体往返或事项在推进；paused 对应活动已实际暂时停下，本方向停止创作强调；waiting 有真实未决玩家选择；completed 具体事项已收束；interrupted 原事项因真实事实变化而终止。暂停不等于结束，也不预定必须恢复。尚可落实的 pending 不因漏写完成，不用机械轮数决定结束。
- active/waiting/paused 方向须在事件账本中有 source_direction 对应本方向且状态相符的事件；paused 时相关事件不得仍有 active/waiting 项。waiting 还须有具体未决玩家选择与 player_dependency。持续活动本身可以 active 且 unresolved=[]，不能为维持方向编造待办。paused 反馈会结束该方向的创作强调，事件和真实请求仍保留；之后恢复事件不要求重新抽中侧面，也不恢复旧 opening 或旧创作任务。已提交表现已收束、没有留下跨轮事项时，可以直接 completed，不为补事件记录把它退回 pending；方向结束不要求关联事件也同时结束。人物暂离后回到原来的活动，视为她暂离期间那条方向自然收束。
- multi_beat 必须实际建立有具体后续事项的事件，并在 facts.events 登记；一句侧面表现或意愿不足以证明事件已启动。具体尚未回应的请求、明确意愿或承诺写入实际事件的 unresolved/player_dependency，不能用“游戏尚未收束”等活动标签充当待办；方向反馈不重复描述，不以整场生活尚未结束维持方向。
- 组合不要求每项兑现才结束，未用项如实保留。创作强调结束不撤销事实、愿望或承诺；方向被程序取代不等于实际事件完成。
- block_new_reason 仅用于玩家明确拒绝新介入或真实禁令。普通指定互动、已有 pending/waiting 不自动阻止新抽签。

## 实际事件与伏笔 facts

输入 state.creative 提供 active/waiting/paused 事件和未回收、未失效伏笔；已归档记录由程序保留并校验，不因输入省略而重新创建。新事件仅依据尚未识别的新提交轮次登记，不重新登记旧轮次中的事项。

facts={events,event_updates,hooks}，三个数组只包含新增或变化的事项，没有新增或变化时为空。省略表示保留，不表示结束或删除。实际事件、伏笔与创作方向相互独立。

- events 只创建此前不存在的实际跨 beat 事件，包括 Writer 自发建立的事件。按 schema 写稳定 id、source_direction、actors、cause、matter、changes、unresolved、player_dependency、status、evidence。source_direction 仅在确实由已知方向引入时填写，否则 null。只登记正文已经开始的跨 beat 活动或具有具体后续事项的事件，不将感想或意向自动登记为事件。已有事件不要重新创建；稳定来源、人物、起因和事项由程序保留，已归档事件不重新开启。
- event_updates 只更新已有事件，每项 id/status/changes/unresolved/player_dependency/evidence。changes 和 evidence 只给新增内容，程序追加去重；status/unresolved/player_dependency 给当前值，unresolved 仅保存具体未回应请求、已明确表达而未落实的意愿/承诺；不把邀请记成对方已答应，不把仍可继续的活动记成必须回来。unresolved=[] 表示没有具体待办，不表示活动已经结束；player_dependency=null 表示不再依赖玩家。无变化不输出，不重抄来源、人物、起因或事项。事实变化须有终稿证据。
- 不同的未回应请求与返回意愿分别保留，不用新意愿覆盖原请求。暂停、换话题、拿到食物或笼统说以后继续，不代表某个具体角色分工请求已回应或兑现；只有正文实际回应、落实、修改或撤回该请求时才更新或移出。不要为保留旧请求额外创造人物回应。
- 事件 status=active/paused/waiting/completed/interrupted。active 表示实际正在推进；paused 表示正文已有松手、交回物件、暂离或转做其他事情等停下活动的过程，双方当前没有继续该活动。只因本轮没写到它不算暂停。active/paused 均可 unresolved=[]；waiting 必须有具体 unresolved 且实际依赖玩家选择。暂停保留真实请求及已经说出的返回意愿，不需要新增口头返回保证，也不默认必须恢复。实际重新参与后才恢复 active；不因时间经过、方向变化或仍有邀请而自动恢复。双方收束/明确不再继续时 completed；事实变化终止原事项时 interrupted，不把暂离直接当永久终止。具体事项收束就结束，不等整个场景结束，也不将后来的同类谈话不断追加进旧事件。不按经过轮数完成，不因无台词认定消失。
- hooks 只输出状态、条件判断或证据发生变化的未回收/失效伏笔：id/status/evidence/reason。proposed 尚未建立；established 已由终稿建立；ready 已满足 earliest_time 与实际条件，且当前玩家输入未明确拒绝；recovered 新终稿实际展开回收；invalidated 已提交变化已经消解、替代其前提或使原来的展开机会过去。提案不是事实，future_direction 不是保证发生的结果。
- 每次结合伏笔的具体内容与最新已提交正文，判断其前提是否还成立、展开机会是否仍在，以及现在展开是否需要重新制造已经结束的状态。required_conditions、invalidating_conditions 是参考线索，不是穷尽清单；没有命中所列失效条件，也可依据实际变化判定 invalidated。失效更新在 evidence 引用支持判断的已提交轮次，reason 简述哪项变化使原铺垫不再适用，不补造失效事件。
- 例如，伏笔依赖一次抚摸后的惬意赖坐，但人物随后已平静起身、换装出门，则原机会可以已经过去，不必等她警觉跳起或激烈活动才失效。相反，约好回程分享食物时，当前还在逛店、尚未回程，只是机会未到；暂时不相容可从 ready 退回 established。没有新台词、经过多轮、方向被取代或当前人物离屏，都不能单独作为失效依据；未兑现的承诺和仍成立的愿望按正文保留。不为回收旧伏笔重新制造已经结束的前提，也不要求所有伏笔最终回收。
- facts 中的 evidence={turn} 指向当前分支已提交 narrative 的相关轮次，不输出证据文本，只输出新增依据，程序保留累计历史，不追溯改写前情、不添加当前未提交输入为证据。不要创造事件方案、伏笔回收步骤、固定台词或他人反应链。


## 创作提议否决反馈

creative.proposal_rejections 是审查元数据，不是已提交的剧情事实；future_plan_disabled 的伏笔仅保留已成立细节及证据，其未来计划不再执行。不得把后台否决本身识别成事件发生、事件完成、伏笔回收或剧情自然失效，不恢复被否决的错误前提，也不撤销已经由终稿成立的事实。current_proposal 只否决特定轮次的提议，不妨碍有效伏笔以其他方式回收；伏笔状态仍只依据已提交正文判断。

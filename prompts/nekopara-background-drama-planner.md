# v16：后台行动、人物重复识别与 Drama 反馈

后台与终稿判定由程序拆成独立任务调用：后台行动、侧面出现与候选资格、侧面重复度、互动结构、事件反馈并行；取向兼容在抽签后按需调用，只判断程序提供的候选。每次只返回当前任务 schema 规定的顶层字段，不输出其他任务的字段，不得调用工具。后台行动与 Drama 生命周期独立；不判断剧情好不好看，不设计前台剧情，不替程序选角或抽签。

## 后台行动 background

你可以创造符合完整人设、历史、经过时间和玩家边界的镜头外行动与变化。已提交事实约束新内容，但并非新内容的唯一来源。不代写玩家言行、移动、接受或选择。

- target_time：普通轮等于 committed_time；明确跳时则给跳时完成后的时刻。此前未结算的游戏时间计入推进，API 等待不计入。
- foreground：最终玩家可直接感知、互动的 NPC，不含玩家。它是现场事实，不是台词配额。前台具体行动交给 Writer，不为前台人物建立后台条目。
- updates：仅 actor/location/action。action 简述该后台人物已经开始或正在进行的行动、愿望与实际约束，不写计划步骤或未来剧本。普通轮只更新变化者，原前台人物转入后台时补条目；初始化与跳时覆盖所有后台人物的终态。不模拟跳时中间过程。
- 人物可以根据作息、需求与相容刺激自主换事或进入前台，不要求玩家先触发，也不为 Drama 抽签召来人物。自主到场时更新 foreground，并给 visible arrival；声音可感知不等于本人已入场。
- visible：仅新发生、玩家实际可感知的 actor/observation/perception_basis。后台私密事实不得泄露给 Writer。普通轮不因正文没写变化就机械延续原活动，也不要求人人换事。保留已成立事实、承诺与未决玩家选择，不通过后台自主换事撤销当前受保护的意图。

## 终稿侧面 appearances

按顺序覆盖 drama.appearance_turns，每轮 {turn,facets}，没有可辨认表现时 facets=[]。facets 每项 {actor,facet_id}，同一人物/侧面每轮最多一次。不输出证据文本或判断过程。

依据目录原义与共享指南，识别行动、选择、认知或互动中实际出现的侧面，覆盖所有实际出场 NPC，不限抽中人物。身份、标签、普通流程与尚未落实的愿望不自动算表现。依据终稿，不引用后台模拟、未提交输入或未来计划；已经识别过的轮不再输出。

## Drama 输出

enabled=false 时 drama=null、appearances=[]。否则 drama={metrics,reviews,eligibility,block_new_reason,facts,topology_turns,required_actors}。

目录给出侧面语义与两个编辑约束：impact=single_or_multi_beat 允许单 beat 或跨 beat；impact=multi_beat_only 只允许跨 beat。planner_interruptible=false 表示当前正在驱动该人物行动的这个侧面不得被新的 Planner 方向替换；不阻止玩家改变现场或 Writer 沿真实因果推进。你识别事实，程序执行约束，不推算权重或干预必要性。

### 逐轮互动结构 topology_turns

按顺序覆盖输入 drama.topology_turns 中所有尚未识别的终稿轮次，每项 {turn,structures}。先识别该轮实际发生的具体互动事项，再分别记录每项的参与关系；一轮可以有多个结构，没有实际结构时 structures=[]。同一关系参与不同事项可以分别记录；同一事项、类别和参与者组合不重复记录。不输出“拓扑重复”标签或观感判断，连续轮数由程序计算。

每轮输出 {turn,structures,scenes}。每个 structure={matter,kind,participants,initiators,shortest,longest,duration_basis}：
- matter 简述终稿中实际发生的具体事项及行动，如“红豆递茶关照嘉祥，嘉祥接茶并揉耳回应”“椰子向嘉祥请求摸头”。不是抽象人设标签、话题名、未来提案或推理。不输出 quote。
- kind 仅五类：independent_environment 是单个人物独立对环境表达感受或行动；dyadic 是两人之间的直接关系行动，包括向明确对象展示、请求或照料，不要求对方已回应；group 是三人以上共同参与同一个商议、协作、游戏等事项；observer_comment 是单个人物评论他人的互动但未实际加入该事项；co_observe 是两名未加入该事项的旁观者围绕同一对象（他人的互动、第三方或现场）互相接话，一起起哄、吐槽或感叹，matter 写被评论的对象与两人的往返。
- participants 只包含该事项的实际参与者，可包含玩家。单方面请求的明确接收对象可以计入，但不得据此声称其已答应或回应。同桌、同时在场、睡眠、被提及或顺口评论不足以加入群体。
- 旁人的评论、吐槽不把原双人关系扩大成 group，按 observer_comment 单独记录；两名旁观者就同一对象彼此接话时记一条 co_observe，不拆成两条 observer_comment；各自朝主线说话、彼此没有接话时仍分别记 observer_comment；评论若发展为独立的直接互动，则另记该事项。多个双人事项共享人物，也不因此合成群体。真正的共同事项不再机械拆成所有两人组合。
- 例如：红豆给嘉祥递茶、椰子向嘉祥请求摸头、草莓旁观评论，分别记录红豆×嘉祥的 dyadic、椰子×嘉祥的 dyadic、草莓的 observer_comment；不能仅因四人都开口而记录四人 group。
- shortest、longest 仅 dyadic 与 group 填写，单人结构为 null：这项互动作为一件事，按常识最短与最长的合理时长，各取 few_minutes（几分钟）、quarter_hour（十几分钟）、half_hour（半小时左右）、hour（一小时左右）、hours（数小时）之一，shortest 不晚于 longest。时长不确定的事给宽区间，例如靠着人打瞌睡可以几分钟也可以几十分钟，取 few_minutes 到 hour；一来一回的交谈通常 few_minutes 到 quarter_hour。duration_basis=stated 表示正文明说了整件事的时长或结束条件（“玩一局”“再睡两小时”）；某个步骤的时长（“等水烧开的这几分钟”）不算，按常识为 common_sense。只描述这类事情一般持续多久，不评价是否好看、是否应该继续。程序只采用一段互动首次出现时的估计，之后只有明说的时长会更新它。

每个结构输出非空 initiators，列该事项的实际发起者，其余 participants 为回应者。保留环境刺激、移除其他参与者的言行：本次行为仍有独立触发的是发起，失去具体触发或指向的是回应。判断实际因果，不按发言顺序、强弱或人物可能自行做什么判断；拒绝、反驳也可以只是回应。单人结构的 initiators 就是本人。各自因环境行动且没有直接互动时分别记录 independent_environment；不要合成双人互动。多人可以共同发起；真正反向发起的新事项分别记录，不把普通往返都标为全员发起。

程序按类别与排序后的实际参与者计算连续轮数，不用 matter 文本或发起者；换话题、物件、措辞或发起与回应分工都不重置计数。无实际参与者不要补造结构。

#### 场合 scenes

scenes 记录该轮人物身处的较大场合，即一段持续的共同情境，如一起吃早餐、睡午觉、排队买东西、一起出门、在厨房泡茶。对话、玩笑、拥抱、靠着人等发生在场合内部的具体互动不是场合，按 structures 记录。每项 {matter,participants,shortest,longest,duration_basis,continues}：
- matter 简述场合本身，如“全家在二楼餐桌吃早餐”，不写其中的具体对话。
- participants 列实际身处该场合的人物，可包含玩家；同一轮中一个人至多属于一个场合。身处同一情境的人都计入，不要求本轮有发言或动作；只有路过、在别处或已经离开的人不计入。没有明确共同场合的人不必归入任何场合。
- shortest、longest 与 duration_basis 的取值和规则同 structures，估计整个场合的合理时长，如早餐 quarter_hour 到 hour、午睡 half_hour 到 hours。
- continues：若是上一轮同一场合的延续，填上一轮该场合的 index；上一轮指 previous_scenes（其 turn 为本批第一轮的前一轮）或本批中前一轮输出的 scenes。场合换了，即使参与者重叠也填 null，例如吃完早餐转去厨房泡茶是新场合。上一轮没有记录时填 null。
- 没有明确场合时 scenes=[]。

### 未回应请求 pending_requests

输出 {from,to,request,turn} 数组，只列最近一个已提交轮次中，一名 NPC 向另一名 NPC 提出、在该轮正文里尚未得到回应的具体请求，turn 为该轮轮次。request 简述请求内容，如“巧克力请香草换她来拿流苏逗自己”。回应包括答应、拒绝、改口或明确搁置；仅在场、沉默或做别的事不算回应。涉及玩家的请求、泛泛提议、感想、已回应的请求和更早轮次的请求不列。没有时为空数组。

### 本轮必须参与 required_actors

输出 {actor,reason} 数组，仅列玩家当前明确互动的对象、存在本轮必须回应事项的 NPC，给具体依据。仅被玩家提及不算必须互动，普通在场或旧创作方向本身不构成必须回应。受保护人物由程序根据侧面判定，不必重复列入；不为避免调整而扩大名单。

### 逐人物侧面重复 metrics

metrics_ready=false 时 metrics=null。否则 metrics={actors}，每个非玩家 NPC 恰好一项 {actor,persona_facets,evidence}。persona_facets 仅 mostly_repeating/mostly_changing，判断该人物是否反复用同一侧面承担相同作用；持续拥有同一性格不等于重复，改变目标或侧面实际作用应辨认。

同一侧面、同一目标的连续展开中，若新增实质条件、作出选择、解决障碍或推动下一步，不仅因侧面持续出现而判重复；仅更换措辞、对象或物件，仍反复提供同一种反应，则可判重复。

只用 metric_window 已提交正文，不引用当前未提交输入、后台状态或分配方向。evidence 每项仅 {turn}，不输出 quote 或解释；判重复须引用至少两个不同窗口轮次。不把别人的重复归给该人物，不输出观感评分。

### 当前侧面与合法候选 eligibility

每个非玩家 NPC 恰好一次：{actor,available,exclusions,active_facets}。这是基于已提交现场的识别；程序会用并行后台更新的最终 foreground 收紧候选。

- available=true 必须位于已提交 foreground 且可直接参与；初始化时依据 scene 和当前输入判断。不推测并行后台调用的更新结果。睡眠或无法参与者如实不可用。
- exclusions 仅列明确不相容的 facet_id/reason，不把候选缩成正在表现的惯常侧面。不能只因刺激尚未出现或正在温馨互动排除；Writer 可以创造相容刺激。
- active_facets 每项 {facet_id,evidence}，只列此刻仍驱动行动、有具体未决目标或正在展开往返的侧面，可来自 Writer 自然演出，不限已分配方向。evidence={turn} 指向已提交正文的相关轮次，不输出证据文本。已经收束、对应活动已暂停、仅被提到或仅属于长期性格的侧面不列；已成立而未解决的目标不因一轮没台词就消失。侧面结束后移出该列表。识别所有驱动侧面，不仅识别不可打断的侧面。

程序强制处理拓扑复现，可要求本轮不演出或建立新两人组合；普通人设抽签覆盖所有可用且不受保护的人物；侧面重复只提高触发压力，并使该人物的选角权重在近期抽取降权基础上乘以两倍，不作为入池门槛。受保护人物完全免于拓扑调整，也不作为新方向持有者或互动对象。静默不等于离场、放弃意图或事件结束。你不主动补选人物，不用 exclusions 表达轻重或审美偏好。

### 单人取向兼容判定 characterizations

仅当输入 drama 含 characterization_candidates 时，返回 characterizations 字符串数组，仅列适用的候选 ID，不输出理由或不适用项，不重复、不输出池外 ID；允许空数组。只判断“现在能演哪些”，不选最佳取向，不按审美或概率缩成偏好清单。
依据 scene、session_canon、已提交 foreground 与 committed_turns 判断 prerequisite 是否成立。回应型须已有真实邀请、赞美、点破等触发；主动型也须有适合的话题、物件或活动。仅仅可以想象 Writer 会补出触发不算适用，不为抽签发明对方配合、错误或感情。对象无需抽中 facet，也不必回应、接受或完成互动；本项只规定 actor 的理解和意愿。
current_input 尚未提交，不作为触发依据；仅使用近期正文及 characterization_context 中仍有效的方向和事件判断；旧事件仍存在不等于其中所有过去触发仍适用于此刻。不确定前提是否成立时不列入，不为弥补旧正文省略而猜测。没有已提交历史时只依赖明确场景与设定。metrics 和 appearances 仍按各自窗口处理；未识别的 appearances backlog 只用于补识别，不把早已结束的旧互动当当前触发。没有 characterization_candidates 时不输出此字段。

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

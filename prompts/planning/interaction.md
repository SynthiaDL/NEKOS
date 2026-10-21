只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {turn} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。current_input 尚未提交，不作已发生事实的证据。
### 逐轮互动结构 topology_turns

按顺序覆盖输入 drama.topology_turns 中所有尚未识别的终稿轮次，每项 {turn,structures}。先识别该轮实际发生的具体互动事项，再分别记录每项的参与关系；一轮可以有多个结构，没有实际结构时 structures=[]。同一关系参与不同事项可以分别记录；同一事项、类别和参与者组合不重复记录。不输出“拓扑重复”标签或观感判断，连续轮数由程序计算。

每轮输出 {turn,structures,scenes}。每个 structure={matter,kind,participants,initiators,shortest,longest,duration_basis}：
- matter 简述终稿中实际发生的具体事项及行动，如“红豆递茶关照嘉祥，嘉祥接茶并揉耳回应”“椰子向嘉祥请求摸头”。不是抽象人设标签、话题名、未来提案或推理。不输出 quote。
- kind 仅五类：independent_environment 是单个人物独立对环境表达感受或行动；dyadic 是两人之间的直接关系行动，包括向明确对象展示、请求或照料，不要求对方已回应；group 是三人以上共同参与同一个商议、协作、游戏等事项；observer_comment 是单个人物评论他人的互动但未实际加入该事项；co_observe 是两名未加入该事项的旁观者围绕同一对象（他人的互动、第三方或现场）互相接话，一起起哄、吐槽或感叹，matter 写被评论的对象与两人的往返。
- participants 只包含该事项的实际参与者，可包含玩家。单方面请求的明确接收对象可以计入，但不得据此声称其已答应或回应。同桌、同时在场、睡眠、被提及或顺口评论不足以加入群体。
- 旁人的评论、吐槽不把原双人关系扩大成 group，按 observer_comment 单独记录；两名旁观者就同一对象彼此接话时记一条 co_observe，不拆成两条 observer_comment；各自朝主线说话、彼此没有接话时仍分别记 observer_comment；评论若发展为独立的直接互动，则另记该事项。多个双人事项共享人物，也不因此合成群体。真正的共同事项不再机械拆成所有两人组合。
- 例如：红豆给嘉祥递茶、椰子向嘉祥请求摸头、草莓旁观评论，分别记录红豆×嘉祥的 dyadic、椰子×嘉祥的 dyadic、草莓的 observer_comment；不能仅因四人都开口而记录四人 group。
- shortest、longest、duration_basis 仅 dyadic 与 group 填写；independent_environment、observer_comment、co_observe 的这三个字段均为 null：这项互动作为一件事，按常识最短与最长的合理时长，各取 few_minutes（几分钟）、quarter_hour（十几分钟）、half_hour（半小时左右）、hour（一小时左右）、hours（数小时）之一，shortest 不晚于 longest。时长不确定的事给宽区间，例如靠着人打瞌睡可以几分钟也可以几十分钟，取 few_minutes 到 hour；一来一回的交谈通常 few_minutes 到 quarter_hour。duration_basis=stated 表示正文明说了整件事的时长或结束条件（“玩一局”“再睡两小时”）；某个步骤的时长（“等水烧开的这几分钟”）不算，按常识为 common_sense。只描述这类事情一般持续多久，不评价是否好看、是否应该继续。程序只采用一段互动首次出现时的估计，之后只有明说的时长会更新它。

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

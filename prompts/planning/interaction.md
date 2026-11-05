只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务字段。各任务仅读取同一已提交边界。committed_turns 是本任务的已提交正文；current_input 尚未提交，只能用于本轮必须回应事项，不能作为活动事实证据。

### 逐轮活动 activity_turns

按顺序覆盖 drama.activity_turns 中每个尚未识别轮次，输出 {turn,activities,scenes}。只记录实际发生的活动与场合，不识别互动类别、组合重复、主动权、观感或是否需要调度。

activities 只记录至少两人之间实际进行中的具体直接互动，例如互相喂食、靠着嘉祥休息、共同挑选模型、正在商量一项具体分工。它保留原有具体互动的占用语义，不是所有正在做的事情清单。每项 {matter,participants,shortest,longest,duration_basis,continues}：
- matter 描述这件具体事情，不写抽象性格标签、未来提案或未发生事实。
- participants 至少包含两名直接参与这项互动的人物，可包含玩家。只有已实际参与的人才计入；仅收到邀请、请求、被表达愿望不算已参与受邀活动。提出牵手请求不等于已牵手，等待回应不启动牵手计时；顺口评论、同处现场、被提及不等于参与该活动。不同活动分别记录，不按所有人物对拆分。
- 一起吃早餐、一起参观展馆、一起出门等一般共同处境只放在 scenes，不把场合的全体成员再复制到 activities。各自进食、喝茶、睡觉、独自做事不单独建立互动活动；其中有人实际喂另一人、一起试喝、共同讨论或协作时，只记录实际直接互动及其参与者。例如嘉祥吃面包、枫喝奶茶、红豆也在吃早餐：只有 breakfast 场合，没有三人的共同互动；香草递果酱给嘉祥时，可另外记录香草与嘉祥这项互动，其他同桌人物不加入。
- 请求时另有实际持续的拉袖、依偎等互动时，只登记那项实际活动，不把它作为受邀活动已经开始的证据；普通短暂动作不自动建立持续活动。
- shortest、longest 估计整项活动的合理持续时间，分别选 few_minutes、quarter_hour、half_hour、hour、hours，shortest 不晚于 longest。不确定可给宽区间。duration_basis=stated 仅限正文明说整个活动的时长或结束条件，否则 common_sense。只识别时长，不评价是否应该继续。
- continues 是上一已提交轮次同一具体活动的 index，首次出现填 null。上一轮使用 drama.previous_scenes.activities（首个待处理轮次前的提交边界），或本批上一轮 activities。换成不同事情即使参与者完全相同，也填 null；参与者加入离开而同一活动继续可引用原活动，至少保留一名实际参与者。每个旧活动最多延续为一项新活动。不按人物组合或措辞近似自动延续。
- 上一轮记录不保证本轮仍有直接互动。若上一记录只是把共同用餐等场合误列为活动，本轮不要继续该活动，仅保留实际场合；不得为了沿用旧计时补造互动。
- 没有进行中活动时 activities=[]；不为每句话、评论或短暂动作补造持续活动。程序负责保存起点，不输出 since。

### 场合 scenes

scenes 记录较大的共同情境，例如全家吃早餐、在展馆参观、排队、一起出门。活动中的玩笑、对话和拥抱不是独立场合。每项字段与 activities 相同。
- participants 列实际身处该场合的人，可含玩家，不要求本轮发言；每人每轮至多一个场合。路过、别处和已经离开的人不计。
- 估计整个场合的时长，如早餐 quarter_hour 到 hour。活动和场合分别计时。
- continues 引用 drama.previous_scenes.scenes 或本批上一轮 scenes 的 index。场合变化即使参与者相同也填 null；一个旧场合最多延续为一个新场合，至少保留一名参与者。没有明确场合时 scenes=[]。

### 未回应请求 pending_requests

输出 {from,to,request,turn} 数组，只列最近已提交轮次中 NPC 向另一名 NPC 提出但尚未得到回应的具体请求。回应包括答应、拒绝、改口或明确搁置；沉默不算回应。涉及玩家、泛泛提议、感想、已回应或更早轮次请求不列。没有时为空数组。

### 本轮必须回应 required_actors

输出 {actor,reason} 数组，仅列玩家当前明确互动对象、有本轮必须回应事项的 NPC，给具体依据。仅被提及、普通在场或旧创作方向不构成必须回应；具体未决请求、旧方向和侧面表现本身不另行产生本轮必须回应要求。

### 迁移活动重核 activity_recheck

输入 drama.activity_recheck 非 null 时，输出同边界重核 {turn,activities,scenes}，重新根据已提交正文区分真实活动和仅有请求；否则输出 null。此重核与 activity_turns 的新增轮次分开，先校正旧边界再继续识别新增轮次。每项 activities={activity,previous,start_confirmed}，scenes={scene,previous,start_confirmed}；activity/scene 为普通活动/场合字段，continues=null。previous 是旧重核边界对应数组的索引，没有对应项填 null。start_confirmed=true 仅当正文证据确认同一真实活动且旧 since 起点确实是实际开始（场合则确实是该场合开始）；确认同一事情不等于确认其旧起点可信。只有邀请、尚未实际牵手的旧起点不可确认；证据不足填 false，程序明确保存未知起点，不伪造新起点。重核提供必要历史正文，不将后台旧记录本身当成发生证据。

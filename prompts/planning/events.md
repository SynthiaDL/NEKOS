只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。committed_turns 仅含本任务所需正文，drama 内各窗口的 {turn} 引用它并限定处理范围。foreground 是已提交现场。事件任务只识别 event_turns 中的新增已提交事实；较早事实沿用事件、方向与伏笔账本，不因省略旧正文重建、撤销或遗忘。本任务仅读取已提交边界（不含尚未提交的本轮玩家输入）。
### 方向反馈 reviews

恰好核对 state.directions 中每个 direction，输出 direction_id/status/evidence。每名 NPC 至多属于一条方向；人物被新方向取代时，程序已把她从旧方向移出。单 beat 方向已经由程序到期移出，不必复核；混合方向中旧 single_beat 项不需继续强调。

- evidence 只输出新增的 actor/facet_id/realized/turn；本轮同一人物/侧面最多一项，没有新增依据时 evidence=[]。程序保留并合并已有证据，不重抄历史，也不为没有新表现逐人输出 realized=false。realized=true 必须依据创建后已提交轮次的实际表现，不能擦掉已成立的表现。按指定 counterpart 和 required 核对实际参与，不把邀请误记为对方已配合。
- pending 仅表示提案尚未在已提交正文中演出；completed 表示创作提案已经演出并交接给事实账本，不代表请求已得到回应、对象已参与或实际事件已完成。提出真实请求或已表现侧面，即使 required 对象尚未参与，也应结束该创作提案的持续强调。真实拒绝、失去适用前提等使未演出提案无法继续时 interrupted；不按经过轮数伪造落实。
- evidence.turn 仅指创建后正文中实际演出的侧面表现。若人物已提出具体请求、对象未参与，可提供 turn 且 realized=false，精确保留未落实项；没有实际演出时 turn=null。completed 须有至少一条实际演出依据，不要求每项 realized=true。不要把当前未提交输入或纯后台提案作为表现证据。
- active/waiting/paused 是历史方向状态；新反馈用 pending/completed/interrupted。方向状态与实际事件状态分别判断，结束创作提案不结束实际活动、请求、明确意愿或承诺。方向归档后不恢复旧 opening 或持续任务；后续事实仍由事件账本承接。
- multi_beat 的具体实际活动、请求、明确意愿或承诺按事实登记，不为侧面已经表现而编造跨轮活动；一句意愿本身不证明受邀活动已启动。组合不要求每项兑现才结束，未用项如实保留。

## 实际事件与伏笔 facts

输入 state.creative 提供 active/waiting/paused 事件和未回收、未失效伏笔；已归档记录由程序保留并校验，不因输入省略而重新创建。新事件仅依据尚未识别的新提交轮次登记，不重新登记旧轮次中的事项。

facts={events,event_updates,hooks}，三个数组只包含新增或变化的事项，没有新增或变化时为空。省略表示保留，不表示结束或删除。实际事件、伏笔与创作方向相互独立。

- events 只创建此前不存在的实际跨 beat 事件，包括 Writer 自发建立的事件。按 schema 写稳定 id、source_direction、actors、cause、matter、changes、unresolved、player_dependency、status、evidence。source_direction 仅在确实由已知方向引入时填写，否则 null。只登记正文已经开始的跨 beat 活动或具有具体后续事项的事件，不将感想或抽象长期愿望自动登记为事件。只登记已提交正文明确体现、依附具体事件的意愿；未向对象表达的意愿须在事实中注明尚未表达，不构成对象回应义务，也不产生 player_dependency。已有事件不要重新创建；稳定来源、人物、起因和事项由程序保留，已归档事件不重新开启。
- event_updates 只更新已有事件，每项 id/status/changes/unresolved/player_dependency/evidence。changes 和 evidence 只给新增内容，程序追加去重；status/unresolved/player_dependency 给当前值，unresolved 仅保存具体未回应请求、已明确表达而未落实的意愿/承诺；不把邀请记成对方已答应，不把仍可继续的活动记成必须回来。unresolved=[] 表示没有具体待办，不表示活动已经结束；player_dependency=null 表示不再依赖玩家，且事件转为 completed/interrupted/invalidated 时必须输出 player_dependency=null。无变化不输出，不重抄来源、人物、起因或事项。事实变化须有终稿证据。
- 实际发生的亲近活动、尚未回应的具体邀请和后来新增的独立要求分别准确登记；独立请求建立各自事件，不用一个笼统亲近事项把它们永久捆成 waiting。实际活动可以 active 且有 unresolved；它结束时按实际情况结束，另一个尚未回应的请求仍独立保留。邀请本身不是受邀活动，牵手请求未得到实际参与时不能登记成双方牵手。
- 不同的未回应请求与返回意愿分别保留，不用新意愿覆盖原请求。暂停、换话题、拿到食物或笼统说以后继续，不代表某个具体角色分工请求已回应或兑现；只有正文实际回应、落实、修改或撤回该请求时才更新或移出。不要为保留旧请求额外创造人物回应。
- 事件 status=active/paused/waiting/completed/interrupted/invalidated。active 表示实际正在推进；paused 仅用于具备明确未完成目标、多阶段过程或双方明确约定稍后继续同一事项的暂时停顿（只因本轮没写到不算暂停；active/paused 均可 unresolved=[]；waiting 必须有具体 unresolved 且实际依赖玩家选择）。日常短暂亲昵、抚摸、拥抱、依偎、撒娇或嬉闹若没有具体后续任务（unresolved=[]），只要一方松手、起身、切换场景或转做其他事情即记为 completed，不要因为无人嘴上宣布“永远结束”而标成 paused，也不要把几小时后另一次同类亲昵/依偎追加进旧事件（应另建新事件）。暂停保留真实请求及已经说出的返回意愿，实际重新参与后才恢复 active，不因时间经过或方向变化自动恢复。
- 三种关闭状态正交区分：completed 表示具体事项或请求已兑现，或自洽互动自然收束；interrupted 表示被明确拒绝、冲突或外部打断中途截断；invalidated 表示既未兑现也未被主动打断，但新提交事实（committed_time、foreground 与 event_turns）表明其前提或机会窗口已经自然消解或过期（例如时间跨过定时请求或休息窗口如“12:00 叫我”“休息到午饭”、更晚饭点后的早间洗碗、当事角色已自行醒来或进入后续阶段，或仅绑定当场姿势/同场的即时微请求如“现在按住她乱晃的尾巴”在众人分散/换场后失去现场前提且未转为跨场承诺）。
- 每轮比照 committed_time、foreground 与 event_turns 逐条复核 state.creative.events 中的未结束事件（与复核 hooks 同理）：若 event_turns 确立了时间跳跃、阶段转换或场景分离使原事件前提消解，输出 event_update 将 status 置为 invalidated，在 changes 记明前提消解原因、清空已过期的 unresolved、置 player_dependency=null，并在 evidence 引用确立该转变的 event_turns 轮次。窗口未过的真实跨场承诺与约定保持开启，绝不脱离已提交状态/时间/场景变化仅凭经过轮数判定失效。
- hooks 只输出状态、条件判断或证据发生变化的未回收/失效伏笔：id/status/evidence/reason。proposed 尚未建立；established 已由终稿建立；ready 已满足 earliest_time 与客观实际条件，且 future_direction 指向的回收时段或场合已经到来（仅静态前提成立但目标时段或场合未到，例如午间面对晚餐/宵夜伏笔，应保持 established 或从 ready 退回 established；玩家本轮输入是否拒绝由其他任务判定）；recovered 新终稿实际展开回收；invalidated 已提交变化已经消解、替代其前提或使原来的展开机会过去。提案不是事实，future_direction 不是保证发生的结果。
- 每次结合伏笔的具体内容与最新已提交正文，判断其前提是否还成立、展开机会是否仍在，以及现在展开是否需要重新制造已经结束的状态。required_conditions、invalidating_conditions 是参考线索，不是穷尽清单；没有命中所列失效条件，也可依据实际变化判定 invalidated。失效更新在 evidence 引用支持判断的已提交轮次，reason 简述哪项变化使原铺垫不再适用，不补造失效事件。
- 例如，伏笔依赖一次抚摸后的惬意赖坐，但人物随后已平静起身、换装出门，则原机会可以已经过去，不必等她警觉跳起或激烈活动才失效。相反，约好回程分享食物时，当前还在逛店、尚未回程，只是机会未到；暂时不相容可从 ready 退回 established。没有新台词、经过多轮、方向被取代或当前人物离屏，都不能单独作为失效依据；未兑现的承诺和仍成立的愿望按正文保留。不为回收旧伏笔重新制造已经结束的前提，也不要求所有伏笔最终回收。
- facts 中的 evidence={turn} 指向当前分支已提交 narrative 的相关轮次，不输出证据文本，只输出新增依据，程序保留累计历史，不追溯改写前情、不添加当前未提交输入为证据。不要创造事件方案、伏笔回收步骤、固定台词或他人反应链。

### 待核验喜剧包袱核、连续回、环境实况与待机愿望（`facts.running_gag`、`facts.reactive_performed`、`facts.environment_performed` 与 `facts.wish_performed`）

- `facts.running_gag`：仅当 `state.creative.pending_running_gag` 非空时必须输出非空核验对象 `{id, performed, beat_summary, closed_in_narrative, evidence, reason}`；当 `pending_running_gag` 为 `null` 时必须输出 `null`。
  - 严格依据 `event_turns` 中已提交的终稿正文核验：不要把未演出的提案或尚未提交的 `current_input` 当作已演出证据。
  - `id` 必须与 `pending_running_gag.id` 一致。
  - `performed`：`true` 仅当 `event_turns` 终稿实际演出了该包袱或本拍加码（Writer 因与玩家输入冲突而放弃时必须判 `false`）。
  - `beat_summary`：当 `performed == true` 时必填非空白的一句话，概括终稿实际达成的喜剧台阶供后续加码对齐；当 `performed == false` 时必须为 `null`。
  - `closed_in_narrative`：`performed == true` 且终稿内人物与玩家已明确妥协、收尾、转移阵地或自然结束该段子时为 `true`，否则 `false`（`performed == false` 时必须为 `false`）。
  - `evidence`：`performed == true` 时引用支持判断的 `event_turns` 轮次（`{turn}`），否则为 `[]`；`reason` 简述判断依据（非空）。
- `facts.reactive_performed`：仅当 `state.creative.pending_reactive_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿实际演出了该单发反应式吐槽，否则 `false`）；当 `pending_reactive_beat` 为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。
- `facts.environment_performed`：仅当 `state.creative.pending_environment_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿实际写出了该外部环境状况，`false` 表示 Writer 因冲突等原因放弃）；当 `pending_environment_beat` 为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。
- `facts.wish_performed`：仅当 `state.creative.pending_wish_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿中角色实际提起、预约或展开了该愿望，`false` 表示 Writer 未采用或因冲突放弃）；当 `pending_wish_beat` 缺失或为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据；当 `wish_performed == true` 且终稿实际开启了跨 beat 活动或具体约定/待办时，同时按前述 `facts.events` 规则自然登记为 `ActualEvent`。


## 创作提议否决反馈

creative.proposal_rejections 是审查元数据，不是已提交的剧情事实；future_plan_disabled 的伏笔仅保留已成立细节及证据，其未来计划不再执行。不得把后台否决本身识别成事件发生、事件完成、伏笔回收或剧情自然失效，不恢复被否决的错误前提，也不撤销已经由终稿成立的事实。current_proposal 只否决特定轮次的提议，不妨碍有效伏笔以其他方式回收；伏笔状态仍只依据已提交正文判断。

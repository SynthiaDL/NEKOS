只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。前置的已提交对话记录（各 Turn {seq} 记录）提供本分支已提交正文，drama.event_turns 的轮次编号引用对应 Turn {seq} 并限定核验范围；event_turns 之外的更早轮次仅作前情背景参考。foreground 是已提交现场。本任务只依据 event_turns 中的新增已提交事实核验方向、伏笔与待核验节拍，不因省略旧正文撤销或遗忘仍有效的长期伏笔。本任务仅读取已提交边界（不含尚未提交的本轮玩家输入）。
### 方向反馈 reviews

恰好核对 state.directions 中每个 direction，输出 direction_id/status/evidence。每名 NPC 至多属于一条方向；人物被新方向取代时，程序已把她从旧方向移出。单 beat 方向已经由程序到期移出，不必复核；混合方向中旧 single_beat 项不需继续强调。

- evidence 只输出新增的 actor/facet_id/realized/turn；本轮同一人物/侧面最多一项，没有新增依据时 evidence=[]。程序保留并合并已有证据，不重抄历史，也不为没有新表现逐人输出 realized=false。realized=true 必须依据创建后已提交轮次的实际表现，不能擦掉已成立的表现。按指定 counterpart 和 required 核对实际参与，不把邀请误记为对方已配合。
- pending 仅表示提案尚未在已提交正文中演出；completed 表示创作提案已经演出，不代表请求已得到回应或对象已参与。提出真实请求或已表现侧面，即使 required 对象尚未参与，也应结束该创作提案的持续强调。真实拒绝、失去适用前提等使未演出提案无法继续时 interrupted；不按经过轮数伪造落实。
- evidence.turn 仅指创建后正文中实际演出的侧面表现。若人物已提出具体请求、对象未参与，可提供 turn 且 realized=false，精确保留未落实项；没有实际演出时 turn=null。completed 须有至少一条实际演出依据，不要求每项 realized=true。不要把当前未提交输入或纯后台提案作为表现证据。
- active/waiting/paused 是历史方向状态；新反馈用 pending/completed/interrupted。结束创作提案不撤销已提交正文中的实际活动、请求、明确意愿或承诺。方向归档后不恢复旧 opening 或持续任务。
- multi_beat 的具体实际活动、请求、明确意愿或承诺以已提交正文为准，不为侧面已经表现而编造跨轮活动；一句意愿本身不证明受邀活动已启动。组合不要求每项兑现才结束，未用项如实保留。

## 伏笔与待核验节拍 facts

输入 state.creative 提供未回收、未失效伏笔（每条含 `id`、`status`、`created_at`、`detail`，以及可选的 `trigger_window`、`earliest_time`、`evidence`、`future_plan_disabled`）；已归档记录由程序保留并校验，不因输入省略而重新创建。

`facts={hooks,running_gag,reactive_performed,environment_performed,wish_performed}`。`hooks` 只输出状态或证据发生变化的未回收/未失效伏笔，没有变化时为空数组；省略表示保留，不表示结束或删除。

- hooks 只输出状态或证据发生变化的未回收/失效伏笔：id/status/evidence。proposed 尚未由终稿正文建立；established 已由终稿建立；ready 已满足 earliest_time，且 trigger_window 指向的回收时机、在场人物或话题契机已经到来（仅静态前提成立但目标时机或场合未到，例如午间面对晚餐/宵夜伏笔，应保持 established 或从 ready 退回 established；trigger_window 到来仅对应 ready，不等于伏笔已回收；玩家本轮输入是否拒绝由其他任务判定）；recovered 仅在新终稿实际围绕 detail 展开互动或消费该细节时标记；invalidated 已提交变化、时间推进或场景转换已经消解、替代其前提或使原来的展开机会自然过去。提案不是事实。
- 每次比照每条伏笔的 `created_at` 与当前 `committed_time`，结合 `detail`、`trigger_window` 与最新已提交正文所确立的场景、时段与状态，动态判断其前提是否仍然成立、展开机会是否仍在，以及现在展开是否需要重新制造已经结束的状态：
  - 若伏笔的静态前提或 `trigger_window` 依赖的特定时空、当下状态或机会窗口已在时间推进或场景转换中自然过去，即使具体结束发生在更早轮次，也应直接以当前确立新时段、新场景或新状态的 `event_turns` 轮次为 `evidence` 标为 `invalidated`；
  - 相反，不绑定已逝即时场景、仍具跨时段或长期回调空间的伏笔（如未兑现的约定、持续有效的个人心得/兴趣/物件或尚未到达的未来时段机会），不因没有新台词、经过多轮、方向被取代或当前人物离屏而单独失效，保持 `established`（暂时不相容时可从 `ready` 退回 `established`）。
  - 不为回收旧伏笔重新制造已经结束的前提，也不要求所有伏笔最终回收；失效更新不补造未发生的事件。
- facts 中的 evidence={turn} 指向当前分支已提交 narrative 的相关轮次，不输出证据文本，只输出新增依据，程序保留累计历史，不追溯改写前情、不添加当前未提交输入为证据。不要创造伏笔回收步骤、固定台词或他人反应链。

### 待核验喜剧包袱核、连续回、环境实况与待机愿望（`facts.running_gag`、`facts.reactive_performed`、`facts.environment_performed` 与 `facts.wish_performed`）

- `facts.running_gag`：仅当 `state.creative.pending_running_gag` 非空时必须输出非空核验对象 `{id, performed, beat_summary, closed_in_narrative, evidence}`；当 `pending_running_gag` 为 `null` 时必须输出 `null`。
  - 严格依据 `event_turns` 中已提交的终稿正文核验：不要把未演出的提案或尚未提交的 `current_input` 当作已演出证据。
  - `id` 必须与 `pending_running_gag.id` 一致。
  - `performed`：`true` 仅当 `event_turns` 终稿实际演出了该包袱或本拍加码（Writer 因与玩家输入冲突而放弃时必须判 `false`）。
  - `beat_summary`：当 `performed == true` 时必填非空白的一句话，概括终稿实际达成的喜剧台阶供后续加码对齐；当 `performed == false` 时必须为 `null`。
  - `closed_in_narrative`：`performed == true` 且终稿内人物与玩家已明确妥协、收尾、转移阵地或自然结束该段子时为 `true`，否则 `false`（`performed == false` 时必须为 `false`）。
  - `evidence`：`performed == true` 时引用支持判断的 `event_turns` 轮次（`{turn}`），否则为 `[]`。
- `facts.reactive_performed`：仅当 `state.creative.pending_reactive_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿实际演出了该单发反应式吐槽，否则 `false`）；当 `pending_reactive_beat` 为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。
- `facts.environment_performed`：仅当 `state.creative.pending_environment_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿实际写出了该外部环境状况，`false` 表示 Writer 因冲突等原因放弃）；当 `pending_environment_beat` 为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。
- `facts.wish_performed`：仅当 `state.creative.pending_wish_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿中角色实际提起、预约或展开了该愿望，`false` 表示 Writer 未采用或因冲突放弃）；当 `pending_wish_beat` 缺失或为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。


## 创作提议否决反馈

creative.proposal_rejections 是审查元数据，不是已提交的剧情事实；future_plan_disabled 的伏笔仅保留已成立细节及证据，其未来计划不再执行。不得把后台否决本身识别成伏笔回收或剧情自然失效，不恢复被否决的错误前提，也不撤销已经由终稿成立的事实。current_proposal 只否决特定轮次的提议，不妨碍有效伏笔以其他方式回收；伏笔状态仍只依据已提交正文判断。

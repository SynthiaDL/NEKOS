# 创作、喜剧与环境提案

[规划与选角](planning-and-casting.md) · [写作与审校](writing-and-review.md)

## Creative 与提交

实际事件与伏笔变更为 `Invalidated` 或其他状态时，必须提供当前分支的已提交证据，缺失或越界证据会被拒绝。实际事件的三种关闭状态相互正交：`completed` 表示具体事项兑现或自洽互动自然收束，`interrupted` 表示被拒绝、冲突或外部打断中途截断，`invalidated` 表示时间推移、阶段转换或场景分离使原前提自然过期。任何已关闭事件（`!status.is_open()`）在新建或更新时须保持 `player_dependency = None`，且不可重开或改写。

Creative 包含 facet 喜剧切入点、为新关闭实际事件生成的 setups，以及已有 hook 的 payoff。Setups 与 comedy/payoff 可基于同一设计前状态并发执行，但新生成的 hooks 不能在同批立即用于 payoff。强活动耦合会限制本轮 facet 池并推迟 creative，已有事实保留不变。

Setups 的 `task` 是已结束且尚未尝试生成伏笔的 `Completed | Interrupted` 事件清单（`EventStatus::allows_setup_generation()`，不含 `Invalidated`），与用于参考的 `recent_events` 窗口无关。每个 `task` 事件须返回恰好一项（无合适伏笔时显式返回空 `candidates`），不可遗漏或临时新增活跃事件。请求 schema 约束事件 ID 枚举、条目数与每项候选上限；语义校验确保事件 ID 唯一且完整，覆盖错误分别报告 `expected`、`missing`、`unexpected` 与 `duplicates`，候选超限单独报告供协议纠错使用。生产请求与独立 designer 工具共用 Planning 拥有的 schema 生成函数。

Setups 的模型选择以 [runtime.toml](../../runtime.toml) 的独立绑定为准。当前选用 Hydrogen low（在 4 个冻结输入的对照中，它比 Flash low 提供了更多伏笔方向，平均耗时约 12.32 秒 vs 9.16 秒，接受额外等待以换取更多提案方向）。

Payoff 的 `candidate_count` 表示返回数量上限，允许返回 `0..=candidate_count` 条开端（无合适提案时返回空数组 `[]`，超出上限直接报错）。生产与隔离工具共用 `Openings::schema`；前景人物、发起者、必需对象及按 `beginning.trim()` 去重规则不变，并在合法候选中等权抽取一条。

`advance` 推进操作一次产出 `RoundDecision`：先应用方向提案 review，再更新活动许可；按 `ComedyEscalation > ReactiveComedy > 高压普通抽签（含 FacetComedy）> Payoff > Environment > WishSurface > 普通抽签（含 FacetComedy）` 的互斥顺序调度。当非强耦合且未禁止、存在未退避的 ready hook 时：若 `pressure + increment >= payoff.ordinary_priority_pressure` 且未受冷却/容量限制，则先执行普通抽签（命中安装新方向时本轮不执行 Payoff；未命中时回退至该 Payoff）；若未达高压阈值，Payoff 优先但仍照常累加普通压力（避免持续存在 ready hook 时普通抽签永久饿死）。`Payoff` 返回空候选 `[]` 时，为对应 hook 记录 `payoff_backoff_until_turn = turn + payoff.empty_backoff_turns`，在退避期内跳过该 hook，防止单个无法落地的 ready hook 连续空转阻塞后续调度。`RoundDecision` 携带 setups 许可及本轮主创作目标；强耦合会关闭 setups 和创作目标，人物特质仍在选角后执行。Setups 与创作目标基于同一批次准备，已有 hook 的选择在接受新 setups 前完成。

创作准备从 session 读取已校验配置、上下文、输入和已定型的方向。Setup 准备、候选选择与 opening 修订各自绑定所属准备标识，修订被接受后旧修订结果失效。`CreativeUpdate` 绑定来源边界，应用前先核对边界标识再安装快照（跨计划、过期或重复应用均拒绝）。并发、超时与返修预算由 Workflow 统一控制。

`OpeningPlan` 通过 `Comedy`（仅命中 `selections` 的独立输入与约束）或 `Payoff`（hook 与前景）变体持有输入。选定 payoff 使用 `Option<SelectedPayoff>` 同时保存 hook ID 与 opening。Comedy review 的问题列表是唯一返修依据，`requires_revision` 仅作为 wire 派生字段，解码时拒绝与问题列表矛盾的 verdict。

候选验证不直接修改已提交状态。组件筛选并抽取一次，按配置执行 comedy review/revision（修订须保留选定 `actors`）。准备结果按请求、配置、模型及分支上下文指纹缓存，有界协议纠错不重抽。

## 拒绝反馈

审校及终验可对 turn-scoped proposal 引用提出拒绝，显式记录范围、错误前提、依据与未来影响：`current_proposal` 拒绝当前表现，`future_plan` 还须说明对未来执行的影响（对应 `RejectionScope::FuturePlan` 与 `CurrentProposal`）。引用与 verdict 矛盾由组件负责纠错。

返修时移除被拒绝的创作指令并加入必修前提，不重抽、不调用 Designer。拒绝 opening 不删除真实事件；拒绝 payoff 的一次表现不废弃合法 hook；拒绝喜剧 opening 仅清除附加引子，保留原 facet 方向、来源标识与表现证据。拒绝档案与叙事 hook 的失效状态分开保存，重复的相同否决合并 `sources` 列表（来源标签按完整字符串保存，依据按完整内容比对）。归档提案内容使用各自的 `Opening`/`Setup`/`Payoff` 变体持有所有者与载荷，模型投影不包含归档的 `original`。拒绝记录与临时计划变更随可接受终稿原子提交。

验证入口：[drama](../../tests/drama.rs)、[activity availability](../../tests/activity_availability.rs)、[characterization](../../tests/characterization.rs)、[proposal_feedback](../../tests/proposal_feedback.rs)、[runtime planning](../../tests/runtime/planning.rs)。真实表现质量通过[评估方法](../authoring/evaluation.md)单独评估。

`stays_in` 表示新创作的场合范围约束，由现有场合及离场许可生成（场合内的转身、靠近、起身和换位仍按实际空间、行动条件与玩家权限判断）。内部规划字段、侧面标签、抽签结果与约束理由仅用于指导创作，不作为正文、台词或选项中的内容或行动原因；来源/权限审校负责检查这类元信息泄漏，终验检查修复残留与新引入的泄漏，修复时仅移除元说明并保留相容动作。

## Facet 喜剧机会

侧面目录 [drama-facets.json](../../prompts/drama-facets.json) 中显式声明 `comedy_eligible = true` 的新选中 actor/facet 会参与喜剧机会抽签（`Facet.comedy_eligible: bool` 为必填字段，不向 `SelectedFacet` 及生成/审校 brief 泄漏）；`single-beat` 与 `multi-beat` 均按此资格参与，参数由 [planning.toml](../../planning.toml) 的 `drama_designer.event_designer.facet_comedy` 声明（推荐概率 25%；两个具备资格的新 facet 至少一次命中的概率为 43.75%）。仅当正常调度允许 creative 且无优先 payoff 时抽取，不建立挂起请求、冷却或补偿；已有方向、Writer 自发表现、独立关系取向、payoff 和 setups 不参与。

`FacetComedyDraws::prepare` 按既有语义种子、独立标签 `facet-comedy-v1` 与 `(seed, actor, facet_id)` 派生随机流，不受 `selections` 顺序影响；未启用或无资格时不生成随机数（`roll: None, requested: false`），并在逐项 `FacetComedyDraw` 诊断中记录 `eligible`。在普通抽签结算阶段（含快速路径与延迟结算路径）且满足 `allow_event_design && payoff.is_none()` 时，先于 `prepare_allocation(...).install()` 完成 `FacetComedyDraws::prepare` 与泛化对象解锁：对于命中喜剧（`requested == true`）、`Profile.target` 属于泛化对象池（`Target::SceneParticipant` 或 `Target::SceneNpc`）且 `characterization.is_none()` 的 slot，其 `Selection.realization` 直接结算为 `Realization { scale, relationship: Relationship::Solo }` 后再安装，避免盲抽旁观 NPC 作为 `required_counterpart` 驱逐其原有存活方向；`Target::Player`、`Target::Specific`、`characterization.is_some()` 对象及 `stays_in`、`strongly_coupled` 门控均保持不变。同一 `FacetComedyDraws` 结果直接传给后续 `CreativePlanning`，技术重试、协议纠错和返修均不重抽。

零命中时不调用生成、审核或返修。同轮多命中合成一批 `ComedyOpenings` 候选，`PlanningTask::Comedy` 允许返回 `0..=candidate_count` 条候选（空数组 `[]` 表示无合适笑点），组件按 `setup.trim()` 去重并在合法候选中等权抽取一条；`task` 提供 `direction_id` 与命中 `selections`，`actors` 须属于 `foreground` 并包含全部 `selection_actors` 及必需对象，未命中同伴可自然垫话或接招。`single-beat` 不因喜剧升级为跨轮义务。`planning.toml` 默认关闭前置 `comedy_review_enabled = false`，由 Writer 边界与初稿后的 `audits`/`verification` `ProposalKind::Opening` 否决把关。

方向与喜剧提案使用 `ComedyOpening { mode, setup, comic_mechanism, foil_or_ally, key_line, new_details, actors, selection_actors, unresolved, gag_premise }`（`mode: ComedyBeatMode` 为 `closing` | `volley`，`foil_or_ally: Option<String>` 允许 `None`，`key_line` 为不含角色名冒号前缀与 `*动作*` 的纯台词，且 `closing` 等价于 `gag_premise.is_none()`、`single_beat` 强制 `closing`）；`Payoff` 继续使用 `Opening { beginning, new_details, actors, selection_actors, unresolved }`。生成约束见 [comedy prompt](../../prompts/planning/comedy.md)。

`WriterBrief` 剥离后台 `comic_mechanism` 与 `gag_premise`，仅向 Writer 投影 `mode`、`setup`、`foil_or_ally`、`key_line`、`new_details`、`actors`、`unresolved`。Writer 采用时，`closing` 在铺垫到位后于句末给出 `key_line` 干净收束（不追加旁观总结），`volley` 以 `key_line` 推进包袱并将结尾停在 `unresolved` 待接敞口；若与事实、人设或玩家输入冲突，则优先服从事实与玩家边界并调整或放弃。开启 `comedy_review_enabled = true` 时，`ComedyReview` 仅审查行动因果衔接与在场/玩家/`scale` 边界；`ComedyRevision` 固定返回 1 条候选并保留原 `actors` 与 `selection_actors`。

无合法候选、返回 `[]` 或提案被 `ProposalKind::Opening` 否决时，仅将 `opening` 置为 `None`，保留原方向（含已解锁的 `Relationship::Solo` 与 `scale`/`stays_in`）及压力/冷却记账。`opening_trace.facet_comedy` 保存逐项抽签与汇总诊断。

## 反应式吐槽与连续笑点（`RunningGag`）

当未安装新方向或已有活跃连续笑点时，Drama 规划通过独立入口与 `RunningGag` 状态机处理日常反应式吐槽与跨轮阶梯加码：

1. **Batch-1 并行门控（`PlanningTask::ReactiveGate`）**：当 `drama_designer.enabled && event_designer.reactive_comedy.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `ReactiveGate`，输出 `ReactiveGateVerdict { should_trigger, tone_category, hook_summary, prohibition_reason }`（纯温存、安静休息、严肃协调与平淡过渡保持静默；`hook_summary` 仅客观概括现场言行反差）。
2. **七级互斥 `CreativeTarget` 优先级**：当 `!strongly_coupled()` 且 `block_new_reason.is_none()` 时，每轮至多选择一个主目标：`ComedyEscalation > ReactiveComedy > 高压普通抽签（含 FacetComedy）> Payoff > Environment > WishSurface > 普通抽签（含 FacetComedy）`。其中 `ComedyEscalation` 不再被 `Payoff` 截断，且在同轮安装普通方向时屏蔽 `FacetComedyDraws` 避免双重喜剧；`ReactiveComedy` 在无活跃 `RunningGag`、`foreground` 含非玩家 NPC 且 `ReactiveGate` 放行并通过 `reactive_comedy.probability` 抽签时优先于高压普通抽签、Payoff、Environment 与 WishSurface 触发（`ReactiveComedyTask` 复用同轮 Batch-1 `Interaction` 的 `required_actors` 与 `pending_requests`；`planning.toml` 推荐 `candidate_count = 1`），不创建 `Direction`、不占 `max_direction_actors`、不修改普通压力与冷却。
3. **`RunningGag` 立项与 `single_beat` 边界**：`ReactiveComedy`（`mode = Volley` 且 `gag_premise` 非空）或含至少一项 `Scale::MultiBeat` 侧面的 `FacetComedy`（`mode = Volley` 且 `gag_premise` 非空）可立项 `status = Proposed` 的 `RunningGag`（全 `Scale::SingleBeat` 方向强制 `mode = Closing` 且 `gag_premise == None`）。`RunningGag` 独立于 `Direction` 生命周期保存，原 `Direction` 在 `T+1` 正常归档。
4. **终稿核验与两段式弹性拍数**：`T+1` 时 `Events` 依据 `event_turns` 核验 `facts.running_gag` 与 `facts.reactive_performed`；未在终稿实际演出时丢弃 `Proposed` 或 `Dropped` 既有 `Active` 实例。演出确认后 `current_beat += 1` 并追加 `beat_summary` 至 `prior_beats`；若 `closed_in_narrative == true`、`pending_resolution == true` 或 `current_beat >= hard_max_beats`，则转为 `Resolved` 归档。`PlanningTask::ComedyEscalation` 根据 `(next_beat, soft_beats, hard_max_beats, current_input)` 动态约束请求 Schema 中的 `allowed_decisions`（`Escalate` 强制 `opening.mode = Volley`，`Resolve` 强制 `opening.mode = Closing`）：第 2 拍允许 `Escalate`/`Resolve`/`Drop`；`soft_beats <= next_beat < hard_max_beats` 时空白输入禁止 `Escalate`，非空输入标注 `past_soft_horizon = true` 仅在玩家主动续接且有新台阶时允许 `Escalate`；到达 `hard_max_beats` 时仅允许 `Resolve`/`Drop`。若发生强耦合、禁止新介入或核心 `actors` 全部离场，活跃 `RunningGag` 自动 `Dropped` 退场（`Ready` payoff 不再打断活跃连续笑点）。
5. **Writer 投影与否决清理**：`WriterBrief.comedy_beat` 仅向 Writer 投影只读 `{ kind, mode, setup, foil_or_ally, key_line, new_details, actors, unresolved }`（剥离 `comic_mechanism`、拍数记录与 `gag_premise`）；`ProposalCatalog` 新增 `reactive_comedy:<id>:turn-<n>` 与 `comedy_escalation:<gag_id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_comedy_beat`，并在首拍或 `FuturePlan` 打回时同步清理或终止 `RunningGag`。

## 环境多样性（Environment Diversity）

在角色内在方向之外，Drama 规划通过独立的外生环境门控、双节奏抽签与偏离度分档引入现场环境变化：

1. **Batch-1 并行门控（`PlanningTask::EnvironmentGate`）**：当 `drama_designer.enabled && event_designer.environment.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `EnvironmentGate`（即使 `environment_cooldown_remaining > 0` 仍运行以覆盖不受冷却限制的 `Entry`），输出 `EnvironmentGateVerdict { trigger_kind, stage_context, prohibition_reason }`（区分 `Entry`、`MidScene` 与 `None`；`Entry` 允许在第 1 轮且无紧迫局部私密焦点时触发，不将普通同场所内部走动判为 `Entry`，仅大型复合封闭空间跨区初展允许 `Entry`；玩家自定环境、私密温存、安静抚慰与紧耦合工序均拦截为 `None`）。
2. **双节奏抽签与偏离度分档**：当 `payoff.is_none() && escalation.is_none()` 且 `environment.enabled` 时，在 `draw_ordinary` 之前结算环境抽签：
   - `Entry` 忽略 `environment_cooldown_remaining` 且不累加/不消耗 `environment_pressure`，以 `environment-entry-v1` 按 `entry_probability` 抽取；
   - `MidScene` 受 `environment_cooldown_remaining == 0` 门控，累加 `environment_pressure += turn_pressure + minutes.min(minute_cap) / minutes_per_pressure`，以 `environment-mid-v1` 按 `(environment_pressure / probability_divisor).min(1.0)` 抽取；
   - 命中后以 `environment-tier-v1` 按 `offbeat_probability` 抽取偏离度档位 `EnvironmentTier::{Everyday, Offbeat}`，生成 `CreativeTarget::Environment` 并跳过本轮普通角色选角 `draw_ordinary`（不修改普通压力与冷却，保留旧 `directions`）。
3. **Batch-2 极简双字段构思（`PlanningTask::EnvironmentDesign`）**：与 `CreativePlanning`、`Setups` 并发执行，返回 `0..=candidate_count` 条 `{ condition, sensory_details }`（`1..=2` 条，严格从当前场所真实属性出发，封闭单调场景可返回 `[]`）。按 `condition.trim()` 保序去重后以 `environment-select-v1` 等权抽取 1 条存入 `CreativeState.selected_environment`（`MidScene` 选出非空候选时重置 `environment_pressure = 0.0`；返回 `[]` 时不重置压力，本轮自然退化为 `dirs=[]`）。
4. **Writer 投影、审校否决与 `T+1` 核验**：`WritingView.environment_proposal` 仅投影只读 `{ trigger_kind, condition, sensory_details, contract }`（隐藏内部 `id` 与 `departure_tier`）；`ProposalCatalog` 与 `RepetitionView::pending_opening_references()` 纳入 `environment:<id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_environment`。`T+1` Batch-1 先递减 `environment_cooldown_remaining`，再由 `Events` 依据 `event_turns` 核验 `facts.environment_performed`——为 `true` 时将单句 `condition` 推入 `recent_realized_environments`（滑窗 `dedup_window`）并设冷却为 `cooldown_turns`，为 `false` 时不入队且不重置冷却。旧世界存档迁至 v25，见[存储迁移参考](../usage/storage-migrations.md#v25-环境多样性状态)。

## 待机人物愿望（Character Wish）

为在不增加回合关键路径延迟的前提下恢复角色自主的小企划与跨轮支线原料，系统将“空闲期后台低频蓄水”与“线上动态门控直接投影”彻底解耦：

1. **空闲蓄水与确定性三元组抽签（`PlanningTask::WishGeneration`）**：
   - 在交互式空闲期（参见[识别、方向与普通选角](planning-and-casting.md)）当待机数低于 `target_pool_size`、待机数加上待核验愿望的回池预留位仍低于 `max_dormant_wishes`，且满足 `generation_cooldown_turns` 时触发，采用独立随机流 `wish-seed-v1` 在本地先抽定 `(owner, facet, preferred_partner)`，再由后台模型基于已提交上下文、`recent_events`、`active_hooks` 与 `recent_wishes`（滑窗 `dedup_window`）创作 1 条不超过 55 字的愿望 `{ wish, why_now }`（指令见 [wish-generation.md](../../prompts/planning/wish-generation.md)）。
   - `owner`（非玩家）排除当前已有 `Dormant` 愿望的角色并按最近获得愿望间隔/稀疏度加权；`facet` 仅从 [drama-facets.json](../../prompts/drama-facets.json) 中显式标记 `wish_eligible = true` 的切面按 `appearances` 与近期愿望使用次数降权抽取（不占 `Direction` 或 `max_direction_actors`）；`preferred_partner` 使用独立 `[drama_designer.event_designer.wish.partner_selection]` 在全员名册（含可选玩家与 `Solo`）上复用搭档偏置权重抽取。
2. **Batch-1 动态门控与硬校验（`PlanningTask::WishGate`）**：
   - 当 `dormant_wishes` 非空、不存在活跃/待核验 `RunningGag` 且 `wish_cooldown_remaining == 0` 时，在 Batch-1 并发评估（指令见 [wish-gate.md](../../prompts/planning/wish-gate.md)），区分 `ActNow`（可现场起手）与 `MentionAhead`（可顺口提起/预约），并可返回 `expired_wish_ids` 清理已被正文自然提及或前提过时的愿望。
   - 代码侧严格校验门控返回的 ID 均属于当前 `Dormant` 池且 `eligible_wishes` 与 `expired_wish_ids` 不交叠；推进时再以最终 `foreground` 二次核验：`ActNow` 要求 `owner` 与（非空）`preferred_partner` 同场，而 `MentionAhead` 仅要求 `owner ∈ foreground`。超过 `max_dormant_turns` 未浮现的 `Dormant` 愿望会在推进前自动标为 `Expired`。
3. **调度优先级、只读投影与审校否决**：
   - 当 `allow_event_design && payoff.is_none() && escalation.is_none() && environment.is_none() && block_new_reason.is_none()` 且 `wish_cooldown_remaining == 0`、存在合法 `eligible_wishes` 时，累加 `wish_pressure += turn_pressure + min(minutes, minute_cap) / minutes_per_pressure`，按 `min(wish_pressure / probability_divisor, 1.0)`（`wish-surface-v1`）决定本轮是否浮现；命中后以 `wish-surface-pick-v1` 在合法候选中等权抽取 1 条，置为 `Surfaced` 并设置 `selected_wish`，直接生成 `CreativeTarget::WishSurface` 并跳过本轮普通选角 `draw_ordinary`（不修改普通压力与冷却，不调用 Batch-2 创意模型）。
   - `WritingView.wish_proposal` 与 `ReviewView.wish_proposal` 仅投影只读 `{ owner, preferred_partner, surface_mode, wish, contract }`（剥离内部 `id`、`facet_id` 与 `why_now`）。`ProposalCatalog` 与 `RepetitionView::pending_opening_references()` 纳入 `wish:<id>:turn-<n>`：若遭 `audits`/`verification` 否决，立即清空 `selected_wish` 与 `surfaced_turn`，`CurrentProposal` 退回 `Dormant`，`FuturePlan` 永久标为 `Expired`。
4. **`T+1` 核验与事件交接**：
   - 存在待核验 `selected_wish` 时，`T+1` 的 `Events` 必须显式给出 `facts.wish_performed: bool`：为 `true` 时将对应愿望置为 `Realized`、重置 `wish_pressure = 0.0` 并设置 `wish_cooldown_remaining = surface_cooldown_turns`（后续由 `ActualEvent` 与 `setups / payoffs` 自然接力）；为 `false` 时清空 `selected_wish` 并将愿望退回 `Dormant`（不重置压力与冷却），累计 `unperformed_attempts` 达到 `max_unperformed_attempts` 后自动标为 `Expired`。旧世界存档迁至 v28，见[存储迁移参考](../usage/storage-migrations.md#v28-待机人物愿望状态)。

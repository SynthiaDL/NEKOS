# 创作、喜剧与环境提案

[规划与选角](planning-and-casting.md) · [写作与审校](writing-and-review.md)

## Creative 与提交

实际事件与伏笔进入 `Invalidated` 或任何状态变更必须提供当前分支已提交证据；缺失或越界证据会被拒绝，原临时状态保持不变。实际事件的三种关闭状态正交区分：`completed` 表示具体事项兑现或自洽互动自然收束，`interrupted` 表示被明确拒绝、冲突或外部打断中途截断，`invalidated` 表示已提交事实（时间推移、阶段转换或场景分离）使原前提或机会窗口自然消解/过期。任何已关闭事件（`!status.is_open()`）在新建或更新时均须保持 `player_dependency = None`，且不可重开或改写。

Creative 包含 facet 喜剧引子、为新关闭实际事件生成的 setups、已有 hook 的 payoff。Setups 和 comedy/payoff 可基于同一设计前状态并发，但新 hooks 不能在同批立即被选择 payoff。强活动耦合可限制本轮 facet 池并推迟 creative，已有事实仍保留。

Setups 的 `task` 是已结束且尚未尝试生成伏笔的 `Completed | Interrupted` 事件清单（`EventStatus::allows_setup_generation()`，不含 `Invalidated` 事件），与用于创作参考的 `recent_events` 窗口无关。每个 task 事件必须恰好返回一项，无适合伏笔时显式给空 candidates；不允许遗漏旧的长期事件，也不为活跃事件临时新增条目。请求 schema 按该批次约束事件 ID 枚举、条目数量和每项候选上限；语义校验仍检查事件 ID 唯一且完整。覆盖错误分别列出 expected、missing、unexpected、duplicates；候选超限单独报告事件与数量，供既有协议纠错预算使用。该校验在任何伏笔或尝试标记写入前完成，不自动补齐漏项或吞掉多余条目，不增加模型调用预算。生产请求和独立 designer 工具共用 Planning 拥有的 schema 生成函数。

Setups 的模型选择以 [runtime.toml](../../runtime.toml) 的独立绑定为准。本次采用 Hydrogen low：四个冻结输入的比较中，它比 Flash low 提供了更多伏笔方向，平均耗时约 12.32 秒，Flash low 约 9.16 秒；Hydrogen low 每例重复两次，Flash low 每例一次。该取舍接受额外等待以保留更多提案方向，未经过盲评或后续正文质量验证，不能据此认定文学质量全面提升。候选、事件覆盖校验及触发条件保持原契约，其他功能的模型选择不随 Setups 改变。

Payoff 的 `candidate_count` 同样表示上限，允许返回 `0..=candidate_count` 条开端，不再要求非空时凑满配置数量，以免为填满候选重复构思或延长生成。没有合适提案时返回空数组；超过上限明确失败，不截断或补齐。生产与隔离工具共用 `Openings::schema`，在 schema 和候选验收两处约束上限；既有前景人物、发起者、必需对象及按 `beginning.trim()` 去重规则不变，仍在合法候选中等权选择一条。各功能候选数独立，Payoff 的调整不改变其他任务的契约。

推进操作一次产出 `RoundDecision`。先应用方向提案 review，再更新活动许可；优先选择非强耦合且未禁止的 ready payoff，然后处理冷却递减、禁止、容量和普通抽签。只有实际进入普通抽签才增加压力；普通方向安装后重置压力与冷却。决定携带 setups 是否允许以及 comedy、payoff 或无创作的目标身份；创作模块不重算优先级。强耦合关闭 setups 和 comedy/payoff，角色化仍在选角后进行。Setups 与 comedy/payoff 基于同一批次准备，已有 hook 的选择在接受新 setups 前完成。

创作准备从 session 读取已检查配置、上下文、输入和角色化后的方向。Setup 准备、候选选择和 opening 修订各绑定所属准备身份；修订接受后旧修订结果失效。完整 `CreativeUpdate` 绑定来源边界，应用返回 `Result`，先核对身份再安装快照；跨计划、过期和重复应用均拒绝。Workflow 仍负责调用并发、超时及返修预算，不由创作组件自行调度。

`OpeningPlan` 由 Comedy（仅命中 selections 的独立输入与约束）或 Payoff（hook 与前景）变体持有输入，任务及 hook 身份从变体导出。完整方向仍交给 Writer。选定 payoff 用一个可选 `SelectedPayoff` 保存 hook ID 与 opening。Comedy review 的问题列表是唯一返修依据，`requires_revision` 仅作为模型 wire 的派生字段，解码时拒绝与问题列表矛盾的 verdict。

候选验证不直接修改 committed state。组件筛选、抽取一次，按配置执行 comedy review/revision；修订须保留选定 actors。准备结果以请求、配置、模型及分支上下文指纹缓存，有界协议纠错不重复抽签。所有必要调用成功后才返回临时变化。

## 拒绝反馈

审校及 verification 可以对 turn-scoped proposal 引用提出拒绝，显式记录范围、错误前提、依据和未来影响。`current_proposal` 拒绝当前表现；`future_plan` 还须说明为何影响未来执行。运行态 `RejectionScope::FuturePlan` 直接携带该影响说明，CurrentProposal 不携带它；原 wire 的 scope/future_impact 组合在解码时校验。引用与 verdict 矛盾由部件纠错。

返修移除被拒绝的创作指令并加入必须修复的前提，不重抽、不调用 Designer。拒绝 opening 不自动删除真实事件；拒绝 payoff 的一次表现不必废弃合法 hook。未来计划拒绝可以停止后续执行，但不能抹去已成立细节与证据。拒绝喜剧 opening 只清除附加引子，保留原 facet 方向、来源身份与表现证据，不把引子未来计划否决扩大成方向取消。拒绝档案与叙事 hook 的失效状态分开保存，拒绝文本不继续作为有效创作输入。记录以完整否决内容区分不同依据，重复的相同否决合并 `sources` 列表；来源标签按完整字符串保存，不以逗号拆分，依据也不以子串判断重复。归档提案内容使用各自拥有所有者及载荷的 Opening/Setup/Payoff 变体，模型投影不包含归档的 `original`。

拒绝记录及临时计划变更随可接受终稿原子提交。失败与冲突不留下 gameplay 改动，fork 按原有提交边界继承。

验证入口：[drama](../../tests/drama.rs)、[activity availability](../../tests/activity_availability.rs)、[characterization](../../tests/characterization.rs)、[proposal_feedback](../../tests/proposal_feedback.rs)、[runtime planning](../../tests/runtime/planning.rs)。真实表现质量通过 [评估方法](../authoring/evaluation.md) 单独判断。

`stays_in` 是新创作强调的场合范围约束，由现有场合及离场许可生成，不是固定座位或姿势的要求；场合内的转身、靠近、起身和换位仍按实际空间、行动条件与玩家权限判断。Writer 与 Revision Writer 以及规划 brief 的契约保持这一语义。内部规划字段、侧面标签、抽签结果与约束理由只指导创作，不作为正文、台词或选项中的内容或行动原因；来源／权限审校负责判定这类信息边界泄露，终验检查原修复残留及返修新引入的泄露。修复仅移除元说明、保留相容动作，不靠字段词语黑名单误伤剧情内正常用语，不改变响应结构或调度算法。离线验证覆盖配置加载及场合规划回归；生成效果待重放验证。

## Facet 喜剧机会

每个新选中的 actor/facet 只有在侧面目录 [drama-facets.json](../../prompts/drama-facets.json) 中显式声明 `comedy_eligible = true` 时才参与喜剧机会抽签（`Facet.comedy_eligible: bool` 为必填字段，不向 `SelectedFacet` 及生成/审校 brief 泄漏）；`single-beat` 与 `multi-beat` 均按此资格参与，参数由 [planning.toml](../../planning.toml) 的 `drama_designer.event_designer.facet_comedy` 显式声明，推荐概率 25%。只有正常调度允许 creative 且没有优先 payoff 时抽取，不建立挂起请求、冷却或补偿。已有方向、Writer 自发表现、独立关系取向、payoff 和 setups 不参与。两个具备资格的新 facet 至少一次命中的概率为 43.75%，不是每轮固定 25%。

`FacetComedyDraws::prepare` 接收来自目录的 `comedy_eligible`，按既有语义种子、独立标签 `facet-comedy-v1` 与 `(seed, actor, facet_id)` 派生随机流，不受 selections 顺序影响。当 `!config.enabled` 或 `!comedy_eligible` 时，**不生成随机数**（`roll: None, requested: false`），并在逐项 `FacetComedyDraw` 诊断中显式记录 `eligible: bool`。在普通抽签结算阶段（快速路径与延迟角色化结算路径）且满足 `allow_event_design && payoff.is_none()` 时，于 `prepare_allocation(...).install()` **之前**完成 `FacetComedyDraws::prepare` 与泛化对象解锁：对于命中喜剧（`requested == true`）、`Profile.target` 属于泛化对象池（`Target::SceneParticipant` 或 `Target::SceneNpc`）且 `characterization.is_none()` 的 slot，其 `Selection.realization` 直接结算为 `Realization { scale, relationship: Relationship::Solo }` 后再统一安装，从而避免误把盲抽的旁观 NPC 作为 `required_counterpart` 驱逐其原有存活方向；`Target::Player`、`Target::Specific` 及 `characterization.is_some()` 的固有/角色化对象以及 `stays_in` 约束、`strongly_coupled` 门控均原样保留。同一 `FacetComedyDraws` 结果直接传递给后续 `CreativePlanning`，不再二次重算；同边界技术重试、协议纠错和返修不重抽。

零命中不调用生成、审核或返修。同轮多命中合成一批结构化喜剧包袱核候选（`ComedyOpenings`），`PlanningTask::Comedy` 允许返回 `0..=candidate_count` 条候选（空数组 `[]` 表示无合适笑点，不因少于上限报错），组件按 `setup.trim()` 去重并在合法候选中按固定种子等权抽取一条；`task` 明确提供 `direction_id` 与命中 `selections`（含各自 `scale`、角色化与必要对象），完整方向不被筛掉。包袱核只要求命中者，`actors` 须属于 `foreground` 并包含全部 `selection_actors` 及必需对象，未命中在场同伴可自然参与垫话或接招。`single-beat` 不因喜剧升级成跨轮义务。配置与模型分别为 `comedy`、`comedy_review`、`comedy_revision`（`planning.toml` 默认设置 `comedy_review_enabled = false`，关闭前置独立审校时由 Writer 边界与初稿后的多路 `audits`/`verification` `ProposalKind::Opening` 否决兜底）。

`ComedyOpening` 与 `Payoff` 使用的 `Opening` 各自独立：方向与喜剧提案使用 `ComedyOpening { mode, setup, comic_mechanism, foil_or_ally, key_line, new_details, actors, selection_actors, unresolved, gag_premise }`（其中 `mode: ComedyBeatMode` 为 `closing` | `volley`，`foil_or_ally: Option<String>` 允许 `None`，`key_line` 为不含角色名冒号前缀与 `*动作*` 的纯台词，且 `closing` ⇔ `gag_premise.is_none()`、`single_beat` 全集强制 `closing`），而 `Payoff`（`SelectedPayoff`、`ProposalContent::Payoff`）保持 `Opening { beginning, new_details, actors, selection_actors, unresolved }` 不变。生成范围以 [comedy prompt](../../prompts/planning/comedy.md) 为准，要求直写人物逻辑反差与双模态节拍结构，禁用现代职场/理工/公文/量化黑话、呛水摔跤套路与捏造前史。

喜剧包袱核仍是可调整的未发生提案，不建立角色知识、意愿、承诺或实际事件，不预定玩家的新对白、行动与决定。`WriterBrief` 剥离后台 `comic_mechanism` 与 `gag_premise`，仅向 Writer 投影 `mode`、`setup`、`foil_or_ally`、`key_line`、`new_details`、`actors`、`unresolved`：Writer 初稿和返修在采用时，`closing` 拍在铺垫到位后于句末扣响 `key_line` 干净收束（严禁旁人追加“一语道破/强行圆场/找台阶下”式总结），`volley` 拍以 `key_line` 立下规矩或加码主张并把结尾停在 `unresolved` 待接招敞口上；与事实、人设或玩家输入冲突时优先服从事实与玩家边界并自行调整或放弃。若显式开启 `comedy_review_enabled = true`，`ComedyReview` 只审查既有行动因果衔接与在场/玩家/scale 边界、不给笑点打分；`ComedyRevision` 固定返回恰好 `1` 条候选且保留原 `actors` 与 `selection_actors`。

没有合法候选、返回 `[]` 或提案被 `ProposalKind::Opening` 否决时只撤去 `opening`（置为 `None`），保留原方向（含已解锁的 `Relationship::Solo` 与 `scale`/`stays_in`）及正常压力/冷却记账；不补发、不重抽、不转普通生成。`opening_trace.facet_comedy` 保存逐项抽签及汇总，零命中也有诊断，随正常提交落盘。失败不提交世界变化，不记录“喜剧成功”。旧世界的版本转换见[存储迁移参考](../usage/storage-migrations.md)；结构化包袱核的动因、对照实验结论与不采用方案见 [采用方案](../decisions/comedy-beat-proposal.md)。

验证覆盖显式 `comedy_eligible` 校验与抽样确定性、前置泛化对象解锁与独占成员保护、`ComedyOpening` 契约与 `0..=candidate_count` 候选验收、`comedy_review_enabled` 开关与后置 `ProposalKind::Opening` 否决、`setups`/`payoff` 隔离以及 v24 存档迁移。真实效果须分别观察构思差异、人物吻合和正文表现，不以触发率或模型自评分代替质量评估。

## 反应式吐槽入口与多拍连续回（`RunningGag`）

当未安装新方向或已有活跃连续回时，Drama 规划通过独立入口与 `RunningGag` 状态机覆盖日常反应式吐槽与跨轮阶梯加码，详细设计与实验依据见 [反应式吐槽与多拍连续回提案](../decisions/reactive-multibeat-comedy-proposal.md) 与 [双模态喜剧节拍与跨阶段输入投影去重提案](../decisions/comedy-climax-and-projection-proposal.md)：

1. **Batch-1 并行门控（`PlanningTask::ReactiveGate`）**：当 `drama_designer.enabled && event_designer.reactive_comedy.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `ReactiveGate`，输出 `ReactiveGateVerdict { should_trigger, tone_category, hook_summary, prohibition_reason }`（纯温存、安静休息、严肃协调与平淡过渡严格静默；`hook_summary` 只客观概括现场言行反差，不拽场外设定或预先点名角色）。
2. **五级互斥 `CreativeTarget` 优先级**：当 `!strongly_coupled()` 且 `block_new_reason.is_none()` 时，每轮至多选择一个主目标：`Payoff > ComedyEscalation > Environment > 新增普通 Direction（含 FacetComedy） > ReactiveComedy`。其中 `ComedyEscalation` 在同轮安装普通方向时屏蔽 `FacetComedyDraws` 以避免双喜剧撞车；`ReactiveComedy` 仅在本轮未安装新方向（`new_direction.is_none()`）、未命中 `Environment`、`foreground` 含非玩家 NPC 且 `ReactiveGate` 放行并通过 `reactive_comedy.probability` 确定性抽签时触发（`ReactiveComedyTask` 复用同轮 Batch-1 `Interaction` 识别的 `required_actors` 与 `pending_requests` 保持接球连续性；`planning.toml` 推荐 `candidate_count = 1`，已移除机械 `cooldown_turns`），不创建 `Direction`、不占 `max_direction_actors`、不修改普通压力与冷却。
3. **`RunningGag` 立项与 `single_beat` 边界**：`ReactiveComedy`（`mode = Volley` 且携带非空 `gag_premise`）或包含至少一项 `Scale::MultiBeat` 侧面的 `FacetComedy`（`mode = Volley` 且携带非空 `gag_premise`）可立项 `status = Proposed` 的 `RunningGag`（全 `Scale::SingleBeat` 方向强制 `mode = Closing` 且 `gag_premise == None`）。`RunningGag` 独立于 `Direction` 生命周期保存，原 `Direction` 在 `T+1` 正常归档。
4. **终稿核验与两段式弹性拍数**：Batch-1 的 `Events` 依据 `event_turns` 核验 `facts.running_gag` 与 `facts.reactive_performed`；未在终稿实际演出时丢弃 `Proposed` 或 `Dropped` 既有 `Active` 实例，绝不把未演出提案带入下一拍。演出确认后 `current_beat += 1` 并追加 `beat_summary` 至 `prior_beats`；若 `closed_in_narrative == true`、`pending_resolution == true` 或 `current_beat >= hard_max_beats` 则转为 `Resolved` 归档。`PlanningTask::ComedyEscalation` 根据 `(next_beat, soft_beats, hard_max_beats, current_input)` 动态约束请求 Schema 中的 `allowed_decisions`（`Escalate` 强制 `opening.mode = Volley`，`Resolve` 强制 `opening.mode = Closing`）：第 2 拍允许 `Escalate`/`Resolve`/`Drop`（鼓励自然见顶时提前收束）；`soft_beats <= next_beat < hard_max_beats` 时空白输入确定性禁止 `Escalate`，非空输入标注 `past_soft_horizon = true` 仅在玩家主动续火且有新台阶时允许 `Escalate`；到达 `hard_max_beats` 时仅允许 `Resolve`/`Drop`。若发生强耦合、禁止新介入、优先 `Payoff` 或核心 `actors` 全部离场，活跃 `RunningGag` 自动 `Dropped` 退场。
5. **Writer 投影与否决清理**：`WriterBrief.comedy_beat` 仅向 Writer 投影只读 `{ kind, mode, setup, foil_or_ally, key_line, new_details, actors, unresolved }`（剥离 `comic_mechanism`、内部拍数账本与 `gag_premise`）；`ProposalCatalog` 新增 `reactive_comedy:<id>:turn-<n>` 与 `comedy_escalation:<gag_id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_comedy_beat` 并在首拍或 `FuturePlan` 打回时同步清理/终止 `RunningGag`。

## 外生环境多样性（Environment Diversity）

在角色内生方向之外，Drama 规划通过独立的外生环境门控、双节奏抽签与偏离度分档构思引入现实世界现场变化，详细设计、对照实验依据与边界见 [外生环境多样性提案](../decisions/environment-diversity-proposal.md)：

1. **Batch-1 并行门控（`PlanningTask::EnvironmentGate`）**：当 `drama_designer.enabled && event_designer.environment.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `EnvironmentGate`（即使 `environment_cooldown_remaining > 0` 仍并发运行，以覆盖不受冷却限制的 `Entry`），输出 `EnvironmentGateVerdict { trigger_kind, stage_context, prohibition_reason }`（区分 `Entry`、`MidScene` 与 `None`；`Entry` 允许在第 1 轮且无紧迫局部私密焦点时触发，严禁将同场所内部走动判为 `Entry`；玩家自定环境、私密温存、安静抚慰与紧耦合工序均拦截为 `None`）。
2. **双节奏抽签与偏离度分档**：当 `payoff.is_none() && escalation.is_none()` 且 `environment.enabled` 时，在 `draw_ordinary` 之前结算环境抽签：
   - `Entry` 忽略 `environment_cooldown_remaining` 且不累加/不消耗 `environment_pressure`，以 `environment-entry-v1` 按 `entry_probability` 抽取；
   - `MidScene` 受 `environment_cooldown_remaining == 0` 门控，累加 `environment_pressure += turn_pressure + minutes.min(minute_cap) / minutes_per_pressure`，以 `environment-mid-v1` 按 `(environment_pressure / probability_divisor).min(1.0)` 抽取；
   - 命中后以 `environment-tier-v1` 按 `offbeat_probability` 抽取偏离度档位 `EnvironmentTier::{Everyday, Offbeat}`，生成 `CreativeTarget::Environment` 并**跳过本轮普通角色选角 `draw_ordinary`**（不虚增也不重置普通压力与冷却，保留旧 `directions`）。
3. **Batch-2 极简双字段构思（`PlanningTask::EnvironmentDesign`）**：在 `CreativePlanning` 与 `Setups` 并发执行，返回 `0..=candidate_count` 条极简候选 `{ condition, sensory_details }`（`1..=2` 条，严格从当前场所真实属性内生，允许封闭单调场景返回 `[]`）。按 `condition.trim()` 保序去重后以 `environment-select-v1` 等权抽取 1 条存入 `CreativeState.selected_environment`（`MidScene` 选出非空候选时重置 `environment_pressure = 0.0`；返回 `[]` 时不重置压力，本轮自然退化为 `dirs=[]`）。
4. **Writer 投影、审校否决与 `T+1` 核验**：`WritingView.environment_proposal` 仅投影只读 `{ trigger_kind, condition, sensory_details, contract }`（不暴露内部 `id` 与 `departure_tier`）；`ProposalCatalog` 与 `RepetitionView::pending_opening_references()` 纳入 `environment:<id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_environment`；`T+1` Batch-1 先递减 `environment_cooldown_remaining`，再由 `Events` 依据 `event_turns` 核验 `facts.environment_performed`——核验为 `true` 时将单句 `condition` 推入 `recent_realized_environments`（滑窗 `dedup_window`）并设冷却为 `cooldown_turns`，为 `false` 时不入队且不重置冷却。旧世界存档迁至 v25，见 [持久化](../usage/storage-migrations.md#v25-外生环境多样性状态)。

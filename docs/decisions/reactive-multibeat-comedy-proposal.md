# 反应式吐槽入口与多拍连续回加码机制提案

状态：**已批准并实施**。本文档中的拟议架构、配置契约、状态迁移与验证要求已落地；其中部分契约（`ComedyOpening` 的 `mode` / `key_line` / 可选 `foil_or_ally`、`WriterBrief` 剥离 `comic_mechanism` 与 `closing_beat`、`reactive_comedy.candidate_count = 1` 以及移除 `reactive_comedy` 机械冷却 `cooldown_turns` / `reactive_cooldown_remaining`）已由 [双模态喜剧节拍与跨阶段输入投影去重提案](comedy-climax-and-projection-proposal.md)（`v26`）进一步更新。当前已实施的生产契约详见 [Drama 规划](../behavior/creative.md#facet-喜剧机会)、[配置设计与迁移](../architecture/configuration.md)、[持久化](../usage/storage-migrations.md#v26-双模态喜剧节拍与反应式冷却移除)、[正文重复修正](../behavior/repetition.md) 与 [命令行](../usage/cli.md)。

> 阅读语境：本文作为决策记录保留采用时的需求、替代方案、实验依据和验证限制；下文的“现行”“拟议”“本次”均指该决策形成时，不能将历史方案全文用作当前契约。当前行为以状态说明链接的维护文档为准。
>
> 后续替代关系见上方状态说明及 [双模态喜剧节拍](comedy-climax-and-projection-proposal.md)；下文涉及旧冷却和旧字段的设计、参数与验证要求保留为采用时语境。

---

## 1. 现行架构缺口与需演进的规则

在 [结构化喜剧包袱核、侧面喜剧资格与泛化对象解锁提案](comedy-beat-proposal.md)（v23）落地后，单拍侧面喜剧的首轮包袱结构、侧面资格过滤与泛化对象解锁已就位，但日常群像轻喜剧仍有两类核心形态无法被现行机制稳定覆盖：

1. **无新方向回合（`dirs=[]`）缺乏反应式吐槽入口（需演进规则 1）**：
   - **现行规则**：[Drama 规划](../behavior/creative.md#facet-喜剧机会) 仅在本轮普通选角新安装 `Direction` 且抽中 `facet_comedy` 时触发喜剧规划。
   - **实证缺口**：统计近期 3 个完整会话共 69 个已提交回合，**80.8%–85.0%（57/69 轮）未安装新方向（`dirs=[]`）**，且常连续 8–14 轮无新方向。当玩家在这些回合输入双关谐音、口误、甩锅辩解、荒诞提议（如“晚上锁死大门”）或现场出现鲜明反差细节（如看水族馆小章鱼联想到章鱼烧尺寸）时，规划层完全静默，只能碰运气依赖 Writer 自发接梗，既无结构化反差支点，也无法通过提案引用接受审校约束。
2. **跨轮连续回在 `T+1` 发生喜剧阶梯断层（需演进规则 2）**：
   - **现行规则**：`Direction` 在第 `T` 轮被演出后，于 `T+1` 边界由 `DirectionReview` 立即判定为 `Completed` 并移入 `ended`（以释放 `max_direction_actors` 与角色独占 `occupancy`）；后续仅由 `ActualEvent` 保存客观事项（`matter`）与具体未回应请求（`unresolved`）。同时 [正文重复修正](../behavior/repetition.md) 的 `RepetitionView` 仅投影当轮 `Direction`、独立关系取向与未提交提案，不包含跨轮连续笑点语义。
   - **实证缺口**：多拍连续回（如“晚上锁门抓门哭泣步步升级”“回转寿司要求亲手喂到空盘叠成小山”“时雨兄控警戒区层层加码”）的笑点生命力在于**每一拍顺着玩家的新反应把同一荒唐规则往更离谱但自洽的方向推高一档，并在高潮处干净落袋**。仅剩客观 `ActualEvent` 时，Writer 在 `T+1` / `T+2` 极易提前说漏底牌、原地复读上一拍句式或直接散场跑题；若强行引导跨轮围绕同一笑点加码，又缺少 `RepetitionView` 对“阶梯升级 vs 原地踏步”的显式区分。

---

## 2. 采纳依据、离线实测证据与结论边界

本提案依据基于生产请求构造与验证链路的离线受控对照实验制定，规划端与正文端统一使用 `antigravity:gemini-4-argon-low`（`reasoning_effort = "low"`, `thinking = "backend"`，含完整原生多轮历史），零人工挑拣输出：

1. **实验 1：真实 `dirs=[]` 回合的反应式入口触发准度、静默率与门控拓扑对照（8 回合 × 双拓扑）**：
   - 从真实会话抽取 8 个 `dirs=[]` 回合：4 个带自然吐槽支点的正向回合（篡改成语“猫别三日”、断句口误“感觉在猫。支持AI自动翻译”、煎吐司偏软甩锅给帮厨、纳闷时雨发双子照片引来跨国客人）与 4 个负向对照回合（厨房亲吻洗碗、认真核对订单、备货后安静喝茶休息、揉猫耳顺口吩咐端水果挞）。
   - **正向召回与成稿质量**：`4/4`（100%）精准捕捉当前输入中的喜剧支点，首轮 JSON Schema 与在场角色边界合法率 `100%`，`0` 现代职场/理工黑话，`0` 代写玩家台词；Writer 初稿均在不打断原有店务/用餐主线的前提下自然抖响包袱。
   - **负向静默克制**：纯恋爱温存、认真核对订单、安静喝茶休息 `3/4`（75%）干净返回静默（`should_trigger = false` / `candidates = []`）；唯一触发的对照项源于原句 `“*揉红豆的猫耳*椰子放到前台吧。”` 客观存在“把椰子本人摆进展示柜”的中文断句歧义，模型生成了一句不耽误端挞正事的轻度打趣（生产环境还将叠加冷却回合门控进一步限流）。
   - **两阶段门控零额外墙钟开销**：与识别阶段（Batch 1）并行的轻量 `ReactiveGate`（耗时 `7.3–11.6s`，完全掩蔽在 `Background` / `Interaction` / `Events` 同批耗时之内）与单阶段 `ReactiveComedy`（耗时 `8.3–19.1s`）在 8 个回合上的触发/静默判定 **`8/8`（100%）一致**，证明前置轻量门控可在非喜剧回合彻底省去 Creative 阶段的串行等待。
   - **可延续性判别**：模型准确将 3 个单发字面梗标为单拍收束，仅将具备多轮互动纵深的“时雨博客置顶双子特写 + 双子索要跨国招揽客人出场费”标为可进入连续回加码。
2. **实验 2：三条 `T -> T+1 -> T+2` 连续回逐拍反应式加码 A/B 对照（6 次加码规划 + 12 次正文 + 12 次重复修正评估）**：
   - 围绕三组代表性连续回（锁门抓门哭泣抗议、回转寿司喂食叠小山、时雨兄控专属补给区），对比仅靠 `ActualEvent` 的基线组与注入 `RunningGag` 逐拍调用 `ComedyEscalation` 的实验组：
     - **基线组（仅 `ActualEvent`）**：锁门线在 `T+1` 直接让巧克力说漏嘴承认是自己的爪子、`T+2` 跑题去要培根；寿司线扁平化为普通讨食；兄控线时雨在 `T+1` 直接离开厨房，连续张力断裂。
     - **实验组（`RunningGag` + `ComedyEscalation`）**：`6/6` 全部成功紧扣玩家当轮新输入完成阶梯升级与顶格收束——锁门线顺着玩家“外面什么爪子也抓不进来”升级为“二楼走廊抓哥哥房门 + 塞猫爪怨念纸条索要草莓蛋糕供品”，再顺着玩家“留门缝留灯”以“半夜钻被窝暖床 + 双份蛋糕”图穷匕见后痛快放行锁门；兄控线从“三步补给位”升级为“越界传接审批制”，最终掏出“手绘猫爪章通行证”讨夸免签收尾。
     - **重复修正 A/B**：`12/12` 次评估 `0` 误伤；受保护组明确引用 `active_running_gag` 放行阶梯推进。
   - **暴露出的硬拍数限制问题与修正**：在回转寿司线中，香草在第 2 拍刚立下 `“离合格的小山至少还差九盘，我的那座山也要一起堆”`，但因实验设定固定硬上限 `max_beats = 3`，第 3 拍在玩家仍在顺势互动时被迫跳到 `“圆顶已经成型，达到竣工标准”` 提前封顶。据此，正式设计不采用死板的固定 3 拍硬截断，而改为**“支持第 2 拍提前收束 + 第 3 拍软收束线（`soft_beats = 3`）+ 玩家主动续火可延至硬上限（`hard_max_beats = 5`）”**的两段式弹性控制。
3. **结论边界**：离线实验验证了单会话最多 1 条活跃 `RunningGag` 在 2–3 拍内的反应式加码质量、门控一致性与重复修正兼容性；4–5 拍长链路的实际触发频率与冷却参数体感仍需在上线后结合真实游玩日志观察调优。

---

## 3. 提议的具体变更

### 3.1 两阶段反应式吐槽入口（`ReactiveGate` + `ReactiveComedy`）

1. **Batch 1 并行轻量门控（`PlanningTask::ReactiveGate`）**：
   - **调度条件**：当 `drama_designer.enabled && event_designer.reactive_comedy.enabled`，且当前边界快照满足 `creative.reactive_cooldown_remaining == 0` 且不存在活跃或待核验的 `RunningGag` 时，在 `recognize_world`（Batch 1）中与 `Background`、`Persona`、`Interaction`、`Events` 并发发出 `PlanningTask::ReactiveGate` 请求。
   - **输入与输出契约**：输入包含 `scene`、`current_time`、已提交 `foreground`、`player_character`、`current_input` 及由 `[planner.input_windows].reactive_gate` 控制的近期已提交回合窗口。输出强类型 `ReactiveGateVerdict`（`#[serde(deny_unknown_fields)]`，经 `TryFrom` 校验一致性）：
     - `should_trigger: bool`
     - `tone_category: ReactiveToneCategory`（`Riffable` | `RomanticIntimacy` | `QuietComfort` | `SeriousCoordination` | `RoutineNeutral`；约束 `should_trigger == (tone_category == Riffable)`）
     - `hook_summary: Option<String>`（`should_trigger == true` 时必填非空白，简述可借题发挥的具体现场支点；为 `false` 时必为 `None`）
     - `prohibition_reason: Option<String>`（`should_trigger == false` 时必填非空白；为 `true` 时必为 `None`）
2. **`RoundDecision` 四级互斥创作优先级**：
   - 在 `advance_inner`（及延迟 `apply_draw_characterizations` 结算）中，当 `allow_event_design == true`（即 `!strongly_coupled()`）时，每轮 Creative 阶段至多选择一个主喜剧/回收目标，按以下严格优先级互斥判定：
     1. **`CreativeTarget::Payoff(hook_id)`**：存在已就绪且未被 `block_new_reason` 阻止的优先伏笔回收；
     2. **`CreativeTarget::ComedyEscalation { gag_id }`**：存在 `Active` 的 `RunningGag`，且 `block_new_reason.is_none()`、至少一名核心 `actors` 仍在本轮 `foreground` 中（此时若同轮普通选角安装了其他方向，普通方向不抽取 `FacetComedyDraws`，避免双喜剧撞车）；
     3. **`CreativeTarget::Comedy { direction_id, facet_comedy }`**：本轮新安装的 `Direction` 命中 `FacetComedyDraws`；
     4. **`CreativeTarget::ReactiveComedy { hook_summary }`**：本轮**未安装新方向**（`new_direction.is_none()`）、`block_new_reason.is_none()`、`reactive_cooldown_remaining == 0`、`foreground` 中至少有 1 名非玩家 NPC、`ReactiveGate` 返回 `should_trigger == true`，且按独立标签 `reactive-comedy-v1` 通过 `reactive_comedy.probability` 确定性抽签。
   - 反应式吐槽**不创建 `Direction`、不占用 `max_direction_actors` 名额、不修改 `pressure` 与普通 `cooldown_remaining`**。
3. **Creative 阶段生成（`PlanningTask::ReactiveComedy`）与冷却记账**：
   - `PlanningTask::ReactiveComedy` 与 `Setups` 并发运行，输出 `0..=candidate_count` 条 `ReactiveComedyCandidate`（允许返回空数组 `[]` 二次静默兜底）：
     - 包含完整 `ComedyOpening` 核心载荷（其中无方向支撑，故 `selection_actors` 固定为空数组 `[]`，`actors` 须非空、去重、全部在 `foreground` 内且至少含 1 名非玩家 NPC）；
     - 额外携带显式字段 `gag_premise: Option<String>`：仅当该包袱建立了可供后续回合往返加码的荒唐规则、对峙或分工时填写非空白一句话前提；单发冷面点评或谐音吐槽必须填 `None`。
   - 同一批候选按 `setup.trim()` 去重后以固定种子等权抽取 1 条存入 `CreativeState.selected_comedy_beat`；若返回 `[]`，不进入冷却。
   - **冷却启动时机**：仅当本轮选中的 `ReactiveComedy` 未被后置审校通过 `proposal_rejections` 打回，并在下一轮边界经 `Events` 核验已在终稿实际演出（或衍生出的 `RunningGag` 收束/结束）后，将 `reactive_cooldown_remaining` 设为配置的 `cooldown_turns`；此后每经过一轮在边界递减 `1` 直至归零。

### 3.2 与 `Direction` 解耦的 `RunningGag` 状态机与两段式弹性拍数

1. **状态模型（位于 `CreativeState`，至多 1 条活跃/待核验实例）**：
   - `RunningGag` 独立于 `Direction` 生命周期保存（原 `Direction` 在 `T+1` 正常 `Completed` 归档，不锁死选角容量与 `occupancy`）：
     - `id: String`
     - `origin: RunningGagOrigin`（`FacetComedy` | `ReactiveComedy`）
     - `premise: String`（核心荒唐规则/对峙前提）
     - `actors: Vec<String>`（核心发起与接招 NPC 集合，非空且不含玩家名）
     - `current_beat: usize`（已由终稿确认演出的拍数；立项待核验时为 `0`，首拍确认后为 `1`）
     - `prior_beats: Vec<String>`（按拍序累积、依据已提交终稿提炼的单句拍次摘要，供后续加码对齐高度）
     - `pending_resolution: bool`（标记最近一次提案是否已为收束拍）
     - `status: RunningGagStatus`（`Proposed` | `Active` | `Resolved` | `Dropped`）
     - `end_reason: Option<String>`（`Resolved` / `Dropped` 时记录具体结束原因，`Proposed` / `Active` 时为 `None`）
     - `source_turn: usize`
2. **双入口立项条件（守护 `single_beat` 不变量）**：
   - 当不存在未结束的 `RunningGag` 时，以下两类喜剧提案可在 `CreativeState` 创建 `status = Proposed` 的 `RunningGag`：
     1. **`ReactiveComedy`**：抽中的候选携带非空 `gag_premise: Some(premise)`；
     2. **`FacetComedy`（`PlanningTask::Comedy`）**：`ComedyOpening` 新增可选字段 `gag_premise: Option<String>`（对 Writer 投影时剥离）；**仅当所属 `Direction` 至少包含一项 `Scale::MultiBeat` 侧面且 `gag_premise` 非空时允许立项**。若方向内全部侧面均为 `Scale::SingleBeat`，组件校验强制要求 `gag_premise == None`，严守“`single_beat` 必须在当拍收束，不开启跨拍延续”的既有契约。
3. **终稿演出核验（`PlanningTask::Events` 的 `FactReview` 扩展）**：
   - 为杜绝“Writer 因玩家输入冲突放弃了可选喜剧提案，下一轮规划却凭空续演第 2 拍”的事实污染，当 `state.creative.running_gag` 处于 `Proposed` 或本轮刚发出过 `ComedyEscalation` 提案时，`FactReview` 依据 `event_turns` 核验 `running_gag: Option<RunningGagReview>`（无待核验项时 Schema 约束为 `null`）：
     - `performed: bool`（最新已提交终稿是否实际演出了该包袱/加码拍）
     - `beat_summary: Option<String>`（`performed == true` 时必填非空白，概括终稿实际达成的喜剧台阶；`false` 时为 `None`）
     - `closed_in_narrative: bool`（终稿内是否已由角色与玩家明确达成妥协、转移阵地或自然收尾）
     - `evidence: Vec<Citation>`（`performed == true` 时引用对应已提交轮次）
     - `reason: String`
   - **状态流转**：
     - 若 `performed == false`：若原状态为 `Proposed` 则直接移除（不留虚假历史）；若原状态为 `Active` 则转为 `Dropped` 并归档至 `ended_running_gags`。
     - 若 `performed == true`：`current_beat += 1`，将 `beat_summary` 追加至 `prior_beats`；若 `closed_in_narrative == true` 或 `pending_resolution == true` 或 `current_beat >= hard_max_beats`，转为 `Resolved` 归档（若源自 `ReactiveComedy` 则同时启动 `reactive_cooldown_remaining`），否则置为 `Active` 等待下一拍评估。
4. **两段式弹性拍数与动态 Schema 门控（`soft_beats = 3, hard_max_beats = 5`）**：
   - 设下一拍序号 `next_beat = running_gag.current_beat + 1`（`next_beat >= 2`）。在构造 `PlanningTask::ComedyEscalation` 请求时，组件按确定性规则计算本轮允许的决策集合 `allowed_decisions` 并直接写入请求 JSON Schema 的 `decision` 枚举（同时在解码边界二次校验，不单靠 Prompt 自觉）：
     - **第 2 拍至软收束线前（`2 <= next_beat < soft_beats`，默认第 2 拍）**：`allowed_decisions = [Escalate, Resolve, Drop]`。常规情况下围绕 `current_input` 阶梯升级一档（`Escalate`）；若第 2 拍本身已到达最自然的笑点顶峰、再续一轮会显得硬凑，允许直接选 `Resolve` 提前收束；若玩家明显转移话题或否定前提，选 `Drop`。
     - **软收束线至硬上限前（`soft_beats <= next_beat < hard_max_beats`，默认第 3–4 拍）**：
       - **空输入确定性截断**：若 `current_input.trim().is_empty()`（玩家仅按回车未主动喂戏），`allowed_decisions = [Resolve, Drop]`，从 Schema 层禁止 `Escalate`，确保玩家不推时连续回绝不超过 `soft_beats`（3 拍）；
       - **玩家续火延长**：若 `current_input` 非空，`allowed_decisions = [Escalate, Resolve, Drop]`，并在输入载荷中显式标记 `past_soft_horizon = true`。Prompt 明确要求：**仅当玩家本轮输入主动顺着该梗接招、喂食、抬杠或配合推进，且仍能翻出不同于 `prior_beats` 的更高一档新花样时才允许选 `Escalate`**；若玩家仅为平淡日常应答或笑点已到高潮，必须选 `Resolve` 在本拍完成顶格收束。
     - **到达硬安全上限（`next_beat == hard_max_beats`，默认第 5 拍）**：`allowed_decisions = [Resolve, Drop]`，强制在本拍打出收官包袱并交还日常节奏（`Resolve`），或遇玩家转场直接 `Drop`。
   - **环境打断自动退场**：若在 `advance_inner` 边界检测到 `strongly_coupled()`、`block_new_reason.is_some()`、优先 `payoff.is_some()` 或核心 `actors` 已全部离开 `foreground`，活跃 `RunningGag` 直接确定性转为 `Dropped` 归档，绝不跨场景或隔多轮强行翻旧账。
   - **输出结构**：`ComedyEscalationOutput` 包含 `decision: EscalationDecision`（`Escalate` | `Resolve` | `Drop`）、`opening: Option<ComedyOpening>`（`Escalate` / `Resolve` 时必填非空且 `selection_actors` 为 `[]`，`Drop` 时必为 `None`）及 `drop_reason: Option<String>`（`Drop` 时必填非空白，其余为 `None`）。

### 3.3 Writer 投影、后置审校打回与 `RepetitionView` 阶梯保护

1. **`WriterBrief` 只读投影（隔离内部计数）**：
   - 在 [src/components/planning/drama/brief.rs](../../src/components/planning/drama/brief.rs) 的 `WriterBrief` 新增可选字段 `comedy_beat: Option<ComedyBeatBrief<'a>>`，仅在当轮存在未绑定 `Direction` 的独立喜剧提案（`ReactiveComedy` 或 `ComedyEscalation`）时填充：
     - 携带 `kind`（`reactive` | `escalation`）、`closing_beat: bool`（单拍 `ReactiveComedy` 为无 `gag_premise` 时或 `ComedyEscalation` 选 `Resolve` 时为 `true`）及 `ComedyOpening` 展示字段（`setup`、`comic_mechanism`、`foil_or_ally`、`sample_line`、`new_details`、`actors`、`unresolved`）；
     - **不向 Writer 暴露** `soft_beats`、`hard_max_beats`、`current_beat` 或 `gag_premise` 账本字段。当 `closing_beat == true` 时，Writer 契约要求在当拍完成笑点收尾并自然交还现场日常，不再留下拉扯尾巴。
2. **提案目录与后置审校精确打回（`ProposalCatalog` & `proposal_rejections`）**：
   - [src/components/planning/proposals.rs](../../src/components/planning/proposals.rs) 的 `ProposalKind` 与 `ProposalContent` 新增 `ReactiveComedy`（引用格式 `reactive_comedy:<id>:turn-<n>`）与 `ComedyEscalation`（引用格式 `comedy_escalation:<gag_id>:turn-<n>`）。
   - 当 `comedy_review_enabled == true` 时，`SelectedOpening` 对 `FacetComedy`、`ReactiveComedy`、`ComedyEscalation` 统一走前置 `comedy_review` / `comedy_revision`；生产默认 `comedy_review_enabled = false` 时跳过前置串行审校，统一由初稿后的五路并行 `audits` 与 `verification` 把关。
   - 一旦任一审校通过 `proposal_rejections` 打回该引用，`DramaState::reject_proposals` 立即清空 `creative.selected_comedy_beat = None`（使同轮 `RevisionWriter` 输入移除该错误包袱并收到错误前提说明）：
     - 若被打回的是本轮新建 `Proposed` `RunningGag` 的首拍，同步清除该 `Proposed` `RunningGag` 且不触发反应式冷却；
     - 若被打回的是 `ComedyEscalation` 且 `scope` 为 `RejectionScope::FuturePlan`，同步将该 `RunningGag` 置为 `Dropped` 归档。
3. **`RepetitionView` 连续回阶梯保护**：
   - [src/components/planning/output.rs](../../src/components/planning/output.rs) 的 `RepetitionView` 新增只读字段 `#[serde(skip_serializing_if = "Option::is_none")] pub active_running_gag: Option<RunningGagRepetitionView<'a>>`（暴露 `id`、`premise`、`actors`、`next_beat`、`closing_beat` 与 `prior_beats`），并将 `ReactiveComedy` 与 `ComedyEscalation` 纳入 `pending_opening_references()`，允许 `editable_scope = revise_uncommitted_opening` 在必要时局部修剪未提交包袱的重复措辞。
   - 同步更新 [prompts/review/repetition.md](../../prompts/review/repetition.md)：明确当 `active_running_gag` 存在时，**围绕同一核心前提顺接 `current_input` 做出的阶梯加码（新增荒唐条件、提高赌注、同伴进一步当真配合）或收束顶格受保护**，不得仅因延续同一搞笑主题判为 `recent` 作用集中或 `continue_committed_event_only`；但若正文未顺接玩家新输入、仅原地复述 `prior_beats` 已用过的同一句式与笑点而无实质推进，仍可正常发出局部软调整。

### 3.4 全显式独立配置契约（`runtime v7 -> v8`、`planning v6 -> v7`）

严格遵循显式配置独立性原则，三项新增规划能力各自拥有独立配置表、独立指令列表、独立窗口与独立客户端模型绑定，**不继承 `comedy` 或其他任务配置，不在生产配置反序列化类型上使用 `Default` 或 `#[serde(default)]`**：

1. **[runtime.toml](../../runtime.toml)（升至 `version = 8`）新增独立模型绑定**：
   - `[planning.reactive_gate]`：`backend = "antigravity"`, `model = "gemini-4-argon-low"`, `reasoning_effort = "low"`, `thinking = "backend"`
   - `[planning.reactive_comedy]`：`backend = "antigravity"`, `model = "gemini-4-argon-low"`, `reasoning_effort = "low"`, `thinking = "backend"`
   - `[planning.comedy_escalation]`：`backend = "antigravity"`, `model = "gemini-4-argon-low"`, `reasoning_effort = "low"`, `thinking = "backend"`
   - 禁用装配规则：当 `drama_designer.enabled = false` 或 `reactive_comedy.enabled = false` 时，不装配 `reactive_gate` 与 `reactive_comedy` 客户端；当 `drama_designer.enabled = false` 或 `comedy_escalation.enabled = false` 时，不装配 `comedy_escalation` 客户端；配置文件中的完整字段与静态校验在禁用态仍保留。
2. **[planning.toml](../../planning.toml)（升至 `version = 7`）新增显式配置**：
   - `[planner.instructions_files]` 新增 `reactive_gate = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/reactive-gate.md"]`。
   - `[planner.input_windows]` 新增 `reactive_gate = 4`。
   - `[drama_designer.event_designer.reactive_comedy]`（独立结构体 `ReactiveComedyConfig`，`#[serde(deny_unknown_fields)]`）：
     - `enabled = true`
     - `cooldown_turns = 2`（非负整数）
     - `probability = 1.0`（有限浮点数，范围 `[0.0, 1.0]`）
     - `candidate_count = 3`（校验 `>= 1`）
     - `recent_events = 8`
     - `history_window = 8`
     - `timeout_seconds = 180`（校验 `>= 1`）
     - `instructions_files = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/reactive-comedy.md"]`
   - `[drama_designer.event_designer.comedy_escalation]`（独立结构体 `ComedyEscalationConfig`，`#[serde(deny_unknown_fields)]`）：
     - `enabled = true`
     - `soft_beats = 3`（校验 `>= 2`）
     - `hard_max_beats = 5`（校验 `>= soft_beats`）
     - `recent_events = 8`
     - `history_window = 8`
     - `timeout_seconds = 180`（校验 `>= 1`）
     - `instructions_files = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/comedy-escalation.md"]`

### 3.5 存档版本迁移（`v23 -> v24`）与 CLI 可观察性

1. **持久化状态迁移（`PlanningState` `v23 -> v24`）**：
   - [src/components/planning/persistence.rs](../../src/components/planning/persistence.rs) 与 [src/components/planning/state/migrate.rs](../../src/components/planning/state/migrate.rs) 将 `PlanningState::VERSION` 升至 **24**，保留 `v16..=v23 -> v24` 的读取边界链式迁移（`v15` 及更早继续拒绝）：
     - `v23 -> v24` 为 `drama.creative` 显式补齐初始空状态：`reactive_cooldown_remaining = 0`、`selected_comedy_beat = null`、`running_gag = null`、`ended_running_gags = []`，完整保留既有方向、实际事件、伏笔、角色化与提案拒绝记录；
     - 当前 `v24` 反序列化严格校验字段完整性（`selected_comedy_beat`、`running_gag` 内部枚举与字段一致性通过 `TryFrom` 校验，拒绝残缺或矛盾快照），不原地改写 SQLite 历史提交行。
2. **全链路可观察性与 CLI `:debug` 支持**：
   - **Attempt 阶段追踪**：`reactive_gate`、`reactive_comedy`、`comedy_escalation` 的每次模型调用均记录完整 `GenerationStage`（动态 `request.input`、含缓存读写的 `Usage` 与 `ModelMetrics`）；反应式门控结果、抽签随机值、冷却剩余轮数与连续回拍数边界判定均写入结构化诊断，并在 `:debug attempt` 中可读渲染。
   - **`:debug config`**：展示 `reactive_gate`、`reactive_comedy`、`comedy_escalation` 的 `backend:model` 绑定与输入窗口，以及 `reactive_comedy`（启用、冷却轮数、概率、候选数）和 `comedy_escalation`（启用、`soft_beats`、`hard_max_beats`）参数，不泄露任何凭据。
   - **`:debug drama`**：中文摘要新增反应式吐槽冷却剩余轮数、当轮待展开的独立喜剧包袱摘要（区分反应式吐槽与连续回加码/收束拍）、当前活跃/待核验 `RunningGag`（起源、前提、参与人物、已演拍数、软硬上限、历拍摘要）及近期已结束 `RunningGag`（已收束 / 已放弃及原因），同时支持 `json` 原始视图。

---

## 4. 不采用的替代方案

1. **不采用固定硬上限 `max_beats = 3` 一刀切截断**：离线实验证实，当玩家主动配合长线玩笑（如回转寿司逐盘投喂或电车多站互动）时，固定第 3 拍强制完结会造成刚铺开规矩就仓促竣工的断裂感；反过来，若玩家仅按回车空输入，超过 3 拍又会拖戏。采用“`soft_beats = 3`（空输入确定性封顶 + 常规默认收束）+ 玩家主动续火可延至 `hard_max_beats = 5` + 支持第 2 拍提前收束”同时兼顾了短梗利落度与长梗互动上限。
2. **不延长 `Direction` 的 `Pending` 生命周期来承载连续回**：阻止 `Direction` 在 `T+1` 归档会持续锁死 `max_direction_actors` 与角色独占 `occupancy`，阻碍其他角色正常侧面与关系取向演进，并混淆“侧面方向已演出交接”与“喜剧包袱继续加码”两项正交职责。
3. **不在未核验上一轮终稿的情况下直接推进 `RunningGag` 拍数**：Writer 在面对玩家突发严肃输入时有权放弃可选喜剧提案；由 Batch 1 的 `Events` 依据 `event_turns` 核验终稿实际演出并提取已发生 `beat_summary`，才能保证跨轮加码严格锚定已提交事实。
4. **不让 `Interaction` 顺带兼任反应式喜剧识别，也不省去 `ReactiveGate` 直接在每轮 `dirs=[]` 调 Creative**：前者污染 `Interaction` 的客观事实识别职责边界；后者会在约 80% 的无新方向日常/温存回合平白增加一次串行 Creative 调用延迟，而并行于 Batch 1 的独立 `ReactiveGate` 在零额外墙钟耗时下达到了 `8/8` 一致的门控结果。

---

## 5. 受影响范围与验证计划

| 模块 / 范围 | 具体修改内容 |
| --- | --- |
| 配置契约与启动装配 | `runtime.toml`（v8）与 `planning.toml`（v7）；[src/config/](../../src/config)、[src/components/planning/config/](../../src/components/planning/config) 与 [src/orchestrator/clients.rs](../../src/orchestrator/clients.rs) 新增 `PlanningTask::{ReactiveGate, ReactiveComedy, ComedyEscalation}` 的独立配置校验与按需客户端装配。 |
| 识别、选角优先级与 `RunningGag` 状态机 | [src/components/planning/recognition.rs](../../src/components/planning/recognition.rs) 与 [src/orchestrator/planning.rs](../../src/orchestrator/planning.rs) 并发调度 `ReactiveGate`；[events.rs](../../src/components/planning/drama/events.rs) 新增 `RunningGag`、`SelectedComedyBeat` 及 `FactReview.running_gag` 核验流转；[advance.rs](../../src/components/planning/drama/advance.rs) 实施四级互斥 `CreativeTarget` 优先级与环境退场规则。 |
| Creative 规划与动态 Schema | [creative.rs](../../src/components/planning/creative.rs) 与 [designer.rs](../../src/components/planning/designer.rs) 实现 `ReactiveComedy` 候选去重抽样、`FacetComedy` 多拍立项约束（禁止纯 `SingleBeat` 立项），以及 `ComedyEscalation` 基于 `(next_beat, soft_beats, hard_max_beats, current_input)` 的动态 `allowed_decisions` Schema 约束。 |
| Writer 投影、提案打回与重复修正 | [brief.rs](../../src/components/planning/drama/brief.rs) 投影只读 `comedy_beat`；[proposals.rs](../../src/components/planning/proposals.rs) 支持 `ReactiveComedy` / `ComedyEscalation` 引用与打回清理；[output.rs](../../src/components/planning/output.rs) 与 [repetition.rs](../../src/components/review/repetition.rs) 投影 `active_running_gag`。 |
| 存档迁移、CLI、Prompt 与维护文档 | [persistence.rs](../../src/components/planning/persistence.rs) 与 [state/migrate.rs](../../src/components/planning/state/migrate.rs) 升级 `v23 -> v24`；更新 `:debug config`、`:debug drama`、`:debug attempt`；新增 `prompts/planning/{reactive-gate,reactive-comedy,comedy-escalation}.md` 并同步 `events.md`、`comedy.md`、两份 Writer Prompt 与 `repetition-instructions.md`；同步更新 `tools/`、`tests/` 及 [drama-designer.md](../behavior/planning-and-casting.md)、[configuration.md](../architecture/configuration.md)、[persistence.md](../architecture/persistence.md)、[repetition.md](../behavior/repetition.md)、[cli.md](../usage/cli.md)、[runtime-architecture.md](../architecture/runtime-architecture.md)。 |

### 验证要求

1. **配置与版本边界测试**：`runtime v8` / `planning v7` 完整解析校验；任一新增字段缺失、未知字段、`soft_beats < 2`、`hard_max_beats < soft_beats` 或旧版 v7/v6 配置文件均在启动副作用前明确拒绝；禁用开关关闭时不要求对应后端凭据且不装配客户端。
2. **门控优先级与 `SingleBeat` 边界单测**：
   - 验证 `Payoff > ComedyEscalation > FacetComedy > ReactiveComedy` 互斥优先级；有新方向、强活动耦合、`block_new_reason` 或冷却未归零时绝不触发 `ReactiveComedy`；
   - 验证纯 `Scale::SingleBeat` 方向携带非空 `gag_premise` 时被组件确定性拒绝，仅含 `Scale::MultiBeat` 的方向或 `ReactiveComedy` 可建立 `Proposed` `RunningGag`。
3. **两段式弹性拍数与终稿核验单测/集成测试**：
   - 验证 `Events` 返回 `performed = false` 时 `Proposed` `RunningGag` 被丢弃、`Active` `RunningGag` 转为 `Dropped`，不把未演出提案带入下一拍；
   - 验证第 2 拍支持 `Escalate` 与提前 `Resolve`；第 3–4 拍当 `current_input` 为空白时动态 Schema 禁止 `Escalate`（仅允许 `Resolve` / `Drop`），非空输入允许玩家续火 `Escalate`；第 5 拍（`hard_max_beats`）动态 Schema 强制仅允许 `Resolve` / `Drop`；角色离场或强耦合时自动 `Dropped`。
4. **后置打回、`RepetitionView` 与 `v24` 迁移回归**：
   - 验证 `audits` / `verification` 打回 `reactive_comedy:*` 或 `comedy_escalation:*` 时清空当轮 `comedy_beat`、不误扣冷却，且 `FuturePlan` 打回终止 `RunningGag`；
   - 验证 `RepetitionView` 正确暴露 `active_running_gag` 与 `pending_opening_references()`；
   - 验证 `v16..=v23 -> v24` 快照链式迁移无损保留既有状态并拒绝残缺 `v24` 文档；
   - 全工作区 `cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo run -p nekos-tools --bin evidence -- check` 零错误零警告通过。

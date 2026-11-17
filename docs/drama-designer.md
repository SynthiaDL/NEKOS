# Drama 识别、选角与创作

当前实现使用 v23 世界状态（v16–v22 在读取边界迁移），领域规则位于 Planning 内部的 [drama/](../src/components/planning/drama/)，规划部件在 [components/planning/](../src/components/planning/)，编排在 [orchestrator/planning.rs](../src/orchestrator/planning.rs)。模型配置入口为 [runtime.toml](../runtime.toml)，领域与 prompt 配置为 [planning.toml](../planning.toml)。

## 识别与规划

背景规划负责稀疏的后台活动终点；人物、互动、事件与 coupling 分为显式任务。识别依据已提交上下文，玩家本轮尚未提交的输入不能充当已发生事件的证据。部件校验结果后才组装临时规划，后续失败不会推进世界。

规划窗口由 `PlanningConfig.input_windows` 按任务独立拥有，文件中位于 `[planner.input_windows]`。Background 可仅使用规划配置与显式禁用的 Drama 运行；禁用 Drama 时不加载其目录及创作 prompt。`WorldPlanningSession` 接收规划配置和可选的已校验 Drama 配置，背景更新仍与启用的识别结果原子接受。

Persona、Characterizations 的输入只包含已提交回合；首轮同样不包含 `current_input`，Characterization 开关不会改变其他任务的输入。Interaction、Events 及 Background 可读取本轮输入作为意图或创作约束，不能将其当作已发生证据。

规划结果以 `WorldInputs` 暴露结构化背景与可选计时契约；Writer 和连续性审校分别拥有其请求文字的渲染。

任务由 `PlanningTask` 直接选择其独立配置的客户端。Background、Persona、Interaction、Events、Characterizations、Coupling 及各项 creative 分别绑定，不存在 Persona→Assessment→Planner 回退。

`DramaConfig<ConfigChecked>` 固定已校验配置与人物名册；单项识别接受后，聚合在私有 `PreparedAdvance` 中固定世界快照和 `DramaAdvanceContext`，消费式推进保留已校验的必需角色及方向提案 review。生产和算法测试复用同一接受入口。状态转换规则见 [运行时架构](runtime-architecture.md#已验证状态的传递)。校验、选角、生命周期、调度、brief 和 trace 分开实现；trace 和 brief 有类型。不能从 trace JSON 反推运行时决策。

## 方向与事实

方向是尚待 Writer 演出的创作提案，不是已发生事实。实际事件依据已提交终稿识别；方向没有演出不能直接记为人物已经做过。方向实际演出后转入历史记账，不再作为持续强调，不等待目标满足或全部对象参与。逐项 realized 仍按实际参与核对，不把请求当作对象已配合；未落实项与来源证据保留。single_beat 沿用一次性强调到期规则，退出标为 superseded，不冒充实际落实；multi_beat 未演出提案继续待处理或按真实原因中止。一个 NPC 至多属于一个尚待处理的 live direction，包括作为必要 counterpart 的占位；方向人数受配置上限约束。

当前方向反馈仅接受 pending、completed、interrupted；actual event 使用自身的 open（active/paused/waiting）与 closed（completed/interrupted/invalidated）状态。方向 evidence 的 turn 表示实际已演出的侧面依据，realized 独立说明指定对象及 required 条件是否满足。已演出但对象未参与可记录 realized=false 并交接归档，不以完成提案伪造对象配合；无实际表现依据的 completed 拒绝。历史方向状态仅在存档中保留，模型输出不走历史兼容映射。

在场、是否可转换活动或离场、具体玩家互动和现有义务共同决定合法选角。方向和活跃 facet 不再产生整个人物硬保护；目录不含 planner_interruptible，运行态不维护 protected_actors。Persona 的 active_facets 仅保留当前驱动侧面的事实诊断，不参与选角保护或表现计数；实际表现计数仍消费 appearances。事实连续性及本轮 required_actors 仍由当前互动契约保障。方向占用的释放在临时推进中准备，只有终稿提交才生效。

`max_direction_actors` 是 live directions 中作为 selection actor 的不同 NPC 的容量。普通选角按已有占用计算剩余名额并限制本次人数。已有占用达到或超过配置容量时停止新增，不追溯删除已提交方向。必要 counterpart 仍按独占成员规则处理，不单独消耗 selection actor 名额。

识别接受后的 `Eligibility` 保持原始事实；内部 `Candidate` 将“能够主动行动”、最终现场成员事实与“允许发起”“允许被接近”分开。活动许可和场景限制仅收窄候选视图，不修改识别结果。普通选角通过基础视图和过滤操作保持活动与场景约束；不可主动行动但在场的人物仍可被接近。历史统计、权重与 realization 消费候选视图。临时视图不存档，trace 在边界显式投影为既有 `Eligibility` 格式。

生命周期模块统一提供容量预算和分配准备。普通选角按预算限制人数；成员安装统一释放旧占用并记录替换与来源。准备结果私有并绑定所属状态，安装只消费准备结果。替换不预先回收名额。两种 scale 的方向均直接安装，普通开端由 Writer 自行设计；不再保留 pending allocation。喜剧引子仅附加到对应已安装方向，身份不匹配时拒绝；空候选不取消方向或回退记账。

Facet 的 `impact`、realization profile、规模及 counterpart 关系决定可选结构。普通选角先选择合法规模（`scale-{actor}`）和 profile（`relation-{actor}`），结合 `stays_in` 与 `approachable()` 得到合法命名对象集合 `T`（可选 `!profile.required` 额外包含 `Solo`）及权重表 `W`，不提前用单个人的结果推断他人配对；当启用 Characterization 且 `T` 内存在活跃目录候选时，暂存待落定抽签并在收到适用性判定后再定最终对象与角色化、一次性安装方向，否则当场抽样对象并安装。

基础对象权重对非独立核心对象采用“搭档姐妹 25% + 玩家 25%”策略：对拥有搭档姐妹（`巧克力↔香草`、`红豆↔椰子`、`枫↔桂`；`草莓`、`水无月时雨` 无搭档姐妹）的角色与非本人玩家主角（`!player.is_empty() && actor != player`），在合法命名对象列表 `T`（长度 `named`）中若在场核心对象数为 `k ∈ {0, 1, 2}` 且存在其他对象（`others = named - k > 0`），当 `named <= 4`、`k == 0` 或 `others == 0` 时全列表等权（使 `named = 3` 时旁人不反超核心对象且在 `named = 4` 平滑衔接 25%）；当 `named >= 5` 且 `k >= 1` 时，每个在场核心对象精确占命名总权重的 25%（权重 `others * named`，双核心各 25%、其余平分 50%；单核心占 25%、其余平分 75%，每项 `(4 - k) * named`），可选 `Solo` 权为 `4 * others` 以严格保持 `1 / (named + 1)`，最后乘以 `busy_weights` 忙碌折算。没有在大型场景继续给予单名姐妹 50% 权重，以免挤占其他角色及玩家对象的出场比例。权重属于演出采样策略，不代表原作发生频率；具体 profile、概率与时间桶以 [drama-facets.json](../prompts/drama-facets.json) 与 [planning.toml](../planning.toml) 为准。

内部 `Realization` 保留独立的规模轴，对象关系由 `Relationship::{Solo, Optional, Required}` 表达，有对象的变体同时携带 relation 与 `Counterpart::{Npc, Player}`；required、counterpart 及 player-dependent 视图从变体导出。活动和场合独立识别具体事项、参与者与合理时长，通过上一已提交轮次的显式 index 延续计时，不再按人物组合推定同一活动。识别约束维护在 [互动识别指令](../prompts/planning/interaction.md)。

活动时间表通过 `ActivityTimeConfig::new` 或反序列化入口校验，字段不开放直接修改；完整时间桶、范围与单调性在构造时建立，调度过程使用已验证的值。序列化字段与配置格式保持不变。

## 普通抽签压力与正文降重

只有实际进入普通抽签才累加基础回合压力与剧情时间压力：`turn_pressure + min(minutes, minute_cap) / minutes_per_pressure`；概率为 `min(累计压力 / probability_divisor, 1)`。冷却、禁止、容量及 payoff 优先级挡住时不加压、不补发跳过轮次的压力。成功安装普通方向后按既有规则重置压力和冷却。

已移除 Planner Metrics 人物重复识别及其加压机制。实际记录中，Metrics 将人物持续享受新食物判为作用单一，而正文审校（Review）可以合理保留首次体验；全局加压随后可能给其他人物安排 opening，无法定向解决原人物的重复，反而使事件更密集。没有选择继续收紧 Metrics 或增加去重反馈同步，因为这会保留两套重叠判断及间接调度反馈。现在只保留正文实际 facet 出现次数降权，以及初稿后的 [正文重复修正](repetition.md)。不引入 opening 固定间隔，不改变独立关系调度、方向容量、活动许可、随机种子或原子提交边界；仍可能连续抽中 opening，不保证无重复。

移除范围包括模型任务、独立配置、prompt、结果契约、证据水位和诊断字段。旧存档混合压力在 v20 加载迁移时一次清零，详见 [持久化](persistence.md)。验证覆盖请求列表、配置拒绝旧字段、基础/时间压力、失败重放、旧状态迁移及保留的 facet 降权；实际质量和延迟效果须在后续运行观察。

正文重复修正保护有效选中方向，允许调整重复演法及未提交 opening 细节，不重抽、不取消方向、不回溯已提交事件。其 SOFT 返修权限保持不变。

人物抽签使用等权，不再使用被选择次数或重复人物加倍。侧面权重仅保留正文实际出现次数反馈：`max(1, 1000 / (1 + 出现次数 × appearance_penalty))`，窗口由 `appearance_window` 独立配置；同轮同人物同侧面最多计一次。选中但未写出的侧面不计，不保留内部选择历史惩罚或未选中补偿。对象关系、忙碌程度、合法性及目录中的非降重权重仍由各自规则负责。

## 活动事实与普通选角

Interaction 只识别实际进行中的具体直接互动、场合、合理持续时长、NPC 未回应请求及本轮必须回应的人物，不再分类独处、双人、群体或旁观评论，不维护组合重复计数。拓扑改组、人物省略及旁观者配对调度已经删除。

`activities` 保留旧直接互动的占用范围，至少两名人物实际相互参与；共同用餐、共同参观或各自喝茶等一般处境只记录为 `scenes`，不把场合参与者复制成共同互动。只有具体互动包含玩家时，才适用原有的玩家活动保护；场合包含玩家本身不阻止普通选角发起新表现。直接喂食、依偎或共同协作仍按原有活动规则处理。此语义由互动识别指令明确要求，接受操作验证至少两名不同参与者；不扫描事项文字猜测是否为早餐，也不新增审美或玩家意图分类。早期 v17 存档中的单人活动不再进入直接互动占用计算。

请求与受邀活动分开：仅提出牵手、拥抱等邀请不建立该项双方活动，不启动其时间保护；实际开始后才记录。请求时已发生的其他持续互动可单独记录，普通短暂动作不自动建立跨轮活动。真实意愿与请求依附实际事件保存，不从 opening 或性格推导隐藏目标；未表达意愿不产生对象回应义务。实际活动已开始但有附加请求尚未回应时，不把整项活动写成尚未开始，也不将后来的不同请求无限追加进同一旧事件。

具体活动转换使用对数均匀基准曲线 F(t)，按独立速度 r 得到 G(t)=1-(1-F(t))^r，再按两次推进时间计算条件释放概率。普通活动与包含玩家的活动分别显式配置 ordinary_activity_release_rate、player_activity_release_rate；玩家活动不再保护到最长时长。最小时间前不释放，区间内按概率释放，到最大时间完全释放；速度不改变原时间区间。被接近权重也使用对应 G(t)，保留 approach_floor_permille 下限。场合计时和离场抽签使用原基准曲线，不继承具体活动速度。多个活动仍取最约束值；许可只表示可以调度，不宣告实际活动结束，不新增冲突预测。

活动和场合分别通过上一提交边界的 `continues` index 延续。参与者相同但事情变化会建立新计时；明确延续必须至少保留一名参与者，引用不能跨过缺失轮次，也不能一项旧活动重复分裂成多个延续。接受操作原子校验引用、参与者和有序时长；活动起点仅由程序携带。首次估计沿用，之后正文明说的整个活动时长才更新估计。起点时间仍沿用已提交回合的开始边界；不重建同轮内部旅行、到达与活动开始的精确时刻，因此时间粒度仍有限制。

普通选角保留原有活动转移、离场概率、忙碌对象权重和强耦合限制。`required_actors` 是本轮必须回应的事实；原先只用于拓扑的排除策略已删除，不新增普通选角过滤策略。未回应 NPC 请求仍按当前活动伙伴关系限制自主转向。旧存档的已展开方向转为历史来源记账；未展开提案保留人物和来源；旧普通 opening 在 v22 迁移时移除。活动重核及迁移见 [持久化](persistence.md)。

## 抽签身份

本地抽签使用 `drama-draw-v2` 种子：显式 `sampling_seed` 或分支根、上一提交回合 ID，以及本轮输入。普通选角与角色化保留使用 `root:parent`（首轮为 `root:initial`）作为未覆盖的根材料，creative 保留使用 root；二者均继续加入上一提交回合 ID 和本轮输入，各自标签与候选顺序不合并。候选和权重由所属业务规则提供。种子不再取自模型请求的渲染结果，也不序列化 prompt、配置说明或诊断 trace。修改这些文字、增加诊断字段不会重新定义同一边界的随机流。

这是种子耦合修复，不保证与旧种子算法选中完全相同的候选。已提交的世界、选角和正文不会重抽；新执行仍按原有提交与准备缓存边界运行。不新增调用、重试或付费实验，也不据此声称生成质量改善。

## Characterization

角色化是普通选角与方向安装之间（或无候选时的快速路径之外）的 actor-local 表现层，默认目录为 [drama-characterizations.json](../prompts/drama-characterizations.json)。该设计将旧“先盲抽单个 `counterpart` 再匹配候选”改为“先定 `(actor, facet, 合法对象集 T)`、再一次性评估适用的活跃候选、最后结算对象并安装方向”，原因是在多角色场景中先盲抽对象会使大量有候选的 `(actor, facet)` 在进入前提识别前因对象错配而被跳过。

普通抽签抽出 `slots` 并算得各 slot 的合法命名对象集 `T`（严格过滤 `stays_in` 与 `approachable()`，不把禁止离场的场外玩家放入 `T`）与权重表 `W` 后按两条路径处理：
- **快速路径**：若 `characterizations` 关闭，或全部 slot 在各自 `(actor, facet, T)` 内没有任何 `weight > 0` 的目录候选，不发起模型调用，直接按 `counterpart-{actor}` 在 `(T [+ None], W)` 上抽取对象并同步执行 `install()`（开启开关时 `last_trace["characterizations"]` 记为空数组）。
- **延迟结算路径**：若 `characterizations` 开启且至少一个 slot 在 `(actor, facet, T)` 内存在 `weight > 0` 的目录候选，本轮在 `DramaState` 内存保留单轮待落定抽签（`#[serde(skip)]`，不进入 `PlanningState` v23 持久化，提交前必结清），暂不安装方向、不释放旧 `holder` 或 `required_counterpart`、也不重置压力和冷却。既有延迟 `PlanningTask::Characterizations` 一次性按目录顺序收窄所有待定 slot 在各自 `(actor, facet, T)` 内的唯一活跃候选（不新增额外模型调用，也不修改首批并行识别任务的输入），选角前只捕获证据快照与请求元数据。

`apply_draw_characterizations` 收到通过抽选边界校验的 `verdicts` 后逐 slot 结算，并依据各 slot 内命中 `verdicts` 的候选子集 `A(s)`（按 `id` 排序）分流：
- 若 `A(s)` 为空：直接用 `counterpart-{actor}` 在完整 `(T [+ None], W)` 上抽取对象且不附带角色化，消耗的随机流与最终方向和关闭 `characterizations` 时完全一致。
- 若 `A(s)` 非空：按独立标签 `characterization-prefer-{actor}-{facet_id}` 抽取 `[0, 1)` 随机值，与 `[drama_designer]` 显式配置的 `characterization_preference_probability`（有限浮点数，范围 `[0, 1]`，推荐值见 [planning.toml](../planning.toml)）比较。命中（`< p`）时在有适用候选的对象子集 `T_app ⊆ T` 内保持 `W` 相对权重、通过 `counterpart-applicable-{actor}` 抽取对象；未命中（`>= p`）时回退到完整 `(T [+ None], W)` 通过 `counterpart-{actor}` 正常抽取对象，但若正常抽取仍落入 `T_app`，依然保留附带对应角色化。只要最终抽中的 `counterpart` 属于 `T_app`，便使用 `characterization-{actor}-{facet_id}` 按候选 `weight` 抽取并附带角色化。

全部 slot 结算后一次性执行 `prepare_allocation(...).install()`，仅释放最终真实占用的旧 `required_counterpart` 与 `holder`，重置压力与冷却，并同步更新 `last_trace` 与喜剧创作目标。待落定抽签未结清前调用 `finalize_relationship_characterization`、`CreativePlanning::new`、`apply_creative_state`、`into_plan`、`advance` 或方向安装/喜剧附着入口均返回显式错误。没有采用在 `A(s)` 非空时 100% 强制锁定 `T_app`，以免通用侧面下被特定同场角色永久垄断而排挤其余家人或 `Solo`；没有采用先安装临时对象再事后换人，因为提前释放旧 `required_counterpart` 会破坏旧存活方向的独占成员保护；也没有为所有无候选侧面强行补齐候选。

判断只决定当前提供的候选是否适用；返回唯一且已提供的 ID（空列表合法，缺失字段或未知/重复 ID 进入有界协议纠错）。回应类候选须有已建立触发，主动类须有合适材料，不能把尚未提交的玩家输入当作触发，后台本轮新到场人物也要在后续已提交边界才获得该候选资格。候选前提约束现场事实、可感知的实际由头和相容条件；候选正文提供本次可采用的主观取向，不要求 actor 已经表现同一兴趣、欣赏、快乐或相伴愿望。共同活动与单向可感知的具体言行、模样都可以提供由头，仅同场或既知关系亲密不够。真实邀请、已经完成的帮助、知识状态、分歧等事实条件仍须独立成立；不能靠角色化结果倒推历史。对象不必回应或接受，单向欣赏也不要求对象清醒；已有明确相反意图及玩家决定权仍受保护。具体判定与候选前提分别维护在 [角色化 prompt](../prompts/planning/characterizations.md) 和候选目录中，兼容性同时服务于下节独立调度入口。当前已采纳候选的原作解释与摘录见 [来源证据](reference/characterization-evidence.json)；来源支持动机解释，不证明默认权重或单次生成质量，生产措辞只在 prompt 目录中维护。

## 独立关系取向

除选角后的角色化外，Planning 提供独立关系取向入口。它服务于“人物当前能感知对方的具体言行或模样，但正文长期没有展现某段关系动机”的情况，不要求先抽中人物或 facet。共同活动和单向可感知刺激都能提供机会；仅同场、亲属身份、已经结束的活动或未来约定不足以构成由头。对象不必清醒或回应，取向不能预定唤醒、配合或玩家行动。候选仍须满足实际邀请、帮助、知识、物件等前提。

该功能的 prompt、模型、窗口和策略配置独立声明，见 [配置设计](configuration.md)。显式有向动机组将 actor、counterpart、正文实现定义与候选 ID 绑定，生产组目录见 [relationship-groups.json](../prompts/relationship-groups.json)；不同措辞的同类候选共用累计值，不按文案数量增加机会。识别任务在首批并行运行：机会只依据近期已提交边界；当前玩家输入仅用于判定本轮是否明确禁止独立关系取向，不能充当已发生刺激或感情证据，也不把“不要换活动”自动扩大成禁止活动内的关系表达。该能力持有自己的明确禁止结果，不借用普通 Drama 对新方向的禁止判断。正文实现检查尚未消费的已提交正文，包括 Writer 自然表现、动作和旁白，不限被抽中的人物或候选。每轮正文须返回已检查结果，即使没有任何组实现也要明确为空，旧证据不能反复清零。

设组的未实际实现合法机会数为 m，其触发概率为 `min(base_probability + missed_probability_step × m, 1)`；推荐取值见 [planning.toml](../planning.toml)（默认 `base_probability = 0.0` 消除刚实现后 `m = 0` 时的即时重抽，配以平缓累计步长 `0.02`），无额外概率上限、无冷却，累计计数本身不截断。先消费新正文实现证据清零，再按增加前的 m 计算概率；所有本轮合法且允许调度的组各累计一次，包括未被选中或已抽中但尚未写入正文的组。没有合法候选、最终现场不允许、玩家明确禁止或本轮普通角色化已安排同组时不累计。同批后台若将时间推进到已提交边界之后，旧正文刺激不能直接证明跳时后的机会仍成立，本轮保守不抽取、不累计；真实已提交正文的实现证据仍消费，待新正文提交后恢复识别，不增加串行模型迭代。自然写出同类动机也清零，不以调度成功冒充正文实现。

普通选角与其角色化先完成。独立入口排除本轮普通角色化已经安排的组，随后在剩余合法组间等权选择一组，按该组概率判定是否触发，再按候选原权重选择取向。每轮最多一个独立取向；候选多的组不因此更容易被选中，候选也不叠加另一层未选中加权。随机流有独立标签，不消耗普通选角或旧角色化的随机流。旧 active 方向不自动永久封锁该组。

香草对巧克力的一般相伴与恋爱亲昵分别由 `vanilla_chocola_closeness`、`vanilla_chocola_affection` 累计。主动亲昵与回应亲昵候选移入后者，其余七项仍属前者；具体成员及实现条件以关系组目录为准。拆分避免普通共同兴趣、欣赏或相伴清掉恋爱亲昵的累计机会，与巧克力已有的分享／亲昵分组对应。不采用仅提高主动亲昵候选权重的办法，因为它无法避免整组被一般相伴清零；不细分主动与回应计数，也不要求轮流发起或固定亲吻频率。普通 `vanilla_3` facet、候选正文和权重保持不变。已有存档沿用原组状态，新增组按现有按需建组规则从零累计，不从旧组复制计数或回溯重算历史。目录加载、成员唯一性和既有独立累计逻辑可离线验证；生成中主动性的改善尚待实测。

独立选择不创建 Drama Direction、不占方向容量、不重抽人物或侧面，只向 Writer 和审校提供当前轮的一次性 actor 取向，不是已经发生的事实。正文未演出时继续累计，下一轮不会无条件沿用旧选择；不得要求换人、换活动或对方配合。识别接受、累计及选择都在 Planning 临时状态中完成，与最终正文一起原子提交；失败、取消、重试和提交冲突不单独推进计数，分支继承其可见边界状态。持久迁移见 [存档说明](persistence.md)。

## Creative 与提交

实际事件与伏笔进入 `Invalidated` 或任何状态变更必须提供当前分支已提交证据；缺失或越界证据会被拒绝，原临时状态保持不变。实际事件的三种关闭状态正交区分：`completed` 表示具体事项兑现或自洽互动自然收束，`interrupted` 表示被明确拒绝、冲突或外部打断中途截断，`invalidated` 表示已提交事实（时间推移、阶段转换或场景分离）使原前提或机会窗口自然消解/过期。任何已关闭事件（`!status.is_open()`）在新建或更新时均须保持 `player_dependency = None`，且不可重开或改写。

Creative 包含 facet 喜剧引子、为新关闭实际事件生成的 setups、已有 hook 的 payoff。Setups 和 comedy/payoff 可基于同一设计前状态并发，但新 hooks 不能在同批立即被选择 payoff。强活动耦合可限制本轮 facet 池并推迟 creative，已有事实仍保留。

Setups 的 `task` 是已结束且尚未尝试生成伏笔的 `Completed | Interrupted` 事件清单（`EventStatus::allows_setup_generation()`，不含 `Invalidated` 事件），与用于创作参考的 `recent_events` 窗口无关。每个 task 事件必须恰好返回一项，无适合伏笔时显式给空 candidates；不允许遗漏旧的长期事件，也不为活跃事件临时新增条目。请求 schema 按该批次约束事件 ID 枚举、条目数量和每项候选上限；语义校验仍检查事件 ID 唯一且完整。覆盖错误分别列出 expected、missing、unexpected、duplicates；候选超限单独报告事件与数量，供既有协议纠错预算使用。该校验在任何伏笔或尝试标记写入前完成，不自动补齐漏项或吞掉多余条目，不增加模型调用预算。生产请求和独立 designer 工具共用 Planning 拥有的 schema 生成函数。

推进操作一次产出 `RoundDecision`。先应用方向提案 review，再更新活动许可；优先选择非强耦合且未禁止的 ready payoff，然后处理冷却递减、禁止、容量和普通抽签。只有实际进入普通抽签才增加压力；普通方向安装后重置压力与冷却。决定携带 setups 是否允许以及 comedy、payoff 或无创作的目标身份；创作模块不重算优先级。强耦合关闭 setups 和 comedy/payoff，角色化仍在选角后进行。Setups 与 comedy/payoff 基于同一批次准备，已有 hook 的选择在接受新 setups 前完成。

创作准备从 session 读取已检查配置、上下文、输入和角色化后的方向。Setup 准备、候选选择和 opening 修订各绑定所属准备身份；修订接受后旧修订结果失效。完整 `CreativeUpdate` 绑定来源边界，应用返回 `Result`，先核对身份再安装快照；跨计划、过期和重复应用均拒绝。Workflow 仍负责调用并发、超时及返修预算，不由创作组件自行调度。

`OpeningPlan` 由 Comedy（仅命中 selections 的独立输入与约束）或 Payoff（hook 与前景）变体持有输入，任务及 hook 身份从变体导出。完整方向仍交给 Writer。选定 payoff 用一个可选 `SelectedPayoff` 保存 hook ID 与 opening。Comedy review 的问题列表是唯一返修依据，`requires_revision` 仅作为模型 wire 的派生字段，解码时拒绝与问题列表矛盾的 verdict。

候选验证不直接修改 committed state。组件筛选、抽取一次，按配置执行 comedy review/revision；修订须保留选定 actors。准备结果以请求、配置、模型及分支上下文指纹缓存，有界协议纠错不重复抽签。所有必要调用成功后才返回临时变化。

## 拒绝反馈

审校及 verification 可以对 turn-scoped proposal 引用提出拒绝，显式记录范围、错误前提、依据和未来影响。`current_proposal` 拒绝当前表现；`future_plan` 还须说明为何影响未来执行。运行态 `RejectionScope::FuturePlan` 直接携带该影响说明，CurrentProposal 不携带它；原 wire 的 scope/future_impact 组合在解码时校验。引用与 verdict 矛盾由部件纠错。

返修移除被拒绝的创作指令并加入必须修复的前提，不重抽、不调用 Designer。拒绝 opening 不自动删除真实事件；拒绝 payoff 的一次表现不必废弃合法 hook。未来计划拒绝可以停止后续执行，但不能抹去已成立细节与证据。拒绝喜剧 opening 只清除附加引子，保留原 facet 方向、来源身份与表现证据，不把引子未来计划否决扩大成方向取消。拒绝档案与叙事 hook 的失效状态分开保存，拒绝文本不继续作为有效创作输入。记录以完整否决内容区分不同依据，重复的相同否决合并 `sources` 列表；来源标签按完整字符串保存，不以逗号拆分，依据也不以子串判断重复。归档提案内容使用各自拥有所有者及载荷的 Opening/Setup/Payoff 变体，模型投影不包含归档的 `original`。

拒绝记录及临时计划变更随可接受终稿原子提交。失败与冲突不留下 gameplay 改动，fork 按原有提交边界继承。

验证入口：[drama](../tests/drama.rs)、[activity availability](../tests/activity_availability.rs)、[characterization](../tests/characterization.rs)、[proposal_feedback](../tests/proposal_feedback.rs)、[runtime planning](../tests/runtime/planning.rs)。真实表现质量通过 [评估方法](authoring/evaluation.md) 单独判断。

`stays_in` 是新创作强调的场合范围约束，由现有场合及离场许可生成，不是固定座位或姿势的要求；场合内的转身、靠近、起身和换位仍按实际空间、行动条件与玩家权限判断。Writer 与 Revision Writer 以及规划 brief 的契约保持这一语义。内部规划字段、侧面标签、抽签结果与约束理由只指导创作，不作为正文、台词或选项中的内容或行动原因；来源／权限审校负责判定这类信息边界泄露，终验检查原修复残留及返修新引入的泄露。修复仅移除元说明、保留相容动作，不靠字段词语黑名单误伤剧情内正常用语，不改变响应结构或调度算法。离线验证覆盖配置加载及场合规划回归；生成效果待重放验证。

## Facet 喜剧机会

每个新选中的 actor/facet 只有在侧面目录 [drama-facets.json](../prompts/drama-facets.json) 中显式声明 `comedy_eligible = true` 时才参与喜剧机会抽签（`Facet.comedy_eligible: bool` 为必填字段，不向 `SelectedFacet` 及生成/审校 brief 泄漏）；`single-beat` 与 `multi-beat` 均按此资格参与，参数由 [planning.toml](../planning.toml) 的 `drama_designer.event_designer.facet_comedy` 显式声明，推荐概率 25%。只有正常调度允许 creative 且没有优先 payoff 时抽取，不建立挂起请求、冷却或补偿。已有方向、Writer 自发表现、独立关系取向、payoff 和 setups 不参与。两个具备资格的新 facet 至少一次命中的概率为 43.75%，不是每轮固定 25%。

`FacetComedyDraws::prepare` 接收来自目录的 `comedy_eligible`，按既有语义种子、独立标签 `facet-comedy-v1` 与 `(seed, actor, facet_id)` 派生随机流，不受 selections 顺序影响。当 `!config.enabled` 或 `!comedy_eligible` 时，**不生成随机数**（`roll: None, requested: false`），并在逐项 `FacetComedyDraw` 诊断中显式记录 `eligible: bool`。在普通抽签结算阶段（快速路径与延迟角色化结算路径）且满足 `allow_event_design && payoff.is_none()` 时，于 `prepare_allocation(...).install()` **之前**完成 `FacetComedyDraws::prepare` 与泛化对象解锁：对于命中喜剧（`requested == true`）、`Profile.target` 属于泛化对象池（`Target::SceneParticipant` 或 `Target::SceneNpc`）且 `characterization.is_none()` 的 slot，其 `Selection.realization` 直接结算为 `Realization { scale, relationship: Relationship::Solo }` 后再统一安装，从而避免误把盲抽的旁观 NPC 作为 `required_counterpart` 驱逐其原有存活方向；`Target::Player`、`Target::Specific` 及 `characterization.is_some()` 的固有/角色化对象以及 `stays_in` 约束、`strongly_coupled` 门控均原样保留。同一 `FacetComedyDraws` 结果直接传递给后续 `CreativePlanning`，不再二次重算；同边界技术重试、协议纠错和返修不重抽。

零命中不调用生成、审核或返修。同轮多命中合成一批结构化喜剧包袱核候选（`ComedyOpenings`），`PlanningTask::Comedy` 允许返回 `0..=candidate_count` 条候选（空数组 `[]` 表示无合适笑点，不因少于上限报错），组件按 `setup.trim()` 去重并在合法候选中按固定种子等权抽取一条；`task` 明确提供 `direction_id` 与命中 `selections`（含各自 `scale`、角色化与必要对象），完整方向不被筛掉。包袱核只要求命中者，`actors` 须属于 `foreground` 并包含全部 `selection_actors` 及必需对象，未命中在场同伴可自然参与垫话或接招。`single-beat` 不因喜剧升级成跨轮义务。配置与模型分别为 `comedy`、`comedy_review`、`comedy_revision`（`planning.toml` 默认设置 `comedy_review_enabled = false`，关闭前置独立审校时由 Writer 边界与初稿后的多路 `audits`/`verification` `ProposalKind::Opening` 否决兜底）。

`ComedyOpening` 与 `Payoff` 使用的 `Opening` 各自独立：方向与喜剧提案使用 `ComedyOpening { mode, setup, comic_mechanism, foil_or_ally, key_line, new_details, actors, selection_actors, unresolved, gag_premise }`（其中 `mode: ComedyBeatMode` 为 `closing` | `volley`，`foil_or_ally: Option<String>` 允许 `None`，`key_line` 为不含角色名冒号前缀与 `*动作*` 的纯台词，且 `closing` ⇔ `gag_premise.is_none()`、`single_beat` 全集强制 `closing`），而 `Payoff`（`SelectedPayoff`、`ProposalContent::Payoff`）保持 `Opening { beginning, new_details, actors, selection_actors, unresolved }` 不变。生成范围以 [comedy prompt](../prompts/planning/comedy.md) 为准，要求直写人物逻辑反差与双模态节拍结构，禁用现代职场/理工/公文/量化黑话、呛水摔跤套路与捏造前史。

喜剧包袱核仍是可调整的未发生提案，不建立角色知识、意愿、承诺或实际事件，不预定玩家的新对白、行动与决定。`WriterBrief` 剥离后台 `comic_mechanism` 与 `gag_premise`，仅向 Writer 投影 `mode`、`setup`、`foil_or_ally`、`key_line`、`new_details`、`actors`、`unresolved`：Writer 初稿和返修在采用时，`closing` 拍在铺垫到位后于句末扣响 `key_line` 干净收束（严禁旁人追加“一语道破/强行圆场/找台阶下”式总结），`volley` 拍以 `key_line` 立下规矩或加码主张并把结尾停在 `unresolved` 待接招敞口上；与事实、人设或玩家输入冲突时优先服从事实与玩家边界并自行调整或放弃。若显式开启 `comedy_review_enabled = true`，`ComedyReview` 只审查既有行动因果衔接与在场/玩家/scale 边界、不给笑点打分；`ComedyRevision` 固定返回恰好 `1` 条候选且保留原 `actors` 与 `selection_actors`。

没有合法候选、返回 `[]` 或提案被 `ProposalKind::Opening` 否决时只撤去 `opening`（置为 `None`），保留原方向（含已解锁的 `Relationship::Solo` 与 `scale`/`stays_in`）及正常压力/冷却记账；不补发、不重抽、不转普通生成。`opening_trace.facet_comedy` 保存逐项抽签及汇总，零命中也有诊断，随正常提交落盘。失败不提交世界变化，不记录“喜剧成功”。旧世界迁至 v24，处理见 [持久化](persistence.md#v24-反应式吐槽与多拍连续回状态)；本次演进的动因、对照实验结论与不采用方案见 [采用方案](comedy-beat-proposal.md)。

验证覆盖显式 `comedy_eligible` 校验与抽样确定性、前置泛化对象解锁与独占成员保护、`ComedyOpening` 契约与 `0..=candidate_count` 候选验收、`comedy_review_enabled` 开关与后置 `ProposalKind::Opening` 否决、`setups`/`payoff` 隔离以及 v24 存档迁移。真实效果须分别观察构思差异、人物吻合和正文表现，不以触发率或模型自评分代替质量评估。

## 反应式吐槽入口与多拍连续回（`RunningGag`）

当未安装新方向或已有活跃连续回时，Drama 规划通过独立入口与 `RunningGag` 状态机覆盖日常反应式吐槽与跨轮阶梯加码，详细设计与实验依据见 [反应式吐槽与多拍连续回提案](reactive-multibeat-comedy-proposal.md) 与 [双模态喜剧节拍与跨阶段输入投影去重提案](comedy-climax-and-projection-proposal.md)：

1. **Batch-1 并行门控（`PlanningTask::ReactiveGate`）**：当 `drama_designer.enabled && event_designer.reactive_comedy.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `ReactiveGate`，输出 `ReactiveGateVerdict { should_trigger, tone_category, hook_summary, prohibition_reason }`（纯温存、安静休息、严肃协调与平淡过渡严格静默；`hook_summary` 只客观概括现场言行反差，不拽场外设定或预先点名角色）。
2. **五级互斥 `CreativeTarget` 优先级**：当 `!strongly_coupled()` 且 `block_new_reason.is_none()` 时，每轮至多选择一个主目标：`Payoff > ComedyEscalation > Environment > 新增普通 Direction（含 FacetComedy） > ReactiveComedy`。其中 `ComedyEscalation` 在同轮安装普通方向时屏蔽 `FacetComedyDraws` 以避免双喜剧撞车；`ReactiveComedy` 仅在本轮未安装新方向（`new_direction.is_none()`）、未命中 `Environment`、`foreground` 含非玩家 NPC 且 `ReactiveGate` 放行并通过 `reactive_comedy.probability` 确定性抽签时触发（`ReactiveComedyTask` 复用同轮 Batch-1 `Interaction` 识别的 `required_actors` 与 `pending_requests` 保持接球连续性；`planning.toml` 推荐 `candidate_count = 1`，已移除机械 `cooldown_turns`），不创建 `Direction`、不占 `max_direction_actors`、不修改普通压力与冷却。
3. **`RunningGag` 立项与 `single_beat` 边界**：`ReactiveComedy`（`mode = Volley` 且携带非空 `gag_premise`）或包含至少一项 `Scale::MultiBeat` 侧面的 `FacetComedy`（`mode = Volley` 且携带非空 `gag_premise`）可立项 `status = Proposed` 的 `RunningGag`（全 `Scale::SingleBeat` 方向强制 `mode = Closing` 且 `gag_premise == None`）。`RunningGag` 独立于 `Direction` 生命周期保存，原 `Direction` 在 `T+1` 正常归档。
4. **终稿核验与两段式弹性拍数**：Batch-1 的 `Events` 依据 `event_turns` 核验 `facts.running_gag` 与 `facts.reactive_performed`；未在终稿实际演出时丢弃 `Proposed` 或 `Dropped` 既有 `Active` 实例，绝不把未演出提案带入下一拍。演出确认后 `current_beat += 1` 并追加 `beat_summary` 至 `prior_beats`；若 `closed_in_narrative == true`、`pending_resolution == true` 或 `current_beat >= hard_max_beats` 则转为 `Resolved` 归档。`PlanningTask::ComedyEscalation` 根据 `(next_beat, soft_beats, hard_max_beats, current_input)` 动态约束请求 Schema 中的 `allowed_decisions`（`Escalate` 强制 `opening.mode = Volley`，`Resolve` 强制 `opening.mode = Closing`）：第 2 拍允许 `Escalate`/`Resolve`/`Drop`（鼓励自然见顶时提前收束）；`soft_beats <= next_beat < hard_max_beats` 时空白输入确定性禁止 `Escalate`，非空输入标注 `past_soft_horizon = true` 仅在玩家主动续火且有新台阶时允许 `Escalate`；到达 `hard_max_beats` 时仅允许 `Resolve`/`Drop`。若发生强耦合、禁止新介入、优先 `Payoff` 或核心 `actors` 全部离场，活跃 `RunningGag` 自动 `Dropped` 退场。
5. **Writer 投影与否决清理**：`WriterBrief.comedy_beat` 仅向 Writer 投影只读 `{ kind, mode, setup, foil_or_ally, key_line, new_details, actors, unresolved }`（剥离 `comic_mechanism`、内部拍数账本与 `gag_premise`）；`ProposalCatalog` 新增 `reactive_comedy:<id>:turn-<n>` 与 `comedy_escalation:<gag_id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_comedy_beat` 并在首拍或 `FuturePlan` 打回时同步清理/终止 `RunningGag`。

## 外生环境多样性（Environment Diversity）

在角色内生方向之外，Drama 规划通过独立的外生环境门控、双节奏抽签与偏离度分档构思引入现实世界现场变化，详细设计、对照实验依据与边界见 [外生环境多样性提案](environment-diversity-proposal.md)：

1. **Batch-1 并行门控（`PlanningTask::EnvironmentGate`）**：当 `drama_designer.enabled && event_designer.environment.enabled` 且无活跃/待核验 `RunningGag` 时，在识别阶段并发发出 `EnvironmentGate`（即使 `environment_cooldown_remaining > 0` 仍并发运行，以覆盖不受冷却限制的 `Entry`），输出 `EnvironmentGateVerdict { trigger_kind, stage_context, prohibition_reason }`（区分 `Entry`、`MidScene` 与 `None`；`Entry` 允许在第 1 轮且无紧迫局部私密焦点时触发，严禁将同场所内部走动判为 `Entry`；玩家自定环境、私密温存、安静抚慰与紧耦合工序均拦截为 `None`）。
2. **双节奏抽签与偏离度分档**：当 `payoff.is_none() && escalation.is_none()` 且 `environment.enabled` 时，在 `draw_ordinary` 之前结算环境抽签：
   - `Entry` 忽略 `environment_cooldown_remaining` 且不累加/不消耗 `environment_pressure`，以 `environment-entry-v1` 按 `entry_probability` 抽取；
   - `MidScene` 受 `environment_cooldown_remaining == 0` 门控，累加 `environment_pressure += turn_pressure + minutes.min(minute_cap) / minutes_per_pressure`，以 `environment-mid-v1` 按 `(environment_pressure / probability_divisor).min(1.0)` 抽取；
   - 命中后以 `environment-tier-v1` 按 `offbeat_probability` 抽取偏离度档位 `EnvironmentTier::{Everyday, Offbeat}`，生成 `CreativeTarget::Environment` 并**跳过本轮普通角色选角 `draw_ordinary`**（不虚增也不重置普通压力与冷却，保留旧 `directions`）。
3. **Batch-2 极简双字段构思（`PlanningTask::EnvironmentDesign`）**：在 `CreativePlanning` 与 `Setups` 并发执行，返回 `0..=candidate_count` 条极简候选 `{ condition, sensory_details }`（`1..=2` 条，严格从当前场所真实属性内生，允许封闭单调场景返回 `[]`）。按 `condition.trim()` 保序去重后以 `environment-select-v1` 等权抽取 1 条存入 `CreativeState.selected_environment`（`MidScene` 选出非空候选时重置 `environment_pressure = 0.0`；返回 `[]` 时不重置压力，本轮自然退化为 `dirs=[]`）。
4. **Writer 投影、审校否决与 `T+1` 核验**：`WritingView.environment_proposal` 仅投影只读 `{ trigger_kind, condition, sensory_details, contract }`（不暴露内部 `id` 与 `departure_tier`）；`ProposalCatalog` 与 `RepetitionView::pending_opening_references()` 纳入 `environment:<id>:turn-<n>`，遭 `audits`/`verification` 打回时立即清空 `selected_environment`；`T+1` Batch-1 先递减 `environment_cooldown_remaining`，再由 `Events` 依据 `event_turns` 核验 `facts.environment_performed`——核验为 `true` 时将单句 `condition` 推入 `recent_realized_environments`（滑窗 `dedup_window`）并设冷却为 `cooldown_turns`，为 `false` 时不入队且不重置冷却。旧世界存档迁至 v25，见 [持久化](persistence.md#v25-外生环境多样性状态)。

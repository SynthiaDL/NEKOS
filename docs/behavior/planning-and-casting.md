# 识别、方向与普通选角

[文档导航](../README.md) · [角色化与关系](relationships.md) · [创作与提案](creative.md) · [写作与审校](writing-and-review.md)

Planning 根据已提交证据准备方向与创作提案；它们只有随可接受终稿原子提交才推进世界。领域规则位于 [drama/](../../src/components/planning/drama/)，规划部件位于 [components/planning/](../../src/components/planning/)，编排位于 [orchestrator/planning.rs](../../src/orchestrator/planning.rs)。模型配置入口为 [runtime.toml](../../runtime.toml)，领域与 prompt 配置为 [planning.toml](../../planning.toml)。组件边界见[运行时架构](../architecture/runtime-architecture.md)，状态版本与显式迁移见[持久化](../architecture/persistence.md)。

## 识别与规划

背景规划负责稀疏的后台活动终点；人物、互动、事件与 coupling 分为显式任务。识别依据已提交上下文，玩家本轮尚未提交的输入不能充当已发生事件的证据。部件校验结果后才组装临时规划，后续失败不会推进世界。

规划窗口由 `PlanningConfig.input_windows` 按任务独立拥有，文件中位于 `[planner.input_windows]`。Background 可仅使用规划配置与显式禁用的 Drama 运行；禁用 Drama 时不加载其目录及创作 prompt。`WorldPlanningSession` 接收规划配置和可选的已校验 Drama 配置，背景更新仍与启用的识别结果原子接受。

Persona、Characterizations 的输入只包含已提交回合；首轮同样不包含 `current_input`，Characterization 开关不会改变其他任务的输入。Interaction、Events 及 Background 可读取本轮输入作为意图或创作约束，不能将其当作已发生证据。

规划结果以 `WorldInputs` 暴露结构化背景与可选计时契约；Writer 和连续性审校分别拥有其请求文字的渲染。

任务由 `PlanningTask` 直接选择其独立配置的客户端。Background、Persona、Interaction、Events、Characterizations、Coupling 及各项 creative 分别绑定，不存在 Persona→Assessment→Planner 回退。

`DramaConfig<ConfigChecked>` 固定已校验配置与人物名册；单项识别接受后，聚合在私有 `PreparedAdvance` 中固定世界快照和 `DramaAdvanceContext`，消费式推进保留已校验的必需角色及方向提案 review。生产和算法测试复用同一接受入口。状态转换规则见 [运行时架构](../architecture/runtime-architecture.md#已验证状态的传递)。校验、选角、生命周期、调度、brief 和 trace 分开实现；trace 和 brief 有类型。不能从 trace JSON 反推运行时决策。

## 方向与事实

方向是尚待 Writer 演出的创作提案，不是已发生事实。实际事件依据已提交终稿识别；方向没有演出不能直接记为人物已经做过。方向实际演出后转入历史记账，不再作为持续强调，不等待目标满足或全部对象参与。逐项 realized 仍按实际参与核对，不把请求当作对象已配合；未落实项与来源证据保留。single_beat 沿用一次性强调到期规则，退出标为 superseded，不冒充实际落实；multi_beat 未演出提案继续待处理或按真实原因中止。一个 NPC 至多属于一个尚待处理的 live direction，包括作为必要 counterpart 的占位；方向人数受配置上限约束。

当前方向反馈仅接受 pending、completed、interrupted；actual event 使用自身的 open（active/paused/waiting）与 closed（completed/interrupted/invalidated）状态。方向 evidence 的 turn 表示实际已演出的侧面依据，realized 独立说明指定对象及 required 条件是否满足。已演出但对象未参与可记录 realized=false 并交接归档，不以完成提案伪造对象配合；无实际表现依据的 completed 拒绝。历史方向状态仅在存档中保留，模型输出不走历史兼容映射。

在场、是否可转换活动或离场、具体玩家互动和现有义务共同决定合法选角。方向和活跃 facet 不再产生整个人物硬保护；目录不含 planner_interruptible，运行态不维护 protected_actors。Persona 的 active_facets 仅保留当前驱动侧面的事实诊断，不参与选角保护或表现计数；实际表现计数仍消费 appearances。事实连续性及本轮 required_actors 仍由当前互动契约保障。方向占用的释放在临时推进中准备，只有终稿提交才生效。

`max_direction_actors` 是 live directions 中作为 selection actor 的不同 NPC 的容量。普通选角按已有占用计算剩余名额并限制本次人数。已有占用达到或超过配置容量时停止新增，不追溯删除已提交方向。必要 counterpart 仍按独占成员规则处理，不单独消耗 selection actor 名额。

识别接受后的 `Eligibility` 保持原始事实；内部 `Candidate` 将“能够主动行动”、最终现场成员事实与“允许发起”“允许被接近”分开。活动许可和场景限制仅收窄候选视图，不修改识别结果。普通选角通过基础视图和过滤操作保持活动与场景约束；不可主动行动但在场的人物仍可被接近。历史统计、权重与 realization 消费候选视图。临时视图不存档，trace 在边界显式投影为既有 `Eligibility` 格式。

生命周期模块统一提供容量预算和分配准备。普通选角按预算限制人数；成员安装统一释放旧占用并记录替换与来源。准备结果私有并绑定所属状态，安装只消费准备结果。替换不预先回收名额。两种 scale 的方向均直接安装，普通开端由 Writer 自行设计；不再保留 pending allocation。喜剧引子仅附加到对应已安装方向，身份不匹配时拒绝；空候选不取消方向或回退记账。

Facet 的 `impact`、realization profile、规模及 counterpart 关系决定可选结构。普通选角先选择合法规模（`scale-{actor}`）和 profile（`relation-{actor}`），结合 `stays_in` 与 `approachable()` 得到合法命名对象集合 `T`（可选 `!profile.required` 额外包含 `Solo`）及权重表 `W`，不提前用单个人的结果推断他人配对；当启用 Characterization 且 `T` 内存在活跃目录候选时，暂存待落定抽签并在收到适用性判定后再定最终对象与角色化、一次性安装方向，否则当场抽样对象并安装。

基础对象权重由 `intervention.counterpart_selection` 显式选择。`uniform` 对所有合法对象（包括可选 `Solo`）等权；`core_partner_bias` 使用已验证的 `partner_pairs` 双向查询确定 NPC 采样搭档，`include_player = true` 时还包括当前会话的非本人玩家（不写死玩家名）。配对仅表示采样核心对象，不携带姐妹或其他故事关系，也不召唤不在合法集合中的人物。切换会话玩家后直接使用新的玩家身份，不缓存配置中的玩家名。

令合法命名对象数为 `named`，在场核心对象数为 `k`（最多搭档和玩家两名），其余数为 `others = named - k`。`named <= 4`、`k == 0` 或 `others == 0` 时全列表等权，保留原有小集合行为；否则每个核心对象占命名权重的 `p = core_share`，其余对象平分 `1 - k*p`。这是明确的目标占比；例如 `p = 0.1`、五名对象时核心占比会低于等权的 20%，不保证任意配置都提高核心对象概率。以已约分的 `p = a/b` 构造整数权重：核心 `a * others * named`，普通对象 `(b - k*a) * named`，可选 `Solo` 为 `b * others`，使忙碌折算前的 `Solo` 概率严格保持 `1 / (named + 1)`。最后沿用 `busy_weights` 的千分比折算，忙碌可进一步改变命名对象与 Solo 的最终概率。推荐 `p = 0.25` 得到 `a = 1, b = 4`，完整保留此前整数权重、候选顺序及同种子的抽签结果。参数范围与精度见[配置契约](../architecture/configuration.md)，具体配置值以 [planning.toml](../../planning.toml) 为准。

`drama_draw` 与 `:debug drama draw` 记录采样策略和每个已准备人物的对象、核心资格来源（配置搭档 / 当前会话玩家 / 普通对象 / Solo）、是否应用占比公式、忙碌折算前权重、忙碌倍率与最终权重；核心资格不表示小集合中一定加权。角色化暂存与后续落定复用原对象权重，诊断字段不参与抽签身份，也不改变暂存或存档格式。`:debug config` 展示当前策略、配置配对、玩家开关与占比。

内部 `Realization` 保留独立的规模轴，对象关系由 `Relationship::{Solo, Optional, Required}` 表达，有对象的变体同时携带 relation 与 `Counterpart::{Npc, Player}`；required、counterpart 及 player-dependent 视图从变体导出。活动和场合独立识别具体事项、参与者与合理时长，通过上一已提交轮次的显式 index 延续计时，不再按人物组合推定同一活动。识别约束维护在 [互动识别指令](../../prompts/planning/interaction.md)。

活动时间表通过 `ActivityTimeConfig::new` 或反序列化入口校验，字段不开放直接修改；完整时间桶、范围与单调性在构造时建立，调度过程使用已验证的值。序列化字段与配置格式保持不变。

## 普通抽签压力与正文降重

只有实际进入普通抽签才累加基础回合压力与剧情时间压力：`turn_pressure + min(minutes, minute_cap) / minutes_per_pressure`；概率为 `min(累计压力 / probability_divisor, 1)`。冷却、禁止、容量及 payoff 优先级挡住时不加压、不补发跳过轮次的压力。成功安装普通方向后按既有规则重置压力和冷却。

普通调度只保留基础/剧情时间压力及正文实际 facet 出现次数降权，不通过另一套人物重复识别全局加压。全局加压无法定向解决原人物的重复，反而可能使事件更密集；具体演法交给初稿后的 [正文重复修正](repetition.md)。不设 opening 固定间隔，仍可能连续抽中，不保证无重复。删除重叠判断的理由、替代方案及验证范围见 [Planning 简化决策](../decisions/planning-simplification-proposal.md)，旧混合压力的离线迁移见 [持久化](../architecture/persistence.md)。

正文重复修正保护有效选中方向，允许调整重复演法及未提交 opening 细节，不重抽、不取消方向、不回溯已提交事件。其 SOFT 返修权限保持不变。

人物抽签使用等权，不再使用被选择次数或重复人物加倍。侧面权重仅保留正文实际出现次数反馈：`max(1, 1000 / (1 + 出现次数 × appearance_penalty))`，窗口由 `appearance_window` 独立配置；同轮同人物同侧面最多计一次。选中但未写出的侧面不计，不保留内部选择历史惩罚或未选中补偿。对象关系、忙碌程度、合法性及目录中的非降重权重仍由各自规则负责。

## 活动事实与普通选角

Interaction 只识别实际进行中的具体直接互动、场合、合理持续时长、NPC 未回应请求及本轮必须回应的人物，不再分类独处、双人、群体或旁观评论，不维护组合重复计数。拓扑改组、人物省略及旁观者配对调度已经删除。

`activities` 保留旧直接互动的占用范围，至少两名人物实际相互参与；共同用餐、共同参观或各自喝茶等一般处境只记录为 `scenes`，不把场合参与者复制成共同互动。只有具体互动包含玩家时，才适用原有的玩家活动保护；场合包含玩家本身不阻止普通选角发起新表现。直接喂食、依偎或共同协作仍按原有活动规则处理。此语义由互动识别指令明确要求，接受操作验证至少两名不同参与者；不扫描事项文字猜测是否为早餐，也不新增审美或玩家意图分类。早期 v17 存档中的单人活动不再进入直接互动占用计算。

请求与受邀活动分开：仅提出牵手、拥抱等邀请不建立该项双方活动，不启动其时间保护；实际开始后才记录。请求时已发生的其他持续互动可单独记录，普通短暂动作不自动建立跨轮活动。真实意愿与请求依附实际事件保存，不从 opening 或性格推导隐藏目标；未表达意愿不产生对象回应义务。实际活动已开始但有附加请求尚未回应时，不把整项活动写成尚未开始，也不将后来的不同请求无限追加进同一旧事件。

具体活动转换使用对数均匀基准曲线 F(t)，按独立速度 r 得到 G(t)=1-(1-F(t))^r，再按两次推进时间计算条件释放概率。普通活动与包含玩家的活动分别显式配置 ordinary_activity_release_rate、player_activity_release_rate；玩家活动不再保护到最长时长。最小时间前不释放，区间内按概率释放，到最大时间完全释放；速度不改变原时间区间。被接近权重也使用对应 G(t)，保留 approach_floor_permille 下限。场合计时和离场抽签使用原基准曲线，不继承具体活动速度。多个活动仍取最约束值；许可只表示可以调度，不宣告实际活动结束，不新增冲突预测。

活动和场合分别通过上一提交边界的 `continues` index 延续。参与者相同但事情变化会建立新计时；明确延续必须至少保留一名参与者，引用不能跨过缺失轮次，也不能一项旧活动重复分裂成多个延续。接受操作原子校验引用、参与者和有序时长；活动起点仅由程序携带。首次估计沿用，之后正文明说的整个活动时长才更新估计。起点时间仍沿用已提交回合的开始边界；不重建同轮内部旅行、到达与活动开始的精确时刻，因此时间粒度仍有限制。

普通选角保留原有活动转移、离场概率、忙碌对象权重和强耦合限制。`required_actors` 是本轮必须回应的事实；原先只用于拓扑的排除策略已删除，不新增普通选角过滤策略。未回应 NPC 请求仍按当前活动伙伴关系限制自主转向。旧存档的已展开方向转为历史来源记账；未展开提案保留人物和来源；旧普通 opening 在 v22 迁移时移除。待复核旧活动的显式迁移处理见 [持久化](../architecture/persistence.md)。

## 抽签身份

本地抽签使用 `drama-draw-v2` 种子：显式 `sampling_seed` 或分支根、上一提交回合 ID，以及本轮输入。普通选角与角色化保留使用 `root:parent`（首轮为 `root:initial`）作为未覆盖的根材料，creative 保留使用 root；二者均继续加入上一提交回合 ID 和本轮输入，各自标签与候选顺序不合并。候选和权重由所属业务规则提供。种子不再取自模型请求的渲染结果，也不序列化 prompt、配置说明或诊断 trace。修改这些文字、增加诊断字段不会重新定义同一边界的随机流。

这是种子耦合修复，不保证与旧种子算法选中完全相同的候选。已提交的世界、选角和正文不会重抽；新执行仍按原有提交与准备缓存边界运行。不新增调用、重试或付费实验，也不据此声称生成质量改善。

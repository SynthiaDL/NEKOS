# Drama 识别、选角与创作

当前实现使用 v16 世界状态，领域规则由 Planning 内部的 [drama/](../src/components/planning/drama/)，规划部件在 [components/planning/](../src/components/planning/)，编排在 [orchestrator/planning.rs](../src/orchestrator/planning.rs)。模型配置入口为 [runtime.toml](../runtime.toml)，领域与 prompt 配置为 [planning.toml](../planning.toml)。

## 识别与规划

背景规划负责稀疏的后台活动终点；人物、互动、事件、指标与 coupling 分为显式任务。识别依据已提交上下文，玩家本轮尚未提交的输入不能充当已发生事件的证据。部件校验结果后才组装临时规划，后续失败不会推进世界。

规划窗口由 `PlanningConfig.input_windows` 按任务独立拥有，文件中位于 v2 `[planner.input_windows]`。Background 可仅使用规划配置与显式禁用的 Drama 运行；禁用 Drama 时不加载其目录及创作 prompt。`WorldPlanningSession` 接收规划配置和可选的已校验 Drama 配置，背景更新仍与启用的识别结果原子接受。

Persona、Metrics、Characterizations 的输入只包含已提交回合；首轮同样不包含 `current_input`，Characterization 开关不会改变其他任务的输入。Interaction、Events 及 Background 可读取本轮输入作为意图或创作约束，不能将其当作已发生证据。

规划结果以 `WorldInputs` 暴露结构化背景与可选计时契约；Writer 和连续性审校分别拥有其请求文字的渲染。

任务由 `PlanningTask` 直接选择其独立配置的客户端。Background、Persona、Interaction、Events、Metrics、Characterizations、Coupling 及各项 creative 分别绑定，不存在 Persona→Assessment→Planner 回退。

`DramaConfig<ConfigChecked>` 固定已校验配置与人物名册；单项识别接受后，聚合在私有 `PreparedAdvance` 中固定世界快照和 `DramaAdvanceContext`，消费式推进保留已算出的保护角色、必需角色及方向 review。生产和算法测试复用同一接受入口。状态转换规则见 [运行时架构](runtime-architecture.md#已验证状态的传递)。校验、选角、生命周期、调度、brief 和 trace 分开实现；trace 和 brief 有类型。不能从 trace JSON 反推运行时决策。

## 方向与事实

方向是供 Writer 表现的约束与机会，不是已发生事实。实际事件依据已提交终稿识别；方向没有实现不能直接记为人物已经做过。一个 NPC 至多属于一个 live direction，包括作为必要 counterpart 的占位；方向人数受配置上限约束。

保护、在场、是否可离场、具体玩家互动和现有义务共同决定合法选角。不可中断的有效方向或活跃 facet 可保护整个 actor。省略人物只限制本轮 Writer 表现，不删除其意图、承诺或真实事件。方向占用的释放在临时推进中准备，只有终稿提交才生效。

`max_direction_actors` 是 live directions 中作为 selection actor 的不同 NPC 的容量。普通选角按已有占用计算剩余名额并限制本次人数；拓扑调度在同批逐项预留名额，不因多个独立结构同时重组而越界。已有占用达到或超过配置容量时停止新增，不追溯删除已提交方向。必要 counterpart 仍按独占成员规则处理，不单独消耗 selection actor 名额。

识别接受后的 `Eligibility` 保持原始事实；内部 `Candidate` 将“能够主动行动”、最终现场成员事实与“允许发起”“允许被接近”分开。保护、省略、离场许可和场景限制仅收窄候选视图，不修改识别结果。普通选角和拓扑选角保留各自的过滤时机与顺序，共用基础视图和过滤操作；不可主动行动但在场的人物仍可被接近。历史统计、权重与 realization 消费候选视图。临时视图不存档，trace 和 pending allocation 在边界显式投影为既有 `Eligibility` 格式。

生命周期模块统一提供容量预算和分配准备。普通选角按预算限制人数，拓扑批次逐项预留；成员安装统一释放旧占用并记录替换与历史。准备结果私有并绑定所属状态，安装只消费准备结果。替换不预先回收名额。Opening 成功或失败必须携带对应的 pending direction ID，身份不匹配时不得取走待分配状态；失败沿用拓扑重组降为省略、普通分配不消耗的语义。

Facet 的 `impact`、realization profile、规模及 counterpart 关系决定可选结构。先选合法规模和 profile，再选合法对象，不用另一个人的抽签结果推断配对。权重属于演出采样策略，不代表原作发生频率。具体 profile、概率、时间桶和拓扑参数以 [drama-facets.json](../prompts/drama-facets.json) 与配置为准。

内部 `Realization` 保留独立的规模轴，对象关系由 `Relationship::{Solo, Optional, Required}` 表达，有对象的变体同时携带 relation 与 `Counterpart::{Npc, Player}`；required、counterpart 及 player-dependent 视图从变体导出。拓扑 `StructureKind` 仅在 Dyadic/Group 上持有时长及活动起点；其他结构的模型时间字段必须为空，具体输入约束维护在 [互动识别指令](../prompts/planning/interaction.md)；`AdjustmentAction` 的 Unchanged、Omit、Rewire 和 Pair 各自拥有所需参数，省略人物不再依赖多个可选字段同步。

活动时间表通过 `ActivityTimeConfig::new` 或反序列化入口校验，字段不开放直接修改；完整时间桶、范围与单调性在构造时建立，调度过程使用已验证的值。序列化字段与配置格式保持不变。

## 抽签身份

本地抽签使用 `drama-draw-v2` 种子：显式 `sampling_seed` 或分支根、上一提交回合 ID，以及本轮输入。普通选角与角色化保留使用 `root:parent`（首轮为 `root:initial`）作为未覆盖的根材料，creative 保留使用 root；二者均继续加入上一提交回合 ID 和本轮输入，各自标签与候选顺序不合并。候选和权重由所属业务规则提供。种子不再取自模型请求的渲染结果，也不序列化 prompt、配置说明或诊断 trace。修改这些文字、增加诊断字段不会重新定义同一边界的随机流。

这是种子耦合修复，不保证与旧种子算法选中完全相同的候选。已提交的世界、选角和正文不会重抽；新执行仍按原有提交与准备缓存边界运行。不新增调用、重试或付费实验，也不据此声称生成质量改善。

## Characterization

角色化是 facet/profile/counterpart 抽取后的可选 actor-local 层，默认目录为 [drama-characterizations.json](../prompts/drama-characterizations.json)。候选先从已提交上下文建立，再按本轮真正抽中的 actor、facet 和固定 counterpart 收窄；空候选不调用模型。选角前只捕获证据快照和请求元数据，收窄后一次渲染。角色化不进入首批识别聚合或选角算法；只有通过该抽选边界检查的 verdict 才在选角后赋值。

判断只决定当前候选是否适用，不改选角、不另选对象、不重新解释已有方向。返回唯一且已提供的 ID；空列表合法，缺失字段或未知/重复 ID 进入有界协议纠错。回应类候选须有已建立触发，主动类须有合适材料。不能把尚未提交的玩家输入当作触发，后台本轮新到场人物也要在后续已提交边界才获得该候选资格。

当前已采纳候选的原作解释与摘录见 [来源证据](reference/characterization-evidence.json)。来源支持动机解释，不证明默认权重或单次生成质量；生产措辞只在 prompt 目录中维护。

## Creative 与提交

伏笔进入 Invalidated 必须提供当前分支已提交证据；缺失或越界证据会被拒绝，原临时状态保持不变。

Creative 包含 opening、为新关闭实际事件生成的 setups、已有 hook 的 payoff。Setup 和 opening/payoff 可基于同一设计前状态并发，但新 hooks 不能在同批立即被选择 payoff。强活动耦合可限制本轮 facet 池并推迟 creative，已有事实仍保留。

推进操作一次产出 `RoundDecision`。先应用方向 review，再更新保护与拓扑；本轮拓扑分配优先，其次是非强耦合且未禁止的 ready payoff，然后处理冷却递减、禁止、容量和普通抽签。只有实际进入普通抽签才增加压力；普通方向安装后重置压力与冷却，拓扑安装不重置。决定携带 setups 是否允许以及 opening、payoff 或无创作的目标身份；创作模块不重算优先级。强耦合关闭 setups 和 opening/payoff，角色化仍在选角后进行。Setups 与 opening/payoff 基于同一批次准备，已有 hook 的选择在接受新 setups 前完成。

创作准备从 session 读取已检查配置、上下文、输入和角色化后的方向。Setup 准备、候选选择和 opening 修订各绑定所属准备身份；修订接受后旧修订结果失效。完整 `CreativeUpdate` 绑定来源边界，应用返回 `Result`，先核对身份再安装快照；跨计划、过期和重复应用均拒绝。Workflow 仍负责调用并发、超时及返修预算，不由创作组件自行调度。

`OpeningPlan` 由 Opening（方向与约束）或 Payoff（hook 与前景）变体持有输入，任务及 hook 身份从变体导出。选定 payoff 用一个可选 `SelectedPayoff` 保存 hook ID 与 opening。Opening review 的问题列表是唯一返修依据，`requires_revision` 仅作为模型 wire 的派生字段，解码时拒绝与问题列表矛盾的 verdict。

候选验证不直接修改 committed state。组件筛选、抽取一次，按配置执行 opening review/revision；修订须保留选定 actors。准备结果以请求、配置、模型及分支上下文指纹缓存，有界协议纠错不重复抽签。所有必要调用成功后才返回临时变化。

## 拒绝反馈

审校及 verification 可以对 turn-scoped proposal 引用提出拒绝，显式记录范围、错误前提、依据和未来影响。`current_proposal` 拒绝当前表现；`future_plan` 还须说明为何影响未来执行。运行态 `RejectionScope::FuturePlan` 直接携带该影响说明，CurrentProposal 不携带它；原 wire 的 scope/future_impact 组合在解码时校验。引用与 verdict 矛盾由部件纠错。

返修移除被拒绝的创作指令并加入必须修复的前提，不重抽、不调用 Designer。拒绝 opening 不自动删除真实事件；拒绝 payoff 的一次表现不必废弃合法 hook。未来计划拒绝可以停止后续执行，但不能抹去已成立细节与证据。被拒绝的方向移入结束档案并清除 opening，保留事件来源身份与表现证据，使后续事件增量仍能校验来源；归档使用 Superseded，不将后台否决当作实际事件中断。拒绝档案与叙事 hook 的失效状态分开保存，拒绝文本不继续作为有效创作输入。记录以完整否决内容区分不同依据，重复的相同否决合并 `sources` 列表；来源标签按完整字符串保存，不以逗号拆分，依据也不以子串判断重复。归档提案内容使用各自拥有所有者及载荷的 Opening/Setup/Payoff 变体，模型投影不包含归档的 `original`。

拒绝记录及临时计划变更随可接受终稿原子提交。失败与冲突不留下 gameplay 改动，fork 按原有提交边界继承。

验证入口：[drama](../tests/drama.rs)、[drama_topology](../tests/drama_topology.rs)、[characterization](../tests/characterization.rs)、[proposal_feedback](../tests/proposal_feedback.rs)、[runtime planning](../tests/runtime/planning.rs)。真实表现质量通过 [评估方法](authoring/evaluation.md) 单独判断。

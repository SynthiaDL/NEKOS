# 识别、方向与普通选角

[文档导航](../README.md) · [人物特质与关系](relationships.md) · [创作与提案](creative.md) · [写作与审校](writing-and-review.md)

Planning 根据已提交证据准备方向与创作提案，并随可接受终稿原子提交推进世界。领域规则位于 [drama/](../../src/components/planning/drama/)，规划组件位于 [components/planning/](../../src/components/planning/)，编排位于 [orchestrator/planning.rs](../../src/orchestrator/planning.rs)。模型配置入口为 [runtime.toml](../../runtime.toml)，领域与 prompt 配置为 [planning.toml](../../planning.toml)。组件边界见[运行时架构](../architecture/runtime-architecture.md)，状态版本与迁移见[持久化](../architecture/persistence.md)。

## 识别与规划

背景规划负责稀疏的后台活动终点；人物、互动、事件与 coupling 拆分为显式任务。识别基于已提交上下文，尚未提交的玩家本轮输入不作为已发生事件的证据。组件校验结果后组装临时规划状态，后续步骤失败不会推进世界。

规划窗口由 `PlanningConfig.input_windows` 按任务独立持有（配置中位于 `[planner.input_windows]`）。Background 可在显式禁用 Drama 时独立运行（不加载 Drama 目录及创作 prompt）。`WorldPlanningSession` 接收规划配置与可选的已校验 Drama 配置，背景更新与启用的识别结果原子接受。

`Persona`、`Interaction`、`Events`、`Relationships` 与 `Characterizations` 的输入仅包含已提交回合（首轮同样不含 `current_input`），`Characterization` 开关不影响其他任务的输入；在交互式 REPL 等待用户输入期间，系统会提前并发预热上述纯后验识别任务（`Persona`、`Interaction`、`Events`、`Relationships`）并按边界复用结果，同时在满足池容量上限与生成冷却条件时独立发起后台待机愿望蓄水 `prewarm_wish_generation`（绑定当前提交边界，仅在下一正式回合于同边界原子合入 `DramaState`，未就绪绝不阻塞回合推进，取消或切换分支/会话即丢弃）。`Background`、`Coupling`、`ReactiveGate`、`EnvironmentGate`、`WishGate` 与 `InputConstraints` 读取本轮输入，其中 `WishGate` 在 `Dormant` 池非空、无活跃/待核验 `RunningGag` 且愿望浮现冷却归零时并发筛选本轮可浮现或已过期的愿望；`InputConstraints` 负责本轮必须回应对象（`required_actors`）、事件/关系调度禁止（`events_block_new_reason` / `relationships_block_new_reason`）与被玩家输入明确拒绝的待回收伏笔（`rejected_hook_ids`）。Drama 或关系规划启用时，组装批次必须含有 `InputConstraints`，缺失时拒绝整批结果。

规划结果通过 `WorldInputs` 暴露结构化背景与可选计时契约，由 Writer 与连续性审校各自渲染请求文本。任务通过 `PlanningTask` 直接绑定各自独立的客户端，不存在 `Persona → Assessment → Planner` 回退。

`DramaConfig<ConfigChecked>` 固定已校验配置与人物名册；单项识别接受后，聚合在私有 `PreparedAdvance` 中固定世界快照与 `DramaAdvanceContext`，推进时按值接收并保留已校验的必需角色与方向提案 review。生产路径与算法测试共用同一接受入口（状态转换见[已验证状态的传递](../architecture/runtime-architecture.md#已验证状态的传递)）。校验、选角、生命周期、调度、brief 与 trace 各自独立且强类型化。

## 方向与事实

方向是待 Writer 演出的创作提案，实际事件则依据已提交终稿识别。方向实际演出后转入历史记账，不再作为持续强调；逐项 `realized` 按实际参与核对，未落实项与来源证据保留。`single_beat` 沿用一次性到期规则，退出标为 `superseded`；`multi_beat` 未演出提案继续待处理或按真实原因中止。单个 NPC 至多属于一个待处理的 live direction（含作为必要 counterpart 的占位），总人数受配置上限约束。

当前方向反馈仅接受 `pending`、`completed`、`interrupted`；实际事件使用 `open`（`active`/`paused`/`waiting`）与 `closed`（`completed`/`interrupted`/`invalidated`）状态。方向 `evidence` 的 `turn` 表示实际演出的侧面依据，`realized` 独立说明指定对象及 `required` 条件是否满足（已演出但对象未参与时可记录 `realized = false` 并归档；无实际表现依据的 `completed` 直接拒绝）。

在场情况、活动或离场许可、玩家互动与现有义务共同决定合法选角。方向与活跃 facet 不再产生整个人物硬保护。`Persona` 的 `active_facets` 仅保留当前驱动侧面的事实诊断，不参与选角保护或表现计数；实际表现计数使用 `appearances`。事实连续性与本轮 `required_actors` 由当前互动契约保障。方向占用的释放在临时推进中准备，终稿提交时生效。

`max_direction_actors` 限制 live directions 中作为 `selection actor` 的不同 NPC 数量。普通选角根据已有占用计算剩余名额；达到或超过上限时停止新增（不追溯删除已有方向）。必要 `counterpart` 按独占成员规则处理，不单独消耗 `selection actor` 名额。

识别接受后的 `Eligibility` 保持原始事实；内部 `Candidate` 区分“能够主动行动”、最终现场成员事实与“允许发起”“允许被接近”。活动许可和场景限制仅收窄候选视图，不改写识别结果（不可主动行动但在场的人物仍可被接近）。临时视图不存档，`trace` 在边界投影为 `Eligibility` 格式。

生命周期模块统一管理容量预算与分配准备：普通选角按预算限制人数，成员安装统一释放旧占用并记录替换与来源（替换不预先回收名额）。两种 `scale` 的方向均直接安装，普通开端由 Writer 自行设计；喜剧切入点仅附加到对应已安装方向（标识不匹配时拒绝，空候选不取消方向或回退记账）。

Facet 的 `impact`、realization profile、规模与 counterpart 关系决定可选结构。普通选角先选定合法规模（`scale-{actor}`）与 profile（`relation-{actor}`），结合 `stays_in` 与 `approachable()` 得到合法命名对象集合 `T`（`!profile.required` 时额外包含 `Solo`）及权重表 `W`。若启用 Characterization 且 `T` 内存在活跃目录候选，则暂存待落定抽签，待适用性判定返回后再结算最终对象与人物特质并一次性安装方向；否则当场抽样对象并安装。

基础对象权重由 `intervention.counterpart_selection` 显式配置：

- `uniform`：所有合法对象（含可选 `Solo`）等权。
- `core_partner_bias`：依据已校验的 `partner_pairs` 双向索引确定 NPC 采样搭档，`include_player = true` 时同时包含当前会话的非本人玩家（切换会话玩家后直接使用新玩家角色）。采样配对仅影响核心对象权重，不代表故事关系，也不召唤非法集合中的人物。

设合法命名对象数为 `named`，在场核心对象数为 `k`（最多搭档和玩家两名），其余数为 `others = named - k`。当 `named <= 4`、`k == 0` 或 `others == 0` 时全列表等权；否则每个核心对象占命名权重的 `p = core_share`，其余对象平分 `1 - k*p`（该值为显式目标占比，例如 `p = 0.1`、五名对象时核心占比低于等权 20%）。以约分后的 `p = a/b` 构造整数权重：核心对象 `a * others * named`，普通对象 `(b - k*a) * named`，可选 `Solo` 为 `b * others`，使忙碌折算前的 `Solo` 概率保持 `1 / (named + 1)`；最后再叠加 `busy_weights` 的千分比折算。推荐 `p = 0.25`（即 `a = 1, b = 4`）。参数范围与精度见[配置与装配](../architecture/configuration.md)，具体值见 [planning.toml](../../planning.toml)。

`drama_draw` 与 `:debug drama draw` 记录采样策略、每个人物的对象、核心资格来源、占比公式应用情况及忙碌折算前后权重。人物特质暂存与落定复用原对象权重，诊断字段不参与抽签种子。`:debug config` 展示当前策略、配置配对、玩家开关与占比。

内部 `Realization` 保留独立的规模轴，对象关系由 `Relationship::{Solo, Optional, Required}` 表达（有对象的变体携带 `relation` 与 `Counterpart::{Npc, Player}`）。活动与场合独立识别具体事项、参与者与合理时长，通过上一已提交轮次的显式索引延续计时（识别约束见[互动识别指令](../../prompts/planning/interaction.md)）。活动时间表由 `ActivityTimeConfig::new` 或反序列化入口校验并固定。

## 普通抽签压力与正文降重

仅当实际进入普通抽签时才累加基础回合压力与剧情时间压力：`turn_pressure + min(minutes, minute_cap) / minutes_per_pressure`，触发概率为 `min(累计压力 / probability_divisor, 1)`。被冷却、禁止、容量或 `payoff` 优先级挡住时不加压也不补发。成功安装普通方向后重置压力与冷却。

普通调度仅保留上述压力与正文实际 facet 出现次数降权，具体演法重复交给初稿后的[正文重复修正](repetition.md)处理；未设置 `opening` 固定间隔，仍可能连续抽中。离线迁移见[持久化](../architecture/persistence.md)。正文重复修正会保护有效选中方向，仅调整重复演法与未提交 opening 细节。

人物抽签采用等权。侧面权重保留正文实际出现次数反馈：`max(1, 1000 / (1 + 出现次数 × appearance_penalty))`，窗口由 `appearance_window` 配置，同轮同人物同侧面最多计一次（选中但未写出的侧面不计入）。

## 活动事实与普通选角

`Interaction` 仅识别实际进行中的直接互动、场合、合理持续时长、NPC 未回应请求及本轮必须回应的人物：

- **`activities` vs `scenes`**：`activities` 仅记录至少两名人物实际相互参与的直接互动；共同用餐、参观或各自喝茶等一般处境仅记录为 `scenes`（由互动识别指令约束，接受操作校验至少两名不同参与者）。仅当具体互动包含玩家时适用玩家活动保护。早期 v17 存档中的单人活动不计入直接互动占用。
- **请求与受邀活动**：仅提出邀请不建立双方活动或启动时间保护，实际开始后才记录；真实意愿与请求依附实际事件保存。实际活动已开始但另有未回应请求时，不将整项活动标记为未开始，也不把后续不同请求无限追加进同一旧事件。
- **活动释放曲线**：具体活动转换使用对数均匀基准曲线 $F(t)$，按独立速度 $r$ 得到 $G(t) = 1 - (1 - F(t))^r$，再按两次推进时间计算条件释放概率。普通活动与玩家活动分别配置 `ordinary_activity_release_rate` 与 `player_activity_release_rate`：最小时间前不释放，区间内按概率释放，到达最大时间完全释放（速度不改变原时间区间）。被接近权重同样使用 $G(t)$（保留 `approach_floor_permille` 下限）；场合计时与离场抽签使用原基准曲线。多个活动取最严格约束，许可仅表示允许调度。
- **延续与时间粒度**：活动和场合通过上一提交边界的 `continues` 索引延续（参与者相同但事件变化时建立新计时；延续须至少保留一名参与者，且不可跨过缺失轮次或将旧活动分裂为多个延续）。接受操作原子校验引用、参与者与有序时长。首次估计沿用至正文明确给出完整时长，起点时间沿用已提交回合开始边界。

普通选角保留活动转移、离场概率、忙碌对象权重与强耦合限制；`required_actors` 作为本轮必须回应的事实保留，未回应 NPC 请求仍按当前活动伙伴关系限制自主转向。

## 抽签边界与随机流

本地抽签使用 `drama-draw-v2` 种子，输入包括显式 `sampling_seed` 或分支根、上一提交回合 ID 与本轮输入。普通选角与人物特质使用 `root:parent`（首轮为 `root:initial`）作为未覆盖根材料，creative 使用 `root`，两者均追加上一提交回合 ID 与本轮输入（标签与候选顺序独立）。随机流与模型请求渲染、prompt 文本及诊断字段完全解耦，调整提示词或诊断结构不会改变同一边界的抽签结果。

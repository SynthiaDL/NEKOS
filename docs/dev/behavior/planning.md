# 规划、选角与创作

Planning 依据已提交历史与本轮输入，维护世界事实、活动许可、人物关系与待演出提案，并随可接受终稿原子提交。实现位于 [src/components/planning/](../../../src/components/planning)，编排入口位于 [src/orchestrator/planning.rs](../../../src/orchestrator/planning.rs)，完整配置与 prompt 位于 [planning.toml](../../../planning.toml) 与 [prompts/planning/](../../../prompts/planning)。

## 设计原则：延迟判断、尽量少预测未来

规划与创作模块新增字段、提示词或新玩法时，统一遵循「**上游只忠实记录当前前提，情境判断延迟到拥有实时现场的下游**」：

- **不提前预判适用场合或失效清单**：生成阶段不要预测未来的具体触发场合、在场人数、地点或失效条件（如 `Setups` 不设 `trigger_window`、`Wish` 否决静态 `location_scope` 与 `timing_cue`）。只要原文或当前事实本身给出了明确的客观时间约束（如 `earliest_time`），交由程序时钟处理休眠与唤醒；其余“此刻合不合适提起、如何自然接入、前提是否已经失效”全部交给掌握实时上下文的下游（`Events`、`WishGate`、`Payoff`、`Writer`）动态判定。
- **只给前提与起手，不预演后续链条**：提案（`Direction`、`Setups`、`Opening`、`Environment`、`Wish`）只描述可感前提或单轮起手，不提前写死多轮发展、回收桥段或玩家回应。
- **用下游收敛兜底，不用上游硬筛堵死**：为避免“怕下游误触发就把上游条件写死导致永不命中”，对动态放行或回收落空设计显式收敛机制（如 `Payoff` 四路阶梯退避与轮转、`Wish` 未采纳上限），由实时反馈控制重试节奏，而非在生成期叠加脆弱的前置猜测。

## 识别与事实边界

- **后验识别 vs 本轮门控**：`Persona`、`Interaction`、`Events`、`Relationships` 与 `Characterizations` 严格只看已提交历史，未提交的玩家本轮输入不作为已发生事件的证据（前四项可在交互式空闲期提前预热）。`Background`、`Coupling`、`TurnTone`、`EnvironmentGate`、`WishGate` 与 `InputConstraints` 读取本轮输入，处理在场变化、必须回应对象（`required_actors`）、新介入禁止理由与被玩家明确拒绝的待回收伏笔；其中 `Background` 对非跳时轮的出入前台做对称边界校验（入场须在 `visible` 给出依据；离场须分流至当轮可感知离场 `visible` 或仅用于校验边界、不投影下游的 `offscreen_exits`，禁止静默移出前台），并在持久化状态中为每名离屏人物维护本次离屏段的时间锚点与推进轨迹（重入前台或明确跳时清零、同值回写去重不刷新更新时间），仅投影给 `background_update` 自身用于按累计经过时间推进离屏活动、基于独立轨迹做反事实入场评估，并与 Writer 及 `provenance_authority` 协同执行新入场人物的听闻边界。
- **只增历史前缀、显式 `HistoryPolicy` 与逻辑窗口解耦**：所有规划识别、门控与创作任务统一接收按已提交回合顺序组织的规范只增对话前缀（`HistoryEntry`，以 `Turn {seq}` 逐条追加），并通过各自显式声明的 `HistoryPolicy`（`"full"` 或 `{ compaction_limit, retain_turns }`）取代旧的 `input_windows` 逐轮滑窗；其中 `Background` 直接读取已提交对话历史、不再维护单独的内部事件账本，并支持后端无关的 `prefix_scope` 以在支持后端上复用共享前缀。对需要限定近期分析范围的识别任务，逻辑分析窗口与物理压缩前缀彻底解耦（通过 `required_from_entry_id` 保证压缩不裁掉所需轮次，启动期校验 `retain_turns >= 逻辑窗口`），物理前缀中早于逻辑窗口的轮次仅作前情背景参考、不直接触发判定：
  - `Persona` 按 `metric_window` 与已提交 `foreground` 范围判定活跃侧面（并按游标补认未识别轮次的 `appearances`）；
  - `Relationships` 按 `opportunity_window` 判定当前关系机会与证据（并按游标补认未识别轮次的 `realization_turns`）；
  - `Characterizations` 按 `metric_window` 与有效方向判定候选前提。
- **方向是提案，正文是唯一事实源**：`Direction` 是给 Writer 的待演出提案，演出后转入历史记账不再持续施压；单个 NPC 至多属于一个 live direction（含作为必要 counterpart 的占位），总活跃发起人数受 `max_direction_actors` 限制。系统不再维护单独的 `ActualEvent` 内部事件账本，所有下游（包括 `Background`、`Setups`、`Events`、`Payoff`、审校与 Writer）均直接以已提交正文历史为事实依据。
- **精简后的 `Events` 核验与伏笔生命周期**：`Events` 专注于针对已提交正文的 `T+1` 轻量核验，包括活跃 `Direction` 的证据与退出状态、`Hook` 的确立/就绪/回收/失效判定（携带每条伏笔的 `created_at` 与当前已提交时间对照；对已确立且带有未来 `earliest_time` 的伏笔在到点前自动按时钟休眠，不发往 `Events`，待已提交时间抵达 `earliest_time` 后自动唤醒；同时依据伏笔是否依附于当场/当前时段还是具长期约束力区分瞬态与持久伏笔的失效证据尺度），以及上一轮反应式吐槽、连续笑点、外生环境与愿望的落地核验。上一轮提案态（`Proposed`）但未被正文写出的伏笔永不按时钟休眠，会在下一轮核验时自动失效，不占用活跃伏笔池容量；若上一轮已选 `Payoff` 未在正文实际回收或失效，也在 `T+1` 核验中自动记录一次阶梯退避。

## 活动许可、普通选角与降重

- **直接互动 vs 一般场合**：`Interaction` 将至少两名角色实际相互参与的直接互动记为 `activities`，把同处一室、各自做事或仅提出邀请但尚未开始的情形归为 `scenes` 或事件请求。仅当直接互动包含玩家时适用玩家活动保护；方向与活跃 facet 不再产生整个人物硬保护。
- **活动释放曲线**：直接互动通过最小/最大合理时长上的对数均匀曲线按独立速率（普通活动 vs 玩家活动分开配置）计算条件释放概率与被接近权重；场合计时与离场抽签使用基准曲线。活动与场合通过显式索引沿上一提交边界延续，参与者与事件变化时开启新计时。
- **候选视图不改写事实**：识别得到的原始在场与资格事实原样保留；活动许可与场景范围（`stays_in`）只收窄选角候选视图（不可主动发起但在场者仍可被接近）。
- **普通抽签压力与对象偏置**：仅实际进入普通抽签时累加回合与剧情时间压力并计算触发概率，被冷却、禁止或高优目标挡住时不加压也不补发；成功安装普通方向后重置压力与冷却。角色抽签等权，侧面按近期正文**实际出现次数**降权（选中未写出不计入；多角色共享侧面按跨角色全局出现轮次降重，避免同一共享侧面在多名角色间轮流高频触发）。命名对象权重支持等权（`uniform`）或核心搭档偏置（`core_partner_bias`，按配置配对与玩家开关在合法对象数 >4 时赋予核心对象固定目标占比，仅作采样权重、不代表故事关系）。
- **确定性随机流**：本地抽签种子只绑定显式种子/分支根、上一提交回合与本轮输入，与 prompt 文本、请求渲染和诊断结构完全解耦。

## 人物特质与独立关系取向

- **人物特质（Characterization）**：位于普通选角与方向安装之间的 `actor-local` 表现层（目录见 [drama-characterizations.json](../../../prompts/drama-characterizations.json)）。选角确定 `(actor, facet, 合法对象集)` 后，若存在适用目录候选则延迟结算：由模型按已提交证据判定哪些候选成立，再按显式偏好概率在适用对象与全量合法对象间落定最终对象并一次性安装方向，避免提前释放旧占用。
- **独立关系取向（Relationships）**：无需先抽中人物或普通 facet，针对[关系动机组目录](../../../prompts/relationship-groups.json)跟踪“存在可感知刺激但正文尚未自然写出某段关系动机”的累计机会数。每轮先消费新提交正文中的实际实现证据清零（自然写出同样清零），再在排除本轮普通人物特质已覆盖的组后按累计机会概率抽取至多一条本轮一次性取向。它不创建 `Direction`、不占方向容量、不跨轮延续；同类多维关系（如香草对巧克力的一般相伴、欣赏可爱与恋爱亲昵）分组独立累计，避免互清。

## 创作提案与七级调度优先级

在非强耦合且未被本轮输入禁止新介入时，单轮至多选择一个主创作目标，按以下**唯一权威顺序**互斥调度：

`ComedyEscalation` > `ReactiveComedy` > `高压普通抽签（含 FacetComedy）` > `Payoff` > `Environment` > `WishSurface` > `普通抽签（含 FacetComedy）`

- **Setups（提交后空闲预热）与 Payoff**：`Setups` 与 `ActualEvent` 解耦，改为在回合提交后的空闲预热阶段异步运行：仅当当前活跃伏笔数与定时休眠伏笔数均低于各自上限、且最新已提交回合尚未扫描时触发，输入中分别携带 `active_hooks` 与 `scheduled_hooks` 以便去重防拆条，直接扫描最新已提交正文（`target_turns`），保持回合无关的固定输出 schema 以复用单会话前缀缓存，并在语义校验边界严格绑定 `existing_evidence.turn ∈ target_turns`（防止倒挖旧回合）。每条伏笔仅记录忠实前提 `detail`、定时休眠锚点 `earliest_time` 与 `existing_evidence`（不预设未来触发场合），支持双轨产出：既筛选一次性可结算的已有未了挂念（过滤持久性格偏好/固定习性），也保留 `existing_evidence = null` 新增现场微细节（进入 `Proposed` 态供下轮 Writer 选写），并在下一兼容回合的 `Events` 核验之后原子合入、避免新伏笔同轮立即回收；当某轮 `Setups` 未产出可用伏笔（`candidates` 为空）时，该预热尝试在随回合提交结算时主动失效其物理会话并关闭句柄，避免空数组范例污染后续线性会话复用（防止轻模型连续空转锁死）。`Payoff` 仅在当前 `foreground` 至少包含一名非玩家 NPC 时参与调度（避免玩家独处时触发必败调用并误伤退避），统一复用规范 `HistoryEntry` 前缀与自身 `HistoryPolicy`，并在动态任务载荷中携带自包含的伏笔视图（含 `detail`、`earliest_time` 及去重后的 `evidence` 轮次编号）；四类回收落空路径（`Payoff` 返回空候选、审校 `CurrentProposal` 否决、Writer 下一轮未实际演出、以及 `InputConstraints` 玩家拒绝）统一进入显式阶梯退避（玩家拒绝同时降回 `Established` 并采用独立退避阶梯）并按 `(payoff_miss_count, ready_since, created_turn, id)` 轮转，且**不自动删除玩家已见伏笔**；当非回收回合产生新的已提交证据时自动清零退避计数。当普通抽签压力达到高压阈值时，普通抽签优先于 `Payoff`（且普通 `Payoff` 触发时仍照常累加普通压力），防止 ready hook 长期存在导致普通选角饿死。
- **Facet 喜剧**：目录中标记 `comedy_eligible = true`（仅保留强喜剧侧面，轻喜剧日常侧面留由正文自然演出）的新选中侧面参与独立喜剧抽签，并受共享 `TurnTone` 门控（`RomanticIntimacy` / `QuietComfort` / `SeriousCoordination` 下静默）；命中且属于泛化对象池且无人物特质的槽位自动解锁为 `Solo`，避免盲抽旁观者顶掉其原有方向。多命中合并生成一批候选并等权抽一条；默认关闭前置喜剧审校，由初稿后审校/终验把关。
- **共享回合基调（`TurnTone`）、轻重喜剧分层与连续笑点（`RunningGag`）**：无活跃连续笑点且侧面喜剧、反应式吐槽、外生环境或人物愿望任一启用时，由共享 `TurnTone` 统一判定本轮基调（保护类 `RomanticIntimacy` / `SeriousCoordination` / `QuietComfort` 优先，其余区分为强喜剧引子 `Riffable`、日常轻松拌嘴 `LightBanter` 与平缓推进 `RoutineNeutral`）：仅 `Riffable` 触发反应式强喜剧（按概率触发，不建 `Direction`、不占方向容量），`LightBanter` 将轻喜剧归还正文自然演出；同时 `RomanticIntimacy`、`SeriousCoordination`、`Riffable` 与 `LightBanter` 在本地推进中确定性拦截外生环境与待机愿望。反应式吐槽在 `Background` 终态结算后叠加终态在场与转场过滤（若任意 `required_actors` 已离屏，或 `required_actors` 为空且本轮发生玩家离场/跳时，则跳过；放行时仅保留终态在场的 `pending_requests`）。强喜剧包袱核采用三拍结构（`buildup` 蓄势路径 → `punch` 具象爆点锚点 → 可选 `aftershock` 爆点后破防反呛／吐槽补刀），支持在支点不足时主动留空 `[]`，由 Writer 按自然声线与递进节奏演出；带 `volley` 敞口且具笑点前提的反应式强喜剧或 `multi_beat` 喜剧可立项 `RunningGag`（`single_beat` 强制 `closing` 当拍收束），独立于方向生命周期跨轮阶梯加码；`T+1` 由 `Events` 核验是否实际演出，达到弹性软上限后非玩家主动续接不再加码，达到硬上限仅允许收束或放弃。
- **环境多样性（Environment）**：`EnvironmentGate` 区分场景初入（`Entry`，不受冷却与压力约束）与场中变化（`MidScene`，走压力与冷却曲线），并与共享 `TurnTone` 拦截结果协同决定是否抽签；命中后抽定日常/奇趣偏离档位并生成极简现场状况与感官锚点；命中环境变化时跳过本轮普通选角，不修改普通压力，并在 `T+1` 核验后才记入防重窗口与冷却。
- **待机人物愿望（Character Wish）**：将“空闲期低频蓄水”与“线上动态浮现”解耦（设计取舍见[愿望决策记录](../decisions/character-wish-proposal.md)）。空闲期当待机池未满且冷却允许时，本地先确定性抽定 `(owner, facet, preferred_partner)`（其中 `facet` 复用近期正文实际出现与愿望去重窗口降权，多角色共享侧面跨角色按全局 `facet_id` 计次）再由后台生成一条具体小企划并暂存内存，待兼容回合原子入池；线上仅当存在发起人位于当前 `foreground` 的待机愿望时才调用 `WishGate`，由其对每条待机愿望逐一输出分类结论（`ActNow` / `MentionAhead` / `OwnerOffscreen` / `BusyOrBlocked` / `PremiseMismatch` / `Expired`，类型层杜绝合格与过期重叠并消除空数组自模仿），再叠加共享 `TurnTone` 确定性拦截与终态在场校验；压力抽中后直接投影给 Writer（零 Batch-2 创意延迟），`T+1` 核验落地后即转为 `Realized` 并自然汇入已提交正文与后续 `Setups → Payoff` 伏笔闭环，未落地则退回待机池直至达到未采纳上限过期。

## 拒绝反馈与信息隔离

- **提案否决**：审校与终验可引用本轮提案（含喜剧、环境与愿望）提出 `CurrentProposal`（仅放弃本轮表现）或 `FuturePlan`（记录未来约束或永久使对应愿望/连续笑点退出）否决。返修时移除被拒提案并注入必修前提，绝不重抽或重调创意模型；拒绝表现不删除已提交历史或合法 hook。
- **元信息隔离**：内部规划字段、目录标识、抽签权重与随机抽签日志（`facet_comedy` 等仅留本地诊断）、偏离档位、退役方向索引、伏笔退避计数/时限、感知依据、离屏计时与轨迹历史（仅 `background_update` 可见，Review 仍只见当前位置与动作）、非可见离场校验记录（`offscreen_exits`）及过期提案否决均严禁投影给无权限的下游模型；`InputConstraints` 仅接收就绪态（`Ready`）伏笔；审校、Writer、重复修正与 Options 各自只见其业务所需的最小投影，具体可见性矩阵以 [tests/projection_matrix.rs](../../../tests/projection_matrix.rs) 为准。

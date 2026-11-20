# 待机人物愿望（Character Wish）设计提案

状态：已实现（2026-11-20）。当前已实现行为、配置、持久化迁移与 CLI 可观测性分别以[创作、喜剧与环境提案](../behavior/creative.md#待机人物愿望character-wish)、[识别、方向与普通选角](../behavior/planning-and-casting.md)、[显式配置与装配](../architecture/configuration.md)、[持久化与分支边界](../architecture/persistence.md)、[存储迁移参考](../usage/storage-migrations.md#v28-待机人物愿望状态)、[运行时架构](../architecture/runtime-architecture.md)与[命令行与交互](../usage/cli.md)为准。

> 阅读语境：本文记录“待机人物愿望”机制的问题动机、实证依据、设计取舍与目标契约，作为已采纳的设计决策留档。

## 1. 背景与问题

2026-11-12 移除通用独立 `drama_opening` 后，系统将日常互动交给 Writer + `Direction`，并陆续补齐了喜剧包袱（`comedy` / `reactive_comedy` / `comedy_escalation`）和外生环境变化（`environment_design`）。对比移除前后的两条真实长游玩主线（`la-soleil-sunday` 195 轮 vs `la-soleil-friday` 259 轮），可以观察到两组明确事实：

1. **常规事件推进与续航并未受损**：新事件产出率、事件跨度与返修率保持稳定；在控制住 `counterpart = NPC` 抽签后，Writer 转化纯 NPC 互动的能力也未退化（45% vs 50%）。
2. **真正丢失的是“角色自主的具象小企划/个人愿望”，并连带削弱了 `setups / payoffs` 的长线原料**：
   - 旧 `drama_opening` 时代常主动种下带具体目标和记忆点的个人支线（如椰子搭毛毯城堡、草莓学做锦玉羹、枫在水族馆记旋律便签），这些事件结束后又被 `drama_setups` 提炼成高质量长跨度 `Hook`，几十轮后由 `drama_payoff` 回收成动人回响。
   - 移除后，长线事件明显收束到“当前工序细分 + 围绕玩家的轻量互动”，而 `setups / payoffs` 本质上是向后看的“延时回声器”，当上游关闭事件多为细碎工序（折纸盒、洗滤网、取预订蛋糕）时，下游也难以凭空产生跨时段生活惊喜。
3. **关键路径延迟约束**：当前 `DramaCreation` 阶段已经受限于喜剧系列（`argon-low` 单次 10–30s），不能再把“同步现场构思一个通用开端”重新塞回用户提交后的关键路径。

因此，目标是在**不增加线上关键路径等待、不重演老 `drama_opening` 硬打断主线**的前提下，为角色恢复“心里本来就惦记着的一件具体小事”。

## 2. 核心思路与明确取舍

核心设计是**将“后台低频构思愿望”与“线上动态判断浮现”彻底解耦**：

- **空闲期蓄水（0 线上延迟）**：在上一轮提交完成后、等待玩家输入的空闲期，像现有 `prewarm` 一样在后台低频补充待机愿望池（使用 `argon-low` 或 `neon-low` 保证创意上限，耗时对玩家无感）。
- **线上动态门控 + 直接投影 Writer**：每轮在 Batch-1 并发运行轻量 `WishGate`（`hydrogen-low`）判断哪些待机愿望适合在当前回合浮现；命中后直接把愿望投影进 `WriterBrief`，不再调用 `Opening` 生成模型，由 Writer 贴合 `current_input` 自然引出。

### 明确不做的事与已验证取舍

| 备选方案 | 结论 | 依据 |
| --- | --- | --- |
| 静态 `location_scope` 过滤 | **不采用** | 会误杀跨场景提前提起/预约（如逛商场时香草顺口说回家想午睡、时雨约午后给草莓量尺寸缝秋装）。动态 `WishGate` 在 6 组真实切片测试中 6/6 准确区分了 `act_now`、`mention_ahead` 与应拦截的强互动场景，均值 ~7.5s 且与 Batch-1 并行。 |
| 单独增加 `concrete_anchor` 道具字段 | **不采用** | Writer A/B 对照表明，单独列出道具清单会诱发 Writer 凭空掏出前文未建立的私有物件（触发 `provenance_authority` 风险）或照单念道具；只给精炼具体的 `wish` 文本已足够自然展开细节且零越界。 |
| 放任 LLM 自由选择角色与切面 | **不采用** | 无引导生成测试中，模型 100% 扎堆选固定组合（枫→桂、香草→巧克力、草莓→红豆），且题材严重塌缩（香草 6/6 全是鲸鲨/深海鱼、枫 6/6 全是红茶/编曲、草莓 5/5 全是和菓子）。必须由本地代码先抽定 `(owner, facet, preferred_partner)`。 |
| 将 `Wish` 绑定到 `Direction` 或混入 `Hook` 表 | **不采用** | `facet` 仅作生成时的只读灵感种子，不占用 `max_direction_actors`、不走 `Direction` 的 `realized` 核验；`Hook` 要求锚定已关闭事件与已提交证据，与“尚未发生的向前主动起意”契约相反，二者保持独立并形成上下游接力。 |
| 排除全部亲密/恋爱类 `facet` | **不采用** | 种子生成测试验证，只要 prompt 禁止空泛的即时“求摸头/抱抱/夸奖”并要求具体情境/活动企划，亲密类 facet 能稳定产出高质量支线（如清晨钻被窝赖床讨早安吻、午后共裹薄毯午睡、晚上打烊后邀嘉祥一起泡澡）。 |

## 3. 数据模型与状态生命周期

在 `DramaState.creative` 中新增独立状态字段（通过新版本存储迁移初始化为空，不破坏既有存档）：

```rust
pub enum WishStatus {
    Dormant,   // 待机中，可参与 WishGate 评估
    Surfaced,  // 已在本轮选中并投影给 Writer（暂态，随提交或 T+1 核验结算）
    Realized,  // T+1 终稿确认已提起/展开，后续交由 ActualEvent 接管
    Expired,   // 超龄、被 Gate 判定过时/已自然发生、或遭 FuturePlan 否决
}

pub enum WishSurfaceMode {
    ActNow,       // 当前场所、气氛与在场人允许直接起手去做
    MentionAhead, // 当前不在实施地或搭档离屏，但适合顺口提起、预约或商量
}

pub struct CharacterWish {
    pub id: String,                        // 如 "wish_<turn>_<seq>"
    pub owner: String,                     // 发起角色（非玩家）
    pub facet_id: String,                  // 生成时使用的只读灵感切面 ID（仅供降权与诊断，不投影给 Writer）
    pub preferred_partner: Option<String>, // 可选搭档（可为 NPC 或玩家；None 表示独自心愿）
    pub wish: String,                      // 一句话具体愿望/小企划（≤55 字）
    pub origin_turn: usize,                // 纳入世界状态时的轮次
    pub status: WishStatus,
    pub surfaced_turn: Option<usize>,
    pub closed_reason: Option<String>,
}

pub struct SelectedWish {
    pub wish_id: String,
    pub surface_mode: WishSurfaceMode,
}
```

配套记账字段保存在 `CreativeState` 中：
- `wishes: Vec<CharacterWish>`：当前 `Dormant` 愿望（受 `max_dormant_wishes` 上限约束）及近期归档历史（供 `recent_wishes` 滑窗避重与诊断）。
- `selected_wish: Option<SelectedWish>`：本轮选中待投影给 Writer 的愿望。
- `wish_pressure: f64` 与 `wish_cooldown_remaining: usize`：与 `Environment` 同构的压力与浮现冷却状态。
- `last_wish_generation_turn: Option<usize>`：控制后台蓄水最小间隔。

### 状态转换规则
1. **入池**：空闲后台生成的候选愿望仅在下一正式 turn 原子提交且 `Boundary` 匹配时合入 `wishes`（`status = Dormant`）。
2. **浮现**：本轮选中某条 `Dormant` 愿望时，设置 `selected_wish = Some(...)`，不直接修改历史事件。
3. **审校否决（本轮返修）**：
   - `RejectionScope::CurrentProposal`（本轮时机不合适）：清空 `selected_wish`，愿望保持 `Dormant` 留待后续时机。
   - `RejectionScope::FuturePlan`（前提与世界事实永久冲突）：清空 `selected_wish`，并将该愿望置为 `Expired`。
4. **`T+1` 核验与交接**：
   - `drama_events` 在 `T+1` 核验 `facts.wish_performed: bool`（仅当上轮存在 `selected_wish` 时要求非空判断）。
   - 若 `wish_performed == true`：将对应愿望置为 `Realized`，重置 `wish_pressure = 0.0` 并设置 `wish_cooldown_remaining = surface_cooldown_turns`。**愿望自身生命周期就此结束**，正文已提起/展开的具体事项由 `drama_events` 自然记为一条 `ActualEvent`，后续答应、推迟、展开、完成与 `setups / payoffs` 伏笔提取全部走既有事件账本。
   - 若 `wish_performed == false`：清空 `selected_wish`，愿望退回 `Dormant`（不重置压力与冷却），但累计一次未采纳计数，达到上限后自动 `Expired` 避免死循环占用槽位。
5. **自然过期**：`WishGate` 返回的 `expired_wish_ids`（正文已自然发生或前提过时）以及超过 `max_dormant_turns` 未浮现的 `Dormant` 愿望，在推进时置为 `Expired`，为蓄水池腾出名额。

## 4. 后台蓄水机制（`PlanningTask::WishGeneration`）

### 4.1 触发与原子边界
- 挂接在交互式等待用户输入期间的 `prewarm` 调度入口（见 `src/orchestrator/prewarm.rs`），在 `prewarm_world_recognition` 之后或同阶段异步启动。
- **触发条件（全部满足才发请求）**：
  1. `drama_designer.enabled && event_designer.wish.enabled`；
  2. 当前待机数低于 `target_pool_size`，并且为待核验愿望预留回池空间后仍有空位；
  3. 距 `last_wish_generation_turn` 已满 `generation_cooldown_turns`（或首次池空）。
- **原子性保证**：
  - 后台调用记录为独立 `AttemptKind::Prewarm` 审计尝试，**绝不在用户提交前直接修改持久化 `DramaState`**；
  - 完成的结果绑定当前 `Boundary` 暂存在内存槽位；下一次正式 turn 提交时校验 `Boundary` 一致后原子合入 `DramaState`；
  - 若玩家输入极快导致后台任务尚未完成，**绝不阻塞本轮执行**，直接忽略本次未完成结果（或保留供下一边界检查）。

### 4.2 三元组 `(owner, facet, preferred_partner)` 确定性抽签
由本地组件按独立随机流标签（如 `wish-seed-v1`，与普通选角解耦）先抽定目标，再交由 LLM 创作：

1. **`owner`（非玩家角色）**：排除当前已有 `Dormant` 愿望的角色；按角色最近获得愿望的间隔/稀疏度加权，避免角色扎堆。
2. **`facet`**：从该角色在 [drama-facets.json](../../prompts/drama-facets.json) 中显式标记为 `wish_eligible = true` 的切面里，按 `appearances` 与 `recent_wishes` 中该切面的近期使用次数降权抽取（保留可具象为情境企划的亲密类切面，排除纯被动/突发反应切面如 `maple_5`、`cinnamon_3`、`fraise_attention`）。
3. **`preferred_partner`**：复用 `counterpart_selection` 权重算法，但使用 `event_designer.wish.partner_selection` 下的**独立显式配置**（如 `core_partner_bias`、`core_share = 0.25`、`include_player = true`、`allow_solo = true`），在**全员名册**（而非当前 `foreground`）上抽取。按 8 名 NPC + 1 名玩家计算，约 78% 落在非玩家（姐妹搭档 ~22%、其他 NPC 跨组合 ~44%、独自 `Solo` ~11%），约 22% 落在玩家。

### 4.3 生成输入与防重约束
- 输入：`scene`、`current_time`、最近已提交正文窗口（`history_window`）、`recent_events`、`active_hooks` 摘要、`recent_wishes`（最近 `dedup_window` 条未过期与近期归档愿望摘要）、以及本地抽定的 `target: { owner, facet: { id, description }, preferred_partner }`。
- 输出 Schema：`{ wish: String, why_now: String }`（`why_now` 仅用于后台构思与 `:debug` 诊断，不投影给 Writer）。
- Prompt 硬红线：紧扣 `target.facet`；亲密类切面必须具象为明确情境/活动企划，禁空泛求摸头/抱抱/夸奖；禁常规店务/家务；禁捏造未发生前史与私有特殊物件；禁现代职场/工程/量化黑话。原型压测验证，在将角色最常见套路写入 `recent_wishes` 后，`argon-low` 6/6 成功绕开并产出新题材（单条约 8–11s）。

## 5. 线上动态门控与浮现（`PlanningTask::WishGate`）

### 5.1 Batch-1 并行门控
- 与 `background_update`、`activity_coupling`、`reactive_gate`、`environment_gate`、`input_constraints` 在 `recognize_world` 阶段并发执行。
- **零开销跳过条件**：若 `dormant_wishes` 为空、存在活跃/待核验 `RunningGag`、或 `wish_cooldown_remaining > 0`，则直接不发起 `WishGate` 请求。
- 输入：`scene`、`current_time`、`foreground`、`current_input`、最近已提交回合窗口、`dormant_wishes`（仅传 `{ id, owner, preferred_partner, wish }`）。
- 输出 Schema：
  ```json
  {
    "eligible_wishes": [
      { "id": "wish_12_1", "surface_mode": "act_now | mention_ahead", "reason": "..." }
    ],
    "expired_wish_ids": ["..."],
    "prohibition_reason": "string | null"
  }
  ```
- **代码侧硬校验**（防止模型越界）：
  - `id` 必须属于当前 `dormant_wishes`，且 `eligible` 与 `expired` 不可交叠；
  - `owner` 必须属于最终 `foreground`；
  - `surface_mode == ActNow` 且 `preferred_partner` 为 `Some(p)` 时，`p` 必须属于最终 `foreground`；`MentionAhead` 仅要求 `owner` 在场。

### 5.2 调度优先级与抽签
- 在 `!strongly_coupled()` 且 `events_block_new_reason.is_none()` 时，扩展现有 `CreativeTarget` 互斥优先级：
  `Payoff > ComedyEscalation > Environment > WishSurface > 普通 Direction（含 FacetComedy） > ReactiveComedy`
- 当 `payoff.is_none() && escalation.is_none() && environment.is_none()`、`wish_cooldown_remaining == 0` 且 `WishGate` 返回非空合法 `eligible_wishes` 时：
  - 累加 `wish_pressure += turn_pressure + minutes.min(minute_cap) / minutes_per_pressure`；
  - 按 `(wish_pressure / probability_divisor).min(1.0)` 抽取是否本轮浮现；
  - 命中后在合法 `eligible_wishes` 中等权抽取 1 条，生成 `CreativeTarget::WishSurface`，并**跳过本轮 `draw_ordinary`**（不修改普通方向压力与冷却）。
- 选中后**不调用任何 Batch-2 创意模型**，直接将只读视图投影进 `WriterBrief`：
  `{ owner, preferred_partner, surface_mode, wish, contract }`（剥离内部 `id`、`facet_id`、`why_now`）。

## 6. 审校否决与 `setups / payoffs` 联动

1. **审校与重复控制**：
   - `ProposalCatalog` 新增 `wish:<id>:turn-<n>`，纳入 `audits`、`verification` 与 `RepetitionView::pending_opening_references()`。
   - Writer 投影契约明确：若与当前事实、人设或玩家输入存在真实冲突，事实与玩家边界优先，允许延后或放弃；禁止捏造前史物件。
2. **与 `setups / payoffs` 接力**：
   - `Wish` 本身不直接创建 `Hook`；
   - 仅当终稿落地并在 `T+1` 成为 `ActualEvent`、后续自然展开并关闭后，由既有 `drama_setups` 从该事件提取长跨度 `Hook`，再经 `drama_payoff` 回收，形成 `Wish -> ActualEvent -> Setup -> Payoff` 的低耦合闭环。

## 7. 显式配置契约

严格遵守[配置与装配](../architecture/configuration.md)的显式独立配置规则（无默认值、无隐式继承、无空串/0 哨兵）：

1. **`prompts/drama-facets.json`**：每条 facet 显式新增必填字段 `wish_eligible: bool`（与 `comedy_eligible: bool` 同构，不向 Writer/审校 brief 泄漏）。
2. **`planning.toml`**：
   - `[planner.input_windows]` 新增 `wish_gate`（推荐 `6`）；
   - `[planner.instructions_files]` 新增 `wish_gate = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/wish-gate.md"]`；
   - 新增 `[drama_designer.event_designer.wish]`（显式包含 `enabled`、`target_pool_size`、`max_dormant_wishes`、`max_dormant_turns`、`max_unperformed_attempts`、`generation_cooldown_turns`、`surface_cooldown_turns`、`dedup_window`、`turn_pressure`、`minute_cap`、`minutes_per_pressure`、`probability_divisor`、`recent_events`、`history_window`、`timeout_seconds`、`instructions_files`）；
   - 新增独立 `[drama_designer.event_designer.wish.partner_selection]`（显式声明 `mode`、`partner_pairs`、`include_player`、`core_share`、`allow_solo`）。
3. **`runtime.toml`**：
   - 新增 `[planning.wish_generation]`（推荐 `antigravity` / `gemini-4-argon-low` 或 `gemini-4-neon-low`，`reasoning_effort = "low"`，`thinking = "backend"`）；
   - 新增 `[planning.wish_gate]`（推荐 `antigravity` / `gemini-4-hydrogen-low`，`reasoning_effort = "low"`，`thinking = "enabled"`）。

## 8. 可观测性与 CLI 支持

与能力实现在同一提交中交付：
- **Stage 记录**：`drama_wish_generation`（记录在 `AttemptKind::Prewarm` 中，含完整动态 `input`、`Usage` 与 `ModelMetrics`）与 `drama_wish_gate`（记录在 turn `GenerationStage` 中）；本地三元组抽签与浮现抽签记录进 `drama_draw` 诊断 JSON。
- **`:debug config`**：展示 `wish` 开关、池容量、冷却/压力窗口、独立 `partner_selection` 策略，以及 `planning.wish_generation` / `planning.wish_gate` 的 `backend:model` 绑定。
- **`:debug attempt`**：可读中文渲染 `drama_wish_gate`、`drama_wish_generation` 与本地愿望抽签/过期原因。
- **`:debug drama`**：在现有 drama 摘要与子视图中展示当前 `Dormant` / `Surfaced` / 近期 `Realized` / `Expired` 愿望列表（中文摘要优先，支持原始 `json` 查看）。

## 9. 分阶段实施与验证计划

1. **阶段 A（配置、目录与数据模型）**：扩展 `drama-facets.json`（`wish_eligible`）、`planning.toml` / `runtime.toml` 配置校验、新增 `Wish` 数据结构与存储迁移（含离线迁移单测）。
2. **阶段 B（核心领域逻辑）**：实现确定性三元组抽签、`WishGate` 校验与 `CreativeTarget::WishSurface` 调度、Writer 投影、`ProposalCatalog` 否决回滚与 `drama_events` 的 `wish_performed` 核验，补齐单元测试与 fake runtime 集成测试。
3. **阶段 C（空闲 Prewarm 接入与 CLI 可观测性）**：在 `Orchestrator` 中接入空闲后台 `WishGeneration` 与 `Boundary` 原子合并，补齐 `:debug config / attempt / drama` 展示，并同步更新 `docs/behavior/creative.md`、`docs/architecture/configuration.md`、`docs/usage/storage-migrations.md` 与 `docs/usage/cli.md`。
4. **验收标准**：
   - 正常回合未命中或处于冷却时，`WishGate` 零调用；命中时因与 Batch-1 并行，整体规划延迟无明显回归；
   - `Ctrl+C` 取消或分支切换时，后台未合并的愿望不污染原 `Boundary` 或其他分支；
   - 真实多轮会话中可稳定产出跨组合、非纯贴贴的角色支线，并在展开关闭后自然喂出 `setups / payoffs`。

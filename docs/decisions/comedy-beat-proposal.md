# 结构化喜剧包袱核、侧面喜剧资格与泛化对象解锁提案

状态：**已批准并实施**。本文历史读取迁移边界已由[显式持久数据迁移](explicit-data-migration-proposal.md)替代。当前契约维护在 [Drama 规划](../behavior/creative.md#facet-喜剧机会)、[配置设计与迁移](../architecture/configuration.md)、[持久化](../usage/storage-migrations.md#v23-结构化喜剧包袱核与旧-opening-清理) 与 [命令行](../usage/cli.md)；以下保留采用时的动因、依据、变更范围与验证要求。

> 阅读语境：本文作为决策记录保留采用时的需求、替代方案、实验依据和验证限制；下文的“现行”“拟议”“本次”均指该决策形成时，不能将历史方案全文用作当前契约。当前行为以状态说明链接的维护文档为准。
>
> 本文当时排除的反应式入口与多拍机制后来已由 [反应式与多拍连续回](reactive-multibeat-comedy-proposal.md) 采用；单拍包袱核及输入投影随后由 [双模态喜剧节拍](comedy-climax-and-projection-proposal.md) 更新。

本次提案仅覆盖已完成离线实测验证的四项核心改动，**不包含“玩家输入触发的反应式吐槽入口”与“多拍连续回加码机制”**（这两项需后续另行实验评估，不在本次范围内）。

---

## 1. 需修订的现行规则与具体痛点

现行 [Drama 规划](../behavior/creative.md#facet-喜剧机会) 与生产配置包含以下设计约束，在实际运行与受控重放中暴露出四处耦合瓶颈：

1. **半截引子载荷约束（需修订规则 1）**：现行规则要求 `comedy` 与 `payoff` 共用 `Opening { beginning, new_details, actors, selection_actors, unresolved }` 载荷，`beginning` 仅提供至多 80 字的起手引子，明确禁止包含后续反应链或接招落点（“共享 `Opening` 内容载荷保持不变……没有采用完整反应链”）。
   - **实际不足**：日常群像轻喜剧（如一本正经的歪理升级、同伴冷面拆穿、双子顺竿爬合流、老实人当真配合）的笑点恰恰成立在“起手错位 → 搭档接招/反杀”的互动关系中。仅给半截起手动作时，规划端退化为摔跤、听岔、举错物件等干瘪由头，正文端缺乏反差支点，难以形成鲜明包袱。
2. **全侧面无差别抽签（需修订规则 2）**：现行规则对所有本轮新选中的 `actor/facet` 一律按 `facet_comedy.probability` 抽取喜剧机会。
   - **实际不足**：侧面目录中包含纯恋爱温存、安静放松犯困、拘谨回避镜头、认真音乐沉浸等非喜剧向侧面。一旦抽中喜剧，模型为完成任务会把温存或放松硬掰成逃工摸鱼、起哄打岔，破坏人物基调与场景氛围。
3. **泛化池随机对象锁定传入喜剧（需修订规则 3）**：现行规则在普通选角安装方向时对 `scene_participant` / `scene_npc` 泛化池先盲抽具体 `counterpart`，命中喜剧后仍要求 `comedy` 与 Writer 围绕该预抽对象展开。
   - **实际不足**：当某角色（如香草 `vanilla_humor` 或时雨 `shigure_3`）在多人场景中被盲抽锁死到正在远处做别事的角色（如喝茶的桂或角落的草莓）时，喜剧规划被迫生拉硬拽无关搭档，错失身边最自然的吐槽役或接招同伴。
4. **串行前置模型与独立审校开销失衡（配置与契约调整）**：现行生产配置由 `gemini-3.8-flash-low` 固定产出 `candidate_count = 5` 条候选，再串行经过 `gpt-6.1-sol` 的 `comedy_review`（必要时再跑 `comedy_revision`），单次喜剧规划串行耗时达 `30–42s`，而前端 `3.8-flash-low` 在造一本正经歪理时仍会漏出字面黑名单外的现代职场/理工词汇，同时严格要求返回恰好 `candidate_count` 条候选也使审慎模型在窄场景下无法只提交少量高把握候选。

---

## 2. 采纳依据与实验结论边界

提案依据两轮基于生产请求构造与验证链路的离线受控对照实验，样本取自真实会话的 6 个代表性多角色回合（起居室看图鉴闲聊、回转寿司聚餐、午间喝茶揉尾、晚餐端菜上楼、大床围枕头城墙、厨房补做水果挞），正文端统一固定为生产配置 `antigravity:gemini-4-argon-low`（含完整原生多轮历史），全流程以固定哈希种子盲抽候选，零人工挑拣：

1. **包袱核契约、弃权行为与对象解锁对照（28 次规划 + 30 次 Argon 初稿）**：
   - 将喜剧提案从 80 字半截 `beginning` 改为单拍结构化包袱核（`setup` + `comic_mechanism` + `foil_or_ally` + `sample_line`）后，`3.8-flash-low` 候选约束一次通过率由 `11/12` 升至 `12/12`（`35/35` 候选合法），`argon-low` 初稿 `12/12` 通过 `TurnDraft::validate`，且在正文中自然展开多角色短句往返，`0/12` 出现呛水套路或捏造前史。
   - **模型无法靠 Prompt 自觉弃权**：将非喜剧侧面（`草莓: shared_comfort`）单独送入新喜剧 Prompt 重复采样 2 次，模型 `0/2` 返回空数组 `[]`，全部强编“躲厨房偷懒被抓包”的违和桥段，证实必须由侧面目录显式声明喜剧资格并在代码层确定性拦截。
   - **泛化对象解锁立竿见影**：解除 `vanilla_humor`、`shigure_3` 等泛化池侧面的随机 `counterpart` 强锁后，原本硬扯远处角色的生硬联想消失，规划自然转向正在互动的核心搭档。
2. **四规划模型同输入横向盲测（48 次规划 + 48 次 Argon 初稿，`96/96` 一次成功，传输重试 `0`）**：
   - 统一采用过滤非喜剧侧面并解锁泛化池对象后的同一批输入（`candidate_count = 3`，允许 `1..=3` 条候选），对比四款规划模型驱动同一 `argon-low` Writer：
     - `antigravity:gemini-3.8-flash-low`：规划中位 `6.5s`（P90 `8.5s`），产出 `32/32` 合法候选（均值 `2.67`）；解锁对象后自然度提升，但全池仍有 `3/32` 漏出字面黑名单外的现代职场/理工词（`防静电保养`、`能量守恒/科学证明`、`工伤抚恤/带薪午觉`），巧思停留在直白顺杆接话。
     - `antigravity:gemini-4-argon-low`：规划中位 `18.2s`（P90 `20.0s`），产出 **`36/36` 合法候选（均值 `3.00`，每批稳定覆盖 3 种不同喜剧机制）**，全池 **`0/36` 现代职场/科技术语漏网、`0` 捏造前史、`0` 抢玩家台词**；驱动 `argon-low` Writer 生成的群像轻喜剧（毒舌冷面定性、哄骗老实同伴、双子合流截胡）最贴合原作语感。
     - `antigravity:gemini-4-carbon-low`：规划中位 `19.0s`（P90 `20.1s`），产出 `36/36` 合法候选，`0/36` 术语违规，多人规则串联工整，综合表现与 `argon-low` 同档，耗时略慢 `0.8s`。
     - `codex-app-server:gpt-6.1-sol`（`medium`）：规划中位 `27.4s`（P90 `32.0s`），产出 `13/13` 合法候选（`11/12` 次仅返回单候选，均值 `1.08`），`0/13` 术语违规；冷面逻辑反杀极精炼，但在 `characterizations` 后串行执行时耗时比 `argon-low` 慢 `9.2s`，且单候选池无备选余量。
3. **结论边界**：上述实验证明了单拍结构化包袱核、`argon-low` 规划模型、显式侧面过滤与泛化对象解锁在真实多角色上下文中的首轮成稿质量与契约稳定性；实验未覆盖跨多轮的连续回自动加码或无新方向时的玩家输入触发吐槽，因此不将后两者纳入本次设计。

---

## 3. 提议的具体变更

### 3.1 独立的结构化喜剧包袱核契约（`ComedyOpening`）与候选验收规则

1. **拆分 `ComedyOpening` 与伏笔回收 `Opening`**：
   - 保持 `Payoff`（`SelectedPayoff`、`ProposalContent::Payoff`）原有的 `Opening { beginning, new_details, actors, selection_actors, unresolved }` 契约不变，不向伏笔回收塞入无关喜剧字段。
   - 为 `PlanningTask::Comedy`、`ComedyReview`、`ComedyRevision`、`Direction.opening`、`ActorDirection.opening` 与 `ProposalContent::Opening` 引入专用的强类型 `ComedyOpening`（及候选包装 `ComedyOpenings { candidates: Vec<ComedyOpening> }`），启用 `#[serde(deny_unknown_fields)]`，不再把结构化包袱压成字符串塞回 `beginning`：
     - `setup: String`：触发包袱的现场具体由头与发起言行（非空）。
     - `comic_mechanism: String`：笑点成立的具体人物错位机制，如一本正经的歪理升级、反向双标、同盟顺竿爬加码、嘴硬拆穿、冷面过度严重化等（非空；要求直写剧中人物的具体逻辑反差，不写相声/编剧学术语）。
     - `foil_or_ally: String`：在场接招人、吐槽役或帮腔同伴的具体反应方向与当拍互动落点（非空；只给互动支点，不锁定逐句长剧本；涉及玩家时只描述可感知触发并留出接话余地，不预定玩家台词、行动、心理或决定）。
     - `sample_line: String`：一句贴合角色声线的核心包袱参考短句（非空；供 Writer 把握语气与笑点重心，不强制逐字照搬）。
     - `new_details: Vec<String>`：本拍顺手带出的相容现场小细节（可为空数组，若提供则每项非空）。
     - `actors: Vec<String>`：参与本包袱的在场人物集合（非空、去重、全部属于 `foreground`，且包含全部命中 `required` 发起人与保留的 `required_counterpart`）。
     - `selection_actors: Vec<String>`：本次喜剧任务命中的发起人物集合（非空、去重、子集于 `actors`，且与命中 `required` 集合一致）。
     - `unresolved: String`：包袱抖响后留给现场或玩家的自然接话口（非空；`single_beat` 必须在当拍完成笑点闭环，不得开启跨轮待办义务）。
2. **候选数量与去重验收规则**：
   - `PlanningTask::Comedy` 的候选数量验收从“必须为空或恰好等于 `candidate_count`”调整为：**允许空数组 `[]`（表示当前现场无合适笑点，回退为无喜剧引子的普通方向），或返回 `1..=candidate_count` 条候选**（JSON Schema 约束 `maxItems = candidate_count`，组件语义校验拒绝 `len > candidate_count`，不因模型少给凑数项而整批报错）。
   - 同一批候选内按 `setup.trim()` 去重后过滤出合法候选并按固定种子等权抽取一条；若有效候选为空，按既有规则记录 `OpeningOutcome::Empty` 并保留原人物方向。
   - `PlanningTask::ComedyRevision` 仍严格要求返回恰好 `1` 条候选，且保持 `actors` 与 `selection_actors` 集合不变。
   - `Payoff` 的候选验收规则保持现状不变。
3. **Prompt 同步**：
   - 更新 [prompts/planning/comedy.md](../../prompts/planning/comedy.md)：定义单拍喜剧闭环（`setup` / `comic_mechanism` / `foil_or_ally` / `sample_line`）、机制多样性要求、禁止现代职场/理工/学术黑话与喝水喷茶套路、保护玩家边界与既有事实，不捏造未发生前史。
   - 同步更新 [prompts/planning/comedy-review.md](../../prompts/planning/comedy-review.md) 与 [prompts/planning/comedy-revision.md](../../prompts/planning/comedy-revision.md) 以匹配 `selected_opening: ComedyOpening` 字段语义（删除旧“最多 80 字引子且不写反应链”描述，保留仅审行动因果衔接与人物/玩家边界、不给笑点打分的职责）。
   - 同步更新 [prompts/nekopara-background-writer.md](../../prompts/nekopara-background-writer.md) 与 [prompts/nekopara-revision-writer.md](../../prompts/nekopara-revision-writer.md) 中对 `directions_by_actor[].opening` 的说明：明确它是可选的当拍喜剧包袱核提案，采用时围绕其具体由头、反差机制与接招方向自然成文，`sample_line` 可化用而不必死板照抄，与事实、人设或玩家输入冲突时优先服从事实与玩家边界，必要时调整或放弃。

### 3.2 侧面目录显式声明喜剧资格（`Facet.comedy_eligible`）

1. **显式目录契约（无隐式默认值）**：
   - 在 [src/components/planning/drama/mod.rs](../../src/components/planning/drama/mod.rs) 的 `Facet` 结构体新增必填字段 `pub comedy_eligible: bool`（不加 `#[serde(default)]`）。
   - `SelectedFacet`（持久化于已安装 `Selection` 并投影给 Writer/Review）**不携带**该抽样门控布尔值，避免向生成/审校模型泄漏内部抽签开关。
   - `FacetComedyDraws::prepare` 接收来自目录的侧面喜剧资格：
     - 当 `!config.enabled` 或 `!comedy_eligible` 时，**不生成随机数**（`roll: None, requested: false`），并在逐项 `FacetComedyDraw` 诊断中显式记录 `eligible: bool`。
     - 仅当 `config.enabled && comedy_eligible` 时，按既有独立标签 `facet-comedy-v1` 与 `(seed, actor, facet_id)` 抽取 `[0, 1)` 随机值并与 `probability` 比较。
2. **[prompts/drama-facets.json](../../prompts/drama-facets.json) 全量 41 个侧面的显式配置清单**：
   - **`comedy_eligible = true`（23 项，涵盖好奇探索、冷面吐槽、偏好争取、调侃较劲、得意邀功、怕黑逞强、玩心整活、兄控打趣、异文化认真请教、护食讨食与追弄小物件）**：
     - 巧克力：`chocola_1`、`chocola_2`、`chocola_3`
     - 香草：`vanilla_humor`、`vanilla_preference`、`vanilla_2`
     - 红豆：`azuki_1`、`azuki_2`、`azuki_4`
     - 椰子：`coconut_1`、`coconut_2`、`coconut_3`、`coconut_5`
     - 枫：`maple_2`、`maple_5`
     - 桂：`cinnamon_1`、`cinnamon_3`
     - 水无月时雨：`shigure_1`、`shigure_2`、`shigure_3`
     - 草莓：`fraise_learning`
     - 共享：`shared_food`、`shared_play`
   - **`comedy_eligible = false`（18 项，涵盖纯恋爱亲昵温存、安静放松犯困、音乐梦想沉浸、渴望被认真肯定及镜头拘谨边界）**：
     - 巧克力：`chocola_4`、`chocola_5`
     - 香草：`vanilla_3`、`vanilla_4`
     - 红豆：`azuki_3`
     - 椰子：`coconut_4`
     - 枫：`maple_1`、`maple_3`、`maple_4`、`maple_6`
     - 桂：`cinnamon_2`、`cinnamon_4`、`cinnamon_5`
     - 草莓：`fraise_companionship`、`fraise_closeness`、`fraise_attention`
     - 共享：`shared_comfort`、`shared_cozy_rest`

### 3.3 喜剧命中时前置解锁泛化对象池（`SceneParticipant` / `SceneNpc`）

1. **区分“固有/角色化对象”与“泛化池盲抽对象”**：
   - `PreparedSlot` 记录所选 `Profile` 的 `target: Target`。
   - **保留原对象的两类情形**：
     1. `Profile.target` 为 `Target::Player`（如 `chocola_3`、`shigure_1`、`shigure_2`）或 `Target::Specific(_)`（如 `coconut_5 -> 红豆`）：对象是侧面语义本身的核心锚点，予以保留。
     2. `Selection.characterization` 为 `Some(_)`（即 `PlanningTask::Characterizations` 已针对现场前提命中了特定 `(actor, facet, counterpart)` 角色化条目，如 `vanilla_chocola:playful_tease`）：对象与角色化正文绑定，予以保留，确保 `Candidate::matches_selection` 不自相矛盾。
   - **解锁为 `Relationship::Solo` 的情形**：
     - 当本轮允许事件创作且无优先 `payoff`（`allow_event_design && payoff.is_none()`），某 slot 命中 `FacetComedyDraws`（`requested == true`），其 `Profile.target` 属于泛化对象池（`Target::SceneParticipant` 或 `Target::SceneNpc`），且最终 `characterization.is_none()` 时，该 `Selection.realization` 直接结算为 `Realization { scale, relationship: Relationship::Solo }`（即 `relation: None, counterpart: None, required: false, player_dependent: false`）。
2. **在 `install()` 之前完成判定与解锁（保护独占成员不变量）**：
   - `FacetComedyDraws` 只依赖 `(facet_comedy 配置, seed, actor, facet_id, comedy_eligible)`，与 `counterpart` 无关。因此在普通抽签结算阶段（快速路径 `install_fast_ordinary_draw` 及延迟路径 `resolve_pending_ordinary_draw`）执行 `prepare_allocation(...).install()` **之前**完成 `FacetComedyDraws::prepare` 与泛化对象解锁，并将同一 `FacetComedyDraws` 结果随本轮决策状态传递给后续 `CreativePlanning`（不在 `CreativePlanning` 二次重算）。
   - **保持的核心不变量**：
     - 不会先将泛化盲抽的旁观 NPC 作为 `required_counterpart` 安装进新方向、错误触发 `release()` 驱逐她原有的存活方向，再去事后改写对象；
     - `DramaTrace.realizations`、已安装 `Direction.core.selections`、独立关系取向的同组避让判断与 `OpeningPlan::Comedy` 输入完全一致；
     - `stays_in` 所在活动范围约束、强活动耦合门控（`strongly_coupled` 时不抽喜剧也不解锁）与玩家活动保护原样保留；
     - 若后续 `comedy` 返回空候选 `[]` 或被后置审校通过 `proposal_rejections` 否决，方向撤去 `opening` 后保留 `Relationship::Solo` 与原 `scale`/`stays_in`，本身仍是完全合法的无特定对象侧面方向。

### 3.4 显式配置调整与后置审校衔接

1. **[runtime.toml](../../runtime.toml) 模型绑定**：
   - `[planning.comedy]` 显式切换为 `backend = "antigravity"`、`model = "gemini-4-argon-low"`、`reasoning_effort = "low"`、`thinking = "backend"`。
   - `[planning.comedy_revision]` 独立显式更新为同一能力档位（`antigravity:gemini-4-argon-low`、`reasoning_effort = "low"`、`thinking = "backend"`），保证未来或测试显式开启 `comedy_review_enabled = true` 时返修能力匹配，不因共享继承耦合配置。
2. **[planning.toml](../../planning.toml) 参数调整**：
   - `[drama_designer.event_designer]` 中设置 `comedy_review_enabled = false`。
   - `[drama_designer.event_designer.comedy]` 中设置 `candidate_count = 3`（`facet_comedy.probability = 0.25`、`setups.candidate_count = 5`、`payoff.candidate_count = 5` 保持各自独立显式值不变）。
3. **关闭前置 `comedy_review` 后的两道既有安全阀**：
   - **生成前**：Writer 契约明确将 `opening` 定性为未发生提案而非事实命令，与已提交事实、角色声线或玩家当前输入冲突时可自行调整或放弃。
   - **初稿后**：五路并行 `audits`（`continuity_reality`、`provenance_authority`、`self_reference`、`stable_character`、`interaction_continuity`）与 `verification` 均收到活跃提案引用（`opening:<direction_id>:turn-<n>`）；一旦包袱导致捏造前史、人物违和、行动断层或越界抢玩家决定，审校可通过 `proposal_rejections`（`ProposalKind::Opening`）精确打回。`DramaState::reject_proposals` 自动将该方向的 `d.opening` 置为 `None`（保留原人物侧面方向），并在同轮 `RevisionWriter` 输入中移除错误喜剧提案、注入错误前提修复要求。
   - **保留契约完整性**：`comedy_review` 与 `comedy_revision` 的配置结构、客户端装配校验与端到端测试保留并迁移至 `ComedyOpening`，不留半失效死路径。

---

## 4. 不采用的替代方案

1. **不依赖模型自愿返回空数组 `[]` 过滤非喜剧侧面**：实测证实模型面对非喜剧侧面仍会强编违和笑话（`0/2` 弃权），必须由目录显式布尔字段确定性门控。
2. **不继续使用 `gemini-3.8-flash-low` 叠加更长违禁词黑名单**：`3.8-flash-low` 已在避开示例黑名单后继续漏出新的现代职场/理工词汇（`3/32`），靠穷举词语治标不治本，且喜剧巧思上限明显低于 `gemini-4-argon-low`。
3. **不在方向 `install()` 之后事后抹除 `counterpart`，也不无差别清空所有侧面的 `counterpart`**：事后抹除会先错误释放旁观角色原本持有的旧方向；无差别清空则会破坏 `Target::Player`（如时雨对嘉祥）、`Target::Specific`（如椰子对红豆）及已命中 `Characterization` 角色化条目的固有搭档锚点。
4. **不将 `ComedyOpening` 拼成格式化文本塞回旧 `Opening.beginning`**：违反“不在内部通过渲染/解析字符串传递结构化语义”的边界原则，且污染 `Payoff` 的语义清晰度。
5. **不在本次提案中顺带塞入“反应式吐槽入口”或“多拍连续回加码机制”**：这两项涉及无新方向时的额外触发条件与跨轮状态演进，尚未完成独立对照实验，留待后续专题验证。

---

## 5. 受影响范围、存档迁移与可观察性同步清单

| 模块 / 范围 | 具体修改内容 |
| --- | --- |
| 侧面目录与配置校验 | [src/components/planning/drama/mod.rs](../../src/components/planning/drama/mod.rs) `Facet` 增加必填 `comedy_eligible: bool`；[prompts/drama-facets.json](../../prompts/drama-facets.json) 全量 41 条侧面显式补齐该字段；同步更新测试及工具中的 `Facet` 构造。 |
| 选角、喜剧抽签与泛化对象解锁 | [src/components/planning/drama/realization.rs](../../src/components/planning/drama/realization.rs) `PreparedSlot` 携带 `target: Target`；[src/components/planning/drama/casting.rs](../../src/components/planning/drama/casting.rs)、[advance.rs](../../src/components/planning/drama/advance.rs) 与 [session.rs](../../src/components/planning/planner/session.rs) 在 `allow_event_design && payoff.is_none()` 时于 `install()` 前完成 `FacetComedyDraws::prepare` 及泛化池无角色化 slot 的 `Relationship::Solo` 解锁，并将抽签结果直接传递给 [creative.rs](../../src/components/planning/creative.rs)。 |
| `ComedyOpening` 契约与提案归档 | [src/components/planning/drama/events.rs](../../src/components/planning/drama/events.rs) 定义 `ComedyOpening` 与 `ComedyOpenings`；[designer.rs](../../src/components/planning/designer.rs) 支持 `Comedy` 返回 `0..=candidate_count` 条候选并按 `setup` 去重；更新 [brief.rs](../../src/components/planning/drama/brief.rs)、[proposals.rs](../../src/components/planning/proposals.rs) 与 [creative.rs](../../src/components/planning/creative.rs)，保持 `Payoff` 继续使用 `Opening`。 |
| 存档版本迁移（v22 → v23） | [src/components/planning/persistence.rs](../../src/components/planning/persistence.rs) 与 [历史迁移工具](../../storage-migrate) 将规划状态升至 **v23**（v16–v22 在读取边界链式迁入，v15 及更早继续拒绝）：清除旧快照 `drama.directions[].opening` 与 `drama.ended[].direction.opening` 中的旧版半截 `Opening` 载荷（置 `null`，完整保留方向 `core`、人物、侧面、角色化、证据与退出记录），移除 `drama.creative.proposal_rejections` 中仅针对旧版 `kind == "opening"` 的历史归档条目（完整保留所有 `setup` / `payoff` 否决记录、实际事件与伏笔）。领域类型只保留当前 v23 字段，不捏造虚假包袱字段，也不原地批量改写用户 SQLite 数据库。 |
| Prompt 与生产配置 | 更新 [prompts/planning/comedy.md](../../prompts/planning/comedy.md)、[comedy-review.md](../../prompts/planning/comedy-review.md)、[comedy-revision.md](../../prompts/planning/comedy-revision.md)、[nekopara-background-writer.md](../../prompts/nekopara-background-writer.md)、[nekopara-revision-writer.md](../../prompts/nekopara-revision-writer.md)；更新 [runtime.toml](../../runtime.toml) 与 [planning.toml](../../planning.toml)。 |
| CLI 调试自省与可观察性 | [src/cli/repl/drama_debug.rs](../../src/cli/repl/drama_debug.rs) 增加 `ComedyOpening` 字段（触发由头、喜剧机制、接招/帮腔、参考台词）与 `FacetComedyDraw.eligible`（具备喜剧资格）的中文可读标签，并在 `:debug drama` 当前创作方向摘要中展示待展开的喜剧包袱核摘要；[src/cli/repl/terminal.rs](../../src/cli/repl/terminal.rs) 与 [src/orchestrator/mod.rs](../../src/orchestrator/mod.rs) 的 `:debug config` 暴露 `facet_comedy` 开关/概率、具备喜剧资格的侧面数、`comedy.candidate_count` 及 `comedy_review_enabled` 状态。 |
| 实验工具、Fixture 与文档 | 同步迁移 [tools/src/designer.rs](../../tools/src/designer.rs)、[tools/src/bin/comedy_latency_probe.rs](../../tools/src/bin/comedy_latency_probe.rs)、`tests/fixtures/drama-comedy-input.json` 及工作区集成测试；实施时同步更新 [docs/behavior/planning-and-casting.md](../behavior/planning-and-casting.md)、[docs/architecture/configuration.md](../architecture/configuration.md)、[docs/architecture/persistence.md](../architecture/persistence.md)、[docs/usage/cli.md](../usage/cli.md)、[docs/README.md](../README.md)，并将本提案状态更新为“已批准并实施”。 |

---

## 6. 验证计划

1. **侧面资格与抽样确定性测试**：
   - `prompts/drama-facets.json` 全量解析校验；缺失 `comedy_eligible` 时明确拒绝解码；`evidence` 工具对更新后目录检查零错误。
   - `comedy_eligible = false` 的侧面不消耗随机数（`roll == None`、`eligible == false`、`requested == false`）；`comedy_eligible = true` 的侧面在重排顺序或增删非命中侧面时保持相同抽样结果。
2. **前置泛化对象解锁与独占成员保护测试**：
   - 喜剧命中 + `Target::SceneParticipant` / `Target::SceneNpc` + `characterization == None` 时，方向安装前直接结算为 `Relationship::Solo`，**不释放**原本可能被盲抽命中的旁观 NPC 所持有的旧存活方向；
   - 喜剧命中但 `Target::Player`、`Target::Specific` 或 `characterization.is_some()` 时，完整保留原对象与角色化条目；
   - 喜剧未命中、`strongly_coupled == true` 或存在优先 `payoff` 时，对象抽取与既有随机流完全一致；`stays_in` 约束不丢失。
3. **`ComedyOpening` 契约、候选数量与后置打回回归**：
   - `PlanningTask::Comedy` 接受 `[]` 及 `1..=candidate_count` 条候选，拒绝 `> candidate_count` 或字段空白/越界人物候选；`Payoff` 继续按 `Opening` 独立工作。
   - `comedy_review_enabled = false` 时跳过 `comedy_review` / `comedy_revision`；显式设为 `true` 时，新 `ComedyOpening` 审校与单候选返修完整跑通。
   - 后置 `audits` / `verification` 发出 `ProposalKind::Opening` 否决时，`d.opening` 清空为 `None`、原人物方向保留、`RevisionWriter` 输入不再携带被拒包袱核。
4. **v22 → v23 存档迁移与 CLI 可观察性测试**：
   - 覆盖 v16–v22 历史快照链式迁入 v23：旧存活方向与 `ended` 方向清除旧 `opening` 后保留完整 `core` 与证据，`setup` / `payoff` 否决记录与实际事件无损保留，损坏快照明确拒绝。
   - `:debug config`、`:debug drama`（含摘要、`draw`、`show`、`json`）与 `:debug attempt` 对新字段输出可读中文摘要且无凭证泄露。
   - 完成全工作区 `cargo test --workspace` 与 `cargo clippy --workspace --all-targets -- -D warnings` 零警告通过。

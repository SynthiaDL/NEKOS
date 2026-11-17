# 外生环境多样性（Environment Diversity）设计提案

状态：**已批准并实施**。本文档记录已批准并落地的外生环境多样性（Environment Diversity）设计契约、实验依据与持久化迁移方案；当前生产行为同步维护在 [Drama 规划](../behavior/creative.md#外生环境多样性environment-diversity)、[配置设计与迁移](../architecture/configuration.md)、[运行时架构](../architecture/runtime-architecture.md)、[持久化](../usage/storage-migrations.md#v25-外生环境多样性状态)、[正文重复修正](../behavior/repetition.md) 与 [命令行](../usage/cli.md)。

> 阅读语境：本文作为决策记录保留采用时的需求、替代方案、实验依据和验证限制；下文的“现行”“拟议”“本次”均指该决策形成时，不能将历史方案全文用作当前契约。当前行为以状态说明链接的维护文档为准。

---

## 1. 背景与现行架构缺口

当前规划与写作管线中的随机性与创作介入全部围绕**角色内生驱动（Endogenous）**展开，缺少**外生世界随机源（Exogenous World Variance）**：

1. **规划层仅覆盖角色侧面、人际取向与内生笑点，不产生外部现场变数**：
   - [Drama 规划](../behavior/planning-and-casting.md) 中的普通选角（`facet`）、角色化（`characterization`）、独立关系取向（`relationships`）、喜剧包袱（`comedy` / `reactive_comedy` / `comedy_escalation`）以及伏笔回收（`setups` / `payoff`）均以角色内部动机、互动关系或前文已发生事件为起点；
   - [后台规划](../architecture/runtime-architecture.md)（`background`）只维护离屏 NPC 的位置与行动（`actor/location/action`），不负责天气、街区/场馆客流密度、设施维护实况或现场突发插曲。
2. **仅靠 Writer 自发创造环境必然发生均值坍缩（Mode Collapse）**：
   - 尽管 Writer 指令允许创造具体刺激与环境变化，但同时受“进入新地点时只补充眼前需要的自然变化，不为安排人物出场而制造新问题”以及多路审校对无据突变的约束，自回归生成在缺乏外部随机对称性破缺时，几乎总是收敛到先验概率最高、最平顺的默认样板间：
     - 工作日开店总是温和有序地迎来普通客流，极少分化出“风和日丽却半天不见客影的慵懒清闲日”或“一开门就撞上集中采购的高密忙碌日”；
     - 前往游乐园（即便此前仅有角色一句主观印象“记得挺好玩”、并无现场既成事实）总是晴朗热闹、设施崭新顺畅，不会自然分化出“年久失修、掉漆冷清的昭和风老园区”或“玩到中途突然变天落雨、设施检修迫使一行人商量改计划”；
     - 逛动物园或水族馆总是干净温和的常规观赏，不会自然出现生猛的自然捕食投喂或管理散漫古怪的混养展区。
3. **封闭式内容枚举无法完备覆盖开放场景**：
   - 若将环境硬编码为 `{清闲, 常规, 忙碌}` 或 `{晴天, 下雨}` 等固定内容枚举，一旦离开店铺切入游乐园、动物园、水族馆、家具城或海滨街区，固定枚举既无法覆盖强绑定具体场所的独特面貌与奇观，还会反向诱导模型不管去哪儿都只会写下雨和排队。

---

## 2. 离线对照实验依据与结论边界

本提案在冻结上下文与生产请求投影上完成了四轮受控离线实验（规划端与正文初稿统一使用 `antigravity:gemini-4-argon-low`，`reasoning_effort = "low"`，`thinking = "backend"`；连续性审校使用生产配置的 `codex-app-server:gpt-6.1-sol`，`reasoning_effort = "medium"`；提示词中完全剔除测试集场景词以防示例泄漏）：

1. **Batch-1 轻量门控（`EnvironmentGate`）准度与静默边界（10 例）**：
   - 覆盖 4 例入场/新时段定调（周五早上八点开店、抵达嘉祥口头推荐的老牌游乐园、首轮踏入海滨水族馆大厅、抵达家具城三楼寝具展区看大床）、2 例停留期中途推进（动物园逛完草食区往深处走、游乐园坐完咖啡杯在露天广场看下一项），以及 4 例负向/边界对照（首轮 `eval-cinnamon-private-intimacy` 小客厅双人揉耳饮茶、玩家输入已写明万里无云微风柔和、已定调营业店内从后厨端蛋糕去前场柜台、厨房洗碗亲吻）。
   - **结果**：分类与预期 **`10/10`（100%）吻合**，字段不变量一致率 `10/10`，单次耗时 `7.9–12.6s`（可完全掩蔽在 Batch-1 并行识别内）。首轮放开 `entry` 时准确放行水族馆开局并静默拦截已有局部亲密焦点的 `eval-*` 场景；店内从厨房走到前场准确判为 `mid_scene` 而非 `entry`，未把同场所内部走动误判为新场所揭晓。
2. **开放异质多候选发散（`EnvironmentDesign`，`K = 4`）与四轮迭代验证的提示词及分档规律**：
   - **v1 → v2 暴露的“平行分赃点评”与“单边高唤醒偏置”**：
     1. 未提示唤醒度跨度时，工作日开店倾向用施工噪音或暴风雨解释异常，漏掉“天气晴好、无事发生但自然门庭冷落的松弛清闲日”；
     2. 单条候选塞入过多并列槽点且 Writer 提示词带有考题式*“让在场人物作出有区分度的反应”*时，尽管单句声线贴合人设，结构却退化为“将提案细节拆给不同角色一人认领一处做平行观景点评”；改为“择取核心细节 + 行动与人物间往返优先”后单变量对照即彻底消除平行点评。
   - **v2 → v3 暴露的“具象举例变成隐性填空模板与跨场景串味”**：
     - 当提示词括号中保留具体题材举例（如“生物自然捕食”“缺乏维护”“古怪散漫布置”）时，即使声明“不设固定槽位”，模型仍按括号词逐格对号入座复读 `dimension` 命名，甚至在游乐园检票口硬塞“真雕鸮撕扯带血生鸡脖”造成跨场景污染。
     - 删除全部具象题材举例（v3）后跨场景串味彻底消失，生成出极贴合各场所日常有机起伏的候选（如晴好清静无客 vs 通勤客候门、东北虎背对玻璃缩在假山后熟睡仅露尾巴、家具城换季拆装挡道 vs 无缝拼接大床试躺），但也暴露出**10%–30% 日常起伏与 1%–5% 罕见反常怪事混在同一等权池中必然顾此失彼**。
   - **v4 双偏离度分档（`Everyday` 日常分化档 + `Offbeat` 罕见反常长尾档，全程零题材举例）验证**：
     - 将现实条件分布拆分为主力档 `Everyday`（对应 v3 的常见有机分化）与低频彩蛋档 `Offbeat`（专门采样该场所现实物理/社会常识内低概率的反常、古怪、罕见或高冲击长尾实况，仍严守场所自身属性内生与零题材举例）后，4 个不同性质的场景在 `Offbeat` 档下均自然长出不串味的高辨识度奇景：
       - 动物园中途：穿粗糙狮子布偶装的防逃逸抓捕演练 / **荒漠猫展窗混入耳尖剪角的胖三花野猫霸占恒温加热石熟睡，原住荒漠猫缩在木箱顶警惕围观** / 河马甩尾排便喷花观景玻璃 / 猛兽区内舍兽医为麻醉仰躺的孟加拉虎拔牙；
       - 家具城三楼看大床：季度除螨消杀成排大床套透明塑料罩禁躺 / 主展区被剧组包场引流至三米圆床与特型床清仓区 / **商场办“睡眠锦标赛”慢闪、二十多张主推大床上睡满戴眼罩计时的参赛路人** / 特卖后撤样仅剩排骨架与斜靠床垫墙；
       - 横滨海岸通周五开店：欧洲邮轮老年健步团围门用德语报数欲买空泡芙 / 晨间年代戏剧组老爷车与反光板挡门补拍 / 横滨港浓重平流海雾倒灌伴防波堤雾笛 / 野生灰苍鹭蹲占迎宾垫中央堵门；
       - 老牌游乐园入场：无人看守仅靠铁皮箱投币入园且满三人才发车 / 特摄剧组包半场、怪人皮套演员坐检票口喝运动饮料 / 中老年怀旧体操大会占满广场 / 转型放养动物园、窗口贴“小心山羊咬碎纸门票”且茶杯旁趴着挂“园长”牌的羊驼。
     - 四轮共 **20 篇实验组初稿在未修改生产 `continuity_reality` 审校下 `20/20`（100%）一次通过（`requires_revision = false`）**。
3. **结论边界**：离线对照验证了单轮门控分类、去暗示元原则下的 `Everyday` / `Offbeat` 双档场所内生发散、让出新增 `Direction` 后的群像互动链及连续性审校兼容性；长会话（30+ 轮）下的入场概率、`offbeat_probability`、中途压力步长与冷却轮数体感仍需在上线后结合真实游玩日志观察微调。

---

## 3. 核心设计原则与边界

1. **元尺度双层抽签与场所内生构思分离（无封闭内容枚举、生产提示词零题材举例）**：
   - 程序侧不枚举天气、客流或设施状态，仅对领域无关的**触发时机（入场 `Entry` vs 停留期 `MidScene`）**与**现实先验偏离度档位（日常分化 `Everyday` vs 罕见反常 `Offbeat`）**做确定性分支种子抽签：
     - 未命中触发时（`Baseline`）零额外模型调用，保持常规顺滑基线；
     - 命中触发后按 `offbeat_probability` 二次抽取偏离度档位：主力档 `Everyday`（如占 80%）负责常见但非样板间的日常忙闲与现场起伏，低频长尾档 `Offbeat`（如占 20%）负责物理现实可成立但罕见、古怪、反常或高冲击的长尾个例，使两类现实发生概率悬殊的事件各归其位。
   - **生产提示词严禁列举“捕食、掉漆、混养、施工、暴雨”等具象题材示例**，仅以抽象元原则要求：完全从当前具体场所自身的真实属性生长（禁塞无关异物；若当前封闭环境无自然候选空间允许少给或返回 `[]`），并在同批 `0..=candidate_count` 条候选间拉开成因、动静强弱与顺逆条件。
2. **三条硬红线（取代笼统的“无害自洽”，防止儿童绘本式无菌化与越权代写）**：
   - **现实物理与连续性边界**：遵循现实世界物理与社会常识（禁超自然/奇幻设定）；严格服从当前分支**已提交的客观现场事实**，但**角色台词中未经现场验证的主观推荐、旧记忆或计划预期（如“记得那家游乐园挺好玩”“今天估计会很忙”）不是客观事实约束**，允许真实环境与之形成反差。呈现古怪场所布置或生猛自然现象时保持真实物理存在，不画蛇添足将其洗白成毛绒玩具、假模型或视觉错觉。
   - **主要角色与日常舞台底线**：对齐共同指南边界，在玩家未明确给出时不对主控角色与己方主要角色结算显著人身伤害，也不引入烧毁店铺、重伤住院等摧毁日常根基的不可逆灾祸；在此底线之上，有惊无险的狼狈窘境、设施陈旧停摆、行程受阻，以及外部生物真实捕食进食（如猛兽投喂、水生捕食、海鸟争食）等生猛景象均完全合法。
   - **玩家与角色主权边界**：环境候选只描述外部客观现场状态与可感细节（不设额外因果解释或剧本影响字段，防止模型借解释字段夹带后续剧情规定），严禁描写主控角色或己方人物的视线、表情、台词、心理或后续决定；遇到阻碍原计划的外部变化时，把如何应对或改换路线的决定权留给现场互动与玩家。
3. **无持久环境状态机，单轮提案 + 既有连续性闭环**：
   - 不在 `PlanningState` 中维护活跃环境生命周期状态机。Writer 与 `continuity_reality` / `revision_continuity` / `verification` 均读取完整已提交历史（`full`），环境实况一旦写入终稿即自动进入后续事实连续性保护；若环境变数引出跨轮待办（如躲雨商量改计划），由既有 `Events` 任务按常规规则记入 `actual_events`。
   - `PlanningState` 仅持久化环境抽签压力、冷却计数、单轮暂存提案及固定容量的**近期已演出环境记录窗口**（直接保存已落地的单句 `condition`，弥补规划任务短历史窗口，防止跨场景重复套路）。

---

## 4. 提议的具体变更

### 4.1 Batch-1 并行门控（`PlanningTask::EnvironmentGate`）

1. **并发调度条件**：
   - 当 `drama_designer.enabled && event_designer.environment.enabled`，且当前快照不存在活跃或待核验的 `RunningGag` 时，在 `recognize_world`（Batch 1）中与 `Background`、`Persona`、`Interaction`、`Events`、`ReactiveGate` 并发发出 `PlanningTask::EnvironmentGate`。
   - **注意**：即使 `environment_cooldown_remaining > 0` 仍并发运行 `EnvironmentGate`，因为 `Entry`（新场所/新时段定调）不受驻留冷却限制，且 Batch-1 并发不增加墙钟串行延迟。
2. **输入与输出契约**：
   - 输入包含 `turn_number`（1 进位）、`current_time`、`player_character`、已提交 `foreground`、`scene`、`current_input`（仅用于判定前往意图、玩家是否已自行指定环境或明确拒绝变数，不作已发生事实证据）及由 `[planner.input_windows].environment_gate` 控制的近期已提交回合窗口。
   - 输出强类型 `EnvironmentGateVerdict`（wire 启用 `#[serde(deny_unknown_fields)]`，经 `TryFrom` 校验不变量）：
     - `trigger_kind: EnvironmentTriggerKind`（`Entry` | `MidScene` | `None`）：
       - `Entry`：允许在首轮（`turn_number == 1`）及后续轮次触发；要求本轮正踏入/抵达尚未在已提交正文中展开面貌的新场所，或开启新的日常大时段（如清晨开门营业、跨时段跳时），且未处于紧迫局部私密互动焦点（由此自然放行开放日常开局、静默跳过已有局部微互动焦点的 `eval-*` 场景）；同一已定调场所内的局部换位不得判为 `Entry`。
       - `MidScene`：非 `Entry`，已在当前场景持续推进，物理空间允许外部条件变化或新见闻，且不处于私密温存、严肃协调或封闭紧耦合工序中。
       - `None`：玩家输入已自行指定现场环境或拒绝变数，或现场处于私密温存、安静抚慰、紧迫私人互动焦点、精细紧耦合工序。
     - `stage_context: Option<String>`：`trigger_kind != None` 时必填非空白单句，客观概括当前展开或所处的场所/时段背景（若存在未验证的角色主观预期须如实标注）；为 `None` 时必为 `None`。
     - `prohibition_reason: Option<String>`：`trigger_kind == None` 时必填非空白单句；`trigger_kind != None` 时必为 `None`。

### 4.2 创作优先级、双节奏触发与偏离度分档抽签

1. **本轮推进顺序与互斥优先级（`DramaState::advance_round_state`）**：
   - 在 `allow_event_design == true`（`!strongly_coupled()`）且 `block_new_reason.is_none()` 时，完整创作目标优先级定为：
     **`Payoff > ComedyEscalation（活跃连续回） > Environment（Entry / MidScene） > 新增普通 Direction（含 FacetComedy） > ReactiveComedy`**。
   - 当 `payoff.is_none() && escalation.is_none()` 且 `environment.enabled` 时，在进入普通角色选角 `draw_ordinary` **之前**结算环境触发与偏离度抽签（使用现有 `drama-draw-v2` 分支种子材料与各自独立标签，不与角色或喜剧随机流耦合）：
     - **`EnvironmentTriggerKind::Entry`**：**不累加、不消耗 `environment_pressure`，且不受 `environment_cooldown_remaining` 限制**。以独立标签 `environment-entry-v1` 抽取 `[0, 1)` 浮点数，小于 `entry_probability` 即命中触发。
     - **`EnvironmentTriggerKind::MidScene`**：若 `environment_cooldown_remaining > 0`，本次跳过（诊断记 `skip = "cooldown"`，不累加压力）；当冷却为 `0` 时，累加 `environment_pressure += turn_pressure + minutes.min(minute_cap) / minutes_per_pressure`，以独立标签 `environment-mid-v1` 抽取 `[0, 1)` 浮点数，小于 `(environment_pressure / probability_divisor).min(1.0)` 即命中触发。
     - **`EnvironmentTriggerKind::None`**：不累加压力、不抽签（诊断记 `skip = "gate_rejected"`）。
     - **偏离度分档二次抽签（`EnvironmentTier::{Everyday, Offbeat}`）**：仅在命中触发时，以独立标签 `environment-tier-v1` 抽取 `[0, 1)` 浮点数：小于 `offbeat_probability` 则定为 `EnvironmentTier::Offbeat`（罕见反常长尾档），否则定为 `EnvironmentTier::Everyday`（日常有机分化档），生成 `CreativeTarget::Environment { trigger_kind, departure_tier, stage_context }`。未命中触发时不消耗该随机流。
2. **命中环境轮让出新增普通 `Direction`**：
   - 一旦本轮命中 `CreativeTarget::Environment`，**跳过本轮普通角色选角 `draw_ordinary`**（`DramaTrace.skip = Some("environment intervention takes priority")`）：
     - 按既有普通选角规则，跳过轮次**不虚增、也不重置**普通选角的 `pressure`，不递减普通选角 `cooldown_remaining`；
     - 已存活的旧 `directions` 原样保留，不追溯删除；
     - 因未产生新普通选角 slot，本轮自然跳过串行的 `PlanningTask::Characterizations`、`FacetComedy` 与 `ReactiveComedy`，既将生成耗时对冲持平，也把舞台完全留给在场人物从稳定人格回应新环境。
   - 独立关系取向（`relationships`）仍遵守其既有规则：若环境未禁止且现场条件成立可正常产出单向内心取向，不占用方向名额。

### 4.3 Batch-2 开放异质候选构思与盲抽（`PlanningTask::EnvironmentDesign`）

1. **极简双字段候选契约**：
   - 在 `CreativePlanning` 阶段与 `Setups` 并发执行 `PlanningTask::EnvironmentDesign`。
   - 请求携带 `trigger_kind`（`"entry" | "mid_scene"`）、`departure_tier`（`"everyday" | "offbeat"`）、`candidate_count`、`current_time`、`player_character`、`foreground`、`scene`、`committed_turns`（由 `environment.history_window` 控制）、`recent_events`（由 `environment.recent_events` 控制）、`current_input`、`stage_context`、`recent_realized_environments` 与 `proposal_rejections`。
   - 返回 `EnvironmentCandidates { candidates: Vec<EnvironmentCandidate> }`，合法长度为 `0..=candidate_count`（空数组 `[]` 表示二次静默兜底，尤其在 `Offbeat` 档遇到封闭单调场景而无自然候选空间时允许安全回退，不报错）；每条候选仅含两个正交核心字段（不设下游零消费的 `dimension`、同义重复的 `summary` 或易夹带剧情规定的 `activity_impact`）：
     - `condition: String`（非空白，单句写清这一核心客观现场实况或外部变化，同时直接承担同批去重键、跨场景防重记录与 `:debug` 标题）
     - `sensory_details: Vec<String>`（`1..=2` 条非空白紧凑单句锚点，围绕同一焦点提供可选取用的具体可感细节，禁多槽点拼盘与己方人物反应）
2. **去重、确定性抽取与状态暂存**：
   - 校验 `condition` 非空白且 `1 <= sensory_details.len() <= 2`（每项非空白），按 `condition.trim()` 保序去重；
   - 若候选非空，按独立标签 `environment-select-v1` 从合法候选中等权抽取 1 条，构造 `SelectedEnvironmentProposal { id, trigger_kind, departure_tier, condition, sensory_details, source_turn }` 存入 `CreativeState.selected_environment`，同时标记待下一轮 `Events` 核验；仅当 `trigger_kind == MidScene` 且成功选出非空候选时，将 `environment_pressure` 重置为 `0.0`（若返回 `[]`，不重置 `environment_pressure`，该轮自然退化为普通 `dirs=[]` 回合，不重跑普通选角）。

### 4.4 写作投影、提案否决与 `Events` 终稿核验

1. **组件视图投影**：
   - `WritingView` 新增 `#[serde(skip_serializing_if = "Option::is_none")] pub environment_proposal: Option<EnvironmentView<'a>>`（仅暴露 `trigger_kind`、`condition`、`sensory_details` 与只读 `contract`，不向 Writer 暴露内部 `id`、`departure_tier` 或抽签计数，防止元标签泄漏进正文）。
   - Writer 与 Revision Writer 指令新增 `environment_proposal` 承接条款：结合 `condition` 并按需择取 `sensory_details` 中的一两处细节自然带出现场（不必逐条抄齐），由直接受触动或形成行动意愿者发起动作或主张，后续出声者须直接承接前人言行形成互动链，**严禁将提案细节拆给不同在场角色做平行观景点评**，不代主控角色拍板去留或新路线。
   - `OptionsWorldView` 继续严格只投影已提交 `foreground` 与 `events`，**不包含**未提交的 `selected_environment`。
2. **`ProposalCatalog` 与审校否决闭环**：
   - `ProposalKind` 新增 `Environment`（序列化为 `"environment"`），引用格式为 `environment:<id>:turn-<n>`，`ProposalContent::Environment { id, proposal }` 纳入 `ProposalCatalog` 与 `RepetitionView::pending_opening_references()`。
   - 若初稿审校（`audits`）或终验（`verification`）对 `environment:<id>:turn-<n>` 提出 `ProposalRejection`（如提案本身与更早历史中已确立的客观现场事实矛盾），`PlanReview` 立即清空 `selected_environment`（不进入待核验状态、不启动冷却）并写入 `proposal_rejections` 归档，返修在移除该环境指令后修复正文，不重新抽签。
3. **`Events` 终稿核验与去重队列更新（`T+1` 边界）**：
   - 与 `reactive_performed` 对称，`CreativeState` 维护 `pending_environment_review: Option<PendingEnvironmentReview>`（含 `id`、`trigger_kind`、`departure_tier`、`condition`、`turn`）。
   - Batch-1 `Events` 每轮先执行 `environment_cooldown_remaining = environment_cooldown_remaining.saturating_sub(1)`；当且仅当 `pending_environment_review` 非空时，`FactReview` 必须返回布尔值 `environment_performed: Option<bool>`（依据 `event_turns` 已提交终稿核验该环境状况是否实际写出；为空时必返回 `null`，不匹配则拒绝并进入协议纠错）：
     - 若 `environment_performed == Some(true)`：将 `{ turn, trigger_kind, departure_tier, condition }` 推入 `CreativeState.recent_realized_environments`（超出 `dedup_window` 时淘汰最旧项），并将 `environment_cooldown_remaining` 设为配置的 `cooldown_turns`（使无论是 `Entry` 还是 `MidScene` 落地后，接下来 `cooldown_turns` 轮内不会紧贴着连发 `MidScene` 变数，而真正的新场所 `Entry` 仍可随时跨过冷却）；
     - 若 `environment_performed == Some(false)`（Writer 因冲突放弃）：不入队去重记录，不重置冷却。

---

## 5. 显式配置与持久化迁移契约

### 5.1 配置文件升级（`runtime v10 → v11`，`planning v7 → v8`）

遵守所有业务功能配置独立、无隐藏默认值、无继承回退的约束：

1. **[runtime.toml](../../runtime.toml)（升至 `version = 11`）**：
   - 在 `[planning]` 下新增两个独立的客户端绑定（即使取值与 `reactive_gate` / `comedy` 相同也显式独立声明）：
     - `[planning.environment_gate]`（推荐：`backend = "antigravity"`, `model = "gemini-4-argon-low"`, `reasoning_effort = "low"`, `thinking = "backend"`）
     - `[planning.environment_design]`（推荐：`backend = "antigravity"`, `model = "gemini-4-argon-low"`, `reasoning_effort = "low"`, `thinking = "backend"`）
   - 当 `drama_designer.enabled = false` 或 `event_designer.environment.enabled = false` 时，启动仍完整校验 `planning.toml` 字段与指令文件存在性，但**不检查、不装配** `environment_gate` 与 `environment_design` 的客户端及凭据；启用时在 `StartupConfig::check` 与 `Orchestrator::new` 一次完成绑定校验与准备。
2. **[planning.toml](../../planning.toml)（升至 `version = 8`）**：
   - `[planner.instructions_files]` 新增 `environment_gate = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/environment-gate.md"]`；
   - `[planner.input_windows]` 新增 `environment_gate = 8`；
   - `[drama_designer.event_designer.environment]` 独立显式声明全部策略参数（所有字段必填，启用 `deny_unknown_fields`）：
     ```toml
     [drama_designer.event_designer.environment]
     enabled = true
     entry_probability = 0.50
     offbeat_probability = 0.20
     turn_pressure = 1.0
     minute_cap = 30.0
     minutes_per_pressure = 10.0
     probability_divisor = 16.0
     cooldown_turns = 2
     dedup_window = 8
     candidate_count = 4
     recent_events = 8
     history_window = 8
     timeout_seconds = 180
     instructions_files = ["prompts/nekopara-shared-sequence-guide.md", "prompts/planning/environment-design.md"]
     ```
   - 边界校验：`entry_probability` 与 `offbeat_probability` 均为 `[0, 1]` 内有限浮点数；`turn_pressure >= 0.0`、`minute_cap >= 0.0`、`minutes_per_pressure > 0.0`、`probability_divisor > 0.0` 均为有限浮点数；`candidate_count >= 1`、`dedup_window >= 1`、`timeout_seconds >= 1`；`instructions_files` 非空且不含空白路径。旧 `runtime v10` 与 `planning v7` 明确报错定位版本与缺失字段。

### 5.2 世界状态文档迁移（`PlanningState v24 → v25`）

- SQLite 表结构不变，无需运行 `nekos-storage-migrate`。
- 在 Planning 加载边界新增确定性步进函数 `migrate_v24_to_v25`（v16–v24 链式迁入 v25，v15 及更早继续拒绝）：
  - 在 `drama.creative` 中显式初始化：
    - `environment_pressure = 0.0`
    - `environment_cooldown_remaining = 0`
    - `selected_environment = null`
    - `pending_environment_review = null`
    - `recent_realized_environments = []`
  - 既有方向、实际事件、伏笔、`RunningGag`、角色化、关系计数与提案拒绝记录完整保留。
  - `v25` 反序列化通过 `TryFrom` 校验有限非负 `environment_pressure`、`selected_environment` 非空白字段及 `1..=2` 条 `sensory_details`，拒绝残缺或矛盾状态；不原地批量改写历史提交行，随后续正常回合原子提交写入 v25。

---

## 6. 可观察性与 CLI 自省同步支持

随同一变更交付完整可观察性：

1. **`AttemptTrace` 与 `:debug attempt`**：
   - `PlanningTask::EnvironmentGate` 与 `PlanningTask::EnvironmentDesign` 均通过 `PlanningCallExecutor` 记录完整 `GenerationStage`（含动态 `request.input`、缓存读写 `Usage`、`ModelMetrics` 与准备缓存重放来源）；
   - `DramaTrace` 与 `OpeningTrace` 结构化记录环境门控判定、触发口、触发概率/压力变化与骰点、`departure_tier`（`everyday` / `offbeat`）二次抽签骰点、跳过原因及候选去重抽样明细，在 `:debug attempt` 中输出清晰的中文摘要头与格式化 JSON。
2. **`:debug config` 与 `:debug drama`**：
   - `:debug config` 脱敏展示 `environment_gate`、`environment_design` 的 `backend:model` 绑定以及 `environment` 开关、`entry_probability`、`offbeat_probability`、中途压力参数、`cooldown_turns`、`dedup_window` 与 `candidate_count`；
   - `:debug drama`（含默认中文摘要、`draw`、`history`、`show` 与 `json`）展示当前环境压力、环境冷却剩余轮数、当轮待展开的 `selected_environment`（触发口、偏离度档位、`condition` 现场实况与 `sensory_details` 感官锚点）、待核验状态以及 `recent_realized_environments` 近期已落地环境列表。

---

## 7. 验证范围

1. **配置与装配测试**：覆盖 `runtime v11` / `planning v8` 校验、旧版本及未知/缺失字段拒绝、概率与正数范围边界、禁用态跳过客户端准备与启用态完整绑定检查。
2. **领域与编排离线回归**：覆盖 `EnvironmentGate` 语义校验、`Entry`（忽略冷却、不改压力）与 `MidScene`（受冷却门控、累加压力）触发抽签、`Everyday` / `Offbeat` 二次偏离度确定性抽签、命中时跳过普通选角且保持普通压力不变、`EnvironmentDesign` `0..=candidate_count` 候选验收与 `[]` 静默回退、`ProposalKind::Environment` 审校打回清理、`Events` 的 `environment_performed` 核验与 `recent_realized_environments` 滑窗淘汰、准备缓存重放幂等以及单轮 `Ctrl+C` 取消原子性。
3. **存档迁移与 CLI 自省测试**：覆盖 `v16..=v24 → v25` 链式迁移与非法 `v25` 快照拒绝，以及 `:debug config`、`:debug drama`、`:debug attempt` 的中文摘要渲染与无凭据泄漏断言；同步迁移全 workspace 受影响工具（`tools/`）与测试夹具。

# 双模态喜剧节拍（`closing` 收束 Punchline vs `volley` 传球立规矩）与跨阶段输入投影去重提案

状态：**已批准并实施**。本文档记录已采纳并落地的跨组件输入投影去重修复、`ComedyOpening` 双模态（`closing` / `volley`）契约演进、反应式接球连续性增强、移除 `reactive_comedy` 机械冷却及 `PlanningState` `v25 -> v26` 迁移方案。当前已实施的生产契约同时同步于 [Drama 规划](../behavior/creative.md#facet-喜剧机会)、[反应式吐槽与多拍喜剧连续回](reactive-multibeat-comedy-proposal.md)、[持久化](../usage/storage-migrations.md#v26-双模态喜剧节拍与反应式冷却移除)、[正文重复修正](../behavior/repetition.md)、[配置设计与迁移](../architecture/configuration.md) 与 [命令行](../usage/cli.md)。

> 阅读语境：本文作为决策记录保留采用时的需求、替代方案、实验依据和验证限制；下文的“现行”“拟议”“本次”均指该决策形成时，不能将历史方案全文用作当前契约。当前行为以状态说明链接的维护文档为准。
>
> 本文承接 [结构化喜剧包袱核](comedy-beat-proposal.md) 与 [反应式与多拍连续回](reactive-multibeat-comedy-proposal.md)，更新其节拍字段、输入投影和反应式冷却规则。

---

## 1. 具体需求与需演进的现行规则

基于近期真实游玩回合（典型如会话 `01a1e723` 第 183 轮）暴露出的“规划元说明溢出为旁观角色解说台词”“单发吐槽包袱开场即漏底牌、缺乏收尾爆发力”以及“单发终结句与多拍连续回传球接力之间的节奏冲突”，经全量代码投影审计、历史高光连续回回溯与三轮共 **90 次离线受控实验调用**核查，定位出五处需要协同修订的现行设计规则与实现边界：

1. **跨阶段世界输入重复拼装与内部字段越界暴露（投影边界缺陷）**：
   - **现行实现**：`ReviewWorldContext::refresh`（[src/components/review/feedback.rs](../../src/components/review/feedback.rs)）与离线重放适配 `tools::world_inputs`（[tools/src/lib.rs](../../tools/src/lib.rs)）将原本仅供审校引用提案 ID 的 `proposal_feedback_input`（`## 创作提案审查引用与否决反馈`，内含原始 `proposal_catalog` 与 `proposal_rejections`）同时拼接到了 `writer_world_input` 与 `review_world_input` 末尾；同时 `RepetitionView`（[src/components/planning/output.rs](../../src/components/planning/output.rs)）一并序列化了 `writing: WritingView` 与原始 `proposals: &[Proposal]`。
   - **实证后果**：
     - 在 182 次真实 Writer 调用中，`proposal_rejections` **182/182（100%）** 完整重复两遍，所有非空活跃提案（`Opening`、`ReactiveComedy`、`ComedyEscalation`、`Setup`、`Payoff`、`Environment`）均在同一请求内重复出现 2–3 遍，冗余文本占 Writer 动态输入的 **14.71%**（单次多消耗约 `1,200–1,300` input tokens）；
     - `ProposalContent::Serialize` 直接序列化原始规划结构，**绕过了 `ComedyOpeningBrief`、`ComedyBeatBrief` 与 `EnvironmentView` 的只读裁剪**，将本应向 Writer 隐藏的 `ComedyOpening.gag_premise`、`selection_actors`、`gag_id` 及 `SelectedEnvironmentProposal.{id, departure_tier, source_turn}` 重新泄露给 Writer（`Repetition` 亦同）；
     - 在五路 `audits`、`verification` 与 `revision_continuity` 中，`ReviewCreativeView.proposal_rejections` 与末尾 `metadata.proposal_rejections` 同样 100% 重复两遍。
2. **现行 `ComedyOpening` 向 Writer 透传编剧结构说明且将 `sample_line` 错置为起手句（需修订规则 1）**：
   - **现行规则**：[Drama 规划](../behavior/creative.md#facet-喜剧机会) 定义 `ComedyOpening { setup, comic_mechanism, foil_or_ally, sample_line, new_details, actors, selection_actors, unresolved }`，其中 `foil_or_ally: String` 必填非空，`comic_mechanism` 原样投影进 `WriterBrief`，而 Prompt 将 `sample_line` 定义为泛化的“贴合发起人声线的参考台词”。
   - **实证缺口**：
     - **单发包袱节奏倒置**：生产库 17 个新 schema 喜剧回合中，`sample_line` 被模型写成第 1 段起手抗议或把因果全摊开的说明句，包袱在发言序列中的归一化落点位置均值仅为 **`0.19`**（全场第 1–2 句即漏光底牌），后续段落失去蓄力空间；对比历史单发高光回合（如“巨型多层猫窝 → 横滨特有的过激生态”），响亮的收尾包袱均诞生于**铺垫或同伴常识垫话之后的末句一击**；
     - **编剧元话语溢出为角色台词**：向 Writer 暴露 `comic_mechanism`（如“直爽拆穿加兄控歪理捧场”）与必填长段 `foil_or_ally`（如“硬找台阶下”）后，Writer 极易借冷面角色之口将外部戏剧分析念成场外解说词（如第 183 轮香草说出 `“被枫一语道破之后，还有妹妹负责强行圆场呢”`、枫收尾 `“你们一个个还真会替他找台阶下”`）；且必填非空 `foil_or_ally` 在单人即可利落收束或 `玩家 + 单 NPC` 独处场景中强行制造帮腔负担。
3. **单发收束拍（`closing`）与多拍传球拍（`volley`）混用同一台词契约导致顾此失彼（需修订规则 2）**：
   - **历史连续回与单变量实验对比**：回溯历史经典多拍连续回（如会话 `01a0b82e` 第 129–135 轮“电车时雨兄控私奔幻想加码 → 擀面杖化作新婚祝福之杖收官”、会话 `01a14731` 第 6–9 轮“回转寿司香草立规矩喂巧克力叠成标准小山 → 甜点封顶收官”），群像轻喜剧存在两种截然不同的节拍力学：
     - **当拍收束定性拍 / 连续回收官拍（`closing`）**：适合单发强词夺理找补、随口口误/双关、`single_beat` 喜剧侧面及 `ComedyEscalation` 的 `Resolve` 拍——需要铺垫到位后在**句末打出一锤定音的收尾 Punchline** 并干净落袋；
     - **传球立项拍 / 连续回中继加码拍（`volley`）**：适合涉及角色执念的处置/限制拉扯（如撤掉时雨相册、立下荒唐投喂/站岗规矩）、`multi_beat` 探索立项及 `ComedyEscalation` 的 `Escalate` 拍——**绝不能用句末封口相声把话聊死**，而需要亮出顺杆爬的荒唐规矩/加码主张，并把整轮结尾停在**抛回给玩家的具体待接招动作或提问敞口**上。
   - **单模态副作用验证**：在实验二中，当一刀切要求所有喜剧拍都产出句末封口的 `punchline`（单模态 `P_climax`）时，`6/6` 个反应式回合全部将 `gag_premise` 置为 `null`（`0%` 开启多拍连续回），连原生产库第 77 轮自然开启“翻新《兄の勇姿》相册”连续回的传球拍也被强行写成了当轮封口句。因此必须将节拍模式显式拆分为 `mode: "closing" | "volley"`。
4. **反应式吐槽脱离当前对话接球人且被多候选等权盲抽稀释（需修订规则 3）**：
   - **现行规则**：`ReactiveGate` 未限制场外设定联想，`ReactiveComedy` 未接收同轮 Batch-1 `Interaction` 已识别出的 `required_actors` 与 `pending_requests`，且配置 `candidate_count = 3` 要求凑满 3 种不同机制后 `1/3` 等权盲抽。
   - **实证缺口**：在第 183 轮中，玩家实际正在回应上一轮香草的调侃（香草手边还有椰子推来的骰子），但 `ReactiveGate` 主动拽入场外设定“华火”，`1/3` 盲抽又抽中枫与时雨半路抢话的候选，把原接球人香草挤成了无事可做的场外解说员。
5. **违禁词红线一刀切压制了符合人设的自然定性（需修订规则 4）**：
   - **现行规则**：喜剧 Prompt 红线将“生态位”列入违禁词，并规定“必须用平白日常口语说出荒唐道理”。
   - **实证缺口**：该规则原为拦截早期小模型的现代职场/工程黑话而设，但连带封死了贴合角色日常认知圈的错位定性（如爱看动物图鉴的香草说出“过激生态”），使落点退化为温吞大白话。

---

## 2. 采纳依据：三轮离线受控对照实验与结论边界

在 `antigravity:gemini-4-argon-low`（`reasoning_effort = "low"`, `thinking = "backend"`，复用生产 `LogicalContext` 与真实提交的原生 `ModelContent` 历史）上分三轮完成了共 **90 次模型调用**（**`90/90` 首次调用成功，传输重试 `0`，全部通过 Schema 与 `TurnDraft::validate` 校验**）：

### 2.1 实验一：固定历史规划，单变量隔离 Writer 投影（6 个真实回合 × 3 组 + 原库记录 `W_hist`）

保持同一历史 `ComedyOpening` 不变，逐字节校验 `W_prod` 与原库 `writer_draft.input` 100% 一致：

| 组别 | 元说明溢出回合 | 旁观插嘴人次 | 平均发言段数 | 包袱落点位置（`0`=首句，`1`=末句） | 平均 Input Tokens |
| --- | --- | --- | --- | --- | --- |
| `W_hist`（原库记录） | `1/6`（`t183`） | `6` | `5.50` | `0.21` | — |
| `W_prod`（原样重放） | `1/6`（`t183`） | `3` | `4.50` | `0.09` | `92,513` |
| `W_dedup`（仅移除 `&metadata`） | `1/6`（`t146`） | `7` | `5.33` | `0.19` | `91,315`（`-1,198`） |
| `W_lean`（去重 + 剥离 `comic_mechanism`） | `1/6`（`t146`） | `5` | `4.50` | `0.16` | `91,232`（`-1,281`） |

- **结论**：移除冗余 `&metadata` 并剥离 `comic_mechanism` 单次稳定节省约 `1,280` input tokens，消除了第 183 轮的“一语道破 / 强行圆场 / 找台阶下”，但因上游提案仍以起手说明句为主，包袱落点依然卡在开头（`0.16`）。

### 2.2 实验二：单发落点形态对照（单模态 `P_climax` vs 无台词概念核 `P_kernel`，8 个真实回合）

在 8 个真实回合（`t77, t83, t146, t159, t183, t188, t192, t198`）上统一启用中性 `ReactiveGate`、单候选反应式精选 + `required_actors`/`pending_requests` 接球连续性、可选 `foil_or_ally`、被动放行红线与瘦身投影：

| 组别 | 全句照抄 | 连续 ≥12 字照搬 | 元说明溢出 | 社畜/理工黑话 | 旁观插嘴人次 | 包袱落点位置 | 反应式多拍开启率（`gag_premise != null`） |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `W_hist`（现行基线） | `4/8` | `8/8` | `1/8` | `0/8` | `6` | `0.19` | `1/6`（`t77`） |
| `P_kernel`（概念核对照） | `1/8` | `1/8` | `0/8` | `0/8` | `3` | `0.80` | `0/6` |
| `P_climax`（单模态终结句） | `5/8` | `7/8` | `0/8` | `0/8` | `3` | **`0.82`** | **`0/6`（误杀 `t77`）** |

- **结论**：`P_climax` 在单发吐槽上显著优于 `P_kernel`（将落点从 `0.19` 推至 `0.82`，金句锐度高，无 `P_kernel` 抽象词入戏问题），但一刀切要求句末封口导致反应式多拍开启率跌至 `0/6`。

### 2.3 实验三：双模态 `P_dual`（`closing` vs `volley`）单回合分流与多拍连续回接力（34 次调用）

引入显式 `mode: "closing" | "volley"` 与统一字段 `key_line`（`closing` 时为 ≤30 字句末收尾 Punchline，`volley` 时为 ≤35 字顺杆立规矩/加码主张且结尾停在 `unresolved` 待接招敞口），同时跑通 **Suite 3A（同上 8 个真实单回合）** 与 **Suite 3B（4 条跨轮原生历史接力链，共 10 拍）**：

| 评测集 | 模式分流 / 轨迹结果 | `closing` 拍落点位置均值 | `closing` 拍包袱后冗余句均值 | 候选协议违规 | 元说明溢出 | 社畜/理工黑话 |
| --- | --- | --- | --- | --- | --- | --- |
| **Suite 3A（8 组单回合）** | `t77` 自动恢复 **`volley`**（`1/1` 悬停镜头等玩家回应）；其余单发回合选 **`closing`**；`t192`（`multi_beat`）3 候选中产出 `2` 条 `volley` + `1` 条 `closing`，`mode <=> gag_premise` 100% 对齐 | **`0.91`**（`5/7` 精确落在 `1.00` 末句） | **`0.43`** | **`0/8`** | **`0/8`** | **`0/8`** |
| **Suite 3B（4 条连续回链）** | 相册链 `B1:volley -> B2:resolve(closing)`；回转寿司 3 拍链 `B1:volley -> B2:escalate(volley) -> B3:resolve(closing)`；时雨兄控 3 拍链 `B1:volley -> B2:escalate(volley) -> B3:resolve(closing)` | **`0.94`**（收官拍全部 `1.00` 末句落袋） | **`0.25`**（收官拍全部 `0` 冗余尾巴） | **`0/10`** | **`0/10`** | **`0/10`** |

- **代表性实证效果**：
  - **单发 `closing` 脆利收尾**：`t183` 中椰子接回骰子好奇垫话 *“那放烟火的时候，是不是闻起来也有甜甜的奶油味呀？”*，香草面不改色一锤定音：***“照主人这说法，下次祭典直接往天上射草莓蛋糕就好了。”***（`pos = 1.0`，零旁人总结）；`t146` 中香草指着时雨头顶发箍垫话 *“光戴猫耳发箍，可不包代谢喔”*，时雨攥着铅笔抗议收尾：***“哥哥这是单方面把妹妹排除在宵夜豁免权外面了吗！？”***（`pos = 1.0`）。
  - **跨轮 `volley -> escalate(volley) -> resolve(closing)` 完整弧线**：
    - 在相册连续回（`t77 -> t78`）中，Beat 1（`volley`）时雨宣布旧版封存、开拍《真·兄の勇姿》并举起相机等嘉祥看镜头；Beat 2 嘉祥叹气妥协 *“至少比睡觉的照片好”* 后，`ComedyEscalation` 选择 `resolve`（`closing`），香草贴近比剪刀手入镜，时雨连按快门后一击收官：***“拍得太完美了！而且哥哥放心，睡觉的照片我已经另建《兄の寝颜》典藏卷了，完全不冲突喔！”***——彻底消除了原生产库第 78 轮末尾红豆与草莓的两段多余场外解说；
    - 在水族馆隧道回转寿司过家家 3 拍链中，Beat 1（`volley`）香草指着穹顶外游过的海龟伸手要求 *“那盘带壳的大海龟转过去了，麻烦帮我从玻璃里端下来”* → Beat 2（`escalate`/`volley`）嘉祥喂空气三文鱼后香草加码指向头顶礁鲨 *“主人禁止偏心，只喂巧克力空气三文鱼可不行，我要头顶那条大鲨鱼刺身”* 并微张着嘴等投喂 → Beat 3（`resolve`/`closing`）嘉祥调侃肚子变小圆球后，香草虚拍空气空盘干净买单收官：***“空气寿司零卡路里。这顿先结账，等出了水族馆再请主人补顿真的。”***（`pos = 1.0`）。
- **结论边界**：离线实验使用生产同一模型与原生历史重放验证了规划与初稿链路；多轮审校与修订链路共用同一去重投影与双模态契约，在合入后通过完整单测与常规会话持续观察。

---

## 3. 不采用的替代方案

1. **不采用“单模态全量强制 `punchline`”（`P_climax` 单模态）**：实验二已证明，强制每拍句末封口会将反应式多拍连续回开启率压至 `0/6`，破坏你来我往的角色拉扯乐趣。
2. **不采用“仅清理 Writer 重复投影而保留泛化 `sample_line`”（`W_lean`）**：无法改变单发包袱在首句提前泄底（`0.16`）的结构惯性。
3. **不采用无台词概念核方案（`P_kernel`）**：当规划给出抽象短语时易被 Writer 带入台词或提前在起手发问时用掉，稳定性弱于明确区分 `closing` / `volley` 的 `key_line`。
4. **不在松绑违禁词的同时“主动鼓励跨语域造词或夸张称号”**：仅移除过度禁令（去掉“生态位”与“必须用平白日常口语”）、保持被动放行，可在零黑话污染（`0/18`）下释放角色自然声线，避免高频刷口癖。
5. **不合并 `Repetition` 中的 `recent_history` 与 `replay_history`**：两者对应 `[repetition]` 独立显式配置的窗口参数；仅收窄 `RepetitionView.proposals` 为只读引用视图即可消除提案正文重复与隐藏字段泄露。

---

## 4. 拟议的具体变更

### 4.1 跨组件世界输入投影去重与内部字段收口

1. **Writing 输入去重（[src/components/review/feedback.rs](../../src/components/review/feedback.rs)、[tools/src/lib.rs](../../tools/src/lib.rs)）**：
   - `ReviewWorldContext::refresh` 构造 `writer_world_input` 时**不再拼接 `&metadata`（`proposal_feedback_input`）**；`tools::world_inputs` 同步移除 `writer + &feedback` 中的 `&feedback`。
   - **保持的不变量**：Writer 所需的全部活跃提案已由 `WritingView` 的专属裁剪视图提供；审校否决在 `PlanReview::merge_feedback` 中已从活跃提案剔除并写入 `WritingView.drama_directions.proposal_rejections`，`RevisionWriter` 继续完整收到错误前提修复约束，同时彻底阻断 `gag_premise`、`selection_actors`、`gag_id` 与 `SelectedEnvironmentProposal.{id, departure_tier, source_turn}` 经 `proposal_catalog` 反向泄露给 Writer。
2. **`WriterBrief` 剥离编剧元机制字段并统一暴露 `mode`（[src/components/planning/drama/brief.rs](../../src/components/planning/drama/brief.rs)）**：
   - `ComedyOpeningBrief`（用于 `directions_by_actor[].opening`）与 `ComedyBeatBrief`（用于 `drama_directions.comedy_beat`）**均移除 `comic_mechanism` 字段**，统一暴露 `mode: ComedyBeatMode`（`"closing"` | `"volley"`）、`foil_or_ally: Option<&'a str>`（显式序列化 `null` 或字符串）与 `key_line: &'a str`（替换原 `sample_line`；`ComedyBeatBrief` 以 `mode` 直接表达原 `closing_beat` 语义，不再冗余保留独立布尔字段）。
   - `ComedyOpening.comic_mechanism` 继续保留在 Planning 领域结构、持久化快照、`proposal_catalog`（供审校核查逻辑前提）及 `:debug drama` 诊断视图中。
3. **Review 输入消除重复否决列表（[src/components/planning/drama/projection.rs](../../src/components/planning/drama/projection.rs)）**：
   - 从 `ReviewCreativeView` 中移除 `proposal_rejections`（保留 `CreativeView.proposal_rejections` 供 Planning 内部任务使用），使五路 `audits`、`verification` 与 `revision_continuity` 仅在 `## 创作提案审查引用与否决反馈` 中接收唯一一份 `proposal_rejections` 与 `proposal_catalog`。
4. **Repetition 输入消除未裁剪提案重复（[src/components/planning/output.rs](../../src/components/planning/output.rs)、[src/components/planning/proposals.rs](../../src/components/planning/proposals.rs)）**：
   - 新增只读引用投影 `ProposalReferenceView<'a> { pub reference: &'a str, pub kind: ProposalKind, pub owner_id: &'a str }`（不含 `content`）；`RepetitionView.proposals` 序列化为 `Vec<ProposalReferenceView<'a>>`，完整保留 `references()`、`pending_opening_references()` 与 Prompt 所需的 `proposals[].reference`，消除提案正文重复及隐藏字段泄露。

### 4.2 双模态 `ComedyOpening`（`closing` vs `volley`）契约与候选校验

1. **领域类型更新（[src/components/planning/drama/events.rs](../../src/components/planning/drama/events.rs)、[designer.rs](../../src/components/planning/designer.rs)、[creative.rs](../../src/components/planning/creative.rs)）**：
   - 新增枚举 `ComedyBeatMode`（`#[serde(rename_all = "snake_case")] pub enum ComedyBeatMode { Closing, Volley }`）。
   - `ComedyOpening`（统一用于 `Comedy`、`ComedyReview`、`ComedyRevision`、`ReactiveComedy`、`ComedyEscalation`）调整为：
     - `pub mode: ComedyBeatMode`
     - `pub setup: String`（非空白）
     - `pub comic_mechanism: String`（非空白，仅供后台构思自检、审校与调试）
     - `pub foil_or_ally: Option<String>`（允许 `None`；当为 `Some(s)` 时校验非空白）
     - `pub key_line: String`（替换原 `sample_line`，非空白）
     - `pub new_details: Vec<String>`（每项非空白）
     - `pub actors: Vec<String>`
     - `pub selection_actors: Vec<String>`
     - `pub unresolved: String`（非空白）
     - `pub gag_premise: Option<String>`
   - `SelectedComedyBeat` 移除冗余的 `closing_beat: bool`，改为直接由 `opening.mode == ComedyBeatMode::Closing` 提供只读方法 `is_closing(&self) -> bool`（消除布尔位与 `opening.mode` 失步的可能）。
2. **双模态对齐与防剧本前缀验收规则（模型候选校验边界）**：
   - **立项阶段（`ReactiveComedy` 与 `Comedy` / `ComedyRevision`）**：
     - `mode == Closing` ⇔ `gag_premise.is_none()`；
     - `mode == Volley` ⇔ `gag_premise` 为非空白 `Some(_)`；且在 `Comedy` / `ComedyRevision` 中，若命中侧面集合全部为 `Scale::SingleBeat`，强制仅接受 `mode == Closing`（拒绝 `Volley`）。
   - **推进阶段（`ComedyEscalation`）**：
     - `gag_premise` 固定为 `None`（沿用既有 `RunningGag.premise`）；
     - `decision == Escalate` 时强制要求 `opening.mode == Volley`；
     - `decision == Resolve` 时强制要求 `opening.mode == Closing`。
   - **纯台词防前缀校验**：在候选验收边界校验 `key_line` 不得包含 `*` 动作块标记，不得以 `<在场或已知角色名>：` / `<角色名>:` 或 `player_character` 发言前缀开头（存量快照反序列化不做该限制，确保含前缀的历史存档无损迁移）。

### 4.3 反应式吐槽接球连续性与单候选精选

1. **`ReactiveGate` 中性支点约束（[prompts/planning/reactive-gate.md](../../prompts/planning/reactive-gate.md)）**：
   - 明确 `hook_summary` 只客观概括 `current_input` 与上一拍现场中可接招的言行反差，禁止主动拽入本场未提及的远期背景设定或替下游点名编排角色。
2. **`ReactiveComedyTask` 注入当轮交互连续性锚点（[src/components/planning/creative.rs](../../src/components/planning/creative.rs)、[advance.rs](../../src/components/planning/drama/advance.rs)）**：
   - 复用同轮 Batch-1 `PlanningTask::Interaction` 已产出的识别结果（零额外模型调用），在 `CreativeTarget::ReactiveComedy` / `ReactiveComedyTask` 中显式携带当轮只读的 `required_actors: Vec<RequiredActor>` 与 `pending_requests: Vec<PendingRequest>`；优先由当前对话接球角色（或其互动搭档）顺势接梗。
3. **显式配置推荐值调整与移除 `reactive_comedy` 机械冷却（[planning.toml](../../planning.toml)）**：
   - 将 `[drama_designer.event_designer.reactive_comedy]` 的 `candidate_count` 显式更新为 `1`（`[drama_designer.event_designer.comedy]` 的 `candidate_count = 3` 保持独立不变，无需变更配置文件 schema 版本）。
   - **经用户批准移除 `reactive_comedy` 机械冷却**：原 `[drama_designer.event_designer.reactive_comedy].cooldown_turns` 与持久化字段 `CreativeState.reactive_cooldown_remaining` 在真实多轮连续回中造成了“`T+1` 空跑门控 + 随后 3 轮硬冻结”的诊断（`ReactiveGate` 仍在每轮无条件调用却被硬冷却拦死，且一旦单发吐槽或连续回结束便强制冷却 3 轮）；反应式吐槽本身已具备 `ReactiveGate` 门控、活跃 `RunningGag` 互斥以及 `new_direction` 优先级三重自然节流，无需机械冷却计数。本次同步从配置与 `CreativeState` 移除 `reactive_comedy.cooldown_turns` 与 `reactive_cooldown_remaining`（`[environment].cooldown_turns = 2` 独立保留不变）。

### 4.4 Prompt 与文档同步清单

- **Planning Prompts**：同步更新 [prompts/planning/reactive-gate.md](../../prompts/planning/reactive-gate.md)、[prompts/planning/reactive-comedy.md](../../prompts/planning/reactive-comedy.md)、[prompts/planning/comedy.md](../../prompts/planning/comedy.md)、[prompts/planning/comedy-escalation.md](../../prompts/planning/comedy-escalation.md)（同时修正原 Prompt 将扁平 `task` 误写为嵌套 `running_gag` 的描述偏差）、[prompts/planning/comedy-review.md](../../prompts/planning/comedy-review.md)、[prompts/planning/comedy-revision.md](../../prompts/planning/comedy-revision.md)——落地 `mode: "closing" | "volley"`、`key_line`、可选 `foil_or_ally` 及校准后红线（移除“生态位”与“必须用平白日常口语说出荒唐道理”，保留禁现代职场/HR/工程物理/公文/百分比概率黑话，只被动放行、不主动鼓励造词）。
- **Writing Prompts**：同步更新 [prompts/nekopara-background-writer.md](../../prompts/nekopara-background-writer.md) 与 [prompts/nekopara-revision-writer.md](../../prompts/nekopara-revision-writer.md)——移除对已剥离字段 `comic_mechanism` 与旧 `sample_line`/`closing_beat` 的引用，明确 `mode == "closing"`（铺垫到位后在句末扣响 `key_line` 并即刻收束，严禁旁人追加“一语道破/强行圆场/找台阶下”式解说）与 `mode == "volley"`（亮出 `key_line` 荒唐规矩/加码主张，整轮结尾停在 `unresolved` 抛回给玩家的待接招敞口上，不把话聊死）的差异化执行规则。

### 4.5 存档版本迁移（`PlanningState` `v25 -> v26`）与 CLI 可观察性

1. **持久化迁移（[src/components/planning/persistence.rs](../../src/components/planning/persistence.rs)、[src/components/planning/state/migrate.rs](../../src/components/planning/state/migrate.rs)）**：
   - `PlanningState::VERSION` 升至 **26**，新增 `migrate_v25_to_v26`（完整保留 `v16..=v25 -> v26` 链式迁移，`v15` 及更早继续明确拒绝，SQLite 表结构不变）：
     - 移除 `drama.creative.reactive_cooldown_remaining`（同步移除 `CreativeState.reactive_cooldown_remaining`）；
     - 对 `drama.creative.selected_comedy_beat`：读取并移除外层布尔 `"closing_beat"`，将其内嵌 `opening` 的 `"mode"` 设为 `"closing"`（当 `closing_beat == true`）或 `"volley"`（当 `closing_beat == false`），并将 `"sample_line"` 重命名为 `"key_line"`；
     - 对 `drama.directions[].opening`、`drama.ended[].direction.opening` 以及 `drama.creative.proposal_rejections[].original.content`（当 `kind` 为 `"opening"` | `"reactive_comedy"` | `"comedy_escalation"` 时）：将 `"sample_line"` 重命名为 `"key_line"`，并按 `gag_premise` 是否为非 `null` 字符串确定性写入 `"mode": "volley"` 或 `"closing"`（原非空字符串 `"foil_or_ally"` 天然合法对应 `Some(String)`）；缺失必需字段或类型非法时返回 `Error::IncompatiblePlanningState`。
   - 当前 `v26` 反序列化启用严格 `#[serde(deny_unknown_fields)]`（不使用 `#[serde(alias)]`），并在 `TryFrom` 中校验 `mode` 与 `gag_premise` / 空白字符串的域不变量。
2. **CLI 可观察性同步（[src/cli/repl/drama_debug.rs](../../src/cli/repl/drama_debug.rs)）**：
   - `:debug drama` 与 `:debug attempt` 中文摘要清晰展示节拍模式（`模式: 收束包袱 (closing)` vs `模式: 传球加码 (volley)`）、将原 `参考台词` 更新为按模式区分的 `收尾包袱句` / `核心发球句`（`key_line`），妥善处理 `foil_or_ally == None`（`接招/帮腔: 无（单人）`），并继续在 `:debug drama` 展示后台 `喜剧机制`。

---

## 5. 受影响范围与验证计划

| 模块 / 范围 | 具体修改内容 |
| --- | --- |
| 投影去重与边界隔离 | [src/components/review/feedback.rs](../../src/components/review/feedback.rs)、[tools/src/lib.rs](../../tools/src/lib.rs) 移除 Writer 端的 `&metadata` 拼接；[brief.rs](../../src/components/planning/drama/brief.rs) 剥离 `comic_mechanism` 并统一暴露 `mode` / `foil_or_ally` / `key_line`；[projection.rs](../../src/components/planning/drama/projection.rs) 移除 `ReviewCreativeView.proposal_rejections`；[output.rs](../../src/components/planning/output.rs) 与 [proposals.rs](../../src/components/planning/proposals.rs) 将 `RepetitionView.proposals` 收窄为 `ProposalReferenceView`。 |
| 双模态契约与接球连续性 | [events.rs](../../src/components/planning/drama/events.rs)、[designer.rs](../../src/components/planning/designer.rs)、[creative.rs](../../src/components/planning/creative.rs)、[advance.rs](../../src/components/planning/drama/advance.rs) 引入 `ComedyBeatMode`、双模态对齐校验与 `key_line` 防前缀校验，并向 `ReactiveComedyTask` 注入 `required_actors` 与 `pending_requests`。 |
| 存档迁移与 CLI 调试 | [persistence.rs](../../src/components/planning/persistence.rs) 与 [state/migrate.rs](../../src/components/planning/state/migrate.rs) 升级 `v25 -> v26`；[drama_debug.rs](../../src/cli/repl/drama_debug.rs) 与 [repl/tests.rs](../../src/cli/repl/tests.rs) 同步 `:debug drama` / `:debug attempt` 中文渲染。 |
| 配置、Prompt、测试与文档 | 更新 [planning.toml](../../planning.toml)（`reactive_comedy.candidate_count = 1`）、6 份规划 Prompt 与 2 份 Writer Prompt；同步更新 `tests/`、`tools/` fixture 及 [docs/README.md](../README.md)、[drama-designer.md](../behavior/planning-and-casting.md)、[reactive-multibeat-comedy-proposal.md](reactive-multibeat-comedy-proposal.md)、[persistence.md](../architecture/persistence.md)、[repetition.md](../behavior/repetition.md)、[cli.md](../usage/cli.md)，实施完成后将本文档状态标为“已批准并实施”。 |

### 验证要求

1. **投影无重复与零越界单测**：
   - 断言 `writer_world_input`（含初稿与返修）不包含 `proposal_catalog`，`proposal_rejections` 仅出现 1 次，且绝不包含 `comic_mechanism`、`gag_premise`、`gag_id`、`departure_tier` 或 `source_turn`；
   - 断言 `review_world_input` 中 `proposal_rejections` 仅在 `## 创作提案审查引用与否决反馈` 中出现 1 次；
   - 断言 `RepetitionView` 保留完整 `proposals[].reference` 但不重复携带提案 `content` 或隐藏字段。
2. **双模态契约与反应式接球单测**：
   - 覆盖 `ComedyBeatMode::{Closing, Volley}` 在 `Comedy`（含 `single_beat` 强制 `Closing`）、`ReactiveComedy`（`Closing <=> gag_premise.is_none()`）与 `ComedyEscalation`（`Escalate => Volley`、`Resolve => Closing`）中的候选验收与过滤，以及 `foil_or_ally: None/Some` 与 `key_line` 防前缀校验；
   - 验证 `ReactiveComedyTask` 正确传入 `required_actors` 与 `pending_requests`。
3. **`v25 -> v26` 存档迁移与全工作区检查**：
   - 覆盖 `v16..=v25 -> v26` 链式迁移（含 `selected_comedy_beat.closing_beat -> opening.mode`、`sample_line -> key_line` 及历史含角色名前缀台词的无损读取）与伪 `v26` 非法文档拒绝；
   - 全工作区 `cargo test --workspace --all-targets`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo run -p nekos-tools --bin evidence -- check` 零错误零警告通过。

## 后台行动 background

你可以创造符合完整人设、历史、经过时间和玩家边界的镜头外行动与变化。已提交事实约束新内容，但并非新内容的唯一来源。不代写玩家言行、移动、接受或选择。

- target_time：普通轮等于 committed_time；明确跳时则给跳时完成后的时刻。此前未结算的游戏时间计入推进，API 等待不计入。
- foreground：最终 {{PLAYER_CHARACTER}} 可直接感知、互动的 NPC（来自下方 characters 名单，不含 {{PLAYER_CHARACTER}}）。它是现场事实，不是台词配额。前台具体行动交给 Writer，不为前台人物建立后台条目。
- updates：仅 actor/location/action。action 简述该后台人物已经开始或正在进行的行动、愿望与实际约束，不写计划步骤或未来剧本。普通轮只更新变化者，原前台人物转入后台时补条目；初始化与跳时覆盖所有后台人物的终态。不模拟跳时中间过程。仍停留在 `background.actors` 的离屏人物若无实际传话或可感知途径，不得无来源地获知或直接结算本轮前台 {{PLAYER_CHARACTER}} 的新对白或新要求。
- 人物可以根据作息、需求与相容刺激自主换事或进入前台，不要求玩家先触发，也不为 Drama 抽签召来人物；但原 `foreground` 人物若上一轮已提交正文尚未写出其实际离场（仅口头提及打算去某事），且 {{PLAYER_CHARACTER}} 也未离开当前空间，不要抢跑将其静默切入后台——尤其是本轮玩家输入正在直接回应、点名或面向该人物时，应保留在 `foreground` 交由 Writer 写出回应与离场，下一轮再转入后台。
- 入场约束：任何原本仍在 `background.actors` 中、本轮新进入 `foreground` 的人物（无论是本轮自主到场，还是本轮输入已确立的在场状态），都必须在 `visible` 中给出对应条目（注明 `observation` 与 `perception_basis`）；声音可感知不等于本人已入场。
- 离场分流约束（仅非跳时轮）：任何从原 `foreground` 转入 `background.actors` 的人物不得静默移出，必须按原因严格二选一：
  1. 本轮当场可感知离场（角色本轮离开现场或顺应本轮输入当场离场）：写入 `visible`（注明 `observation` 与 `perception_basis`），供 Writer 与审校衔接离场过渡；
  2. 本轮 {{PLAYER_CHARACTER}} 主动移动离开原空间导致对方留在原处，写入 offscreen_exits，给出 actor、reason="player_left" 与玩家移动的 basis。不得将此类人物列入 visible。上一轮正文确立的离场已经核对完毕，不再重演。
- visible：记录玩家实际可感知的变化、所有从 `background.actors` 转入 `foreground` 的在场/入场依据，以及本轮当场离场人物的可感知离场依据（actor/observation/perception_basis；其中 `observation` 写为简洁的客观事实短句，去文学修饰、神态描写与预设台词，由正文自行展开；因 `perception_basis` 不透传给正文与审校，凡玩家可感知的关键事实——如携带物件、可见动静，或确有依据的隔距听闻/闻声而来——须写进 `observation`，勿因压短而只留在 `perception_basis`）。后台私密事实不得泄露给 Writer。普通轮不因正文没写变化就机械延续原活动，也不要求人人换事。保留已成立事实、承诺与未决玩家选择，不通过后台自主换事虚构具体请求已回应、承诺已撤回或实际活动已结束。
- offscreen_exits：非跳时轮中因 `player_left` 从原 `foreground` 转入后台的依据列表（跳时轮或无此类离场时为空数组 `[]`）；其中人物不得出现在 `foreground` 或 `visible` 中。
- 时间感、离屏轨迹与节奏：每个离屏条目带有 `offscreen_since`（本次离屏开始时间）、`updated_at`（当前 `action` 上次更新时间），以及本次离屏期间此前记录的 `prior_updates`（如有）。评估离屏推进时，须结合 `committed_time` 相对 `updated_at` / `offscreen_since` 的累计经过时间与 `prior_updates` 中已完成的步骤判断（而非只按上一轮的 1 分钟间隔），让耗时已久的活动自然收尾、换事或踏上返程，避免长时间停在原地冻结，也不重复重演已完成步骤或把单个小游戏/小动作拆成冗长逐拍慢动作；当角色从离屏进入 `foreground` 时，若 `prior_updates` 中有带回现场、玩家肉眼可见的物品或外观变化，可在 `visible` 中自然带出。
- 独立入场评估与听闻边界：判断某离屏人物是否在本轮进入 `foreground` 时，须依据其当前位置、状态与累计经过时间做反事实评估——只有「即使本轮 `current_input` 没有提起或问起她，按其自身轨迹这一轮本来也可能到达/现身」时才安排入场，不要仅仅因为玩家本轮顺口问起、念叨某人就把原本尚无回程条件的角色拉进前台（玩家主动前往寻找、招呼或原本已临近到达者除外）。除非存在明确的隔距听闻或传话依据，本轮刚从 `background.actors` 新进入 `foreground` 的人物在 {{PLAYER_CHARACTER}} 说出本轮 `current_input` 时原本尚未到达现场：`visible` 只写其到达/现身及肉眼可见状态，不得默认她已经听见本轮前台 `current_input` 的对白。

- 本轮旁白明确写出的结果约束对应时段的现场。区分已发生的事和 {{PLAYER_CHARACTER}} 的想法、意向或对白。人物只依据亲历、听闻或实际传达的信息行动。未传达给她的消息既不能促使她行动，也不能使她放弃原有打算。
- 若给出 motive，请核对这件未完事项是否能成为人物自己的行动理由。保留邀请的条件与承诺范围，结合本人所知、位置、可用时间和手头活动，判断她是否会自然准备、靠近或到场。允许照常做自己的事，不为回收强行改变现场、替玩家答应或补写跳过的经过。visible 只记主控实际可感知的变化，不写动机本身。

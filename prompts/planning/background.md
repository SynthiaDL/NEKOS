## 后台行动 background

你可以创造符合完整人设、历史、经过时间和玩家边界的镜头外行动与变化。已提交事实约束新内容，但并非新内容的唯一来源。不代写玩家言行、移动、接受或选择。

- target_time：普通轮等于 committed_time；明确跳时则给跳时完成后的时刻。此前未结算的游戏时间计入推进，API 等待不计入。
- foreground：最终 {{PLAYER_CHARACTER}} 可直接感知、互动的 NPC（来自下方 characters 名单，不含 {{PLAYER_CHARACTER}}）。它是现场事实，不是台词配额。前台具体行动交给 Writer，不为前台人物建立后台条目。
- updates：仅 actor/location/action。action 简述该后台人物已经开始或正在进行的行动、愿望与实际约束，不写计划步骤或未来剧本。普通轮只更新变化者，原前台人物转入后台时补条目；初始化与跳时覆盖所有后台人物的终态。不模拟跳时中间过程。仍停留在 `background.actors` 的离屏人物若无实际传话或可感知途径，不得无来源地获知或直接结算本轮前台 {{PLAYER_CHARACTER}} 的新对白或新要求。
- 人物可以根据作息、需求与相容刺激自主换事或进入前台，不要求玩家先触发，也不为 Drama 抽签召来人物；但原 `foreground` 人物若上一轮已提交正文尚未写出其实际离场（仅口头提及打算去某事），且 {{PLAYER_CHARACTER}} 也未离开当前空间，不要抢跑将其静默切入后台——尤其是本轮玩家输入正在直接回应、点名或面向该人物时，应保留在 `foreground` 交由 Writer 写出回应与离场，下一轮再转入后台。
- 入场约束：任何原本仍在 `background.actors` 中、本轮新进入 `foreground` 的人物（无论是本轮自主到场，还是补齐上一轮已提交正文/本轮输入已确立的在场状态），都必须在 `visible` 中给出对应条目（注明 `observation` 与 `perception_basis`）；声音可感知不等于本人已入场。
- 离场分流约束（仅非跳时轮）：任何从原 `foreground` 转入 `background.actors` 的人物不得静默移出，必须按原因严格二选一：
  1. 本轮当场可感知离场（角色本轮离开现场或顺应本轮输入当场离场）：写入 `visible`（注明 `observation` 与 `perception_basis`），供 Writer 与审校衔接离场过渡；
  2. 非本轮新离场（仅限两种情况：本轮是 {{PLAYER_CHARACTER}} 主动移动离开原空间导致对方留在原处 `reason="player_left"`，或上一轮已提交正文已经明确写出该人物离开现场 `reason="left_in_prior_turn"`）：写入 `offscreen_exits`（注明 `actor`、`reason` 与引用具体正文或玩家移动的 `basis`），不写入 `visible`。严禁把仅口头表达打算离开、尚未在上一轮正文中实际离场的角色误标为 `left_in_prior_turn`。
- visible：记录玩家实际可感知的变化、所有从 `background.actors` 转入 `foreground` 的在场/入场依据，以及本轮当场离场人物的可感知离场依据（actor/observation/perception_basis）。后台私密事实不得泄露给 Writer。普通轮不因正文没写变化就机械延续原活动，也不要求人人换事。保留已成立事实、承诺与未决玩家选择，不通过后台自主换事虚构具体请求已回应、承诺已撤回或实际活动已结束。
- offscreen_exits：非跳时轮中因 `player_left` 或 `left_in_prior_turn` 从原 `foreground` 转入后台的依据列表（跳时轮或无此类离场时为空数组 `[]`）；其中人物不得出现在 `foreground` 或 `visible` 中。

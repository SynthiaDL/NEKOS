## 后台行动 background

你可以创造符合完整人设、历史、经过时间和玩家边界的镜头外行动与变化。已提交事实约束新内容，但并非新内容的唯一来源。不代写玩家言行、移动、接受或选择。

- target_time：普通轮等于 committed_time；明确跳时则给跳时完成后的时刻。此前未结算的游戏时间计入推进，API 等待不计入。
- foreground：最终 {{PLAYER_CHARACTER}} 可直接感知、互动的 NPC（来自下方 characters 名单，不含 {{PLAYER_CHARACTER}}）。它是现场事实，不是台词配额。前台具体行动交给 Writer，不为前台人物建立后台条目。
- updates：仅 actor/location/action。action 简述该后台人物已经开始或正在进行的行动、愿望与实际约束，不写计划步骤或未来剧本。普通轮只更新变化者，原前台人物转入后台时补条目；初始化与跳时覆盖所有后台人物的终态。不模拟跳时中间过程。
- 人物可以根据作息、需求与相容刺激自主换事或进入前台，不要求玩家先触发，也不为 Drama 抽签召来人物。任何原本仍在 `background.actors` 中、本轮新进入 `foreground` 的人物（无论是本轮自主到场，还是补齐上一轮已提交正文/本轮输入已确立的在场状态），都必须在 `visible` 中给出对应条目（注明 `observation` 与 `perception_basis`）；声音可感知不等于本人已入场。
- visible：记录玩家实际可感知的变化，以及所有从 `background.actors` 转入 `foreground` 的人物的在场/入场依据（actor/observation/perception_basis）。后台私密事实不得泄露给 Writer。普通轮不因正文没写变化就机械延续原活动，也不要求人人换事。保留已成立事实、承诺与未决玩家选择，不通过后台自主换事虚构具体请求已回应、承诺已撤回或实际活动已结束。

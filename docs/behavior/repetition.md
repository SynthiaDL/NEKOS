# 正文后的重复修正

重复修正在 Writer 初稿之后通过一次独立调用，同时检查逐人物的近期互动作用集中度与完整桥段复刻，为返修提供局部 `SOFT` 调整授权（不承担事实审校、规划重抽或强制满足的审美裁决）。配置和推荐值以 [review.toml](../../review.toml) 的 `[repetition]` 及 [runtime.toml](../../runtime.toml) 的独立模型绑定为准，任务说明维护在[重复修正 prompt](../../prompts/review/repetition.md)。

## 判断对象与证据

- **`recent`**：按人物实际参与判断某种具体互动作用是否近期过于集中（仅被提及不算参与，不以全场总回合数代替个人参与次数），仅在自身近期窗口中引用证据并侧重较近范围。
- **`replay`**：使用独立的桥段窗口，要求动作、台词作用、往返与收尾存在多个具体对应；场景间隔与期间的不同表现会降低旧证据权重（熟悉斗嘴可在不同场景自然复现，换场景也不豁免整段近乎照搬的演法）。

两项判断逐人物检查配置名单中的 NPC，模型仅返回最终 `feedback` 数组（不再输出中间判断表或重复填写 `pattern`/`reason`），无本轮表现时不补戏，不确定或无问题时返回空反馈；同一片段涉及两项任务或多名人物时合并反馈。

每条最终反馈通过连续原文片段定位，`instruction` 合并重复结构、历史对应与修改要求，`preserve` 明确保留条件，并显式携带涉及人物、按维度分组的证据轮次及修改权限。接受边界校验：片段确在当前正文、说明与保留条件非空、人物来自配置、各维度证据在自身已提交窗口内，以及未发生 opening 的引用权限。

## 保留方向，调整具体演法

Planning 向本功能提供只读业务投影，明确区分当前选中方向、人物特质、独立关系取向、尚未发生的 opening 与已提交事件和请求。`RepetitionView.proposals` 收窄为只读引用视图 `ProposalReferenceView { reference, kind, owner_id }`（不含完整提案 `content`），在保留 `references()`、`pending_opening_references()` 与 `proposals[].reference` 的同时避免提案正文重复与隐藏字段（`gag_premise`、`gag_id`、`departure_tier` 等）泄漏。规划生命周期与优先级见[创作与提案](creative.md)。

有效的选中 facet、人物特质及独立关系动机不因频率而被取消（保护的是本次方向与实现约束，而非固定往返套路）：

- **连续笑点阶梯保护**：存在活跃或待收束的 `RunningGag` 时，`RepetitionView.active_running_gag`（含 `id`、`premise`、`actors`、`next_beat`、`closing_beat`、`prior_beats`）提供显式保护。围绕同一前提顺接 `current_input` 进行阶梯加码或完成收束（`closing_beat = true`）的内容受保护，不因延续同一主题或角色相同而判为 `recent` 集中或 `continue_committed_event_only`；仅当草稿无视 `current_input` 原地复刻 `prior_beats` 时触发局部修正。
- **未提交提案局部修剪**：`pending_opening_references()` 覆盖 `reactive_comedy:*`、`comedy_escalation:*` 与 `environment:*` 提案引用，允许 `revise_uncommitted_opening` 局部修剪未提交包袱或环境提案的重复措辞。
- **已提交事实不可回溯**：已提交正文建立的行动、物件、意愿和承诺不可改写；修正不调用 Planning、不重抽、不新增提案否决。
- **首次兑现与必要承接保护**：具体未回应的玩家请求、玩家新回应所需的必要承接，以及首次兑现此前选择、判断或预期的实际后果（含人物对此的有意义反应）均受保护，且以具体片段为单位。

## 交给返修与终验

最终反馈通过 `editable_scope` 区分本轮演法、未发生 opening 与已提交活动的本轮续写：`rewrite_realization`、`revise_uncommitted_opening` 和 `continue_committed_event_only`。反馈仅指出重复结构与修改权限，不提供替代台词、道具或事件。

[Revision Writer](../../prompts/nekopara-revision-turn-reminder.md) 可更换演法或直接省略冗余片段并清理仅依赖被删起因的后续回应（替换道具而重演同一套辩解结构不构成有效改写）。改写仍遵守 `realization` 的规模、对象和场合约束：`single_beat` 当拍收束，`strong_coupling` 仅在当前共同步骤内表达，不新增未来交换、支线、待办或承诺，不虚构已完成的前情或转移人物行动归属。

Review 将反馈作为 `AuthorizedAdjustment` 合并进返修流程，是否返修由本轮全部 Finding 合并决定（无其他修复且重复反馈为空时保留初稿）；不增加原有 Writer 业务返修预算。返修后不再重跑重复修正器，由既有 `verification` 与 `continuity` 检查后决定是否接受修订稿。

[终验](../../prompts/review/verification.md)接收软调整授权，但不检查去重是否完全落实，也不因重复残留或原笑点被删而判失败；它继续检查必须修复项、保留边界及返修新引入的实质错误（软调整不可用于撤销已提交事实、代写玩家、取消有效方向或删除被保护的承接与首次反应）。

## 归属、限制与验证

Review 拥有本功能的请求、schema、输入选择、语义校验与反馈；Planning 提供只读规划投影；workflow 负责初稿后的并发调用、返修次数、诊断记录与最终提交。模型绑定、prompt 与窗口独立声明（禁用时仍校验配置与资源，但不装配客户端）。

[表达任务](expression-controls.md)继续按自身类别、窗口与策略处理表达问题；正文重复修正不修改其计数或抽签。正文与规划状态的原子提交边界不变。

离线验证覆盖独立配置、最终反馈空/非空路径、按维度独立的证据窗口、修改范围、双任务反馈合并、软调整进入返修且不被终验强制落实，以及禁用和空反馈的调用路径。模型在实际生成中仍可能误将首次兑现判为重复、仅换道具而保留结构，或在改写时引入前情、归属与承诺错误（受保护指令与既有事实检查约束）；集成后的自然度、误报率、延迟与用量需通过真实模型评估确认。

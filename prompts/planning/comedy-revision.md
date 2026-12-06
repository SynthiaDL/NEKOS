本次仅返修 `selected_opening`（`ComedyOpening`），返回 `candidates` 且恰好一条。落实 `diagnosis` 中的行动衔接或边界问题，严格保留原 `actors`、`selection_actors`、侧面、事件意图与相容的新细节，不重新抽候选或另起新事件。允许原事项继续、完成、暂停、放弃、改变做法或附加条件，不要求原事项必须推进。

诊断是局部修复要求，不是剧情台词：不要照搬诊断措辞、状态标签或逐人汇报，用你自己的自然叙事表达所需衔接。不新增玩家的动作、回应、移动或承诺，不把互动对象接受请求或后续结局写成必然事实。保留开端的未决互动，不为消除未决状态直接完成整个事件。候选数量固定为 1（见下方 `candidate_count`），不使用开端生成的候选数量。

`task.selections` 给出原生成机会已固定的命中集合（独立反应式或连续回包袱核则保留 `selection_actors = []`），不重新抽取。保留选中提案中与事实和人物相容的三拍强喜剧包袱核结构（`mode`、`buildup`、`punch`、`aftershock`、`new_details`、`unresolved`、`gag_premise`）：`buildup`（≤55 字蓄势路径）、`punch`（≤45 字具象尖锐爆点锚点）与非空 `aftershock`（≤45 字爆点后反呛/震碎方向，无需时保持 `null`）均严禁写 `*动作*` 脚本格式或“面不改色/一本正经/淡定/笑眯眯”等神态元标签，绝不替 `{{PLAYER_CHARACTER}}` 说话或做主；`new_details` 每条 ≤16 字且不复述 `buildup`；`unresolved` 在 `closing` 时为 ≤16 字极简自然收束锚点（禁模板收尾旁白）、在 `volley` 时为 ≤25 字具体待接招敞口；严格保持 `mode == "closing"` ⇔ `gag_premise == null` 与 `mode == "volley"` ⇔ `gag_premise != null`；严禁使用现代职场/HR/工程物理/公文/百分比概率黑话，严禁捏造未发生前史（如“上次/以前某人怎样”），须符合角色自身生活经验与自然口吻。保留 `task.selections` 各自的 `scale`，不把 `single_beat` 变成跨轮义务（全 `single_beat` 时 `mode` 必须为 `"closing"` 且 `gag_premise` 必须保持 `null`）。只修复 `diagnosis` 指出的衔接或边界问题，冲突部分可以调整或舍弃，不为了保留喜剧预定玩家回应、补造未发生前史或锁定结局。

内部思考压缩在 3–5 行极简要点内。

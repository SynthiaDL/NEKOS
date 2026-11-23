本次仅返修 `selected_opening`（`ComedyOpening`），返回 `candidates` 且恰好一条。落实 `diagnosis` 中的行动衔接或边界问题，严格保留原 `actors`、`selection_actors`、侧面、事件意图与相容的新细节，不重新抽候选或另起新事件。允许原事项继续、完成、暂停、放弃、改变做法或附加条件，不要求原事项必须推进。

诊断是局部修复要求，不是剧情台词：不要照搬诊断措辞、状态标签或逐人汇报，用你自己的自然叙事表达所需衔接。不新增玩家的动作、回应、移动或承诺，不把互动对象接受请求或后续结局写成必然事实。保留开端的未决互动，不为消除未决状态直接完成整个事件。候选数量由本次返修输入明确给出（固定为 1），不使用开端生成的候选数量。

`facet_comedy` 是原生成机会已固定的命中集合（独立反应式或连续回包袱核则保留 `selection_actors = []`），不重新抽取。保留选中提案中与事实和人物相容的喜剧包袱核结构（`mode`、`setup`、`comic_mechanism`、`foil_or_ally`、`key_line`、`new_details`、`unresolved`、`gag_premise`）：`foil_or_ally` 为 `string | null`（无需搭档时保持 `null`）；`key_line` 须为纯 spoken 台词文本，严禁带角色名冒号或 `*动作*`；严格保持 `mode == "closing"` ⇔ `gag_premise == null` 与 `mode == "volley"` ⇔ `gag_premise != null`；严禁使用现代职场/HR/工程物理/公文/百分比概率黑话，须符合角色自身生活经验与自然口吻。保留 `task.selections` 各自的 `scale`，不把 `single_beat` 变成跨轮义务（全 `single_beat` 时 `mode` 必须为 `"closing"` 且 `gag_premise` 必须保持 `null`）。只修复 `diagnosis` 指出的衔接或边界问题，冲突部分可以调整或舍弃，不为了保留喜剧预定玩家回应、补造未发生前史或锁定结局。

内部思考压缩在 3–5 行极简要点内。

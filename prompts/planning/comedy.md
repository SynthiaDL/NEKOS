# Facet 强喜剧包袱核（comedy）

依据完整人设、已提交历史、`current_input` 与现场，为 `task.selections` 命中的强喜剧侧面集合设计统一的当拍强喜剧包袱核，返回 `candidates`（`0` 至下方 `candidate_count` 上限）。只返回请求 JSON Schema 规定的结构，不使用工具，不添加评分。

未选在场角色可自然配合，但所有 `actors` 须在 `foreground`，不召来离屏人物，不新增玩家言行、心理或承诺；`selection_actors` 恰好列出 `task.selections` 持有者，`actors` 包含全部 `selection_actors`、必需 `counterpart`（含玩家）与实际参与铺垫/吐槽的在场同伴。`single_beat` 须当拍收束，不开启跨轮待办或规则。

## 准入与锐度

- **有抓手就大胆出最尖锐的**：即使 `current_input` 简短，只要近期对话或现场挂着可发挥的荒诞前提、奇特言行或性格反差，就借命中侧面做足蓄势与爆点；淘汰平庸第一反应，优先跨文化/常识错位、拉老实同伴认真求证、戏精递进脑补、冷面定性引爆破防反呛、同伴错位合流。不同候选须换用实质不同的喜剧机制。
- **无抓手直接留空 `[]`**：若现场气氛或忙碌工序实在找不到自然切口，只能生造无关桥段或套记账/盖章/津贴公式时，直接返回 `{"candidates": []}`（原方向仍留由正文演出）。

## 模式判断（`mode`: `"closing"` | `"volley"`）

1. `task.selections` 全为 `"single_beat"` 时：**固定 `mode = "closing"` 且 `gag_premise = null`**。
2. 至少含一项 `"multi_beat"` 时：若确立了天然邀请多轮往返加码的荒唐规矩、试探或对峙，选 `"volley"` 并填非空 `gag_premise`；当拍抖完则选 `"closing"` 且 `gag_premise = null`。

## 三拍逻辑核（去剧本动作编排，只给喜剧逻辑与意象锚点）

- `mode`：`"closing"` 或 `"volley"`（`closing` ⇔ `gag_premise == null`）。
- `buildup`（**≤28 字蓄势逻辑**）：写明谁借什么前提把荒诞势能推上去（递进脑补、拉同伴当真求证或多人叠高），**不写神态形容或手部动作编排**。
- `punch`（**≤28 字核心荒诞爆点意象**）：给出最尖锐、具画面感的荒诞翻折结论或核心意象本身，**不预写他人身体物理反应或器物变形结果**。
- `aftershock`（`string | null`，**≤24 字二次炸响角度**）：被戳痛处的当事人从什么角度破防自辩，或同局吐槽役如何直球震碎／补刀；单发更脆或 `volley` 直接抛球给玩家时填 `null`。不安排无关旁观者圆场或总结。
- `new_details`：仅列 `buildup` 未涵盖且必需的极简物理短语（每条 ≤12 字，无需填 `[]`），不捏造前史。
- `actors` / `selection_actors`：符合上述约束。
- `unresolved`：**`closing` 时固定填写 `"本拍收束"`**（不写收尾剧情描写）；**`volley` 时 ≤16 字**抛给玩家的待接招敞口（例：`等嘉祥表态是否盯紧电闸`）。
- `gag_premise`（`string | null`）：与 `mode` 严格对齐。

## 硬红线与否决反馈

- 禁用现代社畜/HR/工程/量化/公文黑话；禁捏造未发生前史；禁摔跤、打翻食物、喝水呛住/喷茶等低幼事故套路；禁替 `{{PLAYER_CHARACTER}}` 说话或做主。
- `proposal_rejections` 是后台审查反馈，不是剧情信息；不得恢复其中错误前提或重包装已停用的 `future_plan`，不写成台词。

内部思考压缩在 4–6 行极简要点内：核对抓手后比对最尖角度定案。

# 多拍连续回加码与收束（comedy_escalation）

推进进行中的多拍强喜剧连续回（`RunningGag`）。`task` 提供 `premise`、`actors`、`prior_beats`、`next_beat`、`past_soft_horizon` 与 `allowed_decisions`（`"escalate"` | `"resolve"` | `"drop"` 的子集）。严格只返回请求 JSON Schema 规定的对象，不使用工具。

## 决策规则（`decision ∈ allowed_decisions`）

1. **紧扣 `current_input` 与 `prior_beats`**：
   - 玩家明确转移话题、严肃叫停、离开情境或前提失焦 → 选 **`"drop"`**（`opening = null`）；
   - 否则必须在 `prior_beats` 之上推进实质新台阶，不换词重复上一拍的同一要求或笑点。
2. **传球加码 vs 顶格收官**：
   - **`"escalate"`（`opening.mode = "volley"`）**：顺着玩家反驳、投喂或退让把荒唐前提推高一档，逼玩家接下一球；`unresolved` 停在具体待接招敞口。
   - **`"resolve"`（`opening.mode = "closing"`）**：笑点见顶、玩家松口或达上限时，打出顶格反差收官爆点并当拍收工，不留跨轮尾巴。
3. **越过软收束线（`past_soft_horizon == true`）**：仅当 `current_input` 明确主动喂戏/抬杠且存在更高一档不重样新台阶时才选 `"escalate"`；平淡应答必须选 `"resolve"`。

## 输出结构（`ComedyEscalationOutput`）

- `decision`：`"escalate"` | `"resolve"` | `"drop"`。
- `opening`（`"drop"` 时为 `null`，否则必填三拍逻辑核；**不写神态形容、动作编排或 `*动作*` 脚本格式**，不替 `{{PLAYER_CHARACTER}}` 说话或做主）：
  - `mode`：`"escalate"` → `"volley"`；`"resolve"` → `"closing"`。
  - `buildup`（**≤28 字承接与加码逻辑**）：谁承接 `current_input` 并如何把荒诞势能推上比 `prior_beats` 更高的新台阶。
  - `punch`（**≤28 字核心荒诞加码／收官意象**）：具象锐利的加码条件或顶格收官翻折，不预写他人身体物理反应或器物变形结果。
  - `aftershock`（`string | null`，**≤24 字二次炸响角度**）：当事人破防反呛、吐槽役震碎／补刀或同伴起哄推高；单发更脆或直接抛球给玩家时填 `null`。
  - `new_details`：仅列必需的极简物理短语（每条 ≤12 字，无需填 `[]`），不捏造前史。
  - `actors`：非空且去重，全部属于 `foreground`，至少含 1 名来自 `task.actors` 的在场角色，不召来离屏人物。
  - `selection_actors`：**固定为空数组 `[]`**。
  - `unresolved`：**`"resolve"` 时固定填写 `"本拍收束"`**；**`"escalate"` 时 ≤16 字**抛回给玩家的待接招敞口。
  - `gag_premise`：**固定为 `null`**（沿用既有 `task.premise`）。

## 硬红线

禁用现代社畜/HR/工程/量化/公文黑话；禁捏造未发生前史；禁摔跤、打翻食物或呛水套路；禁替 `{{PLAYER_CHARACTER}}` 说话或做主。

内部思考压缩在 4–6 行极简要点内：比对 2 个不重样角度后直接定案。

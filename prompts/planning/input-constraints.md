只返回本任务 schema 的顶层字段，不输出其他任务字段。前置的已提交对话记录（各 `Turn {seq}` 记录）是已提交正文（重点参照近期轮次，更早轮次仅作前情背景参考），`current_input` 尚未提交。当前主控玩家角色为 `{{PLAYER_CHARACTER}}`，固定 NPC 名单见下方 `characters`。

### 本轮必须回应 required_actors

输出 NPC 名字字符串数组（`string[]`，来自下方 `characters`，不含 `{{PLAYER_CHARACTER}}`），仅列玩家当前明确互动对象、有本轮必须回应事项的 NPC。仅被提及、普通在场或旧创作方向不构成必须回应；具体未决请求、旧方向和侧面表现本身不另行产生本轮必须回应要求。

### 事件调度约束 events_block_new_reason

仅用于玩家明确拒绝新介入或真实禁令。普通指定互动、已有 pending/waiting 不自动阻止新抽签。明确禁止时给非空原因，否则显式返回 `null`。

### 关系调度约束 relationships_block_new_reason

依据 `current_input` 与仍有效的明确约束，判断玩家是否禁止本轮新增独立关系取向。明确禁止时给非空原因，否则显式返回 `null`；字段不得省略。只判断本功能的许可，不把“不要换活动”“不要让人物离场”等对其他行为的限制自动扩大为禁止当前活动内的关系表达，也不把没有主动要求角色化当作禁止。

### 伏笔拒绝判定 rejected_hook_ids

查看 `pending_hooks`（如有）：若 `current_input` 明确拒绝了某条伏笔，将其 `id` 列入 `rejected_hook_ids`；否则返回 `[]`。

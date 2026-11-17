# 建议选项（Options）独立重设计提案

状态：**已批准并实施**。本文档记录重设计动机、契约演进与关键取舍；当前已实现行为以 [配置设计与迁移](../architecture/configuration.md)、[持久化](../architecture/persistence.md)、[运行时架构](../architecture/runtime-architecture.md) 与 [命令行](../usage/cli.md) 为准。

> 阅读语境：本文作为决策记录保留采用时的需求、替代方案、实验依据和验证限制；下文的“现行”“拟议”“本次”均指该决策形成时，不能将历史方案全文用作当前契约。当前行为以状态说明链接的维护文档为准。

---

## 1. 需求与现行设计缺口

NEKOS 早期在 `Writing` 组件中预留了内联建议选项（`writing.toml` 的 `suggested_options_enabled = false` 与 `WriterResultWithOptions`），但长期处于关闭状态。现行结构存在四项根本问题，无法支撑实际游玩需求：

1. **与正文生成/审校/返修强耦合**：内联 `options` 随 `TurnDraft` 一并进入五路并发审校、重复修正、返修 Writer、终验与原生消息历史（`nekos.response.writer`），平白增加每轮上下文开销、审校干扰和返修漂移风险。
2. **不支持第 0 轮及按需触发**：旧选项只能作为回合正文的附属产物生成，刚新建场景（第 0 轮尚未产生 `TurnDraft`）时完全无法获取切入建议；若全局开启又会在玩家本就清楚怎么说的回合造成固定延迟与额度浪费。
3. **缺少针对两类核心卡壳场景的认知与提示词契约**：现行 `prompts/` 已无任何选项生成规范，也没有区分主控角色的认知边界。
4. **交互单一**：旧结构仅有 `{ label, input }` 且只能通过 `:choose <N>` 原样直接提交，既没有帮玩家理解专业/前情依据的背景简注，也不支持预填到输入行微调后再发送。

本次重设计将 `options` 从 `Writing` 解耦为**独立的按需辅助能力（`components::options`）**，聚焦解决两个具体问题：

- **补足主控角色认知差（角色应该懂，但玩家不懂说什么）**：当现场涉及主控角色（如嘉祥作为法式糕点师与店长的烘焙工艺、法语/食材判断、店务安排，或人物指南与前情中已建立的家庭共同记忆、相处分寸）时，给出符合角色专业水准与声线的具体言行，并附简短知识点/背景说明供玩家参考；同时支持玩家给出模糊意图（`:options <想法>`）代拟台词。
- **破除冷场与提供切入点（没有话题/玩家不清楚说什么）**：在第 0 轮开场或上一拍自然收束、NPC 未刻意抛问句收尾时，结合当前时间、场景环境、在场人物状态与搁置事项，提供多角度的自然话题或行动选项。

---

## 2. 需批准的规则与契约变更

根据 [开发规则](../development.md#需要突破规则时)，以下两项契约演进涉及持久层不变量、数据库布局版本与跨组件配置边界，需在获得明确批准后实施：

### 2.1 正交引入 `AttemptKind::{Turn, Options}` 与只读尝试会话完成契约（SQLite `v5 -> v6`）

- **原规则**：[持久化](../architecture/persistence.md#内部命名与准备结果) 规定 `GenerationAttempt` 仅含 `AttemptStatus::{Running, Completed, Duplicate, Failed { error }, Cancelled}` 与 `linked_turn_id: Option<String>`，且所有 `Completed` / `Duplicate` 尝试必须携带非空 `linked_turn_id`；[src/inference/mod.rs](../../src/inference/mod.rs) 的 `Runtime::finish_attempt(attempt, committed)` 将 `committed == None` 一律视为失败/取消，置物理会话为 `Stale` 并关闭。
- **原方案不足的具体原因**：`:options [hint]` 是在同一回合边界内可按需调用、失败重试或多次重刷的非推进型生成（包括第 0 轮 `head == None`），绝不创建 `turns` 行；但按 [可观察性规则](../development.md#可观察性与交互同步演进)，其每次调用仍须记录在 `GenerationAttempt` / `GenerationStage` 中，且同一边界多次调用 `:options` 不应误杀可复用的 `Snapshot` 物理会话，也不应顶掉无参 `:debug attempt` 对上一轮正文尝试的默认指向。
- **考虑过但未采用的替代方案**：
  1. *向 `AttemptStatus` 塞入 `Standalone` 状态*：混淆了“任务种类”与“执行状态”——失败或取消时仍为 `failed`/`cancelled`，无法区分是正文回合还是选项尝试；单轮多次重刷时还会污染默认 `:debug attempt` 指向。
  2. *不记录 `GenerationAttempt`*：违反所有模型调用均须落盘 `GenerationStage` 并支持取消记录与 `:debug attempt` 自省的规则。
  3. *放宽 `Turn` 的 `Completed` 允许 `linked_turn_id = None`*：破坏正文回合“已完成必关联非空 `turn_id`”的核心安全不变量。
- **新契约与保留的不变量**：
  1. **`AttemptKind` 与 `AttemptStatus` 正交分离**：`GenerationAttempt` 新增显式字段 `kind: AttemptKind`（枚举变体 `Turn` / `"turn"` 与 `Options` / `"options"`），`AttemptStatus` 保持纯粹的 `Running | Completed | Duplicate | Cancelled | Failed { error }`：
     - 当 `kind == AttemptKind::Turn` 时：`Completed` 与 `Duplicate` **继续严格要求非空 `linked_turn_id`**，`Running` / `Cancelled` / `Failed` 要求 `linked_turn_id == None`（原回合提交不变量 100% 保持）；
     - 当 `kind == AttemptKind::Options` 时：`Running` / `Completed` / `Cancelled` / `Failed` 均严格要求 `linked_turn_id == None`，且禁止出现 `Duplicate`（单轮内多次 `:options` 均为独立采样，不做回合幂等去重）；完成更新使用 `WHERE id = ?1 AND kind = 'options' AND linked_turn_id IS NULL`。
  2. **SQLite 布局升级 `v5 -> v6`**：`storage-schema` 为 `generation_attempts` 表增加非空列 `kind TEXT NOT NULL`（无 SQL 隐式默认值，插入时显式传入）；`nekos-storage-migrate` 新增 `v5 -> v6` 迁移步骤，在备份后为既有历史行回填 `kind = 'turn'` 并校验布局。
  3. **只读尝试物理会话保留**：`Runtime::finish_attempt` 显式接收完成类型 `AttemptCompletion::{TurnCommitted(&str), ReadOnlyCompleted, Aborted}`。`Options` 成功完成时传入 `ReadOnlyCompleted`，将触碰到的 `Snapshot` 会话置回 `ConversationState::Clean` 并保持原 `authority.parent_turn_id` 不变，使单轮内重复调用 `:options` 可正常复用热会话；仅 `Aborted`（失败或 `Ctrl+C` 取消）置 `Stale` 并关闭句柄。

### 2.2 移除 `Writing` 内联选项，拆分为独立 `Options` 组件与显式配置

- **原契约**：`writing.toml`（`v2`）在 `[draft]` 与 `[revision]` 中声明 `suggested_options_enabled`，`TurnDraft`、`nekos.narrative`（`v1`）与 `CompletedTurn` 内联持有 `options: Vec<SuggestedOption>`。
- **考虑过但未采用的替代方案**：
  - *把新选项配置继续塞进 `writing.toml`*：`Writing` 面向初稿/返修两套 NPC 叙事配置与原生多轮历史，禁止代写主控台词；而 `Options` 是单实例主控视角参谋，使用 `Snapshot` 上下文且严格禁止代写 NPC 台词，参数集完全不同。混放违背按组件职责组织配置的原则。
- **新契约与迁移边界**：
  1. **`Writing` 清理与 `nekos.narrative` 文档演进（`v1 -> v2`）**：移除 `Writing` 中的 `SuggestedOption`、`WriterResultWithOptions`、`WriterOptions.suggested_options_enabled`、`TurnDraft.options` 及 `CompletedTurn.options`，审校与重复修正输入不再附带空 `options` 数组。`nekos.narrative` 写入 `version = 2`（仅含 `{ elapsed_minutes, narrative }`，启用 `deny_unknown_fields`）；`components/writing/persistence.rs` 在存储读取边界集中提供 `migrate_v1_to_v2` 丢弃历史存档中的 `options` 字段，不原地改写旧库，也不将该兼容转换用于当前模型输出。
  2. **配置文件升级（`runtime v9 -> v10`、`writing v2 -> v3`、新增 `options v1`）**：
     - `writing.toml` 升至 `version = 3`，移除 `[draft]` 与 `[revision]` 的 `suggested_options_enabled`。
     - 新增业务配置文件 `options.toml`（`version = 1`），显式声明全部策略参数（无默认补齐或继承）：
       - `enabled: bool`（推荐 `true`；因按需触发，平时无任何模型调用开销）
       - `option_count: usize`（`1..=8`，推荐 `3`）
       - `history_window`（复用 `HistorySelection`，取 `"full"` 或 `1..=1000`，控制向 `Options` 提供多少轮本会话已提交正文历史；推荐 `"full"`，确保玩家遗忘较早轮次细节但主控角色理应记得时仍可完整回溯）
       - `recent_events: usize`（推荐 `8`，仅在启用 Planning 时投影近期已发生事件数，`0` 表示不附带事件摘要）
       - `thinking_enabled: bool`（推荐 `true`；客户端显式 `thinking` 设置仍按统一规则优先）
       - `protocol_repair_attempts: usize`（`0..=3`，推荐 `1`）
       - `instructions_files: Vec<PathBuf>`（推荐 `["prompts/nekopara-shared-sequence-guide.md", "prompts/nekopara-options.md"]`）
     - `runtime.toml` 升至 `version = 10`，顶层新增必填路径 `options_config = "options.toml"`，并新增独立 `[options]` 客户端绑定表。当 `options.enabled = false` 时仍完整加载并校验 `options.toml` 及指令文件，但不检查或准备 `[options]` 客户端；`enabled = true` 时在 `StartupConfig::check` 与 `Orchestrator::new` 校验客户端绑定完整。

---

## 3. 业务契约、认知边界与单轮重试语义

### 3.1 主控角色认知范围（防剧透与防全知）

`Options` 组件通过 `ContextKind::Snapshot` 构造独立请求（独立 lane `"options"`，不读写 Writer 物理/原生会话，也不写入 `prepared_results` 静态重放缓存），仅向模型提供主控角色在当前 `Boundary` 合理可知或现场可感知的输入：

- `player_character`、`current_time`、`scene_context`（场景前情）及按 `history_window` 截取的已提交正文历史（第 0 轮为空列表）。
- 启用 Planning 时，由 `PlanningState` 提供只读投影 `OptionsWorldView`：仅包含当前现场可感知的 `foreground` 以及最近 `recent_events` 条已实际发生的 `actual_events` / `paused_events`（含等待主控回应的 `unresolved`）。**严格排除**离屏人物私有位置、未落实的 `directions`、喜剧 `opening` / `running_gag`、伏笔 `hooks`（含 `future_direction`）与 `payoff`，确保选项绝不提前剧透后台剧本或赋予主控全知视角。
- `player_hint: Option<String>`：
  - 无参 `:options` 时为 `null`：模型自动识别当前焦点属于“需要主控专业/前情知识作答”还是“冷场/开放交接需要新话题”，给出一组方向明显区分的选项（例如不同专业处理方案，或“搭话关心在场人物 / 推进日常店务或手头事 / 轻度打趣或回应搁置邀请”）。
  - 带参 `:options <意图>` 时传入玩家意图文本：模型围绕该意图补足主控角色应懂的烘焙/店务专业细节、既往设定与固定称呼，展开为 `option_count` 条不同语气分寸或侧重点的可直接提交台词。
- 专用指令 `prompts/nekopara-options.md` 约束模型严格站在 `{{PLAYER_CHARACTER}}` 的认知层发言（例如嘉祥将时雨的示爱按熟悉的兄控玩闹理解，不越界调用未亲历的他人私密信息，严格遵守固定称呼与简练自然的说话习惯）。

### 3.2 输出结构与领域校验

模型输出经严格解码与校验转换为 `OptionSet`（`#[serde(deny_unknown_fields)]`）：

- `options: Vec<SuggestedOption>`：长度必须精确等于配置的 `option_count`，各条 `input` 去空白后互不重复；每条仅包含两个正交字段：
  - `input: String`：单行完整主控言行文本（禁止含 `\r`/`\n`、禁止为空或以 `:` 开头）：
    - 格式须为 `{{PLAYER_CHARACTER}}：*可见动作*对白`、`{{PLAYER_CHARACTER}}：对白` 或整段 `[...]` 纯动作旁白；
    - 严禁出现任何非 `{{PLAYER_CHARACTER}}` 的 `人物名：` 发言块，也不得在动作中预写 NPC 的反应结果（校验规则与 Writer 禁止代写主控台词严格镜像）。
  - `note: Option<String>`：可选背景/知识点简注。涉及专业工艺、店务常识或前情设定依据时填写非空白一句话向玩家解释；纯直白日常互动无需解释时填 `null`（拒绝空白字符串 `Some("")`）。

*不引入 `situation`、`label` 与 `OptionKind` 的理由*：局势推理由模型原生 `thinking` 承担，无需顶层 `situation` 元说明；单行 `input` 在 CLI 中直接全文展示，再加 `label` 只会造成同义梗概重复；将“专业/设定知识”与“开新话题 / 接现场互动”做成单选枚举混杂了两个正交维度且无运行时分支语义（[运行时架构](../architecture/runtime-architecture.md#显式语义)）。认知依据统一由可选 `note` 承载，方向区分由提示词多样性约束保证。

输出违背数量、非空、单行或主控发言边界时，在 `protocol_repair_attempts` 预算内于 `Options` 组件内部执行局部纠错（记录 `options_repair_<n>` 阶段诊断），超限则失败并记录 `AttemptStatus::Failed`。

### 3.3 单轮重试、覆盖重刷与分叉边界继承

1. **单轮内独立重刷**：在尚未提交推进回合前，玩家在同一 `Boundary` 下可任意多次执行 `:options [hint]`。每次调用完全独立采样（不向模型回传上一批已生成选项，也不走 `prepared_results` 静态重放缓存），新生成的 `1..=option_count` 条选项直接覆盖当前边界的选项集。
2. **失败或取消后的 `:retry`**：REPL 执行器的 `last_retryable` 扩展为绑定 `Boundary` 的枚举 `RetryableAction::{Turn { input, request_id }, Options { hint, request_id }}`。当 `:options [hint]` 因网络/协议失败或被单次 `Ctrl+C` 取消时，直接输入 `:retry` 即可在同一 `Boundary` 原样重试该次 `:options` 请求；成功完成后清空 `last_retryable`。
3. **Boundary 固定存储与 `:fork` 自动继承**：
   - 选项集编码为 `nekos.options`（`version = 1`，记录 `player_character`、`player_hint`、`attempt_id` 与 `OptionSet`）存入 `derived_documents`（namespace `"nekos.options"`，按 `(session_id, head, context_revision)` 寻址，并同步维护 `(session_id, head, player_character)` 快照供分叉点读取）。
   - 推进新回合或执行 `:player` 修改主控角色均会改变 `Boundary`，旧选项不会渗入新回合或新角色。
   - 已提交回合仍遵循只增历史语义，通过 `:fork [turn]` 或 `:fork --before <turn>` 回退重来；创建分支会话时，若父会话在目标分叉 `head` 处存有匹配同一 `player_character` 的选项集，则原子复制一份到新分支的起始 `Boundary`，使分叉后立即回显当时生成的选项并可直接 `:choose` 尝试其他路线，同时保证此后父子分支各自重刷互不影响。

---

## 4. CLI 交互与可观察性

| 命令 | 行为 |
| --- | --- |
| `:options [hint...]` | 按需为当前会话边界独立生成建议选项（覆盖同轮旧选项）；`hint` 支持不加引号直接输入多词方向提示（如 `:options 从糕点师角度解释蛋白霜打发过头`）。生成期间向 `stderr` 输出 `TurnProgress::OptionsGeneration`（`正在生成建议选项...`），支持单次 `Ctrl+C` 取消并记录 `AttemptStatus::Cancelled` |
| `:retry` | 在当前 `Boundary` 未变时，重试最近一次失败或被取消的正文回合或 `:options [hint]` 请求 |
| `:choose <N>` | 读取当前 `Boundary` 的第 `N`（从 1 开始）条选项，回显展开后的言行并直接推进回合 |
| `:choose --edit <N>` / `:choose -e <N>` | 交互式终端（TTY）下读取当前 `Boundary` 的第 `N` 条选项，将其 `input` 预填至下一轮 `rustyline` 输入行（`readline_with_initial`）供玩家编辑后回车发送；非 TTY 下明确返回中文错误，不挂起等待 |
| `:debug options [json]` | 固定在当前 `Boundary` 查看当前建议选项摘要（关联 attempt 短 ID、玩家提示及各条言行与简注）或原始 `json` |

同步演进的自省与工具入口：

- `:debug config` 脱敏展示 `options` 启用状态、`option_count`、`history_window`、`recent_events`、`protocol_repair_attempts` 及 `backend:model` 绑定（不含任何凭据）。
- `:debug attempts` 新增 `--kind <turn|options>` 过滤并与 `--status` 正交组合，列表每行显式展示尝试类型；无参 `:debug attempt` 默认取最近一条 `turn` 尝试（避免单轮刷 `:options` 顶掉刚跑完的正文调试入口），同时支持 `:debug attempt --kind options`（取最近一条选项尝试）或直接传任意短 ID 查看详情与 `--input`。
- `terminal.rs` 的 `ReplHelper` 补全表同步纳入 `:options`、`:choose --edit`、`:debug options`、`--kind`。
- 同步清理 `tools/src/bin/writer_draft_probe.rs`、`tools/README.md` 及 `tests/` 中旧内联 `suggested_options_enabled` 开关与测试辅助代码，不留无效配置项。

---

## 5. 验证计划

1. **存储布局升级与迁移测试**：覆盖 `nekos-storage-migrate` 的 `v5 -> v6` 升级（历史 `generation_attempts` 行回填 `kind = 'turn'`、备份及外键/列校验）；验证 `(AttemptKind, AttemptStatus, linked_turn_id)` 正交约束；验证 `nekos.narrative` `v1 -> v2` 读取迁移及新写入纯 `v2` 结构。
2. **单轮重刷、`:retry`、会话复用与分叉继承测试**：验证同一 `Boundary` 连续多次 `:options` 每次独立请求模型并覆盖当前选项、保持 `Snapshot` 会话 `Clean` 可复用；验证 `:options` 失败/取消后 `:retry` 恢复执行；验证推进回合与 `:player` 切换隔离旧选项，而 `:fork --before` 分叉回历史边界自动继承当时的同角色选项且父子分支后续互不干扰。
3. **领域校验与认知投影测试**：验证 `OptionsWorldView` 不泄漏未提交 `Direction`、`hooks`、`payoff`、`running_gag` 与离屏位置；验证 `OptionSet` 拒绝 NPC 发言块、多行输入、空白 `note`、重复条目，以及局部协议纠错成功/耗尽失败的阶段落盘。
4. **配置装配与 CLI 测试**：验证 `runtime v10`、`writing v3`、`options v1` 的严格解码；覆盖 `:options`（无参与多词 `hint`、第 0 轮调用）、`:choose [--edit] <N>`、`:debug options [json]`、`:debug attempts --kind`、`:debug attempt` 默认指向与 `--input` 渲染及 Tab 补全表。

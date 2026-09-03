# Runtime Invariants

本文是 NEKOS Runtime 必须维护的不变量清单。测试本身不维护不变量；不变量由 Rust 类型、反序列化与运行时校验、SQLite 约束和事务维护，测试用于验证这些机制没有被正常执行路径绕过。

## 1. 类型与模型职责边界

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| TYPE-01 | Timeline entry 只能是 `Time { value }` 或 `Event { text }`。 | Rust `TimelineEntry` enum；JSON Schema tagged union | 编译期与 Structured Output；无需运行时分支测试 |
| TYPE-02 | Presentation beat 只能是 Narration、Action 或 Dialogue；Action 必有 actor 字段，Dialogue 必有 speaker 字段。 | Rust `PresentationBeat` enum；JSON Schema | 编译期与 Structured Output |
| TYPE-03 | Timeline、presentation beats 和 options 都保持模型给出的顺序。 | `Vec` | `invariant_timeline_order_and_entry_kinds_survive_storage_round_trip`；`invariant_time_marker_applies_to_events_until_next_marker` |
| TYPE-04 | Simulator 输出必须同时包含 timeline 和 resolved turn。 | `SimulatorResult` | 反序列化 schema |
| TYPE-05 | Renderer 不能通过其结构化输出直接修改 timeline、时间、Reality、cognition 或 Character Canon。 | `RendererResult` 不包含这些字段 | 编译期与反序列化 schema |
| TYPE-06 | Compactor 只能返回 reconstructed state，不能回显或指定 boundary metadata。 | `CompactionResult` 只有 `state` | 编译期与反序列化 schema |
| TYPE-07 | Simulator 不能通过专用字段修改 Character Canon。 | `SimulatorResult` 不包含 canon 字段 | 编译期与反序列化 schema |
| TYPE-08 | Renderer option 区分可修改的显示 label 和不可修改的提交 input。 | `RenderedOption { label, input }` | `invariant_renderer_preserves_option_count_and_input_identity` |
| TYPE-09 | Usage 始终有 cached input token 计数；provider 不返回明细时为 0。 | `Usage.cached_input_tokens: u64` 和反序列化默认值 | `invariant_usage_preserves_cached_input_tokens`；`invariant_missing_cached_input_usage_defaults_to_zero` |
| TYPE-10 | 模型结构化输出不接受未知字段。 | `deny_unknown_fields` 与 strict JSON Schema | schema/反序列化层 |

这些类型只能保证数据形状，不能保证 `String` 非空、时间有效、ID 合法或自然语言语义正确。

## 2. Simulator 与 Renderer 输出

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| OUT-01 | Timeline 中的 Time value 和 Event text 不得为空。 | `SimulatorResult::validate` | `invariant_simulator_timeline_and_presentation_fields_are_nonempty` |
| OUT-02 | 每个 beat 的 meaning 非空，Action actor 非空，Dialogue speaker 非空。 | `SimulatorResult::validate` | `invariant_simulator_timeline_and_presentation_fields_are_nonempty` |
| OUT-03 | 每个 resolved turn 至少包含一个 Dialogue beat。 | `SimulatorResult::validate` | `invariant_resolved_turn_contains_at_least_one_dialogue_beat` |
| OUT-04 | Renderer narrative 非空。 | `RendererResult::validate_against` | `invariant_renderer_narrative_and_option_labels_are_nonempty` |
| OUT-05 | Renderer 返回的 option 数量与 Simulator 计划一致。 | `RendererResult::validate_against` | `invariant_renderer_preserves_option_count_and_input_identity` |
| OUT-06 | Renderer 必须逐字保留每个 option input。 | `RendererResult::validate_against` | `invariant_renderer_preserves_option_count_and_input_identity` |
| OUT-07 | Renderer 生成的每个 option label 非空。 | `RendererResult::validate_against` | `invariant_renderer_narrative_and_option_labels_are_nonempty` |
| OUT-08 | Simulator 输出非法或 Renderer 失败时，不提交任何 turn state。 | Orchestrator 在 transaction 前校验和调用 Renderer | `invariant_invalid_or_backward_timeline_time_commits_no_turn_state`；`invariant_renderer_failure_commits_no_turn_state` |

## 3. Timeline 与 in-world time

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| TIME-01 | 所有输入和 Simulator Time marker 都必须是 RFC 3339。 | `timeline_end_time` | `invariant_invalid_or_backward_timeline_time_commits_no_turn_state` |
| TIME-02 | 普通 timeline 中时间不得相对当前时间或先前 marker 倒退。 | `timeline_end_time` | `invariant_invalid_or_backward_timeline_time_commits_no_turn_state` |
| TIME-03 | Time marker 作用于其后的 Event，直到下一个 Time marker。 | Timeline 顺序语义与 model-input renderer | `invariant_time_marker_applies_to_events_until_next_marker` |
| TIME-04 | Timeline 可以在任何 Event 前出现 Time，也可以以没有后续 Event 的 Time 结尾。 | Timeline 数据模型 | `invariant_timeline_may_end_with_time_without_event`；`invariant_timeline_order_and_entry_kinds_survive_storage_round_trip` |
| TIME-05 | Timeline 没有 Time marker 时，turn end time 继承上一轮。 | `timeline_end_time` | `invariant_empty_timeline_inherits_previous_end_time` |
| TIME-06 | Timeline 有 Time marker 时，最后一个 marker 是 turn `end_time`。 | `timeline_end_time` | `invariant_timeline_order_and_entry_kinds_survive_storage_round_trip` |
| TIME-07 | Session 不重复存当前时间；当前时间由 last turn 的 `end_time` 推导，没有 turn 时使用初始 Compacted State 时间。 | `Storage::load_context` | `invariant_successful_turn_atomically_commits_archives_time_and_last_turn`；`invariant_fork_before_first_turn_has_empty_history_and_initial_time` |
| TIME-08 | Timeline entry 按 turn sequence、再按 entry index 排序；存储往返不改变类型和顺序。 | SQL `ORDER BY` 与 `(turn_id, entry_index)` primary key | `invariant_timeline_order_and_entry_kinds_survive_storage_round_trip` |

## 4. Turn、事务与幂等性

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| TURN-01 | 一个成功 turn 的 Turn、Simulator Timeline、Narrative Output、Usage 和 session last turn 原子提交。 | 单个 SQLite `IMMEDIATE` transaction | `invariant_successful_turn_atomically_commits_archives_time_and_last_turn` |
| TURN-02 | 提交失败不得留下半个 turn。 | SQLite rollback | Renderer/时间失败测试覆盖提交前失败；仍需 fault-injection 测试覆盖 transaction 中途失败 |
| TURN-03 | 一个 request ID 最多产生一个 turn；重发返回已完成结果。 | `turns.request_id UNIQUE` 与 `completed_by_request` | `invariant_request_id_is_idempotent_and_committed_once` |
| TURN-04 | 当前实现中的 request ID 是全局幂等键，而不是 session-local 键。 | 全局 `UNIQUE(request_id)` | 上述测试只覆盖同 session；跨 session 行为需要在产品语义确认后固定 |
| TURN-05 | 同一 session 的 turn sequence 唯一且为正。 | `UNIQUE(session_id, turn_sequence)` 和 CHECK | SQLite schema；正常链路由 integration tests 间接覆盖 |
| TURN-06 | 每个 turn 最多有一个 Narrative Output。 | `narrative_outputs.turn_id PRIMARY KEY` | SQLite schema |
| TURN-07 | 每个 session 恰有一条 last-turn row。 | session 创建 transaction；`session_last_turns.session_id PRIMARY KEY` | session/fork integration tests 间接覆盖 |
| TURN-08 | 模型生成期间若 session last turn 已改变，旧 generation 不得提交。 | transaction 内比较 `current_last_turn` 和 `pending.parent_turn_id` | `invariant_concurrent_turns_from_same_parent_cannot_both_commit` |
| TURN-09 | Debug 读取不创建 turn、不移动时间、不修改 archive。 | 只读 Storage API | `invariant_debug_reads_do_not_mutate_history` |

## 5. Archive、搜索和分支

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| ARCH-01 | Simulator Archive 和 Narrative Archive 对已提交 turn append-only；普通流程不原地改写历史。 | Storage API 只提供 insert/read；无 update/delete 路径 | turn/fork tests 间接覆盖；未来新增写接口时必须复审 |
| ARCH-02 | History 只沿当前 session 的 last-turn parent chain 读取。 | recursive CTE | fork 和 search tests |
| ARCH-03 | Simulator history search 只搜索 Event value，不搜索 Time marker。 | `entry_type = 'event'` 与 SQLite `instr` | `invariant_history_search_is_substring_based_and_confined_to_turn_chain` |
| ARCH-04 | 搜索是字面 substring search，不做 tokenizer、模糊匹配或语义匹配。 | SQLite `instr` | `invariant_history_search_is_substring_based_and_confined_to_turn_chain` |
| FORK-01 | `fork_before(T)` 不包含 T 及其后继 turn。 | 在 T 的前一 chain element 建 boundary | `invariant_fork_excludes_target_turn_and_inherits_boundary_state_and_time` |
| FORK-02 | Fork 继承 boundary 以前的 state、canon、timeline 和 boundary time。 | `fork_before` transaction | `invariant_fork_excludes_target_turn_and_inherits_boundary_state_and_time` |
| FORK-03 | 在首个 turn 前 fork 得到空历史、NULL inherited last turn 和初始时间。 | `fork_before` | `invariant_fork_before_first_turn_has_empty_history_and_initial_time` |
| FORK-04 | Fork 后父子世界分别沿自己的 last-turn chain 读取和搜索。 | 独立 `session_last_turns` + recursive CTE | `invariant_history_search_is_substring_based_and_confined_to_turn_chain` |

## 6. Compaction 与 Character Canon

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| COMP-01 | Compaction 只发生在下一轮 Simulator 调用前，boundary 是一个已提交 turn。 | Orchestrator compaction flow | `invariant_compaction_preserves_archives_and_keeps_only_post_boundary_timeline` |
| COMP-02 | 空或失败的 compaction 不替换当前 working state，也不阻止后续普通 turn。 | Orchestrator fallback | 尚需 dedicated integration tests |
| COMP-03 | Compaction 不删除或改写 Simulator/Narrative Archive。 | append-only storage design | `invariant_compaction_preserves_archives_and_keeps_only_post_boundary_timeline` |
| COMP-04 | Compacted State 的 boundary turn ID、sequence 和 time 由 Runtime 提供，而不是模型决定。 | `save_compacted_state` 参数来自 current context/history | `invariant_compaction_preserves_archives_and_keeps_only_post_boundary_timeline` |
| COMP-05 | Compaction 后 context 只追加 boundary 之后的 uncompacted timeline。 | `timeline_on_chain(..., after_sequence)` | `invariant_compaction_preserves_archives_and_keeps_only_post_boundary_timeline` |
| CANON-01 | 模型输出没有直接写 Character Canon 的能力；只有显式 canon command 调用专用 Storage API。 | 类型和 API 边界 | 编译期；debug/canon command 可另做 CLI test |

## 7. SQLite 结构完整性

SQLite 当前机械保证：主键唯一、外键目标存在、timeline entry type 合法、entry index 非负、必要文本非空、turn sequence 为正，以及同一 session 的 sequence 唯一。

以下设计关系目前只由正常写入路径约定，schema 本身尚未完全表达：

* `session_last_turns.last_turn_id` 必须属于该 session 的 chain；
* `turn.parent_turn_id` 必须是同一世界可继承的 parent；
* `parent_session_last_turn_id` 必须属于 `parent_session_id` 的 chain；
* `turn_sequence` 必须恰好等于 parent sequence 加一；
* `turn.end_time` 必须等于该 turn timeline 推导出的最终时间；
* timeline entry index 必须从 0 开始且连续；
* Compacted State 的 boundary ID、sequence 和 time 必须描述同一个边界。

只要 `Storage::commit_turn` 等 API 是唯一写入口，这些关系由代码构造维持；如果增加 migration、importer、管理命令或其他写入口，必须增加 Storage-level validation、SQLite trigger 或更强 schema，并为每个入口复用相同 invariant tests。

## 8. 不能由普通机械测试证明的语义 invariants

以下要求依赖模型语义，只能通过 prompt、模型 eval、回放数据和人工审计提高可靠性：

* World Events 被作为 canonical reality 接受；
* 角色行动根据世界状态正确 resolve；
* 角色只依据其 knowledge、belief、suspicion 和 perception 行动；
* Simulator 不违背 Character Canon；
* Event 完整记录所有 durable reality/cognition change，且不包含纯修辞；
* Resolved Turn 的 beat 顺序和意义完整表达 Simulator 的 resolution；
* Renderer 不发明新的事实、行为、因果或认知；
* Renderer prose 忠实表达 beats 的顺序与语义；
* Compacted State 不遗漏仍成立的事实或 cognition，不保留失效状态，也不引入新事实。

这些项目不应被标记为传统 unit test 已覆盖。对应验证应使用具有明确判分标准的 simulator/renderer/compaction eval suites。

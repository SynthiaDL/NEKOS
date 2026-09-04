# Runtime Invariants

本文记录当前 transcript-first Runtime 必须维护的不变量。旧的逐轮 timeline 提取与 compaction 管线已删除。

## 1. 类型与模型职责

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| TYPE-01 | Simulator 只返回 `elapsed_minutes`、最终 narrative 和 options，不返回绝对时间、beat 分类或持久状态。 | `SimulatorResult` 类型与 strict JSON Schema | schema test |
| TYPE-03 | Renderer 无法修改时间、用户输入或 transcript。 | `RendererResult` 不含这些字段 | 编译期 |
| TYPE-04 | Renderer option 的 input 必须与 Simulator option input 逐字一致。 | `validate_against` | `invariant_renderer_preserves_option_count_and_input_identity` |
| TYPE-05 | Usage 始终包含 cached input token，provider 缺失时为 0。 | 默认反序列化 | usage unit tests |
| TYPE-06 | 模型结构化输出拒绝未知字段，schema 不含 API 不支持的 `oneOf`。 | serde + schema normalization | schema unit test |

## 2. Transcript 与时间

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| LOG-01 | 每个成功 turn 保存原始 user input、最终 Simulator/Renderer narrative 和 end time。 | `turns` + `narrative_outputs` transaction | `invariant_successful_turn_atomically_commits_timestamped_transcript_and_last_turn` |
| LOG-02 | 后续 Simulator 收到沿当前 turn chain 排序的完整 transcript。 | `Storage::transcript` + `simulator_input` | model-input unit test；成功 turn integration test |
| LOG-03 | transcript 中每轮的时间作用于该轮 user input 与 Simulator response。 | model-input formatter | `invariant_simulator_receives_timestamped_transcript_and_player_character` |
| TIME-01 | Session 初始时间和 Scene 当前时间必须是 RFC 3339。 | Scene validation；运行 turn 时解析 | scene/time tests |
| TIME-02 | Simulator 只决定经过的完整分钟数；Runtime 从当前时间机械计算 end time。 | `elapsed_minutes: u32` + `advance_time` | `invariant_elapsed_minutes_mechanically_advances_turn_time` |
| TIME-03 | 当前时间是 last turn end time；无 turn 时是 Session initial time。 | `Storage::load_context` | transcript、fork 与 scene integration tests |

## 3. Turn、事务与幂等

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| TURN-01 | Turn、Narrative Output、Usage 和 session last turn 原子提交。 | SQLite `IMMEDIATE` transaction | successful turn test |
| TURN-02 | 模型或 Renderer 失败不提交任何状态。 | 所有模型调用与校验在 transaction 前 | `invariant_renderer_failure_commits_no_turn_state` |
| TURN-03 | request ID 全局唯一，重发返回已提交结果。 | unique constraint + lookup | `invariant_request_id_is_idempotent_and_committed_once` |
| TURN-04 | 同一 session 的 turn sequence 唯一且为正。 | SQLite constraints | schema + integration tests |
| TURN-05 | 生成期间 session last turn 变化时，旧 generation 不得提交。 | transaction 内 parent compare | `invariant_concurrent_turns_from_same_parent_cannot_both_commit` |
| TURN-06 | Debug 读取不修改 session、history 或时间。 | 只读 API | 由 API 边界保证；可补 CLI test |

## 4. Fork 与搜索

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| FORK-01 | `fork_before(T)` 排除 T 及其后继 turn。 | parent-chain boundary | fork integration tests |
| FORK-02 | Fork 继承边界之前的完整 transcript、边界时间、canon、scene 和主控人物。 | session boundary metadata + recursive CTE | `invariant_fork_excludes_target_turn_and_inherits_transcript_boundary` |
| FORK-03 | 首轮前 fork 的 transcript 为空，时间恢复为 Session initial time。 | fork construction | `invariant_fork_before_first_turn_has_empty_transcript_and_initial_time` |
| SEARCH-01 | 历史搜索对 user input 与 narrative 做字面 substring 匹配，并限制在当前 chain。 | Rust `contains` over transcript | `invariant_history_search_is_substring_based_and_confined_to_turn_chain` |

## 5. Scene、Canon 与玩家控制

| ID | Invariant | 维护机制 | 验证 |
|---|---|---|---|
| SCENE-01 | Scene 是 immutable starting context，不伪装成 turn。 | 独立 scenes table；insert-only API | scene integration test |
| SCENE-02 | Scene 必须有非空 ID、title、context 和合法 RFC 3339 current time。 | `SceneFile::validate` | scene unit test |
| SCENE-03 | 从 Scene 创建的 Session 继承 context、canon 和 current time，但 transcript 为空。 | `create_session_from_scene` | `invariant_scene_supplies_context_canon_and_current_time_without_synthetic_turn` |
| PLAYER-01 | 新 Session 必须指定非空主控人物并持久化；Fork 继承。 | creation validation + sessions column | session/fork tests |
| PLAYER-02 | Simulator 与可选 Renderer 都收到主控人物。 | model-input builders | model-input unit tests |
| CANON-01 | 模型输出无法修改 Character Canon；只有显式 command 可写。 | 输出类型与 Storage API 边界 | 编译期 |

## 6. 语义约束

以下要求不能由普通 unit test 证明，需要真实模型 eval 与人工回放：

* Simulator 遵守 Character Canon 和已有 transcript；
* Simulator 不为主控人物或本轮由用户明确控制的其他人物补写内容；
* Simulator 不在 response 中复述或改写用户输入；
* `elapsed_minutes` 与本轮实际语义耗时相符；
* narrative 构成自然、连续、可直接呈现的后续互动；
* Renderer 不发明事实、行动、因果或认知。

当前明确不维护压缩状态或派生世界状态。上下文长度成为实测问题后，再依据真实 transcript 和失败样本设计新的 compaction/retrieval 管线。

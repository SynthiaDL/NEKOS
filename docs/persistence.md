# 持久化与分支边界

[contracts/persistence.rs](../src/contracts/persistence.rs) 定义 `Boundary`、`Document`、`CommitBatch`、`CommitReceipt` 和 `CommitStore`。存储实现见 [storage/](../src/storage/)，领域编码见 [repository/](../src/repository/)。

## 文档与原子提交

存储接受 `Document<DocumentChecked>`，其不透明 envelope 已检查 kind 非空及显式 schema version 为正，不解释世界、Drama 或 Balance。编码或数据库读取将显式 envelope 字段装配为 `Document<Unchecked>`，再转换为已检查状态一次；写入批次只额外检查 kind 重复及事务边界，不重复检查单个 envelope。Repository 定义 `nekos.world`、`nekos.narrative` 和 `nekos.response.writer` 等业务文档及其解码校验。新部件可增加文档，不要求存储理解其结果类型。

一个批次原子保存所有文档，检查预期 head 和 context revision，推进分支并完成 attempt。相同请求重复提交返回原收据，不能替换原文档。失败不保存半批世界状态。诊断、准备结果、物理会话状态和可重算派生缓存有各自用途，不等同于已提交剧情。

场景文件在加载边界从 `SceneFile<Unchecked>` 转换为 `SceneFile<SceneChecked>`，检查版本、标识、时间与正文。Repository 导入消费已检查场景，不再次验证文件。文档和场景直接持有私有字段，检查后通过 getter 读取，通过 `into_parts()` 消费式拆解；从拆出的字段重新构造时仍只能得到未检查输入。状态标签不进入 JSON/TOML，外部文件及 tombstone 的编码语义保持原有契约。完整 typestate 约束见 [运行时架构](runtime-architecture.md#已验证状态的传递)。

## 读取必须固定边界

读取使用 `Boundary { session_id, head, context_revision }`，不能仅按 session 和文档名取“最新值”。例如父分支在 A 后分成 B 与 C：固定在 B 的读取只能看到 A→B 上的文档，不能读到 C 的更新，父分支后续的 D 也不能渗入旧边界。

文档允许稀疏更新：当前提交没写某文档时，沿所选 parent 链继承；tombstone 明确停止继承。空分支的初始文档在 fork 时复制。正文历史也按选定 head 的 parent 链读取，包含分支之前的共同历史。业务上下文变更由 context revision 参与冲突检查，不能在生成中途换成新配置上下文继续提交。

Fork 继承该边界已有的方向、事件、hooks 和拒绝反馈，不继承其他分支后来的状态。增加文档的部件也必须遵守同一读取及提交约束。

读取整数时使用目标无符号类型的范围检查：stage index、请求次数、耗时、重试等待、回合序号和 context revision 的负数或超出目标类型范围的值会使读取失败，不截断、绕回或将负数归零。诊断耗时写入 SQLite 时仍按现有方式将超出 `i64` 的值饱和至 `i64::MAX`；此策略不用于读取修复。

## 版本与迁移

世界仅支持 v16；v15 及更早世界会明确拒绝，不推断补全也不重写为新版本。已知 v16 旧形状的加载规范化集中在 [world/migrate.rs](../src/components/planning/world/migrate.rs)，领域类型只保留当前字段。模型输出走当前契约校验，不经过存档规范化。

SQLite 布局迁移是另一个边界，见 [storage/migrations.rs](../src/storage/migrations.rs)。迁移在启动时执行并记录具名 marker，失败事务回滚；普通读写不检查旧布局，也不向旧业务表镜像写入。

- `component-documents-v1` 将已有数据导入 `initial_documents`、`commit_documents`，保留其版本。旧业务表仍是历史数据；导入不代表旧世界版本变为受支持。
- `canonical-scene-layout-v1` 备份并重建场景布局，检查外键并原子记录 marker。日常导入只有当前布局一种写法。
- `narrative-newlines-and-history-v1` 转换旧正文中的字面换行转义，备份受影响原文及原生 Writer 响应，并使相关历史/缓存失效。合法字面反斜杠也可能受影响，因此备份是恢复依据；marker 防止再次启动重复转换。不会在远端删除 provider 会话或缓存。

原生响应与终稿不一致时不能恢复进活跃 Writer 历史；缺失原生响应时可以由已提交正文构建历史。若需恢复旧文本，应先停止 runtime 并备份数据库，再在事务中恢复选定 narrative 文档、使相应原生响应及派生/会话缓存失效，保留迁移 marker。具体表结构和迁移行为以源码与迁移测试为准。

验证入口：[document_migration](../tests/document_migration.rs)、[history_migration](../tests/history_migration.rs)、[runtime commit](../tests/runtime/commit.rs)、[runtime history](../tests/runtime/history.rs)。

当前 v16 世界加载还将历史否决记录的逗号拼接 `source` 转为 `sources` 列表。该转换集中在 `components/planning/world/migrate.rs`；当前内存记录和模型输出不经过兼容归一化。已存在的旧字符串只能按其历史编码拆分，无法恢复旧标签本身含逗号时的歧义；新记录按完整标签保存。Opening/Setup/Payoff 的归档 JSON 形状保持不变，加载后提案变体同时持有对应内容及所有者，不能独立设置相互冲突的 kind 与内容。

## 内部命名与准备结果

准备结果通过 `load_prepared_result` 读取，通过 `insert_prepared_result_if_absent` 写入；写入返回数据库中的胜出结果，保留并发插入的首个胜者及请求内容冲突检查。后端会话与前缀缓存记录定义在 `contracts::backend`，数据库仍保存相同记录。

内部 Rust 名称保留世界 v16 的存档字段：`Direction.core` 序列化为 `episode`，`cast_history` 为 `history`，`appearances_through_turn` 为 `appearances_through`，topology 的 `recognized_through_turn` 为 `through`，`replacement_direction_id` 为 `by`，`CreativeState.selected_payoff` 在内存中以一个 `SelectedPayoff` 同时保存 hook ID 与 opening，文件仍编码为 `selected_payoff` / `payoff_opening`；两者只出现一项时拒绝解码。`setup_attempted_event_ids` 保留 `setup_attempted`。诊断的 `GenerationStage.backend` 保留序列化字段和 SQL 列 `provider`，不需要数据库或世界迁移。

生成尝试在内存中使用 `AttemptStatus::{Running, Completed, Duplicate, Failed { error }}`，SQL 与 JSON 继续使用原 `status` / `error` 列或字段。未知状态、失败却没有错误、非失败却附带错误均在边界拒绝，完成或幂等重复提交会明确清空 SQL error。Session 的分支来源使用 `Option<ForkOrigin { session_id, head }>`；head 自身可为空以支持从首回合前分支，不能在没有父 session 时携带父回合。原 SQL 与 JSON 字段仍由存储边界映射。

文档查找内部通过 `Invisible | Visible(Option<Row>)` 区分无权限边界与可见查询结果；对外仍分别返回 `TurnNotFound` 或文档有无。无记录、tombstone 与 JSON null 的继承含义保持独立。

历史 v16 拓扑记录可以缺少整组时长字段，领域状态明确表示为 `ActivityDuration::Unknown`，重存保留未知而不补造估计；当前互动识别的接受校验拒绝这种状态。旧拓扑降级为 omit 后可能遗留单个 initiator，存档规范化只按明确的动作和载荷形状清除该不适用字段；当前调整解码拒绝带有额外动作参数的 omit，不读取诊断 reason 决定业务意义。

回合提交接收 Turns 组件的 `PreparedTurn`，其中正文时间已按 Planning 提供的结算时间检查。规划快照保留在 `PlanningCommit` 内部，由其编码为原有世界文档；workflow 只组合准备结果与提交身份，仍由一次 repository 提交保证正文、世界及用量原子可见。

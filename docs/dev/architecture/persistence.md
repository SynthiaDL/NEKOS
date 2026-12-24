# 持久化与分支边界

底层存储实现位于 [storage/](../../../storage/src)，中立契约位于 [contracts/src/persistence.rs](../../../contracts/src/persistence.rs)，当前 SQLite 布局位于 [storage-schema/](../../../storage-schema)。存储层对业务语义保持完全中立。

## 业务读写归属

各组件通过显式接收 `&Storage` 的自由函数完成领域文档的编码与严格解码（`Planning`、`Writing`、`Options`、`ExpressionTasks`、`Sessions`、`Context`、`Turns` 各自维护持久化模块），共享错误分类位于 [src/components/persistence.rs](../../../src/components/persistence.rs)。新建会话时将经边界校验的场景快照直接写入 `sessions`，已有会话及分叉始终保留建档时的不可变场景快照，不共享可变场景表。

`Storage` 只接收经边界校验的 `Document<DocumentChecked>`（校验非空 `kind` 与正整数 `schema_version`），不解释任何业务 payload。CLI、workflow、组件与测试共用同一套持久化自由函数。

## 固定边界读取与分支继承

所有玩法读取必须固定在 `Boundary { session_id, head, context_revision }` 上，绝不能按 session 取“最新值”：

- **父链稀疏继承**：文档按提交批次稀疏写入；某边界未写入该 `kind` 时沿所选 `head` 的 parent 链向上继承，`tombstone` 显式终止继承（无记录、`tombstone` 与 JSON `null` 语义相互独立）。
- **分支隔离**：从提交 A 分出 B 与 C 后，固定在 B 的读取只看见 `A → B` 链，既不受兄弟分支 C 影响，也不受父分支后续提交影响。空分支在 fork 时复制初始文档。
- **上下文冲突保护**：`context_revision` 参与提交期乐观并发校验，防止回合生成中途切换会话上下文（如变更主控角色）后把过期结果提交到新边界。
- **强范围读取**：数据库整数读回为无符号业务字段时严格做范围检查，负数或溢出直接报错，不做截断、回绕或静默归零（诊断耗时写入 SQLite 时仅对超 `i64::MAX` 做饱和处理）。

## 原子提交、幂等与尝试状态

- **请求幂等**：`Orchestrator::run_turn` 要求调用方显式传入 `request_id`，幂等作用域为 `(session_id, request_id)`。同一逻辑请求重试应复用同一 ID（已完成时直接返回原收据，不重复生成或覆写文档）；CLI 每次新命令生成新 UUID，每次实际生成尝试由 workflow 单独分配 `attempt_id`。
- **原子提交边界**：一个 `CommitBatch` 原子校验预期 `head` 与 `context_revision`，同时写入终稿、规划文档、可选的 [ADV 换景](web.md#adv-背景)与[立绘分镜](web.md#adv-立绘分镜)记录、用量并推进分支头。两类演出记录与正文一样按具体回合读取，不能将祖先的演出页码套用到后续正文。开放目录的新增地点随换景一起写入，已生成的 PNG 留在数据库外的可重建缓存。提交失败不留部分规划状态。
- **事实与非事实隔离**：尝试诊断（`generation_attempts` / `generation_stages`，后者一并记录阶段单步实测上下文占用、模型窗口、缓存策略、前缀键与压缩标记供调试与离线审计）、准备结果缓存（`prepared_results`）、物理后端会话/前缀缓存与可重算派生缓存（如 ExpressionTasks 标签缓存）均独立存储，不污染已提交剧情事实。准备结果并发写入采用先到先得并校验请求内容一致性。已返回的模型阶段归发起调用的尝试记账；并发分支、协议纠错和上下文超限都保留各次回执。前台接管失败的预热时记录原尝试引用。独立物理预热的用量、告警或拒收诊断与最终状态原子写入。
- **正交的尝试契约**：`AttemptKind`（`Turn` / `Options` / `Prewarm`）与 `AttemptStatus`（`Running` / `Completed` / `Duplicate` / `Failed` / `Cancelled`）在存储边界严格约束 `linked_turn_id` 与 `error` 的合法组合——非 `Turn` 尝试永不关联回合也不允许 `Duplicate`，失败/取消写回永不覆盖已关联回合的提交记录。
- **按边界隔离的附属状态**：建议选项（`nekos.options`）按 `Boundary` 与主控角色隔离保存，发布时在同一事务内复核边界、替换选项并完成尝试。fork 在创建分支的事务内读取、校验并复制分叉点同角色选项，任一步失败均回滚。独立关系取向计数随终稿原子提交，单轮选择仅对绑定轮次投影可见，不跨轮延续。

## 版本与显式迁移

主程序只初始化空库、校验当前 SQLite 布局，并在组件读取时严格接受**当前格式**；遇到旧布局、旧业务文档、缺失必填统计字段或未知/未来版本直接拒绝，不在主程序读取路径中隐式迁移。

所有历史数据升级由独立工具 [nekos-storage-migrate](../../../storage-migrate/README.md) 显式执行（不依赖 runtime 或模型配置）：

- **升级前停写与自动备份**：执行前必须停止所有访问该库的进程；`apply` 写入前通过 SQLite backup API 生成包含已提交 WAL 的完整备份。
- **全量覆盖而非仅看表版本**：`check`（只读）与 `apply` 都会遍历全部初始文档、提交历史、非活跃分支与持久统计，而不仅检查 SQLite `user_version` 或当前 head；对已是最新格式的库重复 `apply` 为空操作。
- **缓存失效与数据保留**：升级会失效旧准备缓存、后端物理会话/前缀缓存与受影响的派生缓存（不删除远端资源），同时保留正文、Writer 原生响应（含签名）、Options 与尝试诊断。
- **有损操作显式确认**：早期存档中标记待复核的历史活动无法离线核实，默认拒绝迁移；仅在显式传入 `--reset-unverified-activities` 时清空该部分投影并保留已识别游标（原始数据保留在迁移前备份中）。
- **事务范围说明**：最终布局与业务转换在同一事务内提交（失败回滚并保留备份路径），但无版本极早期旧库的前序导入可能分事务提交，故整个命令在跨历史导入场景下不保证单事务原子。具体命令与支持范围见 [storage-migrate/README.md](../../../storage-migrate/README.md)，逐版本转换细节以 `storage-migrate` 源码为准。

### 切换作品与回放

[启动配置](runtime.md#显式配置与装配)按作品标识选择存档路径。换包时保留原作品的入口、存档路径和演出资源。旧版存档没有记录作品标识，配置文件之间也不共享绑定记录，请勿把同一个库复用于不同作品。离线迁移只检查演出记录的格式与标识语法。回放时由所选作品的[演出目录](web.md#adv-背景)核对实际背景、角色、开场图和分页。

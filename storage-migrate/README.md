# 显式持久数据迁移工具

`nekos-storage-migrate` 是独立 workspace 包，负责已有 NEKOS SQLite 数据库的历史布局、业务文档、持久统计及受影响缓存升级。它不依赖业务 runtime、不读取模型配置、不调用模型。主程序只初始化空库、检查已有库基线并读取当前数据格式；旧数据必须显式迁移。

当前数据库持久化基线为 7，Planning 文档为 v27，Narrative 文档为 v2。它们分别演进；基线升级可以要求数据转换而不增删 SQL 列。当前 SQL 与基线由 [storage-schema](../storage-schema) 维护，业务转换归本工具。范围和采用依据见[持久化](../docs/architecture/persistence.md#版本与迁移)及[显式迁移决策](../docs/decisions/explicit-data-migration-proposal.md)。

## 检查与执行

迁移前停止所有访问目标文件的 runtime 和其他写入者。工具没有跨进程停机协调，不能与 gameplay 写入并行执行。

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
```

`--database` 必须显式指定，不从 runtime 配置推断路径。`check` 以只读方式打开已有库，不创建缺失文件；检查数据库基线和数据格式，报告旧记录数量、问题位置及待复核活动。布局已当前时仍审计数据。v6/v7 可以直接检查当前读集；更早布局在只读 check 中明确标记数据检查未完成，apply 导入旧表后再完成全量检查。Current 仅表示通过工具声明的持久格式检查范围，不证明业务事实正确或所有现场数据均满足全部组件语义约束；组件读取继续执行自身严格校验。

`check` 成功完成检查时退出码为 0，包括发现旧记录或不支持状态的情况；自动化须检查报告内容，不能把退出码当作可直接启动的证明。`apply` 失败返回非零。

`apply` 对支持的历史记录执行升级，对完全当前的数据保持不变；不能只凭 SQLite 版本提前跳过。未知布局、未来版本、损坏文档、NEKOS 命名空间中的未知文档类型明确拒绝。其他命名空间的通用文档作为 opaque 数据保留并报告未验证，不宣称升级其自定义格式。

## 待复核旧活动

历史 Planning 活动可能把邀请误认成已经发生的事实。工具不能离线确认真假，也不会调用模型。遇到 `recheck_required=true` 时默认拒绝迁移并报告位置。

明确接受丢弃待复核活动投影时，才执行：

```sh
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db --reset-unverified-activities
```

该选项仅清空待复核的活动/场景记录，保留原识别水位，不制造起点或空边界记录。活动连续性和计时依据会丢失，可能影响后续人物离场许可；它不表示完成了事实复核。已确认活动保留，旧数据保存在迁移前完整备份中。工具报告重置数量及位置，后续正常模型只处理新增轮次。升级报告另列按边界物化的新增文档数量及各类缓存失效数量，避免只有版本号变化而无法审阅数据影响。

## 数据与分支范围

升级遍历全部初始和提交文档，包括非活跃会话、历史祖先、兄弟分支和 fork 状态；不是只处理各 session 当前 head。文档版本和 payload 版本一致升级，tombstone 不会被填成新世界，JSON null 不冒充 tombstone。

Planning v16–v26 转为 v27；v15 及更早不支持。v16–v18 的关系基线依赖可见提交边界，因此根据升级前快照及 parent 链按边界物化状态，保留原读取语义，可能增加物理文档和库大小。v27 不再包含迁移待办，也没有运行时活动重核协议。

Narrative v1 转为 v2，移除退役的内嵌 options；已有 v2 的省略 elapsed_minutes 也按既有零值语义补齐。历史 Usage 缺失的缓存写入、可见输出和推理 token 项显式补 0，保留已有数值；这不是恢复了未知真实计量。

升级失效旧 prepared_results、backend_conversations、backend_prefix_caches、受影响 ExpressionTasks 标签缓存及退役 balance 派生缓存，不删除远端资源。保留 Options、正文、Writer 原生响应及 thought signature、尝试状态、阶段输入与用量。旧业务表、具名 migration marker 和历史备份保留为恢复证据，不属于当前读集。

## 备份、事务与失败恢复

写入前使用 SQLite backup API 保存包含已提交 WAL 的完整一致备份，放在原库旁，命名为 `<原文件名>.pre-migration-<unix_nanos>-<counter>.sqlite3`。备份和错误信息会给出恢复位置。

最终事务内完成布局升级、业务转换、统计补齐与缓存失效，通过检查后最后写当前数据库基线。任一记录失败都回滚该事务。无版本旧库的原有导入阶段可能分事务提交，因此整个命令不是单事务原子操作；错误会保留备份路径。失败后保留故障现场，再检查状态或在所有连接停止后从备份恢复，并正确处理原库的 `-wal`、`-shm` 文件。

完全当前的库重复 apply 不重写文档、不清理迁移后新缓存、不生成额外备份。逐版本历史转换、旧表导入和恢复限制见[存储迁移参考](../docs/usage/storage-migrations.md)。

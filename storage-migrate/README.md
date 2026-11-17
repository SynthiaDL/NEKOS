# SQLite 数据库迁移工具

`nekos-storage-migrate` 是独立的 workspace 包，用于显式检查和升级已有 NEKOS SQLite 数据库。它不依赖业务 runtime，不读取 `runtime.toml` 或模型配置，也不调用模型。当前布局由 [storage-schema](../storage-schema) 与 runtime 共同使用；数据库布局版本和规划状态存档版本各自独立，支持范围见 [持久化](../docs/architecture/persistence.md#版本与迁移)。

运行时直接初始化空库，对已有旧库报错并提示迁移命令。迁移前停止所有访问目标文件的 runtime 和其他写入程序；工具没有跨进程的停机保护，不能与 gameplay 写入并行运行。

```sh
cargo run -p nekos-storage-migrate -- check --database /path/to/nekos.db
cargo run -p nekos-storage-migrate -- apply --database /path/to/nekos.db
```

也可单独构建安装后运行 `nekos-storage-migrate check --database FILE` 或 `nekos-storage-migrate apply --database FILE`。`--database` 必须显式指定，工具不会从 runtime 配置推断路径。

## 检查

`check` 以只读方式打开已有文件，不创建缺失文件。输出布局状态：

| 状态 | 含义 |
| --- | --- |
| `Empty` | 空库，可由 runtime 直接初始化 |
| `Current` | 当前布局 |
| `Legacy` | 工具识别的受支持旧布局 |
| `UnsupportedVersion(n)` | 工具不支持的显式布局版本 |
| `Unrecognized` | 未识别的数据库布局 |
| `RemovedDirector` | 已移除且不支持迁移的 Director 布局 |

成功检查并输出状态时退出码为 0，包括不支持的状态；打开、读取或 SQL 检查失败时退出码非零。自动化调用方不能仅凭退出码判断是否需要迁移。

## 升级、备份和失败恢复

`apply` 只打开已有文件，不创建数据库。当前布局通过检查后直接跳过，不生成备份；受支持旧布局先使用 SQLite backup API 保存完整一致备份，文件位于原库旁，命名为 `<原文件名>.pre-migration-<unix_nanos>-<counter>.sqlite3`。备份包含 WAL 中已提交的数据，路径会写到标准错误流。空库、未知布局和不支持的布局明确拒绝。

未标版本的旧库先按历史顺序执行布局及数据转换；显式版本 1 的旧库跳过这些历史导入阶段。版本低于 2 时，随后在最终事务中删除 `scenes.character_canon` 列和会话 `character_canon` 表，包括其中的文本；其他场景字段、会话关联与文档保持不变。旧准备结果、backend 会话和前缀缓存随上下文变化清空，避免复用旧设定；不删除远端资源。删除的数据只保留在迁移前的完整备份中。历史具名 marker、已有迁移备份及其他历史业务表继续保留。转换完成并通过当前布局、外键检查后，在最终事务中设置 SQLite `user_version = 6`。规划状态 v16–v20 旧形状的规范化仍发生在业务组件加载时；迁移 SQLite 不会使 v15 或更早世界、已移除 Director 存档变得受支持。

版本低于 3 时将初始文档及所有提交文档的 `nekos.world` 改为 `nekos.planning`，保留 payload、版本、分支关系和 tombstone；新旧标识在同一边界冲突时明确失败并回滚，不覆盖已有文档。版本低于 4 时将 `activity_planner_steps` 收敛为单键 `prepared_results(run_key, request_json, output_json)`（对 v2/v3 旧库保留 `step_index = 0` 的准备结果），并将 `scenes.in_world_time` 重命名为 `scenes.initial_time`、`generation_stages.provider` 重命名为 `generation_stages.backend`。版本低于 5 时为 `generation_stages` 增加可空列 `input TEXT`。版本低于 6 时为 `generation_attempts` 增加非空列 `kind TEXT` 并将既有历史行回填为 `'turn'`。运行时不兼容读取旧标识或旧列名，旧库需先运行上述 `apply`。

迁移沿用各阶段的事务边界，整个命令不是单个事务。失败可能发生在前序阶段已提交之后，错误会给出完整备份路径。保留该备份和错误信息；排查后可再次 `check` 确认状态，或在所有连接停止后从备份恢复原库。恢复时应保存故障现场并正确处理原库的 `-wal`、`-shm` 文件，避免旧 sidecar 与恢复的主库混用。不要用迁移后的主文件覆盖这份升级前备份。

历史正文转换、缓存失效范围、分支不变量及验证入口见 [持久化](../docs/architecture/persistence.md#版本与迁移)。工具不会删除远端 provider 会话或缓存。

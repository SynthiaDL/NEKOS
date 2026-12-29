# 实验、回放与离线审计工具（`nekos-tools`）

`nekos-tools` 位于 `tools/probes/`，是独立的 workspace 包（不在默认 `cargo build` / `cargo test` 成员内），用于离线请求导出、对照探测、ADV 判景与分镜探测、存档只读审计与原作证据校验。`tools/` 目录总览见 [tools/README.md](../README.md)，实验方法与结论采纳标准见[实验、评估与专项回归场景](../../docs/dev/content/evaluation.md)。

```sh
# 从仓库根目录运行任意工具
NEKOS_CONFIG=runtime.toml cargo run -p nekos-tools --bin <TOOL> -- <ARGS>

# 离线编译与测试全工作区（含所有工具）
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets
```

---

## 共用约束

- **配额与数据库安全**：调用模型模式会消耗所配置账号的额度；导出与离线回放模式（`--export-only` / `--results` / 纯导出工具）不启动后端进程也不调用模型。所有工具中**仅 `db_audit` 允许打开剧情数据库**，且严格以只读方式（`SQLITE_OPEN_READ_ONLY`）打开，永不写入或迁移（`adv_probe` 在线模式仅在 `--output-dir` 内新建隔离的 `probe.sqlite3`，不访问剧情数据库，也不调用出图服务）。
- **显式配置与不读 `.env`**：需要调用模型的工具以及 `adv_probe`、`writer_draft_probe` / `stable_character_probe`（含 `--export-only` / `--results` 离线模式）均要求显式设置 `NEKOS_CONFIG` 指向完整 `runtime.toml`，调用模式复用已选 CLI 后端的受管环境、可执行文件与超时配置（选择已禁用后端直接失败，不自动切换或静默删除不兼容选项；导出与离线回放模式不启动后端）。`persona_probe` 与 `drama_probe` 独立加载 `--config content/nekopara/planning.toml`；`corrector_backend_probe` 额外通过 `NEKOS_REVIEW_CONFIG` 加载独立的 `ReviewConfig`。所有可执行文件均不自动读取 `.env`。
- **校验边界一致**：复放未改动的已启用功能时复用启动期已校验配置（`prepare_selected_client`）；显式覆写 backend/model/effort 时经 `prepare_client` 重新校验，不兼容即失败。
- **格式要求**：业务回放夹具须为当前格式（旧库先用 `nekos-storage-migrate` 升级）；精确复放历史 wire 请求请使用 `structured_probe`。

---

## 工具一览

### ADV 判景与分镜探测（adv_probe）

`adv_probe` 直接复用生产 `nekos::components::adv`（`Selection`、`Direction`、`Protocol`、`Timeline`）与配置指定的提示词（[prompts/adv/select.txt](../../prompts/adv/select.txt)、[prompts/adv/discover.txt](../../prompts/adv/discover.txt)、[content/nekopara/prompts/adv/direction.txt](../../content/nekopara/prompts/adv/direction.txt) 及协议纠错提示词），不再单独维护副本。工具永不打开剧情数据库（在线模式在 `--output-dir` 内使用隔离的 `probe.sqlite3`，输出目录须不存在），也永不调用出图服务（当 `adv.images.enabled = true` 时，提议的自定义空景任务及其绘画提示词会写入 `jobs.json`）。不要把未获准发送的存档内容交给在线模式。

```sh
NEKOS_CONFIG=runtime.toml cargo run -p nekos-tools --bin adv_probe -- --fixture <FILE> --output-dir <NEW_DIR> [--export-only | --results <RECORDS_DIR>] [--emit-story]
```

支持三种运行模式：

- **请求导出（`--export-only`）**：仅支持单轮夹具；导出生产判景（及可选分镜）请求文件（`records/<turn>.*.request.json` 与 `.input.json`），不启动任何后端，也不创建 `probe.sqlite3`。
- **离线回放与校验（`--results <RECORDS_DIR>`）**：从已保存的 `records/` 离线验证并重放多轮结果。分镜会收到窗口内的已提交原文，表情纠错后的记录保留原构图与微动作。逐轮核对输入与记录的 `*.input.json` 一致，并执行生产 `Selection::accept` / `Direction::accept` 与 `Timeline` 连续性校验，不启动后端。
- **在线模式（默认）**：执行判景（除非传入 `--no-direction`，同时并发执行立绘分镜）与生产有界 `Protocol` 协议纠错（除非传入 `--no-repair`），支持显式覆写判景与分镜的 backend/model/effort 与指令；完整命令行参数见 `--help` 或 [adv_probe.rs](src/bin/adv_probe.rs)。

配合在线模式或 `--results` 传入 `--emit-story`（要求夹具提供非空 `title`）时，工具会在 `--output-dir` 下生成 `story.json` 与 `assets/*.png`，可直接交给[独立 ADV 预览](../../src/cli/repl/web/frontend/adv/README.md)检查：

```sh
node scripts/adv-preview.ts --story <output-dir>/story.json
```

判景结果使用当前请求导出的结构，每次变化都要注明相邻画面的叙事关系。回放摘要列出主机据此确认的逐页转场。即使关闭分镜，导出的故事也能演示转场。首张缺少前镜，或任一端是未随故事导出的自定义图片时，预览直接显示目标页。旧判景输出缺少叙事关系时不能直接作为当前结果重放。

**夹具 JSON 格式**：`{ "title"?, "scene", "viewpoint"?, "turns": [{ "turn", "input", "narrative" }] }`。校验 `scene` 非空且已绑定背景目录、`turn >= 1` 严格递增；省略 `viewpoint` 时默认取 `runtime.player_character()`。

对于带完整美术设定和空间说明的背景包，[离线出图清单工具](../../scripts/adv_art.py)仍可用于按背景清单与缺图请求列表离线整理待补图片简报（不读剧本文字，不调用模型）。

### 其他工具

| 工具 | 主要用途 | 说明 |
| --- | --- | --- |
| `db_audit` | 离线只读审计剧情 SQLite 库 | 唯一可打开剧情库的工具（`SQLITE_OPEN_READ_ONLY`）；检测缓存使用、系统 prompt 膨胀/版本漂移、CLI 版本、会话稳定性（关联尝试结束后仍在执行或等待结算的会话会被标记，按设计每次独立运行的 ADV 判景和出图不参与连续冷启动检测）、压缩增量估算系数偏差（`delta_bytes / 3` 相对大冷启动实测 `tokens/byte` 漂移报警）以及调用时记录的上下文告警与拦截（支持自定义阈值、上游拒绝和发送前拦截，预热回放按原调用计一次），支持 `--turn-inputs [--turn N]` 剖析单轮动态输入、字段视野与单步上下文占用；无异常退出码 `0`，有异常/告警退出码 `1`。 |
| `evidence` | 零配置查询与校验原作证据库 | 维护 [characterization-evidence.json](../../docs/reference/characterization-evidence.json)：支持 `list`、`show [--with-sources]`、`upsert-source`（自动识别 TSV 列并计算 SHA-256）、`upsert-candidate` 等，以及 `check`（一次性校验结构、来源、生产目录、登记 Markdown 引用与本地 `raw_transcripts/` 摘录一致性；注：`check` 不证明语义支持或逐句覆盖）。日常编辑流程见[人物指南与来源](../../docs/dev/content/characters.md#原作证据查询与日常编辑流程)。 |
| `structured_probe` | 执行冻结的原始结构化请求 | 显式指定后端/模型参数与冻结的指令、输入、schema 文件，按当前 runtime 规则校验并执行无持久化调用，将结果与计量写入输出文件；完整命令行参数见 `--help` 或 [structured_probe.rs](src/bin/structured_probe.rs)。 |
| `planner_latency_probe` | 识别任务耗时与语义校验探测 | 支持 `--component`（`drama_persona`、`drama_interaction`、`drama_events`、`drama_characterizations`、`relationships`）复用生产请求与语义校验，支持 `--request-file` 回放归档请求与 `--continuous` 追加历史。注：`drama_characterizations` 与 `relationships` 仅运行隔离识别与校验，不执行选角或概率抽取；`relationships` 在普通 Drama 关闭时亦可运行（仍须显式提供 `--backend`/`--model`）。 |
| `persona_probe` | 离线导出并校验 Persona 任务 | 仅加载 `--config content/nekopara/planning.toml`，可选 `--result` 离线校验，不调用模型。 |
| `drama_probe` | 离线导出连续笑点的写手输入 | 根据已演摘要、当前输入和节拍上限，导出本轮写手可见的前提和续拍要求。不会启动模型。 |
| `corrector_backend_probe` | 多后端审校对照实验 | 需同时设置 `NEKOS_CONFIG` 与 `NEKOS_REVIEW_CONFIG`；在 `antigravity` / `codex` / `claude` 上并发运行全上下文审校 lane（可通过 `NEKOS_CLAIM_LEDGER` 启用工具侧 claim ledger 扩展 schema）。 |
| `corrector_latency_probe` | Claude 全量/滑窗审校三轮延迟探测 | 要求每项审校均配置为 `claude-code`；测量隔离调用的原生会话复用与分 lane 指标（不含 ExpressionTasks 与 workflow 返修决策）。 |
| `stable_character_probe` | 单项审校 Prompt A/B 对照 | 通过 `PROBE_AUDIT`、`PROBE_VARIANT`、`PROBE_INSTRUCTIONS` / `PROBE_APPEND` / `PROBE_REPAIR_RULE` 指定变体，支持 `--export-only`（仍需 `NEKOS_CONFIG`）。 |
| `writer_draft_probe` | Writer 初稿与返修 A/B 对照 | 复用生产世界投影、反馈过滤与已提交原生历史，支持 `--export-only` 与基于保存的原生草稿做返修导出（仍需 `NEKOS_CONFIG`）。 |
| `expression_task_probe` | 冻结上下文上重放单条 ExpressionTask | 复用生产请求与校验；`context.world=review` 时需提供 `--world` 文件；会发起真实模型调用。 |
| `brief_dump` | 从 JSONL 快照输出规划简报 | 直接从 stdin 读取 `{key,turn,world}` 输出 `{key,directions:[{actor,facet,new}]}`（无 `--help` 参数），不兼容快照带行号报错。 |

审计 Codex 共享基线与各后端缓存策略/压缩状态时，可用 `db_audit --db <数据库> --session <会话 ID> --backend codex-app-server`（报告展示 `cache_strategy` / `prefix_cache_key` / `compacted` 与达到后端空闲缓存 TTL 的预期未命中计数）。同一基线非压缩原因再次冷建会报告 `ephemeral_base_cold_rebuild`；共享基线派生调用持续滞后或停滞于最新基线同步会按连续区间汇总为 `shared_base_cache_lag`；热复用非压缩会话发生大前缀部分坍塌或命中率腰斩会报告 `cache_ratio_drop`；未达后端空闲 TTL 的零缓存复用未命中会附带空闲间隔报告 `cache_miss_on_reuse`；错误诊断阶段（`*_error` / `*:error`）不误报零用量或缺失 CLI 版本。命中率与同阶段的上一次复用比较，空闲时间按同一前缀在本次调用开始前最近完成的有效调用计算（共享基线的滞后与同步回落按上一次 `ephemeral_base_sync` 计算空闲 TTL）；冷启动提示词膨胀与版本基线漂移优先按单步 `physical_input_tokens` 衡量；连续冷启抖动排除按设计冷建的 `history_prewarm`、历史存档中空返回 `drama_setups` 触发的主动会话重置、未完成尝试与跨空闲 TTL 的间隔。使用 `--since` 时也会回查窗口前的活动与基线同步，以覆盖跨窗口并发调用。旧记录缺少 `prefix_cache_key` 时，报告会列出无法归属的同步数量。

> 命令行参数以各 `clap` 工具的 `--help` 及 [tools/probes/src/bin/](src/bin) 源码为准（`brief_dump` 无 `--help`）。

---

## 常用夹具与变体约定

以下文件格式与环境变量约定未完整体现在 `--help` 中，按需对照源码维护：

- **`writer_draft_probe`**：读取 `fixture-NAME.json`（`session`/`transcript`/`current_time`/`scene_context`/`current_input`/`world`/`background`）与 `writer-history.json`（已提交回合到原生 `ModelContent` 的映射）；支持 `variant-VARIANT` 旁路文件：`.instructions.txt`（覆盖完整指令）、`.world.json`（覆盖规划状态快照）、`.history.json`（覆盖原生历史）、`.append.txt` / `-NAME.append.txt` / `-NAME-RUN.append.txt`（追加对照说明）、`.no-reminder`（关闭回合提醒）、`.per-run`（要求逐 run 附加文件）、`.revise.json`（`{draft_variant, repair}`，返修必须复用前序产物保存的原生 `context`，不做纯文本近似）。
- **审校探测工具**：`corrector_latency_probe` 读取 `fixture-1.json`..`fixture-3.json`；`stable_character_probe` 读取 `fixture-NAME.json`（必填 `PROBE_AUDIT`、`PROBE_VARIANT`，可选 `PROBE_INSTRUCTIONS` / `PROBE_APPEND` / `PROBE_REPAIR_RULE`）；`corrector_backend_probe` 读取 `fixtures/*.json`（另含 `attempt:{id,linked_turn_id}`，必填 `NEKOS_REVIEW_CONFIG`，可选设 `NEKOS_CLAIM_LEDGER`）。
- **规划与创意探测工具**：`persona_probe` 夹具为 `{scene, foreground, turns:[{user, narrative}]}`；`drama_probe` 请按[连续笑点示例](../../tests/fixtures/drama-comedy-input.json)准备已提交的前情、核心人物、已演摘要与本轮输入。在场名单包含玩家，至少一名核心 NPC 仍在场。探针只处理已形成的笑点，首拍可用 `writer_draft_probe` 比较不同写作方案。

---

## 实验产物生命周期与夹具约定

- **临时实验放 `worklog/`**：实验目录、原始响应、计量结果与临时结论统一写入本地 `worklog/<日期>-<主题>/`（不入 Git）。
- **可复用回归夹具**放测试或工具夹具目录；三个离线假 CLI 对端位于独立包 [test-fakes/](../../test-fakes)（通过 `FakeCliFixture` 驱动），属于测试夹具而非实验工具。
- **结论回流文档**：仅当实验结果改变了维护中的设计时，将长期决策与最小依据提炼进对应[文档](../../docs/README.md)，维护文档不得依赖本地 `worklog/` 才能读懂。
- **已退役工具**：`tools/adv/`（原 TypeScript/Python ADV 背景回放脚本，已由本包内的 `adv_probe` 取代）以及 `audit_ownership_probe`、`conditional_probe`、`naming_edit_probe`、`options_request_probe`、`stance_gate_probe`、`writer_revision_probe` 已移除（历史记录留存 Git，无转发别名）；原 `characterization_probe` 已更名为 `persona_probe`。

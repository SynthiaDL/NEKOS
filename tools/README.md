# 实验、回放与离线审计工具（`nekos-tools`）

`nekos-tools` 是独立的 workspace 包（不在默认 `cargo build` / `cargo test` 成员内），用于离线请求导出、对照探测、存档只读审计与原作证据校验。实验方法与结论采纳标准见[实验、评估与专项回归场景](../docs/dev/authoring/evaluation.md)。

```sh
# 从仓库根目录运行任意工具
NEKOS_CONFIG=runtime.toml cargo run -p nekos-tools --bin <TOOL> -- <ARGS>

# 离线编译与测试全工作区（含所有工具）
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets

# 统计跟踪与未忽略 Rust 代码行数（仅依赖 Python 标准库与 Git，排除 worklog/）
python3 tools/count_rust.py
```

---

## 共用约束

- **配额与数据库安全**：调用模型模式会消耗所配置账号的额度；导出模式（`--export-only` / 纯导出工具）不启动后端进程也不调用模型。所有工具中**仅 `db_audit` 允许打开剧情数据库**，且严格以只读方式（`SQLITE_OPEN_READ_ONLY`）打开，永不写入或迁移。
- **显式配置与不读 `.env`**：需要调用模型的工具以及 `writer_draft_probe` / `stable_character_probe`（含 `--export-only` 模式）均要求显式设置 `NEKOS_CONFIG` 指向完整 `runtime.toml`，调用模式复用已选 CLI 后端的受管环境、可执行文件与超时配置（选择已禁用后端直接失败，不自动切换或静默删除不兼容选项；导出模式不启动后端）。`persona_probe` 与 `drama_probe` 独立加载 `--config content/nekopara/planning.toml`；`corrector_backend_probe` 额外通过 `NEKOS_REVIEW_CONFIG` 加载独立的 `ReviewConfig`。所有可执行文件均不自动读取 `.env`。
- **校验边界一致**：复放未改动的已启用功能时复用启动期已校验配置（`prepare_selected_client`）；显式覆写 backend/model/effort 时经 `prepare_client` 重新校验，不兼容即失败。
- **格式要求**：业务回放夹具须为当前格式（旧库先用 `nekos-storage-migrate` 升级）；精确复放历史 wire 请求请使用 `structured_probe`。

---

## 工具一览

### ADV 背景回放

独立预览需要先按[仓库说明](../README.md)安装前端依赖。[背景实验入口](adv/replay.ts)读取[分页样例](adv/demo.json)及其指向的背景包，在每轮开始时传入上一轮末页背景。模型只返回页码与背景的变化，文字和页序保持原样。使用[单独的选择配置](adv/selection.toml)和现有 `structured_probe`，仅对清单内可选地点进行识别。图像生成在实验外独立完成，回放不会调用出图服务。启动前检查标题，输出目录必须是新目录，缺少的父目录会自动建立。发布剧本前按预览规则检查页面和图片文件签名。不要把未获准发送的存档内容交给在线模式。

[判景提示词](adv/select.txt)逐页核对玩家所在空间与当前背景是否相容。分队时跟随玩家，空间没有变化证据时沿用前一张图。同一空间内的物件可以在画面外。目录提供地点、时间和可选的天气、空间说明。内置包在[清单](../content/nekopara/assets/backgrounds/manifest.json)中按地点维护简短的空间边界，判景不发送图片、画面图注或美术陈设全文。

导入整轮终稿时，在输入文件顶层用 `viewpoint` 指明主控名，每轮保留 `turn` 和 `input`，将样例的 `pages` 换成 `body` 字符串。[输入装配](adv/selection.ts)调用 Web 阅读器的分页函数，原样保留输入页和正文页的顺序、页标识及发言人。手工分页与整轮终稿不能同时提供。

从仓库根目录执行。需要 Node.js 22.18+，在线还需要 Python 3.11+、显式设置 `NEKOS_CONFIG` 和已经登录的对应后端。首次运行会按轮消耗模型额度，输出目录须不存在。

```sh
cargo build -p nekos-tools --bin structured_probe
node tools/adv/replay.ts --input tools/adv/demo.json --output worklog/adv-run --live
node scripts/adv-preview.ts --story worklog/adv-run/story.json
```

已有结果时，运行 `node tools/adv/replay.ts --input tools/adv/demo.json --output worklog/adv-local --results worklog/adv-run/records`。离线重建逐轮比对起始画面、主控、背景目录和当轮文字，输入不符时中止。缺图时写出 `missing.json` 和按背景去重的 `requests.json`，后者含首次使用页和目录说明，不含剧情原文。把相应 PNG 放入背景包后，在新目录用原记录离线重建。每次输出独立，主程序与存档不受影响。

对于带完整美术设定和空间说明的背景包，可用 [离线出图清单工具](../scripts/adv_art.py) 整理待补图片。例如在回放发现缺图后运行以下命令。

```sh
python scripts/adv_art.py --manifest content/nekopara/assets/backgrounds/manifest.json --requests worklog/adv-run/requests.json --output worklog/briefs.json
```

使用回放对应的素材清单。工具按需补列差分依赖的底图，跳过已存在的 PNG，并只导出图片标识、参考关系、画风、绘制规范、该地点与该画面的环境设定。工具不读剧本文字，不调用模型。重新整理时另选输出文件以保留前一次结果。

### 立绘工作台与独立预览（`tools/character/`）

从已有透明立绘开始，在仓库根目录运行 `npm ci`，准备本机 Chrome 或 Edge。可自行整理目标和参考图，或把[资料整理任务](character/specs/prepare-commission.md)交给通用助手。

- [独立预览](../docs/dev/authoring/character-pipeline.md#透明原画与独立预览)在本机校验透明度、配准并生成黑白底和实机截图。运行 `node tools/character/preview-foreground.ts --help` 查看用法。
- [立绘工作台](../docs/dev/authoring/character-pipeline.md#立绘工作台)支持讨论标注、GIMP 分层试画、ImageGen 生成、[动作和表情的组合评看](../docs/dev/authoring/character-pipeline.md#组合评看与人工标注)及人工采用。运行 `npm run art -- --help` 查看命令。调用模型前先核对素材使用和发送权限。采用只更新本地工作底稿，不授予发布许可。
- 继续使用旧版工作台、透明原画或可信 XCF 时，见[复用旧稿](../docs/dev/authoring/character-pipeline.md#复用旧稿)。

### 其他工具

| 工具 | 主要用途 | 说明 |
| --- | --- | --- |
| `db_audit` | 离线只读审计剧情 SQLite 库 | 唯一可打开剧情库的工具（`SQLITE_OPEN_READ_ONLY`）；检测缓存使用、系统 prompt 膨胀/版本漂移、CLI 版本、会话稳定性（关联尝试结束后仍在执行或等待结算的会话会被标记，按设计每次独立运行的 ADV 判景和出图不参与连续冷启动检测）、压缩增量估算系数偏差（`delta_bytes / 3` 相对大冷启动实测 `tokens/byte` 漂移报警）以及调用时记录的上下文告警与拦截（支持自定义阈值、上游拒绝和发送前拦截，预热回放按原调用计一次），支持 `--turn-inputs [--turn N]` 剖析单轮动态输入、字段视野与单步上下文占用；无异常退出码 `0`，有异常/告警退出码 `1`。 |
| `evidence` | 零配置查询与校验原作证据库 | 维护 [characterization-evidence.json](../docs/reference/characterization-evidence.json)：支持 `list`、`show [--with-sources]`、`upsert-source`（自动识别 TSV 列并计算 SHA-256）、`upsert-candidate` 等，以及 `check`（一次性校验结构、来源、生产目录、登记 Markdown 引用与本地 `raw_transcripts/` 摘录一致性；注：`check` 不证明语义支持或逐句覆盖）。日常编辑流程见[人物指南与来源](../docs/dev/authoring/characters.md#原作证据查询与日常编辑流程)。 |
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

> 命令行参数以各 `clap` 工具的 `--help` 及 [tools/src/bin/](src/bin) 源码为准（`brief_dump` 无 `--help`）。

---

## 常用夹具与变体约定

以下文件格式与环境变量约定未完整体现在 `--help` 中，按需对照源码维护：

- **`writer_draft_probe`**：读取 `fixture-NAME.json`（`session`/`transcript`/`current_time`/`scene_context`/`current_input`/`world`/`background`）与 `writer-history.json`（已提交回合到原生 `ModelContent` 的映射）；支持 `variant-VARIANT` 旁路文件：`.instructions.txt`（覆盖完整指令）、`.world.json`（覆盖规划状态快照）、`.history.json`（覆盖原生历史）、`.append.txt` / `-NAME.append.txt` / `-NAME-RUN.append.txt`（追加对照说明）、`.no-reminder`（关闭回合提醒）、`.per-run`（要求逐 run 附加文件）、`.revise.json`（`{draft_variant, repair}`，返修必须复用前序产物保存的原生 `context`，不做纯文本近似）。
- **审校探测工具**：`corrector_latency_probe` 读取 `fixture-1.json`..`fixture-3.json`；`stable_character_probe` 读取 `fixture-NAME.json`（必填 `PROBE_AUDIT`、`PROBE_VARIANT`，可选 `PROBE_INSTRUCTIONS` / `PROBE_APPEND` / `PROBE_REPAIR_RULE`）；`corrector_backend_probe` 读取 `fixtures/*.json`（另含 `attempt:{id,linked_turn_id}`，必填 `NEKOS_REVIEW_CONFIG`，可选设 `NEKOS_CLAIM_LEDGER`）。
- **规划与创意探测工具**：`persona_probe` 夹具为 `{scene, foreground, turns:[{user, narrative}]}`；`drama_probe` 请按[连续笑点示例](../tests/fixtures/drama-comedy-input.json)准备已提交的前情、核心人物、已演摘要与本轮输入。在场名单包含玩家，至少一名核心 NPC 仍在场。探针只处理已形成的笑点，首拍可用 `writer_draft_probe` 比较不同写作方案。

---

## 实验产物生命周期与夹具约定

- **临时实验放 `worklog/`**：实验目录、原始响应、计量结果与临时结论统一写入本地 `worklog/<日期>-<主题>/`（不入 Git）。
- **可复用回归夹具**放测试或工具夹具目录；三个离线假 CLI 对端位于独立包 [test-fakes/](../test-fakes)（通过 `FakeCliFixture` 驱动），属于测试夹具而非实验工具。
- **结论回流文档**：仅当实验结果改变了维护中的设计时，将长期决策与最小依据提炼进对应[文档](../docs/README.md)，维护文档不得依赖本地 `worklog/` 才能读懂。
- **已退役工具**：`audit_ownership_probe`、`conditional_probe`、`naming_edit_probe`、`options_request_probe`、`stance_gate_probe`、`writer_revision_probe` 已移除（历史记录留存 Git，无转发别名）；原 `characterization_probe` 已更名为 `persona_probe`。

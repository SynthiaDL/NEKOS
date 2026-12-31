# 系统全貌导览

本文面向新加入的开发者与 Coding Agent，提供 NEKOS 的全局架构视图、端到端回合数据流、核心术语与常见扩展路径。阅读完本文与[核心不变量总表](invariants.md)后，再按需深入各专题文档即可开展改动。

---

## 1. Crate 分层与单向依赖

NEKOS 将通用基础设施（契约、存储、推理）与业务编排严格隔离，保证新增玩法能力通常只需修改业务组件与 workflow，无需逐个修改模型后端或 SQLite 表结构。

```mermaid
flowchart BT
    contracts["nekos-contracts\n中立契约：Usage / Session / Document / Attempt"]
    schema["nekos-storage-schema\n当前 SQLite 表布局与常量"]
    storage["nekos-storage\n原子提交 / 分支链 / 前台锁 / 通用文档"]
    winiso["nekos-windows-isolation\nWindows Job Object & DACL（隔离 unsafe）"]
    inference["nekos-inference\nStructuredClient / 物理会话 / 缓存 / 后端隔离"]
    nekos["nekos（主包）\nconfig / orchestrator / components / bin/nekos"]
    migrate["nekos-storage-migrate\n离线显式旧库升级"]
    tools["nekos-tools\n离线探测 / db_audit / evidence"]
    fakes["nekos-test-fakes\n离线假 CLI 夹具"]

    schema --> storage
    contracts --> storage
    contracts --> inference
    storage --> inference
    winiso --> inference
    contracts --> nekos
    storage --> nekos
    inference --> nekos
    winiso --> nekos

    schema --> migrate
    contracts --> tools
    schema --> tools
    nekos --> tools
    storage --> tools
    inference --> tools
    fakes -. dev .-> nekos
```

关键边界：
- **底层三包业务中立**：`nekos-contracts`、`nekos-storage`、`nekos-inference` 均不依赖主包或任何业务领域类型。
- **核心 crate 零 `unsafe`**：根工作区配置 `unsafe_code = "forbid"`，仅 `nekos-windows-isolation` 封装 Win32 FFI。
- **职责入口**：完整包边界与组件所有权见[运行时与配置架构](architecture/runtime.md)。

---

## 2. 一轮回合的端到端生命周期

一轮正式正文回合围绕固定的 `Boundary { session_id, head, context_revision }` 运行，在空闲期可异步预热以隐藏部分识别与缓存开销：

```mermaid
flowchart TD
    idle["交互式 REPL 空闲期（可选后台预热）\nAttemptKind::Prewarm：后验识别（Persona/Interaction/Events/Relationships）+ 待机愿望蓄水 + 前台出入核对\n按需预热共享显式前缀（PrefixGroup：Codex / Antigravity 基线）+ 初稿历史基线/会话"]
    input["玩家输入台词或 :continue\n（前台进程持有 .session-ID.lock）"]
    b1["Batch-1 并发识别与门控（plan_world）\n复用预热或补做后验核对，随后并行执行 Background / TurnAssessment / 可选 Coupling"]
    local["独立人物与剧情调度<br/>选角与关系可和一项剧情同轮出现"]
    char_rel["按需延迟特质落定与关系抽签\n串行 Characterizations（仅普通选角包含事实依赖型候选时）\n→ 本地确定性抽签 finalize_relationship_characterization"]
    handoff["本地整理写作条件与待核验记录\n人物方向、喜剧、伏笔、环境与愿望按调度结果交给 Writer"]
    draft["正文初稿（Writing::draft）\n仅接收授权后的 WriterWorldView"]
    rev["并发审校与辅助检查\nAudits（含唯一 continuity）+ Repetition + ExpressionTasks"]
    check{"初稿是否需要返修？"}
    fix["正文返修（Writing::revise，最多 max_revision_rounds 轮）\n移除被否决提案，注入必修项与软调整授权"]
    verify["并发终验、返修连续性检查及已启用的 ADV 演出"]
    vok{"终验与连续性\n均通过？"}
    budget{"已达\nmax_revision_rounds？"}
    abort["本轮失败报错（不推进 head）\n清理残缺物理会话并落盘 Failed"]
    adv["等待当前稿的判景和分镜通过，未启用则跳过"]
    commit["原子提交 CommitBatch\n校验预期 head 与 context_revision\n一次写入终稿、规划文档、可选演出记录、用量并推进 head"]
    post["会话收尾（无返修 Reconcile / 有返修 Invalidate）\n交互式 REPL 回到等待输入后再触发下一轮空闲预热"]

    idle -. 同边界命中复用 .-> b1
    input --> b1 --> local --> char_rel --> handoff --> draft --> rev --> check
    check -- 否 --> start["启动初稿的 ADV 演出"] --> adv --> commit --> post
    adv -->|调用失败或纠错耗尽| abort
    check -- 是 --> fix --> verify --> vok
    vok -- 是 --> adv
    vok -- 否 --> discard["放弃这版演出"] --> budget
    budget -- 否 --> fix
    budget -- 是 --> abort
```

- **只读辅助路径**：`:options` 走独立的 `AttemptKind::Options`，仅读当前已提交上下文与 `OptionsWorldView`，不触发规划也不推进 `head`。
- **失败与取消**：`CommitBatch` 之前的任何错误或 `Ctrl+C` 取消均不推进 `head`，但已落盘的 `AttemptTrace` 诊断与准备缓存会保留，物理残缺会话会被标为 `Stale` 清理。

---

## 3. 核心概念与术语速查

| 术语 | 含义与归属 |
| --- | --- |
| `Boundary` | `{ session_id, head, context_revision }`。一切玩法读写的唯一锚点，禁止按 session 取“最新值”。 |
| `CommitBatch` / `tombstone` | 持久化原子提交单元；文档沿 `head` 的 parent 链稀疏继承，`tombstone` 显式终止继承（与无记录、JSON `null` 互斥）。 |
| `AttemptKind` / `AttemptStatus` | 一次执行尝试的诊断记录，类型分 `Turn` / `Options` / `Prewarm`，状态分 `Running` / `Completed` / `Duplicate` / `Failed` / `Cancelled`。 |
| `AttemptTrace` / `TurnProgress` | 结构化阶段追踪（动态输入、完整 `Usage`、本地抽签/门控诊断）与终端无关的实时进度事件。 |
| `History` vs `Snapshot` Lane | 物理会话的两种逻辑上下文模式：`History` 增量承接已提交对话历史（Writer）；`Snapshot` 面向只读快照请求（规划、审校、Options），区分 `Strict` / `Linear` 隔离语义并统一由 `HistoryPolicy` 与后端无关的 `prefix_scope` 控制压缩和共享。 |
| `CacheStrategy` / `PrefixGroup` | `inference/` 统一缓存策略（`ExplicitCrossSession` 的 Codex / Antigravity `IncrementalFork` 与 `SingleSessionOnly` 的 Claude Code）、三信号 Compaction 状态机与泛化单写多读前缀组（取代旧 `ForkGroup`），统一管理共享基线预热与并发扇出。 |
| `Native Response` / `Thought Signature` | 模型原生回复对象与思考签名，仅同后端同模型链复用（`thought_signatures` 仅在同一 attempt 返修内保留，提交时剥离）；跨模型/跨后端返修只传可见文本，提交时归属终稿产出模型。 |
| `Direction` | 给 Writer 的待演出提案，演出或退出后转入历史记账；所有事实识别直接以已提交正文为准，不再维护独立事件账本。 |
| 伏笔 | 后验核验同时提取新前提和修订旧前提。休眠只限制主动回收，未就绪的事项可成为后台行动动机。 |
| `Character Wish` | 待机人物愿望：空闲期低频蓄水生成具象小企划，由本轮现场判断区分可用时机，抽中后直投 Writer，落地后汇入正文与后续伏笔闭环。 |
| `Facet` / `Characterization` / `RelationshipGroup` | `Facet` 是普通选角抽中的角色侧面；`Characterization` 是选角后的 `actor-local` 表现层；`RelationshipGroup` 是不占方向容量的独立关系机会累计与单轮取向。 |
| `RunningGag` | 由 `Events` 从最新终稿识别的未收束笑点，可来自许可或自然说笑。Writer 依据已演内容和节拍限制自行加码、收束或放下。 |
| `ExpressionTasks` | 模型专属表达控制：模型只做台词特征识别与原文取证，程序按规则模式决策（`always` 命中即修；`frequency` 按发言回合滑窗统计并抽签）注入禁止修复或返修护栏。 |
| 泛型 Typestate（`T<Unchecked>` → `T<Checked>`） | 编译期校验状态机，强制外部数据经唯一边界子模块验收后才能进入业务与持久化层。 |

---

## 4. 源码模块速查地图

| 目录 | 核心职责 | 深入文档 |
| --- | --- | --- |
| [src/orchestrator/](../../src/orchestrator) | 整轮编排（`planning.rs`、`turn_narrative.rs`、`prewarm.rs`、`assembly.rs`、`trace.rs`） | [运行时与配置架构](architecture/runtime.md) |
| [src/components/planning/](../../src/components/planning) | 识别、门控、活动许可、选角、特质、关系取向、人物与剧情分路调度与世界投影 | [规划、选角与创作](behavior/planning.md) |
| [src/components/writing/](../../src/components/writing) | 初稿/返修请求构造、原生历史选择与草稿校验 | [写作、审校与辅助生成](behavior/writing-and-review.md) |
| [src/components/review/](../../src/components/review) | 独立审校项、终验、返修连续性、重复修正与提案否决合并 | [写作、审校与辅助生成](behavior/writing-and-review.md) |
| [src/components/expression_tasks/](../../src/components/expression_tasks) | 模型专属表达识别、发言回合频次统计与来源绑定缓存 | [写作、审校与辅助生成](behavior/writing-and-review.md) |
| [src/components/adv/](../../src/components/adv) | 终稿逐页判景、立绘分镜和回放记录 | [Web 服务](architecture/web.md#adv-立绘分镜) |
| [src/components/options/](../../src/components/options) | 按需建议选项（严格只读视野与有界协议纠错） | [写作、审校与辅助生成](behavior/writing-and-review.md) |
| [src/components/scenes.rs](../../src/components/scenes.rs) / [turns/](../../src/components/turns) | 场景文件边界校验；回合完成、时间合法性校验与历史查询 | [运行时与配置架构](architecture/runtime.md) |
| [src/config/](../../src/config) | 启动和作品配置解析、跨组件一致性校验与客户端 transport 准备 | [运行时与配置架构](architecture/runtime.md) |
| [src/bin/nekos/](../../src/bin/nekos) · [web/](../../web) | 二进制应用壳（`startup` 启动装配、共享交互层 `session/`、`cli/` 参数/backend/终端、`web/` HTTPS 服务）与独立浏览器前端 `web/` | [CLI 契约与交互架构](architecture/cli.md) · [Web 服务](architecture/web.md) |
| [inference/src/](../../inference/src) | 统一推理契约、CLI 后端（`antigravity`/`codex-app-server`/`claude-code`）、两类 `CacheStrategy`、Compaction 状态机、`PrefixGroup`、物理会话所有权与隔离环境 | [模型后端](architecture/backends.md) |
| [storage/src/](../../storage/src) | SQLite 持久化引擎、分支链读取、乐观并发提交、前台会话锁与非事实表 | [持久化与分支边界](architecture/persistence.md) |
| [storage-migrate/](../../storage-migrate/README.md) | 离线显式数据库与业务文档升级工具 | [迁移工具说明](../../storage-migrate/README.md) |
| [tools/probes/](../../tools/probes/README.md) / [tools/](../../tools/README.md) | `nekos-tools` 离线探测（含 `adv_probe`）、A/B 回放、`db_audit`、`evidence` 及独立美术工具入口 | [探测与审计](../../tools/probes/README.md) · [工具总览](../../tools/README.md) |

---

## 5. 常见扩展配方（改前速查）

| 你要做什么 | 应改动的位置 | 必做的同步事项 |
| --- | --- | --- |
| **新增一项业务能力 / 规划子阶段** | 对应 `src/components/<owner>/` + `src/orchestrator/` + `src/config/` | 在跟踪 TOML 补齐显式配置与独立 prompt；接入 `AttemptTrace` / `TurnProgress` / `:debug config` / `:debug` 视图；若改动模型视野，更新 [tests/projection_matrix.rs](../../tests/projection_matrix.rs) |
| **新增或调整审校项（Audit）** | [review.toml](../../content/nekopara/review.toml) + [runtime.toml](../../runtime.toml) + `prompts/review/`（如需新任务语义再改 `components/review/`） | 确认全局恰好存在一项 `continuity` 审校；核对 `world` 可见性、`history` 策略与 `prefix_scope` 前缀分组（同共享组须保持一致的 `history` 策略） |
| **修改持久化文档格式或 SQL 布局** | 组件持久化边界 / `storage-schema/` + [storage-migrate/](../../storage-migrate/README.md) | 递增对应版本号；主程序严格拒绝旧格式；在 `storage-migrate` 新增步进式迁移（如 `migrate_vN_to_vM`）及回归测试 |
| **新增或改动模型后端** | `inference/src/backends/` + `src/config/backends.rs` + `src/config/client.rs` + `src/bin/nekos/cli/backend.rs` | 在 `runtime.toml` 显式声明 backend 段；CLI 后端须接入统一受管环境、进程树隔离、`backend inspect/auth` 与 `version.rs` 版本探测；不引入任何业务分支判断 |
| **修改内置 Nekopara 人物指南/目录** | `prompts/` + [docs/reference/characterization-evidence.json](../reference/characterization-evidence.json) | 遵循[人物指南、事实与来源](content/characters.md)，运行 `cargo run -p nekos-tools --bin evidence -- check` |

---

## 6. 测试与验证体系地图

- **全量回归**：`cargo test --workspace` 与 `cargo clippy --workspace --all-targets`（默认成员仅为主包 `nekos`，完整回归必须带 `--workspace`）。
- **新增或迁移测试**。文件布局、独立夹具、配置反例和迁移验收见[测试文件与测试输入的隔离](development.md#测试文件与测试输入的隔离)。
- **关键契约守卫测试**：
  - [tests/projection_matrix.rs](../../tests/projection_matrix.rs)：单点守卫 Writer（含初稿与否决后返修）/ Review（专项审校、终验、返修连续性）/ Repetition / ExpressionTasks / Options / Planning 识别与门控等全部下游对世界与提案字段的“应见 / 禁见”边界。
  - [tests/repo_hygiene.rs](../../tests/repo_hygiene.rs)：校验跟踪配置与场景文件加载、维护文档相对链接有效性（禁止链接 `worklog/`）、用户文档与发布 README 的发布包自包含白名单、证据库对齐、JSON 候选目录规范 ID 卫生，以及源码静态守卫（禁止对外 `pub fn validate*/valid_*/is_valid*`、禁止 `#[cfg(test)] pub` 放宽可见性、底层三包业务中立性、运行时禁 `sha2` 与未审批新增生产 `Mutex`/`RwLock`、配置模块禁 `Default`/`#[serde(default)]`、以及 `JsonSchema` 类型禁 `///` 文档注释泄漏）。
  - [test-fakes/](../../test-fakes)：离线假 CLI 对端（`FakeCliFixture`），用于确定性测试并发、取消、隔离与协议错误。
- **离线诊断工具**：
  - `cargo run -p nekos-tools --bin db_audit -- --db <path> --turn-inputs`：只读审计真实存档的缓存策略与压缩分布、缓存命中、估算漂移、输入膨胀、字段视野与 CLI 版本漂移。
  - `cargo run -p nekos-tools --bin evidence -- check`：校验人物指南证据库与原作摘录一致性。

下一步：改动前务必核对[核心不变量总表](invariants.md)与[开发规则与设计变更](development.md)。

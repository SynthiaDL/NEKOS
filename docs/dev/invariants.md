# 核心不变量总表

本文集中列出 NEKOS 必须长期守住的 **12 条核心不变量**，供人类开发者与 Coding Agent 在设计、编码与代码审查时快速逐项核对。每条不变量的细则与背景见对应权威文档，本文不重复展开实现细节。

> [!IMPORTANT]
> 若某次需求确实需要**修改规则**或引入**临时例外**，严禁先改代码或先放宽规则——必须按[开发规则：需要突破规则时](development.md#需要突破规则时)先写提案并**等待用户明确批准该具体变更**。

---

## 架构与边界不变量

| # | 不变量 | 防止什么问题 | 守卫方式 | 权威详解 |
| --- | --- | --- | --- | --- |
| **I-1** | **单向分层与业务中立**：`contracts` ← `storage` ← `inference` ← `nekos`；底层三包永不引入业务类型；Workflow 仅组合组件公开契约、不碰内部布局，组件不反向控制整轮编排。 | 防止新增玩法导致全 backend 改动或 SQL 层渗入领域逻辑。 | Cargo 依赖图（编译期）+ 代码审查 | [运行时与配置架构](architecture/runtime.md#职责与-cargo-包边界) |
| **I-2** | **唯一校验边界与泛型 Typestate**：存在非法状态的外部数据（配置、模型输出、DB 读回、外部请求等）在模块唯一边界子模块内经 `T<Unchecked> → T<Checked>` 消费式验收（无非法状态的纯强类型无需包装）；禁对外暴露状态保持的 `pub fn validate*(&self)`（边界内部允许私有或 `pub(crate)` 辅助）；非边界代码禁见未校验类型。 | 防止下游层层叠加防御性校验、绕过校验或规则漂移。 | Rust 类型系统 & 可见性 + `compile_fail` doctest | [开发规则：校验边界与状态类型](development.md#校验边界与状态类型) |
| **I-3** | **显式语义，禁止反推**：所有决定程序分支的语义（任务种类、修复范围、证据权限、互斥结果）必须由强类型枚举/字段表达，禁止解析展示名、lane 名、数组下标或 prompt 文本。 | 防止文案润色或展示调整悄悄破坏控制流。 | 类型设计 + 单元测试 | [开发规则：契约与状态规则](development.md#契约与状态规则) |
| **I-4** | **全量显式配置、按功能独立**：业务模型绑定、所有语义 prompt（含近距合同/提醒与返修/纠错文案）、窗口、预算与策略均在跟踪 TOML 显式声明；禁用代码默认值、`Default`、`#[serde(default)]`、硬编码语义 prompt（代码仅保留格式骨架与字面占位符替换，不引入模板引擎；面向模型的 `JsonSchema` 禁 `///` 注释泄漏）、功能间继承与 `""`/`0` 哨兵；所有配置校验及已启用客户端的 transport 准备在打开数据库前完成（已禁用后端/功能不准备 transport）。 | 防止静默回退、隐式继承、文案散落代码、未知配置漂移或配置错导致脏库。 | `deny_unknown_fields` + 启动期测试 | [运行时与配置架构](architecture/runtime.md#显式配置与装配) |

## 状态、持久化与并发不变量

| # | 不变量 | 防止什么问题 | 守卫方式 | 权威详解 |
| --- | --- | --- | --- | --- |
| **I-5** | **固定边界读取与原子提交**：玩法读取必锚定 `Boundary { session_id, head, context_revision }`；无记录 / `tombstone` / JSON `null` 三者独立；终稿与规划状态通过 `CommitBatch` 原子提交；诊断/缓存独立存储不污染事实。 | 防止分支串味、并发覆盖上下文或半提交脏状态。 | Storage 契约 + 分支/并发集成测试 | [持久化与分支边界](architecture/persistence.md) |
| **I-6** | **主程序严守当前格式，绝不隐式迁移**：主程序只初始化空库与读取当前格式，遇旧版或未知版本直接拒绝；数值读回严格范围校验，禁止截断/回绕；历史升级全部集中在独立 `nekos-storage-migrate`。 | 防止隐式升级破坏存档、丢失待复核证据或让旧格式逻辑长期滞留主程序。 | `storage` / 组件边界校验 + `storage-migrate` 测试 | [持久化与分支边界](architecture/persistence.md#版本与显式迁移) |
| **I-7** | **单 Session 前台独占锁与取消安全**：每个选中的 session 由唯一前台进程持有 OS 文件锁；生成期首次 `Ctrl+C` 清理物理会话并落盘 `Cancelled`，进入本地 `commit_turn` 事务后不中断；非 `Turn` 尝试永不关联回合。 | 防止双前台互相覆写草稿、中断留半成品或污染尝试记录。 | OS 锁测试 + 取消/契约测试 | [运行时与配置架构](architecture/runtime.md#每个-session-由一个前台进程持有) |

## 信息隔离、后端与确定性不变量

| # | 不变量 | 防止什么问题 | 守卫方式 | 权威详解 |
| --- | --- | --- | --- | --- |
| **I-8** | **严格信息隔离与视野矩阵**：未提交玩家输入绝不作为后验事实；内部规划标签、抽签权重、喜剧机制、偏离档位、已拒绝旧文案与离屏信息绝不泄漏给无权限的下游（Writer / Review / Repetition / Options）。 | 防止剧透、越权知晓离屏事实或把内部调度词写进台词。 | [tests/projection_matrix.rs](../../tests/projection_matrix.rs) + `db_audit --turn-inputs` | [规划、选角与创作](behavior/planning.md#拒绝反馈与信息隔离) |
| **I-9** | **逻辑事实边界优先于物理会话**：物理会话留存消息绝不能扩大逻辑事实权限；配置指纹/前缀/原生历史不兼容即重建；返修回合提交后必须 `Invalidate` 历史会话；失败/取消会话标 `Stale`；输入发出后的不确定失败不自动重放。 | 防止被打回的初稿、过期历史或跨配置缓存暗中污染后续生成。 | 缓存/会话/取消集成测试 | [模型后端](architecture/backends.md#统一推理契约) |
| **I-10** | **后端环境、凭据与进程树隔离**：CLI 子进程清空继承环境，`work_dir` 须位于 Git/VCS 仓库外且祖先不含对应后端会无界扫描或隐式加载的配置标记，`work_dir` 与同后端及跨后端 `profile_dir` 均互不重叠、跨后端 `profile_dir` 互不重叠；凭据永不入 Git/日志/`:debug config`；核心 crate 维持 `unsafe_code = "forbid"`，Windows 隔离收归独立 crate。 | 防止个人 CLI 配置/代理/项目 `AGENTS.md` 隐式污染、凭据泄漏或孤儿进程树。 | `unsafe_code = "forbid"` + 隔离边界测试 + `backend inspect` | [模型后端](architecture/backends.md#共享实例与进程隔离) / [隔离决策](decisions/backend-isolation-proposal.md) |
| **I-11** | **重试分层与确定性随机**：协议纠错（组件）、业务返修（Workflow）、传输重试（Inference）三层各自独立；本地随机种子只绑定显式 `sampling_seed`（或分支根）/ 已提交回合 / 本轮输入（独立关系取向固定按分支根绑定），与 prompt 和诊断结构完全解耦；返修不重抽规划。 | 防止重试风暴、重消耗抽签或改一句文案导致随机流漂移。 | 规划确定性测试 + 返修/重试测试 | [开发规则](development.md#契约与状态规则) / [规划、选角与创作](behavior/planning.md) |

## 工程纪律与审批闸门

| # | 不变量 | 防止什么问题 | 守卫方式 | 权威详解 |
| --- | --- | --- | --- | --- |
| **I-12** | **哈希选型、可观察性同步与全仓收敛**：本地非加密场景统一用流式 XXH3，**任何新增 SHA-256 或引入 `sha2` 须先获用户明确批准**；新能力须同步接入 `AttemptTrace`/`TurnProgress`/`:debug` 与 CLI 四层边界（`stdout`/`stderr` 严格隔离，本地诊断阶段经 `LocalDiagnosticStage`/`LocalDiagnosticKind` 编译期穷举对齐 `:debug attempt`）；契约与命名改动在同提交完成全 workspace 迁移并同步更新文档。 | 防止加密哈希滥用、黑盒阶段难排障、旧别名残骸堆积与文档漂移。 | `repo_hygiene` + 编译期穷举 + `evidence check` + 人工审批闸门 | [开发规则](development.md) |

---

## Agent 改动前 5 秒自检

1. **归属对吗？** 没把编排塞进组件，没把业务类型漏进 `contracts`/`storage`/`inference`？（I-1）
2. **边界严吗？** 新增外部输入是否走了 `T<Unchecked> → T<Checked>` 且未加 `validate*(&self)`？（I-2）
3. **配置显式吗？** 是否全量写入跟踪 TOML、无 `Default`/哨兵，且同步接入 `:debug config` 与 `AttemptTrace`？（I-4、I-12）
4. **视野与缓存守住了吗？** 改了投影是否同步 `tests/projection_matrix.rs`？改了 schema/prompt/配置是否核对缓存等价性，并确保同一功能的指令与 `outputSchema` 不含随回合变化的动态字段？（I-8、I-9）
5. **触碰审批红线了吗？** 是否涉及新增 SHA-256、规则修改或临时例外？若是，**立即停手先写提案等批准**。（I-12）

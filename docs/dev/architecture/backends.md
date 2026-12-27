# 模型后端

后端实现位于 [inference/src/backends/](../../../inference/src/backends)（支持 `antigravity`、`codex-app-server` 与 `claude-code` 三个 CLI 后端），统一推理契约、缓存策略、压缩状态机与前缀分组位于 [inference/src/lib.rs](../../../inference/src/lib.rs)、[inference/src/compaction.rs](../../../inference/src/compaction.rs) 与 [inference/src/prefix_group.rs](../../../inference/src/prefix_group.rs)。具体上游 CLI 的平台兼容性与账号行为以实际环境验证为准。

## 统一推理契约

业务组件只向 `StructuredClient` 提交指令、输入、schema、调用选项与可选逻辑上下文（`History` 或区分 `Strict` / `Linear` 隔离语义的 `Snapshot`，附带显式 `HistoryPolicy` 与后端无关的 `prefix_scope`），由后端处理协议适配、用量/指标计量、前缀缓存策略与物理会话管理；后端绝不按业务角色名分派 schema。

- **逻辑事实边界优先**：逻辑历史与快照由业务组件选定，后端物理会话的留存消息绝不能扩大事实权限。当配置指纹、上下文前缀或原生历史不兼容时必须重建会话；调用失败或取消后的残缺会话标为 `stale`，绝不继续复用。仅在明确确认远端会话缺失且本次输入尚未发出时允许自动重建一次，输入已发出后的不确定失败不自动重放。
- **会话所有权与取消清理**：可复用调用显式共享所选存档的 lane 所有者。每个逻辑 lane 将物理状态移交给一次调用，后续调用等待前一次执行及清理完成；共享显式前缀通过 `PrefixGroup` 按单写多读协调预热与并发扇出。独立工具在多次调用间共享同一租约才能保留活进程。整轮 attempt 由 `SessionReuseCleanupGuard` 保护：提交完成时按 `HistoryLaneOutcome` 显式决定历史 lane 是 `Reconcile`（`SingleSessionOnly` 常规无返修回合对齐至精简后的已提交历史以继续增量同步）还是 `Invalidate`（返修后关闭句柄，避免残留被打回的草稿）；对支持原生 `History` fork 的 `ExplicitCrossSession` 后端（Antigravity `agy acp`），每次 attempt 的瞬态派生会话 `S_attempt` 在结束时一律退役关闭，仅保留纯已提交规范基线供下轮增量同步。原生调用独占状态记录，取得句柄即登记。取消时将记录与租约交给收尾任务，核对调用身份后标记残缺会话并关闭句柄。整轮结算自身遭中断时，守卫登记补偿任务；正常离开交互循环会等待推理收尾和共享常驻进程回收。
- **上下文窗口检测与安全护栏**：每个启用后端在 [runtime.toml](../../../runtime.toml) 中显式声明模型上下文窗口与两段比例阈值（告警线 / 错误线），以单步实测输入 token（含缓存读取与缓存写入）判定水位。达告警线时通过 `ModelMetrics` 与诊断阶段输出告警并继续运行（不触发破缓存轮换）；单步用量缺失时保留上次有效观测。调整窗口或比例后继续按原会话键查找；若历史会话或共享基线的已知冷启动水位也达到新错误线，则在发送前拦截；若仅多次复用后的物理历史过长，则允许按当前授权历史冷重建。实测达到错误线或上游返回上下文超限时，统一归并为强类型 `Error::ContextLimit`（不自动重试），立即终止调用、保留已发生的计费阶段记录并使物理会话失效。旧的 `cache_read_ratio` 与 `economic_period_for` 重复堆叠轮转已移除，改由下方统一的 Compaction 状态机按功能级 `HistoryPolicy` 管理前缀收缩。
- **选项校验**：调用选项在执行边界转为不可变已校验 `Invocation`，各后端仅校验自身能力边界。

## 共享实例与进程隔离

启动装配时，同一启用的底层后端只准备一次基础设施资源（受管环境、Codex `app-server` 常驻 RPC 进程与 Antigravity `agy acp` 常驻进程池），参数相同的绑定共享 `Arc<dyn Backend>`，同时保持不同功能的模型/选项/lane 相互独立。

Claude Code 的物理 lane 持有可选的活子进程及其管道。每次新建进程使用独立的受管私有目录，并在该目录生成系统提示文件。轮换、失效和切档按所有权回收子进程；可恢复的对话 ID 持久化，返回旧存档时可用新目录恢复历史。进程树回收失败时记录错误和保留的目录路径。stderr 读取任务持续排空管道并独占有界尾部，收尾超时可请求读取任务交出已收集的诊断。[资源所有权决策](../decisions/session-and-cli-ownership.md#物理会话与-cli-子进程按所有权回收)

Antigravity 的各模型绑定共享一个由单一任务管理的 ACP 进程池。同一进程内新建会话后，先前会话的 MCP 服务仍可收到工作区根目录变更通知。因此池按 schema 指纹分配进程：相同 schema 的模型绑定可以共享进程，不同 schema 的工具各自在独立进程中加载，进程在空闲超时后自动回收。受管环境在私有工作目录内原子写入插件文件。Windows 上，插件放在声明它的 agent 文件旁，并以相对路径引用，避免 ACP 将盘符路径再次拼到 agent 目录下。ACP 读任务按会话把工具事件交给对应的在途请求，每个请求最多保留两次调用即可判定重复。瞬态 fork 和退役会话关闭后由后台调用 agy 批量清理。批次可能部分成功，因此失败后按单个会话退避重试两次，已删除的会话视为完成。切档只等待当前清理和首轮批次，不等待退避计时。正常停机回收 ACP 进程后，对仍待清理的会话逐个再试一次；最终失败时记录会话 ID、尝试次数和 CLI 的删除错误。待重试 ID 仅保存在本次运行的内存中。

Antigravity 的单条 ACP 消息有独立于模型上下文窗口的传输预算。冷启动时，适配器将放不进消息的历史作为 JSON 引用数据放入会话级 `systemPrompt.append`；当前请求保留在用户消息里，线性快照在空间允许时一并保留最新一条历史。历史位于系统提示层，引用编码保留内容边界。物理会话句柄随存档保存该引用，以便进程恢复和派生会话重建同一前段。已打开会话遇到超大历史增量时从当前有效历史重建一次；当前请求自身超限则在发给模型之前报错。内联预算由 [Antigravity 适配器](../../../inference/src/backends/antigravity.rs) 定义。

所有 CLI 后端子进程由 `inference` 统一构造，核心隔离契约：

- **环境清空与目录隔离**：启动前清空继承环境，仅注入受管的专属 `HOME`、`XDG`、`TMPDIR`、由 NEKOS 启动时 PATH 中的绝对目录按原顺序组成的 `PATH`（后端入口与辅助程序共用，至少需要一个绝对目录）与平台最小 OS 白名单，不读取用户个人配置、项目 `AGENTS.md`/`CLAUDE.md` 或外部代理环境变量；工作目录须位于 Git/VCS 仓库外且祖先不含对应后端会无界扫描或隐式加载的配置标记（如 `antigravity` 的 `.codeium.y*ml` 与非 Git VCS 根、`claude-code` 的 `.claude/skills`；常规 `$HOME` 根目录下的个人 `.claude`/`.codex`/`.gemini` 不会阻塞非 VCS 子目录），祖先检查在启动解析与新建子进程时执行（不在已运行常驻进程的每次 RPC 热路径重扫外部目录）；`work_dir` 与同后端及跨后端 `profile_dir` 均互不重叠，跨后端 `profile_dir` 亦互不重叠，禁止符号链接/重解析点逃逸。
- **进程树隔离**：Unix 使用独立进程组（`process_group(0)`）；Windows 通过独立 crate [nekos-windows-isolation](../../../windows-isolation) 封装 Win32 Job Object（`KILL_ON_JOB_CLOSE` + `TerminateJobObject`、`CREATE_NEW_PROCESS_GROUP`、非交互加 `CREATE_NO_WINDOW`）与受保护 NTFS DACL，防止 `Ctrl+C` 误杀共享常驻进程或遗留孤儿进程树（核心 crate 维持 `unsafe_code = "forbid"`；Windows 真实 CLI 隔离待实测）。
- **协议严格失败**：意外工具调用、模型不匹配、缺失结构化结果或无效 JSON 均直接失败，不静默降级或替换模型。

冷启动 Writer 历史会话与审校基线同步的实际模型调用均记录独立的预热尝试，保留输入、用量与后端指标。命中已预热会话时不产生额外调用记录。

## 统一缓存策略（`CacheStrategy`）、Compaction 状态机与 `PrefixGroup`

`inference/` 用统一的 **`CacheStrategy`** 抽象管理各 CLI 后端的会话与前缀复用（详见 [inference/src/lib.rs](../../../inference/src/lib.rs)）：

1. **`ExplicitCrossSession`（Codex `app-server` 与 Antigravity `agy acp` 的 `IncrementalFork`）**：对声明共享 `prefix_scope` 或严隔离（`SnapshotIsolation::Strict`）的 `Snapshot` 任务维护共享/独立基线会话并以瞬态 fork 扇出；对私有线性快照（`PrefixScope::Private` + `SnapshotIsolation::Linear`）直接走单会话增量追加，省去基线 ACK 与 fork 开销。其中支持原生 `History` fork 的后端（Antigravity `agy acp`；Codex 仍显式拒绝 `History`）对 `ContextKind::History` 维护**独立纯已提交规范 ACK 基线**：每次 attempt 从干净基线 fork 出瞬态会话 `S_attempt` 承接初稿与同 attempt 返修 1..N，attempt 结束无论是否返修均关闭丢弃 `S_attempt`，回合提交后由 `prewarm_history`（或下轮按需）仅向基线增量 ACK 推进新增的已提交回合，彻底消除返修冷重建与基线污染；对非瞬态落盘 fork 后端（Antigravity），瞬态 fork 结束、失败或取消时由 `Runtime` 显式调用 `Backend::close` 卸载并入队删盘。
2. **`SingleSessionOnly`（Claude Code）**：统一线性增量 delta 同步，核心保障包括：
   - **前缀超集推进**：只要当前有效历史条目以已同步条目序列为前缀且摘要一致，即便任务间歇多轮才再次运行，也直接复用既有会话并仅发送增量 delta；
   - **严隔离同边界退避**：`SnapshotIsolation::Strict` 拒绝向未提交的 `Pending` 会话追加，且在同一 `Boundary` 无新提交回合时拒绝复用已运行过的 `Clean` 会话。

### 统一 Compaction 状态机与 `PrefixGroup`

- **Compaction 状态机**（详见 [inference/src/compaction.rs](../../../inference/src/compaction.rs)）：所有后端共用同一套锚点推进与压缩判定，彻底移除旧 `cache_read_ratio` / `economic_period_for` 重复堆叠轮转。`Full` 策略永不压缩；`Compact { compaction_limit, retain_turns }` 在满足可收缩条件（窗口可向前收紧或线性线程已累积多轮调用，防止刚压缩后抖动）时，由**三类信号**触发主动压缩并保留最近 `retain_turns` 轮（受业务传入的 `required_from_entry_id` 兜底，绝不裁掉逻辑窗口所需回合）：
  1. **实测水位触发**：上次实测 `last_input_tokens >= compaction_limit`；
  2. **空闲缓存 TTL 过期触发**：后端经验空闲缓存 TTL 到期时趁缓存已冷主动压缩，避免下次带冷全量前缀重试；
  3. **快速游玩大跳变保护**：结合增量字节估算 `last_input_tokens + delta_bytes / 3`，在快节奏推进或间歇任务积压多轮时提前防护单步跃过上限。
  离线审计工具 [tools/probes/src/db_audit.rs](../../../tools/probes/src/db_audit.rs) 共享同一常量执行 `delta_bytes / 3` 漂移校准检查，及时发现实际分词比例偏离估算的情况。
- **泛化 `PrefixGroup` 统一预热与扇出**（详见 [inference/src/prefix_group.rs](../../../inference/src/prefix_group.rs)）：按后端、模型、缓存身份、`prefix_scope`、压缩策略、固定前缀、指令与 `outputSchema` 去重，为 `ExplicitCrossSession`（Codex `app-server` 与 Antigravity `agy acp` 的 `IncrementalFork` 基线会话）提供单写预热与并发多读扇出；`SingleSessionOnly` 透明走直连路径。

### Codex `IncrementalFork` 共享基线与设计取舍

针对声明共享 `prefix_scope` 或严隔离的 `Snapshot` 任务（在 [review.toml](../../../content/nekopara/review.toml) 或 [planning.toml](../../../content/nekopara/planning.toml) 中配置，覆盖长历史审校与 `Background` 背景更新），`codex-app-server` 按 `(session_id, prefix_scope/lane, instructions 指纹, schema 指纹)` 维护共享/独立 `base thread`，每次调用用 `thread/fork`（`ephemeral: true`、`excludeTurns: true`、零工具配置）派生短命子线程，只发送本轮动态输入与专项指令：

- **为何用轻量 `turn/start` ACK 同步，而非 `thread/inject_items`**：在 `codex-cli 0.171.0`（`gpt-6.1-sol`）133k+ 长历史实测中，`thread/inject_items` 注入的历史在 fork 尾部更换专项指令时历史缓存命中率为 **0%**；而通过常规 `turn/start` 轻量 ACK（`effort = "low"`）增量同步 `base thread` 后，同轮不同专项 fork 与跨轮 `+1 turn` 均稳定达到 **97%–99.8%** 历史缓存命中，且不向 `base thread` 污染审校结论或旧初稿。
- **为何每轮推进基线前先卸载重载（`thread/unsubscribe` → 等待 `thread/closed` → `thread/resume`）**：在 `codex-cli 0.171.0` 下，持久线程从第 2 轮起会走 Responses WebSocket 增量续接（`previous_response_id`），其服务端累加的 token 流与客户端非增量全量 `input` 重放存在每轮约 7–8 tokens 漂移；而每次 `thread/fork` 派生的新临时线程首轮必定走非增量全量 `input`（且 GPT-5.6+ 隐式缓存只在最后一条消息末尾打断点，fork 间无法互相续命），导致未重载的基线线程虽自身命中 99%，后续 fork 却会长期冻结在上次非增量轮次甚至跌回开头 `developer` 块（43%–50%）。进程启动加 `-c thread_unload_delay_secs=0` 并在 `sync_base_thread` 复用已有基线前执行卸载重载，既保留 WebSocket 连接级粘性路由（供 fork 跨线程共享基线缓存），又重置基线线程的增量续接状态、强制每轮 `ephemeral_base_sync` 以非增量全量 `input` 写入与 fork 同构的前缀断点；纯线性通道不发生 fork，继续直连 `thread/resume` 保持零额外开销。
- **为何按 `outputSchema` 分组维护独立基线**：上游切换 `outputSchema` 会打断前缀缓存，但非连续性审校与连续性审校拥有不同的业务输出契约（是否暴露 `elapsed_minutes`）。将 schema 指纹纳入基线键既守住业务边界，又让同 schema 任务（如 `AuditWire` 家族含 `verification` 的语义映射；`ContinuityAuditWire` 家族）自动共享热基线。
- **并发、取消与预热**：前台通过 `PrefixGroup` 去重，同组仅同步一次。组内基线同步触发上下文硬上限时，后续预热与前台请求取得同一次超限诊断。组内调用与普通调用共用上下文能力校验，直连组使用建组时取得的存档租约。多个 fork 可同时在途，各自取得子线程 ID 即可开始推理。推进、重建或归档前收齐该父线程在途应答。子线程推理失败仅影响该审校，创建应答不确定则隔离旧基线。基线同步与各次 fork 均记录实测输入 token 并执行统一上下文阈值检测（基线同步超限时，按失败结算预热用量与诊断并失效基线；fork 自身超限保留干净基线）。回合提交后可后台预热去重后的前缀组，使下轮初稿落地后直接 fork。Codex 在 fork 或 resume 时明确报告对应线程丢失，会用逻辑历史重建一次。每次成功同步基线的模型用量单独记入只读预热尝试，包括前台首次创建和增量同步。复用同一基线的审校只记录各自的 fork 调用。
- **从开局增量同步与按策略压缩**：开局基线只同步固定场景，每条已提交回合独立追加；启用压缩策略时在触发 Compaction 后按保留尾窗重建，确保后续 fork 只能看到获准的历史。
- **冷建与压缩审计**：每次阶段记录一并落盘 `cache_strategy`、`prefix_cache_key` 与 `compacted` 标记。离线审计 [tools/probes/src/db_audit.rs](../../../tools/probes/src/db_audit.rs) 按键定位上一次同步并排除计划内 `compacted = true` 重建，仅对异常重复冷建报警，同时汇总各后端缓存策略、复用率与 `delta_bytes / 3` 估算漂移。[审计工具](../../../tools/probes/README.md)

## 各后端关键协议约定

具体超时常量、错误变体与实现细节以 [inference/src/backends/](../../../inference/src/backends) 为准，这里仅记录影响运维与排障的特有边界：

- **Codex app-server**：专属 `CODEX_HOME`（文件凭据存储）与 `GIT_CEILING_DIRECTORIES`（指向 `work_dir` 截断 Git 向上发现），进程启动 `-c` 覆盖项（含 `thread_unload_delay_secs=0` 以便共享基线卸载立即生效）与全部线程生命周期 RPC（`thread/start`、`thread/resume`、`thread/fork`）均施加完整零工具与禁用项目发现配置（含 `project_root_markers = []`、`project_doc_max_bytes = 0`、禁用 `skills.bundled` 与默认工具/技能/环境指令，防止多进程并发刷新系统技能缓存、祖先 `.git` 触发项目配置/skill 加载以及跨进程 `thread/resume` 回退到默认工具并破坏前缀缓存；`thread/resume` 同时传 `excludeTurns: true`，且共享基线复用前先 `thread/unsubscribe` 并等待 `thread/closed` 再 `thread/resume`，对短暂 `"is closing"` 竞态做有限次退避重试）；`read_turn` 监听当前 `turnId` 的 `"error"` 通知，对不可恢复或长退避错误（限流、配额、鉴权、上下文超限等）立即失败。每个连接任务独占子进程和待回复表，按请求 ID 登记、撤销和分发响应。专用写任务完整投递帧，其他在途请求可独立完成，服务端请求单独处理。发送 `turn/start` 前先订阅通知，保留提前到达的正文、usage 与完成事件；订阅积压与管道关闭分别报告。开始请求可能已发出时，即使调用方离开，短命任务也会等待有时限的回复，拿到 turn ID 后向原进程发送中断。
- **Claude Code**：基于 `stream-json` 与 `StructuredOutput`，空工具且严格 MCP；仅支持专属 profile 内的本机 `claude.ai` 登录。缺失会话诊断严格匹配精确错误文本，避免误把其他 `"not found"` 当会话丢失；计量只取当次 `result.usage`，不重复累计跨会话统计。
- **Antigravity** 使用 `agy acp`，启动时检查 fork 和追加系统指令的能力。新建、恢复和派生会话均携带系统指令和同一份 `mcpServers` 声明。新建会话时，这份声明触发同步 MCP 刷新，无需额外发送模型预热请求。精简 Agent 关闭 MCP 继承和默认组件后，插件将 `emit_result` 标为 eager，[MCP 服务](../../../inference/src/acp_helper.rs) 也在 `tools/list` 中为该工具声明 `antigravity/alwaysLoad`。这样，默认延迟加载客户端工具的 ACP 也会向模型直接提供该工具。排查时应核对实际调用的工具名，仅看到工具枚举成功还不够。经 `call_mcp_tool` 转调的结果无法通过验收。

  每次生成前由 ACP 确认本次请求的推理强度。Agent 禁止命令执行，仅通过 `emit_result` 返回结构化结果，`PostInvocation` hook 在调用后截停。NEKOS 主程序内置这两个协议入口，独立工具也可使用同目录的 `nekos-acp-helper`。每次生成验收本会话唯一一次预期工具调用的参数。对于上游附加的 `toolAction` 和 `toolSummary`，仅在 schema 未声明对应字段时剥离，再执行输出校验。超时和取消均向对应会话发送 `session/cancel`。

## 认证生命周期、可执行文件指纹与版本探测

- **认证互斥与崩溃恢复**：`backend auth login|logout` 持有 profile 级跨进程独占锁，`status`/`inspect` 与受管启动持有共享锁。变更凭据前先原子写入 `authentication/state.json` 的 `pending = true` 并轮换 `identity`，仅在认证子进程正常退出且后代进程全部回收后才再次轮换并清除 `pending`。若中途崩溃或强杀，`pending` 会持续阻塞客户端准备与生成，直至重新完整执行一次 `login`/`logout` 恢复；认证变更后已有客户端立即失效（含丢弃并发结果并拒绝复用旧进程和会话），需重启 NEKOS。
- **可执行文件变更观测与平滑刷新**：认证轮换与二进制变更解耦。受管环境以轻量文件元数据（Unix 为规范目标路径/设备号/inode/大小/mtime，不含 `ctime`；Windows 为规范目标路径/大小/最后写入时间，不做热路径全文件哈希）观测磁盘二进制变化。后台自动更新或原地替换 CLI 可执行文件时，**不**中断运行中进程、**不**丢弃已完成响应、亦不作废会话缓存键（客户端身份绑定解析后的可执行文件路径而非易抖动文件元数据），而是记录 `tracing::warn!` 并自动刷新 `--version` 探测；后续新建子进程自然运行新二进制。
- **事实性版本探测**：启动时在后台运行各受管 CLI 的 `--version`，同时恢复会话并接受本地命令。预热或正式推理首次使用某个后端时，若其探测仍在进行，该调用等待结果。同一受管环境的各个绑定合并并发探测，共享结果；观测到可执行文件变化时重新探测。解析出的语义版本号在 `backend inspect` / `:debug config` 中展示。各阶段按实际执行进程启动时的版本记账；启动期间可执行文件发生变更、版本无法确认时留空。版本兼容性不设内置上界。探测失败或输出无法解析时记录警告，推理继续执行。

## 独立图片进程

[图片适配器](../../../inference/src/backends/codex_app_server/images.rs)使用同一 Codex 后端的受管环境、认证代际、版本探测和进程树回收设施。每次出图单独启动 stdio 进程，只创建一次临时只读线程，仅启用内置图片能力。启动和建线程使用一致的工具限制，拒绝批准请求、非图片工具项、重复出图和模型替换。它不加入结构化推理连接池，不支持恢复、分叉或历史注入。正文与所有结构化调用继续执行零工具契约。

每次请求发送一条文本输入，可附带一张调用方提供的 PNG。附件以数据 URL 内联在同一轮输入中，不提供源文件路径，不开放文件访问。适配器在提交前核对附件大小和文件签名，完整像素校验由调用方负责。出图 RPC 错误和上下文拒绝诊断不回显可能包含附件的服务端消息。

即使只有出图使用 Codex，启动时也会探测版本。`:debug config` 显示受管环境摘要，按后端和模型汇总上下文窗口及告警、拦截阈值。图片与文本使用同一模型时只列出一组阈值，各自的调用超时独立。版本探测失败时，调试摘要和启动警告只报告状态，不回显子进程的原始输出。

开始发送前订阅通知，按线程与回合核对图片、用量和完成状态。只有受管图片目录内的 PNG 可作为候选，落盘验收由调用方负责。进入提交 RPC 前标记提交可能性，断线、超时、取消和无有效结果均不能隐式重放已可能发送的请求。发送前和接收结果后复核认证代际。图片调用遵循统一的模型上下文告警与拦截策略，拒收图片时仍结算已收到的同回合用量。图片指令和空景合为一条用户输入，仅计一次输入字节。终止时关闭专用连接并等待进程树退出。具体调度见 [Web 背景队列](web.md#独立出图队列)。

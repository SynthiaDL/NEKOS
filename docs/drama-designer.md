> 当前运行时只支持 v11；展现规格、实际事件、伏笔回收、配置与隔离实验入口以 [runtime-architecture.md](runtime-architecture.md) 为准。下文 v10 及更早章节仅为设计演进记录，不描述当前运行路径。

# Drama Designer / 人设介入 Planner

## 当前默认：v10 独立 Drama + Background Activity Planner

`prompts.toml` 已切到 v10，必须 `:new` 创建新 session。旧 v9 配置保存为 `prompts-v9.toml`，旧 v8 配置及已有数据保留。Writer 仍直连 Gemini；后台和 Drama 使用 6sol，共用一次状态请求，不新增串行调用。本次不跑真实模型验收。

### 后台不是前景登记机

- 普通轮：`BackgroundState` 保存离屏人物的地点、正在做的事和必要约束；模型只返回变化项。可以根据时间、欲望、既有事实自主写出醒来、整理、出门或抵达，不要求正文先写过才允许发生。前景人物不维护完整活动条目。
- 跳时：一次生成到达时的后台状态，完整覆盖后台人物。不逐检查点模拟、不逐活动重抽动机，不把一整天写成同一项活动。
- 角色到场须有可感知的依据。Writer 只接收现场人物及可见变化，不接收离屏私有状态。Corrector 仍能看到后台事实，但这些事实不赋予玩家或人物全知。
- 后台不再使用活动动机随机池。旧目录仅保留人物名单和旧配置兼容用途；新版模型请求不包含动机池、检查点、旧前景候选或完整前景活动登记。

### 人设分配与实际表现分账

Drama 继续管理四维指标、两槽创作方向和生命周期，并新增：

1. `appearances`：读取上次尚未处理的**已提交终稿**，按目录识别实际展现的人物—侧面，包含没有抽中的侧面。逐轮保存原文证据；程序验证出处、人物资格、唯一性，不把模型的语义识别当成已经得到人工验证。
2. `missed_facets`：某人物入选时，其合格但没抽中的侧面增加一次落选计数；抽中归零。不因离屏时间增长，也不为不适用侧面积累补偿。
3. 原有分配历史保留，不能冒充实际表现。

侧面权重为：

```text
base = max(1, floor(1000 / (1 + 最近该人物8次分配中该侧面次数)))
bonus = 1000 + min(落选次数 × 250, 2000)
weight = max(1, floor(base × bonus / (1000 × (1 + 最近8轮实际出现次数 × 2))))
```

参数位于 `[drama_designer.intervention.diversity]`，都是待验证的工程默认值。人物抽取规则不变；仍是先选人物，再独立选侧面。当前方向中的相同人物—侧面对仍排除。`:debug drama` 中可查看实际表现证据、落选计数与最终权重。

终稿识别在**下一轮准备阶段**执行，先刷新再抽样；当前未提交候选不计入。失败不提交新计数或后台事实；重试复用准备结果。fork 继承实际边界快照，下一轮补识别该边界尚未处理的终稿，不带入分叉后的表现。

方向结束以“侧面产生作用的具体局部互动已收束”为界，不以整顿早餐、整个休息日结束为界。已经说过一句相关话也不自动算结束；仍存在具体未决回应时保留。结束创作方向不撤销人物已有愿望、事实或承诺。

### 接线与验收范围

新版协议仅返回 `background_pipeline`，内部 `background`、`drama`、`appearances` 分工独立；复用原有模型传输、准备缓存、事务及 fork 快照。仅关闭 drama 时仍执行后台更新，不恢复旧焦点抽取。旧配置继续走旧协议。

离线测试覆盖稀疏后台更新、自主变化、可感知到场、跳时终点覆盖、单次调用、终稿出处验证、权重计算、失败重试和 fork。真实剧情质量、延迟改善幅度及识别人设的准确性尚未用新链路实测。

## v9 四维反馈驱动（保留兼容）

`prompts-v9.toml` 使用 `nekopara-intervention-state-planner.md` 和 `nekopara-intervention-writer.md`。旧 v8 配置保存在根目录 `prompts-v8.toml`，旧 prompt 和数据不改写。不同版本的 session 不推断指标或抽样历史。

部署分工：Writer 直连 Gemini（`gemini-3.8-flash`）；Activity Planner 与 Corrector 使用 codex app-server 的 `gpt-6-sol`。v9 不使用 `NEKOS_DIRECTOR_*`，而使用 `NEKOS_ACTIVITY_PLANNER_*`；不再初始化未使用的旧 Director 或要求其 API 凭据。Writer 需要环境提供 `GEMINI_API_KEY`，不使用 OpenRouter。兼容客户端仍保留。

### 指标与调度

最终 Activity Planner view 返回 `drama_v2`，不增加普通轮模型调用。`metrics` 只含 expression、persona_facets、interaction_topology、scene_focus 四个二分类，不输出解释。每项为 `mostly_repeating` / `mostly_changing`。模型依据完整共享指南及最近八个**已提交正文**判断；少于三轮时为 null。当前输入只影响事实、资格和玩家边界，不进入指标窗口。拓扑指跨轮功能分配，不是对象换名或局部步骤改变。

每轮增量为 `1 + min(已结算分钟,30)/5 + 2×人设重复 + 1×拓扑重复 + 0.5×焦点重复`；表达指标仅记录。已有方向也累计。概率 `min(1,pressure/12)`；成功分配清零，随后两个成功提交轮不累计、不触发。无候选保留压力，明确拒绝新介入不触发且保留压力，跳时只在最终视图尝试一次。失败不提交状态，重试复用缓存和确定性抽样。

在 `[drama_designer]` 配置基础压力、分钟上限、分钟换算、概率分母和历史窗口；v9 概率上限固定为 1（`max_probability` 仅供 v8 算法使用）。新增配置：

```toml
[drama_designer.intervention]
window = 8
minimum_samples = 3
persona_pressure = 2.0
topology_pressure = 1.0
focus_pressure = 0.5
cooldown_turns = 2
mode_weights = [4, 3, 1, 2] # branch, insert, interrupt, natural_transition
# sampling_seed = "isolated-eval" # 可选；默认使用真实 session 分支边界
```

拓扑重复使 branch ×2，人设重复使 insert ×2，焦点重复使 interrupt/natural_transition ×2。不可用方式权重为零。模型只排除真实不相容方式，不排名戏剧潜力；未决互动不自动禁用分支或插入。自然转场仍需真实收束条件，不替玩家移动或接受安排。

人物与侧面沿用两级独立抽样和最近八次分配降权；排除当前两个有效方向中已有的同一人物—侧面对。抽到新侧面不规定具体事件；共享侧面也由具体人物执行。每轮最多新增一个组合。

### 两个创作槽位

| 许可 | 新方向 | 旧方向 |
| --- | --- | --- |
| branch | 并行槽 | 主方向保留，旧并行退出 |
| insert | 主槽 | 旧主降到并行，旧并行退出 |
| interrupt | 主槽 | 旧主在并行槽暂停强调，旧并行退出 |
| natural_transition | 主槽 | 两个旧方向均退出创作要求 |

没有旧主时，新方向直接进入主槽。真正结束后，仍有效的并行方向提升为主方向。替换退出记录 `superseded`，与实际 `completed` / `interrupted` 分开；它不取消实际活动、愿望、承诺或后果。不按轮数超时，pending/waiting 可以被替换，但不得伪造完成；未兑现项如实归档，不补抽。

Writer 只收到两个方向、已发生进度及本轮新增方向的许可，不收到指标、压力、池或权重。先承接玩家输入；新 roll 当轮至少让一个选中侧面产生可辨认的行动/互动，不要求全部兑现或完成。相容并行互动允许，离屏全知和代写玩家禁止；事实、人设优先。

v9 状态存在活动快照的 `drama_v2`，v8 的 `drama` 保留兼容读取。快照与正文在同一事务提交，fork 继承实际边界。准备请求及缓存指纹包含完整配置、目录、两个方向、指标窗口及完整指南。`:debug drama` 显示轮号、指标、压力、冷却、方式资格/权重/骰点、方向、未兑现项和退出记录。

关闭 `[drama_designer] enabled=false` 只保留活动与普通 Writer，不恢复旧焦点；关闭后提交会清除有效前景状态，重新开启要新 session。

### 验证状态

本地自动化覆盖指标 schema/窗口、压力和权重、冷却、槽位、玩家拒绝、有效侧面排除、跳时单次抽样、普通轮调用数、失败重试、事务快照、fork、关闭及旧配置。

真实验收入口为 `tests/intervention_live.rs`（默认 ignored）：五个隔离四轮场景，四种强制方式用于检查接线，另一组保留默认概率；固定种子、部署中的 Writer 和 6sol 审校。可用 `NEKOS_INTERVENTION_CASE=branch|insert|interrupt|natural_transition|default` 过滤。强制权重不能绕过模型排除。

2026-10-01 首次尝试的 6sol 状态更新已返回；Writer 因缺少 OpenRouter 认证失败，没有提交剧情。随后按用户要求改为直连 Gemini，**暂停真实调用**。因此尚未验证新系统的四轮节奏、人设多样性或审校后质量，不能用结构测试通过宣称剧情改善。

## 历史 v8：Drama Designer v1

默认 `prompts.toml` v8 使用本地人物—侧面抽样替代 v7 的前景行动候选。6sol 维护后台活动、资格和已发生剧情的生命周期；Gemini Writer 创造事件；Corrector 检查事实与人设，不负责恢复抽签结果。

## 启动和兼容

沿用现有模型配置：Director/Corrector 为 gpt-6-sol、codex app-server；Writer 为 gemini-3.8-flash。无需新模型客户端。

需要 `:new`。新 session 的活动初始快照包含空 `drama` 状态；缺此字段的旧快照不自动回填。旧配置 v5–v7 仍可运行原路径。v8 中设置 `[drama_designer] enabled=false` 只关闭前景组合，保留后台活动，不恢复旧焦点。关闭后实际提交的活动快照不再携带有效 drama 状态，重新启用需要新 session。

`:debug drama` 查看当前组合、已提交轮数、证据、压力和最后一次抽样信息。`:debug attempt` 中的 `drama_draw` 为零模型成本的本地阶段；`activity_*` 继续记录后台状态模型调用。

## 配置和抽样

`prompts/drama-facets.json` 包含 35 个角色专属方向和 3 个共享方向。每项有 id、适用人物、description，以及可选的特定 boundary；通用约束由完整共享指南与运行协议提供。目录不是整段剧情，也不随机改变关系事实、称呼或基础声音。共享方向仍由具体人物执行；时雨的物种边界始终有效。

默认参数：

```toml
[drama_designer]
enabled = true
catalog_file = "prompts/drama-facets.json"
turn_pressure = 1.0
minute_cap = 30.0
minutes_per_pressure = 5.0
probability_divisor = 10.0
max_probability = 0.8
history_window = 8
cast_weights = [1, 2, 1]
```

无组合时压力增加 `turn_pressure + min(已结算分钟, minute_cap) / minutes_per_pressure`，触发概率为 `min(max_probability, pressure / probability_divisor)`。已结算分钟包括上次快照到已提交正文之间尚未结算的时间，以及本轮明确跳时，不使用 API 等待时间。只在最终可见场景抽一次，不逐 tick 生成戏剧。

人数按 1/2/3 人、权重 1/2/1 抽取，不足则截到可用人数；选角无放回。人物和各自侧面按各自历史独立降权：`max(1, floor(1000 / (1 + count)))`。人物计最近八次组合分配，侧面计该人物最近八次抽取。侧面的随机流只依赖人物与本次种子，不依赖其他人物抽到什么。

模型为每名非玩家角色报告可参与性、感知依据和明确排除项，不给“最有戏”的短名单。目录中未排除的适用侧面都进入本地池。离屏者不为组合瞬移；普通问话、触摸不自动排除人物。未出现普通触发素材并非排除理由，Writer 可创造相容刺激；强条件仍受 boundary 限制。

无候选保留压力；启动清零；有效组合期间不累计。明确阻止新介入或本轮刚结束组合，不立即重抽。固定上下文、输入、配置、父 turn 和根 session 下，重试复用同一准备结果及确定性抽样。

## 生命周期

`pending → active / waiting → completed / interrupted`，没有轮数或时长自动上限。未开始的组合也可因实际拒绝或转场 interrupted。不能把仍可实施但 Writer 漏写的 pending 组合当 completed；实际结束时可以记录未兑现侧面，不强迫补演。

review 恰好覆盖每个侧面，标记 realized、已提交轮号和观察依据。已兑现不能因后来没重复就改成未兑现。turn 必须属于当前分支、在组合创建之后且不是未来。程序验证引用范围和结构，模型负责具体语义是否真的支持该判断。

组合结束只撤销创作要求，角色已成立的动作、意图和承诺继续有效。空输入不是玩家沉默、接受或拒绝。waiting 可以持续，不由超时强行结算。过长的 pending/waiting 可在调试中观察，但不会自动纠正成一段新戏。

## 与活动及 Writer 的接口

DramaState 嵌入 ActivityState 的可选 `drama` 字段，复用现有活动快照表和同一提交事务，不增加独立提交窗口。fork 继承祖先边界；旧 JSON 缺字段读成 None，只在新版启用时拒绝继续。

6sol 的最终 WriterView 增加 `drama={review,eligibility,block_new_reason}`。新版输出 schema 删除 `foreground_candidates` 和 `opportunities`，默认解析支持旧配置。中间跳时不结算 drama；最终 view 才核对与抽样，普通轮不因此新增调用。

Writer 仅收到当前组合及终稿证据，不接收资格池、权重、抽样日志或旧前景行动。现有可见活动仍提供目标、阶段、完成条件和玩家依赖，但不传递后台 continuation 或动机作为第二套前景任务。未选人物不被禁止响应，已实际到场仍须进入可感知事实。

Writer 新启动的主要活动可在 update/reconcile/arrive 通过 `observed_activities=[{activity_id,turn,quote}]` 登记。必须引用当前分支的已提交原文，对应新活动 draw_id=null，并释放旧主要活动的占用；没有证据的新计划仍须走后台抽签。短暂回应不需要换活动。

新 Writer 指令强调跨轮可辨认作用，但不要求每人每轮表现或每个侧面必须作用于自己的动作。未知不等于必须犯错，完整人设优先。审校明确组合不是事实、玩家承诺或必须补足的响应义务。

## 验证

本次完整结果、限制与 32 轮终稿见 [真实链路验收](drama-designer-acceptance.md)。

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo test --test drama_live live_drama_acceptance -- --ignored --nocapture
```

最后一条会调用真实 Gemini 和 6sol，使用环境中的 GEMINI_API_KEY 与 Codex 登录，不将凭据写入文件。实验在独立临时数据库运行，包含早餐、持续指定互动、拒绝/离场、两小时跳时，各两条四轮样本。可用 `NEKOS_DRAMA_EVAL_CASE=breakfast|direct|reject|jump` 选择一类。

真实验收用固定种子预置三人组合、禁用后续抽样，隔离组合执行与中断效果；概率调度由自动化测试覆盖。这不是默认概率下的自然分布评估，也不以测试通过证明戏剧质量。

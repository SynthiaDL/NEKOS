> 历史设计记录：对应运行协议已移除。当前实现见 [runtime-architecture.md](runtime-architecture.md)。

# 持续行动 Planner

> 当前默认已升级为 v8，前景职责见 [Drama Designer](drama-designer.md)。下文焦点候选和单焦点抽样描述的是仍保留的 v7 路径；后台活动、时间与快照机制继续复用。

默认 `prompts.toml` v7 使用持续行动 Planner，替代独立 sequence / beat 规划。NPC 的活动独立于镜头存在；抽签选择跨轮行动动机，Planner 要把动机落实为具体尝试、阶段推进和结束条件，而不是只维持生活状态。没有阶段变化的活动留在背景，不每轮重述动机。

## 启动与配置

```sh
NEKOS_DIRECTOR_BACKEND=codex-app-server NEKOS_DIRECTOR_MODEL=gpt-6-sol NEKOS_DIRECTOR_REASONING_EFFORT=medium cargo run
```

模型与后端沿用 Director 配置。支持 Codex app-server、OpenAI 和 Gemini；当前项目环境的 Director 与 Corrector 均使用 gpt-6-sol / codex app-server。每个 planner 调用使用独立无工具线程，不与审校线程共享上下文。

配置入口为 `[director] instructions_file` 与 `activity_catalog_file`。动机池在 `prompts/activity-motives.json`：角色名单、适用人物、资格条件和正整数权重均可配置。`ordinary_life` 是所有 NPC 的普通生活分支，保留但权重从 4 降至 1；大多数人物专属动机为 2。实际概率取决于当次资格池，不是固定百分比。只抽可形成行动的动机，不抽身份、稳定关系或说话方式。没有未演出补偿；模型检查资格，不能修改权重或亲自选中方向。

需要 `:new` 创建新 session。旧 session 不自动回填；原始数据库记录保留。`:debug activities` 查看完整活动、抽签与事件；`:debug attempt` 查看各阶段输出和费用。`:debug sequence` 是调试命令别名。v5 无 Director 与 v6 历史 sequence 路径仍可显式配置，但默认不会同时运行两套规划。

## 生命周期与多人行动

已有行动先继承，包括开场睡眠；这些活动不强行抽签中断。空闲 NPC 才抽取新动机，planner 将各人的结果联合落实为可持续活动。多人活动共享一个 id，各自保留抽签来源；一人退出可设置 released_at，其余人继续。一个人不能同时占用多个主要活动。

active / waiting 保留原抽签。短暂回应、触碰、闲谈不必终止原行动；completed / interrupted 或个人实际退出后才允许重抽。省略活动表示保持，不表示消失。计划重试必须消费原抽签，不能换一个容易实现的方向。玩家不作为自主活动执行者。

每个活动包含地点、目标、当前阶段、开始时间、下一检查时间、完成条件、中断条件、玩家依赖与后续机会。goal 指明想促成什么，phase 指明具体尝试，continuation 指明如何利用前面的结果继续。专属动机不应退化为看一看、等一等，结束条件不应仅为看够或自行换事；必要小工序可作为原目标的阶段。普通睡眠仍可朴素，不为写戏强制中断。持续但没有变化的活动无需每轮重演。

允许 Planner 规划符合人设的 NPC 联合行动、接受、拒绝及后续回应，不必把每次 NPC 邀请拆成等待活动；实际正文仍高于未来计划。现有主要活动若真正改换，必须按协议记录中断/退出，不能由 plan 悄悄删除。玩家的行动与配合仍由用户决定。

## 主动焦点与回应

最终 view 新增 `response_obligations` 和 `foreground_candidates`，与原有 update/plan/arrive/settle/view 调用合并，不增加模型调用。前者承接玩家指定互动及已经形成的直接往返，不受抽签或惩罚。若本轮只需继续这个往返，候选可以为空，不硬塞第二焦点。

有自主推进空间时，Planner 为相容的不同人物提出候选，每人最多一个：actor、targets、activity_id、intent、appraisal、action、topology_change、perception_basis。候选要从近期人物功能出发提出具体改变，不只是随机换个人点评；临时互动可无 activity_id，但不能借此绕过主要活动抽签。程序验证角色、目标、字段和活动参与关系，语义上的场景相容及角色功能改变仍由模型负责。

程序以 120 为基础权重，按最近六次主动焦点分配计算软惩罚：从近到远同人物加 6..1，同人物且同对象集合则加倍；最终权重 `max(1, 120 / (1 + penalty))`。用稳定种子抽取一个候选，保持重试一致。它不是按发言次数轮换，刚被提问或被触碰的对象不会因此失去回应权，也不是硬性每轮换人。模型若只提供一个候选，惩罚不会凭空创造另一个；候选质量与覆盖仍需实测。

`focus_history` 与活动快照同事务保存，最多六项，失败不会推进，fork 继承边界快照。它记录**分配过的主动机会**而非宣称 Writer 已经演出；Planner 仍须读终稿判断真实角色功能。`activity_focus` 本地阶段记录实际选中的完整候选（无候选为 null），可通过 `:debug attempt` 对照规划和正文，不产生模型费用。已有活动快照缺此字段时按空历史读入，不推断旧轮焦点；完全没有活动状态的旧 session 仍不兼容。

## 时间推进

1. 默认先用一次 update 核对终稿、补处理终稿经过的时间，并从本轮输入确定目标时间。没有明确跳时则同时承接输入并返回 Writer 可见信息，普通轮一次调用完成。
2. 若有空闲角色需要新抽签，程序抽签后追加 plan；最后的 plan 同时返回 view，不再单独调用 view。
3. 明确跳时时，update 只先处理 committed_time 边界；程序依 next_check_at 发出 tick，必要时抽签并 plan。本轮未来玩家行为不提前影响这些阶段。
4. 跳时每人最多两次新行动抽签（已有活动不计）；全局最多八次详细阶段调用，计入 update/tick/plan/arrive。任意人物达到配额且再次空闲，或达到全局预算，停止详细模拟并发出一次 settle。为限制总调用数，不继续为其他人耗完各自配额。
5. settle 在目标时刻概括结算剩余时间、保留后果、返回所有 NPC 的当前背景活动和 Writer 可见信息。新背景活动 draw_id=null，明确不是逐项抽签的完整生活模拟；不能把旧行动硬延长，不能替玩家同意，也不能自动完成依赖玩家的活动。无需收尾时，arrive 同时承接目标时刻输入和输出 view。

时间以游戏内 RFC3339 时间为准，不使用真实等待时长。检查点不是保证成功的截止时间：猫娘可以醒，也可以继续睡。等待玩家的活动不能在 tick 中自动 completed，参与确认留给 reconcile / arrive；NPC 可以自行放弃。

`next_check_at` 按最近一个有意义的阶段变化设置，不按整项活动总时长设置，也不是此前不能推进的门槛。附近取物、同层移动通常是短阶段，之后玩耍或休息才可能持续较久；不全局硬限时。普通 update 收到 `phase_progress`（上次结算时间、已过秒数、所有进行中活动的年龄和检查点距离），必须同时检查未到期的后台活动。活动年龄不等于阶段年龄，仍需结合实际历史判断。能在已过时间内完成的自主步骤可原地更新 phase/location/continuation，同 id、同抽签，不增加调用；已存在的过晚检查点也可在这次更新中修正。新到场事实交给 Writer，不依赖重新抽中焦点才能显露；未变化的休息或睡眠不因此反复演出。时间估计仍由模型负责，代码不按“取物”等关键词武断完成行动。

计划与正文可能不同，下一轮依据实际终稿修正。Planner 的 through_time 是正文计时起点 narrative_start_time；Writer、初稿审校和修订审校收到同一计时契约。审校 elapsed_minutes 仅计算这个起点之后的正文耗时，不重复计算已结算跳时。程序以 through_time + elapsed_minutes 得到最终 end_time（例如06:10跳到08:10，正文3分钟，结束08:13）；未启用活动 Planner 时仍从此前提交时间计时。正文额外经过的时间在下一轮 update 中补处理。默认跳时最多八次详细阶段加一次收尾；协议纠正最多为每个阶段额外调用两次，不增加游戏状态推进次数。预算常量在 src/activity_planner.rs。历史详细状态机仍保留作回归测试，默认运行不使用其逐检查点无预算路径。

## 创作权与可见性

Director 可以创造与历史不冲突的内容，包括物件、库存、设施、事件与离屏活动，不要求所有物品先在正文出现。仍需符合人设、时空、知情与玩家控制边界：可以找到吐司，不能据此给玩家补写“昨晚特意准备了吐司”。模型负责这些语义判断；结构校验不能证明所有自然语言内容正确。

world events 是已结算事实，activity continuation 是计划而非已发生剧情。事件记录实际时间与 known_by。Writer 收到可感知 view、玩家已知事件、回应要求及唯一 `selected_foreground`，不接收未选候选。程序另外提供 `author_only_intentions`：仅对可见活动或选中焦点关联的持续活动，传递参与者、动机、目标、阶段、后续、结束条件及玩家依赖。后台作者知识不等于玩家或其他人物知道，不发送所有人的离屏日程。没有镜头不冻结活动，也不要求每轮插入离屏展示。审校收到完整状态，但指令明确禁止由此产生角色全知。

## 存储、失败与分支

`activity_initial_states` 保存新 session 初始状态；`activity_snapshots` 与最终正文同事务提交。旧 session 缺快照时拒绝继续，关闭 planner 后产生的 turn 也不会自动回填。fork 使用实际祖先边界，不继承未来活动。

`activity_planner_steps` 保存已验证的逐阶段准备结果。相同上下文、输入、配置和模型重试时复用这些结果；确定性抽样保存候选权重、点数和选中项，不重新随机改变活动或时长。准备记录不是已提交游戏事实。并发最终提交仍以 session 父 turn 与 context revision 检查为准。

## 验证与限制

各阶段使用专用字段约束：update（及历史 reconcile）必须显式返回 target_time，没有跳时也必须填写 committed_time。已解析输出若未通过状态校验，记录为 `activity_invalid`，错误记录为 `activity_validation_error`，可用 `:debug attempt` 查看；最多额外纠正两次。纠正保留原状态和抽签，失败结果不进入准备缓存，耗尽次数仍整轮失败，不默认补时间。网络或 JSON 解析错误不属于此状态校验纠正循环。

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

模拟测试覆盖抽签生命周期、共享行动、部分退出、跳时后重新规划、非全员同步醒来、离屏信息隔离、玩家依赖、失败重试、分叉和协议。真实模型 A/B 入口仍名为 `live_sequence_ab_eval`，当前开启组使用持续行动 planner；它被默认忽略，运行会产生模型费用。

目前没有语义历史压缩器；长历史与活动归档会增加输入。普通轮无新抽签时一次调用，有新抽签时两次；跳时使用有预算的详细模拟与概括收尾。尚未对新流程做真实模型性能或剧情质量验证。模型对人设、事实相容性、感知途径与合理时长的判断依然需要实际测试；单元测试不证明故事必然有趣。

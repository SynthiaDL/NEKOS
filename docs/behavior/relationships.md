# 角色化与独立关系取向

[规划与选角](planning-and-casting.md) · [写作与审校](writing-and-review.md)

## Characterization

角色化是普通选角与方向安装之间（或无候选时的快速路径之外）的 actor-local 表现层，默认目录为 [drama-characterizations.json](../../prompts/drama-characterizations.json)。该设计将旧“先盲抽单个 `counterpart` 再匹配候选”改为“先定 `(actor, facet, 合法对象集 T)`、再一次性评估适用的活跃候选、最后结算对象并安装方向”，原因是在多角色场景中先盲抽对象会使大量有候选的 `(actor, facet)` 在进入前提识别前因对象错配而被跳过。

普通抽签抽出 `slots` 并算得各 slot 的合法命名对象集 `T`（严格过滤 `stays_in` 与 `approachable()`，不把禁止离场的场外玩家放入 `T`）与权重表 `W` 后按两条路径处理：
- **快速路径**：若 `characterizations` 关闭，或全部 slot 在各自 `(actor, facet, T)` 内没有任何 `weight > 0` 的目录候选，不发起模型调用，直接按 `counterpart-{actor}` 在 `(T [+ None], W)` 上抽取对象并同步执行 `install()`（开启开关时 `last_trace["characterizations"]` 记为空数组）。
- **延迟结算路径**：若 `characterizations` 开启且至少一个 slot 在 `(actor, facet, T)` 内存在 `weight > 0` 的目录候选，本轮在 `DramaState` 内存保留单轮待落定抽签（`#[serde(skip)]`，不进入 `PlanningState` 持久化，提交前必结清），暂不安装方向、不释放旧 `holder` 或 `required_counterpart`、也不重置压力和冷却。既有延迟 `PlanningTask::Characterizations` 一次性按目录顺序收窄所有待定 slot 在各自 `(actor, facet, T)` 内的唯一活跃候选（不新增额外模型调用，也不修改首批并行识别任务的输入），选角前只捕获证据快照与请求元数据。

`apply_draw_characterizations` 收到通过抽选边界校验的 `verdicts` 后逐 slot 结算，并依据各 slot 内命中 `verdicts` 的候选子集 `A(s)`（按 `id` 排序）分流：
- 若 `A(s)` 为空：直接用 `counterpart-{actor}` 在完整 `(T [+ None], W)` 上抽取对象且不附带角色化，消耗的随机流与最终方向和关闭 `characterizations` 时完全一致。
- 若 `A(s)` 非空：按独立标签 `characterization-prefer-{actor}-{facet_id}` 抽取 `[0, 1)` 随机值，与 `[drama_designer]` 显式配置的 `characterization_preference_probability`（有限浮点数，范围 `[0, 1]`，推荐值见 [planning.toml](../../planning.toml)）比较。命中（`< p`）时在有适用候选的对象子集 `T_app ⊆ T` 内保持 `W` 相对权重、通过 `counterpart-applicable-{actor}` 抽取对象；未命中（`>= p`）时回退到完整 `(T [+ None], W)` 通过 `counterpart-{actor}` 正常抽取对象，但若正常抽取仍落入 `T_app`，依然保留附带对应角色化。只要最终抽中的 `counterpart` 属于 `T_app`，便使用 `characterization-{actor}-{facet_id}` 按候选 `weight` 抽取并附带角色化。

全部 slot 结算后一次性执行 `prepare_allocation(...).install()`，仅释放最终真实占用的旧 `required_counterpart` 与 `holder`，重置压力与冷却，并同步更新 `last_trace` 与喜剧创作目标。待落定抽签未结清前调用 `finalize_relationship_characterization`、`CreativePlanning::new`、`apply_creative_state`、`into_plan`、`advance` 或方向安装/喜剧附着入口均返回显式错误。没有采用在 `A(s)` 非空时 100% 强制锁定 `T_app`，以免通用侧面下被特定同场角色永久垄断而排挤其余家人或 `Solo`；没有采用先安装临时对象再事后换人，因为提前释放旧 `required_counterpart` 会破坏旧存活方向的独占成员保护；也没有为所有无候选侧面强行补齐候选。

判断只决定当前提供的候选是否适用；返回唯一且已提供的 ID（空列表合法，缺失字段或未知/重复 ID 进入有界协议纠错）。回应类候选须有已建立触发，主动类须有合适材料，不能把尚未提交的玩家输入当作触发，后台本轮新到场人物也要在后续已提交边界才获得该候选资格。候选前提约束现场事实、可感知的实际由头和相容条件；候选正文提供本次可采用的主观取向，不要求 actor 已经表现同一兴趣、欣赏、快乐或相伴愿望。共同活动与单向可感知的具体言行、模样都可以提供由头，仅同场或既知关系亲密不够。真实邀请、已经完成的帮助、知识状态、分歧等事实条件仍须独立成立；不能靠角色化结果倒推历史。对象不必回应或接受，单向欣赏也不要求对象清醒；已有明确相反意图及玩家决定权仍受保护。具体判定与候选前提分别维护在 [角色化 prompt](../../prompts/planning/characterizations.md) 和候选目录中，兼容性同时服务于下节独立调度入口。当前已采纳候选的原作解释与摘录见 [来源证据](../reference/characterization-evidence.json)；来源支持动机解释，不证明默认权重或单次生成质量，生产措辞只在 prompt 目录中维护。

## 独立关系取向

除选角后的角色化外，Planning 提供独立关系取向入口。它服务于“人物当前能感知对方的具体言行或模样，但正文长期没有展现某段关系动机”的情况，不要求先抽中人物或 facet。共同活动和单向可感知刺激都能提供机会；仅同场、亲属身份、已经结束的活动或未来约定不足以构成由头。对象不必清醒或回应，取向不能预定唤醒、配合或玩家行动。候选仍须满足实际邀请、帮助、知识、物件等前提。

该功能的 prompt、模型、窗口和策略配置独立声明，见 [配置设计](../architecture/configuration.md)。显式有向动机组将 actor、counterpart、正文实现定义与候选 ID 绑定，生产组目录见 [relationship-groups.json](../../prompts/relationship-groups.json)；不同措辞的同类候选共用累计值，不按文案数量增加机会。识别任务在首批并行运行：机会只依据近期已提交边界；当前玩家输入仅用于判定本轮是否明确禁止独立关系取向，不能充当已发生刺激或感情证据，也不把“不要换活动”自动扩大成禁止活动内的关系表达。该能力持有自己的明确禁止结果，不借用普通 Drama 对新方向的禁止判断。正文实现检查尚未消费的已提交正文，包括 Writer 自然表现、动作和旁白，不限被抽中的人物或候选。每轮正文须返回已检查结果，即使没有任何组实现也要明确为空，旧证据不能反复清零。

设组的未实际实现合法机会数为 m，其触发概率为 `min(base_probability + missed_probability_step × m, 1)`；推荐取值见 [planning.toml](../../planning.toml)（配置取 `base_probability = 0.0` 时消除刚实现后 `m = 0` 的即时重抽，累计步长也由配置显式声明），无额外概率上限、无冷却，累计计数本身不截断。先消费新正文实现证据清零，再按增加前的 m 计算概率；所有本轮合法且允许调度的组各累计一次，包括未被选中或已抽中但尚未写入正文的组。没有合法候选、最终现场不允许、玩家明确禁止或本轮普通角色化已安排同组时不累计。同批后台若将时间推进到已提交边界之后，旧正文刺激不能直接证明跳时后的机会仍成立，本轮保守不抽取、不累计；真实已提交正文的实现证据仍消费，待新正文提交后恢复识别，不增加串行模型迭代。自然写出同类动机也清零，不以调度成功冒充正文实现。

普通选角与其角色化先完成。独立入口排除本轮普通角色化已经安排的组，随后在剩余合法组间等权选择一组，按该组概率判定是否触发，再按候选原权重选择取向。每轮最多一个独立取向；候选多的组不因此更容易被选中，候选也不叠加另一层未选中加权。随机流有独立标签，不消耗普通选角或旧角色化的随机流。旧 active 方向不自动永久封锁该组。

香草对巧克力的一般相伴与恋爱亲昵分别由 `vanilla_chocola_closeness`、`vanilla_chocola_affection` 累计。主动亲昵与回应亲昵候选移入后者，其余七项仍属前者；具体成员及实现条件以关系组目录为准。拆分避免普通共同兴趣、欣赏或相伴清掉恋爱亲昵的累计机会，与巧克力已有的分享／亲昵分组对应。不采用仅提高主动亲昵候选权重的办法，因为它无法避免整组被一般相伴清零；不细分主动与回应计数，也不要求轮流发起或固定亲吻频率。普通 `vanilla_3` facet、候选正文和权重保持不变。已有存档沿用原组状态，新增组按现有按需建组规则从零累计，不从旧组复制计数或回溯重算历史。目录加载、成员唯一性和既有独立累计逻辑可离线验证；生成中主动性的改善尚待实测。

独立选择不创建 Drama Direction、不占方向容量、不重抽人物或侧面，只向 Writer 和审校提供当前轮的一次性 actor 取向，不是已经发生的事实。正文未演出时继续累计，下一轮不会无条件沿用旧选择；不得要求换人、换活动或对方配合。识别接受、累计及选择都在 Planning 临时状态中完成，与最终正文一起原子提交；失败、取消、重试和提交冲突不单独推进计数，分支继承其可见边界状态。持久迁移见 [存档说明](../architecture/persistence.md)。

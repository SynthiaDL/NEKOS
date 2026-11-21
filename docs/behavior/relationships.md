# 人物特质与独立关系取向

[规划与选角](planning-and-casting.md) · [写作与审校](writing-and-review.md)

## 人物特质（Characterization）

人物特质是普通选角与方向安装之间的 `actor-local` 表现层，默认目录为 [drama-characterizations.json](../../prompts/drama-characterizations.json)。流程为先定 `(actor, facet, 合法对象集 T)`，再一次性评估适用的活跃候选，最后结算对象并安装方向。

普通抽签抽出 `slots` 并算得各 slot 的合法命名对象集 `T`（过滤 `stays_in` 与 `approachable()`，排除禁止离场的场外玩家）与权重表 `W` 后按两条路径处理：

- **快速路径**：若 `characterizations` 关闭，或全部 slot 在各自 `(actor, facet, T)` 内无任何 `weight > 0` 的目录候选，则不发起模型调用，直接按 `counterpart-{actor}` 在 `(T [+ None], W)` 上抽取对象并同步执行 `install()`（开启开关时 `last_trace["characterizations"]` 记为空数组）。
- **延迟结算路径**：若 `characterizations` 开启且至少一个 slot 在 `(actor, facet, T)` 内存在 `weight > 0` 的目录候选，本轮在 `DramaState` 内存保留单轮待落定抽签（`#[serde(skip)]`，不持久化至 `PlanningState`，提交前结清），暂不安装方向、不释放旧 `holder` 或 `required_counterpart`，也不重置压力与冷却。延迟任务 `PlanningTask::Characterizations` 一次性按目录顺序收窄所有待定 slot 在各自 `(actor, facet, T)` 内的唯一活跃候选，选角前仅捕获证据快照与请求元数据。

`apply_draw_characterizations` 收到通过抽选边界校验的 `verdicts` 后逐 slot 结算，并依据各 slot 内命中 `verdicts` 的候选子集 `A(s)`（按 `id` 排序）分流：

- 若 `A(s)` 为空：直接用 `counterpart-{actor}` 在完整 `(T [+ None], W)` 上抽取对象且不附带人物特质，消耗的随机流与关闭 `characterizations` 时一致。
- 若 `A(s)` 非空：按独立标签 `characterization-prefer-{actor}-{facet_id}` 抽取 `[0, 1)` 随机值，与 `[drama_designer]` 显式配置的 `characterization_preference_probability`（`[0, 1]` 有限浮点数，推荐值见 [planning.toml](../../planning.toml)）比较。命中（`< p`）时在有适用候选的对象子集 `T_app ⊆ T` 内保持 `W` 相对权重、通过 `counterpart-applicable-{actor}` 抽取对象；未命中（`>= p`）时回退到完整 `(T [+ None], W)` 通过 `counterpart-{actor}` 正常抽取对象（若仍落入 `T_app`，依然附带对应人物特质）。只要最终抽中的 `counterpart` 属于 `T_app`，便使用 `characterization-{actor}-{facet_id}` 按候选 `weight` 抽取并附带人物特质。

全部 slot 结算后一次性执行 `prepare_allocation(...).install()`，仅释放最终真实占用的旧 `required_counterpart` 与 `holder`，重置压力与冷却，并更新 `last_trace` 与喜剧创作目标。待落定抽签结清前调用 `finalize_relationship_characterization`、`CreativePlanning::new`、`apply_creative_state`、`into_plan`、`advance` 或方向安装/喜剧附着入口均返回显式错误。

判定只决定当前提供的候选是否适用（返回唯一且已提供的 ID 列表，空列表合法，缺失字段或未知/重复 ID 进入协议纠错）。回应类候选须有已建立触发，主动类须有合适材料；未提交的玩家输入不可作为触发，后台本轮新到场人物须在后续已提交边界才获得资格。候选前提约束现场事实、可感知的实际由头与相容条件，候选正文提供可采用的主观取向；真实邀请、已完成帮助、知识状态与分歧等事实条件仍须独立成立。具体判定与候选前提维护在[人物特质 prompt](../../prompts/planning/characterizations.md)与候选目录中，原作解释与摘录见[来源证据](../reference/characterization-evidence.json)。

## 独立关系取向

当人物当前能感知对方的具体言行或模样、但正文长期未展现某段关系动机时，Planning 提供独立关系取向入口（无需先抽中人物或 facet）。共同活动与单向可感知刺激均可提供机会，仅同场、亲属身份、已结束活动或未来约定不足以构成由头。候选仍须满足实际邀请、帮助、知识、物件等前提。

该功能的 prompt、模型、窗口和策略配置独立声明（见[配置与装配](../architecture/configuration.md)）。有向动机组将 `actor`、`counterpart`、正文实现定义与候选 ID 绑定，生产组目录见 [relationship-groups.json](../../prompts/relationship-groups.json)（不同措辞的同类候选共用累计值）。识别任务在首批并行运行：

- 机会识别仅依据近期已提交边界；当前玩家输入仅用于判定本轮是否明确禁止独立关系取向，不充当已发生刺激或感情证据（该能力持有独立的禁止结果，不借用普通 Drama 对新方向的禁止判断）。
- 正文实现检查尚未处理的已提交正文（含 Writer 自然表现、动作与旁白），每轮须返回明确结果。

设组的未实际实现合法机会数为 $m$，触发概率为 $\min(\text{base\_probability} + \text{missed\_probability\_step} \times m, 1)$（推荐值见 [planning.toml](../../planning.toml)，无额外上限、无冷却、累计计数不截断）。流程为先消费新正文实现证据清零，再按增加前的 $m$ 计算概率；所有本轮合法且允许调度的组各累计一次（无合法候选、现场不允许、玩家明确禁止或本轮普通人物特质已安排同组时不累计）。若同批后台将时间推进到已提交边界之后，本轮保守不抽取、不累计，待新正文提交后恢复识别。自然写出同类动机同样清零。

普通选角及其人物特质先完成；独立入口排除本轮普通人物特质已安排的组，在剩余合法组间等权选择一组，按该组概率判定触发后再按候选原权重选择取向（每轮最多一个，随机流使用独立标签，旧 `active` 方向不永久封锁该组）。

香草对巧克力的一般相伴、欣赏可爱与恋爱亲昵分别由 `vanilla_chocola_closeness`、`vanilla_chocola_fond_amusement` 与 `vanilla_chocola_affection` 累计（`vanilla_chocola:fond_amusement` 独立成组，主动亲昵与回应亲昵候选归入后者，其余六项归入前者，具体见关系组目录），避免普通相伴清掉欣赏可爱或恋爱亲昵的累计机会。已有存档沿用原组状态，新增组从零累计。

独立选择不创建 `Drama Direction`、不占方向容量、不重抽人物或侧面，仅向 Writer 和审校提供本轮的一次性 `actor` 取向（不得要求换人、换活动或对方配合）。正文未演出时继续累计，下一轮不自动沿用旧选择。识别接受、累计与选择均在 Planning 临时状态中完成，随终稿原子提交；持久化规则见[持久化](../architecture/persistence.md)。

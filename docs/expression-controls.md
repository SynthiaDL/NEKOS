# 表达频率与表达风格

当前保留独立 ExpressionStyle 识别调用与领域 monitor、ExpressionFrequency 台词类别识别、具体违例及频率漂移修订。未表达某种偏爱或斗嘴本身不构成违例；ExpressionFrequency 不因关系缺席而补演；正向关系的机会与正文实现由 Planning 的独立关系取向功能识别、调度，见 [Drama 规划](drama-designer.md#独立关系取向)。

组件现名为 `ExpressionFrequency`（表达频率）与 `ExpressionStyle`（表达风格）。ExpressionStyle 通过用户目录识别和限制指定人物的发言风格；完整示例保留香草技术腔规则，用户可增加规则。ExpressionFrequency 的类别目录继续作为该功能唯一规则来源。

为保持持久化作用域和负向抽签结果，ExpressionFrequency 的持久化 kind/命名空间仍为 `nekos.balance`，识别指纹使用 `balance-v3`；两项能力的抽签种子前缀仍分别为 `balance-v1`、`voice-v1`。这些是已有数据与确定性抽样的稳定标识，不是旧组件入口；历史数据库迁移继续读取原 `balance_labels` 表。

## 职责

[ExpressionStyle monitor](../src/components/expression_style/policy.rs) 处理[独立目录](../prompts/review/expression-style-default.json)声明的表达漂移。[ExpressionFrequency 领域规则](../src/components/expression_frequency/policy.rs) 与 [ExpressionFrequency 部件](../src/components/expression_frequency/) 使用 [expression_frequency.json](../prompts/expression_frequency.json) 中的类别定义，处理说法及叙事功能的频率。无行为消费者的逐句正向关系标签已移除，不再识别、缓存或导出。

[ExpressionStyle 部件](../src/components/expression_style/) 与 ExpressionFrequency 部件各自拥有客户端、wire/schema、配置加载、模型输入和结构化识别结果；runtime 中的模型绑定仍逐功能独立。Review 配置文件聚合引用两者的独立配置，不使它们依赖 Review 的状态或配置类型。ExpressionStyle 的 `ExpressionStyleCheck` 准备发言窗口、调用识别并形成领域决定和保留提示。ExpressionFrequency 准备候选台词与识别请求、补齐历史标签，并形成压制决定与修复文字。ExpressionStyle 结果不再附在人物审校中；识别后由领域规则根据证据、窗口和抽样决定是否修订。运行态 `Detection` 使用 `Absent | Present { evidence }`，模型 JSON 使用 `present/evidence`；每条结果显式返回目录规则 ID、人物、完整历史块及候选识别。肯定识别必须有非空且源文本真实存在的证据，否定识别必须为空；未知规则/人物、缺项和重复项均被接受边界拒绝。候选有任一规则所需人物的发言时，单次 ExpressionStyle 调用批量识别全部适用规则，与审校并行。每条规则分别取该人物最近的实际发言块窗口，排除动作、旁白和玩家本人，不以回合窗口代替发言窗口。

两个功能在 [review.toml](../review.toml) 分别配置 `enabled`、`writer_model`、`ruleset_file`。规则集文件包含完整独立策略，目录路径相对于所属规则集文件；prompt 和识别客户端仍分别配置。ExpressionStyle 的[完整规则集](../prompts/review/expression-style-default.toml)包含窗口、概率步长及目录；目录提供显式人物表，每条规则独立声明 `id`、`actor`、`definition`、`repair`。ExpressionFrequency 的[完整规则集](../prompts/review/expression-frequency-default.toml)包含全部窗口、阈值、概率和目录位置，目录中的类别、人物范围及修复内容可扩展。

启动时两个 `writer_model` 必须分别精确匹配初稿 Writer 的模型身份，包括显式禁用的功能；不推断模型家族，不继承另一功能的绑定或规则。要切换模型，为两个功能分别选择并绑定完整规则集。未知文件、目录规则、无效参数及模型不匹配在启动副作用之前失败。禁用只停止运行时调用，仍读取和校验所选完整规则集。直接装配库的调用方可在准备客户端前调用各所属配置的 `validate_writer` 检查实际模型身份；未经过启动聚合的自定义客户端由调用方负责绑定。

例如在完整 review 配置中将这两个独立段改为：

```toml
[expression_style_monitor]
enabled = false
writer_model = "gemini-4-argon-low"
ruleset_file = "prompts/review/expression-style-default.toml"

[expression_frequency]
enabled = false
writer_model = "gemini-4-argon-low"
ruleset_file = "prompts/review/expression-frequency-default.toml"
```

Writer 独立表达签抽签、正向候选目录和 `expression_draw` 诊断阶段已移除；人物指南中的 Expression style 描述保留。这里的 ExpressionStyle 是独立的漂移识别与修复功能，仍只检测发言，不扩展动作、旁白或新增干预模式。旧存档中已提交的正文、原生历史与诊断记录保持原样，不重新生成；移除抽签不需要数据迁移。

ExpressionFrequency 是独立的识别能力，返回结构化识别结果；它不是审校 verdict，也不要求 backend 认识“ExpressionFrequency”。ExpressionFrequency 部件根据识别结果和领域规则形成结构化压制决定；Review 将它与独立审校的 Finding 合并为返修要求。标签、speaker、类别及证据在决策结束前保留为数据，不通过搜索 prompt 判断状态。

## 修复边界

Review 不再设置 `response_selection_drift` 独立硬审校，也不把这项裁决转移到稳定人物或连续性审校。ExpressionFrequency 的表达频率控制仍限定在其显式声明的类别、窗口与策略内，不为其他重复问题新增泛化类别。[正文重复修正](repetition.md) 是另一个独立配置的正文后能力，用一次调用检查逐人物作用集中与具体完整桥段，并只提供 SOFT 调整授权；其规划保护、事实边界和终验限制由该文档统一维护。它不改变本功能的识别目录、统计、缓存或抽签，不保证覆盖所有跨轮重复；当前集成后的真实模型表现尚未复测。

Review 不再设置 `conditional_performance` 独立硬审校，不以单次演出的刺激门槛或强度判断要求返修，也不强制补足某种人物反应。明确的人格或既定关系反转仍由稳定人物审校检查；虚构历史前提、承诺或人物知情，以及状态断裂，仍由来源权限与连续性审校检查。

这一取舍允许原作支持的轻微争宠、撒娇与公平玩笑：已经获得亲近或能够共同参与，不足以证明这类表现失真。原作例子包括 [Vol.1 巧克力要求分腿坐并称“这样才公平”](../raw_transcripts/v15538_zh_no_h.tsv#L2069)，以及 [Vol.4 香草因未听过主人的往事而要求“禁止偏心”](../raw_transcripts/v26052_zh_no_h.tsv#L372)。保留原专项或把同样的主观门槛转移到稳定人物审校，仍会将可选演出收紧为许可条件，因此不采用。

表达过量按 ExpressionFrequency 已声明的类别、窗口和策略处理；该能力目前控制频率，不衡量单次反应的激烈程度。本次不新增争宠类别或强度规则。删除审校不改变已有存档和诊断记录；配置加载与离线审校流程用于验证接线，移除后的文学质量尚未经真实模型复测。

识别某种发言与判定必须修复是不同步骤。应区分台词的说法、承担的叙事功能以及人物动机；关键词或单句相似不能直接证明违例。窗口、阈值和类别以配置与领域实现为准，不能把旧实验中的百分比当成产品保证或原作配额。

修复应针对具体偏移，保留原句中有效的事件与人物意图。减少调度、播报或解释时，NPC 可以按自己的意图行动，旁白不能借“大家”替玩家决定行动。少写一种功能不能靠把同样功能转交另一人物蒙混过去，也不应为了补足人物特征凭空制造触发。

ExpressionStyle 每条规则沿用历史出现次数乘概率步长（封顶 1）的判断，每轮每条适用规则只抽一次；其稳定种子包含边界、人物和规则 ID。原目录的 `technical`/香草 保持原抽签身份。ExpressionStyle 的本轮抽签在返修时不重抽；抽签禁止某种风格但候选尚未出现该风格时，部件返回保留提示，约束修复其他问题时也不得引入该风格。ExpressionFrequency 的识别历史正文和 authority 使用同一个独立窗口；频率统计的 horizon 与台词窗口由自己的 policy 控制。候选标签绑定识别时的完整正文，正文改变后不会将旧标签保存成新正文的结果，历史无台词的回合仍可缓存空标签。

ExpressionFrequency policy 由 `Config::from_catalog` 在构造边界验证，并从识别定义生成缓存指纹；构造后的窗口、目录与指纹仅可读取。修改策略需通过 `into_parts` 取出 `Settings` 与 `Catalog`，再重新构造，避免目录内容与缓存身份脱节。Review 接收该已验证 policy，不重复验证目录。

当前识别指纹使用 `balance-v3`，包含人物表、别名、识别指令及类别 ID、定义和适用人物。目录不再接受 `relations`，模型逐句结果仅含 `id`、`categories`，缓存标签仅含 `index`、`speaker`、`categories`；携带旧关系字段的目录或结果明确拒绝。仅调整压制窗口、频率阈值或修复文字不改变识别身份。删除正向关系字段后，旧 `balance-v2` 缓存留在旧命名空间，不按新协议解码或转换；旧指纹对应的识别标签属于可丢弃的派生缓存：读取时不会作为当前配置的标签使用，需要时按新定义重新识别；无需迁移已提交正文或世界状态。

ExpressionStyle 泛化后的请求名为 `expression_style_recognition_v2`，schema 和输入均更新；规则定义显式进入请求，旧的技术腔响应不能复用为新协议结果。ExpressionFrequency 未改识别定义时继续使用已有指纹；改变定义仍按原规则失效。

ExpressionStyle/ExpressionFrequency 的修订要求进入同一 review 流程，返修后的 verification 与 continuity 均通过才可提交。识别缓存是可重算数据，正文和世界状态仍按 [提交边界](persistence.md) 保存。

验证入口包括 [ExpressionStyle 组件](../src/components/expression_style/mod.rs)、[ExpressionFrequency 组件](../src/components/expression_frequency/mod.rs) 中的边界测试，以及 [runtime expression_style](../tests/runtime/expression_style.rs)、[runtime audits](../tests/runtime/audits.rs)、[组件边界](../tests/component_boundaries.rs)。自然度、功能转移及漏报/误报需按 [评估原则](authoring/evaluation.md) 检查；离线接线测试不代替质量评估。

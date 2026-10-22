# 表达频率与表达风格

当前保留独立 ExpressionStyle 识别调用与领域 monitor、ExpressionFrequency 台词/关系识别、具体违例及频率漂移修订。未表达某种偏爱或斗嘴本身不构成违例；运行链没有因关系缺席而随机补签的 gate、sign 或 stance 重生成机制。

组件现名为 `ExpressionFrequency`（表达频率）与 `ExpressionStyle`（表达风格）。ExpressionStyle 当前仍只识别和限制香草技术腔；改名不增加风格类别，也不改变局部保存、失败或重试行为。

为复用已有标签并保持抽签结果，ExpressionFrequency 的持久化 kind/命名空间仍为 `nekos.balance`，识别指纹仍用 `balance-v2`；两项能力的抽签种子前缀仍分别为 `balance-v1`、`voice-v1`。这些是已有数据与确定性抽样的稳定标识，不是旧组件入口；历史数据库迁移继续读取原 `balance_labels` 表。

## 职责

[ExpressionStyle monitor](../src/components/expression_style/policy.rs) 处理其配置的表达漂移。[ExpressionFrequency 领域规则](../src/components/expression_frequency/policy.rs) 与 [ExpressionFrequency 部件](../src/components/expression_frequency/) 使用 [expression_frequency.json](../prompts/expression_frequency.json) 中的类别与关系定义。共享类别处理说法及叙事功能的频率，关系识别保留具体互动的证据。

[ExpressionStyle 部件](../src/components/expression_style/) 与 ExpressionFrequency 部件各自拥有客户端、wire/schema、配置加载、模型输入和结构化识别结果；runtime 中的模型绑定仍逐功能独立。Review 配置文件聚合引用两者的独立配置，不使它们依赖 Review 的状态或配置类型。ExpressionStyle 的 `ExpressionStyleCheck` 准备发言窗口、调用识别并形成领域决定和保留提示。ExpressionFrequency 准备候选台词与识别请求、补齐历史标签，并形成压制决定与修复文字。ExpressionStyle 结果不再附在人物审校中；识别后由领域规则根据证据、窗口和抽样决定是否修订。运行态 `Detection` 使用 `Absent | Present { evidence }`，模型 JSON 仍为 technical/evidence；肯定识别必须有非空证据，否定识别必须为空，源文本中的引文真实性继续在领域接受边界检查。有香草发言的初稿会增加一次 ExpressionStyle 调用，与审校并行，无相应发言则跳过。

ExpressionFrequency 是独立的识别能力，返回结构化识别结果；它不是审校 verdict，也不要求 backend 认识“ExpressionFrequency”。ExpressionFrequency 部件根据识别结果和领域规则形成结构化压制决定；Review 将它与独立审校的 Finding 合并为返修要求。标签、speaker、类别、关系及证据在决策结束前保留为数据，不通过搜索 prompt 判断状态。

## 修复边界

识别某种发言与判定必须修复是不同步骤。应区分台词的说法、承担的叙事功能以及人物动机；关键词或单句相似不能直接证明违例。窗口、阈值和类别以配置与领域实现为准，不能把旧实验中的百分比当成产品保证或原作配额。

修复应针对具体偏移，保留原句中有效的事件与人物意图。减少调度、播报或解释时，NPC 可以按自己的意图行动，旁白不能借“大家”替玩家决定行动。少写一种功能不能靠把同样功能转交另一人物蒙混过去，也不应为了补足人物特征凭空制造触发。

ExpressionStyle 的本轮抽签在返修时不重抽；抽签禁止某种风格但候选尚未出现该风格时，部件返回保留提示，约束修复其他问题时也不得引入该风格。ExpressionFrequency 的识别历史正文和 authority 使用同一个独立窗口；频率统计的 horizon 与台词窗口由自己的 policy 控制。候选标签绑定识别时的完整正文，正文改变后不会将旧标签保存成新正文的结果，历史无台词的回合仍可缓存空标签。

ExpressionFrequency policy 由 `Config::from_catalog` 在构造边界验证，并从识别定义生成缓存指纹；构造后的窗口、目录与指纹仅可读取。修改策略需通过 `into_parts` 取出 `Settings` 与 `Catalog`，再重新构造，避免目录内容与缓存身份脱节。Review 接收该已验证 policy，不重复验证目录。

当前识别指纹使用 `balance-v2`，包含类别 ID、定义及适用人物，以及关系 ID、发起人物、目标人物及定义。仅调整压制窗口、频率阈值或修复文字不改变识别身份。旧指纹对应的识别标签属于可丢弃的派生缓存：读取时不会作为当前配置的标签使用，需要时按新定义重新识别；无需迁移已提交正文或世界状态。

ExpressionStyle/ExpressionFrequency 的修订要求进入同一 review 流程，返修后的 verification 与 continuity 均通过才可提交。识别缓存是可重算数据，正文和世界状态仍按 [提交边界](persistence.md) 保存。

验证入口包括 [ExpressionStyle 组件](../src/components/expression_style/mod.rs)、[ExpressionFrequency 组件](../src/components/expression_frequency/mod.rs) 中的边界测试，以及 [runtime expression_style](../tests/runtime/expression_style.rs)、[runtime audits](../tests/runtime/audits.rs)、[组件边界](../tests/component_boundaries.rs)。自然度、功能转移及漏报/误报需按 [评估原则](authoring/evaluation.md) 检查；离线接线测试不代替质量评估。

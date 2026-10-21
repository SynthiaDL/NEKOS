# 人物表现与频率平衡

当前保留独立 Voice 识别调用与领域 monitor、Balance 台词/关系识别、具体违例及频率漂移修订。未表达某种偏爱或斗嘴本身不构成违例；运行链没有因关系缺席而随机补签的 gate、sign 或 stance 重生成机制。

## 职责

[Voice monitor](../src/domain/voice_monitor.rs) 处理其配置的表达漂移。[Balance 领域规则](../src/domain/balance.rs) 与 [识别部件](../src/components/review/balance.rs) 使用 [balance.json](../prompts/balance.json) 中的类别与关系定义。共享类别处理说法及叙事功能的频率，关系识别保留具体互动的证据。

Voice 与 Balance 各自拥有模型绑定、prompt 和结构化识别结果。Voice 结果不再附在人物审校中；识别后由领域规则根据证据、窗口和抽样决定是否修订。运行态 `Detection` 使用 `Absent | Present { evidence }`，模型 JSON 仍为 technical/evidence；肯定识别必须有非空证据，否定识别必须为空，源文本中的引文真实性继续在领域接受边界检查。有香草发言的初稿会增加一次 Voice 调用，与审校并行，无相应发言则跳过。

Balance 是独立的识别能力，返回结构化识别结果；它不是审校 verdict，也不要求 backend 认识“Balance”。编排根据识别结果和领域规则构造返修要求。标签、speaker、类别、关系及证据在决策结束前保留为数据，不通过搜索 prompt 判断状态。

## 修复边界

识别某种发言与判定必须修复是不同步骤。应区分台词的说法、承担的叙事功能以及人物动机；关键词或单句相似不能直接证明违例。窗口、阈值和类别以配置与领域实现为准，不能把旧实验中的百分比当成产品保证或原作配额。

修复应针对具体偏移，保留原句中有效的事件与人物意图。减少调度、播报或解释时，NPC 可以按自己的意图行动，旁白不能借“大家”替玩家决定行动。少写一种功能不能靠把同样功能转交另一人物蒙混过去，也不应为了补足人物特征凭空制造触发。

Voice/Balance 的修订要求进入同一 review 流程，返修后的 verification 与 continuity 均通过才可提交。识别缓存是可重算数据，正文和世界状态仍按 [提交边界](persistence.md) 保存。

验证入口：[runtime voice](../tests/runtime/voice.rs)、[runtime audits](../tests/runtime/audits.rs)、[组件边界](../tests/component_boundaries.rs)。自然度、功能转移及漏报/误报需按 [评估原则](authoring/evaluation.md) 检查；离线接线测试不代替质量评估。

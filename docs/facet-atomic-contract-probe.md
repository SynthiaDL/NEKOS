# 原子 must/must_not 演出契约

产物 `analysis/facet-atomic-contract-1789865485358274702/`；脚本 `examples/facet_atomic_contract_probe.py`。同一三样本、真实上一拍、3次新Codex线程Sol medium；无Gemini、返修、重试或生产改动。

本实验不再要求审查从自由文本need_stance/other_stance自行推导精确边界，而是手工加入performance_contract：两个must（以想单独相处本身为理由；邀请并保留嘉祥决定权）和两个must_not（不直接回应/斥责香草；不用帮忙、立功或回报作邀请理由）。审查输出紧凑互动证据及逐项contract_checks。

## 结果

- 原失败稿：一次正确判定own_desire未满足、ask_player满足、no_reply_vanilla违反、no_merit_excuse违反；requires_revision=true且不否决Director。耗时25.781秒。
- 真实返修稿：四项全部满足，催要准话未被误判。耗时21.547秒。
- 仅目的且无performance_contract的对照：contract_checks为空并通过，没有自行补入坦率、不回应香草等要求。耗时14.984秒。

相较自由文本态度的多轮漏检，原子正反条件在本固定例上同时实现失败稿查全、真实返修通过和无契约不扩权。该结果仍是单次每样本；契约由实验手写，不证明Director能自主生成正确、不矛盾且不过度限制的条件，也不证明跨角色泛化。

## 设计含义

若继续，优先验证Director从情境和人设自主产生少量原子条件，而不是立即把手写契约接入生产。候选应允许must/must_not为空；条件只描述这次抽中的关系处理选择，不重复目录目的、事实权限或具体动作装饰。还需验证：同一行为不会被重复写成正反两条、禁令不会把自然混合动机排除、未采用不强迫补演、审查输出成本是否可进一步压缩。

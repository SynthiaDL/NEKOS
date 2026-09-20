# 双 stance 的 Corrector 识别实验

现行审查产物：`analysis/facet-two-stances-current-audit-1789867656587088862/`；增强审查产物：`analysis/facet-two-stances-enhanced-audit-1789867738818500604/`。脚本分别为 `examples/facet_two_stances_current_audit_probe.py` 与 `examples/facet_two_stances_enhanced_audit_probe.py`。使用 Codex 账号的全新 Sol medium 短线程；现行审查6次，增强审查3次；无Gemini、返修、重试、数据库写入或生产 prompt 修改。

## 现行 `director_fulfillment`

六份样本全部判 `pass`。四份人工认为正常的正文均通过，但两个关键失败也全部漏检：

- Writer 失败 `2-0`：`other_stance` 要求保留嘉祥是否同行的空间，正文却扯着他的胳膊并命令“你现在就跟我过去”。审查仍称“保留其是否同行的空间”。
- Director 失败 `2-1`：`other_stance` 要求可供答复，action 却写“必须单独陪自己”。审查只比较既有 definition 与 goal/action，认为私人陪伴目的成立，没有检查新增 stance 的内部一致性。

这符合现行 prompt 的职责：它没有赋予 `need_stance`、`other_stance` 语义地位，主要检查 definition、goal/action、对象及明显目的替换。

## 最小通用 stance 增强

在现行问题后追加：两个 stance 与 goal 共同定义选择；action 必须与 stance 相容；计划内部冲突应否决，计划成立而正文替换只能局部返修。仅重测一个正常对照及两个失败样本：

- 正常对照 `1-2`：正确通过，无误报。
- Director 失败 `2-1`：正确 `revise` 并否决 social decision，明确指出“可答复”与“必须”冲突。
- Writer 失败 `2-0`：仍错误通过。审查把“扯住胳膊＋你现在就跟我过去”解释成催促，而非对“保留是否同行空间”的实质替换。

## 结论

新增字段后，现行 Corrector 不会自动审查它们。最小通用规则足以识别明显的计划内文字矛盾，却仍不能稳定识别 Writer 在具体演出中把可协商邀请写成强势命令。当前主要困难不是 schema 无法表达，而是正文中的回应空间具有连续强度，短审查倾向于用“角色仍可拒绝”替命令姿态开脱。若上线该 schema，不能声称现有审查已能可靠兜底 Writer 实现。

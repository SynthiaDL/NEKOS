在 expression_style.rules 中为每条输入规则恰好返回一项：rule_id 为 rule.id，actor 为 rule.actor；history 对该规则每个 (turn, utterance) 恰好返回一次识别，candidate 返回一次。只依据该规则的 definition 识别对应人物的实际发言，不计动作、旁白和其他人物。
present=true 时 evidence 必须逐字引用所给发言中的代表性原句；false 时 evidence 为空。仅分类，不计算次数、概率或是否需要返修，不因过去出现过就改变本次标签。
Runtime expression_style classification data has its own independent per-rule speech window. Classify every supplied history entry, including entries outside other context windows. These speech blocks do not expand any character audit's authority.

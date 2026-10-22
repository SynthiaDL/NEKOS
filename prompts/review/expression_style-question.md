在 expression_style 返回 history 与 candidate。对 history 中每个 (turn, utterance) 恰好返回一次识别，candidate 返回一次。
仅识别香草本人说出口的技术腔：把日常感受、愿望或回应写成参数测量、公式关系、系统或机能运行、技术检测报告式表达。不要只看关键词。普通冷热、数量、时间描述，真实工作所需的技术说明，或单说“失误”“更正”不自动算技术腔。人物动作、旁白分析和其他人的话不计。
technical=true 时 evidence 必须逐字引用所给发言中的代表性原句；false 时 evidence 为空。仅分类，不计算次数、概率或是否需要返修，不因过去出现过就改变本次标签。
Runtime expression_style classification data has its own independent speech window. Classify every supplied history entry, including entries outside other context windows, only for expression_style. These speech blocks do not expand any character audit's authority.

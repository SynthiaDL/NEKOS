# JSON 输出与状态记录审查

初次审查只检查 schema；随后按“清理123”落实下列三项输出精简。自然表现统计仍使用已有 performed_directions；没有新增模型调用。

## 已落实的三项清理

- 后置 Director 的 provider 输出仅保留 contingencies；Runtime 补 version=2 与旧 social 默认值。持久化 DirectorPlan 不改，旧记录仍可解码。
- 人物方向正分项仅输出 id/rating/goal/need_stance/other_stance/action；零分项仅输出 id/rating/reason。Wire 分支限定对应评分，转换时再次校验，内部 FacetCandidate 增加两个默认空字段，旧记录继续解码。
- audit 按 lane 精简：仅 continuity_reality 返回 elapsed_minutes，仅 director_fulfillment 返回 performed_directions，drift 不输出 director_rejections。内部补 null/空数组，终验字段不删。

验证范围为本地 schema/默认值测试、Codex 离线协议测试及运行时回归；不调用 OpenAI API，不进行付费重放。结构验证不代表模型语义质量已改善。下表保留初次审查结论，其余建议尚未实施。

## 实际模型输出

| 协议 | 观察 | 建议 |
| --- | --- | --- |
| 前置 FacetPlan | status、focus_character、focus_reason、locked_facts、directions；每项 id/rating/goal/need_stance/other_stance/action/reason | 正分 reason 常复述 goal/action，优先考虑仅零分保留说明；需独立 A/B |
| goal、两个 stance 与 action | goal 表达目的，stance 保护面对自身驱动及他人的方式，action 提供可替换实现；旧记录缺 stance 时按空值兼容 | 不再保留重复的 approach 层 |
| focus_character 与方向 ID 前缀 | 可以推导，但明确焦点用于完整目录校验、无机会状态和调试 | 低优先级，保留更清楚 |
| locked_facts | 与历史重复，且模型摘要不是事实权威 | 它为短审查提供必要局部条件；不能无替代删除，需防止错误摘要 |
| 后置 DirectorPlan.social | 生产已经强制 no_opportunity/observed_beat=null/candidates=[]，但旧 SocialProposal 及 SocialBeat schema 仍送给模型 | 最大的结构性冗余，建议引入 contingency-only wire schema，内部补默认 social，旧记录解码保持不变 |
| DirectorPlan.version | 当前固定版本，运行时知道版本 | 可在新的 wire schema 移到 runtime 补值，不必模型生成 |
| ContingencyNode.result | 同时容纳 weighted choice 与 permutation；一种机制下另一组字段为空。outcome/no_roll 也与空节点数组重叠 | 可用机制分支或专用 wire struct 精简；保留依赖校验与兼容解码 |
| policy_basis / reason / surface_fact | 支持依据、抽签理由和待决问题存在部分复述 | 可合并依据与理由；不能删掉识别“真实未定问题”所需信息 |
| 各 audit | 六项普通审查的 performed_directions 恒空；大多数 elapsed_minutes=null；drift 的 director_rejections 恒空 | 可按 lane 使用精简 wire schema，内部补默认值；当前只是少量空字段，不必优先于 Director schema |
| 两种 Corrector backend | OpenAI 用 outcome/content，Codex 用 requires_revision/review；转换成相同内部结果 | 是两套后端命名，不是同一次调用输出两份；统一主要改善维护性 |
| Writer | options_enabled=false 时用无 options 的 WriterResult，仅时间和正文 | 已做精简，不应把内部 TurnDraft 的 options 误认为模型每次都需生成 |
| Verification | passed/outcome、review、elapsed_minutes、performed_directions | 分别承担决策、修复理由、时钟与最终观察；没有明显可无损删除的字段 |

## 不属于模型输出的重复

FacetMetadata 的完整 plan、selected、definition、weights、raw_roll、total_weight、misses_after 是运行时生成的审计记录。它们有存储重复，但不是 Gemini 要生成的重复 JSON，也不能直接算为输出 token 浪费。Writer 只收到选中包，不会看到整个候选集合与权重。

目录定义属于输入，不是模型输出。自然表现扩展后，仅短审查与终验收到正文提及人物以及焦点人物的全部方向；Writer 和其它专项不收到该观察目录。字符串提及只用于保守预筛选，是否本人在场、当前实际表现仍由审查判断，不能把提名当表演。

## 本次状态修复

- 保留每轮一个焦点／一次方向抽签。
- 任意被观察到的合法目录方向清零，包括非焦点方向及规划时为0的方向。
- 仅焦点内非零且未表现项累计；其余未表现项保持原值。
- 无机会回合仍可观察、清零，不制造虚假 Director 决定。
- 最终 performed_directions 随正文写入 turn_facet_observations；与提交事务一起成功或回滚。原记录不重写，旧数据库启动时增表。
- 加载时沿祖先链应用旧 misses_after，再应用当轮自然观察清零。fork 不读取旁支后续；已有全焦点观察记录仍可读。
- 终验以修订稿重建目录并更新最终观察；不加额外串行调用。
- 不确定的表现不登记；单纯相似动作、他人提名和过去回忆不清零。该语义判断仍可能有模型误差，离线测试不能证明识别质量。

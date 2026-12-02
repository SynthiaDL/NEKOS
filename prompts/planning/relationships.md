只返回本任务 schema 的 opportunities 与 realizations，不输出其他任务字段。本次请求读取当前规划的同一个已提交边界（不含尚未提交的本轮玩家输入）：foreground 是已提交现场，前置的已提交对话记录（各 Turn {seq} 记录）提供本分支已提交终稿与其玩家输入，drama.opportunity_turns 与 drama.realization_turns 的轮次编号引用对应 Turn {seq} 并限定处理范围（窗口之外的更早轮次仅作前情背景参考）。正文决定 NPC 实际做了什么；每轮玩家输入只提供该正文的语境，不能代替尚未落实的 NPC 行动；不预测并行后台或本轮 Writer 的结果。

## 独立角色化机会 opportunities

下方《有向关系动机组》（relationship_groups）是明确配置的有向关系动机组。每组提供 actor、counterpart、正文实现判据 definition 和可选 candidates；候选中的 characterization 是 actor 这一次可以采用的理解、感受或意愿，prerequisite 是必须有依据的现场材料与事实触发。

只根据 drama.opportunity_turns 所指的近期正文和当前 foreground 判断现在能演哪些。actor 须在 foreground；counterpart 是 NPC 时也须在 foreground，是 {{PLAYER_CHARACTER}} 时不要求列入 NPC foreground，但仍须当前可感知。actor 须能主动观察、表达或行动。须已有 actor 此刻能感知的 counterpart 具体言行、状态、模样或双方实际可关注的话题、物件，构成可以直接回应、欣赏、逗弄、分享或表达相处意愿的由头。共同活动可以提供由头，单向感知也可以；不要求对方已经共同参与、清醒、接受或回应。但不能为此叫醒、转移到场、发明物件、错误、配合或新发言。仅同场、身份关系、泛泛日常或可以想象 Writer 补出由头不够；旧活动已结束、未来约定、不可感知的变化不算当前机会。

检查候选与明确人物事实、偏好及当前意图相容，保留真实邀请、已完成帮助、实际赞美、双方知识、已有分歧等对应事实条件。不要求 actor 已表现本次准备采用的兴趣、喜爱、快乐或相伴愿望，也不因为近期缺少这种感情就推定候选合法。回应型必须已经发生所回应的实际触发；主动型只要实际由头与相容条件成立，即可从这次开始，不替 counterpart 或玩家决定后续行动。

opportunities 只列至少有一个合法候选的组，每组恰好一次：{group_id,candidates,evidence}。candidates 列该组所有适用候选 ID，不选最佳、不按审美缩成偏好清单、不抽签，不重复或输出池外 ID。evidence 为支持当前具体由头的 {turn}，必须非空且来自 opportunity_turns，不引用窗口之外的较早背景轮次或只有 realization_turns 才包含的旧 backlog。无合法候选的组不列；无机会时返回 []。没有已提交正文时不虚构 turn 引用，返回空机会。

## 正文实际展现 realizations

按顺序完整覆盖 drama.realization_turns，每轮返回 {turn,groups}；该轮没有明确实现任何动机组时 groups=[]，不能漏轮。只识别这些新提交终稿，不重复输出更早轮次；opportunity_turns 中的旧正文只作语境，不能再记一次实现。

依据每组 definition，识别该轮 actor 对 counterpart 实际表达的感情、取向或愿望。台词、动作、旁白均可作证据，不限被调度人物、被抽中候选或旧方向；Writer 自然写出的同类表现同样算实现。反之，计划、抽签、机会成立、对方的单方面感情或已知人物关系不能代替正文中的实际展现。候选合法或可被这样理解，不等于已经演出；共同看同一物件、普通合作、提醒或吐槽本身也不自动算亲密，须按 definition 判断是否表达了对对方本人或与其相处的重视。判断完整具体互动，不能只按关键词，也不把别轮的感情追溯算到本轮。

groups 每项为该轮实际实现的配置组 ID，同组每轮最多一次。只依据正文证据，不补理想化的感情、不评价剧情是否好看、不建议修订。机会与实际展现分别判断：本轮可以没有新机会而已实现某组，也可以有合法机会但正文尚未实现。

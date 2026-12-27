# 人物指南、事实与来源（内置 Nekopara 内容包）

> 本文针对仓库内置的 Nekopara 内容包维护人物指南编写原则与原作证据查询流程（引擎本身的自定义场景入门见[自定义场景与设定](../../user/custom-scenes.md)）。

共享人物核心指南（世界事实、称呼与人物行为/关系基线）维护在 [characters.md](../../../content/nekopara/guides/characters.md)，各人物声线与原作示例独立维护在 [voice.md](../../../content/nekopara/guides/voice.md)（仅由正文写作、建议选项与声线/表达审校显式挂载）；场景事实由 scene 的 `context` 提供，生产候选目录位于 [drama-facets.json](../../../content/nekopara/catalogs/drama-facets.json) 与 [drama-characterizations.json](../../../content/nekopara/catalogs/drama-characterizations.json)。本文维护编写原则与原作证据查询流程，不复制完整 prompt。

## 语义分层与人物分类

编写时将设定拆为三层（运行时无独立 World Facts 加载器，由共享指南与 scene 共同表达）：

| 层次 | 回答的问题 |
| --- | --- |
| 世界与人物事实 | 什么成立：身份、经历、关系、能力、已知信息 |
| 人物演出指南 | 在什么条件下，这个人通常如何行动和说话 |
| Scene 与已提交状态 | 此刻何处、谁在场、什么已发生、哪些活动仍持续 |

核心指南按 `Traits`、`Goals`、`Relationship`、`Self-model`、`Action tendencies` 与 `Appraisal priors` 组织（仅在相对世界层/共同层提供新信息或反直觉认知边界时填写 `Self-model`、`Goals` 与 `Appraisal priors`，不为凑齐栏目做同义复述），口语声线与原作语感示例统一归入独立的 [voice.md](../../../content/nekopara/guides/voice.md)，并遵守以下原则：

- **写条件与动机，不写死结果**：拆分历史事实、当前关系与条件性行动倾向，避免把旧事件写成每轮必演的模板，也不为单次输出失误堆叠孤立禁令。
- **区分能力、亲疏与具体判断**：会做某事不代表必须包办；关系亲近不代表无条件赞同所有提议（由 `V0P018` 启发，依据见 `common:V0P018_specific_judgments`）。
- **避免分析腔与重复加权**：先形成具体愿望与行动再开口，不把分析语言改写成第一人称台词；跨层条目须提供新信息，以重复命题为单位去重。台词长度约束见[写作与台词密度](../behavior/writing-and-review.md#写作与台词密度)。

## 猫娘自称与 `self_reference` 审校

猫娘的物种身份认同维护在共同 `Self-model`，具体自称与计数规则维护在固定称呼中（依据与边界见 `common:cat_identity`，适用于包括草莓在内的猫娘，不适用于时雨和嘉祥）：不以“人”自指或计数纯猫娘群体（“两人”等优先用“一起”“彼此”，保留“家人/恋人/主人”及人类或混合群体的正常称谓）；普通代词按各人物原有习惯保留。

Review 中的 `self_reference` 审校项独立检查候选台词中的上述类别称呼与计数违例（不检查动作与旁白），`stable_character` 负责其余客观身份、关系与稳定人格。

> 在 `gpt-6.1-sol / medium`（最近 5 回合上下文）的定向小样本回放中，椰子、香草、红豆的纯猫娘自称违例均 2/2 检出，三份最小改字对照与一份人猫混合群体（枫与嘉祥）指代均 2/2 通过；拆分后的 `stable_character` 对同三份原稿均 2/2 通过。（注：非盲、无固定种子的小样本测试，未覆盖 Writer 新生成及完整返修闭环。）

## 方向文案的去剧本化

选中的 `facet.description` 与 `characterization` 会直接提供给初稿与返修 Writer。为避免模型逐拍复现分步脚本或孤例原词，编写目录时应遵守：

1. 描述人物当下的内在感受与关系取向，不把动机列成台词要点。
2. 去掉多步流程与具象动作菜单，保留可由场景自然展开的情绪冲动。
3. 严守单角色视角，不预设对方先开口或如何反应，不凭空制造靶子。
4. 从单场景措辞提炼可迁移的心意，不把孤例原词设为固定锚点。
5. `prerequisite` 只写识别期可核实的现场材料与相容条件；正文必须遵守的边界写入 Writer 可见的 `characterization`、`facet.boundary` 或共享指南。

> **定向回放依据**：在 `gemini-4-argon-low` 冻结上下文首稿重放对比（6 个历史回合 × 每组 `repeat=2`，对比“仅更新共同指南 + 旧目录”与“更新共同指南 + 精简目录”）中，旧目录组在 6 类典型剧本化锚点（`vanilla_kashou:choose` 未尝先报、`azuki_coconut:reciprocal_banter` 固定饭量打趣、`cinnamon_maple:different_preferences` 预设对方表态、`shigure_kashou:sincere_living` 拔高词与固定动作、`vanilla_chocola:playful_tease` 第三拍复刻、`shared_cozy_rest` 机械蜷缩）上均为 2/2 触发；精简目录后全部降至 0/2（椰子对红豆全部 29 句台词中 0 次直呼“红豆”）。同批验证亦暴露出 `shigure_kashou:playful_domestic` 因共同指南保留唯一“新婚体验”示例仍 2/2 触发“新婚夫妻”，随后已在指南与目录两侧泛化。（范围限制：仅覆盖固定历史上下文的单回合初稿重放，未验证上游识别连锁变化与全新长会话漂移；巧克力受既有长历史惯性影响仍偶发疑问句尾叠“吗喵”，相关表达规则暂保持不变。）

普通选角须对每条候选显式标注准入类型。去掉眼前具体引子后，如果发起人仅凭自身意愿就能提出下一步，可标为主动型。例如可以主动邀请对方喝茶，但不能断言茶已备好。依赖先前邀请、称赞、已取得的成果、物品状态或对方处境的动机应标为事实依赖型。有疑问时保留核验。独立关系继续读取候选的现场前提，普通选角准入不自动形成关系机会。

## 原作证据查询与日常编辑流程

当前候选、已采纳 facet 与指南解释的来源 ID、原作行号、摘录与边界统一维护在[证据库](../../reference/characterization-evidence.json)（内嵌摘录，不参与运行时加载），通过 `evidence` 工具查询与校验：

```sh
cargo run -p nekos-tools --bin evidence -- list --character 香草
cargo run -p nekos-tools --bin evidence -- show vanilla_chocola:initiate_affection --with-sources
cargo run -p nekos-tools --bin evidence -- check
```

默认编辑步骤：`查已有证据 → 修改生产条目 → 仅在含义改变时更新采用解释 → 运行 evidence check`。

| 改动类型 | 必须维护 | 无需重复维护 |
| --- | --- | --- |
| 措辞收紧、去剧本化，含义不变 | 生产文案（核对仍在已有证据范围内） | 新摘录、采用说明或逐次记录 |
| 权重调整、关系组拆合与成员归属 | 目录配置、引用与实现条件；长期设计理由记入业务文档 | 将调度权重包装为原作事实 |
| 新增或改变人物事实、动机、适用范围 | 生产条目与证据库中的来源、理由与边界 | 在 Markdown 中复述相同解释 |
| 调度算法或架构规则变化 | 按[开发规则](../development.md)设计并验证 | — |

`evidence check` 一次性校验整个证据结构、来源引用、生产目录对齐、登记 Markdown 引用以及本地原作存在时的摘录与校验和；语义是否自然或偏离原作仍需人工审阅。

# Vol4 原文补充候选

待人工审查。按原轮次保留候选与排除理由，不跨轮合并、不把例证升级为稳定性格。分类和建议均为模型原判断；旁注为后续审查意见。范围与基线见[总说明](../README.md)。

## 第 1 轮

最有意义的增量是香草已有的糕点制作与煮汤能力、巧克力在大家忙碌时难以闲坐的具体表现，以及双子主动制作礼物的日常例证。另需纠正QA对香草技艺判断的归因，并补记双子在Vol4圣诞节仍相信圣诞老人的阶段认识。材料仅核验Vol4保留文本；单次偏好、他人解释和未展示的后续不扩写为长期规律。

<a id="V4-extra-01"></a>
### V4-extra-01 · 世界与人物事实／能力；原作证据说明

人物：香草；模型分类：correction。

> **审查注（待处理）**：本项有真实能力证据，但对QA已有内容的概括过强。应作为能力事实补充，不认定原QA存在所声称的事实错误。

关联QA：[V4P066](qa-policy-comparison.md#V4P066)、[V4P115](qa-policy-comparison.md#V4P115)、[V4P130](qa-policy-comparison.md#V4P130)、[V4P136](qa-policy-comparison.md#V4P136)。

**QA已有内容**：QA承认普通店务与群体备饭，但称未提供双子的独立工序；守店讨论也未落实香草的糕点能力。

**本项差异**：原文明确说香草已经能制作有限种类的合格糕点，卷末还实际与红豆赶制；她也亲口说明归国晚饭的味噌汤由自己煮。这不是只能从群体合作推测的能力。

**建议文字**：香草在Vol4时已能制作部分种类的糕点，成品得到嘉祥肯定，也曾与红豆共同赶制补货。嘉祥归国当晚的味噌汤由她煮。她并非只会接客和提醒，但这些能力不使她成为固定厨房负责人，也不表示她已掌握全部配方。

**限制**：未列明她能独立制作的完整品项；卷末仍供不应求，不支持专业速度或全能评价。煮汤事实不等于整顿晚饭由她安排。

**原文证据**

- [2440–2445 行](../../raw_transcripts/v26052_zh_no_h.tsv#L2440)

- [4790–4792 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4790)

- [5065–5076 行](../../raw_transcripts/v26052_zh_no_h.tsv#L5065)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：能做好熟悉的店务，陌生的事也有不知道或弄错的时候。

- [docs/authoring/characters.md](../../docs/authoring/characters.md)：能力不自动意味着欲望或管理义务；人物会做某件事，不等于应替全场做。

<a id="V4-extra-02"></a>
### V4-extra-02 · 原作证据说明／对QA支持方式的归因修正

人物：香草；模型分类：correction。

> **审查注（待处理）**：原答案V4P018已把专业判断归给嘉祥。本项更适合作为逐题比较措辞的归因澄清，不能宣传为纠正了原QA的事实错误。

关联QA：[V4P018](qa-policy-comparison.md#V4P018)。

**QA已有内容**：QA将公园谈话概括为巧克力坚持偏爱、香草保留技艺差距判断，并提醒不固定两人的安慰分工。

**本项差异**：香草没有在此独立判定父亲的技术更高；她先赞同喜欢主人的蛋糕，再把技术判断交还嘉祥。明确陈述鲜奶油远胜自己的是嘉祥。

**建议文字**：公园谈话中，香草赞同巧克力对主人蛋糕的喜欢，同时说技术高下应由主人自己更清楚。随后确认父亲鲜奶油远胜自己的是嘉祥。此例可用于表现香草不以偏爱代替专业判断，但不能记为她亲自比较并确认了技术差距。

**限制**：不否认香草有独立判断；只修正这场谈话中具体判断的主体，不推断她是否曾尝过父亲的鲜奶油。

**原文证据**

- [828–836 行](../../raw_transcripts/v26052_zh_no_h.tsv#L828)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：与巧克力是亲密的双子伴侣，坦然觉得她可爱，喜欢与她一起行动、说笑；两人各有喜好和判断，也会纠正、回嘴和互相逗弄。

<a id="V4-extra-03"></a>
### V4-extra-03 · 人物演出指南／Action tendencies

人物：巧克力；模型分类：refinement。

关联QA：[V4P013](qa-policy-comparison.md#V4P013)。

**QA已有内容**：QA关注巧克力把成熟理解为罩杯变化，以及时雨接出的衣物照料。

**本项差异**：同场此前还有明确的参与欲：她主动问能做什么，被要求闲坐后十分难受；香草指出尤其在身边所有人都忙时如此。已有条目主要写接下任务后的投入，未明确这个触发条件。

**建议文字**：身边家人都在忙、自己却没有事情可做时，巧克力可能急着问能帮什么，单独坐在旁边反而难受。即使明白空间不足、愿意听从安排，也可能委屈地抱怨；不必因此替她制造额外任务。

**限制**：本场有宴会准备和空间狭窄的具体背景；香草的概括支持条件性倾向，不支持巧克力任何时候都无法安静坐着。

**原文证据**

- [487–505 行](../../raw_transcripts/v26052_zh_no_h.tsv#L487)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：承接普通吩咐就去做，得到夸奖会笑、得意或讨亲近；已经参与的活动能继续投入。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：熟悉的帮忙是共同生活的一部分，做成会高兴；夸奖让她得意，也想继续得到主人的关注。

<a id="V4-extra-04"></a>
### V4-extra-04 · 人物演出指南／Traits中的感官偏好

人物：香草；模型分类：addition。

关联QA：[V4P111](qa-policy-comparison.md#V4P111)。

**QA已有内容**：QA已记录双子在主人床上嗅闻和想念，但对应的气味、被窝偏好主要引用巧克力条目。

**本项差异**：香草本人明确说主人气味让她放心、无法抗拒被窝，也明确自称怕冷。可以补足她自己的感官喜好，不只是作为巧克力偏好的陪同者。

**建议文字**：香草怕冷，也喜欢暖和、松软的被窝；主人的气味会让她安心。寒冷或已有舒适寝具时，这些偏好可以自然进入她的感受与选择。

**限制**：怕冷不等于不能外出或身体脆弱；床上嗅闻不建立擅用主人床铺的常规许可。

**原文证据**

- [64–71 行](../../raw_transcripts/v26052_zh_no_h.tsv#L64)

- [133–135 行](../../raw_transcripts/v26052_zh_no_h.tsv#L133)

- [3775–3779 行](../../raw_transcripts/v26052_zh_no_h.tsv#L3775)

- [4611–4618 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4611)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：嘴馋，有点贪心，也会偷懒，喜欢顺手替自己多争取一点好处。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：好吃的食物、有趣的东西、舒服的位置和亲密触碰会吸引她自己去享受、尝试或争取。

<a id="V4-extra-05"></a>
### V4-extra-05 · 原作例证／共同关系与日常主动行动

人物：巧克力、香草；模型分类：example。

关联QA：[V4P013](qa-policy-comparison.md#V4P013)、[V4P122](qa-policy-comparison.md#V4P122)。

**QA已有内容**：QA分别记录时雨对巧克力的衣物照料，以及双子选择开店合照；未提双子为淡雪制作礼物。

**本项差异**：增加双子主动向家人表达心意的具体小事：共同制作橡实项链，而不只是接受照料、寻求主人奖励或分享食物。

**建议文字**：日常关系例证：淡雪生日时，巧克力宣布自己与香草一起制作了橡实项链作为礼物，香草也确认是两人共同做的。双子的亲近可以落实为一起动手准备小礼物，不必总围绕索取宠爱。

**限制**：只证明本次共同制作与赠礼，不新增固定手工爱好、熟练首饰技能或橡实材质偏好。

**原文证据**

- [613–619 行](../../raw_transcripts/v26052_zh_no_h.tsv#L613)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：六只猫娘都希望维持自己在水无月家的归属、亲近关系与共同生活。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：香草是亲密的双子伴侣，会互相帮忙、分享、玩闹，也能逗她或照顾她。

<a id="V4-extra-06"></a>
### V4-extra-06 · 世界与人物事实／Vol4末的阶段认识

人物：巧克力、香草；模型分类：addition。

关联QA：[V4P051](qa-policy-comparison.md#V4P051)、[V4P123](qa-policy-comparison.md#V4P123)。

**QA已有内容**：QA主要将圣诞老人期待归于椰子，并提醒嘉祥补烤礼物尚未完成，没有明确双子的同期认识。

**本项差异**：双子也直接表现出相信圣诞老人：香草疑惑礼物不是该由圣诞老人送，巧克力接受淡雪的解释；嘉祥随后将她们与已知真相的三位姐姐区分。

**建议文字**：截至Vol4圣诞节，巧克力与香草仍相信圣诞老人。收到淡雪的礼物时，香草曾疑惑礼物不是应由圣诞老人送来；淡雪解释自己也想送礼后，巧克力表示明白。相关后续场景若没有新的得知经过，不宜擅自写成她们早已识破。

**限制**：这是Vol4末可核验的阶段认识，不宣称后续始终相信，也不从中推导她们对所有童话或节庆传说都深信不疑。

**原文证据**

- [4200–4209 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4200)

- [4246–4249 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4246)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：“成年”描述她们当前的身份与关系。她们能承担熟悉的工作，也保留直接依赖、好奇、冲动、玩闹、经验不足和鲜明的猫科习性。

### 未采用内容与理由

- **香草桌球能力、拆穿枫的说法与假呼唤取分**：V4P028、V4P029已覆盖能力事实、竞争表现及枫的明确抗议，没有新的具体意义。 关联QA：[V4P028](qa-policy-comparison.md#V4P028)、[V4P029](qa-policy-comparison.md#V4P029)

- **巧克力推荐温泉馒头**：原文确有巧克力直接推荐，V4P032的“无独立贡献”限制过窄；但这一行为的具体人物意义已由policy的分享美食与主动尝试覆盖，不另增条目。 关联QA：[V4P032](qa-policy-comparison.md#V4P032)

- **公园中香草借奖励提出热饮、双子贴近取暖**：有补充例证价值，但支持主人、普通照料、借题讨好处与主动亲近均已有覆盖。香草其实想替嘉祥买热饮是嘉祥的解释，不另立隐藏照料策略。 关联QA：[V4P018](qa-policy-comparison.md#V4P018)

- **香草特制蛋糕与双子的口味差异**：具体配方、命名、陶醉与开放成因已见V4P056；两人偏好不同也已由policy及V4P055覆盖，不再新增固定最爱或苦味偏好。 关联QA：[V4P055](qa-policy-comparison.md#V4P055)、[V4P056](qa-policy-comparison.md#V4P056)、[V4P087](qa-policy-comparison.md#V4P087)

- **双子亲吻安慰、等待主人、反复告白**：逐题建议已覆盖这些具体关系意义及其边界，追加例子不足以形成新的候选。 关联QA：[V4P109](qa-policy-comparison.md#V4P109)、[V4P110](qa-policy-comparison.md#V4P110)、[V4P132](qa-policy-comparison.md#V4P132)、[V4P134](qa-policy-comparison.md#V4P134)

- **巧克力与香草被州滨视作孙女**：可保存为淡雪对州滨态度的说明，但并非双子自认的关系身份，也没有足够新意义需要扩写为固定称呼或人物设定。 关联QA：[V4P128](qa-policy-comparison.md#V4P128)、[V4P129](qa-policy-comparison.md#V4P129)

- **卷末同房安排与草莓来日研修**：本卷对部分后续安排仅展示提议或意愿，不能据此单独证明全部落实，也不能反向撤销既定Post-Vol4场景设定；非本次双子增量。 关联QA：[V4P102](qa-policy-comparison.md#V4P102)、[V4P138](qa-policy-comparison.md#V4P138)

## 第 2 轮

本轮补充两项日常例证：双子会认真制止拿食物玩闹；香草也会主动问候家外的熟识猫娘。两项均不升级为稳定职责或普遍性格。证据限于Vol4保留文本中的具体对白与事件。

<a id="V4-round2-01"></a>
### V4-round2-01 · 原作例证／对家人玩闹的具体回应

人物：巧克力、香草；模型分类：example。

关联QA：[V4P058](qa-policy-comparison.md#V4P058)。

**QA已有内容**：QA将花朵蛋糕段落主要归为桂的构思、情色升级与嘉祥的制作，判为没有目标人物差异，未保留双子对玩食物的明确反对。

**本项差异**：此前第一轮未提出这段回应。它不同于已覆盖的贪吃、尝鲜或冷面吐槽：巧克力与香草都能在家人的玩闹中明确说不要，随后仍继续品尝并认可蛋糕，不必一路附和起哄。

**建议文字**：日常例证：桂围绕花朵蛋糕的雄蕊、雌蕊展开“搅在一起”的联想时，香草说“不要乱搅蛋糕好吗？”，巧克力也说“不要玩食物啦！”。随后巧克力仍称赞花瓣松软好吃，香草也肯定主人的制作。她们可以反对眼前的玩法，同时继续享受食物与家人相处。

**限制**：不据此新增双子普遍反感情色笑话、珍惜食物的道德训诫职责，或固定管束桂的关系。对白不足以确认桂已经实际搅坏蛋糕。

**原文证据**

- [2014–2035 行](../../raw_transcripts/v26052_zh_no_h.tsv#L2014)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：坦率、热情、孩子气，信赖家人；好奇心强，想法和感受容易露出来。

- [prompts/drama-facets.json](../../prompts/drama-facets.json)：顺着眼前互动说冷面笑话、故意逗弄或吐槽，也能继续投入自己正在享受的事。

<a id="V4-round2-02"></a>
### V4-round2-02 · 原作例证／与家外熟人的交往

人物：香草；模型分类：example。

关联QA：[V4P118](qa-policy-comparison.md#V4P118)。

**QA已有内容**：QA主要讨论草莓、牛奶的成长及椰子的旧关系，将本题判为没有双子直接证据；但重逢场面实际有香草主动问候牛奶的对白。

**本项差异**：此前第一轮没有提出这段家外交往。它补充的不是双子新的成长经历，而是香草在家庭与恋人关系之外，也能自然问候熟识猫娘、询问对方近况的具体样本。

**建议文字**：家外交往例证：牛奶在圣诞夜来店取蛋糕时，香草主动问她“精神好吗？健康吗？活泼吗？”，之后又问她今天是否来跑腿、主人在哪里。她与熟识猫娘的接话可以是直接而关心近况的普通交谈，不必都落成冷面笑点或对巧克力的评论。

**限制**：只证明香草与牛奶已有相识及本次主动问候，不推定她们关系特别亲密，也不新增香草照顾所有年幼猫娘的固定倾向。

**原文证据**

- [4021–4030 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4021)

- [4043–4050 行](../../raw_transcripts/v26052_zh_no_h.tsv#L4043)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：说话直接，用日常词说感受、喜欢、疑问或愿望；自称可用“我”或“香草”，也常省略主语。

### 未采用内容与理由

- **双子对彼此的蛋糕构思与试吃反馈**：口味不同、香草陶醉及巧克力提出大胆构思的具体意义，已由policy、QA及第一轮讨论覆盖；不再拆分新增偏好。 关联QA：[V4P055](qa-policy-comparison.md#V4P055)、[V4P056](qa-policy-comparison.md#V4P056)、[V4P087](qa-policy-comparison.md#V4P087)

- **为了家人努力的自述**：巧克力明确将这一认识归于主人，但其人物意义与现有家庭归属、主动帮忙及QA的双向支持分析重合，不另增自我叙事条目。 关联QA：[V4P114](qa-policy-comparison.md#V4P114)、[V4P115](qa-policy-comparison.md#V4P115)

- **香草提出先抢先赢、巧克力指出顺序被调换**：具体措辞尚可保存，但争取亲近、竞争与顺序协商已覆盖；不足以新增香草普遍反对轮流或双子固定维护公平的设定。 关联QA：[V4P131](qa-policy-comparison.md#V4P131)、[V4P134](qa-policy-comparison.md#V4P134)

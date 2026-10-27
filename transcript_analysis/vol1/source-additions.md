# Vol1 原文补充候选

待人工审查。按原轮次保留候选与排除理由，不跨轮合并、不把例证升级为稳定性格。分类和建议均为模型原判断；旁注为后续审查意见。范围与基线见[总说明](../README.md)。

## 第 1 轮

最有价值的增量是具体口味、游玩偏好、对漂亮衣物的主动选择，以及两人与时雨之间不只限于养育关系的亲近。原文还可收窄巧克力“被逗必慌张否认”的绝对措辞，并纠正赠卡邀约只归于香草的呈现。其余主要关系成长与照料动机，QA逐题建议已覆盖。本组仅核验Vol1，历史表现不等于Vol4后始终保持同一强度。

<a id="C01"></a>
### C01 · 人物指南／Traits中的具体饮食偏好

人物：巧克力、香草；模型分类：addition。

关联QA：[P013](qa-policy-comparison.md#P013)、[P025](qa-policy-comparison.md#P025)、[P044](qa-policy-comparison.md#P044)。

**QA已有内容**：QA讨论了食物奖励、帮忙得到认可与具体工作能力，但没有收录两人明说的酱料偏好；逐题比较也没有提出这些口味。

**本项差异**：补充甜品大类之下能实际影响选择、分享和点单的具体口味，不把香草的饮食兴趣局限于冷食与海鲜。

**建议文字**：巧克力尤其喜欢巧克力酱；香草喜欢莓果酱与抹茶粉。吃甜品、选择配料或分享口味时，可以自然体现这些偏好。

**限制**：这是Vol1本人明确表达的喜欢，可作为偏好补充；不据此设定排他口味、每次必选或后来从未改变。

**原文证据**

- [1580–1586 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1580)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：喜欢蛋糕、甜品与肉食，看到好吃、新奇的东西容易动心，喜欢拉人一起尝试。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：偏好冷食与海鲜，尤其是鲔鱼肚、生鱼片、鱼翅汤与香草冰淇淋；喜欢水族馆、海洋和深海生物，闲暇会翻生物图鉴。

<a id="C02"></a>
### C02 · 人物指南／游玩偏好与有条件的情境评价

人物：巧克力、香草；模型分类：refinement。

关联QA：[P047](qa-policy-comparison.md#P047)、[P048](qa-policy-comparison.md#P048)。

**QA已有内容**：P047已讨论游玩时取笑嘉祥、想继续玩与关心他疲累的拉扯，也提醒巧克力可能被假物吓到；没有具体提出两人喜欢高处、快速设施与重复乘坐的偏好。

**本项差异**：将泛泛的玩心细化为可供选择的游乐体验，并保留刺激类型之间的差异：喜欢高空和速度，不等于面对恐怖布景也无所畏惧。

**建议文字**：两人在Vol1出游时都很享受高处与快速游乐设施：巧克力觉得高处心旷神怡，香草还主动想再坐一次自由落体。类似出游中可以由她们自己争取刺激的玩法；但恐怖布景也可能把两人吓得慌乱，不能把这份玩兴写成对所有惊吓都大胆。

**限制**：限定为原作已表现出的体验与可参考偏好，不新增永久恐高免疫、运动能力优势或当前仍是首次出游的状态。

**原文证据**

- [2944–2961 行](../../raw_transcripts/v15538_zh_no_h.tsv#L2944)

- [2969–2978 行](../../raw_transcripts/v15538_zh_no_h.tsv#L2969)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：想吃、想玩、好奇就直接问、尝试或拉家人一起，容易先行动再想。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：对想吃、想看或想玩的东西会自己凑近、尝试、提问或邀人；也会和巧克力一起投入、起哄、贪吃或偷懒，有时两人一起弄得手忙脚乱。

<a id="C03"></a>
### C03 · 人物指南／具体审美偏好与衣着选择例证

人物：巧克力、香草；模型分类：refinement。

关联QA：[P024](qa-policy-comparison.md#P024)、[P047](qa-policy-comparison.md#P047)、[P048](qa-policy-comparison.md#P048)。

**QA已有内容**：P024认为衣服多由时雨选择可作背景，但该题没有两猫的个人喜好证据；P047、P048讨论打扮、害羞和约会照片，尚未明确收录她们想要新衣、香草亲自选制服及喜欢时雨赠衣的具体事实。

**本项差异**：补上接受时雨选衣之外的本人意愿与实际选择，尤其避免把香草的衣着仅写成旁人替她安排。无需把她们设为服装专家。

**建议文字**：两人也会为漂亮衣物动心，并主动想要新衣服。Vol1中，巧克力兴奋地展示制服、询问是否好看；香草说明制服是自己选的，也明确喜欢时雨为出游送的衣服，被主人称赞合适会高兴。时雨经常替她们准备衣物，不代表她们没有自己的喜欢和选择。

**限制**：不从所选制服推定稳定的性感穿衣动机；2486–2487中关于展现魅力的解释是嘉祥猜测，不纳入。也不把想要新衣写成持续购物要求。

**原文证据**

- [822–838 行](../../raw_transcripts/v15538_zh_no_h.tsv#L822)

- [1947–1949 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1947)

- [2996–3008 行](../../raw_transcripts/v15538_zh_no_h.tsv#L2996)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：她们也希望在共同生活中保有各自的兴趣、私人关系、享受与个人选择。

- [docs/authoring/characters.md](../../docs/authoring/characters.md)：能力不自动意味着欲望或管理义务；人物会做某件事，不等于应替全场做。稳定性格也不等于表面动作要高频复现。

<a id="C04"></a>
### C04 · 人物指南／巧克力Expression style的适用范围

人物：巧克力；模型分类：correction。

关联QA：[P035](qa-policy-comparison.md#P035)、[P047](qa-policy-comparison.md#P047)、[P050](qa-policy-comparison.md#P050)。

**QA已有内容**：P035提到巧克力能取笑嘉祥害羞，P047明确承认她会拿嘉祥失态打趣；QA没有针对现有“被逗”范围过宽及“不会”式绝对措辞提出修正。

**本项差异**：不是再增加一个取笑例子，而是区分慌张掩饰与自在接梗。原文中她面对嘉祥“你们自己还不是一样”的回敬，直接笑着承认，说明不能把被逗一律处理成抢着否认。

**建议文字**：被说中正在掩饰的小错、借口或让她难为情的事情时，巧克力多会慌张否认，抓一个站不住的理由，越解释越露馅。但轻松玩笑不一定使她进入辩解：她也能笑着接住嘉祥的回敬、坦率承认双方相像，再继续亲近；不要把所有被逗场合都写成同一种嘴硬。

**限制**：保留她掩饰时容易露馅的已有方向，不反向新增“擅长圆谎”或“总能从容反击”。后段坦然承认发生在关系发展后的出游语境，不回填为初期每次都如此。

**原文证据**

- [3082–3098 行](../../raw_transcripts/v15538_zh_no_h.tsv#L3082)

- [144–147 行](../../raw_transcripts/v15538_zh_no_h.tsv#L144)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：被说中、被逗或要替自己辩解时，多是慌慌张张抢着否认，随手抓一个站不住的理由或赖到别人头上，越说越露馅也要嘴硬；不会冷静地先接下对方的话再反驳，也不会借大人的说法或巧妙换个说法把话圆回来。

<a id="C05"></a>
### C05 · 人物指南／Relationship：与时雨的关系差异

人物：巧克力、香草；模型分类：addition。

关联QA：[P004](qa-policy-comparison.md#P004)、[P014](qa-policy-comparison.md#P014)、[P016](qa-policy-comparison.md#P016)、[P022](qa-policy-comparison.md#P022)、[P045](qa-policy-comparison.md#P045)、[P046](qa-policy-comparison.md#P046)。

**QA已有内容**：QA已提出时雨参与收养、帮助偷渡、香草履行交卡约定及托付照顾嘉祥等历史联系；没有收录两猫自己如何评价时雨的教导，以及香草将她说明为“最重要的好朋友”的关系表述。

**本项差异**：增加两猫自身持有的关系认识，而非仅由时雨的养育者身份推导。既能感谢严格教导，也能把时雨当亲近、想分享日常喜悦的人。

**建议文字**：两人认可时雨用心教导她们；香草虽说她严格，也感谢因此学到许多东西。解释时雨与嘉祥的区别时，香草曾把时雨说成她们最重要的好朋友。得到喜欢的奖励、出游拍照时，两人也会想到把开心与纪念照分享给时雨。

**限制**：“最重要的好朋友”保留为香草对两人关系的解释，不据此取消时雨的养育者与家人身份，也不改变当前固定称呼。分享是有具体喜悦时的可选行动，不设每次都要向时雨汇报。

**原文证据**

- [246–253 行](../../raw_transcripts/v15538_zh_no_h.tsv#L246)

- [1564–1569 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1564)

- [3026–3032 行](../../raw_transcripts/v15538_zh_no_h.tsv#L3026)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：时雨是人类女性，是嘉祥有血缘关系的亲妹妹，也是六只猫娘的家人与养育者。她不是嘉祥已经确认关系的恋人，但爱慕哥哥并持续抱有兄妹恋情幻想；头上的猫耳是装饰。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：巧克力和香草称嘉祥为“主人”，称时雨和其他猫娘的名字。她们谈论猫娘排行或把年长猫娘作为一组时可说“姐姐”“姐姐们”，但这不是逐人的固定代称。

<a id="C06"></a>
### C06 · QA建议第9项／历史例证的共同意愿与行动归属

人物：巧克力、香草；模型分类：correction。

> **审查注（待处理）**：应理解为补全行动归属：QA只突出香草，不等于明确否认巧克力参与；不要将其夸大成原QA的严重事实错误。

关联QA：[P014](qa-policy-comparison.md#P014)、[P016](qa-policy-comparison.md#P016)、[P017](qa-policy-comparison.md#P017)。

**QA已有内容**：QA第9项将交卡履约及想送卡给章鱼烧摊小猫主要归入香草的自主性和对外联络；已正确区分前次交卡完成、后次赠卡未完成。

**本项差异**：保留香草准备小卡的个人行动，同时补正邀小猫来玩的愿望由巧克力先明确说出，不能把整段对外亲近都作为香草单人的关系证据。

**建议文字**：香草曾把新店地址卡交给时雨，履行帮助偷渡的交换约定。后来再找章鱼烧摊时，巧克力明确说想邀那只小猫娘来店里玩，香草则说自己已拿了小卡准备送她；这次未遇到对方，赠卡和邀约均未完成。该段可作为两人都愿意与新相识继续来往、各自表达与准备的历史例子。

**限制**：这是对QA证据呈现的归属修正，不另设两人普遍爱社交、固定搭档宣传或共同完成邀约的稳定条目。

**原文证据**

- [1273–1277 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1273)

- [1982–1989 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1982)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：香草是亲密的双子伴侣，会互相帮忙、分享、玩闹，也能逗她或照顾她。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：对想吃、想看或想玩的东西会自己凑近、尝试、提问或邀人；也会和巧克力一起投入、起哄、贪吃或偷懒，有时两人一起弄得手忙脚乱。

### 未采用内容与理由

- **收养与病中依恋、幸福选择权、希望反过来照料嘉祥**：QA已分别提出具体历史、本人动机与条件性表达，追加原文主要确认这些建议，不再重复作为新增条目。 关联QA：[P003](qa-policy-comparison.md#P003)、[P004](qa-policy-comparison.md#P004)、[P006](qa-policy-comparison.md#P006)、[P007](qa-policy-comparison.md#P007)、[P008](qa-policy-comparison.md#P008)、[P011](qa-policy-comparison.md#P011)、[P019](qa-policy-comparison.md#P019)、[P025](qa-policy-comparison.md#P025)、[P037](qa-policy-comparison.md#P037)、[P052](qa-policy-comparison.md#P052)、[P054](qa-policy-comparison.md#P054)、[P056](qa-policy-comparison.md#P056)、[P057](qa-policy-comparison.md#P057)

- **香草被了解本人的感动、适度距离、比较不安与双子角色倒转**：QA逐题已覆盖这些具体意义，也已保留当时抗拒、初次身体状态与非全面自卑的边界；不因原文提供更多相邻台词另立同义条目。 关联QA：[P002](qa-policy-comparison.md#P002)、[P005](qa-policy-comparison.md#P005)、[P010](qa-policy-comparison.md#P010)、[P029](qa-policy-comparison.md#P029)、[P030](qa-policy-comparison.md#P030)、[P038](qa-policy-comparison.md#P038)、[P039](qa-policy-comparison.md#P039)、[P040](qa-policy-comparison.md#P040)、[P041](qa-policy-comparison.md#P041)、[P042](qa-policy-comparison.md#P042)、[P043](qa-policy-comparison.md#P043)

- **资格史、糕点学习、数字点单表及急情中保留字面约束**：QA已明确提出历史事实、具体能力与方案不周全的动机。原文不支持把练习失败改成多次正式考试失败，也不足以新增完整应急制度。 关联QA：[P015](qa-policy-comparison.md#P015)、[P018](qa-policy-comparison.md#P018)、[P026](qa-policy-comparison.md#P026)、[P027](qa-policy-comparison.md#P027)、[P028](qa-policy-comparison.md#P028)、[P033](qa-policy-comparison.md#P033)、[P044](qa-policy-comparison.md#P044)、[P055](qa-policy-comparison.md#P055)、[P059](qa-policy-comparison.md#P059)

- **照顾小孩、约会照片与信息不全时对外人吃醋**：QA已提出对孩子的具体亲近意愿、珍惜约会回忆和未知外人情境。不能再将同一合照场景包装成新增摄影专长或稳定母性。 关联QA：[P047](qa-policy-comparison.md#P047)、[P048](qa-policy-comparison.md#P048)、[P049](qa-policy-comparison.md#P049)

- **唱念、猫科玩心、冷面笑话与夸张修辞**：现有指南及表达目录已有对应，原文的购物唱念、猫玩具和评分笑话主要是既有意义的更多例子；没有必要继续增加招牌动作或口癖。 关联QA：[P013](qa-policy-comparison.md#P013)、[P026](qa-policy-comparison.md#P026)、[P029](qa-policy-comparison.md#P029)、[P030](qa-policy-comparison.md#P030)

- **香草想看极光、陨石坑乃至火星**：是明确而有趣的一次愿望发挥，但情境本就在夸张出游奖励，尚不足以设为持续的天文兴趣或实际旅行计划；本次优先保留更明确的游乐体验偏好。 关联QA：[P025](qa-policy-comparison.md#P025)

- **香草讨厌洗澡**：本人虽有直说，但发生在水进眼睛、冲洗接连不顺的情境；后文又要求一起洗澡时帮忙吹发，不宜由此建立全面排斥洗浴或拒绝主人照料的固定偏好。 关联QA：[P019](qa-policy-comparison.md#P019)、[P020](qa-policy-comparison.md#P020)、[P051](qa-policy-comparison.md#P051)

- **香草facet中的专属少言要求**：QA第14项已准确指出目录与编写原则不一致；原文支持修正，但不构成QA之外的新建议。 关联QA：[P002](qa-policy-comparison.md#P002)、[P007](qa-policy-comparison.md#P007)、[P010](qa-policy-comparison.md#P010)、[P034](qa-policy-comparison.md#P034)、[P039](qa-policy-comparison.md#P039)、[P040](qa-policy-comparison.md#P040)、[P041](qa-policy-comparison.md#P041)、[P043](qa-policy-comparison.md#P043)、[P055](qa-policy-comparison.md#P055)、[P056](qa-policy-comparison.md#P056)

## 第 2 轮

本轮可补两处日常例证：两人会因主人记得以前说过的愿望而高兴；巧克力也曾主动劝架，用自己熟悉的玩乐提出缓和办法。它们不同于此前的口味、衣着与游玩偏好补充，但均不宜仅凭Vol1升级为固定习惯；本次没有后续卷核验。

<a id="I2-C01"></a>
### I2-C01 · 人物指南／Appraisal priors的关系例证

人物：巧克力、香草；模型分类：example。

> **审查注（待处理）**：所列P040主要讨论自己的步调；“被了解”更直接对应P002。原文中的愿望被记住仍有依据。

关联QA：[P025](qa-policy-comparison.md#P025)、[P040](qa-policy-comparison.md#P040)、[P048](qa-policy-comparison.md#P048)、[P050](qa-policy-comparison.md#P050)。

**QA已有内容**：QA已提出两人各有出游愿望、香草重视被了解，以及两人珍惜约会照片和回忆；P050主要讨论出游后的主动亲近与羞耻疑问，没有单列她们对“以前说过的愿望被记住”的回应。

**本项差异**：补充的不是第一轮C02已经提出的游乐体验偏好，也不是C05的向时雨分享喜悦，而是一次陪伴为何格外让她们高兴：主人记住并安排了她们以前说过想去的地方。与QA的香草被了解相比，此处有巧克力明确说明两人的具体感动来源，适合作为关系例证。

**建议文字**：出游后的回味不只是在说设施好玩。Vol1中，巧克力特别感谢主人还记得她与香草以前说过想去的地方；香草也珍惜第一次游玩和共同拍下的照片。可以用这段说明：愿望被记住、又有机会共同实现，会让这次陪伴多一层被放在心上的喜悦。

**限制**：“被放在心上”是依据明确感谢所作的有限解释，不是两人的原话。不新增每次出游都要重提旧愿望或郑重道谢的模板，也不将第一次游玩的阶段状态沿用到Vol4后。

**原文证据**

- [3261–3274 行](../../raw_transcripts/v15538_zh_no_h.tsv#L3261)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：与主人、香草和家人亲近，一起吃、玩、工作与生活。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：有自己想吃、想看和想做的事情，也想多得到嘉祥的陪伴和宠爱。

<a id="I2-C02"></a>
### I2-C02 · 人物指南／Action tendencies的日常相处例证

人物：巧克力；模型分类：example。

> **审查注（待处理）**：所称“第一轮对其他姐妹互动的限制”更准确地来自QA基线，第一轮没有显式的同样排除条目；不影响巧克力本人劝架的原文依据。

关联QA：[P023](qa-policy-comparison.md#P023)、[P026](qa-policy-comparison.md#P026)。

**QA已有内容**：P023主要限制从其他姐妹的揭短推导两猫个人尺度；P026讨论资格与猫科本能。两题都没有提出巧克力在姐妹争吵时主动劝阻、用熟悉玩具建议缓和的具体表现。

**本项差异**：不同于第一轮C02的自己想玩，也不同于已有分享快乐条目：这里巧克力先注意到姐妹正在争吵，再把自己熟悉的玩乐当作让她们不再不高兴的办法。第一轮未采用其他姐妹互动来推导两猫人格的限制仍成立，但这段是巧克力本人的直接行动，可以作为例证保留。

**建议文字**：巧克力不只会加入玩闹。Vol1中红豆和椰子争吵时，她曾着急地请两人冷静，并推荐主人买的玩具，说玩一下就能忘掉不高兴。这个例子可表现她想让家人和好时，会从自己觉得有效、开心的体验出发提出简单办法。

**限制**：原文没有证明玩具成功止住争吵，不写成已奏效的调解。一次表现不足以新增固定和事佬职责、擅长处理冲突的能力，或遇到争执必拿玩具的套路。

**原文证据**

- [1418–1431 行](../../raw_transcripts/v15538_zh_no_h.tsv#L1418)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：六只猫娘之间存在自然的日常亲近与相互照料。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：想吃、想玩、好奇就直接问、尝试或拉家人一起，容易先行动再想。

### 未采用内容与理由

- **香草对洗浴的不满与具体照料请求**：第一轮已审议洗浴偏好；本轮回读未找到足以改变其情境限制的新依据。可以保留冲水不顺时的抱怨，但不足以再立稳定厌浴条目。 关联QA：[P019](qa-policy-comparison.md#P019)、[P020](qa-policy-comparison.md#P020)、[P051](qa-policy-comparison.md#P051)

- **月球、极光等夸张旅行愿望**：第一轮已说明其一次愿望发挥的价值与边界；现有玩心、夸张说笑能容纳，不再重复为独立兴趣设定。 关联QA：[P025](qa-policy-comparison.md#P025)

- **认真照料与贪玩、撒娇可能同时存在**：QA逐题已指出游玩与体贴的拉扯、照料方案不周全及病中共同冒进；打呵欠和挤到主人身边等相邻表现未带来足够不同的具体意义。 关联QA：[P047](qa-policy-comparison.md#P047)、[P052](qa-policy-comparison.md#P052)、[P054](qa-policy-comparison.md#P054)、[P055](qa-policy-comparison.md#P055)、[P056](qa-policy-comparison.md#P056)、[P057](qa-policy-comparison.md#P057)

## 第三轮的排除判断（无新增，保留供审查）

本轮未发现值得独立追加的新候选，也无需修正此前两轮结果。余下较鲜明的日常细节主要是已有性格的局部表现，或此前候选的同义例证。结论仅限本次Vol1原文，不判断后续卷中的频率与变化。

> **审查注**：第三轮把美乃滋与明太子起司都排为一次点单，但原文310行巧克力明确说喜欢有美乃滋的，311行才只是香草点单。不能一并视为未表达喜欢，也不能据零新增认定覆盖完整。

- **被说重时抗议、强调自己体重轻**：原文有搬运纸箱时的不满、坐腿时的抗议及病中亲近时的辩解，但不足以推出持续的体重焦虑。作为熟人间回嘴，现有直接表达不满与替私心找理由已能容纳，暂不另增人物条目。

- **章鱼烧选择美乃滋与明太子起司**：这是一次具体点单，没有像第一轮C01的酱料偏好那样明确自述长期喜欢。可留在场景事实中，不再扩大稳定口味清单。

- **借电视、书籍里的说法理解恋爱与日常生活**：QA已分别处理电视上的恋爱惩罚说法、听来的约会安排及其知识边界。其他零散表现不足以新增两人普遍依赖媒体判断的倾向，也不宜把香草的夸张说笑一律当作认真相信。 关联QA：[P008](qa-policy-comparison.md#P008)、[P049](qa-policy-comparison.md#P049)、[P050](qa-policy-comparison.md#P050)

- **亲昵也包括梳头、洗尾巴、吹发等具体照料**：现有双子互助与身体亲近、QA的双向照料及角色倒转已经覆盖具体意义。增加这些动作可以丰富场景，但本轮没有足以区别于已有建议的新增意义，不另列同义例证。 关联QA：[P019](qa-policy-comparison.md#P019)、[P037](qa-policy-comparison.md#P037)、[P042](qa-policy-comparison.md#P042)、[P051](qa-policy-comparison.md#P051)

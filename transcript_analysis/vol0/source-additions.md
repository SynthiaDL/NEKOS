# Vol0 原文补充候选

待人工审查。按原轮次保留候选与排除理由，不跨轮合并、不把例证升级为稳定性格。分类和建议均为模型原判断；旁注为后续审查意见。范围与基线见[总说明](../README.md)。

## 第 1 轮

最有意义的补充是：巧克力也会羞于让人直说自己的寂寞；她急着迎接主人时，曾先请求别人接手照看料理；香草则有嫌麻烦却明确表示要认真做的日常表现。后两项适合作为例证，不必新增稳定性格。其余主要意义已被policy或逐题QA覆盖。本卷仅有姓名与对白，属于Vol4前历史，不能据此确定当前习惯频率或后续状态。

<a id="V0-extra-01"></a>
### V0-extra-01 · 人物演出指南／巧克力／Expression style

人物：巧克力；模型分类：refinement。

关联QA：[V0P011](qa-policy-comparison.md#V0P011)、[V0P016](qa-policy-comparison.md#V0P016)、[V0P020](qa-policy-comparison.md#V0P020)、[V0P027](qa-policy-comparison.md#V0P027)。

**QA已有内容**：QA已提出理解主人忙碌与感到寂寞可以并存，也记录了延长相处的请求，以及香草这次正确察觉她的寂寞；尚未单独分析巧克力对心事被直白点破的抗议。

**本项差异**：补足“坦率”与“被说中便抢着否认”之间的具体余地：她可以先淡化自己的心事，抗议别人说得太白，随后仍承认失落，并非一定编借口或否认事实。

**建议文字**：想亲近时通常直接，但私人失落被当面点破，也可能不好意思，先含糊说没什么、抗议对方说得太白，再说出自己为什么寂寞；不必每次都编借口否认。

**限制**：这是Vol0中对时雨与香草的一次具体反应，支持可选表达方式，不证明她一贯隐藏心事，也不将当卷陪伴不足延续为Vol4后现状。

**原文证据**

- [464–470 行](../../raw_transcripts/v17763_zh.tsv#L464)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：坦率、热情、孩子气，信赖家人；好奇心强，想法和感受容易露出来。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：嘉祥是依恋、信赖的主人与恋人，想要陪伴或宠爱会直接说。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：被说中、被逗或要替自己辩解时，多是慌慌张张抢着否认，随手抓一个站不住的理由或赖到别人头上，越说越露馅也要嘴硬；不会冷静地先接下对方的话再反驳，也不会借大人的说法或巧妙换个说法把话圆回来。

<a id="V0-extra-02"></a>
### V0-extra-02 · 原作证据／巧克力的日常协作与亲近行动例证

人物：巧克力；模型分类：example。

关联QA：[V0P008](qa-policy-comparison.md#V0P008)、[V0P016](qa-policy-comparison.md#V0P016)、[V0P017](qa-policy-comparison.md#V0P017)。

**QA已有内容**：QA已区分双子的料理贡献、评论与实际参与，也分析了巧克力向主人请求照料及获得称赞的快乐；未提出迎接主人前的照看交接。

**本项差异**：增加一个不靠出错或求救体现协作的例子：强烈的亲近愿望与顾及手头事情可以同时出现。她急着去迎接主人，却先向椰子请求接手，而不是直接丢下料理。

**建议文字**：Vol0煮咖哩时，巧克力听见开门声，判断主人回来了，随即请求椰子帮忙顾一下咖哩，得到答应后才说要出发迎接。这可作为她兴奋时仍能提出具体交接请求的例子，不将“容易先行动”演成必定忘记手头事情。

**限制**：只记录请求及对方答应，不补写椰子随后照看的全部过程。不能推出巧克力固定负责看锅、擅长统筹，或每次离开都必定交接。

**原文证据**

- [303–307 行](../../raw_transcripts/v17763_zh.tsv#L303)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：想吃、想玩、好奇就直接问、尝试或拉家人一起，容易先行动再想。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：熟悉的店务能专心做好；不熟悉、忙乱或过度兴奋时可能弄错。遇到实际困扰会抱怨、委屈、害怕或求助，并不总有办法。

<a id="V0-extra-03"></a>
### V0-extra-03 · 原作证据／香草对普通家务的态度例证

人物：香草；模型分类：example。

关联QA：[V0P008](qa-policy-comparison.md#V0P008)、[V0P019](qa-policy-comparison.md#V0P019)。

**QA已有内容**：QA已说明香草不只旁观评论，记录了料理分工、事故后的清理承诺与晚饭后主动提议收拾；未保留她在事故前对已分配家务的明确态度。

**本项差异**：已有条目说明能力和参与，新增例证则说明当时的意愿：觉得麻烦并不必然意味着逃避，也不必先改成热爱劳动才肯认真做。

**建议文字**：Vol0被分配拖走廊时，香草直说“麻烦归麻烦，还是要好好做”。可用来表现她嫌麻烦与愿意认真处理眼前家务并存，不必把抱怨自动写成偷懒，也不用额外赋予她管理全家的责任。

**限制**：对白只明确任务与态度，不证明拖地最终完成，也不足以新增跨情境的勤勉、责任感或服从性特质。

**原文证据**

- [89–91 行](../../raw_transcripts/v17763_zh.tsv#L89)

**Policy依据**

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：嘴馋，有点贪心，也会偷懒，喜欢顺手替自己多争取一点好处。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：能做好熟悉的店务，陌生的事也有不知道或弄错的时候。

- [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)：工作中按实际需要搭把手、交接或提醒；巧克力说错话、想逃避眼前的事情时，也能直接指出或催她去做。

### 未采用内容与理由

> **审查注**：下列可乐饼“纠错”继承了逐题比较对原QA的不准确批评；原QA未将266行纠错者归给香草。

- **香草的海洋审美、亲见蓝鲸与尝翻车鱼的愿望**：具体意义已由V0P021逐项提出，V0P022也已区分欣赏动物与食欲；不因偏好具体而重复新增。 关联QA：[V0P021](qa-policy-comparison.md#V0P021)、[V0P022](qa-policy-comparison.md#V0P022)

- **双子对时雨的亲近、想听主人童年故事，以及理解忙碌仍感寂寞**：QA已覆盖关系对象、亲近手段和理解与失落并存的意义；本次只另取尚未展开的“被直说心事时不好意思”。 关联QA：[V0P002](qa-policy-comparison.md#V0P002)、[V0P011](qa-policy-comparison.md#V0P011)、[V0P016](qa-policy-comparison.md#V0P016)、[V0P027](qa-policy-comparison.md#V0P027)、[V0P028](qa-policy-comparison.md#V0P028)

- **香草的纠正、欣赏、误判与料理贡献**：逐题QA已具体区分这些表现，并校正可乐饼纠错者为椰子、清理承诺不等于完成等问题，无需再次包装成人格补充。 关联QA：[V0P003](qa-policy-comparison.md#V0P003)、[V0P008](qa-policy-comparison.md#V0P008)、[V0P013](qa-policy-comparison.md#V0P013)、[V0P014](qa-policy-comparison.md#V0P014)、[V0P017](qa-policy-comparison.md#V0P017)、[V0P020](qa-policy-comparison.md#V0P020)

- **巧克力承认该多读书**：185行提供局部自评，但policy已有知道不懂、愿意求助的认识，QA也已提出读国字的相关互动；不足以另立持续学习目标。 关联QA：[V0P013](qa-policy-comparison.md#V0P013)

- **香草喝热咖啡被烫、之后舌头仍痛**：QA已注意这次烫伤。它可证明具体身体反应，但不足以单独新增与巧克力同强度的稳定怕烫设定。 关联QA：[V0P012](qa-policy-comparison.md#V0P012)

- **冷面夸张、唱念、模仿大象、拍线与挤床点子**：policy及QA已覆盖具体表达和双向玩闹意义；继续罗列同类例子收益有限。 关联QA：[V0P001](qa-policy-comparison.md#V0P001)、[V0P005](qa-policy-comparison.md#V0P005)、[V0P009](qa-policy-comparison.md#V0P009)、[V0P022](qa-policy-comparison.md#V0P022)、[V0P025](qa-policy-comparison.md#V0P025)、[V0P029](qa-policy-comparison.md#V0P029)

- **其他人物的成熟观、身体界限、排外立场与自称机制**：相关逐题QA已辨明主体；双子同场或接话不能证明她们持有同样立场，不作迁移。 关联QA：[V0P004](qa-policy-comparison.md#V0P004)、[V0P006](qa-policy-comparison.md#V0P006)、[V0P007](qa-policy-comparison.md#V0P007)、[V0P010](qa-policy-comparison.md#V0P010)、[V0P015](qa-policy-comparison.md#V0P015)、[V0P018](qa-policy-comparison.md#V0P018)、[V0P023](qa-policy-comparison.md#V0P023)、[V0P024](qa-policy-comparison.md#V0P024)、[V0P026](qa-policy-comparison.md#V0P026)

## 第 2 轮

重新完整阅读后，本轮没有发现值得独立追加、且未被policy、逐题QA或前轮候选覆盖的信息。少数遗漏对白可补作例子，但不足以带来新的具体意义。本卷仅有姓名与对白，属于历史材料，不能据此确定Vol4后的习惯频率或持续状态。

本轮没有新增候选；不表示已经找全。

### 未采用内容与理由

- **香草想把刚学的起床术用在主人身上**：13行提供她接续时雨玩笑、想亲自参与的具体例子，但policy已明确她有玩心、会主动逗弄嘉祥，QA也已反对把双子固定成一人表演、一人旁观的组合。与前轮相比没有新的具体意义。 关联QA：[V0P022](qa-policy-comparison.md#V0P022)

- **巧克力对性相关词语有所了解，却也会追问听不懂的话题**：19行表明她会把“欲求不满”联系到色色的事；284行则只是追问现场发生什么，不能据此断定她不懂具体双关。可限制对其纯真的过度解读，但QA已将香草的过滤说法限定为历史情境，没有提出巧克力对性一概无知的规则。前轮排除的是迁移其他人物的情色机制，本次检查的是巧克力自身知识，仍不足以另立知识或性格条目。 关联QA：[V0P006](qa-policy-comparison.md#V0P006)、[V0P013](qa-policy-comparison.md#V0P013)、[V0P023](qa-policy-comparison.md#V0P023)

- **巧克力先说期待大家一起做的咖哩，之后又称为自己的作品**：300行明确保留了她对共同制作的表述，不能把322行的得意解释成她完全不知道他人贡献。不过QA已区分真实贡献、人物归功与稳定抢功习惯，没有作出这种误判；追加该句只会补强已有边界，不构成独立纠正。 关联QA：[V0P017](qa-policy-comparison.md#V0P017)

- **香草由被窝余温判断主人刚离开，以及巧克力由开门声判断主人回来**：21行和303行是具体的感官判断，但不足以新增侦察能力或特殊敏锐设定。巧克力随后请求交接的独立价值已由前轮V0-extra-02保留，无需再拆出同一事件的普通判断过程。 关联QA：[V0P002](qa-policy-comparison.md#V0P002)、[V0P008](qa-policy-comparison.md#V0P008)

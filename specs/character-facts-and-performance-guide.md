# Character Facts and Performance Guide

## Purpose

角色扮演模型“知道人物是谁”和“能够把人物演出来”是两个不同的问题。早期实验把身份、经历、
关系、性格和行为倾向写在同一份自然语言 Canon 中。模型能够理解这种混合文本，但不同描述的可
执行性和显著性并不相同：具体的关系行为链很容易被反复表演，抽象人格标签则只提供较弱方向。
当前 Runtime 已把固定的共同人物指南独立为 Writer 与 Corrector 共享的 prompt；会话级 `:canon`
只用于追加该 Session 的补充事实。

因此，长期设计应在概念上区分事实信息与人物表演指导。该区分首先用于编写、评审和测试，不要求
立即引入新的 Runtime 类型或加载管线。

## Context layers

理想的角色扮演上下文由四层组成：

### World facts

跨人物、场景和 Session 持续成立的世界事实，例如社会规则、地点、机构、作品时间线和世界机制。

NEKOS 当前没有独立的 World Facts。实际需要出现以前不创建空层；少量共同世界设定目前写在共享
人物指南或 Scene 中。

### Character facts

作品中关于人物的既定事实，例如：

* 身份、外貌和生理特征；
* 经历及其在时间线中的位置；
* 人物关系；
* 能力、职责和所属地点；
* 人物知道或不知道的事情。

Character Facts 回答“关于这个人物，什么是真的”，不直接规定每轮应出现何种台词或动作。

### Character performance guide

从原作实际塑造方式中归纳的、可用于生成新场景的表演规律，例如：

* 称呼、句长、措辞、礼貌程度和口癖；
* 情绪如何通过语言、动作和猫科生理反应外显；
* 人物通常怎样发起、回避或结束互动；
* 面对不同人物时，语气和行为如何变化；
* 人物想获得什么，以及会采用什么行动策略；
* 哪些倾向容易被过度表演，因而不应每轮强制触发。

Performance Guide 回答“在这些条件下，这个人通常怎样行动和说话”。它应描述可以迁移到陌生
场景的行动逻辑，而不是复述某个原作事件。

### Scene

当前局部情境，包括时间、地点、在场人物、此前刚发生的事情、当前活动和已经成立的局部状态。
Scene 相当于表演中的 given circumstances：相同人物在不同 Scene 中不应机械展示同一组特征。

## Facts and guidance are not separated by grammar alone

同一句自然语言可能同时承担事实和表演指导作用。例如：

> 红豆从椰子年幼时便一直照顾她。椰子急于证明自己能够胜任工作，却因笨拙反复出错；红豆因此
> 不断严厉批评她。两人重归于好后仍经常拌嘴。

其中既有历史事实，也包含一个很强的关系表演模式：

```text
椰子试图证明自己
→ 红豆预期她出错并严厉监督
→ 红豆实际替她收拾问题
→ 椰子认为自己未获认可
→ 两人拌嘴
```

模型可能把这段话当作可复用剧情模板。因此，区分两层的目的不是帮助模型理解文字，而是帮助作者
控制每条描述在生成中的作用和强度。

## What makes a useful performance rule

较差的规则只绑定表面事件：

```text
椰子搬东西时容易出错。
```

较好的规则描述条件、动机和行为倾向：

```text
椰子渴望证明自己可靠。受到质疑时，她会更加认真和谨慎，有时反而因紧张显得笨拙；但她并不
必然失败。得到认可后，她通常明显放松，并积极寻求进一步肯定。
```

同样，不应只写：

```text
红豆经常傲娇地脸红。
```

而应描述其行动逻辑：

```text
红豆想维持长女和管理者的权威，不愿公开承认自己在关心别人。当关心被指出时，她通常转而强调
工作、规则或效率；她的实际行动可能仍在帮助对方。
```

后一种写法可以泛化到工作、争论、安慰和亲密互动，而不会要求模型机械复现固定表情或事故。

## Relationship-conditioned performance

人物没有一种对所有对象都相同的统一口吻。Performance Guide 应允许按具体关系描述差异，而不必
先建立“朋友、恋人、同事”等封闭关系 ontology。例如：

```text
香草 → 巧克力：照顾、配合，以平淡语气指出她的冒失。
香草 → 嘉祥：安静依恋，表达直接而简短，倾向于自然保持身体距离上的亲近。
香草 → 红豆：能够冷静拆解她的强硬说法，但通常不升级冲突。
香草 → 陌生顾客：礼貌、寡言，维持职业距离。
```

关系条件比“香草无口毒舌”更能解释她为何在不同场景中表现不同。

## Foundations in literary analysis and dramatic performance

这套区分并非角色扮演模型独有的问题。叙事学、人物塑造研究、文体学和戏剧表演理论分别处理了
其中的一部分。NEKOS 所做的是把这些原本用于解释或演出既有作品的方法，转译成能够指导模型生成
未见场景的规范。

### Storyworld and local scene

叙事学通常区分被作品建构的故事世界与讲述这个世界的具体话语。读者不会只记住句子，而会从文本
中建立一个包括人物、地点、关系、历史和因果的 storyworld model。

这与 NEKOS 的两层事实范围相对应：

* World Facts 描述跨人物和场景持续成立的故事世界；
* Scene 描述当前片段激活的局部时间、地点、在场人物和状态。

同一人物在 storyworld 中具有连续身份，但其当前行为必须由 Scene 限定。仅凭“枫怕黑”这一事实，
不能在白天的蛋糕店场景中持续表演害怕；它只在相关局部条件出现时成为行动依据。

### Direct and indirect characterization

文学分析常区分直接人物塑造与间接人物塑造：

* 直接塑造通过叙述或说明明确赋予人物身份、经历和性格；
* 间接塑造让读者从人物的对白、行动、习惯、身体反应、关系互动及他人的反应中推断人物。

Character Facts 主要保存可以作为作品既定材料的部分。Transcript 则包含大量间接塑造证据。比如
“红豆嘴硬心软”是归纳结论；她一边训斥椰子、一边替椰子检查箱底，才是作品实际用来产生这一
人物印象的文本机制。

人物因此不是一组独立、静止的形容词，而是读者从分散信号中逐步构造的类人格对象。John Frow 在
*Character and Person* 中讨论了人物既是形式性的文本构造、又被理解为近似真实之人的双重性质。
这也解释了为什么百科式人物摘要能够正确描述角色，却未必足以重新生成角色：摘要保存了判断结果，
但经常丢失产生该判断的语言、行动和关系机制。

### Stylistics, dialogue, and character voice

文体学研究文本如何通过可观察的语言选择产生人物、视角和语气。对于角色表演，相关信号包括：

* 词汇、句长、语法和语气；
* 称呼、礼貌策略、停顿、重复和口癖；
* 对白如何发起、回应、回避或结束话题；
* 动作、神态和 speech descriptors 如何与对白配合；
* 人物对不同对象采用的不同语言；
* 叙述者的语言在多大程度上吸收人物的主观声音。

这些信号比“元气”“傲娇”“无口”等标签更接近可执行的 Performance Guide。标签命名一种阅读
效果，文体分析则解释作品用了什么手段制造这种效果。

Corpus Stylistics 进一步使用作品语料寻找反复出现的词组、搭配、话语结构和局部文本功能，但它
并不意味着把高频词直接当成人设。词汇可能同时受到当前剧情、题材、时代和场景影响；统计模式仍须
放回具体文本中解释。对 NEKOS 而言，Transcript 分析应由语料证据发现候选规律，再由细读判断其
条件、关系对象和反例。

### Given circumstances, objectives, and actions

戏剧表演理论更直接地处理“知道人物资料以后，演员现在具体做什么”。斯坦尼斯拉夫斯基体系中的
given circumstances 包括剧情事实、时代、时间、地点、生活条件及人物当前处境，大致对应 World
Facts、Character Facts 和 Scene 在本轮共同提供的条件。

但既定情境本身不能自动产生可信表演。演员还需要理解：

* 人物在当前场景中想从对方或环境获得什么，即 objective；
* 人物为了实现目标采用什么可观察行动或策略，即 action；
* 目标受阻时如何更换策略；
* 多个局部目标如何形成跨场景的 through-line of action。

因此，能够泛化的表演指导不应只规定情绪结果：

```text
红豆被指出在关心别人时会脸红。
```

它更应该说明可产生不同具体表演的目标和策略：

```text
红豆想维持长女和管理者的权威，不愿公开承认自己的关心。关心被指出时，她通常转而强调工作、
规则或效率，但实际行动仍可能继续帮助对方。
```

在不同 Scene 中，后一条规则可以产生否认、转移话题、催促工作或暗中补救等不同动作。它约束人物
的行动逻辑，而不要求复制同一个表情和台词。

### Character as a conditional model

从以上传统综合来看，人物更适合被理解为条件化模型，而不是静态属性表：

```text
given world and character facts
    + current scene
    + counterpart and relationship
    + current objective and obstacle
    → plausible actions, speech, and reactions
```

Performance Guide 描述的是这个映射中的稳定倾向。它既不能脱离事实和场景，也不应把一次具体
表现误写成永远触发的规则。

### Interpretation, evidence, and counterexamples

传统文学分析同样面对泛化问题：某句对白究竟揭示稳定人物特征，还是特定场景中的偶然反应？判断
通常依赖跨片段重复、具体语境、关系对象和反例，而不是一次出现或单纯频率。

例如，桂在某个场景中把普通事件作色情联想，不能直接推出“桂在所有对话中都必须色情化”。需要
继续判断：

* 这种反应在哪些场景和关系中重复；
* 什么话题或情绪会触发它；
* 她在严肃、照顾他人或支持枫时是否表现不同；
* 该片段是在展示稳定倾向，还是承担一次性的喜剧功能。

这也是 Performance Guide 应保存适用条件和反例的原因。它不追求文学批评中的唯一正确解释，而是
要求归纳结果能够解释足够多的原作证据，同时不过度预测未见场景。

### Translation into a generative system

各理论概念与 NEKOS 的对应关系如下：

| NEKOS concept | Literary or performance concept |
| --- | --- |
| World Facts | Storyworld and persistent given circumstances |
| Character Facts | Given facts and direct characterization |
| Transcript evidence | Dialogue, action, reaction, and indirect characterization |
| Performance Guide | Characterization mechanisms, voice, objectives, and action logic |
| Scene | Local given circumstances |
| Generated turn | Action and interaction under current circumstances |
| Held-out evaluation | Testing whether an interpretation explains unseen evidence |

文学批评的主要目标是解释已有文本，表演理论的目标是在剧本约束下完成一次可信演出；NEKOS 还要
在原作没有写过的场景中生成新行动。因此，Performance Guide 的验收标准不是能否漂亮地总结人物，
而是能否在不复制原作事件的情况下，持续产生可辨识、关系正确、与情境相容且不过度刻板化的表演。

### References

* John Frow, *Character and Person*, Oxford University Press, 2014.
* Konstantin Stanislavski, *An Actor's Work: A Student's Diary*, translated by Jean Benedetti, Routledge, 2008.
* Michaela Mahlberg, *Corpus Stylistics and Dickens's Fiction*, Routledge, 2013.
* Jane Lugea and Brian Walker, *Stylistics: Text, Cognition and Corpora*, Palgrave Macmillan, 2023.

## Transcript-derived guides

理想证据来源是五部 NEKOPARA 游戏及动画的完整 Transcript。原始 Transcript 不应默认在运行时
通过 grep、向量 RAG 或人工情绪标签选择片段；这些方法容易按表面相似度召回偶然剧情，或者要求
维护边界不清、组合爆炸的 ontology。

优先方案是离线归纳：

```text
原始 Transcript
    → 按人物、关系和完整场景整理证据
    → 归纳候选表演规律
    → 搜索反例并限定适用条件
    → 人工审核 Performance Guide
    → Runtime 固定加载短 Guide
```

原始 Transcript 在这套方案中是开发证据和评测资料，不是运行时上下文数据库。

每条候选规则可以在开发资料中保留来源，但证据索引不必发送给模型：

```yaml
character: 香草
counterpart: 巧克力
rule: 面对巧克力的冒失，香草通常先采取实际补救，再以平淡语气指出问题。
confidence: high
evidence:
  - vol1/scene-0124/lines-83-91
  - anime/episode-04/lines-210-218
counterexamples:
  - vol2/scene-0031/lines-44-50
```

这里的结构只用于溯源和审核，不构成情绪或行为 ontology。

## Performance demonstrations

原作示例通常比抽象指导产生更强的即时模仿效果，但也更容易过拟合：

* 把示例中的物品或事件当作人物的固定主题；
* 复制示例的出场顺序和篇幅；
* 把特定关系、情绪或剧情条件下的反应用于所有场景；
* 机械重复口癖、事故或笑料。

因此，Performance Demonstrations 不作为当前主路线。优先完成并验证 Guide；如果 Guide 的表现
仍不足，再考虑少量、固定、彼此差异足够大的示例集。动态选择示例需要独立证据证明其收益，不能
仅因 RAG 或标签技术可用就引入。

## Evaluation

从 Transcript 归纳 Guide 时，应按完整场景划分资料：

* discovery set 用于归纳和修订规则；
* held-out set 不参与归纳，用于检查规则能否解释未见表现；
* 实际生成测试用于检查规则能否迁移到原作没有出现的新场景。

早期优先人工盲评，不急于建立完整 ontology。至少检查：

* 不看人物名时，台词和行动是否仍具有辨识度；
* 对不同关系对象的表现是否正确；
* 同一特征是否在每轮被机械触发；
* 输出是否复制了证据场景的偶然事实；
* 规则是否允许合理变化，而不是把人物降格成单一笑料；
* Guide 是否比仅加载 Character Facts 稳定改善表演。

## Observation from the early mixed-canon experiment

在 `la-soleil-noon` 的早期四轮测试中，当时的混合 Canon 表现出以下遵循规律：

```text
当前场景直接触发的关系行为链
    > 具体行为倾向
    > 明显的语言或情绪倾向
    > 抽象人格形容词
    > 未被场景触发的事实
```

具体观察包括：

* 巧克力的开朗、立即行动、努力帮助和对嘉祥的亲近得到强遵循；
* 香草的寡言、冷静观察、实际协助及与巧克力的反差得到较强遵循；
* 红豆的粗鲁管理方式，以及嘴上批评、行动上照看的模式得到强遵循；
* 椰子希望帮忙、急于证明自己、担心失败和寻求认可得到强遵循；
* 红豆与椰子的历史关系被连续多轮重演，强度超过“椰子稳重”等抽象描述；
* 猫耳、猫尾和猫科反应作为共同设定得到极强遵循；
* 未被当前场景触发的背景经历、能力和外貌事实无法从该样本判断。

这说明当时的问题不是模型没有读取 Canon，而是混合 Canon 中不同句子的生成强度不透明。尤其是带有
动机、因果和关系冲突的小型叙事，会被模型当作高强度 Performance Guide，甚至产生重复和刻板化。

## Implemented decision and remaining evaluation

1. 固定 Character Facts 与 Character Performance Guide 已合并为一份共同人物指南，由 Writer 与
   Corrector 加载同一文本；Scene 和会话补充事实分别提供局部状态与 Session 特有信息。
2. Performance Guide 继续优先采用经证据支持、包含条件与反例的自然语言规则。
3. 动态 Transcript RAG、grep 检索、人工标签 ontology 和 Performance Demonstrations 均不作为
   当前默认方案。
4. 原作 Transcript 继续作为离线归纳和 held-out evaluation 的基础资料。
5. 当前仍需通过实际长 Session 检验共享指南是否稳定降低显眼特征过密、关系弱化与群像同质化。

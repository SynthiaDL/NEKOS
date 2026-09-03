# Persistent Generative RP Runtime

## Architecture Design

本文描述两个不依赖具体部署方式的层级：

1. **Product Semantics**
   定义系统向用户提供什么能力，不依赖具体模型、Agent 拆分方式或技术栈。

2. **Agent Architecture**
   定义在当前生成模型能力下，如何组织模型、状态和工具以实现上述能力。

当前第一版的具体程序结构、存储和 CLI 流程单独记录在 [MVP Technical Design](mvp-technical-design.md) 中。技术实现可以替换，不应反向改变本文语义。

---

# Part I. Product Semantics

## 1. 产品目标

本系统是一个面向长期角色扮演的生成式文本世界运行时。

核心目标是长期维持一个连续、可交互、开放状态空间的 RP 世界。

系统首先保证：

> **已经发生的事件不会被遗忘或改写；其尚未被后续事件改变的结果仍然成立。**

系统不以自动生成具有固定大纲的文学作品为首要目标。故事主要来自用户、角色和世界长期互动形成的 emergent narrative。

第一阶段产品形态更接近：

> 开放输入、动态选项、无图的生成式 Galgame / 轻小说 RP / 安科世界。

第一版中，一个 session 只有一名真人参与者。该参与者通过自己选择扮演的角色与世界和 NPC 交互；不支持多名真人共享同一 session。

---

## 2. Persistent World

世界拥有持续存在的状态。

用户离开当前场景、进行大量无关对话，或者会话长度超过模型单次 context 后，已经成立的世界事实仍然应保持一致。

例如：

```text
嘉祥把钥匙交给桂。
```

若之后没有新的事件改变钥匙的位置，则几十轮以后钥匙仍然应在桂手中或其后来明确放置的位置。

世界允许出现设计阶段没有预定义 schema 的对象、行为、关系和事件。

例如：

```text
香草用菜单背面折了一只纸猫。
```

系统不需要事先定义 `OrigamiCat` 类型，这只纸猫仍然可以成为之后世界的一部分。

### Parallel Worlds

系统不支持原地修正已经提交的历史。每个成功提交的 turn 都构成一个不可变的分支边界。

用户可以选择某个已提交 turn，并从该 turn 开始前的边界 fork 一个新的平行世界。fork 的最小粒度是 turn；新世界记录 `parent_session_id` 和 `parent_session_last_turn_id`，后者是从父分支继承的最后一个 turn，从第一个 turn 之前 fork 时为 `NULL`。新世界继承该边界以前的历史、当时成立的 canonical state 和 `in_world_time`，不包含被选 turn 及其后的变化。

原世界及其 archive 保持不变。fork 后的两个世界拥有独立的后续 turn、状态和 Narrative History，任何一方的变化都不会反向影响另一方。

fork 是创建新世界，不是 correction、retraction 或对既有 archive 的重写。历史前缀在物理上采用复制、共享还是 copy-on-write，属于实现选择。

---

## 3. Character Knowledge

角色只能依据自己实际知道的信息行动。

系统应区分：

* 客观世界事实。
* 多人共同知道的事实。
* 各角色独立知道、相信或怀疑的事实。
* 用户选择扮演的角色已经通过叙事得知的事实。

例如：

```text
后门外有一只陌生的猫。
没有人看见它。
```

该事实可以客观存在，但角色不能据此行动。

角色进入一个地点，也不会自动获得该地点此前发生的完整历史。

---

## 4. Character Canon

用户可以载入或定义稳定的人物设定。

核心人设属于长期稳定的角色定义，不应因为长期会话中的自动摘要或状态压缩而被逐渐改写。

例如系统不应仅因为香草连续几次主动帮忙，就自动将其核心性格总结为：

```text
香草现在变得更加外向。
```

Character Canon 对 Agent 不可变，Agent、自动摘要和状态压缩都不能修改它。用户可以显式修改 Character Canon；默认语义是覆盖过去版本，不保留自动版本演进。

---

## 5. 用户输入

单次输入可以批量包含多个人物的台词、行动、情感以及任意数量的 World Events。Runtime 原样提交整段输入，不对整条输入进行互斥分类。

### 角色输入

```text
嘉祥：外面是不是下雨了？
```

表示嘉祥说出了这句话。

它不会自动使外面开始下雨。

`*...*` 表示人物动作或情感，例如：

```text
嘉祥：外面是不是下雨了？ *嘉祥有些担心晾在院子里的衣服。*
```

### 世界操作

```text
[窗外开始下起大雨。]
```

表示用户直接向世界引入该变化。

用户显式进行的世界操作具有绝对 authority。Simulator 必须接受并将其作为 canonical world change 处理，不得因为当前 Reality、Character Canon、NPC 意愿或其他系统约束而拒绝。该权限只适用于明确的世界操作；角色台词和行动意图仍需由 Simulator resolve。

这些形式可以在同一次输入中混合和重复：

```text
[窗外开始下起大雨。]
*嘉祥关上窗户，担心雨水飘进厨房。*
香草：我去收院子里的衣服。
*香草跑向后门。*
```

因此：

> 角色说某件事是真的

与：

> 某件事实际上是真的

必须严格分离。

---

## 6. 自由行动与动态选项

用户始终可以自由输入任意合理的角色行为或台词。

同时，系统可以提供动态生成的 Galgame 式行动建议：

```text
1. 让香草帮忙称材料
2. 继续制作蜂蜜蛋糕
3. 去前台看看
4. 自由输入……
```

这些选项不是预定义剧情分支，而是当前状态下合理的输入建议。

选择：

```text
2
```

等价于提交该选项保存的输入：

```text
*嘉祥继续制作蜂蜜蛋糕。*
```

用户不需要亲自掌握角色本人已经拥有的专业知识。

例如嘉祥会制作糕点，因此用户无需真实学习多年糕点制作才能进行对应场景。

动态选项的主要作用包括：

* 降低日常 RP 的输入负担。
* 告知用户当前世界存在的可交互 affordance。
* 允许用户使用较高层次的行为抽象。

第一版不提供自动剧情快进。

### In-world Time

第一版维护显式的世界内时钟，但不与现实时间同步。时间以 RFC 3339 格式记录。Session 不重复保存当前时间：存在 `last_turn_id` 时从该 turn 的 `end_time` 推导，否则使用初始 Compacted State 的 `in_world_time`。

Simulator 直接输出 `TIME` 与 `EVENT` 交错排列的 timeline。一个 `TIME` 作用到下一个 `TIME`；timeline 初始继承输入 context 末尾的时间，最后一个有效 `TIME` 是本轮 `end_time`，并且可以不带 Event。若本轮没有 `TIME`，`end_time` 继承上轮。entry 按 turn sequence 和 entry index 确定先后顺序。

具体推进多久由 Simulator prompt 约束，并由 Simulator 根据对话、行动、移动和明确时间跳跃的叙事语义决定；Runtime 只校验时间格式以及不得倒退。用户显式世界操作仍可凭绝对 authority 修改世界时间。

用户离线期间世界时钟静止。现实 `committed_at` 只用于 metadata，不参与世界时间计算。

---

## 7. Observation

用户可以主动“仔细观察”世界中的对象。

例如：

```text
仔细看看香草今天的连衣裙。
```

系统可以在普通叙事中描述此前没有定义的细节：

```text
香草今天穿着一条奶油白色连衣裙。
裙摆到膝盖附近。
领口有细小蕾丝。
腰间系着蓝色窄缎带。
袖口各有两颗白色纽扣。
```

观察对象与其他角色对话或动作使用完全相同的 turn 流程，不构成独立的 Entity Encyclopedia、lazy materialization 或实体更新操作。叙事中出现的对象和细节不使用显式 entity ID，也不写入独立实体存储。

以后需要保持一致时，由 Simulator 像检索普通历史一样查询 Simulator Archive 和 Narrative Archive，并在自然语言语境中自行判断指代。系统不提供独立实体解析或实体一致性机制。

---

## 8. Historical Recall

用户可以询问长期历史中实际发生过的事情，即使相关内容已经不在当前活动上下文中。

例如：

> “之前海边那次，香草是不是也在场？”

系统应能够从长期历史中恢复对应事实，而不是依赖当前上下文猜测。

用户发起 Historical Recall 时，语义上是所扮演角色正在回忆、询问或讨论过去，属于角色对话或动作的特例。它按正常 turn 处理并推进世界；Archive retrieval 只是 Simulator 完成该 turn 的内部步骤。

---

## 9. Narrative Recall

系统同时保留用户实际看到过的叙事历史。

用户可以询问：

> “当时香草具体是怎么说的？”

这与询问：

> “当时实际上发生了什么？”

不是同一个问题。

因此系统应同时支持：

* 对历史现实的查询。
* 对历史叙事原文的查询。

用户发起 Narrative Recall 时同样属于角色对话或动作的特例，按正常 turn 处理并推进世界。

---

## 10. Presentation

正常情况下，用户主要看到自然语言 RP 内容，而不是内部状态。

系统内部可以拥有：

* 用户不知道的事实。
* 某些角色不知道的事实。
* 状态记录。
* 历史档案。

这些信息只有在叙事、观察、查询或用户显式检查时才展示。

未来若加入 GUI，也可以提供显式 debug 模式，允许用户查看世界状态、历史或其他内部信息，但这不是默认 RP 体验。

只有显式 debug 查询属于 out-of-world 只读操作。它不创建 turn，不推进世界，不触发角色行动，也不写入 Simulator Archive 或 Narrative Archive。其他观察、回忆、询问和历史查询都属于正常的角色对话或动作。

---

# Part II. Agent Architecture

## 11. 当前模型能力下的核心假设

理想情况下，一个足够可靠的单模型 Agent 可以同时：

* 维护世界现实。
* 维护角色认知。
* 决定角色行为。
* 主动查询历史。
* 生成用户选项。
* 输出高质量角色台词和旁白。

如果这种模型足够稳定，那么整个系统理论上可以收缩为：

```text
Agent
↕
World / History Tools
```

当前模型能力下的主要困难在于：

> **高可靠度的世界状态维护，与高自由度的文学渲染存在明显冲突。**

擅长自由文本生成的模型容易为了语言自然性补充未经确认的世界事实。

因此当前架构只保留一个必要的模型职责隔离：

```text
              User
               │
               ▼
       World Simulator Agent
               │
          Resolved Turn
               │
               ▼
            Renderer
               │
               ▼
              User
```

NPC planning 不作为顶层独立组件。

角色 planning、认知维护和行为 resolution 都属于 World Simulator Agent 的内部职责。

其内部是否采用一次模型调用、多次模型调用或工具循环，属于实现策略。

---

## 12. World Simulator Agent

World Simulator Agent 是开放世界语义的最终 authority。

它回答：

> 世界实际上发生了什么，以及角色接下来合理地会做什么？

职责包括：

* 维护当前 Reality。
* 维护并以分钟为输出单位推进 in-world clock。
* 根据 in-world time 和环境自主产生世界事件。
* 处理用户明确进行的世界修改。
* 维护各角色 cognition。
* 根据角色 cognition 和 Character Canon 决定 NPC 行为与台词语义。
* resolve 用户和 NPC 的行为结果。
* 生成用户可选行动建议。
* 主动查询历史。
* 在必要时执行 world-state compaction。

角色意图与实际结果可以在 Agent 内部区分：

```text
香草试图拿起箱子。
箱子太重。
香草没有搬动箱子。
```

这种 intention / consequence 区分属于世界模拟内部逻辑，不要求暴露为独立 Agent 组件。

---

## 13. Cognition

Simulator 在语义上维护每个角色的独立 cognition，但不建立独立 Cognition Store、Cognition Manager 或 Cognition Pipeline。

角色知道、相信、怀疑或误解的内容直接表示为普通自然语言 Simulator State，例如：

```text
钥匙在厨房抽屉里。
香草知道钥匙在那里。
桂仍然认为钥匙在嘉祥手中。
```

为了降低活动上下文，可以合并多人共同持有的知识：

```text
【厨房共同认知】
蜂蜜蛋糕正在烤。
嘉祥正在厨房。

【香草额外认知】
前台的客人想尝特色蛋糕。

【桂额外认知】
烤箱刚刚调整过温度。
```

共同认知表示：

> 当前这些角色共同知道什么。

它不表示：

> 这个地点曾经发生过什么。

Simulator 根据当前场景、位置和感知关系，只关注当前相关的认知事实。

World Event 如何根据感知、交流和既有认知更新为角色的 knowledge、belief 或 suspicion，属于 Simulator 的内部开放语义判断。系统不为此提供通用确定性更新算法或独立 Cognition Pipeline。

因此长期 RP 更接近 locality + sparse retrieval，而不是依赖 full-context attention。

---

## 14. Renderer

Renderer 是 presentation layer。

它回答：

> 已经确定的这一轮世界变化应该怎样自然地呈现给用户？

Simulator 交给 Renderer 的 Resolved Turn 是收窄后的展示计划，其语义内容只包括：

* 由角色台词、resolved 人物动作和旁白组成的有序 presentation beats。
* beats 中至少包含一条计划角色台词。
* 用户选项，可选。

Reality、行为 resolution、cognition 和可见性判断都由 Simulator 在内部处理，不属于 Resolved Turn 契约。Renderer 只负责表达展示计划，不重新决定这些内部结果。

Renderer 负责：

* 角色语言风格。
* 台词措辞。
* 对话节奏。
* 旁白。
* 文学表达。
* 场景表现。
* Galgame 选项的最终文字形式。

Renderer 不拥有 Reality 写权限。

例如 Simulator 已经确定：

```text
香草告诉嘉祥她可以帮忙称材料。
香草走到操作台旁。
```

Renderer 可以写成：

```text
香草走到操作台旁，低头看了看剩下的材料。

香草：……主人，称重交给我就好。
```

例如若 Simulator 没有确认香草拿着咖啡杯，Renderer 不应为了画面自然写：

```text
香草放下手里的咖啡杯。
```

Renderer 的错误应尽量局限于当前表现，而不反向污染世界事实。

角色实际说出的原句以 Narrative Archive 中保存的 Renderer 输出为准，角色 cognition 只记录台词的语义。同一轮的 Simulator Event 与 Renderer 输出使用相同的 turn ID 关联。

Renderer 改变语气、承诺强度或歧义所造成的语义偏差属于已知限制，当前设计不自动处理。

---

## 15. Natural-Language Objects

系统不建立独立 Entity Knowledge、实体百科、显式 entity ID、实体 registry 或实体 lookup 接口。

对象、别名、指代、外观和关系都作为普通自然语言世界内容存在。观察对象使用与其他角色动作相同的 Simulator → Resolved Turn → Renderer 流程；Renderer 不需要先提出独立 entity proposal，Simulator 也不执行独立 entity validation 或 entity commit。

当对象细节可能影响当前 turn 时，Simulator 自行查询 Simulator Archive 或 Narrative Archive，并像处理其他历史信息一样在自然语言语境中判断是否为同一对象。指代错误或细节不一致属于 Simulator 的普通 semantic failure，不提供通用解决机制。

---

## 16. History

系统保留两种长期原始记录。

### Simulator Archive

保存由时间标记和 canonical world events 组成的 append-only timeline。

回答：

> 实际发生过什么？

### Narrative Archive

保存最终展示给用户的自然语言输出。

回答：

> 当时具体是怎么写的？

两种 archive 都是长期冷历史，不默认放入活动 context。

已经提交的 Simulator Archive 和 Narrative Archive 不支持原地修正。用户发现历史错误时，应使用第 2 节定义的 Parallel Worlds，从错误 turn 之前 fork 新世界。

Simulator Agent 在发现当前信息不足时可以主动查询。

典型能力包括：

```text
grep_simulator_history(query)
grep_narrative_history(query)
```

历史检索属于主动触发的 slow path，而不是每轮固定执行的 RAG pipeline。

多数普通 turn 应当不发生历史 retrieval。

检索无结果、命中冲突记录、需要改写查询或只能获得间接证据时，如何继续处理属于 Simulator 的内部工具循环和语义判断。系统不提供通用检索裁决算法；Simulator 可以继续检索、依据上下文判断或承认未知。

### Turn Transaction

同一 turn 中，Simulator 产生的所有持久变化与 Renderer 最终输出的提交在概念上属于同一条原子事务，包括 Simulator Archive、活动 Simulator State、in-world clock 和 Narrative Archive。

Renderer 完成生成并通过 mechanically observable checks 之前，这些变化都不视为已经提交。提交成功后，它们通过同一个 turn ID 同时生效；提交失败时，系统不得暴露只包含其中一部分的持久状态。

Renderer 的流式输出只要未完整成功结束，该 turn 就视为整体失败。Simulator 变化与 Narrative Archive 均不提交；已经传输到 frontend 的部分文本属于失败 attempt，不构成世界事实、角色实际台词或 Narrative History。frontend 应将其标记为失败输出，不得当作已完成 turn 继续交互。

具体事务实现属于 MVP Technical Design。逻辑上只有整轮全部成功后，Simulator State、两个 Archive 和 in-world clock 才同时生效。

每个成功提交的 turn transaction 同时形成一个可供 Parallel Worlds 使用的 fork boundary。失败或未提交的 attempt 不形成边界。

### Retry and Idempotency

模型生成可以重试，并且不同 attempt 可以产生不同的候选结果；只有最终被选择的结果可以进入 turn transaction。

Runtime 的理想语义为：

* 同一个 turn ID 最多只能成功提交一次。
* 同一个 event ID 不得在 canonical storage 中重复追加。
* 同一个 operation ID 对应的骰子、资源变化或其他有状态操作，因通信失败而重试时不得重复生效。
* frontend 使用同一个 request ID 重发请求时，Runtime 应返回已有结果或继续原有处理，而不是创建新的 turn。
* attempt ID 只标识一次生成尝试，不构成新的世界事件或事务。

Runtime 对自身控制的 canonical storage 提供上述语义。

---

## 17. Simulator State 与 Compaction

Simulator Archive 永久 append-only。Simulator State 同时包含当前 Reality 和各角色当前 cognition；二者不使用独立状态子系统。

活动 Simulator State 采用 epoch 形式：

```text
Compacted State N
+ Time/Event entry 1
+ Time/Event entry 2
+ ...
+ Time/Event entry K
```

正常运行期间只在尾部追加 resolved timeline entries。

不执行短期 compaction。

这样可以：

* 最大化 provider prefix cache 命中。
* 避免频繁重新解释世界历史。
* 减少 compaction drift。
* 保持活动 context 的 append-only 特性。

Runtime 在构造下一轮 context draft 时估算其大小；达到配置的 compaction threshold 就在调用 Simulator 前执行一次 major compaction。threshold 的具体数值属于模型和 provider 配置。

```text
Compacted State N
+ Uncompacted Timeline
    ↓
Compaction
    ↓
Compacted State N+1
```

然后开始新的 append-only epoch。

Compaction 的目标仅为：

> 根据旧 Compacted State 和此后的 canonical events，生成当前仍然成立的最小充分 Simulator State，包括 Reality 和角色 cognition。

例如：

```text
旧状态：
钥匙在桌上。

事件：
香草拿走钥匙。
香草把钥匙交给桂。
桂把钥匙放进抽屉。

新状态：
钥匙在厨房抽屉里。
```

Compaction：

* 不是故事摘要。
* 不负责人物成长总结。
* 不修改 Character Canon。
* 不删除原始 Simulator Archive。
* Runtime 必须记录 compaction 边界的 turn ID、sequence 和当前 `in_world_time`，不要求 Compaction 模型回显。

因此它是一种 archive-backed reconstructible state projection。

---

## 18. Context Strategy

系统不追求将完整 session 放入模型 context。

World Simulator Agent 的 working set 主要由：

```text
当前 Compacted State
+ Uncompacted Timeline
+ 当前相关 Character Canon
+ 与 Events 交错并以当前时间结尾的 TIME 标记
+ 用户本轮输入
```

组成。

额外信息按需查询：

```text
Historical Reality
Narrative History
```

长期历史可以无限增长，而单轮模型 context 仍保持在相对稳定范围。

---

## 19. Model Output Contract

Simulator State、Character Canon 和 archive 内容主要使用自然语言表示。

例如：

```text
香草在前台。
嘉祥正在烤蜂蜜蛋糕。
雨伞在桌上。
```

系统不为整个 RP 世界建立完整 ontology。

第 14 节只定义 Resolved Turn 的语义内容：由计划角色台词、resolved 人物动作和计划旁白组成的有序 presentation beats，以及可选的用户选项；beats 中至少包含一条角色台词。单个用户选项可以使用用户输入语法同时包含对话、动作、情感和 World Events，Renderer 只能修改其显示 label，必须逐字保留其 input。所有由程序消费的模型输出都必须保留确定性解析能力，使 Runtime 能够无歧义地区分内容类型、检查必填内容并拒绝 malformed output。

具体采用 JSON Schema、typed tool output 或其他明确语法暂不决定。该格式只是程序接口，不构成世界本身的表示形式，也不引入独立的“半结构化自然语言”数据模型。

---

## 20. Retry 与 Failure Model

系统只自动处理 mechanically observable failure。

### 自动处理

包括：

* API transient error。
* rate limit。
* malformed model output。
* schema / syntax parse failure。
* 缺少 required field。
* 非法 tool call。

处理方式：

```text
retry / regenerate
+ maximum retry limit
```

网络错误使用 exponential backoff。

### Semantic failure

例如：

* Simulator 因果判断错误。
* cognition 漂移。
* NPC OOC。
* Renderer OOC。
* compaction 漏掉有效状态。

不引入通用 semantic validator。

原因是开放自然语言世界不存在可靠的确定性 semantic validator。

使用另一个 LLM critic 只会增加新的概率判断、延迟和成本。

原则：

> **Auto-retry iff failure is mechanically observable.**

---

## 21. Latency 与模型选择

RP 对交互实时性有较高要求。

正常 turn 的 critical path 应尽量保持为第 11 节定义的 `Simulator Agent → Renderer`。

历史研究型 subagent、复杂检索和其他多 Agent 工作流只能作为少数 slow path 使用。

模型选择应考虑不同错误的长期成本。

Simulator 的错误可能污染未来数十甚至数百轮，因此优先考虑：

* continuity。
* long-context reliability。
* instruction adherence。
* conservative state maintenance。

Renderer 的错误通常只影响当前输出，因此可以更偏向：

* latency。
* style。
* streaming performance。
* cost。

Agent 架构不固定具体模型。

模型能力提升后，可以进一步合并职责。

---

## 22. 系统权威关系

当不同来源对同一内容产生冲突时，按以下职责判断：

```text
Explicit User World Operation = Absolute Reality Override
World Simulator Agent = Simulator State、In-world Time 与 NPC Policy Authority
Simulator Archive = Historical Reality
Renderer = Presentation Authority
Narrative Archive = Narrative History 与角色实际说出的原句
Character Canon = User-editable、Agent-immutable Personality Anchor
```

Renderer 只能表现 Simulator 已经解析并提交的 Resolved Turn。Renderer 生成的额外设定、因果关系或状态变化不会仅因出现在 prose 中而自动成为 Reality；但其最终输出本身会作为该 turn 的 Narrative History 保存。

---

## 23. 长期演进

本设计不假设 World Simulator Agent 与 Renderer 永远必须是两个模型调用。

当前拆分来自当前模型能力下的实际可靠性边界。

如果未来模型能够在自由生成高质量 prose 的同时可靠维护：

* Reality。
* cognition。
* long-term continuity。
* tool use。
* state discipline。

则 Renderer 可以进一步并入 Simulator Agent。

Product Semantics 不因此改变。

长期目标不是维持复杂架构本身，而是：

> **用最少的系统复杂度，可靠地维持一个长期存在、可自由交互的生成式 RP 世界。**

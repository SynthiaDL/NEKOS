# Persistent Generative RP Runtime

## Architecture Design

本文依次描述三个层级：

1. **Product Semantics**
   定义系统向用户提供什么能力，不依赖具体模型、Agent 拆分方式或技术栈。

2. **Agent Architecture**
   定义在当前生成模型能力下，如何组织模型、状态和工具以实现上述能力。

3. **Software Architecture**
   定义当前实现采用的语言、存储方式、程序接口和扩展机制。

上层定义需求，下层提供实现。下层可以替换，不应反向改变上层语义。

---

# Part I. Product Semantics

## 1. 产品目标

本系统是一个面向长期角色扮演的生成式文本世界运行时。

核心目标是长期维持一个连续、可交互、开放状态空间的 RP 世界。

系统首先保证：

> **昨天真正发生过的事情，今天仍然成立。**

系统不以自动生成具有固定大纲的文学作品为首要目标。故事主要来自用户、角色和世界长期互动形成的 emergent narrative。

第一阶段产品形态更接近：

> 开放输入、动态选项、无图的生成式 Galgame / 轻小说 RP / 安科世界。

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

---

## 3. Character Knowledge

角色只能依据自己实际知道的信息行动。

系统应区分：

* 客观世界事实。
* 多人共同知道的事实。
* 各角色独立知道、相信或怀疑的事实。
* 用户已经通过叙事得知的事实。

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

人物经历可以影响当前行为，但核心 Character Canon 与会话经历应保持概念上的区分。

若未来支持长期 personality evolution，应作为独立、显式功能实现。

---

## 5. 用户输入

用户可以通过自然语言扮演自己的角色，也可以直接修改世界。

两者语义不同。

### 角色输入

```text
嘉祥：外面是不是下雨了？
```

表示嘉祥说出了这句话。

它不会自动使外面开始下雨。

### 世界操作

```text
*窗外开始下起大雨。*
```

表示用户直接向世界引入该变化。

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
[让香草帮忙称材料]
[继续制作蜂蜜蛋糕]
[去前台看看]
[自由输入……]
```

这些选项不是预定义剧情分支，而是当前状态下合理的输入建议。

选择：

```text
[继续制作蜂蜜蛋糕]
```

等价于表达高层意图：

```text
嘉祥继续制作蜂蜜蛋糕。
```

用户不需要亲自掌握角色本人已经拥有的专业知识。

例如嘉祥会制作糕点，因此用户无需真实学习多年糕点制作才能进行对应场景。

动态选项的主要作用包括：

* 降低日常 RP 的输入负担。
* 告知用户当前世界存在的可交互 affordance。
* 允许用户使用较高层次的行为抽象。

第一版不提供自动剧情快进。

---

## 7. Entity Encyclopedia

用户可以主动“仔细观察”世界中的对象。

例如：

```text
仔细看看香草今天的连衣裙。
```

系统可以首次具体化此前没有定义的细节：

```text
香草今天穿着一条奶油白色连衣裙。
裙摆到膝盖附近。
领口有细小蕾丝。
腰间系着蓝色窄缎带。
袖口各有两颗白色纽扣。
```

一旦某个细节已经确定，以后再次观察时必须保持一致。

对象无需在第一次出现时拥有完整定义。细节可以按需逐渐具体化。

因此世界中的对象具有 lazy materialization 特性：

```text
存在
↓
普通观察
↓
仔细观察
↓
更专业或更局部的观察
```

已经固定的实体知识可以长期保存，即使完整 RP 历史已经达到百万 token 级别，也不需要将所有实体细节持续放入活动上下文。

用户可以直接定义或修改允许修改的实体细节。

---

## 8. Historical Recall

用户可以询问长期历史中实际发生过的事情，即使相关内容已经不在当前活动上下文中。

例如：

> “之前海边那次，香草是不是也在场？”

系统应能够从长期历史中恢复对应事实，而不是依赖当前上下文猜测。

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

---

## 10. 程序化规则与子游戏

世界可以临时进入由程序规则控制的局部系统。

例如：

* D&D combat。
* 安科骰子。
* RNG。
* 经济模拟。
* NPC schedule。
* pathfinding。
* 时间系统。

例如 RP 中七只猫娘和其他角色可以直接开始一局 D&D。

D&D 内部的攻击、伤害、行动顺序由 D&D rules subsystem 决定，而外层 RP 世界仍然继续维护：

* 谁在玩。
* 谁掷出了什么骰子。
* 谁因为骰点低而产生什么反应。
* 游戏结束后角色之间发生了什么。

整个 RP 世界不需要因为局部规则系统的存在而整体结构化。

---

## 11. Presentation

正常情况下，用户主要看到自然语言 RP 内容，而不是内部状态。

系统内部可以拥有：

* 用户不知道的事实。
* 某些角色不知道的事实。
* 状态记录。
* 历史档案。
* 实体知识。

这些信息只有在叙事、观察、查询或用户显式检查时才展示。

未来若加入 GUI，也可以允许用户查看世界状态、历史或 debug 信息，但这不是默认 RP 体验。

---

# Part II. Agent Architecture

## 12. 当前模型能力下的核心假设

理想情况下，一个足够可靠的单模型 Agent 可以同时：

* 维护世界现实。
* 维护角色认知。
* 决定角色行为。
* 主动查询历史。
* 调用规则工具。
* 生成用户选项。
* 输出高质量角色台词和旁白。

如果这种模型足够稳定，那么整个系统理论上可以收缩为：

```text
Agent
↕
World / History / Entity / Capability Tools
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

## 13. World Simulator Agent

World Simulator Agent 是开放世界语义的最终 authority。

它回答：

> 世界实际上发生了什么，以及角色接下来合理地会做什么？

职责包括：

* 维护当前 Reality。
* 根据时间和环境自主产生世界事件。
* 处理用户明确进行的世界修改。
* 维护各角色 cognition。
* 根据角色 cognition 和 Character Canon 决定 NPC 行为与台词语义。
* resolve 用户和 NPC 的行为结果。
* 生成用户可选行动建议。
* 主动查询历史和实体知识。
* 调用程序化 Capability。
* 在必要时执行 world-state compaction。

角色意图与实际结果可以在 Agent 内部区分：

```text
香草试图拿起箱子。
箱子太重。
香草没有搬动箱子。
```

这种 intention / consequence 区分属于世界模拟内部逻辑，不要求暴露为独立 Agent 组件。

---

## 14. Cognition

Simulator 维护每个角色的独立 cognition。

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

Simulator 内部可以根据当前场景、位置和感知关系，只加载当前相关的 cognition working set。

因此长期 RP 更接近 locality + sparse retrieval，而不是依赖 full-context attention。

---

## 15. Renderer

Renderer 是 presentation layer。

它回答：

> 已经确定的这一轮世界变化应该怎样自然地呈现给用户？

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

Renderer 可以产生不会影响后续因果的瞬时表现：

```text
香草的尾巴尖轻轻动了一下。
```

但不能自行建立 persistent fact。

例如若 Simulator 没有确认香草拿着咖啡杯，Renderer 不应为了画面自然写：

```text
香草放下手里的咖啡杯。
```

Renderer 的错误应尽量局限于当前表现，而不反向污染世界事实。

---

## 16. Entity Knowledge

实体细节独立于活动 World State。

系统维护长期 Entity Knowledge，用于保存已经固定的对象细节。

实体细节采用 lazy materialization：

```text
lookup(entity)
        │
        ├─ 已存在 → 返回
        │
        └─ 不存在 → Renderer 生成 canonical description
                         ↓
                       保存
```

实体描述本身可以直接作为 canonical natural-language description，不需要再从 prose 反向解析为结构化状态。

Entity Knowledge 默认不进入 Simulator context。

只有当：

* 用户观察该实体。
* Simulator 的因果判断需要该细节。
* Renderer 需要保持既有描述一致。

时才主动查询。

---

## 17. History

系统保留两种长期原始记录。

### Simulator Archive

保存 canonical world events。

回答：

> 实际发生过什么？

### Renderer Archive

保存最终展示给用户的自然语言输出。

回答：

> 当时具体是怎么写的？

两种 archive 都是长期冷历史，不默认放入活动 context。

Simulator Agent 在发现当前信息不足时可以主动查询。

典型能力包括：

```text
grep_simulator_history(query)
grep_renderer_history(query)
lookup_entity_detail(key)
```

历史检索属于主动触发的 slow path，而不是每轮固定执行的 RAG pipeline。

多数普通 turn 应当不发生历史 retrieval。

---

## 18. Simulator State 与 Compaction

Simulator Archive 永久 append-only。

活动世界状态采用 epoch 形式：

```text
Snapshot N
+ Event 1
+ Event 2
+ ...
+ Event K
```

正常运行期间只在尾部追加 resolved events。

不执行短期 compaction。

这样可以：

* 最大化 provider prefix cache 命中。
* 避免频繁重新解释世界历史。
* 减少 compaction drift。
* 保持活动 context 的 append-only 特性。

当活动 context 达到较大阈值后，执行一次 major compaction：

```text
Snapshot N
+ Events
    ↓
Compaction
    ↓
Snapshot N+1
```

然后开始新的 append-only epoch。

Compaction 的目标仅为：

> 根据旧 snapshot 和此后的 canonical events，生成当前仍然成立的最小充分状态。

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

因此它是一种 recoverable compression。

---

## 19. Context Strategy

系统不追求将完整 session 放入模型 context。

World Simulator Agent 的 working set 主要由：

```text
当前 Snapshot
+ 当前 epoch 的新增 Events
+ 当前相关 Character Canon
+ 当前相关 cognition
+ 用户本轮输入
```

组成。

额外信息按需查询：

```text
Entity Knowledge
Historical Reality
Narrative History
Capability
```

长期历史可以无限增长，而单轮模型 context 仍保持在相对稳定范围。

---

## 20. Capability

程序化规则作为 Simulator Agent 的工具存在。

例如：

```text
Simulator Agent
      ↓
D&D Capability
      ↓
d20 = 17
damage = 6
      ↓
Simulator Agent
      ↓
香草角色的攻击命中了哥布林。
哥布林受伤，但仍然能够行动。
```

Capability 在自身规则域内拥有确定性 authority。

原则：

> 能被可靠程序化求解的局部问题交给程序；开放语义长尾留给 Simulator。

---

## 21. Model Output Contract

World State、cognition 和 Entity Knowledge 主要使用简单自然语言表示。

例如：

```text
香草在前台。
嘉祥正在烤蜂蜜蛋糕。
雨伞在桌上。
```

系统不为整个 RP 世界建立完整 ontology。

对于需要由程序解释的模型输出，可以使用有限、明确的格式约束。

例如：

```text
WORLD_EVENT ...
NPC_ACTION ...
NPC_SPEECH ...
USER_OPTION ...
```

这些格式的目的仅为：

* 降低模型输出歧义。
* 允许程序判断 syntax 是否正确。
* 区分不同类型的模型结果。

具体格式属于实现细节，不构成世界本身的表示形式。

---

## 22. Retry 与 Failure Model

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

Capability 有确定性 ground truth 时，可以检查其负责范围内的结果。

---

## 23. Latency 与模型选择

RP 对交互实时性有较高要求。

正常 turn 的 critical path 应尽量保持为：

```text
Simulator Agent
↓
Renderer
```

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

# Part III. Software Architecture

## 24. Runtime

当前推荐使用：

```text
Rust 2024
Tokio
Axum
Reqwest
Serde
tracing
```

Rust Runtime 负责：

* session orchestration。
* Simulator Agent 调用。
* Renderer 调用。
* cognition management。
* archive management。
* Entity Knowledge。
* model provider routing。
* capability routing。
* User Interface 接入。
* usage accounting。

Agent 架构中的逻辑职责不对应固定进程。

---

## 25. Canonical Data Storage

RP 的主要 canonical 数据以自然语言文本形式保存。

Filesystem 负责保存：

```text
sessions/<id>/
├── world/
├── cognition/
├── simulator_archive/
├── narrative_archive/
├── entities/
├── characters/
└── config/
```

主要数据操作包括：

* append。
* sequential read。
* grep。
* snapshot replacement。
* archive。
* entity lookup。

文本文件是 canonical source of truth。

---

## 26. Metadata Storage

SQLite 用于 control-plane metadata。

例如：

* user ID。
* session ID。
* session folder。
* created / last active timestamps。
* frontend mapping。
* model provider。
* model API usage。
* input tokens。
* cached tokens。
* output tokens。
* cost。
* latency。
* plugin metadata。

SQLite 不作为 RP 世界事实 authority。

其并发能力足以覆盖预期规模。

若未来达到需要分布式数据库的规模，可以替换 metadata backend，而不改变 RP 数据语义。

---

## 27. Model Provider Adapter

Runtime 通过统一接口访问模型提供商。

例如：

```text
OpenAI
Gemini
Anthropic
OpenAI-compatible API
```

Provider Adapter 处理：

* request mapping。
* streaming。
* tool calling。
* reasoning settings。
* usage。
* cached token accounting。
* provider-specific error handling。

Simulator Agent 与 Renderer 可以选择不同模型，也可以使用同一个 Provider。

Provider 属于计算后端，不属于 RP 逻辑架构。

---

## 28. User Interface Adapter

所有用户入口在程序架构上都视为 User Interface。

例如：

```text
Web GUI
QQ / OneBot
CLI
Discord
其他聊天平台
```

Runtime 不理解 QQ、Discord 或 GUI 的具体协议。

Adapter 将外部输入转换为统一请求，并将 Renderer 输出转换为平台对应的表现形式。

同一个 session 可以从多个 frontend 访问。

---

## 29. Capability Plugin

Capability Plugin 为 Simulator Agent 提供额外计算能力。

例如：

```text
D&D engine
Dice / RNG
经济模拟
Python simulation worker
未来物理模拟
```

官方高性能 Capability 可以直接作为 Rust crate in-process 运行。

第三方、不可信或跨语言 Capability 可以运行在独立进程。

---

## 30. 可序列化扩展边界

Model Provider、User Interface 和 Capability 的外部接口数据应设计为：

* serializable。
* versioned。
* semantics-defined。
* owned。

这样同一逻辑接口既可以使用进程内实现，也可以使用跨进程实现。

可能的 transport 包括：

```text
in-process call
stdio
Unix socket
WebSocket
HTTP
gRPC
```

具体 transport 属于实现选择。

不要求 Simulator Agent 与 Renderer 之间使用 IPC。

第三方扩展不依赖 Rust ABI。

---

## 31. 逻辑架构与软件架构的关系

逻辑架构：

```text
User
 ↓
World Simulator Agent
 ↓
Resolved Turn
 ↓
Renderer
 ↓
User
```

软件架构：

```text
                 User Interfaces
                       │
                       ▼
                  Rust Runtime
               ┌───────┼────────┐
               ▼       ▼        ▼
          Model APIs  Storage  Capabilities
```

两者描述不同问题。

逻辑架构回答：

> RP 世界如何产生和维持？

软件架构回答：

> 当前程序如何部署、存储和扩展？

二者不应混为一谈。

---

# 32. 系统权威关系

最终的数据权威可以概括为：

```text
World Simulator Agent
= Reality + Cognition + NPC Policy Authority

Renderer
= Presentation Authority

Entity Knowledge
= Persistent Object Description

Simulator Archive
= Historical Reality

Renderer Archive
= Narrative History

Character Canon
= Immutable Personality Anchor

Capability
= Local Deterministic Authority
```

模型输出不会因为出现在最终 prose 中自动成为世界事实。

---

# 33. 长期演进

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

同样，Rust、SQLite、Filesystem 或具体 Provider 都属于可替换的实现选择。

长期目标不是维持复杂架构本身，而是：

> **用最少的系统复杂度，可靠地维持一个长期存在、可自由交互的生成式 RP 世界。**

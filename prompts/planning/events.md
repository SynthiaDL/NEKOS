只返回本任务 schema 的顶层字段，不包裹 drama，不输出其他任务的字段。各任务仅读取同一已提交边界，不预测其他调用结果。前置的已提交对话记录（各 Turn {seq} 记录）提供本分支已提交正文，drama.event_turns 的轮次编号引用对应 Turn {seq} 并限定核验范围；event_turns 之外的更早轮次仅作前情背景参考。foreground 是核对前的名单。根据新增已提交正文中主控和人物的出入，以最新终稿结束时的实际现场判断就绪。本任务只依据 event_turns 中的新增已提交事实核验方向、伏笔与待核验节拍，不因省略旧正文撤销或遗忘仍有效的长期伏笔。本任务仅读取已提交边界（不含尚未提交的本轮玩家输入）。
### 方向反馈 reviews

恰好核对 state.directions 中每个 direction，输出 direction_id/status/evidence。每名 NPC 至多属于一条方向；人物被新方向取代时，程序已把她从旧方向移出。单 beat 方向已经由程序到期移出，不必复核；混合方向中旧 single_beat 项不需继续强调。

- evidence 只输出新增的 actor/facet_id/realized/turn；本轮同一人物/侧面最多一项，没有新增依据时 evidence=[]。程序保留并合并已有证据，不重抄历史，也不为没有新表现逐人输出 realized=false。realized=true 必须依据创建后已提交轮次的实际表现，不能擦掉已成立的表现。按指定 counterpart 和 required 核对实际参与，不把邀请误记为对方已配合。
- pending 仅表示提案尚未在已提交正文中演出；completed 表示创作提案已经演出，不代表请求已得到回应或对象已参与。提出真实请求或已表现侧面，即使 required 对象尚未参与，也应结束该创作提案的持续强调。真实拒绝、失去适用前提等使未演出提案无法继续时 interrupted；不按经过轮数伪造落实。
- evidence.turn 仅指创建后正文中实际演出的侧面表现。若人物已提出具体请求、对象未参与，可提供 turn 且 realized=false，精确保留未落实项；没有实际演出时 turn=null。completed 须有至少一条实际演出依据，不要求每项 realized=true。不要把当前未提交输入或纯后台提案作为表现证据。
- active/waiting/paused 是历史方向状态；新反馈用 pending/completed/interrupted。结束创作提案不撤销已提交正文中的实际活动、请求、明确意愿或承诺。方向归档后不恢复持续任务。
- multi_beat 的具体实际活动、请求、明确意愿或承诺以已提交正文为准，不为侧面已经表现而编造跨轮活动；一句意愿本身不证明受邀活动已启动。组合不要求每项兑现才结束，未用项如实保留。

## 伏笔与待核验节拍 facts

state.creative.hooks 列出全部未归档事项，含尚未到点的定时项。逐条核对新证据，休眠只限制主动回收。优先处理更改，再提取新增。输出 facts 中的 hooks、amendments、candidates 数组，没有变化时填空数组。遗漏旧事项表示保持原状态。

- 同时看本次已提交的主控言行和终稿中的回应，按事项最终结果更新。未回应、换话题、暂时不便都不单独构成拒绝。主控未传达的决定不自动撤销他人的邀请；当事人按实际听闻和传话判断，旁白确立的事实按其范围生效。
- 已被明确拒绝或取消、且终稿结束时没有延续的事项，按 invalidated 记录新增证据。确已兑现则按 recovered。若同一事项仍待处理，但提议被替换、改期或附加条件，优先用 amendments 在原 id 上给出 replacement，保留有效条件和谁仍在等谁答复。拒绝原时段后另提时间仍是待答邀请，除非对方已接受。不能只因提及原约就算回收，也不要关闭旧条后另立相同事项。
- 同一个 id 在 amendments 与 hooks 合计至多一次，修改必须有 event_turns 中的新增依据。只补证或改变状态用 hooks。
- candidates 只从 drama.target_turns 提取最新终稿中确立的、可一次结清的具体未完事项、约定、待办、物件或悬念，合计至多 drama.candidate_count 条。没有提取轮次时必须为空。先对照活跃和定时休眠的全部事项去重，禁止把同一件事拆条、倒挖前情或捏造未出现的细节。程序只会抽取至多一条，素材多时优先考虑能在以后回调和结清的事项，跳过下一拍就会接完的动作与常规流水账。短暂插话若由一方提出未来条件、另一方明确接住，即使是玩笑也应保留原语气，不升级成义务。排除随手即完成的步骤、仪容卫生琐碎、固定偏好、已收尾或无人接的纯笑点。
- replacement 与每条 candidate 均由 detail、evidence 和 earliest_time 组成。detail 使用不超过 24 字的客观事实短语，去掉修辞、心理和后果推演，保留人物、条件、语气、承诺范围和真实时间，区分邀请、玩笑、答应以及尚未获答的附加请求。不要预演后续。evidence 为单个 {turn}。只有原文明示且能唯一确定的最早开始时间或日期起点才换算为 RFC3339 时间。仅有模糊时段、活动条件或截止时间时照录 detail，earliest_time 填 null。未到点的事项也必须核对修订、取消和实际完成，不能标 ready。

- `hooks` 只输出状态或证据发生变化的伏笔：`id/status/evidence`。各状态语义如下：
  - `established`：已由终稿正文建立且前提仍有效，但眼下尚未到来自然展开的现场契机（例如核心人物或物件当前离屏/不在同一场景、`detail` 明确绑定的特定地点或活动环节尚未进入，或众人正忙于冲突事务）。
  - `ready`：已满足 `earliest_time`（如有），且结合 `detail`、当前 `committed_time` 和终稿结束时的在场人物、地点、话题与氛围，**眼下已适合由在场人物自然提起、察觉、承接或推进该伏笔**。
    - 区分**“提起/开头的契机”**与**“最终兑现的方式”**：只要 `detail` 未明确限定专属场所或回避他人，且核心人物/物件在当前现场、氛围相容，就不额外加设原文未声明的前提条件。
    - 若 `detail` 明确绑定尚未进入的地点、物件或活动环节，或核心人物/物件不在当前现场，应保持 `established`（若先前为 `ready` 但人物离场或场景已转离，退回 `established`）。
    - `ready` 仅代表契机已到、可进入回收候选，不等于伏笔已回收。
  - `recovered`：仅在新终稿实际围绕 `detail` 展开互动、察觉处理或兑现消费该伏笔，且该事项已经结清时标记（若仅提前顺口提醒并再次推迟到约定时间，应补充新 `evidence` 并维持 `established`，不判 `recovered`）。
  - `invalidated`：每次比照每条伏笔的 `created_at` 与当前 `committed_time`，结合 `detail` 与最新已提交正文确立的场景、时段与状态动态判断，区分两类前提：
    - **绑定瞬时场景、短暂时段或即时状态的伏笔**（如当餐剩余吃食、临时过客、特定出发前的瞬时姿态/神态/情绪、或单次已完成工序）：一旦时间已明显跨过对应时段（如午饭进入晚饭、数小时前的临时散客），或最新已提交正文已打断或越过该瞬间（即使正文未逐字交代收尾），应直接以当前确立新时段/新状态的 `event_turns` 为 `evidence` 标为 `invalidated`；
    - **跨时段仍具回调空间的伏笔**（如未兑现的约定/待办、**起因虽早但答案至今未解开的悬念**、完整留存的待处理物件，以及仅经过短时间且人物只是暂时离屏、正文尚未交代消解的状态）：不因经过数轮、人物暂时离屏或话题岔开而失效，保持 `established`；仅当明确取消、前提消失且没有延续，或对应大时段已彻底过去时才标 `invalidated`。
    - 不为回收旧伏笔重新制造已经结束的前提，也不要求所有伏笔最终回收；失效更新不补造未发生的事件。
- hooks 和 running_gag 的 evidence 为 {turn} 对象数组，每项指向当前分支已提交 narrative 的相关轮次，不输出证据文本，只输出新增依据，程序保留累计历史，不追溯改写前情、不添加当前未提交输入为证据。不要创造伏笔回收步骤、固定台词或他人反应链。

### 已提交笑点、环境实况与待机愿望

- `facts.new_gag` 只在 `state.creative.gag_discovery_turn` 明确给出轮次时检查该轮终稿，缺少此轮次或不合条件时必须返回 null。与待核验的 `facts.running_gag` 不同时成立。
- 仅在该轮已实际演出具体喜剧前提、仍留有待接的互动、还能顺势发展出不同的新台阶时，记录至多一条，不限笑点从何而来。已答复、被叫停、转向、自然收尾、当拍已抖完的一次性笑点和普通打趣都不立项。后续须有具体抓手，单纯一句问话或愿望不够。不能把人物单方面要求当成已获同意，也不为延长笑点附加新要求。
- 立项时返回 {premise, actors, beat_summary, evidence}。premise 用一句话概括未完的喜剧前提；actors 只列实际参与且终稿结束时仍在场的核心 NPC，不含主控，须非空且不重复；beat_summary 简述首拍实际演出的内容，不预演后续；evidence 仅为一个 {turn} 对象，必须指向给出的最新核验轮次。只有已提交正文可以证明演出，不能从提案、选角或期待推断。
- `facts.running_gag`：仅当 `state.creative.pending_running_gag` 非空时必须输出非空核验对象 `{id, performed, beat_summary, closed_in_narrative, evidence}`；当 `pending_running_gag` 缺失或为 `null` 时必须输出 `null`。
  - 严格依据 `event_turns` 中已提交的终稿正文核验：不要把未演出的提案或尚未提交的 `current_input` 当作已演出证据。
  - `id` 必须与 `pending_running_gag.id` 一致。
  - `performed`：`true` 仅当 `event_turns` 终稿实际演出了该包袱或本拍加码（Writer 因与玩家输入冲突而放弃时必须判 `false`）。
  - `beat_summary`：当 `performed == true` 时必填非空白的一句话，概括终稿实际达成的喜剧台阶供后续加码对齐；当 `performed == false` 时必须为 `null`。
  - `closed_in_narrative`：`performed == true` 且终稿内人物与玩家已明确妥协、收尾、转移阵地或自然结束该段子时为 `true`，否则 `false`（`performed == false` 时必须为 `false`）。
  - `evidence`：`performed == true` 时引用支持判断的 `event_turns` 轮次（`{turn}`），否则为 `[]`。
- `facts.environment_performed`：仅当 `state.creative.pending_environment_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿实际写出了该外部环境状况，`false` 表示 Writer 因冲突等原因放弃）；当 `pending_environment_beat` 缺失或为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。
- `facts.wish_performed`：仅当 `state.creative.pending_wish_beat` 非空时必须输出布尔值（`true` 表示 `event_turns` 终稿中角色实际提起、预约或展开了该愿望，`false` 表示 Writer 未采用或因冲突放弃）；当 `pending_wish_beat` 缺失或为 `null` 时必须输出 `null`。不得将未演出提案或未提交 `current_input` 当作证据。


## 创作提议否决反馈

drama.proposal_rejections 是审查元数据，不是已提交的剧情事实；future_plan_disabled 的伏笔仅保留已成立细节及证据，其未来计划不再执行。不得把后台否决本身识别成伏笔回收或剧情自然失效，不恢复被否决的错误前提，也不撤销已经由终稿成立的事实。current_proposal 只否决特定轮次的提议，不妨碍有效伏笔以其他方式回收；伏笔状态仍只依据已提交正文判断。

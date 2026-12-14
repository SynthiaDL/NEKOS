# 自定义场景与设定入门

NEKOS 默认内置了《NEKOPARA》La Soleil 的猫娘日常设定与场景，引擎的节奏与互动调度本身面向**多角色日常群像 / 轻喜剧**体验。在此基础上可以做两件事：花几分钟编写同世界观的新开局场景（第 1–2 节），或替换整套配置、角色目录与提示词包以迁移到其他日常群像题材（第 3 节）。

---

## 1. 场景放在哪里？如何被发现？

启动 NEKOS 时，程序会自动扫描 `runtime.toml` 同级的 `scenes/` 目录中的 `.toml` 文件（查看内置场景简介见 [scenes/README.md](../../scenes/README.md)）：

- 输入 `:scene list` 即可实时扫描并列出 `scenes/` 下所有可用场景文件；
- 输入 `:session new <场景id>` 会实时读取对应 `.toml` 文件，将其内容作为不可变快照写入新存档；
- 如果场景文件放在其他路径，也可以直接通过文件路径开新档：
  ```text
  :session new --file /path/to/my-scene.toml
  ```

---

## 2. 编写一个自定义场景（`.toml`）

最快的办法是复制一份内置场景 [scenes/la-soleil-friday.toml](../../scenes/la-soleil-friday.toml)，保留文件顶部的 `version` 字段不变（具体当前版本号以内置场景文件为准），然后修改其余四个内容字段：

```toml
# version = <保持与所复制内置场景一致>
id = "my-rainy-afternoon"
title = "雨后的咖啡馆午后"
initial_time = "2026-09-06T14:30:00+09:00"
context = """
### 时间：2026-09-06T14:30:00+09:00

[这里写已经成立的地点布局、天气、谁在哪里、正在做什么……]
"""
```

编写时有 **四条规则** 需要注意：

1. **字段严格匹配**：文件内只能保留上述五个字段（不能多写未知键），且 `:session new <场景id>` 匹配的是文件里的 `id` 字段（建议与文件名保持一致）。
2. **时间必须严格一致**：`initial_time` 必须使用标准 RFC 3339 带时区格式；如果 `context` 第一个非空行写了 `### 时间：…` 标题，其中的时间戳必须与 `initial_time` **逐字符一致**，否则加载时会直接报错。
3. **`[方括号旁白]` 是背景事实，不是第一轮台词**：把初始环境、角色位置和前情写在方括号中，模型会将其理解为“开局前已经成立的状态”，而不是第一轮现场朗读的旁白。
4. **修改场景文件即时生效且不污染旧档**：每次 `:session new <场景id>` 或 `:session new --file <路径>` 都会从磁盘实时读取最新 `.toml` 内容并把快照固化到新存档中——你可以直接修改同一个场景文件再用原 `id` 开新档，无需改名或重启；已经创建的旧存档及其分叉则会继续保留建档时的原始场景快照，不会穿帮。

---

## 3. 进一步定制角色或迁移世界观（进阶）

在现有《NEKOPARA》世界里增减角色改动相对局部；如果想**整体迁移到另一套作品或原创日常群像世界观**，则相当于替换一整套设定、角色目录与提示词包（由于提示词与默认模型高度磨合，换题材后通常还需要试跑微调）。

启动期的跨组件一致性校验会自动检查所有配置引用是否对齐，更换或调整角色时请同步检查以下四块文件：

1. **主角与 NPC 名单**：
   - 主控角色默认值在 [runtime.toml](../../runtime.toml) 的 `player_character`（游玩中也可随时用 `:player <名字>` 临时切换）；
   - NPC 名单在 [planning.toml](../../planning.toml) 的 `[planner].characters` 与 [review.toml](../../review.toml) 的 `[repetition].actors`；
   - 如果 `counterpart_selection` 或 `wish.partner_selection` 启用了 `core_partner_bias`，需同步更新两处的 `partner_pairs`（或改为 `mode = "uniform"`）。
2. **世界观与各类提示词（`prompts/`）**：
   - 共享人物核心指南位于 [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)，人物声线与原作示例位于 [prompts/nekopara-expression-style-guide.md](../../prompts/nekopara-expression-style-guide.md)（均由各配置文件中的 `instructions_files` 按需显式引用）；编写人物指南应多写“**在什么条件下角色倾向如何行动**”，少写每轮必演的死板模板或堆砌孤立禁令。
   - **不要只改人物指南**：建议选项提示词（[prompts/nekopara-options.md](../../prompts/nekopara-options.md)）、愿望生成提示词（[prompts/planning/wish-generation.md](../../prompts/planning/wish-generation.md)）以及 `prompts/review/` 中题材或名册专属的审校文件（如 `self_reference.md`、`argon-expression-rules.json`）也带有《NEKOPARA》、猫娘或具体角色设定。整体迁移世界观时，建议在 `prompts/` 内搜索原作品名与原角色名逐一清理替换，避免游玩时串出旧设定。
3. **角色侧面、特质与关系目录（须与名册同步）**：
   - [prompts/drama-facets.json](../../prompts/drama-facets.json)：普通选角抽取的角色侧面与喜剧资格（同时同步更新 [planning.toml](../../planning.toml) 中的 `strong_coupling_allowed_facets`）；
   - [prompts/drama-characterizations.json](../../prompts/drama-characterizations.json)：角色局部特质与关系表达候选。逐条标明动机能否由本人主动发起。例如可以主动提议比赛，接受邀请则必须有人先发出邀请。独立关系仍需要填写现场依据。
   - [prompts/relationship-groups.json](../../prompts/relationship-groups.json)：独立关系动机组。
   - 如果只想先换角色名单试跑，可将 `drama_designer` 与 `relationship_characterizations` 设为 `enabled = false`——已关闭的可选功能会跳过外部目录加载与名册/搭档校验；等准备启用时再补齐对应目录并与名册对齐即可。
4. **审校项与表达控制规则（按题材与名册同步）**：
   - 如果换成非猫娘题材，可在 [review.toml](../../review.toml) 中移除或替换 `self_reference` 审校项——**注意若移除或改名，必须同步删除或修改 [runtime.toml](../../runtime.toml) 中对应的 `[audits.*]`**；
   - 若启用了 `[repetition]` 或 `[[expression_tasks]]`，需同步更新 `actors` / 规则集中的角色名（及 `writer_model`）；将它们设为 `enabled = false` 时会跳过外部规则集、提示词与名册校验。

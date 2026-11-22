# 自定义场景与设定入门

NEKOS 默认内置了《NEKOPARA》La Soleil 日常场景，但引擎本身并不写死特定题材——你可以轻松编写新的开局场景，也可以进一步替换角色名单和人物提示词来打造自己的世界。

---

## 1. 场景放在哪里？如何被发现？

启动 NEKOS 时，程序会自动扫描 `runtime.toml` 同级的 `scenes/` 目录中的 `.toml` 文件（查看内置场景简介见 [scenes/README.md](../../scenes/README.md)）：

- 输入 `:scene list` 即可看到 `scenes/` 下所有可用场景和已导入数据库的场景；
- 输入 `:session new <场景id>` 会自动读取并导入该场景开启新存档；
- 如果场景文件放在其他路径，也可以在 REPL 里手动导入：
  ```text
  :scene load /path/to/my-scene.toml
  :session new my-scene-id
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

编写时有 **三条规则** 需要注意：

1. **时间必须严格一致**：`initial_time` 必须使用标准 RFC 3339 带时区格式；如果 `context` 第一个非空行写了 `### 时间：…` 标题，其中的时间戳必须与 `initial_time` **逐字符一致**，否则加载时会直接报错。
2. **`[方括号旁白]` 是背景事实，不是第一轮台词**：把初始环境、角色位置和前情写在方括号中，模型会将其理解为“开局前已经成立的状态”，而不是第一轮现场朗读的旁白。
3. **修改已导入的场景**：场景在首次 `:session new` 或 `:scene load` 时会写入数据库，且数据库要求场景 `id` 全局唯一（对已存在的 `id` 再次执行 `:scene load` 会报冲突错误）。如果你修改了场景内容，请更换一个新的 `id` 再导入或开新档。

---

## 3. 进一步定制角色与世界观（进阶）

如果你想在现有世界增加角色，或者完全换成另一套作品/原创角色，需要同步调整以下文件（启动期的跨组件名册一致性校验会自动检查所有引用是否对齐）：

1. **主角与 NPC 名单**：
   - 主控角色默认值在 [runtime.toml](../../runtime.toml) 的 `player_character`（游玩中也可随时用 `:player <名字>` 临时切换）；
   - NPC 名单在 [planning.toml](../../planning.toml) 的 `[planner].characters` 与 [review.toml](../../review.toml) 的 `[repetition].actors`；如果启用了 `core_partner_bias`，需同步更新 `counterpart_selection` 与 `wish.partner_selection` 两处的 `partner_pairs`。
2. **人物与世界观指南**：
   - 共享人物指南位于 [prompts/nekopara-shared-sequence-guide.md](../../prompts/nekopara-shared-sequence-guide.md)（被各配置文件中的 `instructions_files` 显式引用）。
   - 编写好的人物指南应多写“**在什么条件下角色倾向如何行动**”，少写每轮必演的死板模板或堆砌孤立禁令。
3. **角色侧面与特质目录（启用 Drama / 关系系统时须与名册同步）**：
   - [prompts/drama-facets.json](../../prompts/drama-facets.json)：普通选角抽取的角色侧面与喜剧资格（同时同步更新 [planning.toml](../../planning.toml) 中的 `strong_coupling_allowed_facets`）；
   - [prompts/drama-characterizations.json](../../prompts/drama-characterizations.json)：角色局部特质与关系表达候选；
   - [prompts/relationship-groups.json](../../prompts/relationship-groups.json)：独立关系动机组。
   - 若完全替换为另一套角色名单，必须同步更新上述目录中的角色名（或显式关闭 `drama_designer` / `relationship_characterizations`），否则启动时会直接报未知角色错误。
4. **审校项与口癖规则（按题材与名册同步）**：
   - 如果换成非猫娘题材，可在 [review.toml](../../review.toml) 中移除或替换 `self_reference` 审校项——**注意若移除或改名，必须同步删除或修改 [runtime.toml](../../runtime.toml) 中对应的 `[audits.*]`**；
   - [review.toml](../../review.toml) 中声明的 `[[expression_tasks]]` 规则集里的 `speakers` 同样受名册校验约束：更换角色名单时，请同步替换规则集中的角色名，或同时从 [review.toml](../../review.toml) 与 [runtime.toml](../../runtime.toml) 移除该表达任务。

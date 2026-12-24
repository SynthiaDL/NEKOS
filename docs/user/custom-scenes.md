# 自定义场景与设定入门

NEKOS 配套作品包提供《NEKOPARA》La Soleil 的猫娘日常设定与场景，引擎的节奏与互动调度本身面向**多角色日常群像 / 轻喜剧**体验。在此基础上可以做两件事：花几分钟编写同世界观的新开局场景（第 1–2 节），或替换整套配置、角色目录与提示词包以迁移到其他日常群像题材（第 3 节）。

---

## 1. 场景放在哪里？如何被发现？

启动 NEKOS 时，程序会自动扫描当前作品指定的场景目录中的 `.toml` 文件（查看内置场景简介见 [content/nekopara/scenes/README.md](../../content/nekopara/scenes/README.md)）：

- 输入 `:scene list` 即可实时扫描并列出 `scenes/` 下所有可用场景文件；
- 输入 `:session new <场景id>` 会实时读取对应 `.toml` 文件，将其内容作为不可变快照写入新存档；
- 如果场景文件放在其他路径，也可以直接通过文件路径开新档：
  ```text
  :session new --file /path/to/my-scene.toml
  ```

---

## 2. 编写一个自定义场景（`.toml`）

最快的办法是复制一份内置场景 [content/nekopara/scenes/la-soleil-friday.toml](../../content/nekopara/scenes/la-soleil-friday.toml)，保留文件顶部的 `version` 字段不变（具体当前版本号以内置场景文件为准），然后修改其余四个内容字段：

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

## 3. 定制人物和世界观

从[作品入口](../../content/nekopara/pack.toml)开始，先确认默认主控和本次要用的场景。更换作品里的角色时，可以按下面的顺序检查。

1. 对照[人物名册](../../content/nekopara/cast/roster.json)、[搭档](../../content/nekopara/cast/partners.json)和[联动侧面](../../content/nekopara/cast/coupling.json)。不同功能各自选择要使用的名单，同一份文件也可以被多项功能明确引用。
2. 在[共同设定](../../content/nekopara/guides/characters.md)和[表达指南](../../content/nekopara/guides/voice.md)中说明人物的行为动机、关系、声线和称呼。同步核对作品目录下的建议选项、愿望、专项审校及立绘导演指令。
3. 核对[侧面](../../content/nekopara/catalogs/drama-facets.json)、[特质](../../content/nekopara/catalogs/drama-characterizations.json)与[关系组](../../content/nekopara/catalogs/relationship-groups.json)引用的名字和标识。检查[规划](../../content/nekopara/planning.toml)和[审校](../../content/nekopara/review.toml)的启用范围、表达规则和模型绑定。
4. 更换演出素材前先确认授权。已有存档按原来的场景、背景和立绘标识回放。请保留旧标识对应的含义。修改配置、清单或图片后重启主机。

## 切换作品

只安装可信来源的作品。退出主机，把新作品放到 `content/` 下独立的子目录，保留旧目录。对照[启动配置](../../runtime.toml)，把作品入口改为新作品的清单路径，为其标识登记单独的存档数据库。也可以保存两份启动配置，分别用主程序的 `--config` 选择。路径相对声明该路径的配置文件解析。

切换作品后重新启动，使用 `:scene list` 核对开局。回到原作品时选择原清单与原数据库。不要把两个作品指向同一个数据库。更换作品不需要重装引擎。

从旧版升级时，先备份原配置与存档。以新版启动配置为基础迁入自己的模型、登录目录和数据库路径。将自定义开局复制到作品的场景目录，或继续通过 `:session new --file` 使用外部场景。仅调整作品文件布局无需转换存档。

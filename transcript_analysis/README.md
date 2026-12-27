# Transcript 人工审查入口

这里保存 Vol0–4 的场景定位、逐场答案、全人物 policy 比较和原文补充候选。**人物分析均为待审材料，尚未采纳到 character policy。** 原文和审查注优先于模型分类或自评。

## 阅读入口

| 卷 | 原题数 | 原文首轮／次轮候选 | 答案 | 逐题比较 | 原文补充 |
| --- | ---: | ---: | --- | --- | --- |
| Vol0 | 29 | 4／1 | [answers.md](vol0/answers.md) | [comparison.md](vol0/comparison.md) | [source-additions.md](vol0/source-additions.md) |
| Vol1 | 59 | 7／2 | [answers.md](vol1/answers.md) | [comparison.md](vol1/comparison.md) | [source-additions.md](vol1/source-additions.md) |
| Vol2 | 43 | 20／5 | [answers.md](vol2/answers.md) | [comparison.md](vol2/comparison.md) | [source-additions.md](vol2/source-additions.md) |
| Vol3 | 117 | 11／8 | [answers.md](vol3/answers.md) | [comparison.md](vol3/comparison.md) | [source-additions.md](vol3/source-additions.md) |
| Vol4 | 138 | 6／3 | [answers.md](vol4/answers.md) | [comparison.md](vol4/comparison.md) | [source-additions.md](vol4/source-additions.md) |

共 386 道问题与逐题比较，67 个原文候选。数量不是已采纳条目数。

## 本轮范围与阅读方法

2026-10-27 重新生成全部五卷的逐题比较和两轮原文补充，使用 gpt-6.1-sol、medium，Codex 后端。范围是各卷全部人物，包括嘉祥、时雨、六猫、草莓及有证据的其他角色；没有现有 policy 条目不构成排除理由。比较文件统一命名为 `comparison.md`。

- `answers.md` 复用既有逐场 QA，保留全部原题、原文定位、推断边界和既有审查注；本轮没有重新生成 QA。
- `comparison.md` 先提供完整 policy，再提供本卷 QA，逐题保留人物、已覆盖内容、增量、限制及 policy 引用。无新增判断也保留，不把筛选当最终结论。
- `source-additions.md` 的首轮输入为完整 policy、本轮全部逐题比较、本卷完整 Name/Dialogue 原文及场景定位；次轮再加入首轮完整输出，包括未采用理由。每轮独立请求，两轮均完整提供原文，不输入旧双子比较、其他卷候选或人工指出的遗漏。
- 每卷只跑两轮原文补充，不跨轮或跨卷合并。正文保留原始候选和排除理由；人工发现的问题放在对应条目旁，不回灌补漏轮。Vol0 比较的一处多字引文明确校正后用于后续输入，见 V0P018 审查注。
- 审查时区分本人自述、旁人判断、实际行动、请求与已完成事项，以及原作历史阶段和 Vol4 后当前状态。具体日常例证不必形成稳定人格才有价值；“已有大类特征”也不一定覆盖了具体事实。

## 已完成的审查与限制

本轮核对了 15 份输入的统一 policy 和完整原文覆盖；全部请求使用指定模型与 effort，没有工具调用或上下文压缩。结构检查不能证明模型读全、归属正确或覆盖完整。

既有 QA 的审查范围：Vol0 的 29 题、Vol1 的 59 题已有审查；Vol2 抽查 6／43 题，Vol3 抽查 9／117 题，Vol4 抽查 12／138 题。既有审查注继续随答案保留，尤其是 V3P100 的施受归因歧义。未宣称本轮再次逐行回读所有 QA 或所有比较。

本轮两轮原文候选由负责该卷的 agent 逐项回读所引证据，已知问题以旁注保留。Vol2 的姐姐数目、DVD 选择归因及错误引用路径，Vol3 的合成 policy 引文，Vol4 的非精确引文或错误路径都需要人工处理。另有排除理由仍可能漏掉轻松日常：不能因为没有形成稳定性格，就直接排除具体愿望、选择或行动。没有旁注不代表已经完全正确。

Vol2 既有 QA 抽查：V2P001、007、009、024、029、043。Vol3 既有 QA 抽查：V3P001、003、021、040、060、080、090、100、117。回读不保证解释唯一或覆盖完整；零新增也不代表找全。

## Policy 基线

五卷使用同一份 2026-10-27 冻结的 13 文件基线，包含人物指南、characterizations、facets、关系与 stance 规则，以及提供的全部表达目录。每卷两轮沿用同一基线，没有先采纳别卷候选再筛本卷。原作事件按各卷历史阶段理解，policy 当前时间为 Vol4 后。

**版本差异：本轮冻结输入后，仓库新增 `dc02839`（remove expression style）。五份表达目录已移除，人物编写规范、人物指南、facets 和 writing.toml 也与本轮快照不同。因此本轮比较针对下列冻结基线，不是对该提交后最新 policy 的重新比较；受影响的覆盖判断需要复核。**

以下为文件内容 SHA256。正文保留模型引用及必要的审查纠正；链接指向仓库当前文件，文件变化后应重新核对覆盖判断。

<details>
<summary>生成时的 policy 文件与内容指纹</summary>

| 文件 | SHA256 |
| --- | --- |
| [docs/dev/content/characters.md](../docs/dev/content/characters.md)（原 `docs/dev/authoring/characters.md`） | `50525fb4cc49f625a6b0eca9cabf9bc1ba2f40758adeed10d34cc6a8ec89f2e0` |
| [content/nekopara/guides/characters.md](../content/nekopara/guides/characters.md) | `80e2ce26dbbb3eaf09d97cc37e8f0c09a46ea79acbcb663e33dc4e57fbc04990` |
| [content/nekopara/catalogs/drama-facets.json](../content/nekopara/catalogs/drama-facets.json) | `24d2f5b01ad44749e63229e963f62b299cf5c6dcbf440ef26b8aad0334e9332b` |
| [content/nekopara/catalogs/drama-characterizations.json](../content/nekopara/catalogs/drama-characterizations.json) | `86508c32b9356cdbc5f3945d2fb1c8443a7e5b9b2fb5ba1ed7eefbe1816bb535` |
| [content/nekopara/catalogs/relationship-groups.json](../content/nekopara/catalogs/relationship-groups.json) | `2b00abb28d210579b70b9722ff2cd588c2ad4080b68e785487c20e1e9c1ea315` |
| `prompts/chocola-expression-styles.json`（当前已移除） | `6803844bdcdb968e278c10d2390a98d953c14dd4f92155aa0ad3bd8fb06ae617` |
| `prompts/vanilla-expression-styles.json`（当前已移除） | `5e5c1fffa244adb67fbc989781bf4dc5d4e5aa7ab4b75d71fad7fbf1f0d7ce87` |
| `prompts/nekomimi-expression-styles.json`（当前已移除） | `516e28cdca9d6143bf518e98814fc68fc6aab1349c96d31a2d5d0a7dfdd7d360` |
| [prompts/planning/characterizations.md](../prompts/planning/characterizations.md) | `1d57c4ee8dd04ad89dda1d6977496a9bbbf6858818e0c5f93be28dee94d87d20` |
| [planning.toml](../content/nekopara/planning.toml) | `6cccd9734250887f72fac34e01dbc0443f0d5fbd4f894b655454bfc458d7f32b` |
| [writing.toml](../content/nekopara/writing.toml) | `2763368a73b007b5639058c8a93e6de4aea47813c10288e4a5357df0f8eee497` |
| `prompts/azuki-expression-styles.json`（当前已移除） | `e58bdffc45df0d0b8be1fe61ba906baef1c561594fe23ebeacb4319153636b6d` |
| `prompts/fraise-expression-styles.json`（当前已移除） | `dc16964288a07b74e53f8c949f59a208c321aedc2892727f365b84c688525a03` |

</details>

本文档与各卷正文不依赖本地实验文件才能阅读。原始响应、输入快照、旧版备份、脚本、计量和验证日志留在本地 worklog，不复制为审查材料。

## 原文与场景定位

程序从 [index.json](index.json) 读取各卷路径、原文哈希、切分文件哈希和场景数。`scenes_file` 相对于本目录，`source_file` 相对于仓库根目录；不依赖本地 worklog 才能解释数据。

| 卷 | 场景数 | 切分结果 |
| --- | ---: | --- |
| Vol0 | 18 | [scenes.jsonl](vol0/scenes.jsonl) |
| Vol1 | 61 | [scenes.jsonl](vol1/scenes.jsonl) |
| Vol2 | 42 | [scenes.jsonl](vol2/scenes.jsonl) |
| Vol3 | 87 | [scenes.jsonl](vol3/scenes.jsonl) |
| Vol4 | 70 | [scenes.jsonl](vol4/scenes.jsonl) |

每行是一个场景 JSON 对象，顺序与原文一致：

- `id`：原场景标识，保留卷号及起始行。
- `start_line`、`end_line`：对应 TSV 的物理行号，从 1 开始，两端均包含。第 1 行是表头，正文从第 2 行开始。
- `han`：原切分结果记录的汉字数。
- `text_chars`：原切分结果中如有此字段则原样保留；目前仅 Vol1 含有，不补造其他卷的计数。

切分文件只保存区间与统计，不包含原文。读取场景时，应先核对原文 SHA256，再按行号取区间；不同原文版本不能直接沿用行号。各卷区间连续、不重叠，覆盖各自原文全部正文行。Vol1–4 对应现有 `no_h` 文件，Vol0 对应现有普通 TSV；范围以索引列出的文件为准。

这些边界用于原文阅读与定位，不意味着每个边界都是唯一正确的文学判断。

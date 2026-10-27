# Transcript 人工审查入口

这里保存 Vol0–4 的场景定位数据，以及需要人工审查的逐场答案、policy比较和原文补充候选。**人物分析均为待审材料，尚未采纳到现有character policy。** 原文、当时的policy原句和审查注优先于模型的分类或自评。

## 阅读入口

| 卷 | 原题数 | 原文首轮／次轮候选 | 答案 | 逐题比较 | 原文补充 |
| --- | ---: | ---: | --- | --- | --- |
| Vol0 | 29 | 3／0 | [answers.md](vol0/answers.md) | [qa-policy-comparison.md](vol0/qa-policy-comparison.md) | [source-additions.md](vol0/source-additions.md) |
| Vol1 | 59 | 6／2 | [answers.md](vol1/answers.md) | [qa-policy-comparison.md](vol1/qa-policy-comparison.md) | [source-additions.md](vol1/source-additions.md) |
| Vol2 | 43 | 6／1 | [answers.md](vol2/answers.md) | [qa-policy-comparison.md](vol2/qa-policy-comparison.md) | [source-additions.md](vol2/source-additions.md) |
| Vol3 | 117 | 8／2 | [answers.md](vol3/answers.md) | [qa-policy-comparison.md](vol3/qa-policy-comparison.md) | [source-additions.md](vol3/source-additions.md) |
| Vol4 | 138 | 6／2 | [answers.md](vol4/answers.md) | [qa-policy-comparison.md](vol4/qa-policy-comparison.md) | [source-additions.md](vol4/source-additions.md) |

共386道问题与逐题比较，36个原文候选；数量不是已采纳条目数。Vol1另保留第三轮零新增时的排除判断，供检查漏项，没有将它算为新增候选。

## 如何审查

- `answers.md` 保留全部原题、答案、原文定位、推断边界与未答部分；未将已客观回答的题目删除。问题涉及所有原作人物。
- `qa-policy-comparison.md` 的增量目标是巧克力和香草。已覆盖、无新增和范围外判断同样保留，不把模型筛选当最终结论。各题链接回完整答案，不重复存一份旧答案。
- `source-additions.md` 保留两轮候选和未采用理由；按轮次排列，不跨卷合并、不做新的语义汇总。Vol1还保留一次额外排除复核。
- 审查注紧邻对应条目；保留模型原说法，明确指出需要改写、收窄或重新判断之处。已知问题不意味着其余未标条目全部正确。
- 审查时区分人物自述、旁人判断、实际行动、请求与已完成事项，以及历史阶段和Vol4后仍成立的倾向。单场例证不自动成为稳定性格。

## 已完成的审查与待办

| 卷 | 既有审查范围 | 特别需要留意 |
| --- | --- | --- |
| Vol0 | 29题答案及全部补充候选回读 | V0P013比较批评了原答案并未犯的归属错误，首轮排除判断也继承了它。 |
| Vol1 | 59题已有逐题审查及修订；后续两轮候选回读 | 仍需查漏。第三轮把明确的美乃滋喜好与单次点单混同，零新增不能视为完成。 |
| Vol2 | 抽查6／43题，全部补充候选回读 | V2P007阅读日志缺题号登记；DVD“选择”归因需保留推断边界。 |
| Vol3 | 抽查9／117题，全部补充候选回读 | V3P100施受归因不稳；缝补能力、他人恶意和劳动满足的措辞需收窄。 |
| Vol4 | 抽查12／138题，全部补充候选回读 | 原文首轮01／02的纠错口径过强；V4P060引文路径已核正。 |

Vol2抽查：V2P001、007、009、024、029、043。Vol3抽查：V3P001、003、021、040、060、080、090、100、117。其他未逐题回读的答案不宣称语义验证通过。回读也不保证解释唯一或覆盖完整。

## Policy基线

Vol1使用2026-10-26对照时的policy；其他四卷使用2026-10-27冻结的同一份policy。每卷两轮沿用该卷同一基线，没有先采纳别卷候选再筛本卷。以下为文件内容SHA256；各条目同时保留实际引用原句。链接指向仓库当前文件，若文件已变化，应重新核对覆盖判断。运行时间按Vol4后处理，原作各卷的历史状态不自动当现状。

<details>
<summary>生成时的policy文件与内容指纹</summary>

| 文件 | Vol1基线SHA256 | 其他四卷基线SHA256 |
| --- | --- | --- |
| [docs/authoring/characters.md](../docs/authoring/characters.md) | `d69199b5e312e43ced6e105a63a64a4723fb75f886e317a41fdff8b0ff0e76e6` | `d69199b5e312e43ced6e105a63a64a4723fb75f886e317a41fdff8b0ff0e76e6` |
| [prompts/nekopara-shared-sequence-guide.md](../prompts/nekopara-shared-sequence-guide.md) | `9aa6bf415be27a868357e311a237ed25008deea2ef12976453b19e807ea2141e` | `9aa6bf415be27a868357e311a237ed25008deea2ef12976453b19e807ea2141e` |
| [prompts/drama-facets.json](../prompts/drama-facets.json) | `769fc67fb686103d5fb891329002ed3acc2b3b3514ec818737a6e641a9980f18` | `769fc67fb686103d5fb891329002ed3acc2b3b3514ec818737a6e641a9980f18` |
| [prompts/drama-characterizations.json](../prompts/drama-characterizations.json) | `d5934633e57c9f88e4d2b153d712acdf456380243fd58d9a35cae4835e1aa095` | `d5934633e57c9f88e4d2b153d712acdf456380243fd58d9a35cae4835e1aa095` |
| [prompts/relationship-groups.json](../prompts/relationship-groups.json) | `2b00abb28d210579b70b9722ff2cd588c2ad4080b68e785487c20e1e9c1ea315` | `2b00abb28d210579b70b9722ff2cd588c2ad4080b68e785487c20e1e9c1ea315` |
| [prompts/chocola-expression-styles.json](../prompts/chocola-expression-styles.json) | `6803844bdcdb968e278c10d2390a98d953c14dd4f92155aa0ad3bd8fb06ae617` | `6803844bdcdb968e278c10d2390a98d953c14dd4f92155aa0ad3bd8fb06ae617` |
| [prompts/vanilla-expression-styles.json](../prompts/vanilla-expression-styles.json) | `5e5c1fffa244adb67fbc989781bf4dc5d4e5aa7ab4b75d71fad7fbf1f0d7ce87` | `5e5c1fffa244adb67fbc989781bf4dc5d4e5aa7ab4b75d71fad7fbf1f0d7ce87` |
| [prompts/nekomimi-expression-styles.json](../prompts/nekomimi-expression-styles.json) | `516e28cdca9d6143bf518e98814fc68fc6aab1349c96d31a2d5d0a7dfdd7d360` | `516e28cdca9d6143bf518e98814fc68fc6aab1349c96d31a2d5d0a7dfdd7d360` |
| [prompts/planning/characterizations.md](../prompts/planning/characterizations.md) | `1d57c4ee8dd04ad89dda1d6977496a9bbbf6858818e0c5f93be28dee94d87d20` | `1d57c4ee8dd04ad89dda1d6977496a9bbbf6858818e0c5f93be28dee94d87d20` |
| [planning.toml](../planning.toml) | `6cccd9734250887f72fac34e01dbc0443f0d5fbd4f894b655454bfc458d7f32b` | `6cccd9734250887f72fac34e01dbc0443f0d5fbd4f894b655454bfc458d7f32b` |
| [writing.toml](../writing.toml) | `2763368a73b007b5639058c8a93e6de4aea47813c10288e4a5357df0f8eee497` | `2763368a73b007b5639058c8a93e6de4aea47813c10288e4a5357df0f8eee497` |

</details>

本文档与各卷正文不依赖本地实验文件才能阅读。原始响应、输入快照、脚本、配置、计量和验证日志仍保留在本地worklog，不复制为审查材料。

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

# 查阅人物来源与采用解释

人物特质与指南的采用解释统一维护在[证据库](../reference/characterization-evidence.json)的 `candidate`、`facet` 和 `guide` 记录中；生产文案分别维护在 prompt 与目录文件中，不在本文重复复制。

## 查询

```sh
cargo run -p nekos-tools --bin evidence -- list --character 香草
cargo run -p nekos-tools --bin evidence -- show vanilla_chocola:initiate_affection --with-sources
cargo run -p nekos-tools --bin evidence -- check
```

`list` 按人物或关键词查询候选、facet、指南解释及来源，`show --with-sources` 展开采用理由、边界和原作摘录。多个生产条目可复用同一来源。

关系组通过 `candidate_ids` 关联对应候选及其来源；组的概率、累计口径与成员划分属于设计选择，若组定义新增了人物断言，需单独核对支持范围。

## 历史参考与验证边界

[历史采用说明](../reference/character-policy-adoption-notes.md)保留了流程简化前的专题说明，不再同步更新。若发现其中仍有证据库尚未收录的有效边界，应先补入证据库对应记录再继续编辑。

`evidence check` 一次性校验整个证据结构、来源引用、生产目录对齐、全部登记文档引用，以及本地原作存在时的摘录与校验和。语义是否自然、是否偏离原作仍需人工审阅；日常编辑步骤见[人物编写](characters.md#日常编辑流程)。

# 查阅人物来源与采用解释

当前采用解释只维护在[证据库](../reference/characterization-evidence.json)的 candidate、facet 和 guide 记录中。生产文案仍分别位于 prompt 与目录；不在本文复制解释或生成文案。

## 查询

```sh
cargo run -p nekos-tools --bin evidence -- list --character 香草
cargo run -p nekos-tools --bin evidence -- show vanilla_chocola:initiate_affection --with-sources
cargo run -p nekos-tools --bin evidence -- check
```

`list` 可按人物或关键词查候选、facet、指南解释及来源，`show --with-sources` 展开采用理由、边界和原作摘录。多个生产条目可以复用同一来源，不要求一个证据对应一条 prompt。

关系组通过 `candidate_ids` 查对应候选及其来源；组的概率、累计口径与成员划分属于设计选择，不能由原作次数推出。若组定义新增人物断言，需另外检查该断言的支持范围。

## 历史参考与验证边界

[历史采用说明](../reference/character-policy-adoption-notes.md)保留流程简化前的专题说明，不再维护第二份当前解释。遇到未归入证据库的有效边界，应归入相应记录后继续编辑，不因简化而删除限制。

`evidence check` 一次检查证据结构、来源引用、生产目录对齐、全部登记文档引用，以及本地原作存在时的摘录和校验和。它不能判断新文案是否歪曲原作、是否自然，也不承诺逐句覆盖人物 prompt；语义边界仍需审阅。编辑步骤见[人物编写](characters.md#日常编辑流程)。

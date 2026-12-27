# 仓库工具总览（`tools/`）

`tools/` 下按用途维护两套独立的外围工具，各自保留独立的操作手册与约定：

| 目录 | 定位 | 入口文档 |
| --- | --- | --- |
| `tools/probes/`（`nekos-tools`） | 离线请求导出、对照探测、ADV 判景与分镜探测（`adv_probe`）、存档只读审计（`db_audit`）与原作证据库校验（`evidence`） | [探测、回放与离线审计（`tools/probes/` / `nekos-tools`）](probes/README.md) |
| `tools/character/` | 角色透明立绘的独立预览、讨论标注、GIMP 分层试画、生成与人工采用工作台 | [角色立绘工作台与独立预览（`tools/character/`）](character/README.md) · [工作台设计决策](character/DECISIONS.md) |

其他仓库级辅助脚本（如统计跟踪与未忽略 Rust 代码行数的 [scripts/count_rust.py](../scripts/count_rust.py) 与离线整理缺图清单的 [scripts/adv_art.py](../scripts/adv_art.py)）统一放在 `scripts/` 目录下维护。

实验方法与结论采纳标准见[实验、评估与专项回归场景](../docs/dev/content/evaluation.md)；本地实验过程与原始输出统一写入 `worklog/`（不进入 Git）。

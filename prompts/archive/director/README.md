# Director 历史实验归档

这些文件保留原文用于复现，不由正式 `prompts.toml` 加载。

- strategy v1–v5 / experiment / probe-contract：早期人物侧面重选协议。
- candidates v6 与 foci：固定机会候选生成及输入导出范围。
- probability v7：五档候选适配度实验。
- evaluate/compose v9–v11：两阶段评估、局部表现；v11 去掉强制引用。
- single v12：有 Writer 初稿的单调用对照。
- async v14：只见上一轮历史的异步候选储备对照，不是当前实时方案的升级版。

`nekopara-director-v2-social.md` 保留了替换前的完整 social 调度规则。

当前正式入口为上层 `director-facet-runtime.md`、`director-facet-catalog.json` 和 `prompts.toml` 中的第七项审查；后置 `nekopara-director-grounded-daily.md` 只处理 contingency。`director-facet-no-draft-v13.md`、`director-fulfillment-audit.md` 和 autofocus probe 是实验对照，不由正式 runtime 加载。历史 Python/Rust probe 已更新归档路径；外部设置的 `NEKOS_PROBE_PROMPT` 也需要使用新路径。原始实验日志不改写。

设计结论、数据边界和终验分工见 [调试经验](../../../docs/director-debugging.md)。

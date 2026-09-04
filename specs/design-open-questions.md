# Design Open Questions

以下问题等待真实 session 数据后再决定：

1. 完整 transcript 在多长上下文后开始显著降低角色一致性？
2. 历史检索应优先返回完整 turn、局部片段还是人工标记的记忆？
3. 是否需要派生人物认知状态；若需要，如何用回放 eval 验证没有 state drift？
4. 是否需要 compaction；若需要，哪些原文必须永久进入 active context？
5. `elapsed_minutes` 在长行动和并行行动中的模型稳定性如何？
6. 可选 Renderer 是否在任何场景中稳定提高质量，还是应完全删除？

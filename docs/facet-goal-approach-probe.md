# 仅 `goal + approach` 实验

产物：`analysis/facet-goal-approach-1789867136832261203/`；脚本：`examples/facet_goal_approach_probe.py`。固定第63轮红豆 `private_closeness` 场景，Gemini 3.8 Flash medium，两次 Director、每次三个 Writer，共8次成功付费调用；无重试、Corrector、verification、数据库写入或生产 prompt 修改。临时密钥未保存。

Director 每项只输出 `goal` 与 `approach`，不含 `action`。规则要求 `approach` 只描述关系策略，把具体动作和措辞留给 Writer。

## 结果

- 两次 Director 仍收敛为相同候选簇：借检查家具拉走嘉祥、以把关功劳索取后续独处、以监督或功劳占住当下的贴身陪伴。
- Director 将被删除的 `action` 内容迁入了 `approach`，例如直接写入“拉着嘉祥离开”“必须单独陪自己逛街”“一把挽住手臂不放”。字段数量减少，但抽象层级没有提高。
- Writer 基本逐项展开这些隐含动作，继续大量使用脸红、训斥旁观者、工作或功劳借口、命令式结尾；部分正文直接叙述拉着嘉祥移动。
- 缺少 `action` 没有让 Writer 产生更丰富的具体实现。相反，当 `approach` 已很具体时，Writer只负责铺陈；当它稍抽象时，Writer又以自身最高概率模板补全。
- 群像惯性未改善：多数样本仍追加巧克力起哄及香草总结性评论。

## 结论

`goal + approach` 比 `goal + action + relation_handling` 更简洁，但在当前 Gemini Director 上没有形成真正的“抽象策略—自由实现”分工。模型会把具体动作迁入 `approach`，因此既没有改善候选多样性，也没有改善具体演出。若正式采用，必须再做结构或校验来阻止 `approach` 包含具体动作；仅靠字段说明不足。暂不接入生产。

# 单字段 `relation_handling` 实验

产物：`analysis/facet-relation-handling-1789866962888794671/`；脚本：`examples/facet_relation_handling_probe.py`。固定第63轮红豆 `private_closeness` 场景，Gemini 3.8 Flash medium，两次 Director、每次三个 Writer，共8次成功付费调用；无重试、Corrector、verification、数据库写入或生产 prompt 修改。临时密钥未保存。

相较此前 `approach + need_stance + other_stance`，本次只让 Director 输出一个 `relation_handling`：一句话同时说明人物怎样面对自己的愿望、怎样对待主要对象和直接介入者；Writer 在采用目的时保留它，`action` 仍可替换。

## 结果

- 两次 Director 都稳定生成三种近乎相同的候选簇：用工作检查把嘉祥拉走、用发现瑕疵的功劳索取独处奖励、以监督为由占住嘉祥身边位置。单字段没有增加候选的实质跨度。
- 六个 Writer 都清楚执行了各自的 `relation_handling`。因此该字段比单纯 `goal/action` 更容易说明并保持局部关系策略。
- 执行忠实不等于演出改善。六份正文仍高度集中于脸红、斥责旁观者、工作或功劳借口、命令嘉祥、排除其他人；模型把红豆最熟悉的模板直接写进了 `relation_handling`。
- 两个“拉走”候选及正文仍逼近替玩家移动；两个“奖励”候选以“必须单独陪我”收束；两个“贴身监督”候选继续让巧克力起哄、香草作总结性评论。字段不会自行解决权限或群像模板问题。
- `relation_handling` 与 `action` 高度重复：前者多为行动的抽象复述，而非独立的关系边界。它减少了三字段间自相矛盾的机会，但没有证明值得新增一个正式 schema 字段。

## 结论

单一 `relation_handling` 是可理解、可执行的软约束，适合在已有良好候选时帮助 Writer 保持所选关系策略；它不是多样性生成器。当前主要瓶颈仍在 Director 候选分布：如果 Director 只想到典型模板，该字段会提高 Writer 对典型模板的执行忠实度。暂不接入生产。

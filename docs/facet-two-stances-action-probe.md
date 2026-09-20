# `goal + need_stance + other_stance + action` 实验

产物：`analysis/facet-two-stances-action-1789867438824482444/`；脚本：`examples/facet_two_stances_action_probe.py`。固定第63轮红豆 `private_closeness` 场景，Gemini 3.8 Flash medium，两次 Director、每次三个 Writer，共8次成功付费调用；无重试、Corrector、verification、数据库写入或生产 prompt 修改。临时密钥未保存。

本组删除 `approach`，保留 `goal`、人物面对自身愿望的 `need_stance`、对待主要对象及直接介入者的 `other_stance`，以及可替换的具体 `action`。Director 使用此前的态度—行动一致性规则，Writer 被要求同时保留两个 stance。

## 结果

- 第一份 Director 的三个候选形成了实质差异：以质检公事掩饰独处愿望并反击起哄；承认享受与专属关注但以功劳交换；不使用工作借口而直接邀请嘉祥短暂独处。三份 action 均与各自 stance 基本一致。
- 第一份对应的三个 Writer 也基本保住差异。公事候选仍以强烈训斥开场并擅加拧耳朵威胁，但保留了可答复的邀请；功劳候选无视旁人、承认抚摸舒适并以“怎么样”协商；直接候选没有训斥、功劳或工作掩护，明确说“我想单独跟你走走”。
- 第二份 Director 有两个公事型候选，候选分布较第一份退化；其中“承认独占”候选的 `other_stance` 声称可答复，action 却写“必须单独陪自己”，违反了自身一致性规则。这是计划阶段错误。
- 第二份第一个 Writer 将“保留嘉祥是否同行的空间”改成扯着手臂并命令“你现在就跟我过去”，属于明确的 Writer 实现回流。第三个平等询问候选则基本落实。
- 粗略人工归类：6个计划中5个语义可执行、1个内部冲突；对应正文中4个较完整落实、1个主要由 Writer 替换回应空间、1个继承了 Director 的非法强制。样本不足以作为总体成功率。

## 结论

删除 `approach` 是有益的简化。两个 stance 已直接定义关系处理边界，`action` 提供可落地实现；额外的 `approach` 容易成为重复概括并与三者冲突。本组首次同时显示候选演出差异与多数 Writer 落实，优于同场景的单一 `relation_handling` 及仅 `goal + approach` 实验。

但它仍需要两道保护：计划阶段必须校验 action 与两个 stance 一致；正文阶段必须检查 Writer 是否把可答复的邀请改成命令、把忽略旁人改成训斥、或重新添加被排除的借口。本实验不证明现有短审查能可靠完成这两项，暂不直接接入生产。

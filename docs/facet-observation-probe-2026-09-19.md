# 独立人物方向观察测试

使用 session 01a0b82e 的第25–28轮最终正文，每轮3次 Gemini gemini-3.8-flash、medium，共12次成功调用。每次仅输入本轮用户输入、最终正文、正文提及人物的完整方向目录。不输入焦点、选中方向、候选计划、既有观察或历史。不修改生产配置、数据库或状态。

脚本：`examples/facet_observation_probe.py`。结果：`analysis/facet-observation-1789806230232156625/`。工作区 key 首次返回401，停止后改用用户提供的临时 key；key 不存入脚本及结果。

| 回合 | 三次一致登记 | 波动方向 | 对照现有观察 |
| --- | --- | --- | --- |
|25|枫.private_closeness、桂.closeness|无|一致|
|26|枫.cat_touch、桂.cat_touch|无|一致|
|27|枫.with_cinnamon、桂.closeness、桂.cat_touch|桂.own_enjoyment 1/3|枫.cat_food、桂.cat_food 均0/3；原记录两项均有|
|28|桂.cat_touch、桂.body_association|桂.closeness 1/3|枫.cat_touch 仍0/3；桂.own_enjoyment 0/3；原记录为桂.cat_touch、桂.own_enjoyment|

延迟平均3017ms，范围1498–4159ms。总输入23100 tokens，显式输出439 tokens，thinking8829 tokens；未计算金额，未测试Sol。

结论：短上下文独立观察的延迟可用；这批样本能保留明确的非焦点表现，并稳定减少部分食物标签。但不能据此认定准确率整体提高：测试只有四轮，且无独立金标准；亲近、自身享受及身体联想等重叠方向仍有波动或标签替代。

第28轮枫只是尾巴轻颤、脸红且没有抽回，未明确表现舒适或趋近。因此先前将其视为疑似漏记应保持保留，不能把有接触等同于享受触碰。第27轮桂提到“胃口大开”，排除其食物标签也不能未经人工判断直接算正确。拆分职责无法单独解决目录语义边界模糊。

尚未接入生产。没有为迎合这四轮结果追加特例规则或追加调用。

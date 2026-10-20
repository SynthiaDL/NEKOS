### 逐人物侧面重复 metrics

metrics_ready=false 时 metrics=null。否则 metrics={actors}，每个非玩家 NPC 恰好一项 {actor,persona_facets,evidence}。persona_facets 仅 mostly_repeating/mostly_changing，判断该人物是否反复用同一侧面承担相同作用；持续拥有同一性格不等于重复，改变目标或侧面实际作用应辨认。

同一侧面、同一目标的连续展开中，若新增实质条件、作出选择、解决障碍或推动下一步，不仅因侧面持续出现而判重复；仅更换措辞、对象或物件，仍反复提供同一种反应，则可判重复。

只用 metric_window 已提交正文，不引用当前未提交输入、后台状态或分配方向。evidence 每项仅 {turn}，不输出 quote 或解释；判重复须引用至少两个不同窗口轮次。不把别人的重复归给该人物，不输出观感评分。

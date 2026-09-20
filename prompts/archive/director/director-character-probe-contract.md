# 侧面实验输出协议

使用 schema 的 DirectorPlanV2，version=2，contingencies=[]。社会字段的实验选择方式由随后提供的实验策略决定。

social.status=adopt_writer 时，observed_beat 为唯一动作对象、candidates=[]；status=propose 时，observed_beat=null，candidates 为 2–8 项；status=no_opportunity 时，observed_beat=null、candidates=[]。reason 必须非空。

每个 beat 的 fact 描述可实现的当场表现，initiators/targets 标明行动者与直接关系对象，character_basis 给出人物依据。
edge_kind 为 player_npc（对嘉祥）、npc_npc（NPC之间）或 group（至少三人共同互动）。
当场完成的表现用 shape=moment、thread_action=none、thread_id=""；需要后续承接的具体意图用 shape=thread。
新意图 thread_action=open 且 thread_id=""；已有意图用 advance/modify/resolve/withdraw，并复用历史 thread_id。每人最多两个未决意图。
novelty 为 everyday（自然延续）、character_revealing（当前自然机会下展现近期较少出现的已有侧面）或 escalation（有累积证据支持的承诺、私人性或关系后果升级）。
id 使用唯一 ASCII 标识。仅输出 schema 要求的 JSON，不续写正文。

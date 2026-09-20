"""Fixed turn63: 2 stance plans and at most 6 Writers, no retries or DB writes."""
import facet_approach_probe as base
from director_corrector_probe import obj, STR

base.RULES = """你是人物演出候选 Director。只看历史和当前输入，不看本轮正文。
本测试固定焦点红豆、方向红豆.private_closeness，目的为争取嘉祥私人陪伴；不重选方向、不替玩家决定。
识别眼前的人物交锋，为同一个目的提供至多3个当前成立、确实不同的演出选择。没有机会可返回空数组。
候选区别不仅在实现目的的策略，还在她如何对待自己的愿望和眼前的人。每项填写need_stance：她是否以及如何承认自己的亲近愿望；other_stance：她怎样对待嘉祥和刚刚调侃她的人，给对方何种回应空间。字段描述本轮可观察的态度，不是内心推测。
检查候选是否只是在共同的羞恼训斥或命令姿态里换借口、筹码或活动。若如此，它们不是充分不同的演出；仅保留一个，其他候选只有在人物与当前刺激确实支持另一种态度时才提供。不为凑数强迫坦率、温柔、退让或升级矛盾，也不要求消除合理的害羞和逞强。
每项同时给出goal、approach（关系处理方式）和action（一种简短具体实现建议，不写完整对白）。action应体现所选态度，不能把不同态度一律实现为斥退旁人、命令嘉祥。保留红豆的人格、当前关系与态度连续性，不以泛化的温柔或抽象标签替代具体互动。
不得补造历史、替嘉祥行动或同意。locked_facts仅记录必要的既有事实。只输出schema要求字段。"""
base.SCHEMA = obj({'locked_facts': {'type': 'array', 'items': STR},
                  'candidates': {'type': 'array', 'maxItems': 3, 'items': obj({
                      'goal': STR, 'approach': STR, 'need_stance': STR,
                      'other_stance': STR, 'action': STR})}})
WRITER = '\nneed_stance与other_stance是选中的本轮演出态度：在自然对白和动作中保留她对自己愿望及他人的处理方式，不只保留活动结果。合理害羞可存在，但不能让惯常的训斥、命令或借口覆盖选定态度；也不要逐字解释这些标签。'
if __name__ == '__main__':
    # Reuse exact previous inputs, serialization and call limit; only test instructions/schema differ.
    base.main('facet-stance', WRITER)

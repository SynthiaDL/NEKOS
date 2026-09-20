"""Fixed turn63: one relation_handling field, 2 plans and at most 6 Writers."""

import facet_approach_probe as base
from director_corrector_probe import STR, obj


base.RULES = """你是人物演出候选 Director。只看历史和当前输入，不看本轮正文。
本测试固定焦点红豆、方向红豆.private_closeness，目的为争取嘉祥私人陪伴；不重选方向、不替玩家决定。
识别眼前的人物交锋，为同一个目的提供至多3个当前成立、确实不同的演出选择。没有机会可返回空数组。

每项填写 relation_handling：用一句话规定她本轮怎样面对自己的亲近愿望，以及怎样对待主要互动对象和眼前直接介入者。它描述可观察的关系处理方式，不是内心推测、完整台词、动作清单或人物性格概括。不同候选必须真正采用不同的关系处理方式，不能只替换借口、活动、物件、音量或动作部位。

同时填写 goal 和 action。goal 说明本轮局部目的；action 只是一种可替换的具体实现建议，必须与 relation_handling 相容。保留红豆的人格、当前关系及态度连续性；不为凑数强迫她变得坦率、温柔、退让或更激烈，也不能让惯常的训斥、命令或工作借口覆盖所选关系处理方式。

不得补造历史、替嘉祥行动或同意。locked_facts 只记录必要的既有事实。只输出 schema 要求字段。"""

base.SCHEMA = obj(
    {
        "locked_facts": {"type": "array", "items": STR},
        "candidates": {
            "type": "array",
            "maxItems": 3,
            "items": obj(
                {
                    "goal": STR,
                    "relation_handling": STR,
                    "action": STR,
                }
            ),
        },
    }
)


def main():
    # The reusable harness validates an `approach` field. Mirror relation_handling
    # into that compatibility slot only inside the probe; the model sees and emits
    # the single new field, and the saved packet retains relation_handling as well.
    original_client = base.gemini_client

    def client_with_compat(*args, **kwargs):
        call = original_client(*args, **kwargs)

        def wrapped(system, user, schema):
            result = call(system, user, schema)
            value = result.get("value", {})
            for candidate in value.get("candidates", []):
                if "relation_handling" in candidate:
                    candidate["approach"] = candidate["relation_handling"]
            return result

        return wrapped

    base.gemini_client = client_with_compat
    base.main(
        "facet-relation-handling",
        "\nrelation_handling 是本轮选中的关系处理方式。若正文采用这个目的，须在自然对白或动作中保留这种处理方式，而不只是完成相似活动；action 可以改写。不要逐字解释字段，也不要为了证明落实而夸张表演。",
    )


if __name__ == "__main__":
    main()

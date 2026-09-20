"""Turn63: goal + need_stance + other_stance + action; 2 plans, <=6 Writers."""

import concurrent.futures
import copy
import getpass
import json
from pathlib import Path
import time
import tomllib

from director_corrector_probe import DRAFT, STR, obj
from director_facet_v9_probe import gemini_client


RULES = """你是人物演出候选 Director。只看历史和当前输入，不看本轮正文。
本测试固定焦点红豆、方向红豆.private_closeness，目的为争取嘉祥私人陪伴；不重选方向、不替玩家决定。
识别眼前的人物交锋，为同一个目的提供至多3个当前成立、确实不同的演出选择。没有机会可返回空数组。

每项填写：
- goal：本轮局部目的。
- need_stance：她是否以及怎样面对、承认或掩饰自己的亲近愿望。
- other_stance：她怎样对待主要互动对象和眼前直接介入者，给对方何种回应空间。
- action：一种简短具体的实现建议，不写完整对白。

候选的实质差异必须来自 need_stance 或 other_stance，而不是只替换活动、物件、位置、音量或动作部位。保留红豆的人格、当前关系和态度连续性；不为凑数强迫坦率、温柔、退让或升级冲突，也不能把不同候选都收回共同的训斥、命令或工作借口模板。

need_stance 与 other_stance 是语义约束，action 必须同时落实两者，不是先写惯常行动再用标签美化。若选择协商或给对方回应空间，action 只能提出可答应、拒绝或调整的邀请，不能宣布对方必须服从或已经同行。若选择忽略起哄，不能同时训斥起哄者；若选择承认需求，不能同时把否认需求的理由作为唯一诉求。低声命令仍是命令，问号也不自动构成协商。

命令、反击、掩饰与逞强并非一律禁止：本候选明确选择这种态度时可以保留。输出前逐项核对 action；冲突时改 action，无法自然实现则删去该候选，不通过改标签为惯常行动辩护。

不得补造历史、替嘉祥行动或同意。locked_facts 只记录必要的既有事实。只输出 schema 要求字段。"""

SCHEMA = obj(
    {
        "locked_facts": {"type": "array", "items": STR},
        "candidates": {
            "type": "array",
            "maxItems": 3,
            "items": obj(
                {
                    "goal": STR,
                    "need_stance": STR,
                    "other_stance": STR,
                    "action": STR,
                }
            ),
        },
    }
)


def main():
    source = json.loads(
        Path("analysis/facet-response-anchor-1789847564865699385/inputs.json").read_text()
    )
    row = source["source"]
    config = tomllib.loads(Path("prompts.toml").read_text())
    shared = Path(config["shared_instructions_file"]).read_text()
    catalog = [
        direction
        for direction in json.loads(
            Path("prompts/director-facet-catalog.json").read_text()
        )
        if direction["id"] == "红豆.private_closeness"
    ]
    director_input = (
        row["director_input"]
        + "\n## 本次固定方向\n"
        + json.dumps(catalog, ensure_ascii=False)
    )
    writer_system = row["writer_system"]
    folder = Path("analysis") / ("facet-two-stances-action-" + str(time.time_ns()))
    folder.mkdir(parents=True)

    def save(name, value):
        (folder / (name + ".json")).write_text(
            json.dumps(value, ensure_ascii=False, indent=2)
        )

    save(
        "inputs",
        {
            "director_system": shared + "\n\n" + RULES,
            "director_input": director_input,
            "schema": SCHEMA,
            "writer_system": writer_system,
            "source": row,
            "limits": {"director_calls": 2, "writer_calls": 6, "retries": 0},
        },
    )
    key = getpass.getpass("Temporary Gemini key (not saved): ")
    call = gemini_client(key, "medium", "gemini-3.8-flash")
    print("ARTIFACTS", folder, flush=True)

    def run(repeat):
        stem = str(repeat)
        try:
            result = call(shared + "\n\n" + RULES, director_input, SCHEMA)
            save(stem + "-director", result)
            candidates = result["value"]["candidates"]
            assert len(candidates) <= 3
            print(stem, "PLAN", json.dumps(candidates, ensure_ascii=False), flush=True)
            for index, candidate in enumerate(candidates):
                assert all(
                    candidate[key].strip()
                    for key in ("goal", "need_stance", "other_stance", "action")
                )
                packet = copy.deepcopy(row["packet"])
                packet.pop("observation_catalog", None)
                packet.pop("approach", None)
                packet.update(candidate)
                packet["locked_facts"] = result["value"]["locked_facts"]
                prefix, marker, _ = row["writer_input"].partition(
                    "## 人物方向选择包\n"
                )
                assert marker
                writer_input = prefix + marker + json.dumps(packet, ensure_ascii=False)
                writer_input += (
                    "\n自然实现选中 goal；action 可以改写。need_stance 与 other_stance "
                    "是本轮演出态度：在自然对白或动作中同时保留她对自己愿望及他人的处理方式，"
                    "不能只完成相似活动。合理害羞、逞强或混合动机可以存在，但不能覆盖选中态度。"
                    "不替嘉祥决定，不逐字解释字段，也不为证明落实而夸张表演。"
                )
                save(f"{stem}-{index}-writer-input", {"input": writer_input})
                draft = call(writer_system, writer_input, DRAFT)
                save(f"{stem}-{index}-writer", draft)
                print(stem, index, "WRITER", draft["value"]["narrative"], flush=True)
        except Exception as error:
            safe = {
                "error_type": type(error).__name__,
                "http_status": getattr(error, "code", None),
            }
            save(stem + "-error", safe)
            print(stem, safe, flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(run, [1, 2]))


if __name__ == "__main__":
    main()

"""Fixed turn63: Director emits only goal + approach; 2 plans, <=6 Writers."""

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

每项只填写 goal 和 approach。goal 说明本轮局部目的；approach 用一句话说明她怎样处理自己的亲近愿望、主要互动对象和眼前直接介入者。approach 是关系策略，不是完整台词、具体动作清单、物件替换或性格标签。具体动作和措辞全部留给 Writer。

不同候选必须真正采用不同的关系处理方式，不能只替换借口、活动、物件、音量或动作部位。保留红豆的人格、当前关系和态度连续性；不为凑数强迫坦率、温柔、退让或升级冲突，也不能让惯常的训斥、命令或工作借口覆盖所有候选。

不得补造历史、替嘉祥行动或同意。locked_facts 只记录必要的既有事实。只输出 schema 要求字段。"""

SCHEMA = obj(
    {
        "locked_facts": {"type": "array", "items": STR},
        "candidates": {
            "type": "array",
            "maxItems": 3,
            "items": obj({"goal": STR, "approach": STR}),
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
    folder = Path("analysis") / ("facet-goal-approach-" + str(time.time_ns()))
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
                assert all(candidate[key].strip() for key in ("goal", "approach"))
                packet = copy.deepcopy(row["packet"])
                packet.pop("observation_catalog", None)
                packet.pop("action", None)
                packet.update(candidate)
                packet["locked_facts"] = result["value"]["locked_facts"]
                prefix, marker, _ = row["writer_input"].partition(
                    "## 人物方向选择包\n"
                )
                assert marker
                writer_input = prefix + marker + json.dumps(packet, ensure_ascii=False)
                writer_input += (
                    "\n自然实现选中 goal，并保留 approach 所定义的关系处理方式；"
                    "具体动作和措辞由你根据现场自行生成。不替嘉祥决定，允许混合动机；"
                    "不要求逐字解释字段，也不为证明落实而夸张表演。"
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

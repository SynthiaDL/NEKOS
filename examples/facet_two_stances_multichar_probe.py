"""Four real scenes: two-stance candidates and up to two Writers per character."""

import concurrent.futures
import getpass
import json
from pathlib import Path
import time
import tomllib

import director_corrector_probe as replay
from director_corrector_probe import DRAFT, STR, obj
from director_facet_v9_probe import gemini_client


PRIMARY = {
    36: "香草.curiosity",
    40: "巧克力.share_vanilla",
    42: "椰子.seek_closeness",
    45: "枫.own_preference",
}

RULES = """你是人物演出候选 Director。只看已提交历史、当前用户输入、固定焦点与本次固定方向，不看被移除的本轮 Writer 初稿，不重选人物或方向。
为同一个方向提供至多2个当前成立、确实不同的演出选择；没有机会可返回空数组。

每项填写：
- goal：本轮局部目的。
- need_stance：人物怎样面对或表达自己的当前愿望、兴趣、疑问、顾虑或感受；不适用“亲近愿望”的方向也必须按其实际内在驱动填写，不能强改成索取亲近。
- other_stance：人物怎样对待主要互动对象和眼前直接介入者，给对方何种参与或回应空间。
- action：一种简短具体的实现建议，不写完整对白。

候选的实质差异必须来自 need_stance 或 other_stance，而不是只替换活动、物件、位置、音量或动作部位。保留该人物的稳定人格、关系和当前态度连续性；不为凑数强迫她更坦率、温柔、激烈、恋爱化或戏剧化，也不能把所有候选收回该人物最常见的口头功能。

need_stance 与 other_stance 是语义约束，action 必须同时落实两者。若给对方选择或商量空间，action 不能宣布对方已经答应、移动或必须服从；若选择忽略介入者，不能同时训斥对方；若选择分享，不能把对象降为陪衬后转向嘉祥索取关注；若选择个人偏好，不能改成证明高雅或贬低他人。冲突时改 action，无法自然实现则删去候选。

不得补造历史、替嘉祥行动或同意。locked_facts 只记录必要的既有事实。只输出 schema 要求字段。"""

SCHEMA = obj(
    {
        "locked_facts": {"type": "array", "items": STR},
        "candidates": {
            "type": "array",
            "maxItems": 2,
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
    rows = {
        row["sequence"]: row
        for row in map(
            json.loads,
            Path("analysis/director-facet-v8-inputs.jsonl").read_text().splitlines(),
        )
        if row["sequence"] in PRIMARY
    }
    catalog = json.loads(Path("prompts/director-facet-catalog.json").read_text())
    definitions = {item["id"]: item for item in catalog}
    config = tomllib.loads(Path("prompts.toml").read_text())
    shared = Path(config["shared_instructions_file"]).read_text()
    writer_system = shared + "\n\n" + Path(config["writer"]["instructions_file"]).read_text()
    director_system = shared + "\n\n" + RULES
    folder = Path("analysis") / (
        "facet-two-stances-multichar-" + str(time.time_ns())
    )
    folder.mkdir(parents=True)

    def save(name, value):
        (folder / (name + ".json")).write_text(
            json.dumps(value, ensure_ascii=False, indent=2)
        )

    prepared = {}
    for sequence, row in rows.items():
        prefix, marker, _ = row["input"].partition("\n\n## Writer 候选\n")
        assert marker and "## 本轮用户输入\n\n" in prefix
        direction = definitions[PRIMARY[sequence]]
        director_input = (
            prefix.rstrip()
            + "\n\n## 固定焦点\n"
            + row["focus"]
            + "\n\n## 本次固定方向\n"
            + json.dumps(direction, ensure_ascii=False)
        )
        prepared[sequence] = {
            "row": row,
            "direction": direction,
            "director_input": director_input,
        }

    save(
        "inputs",
        {
            "director_system": director_system,
            "writer_system": writer_system,
            "schema": SCHEMA,
            "cases": {
                str(sequence): {
                    "direction": item["direction"],
                    "focus": item["row"]["focus"],
                    "director_input": item["director_input"],
                }
                for sequence, item in prepared.items()
            },
            "limits": {"director_calls": 4, "writer_calls": 8, "retries": 0},
        },
    )
    key = getpass.getpass("Temporary Gemini key (not saved): ")
    call = gemini_client(key, "medium", "gemini-3.8-flash")
    print("ARTIFACTS", folder, flush=True)

    def run(sequence):
        item = prepared[sequence]
        try:
            plan = call(director_system, item["director_input"], SCHEMA)
            save(f"{sequence}-director", plan)
            candidates = plan["value"]["candidates"]
            print(sequence, "PLAN", json.dumps(candidates, ensure_ascii=False), flush=True)
            for index, candidate in enumerate(candidates):
                assert all(
                    candidate[key].strip()
                    for key in ("goal", "need_stance", "other_stance", "action")
                )
                packet = {
                    "decision_id": f"probe-{sequence}-{index}",
                    "lane": "social",
                    "selected_direction": PRIMARY[sequence],
                    "definition": item["direction"],
                    **candidate,
                    "locked_facts": plan["value"]["locked_facts"],
                }
                text = replay.writer_prefix(item["row"])
                text += "\n\n## 人物方向选择包\n" + json.dumps(
                    packet, ensure_ascii=False
                )
                text += (
                    "\n\n## 任务\n依共同指南承接本轮用户输入，返回经过分钟数与完整本轮正文，不生成选项。"
                    "自然实现 goal；action 可以改写。need_stance 与 other_stance 是本轮演出态度，"
                    "须在自然对白或动作中同时保留，不能只完成相似活动，也不要逐字解释字段。"
                    "合理混合动机可以存在，但不能覆盖选中态度；不替嘉祥决定。"
                )
                save(f"{sequence}-{index}-writer-input", {"input": text, "packet": packet})
                draft = call(writer_system, text, DRAFT)
                save(f"{sequence}-{index}-writer", draft)
                print(
                    sequence,
                    index,
                    "WRITER",
                    draft["value"]["narrative"],
                    flush=True,
                )
        except Exception as error:
            safe = {
                "error_type": type(error).__name__,
                "http_status": getattr(error, "code", None),
            }
            save(f"{sequence}-error", safe)
            print(sequence, safe, flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(run, sorted(prepared)))


if __name__ == "__main__":
    main()

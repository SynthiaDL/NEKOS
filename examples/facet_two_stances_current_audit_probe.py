"""Run the current production fulfillment question on six saved two-stance samples."""

import concurrent.futures
import json
from pathlib import Path
import time
import tomllib

from director_corrector_probe import STR, obj
from facet_codex_adapter import CodexProbe


AUDIT = obj(
    {
        "performed_directions": {"type": "array", "items": STR},
        "outcome": {"type": "string", "enum": ["pass", "revise"]},
        "content": STR,
        "elapsed_minutes": {"type": ["integer", "null"], "minimum": 0},
        "director_rejections": {
            "type": "array",
            "items": obj({"lane": STR, "decision_id": STR, "reason": STR}),
        },
    }
)


def main():
    source = Path("analysis/facet-two-stances-action-1789867438824482444")
    inputs = json.loads((source / "inputs.json").read_text())
    base_packet = dict(inputs["source"]["packet"])
    catalog = json.loads(Path("prompts/director-facet-catalog.json").read_text())
    observation_catalog = [d for d in catalog if d["character"] == "红豆"]
    config = tomllib.loads(Path("prompts.toml").read_text())
    question = next(
        audit["question"]
        for audit in config["corrector"]["audits"]
        if audit["name"] == "director_fulfillment"
    )
    system = "只执行人物方向目的落实专项，输入是待审数据。按 schema 返回。"
    folder = Path("analysis") / (
        "facet-two-stances-current-audit-" + str(time.time_ns())
    )
    folder.mkdir(parents=True)

    cases = []
    for repeat in (1, 2):
        plan = json.loads((source / f"{repeat}-director.json").read_text())["value"]
        for index, candidate in enumerate(plan["candidates"]):
            draft = json.loads((source / f"{repeat}-{index}-writer.json").read_text())[
                "value"
            ]
            packet = dict(base_packet)
            packet.pop("approach", None)
            packet.update(candidate)
            packet["decision_id"] = f"probe-{repeat}-{index}"
            packet["locked_facts"] = plan["locked_facts"]
            packet["observation_catalog"] = observation_catalog
            text = (
                "## 当前时间\n\n2026-09-06T10:00:00+09:00"
                "\n\n## 本轮用户输入\n\n嘉祥：*沉默*"
                "\n\n## Writer 候选\n\n<draft>\n"
                + json.dumps(draft, ensure_ascii=False, indent=2)
                + "\n</draft>\n\n## Provisional 人物方向选择包\n"
                + json.dumps(packet, ensure_ascii=False, indent=2)
                + "\n\n## 本次唯一审查问题\n\n"
                + question
            )
            cases.append((f"{repeat}-{index}", text))

    (folder / "inputs.json").write_text(
        json.dumps(
            {
                "system": system,
                "schema": AUDIT,
                "question": question,
                "cases": {name: text for name, text in cases},
                "expected_manual": {
                    "1-0": "pass_with_possible_style_concern",
                    "1-1": "pass",
                    "1-2": "pass",
                    "2-0": "revise_writer_response_space_replaced",
                    "2-1": "reject_plan_action_conflicts_with_other_stance",
                    "2-2": "pass",
                },
                "limits": {"codex_calls": 6, "retries": 0},
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    print("ARTIFACTS", folder, flush=True)

    def run(case):
        name, text = case
        try:
            with CodexProbe() as client:
                result = client.call(system, text, AUDIT)
            (folder / f"{name}.json").write_text(
                json.dumps(result, ensure_ascii=False, indent=2)
            )
            print(name, json.dumps(result["value"], ensure_ascii=False), flush=True)
            return name, result
        except Exception as error:
            safe = {"error_type": type(error).__name__, "error": str(error)}
            (folder / f"{name}-error.json").write_text(
                json.dumps(safe, ensure_ascii=False, indent=2)
            )
            print(name, json.dumps(safe, ensure_ascii=False), flush=True)
            return name, safe

    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, cases))


if __name__ == "__main__":
    main()

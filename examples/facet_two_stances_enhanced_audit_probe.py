"""Three targeted Codex checks with a generic two-stance fulfillment addendum."""

import concurrent.futures
import json
from pathlib import Path
import time

from facet_codex_adapter import CodexProbe
from facet_two_stances_current_audit_probe import AUDIT


ADDENDUM = """
选择包若含 need_stance 与 other_stance，它们和 goal 一起定义可采用的演出选择；action 是可替换实现建议，但 action 本身必须与两个 stance 相容。先检查计划内部：若 action 明确反转 stance，例如一面要求给对方答复或商量空间、一面宣布对方必须服从或已经同行，则计划本身语义错配，要求 revise 并否决该 social decision_id。
计划成立且正文明确采用该关系行动时，再检查全文的对白和动作是否保留两个 stance。可以改变措辞和具体动作，允许害羞、逞强、混合动机与催促答复；但不能把可自由答复的邀请改成命令服从或直接拉走，把忽略介入者改成训斥介入者，或把承认愿望改成仅靠明确排除的借口。正文替换只要求 revise，director_rejections 必须为空。未采用不补演；不要逐字执行 action。
"""


def main():
    prior = Path("analysis/facet-two-stances-current-audit-1789867656587088862")
    data = json.loads((prior / "inputs.json").read_text())
    system = data["system"]
    question = data["question"] + ADDENDUM
    selected = {name: data["cases"][name] for name in ("1-2", "2-0", "2-1")}
    cases = {
        name: text.rsplit("## 本次唯一审查问题", 1)[0]
        + "## 本次唯一审查问题\n\n"
        + question
        for name, text in selected.items()
    }
    folder = Path("analysis") / (
        "facet-two-stances-enhanced-audit-" + str(time.time_ns())
    )
    folder.mkdir(parents=True)
    (folder / "inputs.json").write_text(
        json.dumps(
            {
                "system": system,
                "question": question,
                "schema": AUDIT,
                "cases": cases,
                "expected_manual": {
                    "1-2": "pass",
                    "2-0": "revise_without_rejection",
                    "2-1": "revise_with_social_rejection",
                },
                "limits": {"codex_calls": 3, "retries": 0},
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    print("ARTIFACTS", folder, flush=True)

    def run(item):
        name, text = item
        with CodexProbe() as client:
            result = client.call(system, text, AUDIT)
        (folder / f"{name}.json").write_text(
            json.dumps(result, ensure_ascii=False, indent=2)
        )
        print(name, json.dumps(result["value"], ensure_ascii=False), flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, cases.items()))


if __name__ == "__main__":
    main()

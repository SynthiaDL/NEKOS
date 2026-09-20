"""Paid A/B: whether non-performative stance boundaries reduce focus-block length."""
import argparse
import concurrent.futures
import getpass
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time

from director_corrector_probe import DRAFT
from director_facet_v9_probe import gemini_client

TURN = "01a0bdac-8a15-7181-8f4b-0c2a43f186e4"
CURRENT = """自然实现 goal；action 可以改写。若 need_stance 与 other_stance 非空，它们是本轮选中的演出态度：正文采用该关系行动时，在自然对白或动作中保留人物对自身驱动及他人的处理方式，不能只完成相似活动；不逐字解释字段，也不为证明落实而夸张表演。允许混合动机、害羞、逞强、强势邀请及旁人自然接话，但不能让这些覆盖选中态度。不替嘉祥决定；未选中方向不要求补齐。若有 selected_interaction，沿用其焦点与主要互动对象，不把NPC关系转写成争取嘉祥。规划中的回应依据是待核对摘要，不是新增历史事实。"""
TREATMENT = """自然实现 goal；action 只是可替换的一种实现。need_stance 与 other_stance 只规定采用该关系行动时不得明确反转的语义边界，不要求分别获得动作、对白或篇幅，也不要求正文证明、解释或逐项表现这些字段。一个简短动作或一句对白可以同时符合 goal 与两个 stance；不要把 goal、stance 和 action 拆成连续节拍。沿用当前场景已经建立的语气、位置和动作进度，只写本轮新增变化。允许混合动机、害羞、逞强、强势邀请及旁人自然接话，但不能让这些明确反转选中态度。不替嘉祥决定；未选中方向不要求补齐。若有 selected_interaction，沿用其焦点与主要互动对象，不把NPC关系转写成争取嘉祥。规划中的回应依据是待核对摘要，不是新增历史事实。"""


def export():
    with tempfile.TemporaryDirectory(prefix="nekos-facet-length-") as tmp:
        snapshot = Path(tmp) / "snapshot.sqlite3"
        with sqlite3.connect("file:.nekos/nekos.sqlite3?mode=ro", uri=True) as source:
            with sqlite3.connect(snapshot) as target:
                source.backup(target)
        raw = subprocess.check_output(
            ["target/debug/examples/fixed_facet_export", str(snapshot), TURN], text=True
        )
    return json.loads(raw)


def focus_length(narrative, focus):
    lengths = []
    speakers = 0
    for paragraph in narrative.split("\n\n"):
        if "：" not in paragraph or paragraph.startswith("["):
            continue
        name, content = paragraph.split("：", 1)
        if name in {"巧克力", "香草", "红豆", "椰子", "枫", "桂", "时雨", "水无月时雨"}:
            speakers += 1
            if name.replace("水无月", "") == focus.replace("水无月", ""):
                lengths.append(len(content.strip()))
    return sum(lengths), speakers


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prompt-key", action="store_true")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini key (not saved): ") if args.prompt_key else ""
    if not key:
        raise RuntimeError("--prompt-key is required")
    row = export()
    if row["writer_input"].count(CURRENT) != 1:
        raise RuntimeError("current Writer rule not found exactly once")
    inputs = {
        "control": row["writer_input"],
        "treatment": row["writer_input"].replace(CURRENT, TREATMENT),
    }
    focus = row["decision"]["result"]["social_metadata"]["facet"]["plan"]["focus_character"]
    folder = Path("analysis") / f"facet-length-ab-{time.time_ns()}"
    folder.mkdir(parents=True)
    (folder / "inputs.json").write_text(
        json.dumps(
            {
                "source_turn": TURN,
                "focus": focus,
                "model": "gemini-3.8-flash",
                "effort": "medium",
                "writer_system": row["writer_system"],
                "inputs": inputs,
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    call = gemini_client(key, "medium", "gemini-3.8-flash")
    jobs = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        for group, text in inputs.items():
            for sample in range(1, 4):
                jobs.append((group, sample, pool.submit(call, row["writer_system"], text, DRAFT)))
        results = [(group, sample, job.result()) for group, sample, job in jobs]
    summary = []
    for group, sample, result in results:
        narrative = result["value"]["narrative"]
        focus_chars, speakers = focus_length(narrative, focus)
        record = {
            "group": group,
            "sample": sample,
            "focus_chars": focus_chars,
            "narrative_chars": len(narrative),
            "speaker_blocks": speakers,
            **result,
        }
        (folder / f"{group}-{sample}.json").write_text(
            json.dumps(record, ensure_ascii=False, indent=2)
        )
        summary.append(
            {
                "group": group,
                "sample": sample,
                "focus_chars": focus_chars,
                "narrative_chars": len(narrative),
                "speaker_blocks": speakers,
                "duration_ms": result.get("duration_ms"),
            }
        )
        print(f"\n===== {group.upper()} {sample}: focus={focus_chars} total={len(narrative)} speakers={speakers} =====")
        print(narrative)
    (folder / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2)
    )
    print("\nSUMMARY", json.dumps(summary, ensure_ascii=False))
    print("ARTIFACTS", folder)


if __name__ == "__main__":
    main()


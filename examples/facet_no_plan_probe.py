"""Paid continuation probe: remove the entire facet packet for turn 174."""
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


def export():
    with tempfile.TemporaryDirectory(prefix="nekos-no-facet-") as tmp:
        snapshot = Path(tmp) / "snapshot.sqlite3"
        with sqlite3.connect("file:.nekos/nekos.sqlite3?mode=ro", uri=True) as source:
            with sqlite3.connect(snapshot) as target:
                source.backup(target)
        raw = subprocess.check_output(
            ["target/debug/examples/fixed_facet_export", str(snapshot), TURN], text=True
        )
    return json.loads(raw)


def focus_length(narrative, focus):
    total = 0
    speakers = 0
    for paragraph in narrative.split("\n\n"):
        if "：" not in paragraph or paragraph.startswith("["):
            continue
        name, body = paragraph.split("：", 1)
        if name in {"巧克力", "香草", "红豆", "椰子", "枫", "桂", "时雨", "水无月时雨"}:
            speakers += 1
            if name.replace("水无月", "") == focus.replace("水无月", ""):
                total += len(body.strip())
    return total, speakers


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prompt-key", action="store_true")
    parser.add_argument("--routing-only", action="store_true")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini key (not saved): ") if args.prompt_key else ""
    if not key:
        raise RuntimeError("--prompt-key is required")
    row = export()
    writer_input, marker, _ = row["writer_input"].partition("\n## 人物方向选择包\n")
    if not marker:
        raise RuntimeError("facet packet boundary missing")
    writer_input = writer_input.rstrip()
    facet = row["decision"]["result"]["social_metadata"]["facet"]
    focus = facet["plan"]["focus_character"]
    if args.routing_only:
        interaction = facet["interaction"]["selected"]
        targets = "、".join(interaction["targets"]) or "无特定对象"
        writer_input += (
            "\n\n## 本轮镜头路由\n"
            f"主要回应人物：{focus}\n主要互动对象：{targets}\n"
            "这只规定本轮主要由谁承接眼前输入以及回应谁，不是人物侧面、动机或演出任务。"
            "沿用现场已经建立的内容，不要求完整展示人物、增加篇幅或让其他在场者逐一评论。"
        )
    label = "routing-only" if args.routing_only else "no-plan"
    folder = Path("analysis") / f"facet-{label}-{time.time_ns()}"
    folder.mkdir(parents=True)
    (folder / "input.json").write_text(
        json.dumps(
            {
                "source_turn": TURN,
                "focus_for_measurement_only": focus,
                "model": "gemini-3.8-flash",
                "effort": "medium",
                "condition": label,
                "writer_system": row["writer_system"],
                "writer_input": writer_input,
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    call = gemini_client(key, "medium", "gemini-3.8-flash")
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        jobs = [pool.submit(call, row["writer_system"], writer_input, DRAFT) for _ in range(3)]
        results = [job.result() for job in jobs]
    summary = []
    for index, result in enumerate(results, 1):
        narrative = result["value"]["narrative"]
        focus_chars, speakers = focus_length(narrative, focus)
        record = {
            "sample": index,
            "focus_chars": focus_chars,
            "narrative_chars": len(narrative),
            "speaker_blocks": speakers,
            **result,
        }
        (folder / f"{label}-{index}.json").write_text(
            json.dumps(record, ensure_ascii=False, indent=2)
        )
        summary.append(
            {
                "sample": index,
                "focus_chars": focus_chars,
                "narrative_chars": len(narrative),
                "speaker_blocks": speakers,
                "duration_ms": result.get("duration_ms"),
            }
        )
        print(f"\n===== {label.upper()} {index}: focus={focus_chars} total={len(narrative)} speakers={speakers} =====")
        print(narrative)
    (folder / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2)
    )
    print("\nSUMMARY", json.dumps(summary, ensure_ascii=False))
    print("ARTIFACTS", folder)


if __name__ == "__main__":
    main()


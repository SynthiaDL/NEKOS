"""Paid A/B treatment: replace complete-beat stopping with next observable delta."""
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
CURRENT = """若本轮输入只延续已有动作且没有实际改变人物处境，不要重置互动焦点，继续上一拍的局部往返；同一人物可以再次发言。写完这一互动拍并在稳定交接点结束，不要追加只用于概括现场、指导嘉祥或交还控制权的收尾块。返回经过分钟数与正文。不要生成候选选项。"""
TREATMENT = """本次输出没有预设的完整互动拍或固定篇幅。只写当前输入直接造成的下一项可观察变化，从上一轮已经到达的动作、位置和注意处继续，不重新演示已经建立的感受、姿态或愿望。主要承接者完成一次可理解的动作或发言后就是合法停止点；不要求补充第二人物的评论、形成问答闭环、稳定交接或总结现场。只有另一人物的即时行动会改变这次回应的结果时，才继续写到该变化发生。返回经过分钟数与正文，不生成候选选项。"""
CAUSAL_CHAIN = """继续当前局部互动。只要下一项言行直接回应上一项，并带来新的行动、判断、关系变化或可回应内容，就可以继续展开；不要求组成完整互动拍，也不要求在稳定交接点结束。下一步确实需要嘉祥作出决定、自愿配合或提供新信息时停止；继续只会产生并列评论、重复立场、总结现场或人为收束时也停止。结尾不必提问、概括或交还控制权。返回经过分钟数与正文，不生成候选选项。"""


def export():
    with tempfile.TemporaryDirectory(prefix="nekos-next-delta-") as tmp:
        snapshot = Path(tmp) / "snapshot.sqlite3"
        with sqlite3.connect("file:.nekos/nekos.sqlite3?mode=ro", uri=True) as source:
            with sqlite3.connect(snapshot) as target:
                source.backup(target)
        raw = subprocess.check_output(
            ["target/debug/examples/fixed_facet_export", str(snapshot), TURN], text=True
        )
    return json.loads(raw)


def block_lengths(narrative, focus):
    focus_total = 0
    blocks = []
    for paragraph in narrative.split("\n\n"):
        if "：" not in paragraph or paragraph.startswith("["):
            continue
        name, body = paragraph.split("：", 1)
        if name in {"巧克力", "香草", "红豆", "椰子", "枫", "桂", "时雨", "水无月时雨"}:
            size = len(body.strip())
            blocks.append((name, size))
            if name.replace("水无月", "") == focus.replace("水无月", ""):
                focus_total += size
    return focus_total, blocks


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prompt-key", action="store_true")
    parser.add_argument("--causal-chain", action="store_true")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini key (not saved): ") if args.prompt_key else ""
    if not key:
        raise RuntimeError("--prompt-key is required")
    row = export()
    if row["writer_input"].count(CURRENT) != 1:
        raise RuntimeError("complete-beat task not found exactly once")
    condition = "causal-chain" if args.causal_chain else "next-delta"
    replacement = CAUSAL_CHAIN if args.causal_chain else TREATMENT
    writer_input = row["writer_input"].replace(CURRENT, replacement)
    focus = row["decision"]["result"]["social_metadata"]["facet"]["plan"]["focus_character"]
    folder = Path("analysis") / f"facet-{condition}-{time.time_ns()}"
    folder.mkdir(parents=True)
    (folder / "input.json").write_text(
        json.dumps(
            {
                "source_turn": TURN,
                "focus": focus,
                "model": "gemini-3.8-flash",
                "effort": "medium",
                "condition": condition,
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
        focus_chars, blocks = block_lengths(narrative, focus)
        record = {
            "sample": index,
            "focus_chars": focus_chars,
            "narrative_chars": len(narrative),
            "blocks": blocks,
            **result,
        }
        (folder / f"{condition}-{index}.json").write_text(
            json.dumps(record, ensure_ascii=False, indent=2)
        )
        summary.append(
            {
                "sample": index,
                "focus_chars": focus_chars,
                "narrative_chars": len(narrative),
                "blocks": blocks,
                "visible_tokens": result.get("usage", {}).get("candidatesTokenCount"),
                "duration_ms": result.get("duration_ms"),
            }
        )
        print(f"\n===== {condition.upper()} {index}: focus={focus_chars} total={len(narrative)} blocks={blocks} =====")
        print(narrative)
    (folder / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2)
    )
    print("\nSUMMARY", json.dumps(summary, ensure_ascii=False))
    print("ARTIFACTS", folder)


if __name__ == "__main__":
    main()


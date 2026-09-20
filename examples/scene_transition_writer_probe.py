"""Paid transition-turn Writer probe: no facet Director, three Flash drafts, no gameplay writes."""
import argparse
import concurrent.futures
import getpass
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time

from director_corrector_probe import DRAFT
from director_facet_v9_probe import gemini_client

TURN = "01a0bd0a-8331-7520-a0fc-22ded3efb249"
TASK = """## 任务

这是进入新地点的场景切换轮，本轮没有人物侧面 Director 选择。先用一个客观环境块建立人物与玩家此刻能够观察并据以行动的场景内容；除了用户已经写出的巨大三角龙，也补足少量自然、彼此不同的区域、设施、路径、标识或正在发生的公开活动，使后续数轮存在真实选择空间。不要根据某个人物的愿望定制便利设施，不把未知的营业、库存、排期或行动结果写成恰好有利；可以用地图、标识、入口或远处可见内容建立可调查的方向。

不替嘉祥移动、选择或答应，不写尚未发生的分组。环境建立后，人物可以对眼前刺激作少量直接反应，但不必在转场当轮制造新的关系事件、逐人评论或把所有设施立即分配完。写完这一场景拍并在稳定交接点结束。返回自然经过分钟数与正文，不生成候选选项。"""


def key(prompt):
    if prompt:
        return getpass.getpass("Temporary Gemini key (not saved): ")
    value = os.environ.get("GEMINI_API_KEY", "")
    if value:
        return value
    for line in Path(".env").read_text().splitlines():
        if line.startswith("GEMINI_API_KEY="):
            return line.split("=", 1)[1].strip().strip('"\'')
    raise RuntimeError("GEMINI_API_KEY unavailable")


def export():
    with tempfile.TemporaryDirectory(prefix="nekos-scene-transition-") as tmp:
        snapshot = Path(tmp) / "snapshot.sqlite3"
        with sqlite3.connect("file:.nekos/nekos.sqlite3?mode=ro", uri=True) as source:
            with sqlite3.connect(snapshot) as target:
                source.backup(target)
        raw = subprocess.check_output(
            ["target/debug/examples/fixed_facet_export", str(snapshot), TURN], text=True
        )
    row = json.loads(raw)
    before_task, marker, _ = row["writer_input"].partition("\n## 任务\n")
    if not marker:
        raise RuntimeError("writer task boundary missing")
    row["writer_input"] = before_task.rstrip() + "\n\n" + TASK
    return row


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prompt-key", action="store_true")
    args = parser.parse_args()
    row = export()
    folder = Path("analysis") / f"scene-transition-no-director-{time.time_ns()}"
    folder.mkdir(parents=True)
    (folder / "input.json").write_text(
        json.dumps(
            {
                "source_turn": TURN,
                "model": "gemini-3.8-flash",
                "effort": "medium",
                "writer_system": row["writer_system"],
                "writer_input": row["writer_input"],
            },
            ensure_ascii=False,
            indent=2,
        )
    )
    call = gemini_client(key(args.prompt_key), "medium", "gemini-3.8-flash")
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        jobs = [pool.submit(call, row["writer_system"], row["writer_input"], DRAFT) for _ in range(3)]
        results = [job.result() for job in jobs]
    for index, result in enumerate(results, 1):
        (folder / f"draft-{index}.json").write_text(
            json.dumps(result, ensure_ascii=False, indent=2)
        )
        print(f"\n===== DRAFT {index} =====")
        print(result["value"]["narrative"])
        print(
            "USAGE",
            json.dumps(
                {
                    "duration_ms": result.get("duration_ms"),
                    "usage": result.get("usage"),
                },
                ensure_ascii=False,
            ),
        )
    print("\nARTIFACTS", folder)


if __name__ == "__main__":
    main()


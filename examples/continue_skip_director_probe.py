"""Paid A/B for an actual empty-input turn: full facet packet versus skip character Director."""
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

TURN = "01a0bd3f-161e-7a60-ad0b-6e21fc049266"
NAMES = {"巧克力", "香草", "红豆", "椰子", "枫", "桂", "时雨", "水无月时雨"}


def export():
    with tempfile.TemporaryDirectory(prefix="nekos-continue-skip-director-") as tmp:
        snapshot = Path(tmp) / "snapshot.sqlite3"
        with sqlite3.connect("file:.nekos/nekos.sqlite3?mode=ro", uri=True) as source:
            with sqlite3.connect(snapshot) as target:
                source.backup(target)
        raw = subprocess.check_output(
            ["target/debug/examples/fixed_facet_export", str(snapshot), TURN], text=True
        )
    return json.loads(raw)


def blocks(narrative):
    found = []
    for paragraph in narrative.split("\n\n"):
        if "：" not in paragraph or paragraph.startswith("["):
            continue
        name, body = paragraph.split("：", 1)
        if name in NAMES:
            found.append((name, len(body.strip())))
    return found


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prompt-key", action="store_true")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini key (not saved): ") if args.prompt_key else ""
    if not key:
        raise RuntimeError("--prompt-key is required")
    row = export()
    no_director, marker, _ = row["writer_input"].partition("\n## 人物方向选择包\n")
    if not marker:
        raise RuntimeError("facet packet boundary missing")
    inputs = {"full-director": row["writer_input"], "skip-director": no_director.rstrip()}
    folder = Path("analysis") / f"continue-skip-director-{time.time_ns()}"
    folder.mkdir(parents=True)
    (folder / "inputs.json").write_text(
        json.dumps(
            {
                "source_turn": TURN,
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
        for group, writer_input in inputs.items():
            for sample in range(1, 4):
                jobs.append((group, sample, pool.submit(call, row["writer_system"], writer_input, DRAFT)))
        results = [(group, sample, job.result()) for group, sample, job in jobs]
    summary = []
    for group, sample, result in results:
        narrative = result["value"]["narrative"]
        speaker_blocks = blocks(narrative)
        record = {
            "group": group,
            "sample": sample,
            "narrative_chars": len(narrative),
            "blocks": speaker_blocks,
            **result,
        }
        (folder / f"{group}-{sample}.json").write_text(
            json.dumps(record, ensure_ascii=False, indent=2)
        )
        summary.append(
            {
                "group": group,
                "sample": sample,
                "narrative_chars": len(narrative),
                "blocks": speaker_blocks,
                "visible_tokens": result.get("usage", {}).get("candidatesTokenCount"),
                "duration_ms": result.get("duration_ms"),
            }
        )
        print(f"\n===== {group.upper()} {sample}: total={len(narrative)} blocks={speaker_blocks} =====")
        print(narrative)
    (folder / "summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2)
    )
    print("\nSUMMARY", json.dumps(summary, ensure_ascii=False))
    print("ARTIFACTS", folder)


if __name__ == "__main__":
    main()


"""Optimistic fixed-focus async test: history only, no next user or draft. Four calls."""
import argparse
import copy
import hashlib
import json
from pathlib import Path
import director_facet_single_probe as single

SCHEMA = copy.deepcopy(single.SCHEMA)
item = SCHEMA["properties"]["directions"]["items"]
item["properties"]["when"] = {"type": "string"}
item["required"].append("when")


def build_input(row):
    history, marker, rest = row["input"].partition("\n\n## 本轮用户输入\n\n")
    if not marker or "\n\n## Writer 候选\n" not in rest:
        raise ValueError("Missing safe user/draft boundaries")
    catalog = single.base.old.catalog_for(row["sequence"])
    focus = "、".join(single.base.old.v8.FOCI[row["sequence"]])
    return history.rstrip() + "\n\n## 指定焦点人物\n" + focus + "\n## 方向目录\n" + json.dumps(catalog, ensure_ascii=False)


def run(inputs, output, call):
    rows = [json.loads(line) for line in Path(inputs).read_text().splitlines()]
    if len(rows) != 4 or {r["sequence"] for r in rows} != set(single.base.old.PRIMARY):
        raise ValueError("Expected four distinct cases")
    system = "\n\n".join(Path(p).read_text() for p in [
        "prompts/nekopara-shared-guide-post-vol4-gpt-lite.md", "prompts/archive/director/director-facet-async-v14.md"])
    with open(output, "x") as out:
        for row in rows:
            seq = row["sequence"]
            text = build_input(row)
            print(f"sol async {seq}: call", flush=True)
            result = call(system, text, SCHEMA)
            errors, warnings = single.validate(result["value"], single.base.old.catalog_for(seq), {}, single.base.old.PRIMARY[seq])
            for d in result["value"]["directions"]:
                if (d["rating"] > 0) != bool(d["when"].strip()):
                    errors.append(d["id"] + ":condition_availability")
            out.write(json.dumps({**result, "version": "v14-async", "provider": "sol", "effort": "medium",
                "sequence": seq, "source_turn": row["source_turn"], "next_user_visible": False,
                "writer_draft_visible": False, "focus_mode": "fixed_regression_optimistic",
                "input_sha256": hashlib.sha256(json.dumps([system, text, SCHEMA], ensure_ascii=False, sort_keys=True).encode()).hexdigest(),
                "validation_issues": errors, "warnings": warnings}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"sol async {seq}: {result['duration_ms']}ms errors={errors}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    args = parser.parse_args()
    from facet_codex_adapter import CodexProbe
    with CodexProbe() as client:
        run(args.inputs, args.output, client.call)

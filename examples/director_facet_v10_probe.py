"""Simplified fixed-direction regression. Max eight paid calls, no retries/writes to gameplay."""
import argparse
import copy
import hashlib
import json
from pathlib import Path

import director_facet_v9_probe as old

obj = old.v8.obj
FIRST = obj({"status": {"type": "string", "enum": ["ready", "blocked"]},
    "reason": old.STR, "locked_facts": old.STRS, "required_support_ids": old.STRS,
    "directions": {"type": "array", "items": obj({"id": old.STR,
        "rating": {"type": "integer", "minimum": 0, "maximum": 5},
        "goal": old.STR, "evidence": {"type": "array", "items": old.EVIDENCE}, "reason": old.STR})}})
SECOND = obj({"status": {"type": "string", "enum": ["compose", "blocked"]},
    "reason": old.STR, "primary_id": old.STR, "support_ids": old.STRS,
    "sample": old.STR, "grounding": {"type": "array", "items": obj({"claim": old.STR, "evidence": old.EVIDENCE})},
    "downstream_adjustments": old.STRS})


FIRST_NO_QUOTES = copy.deepcopy(FIRST)
_direction = FIRST_NO_QUOTES["properties"]["directions"]["items"]
del _direction["properties"]["evidence"]
_direction["required"].remove("evidence")
SECOND_NO_QUOTES = copy.deepcopy(SECOND)
del SECOND_NO_QUOTES["properties"]["grounding"]
SECOND_NO_QUOTES["required"].remove("grounding")


def validate_first(value, catalog, sources, primary, *, no_quotes=False):
    errors, warnings = [], []
    if value["status"] == "blocked":
        return ([] if value["reason"].strip() else ["missing_block_reason"]), warnings
    expected = {d["id"]: d for d in catalog}
    ids = [d["id"] for d in value["directions"]]
    if set(ids) != set(expected) or len(ids) != len(set(ids)):
        errors.append("direction_coverage")
    selected = {primary, *value["required_support_ids"]}
    available = {d["id"] for d in value["directions"] if d["rating"] > 0}
    if not set(value["required_support_ids"]) <= available:
        errors.append("unavailable_required_support")
    for d in value["directions"]:
        problems = []
        if d["rating"] > 0 and not d["goal"].strip():
            problems.append(d["id"] + ":missing_goal")
        if not no_quotes and d["rating"] > 0 and expected.get(d["id"], {}).get("requires_trigger") and not d["evidence"]:
            problems.append(d["id"] + ":missing_trigger_evidence")
        for e in ([] if no_quotes else d["evidence"]):
            problems.extend(old.quote_issues(e, sources, d["id"]))
        (errors if d["id"] in selected else warnings).extend(problems)
    return errors, warnings


def selection_packet(value, catalog, primary):
    ids = {primary, *value["required_support_ids"]}
    return {"primary_id": primary, "locked_facts": value["locked_facts"],
        "required_support_ids": value["required_support_ids"],
        "catalog": [d for d in catalog if d["id"] in ids],
        "selected_goals": [{"id": d["id"], "goal": d["goal"]} for d in value["directions"] if d["id"] in ids]}


def validate_second(value, first, primary, sources, *, no_quotes=False):
    compatible = dict(first, directions=[dict(d, available=d["rating"] > 0) for d in first["directions"]])
    checked = dict(value, grounding=[]) if no_quotes else value
    errors = old.validate_second(checked, compatible, primary, sources)
    if value["status"] == "blocked" and not value["reason"].strip():
        errors.append("missing_block_reason")
    if value["status"] == "compose" and not value["sample"].strip():
        errors.append("missing_sample")
    return errors


def run(inputs, output, call, *, no_quotes=False):
    version = "v11" if no_quotes else "v10"
    first_schema = FIRST_NO_QUOTES if no_quotes else FIRST
    second_schema = SECOND_NO_QUOTES if no_quotes else SECOND
    shared = Path("prompts/nekopara-shared-guide-post-vol4-gpt-lite.md").read_text()
    systems = {stage: shared + "\n\n" + Path(f"prompts/archive/director/director-facet-{stage}-{version}.md").read_text()
               for stage in ["evaluate", "compose"]}
    rows = [json.loads(line) for line in Path(inputs).read_text().splitlines()]
    rows = [r for r in rows if r["sequence"] in old.PRIMARY]
    if len(rows) != 4 or len({r["sequence"] for r in rows}) != 4:
        raise ValueError("Expected exactly four distinct regression cases")
    with open(output, "x") as out:
        for row in rows:
            seq = row["sequence"]
            primary, catalog, sources = old.PRIMARY[seq], old.catalog_for(seq), old.source_parts(row)
            context = row["input"] + "\n## 固定范围\n" + row["focus"]
            base = {"version": version, "sequence": seq, "primary": primary, "source_turn": row["source_turn"],
                    "selection_mode": "fixed_v8_regression", "history_turns": len(row["ancestor_ids"]),
                    "source_input_sha256": hashlib.sha256(row["input"].encode()).hexdigest()}
            print(f"turn {seq}: evaluate", flush=True)
            first = call(systems["evaluate"], context + "\n## 方向目录\n" + json.dumps(catalog, ensure_ascii=False), first_schema)
            errors, warnings = validate_first(first["value"], catalog, sources, primary, no_quotes=no_quotes)
            out.write(json.dumps(base | {"stage": "evaluate", **first, "validation_issues": errors,
                                        "unselected_validation_issues": warnings}, ensure_ascii=False) + "\n")
            out.flush()
            value = first["value"]
            chosen = next((d for d in value["directions"] if d["id"] == primary), None)
            if errors or value["status"] == "blocked" or not chosen or chosen["rating"] == 0:
                print(f"turn {seq}: skipped; errors={errors}, status={value['status']}", flush=True)
                continue
            print(f"turn {seq}: compose; unselected warnings={warnings}", flush=True)
            packet = selection_packet(value, catalog, primary)
            second = call(systems["compose"], context + "\n## 本次选择包\n" + json.dumps(packet, ensure_ascii=False), second_schema)
            issues = validate_second(second["value"], value, primary, sources, no_quotes=no_quotes)
            out.write(json.dumps(base | {"stage": "compose", **second, "validation_issues": issues}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"turn {seq}: done; issues={issues}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    args = parser.parse_args()
    # Read only the configured Gemini credential; never echo or save it in artifacts.
    import os
    key = os.environ.get("GEMINI_API_KEY", "")
    if not key:
        for line in Path(".env").read_text().splitlines():
            if line.startswith("GEMINI_API_KEY="):
                key = line.split("=", 1)[1].strip().strip("\"'")
    if not key:
        raise RuntimeError("Missing Gemini credential")
    run(args.inputs, args.output, old.gemini_client(key, "high", "gemini-3.1-pro-preview"))

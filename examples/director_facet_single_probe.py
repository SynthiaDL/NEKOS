"""Four single-call candidate cases per provider; no Writer or gameplay writes."""
import argparse
import copy
import getpass
import hashlib
import json
from pathlib import Path
import director_facet_v10_probe as base

SCHEMA = copy.deepcopy(base.FIRST_NO_QUOTES)
item = SCHEMA["properties"]["directions"]["items"]
item["properties"]["action"] = {"type": "string"}
item["required"].append("action")


def validate(value, catalog, sources, primary):
    errors, warnings = base.validate_first(value, catalog, sources, primary, no_quotes=True)
    for d in value["directions"]:
        if (d["rating"] > 0) != bool(d["action"].strip()):
            errors.append(d["id"] + ":action_availability")
        if len(d["action"]) > 80:
            warnings.append(d["id"] + ":long_action")
    return errors, warnings


def build_input(row, *, without_draft=True):
    catalog = base.old.catalog_for(row["sequence"])
    if without_draft:
        # Strip the entire candidate section, not just its narrative field.
        prefix, marker, _ = row["input"].partition("\n\n## Writer 候选\n")
        if not marker or "## 本轮用户输入\n\n" not in prefix:
            raise ValueError("Cannot safely locate current input and Writer candidate boundary")
        # Old focus strings describe the draft and lock in draft-only outcomes.
        # Use only externally selected character names; infer opportunity from history/user.
        focus = "焦点人物：" + "、".join(base.old.v8.FOCI[row["sequence"]]) + "。"
        text = prefix.rstrip() + "\n\n## 焦点人物\n" + focus
    else:
        text = row["input"] + "\n## 固定范围\n" + row["focus"]
    return text + "\n## 方向目录\n" + json.dumps(catalog, ensure_ascii=False)


def run(inputs, output, call, provider, *, without_draft=True):
    rows = [json.loads(line) for line in Path(inputs).read_text().splitlines()]
    rows = [r for r in rows if r["sequence"] in base.old.PRIMARY]
    if len(rows) != 4 or len({r["sequence"] for r in rows}) != 4:
        raise ValueError("Expected four distinct cases")
    paths = ["prompts/nekopara-shared-guide-post-vol4-gpt-lite.md"]
    paths += (["prompts/director-facet-no-draft-v13.md"] if without_draft else
              ["prompts/archive/director/director-facet-evaluate-v11.md", "prompts/archive/director/director-facet-single-v12.md"])
    system = "\n\n".join(Path(p).read_text() for p in paths)
    with open(output, "x") as out:
        for row in rows:
            seq = row["sequence"]
            catalog, primary = base.old.catalog_for(seq), base.old.PRIMARY[seq]
            text = build_input(row, without_draft=without_draft)
            print(f"{provider} turn {seq}: single call", flush=True)
            result = call(system, text, SCHEMA)
            value = result["value"]
            errors, warnings = validate(value, catalog, {}, primary)
            # Diagnostic draw only: fixed regression directions remain available for quality comparison.
            pool = dict(value, directions=[dict(d, primary_eligible=True, sampling_group=d["id"])
                                          for d in value["directions"]])
            draw = base.old.v8.draw(pool, 20260919 + seq) if not errors and value["status"] == "ready" else None
            record = {**result, "version": "v13-no-draft" if without_draft else "v12-single",
                "writer_draft_visible": not without_draft, "provider": provider, "effort": "medium",
                "sequence": seq, "source_turn": row["source_turn"],
                "source_input_sha256": hashlib.sha256(row["input"].encode()).hexdigest(),
                "input_sha256": hashlib.sha256(json.dumps([system, text, SCHEMA], ensure_ascii=False, sort_keys=True).encode()).hexdigest(),
                "validation_issues": errors, "warnings": warnings, "diagnostic_draw": draw,
                "regression_primary": primary,
                "regression_candidate": next((d for d in value["directions"] if d["id"] == primary), None)}
            out.write(json.dumps(record, ensure_ascii=False) + "\n")
            out.flush()
            print(f"{provider} turn {seq}: {result['duration_ms']}ms errors={errors}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    parser.add_argument("--provider", choices=["sol", "flash"], required=True)
    parser.add_argument("--with-writer-draft", action="store_true", help="Explicitly opt into the previous draft-visible comparison")
    args = parser.parse_args()
    if args.provider == "sol":
        from facet_codex_adapter import CodexProbe
        with CodexProbe() as client:
            run(args.inputs, args.output, client.call, "sol", without_draft=not args.with_writer_draft)
    else:
        key = getpass.getpass("Temporary Gemini key (not logged): ")
        run(args.inputs, args.output, base.old.gemini_client(key, "medium", "gemini-3.8-flash"), "flash", without_draft=not args.with_writer_draft)

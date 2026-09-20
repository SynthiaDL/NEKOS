"""Four fixed-direction Flash Director/Writer cases, seven parallel Codex audits each.
No retries, repair rounds, verification, gameplay writes, or production prompt changes.
"""
import argparse
import concurrent.futures
import getpass
import hashlib
import json
import re
from pathlib import Path
import time
import tomllib

import director_facet_single_probe as single
from facet_codex_adapter import CodexProbe

obj = single.base.obj
STR = {"type": "string"}
DRAFT = obj({"elapsed_minutes": {"type": "integer", "minimum": 0}, "narrative": STR})
AUDIT = obj({"outcome": {"type": "string", "enum": ["pass", "revise"]}, "content": STR,
    "elapsed_minutes": {"type": ["integer", "null"], "minimum": 0},
    "director_rejections": {"type": "array", "items": obj({
        "lane": {"type": "string", "enum": ["contingency", "social"]},
        "decision_id": STR, "reason": STR})}})

AUTHORITY = "此结果仍是 provisional。Director 否决权限及允许的 lane 以本次专项为准；本段不授予额外权限，response_selection_drift 始终不得否决。仅在专项有权否决且事实本身无论怎样表达都必然违规时，才在 director_rejections 中按 decision_id 否决。若可通过正文实现方式修复，则不得否决，只按普通返修处理。"


def prefix(row):
    text, marker, _ = row["input"].partition("\n\n## Writer 候选\n")
    if not marker:
        raise ValueError("Missing Writer boundary")
    return text.rstrip()


def writer_prefix(row):
    text = prefix(row)
    start, marker, rest = text.partition("## 已提交 Director 世界状态\n\n")
    facts, end_marker, history = rest.partition("## 已提交对话记录\n")
    if not marker or not end_marker:
        raise ValueError("Missing Director facts/history boundaries")
    # Match production Writer's omission of redundant social summaries.
    groups = re.split(r"(?m)(?=^- id=)", facts)
    kept = [group for group in groups if "  social edge=" not in group]
    return start + marker + ("".join(kept).strip() or "（无）") + "\n\n" + end_marker + history


def audit_context(row, full_context, turns=5):
    text = prefix(row)
    if full_context:
        return text
    front, marker, rest = text.partition("## 已提交对话记录\n")
    history, tail_marker, tail = rest.rpartition("\n\n## 当前时间\n")
    if not marker or not tail_marker:
        raise ValueError("Missing history/time boundaries")
    parts = history.split("### 时间：")
    if len(parts) < 2:
        raise ValueError("Missing transcript entries")
    recent = "".join("### 时间：" + part for part in parts[1:][-turns:])
    return front + "## 最近已提交对话记录\n" + recent + tail_marker + tail


def selected_packet(row, result):
    primary = single.base.old.PRIMARY[row["sequence"]]
    chosen = next(d for d in result["directions"] if d["id"] == primary)
    if not chosen["rating"]:
        return None
    keep = {primary, *result["required_support_ids"]}
    return {"decision_id": f"probe-social-{row['sequence']}", "lane": "social", "status": "provisional",
        "selected_direction": primary, "goal": chosen["goal"], "action": chosen["action"],
        "catalog": [d for d in single.base.old.catalog_for(row["sequence"]) if d["id"] in keep],
        "required_support_ids": result["required_support_ids"], "locked_facts": result["locked_facts"]}


def fulfillment_audit():
    return {"name": "director_fulfillment", "full_context": False,
            "question": Path("prompts/director-fulfillment-audit.md").read_text()}


def audit_input(case, audit, window):
    if audit["name"] == "director_fulfillment":
        _, marker, user = prefix(case["row"]).rpartition("\n\n## 本轮用户输入\n")
        if not marker:
            raise ValueError("Missing current user boundary")
        text = "## 本轮用户输入\n" + user.strip()
    else:
        text = audit_context(case["row"], audit.get("full_context", False), window)
    text += "\n\n## Writer 候选\n\n<draft>\n" + json.dumps(case["draft"], ensure_ascii=False) + "\n</draft>"
    authority = ("本次专项可因方向与计划的语义错配否决 social；正文实现问题只要求 Writer 返修。"
                 if audit["name"] == "director_fulfillment" else AUTHORITY)
    text += "\n\n## Provisional Director result\n" + authority + "\n" + json.dumps(case["packet"], ensure_ascii=False)
    text += "\n\n## 本次唯一审查问题\n\n" + audit["question"].strip()
    return text


def audit_call(case, audit, system, window):
    text = audit_input(case, audit, window)
    if audit["name"] == "director_fulfillment":
        # Do not carry the full character guide or the old veto threshold into this specialist.
        system = "你是独立的 Director 目的落实审查员。仅执行本次专项问题，按指定 JSON schema 返回。"
    start = time.monotonic()
    with CodexProbe() as client:
        result = client.call(system, text, AUDIT)
    result["wall_including_setup_ms"] = round((time.monotonic() - start) * 1000)
    issues = []
    for rejection in result["value"]["director_rejections"]:
        if rejection["decision_id"] != case["packet"]["decision_id"] or rejection["lane"] != "social":
            issues.append("wrong_rejection_target")
        if audit["name"] in {"continuity_reality", "response_selection_drift"}:
            issues.append("unauthorized_social_rejection")
    if result["value"]["director_rejections"] and result["value"]["outcome"] != "revise":
        issues.append("rejection_requires_revision")
    expected_time = audit["name"] == "continuity_reality"
    if expected_time != (result["value"]["elapsed_minutes"] is not None):
        issues.append("elapsed_minutes_contract")
    return {**result, "stage": "audit", "audit": audit["name"],
        "full_context": audit.get("full_context", False), "validation_issues": issues,
        "input_sha256": hashlib.sha256(json.dumps([system, text, AUDIT], ensure_ascii=False, sort_keys=True).encode()).hexdigest()}


def run(inputs, output, flash):
    config = tomllib.loads(Path("prompts.toml").read_text())
    shared = Path(config["shared_instructions_file"]).read_text()
    director_system = shared + "\n\n" + Path("prompts/director-facet-no-draft-v13.md").read_text()
    writer_system = shared + "\n\n" + Path(config["writer"]["instructions_file"]).read_text()
    corrector_system = shared + "\n\n" + Path(config["corrector"]["instructions_file"]).read_text()
    rows = [json.loads(line) for line in Path(inputs).read_text().splitlines()]
    if len(rows) != 4 or {r["sequence"] for r in rows} != set(single.base.old.PRIMARY):
        raise ValueError("Expected exactly four regression cases")
    # Keep this historical probe's original six plus its archived experiment contract.
    base_audits = [a for a in config["corrector"]["audits"] if a["name"] != "director_fulfillment"]
    assert len(base_audits) == 6
    audits = [*base_audits, fulfillment_audit()]
    with open(output, "x") as out:
        def save(seq, record):
            out.write(json.dumps({"version": "v16-fulfillment", "sequence": seq,
                "selection_mode": "fixed_regression_not_random", **record}, ensure_ascii=False) + "\n")
            out.flush()
        cases = []
        for row in rows:
            seq = row["sequence"]
            print(f"{seq}: Flash director", flush=True)
            result = flash(director_system, single.build_input(row), single.SCHEMA)
            errors, warnings = single.validate(result["value"], single.base.old.catalog_for(seq), {}, single.base.old.PRIMARY[seq])
            save(seq, {"stage": "director", **result, "validation_issues": errors, "warnings": warnings})
            if errors or result["value"]["status"] == "blocked":
                continue
            packet = selected_packet(row, result["value"])
            if packet is None:
                save(seq, {"stage": "skipped", "reason": "fixed_direction_unavailable"})
                continue
            text = writer_prefix(row) + "\n\n## 本轮待实现的Director选择\n" + json.dumps(packet, ensure_ascii=False)
            text += "\n\n## 任务\n依共同指南承接本轮用户输入，返回经过分钟数与完整本轮正文，不生成选项。自然实现选中方向的目的和行动，必要时保留最低响应。候选及其摘要不是历史证据；事实与权限以原始历史、用户输入及共同指南为准。这个Director结果尚待审查，不宣称已通过Corrector。"
            print(f"{seq}: Flash writer", flush=True)
            writer = flash(writer_system, text, DRAFT)
            draft = {**writer["value"], "options": []}
            save(seq, {"stage": "writer", **writer, "selected_packet": packet})
            cases.append({"row": row, "draft": draft, "packet": packet})
        for case in cases:
            seq = case["row"]["sequence"]
            print(f"{seq}: seven Codex audits", flush=True)
            start = time.monotonic()
            with concurrent.futures.ThreadPoolExecutor(max_workers=len(audits)) as pool:
                jobs = {pool.submit(audit_call, case, a, corrector_system,
                                    config["corrector"]["sliding_window_turns"]): a["name"]
                        for a in audits}
                for job in concurrent.futures.as_completed(jobs):
                    name = jobs[job]
                    try:
                        result = job.result()
                    except Exception as error:
                        save(seq, {"stage": "audit_error", "audit": name, "error": str(error)})
                        print(f"{seq}: {name} failed (no retry)", flush=True)
                    else:
                        save(seq, result)
                        print(f"{seq}: {name} {result['value']['outcome']} {result['duration_ms']}ms", flush=True)
            save(seq, {"stage": "audit_wall", "duration_ms": round((time.monotonic() - start) * 1000)})


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini key (not logged): ")
    run(args.inputs, args.output, single.base.old.gemini_client(key, "medium", "gemini-3.8-flash"))

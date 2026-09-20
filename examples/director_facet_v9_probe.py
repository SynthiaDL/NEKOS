"""v9 regression probe. No production writes, retries or implicit rerolls.

Runs the same four v8 primary directions to isolate prompt/implementation changes.
Also records the ordinary seeded draw; it is not used for this regression pass.
"""
import argparse
import getpass
import hashlib
import http.client
import json
import os
from pathlib import Path
import time
import urllib.request

import director_facet_probe as v8

PRIMARY = {36: "香草.curiosity", 40: "巧克力.share_vanilla", 42: "椰子.seek_closeness", 45: "枫.own_preference"}
TRIGGERED = {"香草.correct_chocola", "巧克力.seek_praise", "椰子.prove_reliable",
             "椰子.ask_meaning", "椰子.rival_azuki", "枫.fear", "桂.serious_care", "桂.body_association"}
BOUNDARIES = {
    "cat_play": "目的在于玩、探索或逗趣，可由交谈、表情、现成食物和身体感受提供机会；玩具和追逐只是其中一种，不是必要条件。不能凭空创造强烈本能或让别人已配合。",
    "cat_touch": "目的在于当下的感官舒适；可以主动趋近，但不能把请求触碰写成对方已经摸了。与获得恋人关注可并存，不默认两者同义。",
    "香草.personal_want": "直接表达想要怎样的舒适、休息、陪伴；声线简洁，不自动转为冷面笑话。",
    "香草.curiosity": "目的在于了解未知的具体内容；不是为了给出解释、诊断或收束笑点。",
    "巧克力.share_vanilla": "想让香草参与或回应同一感受/发现；不是借香草作比较再索取主人注意。",
    "椰子.share_interest": "目的在于共同享受她喜欢的食物、新鲜事物或体验；完成家务和分享工作成果不自动属于此方向。",
    "椰子.seek_closeness": "想靠近、相处或获得恋人注意本身；不能仅靠汇报成绩换夸奖来实现。她无需先证明有用才可以提出亲近。",
    "椰子.prove_reliable": "这是受实际事件触发的不安补偿，不包括普通主动亲近、正常高兴或自然汇报。草稿自己已写不安不能作为触发。",
    "枫.private_closeness": "普通主动愿望；有可交谈或相处的机会即可考虑，不要求嘉祥先称赞、暗示或邀约，不强行给出高权重。",
    "枫.own_preference": "目的在于选择自己实际喜欢的活动，可以喜欢、好奇或不喜欢；不是证明比别人高雅，不自动用轻蔑他人的措辞。",
    "桂.own_enjoyment": "须让桂自己想享受的内容可见；协助枫、劝枫换心情并不能替代桂自己的欲望。",
}
STR = v8.STR
STRS = v8.STRS
BOOL = {"type": "boolean"}
EVIDENCE = v8.obj({"source": {"type": "string", "enum": ["history", "current_input", "draft", "scope"]}, "quote": STR})
PROTOCOL = """\n## 引用接口补充 v9.2
source=history仅指“当前时间”标题以前的已提交历史和Director记录；current_input仅指“本轮用户输入”区块；draft仅指Writer候选narrative原文；scope仅指“固定范围”区块。固定范围也是实验约束的有效来源，不要标成current_input。
required_support_ids只能引用本次目录中的方向ID。范围外人物必须保留的事实或反应写入locked_facts（组合时写入grounding），不能创建范围外方向ID。
本实验重选的是人物回应，不是镜头起点。当前初稿已建立的客观位置、分组、手中物品和动作进度在未与已提交事实冲突时保持不变；这些可能是本轮正常推进，不能因历史里上一拍还在别处而回退到旧位置。locked_facts须简记本次实际局部位置和人物分组，sample不得另造镜头起点。若初稿位置本身明确违反历史，指出冲突并blocked，不暗中选择一个新位置。
"""
FIRST_SCHEMA = v8.obj({"locked_facts": STRS, "required_support_ids": STRS,
    "directions": {"type": "array", "items": v8.obj({"id": STR, "available": BOOL,
        "trigger_status": {"type": "string", "enum": ["met", "unmet", "not_required"]},
        "rating": {"type": "integer", "minimum": 0, "maximum": 5}, "primary_eligible": BOOL,
        "original_present": BOOL, "sampling_group": STR, "goal": STR,
        "evidence": {"type": "array", "items": EVIDENCE}, "reason": STR})}})
SECOND_SCHEMA = v8.obj({"status": {"type": "string", "enum": ["compose", "blocked"]},
    "primary_id": STR, "primary_goal": STR, "success_signal": STR,
    "support_ids": STRS, "combination_reason": STR, "beat": STR, "sample": STR,
    "grounding": {"type": "array", "items": v8.obj({"claim": STR, "evidence": EVIDENCE})},
    "downstream_adjustments": STRS, "risks": STRS})


def catalog_for(seq):
    return [{"id": char + "." + id_, "character": char, "direction": name,
             "basis_condition": basis, "requires_trigger": char + "." + id_ in TRIGGERED,
             "semantic_boundary": BOUNDARIES.get(char + "." + id_, BOUNDARIES.get(id_, "按指南中本方向的实际目的理解，不用相邻动机替代。"))}
            for char in v8.FOCI[seq] for id_, name, basis in v8.PERSONAL[char] + v8.COMMON]


def source_parts(row):
    text = row["input"]
    return {"history": text.split("## 当前时间")[0],
            "current_input": text.split("## 本轮用户输入\n\n", 1)[1].split("\n\n## Writer 候选", 1)[0],
            "draft": json.loads(text.split("<draft>\n", 1)[1].split("\n</draft>", 1)[0])["narrative"],
            "scope": row["focus"]}


def quote_issues(evidence, sources, prefix):
    return [prefix + ":unmatched_quote"] if not evidence["quote"].strip() or evidence["quote"] not in sources[evidence["source"]] else []


def validate_first(result, catalog, sources):
    issues = []
    expected = {d["id"]: d for d in catalog}
    ids = [d["id"] for d in result["directions"]]
    if set(ids) != set(expected) or len(ids) != len(set(ids)):
        issues.append("direction_coverage")
    for d in result["directions"]:
        id_ = d["id"]
        if id_ not in expected:
            continue
        if d["available"] != (d["rating"] > 0) or (not d["available"] and d["primary_eligible"]):
            issues.append(id_ + ":availability_weight")
        triggered = expected[id_]["requires_trigger"]
        if (triggered and d["trigger_status"] == "not_required") or (not triggered and d["trigger_status"] != "not_required"):
            issues.append(id_ + ":wrong_trigger_type")
        if triggered and d["available"] and (d["trigger_status"] != "met" or not d["evidence"]):
            issues.append(id_ + ":missing_trigger")
        if d["available"] and not d["goal"].strip():
            issues.append(id_ + ":missing_goal")
        for e in d["evidence"]:
            issues.extend(quote_issues(e, sources, id_))
    available = {d["id"] for d in result["directions"] if d["available"]}
    if not set(result["required_support_ids"]) <= available:
        issues.append("unavailable_required_support")
    return issues


def validate_second(value, first, primary, sources):
    issues = []
    if value["primary_id"] != primary:
        issues.append("changed_primary")
    available = {d["id"] for d in first["directions"] if d["available"]}
    if not set(value["support_ids"]) <= available:
        issues.append("unavailable_support")
    if value["status"] == "compose" and not set(first["required_support_ids"]) <= set(value["support_ids"]) | {primary}:
        issues.append("missing_required_support")
    for item in value["grounding"]:
        issues.extend(quote_issues(item["evidence"], sources, item["claim"]))
    return issues


def thinking_config(level):
    if level not in {"low", "medium", "high"}:
        raise ValueError("Unsupported Gemini thinking level")
    return {"includeThoughts": False, "thinkingLevel": level}


def gemini_client(key, thinking_level="medium", model="gemini-3.8-flash"):
    if model not in {"gemini-3.8-flash", "gemini-3.1-pro-preview"}:
        raise ValueError("Unsupported experimental Gemini model")
    bind = os.environ.get("NEKOS_GEMINI_BIND_ADDRESS", "")
    if not bind and Path(".env").exists():
        for line in Path(".env").read_text().splitlines():
            if line.startswith("NEKOS_GEMINI_BIND_ADDRESS="):
                bind = line.split("=", 1)[1].strip().strip("\"'")
    if bind:
        class BoundHTTPSHandler(urllib.request.HTTPSHandler):
            def https_open(self, request):
                def connection(host, **kwargs):
                    return http.client.HTTPSConnection(host, source_address=(bind, 0), **kwargs)
                return self.do_open(connection, request, context=self._context)
        urllib.request.install_opener(urllib.request.build_opener(BoundHTTPSHandler()))

    def call(system, text, schema):
        payload = {"systemInstruction": {"parts": [{"text": system}]},
                   "contents": [{"role": "user", "parts": [{"text": text}]}],
                   "generationConfig": {"responseMimeType": "application/json", "responseJsonSchema": schema,
                                        "thinkingConfig": thinking_config(thinking_level)}}
        input_hash = hashlib.sha256(json.dumps([system, text, schema], ensure_ascii=False, sort_keys=True).encode()).hexdigest()
        request = urllib.request.Request(f"https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent",
            data=json.dumps(payload).encode(), headers={"x-goog-api-key": key, "Content-Type": "application/json"})
        start = time.monotonic()
        with urllib.request.urlopen(request, timeout=180) as response:
            raw = json.load(response)
        duration = round((time.monotonic() - start) * 1000)
        candidate = raw["candidates"][0]
        if candidate.get("finishReason") != "STOP":
            raise RuntimeError("Non-STOP response: " + str(candidate.get("finishReason")))
        text = "".join(p.get("text", "") for p in candidate["content"]["parts"] if not p.get("thought"))
        return {"value": json.loads(text), "usage": raw.get("usageMetadata", {}), "duration_ms": duration,
                "thinking_level": thinking_level, "input_sha256": input_hash, "model": model,
                "response_model_version": raw.get("modelVersion")}
    return call


def run(args, call):
    shared = Path("prompts/nekopara-shared-guide-post-vol4-gpt-lite.md").read_text()
    evaluate = shared + "\n\n" + Path("prompts/archive/director/director-facet-evaluate-v9.md").read_text() + PROTOCOL
    compose = shared + "\n\n" + Path("prompts/archive/director/director-facet-compose-v9.md").read_text() + PROTOCOL
    with open(args.output, "x") as out:
        for row in map(json.loads, Path(args.inputs).read_text().splitlines()):
            seq = row["sequence"]
            if seq not in args.cases:
                continue
            catalog = catalog_for(seq)
            sources = source_parts(row)
            context = row["input"] + "\n## 固定范围\n" + row["focus"] + "\n## 稳定方向表\n" + json.dumps(catalog, ensure_ascii=False)
            primary = PRIMARY[seq]
            base = {"version": "v9.2", "provider": args.provider, "model": getattr(args, "gemini_model", "gemini-3.8-flash") if args.provider == "gemini" else "gpt-5.6-sol",
                    "sequence": seq, "source_turn": row["source_turn"], "catalog": catalog,
                    "context_sha256": hashlib.sha256(context.encode()).hexdigest(),
                    "history_turns": len(row["ancestor_ids"]), "selection_mode": "fixed_v8_regression", "primary": primary}
            print(f"turn {seq}: evaluate", flush=True)
            first = call(evaluate, context, FIRST_SCHEMA)
            result = first["value"]
            issues = validate_first(result, catalog, sources)
            out.write(json.dumps(base | {"stage": "evaluate", **first, "validation_issues": issues,
                       "system_sha256": hashlib.sha256(evaluate.encode()).hexdigest(),
                       "baseline_draw": v8.draw(result, 20260919 + seq)}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"turn {seq}: evaluated {first['duration_ms']}ms, issues={issues}", flush=True)
            chosen = next((d for d in result["directions"] if d["id"] == primary), None)
            if not chosen or not chosen["available"] or not chosen["primary_eligible"]:
                print(f"turn {seq}: regression direction unavailable; not forcing it", flush=True)
                continue
            # Do not silently repair invalid output. Persist and stop this case before composition.
            if issues:
                print(f"turn {seq}: invalid first-stage output; skipped composition", flush=True)
                continue
            text = context + "\n## 第一步判断（非事实权威）\n" + json.dumps(result, ensure_ascii=False) + "\n## 本次固定主要方向\n" + primary
            second = call(compose, text, SECOND_SCHEMA)
            issues = validate_second(second["value"], result, primary, sources)
            out.write(json.dumps(base | {"stage": "compose", **second, "validation_issues": issues,
                       "system_sha256": hashlib.sha256(compose.encode()).hexdigest()}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"turn {seq}: composed {second['duration_ms']}ms, status={second['value']['status']}, issues={issues}", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    parser.add_argument("--provider", choices=["gemini", "sol"], default="sol")
    parser.add_argument("--cases", type=lambda value: [int(x) for x in value.split(",")], default=[36, 40, 42, 45])
    parser.add_argument("--thinking-level", choices=["low", "medium", "high"], default="medium")
    parser.add_argument("--gemini-model", choices=["gemini-3.8-flash", "gemini-3.1-pro-preview"], default="gemini-3.8-flash")
    args = parser.parse_args()
    if args.provider == "gemini":
        key = getpass.getpass("Temporary Gemini key (not logged): ")
        assert key
        run(args, gemini_client(key, args.thinking_level, args.gemini_model))
    else:
        from facet_codex_adapter import CodexProbe
        with CodexProbe() as client:
            run(args, client.call)


if __name__ == "__main__":
    main()

"""Offline full-history Gemini facet probe: four cases, two calls each, no retries.

Inputs come from director_facet_export against a disposable SQLite backup.
Credentials are read with getpass, never written to artifacts.
"""
import argparse
import getpass
import hashlib
import http.client
import json
import os
from pathlib import Path
import random
import time
import urllib.request

COMMON = [
    ("cat_touch", "享受亲密触碰并主动趋近", "实际触碰或可感知的亲近机会；不能把别人被摸写成自己已被摸"),
    ("cat_food", "食物与感官享受", "有可感知的食物、香气等；不补造饥饿或新餐饮安排"),
    ("cat_play", "好奇、游戏和感官探索", "有眼前可探索的刺激，不凭空增加道具或固定追逐习惯"),
]
PERSONAL = {
    "香草": [
        ("dry_humor", "压缩的冷面反差笑话", "事实支持字面反差，不转成长篇分析"),
        ("personal_want", "直接表达自己的舒适、休息或亲近愿望", "短句或行动；不要求愿望早已说出口"),
        ("share_chocola", "与巧克力分享感受和亲近", "双方实际可互动，不擅自移动或隔空对话"),
        ("curiosity", "对陌生内容短问、观察", "确有尚不理解的内容，不替别人诊断"),
        ("correct_chocola", "接住或纠正巧克力", "巧克力实际慌乱、遗漏重要步骤或将要造成后果"),
    ],
    "巧克力": [
        ("seek_affection", "直接争取主人的关注和亲近", "自身当前想要的亲近；不替主人答应"),
        ("share_vanilla", "与香草分享感受、发现和喜欢", "在场知情、有具体可分享内容，不只换措辞争宠"),
        ("explore", "直觉驱动的好奇探索", "当前可感知的新奇内容"),
        ("focused_care", "专心完成事情或直接关心", "有清楚目标或实际担忧，不凭空新增管理职责"),
        ("seek_praise", "费力完成后讨肯定", "自己刚完成觉得费力的事情"),
    ],
    "椰子": [
        ("prove_reliable", "担心不可靠而过度保证、补偿", "实际事件使她怀疑可靠、可爱或是否被需要；普通关注不够"),
        ("share_interest", "把眼前高兴和兴趣分享给身边人", "已有新鲜事物、食物、游戏或共同体验"),
        ("seek_closeness", "主动靠近、索取亲近和专属关注", "当前可接触的关系对象；不宣告他人未表达的动机"),
        ("ask_meaning", "追问不懂的具体意思", "确有不懂的词语或抽象说法，不写成普遍迟钝"),
        ("rival_azuki", "与红豆较劲、反击", "可感知的挑衅或正在进行的争执"),
    ],
    "枫": [
        ("music", "继续认真投入音乐目标", "音乐活动实际正在进行"),
        ("own_preference", "按自己的审美和兴趣选择", "可以普通喜欢、嫌弃或好奇，不必专业评审"),
        ("private_closeness", "争取嘉祥私人陪伴", "有当前机会，用体面表达而非替嘉祥承诺"),
        ("with_cinnamon", "与桂一起活动或协商不同去向", "现有共同关系和各自目标，不强制绑定或分开"),
        ("fear", "鬼屋、黑暗触发的强烈反应", "已有鬼屋式惊吓或怕黑条件，恐龙一词不够"),
    ],
    "桂": [
        ("with_maple", "参与枫的音乐或共同活动", "音乐目标实际正在进行，不固定充当劝说者"),
        ("own_enjoyment", "表达自己的玩心、好奇和享受", "有眼前兴趣，可以独立选择去向，不持续无条件侍奉"),
        ("closeness", "主动争取亲近、共同享受", "低强度恋爱愿望不要求情色条件，但不能替对方答应"),
        ("serious_care", "停止玩笑、认真陪伴", "亲近者明确显露疲惫、痛苦或认真感情"),
        ("body_association", "身体语境中的亲密联想", "明确身体意味或持续私密接触，普通词语双关不够"),
    ],
}
FOCI = {36: ["香草"], 40: ["巧克力"], 42: ["椰子"], 45: ["枫", "桂"]}

EVALUATE = """执行离线人物演出方向覆盖实验，不写正式正文，不生成世界随机结果。
完整原始历史及人设是依据，方向表只是稳定索引，不增加设定。对表中每项恰好评估一次，包括典型方向、其他侧面和猫娘通用方向；不能先挑喜欢的方向再遗漏其他项。
rating: 0=当前不可用，1/2/3/4/5=极低/低/中/高/极高的语境适配，映射相对权重1/2/4/8/16。缺强触发、违背事实或必须越过嘉祥权限的方向给0，不能低概率放行。普通新愿望不要求历史已说过；不因罕见而自动判非法。
original_present 标记初稿是否已经实际表现该方向。evidence 用简短原文引用或可核对的具体事实；不要凭空补条件。一个方向若只有作为辅助反应才适用，primary_eligible=false，仍可给非0评级。
相同动机不得因不同id重复获得抽签份额：等价方向使用相同sampling_group，不同人物不得共用group；不是要求把所有相关方向都合并。通用与个人目录中如有重叠需合并。
必须保留的最低触发响应列入required_support_ids，不因随机选择丢弃。locked_facts只列不可改的历史、玩家动作、权限和本场景限定；当前初稿焦点人物尚未提交的回应可在范围内重选。
本实验没有可靠的历史逐方向计数，不能虚构长期统计，不自行实施轮换。
"""
COMPOSE = """执行第二步：已抽中主要方向，不能改抽或暗中退回最典型的动机。基于同一完整历史，将它具体化为一个当前局部关系/人物表现。
本次允许重选的只有固定范围内未提交的NPC回应；既有历史、玩家动作、限定结果和其他人物立场不变。保留第一步识别的最低响应，不新增未来任务来凑差异，不强制所有在场者发言。
可以加入其他非0方向作为辅助，但必须服务于主要方向，不把多个互斥反应拼接；指出support_ids及组合理由。其他人物需要响应时可以留出空间，不替嘉祥行动。
输出一个简短具体beat和一个局部示例片段，不输出整轮改写，不声称已通过Corrector。若抽中方向实际上无法合法实现，status=blocked并说明原因，不能偷偷换方向。
"""

def obj(properties):
    return {"type": "object", "properties": properties, "required": list(properties), "additionalProperties": False}

STR = {"type": "string"}
STRS = {"type": "array", "items": STR}
FIRST_SCHEMA = obj({
    "locked_facts": STRS, "required_support_ids": STRS,
    "directions": {"type": "array", "items": obj({"id": STR,
        "rating": {"type": "integer", "minimum": 0, "maximum": 5},
        "primary_eligible": {"type": "boolean"}, "original_present": {"type": "boolean"},
        "sampling_group": STR, "evidence": STR, "reason": STR})},
})
SECOND_SCHEMA = obj({"status": {"type": "string", "enum": ["compose", "blocked"]},
    "primary_id": STR, "support_ids": STRS, "combination_reason": STR, "beat": STR,
    "sample": STR, "preserved_facts": STRS, "risks": STRS})

def draw(result, seed):
    groups = {}
    for d in result["directions"]:
        if d["rating"] and d["primary_eligible"]:
            groups.setdefault(d["sampling_group"], []).append(d)
    if not groups:
        return {"selected_id": None, "groups": []}
    rng = random.Random(seed)
    pool = [{"id": k, "weight": max(2 ** (d["rating"] - 1) for d in ds),
             "members": [d["id"] for d in ds]} for k, ds in sorted(groups.items())]
    total = sum(g["weight"] for g in pool)
    roll = rng.randrange(total)
    cursor = roll
    for group in pool:
        if cursor < group["weight"]:
            member_roll = rng.randrange(len(group["members"]))
            return {"seed": seed, "groups": pool, "raw_roll": roll, "total_weight": total,
                    "member_roll": member_roll, "selected_id": group["members"][member_roll],
                    "hazard": "disabled_no_annotated_history"}
        cursor -= group["weight"]

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output")
    args = parser.parse_args()
    key = getpass.getpass("Temporary Gemini API key (not logged): ")
    assert key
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
    shared = Path("prompts/nekopara-shared-guide-post-vol4-gpt-lite.md").read_text()
    def call(instructions, text, schema):
        payload = {"systemInstruction": {"parts": [{"text": shared + "\n\n" + instructions}]},
            "contents": [{"role": "user", "parts": [{"text": text}]}],
            "generationConfig": {"responseMimeType": "application/json", "responseJsonSchema": schema,
                                 "thinkingConfig": {"includeThoughts": False}}}
        req = urllib.request.Request("https://generativelanguage.googleapis.com/v1beta/models/gemini-3.8-flash:generateContent",
            data=json.dumps(payload).encode(), headers={"x-goog-api-key": key, "Content-Type": "application/json"})
        start = time.monotonic()
        with urllib.request.urlopen(req, timeout=180) as response:
            raw = json.load(response)
        duration = round((time.monotonic() - start) * 1000)
        candidate = raw["candidates"][0]
        if candidate.get("finishReason") != "STOP":
            raise RuntimeError("Non-STOP response: " + str(candidate.get("finishReason")))
        text = "".join(p.get("text", "") for p in candidate["content"]["parts"] if not p.get("thought"))
        return {"value": json.loads(text), "usage": raw.get("usageMetadata", {}), "duration_ms": duration,
                "request_sha256": hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()}
    with open(args.output, "x") as out:
        for row in map(json.loads, Path(args.inputs).read_text().splitlines()):
            seq = row["sequence"]
            catalog = [{"id": char + "." + id_, "character": char, "direction": name, "basis_condition": basis}
                       for char in FOCI[seq] for id_, name, basis in PERSONAL[char] + COMMON]
            context = row["input"] + "\n## 固定范围\n" + row["focus"] + "\n## 稳定方向表\n" + json.dumps(catalog, ensure_ascii=False)
            base = {"sequence": seq, "source_turn": row["source_turn"], "catalog": catalog, "model": "gemini-3.8-flash",
                    "context_sha256": hashlib.sha256(context.encode()).hexdigest(),
                    "shared_sha256": hashlib.sha256(shared.encode()).hexdigest(), "history_turns": len(row["ancestor_ids"])}
            print(f"turn {seq}: evaluate", flush=True)
            first = call(EVALUATE, context, FIRST_SCHEMA)
            result = first["value"]
            ids = [d["id"] for d in result["directions"]]
            assert len(ids) == len(set(ids)) and set(ids) == {d["id"] for d in catalog}, "direction coverage failed"
            assert set(result["required_support_ids"]) <= set(ids)
            assert all(0 <= d["rating"] <= 5 for d in result["directions"])
            selection = draw(result, 20260919 + seq)
            out.write(json.dumps(base | {"stage": "evaluate", **first, "selection": selection}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"turn {seq}: {first['duration_ms']}ms, selected={selection['selected_id']}", flush=True)
            if selection["selected_id"] is None:
                continue
            # Always exercise composition in this probe, even if production could keep the draft.
            second = call(COMPOSE, context + "\n## 第一步判定\n" + json.dumps(result, ensure_ascii=False)
                          + "\n## 抽中主要方向\n" + selection["selected_id"], SECOND_SCHEMA)
            value = second["value"]
            eligible = {d["id"] for d in result["directions"] if d["rating"] > 0}
            issues = []
            if value["primary_id"] != selection["selected_id"]:
                issues.append("changed_primary")
            if not set(value["support_ids"]) <= eligible:
                issues.append("unavailable_support")
            if not set(result["required_support_ids"]) <= set(value["support_ids"]) | {value["primary_id"]}:
                issues.append("missing_required_support")
            out.write(json.dumps(base | {"stage": "compose", **second, "selection": selection, "validation_issues": issues}, ensure_ascii=False) + "\n")
            out.flush()
            print(f"turn {seq}: compose {second['duration_ms']}ms, status={value['status']}, issues={issues}", flush=True)

if __name__ == "__main__":
    main()

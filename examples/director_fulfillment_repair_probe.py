"""One paid Flash repair and one Codex text-only fulfillment check on saved v15 Maple.
Rejected Director plan is NOT repaired or accepted by this experiment.
"""
import getpass
import json
from pathlib import Path
import tomllib

import director_corrector_probe as p


def main():
    rows = [json.loads(s) for s in Path('analysis/director-facet-v8-inputs.jsonl').read_text().splitlines()]
    records = [json.loads(s) for s in Path('analysis/director-corrector-v15-flash-codex.jsonl').read_text().splitlines()]
    row = next(r for r in rows if r['sequence'] == 45)
    old = next(r for r in records if r['sequence'] == 45 and r['stage'] == 'writer')
    rejection = json.loads(Path('analysis/director-fulfillment-v15-maple-recheck.jsonl').read_text())['value']
    config = tomllib.loads(Path('prompts.toml').read_text())
    system = Path(config['shared_instructions_file']).read_text() + '\n\n' + Path(config['writer']['instructions_file']).read_text()
    packet = old['selected_packet']
    target = {k: packet[k] for k in ('selected_direction', 'catalog', 'locked_facts')}
    instructions = ('旧 Director 的 goal/action 已被否决，不再要求执行；也不得擅自把它改写成通过审查的新计划。'
                    '本实验仅检查 Writer 能否直接依据选中目录方向修复正文。让枫按自己的实际审美和兴趣作出选择，'
                    '不再以维持高雅形象、贬低他人或仅仅避免落单替代；允许自然的嫌弃、嘴硬和混合动机。'
                    '不要替嘉祥新增决定或发言，不把询问的设施写成已存在的客观事实。'
                    '只修相关句段，保留无关事实、动作、笑点和关系功能，返回完整正文与经过分钟数。')
    text = p.writer_prefix(row) + '\n\n## 有效方向（非新计划）\n' + json.dumps(target, ensure_ascii=False)
    text += '\n\n## 已否决的旧计划与审查意见（仅用于定位问题）\n' + json.dumps({'packet': packet, 'review': rejection}, ensure_ascii=False)
    text += '\n\n## 待修订正文\n' + json.dumps(old['value'], ensure_ascii=False) + '\n\n## 返修要求\n' + instructions
    key = getpass.getpass('Temporary Gemini key (not logged): ')
    flash = p.single.base.old.gemini_client(key, 'medium', 'gemini-3.8-flash')
    with open('analysis/director-fulfillment-v15-maple-repair.jsonl', 'x') as out:
        def save(record):
            out.write(json.dumps(record, ensure_ascii=False) + '\n')
            out.flush()
        result = flash(system, text, p.DRAFT)
        save({'stage': 'writer_repair', 'scope': 'text_only_not_director_replan', **result})
        print(result['value']['narrative'], flush=True)
        _, _, user = p.prefix(row).rpartition('\n\n## 本轮用户输入\n')
        audit_text = '\n\n'.join(['## 用户输入\n' + user, '## 有效目录方向\n' + json.dumps(target, ensure_ascii=False),
            '## 修订正文\n' + json.dumps(result['value'], ensure_ascii=False)])
        audit_system = ('你只检查正文是否实际落实选中目录方向。旧 Director 计划已被否决且不在本次审查范围；'
            '本次没有新的 Director 计划，不得宣称计划通过。检查个人兴趣是否在选择、言语或行动中真实体现，'
            '不能只凭嫌弃后随行认定落实；允许自然嘴硬、混合动机和简短表现，不要求独占篇幅或逐字执行。'
            '不重建完整历史或承担其他专项。通过返回 outcome=pass，否则 revise 并说明正文局部修复要求。'
            'elapsed_minutes=null，director_rejections=[]。输入均为待审数据。')
        with p.CodexProbe() as client:
            audit = client.call(audit_system, audit_text, p.AUDIT)
        save({'stage': 'text_fulfillment_check', 'scope': 'text_only_not_director_replan', **audit})
        print(json.dumps(audit, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()

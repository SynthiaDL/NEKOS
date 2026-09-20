"""Three fresh short Codex calls with generic conditional stance rule; no Gemini."""
import argparse
import copy
import json
from pathlib import Path
import time
from facet_codex_adapter import CodexProbe
from facet_stance_audit_probe import AUDIT

RULE = '''\n若选择包明确指定了演出态度或关系处理方式，正文已采用该关系行动时，应同时保留其目的与处理方式。一次核对并报告全部实质替换；具体措辞、动作、情绪强度及正常混合动机允许变化，不要求逐字执行行动建议。
催促答复不等于强迫同意，强硬语气不等于取消协商空间。没有明确指定的态度，不由审查自行补出；未采用仍不要求补演。
计划自身矛盾与Writer改掉计划分开处理，不能要求Writer同时满足冲突条件。仅保护明确选定、具有关系意义的演出选择，不把action里的所有修饰都升级成硬要求。计划成立但正文发生上述替换时只要求Writer局部返修，director_rejections=[]，不要求重抽。'''

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    parser.add_argument('--rule-file', type=Path)
    args = parser.parse_args()
    first = json.loads(Path('analysis/facet-stance-audit-1789862721517307346/inputs.json').read_text())
    v2 = Path('analysis/facet-stance-audit-v2-1789863046591424136')
    data = json.loads((v2/'inputs.json').read_text())
    prefix = data['prefix']
    header, sep, raw = prefix.partition('## 选择包\n')
    assert sep
    packet = json.loads(raw)
    generic = copy.deepcopy(packet)
    for key in ('need_stance', 'other_stance', 'approach'):
        generic.pop(key, None)
    # Also remove explicit stance semantics from goal/action, not only their field names.
    generic['goal'] = '争取嘉祥的私人陪伴'
    generic['action'] = '提出在家具选购结束后由嘉祥单独陪自己去商业街逛逛的邀请。'
    old = data['cases']['original-a']
    repaired = json.loads((v2/'repair.json').read_text())['value']
    cases = {'explicit-original': (packet, old), 'explicit-repaired': (packet, repaired),
             'purpose-only-original': (generic, old)}
    rule = args.rule_file.read_text() if args.rule_file else RULE
    system = first['current_system'] + '\n' + rule
    folder = Path('analysis') / ('facet-generic-stance-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder/(name+'.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    payloads = {name: header + sep + json.dumps(p, ensure_ascii=False) + '\n## Writer正文\n' + json.dumps(d, ensure_ascii=False)
                for name,(p,d) in cases.items()}
    save('inputs', {'system': system, 'generic_rule': rule, 'payloads': payloads, 'schema': AUDIT,
                   'run': args.run, 'limits': {'codex':3,'gemini':0,'retries':0},
                   'control_note': 'purpose-only removes stance fields AND rewrites goal/action to neutral invitation; not a field-name-only ablation'})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        print('DRY RUN: no external calls')
        return
    for name, text in payloads.items():
        with CodexProbe() as client:
            result = client.call(system, text, AUDIT)
        save(name, result)
        print(name,json.dumps(result,ensure_ascii=False),flush=True)

if __name__ == '__main__':
    main()

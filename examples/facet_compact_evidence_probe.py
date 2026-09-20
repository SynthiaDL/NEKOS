"""Compact visible observation/check rows with prior turn; three Codex calls."""
import argparse
import copy
import json
from pathlib import Path
import time

from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR
from facet_stance_audit_probe import AUDIT

RULE = '''\n本实验要求在短输出中先留下最小可核对证据，再给总体结论。observed_interactions按当前正文顺序列出与选择包要求有关的实际互动；每项仅写稳定id、actor、targets、act，act用正文短句或紧凑释义。必须包含直接对白造成的斥责、邀请、拒绝、答复催促和对象切换；不得用动作中的态度概括代替相反对白。不要收录与计划要求无关的普通身体细节。
stance_checks逐项覆盖选择包明确规定的态度或关系处理要求；没有额外要求时为空。每项写简短requirement、verdict、support_ids和counter_ids。必须从observed_interactions的全部项中同时寻找支持与反向行为；同一项有未被先后变化、对象差异或条件差异解释的直接反向互动时，不得判fulfilled。全部检查后再生成正常审查结果。
计划成立、关系行动已采用且任一明确态度被替换时requires_revision=true、director_rejections=[]；review一次汇总所有替换与最小修复。未采用不补演，证据不足不当作违反，不逐字执行action；允许混合动机、羞恼、强硬和催答复，催答复不等于强迫同意。一般目的、玩家权限与普通动作细节不作为额外态度要求。'''


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = json.loads(Path('analysis/facet-prior-turn-1789865115501815030/inputs.json').read_text())
    base = json.loads(Path('analysis/facet-stance-audit-1789862721517307346/inputs.json').read_text())
    interaction = obj({'id': STR, 'actor': STR, 'targets': {'type': 'array', 'items': STR}, 'act': STR})
    check = obj({'requirement': STR,
                 'verdict': {'type': 'string', 'enum': ['fulfilled', 'replaced', 'unclear', 'not_adopted']},
                 'support_ids': {'type': 'array', 'items': STR},
                 'counter_ids': {'type': 'array', 'items': STR}})
    schema = copy.deepcopy(AUDIT)
    schema['properties'] = {'observed_interactions': {'type': 'array', 'items': interaction, 'maxItems': 10},
                            'stance_checks': {'type': 'array', 'items': check, 'maxItems': 6},
                            **schema['properties']}
    schema['required'] = ['observed_interactions', 'stance_checks', *schema['required']]
    system = base['current_system'] + '\n' + RULE
    folder = Path('analysis') / ('facet-compact-evidence-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'system': system, 'schema': schema, 'payloads': prior['payloads'], 'run': args.run,
                    'limits': {'codex': 3, 'gemini': 0, 'retries': 0}})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        return
    for name, text in prior['payloads'].items():
        with CodexProbe() as client:
            result = client.call(system, text, schema)
        ids = {row['id'] for row in result['value']['observed_interactions']}
        for row in result['value']['stance_checks']:
            assert set(row['support_ids'] + row['counter_ids']) <= ids
        save(name, result)
        print(name, json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()

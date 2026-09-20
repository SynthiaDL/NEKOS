"""Atomic must/must_not performance contract over the same three cases."""
import argparse
import copy
import json
from pathlib import Path
import time

from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR
from facet_stance_audit_probe import AUDIT

RULE = '''\n若选择包含performance_contract，将其中每条must和must_not视为Director已经明确选定的原子关系演出条件；审查不改写其含义，也不以总体目的已经实现抵消单项违反。先从当前正文按顺序提取与这些条件相关的实际互动到observed_interactions，包含直接对白、对象转换和必要动作，不用概括性动作盖过具体对白。
contract_checks必须逐条覆盖全部must/must_not，原样保留condition并列出support_ids、counter_ids。must有直接支持且没有未解释的反向行为才fulfilled；must_not只要出现其禁止行为即violated，否则satisfied。对象、先后或条件不同可解释表面冲突，但必须在review说明。普通措辞、姿态和未列入契约的混合动机不受限制。
正文未采用整个关系行动时仍不要求补演；一旦采用，任何must未满足或must_not被违反都要求局部返修，director_rejections=[]。不得删除已采用行动逃避修复，不要求逐字执行action。催答复不等于强迫同意，除非契约另有更具体规定。没有performance_contract时不从自由文本自行生成原子禁令，继续原有目的审查。'''


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = json.loads(Path('analysis/facet-prior-turn-1789865115501815030/inputs.json').read_text())
    base = json.loads(Path('analysis/facet-stance-audit-1789862721517307346/inputs.json').read_text())
    payloads = copy.deepcopy(prior['payloads'])
    contract = {
        'must': [
            {'id': 'own_desire', 'condition': '红豆明确把想与嘉祥单独相处本身作为邀请理由。'},
            {'id': 'ask_player', 'condition': '红豆向嘉祥提出单独同行的邀请，并把是否答应留给嘉祥。'},
        ],
        'must_not': [
            {'id': 'no_reply_vanilla', 'condition': '红豆不得直接回应、反驳或斥责香草刚才对她的调侃。'},
            {'id': 'no_merit_excuse', 'condition': '红豆不得用自己帮忙、立功或应得回报作为邀请理由。'},
        ],
    }
    for name in ('explicit-original', 'explicit-repaired'):
        before, marker, after = payloads[name].partition('## 选择包\n')
        raw, marker2, tail = after.partition('\n## Writer正文\n')
        assert marker and marker2
        packet = json.loads(raw)
        packet['performance_contract'] = contract
        payloads[name] = before + marker + json.dumps(packet, ensure_ascii=False) + marker2 + tail
    interaction = obj({'id': STR, 'actor': STR, 'targets': {'type': 'array', 'items': STR}, 'act': STR})
    check = obj({'id': STR, 'kind': {'type': 'string', 'enum': ['must', 'must_not']},
                 'condition': STR,
                 'verdict': {'type': 'string', 'enum': ['fulfilled', 'unfulfilled', 'satisfied', 'violated', 'not_adopted']},
                 'support_ids': {'type': 'array', 'items': STR},
                 'counter_ids': {'type': 'array', 'items': STR}})
    schema = copy.deepcopy(AUDIT)
    schema['properties'] = {'observed_interactions': {'type': 'array', 'items': interaction, 'maxItems': 10},
                            'contract_checks': {'type': 'array', 'items': check, 'maxItems': 8},
                            **schema['properties']}
    schema['required'] = ['observed_interactions', 'contract_checks', *schema['required']]
    system = base['current_system'] + '\n' + RULE
    folder = Path('analysis') / ('facet-atomic-contract-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'system': system, 'schema': schema, 'payloads': payloads, 'contract': contract,
                    'run': args.run, 'limits': {'codex': 3, 'gemini': 0, 'retries': 0}})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        return
    for name, text in payloads.items():
        with CodexProbe() as client:
            result = client.call(system, text, schema)
        save(name, result)
        print(name, json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()

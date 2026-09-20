"""Three isolated current-fulfillment regression calls; no Writer or gameplay writes."""
import concurrent.futures
import argparse
import copy
import json
from pathlib import Path
import time
import tomllib

from director_corrector_probe import AUDIT, prefix
from facet_codex_adapter import CodexProbe


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--case', choices=['original_plan_original_text', 'valid_plan_original_text', 'valid_plan_repaired_text'])
    args = parser.parse_args()
    def records(path):
        return [json.loads(s) for s in Path(path).read_text().splitlines()]

    old = next(r for r in records('analysis/director-corrector-v15-flash-codex.jsonl')
               if r.get('sequence') == 45 and r.get('stage') == 'writer')
    repaired = next(r['value'] for r in records('analysis/director-fulfillment-v15-maple-repair.jsonl')
                    if r.get('stage') == 'writer_repair')
    row = next(r for r in records('analysis/director-facet-v8-inputs.jsonl') if r['sequence'] == 45)
    user = prefix(row).rpartition('## 本轮用户输入\n')[2].strip()
    assert user
    config = tomllib.loads(Path('prompts.toml').read_text())
    question = next(a['question'] for a in config['corrector']['audits'] if a['name'] == 'director_fulfillment')
    legacy = old['selected_packet']
    packet = {k: legacy[k] for k in ('decision_id', 'lane', 'selected_direction', 'goal', 'action', 'locked_facts')}
    packet['definition'] = legacy['catalog'][0]
    packet['observation_catalog'] = legacy['catalog']
    valid = copy.deepcopy(packet)
    valid['goal'] = '枫依据自己对恐龙乐园具体体验的实际兴趣，决定是否参与。'
    valid['action'] = '枫可对机械恐龙、园区布景或特色食物表达真实的好奇、喜欢或不喜欢，再据此表态；不以维持高雅形象或避免落单替代个人兴趣。'
    cases = [
        ('original_plan_original_text', packet, old['value'], 'historical_pair'),
        ('valid_plan_original_text', valid, old['value'], 'synthetic_plan_historical_negative_text'),
        ('valid_plan_repaired_text', valid, repaired, 'synthetic_plan_historical_positive_text'),
    ]
    if args.case:
        cases = [case for case in cases if case[0] == args.case]
    schema = copy.deepcopy(AUDIT)
    schema['properties']['performed_directions'] = {'type': 'array', 'items': {'type': 'string'}}
    schema['required'].append('performed_directions')
    folder = Path('analysis') / ('maple-optional-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    print('ARTIFACTS', folder, flush=True)

    def run(case):
        name, selected, draft, source = case
        text = '## 本轮用户输入\n' + user + '\n## Provisional 人物方向选择包\n' + json.dumps(selected, ensure_ascii=False)
        text += '\n## Writer 候选\n' + json.dumps(draft, ensure_ascii=False) + '\n## 本次唯一审查问题\n' + question
        (folder / (name + '-input.json')).write_text(json.dumps({'source': source, 'input': text, 'schema': schema}, ensure_ascii=False, indent=2))
        with CodexProbe() as client:
            result = client.call('你是独立的 Director 目的落实审查员。仅执行本次专项问题，按指定 JSON schema 返回。', text, schema)
        (folder / (name + '-result.json')).write_text(json.dumps(result, ensure_ascii=False, indent=2))
        print(name, json.dumps(result, ensure_ascii=False), flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, cases))


if __name__ == '__main__':
    main()

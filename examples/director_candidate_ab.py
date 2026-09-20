"""40 paid Flash calls: fixed-focus candidate quality A/B, no Writer/DB writes."""
import concurrent.futures
import argparse
import getpass
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import tomllib

from director_facet_v9_probe import gemini_client
from director_corrector_probe import prefix, obj

ADD = '''非零候选必须提出一个实际体现目录目的的行动，不能仅因动作外形相似就归入该方向。区分人物主动玩耍、探索的目的，与进食、清理、取物等行为的附带动作。先尝试更换实现方式；只有当前确实无法成立时才判0。低频、不典型或尚未开展对应活动，本身不是降为0的理由。'''
STR = {'type': 'string'}
SCHEMA = obj({'status': {'type': 'string', 'enum': ['ready', 'no_opportunity']},
              'focus_character': STR, 'focus_reason': STR,
              'locked_facts': {'type': 'array', 'items': STR},
              'directions': {'type': 'array', 'items': obj({'id': STR, 'rating': {'type': 'integer', 'minimum': 0, 'maximum': 5}, 'goal': STR, 'action': STR, 'reason': STR})}})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--coconut-task', action='store_true')
    args = parser.parse_args()
    config = tomllib.loads(Path('prompts.toml').read_text())
    shared = Path(config['shared_instructions_file']).read_text()
    baseline = Path(config['director']['facet_instructions_file']).read_text()
    catalog = json.loads(Path('prompts/director-facet-catalog.json').read_text())
    cases = {}
    with tempfile.TemporaryDirectory(prefix='nekos-candidate-ab-') as tmp:
        backup = str(Path(tmp) / 'snapshot.sqlite3')
        with sqlite3.connect('file:.nekos/nekos.sqlite3?mode=ro', uri=True) as source:
            with sqlite3.connect(backup) as target:
                source.backup(target)
        for label, turn, focus in [
            ('egg', '01a0b84a-b417-7f30-8b55-9ceac3b9d64b', '巧克力'),
            ('tunnel', '01a0b831-f397-7b80-9f74-4c5dcc6eebd4', '巧克力'),
            ('coconut', '01a0b83e-250d-7cf2-9802-25e52e7bd764' if args.coconut_task else '01a0b839-b894-7972-b3fa-ef9120fc51d0', '椰子')]:
            row = json.loads(subprocess.check_output(['target/debug/examples/fixed_facet_export', backup, turn], text=True))
            cases[label] = {'input': row['director_input'], 'focus': focus, 'source_turn': turn}
    row = next(json.loads(s) for s in Path('analysis/director-facet-v8-inputs.jsonl').read_text().splitlines() if json.loads(s)['sequence'] == 45)
    cases['maple'] = {'input': prefix(row), 'focus': '枫', 'source_turn': row['source_turn']}
    if args.coconut_task:
        cases = {'coconut_task': cases['coconut']}
    for case in cases.values():
        case['catalog'] = [d for d in catalog if d['character'] == case['focus']]
        case['input'] += '\n## 本测试固定焦点\n' + case['focus'] + '\n## 该人物完整方向目录\n' + json.dumps(case['catalog'], ensure_ascii=False)
    systems = {'old': shared + '\n\n' + baseline,
               'new': shared + '\n\n' + baseline + '\n\n' + ADD}
    for k in systems:
        systems[k] += '\n本测试只评估给定焦点人物，不另选人物；其它规则保持不变。'
    folder = Path('analysis') / ('director-candidate-ab-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    (folder / 'inputs.json').write_text(json.dumps({'cases': cases, 'systems': systems, 'schema': SCHEMA}, ensure_ascii=False, indent=2))
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    call = gemini_client(key, 'medium', 'gemini-3.8-flash')
    print('ARTIFACTS', folder, flush=True)

    def run(job):
        label, group, repeat = job
        case = cases[label]
        try:
            result = call(systems[group], case['input'], SCHEMA)
            value = result['value']
            ids = [d['id'] for d in value['directions']]
            expected = {d['id'] for d in case['catalog']}
            errors = []
            if value['status'] == 'ready':
                if value['focus_character'] != case['focus'] or set(ids) != expected or len(ids) != len(expected): errors.append('coverage')
                for d in value['directions']:
                    if bool(d['goal'].strip()) != bool(d['rating']) or bool(d['action'].strip()) != bool(d['rating']): errors.append('availability:' + d['id'])
            result['validation_errors'] = errors
        except Exception as error:
            result = {'error_type': type(error).__name__, 'http_status': getattr(error, 'code', None)}
        (folder / f'{label}-{group}-{repeat}.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
        print(label, group, repeat, 'ms', result.get('duration_ms'), 'errors', result.get('validation_errors', result.get('error_type')), flush=True)

    jobs = [(label, group, repeat) for repeat in range(1, 6) for label in cases for group in ('old', 'new')]
    with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
        list(pool.map(run, jobs))


if __name__ == '__main__':
    main()

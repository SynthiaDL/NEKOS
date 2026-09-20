"""Fixed turn63 focus/draw, old/new Director rules, 3x each; max12 paid Flash calls.
No gameplay writes, live corrector calls, retries or resampling the selected direction.
"""
import concurrent.futures
import copy
import getpass
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import tomllib

from director_facet_v9_probe import gemini_client
from director_corrector_probe import DRAFT

ADD = """当现场已有具体人物交锋时，先辨认谁刚向谁作出了什么具体言行，候选应描述焦点人物如何以该侧面回应这次交锋，而不是另找一个可以展示该侧面的活动。共同任务、共同话题或物件变化本身不等于人物交锋。
随机侧面影响怎样回应，不自动获得重排整场互动的权力。候选可以转移话题、邀请或改变分组，但其具体行动与用意应受对方刚才的选择或反应塑造，不要仅给通用个人愿望添一句因果解释。检查：换掉对方刚才的具体言行，这个候选是否仍可原封不动使用？若是，尝试更贴合本次交锋的实现；这只是诊断线索，不是机械否决标准。
仍以目录目的为准，不把普通反驳贴上别的侧面标签，也不为承接而捏造动机。评分与硬性不可用边界保持不变；一个方向暂时不适合接管往返，不等于该人物没有此欲望。未采用仍可以不落实。没有待回应的人物交锋时，照常允许主动形成普通愿望。"""


def normalize(value):
    if isinstance(value, dict):
        value.pop('$schema', None)
        if 'oneOf' in value:
            value['anyOf'] = value.pop('oneOf')
        for child in value.values():
            normalize(child)
    elif isinstance(value, list):
        for child in value:
            normalize(child)


def main():
    with tempfile.TemporaryDirectory(prefix='nekos-response-anchor-') as tmp:
        path = str(Path(tmp) / 'snapshot.sqlite3')
        with sqlite3.connect('file:.nekos/nekos.sqlite3?mode=ro', uri=True) as source:
            turn = source.execute('SELECT id FROM turns WHERE session_id=? AND turn_sequence=63',
                ('01a0b82e-6bf6-7d10-a7f3-2152e1ef82a2',)).fetchone()[0]
            with sqlite3.connect(path) as target:
                source.backup(target)
        row = json.loads(subprocess.check_output(['target/debug/examples/fixed_facet_export', path, turn], text=True))
    config = tomllib.loads(Path('prompts.toml').read_text())
    system = Path(config['shared_instructions_file']).read_text() + '\n\n' + Path(config['director']['facet_instructions_file']).read_text()
    fixed = '\n本测试固定焦点人物为红豆；评估其完整方向目录，不另选焦点。'
    systems = {'old': system + fixed, 'new': system + '\n\n' + ADD + fixed}
    catalog = [d for d in json.loads(Path('prompts/director-facet-catalog.json').read_text()) if d['character'] == '红豆']
    text = row['director_input'] + '\n## 本测试固定人物完整目录\n' + json.dumps(catalog, ensure_ascii=False)
    schema = row['facet_schema']
    normalize(schema)
    folder = Path('analysis') / ('facet-response-anchor-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    (folder / 'inputs.json').write_text(json.dumps({'source': row, 'systems': systems, 'director_input': text, 'schema': schema}, ensure_ascii=False, indent=2))
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    call = gemini_client(key, 'medium', 'gemini-3.8-flash')
    print('ARTIFACTS', folder, flush=True)

    def run(job):
        group, repeat = job
        stem = f'{group}-{repeat}'
        def save(suffix, result):
            (folder / f'{stem}-{suffix}.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
        try:
            plan = call(systems[group], text, schema)
            save('director', plan)
            value = plan['value']
            assert value['focus_character'] == '红豆' and value['status'] == 'ready'
            assert sorted(d['id'] for d in value['directions']) == sorted(d['id'] for d in catalog)
            selected = next(d for d in value['directions'] if d['id'] == '红豆.private_closeness')
            print(stem, 'DIRECTOR', plan['duration_ms'], json.dumps(selected, ensure_ascii=False), flush=True)
            if selected['rating'] == 0:
                save('skipped', {'reason': 'fixed selection unavailable; no reroll'})
                return
            assert selected['goal'].strip() and selected['action'].strip()
            packet = copy.deepcopy(row['packet'])
            packet.pop('observation_catalog', None)
            packet.update(goal=selected['goal'], action=selected['action'], locked_facts=value['locked_facts'])
            prefix, marker, _ = row['writer_input'].partition('## 人物方向选择包\n')
            assert marker
            writer_input = prefix + marker + '已通过审查；只检查实现，不重新评价或取消选择。\n'
            writer_input += json.dumps(packet, ensure_ascii=False, separators=(',', ':'))
            writer_input += '\n自然实现选中目的，不替嘉祥决定；允许混合动机，未选中方向不要求补齐。'
            save('writer-input', {'system': row['writer_system'], 'input': writer_input})
            result = call(row['writer_system'], writer_input, DRAFT)
            save('writer', result)
            print(stem, 'WRITER', result['duration_ms'], result['value']['narrative'], flush=True)
        except Exception as error:
            result = {'error_type': type(error).__name__, 'http_status': getattr(error, 'code', None)}
            save('error', result)
            print(stem, result, flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(run, [(group, repeat) for repeat in range(1, 4) for group in ('old', 'new')]))


if __name__ == '__main__':
    main()

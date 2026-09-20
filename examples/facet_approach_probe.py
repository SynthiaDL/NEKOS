"""Turn63 fixed motivation: 2 plans, <=6 writers. Paid, no retry or DB writes."""
import concurrent.futures
import copy
import getpass
import json
from pathlib import Path
import time
import tomllib

from director_facet_v9_probe import gemini_client
from director_corrector_probe import DRAFT, obj, STR

RULES = """你是人物演出候选 Director。只看历史和当前输入，不看本轮正文。
本测试固定焦点红豆、方向红豆.private_closeness，目的为争取嘉祥私人陪伴；不重选方向、不替玩家决定。
识别眼前的人物交锋，为同一个目的提供至多3个当前成立、确实不同的关系处理方式。没有机会可返回空数组。
区别应在怎样处理对方刚才的言行、自己的需求及双方关系，而不是替换物件、位置、动作部位或台词措辞。不为凑齐数量硬造反应，不把不同动机冒充不同演法。
每项给出goal、approach（处理关系的方式）和action（一种简短具体实现建议，不写完整对白）。保留红豆的人格与当前态度连续性；新方式不等于更激烈、更坦率或更戏剧化。可保留典型演法，其他候选须同样自然。不得补造历史、替嘉祥行动或同意。
locked_facts仅记录必要的既有事实。只输出schema要求字段。"""
SCHEMA = obj({"locked_facts": {"type": "array", "items": STR},
              "candidates": {"type": "array", "maxItems": 3, "items": obj({
                  "goal": STR, "approach": STR, "action": STR})}})


def main(label='facet-approach', writer_extra=''):
    source = json.loads(Path('analysis/facet-response-anchor-1789847564865699385/inputs.json').read_text())
    row = source['source']
    config = tomllib.loads(Path('prompts.toml').read_text())
    shared = Path(config['shared_instructions_file']).read_text()
    catalog = [d for d in json.loads(Path('prompts/director-facet-catalog.json').read_text())
               if d['id'] == '红豆.private_closeness']
    director_input = row['director_input'] + '\n## 本次固定方向\n' + json.dumps(catalog, ensure_ascii=False)
    writer_system = row['writer_system']
    folder = Path('analysis') / (label + '-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'director_system': shared + '\n\n' + RULES, 'director_input': director_input,
                    'schema': SCHEMA, 'writer_system': writer_system, 'source': row, 'writer_extra': writer_extra,
                    'limits': {'director_calls': 2, 'writer_calls': 6, 'retries': 0}})
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    call = gemini_client(key, 'medium', 'gemini-3.8-flash')
    print('ARTIFACTS', folder, flush=True)
    def run(repeat):
        stem = str(repeat)
        try:
            result = call(shared + '\n\n' + RULES, director_input, SCHEMA)
            save(stem + '-director', result)
            candidates = result['value']['candidates']
            assert len(candidates) <= 3
            print(stem, 'PLAN', json.dumps(candidates, ensure_ascii=False), flush=True)
            for index, candidate in enumerate(candidates):
                assert all(candidate[k].strip() for k in ('goal', 'approach', 'action'))
                packet = copy.deepcopy(row['packet'])
                packet.pop('observation_catalog', None)
                packet.update(candidate)
                packet['locked_facts'] = result['value']['locked_facts']
                prefix, marker, _ = row['writer_input'].partition('## 人物方向选择包\n')
                assert marker
                writer_input = prefix + marker + json.dumps(packet, ensure_ascii=False)
                writer_input += '\n自然实现选中目的及approach所定义的关系处理方式，action可改写。不替嘉祥决定，允许混合动机；不要求逐字照演，也不强制新增事件。若采用此行动，不把已选关系处理方式换成另一套方式。'
                writer_input += writer_extra
                save(f'{stem}-{index}-writer-input', {'input': writer_input})
                draft = call(writer_system, writer_input, DRAFT)
                save(f'{stem}-{index}-writer', draft)
                print(stem, index, 'WRITER', draft['value']['narrative'], flush=True)
        except Exception as error:
            safe = {'error_type': type(error).__name__, 'http_status': getattr(error, 'code', None)}
            save(stem + '-error', safe)
            print(stem, safe, flush=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(run, [1, 2]))


if __name__ == '__main__':
    main()

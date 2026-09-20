"""Ten paid Writer calls, direction-only packets, no audits or gameplay writes."""
import concurrent.futures
import copy
import getpass
import json
from pathlib import Path
import time

from director_facet_v9_probe import gemini_client
from director_corrector_probe import DRAFT


def main():
    cases = {}
    for name, path in {
        'egg': 'analysis/fixed-egg-1789800945205755256/input.json',
        'tunnel': 'analysis/tunnel-old-writer-1789801945614823312/input.json',
    }.items():
        row = json.loads(Path(path).read_text())
        packet = copy.deepcopy(row['packet'])
        for key in ('action', 'goal', 'observation_catalog'):
            packet.pop(key, None)
        prefix, marker, _ = row['writer_input'].partition('## 人物方向选择包\n')
        assert marker
        text = prefix + marker + '已通过审查；只检查实现，不重新评价或取消选择。\n'
        text += json.dumps(packet, ensure_ascii=False, sort_keys=True, separators=(',', ':'))
        text += '\n自然实现选中目的，不替嘉祥决定；允许混合动机，未选中方向不要求补齐。'
        cases[name] = {'source_turn': row['source_turn'], 'packet': packet,
                       'system': row['writer_system'], 'input': text}
        assert 'action' not in packet and 'goal' not in packet
    folder = Path('analysis') / ('direction-only-writer-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    (folder / 'inputs.json').write_text(json.dumps(cases, ensure_ascii=False, indent=2))
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    call = gemini_client(key, 'medium', 'gemini-3.8-flash')
    print('ARTIFACTS', folder, flush=True)

    def sample(job):
        name, index = job
        case = cases[name]
        try:
            result = call(case['system'], case['input'], DRAFT)
        except Exception as error:
            result = {'error_type': type(error).__name__, 'http_status': getattr(error, 'code', None)}
        (folder / f'{name}-{index}.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
        print(name, index, json.dumps(result, ensure_ascii=False), flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(sample, [(name, index) for index in range(1, 6) for name in cases]))


if __name__ == '__main__':
    main()

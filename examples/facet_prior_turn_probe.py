"""Same observe-then-audit contract with the exact preceding turn added."""
import argparse
import json
from pathlib import Path
import time

from facet_codex_adapter import CodexProbe


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = json.loads(Path('analysis/facet-observe-then-audit-1789864884579749977/inputs.json').read_text())
    exported = json.loads(Path('analysis/facet-response-anchor-1789847564865699385/inputs.json').read_text())
    history = exported['source']['director_input'].split('## 当前时间\n', 1)[0]
    previous = '### 时间：' + history.split('### 时间：')[-1]
    payloads = {}
    for name, text in prior['payloads'].items():
        marker = '## 本轮用户输入\n'
        assert marker in text
        payloads[name] = text.replace(marker, '## 紧邻上一拍原文\n' + previous + '\n' + marker, 1)
    folder = Path('analysis') / ('facet-prior-turn-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'system': prior['system'], 'schema': prior['schema'], 'payloads': payloads,
                    'previous_turn': previous, 'run': args.run,
                    'limits': {'codex': 3, 'gemini': 0, 'retries': 0},
                    'single_change': 'Adds exact immediately preceding committed turn to each input.'})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        print('DRY RUN: no external calls')
        return
    for name, text in payloads.items():
        with CodexProbe() as client:
            result = client.call(prior['system'], text, prior['schema'])
        save(name, result)
        print(name, json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()

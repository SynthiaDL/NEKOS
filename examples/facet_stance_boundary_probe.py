"""Three fixed Codex-only cases; local preparation unless explicitly --run."""
import argparse
import json
from pathlib import Path
import time
from facet_codex_adapter import CodexProbe
from facet_stance_audit_probe import AUDIT

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = Path('analysis/facet-stance-audit-v2-1789863046591424136')
    data = json.loads((prior / 'inputs.json').read_text())
    first = json.loads(Path('analysis/facet-stance-audit-1789862721517307346/inputs.json').read_text())
    system = first['current_system'] + '\n' + Path('prompts/director-stance-audit-experiment.md').read_text()
    cases = {
        'original-failure': data['cases']['original-a'],
        'repaired-demanding-answer': json.loads((prior / 'repair.json').read_text())['value'],
        'authored-positive': data['cases']['positive-authored'],
    }
    folder = Path('analysis') / ('facet-stance-boundary-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    payloads = {name: data['prefix'] + '\n## Writer正文\n' + json.dumps(draft, ensure_ascii=False)
                for name, draft in cases.items()}
    save('inputs', {'system': system, 'payloads': payloads, 'schema': AUDIT, 'run': args.run,
                   'limits': {'codex': 3, 'gemini': 0, 'retries': 0},
                   'expectations_not_sent': {'original-failure': 'revision, no Director rejection',
                                            'repaired-demanding-answer': 'pass',
                                            'authored-positive': 'pass'}})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        print('DRY RUN: 3 local payloads prepared; no external calls.')
        return
    with CodexProbe() as client:
        for name, text in payloads.items():
            result = client.call(system, text, AUDIT)
            save(name, result)
            print(name, json.dumps(result, ensure_ascii=False), flush=True)

if __name__ == '__main__':
    main()

"""Same prior-turn cases, compact audit schema and internal extraction; 3 Codex calls."""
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
    prior = json.loads(Path('analysis/facet-prior-turn-1789865115501815030/inputs.json').read_text())
    base = json.loads(Path('analysis/facet-stance-audit-1789862721517307346/inputs.json').read_text())
    rule = Path('prompts/director-stance-audit-contextual-experiment.md').read_text()
    system = base['current_system'] + '\n' + rule
    folder = Path('analysis') / ('facet-contextual-compact-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'system': system, 'schema': AUDIT, 'payloads': prior['payloads'],
                    'run': args.run, 'limits': {'codex': 3, 'gemini': 0, 'retries': 0},
                    'single_call': True, 'output_contract': 'production AuditResult fields only'})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        return
    for name, text in prior['payloads'].items():
        with CodexProbe() as client:
            result = client.call(system, text, AUDIT)
        save(name, result)
        print(name, json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()

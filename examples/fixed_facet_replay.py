"""One paid Flash rewrite + two isolated Codex fulfillment checks; no gameplay writes."""
import concurrent.futures
import argparse
import getpass
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import urllib.error

from director_facet_v9_probe import gemini_client
from director_corrector_probe import AUDIT, DRAFT
from facet_codex_adapter import CodexProbe


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--prompt-key', action='store_true')
    parser.add_argument('--turn', default='01a0b84a-b417-7f30-8b55-9ceac3b9d64b')
    args = parser.parse_args()
    key = getpass.getpass('Temporary Gemini key (not saved): ') if args.prompt_key else os.environ.get('GEMINI_API_KEY')
    if not key:
        for line in Path('.env').read_text().splitlines():
            if line.startswith('GEMINI_API_KEY='):
                key = line.split('=', 1)[1].strip().strip('\"\'')
    if not key:
        raise RuntimeError('GEMINI_API_KEY unavailable')
    folder = Path('analysis') / ('fixed-facet-' + args.turn[:8] + '-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    with tempfile.TemporaryDirectory(prefix='nekos-fixed-egg-') as tmp:
        backup = str(Path(tmp) / 'snapshot.sqlite3')
        with sqlite3.connect('file:.nekos/nekos.sqlite3?mode=ro', uri=True) as source:
            with sqlite3.connect(backup) as target:
                source.backup(target)
        raw = subprocess.check_output(['target/debug/examples/fixed_facet_export', backup,
            args.turn], text=True)
    row = json.loads(raw)
    (folder / 'input.json').write_text(json.dumps(row, ensure_ascii=False, indent=2))
    schema = json.loads(json.dumps(AUDIT))
    schema['properties']['performed_directions'] = {'type': 'array', 'items': {'type': 'string'}}
    schema['required'].append('performed_directions')

    def audit(draft):
        text = row['audit_prefix'] + '\n## Writer 候选\n' + json.dumps(draft, ensure_ascii=False)
        text += '\n## 本次唯一审查问题\n' + row['audit_question']
        with CodexProbe() as client:
            return client.call('你是独立的 Director 目的落实审查员。仅执行本次专项问题，按指定 JSON schema 返回。', text, schema)

    def save(name, result):
        (folder / (name + '.json')).write_text(json.dumps(result, ensure_ascii=False, indent=2))
        print(name, json.dumps(result, ensure_ascii=False), flush=True)

    print('ARTIFACTS', folder, flush=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        old = pool.submit(audit, row['original_draft'])
        flash = gemini_client(key, 'medium', 'gemini-3.8-flash')
        try:
            new = flash(row['writer_system'], row['writer_input'], DRAFT)
        except urllib.error.HTTPError as error:
            # Preserve an already-paid independent audit even if Writer authentication fails.
            save('original_audit', old.result())
            save('writer_error', {'http_status': error.code, 'message': 'Gemini request failed'})
            return
        save('writer', new)
        fresh = pool.submit(audit, new['value'])
        save('original_audit', old.result())
        save('replay_audit', fresh.result())


if __name__ == '__main__':
    main()

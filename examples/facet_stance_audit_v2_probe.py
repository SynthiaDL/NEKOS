"""<=7 Codex checks, <=1 Flash repair. Defaults to local dry-run, no calls."""
import argparse
import concurrent.futures
import getpass
import json
from pathlib import Path
import time
import tomllib
from facet_codex_adapter import CodexProbe
from director_facet_v9_probe import gemini_client
from director_corrector_probe import obj, STR, DRAFT
from facet_stance_audit_probe import AUDIT

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = Path('analysis/facet-stance-audit-1789862721517307346')
    inputs = json.loads((prior / 'inputs.json').read_text())
    cfg = tomllib.loads(Path('prompts.toml').read_text())
    system = inputs['current_system'] + '\n' + Path('prompts/director-stance-audit-experiment.md').read_text()
    prefix, marker, raw = inputs['audit_input'].partition('\n## Writer正文\n')
    assert marker
    old = json.loads(raw)
    partial = json.loads((prior / 'repair.json').read_text())['value']
    positive = {'elapsed_minutes': 1, 'narrative': '红豆：*耳根仍有些红，却没有接旁边两人的话，转过身迎上嘉祥的视线*喂，嘉祥。等这里的事办完，下午陪我去附近商业街逛逛怎么样？……就我们两个。本姑娘就是想跟你单独待一会儿，别让我把话说两遍啦。*勾着他衣角的手指松了些，停下来等他的答复*'}
    absent = {'elapsed_minutes': 1, 'narrative': '[红豆转头看向展厅过道，暂时没有再说话。]'}
    cases = {'original-a': old, 'original-b': old, 'partial': partial,
             'positive-authored': positive, 'not-adopted-authored': absent}
    folder = Path('analysis') / ('facet-stance-audit-v2-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    def context(draft):
        return prefix + '\n## Writer正文\n' + json.dumps(draft, ensure_ascii=False)
    save('inputs', {'system': system, 'prefix': prefix, 'cases': cases, 'schema': AUDIT,
                    'controls': 'agent-authored', 'run': args.run,
                    'limits': {'codex': 7, 'gemini': 1, 'retries': 0}})
    print('ARTIFACTS', folder, flush=True)
    if not args.run:
        print('DRY RUN: no external calls')
        return
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    flash = gemini_client(key, 'medium', 'gemini-3.8-flash')
    def audit(item):
        name, draft = item
        with CodexProbe() as client:
            result = client.call(system, context(draft), AUDIT)
        save(name, result)
        print(name, json.dumps(result, ensure_ascii=False), flush=True)
        return name, result
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        results = dict(pool.map(audit, cases.items()))
    review = results['original-a']['value']
    if not review['requires_revision'] or review['director_rejections']:
        print('SKIP: original-a did not request Writer repair', flush=True)
        return
    text = inputs['writer_input'] + '\n## 待修正文\n' + json.dumps(old, ensure_ascii=False)
    text += '\n## 专项审查意见\n' + json.dumps(review, ensure_ascii=False)
    text += '\n按审查意见局部返修，保留未涉问题的事实、人物功能与自然口吻；不新增嘉祥行动，不删除已采用的邀请逃避修复，不重选Director。返回完整正文。'
    save('repair-input', {'system': inputs['writer_system'], 'input': text})
    repair = flash(inputs['writer_system'], text, DRAFT)
    save('repair', repair)
    print('REPAIR', json.dumps(repair, ensure_ascii=False), flush=True)
    audit(('recheck', repair['value']))
    schema = obj({'passed': {'type': 'boolean'}, 'review': STR,
        'performed_directions': {'type': 'array', 'items': STR}, 'elapsed_minutes': {'type': 'integer'}})
    vtext = prefix + '\n## 原修复说明\n' + json.dumps(review, ensure_ascii=False)
    vtext += '\n## 最初 Writer 候选与本轮返修前稿\n' + json.dumps(old, ensure_ascii=False)
    vtext += '\n## 修订稿\n' + json.dumps(repair['value'], ensure_ascii=False)
    save('verification-input', {'system': cfg['corrector']['verification'], 'input': vtext, 'schema': schema})
    with CodexProbe() as client:
        final = client.call(cfg['corrector']['verification'], vtext, schema)
    save('verification', final)
    print('VERIFICATION', json.dumps(final, ensure_ascii=False), flush=True)

if __name__ == '__main__':
    main()

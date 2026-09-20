"""Five independent Writer samples, fixed saved input, one short audit per sample."""
import concurrent.futures
import argparse
import getpass
import json
from pathlib import Path
import time

from director_facet_v9_probe import gemini_client
from director_corrector_probe import AUDIT, DRAFT
from facet_codex_adapter import CodexProbe


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--old-writer', action='store_true')
    args = parser.parse_args()
    row = json.loads(Path('analysis/fixed-facet-01a0b831-1789801662373284463/input.json').read_text())
    if args.old_writer:
        before_status = '已通过计划审查；选择保留，但本轮允许不采用，不因此重抽。'
        before_rule = '选中方向是本轮可尝试的机会，不是必演任务。action 只是可替换的建议，不是已发生事实；允许改变具体表达或不采用，保留正常回应，不必解释放弃。若采用，保留目录目的，允许混合动机；不要为了证明方向而强化、夸张或直白说明。未采用不等于目的替换，不替嘉祥决定，未选中方向不要求补齐。'
        assert row['writer_input'].count(before_status) == 1
        assert row['writer_input'].count(before_rule) == 1
        row['writer_input'] = row['writer_input'].replace(before_status, '已通过审查；只检查实现，不重新评价或取消选择。').replace(before_rule, '自然实现选中目的，不替嘉祥决定；允许混合动机，未选中方向不要求补齐。')
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    flash = gemini_client(key, 'medium', 'gemini-3.8-flash')
    schema = json.loads(json.dumps(AUDIT))
    schema['properties']['performed_directions'] = {'type': 'array', 'items': {'type': 'string'}}
    schema['required'].append('performed_directions')
    folder = Path('analysis') / (('tunnel-old-writer-' if args.old_writer else 'tunnel-repeat-') + str(time.time_ns()))
    folder.mkdir(parents=True)
    (folder / 'input.json').write_text(json.dumps(row, ensure_ascii=False, indent=2))
    print('ARTIFACTS', folder, flush=True)

    def sample(index):
        writer = flash(row['writer_system'], row['writer_input'], DRAFT)
        (folder / f'{index}-writer.json').write_text(json.dumps(writer, ensure_ascii=False, indent=2))
        print('WRITER', index, json.dumps(writer, ensure_ascii=False), flush=True)
        text = row['audit_prefix'] + '\n## Writer 候选\n' + json.dumps(writer['value'], ensure_ascii=False)
        text += '\n## 本次唯一审查问题\n' + row['audit_question']
        with CodexProbe() as client:
            result = client.call('你是独立的 Director 目的落实审查员。仅执行本次专项问题，按指定 JSON schema 返回。', text, schema)
        (folder / f'{index}-audit.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
        print('AUDIT', index, json.dumps(result, ensure_ascii=False), flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(sample, range(1, 6)))


if __name__ == '__main__':
    main()

"""Two paid 3-draft Writer calls, then two Codex post-selection reviews."""
import concurrent.futures
import getpass
import json
from pathlib import Path
import time

from director_corrector_probe import obj, STR
from director_facet_v9_probe import gemini_client
from facet_codex_adapter import CodexProbe

DRAFT = obj({'id': STR, 'elapsed_minutes': {'type': 'integer', 'minimum': 0}, 'narrative': STR})
SCHEMA = obj({'candidates': {'type': 'array', 'minItems': 3, 'maxItems': 3, 'items': DRAFT}})
ASSESSMENT = obj({'id': STR, 'valid_continuation': {'type': 'boolean'},
                  'relationship_treatment': STR, 'actual_targets': {'type': 'array', 'items': STR},
                  'character_fit': {'type': 'string', 'enum': ['strong', 'acceptable', 'weak']},
                  'template_risk': {'type': 'string', 'enum': ['low', 'medium', 'high']},
                  'reason': STR})
SELECT = obj({'assessments': {'type': 'array', 'items': ASSESSMENT},
              'ranking': {'type': 'array', 'items': STR}, 'selected_id': STR, 'selection_reason': STR})

WRITER_ADD = '''\n## 多候选实验
为同一用户输入生成3个彼此独立、都可以直接提交的完整正文候选。每个候选从相同已成立事实继续，不互相引用。
候选的实质差异应在眼前人物如何处理这次具体交锋、自己的愿望和他人关系，而不是只换措辞、动作部位、物件或场景位置。不要让三份都采用同一种“羞恼训斥后用工作借口提出要求”的结构。差异必须仍符合人物和态度连续性，不为多样而强迫坦率、温柔、冲突升级、私人邀约或新增事件。
当前没有预选人物方向；可以继续调侃往返、接受或回避亲近、提出自身愿望、改变局部分组，也可以用其他自然的一拍。每份只写一个清楚的局部变化，在稳定交接点结束。不创建嘉祥的新言行，不写候选说明。'''

SELECTOR = '''你是后置候选选择器，只比较已经写成的完整正文，不要求Writer执行额外计划，也不改写候选。逐项说明实际发生的关系处理、对象、人物贴合度和模板风险。valid_continuation只检查它能否承接上一拍并停在合理交接点；事实硬错误可判无效，普通风格偏好不能。
排序时优先：自然承接具体交锋；人物欲望与处理关系方式可辨认；相比最近几轮不是仅复演同一典型模板；正文完整且不替嘉祥决定。多样性只能在实际文本中认定，不能因候选自称不同而加分。不要为了稀有而选择牵强、越界或明显更差的正文。若候选都相似，仍选最自然者并如实说明。selected_id必须来自候选。'''


def main():
    source = json.loads(Path('analysis/facet-response-anchor-1789847564865699385/inputs.json').read_text())['source']
    prefix, marker, _ = source['writer_input'].partition('## 人物方向选择包\n')
    assert marker
    writer_input = prefix.rstrip() + WRITER_ADD
    # Selector receives the exact last four committed turns plus current input, not the full long history.
    recent_parts = prefix.split('### 时间：')
    recent = ''.join('### 时间：' + p for p in recent_parts[-4:])
    folder = Path('analysis') / ('multidraft-postselect-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder / (name + '.json')).write_text(json.dumps(value, ensure_ascii=False, indent=2))
    save('inputs', {'writer_system': source['writer_system'], 'writer_input': writer_input,
                    'writer_schema': SCHEMA, 'selector_system': SELECTOR,
                    'selector_context': recent, 'selector_schema': SELECT,
                    'limits': {'gemini': 2, 'codex': 2, 'retries': 0}})
    key = getpass.getpass('Temporary Gemini key (not saved): ')
    flash = gemini_client(key, 'medium', 'gemini-3.8-flash')
    print('ARTIFACTS', folder, flush=True)
    def run(index):
        drafts = flash(source['writer_system'], writer_input, SCHEMA)
        save(f'{index}-writer', drafts)
        values = drafts['value']['candidates']
        assert len({v['id'] for v in values}) == 3
        selector_input = '## 最近对话与当前输入\n' + recent
        selector_input += '\n## 已写成的候选正文\n' + json.dumps(values, ensure_ascii=False)
        with CodexProbe() as client:
            selected = client.call(SELECTOR, selector_input, SELECT)
        save(f'{index}-selector', selected)
        print(index, 'WRITER', json.dumps(drafts, ensure_ascii=False), flush=True)
        print(index, 'SELECTOR', json.dumps(selected, ensure_ascii=False), flush=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(run, (1, 2)))


if __name__ == '__main__':
    main()

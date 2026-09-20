"""Same three cases, explicit evidence rows in output; <=3 Codex calls."""
import argparse
import copy
import json
from pathlib import Path
import time
from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR
from facet_stance_audit_probe import AUDIT

ADD = '''\n本实验必须把逐项核对写入输出，不只在内部检查：先在stance_checks逐项列出选择包明确规定的实质态度或关系处理要求，保留限定对象、否定与条件，不用一个笼统目的概括多项要求。每项写requirement（实际要求）、plan_evidence（计划中支持该要求的原文短句）、text_evidence（正文中对应的支持或反向言行）、verdict=fulfilled/replaced/unclear/not_adopted。没有明确态度要求时stance_checks=[]，不得自行补出。未采用关系行动仍不要求补演。检查所有明确要求后再生成requires_revision与review；计划成立、已采用且至少一项被实质替换时必须要求Writer局部返修，不能用另一项已满足抵消。unclear不自动要求返修；不要为填表增加新要求或逐字匹配。'''

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    previous = json.loads(Path('analysis/facet-generic-stance-1789863953940827726/inputs.json').read_text())
    check = obj({'requirement': STR, 'plan_evidence': STR, 'text_evidence': STR,
                 'verdict': {'type': 'string', 'enum': ['fulfilled','replaced','unclear','not_adopted']}})
    schema = copy.deepcopy(AUDIT)
    # Put evidence before the overall decision in the requested output contract.
    schema['properties'] = {'stance_checks': {'type': 'array', 'items': check}, **schema['properties']}
    schema['required'] = ['stance_checks', *schema['required']]
    system = previous['system'] + ADD
    folder = Path('analysis') / ('facet-explicit-checks-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name, value):
        (folder/(name+'.json')).write_text(json.dumps(value,ensure_ascii=False,indent=2))
    save('inputs', {'system':system,'schema':schema,'payloads':previous['payloads'],
                   'run':args.run,'limits':{'codex':3,'gemini':0,'retries':0}})
    print('ARTIFACTS',folder,flush=True)
    if not args.run:
        return
    for name,text in previous['payloads'].items():
        with CodexProbe() as client:
            result = client.call(system,text,schema)
        save(name,result)
        print(name,json.dumps(result,ensure_ascii=False),flush=True)

if __name__ == '__main__':
    main()

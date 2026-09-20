"""Three fixed short audits, split supporting/counter evidence; no Gemini."""
import argparse
import copy
import json
from pathlib import Path
import time
from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR
from facet_stance_audit_probe import AUDIT

RULE = '''\n本实验在stance_checks显式输出逐项证据。先从计划中提取全部明确的演出态度与关系处理要求，保留否定、对象及条件；一般目标、物理动作细节和玩家权限不单独算态度要求。没有此类明确要求时返回空数组，不补造。
每项分别填写requirement、plan_evidence、supporting_evidence、counter_evidence、verdict。两个正文证据字段均为原文短句数组。必须对同一项完整扫描全部正文的对白与动作，分别查找支持和反向证据；不能找到支持句就停止。数组可为空，不得为填字段捏造矛盾。
判定前核对两组证据能否同时成立。概括性的旁白、动作标签或人物自述不能自动抵消同回合具体相反的言语与行为。若先后变化、对象不同或条件不同使它们兼容，应据此解释；否则存在实质反向行为时不能仅凭概括性支持判为fulfilled。不要机械认定对白总比动作优先，要依据具体行为的关系含义。
verdict可为fulfilled/replaced/unclear/not_adopted。所有明确要求核对完再汇总；计划成立、正文已采用且至少一项被实质替换时requires_revision=true、director_rejections=[]，review一次列出全部必要局部修复。不改变原有未采用可通过、混合动机可成立、强硬催答复不等于要求服从的边界。'''

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    prior = json.loads(Path('analysis/facet-generic-stance-1789863953940827726/inputs.json').read_text())
    arr = {'type':'array','items':STR}
    check = obj({'requirement':STR,'plan_evidence':STR,'supporting_evidence':arr,
                 'counter_evidence':arr,'verdict':{'type':'string','enum':['fulfilled','replaced','unclear','not_adopted']}})
    schema = copy.deepcopy(AUDIT)
    schema['properties'] = {'stance_checks':{'type':'array','items':check},**schema['properties']}
    schema['required'] = ['stance_checks',*schema['required']]
    system = prior['system'] + RULE
    folder = Path('analysis') / ('facet-counterevidence-' + str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name,value):
        (folder/(name+'.json')).write_text(json.dumps(value,ensure_ascii=False,indent=2))
    save('inputs',{'system':system,'schema':schema,'payloads':prior['payloads'],'run':args.run,
                   'limits':{'codex':3,'gemini':0,'retries':0}})
    print('ARTIFACTS',folder,flush=True)
    if not args.run:
        return
    for name,text in prior['payloads'].items():
        with CodexProbe() as client:
            result = client.call(system,text,schema)
        save(name,result)
        print(name,json.dumps(result,ensure_ascii=False),flush=True)

if __name__ == '__main__':
    main()

"""Single-call observation then stance checking, three fixed cases."""
import argparse
import copy
import json
from pathlib import Path
import time
from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR
from facet_stance_audit_probe import AUDIT

RULE = '''\n本实验在同一次输出中分两步完成，先观察正文实际交流，再对照计划。不要从计划期待倒推正文行为。
第一步actual_interactions：按正文先后顺序提取当前人物对各对象作出的关键言语和动作，包括短感叹、斥责、话题与对象切换。每项给出id、actor、targets、quote、kind、meaning；对象不明确时标明不确定，不补造人物。quote必须来自正文，meaning只说明实际交流功能，不写是否符合Director。抽取既要覆盖直接对白，也要记录有意义的动作；概括性动作描述不能代替具体言行，二者冲突时都保留。此步骤不按选中方向过滤掉旁人的互动。
第二步stance_checks：从选择包提取全部明确的态度与关系处理要求，逐项保留否定、限定对象和条件。一般目标、玩家权限和物理动作细节不是额外演出态度；无明确态度要求时返回空数组。每项写requirement、plan_evidence、supporting_interaction_ids、counter_interaction_ids、verdict及简短reason。逐项检索第一步全部观察项，不能只找支持证据；检查对象和先后变化，概括不能盖过相反的具体交流。verdict为fulfilled/replaced/unclear/not_adopted。
最后汇总requires_revision与review。计划成立、正文已采用且至少一项被实质替换时要求局部返修，director_rejections=[]，一次报告全部实质替换。证据不足不当作违规，未采用不补演，不逐字执行action；允许正常混合动机、强硬和催要答复，不能把催答复等同强迫同意。'''

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--run',action='store_true')
    args=parser.parse_args()
    prior=json.loads(Path('analysis/facet-generic-stance-1789863953940827726/inputs.json').read_text())
    arr={'type':'array','items':STR}
    observation=obj({'id':STR,'actor':STR,'targets':arr,'quote':STR,
                     'kind':{'type':'string','enum':['speech','action']},'meaning':STR})
    check=obj({'requirement':STR,'plan_evidence':STR,'supporting_interaction_ids':arr,
               'counter_interaction_ids':arr,'verdict':{'type':'string','enum':['fulfilled','replaced','unclear','not_adopted']},'reason':STR})
    schema=copy.deepcopy(AUDIT)
    schema['properties']={'actual_interactions':{'type':'array','items':observation},
                          'stance_checks':{'type':'array','items':check},**schema['properties']}
    schema['required']=['actual_interactions','stance_checks',*schema['required']]
    system=prior['system']+RULE
    folder=Path('analysis')/('facet-observe-then-audit-'+str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name,value):
        (folder/(name+'.json')).write_text(json.dumps(value,ensure_ascii=False,indent=2))
    save('inputs',{'system':system,'payloads':prior['payloads'],'schema':schema,'run':args.run,
                   'limits':{'codex':3,'gemini':0,'retries':0}})
    print('ARTIFACTS',folder,flush=True)
    if not args.run:return
    for name,text in prior['payloads'].items():
        with CodexProbe() as client:
            result=client.call(system,text,schema)
        save(name,result)
        ids={v['id'] for v in result['value']['actual_interactions']}
        assert len(ids)==len(result['value']['actual_interactions'])
        for row in result['value']['stance_checks']:
            assert set(row['supporting_interaction_ids']+row['counter_interaction_ids'])<=ids
        print(name,json.dumps(result,ensure_ascii=False),flush=True)

if __name__=='__main__':main()

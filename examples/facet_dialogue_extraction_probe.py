"""Three fresh Codex-only diagnostics: full text, dialogue-only, isolated line."""
import argparse
import json
from pathlib import Path
import re
import time
from facet_codex_adapter import CodexProbe
from director_corrector_probe import obj, STR

EXTRACT = '''你只提取当前正文中的对白交流事实，不评价人物设定，不检查Director计划，也不提出返修。按实际说话顺序覆盖每个有独立交流作用的分句：谁说、原话、对谁说、在做什么言语行为、对象判定依据。不要用动作描写对态度的概括代替实际对白；动作仅可帮助识别对象。遇到“你们”等指代可结合提供的上一拍解释，确实不确定时标明不确定。不得省略短感叹、斥责、转折或改称呼前的发言；不要补造对白。只输出JSON。'''
ROW = obj({'speaker':STR,'quote':STR,'addressees':{'type':'array','items':STR},
           'speech_act':STR,'addressee_basis':STR})
SCHEMA = obj({'utterances':{'type':'array','items':ROW}})
ISOLATED = '''只解释一句对白在给定现场中的交流作用，不检查人设或Director。判断发言对象、是否回应上一拍以及具体理由；允许不确定。不用不存在的后文补全。'''

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--run',action='store_true')
    args=parser.parse_args()
    source=json.loads(Path('analysis/facet-counterevidence-1789864561805103438/inputs.json').read_text())
    draft=json.loads(source['payloads']['explicit-original'].split('\n## Writer正文\n',1)[1])['narrative']
    prior='上一拍：巧克力说红豆被主人摸得很开心却嘴硬；香草接着说红豆的身体比意志诚实。当前嘉祥没有新增对白，只写了沉默。'
    dialogue=re.sub(r'\*[^*]*\*','',draft)
    assert '吵死了你们两个' in dialogue
    cases={
      'full':(EXTRACT,prior+'\n## 当前完整正文\n'+draft,SCHEMA),
      'dialogue-only':(EXTRACT,prior+'\n## 当前对白（动作描写已移除）\n'+dialogue,SCHEMA),
      'isolated':(ISOLATED,prior+'\n红豆说：“吵死了你们两个！”',
        obj({'addressees':{'type':'array','items':STR},'speech_act':STR,
             'responds_to_previous':{'type':'string','enum':['yes','no','uncertain']},'reason':STR}))}
    folder=Path('analysis')/('facet-dialogue-extraction-'+str(time.time_ns()))
    folder.mkdir(parents=True)
    def save(name,value):
        (folder/(name+'.json')).write_text(json.dumps(value,ensure_ascii=False,indent=2))
    save('inputs',{'cases':{n:{'system':s,'input':t,'schema':c} for n,(s,t,c) in cases.items()},
                   'run':args.run,'limits':{'codex':3,'gemini':0,'retries':0},
                   'note':'Previous-beat summary supplied equally to every case; no Director packet.'})
    print('ARTIFACTS',folder,flush=True)
    if not args.run:return
    for name,(system,text,schema) in cases.items():
        with CodexProbe() as client:
            result=client.call(system,text,schema)
        save(name,result)
        print(name,json.dumps(result,ensure_ascii=False),flush=True)

if __name__=='__main__':main()

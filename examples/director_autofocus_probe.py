"""Four paid Flash autofocus calls. No fixed focus, Writer draft, retries or DB writes."""
import getpass
import json
from pathlib import Path

import director_facet_v9_probe as base
from director_corrector_probe import prefix

EXTRA = {
    '红豆': [
        ('own_preference', '按自己的偏好主动选择、享受', '普通欲望不要求已有安排', False),
        ('play_exchange', '主动玩笑、竞争或交换条件', '有可互动对象，不补造挑衅或既往纠纷', False),
        ('private_closeness', '以直接邀请或现实理由争取私人陪伴', '有当前接触机会，不替嘉祥同意', False),
        ('with_coconut', '与椰子较劲或实际保护她', '可感知椰子的行动或明确需要，不隔空参与', False),
        ('stop_risk', '直接制止现实问题', '眼前已出现违规、现实后果或安全风险', True),
        ('defensive_shyness', '突然亲密或依赖被揭穿后的短暂害羞', '实际触碰或依赖被揭穿，不无故发火', True),
    ],
    '时雨': [
        ('romantic_framing', '主动把普通共处理解为兄妹约会', '普通共处机会即可，不宣告已确立恋爱关系', False),
        ('seek_closeness', '直接争取哥哥的陪伴和亲近', '当前可交流，不替哥哥答应', False),
        ('family_play', '作为家人参与猫娘的玩笑和活动', '有实际互动机会，不自动转成管理或争宠', False),
        ('coordinate', '为真正的共同目标协调资源', '已有多人协调或资源准备需要', True),
        ('care', '认真照料不安、疲惫或受伤的家人', '对方已显露真实需要', True),
        ('reciprocation_surprise', '幻想似乎得到哥哥回应时惊喜确认', '哥哥实际认领浪漫解释、排他陪伴或恋人式回应', True),
    ],
    '草莓': [
        ('craft', '认真交流自己的料理、店铺和计划', '有实际交流机会，不能仅因他人提名而远程加入', False),
        ('feedback', '收集反馈并追问尚不理解的评价', '反馈已传达，不凭空知道他人评价', True),
        ('self_decision', '亲自考虑称呼、家庭位置或未来选择', '相关事项实际涉及她，不替她建立新承诺', False),
        ('public_attention', '大量关注或过度宣传下拘谨', '她已实际感知大量关注、镜头或过度宣传', True),
    ],
}


def catalog():
    result = []
    for char, entries in base.v8.PERSONAL.items():
        for key, name, condition in entries + base.v8.COMMON:
            id_ = char + '.' + key
            result.append(dict(id=id_, character=char, direction=name, basis_condition=condition,
                requires_trigger=id_ in base.TRIGGERED,
                semantic_boundary=base.BOUNDARIES.get(id_, base.BOUNDARIES.get(key, '依目录实际目的，不用相邻动机替代'))))
    for char, entries in EXTRA.items():
        for key, name, condition, triggered in entries:
            result.append(dict(id=char + '.' + key, character=char, direction=name,
                basis_condition=condition, requires_trigger=triggered, semantic_boundary='依目录实际目的，不用相邻动机替代'))
        if char == '红豆':
            for key, name, condition in base.v8.COMMON:
                result.append(dict(id=char + '.' + key, character=char, direction=name,
                    basis_condition=condition, requires_trigger=False,
                    semantic_boundary=base.BOUNDARIES.get(key, '依目录实际目的')))
    return result


SCHEMA = base.v8.obj({
    'status': {'type': 'string', 'enum': ['ready', 'no_opportunity']},
    'focus_character': base.STR, 'focus_reason': base.STR,
    'directions': {'type': 'array', 'items': base.v8.obj({
        'id': base.STR, 'rating': {'type': 'integer', 'minimum': 0, 'maximum': 5},
        'goal': base.STR, 'action': base.STR, 'reason': base.STR})},
    'selected_direction': base.STR, 'selection_reason': base.STR,
})


def build_input(row):
    return prefix(row) + '\n\n## 全人物方向目录\n' + json.dumps(catalog(), ensure_ascii=False)


def validate(value):
    errors = []
    if value['status'] == 'no_opportunity':
        if value['focus_character'] or value['selected_direction'] or value['directions'] or value['selection_reason']:
            errors.append('nonempty_no_opportunity')
        if not value['focus_reason'].strip():
            errors.append('missing_no_opportunity_reason')
        return errors
    expected = {d['id'] for d in catalog() if d['character'] == value['focus_character']}
    ids = [d['id'] for d in value['directions']]
    if not expected or set(ids) != expected or len(ids) != len(set(ids)):
        errors.append('focus_catalog_coverage')
    if not any(d['id'] == value['selected_direction'] and d['rating'] > 0 for d in value['directions']):
        errors.append('invalid_selection')
    for d in value['directions']:
        if (d['rating'] > 0) != bool(d['goal'].strip()) or (d['rating'] > 0) != bool(d['action'].strip()):
            errors.append(d['id'] + ':availability')
    return errors


def main():
    rows = [json.loads(line) for line in Path('analysis/director-facet-v8-inputs.jsonl').read_text().splitlines()]
    assert len(rows) == 4
    system = Path('prompts/nekopara-shared-guide-post-vol4-gpt-lite.md').read_text() + '\n\n' + Path('prompts/director-autofocus-probe.md').read_text()
    key = getpass.getpass('Temporary Gemini key (not logged): ')
    call = base.gemini_client(key, 'medium', 'gemini-3.8-flash')
    with open('analysis/director-autofocus-flash.jsonl', 'x') as out:
        for row in rows:
            print(f"{row['sequence']}: Flash autonomous focus and direction", flush=True)
            result = call(system, build_input(row), SCHEMA)
            record = {'sequence': row['sequence'], 'source_turn': row['source_turn'],
                'selection_mode': 'model_choice_not_random', 'fixed_focus': False,
                'writer_draft_visible': False, 'effort': 'medium', **result,
                'validation_issues': validate(result['value'])}
            out.write(json.dumps(record, ensure_ascii=False) + '\n')
            out.flush()
            print(json.dumps(record, ensure_ascii=False), flush=True)


if __name__ == '__main__':
    main()

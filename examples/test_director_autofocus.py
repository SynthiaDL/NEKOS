import unittest
import director_autofocus_probe as p


class AutofocusChecks(unittest.TestCase):
    def test_no_fixed_focus_or_draft_leak(self):
        text = p.build_input({'sequence': 42, 'focus': 'SECRET_FOCUS',
            'input': 'HISTORY\n\n## 本轮用户输入\nCURRENT\n\n## Writer 候选\nSECRET_DRAFT'})
        self.assertIn('CURRENT', text)
        self.assertNotIn('SECRET', text)
        self.assertNotIn('焦点人物：', text)

    def test_catalog_covers_roster_and_species(self):
        items = p.catalog()
        self.assertEqual({d['character'] for d in items}, {'巧克力', '香草', '红豆', '椰子', '枫', '桂', '时雨', '草莓'})
        self.assertEqual(len(items), len({d['id'] for d in items}))
        self.assertFalse(any(d['id'].startswith('时雨.cat_') for d in items))

    def test_empty_and_invalid_selection(self):
        value = {'status': 'no_opportunity', 'focus_character': '', 'focus_reason': '不在场',
                 'directions': [], 'selected_direction': '', 'selection_reason': ''}
        self.assertEqual(p.validate(value), [])
        value.update(status='ready', focus_character='嘉祥', selected_direction='嘉祥.test')
        self.assertIn('focus_catalog_coverage', p.validate(value))
        self.assertIn('invalid_selection', p.validate(value))


if __name__ == '__main__':
    unittest.main()

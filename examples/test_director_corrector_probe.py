import json
import re
from pathlib import Path
import unittest
from unittest.mock import patch, MagicMock
import director_corrector_probe as p


class InputChecks(unittest.TestCase):
    def test_probe_literal_prompt_paths_exist_after_archive(self):
        sources = [*Path('examples').glob('director*.py'), *Path('examples').glob('director*.rs')]
        for source in sources:
            for path in re.findall(r'[\"\x27](prompts/[^\"\x27{}]+\.(?:md|json))[\"\x27]', source.read_text()):
                with self.subTest(source=source, path=path):
                    self.assertTrue(Path(path).is_file())
        for version in ('v9', 'v10', 'v11'):
            for stage in ('evaluate', 'compose'):
                self.assertTrue(Path(f'prompts/archive/director/director-facet-{stage}-{version}.md').is_file())

    def local_case(self):
        return {"row": {"input": "HISTORY_SECRET\n\n## 本轮用户输入\nUSER_LOCAL\n\n## Writer 候选\nOLD_DRAFT_SECRET"},
                "draft": {"narrative": "CURRENT_DRAFT"},
                "packet": {"decision_id": "decision-1", "lane": "social",
                           "selected_direction": "枫.own_preference", "goal": "兴趣", "action": "选择",
                           "catalog": [{"id": "枫.own_preference", "definition": "自己的喜好"}],
                           "locked_facts": ["LOCAL_CONDITION"]}}

    def test_fulfillment_input_is_local_and_includes_contract(self):
        text = p.audit_input(self.local_case(), p.fulfillment_audit(), 5)
        for value in ("USER_LOCAL", "CURRENT_DRAFT", "LOCAL_CONDITION", "自己的喜好", "decision-1"):
            self.assertIn(value, text)
        for value in ("HISTORY_SECRET", "OLD_DRAFT_SECRET", p.AUTHORITY):
            self.assertNotIn(value, text)

    def test_fulfillment_fails_closed_without_current_user_boundary(self):
        case = self.local_case()
        case["row"]["input"] = "history\n\n## Writer 候选\nold"
        with self.assertRaises(ValueError):
            p.audit_input(case, p.fulfillment_audit(), 5)

    def test_fulfillment_call_uses_short_system_and_preserves_routing(self):
        for outcome, rejections in (
            ("pass", []), ("revise", []),
            ("revise", [{"lane": "social", "decision_id": "decision-1", "reason": "目的错配"}]),
        ):
            with self.subTest(outcome=outcome, rejections=rejections):
                client = MagicMock()
                client.call.return_value = {"value": {"outcome": outcome, "content": "result",
                    "elapsed_minutes": None, "director_rejections": rejections}, "duration_ms": 1}
                with patch.object(p, "CodexProbe") as probe:
                    probe.return_value.__enter__.return_value = client
                    result = p.audit_call(self.local_case(), p.fulfillment_audit(), "FULL_GUIDE_SECRET", 5)
                self.assertEqual(result["validation_issues"], [])
                self.assertEqual(result["value"]["director_rejections"], rejections)
                self.assertNotIn("FULL_GUIDE_SECRET", client.call.call_args.args[0])
                self.assertFalse(result["full_context"])

    def test_real_windows_exclude_old_candidate_and_keep_five_turns(self):
        for row in map(json.loads, Path("analysis/director-facet-v8-inputs.jsonl").read_text().splitlines()):
            short = p.audit_context(row, False)
            self.assertEqual(short.split("## 最近已提交对话记录\n", 1)[1].count("### 时间："), 5)
            self.assertNotIn("<draft>", short)
            self.assertIn("## 本轮用户输入", short)
            self.assertEqual(p.audit_context(row, True), p.prefix(row))
            self.assertNotIn("  social edge=", p.writer_prefix(row))
            self.assertIn("## 本轮用户输入", p.writer_prefix(row))

    def test_only_selected_direction_in_packet(self):
        row = {"sequence": 42}
        value = {"directions": [{"id": "椰子.seek_closeness", "rating": 3, "goal": "陪伴", "action": "请求陪伴"},
                                {"id": "椰子.cat_food", "rating": 3, "goal": "SECRET_UNSELECTED", "action": "eat"}],
                 "required_support_ids": [], "locked_facts": []}
        packet = p.selected_packet(row, value)
        self.assertNotIn("SECRET_UNSELECTED", json.dumps(packet))
        self.assertEqual(packet["status"], "provisional")
        self.assertEqual(len(packet["catalog"]), 1)


if __name__ == "__main__":
    unittest.main()

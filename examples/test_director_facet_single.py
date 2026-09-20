import unittest
import json
from pathlib import Path
import director_facet_single_probe as p


class SingleCallChecks(unittest.TestCase):
    def test_default_removes_draft_and_focus_leaks(self):
        row = {"sequence": 42, "focus": "LEAKED_SCOPE_AND_OUTCOMES",
               "input": 'history\n\n## 本轮用户输入\n\nenter kitchen\n\n## Writer 候选\n<draft>SECRET_DRAFT</draft>'}
        text = p.build_input(row)
        self.assertIn("enter kitchen", text)
        self.assertIn("焦点人物：椰子", text)
        self.assertNotIn("SECRET_DRAFT", text)
        self.assertNotIn("LEAKED_SCOPE", text)
        self.assertNotIn("## Writer 候选", text)

    def test_old_mode_requires_explicit_opt_in(self):
        row = {"sequence": 42, "focus": "old scope", "input": "old draft"}
        self.assertIn("old draft", p.build_input(row, without_draft=False))
        with self.assertRaises(ValueError):
            p.build_input(row)

    def test_actual_four_inputs_keep_exact_history_and_current_user(self):
        rows = [json.loads(line) for line in Path("analysis/director-facet-v8-inputs.jsonl").read_text().splitlines()]
        for row in rows:
            text = p.build_input(row)
            prefix = row["input"].split("\n\n## Writer 候选\n", 1)[0].rstrip()
            self.assertTrue(text.startswith(prefix))
            self.assertNotIn("<draft>", text)
            self.assertNotIn(row["focus"], text)

    def test_schema_is_action_only_no_prose_or_quotes(self):
        item = p.SCHEMA["properties"]["directions"]["items"]
        self.assertIn("action", item["required"])
        self.assertNotIn("evidence", item["properties"])
        self.assertNotIn("sample", p.SCHEMA["properties"])
        self.assertNotIn("action", p.base.FIRST_NO_QUOTES["properties"]["directions"]["items"]["properties"])

    def test_action_tracks_availability(self):
        value = {"status": "ready", "reason": "", "required_support_ids": [], "locked_facts": [],
            "directions": [{"id": "x", "rating": 1, "goal": "want", "reason": "", "action": ""}]}
        errors, _ = p.validate(value, [{"id": "x", "requires_trigger": False}], {}, "x")
        self.assertIn("x:action_availability", errors)
        value["directions"][0]["action"] = "asks to join"
        self.assertEqual(p.validate(value, [{"id": "x", "requires_trigger": False}], {}, "x"), ([], []))


if __name__ == "__main__":
    unittest.main()

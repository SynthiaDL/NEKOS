import json
from pathlib import Path
import unittest
import director_facet_async_probe as p


class AsyncChecks(unittest.TestCase):
    def test_excludes_next_input_draft_and_old_focus(self):
        row = {"sequence": 42, "focus": "LEAKED_FOCUS",
               "input": "past\n\n## 本轮用户输入\n\nNEXT_USER_SECRET\n\n## Writer 候选\nDRAFT_SECRET"}
        text = p.build_input(row)
        for forbidden in ["NEXT_USER_SECRET", "DRAFT_SECRET", "LEAKED_FOCUS", "## 本轮用户输入"]:
            self.assertNotIn(forbidden, text)
        self.assertTrue(text.startswith("past"))

    def test_actual_inputs_cut_at_last_committed_boundary(self):
        for row in map(json.loads, Path("analysis/director-facet-v8-inputs.jsonl").read_text().splitlines()):
            text = p.build_input(row)
            prefix = row["input"].split("\n\n## 本轮用户输入\n\n", 1)[0].rstrip()
            self.assertTrue(text.startswith(prefix))
            self.assertNotIn("<draft>", text)
            self.assertNotIn(row["focus"], text)

    def test_condition_schema_is_isolated(self):
        self.assertIn("when", p.SCHEMA["properties"]["directions"]["items"]["required"])
        self.assertNotIn("when", p.single.SCHEMA["properties"]["directions"]["items"]["properties"])


if __name__ == "__main__":
    unittest.main()

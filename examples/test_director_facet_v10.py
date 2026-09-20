"""Offline checks of the simplified contract; no API calls."""
import unittest
import director_facet_v10_probe as p


class Contracts(unittest.TestCase):
    def test_no_quote_schema_does_not_mutate_v10(self):
        self.assertIn("evidence", p.FIRST["properties"]["directions"]["items"]["properties"])
        self.assertNotIn("evidence", p.FIRST_NO_QUOTES["properties"]["directions"]["items"]["properties"])
        self.assertIn("grounding", p.SECOND["required"])
        self.assertNotIn("grounding", p.SECOND_NO_QUOTES["required"])

    def test_no_quote_validation_retains_support_and_primary_checks(self):
        for d in self.value["directions"]:
            del d["evidence"]
        self.assertEqual(p.validate_first(self.value, self.catalog, self.sources, "main", no_quotes=True), ([], []))
        second = {"status": "compose", "reason": "", "primary_id": "wrong", "support_ids": ["other"], "sample": "text"}
        errors = p.validate_second(second, self.value, "main", self.sources, no_quotes=True)
        self.assertIn("changed_primary", errors)
        self.assertIn("unavailable_support", errors)

    def setUp(self):
        self.catalog = [{"id": "main", "requires_trigger": False}, {"id": "other", "requires_trigger": True}]
        self.sources = {"history": "known", "draft": "", "current_input": "", "scope": ""}
        self.value = {"status": "ready", "reason": "", "locked_facts": [], "required_support_ids": [],
            "directions": [{"id": "main", "rating": 1, "goal": "curiosity", "evidence": [], "reason": ""},
                           {"id": "other", "rating": 0, "goal": "", "evidence": [], "reason": "absent"}]}

    def test_low_rating_is_eligible(self):
        self.assertEqual(p.validate_first(self.value, self.catalog, self.sources, "main"), ([], []))
        self.assertNotIn("primary_eligible", p.FIRST["properties"]["directions"]["items"]["properties"])

    def test_blocked_has_representable_exit(self):
        self.value.update(status="blocked", reason="scene conflict", directions=[])
        self.assertEqual(p.validate_first(self.value, self.catalog, self.sources, "main"), ([], []))

    def test_unselected_errors_are_recorded_not_global(self):
        self.value["directions"][1]["evidence"] = [{"source": "history", "quote": "invented"}]
        errors, warnings = p.validate_first(self.value, self.catalog, self.sources, "main")
        self.assertFalse(errors)
        self.assertEqual(warnings, ["other:unmatched_quote"])

    def test_required_trigger_still_blocks(self):
        self.value["directions"][1].update(rating=1, goal="care")
        self.value["required_support_ids"] = ["other"]
        errors, _ = p.validate_first(self.value, self.catalog, self.sources, "main")
        self.assertIn("other:missing_trigger_evidence", errors)

    def test_packet_excludes_unselected_evaluations(self):
        packet = p.selection_packet(self.value, self.catalog, "main")
        self.assertEqual([d["id"] for d in packet["catalog"]], ["main"])
        self.assertNotIn("directions", packet)


if __name__ == "__main__":
    unittest.main()

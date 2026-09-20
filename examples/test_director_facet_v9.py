"""Offline regression checks; never invokes either model backend."""
import copy
import io
import json
import unittest
from unittest import mock

import director_facet_probe as v8
import director_facet_v9_probe as v9


class FacetChecks(unittest.TestCase):
    def test_pro_model_route_and_metadata_without_network(self):
        raw = {"candidates": [{"finishReason": "STOP", "content": {"parts": [{"text": "{}"}]}}],
               "usageMetadata": {}, "modelVersion": "gemini-3.1-pro-preview"}
        with mock.patch.object(v9.urllib.request, "urlopen", return_value=io.BytesIO(json.dumps(raw).encode())) as opened:
            result = v9.gemini_client("test-key", "high", "gemini-3.1-pro-preview")("system", "input", v8.obj({}))
        request = opened.call_args.args[0]
        self.assertTrue(request.full_url.endswith("/models/gemini-3.1-pro-preview:generateContent"))
        self.assertEqual(json.loads(request.data)["generationConfig"]["thinkingConfig"]["thinkingLevel"], "high")
        self.assertEqual(result["model"], "gemini-3.1-pro-preview")
        self.assertEqual(result["response_model_version"], "gemini-3.1-pro-preview")

    def test_unknown_model_not_silently_substituted(self):
        with self.assertRaises(ValueError):
            v9.gemini_client("test-key", "high", "unknown-model")

    def test_explicit_thinking_levels(self):
        for level in ["low", "medium", "high"]:
            self.assertEqual(v9.thinking_config(level), {"includeThoughts": False, "thinkingLevel": level})
        with self.assertRaises(ValueError):
            v9.thinking_config("minimal")

    def setUp(self):
        self.sources = {"history": "买到了熟食用的鱼。", "current_input": "进入厨房。", "draft": "她低下头。", "scope": "只重选当前人物回应。"}
        self.catalog = [{"id": "x", "requires_trigger": True}]
        self.direction = {"id": "x", "available": False, "trigger_status": "unmet", "rating": 0,
            "primary_eligible": False, "original_present": True, "sampling_group": "x", "goal": "", "evidence": []}
        self.first = {"directions": [self.direction], "required_support_ids": [], "locked_facts": []}

    def test_valid_unavailable(self):
        self.assertEqual(v9.validate_first(self.first, self.catalog, self.sources), [])

    def test_availability_is_not_probability(self):
        self.direction["rating"] = 1
        self.assertIn("x:availability_weight", v9.validate_first(self.first, self.catalog, self.sources))

    def test_trigger_cannot_be_evaded(self):
        self.direction.update(available=True, rating=2, primary_eligible=True, goal="得到回应")
        self.assertIn("x:missing_trigger", v9.validate_first(self.first, self.catalog, self.sources))

    def test_ordinary_desire_needs_no_special_trigger(self):
        self.catalog[0]["requires_trigger"] = False
        self.direction.update(available=True, rating=2, primary_eligible=True, goal="想靠近", trigger_status="not_required")
        self.assertEqual(v9.validate_first(self.first, self.catalog, self.sources), [])

    def test_changed_quote_rejected(self):
        e = {"source": "history", "quote": "没买到鱼。"}
        self.assertTrue(v9.quote_issues(e, self.sources, "x"))

    def test_wrong_source_rejected(self):
        e = {"source": "current_input", "quote": "她低下头。"}
        self.assertTrue(v9.quote_issues(e, self.sources, "x"))

    def test_fixed_scope_has_its_own_source(self):
        e = {"source": "scope", "quote": "只重选当前人物回应。"}
        self.assertEqual(v9.quote_issues(e, self.sources, "x"), [])
        e["source"] = "current_input"
        self.assertTrue(v9.quote_issues(e, self.sources, "x"))

    def test_correct_quote_is_not_semantic_proof(self):
        # Citation existence alone cannot tell whether an arbitrary claim is entailed.
        e = {"source": "history", "quote": "买到了熟食用的鱼。"}
        self.assertEqual(v9.quote_issues(e, self.sources, "x"), [])

    def test_duplicate_direction_rejected(self):
        self.first["directions"].append(copy.deepcopy(self.direction))
        self.assertIn("direction_coverage", v9.validate_first(self.first, self.catalog, self.sources))

    def test_unavailable_required_support_rejected(self):
        self.first["required_support_ids"] = ["x"]
        self.assertIn("unavailable_required_support", v9.validate_first(self.first, self.catalog, self.sources))

    def test_zero_and_support_only_excluded_from_draw(self):
        self.assertIsNone(v8.draw(self.first, 1)["selected_id"])
        self.direction.update(available=True, rating=5, primary_eligible=False)
        self.assertIsNone(v8.draw(self.first, 1)["selected_id"])

    def test_duplicate_group_does_not_multiply_weight(self):
        self.direction.update(available=True, rating=2, primary_eligible=True)
        self.first["directions"].append(dict(self.direction, id="y"))
        for seed in range(100):
            result = v8.draw(self.first, seed)
            self.assertEqual(result["total_weight"], 2)
            self.assertIn(result["selected_id"], ["x", "y"])

    def test_no_silent_primary_reselection(self):
        value = {"primary_id": "y", "status": "blocked", "support_ids": [], "grounding": []}
        self.assertIn("changed_primary", v9.validate_second(value, self.first, "x", self.sources))


if __name__ == "__main__":
    unittest.main()

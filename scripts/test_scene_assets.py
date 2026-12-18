"""Offline checks for scene asset packaging. Run with python scripts/test_scene_assets.py."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from adv_art import missing_briefs
from scene_assets import BUNDLE, scene_assets


class SceneAssetsTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.folder = self.root / BUNDLE
        self.folder.mkdir(parents=True)
        (self.root / "scenes").mkdir()
        self.guides = {
            "style": "style.md", "background": "camera.md", "review": "check.md",
            "places": "locations.json", "environments": "lighting.json",
        }
        self.manifest = {
            "art_direction": self.guides,
            "spaces": {"room": "window side"},
            "scenes": {"la-soleil-friday": "day", "la-soleil-sunday": "night"},
            "backgrounds": [
                {"id": "day", "place": "room", "reference": None, "title": "Room", "condition": "day"},
                {"id": "night", "place": "room", "reference": "day", "title": "Room", "condition": "night"},
            ],
        }
        for scene in self.manifest["scenes"]:
            (self.root / "scenes" / f"{scene}.toml").touch()
        for image in ("day.png", "night.png"):
            (self.folder / image).write_bytes(b"\x89PNG\r\n\x1a\n")
        for name in ("style.md", "camera.md", "check.md", "unlisted.md"):
            (self.folder / name).write_text(name, encoding="utf-8")
        self.write_json("locations.json", {"room": "window"})
        self.write_json("lighting.json", {"day": "sunlight", "night": "lamp"})

    def write_json(self, name, data):
        (self.folder / name).write_text(json.dumps(data), encoding="utf-8")

    def collect(self):
        self.write_json("manifest.json", self.manifest)
        return scene_assets(self.root)

    def test_two_variants_share_one_location_and_only_listed_files_ship(self):
        names = ["manifest.json", "day.png", "night.png", *self.guides.values()]
        self.assertCountEqual(self.collect(), [(BUNDLE / name).as_posix() for name in names])

    def test_reserved_background_ids(self):
        for key in ("unlisted", "local-park"):
            self.manifest["backgrounds"][0]["id"] = key
            with self.assertRaisesRegex(ValueError, "Invalid background id"):
                self.collect()

    def test_missing_place_and_unrelated_environment(self):
        self.write_json("locations.json", {"day": "wrong key"})
        with self.assertRaisesRegex(ValueError, "keys differ.*locations.json"):
            self.collect()
        self.write_json("locations.json", {"room": "window"})
        self.write_json("lighting.json", {"day": "sunlight", "room": "lamp"})
        with self.assertRaisesRegex(ValueError, "keys differ.*lighting.json"):
            self.collect()

    def test_empty_description(self):
        self.write_json("lighting.json", {"day": "sunlight", "night": "  "})
        with self.assertRaisesRegex(ValueError, "Invalid description.*night"):
            self.collect()

    def test_missing_briefs_exclude_private_text_and_deduplicate_base_then_variant(self):
        self.collect()
        manifest = self.folder / "manifest.json"
        item = {"id": "night", "place": "Room", "space": "window side", "time": "night",
                "firstPage": "private-page", "body": "private-text"}
        self.assertEqual(missing_briefs(manifest, [item]), [])
        (self.folder / "night.png").unlink()
        jobs = missing_briefs(manifest, [item])
        self.assertEqual(jobs, [{"id": "night", "reference": "day", "style": "style.md",
                                 "background": "camera.md", "place": "window", "environment": "lamp"}])
        (self.folder / "day.png").unlink()
        jobs = missing_briefs(manifest, [item, item])
        self.assertEqual([j["id"] for j in jobs], ["day", "night"])
        self.assertEqual(jobs[0]["environment"], "sunlight")
        with self.assertRaisesRegex(ValueError, "catalog changed"):
            missing_briefs(manifest, [dict(item, space="outside")])
        with self.assertRaisesRegex(ValueError, "Unknown background"):
            missing_briefs(manifest, [dict(item, id="../foreign")])

    def test_missing_section(self):
        del self.guides["review"]
        with self.assertRaisesRegex(ValueError, "Invalid art direction sections"):
            self.collect()

    def test_space_descriptions_are_per_place_and_nonempty(self):
        self.manifest["spaces"]["room"] = "  "
        with self.assertRaisesRegex(ValueError, "spaces: room"):
            self.collect()
        self.manifest["spaces"] = {"day": "room", "night": "room"}
        with self.assertRaisesRegex(ValueError, "keys differ.*spaces"):
            self.collect()

    def test_invalid_guide_references(self):
        for name, reason in [("../other.md", "Invalid"), ("missing.md", "Missing"),
                             ("camera.md", "Repeated")]:
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, reason):
                self.guides["review"] = name
                self.collect()


if __name__ == "__main__":
    unittest.main()

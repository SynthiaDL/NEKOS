"""Offline checks for scene asset packaging. Run with python scripts/test_scene_assets.py."""
import json
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from adv_art import missing_briefs
from scene_assets import scene_assets, portrait_assets, package_content, PACK, BUNDLE, PORTRAITS
from zipfile import ZipFile


class SceneAssetsTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.folder = self.root / "content/nekopara/assets/backgrounds"
        self.folder.mkdir(parents=True)
        (self.root / "content/nekopara/scenes").mkdir()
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
            (self.root / "content/nekopara/scenes" / f"{scene}.toml").touch()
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
        characters = self.folder.parent / "characters"
        characters.mkdir()
        (characters / "day.png").write_bytes(b"unrelated")
        names = ["manifest.json", "day.png", "night.png", *self.guides.values()]
        bundle = self.folder.relative_to(self.root)
        self.assertCountEqual(self.collect(), [(bundle / name).as_posix() for name in names])

    def test_reserved_background_ids(self):
        for key in ("unlisted", "local-park"):
            self.manifest["backgrounds"][0]["id"] = key
            with self.assertRaisesRegex(ValueError, "Invalid background id"):
                self.collect()

    def test_view_belongs_to_the_camera_base_and_sites_do_not_shadow_local_ids(self):
        day, night = self.manifest["backgrounds"]
        day["view"] = "facing the window"
        self.collect()
        for view in ("", "another view", 1):
            night["view"] = view
            with self.assertRaisesRegex(ValueError, "Invalid camera view.*night"):
                self.collect()
        del night["view"]
        day["place"] = "local-room"
        with self.assertRaisesRegex(ValueError, "Invalid place.*day"):
            self.collect()

    def test_background_ids_match_runtime_and_preview(self):
        samples = Path(__file__).resolve().parents[1] / "tests/fixtures/adv-background-ids.json"
        for key, accepted in json.loads(samples.read_text(encoding="utf-8")):
            with self.subTest(key=key):
                self.manifest["backgrounds"][0]["id"] = key
                self.manifest["backgrounds"][1]["reference"] = key
                self.manifest["scenes"]["la-soleil-friday"] = key
                self.write_json("lighting.json", {key: "sunlight", "night": "lamp"})
                if accepted:
                    name = f"{key}.png"
                    (self.folder / name).write_bytes(b"\x89PNG\r\n\x1a\n")
                    self.assertIn((BUNDLE / name).as_posix(), self.collect())
                else:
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


class PortraitAssetsTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.directory = self.root / PORTRAITS
        self.directory.mkdir(parents=True)
        self.pack = {"portrait_directory": "assets/characters/v1",
                     "portraits": "assets/characters/v1/manifest.json"}
        self.header = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000004000000060806")
        (self.directory / "sample.png").write_bytes(self.header)
        (self.directory / "extra.png").write_bytes(self.header)

    def collect(self, *ids):
        doc = {"canvas": {"width": 4, "height": 6}, "actors": [{"id": key} for key in ids]}
        (self.directory / "manifest.json").write_text(json.dumps(doc), encoding="utf-8")
        return portrait_assets(self.root, self.pack)

    def test_only_manifest_members_of_the_approved_edition_ship(self):
        self.assertEqual(self.collect("sample"), [(PORTRAITS / f).as_posix()
                                                  for f in ("manifest.json", "sample.png")])
        for field in ("portrait_directory", "portraits"):
            old = self.pack[field]
            self.pack[field] = old.replace("/v1", "/v1-internal")
            with self.assertRaisesRegex(ValueError, "edition"):
                self.collect("sample")
            self.pack[field] = old

    def test_missing_duplicate_unsafe_and_wrong_canvas_fail(self):
        for ids, reason in [((), "Missing release"), (("missing",), "Missing or unsafe"),
                            (("../sample",), "Invalid portrait id"),
                            (("sample", "sample"), "Invalid portrait id")]:
            with self.assertRaisesRegex(ValueError, reason):
                self.collect(*ids)
        for raw in (b"", self.header[:-1] + b"\x02", self.header[:19] + b"\x08" + self.header[20:]):
            (self.directory / "sample.png").write_bytes(raw)
            with self.assertRaisesRegex(ValueError, "Invalid RGBA"):
                self.collect("sample")


class ReleaseContentTests(unittest.TestCase):
    def test_real_content_archive_includes_v1_and_excludes_private_art(self):
        root = Path(__file__).resolve().parents[1]
        with TemporaryDirectory() as folder:
            output = Path(folder) / "content.zip"
            package_content(root, output)
            with ZipFile(output) as archive:
                files = set(archive.namelist())
                self.assertIn("runtime.toml", files)
                images = tomllib.loads(archive.read("runtime.toml").decode("utf-8"))["adv"]["images"]
                self.assertIs(images["enabled"], True)
                self.assertIs(images["policy"]["predict"], True)
                self.assertIn((PACK / "pack.toml").as_posix(), files)
                self.assertFalse(any(
                    p.startswith((".nekos/", "NEKOPARA-Emote-Assets/"))
                    or "/.nekos/" in p
                    or "NEKOPARA-Emote-Assets/" in p
                    or p.endswith((".psb", ".psb.gz", "FreeMoteDriver.js"))
                    for p in files
                ))
                self.assertIn((PACK / "NOTICE.md").as_posix(), files)
                license_path = PACK / "LICENSE.md"
                self.assertEqual(archive.read(license_path.as_posix()), (root / license_path).read_bytes())
                self.assertIn(license_path.as_posix(), archive.read("PLAY.md").decode("utf-8"))
                self.assertIn((PACK / "cast/roster.json").as_posix(), files)
                portraits = {(PORTRAITS / f"{key}.png").as_posix() for key in (
                    "chocola", "vanilla", "azuki", "coconut", "maple", "cinnamon", "shigure", "fraise"
                )}
                self.assertEqual({p for p in files if "/assets/" in p},
                                 set(scene_assets(root)) | portraits | {(PORTRAITS / "manifest.json").as_posix()})
                for name in portraits:
                    self.assertEqual(archive.read(name), (root / name).read_bytes())
                self.assertFalse(any(p.startswith(("prompts/", "bin/", "worklog/", "raw_transcripts/"))
                                     or "/authoring/" in p or "/eval/" in p for p in files))
                self.assertTrue(all(Path(f).parent in (BUNDLE, PORTRAITS) for f in files if f.endswith(".png")))


if __name__ == "__main__":
    unittest.main()

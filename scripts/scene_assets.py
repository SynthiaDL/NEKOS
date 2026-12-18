"""Read a background catalog and collect release assets."""
import json
from pathlib import Path
import re
import shutil
import sys


BUNDLE = Path("assets/la-soleil")
ART_FILES = {"style": "md", "background": "md", "places": "json",
             "environments": "json", "review": "md"}


def check_descriptions(descriptions, expected, name):
    if not isinstance(descriptions, dict) or descriptions.keys() != expected:
        raise ValueError(f"Art direction keys differ from manifest: {name}")
    for key, value in descriptions.items():
        if not isinstance(value, str) or not value.strip():
            raise ValueError(f"Invalid description in {name}: {key}")


def read_art(directory, guides, entries):
    if not isinstance(guides, dict) or guides.keys() != ART_FILES.keys():
        raise ValueError("Invalid art direction sections")
    expected = {"places": {entry["place"] for entry in entries.values()},
                "environments": set(entries)}
    art = {}
    seen = {"manifest.json"}
    for section, extension in ART_FILES.items():
        name = guides[section]
        if not isinstance(name, str) or not re.fullmatch(rf"[a-z][a-z0-9-]*\.{extension}", name):
            raise ValueError(f"Invalid art direction filename: {section}")
        path = directory / name
        if name in seen:
            raise ValueError(f"Repeated art direction file: {name}")
        seen.add(name)
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Missing or unsafe art direction file: {name}")
        text = path.read_text(encoding="utf-8")
        if not text.strip():
            raise ValueError(f"Empty art direction file: {name}")
        art[section] = json.loads(text) if section in expected else text
        if section in expected:
            check_descriptions(art[section], expected[section], name)
    return art


def read_catalog(manifest):
    """Validate metadata independently of whether images have been painted."""
    if manifest.is_symlink() or not manifest.is_file():
        raise ValueError("Scene assets must be regular files in the bundle")
    doc = json.loads(manifest.read_text(encoding="utf-8"))
    entries = {}
    for entry in doc["backgrounds"]:
        key = entry["id"]
        if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9-]+", key)
                or key in entries or key == "unlisted" or key.startswith("local-")):
            raise ValueError(f"Invalid background id: {key}")
        if not isinstance(entry.get("place"), str) or not entry["place"].strip():
            raise ValueError(f"Missing place for background: {key}")
        entries[key] = entry
    for entry in entries.values():
        ref = entry["reference"]
        if ref is not None and (not isinstance(ref, str) or ref not in entries or entries[ref]["reference"] is not None
                                or entries[ref]["place"] != entry["place"]):
            raise ValueError(f"Invalid background reference: {ref}")
    check_descriptions(doc.get("spaces"), {entry["place"] for entry in entries.values()}, "spaces")
    return doc, entries, read_art(manifest.parent, doc.get("art_direction"), entries)


def has_background(image):
    if image.is_symlink() or (image.exists() and not image.is_file()):
        raise ValueError(f"Unsafe background: {image}")
    if not image.exists():
        return False
    with image.open("rb") as f:
        if f.read(8) != b"\x89PNG\r\n\x1a\n":
            raise ValueError(f"Invalid background: {image}")
    return True


def scene_assets(root):
    directory = root / BUNDLE
    if directory.resolve() != root.resolve() / BUNDLE:
        raise ValueError("Scene assets must be regular files in the bundle")
    manifest = directory / "manifest.json"
    doc, entries, _ = read_catalog(manifest)
    if set(doc["scenes"]) != {"la-soleil-friday", "la-soleil-sunday"}:
        raise ValueError("Missing La Soleil scene binding")
    for scene, opening in doc["scenes"].items():
        if not (root / "scenes" / f"{scene}.toml").is_file() or opening not in entries:
            raise ValueError(f"Missing scene or opening background: {scene}")
    files = [manifest]
    for key in entries:
        image = directory / f"{key}.png"
        if not has_background(image):
            raise ValueError(f"Missing background: {image}")
        files.append(image)
    files.extend(directory / name for name in doc["art_direction"].values())
    return [file.relative_to(root).as_posix() for file in files]


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    stage = Path(sys.argv[1])
    files = scene_assets(root)
    (stage / BUNDLE).mkdir(parents=True, exist_ok=True)
    for name in files:
        shutil.copyfile(root / name, stage / name)
    if scene_assets(stage) != files:
        raise ValueError("Packaged backgrounds differ from the release manifest")

"""Collect the background and portrait assets declared for the content release."""
import json
from pathlib import Path
import re
import argparse
import subprocess
import tempfile
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile


PACK = Path("content/nekopara")
BUNDLE = PACK / "assets/backgrounds"
PORTRAITS = PACK / "assets/characters/v1"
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
        if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,127}", key)
                or key in entries or key == "unlisted" or key.startswith("local-")):
            raise ValueError(f"Invalid background id: {key}")
        if (not isinstance(entry.get("place"), str) or not entry["place"].strip()
                or entry["place"].startswith("local-")):
            raise ValueError(f"Invalid place for background: {key}")
        view = entry.get("view")
        if view is not None and (not isinstance(view, str) or not view.strip()
                                 or entry["reference"] is not None):
            raise ValueError(f"Invalid camera view for background: {key}")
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
        if not (root / PACK / "scenes" / f"{scene}.toml").is_file() or opening not in entries:
            raise ValueError(f"Missing scene or opening background: {scene}")
    files = [manifest]
    for key in entries:
        image = directory / f"{key}.png"
        if not has_background(image):
            raise ValueError(f"Missing background: {image}")
        files.append(image)
    files.extend(directory / name for name in doc["art_direction"].values())
    return [file.relative_to(root).as_posix() for file in files]


def portrait_assets(root, pack):
    """Only the approved edition and the exact filenames in its manifest."""
    folder = PORTRAITS.relative_to(PACK).as_posix()
    if pack["portrait_directory"] != folder or pack["portraits"] != folder + "/manifest.json":
        raise ValueError("Invalid release portrait edition")
    manifest = PORTRAITS / "manifest.json"
    file = root / manifest
    if not file.is_file() or file.resolve() != root.resolve() / manifest:
        raise ValueError("Missing or unsafe portrait manifest")
    catalog = json.loads(file.read_text(encoding="utf-8"))
    canvas = catalog["canvas"]
    files = [manifest.as_posix()]
    seen = set()
    for actor in catalog["actors"]:
        key = actor["id"]
        if not isinstance(key, str) or not re.fullmatch(r"[a-z]+", key) or key in seen:
            raise ValueError(f"Invalid portrait id: {key}")
        seen.add(key)
        path = PORTRAITS / f"{key}.png"
        image = root / path
        if not image.is_file() or image.resolve() != root.resolve() / path:
            raise ValueError(f"Missing or unsafe portrait: {key}")
        with image.open("rb") as stream:
            header = stream.read(26)
        if (header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
                or int.from_bytes(header[16:20], "big") != canvas["width"]
                or int.from_bytes(header[20:24], "big") != canvas["height"]
                or header[24:] != b"\x08\x06"):
            raise ValueError(f"Invalid RGBA portrait: {key}")
        files.append(path.as_posix())
    if not seen:
        raise ValueError("Missing release portraits")
    return files


def content_files(root):
    """Only the declared public edition. Private artwork stays in its workspace."""
    pack = tomllib.loads((root / PACK / "pack.toml").read_text(encoding="utf-8"))
    folders = ("guides", "catalogs", "cast", "prompts", "scenes")
    paths = [(PACK / folder).as_posix() for folder in folders]
    tracked = subprocess.check_output(
        ["git", "ls-files", "-z", "--", "docs/user", *paths], cwd=root
    ).decode("utf-8").split("\0")
    files = [f for f in tracked if f]
    files += [(PACK / name).as_posix() for name in [
        "pack.toml", "NOTICE.md", "LICENSE.md", "README.md", "planning.toml", "writing.toml",
        "review.toml", "options.toml",
    ]]
    files += scene_assets(root)
    portraits = portrait_assets(root, pack)
    files += portraits
    if pack["id"] != "nekopara" or pack["scenes"] != "scenes":
        raise ValueError("Invalid release content or scene directory")
    for name in files:
        file = root / name
        if (not file.is_file() or file.resolve() != root.resolve() / name
                or file.name.startswith("eval-")
                or (name not in portraits and BUNDLE not in file.relative_to(root).parents and
                    file.suffix not in {".md", ".toml", ".json", ".txt"})):
            raise ValueError(f"Invalid release file: {name}")
    return files


def package_content(root, target):
    runtime = (root / "runtime.toml").read_text(encoding="utf-8")
    runtime = re.sub(r'\bwork_dir = "/[^"]+/([^"/]+)"', r'work_dir = ".nekos/work/\1"', runtime)
    for backend in tomllib.loads(runtime)["llm_backends"].values():
        if backend["enabled"] and not backend["environment"]["work_dir"].startswith(".nekos/work/"):
            raise ValueError("Expected a package-relative backend work directory")
    front, marker, _ = (root / "README.md").read_text(encoding="utf-8").partition("<!-- nekos:dist-readme-end -->")
    if not marker:
        raise ValueError("Missing distribution README marker")
    appendix = (root / "scripts/templates/README.dist-appendix.md").read_text(encoding="utf-8")
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        archive = Path(tmp) / "content.zip"
        with ZipFile(archive, "w", compression=ZIP_DEFLATED) as out:
            for name in content_files(root):
                out.write(root / name, name)
            out.writestr("runtime.toml", runtime)
            out.writestr("PLAY.md", front + appendix)
        archive.replace(target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Build the standalone NEKOPARA content ZIP")
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    package_content(Path(__file__).resolve().parents[1], args.archive)

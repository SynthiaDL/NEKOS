"""Build local art briefs for a replay's missing images. Never invoke a model."""
import argparse
import json
from pathlib import Path

from scene_assets import has_background, read_catalog


def missing_briefs(manifest, requests):
    doc, entries, art = read_catalog(manifest)
    if not isinstance(requests, list):
        raise ValueError("Expected a list of missing images")
    seen = set()
    jobs = []

    def include(key):
        if key in seen:
            return
        seen.add(key)
        if has_background(manifest.parent / f"{key}.png"):
            return
        item = entries[key]
        if item["reference"] is not None:
            include(item["reference"])
        jobs.append({
            "id": key,
            "reference": item["reference"],
            "style": art["style"],
            "background": art["background"],
            "place": art["places"][item["place"]],
            "environment": art["environments"][key],
        })

    for request in requests:
        key = request.get("id") if isinstance(request, dict) else None
        if not isinstance(key, str) or key not in entries:
            raise ValueError(f"Unknown background: {key}")
        entry = entries[key]
        if (request.get("place") != entry["title"] or request.get("time") != entry["condition"]
                or request.get("space") != doc["spaces"][entry["place"]]
                or request.get("weather") != entry.get("weather")):
            raise ValueError(f"Background catalog changed: {key}")
        include(key)
    return jobs


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", required=True, type=Path)
    parser.add_argument("--requests", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    briefs = missing_briefs(args.manifest, json.loads(args.requests.read_text(encoding="utf-8")))
    with args.output.open("x", encoding="utf-8") as f:
        json.dump(briefs, f, ensure_ascii=False, indent=2)
        f.write("\n")

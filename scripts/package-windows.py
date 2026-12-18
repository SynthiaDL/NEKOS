"""Build the Windows x64 ZIP, generate its SHA-256 checksum, and exercise the extracted distribution."""

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
from uuid import uuid4
from zipfile import ZIP_DEFLATED, ZipFile

from scene_assets import scene_assets


ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"


def package():
    if os.name != "nt":
        raise SystemExit("Run this packager on Windows to test the extracted executables.")
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"], cwd=ROOT
    ))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "nekos")
    name = f"nekos-{version}-{TARGET}"
    subprocess.run([
        "cargo", "build", "--locked", "--release", "--target", TARGET,
        "-p", "nekos", "--bin", "nekos", "-p", "nekos-storage-migrate",
        "--bin", "nekos-storage-migrate",
    ], cwd=ROOT, check=True)
    binaries = Path(metadata["target_directory"]) / TARGET / "release"
    files = subprocess.check_output([
        "git", "ls-files", "-z", "--", "docs/user", "prompts", "scenes/README.md",
        "scenes/la-soleil-*.toml", "scripts/web-cert.ps1",
    ], cwd=ROOT).decode("utf-8").split("\0")
    assets = [f for f in files if f]
    assets.extend(scene_assets(ROOT))
    for required in ("docs/user/web.md", "scripts/web-cert.ps1"):
        if required not in assets:
            raise ValueError(f"Missing tracked release asset: {required}")
    scenes = [f for f in assets if f.startswith("scenes/") and f.endswith(".toml")]
    if not scenes:
        raise ValueError("No release scenes found")
    runtime = (ROOT / "runtime.toml").read_text(encoding="utf-8")
    # Keep profile and work roots separate and portable across extraction locations.
    runtime = re.sub(r'\bwork_dir = "/[^"]+/([^"/]+)"', r'work_dir = ".nekos/work/\1"', runtime)
    for backend in tomllib.loads(runtime)["llm_backends"].values():
        if backend["enabled"] and not backend["environment"]["work_dir"].startswith(".nekos/work/"):
            raise ValueError("Expected a package-relative backend work directory")
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    marker = "<!-- nekos:dist-readme-end -->"
    if readme.splitlines().count(marker) != 1:
        raise ValueError("Expected one distribution README marker")
    appendix = (ROOT / "scripts/templates/README.dist-appendix.md").read_text(encoding="utf-8")

    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    destination = dist / f"{name}.zip"
    checksum_destination = dist / f"{name}.zip.sha256"
    # Create candidates in dist so published files inherit its Windows ACL.
    token = uuid4().hex
    archive = dist / f".{name}-{token}.tmp"
    checksum = dist / f".{name}-{token}.sha256.tmp"
    archive.touch(exist_ok=False)
    try:
        with ZipFile(archive, "w", compression=ZIP_DEFLATED) as output:
            for f in ["planning.toml", "writing.toml", "review.toml", "options.toml", "LICENSE", *assets]:
                output.write(ROOT / f, f"{name}/{f}")
            for exe in ["nekos.exe", "nekos-storage-migrate.exe"]:
                output.write(binaries / exe, f"{name}/bin/{exe}")
            output.write(ROOT / "scripts/templates/run.cmd", f"{name}/run.cmd")
            output.writestr(f"{name}/runtime.toml", runtime)
            output.writestr(f"{name}/README.md", readme.partition(marker)[0] + appendix)
        smoke_test(archive, name, scenes)
        with archive.open("rb") as archive_file:
            digest = hashlib.file_digest(archive_file, "sha256").hexdigest()
        checksum.touch(exist_ok=False)
        checksum.write_text(f"{digest}  {destination.name}\n", encoding="utf-8", newline="\n")
        archive.replace(destination)
        checksum.replace(checksum_destination)
    finally:
        archive.unlink(missing_ok=True)
        checksum.unlink(missing_ok=True)
    print(destination)
    print(checksum_destination)


def smoke_test(archive, name, scenes):
    with tempfile.TemporaryDirectory(prefix="NEKOS ZIP ") as directory:
        root = Path(directory)
        with ZipFile(archive) as package_zip:
            package_zip.extractall(root)
        extracted = root / name
        if scene_assets(extracted) != scene_assets(ROOT):
            raise ValueError("Missing packaged scene backgrounds")
        stub_dir = root / "fake-bin"
        stub_dir.mkdir()
        for cli in ["agy", "codex"]:
            (stub_dir / f"{cli}.cmd").write_text(f"@echo smoke-{cli} 1.0.0\n", encoding="ascii")
        env = {**os.environ, "PATH": str(stub_dir) + os.pathsep + os.environ["PATH"]}

        def run(program, *args, stdin=""):
            result = subprocess.run(
                [str(program), *args], cwd=root, env=env, input=stdin, encoding="utf-8",
                errors="replace", capture_output=True, timeout=60,
            )
            if result.returncode:
                raise RuntimeError(f"{program.name} {args} failed: {result.stdout}\n{result.stderr}")
            return result

        launcher = extracted / "run.cmd"
        run(launcher, "--help")
        run(launcher, "serve", "--help")
        if not (extracted / "scripts/web-cert.ps1").is_file():
            raise RuntimeError("Missing packaged scripts/web-cert.ps1")
        run(extracted / "bin/nekos-storage-migrate.exe", "--help")
        for backend, cli in [("antigravity", "agy"), ("codex-app-server", "codex")]:
            output = run(launcher, "backend", "inspect", backend)
            if f"smoke-{cli} 1.0.0" not in output.stdout:
                raise RuntimeError(f"Unexpected version from {backend}: {output.stdout}")
        listing = run(launcher, stdin=":scene list\n:quit\n")
        for scene in scenes:
            scene_id = tomllib.loads((extracted / scene).read_text(encoding="utf-8"))["id"]
            if scene_id not in listing.stdout:
                raise RuntimeError(f"Missing packaged scene {scene_id}: {listing.stderr}")


if __name__ == "__main__":
    package()

"""Build the Windows x64 ZIP, generate its SHA-256 checksum, and exercise the extracted distribution."""

import hashlib
import json
import os
from pathlib import Path
import argparse
import subprocess
import tempfile
import tomllib
from uuid import uuid4
from zipfile import ZIP_DEFLATED, ZipFile

from scene_assets import PACK, package_content, scene_assets


ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"


def package(engine_only=False, dist=ROOT / "dist"):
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
        "git", "ls-files", "-z", "--", "prompts", "scripts/web-cert.ps1",
    ], cwd=ROOT).decode("utf-8").split("\0")
    assets = [f for f in files if f]
    if "scripts/web-cert.ps1" not in assets:
        raise ValueError("Missing tracked launch script")
    dist.mkdir(exist_ok=True)
    content = None if engine_only else dist / f"nekos-content-nekopara-{version}.zip"
    if content:
        package_content(ROOT, content)
    destination = dist / f"{name}.zip"
    checksum_destination = dist / f"{name}.zip.sha256"
    # Create candidates in dist so published files inherit its Windows ACL.
    token = uuid4().hex
    archive = dist / f".{name}-{token}.tmp"
    checksum = dist / f".{name}-{token}.sha256.tmp"
    archive.touch(exist_ok=False)
    try:
        with ZipFile(archive, "w", compression=ZIP_DEFLATED) as output:
            for f in ["LICENSE", *assets]:
                output.write(ROOT / f, f"{name}/{f}")
            for exe in ["nekos.exe", "nekos-storage-migrate.exe"]:
                output.write(binaries / exe, f"{name}/bin/{exe}")
            output.write(ROOT / "scripts/templates/run.cmd", f"{name}/run.cmd")
            output.write(ROOT / "scripts/templates/README.engine.md", f"{name}/README.md")
        smoke_test(archive, name, content)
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
    if content:
        print(content)


def smoke_test(archive, name, content):
    with tempfile.TemporaryDirectory(prefix="NEKOS ZIP ") as directory:
        root = Path(directory)
        with ZipFile(archive) as package_zip:
            package_zip.extractall(root)
        extracted = root / name
        if (extracted / "content").exists() or (extracted / "runtime.toml").exists():
            raise ValueError("Engine archive unexpectedly includes a content pack")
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
        if not content:
            return
        with ZipFile(content) as package_zip:
            package_zip.extractall(extracted)
        if scene_assets(extracted) != scene_assets(ROOT):
            raise ValueError("Missing packaged scene backgrounds")
        scenes = (extracted / PACK / "scenes").glob("*.toml")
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
    parser = argparse.ArgumentParser()
    parser.add_argument("--engine-only", action="store_true")
    package(parser.parse_args().engine_only)

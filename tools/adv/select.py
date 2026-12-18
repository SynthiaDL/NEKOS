"""Run one explicitly requested, isolated structured probe. No DB or fallback."""
from pathlib import Path
import os
import subprocess
import sys
import tomllib


HERE = Path(__file__).resolve().parent


def select(source, output):
    if not os.environ.get("NEKOS_CONFIG"):
        raise ValueError("Set NEKOS_CONFIG to the runtime configuration")
    settings = tomllib.loads((HERE / "selection.toml").read_text(encoding="utf-8"))
    if set(settings) != {"backend", "model", "reasoning_effort", "instructions", "schema"}:
        raise ValueError("Unexpected selection configuration")
    if output.exists():
        raise FileExistsError(output)
    probe = HERE.parents[1] / "target" / "debug" / ("structured_probe.exe" if os.name == "nt" else "structured_probe")
    subprocess.run([
        str(probe), "--backend", settings["backend"], "--model", settings["model"],
        "--effort", settings["reasoning_effort"], "--instructions", str(HERE / settings["instructions"]),
        "--schema", str(HERE / settings["schema"]), "--input", str(source), "--output", str(output),
    ], check=True)


if __name__ == "__main__":
    select(Path(sys.argv[1]), Path(sys.argv[2]))

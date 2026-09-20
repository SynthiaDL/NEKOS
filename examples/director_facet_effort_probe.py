"""Paired v9.2 medium/high probe; at most 16 calls and no automatic retries."""
import argparse
import getpass
from pathlib import Path
from types import SimpleNamespace

import director_facet_v9_probe as probe


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("inputs")
    parser.add_argument("output_prefix")
    args = parser.parse_args()
    # Fail before making any paid request if an artifact would be overwritten.
    for seq in [36, 40, 42, 45]:
        for level in ["medium", "high"]:
            if Path(f"{args.output_prefix}-{level}-{seq}.jsonl").exists():
                raise FileExistsError("Output already exists; refusing to repeat the experiment")
    key = getpass.getpass("Temporary Gemini key (not logged): ")
    assert key
    for index, seq in enumerate([36, 40, 42, 45]):
        levels = ["medium", "high"] if index % 2 == 0 else ["high", "medium"]
        for level in levels:
            print(f"PAIRED turn={seq} thinking={level}", flush=True)
            run_args = SimpleNamespace(inputs=args.inputs,
                output=f"{args.output_prefix}-{level}-{seq}.jsonl", provider="gemini", cases=[seq])
            probe.run(run_args, probe.gemini_client(key, level))


if __name__ == "__main__":
    main()

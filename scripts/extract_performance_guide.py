#!/usr/bin/env python3
"""Derive a candidate character performance guide from a transcript TSV."""

from __future__ import annotations

import argparse
import csv
import getpass
import json
import os
from pathlib import Path
import sys
import urllib.error
import urllib.request


PROJECT_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_INPUT = PROJECT_ROOT / "raw_transcripts" / "v15538_zh_no_h.tsv"
DEFAULT_PROMPT = PROJECT_ROOT / "prompts" / "performance-guide-system.txt"
DEFAULT_OUTPUT = PROJECT_ROOT / "analysis" / "v15538-performance-guide-v2.1.md"
API_URL = "https://api.openai.com/v1/responses"

CHARACTERS = ("嘉祥", "巧克力", "香草", "红豆", "椰子", "枫", "桂", "时雨")
REQUIRED_COLUMNS = {"Name", "Dialogue", "H"}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Extract a candidate performance guide with one Responses API call."
    )
    parser.add_argument("--input", type=Path, default=DEFAULT_INPUT)
    parser.add_argument("--system-prompt", type=Path, default=DEFAULT_PROMPT)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument(
        "--work-title",
        default="NEKOPARA Vol. 1",
        help="Work label used to scope every conclusion in the analysis request.",
    )
    parser.add_argument("--model", default="gpt-5.6-sol")
    parser.add_argument(
        "--reasoning-effort",
        choices=("none", "low", "medium", "high", "xhigh", "max"),
        default="medium",
    )
    parser.add_argument(
        "--verbosity", choices=("low", "medium", "high"), default="high"
    )
    parser.add_argument("--max-output-tokens", type=int, default=50_000)
    parser.add_argument("--timeout", type=float, default=600.0)
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate and summarize the prepared input without calling the API.",
    )
    return parser.parse_args()


def prepare_transcript(path: Path) -> tuple[str, int, int]:
    lines: list[str] = []
    excluded_h = 0

    with path.open("r", encoding="utf-8-sig", newline="") as source:
        reader = csv.DictReader(source, delimiter="\t")
        if reader.fieldnames is None:
            raise ValueError("transcript has no TSV header")
        missing = REQUIRED_COLUMNS.difference(reader.fieldnames)
        if missing:
            raise ValueError(f"transcript is missing columns: {sorted(missing)}")

        # DictReader starts reading data on physical line 2. These IDs intentionally
        # refer to the original TSV line so evidence remains easy to inspect.
        for line_id, row in enumerate(reader, start=2):
            h_value = (row.get("H") or "").strip()
            try:
                is_h = float(h_value) != 0.0
            except ValueError as error:
                raise ValueError(f"invalid H value on line {line_id}: {h_value!r}") from error
            if is_h:
                excluded_h += 1
                continue

            name = (row.get("Name") or "").replace("\t", " ").replace("\n", " ")
            dialogue = (row.get("Dialogue") or "").replace("\t", " ").replace("\n", " ")
            lines.append(f"{line_id}\t{name}\t{dialogue}")

    return "line_id\tName\tDialogue\n" + "\n".join(lines), len(lines), excluded_h


def build_user_input(transcript: str, work_title: str) -> str:
    character_list = "\n".join(f"- {name}" for name in CHARACTERS)
    return f"""分析下面这份《{work_title}》中文 transcript。

这是单部作品的资料，不代表整个系列。请把结论限定为“{work_title} 中观察到的表现”，不要从其他作品补充设定，也不要推断后续作品中的人物成长。

需要分析的人物：
{character_list}

本次输入只包含 line_id、Name 和 Dialogue。Name 为空表示旁白延续。请保留对白和旁白的原始顺序，并根据相邻行恢复局部语境。

先给出整部作品层面的证据质量与角色覆盖差异，然后逐人物分析、比较人物关系，并汇总反例与不确定推断。不要输出可直接用于生成的 Performance Guide；该步骤留待多部作品完成并经过人工审查后进行。

<TRANSCRIPT>
{transcript}
</TRANSCRIPT>"""


def get_api_key() -> str:
    key = os.environ.get("OPENAI_API_KEY")
    if key:
        return key
    if not sys.stdin.isatty():
        raise RuntimeError("OPENAI_API_KEY is unset and stdin is not interactive")
    key = getpass.getpass("Temporary OpenAI API key: ")
    if not key:
        raise RuntimeError("no API key supplied")
    return key


def request_analysis(args: argparse.Namespace, instructions: str, user_input: str) -> dict:
    payload = {
        "model": args.model,
        "instructions": instructions,
        "input": user_input,
        "reasoning": {"effort": args.reasoning_effort},
        "text": {"verbosity": args.verbosity},
        "max_output_tokens": args.max_output_tokens,
        "store": False,
        "truncation": "disabled",
    }
    request = urllib.request.Request(
        API_URL,
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        headers={
            "Authorization": f"Bearer {get_api_key()}",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=args.timeout) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        detail = error.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"OpenAI API returned HTTP {error.code}: {detail}") from error
    except urllib.error.URLError as error:
        raise RuntimeError(f"OpenAI API request failed: {error.reason}") from error


def output_text(response: dict) -> str:
    chunks: list[str] = []
    for item in response.get("output", []):
        if item.get("type") != "message":
            continue
        for content in item.get("content", []):
            if content.get("type") == "output_text":
                chunks.append(content.get("text", ""))
    text = "".join(chunks).strip()
    if not text:
        raise RuntimeError(
            f"response contained no output text (status={response.get('status')!r}, "
            f"incomplete_details={response.get('incomplete_details')!r})"
        )
    return text


def write_result(path: Path, response: dict, analysis: str) -> None:
    usage = response.get("usage") or {}
    metadata = {
        "response_id": response.get("id"),
        "model": response.get("model"),
        "input_tokens": usage.get("input_tokens"),
        "output_tokens": usage.get("output_tokens"),
        "reasoning_tokens": (usage.get("output_tokens_details") or {}).get(
            "reasoning_tokens"
        ),
    }
    front_matter = "\n".join(
        ["---", *(f"{key}: {json.dumps(value)}" for key, value in metadata.items()), "---", ""]
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(front_matter + "\n" + analysis + "\n", encoding="utf-8")


def main() -> int:
    args = parse_args()
    try:
        transcript, included, excluded_h = prepare_transcript(args.input)
        instructions = args.system_prompt.read_text(encoding="utf-8")
        user_input = build_user_input(transcript, args.work_title)
        print(
            f"Prepared {included} rows; excluded {excluded_h} H rows; "
            f"request text has {len(user_input):,} characters.",
            file=sys.stderr,
        )
        if args.dry_run:
            return 0

        response = request_analysis(args, instructions, user_input)
        analysis = output_text(response)
        write_result(args.output, response, analysis)
        usage = response.get("usage") or {}
        print(
            f"Wrote {args.output} (input_tokens={usage.get('input_tokens')}, "
            f"output_tokens={usage.get('output_tokens')}).",
            file=sys.stderr,
        )
        return 0
    except (OSError, ValueError, RuntimeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

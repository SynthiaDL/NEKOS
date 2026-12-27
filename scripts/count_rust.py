#!/usr/bin/env python3
"""统计工作树中 Git 跟踪及未忽略的 Rust 文件（包含注释和测试）。"""

from collections import defaultdict
from pathlib import Path
import subprocess


def main():
    root = Path(__file__).resolve().parent.parent
    result = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
        cwd=root, check=True, capture_output=True,
    )
    groups = defaultdict(lambda: [0, 0, 0])
    for name in sorted(set(result.stdout.decode("utf-8").split("\0"))):
        path = root / name
        if not name.endswith(".rs") or not path.is_file() or path.is_symlink():
            continue
        lines = path.read_text(encoding="utf-8").splitlines()
        group = name.split("/", 1)[0] if "/" in name else "(根目录)"
        counts = groups[group]
        counts[0] += 1
        counts[1] += len(lines)
        counts[2] += sum(bool(line.strip()) for line in lines)

    print(f"{'目录':<24} {'文件数':>8} {'总行数':>10} {'非空行数':>10}")
    for group, counts in sorted(groups.items()):
        print(f"{group:<24} {counts[0]:>8,} {counts[1]:>10,} {counts[2]:>10,}")
    total = [sum(row[i] for row in groups.values()) for i in range(3)]
    print(f"{'合计':<24} {total[0]:>8,} {total[1]:>10,} {total[2]:>10,}")
    print("口径：Git 跟踪及未忽略的 .rs 文件；按工作树内容统计，非空行含注释。")


if __name__ == "__main__":
    main()

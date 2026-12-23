#!/usr/bin/env python3
"""Kills of the whole lobby with one setting on minus off, paired by seed, with 95% intervals.

    python3 clients.py OFF_DIR ON_DIR    (or several directories a side, separated by commas)
"""
import json
import math
import statistics as st
import sys
from pathlib import Path

WINDOWS = ((0, 5), (5, 10), (10, 15), (15, 20), (0, 20), (0, None))


def matches(dirs):
    paths = (path for run in dirs.split(",") for path in Path(run).glob("main-b*/block.json"))
    results = (json.loads(path.read_text())["result"] for path in paths)
    return {result["seed"]: result for result in results}


def rate(result, start, end):
    """Kills per minute and bot."""
    end = min(end or result["seconds"], result["seconds"])
    kills = sum(h["killer"] != h["victim"] and start * 60 <= h["step"] < end * 60 for h in result["hits"])
    return kills * 60 / (end - start) / len(result["players"])


def main():
    off, on = map(matches, sys.argv[1:3])
    seeds = sorted(off.keys() & on.keys())
    print(f"{len(seeds)} seeds played both ways\nseconds        off     on   on-off")
    for start, end in WINDOWS:
        pairs = [(rate(off[s], start, end), rate(on[s], start, end)) for s in seeds]
        diffs = [b - a for a, b in pairs]
        n = len(diffs)
        half = (1.96 + 2.5 / (n - 1)) * st.stdev(diffs) / math.sqrt(n) if n > 5 else math.nan
        print(f"{start:3}-{end or 'end':<6}{st.mean(a for a, _ in pairs):7.1f}{st.mean(b for _, b in pairs):7.1f}"
              f"   {st.mean(diffs):+5.1f} ±{half:.1f}   better in {sum(d > 0 for d in diffs)}")


if __name__ == "__main__":
    main()

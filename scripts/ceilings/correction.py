"""Measure the part of the handoff gap due to residual correction and precision."""

import json
import sys
from pathlib import Path
from statistics import mean, median, stdev


def report(paths, start):
    games = []
    for path in paths:
        rows = [json.loads(line) for line in path.read_text().splitlines()]
        games.append(
            [r for r in rows if start <= r["k"] < 192 and r["fitted"] <= r["k"]]
        )
    assert games and all(games)
    rows = [r for g in games for r in g]
    print("layouts", len(games), "decisions", len(rows))
    print("arm hits shots speed_sum enabled comparison median mean sd wins ties losses")
    for key, base in [
        ("raw", "ordinary"),
        ("ordinary", "raw"),
        ("sparse", "ordinary"),
        ("corrected", "sparse"),
        ("polish", "sparse"),
        ("both", "polish"),
    ]:
        gains = [sum(r[key]["hit"] - r[base]["hit"] for r in g) for g in games]
        print(
            key,
            sum(r[key]["hit"] for r in rows),
            sum(r[key]["paid"] for r in rows),
            sum(r[key]["cmd"][0] for r in rows if r[key]["cmd"]),
            sum(r[key]["enabled"] for r in rows),
            base,
            median(gains),
            round(mean(gains), 2),
            round(stdev(gains), 2),
            sum(x > 0 for x in gains),
            gains.count(0),
            sum(x < 0 for x in gains),
        )


if __name__ == "__main__":
    report([Path(p) for p in sys.argv[2:]], int(sys.argv[1]))

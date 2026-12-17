"""Score paired offline choices on each live game's recorded decisions."""

import argparse
import json
from pathlib import Path
from statistics import median


def prefer_sparse(row):
    ordinary = row["ordinary"]["errors"]
    sparse = row["sparse"]["errors"]
    return bool(ordinary and sparse and median(sparse) < median(ordinary))


def report(paths, baseline):
    games = [[json.loads(line) for line in p.read_text().splitlines()] for p in paths]
    assert games and all(games)
    rules = {
        "ordinary": lambda r: False,
        "logged": lambda r: False,
        "sparse": lambda r: True,
        "frozen": lambda r: True,
        "lag": lambda r: r["pending"] >= 3,
        "contacts": lambda r: r["unmatched"] > 0,
        "either": lambda r: r["unmatched"] > 0 or r["pending"] >= 3,
        "error": prefer_sparse,
    }
    print("layouts", len(games))
    print("excluded ahead", sum(r["fitted"] > r["k"] for g in games for r in g))
    for lo, hi in [(44, 60), (60, 96), (96, 128), (128, 192), (96, 192), (60, 192)]:
        group = [
            [r for r in game if lo <= r["k"] < hi and r["fitted"] <= r["k"]]
            for game in games
        ]
        print(lo, hi, sum(map(len, group)), "decisions")
        print("policy uses hits commands gain median wins losses")
        for label, rule in rules.items():
            uses = hits = commands = 0
            gains = []
            for game in group:
                gain = 0
                for row in game:
                    use = rule(row)
                    if label in {"ordinary", "logged"}:
                        chosen = row[label]
                    elif label == "frozen" and row["n"] > 60:
                        chosen = row["frozen"]
                    else:
                        chosen = row["sparse" if use else baseline]
                    uses += use
                    hits += chosen["hit"]
                    commands += chosen["paid"]
                    gain += chosen["hit"] - row[baseline]["hit"]
                gains.append(gain)
            print(
                label,
                uses,
                hits,
                commands,
                sum(gains),
                median(gains),
                sum(x > 0 for x in gains),
                sum(x < 0 for x in gains),
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--baseline", choices=("ordinary", "logged"), default="ordinary"
    )
    parser.add_argument("paths", type=Path, nargs="+")
    args = parser.parse_args()
    report(args.paths, args.baseline)

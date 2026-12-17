"""Measure geometric hit and replacement outcomes of conditional map completions."""

import argparse
import json
import random
from bisect import bisect_left
from pathlib import Path
from statistics import mean, median, stdev


def score(row, key):
    worlds = row[key]
    p = list(map(mean, zip(*worlds)))
    y = row["hit"]
    logged = row["logged"]
    whole = range(len(y))

    def rescue(j):
        return mean(not w[0] and w[j] for w in worlds)

    def evaluate(j):
        return int(not y[0] and y[j])

    rank = max(range(logged), key=p.__getitem__)
    new = max(whole, key=p.__getitem__)
    result = {
        "prob": p[0],
        "brier": (p[0] - y[0]) ** 2,
        "gain": int(y[rank]) - int(y[0]),
        "cost": row["v"][rank] - row["v"][0],
        "new_gain": int(y[new]) - int(y[0]),
        "any": int(not y[0] and any(y[1:logged])),
        "new_any": int(not y[0] and any(y[1:])),
    }
    if logged > 1:
        alt = range(1, logged)
        j = min(alt, key=lambda k: (row["times"][k], row["v"][k]))
        both = rescue(j)
        independent = (1 - p[0]) * p[j]
        actual = evaluate(j)
        actual_pair = int(y[0]) * 2 + int(y[j])
        paired = [
            mean((int(w[0]) * 2 + int(w[j])) == k for w in worlds) for k in range(4)
        ]
        product = [
            (p[0] if k >= 2 else 1 - p[0]) * (p[j] if k % 2 else 1 - p[j])
            for k in range(4)
        ]

        def multibrier(pred):
            return sum((p - (k == actual_pair)) ** 2 for k, p in enumerate(pred))

        result.update(
            both=both,
            independent=independent,
            actual=actual,
            joint_brier=(both - actual) ** 2,
            ind_brier=(independent - actual) ** 2,
            full_joint=multibrier(paired),
            full_ind=multibrier(product),
            backup_joint=evaluate(max(alt, key=rescue)),
            backup_marginal=evaluate(max(alt, key=p.__getitem__)),
        )
    return result


def detail(values):
    """Layout median, mean, SD, extremes, negative count and bootstrap mean limits."""
    rng = random.Random(938)
    z = sorted(mean(rng.choices(values, k=len(values))) for _ in range(2000))
    return [round(f(values), 5) for f in [median, mean, stdev, min, max]] + [
        sum(x < 0 for x in values),
        round(z[50], 5),
        round(z[1950], 5),
    ]


def intercept(game, row, j, extra):
    """Match one static collision to the victim's recorded life at dispatch."""
    step = round((row["clock"] - game["start"]) * 0.06)
    victim, ticks = row["arrivals"][j]
    if victim is None:
        return None
    t = step + max(row["wait"], round((row["search"] + extra) * 0.06), 1)
    own = game["lives"][str(game["own"])]
    if bisect_left(own, t) != bisect_left(own, step):
        return None
    lives = game["lives"][str(victim)]
    i = bisect_left(lives, step)
    end = lives[i] if i < len(lives) else 2399
    return (victim, i) if t + ticks - 1 <= end else None


def policy(panel, games, limit, members):
    gains = losses = changes = 0
    net = []
    costs = []
    totals = [0] * 4
    for i, group in enumerate(panel):
        eligible = [set() for _ in totals]
        delta = 0
        for row in group:
            if row["n"] >= limit:
                continue
            worlds = row["corrected"][:members]
            p = list(map(mean, zip(*worlds)))
            j = max(range(len(p)), key=p.__getitem__)
            gain = int(row["hit"][j]) - int(row["hit"][0])
            gains += gain > 0
            losses += gain < 0
            changes += j != 0
            delta += gain
            dt = row["elapsed"][members - 1]
            costs.append(dt)
            if games:
                assert row["own"] == games[i]["own"]
                k = sum(
                    ms + row["search"] <= row["wait"] / 0.06
                    for ms in row["elapsed"][:members]
                )
                restricted = list(map(mean, zip(*worlds[:k])))
                best = (
                    max(range(len(restricted)), key=restricted.__getitem__) if k else 0
                )
                for bucket, (q, time) in zip(
                    eligible, [(0, 0), (j, 0), (j, dt), (best, 0)]
                ):
                    v = intercept(games[i], row, q, time)
                    if v:
                        bucket.add(v)
        net.append(delta)
        totals = [t + len(b) for t, b in zip(totals, eligible)]
    print(
        limit,
        members,
        "changes, gains, losses, median time",
        changes,
        gains,
        losses,
        median(costs),
    )
    print("per layout", detail(net))
    if games:
        print("deadline baseline, free, paid, during wait", totals)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("--energy", type=Path)
    args = parser.parse_args()
    files = sorted(args.data.glob("*.jsonl"), key=lambda p: int(p.stem))
    panel = [[json.loads(line) for line in f.read_text().splitlines()] for f in files]
    games = json.loads(args.energy.read_text()) if args.energy else []
    if games:
        assert len(panel) == len(games)
    rows = [r for g in panel for r in g]
    print(
        "layouts, choices, hits", len(panel), len(rows), sum(r["hit"][0] for r in rows)
    )
    for variant in ["prior", "fit", "corrected"]:
        groups = [[score(r, variant) for r in g] for g in panel]
        results = [r for g in groups for r in g]
        print(variant)
        for key in sorted({k for r in results for k in r}):
            values = [r[key] for r in results if key in r]
            print(key, len(values), round(sum(values), 4), round(mean(values), 5))
        diffs = [
            [r["full_joint"] - r["full_ind"] for r in g if "full_joint" in r]
            for g in groups
        ]
        print("joint minus independent", detail([mean(x) for x in diffs if x]))
    for limit in [16, 161]:
        for members in [1, 4, 24]:
            policy(panel, games, limit, members)


if __name__ == "__main__":
    main()

"""Resample live layouts as blocks, retaining all CPU budgets for each seed."""

import csv
import random
from pathlib import Path
from statistics import mean, median, quantiles, stdev


def differences(path):
    games = {}
    with path.open() as file:
        for row in csv.DictReader(file):
            if 521301 <= int(row["seed"]) <= 521308:
                key = row["seed"], row["seat"]
                arms = games.setdefault(key, {})
                assert row["arm"] not in arms
                arms[row["arm"]] = row
    assert len(games) == 8
    return {
        key: (int(arms["sparse"]["kills"]) - int(arms["control"]["kills"])) * 1.5
        for key, arms in games.items()
    }


def interval(blocks):
    rng = random.Random(42)
    trials = [
        median(x for block in rng.choices(blocks, k=len(blocks)) for x in block)
        for _ in range(10000)
    ]
    return quantiles(trials, n=40)[::38]


if __name__ == "__main__":
    data = Path(__file__).resolve().parents[2] / "data" / "ceilings"
    panels = [
        differences(data / name)
        for name in ("cores1.csv", "confirm96.csv", "cores3.csv", "cores10.csv")
    ]
    assert all(p.keys() == panels[0].keys() for p in panels)
    blocks = [[p[key] for p in panels] for key in sorted(panels[0])]
    values = [x for block in blocks for x in block]
    print("by seed", blocks)
    print(
        "median, interval, mean, SD",
        median(values),
        interval(blocks),
        mean(values),
        stdev(values),
    )
    print(
        "wins, ties, losses, large losses",
        sum(x > 0 for x in values),
        values.count(0),
        sum(x < 0 for x in values),
        sum(x <= -15 for x in values),
    )

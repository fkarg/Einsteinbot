"""Summarize paired live trial CSVs. Give one or more file arm baseline triples."""

import argparse
import csv
import math
import random
from pathlib import Path
from statistics import mean, median, quantiles, stdev


def summarize(values):
    rng = random.Random(42)
    samples = [median(rng.choices(values, k=len(values))) for _ in range(10000)]
    return (
        median(values),
        quantiles(samples, n=40)[::38],
        round(mean(values), 2),
        round(stdev(values), 2),
        sum(v > 0 for v in values),
        values.count(0),
        sum(v < 0 for v in values),
        min(values),
        max(values),
    )


def compare(args, seconds):
    trial, control = {}, {}
    for i in range(0, len(args), 3):
        filename, arm, base = args[i : i + 3]
        assert arm != base
        with Path(filename).open() as file:
            for row in csv.DictReader(file):
                if row["arm"] not in (arm, base):
                    continue
                group = trial if row["arm"] == arm else control
                assert row["seed"] not in group
                group[row["seed"]] = row
    assert trial and trial.keys() == control.keys()
    for seed, row in trial.items():
        assert row["seat"] == control[seed]["seat"]
    print(len(trial), "pairs. Median, interval, mean, SD, wins, ties, losses, min, max")
    for key in ["first5", "first15", "late", "kills"]:

        def score(row, key=key):
            if key == "late":
                return int(row["kills"]) - int(row["first15"])
            return int(row[key]) * (60 / seconds if key == "kills" else 1)

        delta = [score(row) - score(control[seed]) for seed, row in trial.items()]
        print("kills/min" if key == "kills" else key, summarize(delta))
    delays = sorted(
        int(item.split(":")[2]) / 1000
        for row in trial.values()
        for item in row["fits"].split()
    )
    if delays:
        print(
            "fits, median, p95, max ms",
            len(delays),
            median(delays),
            delays[math.ceil(0.95 * len(delays)) - 1],
            max(delays),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=40)
    parser.add_argument("triples", nargs="+")
    args = parser.parse_args()
    compare(args.triples, args.seconds)

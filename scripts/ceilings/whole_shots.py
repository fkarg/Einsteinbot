"""Summarize paired launch outcomes from whole_launch.rs across disjoint panels."""

import csv
import sys
from pathlib import Path
from statistics import mean, median, stdev


def summarize(rows, panels):
    selected = [r for r in rows if r["panel"] in panels]
    assert set(panels) == {r["panel"] for r in selected}
    by_arm = {
        arm: {r["seed"]: r for r in selected if r["arm"] == arm}
        for arm in ("fixed", "refined")
    }
    control = by_arm["fixed"]
    trial = by_arm["refined"]
    assert trial.keys() == control.keys() and len(selected) == 2 * len(control)
    for name, metric in [
        ("launches", lambda r: int(r["shots"])),
        ("hits", lambda r: int(r["hits"])),
        ("hit percentage", lambda r: 100 * int(r["hits"]) / int(r["shots"])),
    ]:
        gains = [metric(trial[k]) - metric(control[k]) for k in control]
        print(
            name,
            "median",
            median(gains),
            "mean",
            mean(gains),
            "SD",
            stdev(gains),
            "range",
            min(gains),
            max(gains),
        )


if __name__ == "__main__":
    with Path(sys.argv[1]).open() as f:
        summarize(csv.DictReader(f), sys.argv[2:])

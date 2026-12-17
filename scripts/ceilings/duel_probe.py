"""Summarize paired blind-opening probes. Each layout counts once across budgets."""

import csv
import sys
from pathlib import Path
from statistics import mean, median

from duel_summary import paired


def summarize(rows):
    panels = {}
    for r in rows:
        workers = len(r["cores"].split(","))
        pair = panels.setdefault(workers, {}).setdefault(r["seed"], {})
        assert r["arm"] not in pair
        pair[r["arm"]] = r
    results = []
    for workers, panel in sorted(panels.items()):
        print(workers, "CPUs", len(panel), "layouts")
        for arm in ("base", "probe"):
            games = [p[arm] for p in panel.values()]
            print(
                arm,
                "first speeds",
                [float(g["first_speed"]) for g in games],
                "median second launch delay",
                median(float(g["second_ms"]) for g in games),
                "first 15s kills",
                sum(int(g["opening"]) for g in games),
                "kills",
                sum(int(g["kills"]) for g in games),
                "rival",
                sum(int(g["rival"]) for g in games),
            )
        deltas = {}
        seconds = []
        for seed, pair in panel.items():
            a, b = pair["base"], pair["probe"]
            assert a["seat"] == b["seat"] and a["seconds"] == b["seconds"]
            deltas[seed] = (int(b["kills"]) - int(a["kills"])) * 60 / int(a["seconds"])
            seconds.append(int(b["second_ms"]) - int(a["second_ms"]))
        print("second launch ms", paired(seconds))
        print("kills/min", paired(list(deltas.values())))
        results.append(deltas)
    assert all(p.keys() == results[0].keys() for p in results)
    print("by seed", paired([mean(p[seed] for p in results) for seed in results[0]]))


if __name__ == "__main__":
    with Path(sys.argv[1]).open() as f:
        summarize(csv.DictReader(f))

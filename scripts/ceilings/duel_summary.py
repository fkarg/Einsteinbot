"""Summarize paired live rates and one-shot counterfactuals."""

import csv
import json
import random
import statistics as s
import sys
from pathlib import Path


def paired(values):
    rng = random.Random(42)
    boot = [s.median(rng.choices(values, k=len(values))) for _ in range(10000)]
    return {
        "median": s.median(values),
        "mean": s.mean(values),
        "sd": s.stdev(values),
        "wins": sum(x > 0 for x in values),
        "ties": values.count(0),
        "extremes": (min(values), max(values)),
        "interval": s.quantiles(boot, n=40)[::38],
    }


def live(rows):
    panels = {}
    for campaign in ("pilot", "wide"):
        panel = {}
        for arm in ("base", "fast"):
            games = [r for r in rows if r["campaign"] == campaign and r["arm"] == arm]
            panel[arm] = {int(d["seed"]): d for d in games}
            assert len(panel[arm]) == len(games) == 12

            def weighted(field, count, games=games):
                return sum(
                    float(row[field] or 0) * int(row[count]) for row in games
                ) / sum(int(row[count]) for row in games)

            print(
                campaign,
                arm,
                "duel margin",
                paired(
                    [
                        (int(d["kills"]) - int(d["rival"])) * 60 / int(d["seconds"])
                        for d in games
                    ]
                ),
            )
            print(
                "speed / rival speed / predicted flight / wait / time to fire",
                weighted("speed", "shots"),
                weighted("rivalspeed", "rivalshots"),
                weighted("hit_flight", "predicted_hits"),
                weighted("hit_wait", "predicted_hits"),
                weighted("to_fire_ms", "recorded"),
            )
        assert panel["base"].keys() == panel["fast"].keys()
        panels[campaign] = {
            k: (int(panel["fast"][k]["kills"]) - int(v["kills"]))
            * 60
            / int(v["seconds"])
            for k, v in sorted(panel["base"].items())
        }
        print(campaign, paired(list(panels[campaign].values())))
    print(
        "both by layout",
        paired([(v + panels["wide"][k]) / 2 for k, v in panels["pilot"].items()]),
    )


def replay(rows):
    for arm in ("base", "fast"):
        for phase in ("round", "first", "later"):
            group = [
                r
                for r in rows
                if r["arm"] == arm
                and (
                    r["index"] == 0
                    if phase == "round"
                    else r["first"] == (phase == "first")
                )
            ]
            print(
                arm,
                phase,
                len(group),
                "original hits",
                sum(r["selected"]["hit"] for r in group),
                "below floor",
                sum(r["selected"]["v"] < 15 for r in group),
                "can afford floor",
                sum(r["selected"]["v"] < 15 and r["balance"] >= 15 for r in group),
            )
            for key in ("floor", "fastest"):
                swaps = [(r["selected"], r[key]) for r in group if r[key]]
                print(
                    key,
                    len(swaps),
                    "hits before / after",
                    sum(a["hit"] for a, b in swaps),
                    sum(b["hit"] for a, b in swaps),
                    "extra speed",
                    sum(b["v"] - a["v"] for a, b in swaps),
                    "ticks saved on successes",
                    sum(
                        a["ticks"] + a["wait"] - b["ticks"]
                        for a, b in swaps
                        if a["hit"] and b["hit"]
                    ),
                )


if __name__ == "__main__":
    with Path(__file__).with_name("duel.csv").open() as f:
        live(list(csv.DictReader(f)))
    if len(sys.argv) > 1:
        replay(list(map(json.loads, Path(sys.argv[1]).read_text().splitlines())))

"""Summarize the 26 frozen menu replays and their sensitivity to search time."""

import argparse
import json
from pathlib import Path
from statistics import mean, median, stdev

from energy import schedule, slots_for

ARMS = ("fit", "truth", "fit_dense", "truth_dense")


def hit(command):
    return int(bool(command and command["actual_victim"] is not None))


def profile(values):
    return tuple(round(f(values), 2) for f in (median, mean, stdev, min, max))


def difference(values):
    a, b, c, d = zip(*values)
    for x, y in [(b, a), (c, a), (d, b), (d, c)]:
        delta = [i - j for i, j in zip(x, y)]
        print(profile(delta), sum(i > 0 for i in delta), delta.count(0))
    print("interaction", profile([w - z - y + x for x, y, z, w in values]))


def intercepts(game, rows, arm, delay, choice_only, grace):
    # Use one common start tick per dispatch. Give each decision a free
    # worker, but charge its own wall time. Merge simultaneous completions.
    merged = {}
    for row in rows:
        result = row["arms"][arm]
        lag = 3 if not delay else max(1, round(result["us"] * 0.00006))
        if choice_only:
            row = dict(row, arms={arm: dict(result, menu=[])})
        for time, life, supply, menu in slots_for(game, [row], arm, lag, grace=grace):
            existing = merged.setdefault(time, (time, life, supply, {}))[3]
            for key, v in menu.items():
                existing[key] = min(v, existing.get(key, v))
    return schedule([merged[t] for t in sorted(merged)])


def restrict(row, mode):
    """Offer replacements only on fitted 8° dispatches with a chosen shot."""
    result = row["arms"]["fit"]
    choice = result["choice"]
    menu = [h for h in result["menu"] if choice and h["v"] <= row["energy"]]
    if mode == "equal":
        menu = [h for h in menu if h["v"] <= choice["v"]]
    if mode in ("same", "fastsame"):
        menu = [h for h in menu if h["victim"] == choice["victim"]]
    if mode == "fastsame":
        if menu:
            fastest = min(menu, key=lambda h: (h["ticks"], h["v"]))
            if fastest["ticks"] < choice["ticks"]:
                choice = fastest
        menu = []
    return dict(row, arms={"fit": dict(result, menu=menu, choice=choice)})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("menus", type=Path)
    parser.add_argument("ledger", type=Path)
    args = parser.parse_args()
    games = json.loads(args.ledger.read_text())
    panel = []
    for i, g in enumerate(games):
        g["lives"] = {int(k): v for k, v in g["lives"].items()}
        g["wins"] = set(map(tuple, g["wins"]))
        rows = [
            json.loads(line)
            for line in (args.menus / f"{i}.jsonl").read_text().splitlines()
        ]
        assert all((r["fitted"] or 0) <= r["paths"] for r in rows)
        panel.append(rows)
    all_rows = [r for rows in panel for r in rows]
    for arm in ARMS:
        decisions = [r["arms"][arm] for r in all_rows]
        times = sorted(d["us"] / 1000 for d in decisions)
        print(
            arm,
            "launch, hit, median ms, p90",
            sum(d["choice"] is not None for d in decisions),
            sum(hit(d["choice"]) for d in decisions),
            median(times),
            times[int(0.9 * len(times))],
        )
    for lo, hi in [
        (0, 15),
        (15, 30),
        (30, 60),
        (60, 96),
        (96, 128),
        (128, 10000),
        (0, 10000),
    ]:
        selected = [[r for r in rows if lo <= r["paths"] < hi] for rows in panel]
        values = [
            [sum(hit(r["arms"][a]["choice"]) for r in rows) for a in ARMS]
            for rows in selected
        ]
        print(lo, hi, sum(map(len, selected)), list(map(sum, zip(*values))))
        if hi == 10000 and lo == 0:
            difference(values)
    for threshold in (0, 15, 30, 60, 96, 128):
        gains = [
            sum(
                hit(r["arms"]["truth"]["choice"]) - hit(r["arms"]["fit"]["choice"])
                for r in rows
                if r["paths"] >= threshold
            )
            for rows in panel
        ]
        print(threshold, "switch", profile(gains))
    for grace in (0, 12):
        for mode in ("equal", "same", "fastsame"):
            gains = [
                intercepts(
                    g, [restrict(r, mode) for r in rows], "fit", True, False, grace
                )
                - intercepts(g, rows, "fit", True, True, grace)
                for g, rows in zip(games, panel)
            ]
            print(mode, grace, profile(gains), sum(x > 0 for x in gains))
    for delay in (False, True):
        for choice in (False, True):
            for grace in (0, 12):
                values = [
                    [intercepts(g, rows, a, delay, choice, grace) for a in ARMS]
                    for g, rows in zip(games, panel)
                ]
                if not delay and not choice:
                    key = "relaxed" if grace else "best"
                    assert values == [
                        [g["schedules"][a + ".3"][key] for a in ARMS] for g in games
                    ]
                print(
                    "delay",
                    delay,
                    "choice only",
                    choice,
                    "grace",
                    grace,
                    list(map(median, zip(*values))),
                )
                difference(values)


if __name__ == "__main__":
    main()

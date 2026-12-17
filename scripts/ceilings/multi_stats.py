"""Measure confirmation and reranking separately, paired by layout."""

import json
import statistics as s
import sys
from pathlib import Path


def choose(choices, witnesses):
    """Prefer strict improvements, with the original first in ties."""
    v, ticks, predicted = choices[0]
    victim = predicted[0]
    if victim is None:
        return 0
    return max(
        (
            i
            for i, (speed, t, p) in enumerate(choices)
            if speed <= v and t <= ticks and p[0] == victim
        ),
        key=lambda i: sum(choices[i][2][w] == victim for w in witnesses),
    )


def hit(r, i):
    return int(r["actual"][i][0] is not None)


def evaluate(games, witnesses, expanded):
    changes = []
    switched = won = lost = 0
    costs = []
    confirm = [[0, 0], [0, 0]]
    saved = 0
    for g in games:
        delta = 0
        for r in g:
            if "choices" not in r or r["predicted"] is None:
                continue
            opts = r["choices"] if expanded else r["choices"][: r["menu"]]
            assert opts[0][2][0] == r["predicted"]
            agreement = all(opts[0][2][w] == r["predicted"] for w in witnesses)
            confirmed = confirm[int(agreement)]
            confirmed[0] += hit(r, 0)
            confirmed[1] += 1
            j = choose(opts, witnesses)
            d = hit(r, j) - hit(r, 0)
            switched += j != 0
            won += d > 0
            lost += d < 0
            saved += opts[0][0] - opts[j][0]
            delta += d
            # Reuse the primary's hit verification on the original shot.
            us = sum(r["cost_us"][w] for w in witnesses)
            if not agreement:
                for i in range(1, len(opts)):
                    us += r["cost_us"][4 * i]
                    if opts[i][2][0] == r["predicted"] and opts[i][1] <= opts[0][1]:
                        us += sum(r["cost_us"][4 * i + w] for w in witnesses)
            costs.append(us)
        changes.append(delta)
    print(
        witnesses,
        "expanded" if expanded else "top",
        confirm,
        "changed recover lost saved",
        switched,
        won,
        lost,
        saved,
        "median mean sd min max w/t/l",
        s.median(changes),
        round(s.mean(changes), 3),
        round(s.stdev(changes), 3),
        min(changes),
        max(changes),
        sum(x > 0 for x in changes),
        changes.count(0),
        sum(x < 0 for x in changes),
        "us p50,p90",
        s.median(costs),
        s.quantiles(costs, n=10)[8],
    )


def split_by_duration(groups):
    for lo, hi in [(0, 40), (40, 80), (80, 2001), (0, 2001)]:
        paired = []
        hits = [0, 0]
        counts = [0, 0]
        for rows in groups:
            samples = [[], []]
            for r in rows:
                if r.get("predicted") is None:
                    continue
                _, ticks, predictions = r["choices"][0]
                if lo <= ticks < hi:
                    i = int(predictions[0] == predictions[1])
                    samples[i].append(hit(r, 0))
                    hits[i] += hit(r, 0)
                    counts[i] += 1
            if all(samples):
                paired.append(s.mean(samples[1]) - s.mean(samples[0]))
        print(
            "flight",
            lo,
            hi,
            hits,
            counts,
            "layouts",
            len(paired),
            s.median(paired) if paired else None,
            sum(x > 0 for x in paired),
            sum(x < 0 for x in paired),
        )


if __name__ == "__main__":
    games = [
        list(map(json.loads, p.read_text().splitlines()))
        for p in Path(sys.argv[1]).glob("*.jsonl")
    ]
    for phase in ((8, 15, 30), (8,), (15,), (30,), (60,)):
        subset = [[r for r in g if r["n"] in phase] for g in games]
        rows = [r for g in subset for r in g if "choices" in r]
        print(
            phase,
            "games decisions commands hits search_us",
            len(games),
            sum(map(len, subset)),
            len(rows),
            sum(hit(r, 0) for r in rows),
            s.median(r["search_us"] for r in rows),
        )
        if phase == (8, 15, 30):
            split_by_duration(subset)
        for w in ((1,), (2,), (3,), (1, 2, 3)):
            for expand in (False, True):
                evaluate(subset, w, expand)

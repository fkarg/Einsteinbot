"""Summarize frozen sparse decisions, optionally checking recorded life deadlines."""

import json
import statistics as s
import sys
from pathlib import Path

from energy import schedule


def reachable_count(game, rows, arm, fixed_lag):
    """Deduplicate reachable lives, then enforce energy with the existing DP."""
    own = str(game["own"])
    slots = {}
    for row in rows:
        choice = row[arm]["choice"]
        if not choice or choice["hit"] is None:
            continue
        victim = str(choice["hit"])
        index = row["score"][victim][1]
        life = row["score"][own][1]
        lag = fixed_lag or max(1, round(row[arm]["ms"] * 0.06))
        launch = round((row["clock"] - game["start"]) * 0.06) + max(lag, choice["wait"])

        def deadline(player, n):
            deaths = game["lives"][player]
            return deaths[n] if n < len(deaths) else 2399

        if launch > deadline(own, life) or launch + choice["ticks"] - 1 > deadline(
            victim, index
        ):
            continue
        since = game["lives"][own][life - 1] + 1 if life else 0
        if launch < since:
            continue
        reset_seq = game["bal"][life - 1][0] if life else -1
        supply = (
            20
            + (launch - since) / 15
            + sum(r for seq, k, r in game["rewards"] if seq > reset_seq and k < launch)
        )
        menu = slots.setdefault(launch, (launch, life, supply, {}))[3]
        key = (victim, index)
        menu[key] = min(menu.get(key, choice["v"]), choice["v"])
    return schedule([slots[t] for t in sorted(slots)])


def describe(changes):
    return [
        s.median(changes),
        round(s.mean(changes), 2),
        round(s.stdev(changes), 2),
        sum(x > 0 for x in changes),
        changes.count(0),
        min(changes),
        max(changes),
    ]


def summary(directory, games):
    files = sorted(Path(directory).glob("*.jsonl"), key=lambda f: int(f.stem))
    if games:
        assert len(files) == len(games)
    rows = []
    for i, f in enumerate(files):
        assert int(f.stem) == i
        rows.append([json.loads(line) for line in f.read_text().splitlines()])
    for ns in ((8, 15, 30), (8, 15), (30,), (60,), (8, 15, 30, 60)):
        sample = [[r for r in v if r["n"] in ns] for v in rows]
        flat = [r for g in sample for r in g]
        print(
            "layouts",
            len(sample),
            "prefixes",
            ns,
            "requests",
            len(flat),
            "inferred wait",
            sum(not r["outlook"] for r in flat),
        )

        def hit(r, k):
            return (r[k]["choice"] or {}).get("hit") is not None

        def reachable(arm, lag, sample=sample):
            return [reachable_count(g, seq, arm, lag) for g, seq in zip(games, sample)]

        for a in ("base", "screen", "secant", "rescue", "fine"):
            d = [sum(hit(r, a) - hit(r, "base") for r in g) for g in sample]
            c = [r[a]["cpu"] for r in flat]
            fired = [r[a]["choice"] for r in flat if r[a]["choice"]]
            print(
                a,
                sum(hit(r, a) for r in flat),
                len(fired),
                "Δ",
                describe(d),
                "CPU ms",
                *[
                    round(x, 2)
                    for x in (s.median(c), s.mean(c), s.quantiles(c, n=10)[-1])
                ],
                "velocity",
                sum(x["v"] for x in fired),
                "flips",
                sum(hit(r, a) and not hit(r, "base") for r in flat),
                sum(not hit(r, a) and hit(r, "base") for r in flat),
            )
            if games:
                actual = reachable(a, None)
                print(
                    "timely at 3 ticks / measured",
                    sum(reachable(a, 3)),
                    sum(actual),
                    "Δ measured",
                    describe([x - y for x, y in zip(actual, reachable("base", None))]),
                )


if __name__ == "__main__":
    summary(
        sys.argv[1],
        json.loads(Path(sys.argv[2]).read_text()) if len(sys.argv) > 2 else None,
    )

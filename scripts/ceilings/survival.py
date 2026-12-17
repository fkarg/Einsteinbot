"""Estimate competing deaths from the 26 Jolly games in docs/evidence-survival.md."""

import argparse
import json
import math
import sqlite3
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path
from statistics import mean, median, stdev

from menus import intercepts

WIDTH = 15
HORIZON = 120
PRICE = 0.045  # 413 deliberate kills / 9,244 energy in the first 18 games.


def xy(point):
    return point["x"], point["y"]


def rival_ray(shot, target, now):
    """Straight-line threat with a 15 degree tolerance. Ignore gravity here."""
    x, y = xy(shot["launch"])
    dx, dy = target[0] - x, target[1] - y
    theta = math.radians(shot["angle_degrees"])
    distance = math.hypot(dx, dy)
    travel = (now - shot["begun_ms"]) * 0.06 * shot["velocity"]
    return 0 <= travel < distance and dx * math.cos(theta) - dy * math.sin(
        theta
    ) >= distance * math.cos(math.radians(15))


def features(row, state, victim):
    target = xy(state["player_positions"][str(victim)])
    now = state["clock_ms"]
    rivals = set(state["player_positions"]) - {str(victim), str(state["own_id"])}
    distances = []
    ready = False
    for p in rivals:
        distance = math.dist(xy(state["player_positions"][p]), target)
        distances.append(distance)
        power, when = state["players"]["known"][p]
        ready |= distance <= 45 * (power + max(0, now - when) * 0.004)
    incoming = any(
        str(s["player_id"]) in rivals
        and s["velocity"] > 3
        and rival_ray(s, target, now)
        for s in state["in_flight"]
    )
    return (row["fitted"] or 0) < 96, min(distances) < 500, incoming, ready


def follow(game, state, victim, step):
    """Exposure in steps, then event flag. Our kill and round end censor."""
    p = str(victim)
    n = state["players"]["score"][p][1]
    ends = game["lives"][p]
    if n == len(ends):
        return 2399 - step, False
    return ends[n] - step, [victim, n] not in game["wins"]


def segments(wait):
    for start in range(0, min(wait, HORIZON), WIDTH):
        yield start // WIDTH, min(wait - start, WIDTH)


def fit(train):
    # Piecewise exponential competing-death rate, shrinking sparse strata to their parents.
    events = Counter()
    ticks = Counter()
    for x, (wait, event) in train:
        for i, width in segments(wait):
            for depth in range(len(x) + 1):
                key = x[:depth], i
                events[key] += event and wait == i * WIDTH + width
                ticks[key] += width

    def rate(x, i):
        i = min(i, HORIZON // WIDTH - 1)
        h = (events[(), i] + 0.5) / (ticks[(), i] + WIDTH)
        for depth in range(1, len(x) + 1):
            key = x[:depth], i
            h = (events[key] + h * 30 * WIDTH) / (ticks[key] + 30 * WIDTH)
        return h

    return rate


def loss(rate, x, outcome):
    wait, event = outcome
    # Negative log likelihood up to a constant for this censored observation.
    return sum(
        rate(x, i) * width
        - (math.log(rate(x, i)) if event and wait == i * WIDTH + width else 0)
        for i, width in segments(wait)
    )


def curve(rate, x):
    def predict(t):
        exposure = sum(rate(x, i) * width for i, width in segments(t))
        return math.exp(-exposure - rate(x, HORIZON // WIDTH - 1) * max(0, t - HORIZON))

    return predict


def launch(c, lag, balance):
    if "wait" in c:
        return max(lag, c["wait"])
    if balance >= c["v"]:
        return lag
    return max(lag, math.ceil((c["v"] - balance) * 15 - 1e-8))


def choose(base, menu, survive, lag, energy, mode, balance=math.inf):
    """Use only the predicted hit, cost and competing-death model."""

    def arrival(c):
        return launch(c, lag, balance) + c["ticks"] - 1

    def value(c):
        cost = c["v"] - base["v"]
        return survive[c["victim"]](arrival(c)) - PRICE * (
            cost if mode == "save" else max(0, cost)
        )

    options = [base]
    for h in menu:
        if h["v"] > energy:
            continue
        if mode == "save":
            if h["v"] < base["v"] and h["victim"] == base["victim"]:
                options.append(h)
            continue
        if arrival(h) >= arrival(base):
            continue
        if mode in ("same", "fast") and h["victim"] != base["victim"]:
            continue
        if mode == "cheap" and h["v"] > base["v"]:
            continue
        options.append(h)
    if mode == "fast":
        return min(options, key=lambda c: (arrival(c), c["v"]))
    return max(options, key=value)


def bounds(life, old, new):
    """Joint score bounds under competing deadlines hidden by Einsteinbot kills."""

    def score(shot):
        p, t = shot
        if p is None:
            return 0, 0
        wait, event = life[p]
        return int(t <= wait), int(t <= wait or not event)

    if old == new:
        return 0, 0
    a, b = score(old)
    c, d = score(new)
    low, high = c - b, d - a
    if old[0] == new[0]:
        if old[1] < new[1]:
            high = min(0, high)
        else:
            low = max(0, low)
    return low, high


def read(dbfile, menus, game):
    with closing(
        sqlite3.connect(dbfile.resolve().as_uri() + "?mode=ro", uri=True)
    ) as db:
        states = {
            seq: json.loads(j)["bot_state"]
            for seq, j in db.execute(
                "SELECT sequence,data_json FROM diagnostics WHERE capture_id=2 AND kind='target_decision'"
            )
        }
        positions = defaultdict(list)
        for (j,) in db.execute(
            "SELECT event_json FROM events WHERE capture_id=2 AND event_type='player_position' ORDER BY sequence"
        ):
            e = json.loads(j)["event"]
            arr = positions[str(e["player_id"])]
            if not arr or arr[-1] != xy(e):
                arr.append(xy(e))
    for row in map(json.loads, menus.read_text().splitlines()):
        state = states[row["seq"]]
        assert (
            row["clock"] == state["clock_ms"]
            and state["own_id"] == row["own"] == game["own"]
        )
        step = round((row["clock"] - game["start"]) * 0.06)
        power, when = state["players"]["known"][str(state["own_id"])]
        row["balance"] = power + max(0, state["clock_ms"] - when) * 0.004
        x = {}
        life = {}
        for p, point in state["player_positions"].items():
            idx = state["players"]["score"][p][1]
            assert math.dist(positions[p][idx], xy(point)) < 0.1
            if int(p) != row["own"]:
                x[int(p)] = features(row, state, int(p))
            life[int(p)] = follow(game, state, int(p), step)
        yield row, step, x, life


def outcome(c, lag, remaining, until_death=math.inf):
    if lag > until_death:
        return None, lag

    t = lag + c["actual_ticks"] - 1
    return (c["actual_victim"] if t <= remaining else None), t


def label(shot, life, grace):
    p, t = shot
    return int(p is not None and t <= life[p][0] + grace * (not life[p][1]))


def restrict_by_outcome(row, life, remaining, grace, mode):
    """Hindsight decomposition only. Never used as a model feature."""
    result = row["arms"]["fit"]
    c = result["choice"]
    if not c:
        return dict(row, arms={"fit": dict(result, menu=[])})
    lag = max(1, round(result["us"] * 0.00006))
    old = outcome(c, lag, remaining)
    eligible = label(old, life, grace)
    menu = []
    for h in result["menu"]:
        if h["v"] > min(c["v"], row["energy"]):
            continue
        same = h["actual_victim"] == old[0]
        if (mode == "save" and eligible and same) or (mode == "miss" and not eligible):
            menu.append(h)
        elif mode == "swap" and eligible and not same:
            menu.append(dict(h, v=c["v"]))
        elif (mode == "faster" and h["ticks"] < c["ticks"]) or mode == "all":
            menu.append(h)
    return dict(row, arms={"fit": dict(result, menu=menu)})


def decomposition(games, groups):
    for grace in (0, 12):
        gains = defaultdict(list)
        for g, rows in zip(games, groups):
            g = dict(
                g,
                lives={int(k): v for k, v in g["lives"].items()},
                wins=set(map(tuple, g["wins"])),
            )
            base = intercepts(g, [r for r, *_ in rows], "fit", True, True, grace)
            for mode in ("save", "miss", "swap", "faster", "all"):
                subset = [
                    restrict_by_outcome(r, l, 2399 - t, grace, mode)
                    for r, t, _, l in rows
                ]
                gains[mode].append(
                    intercepts(g, subset, "fit", True, False, grace) - base
                )
        for mode, d in gains.items():
            print("Hindsight", grace, mode, median(d), sum(d), sum(x > 0 for x in d), d)


def compare(rows, rate, arm, mode, recharge):
    counts = Counter()
    for row, step, x, life in rows:
        result = row["arms"][arm]
        base = result["choice"]
        if not base or base["victim"] is None:
            continue
        lag = max(1, round(result["us"] * 0.00006))
        balance = row["balance"] if recharge else math.inf
        if lag > life[row["own"]][0]:
            continue
        counts["n"] += 1
        counts["need_charge"] += launch(base, lag, row["balance"]) > lag

        remaining = 2399 - step
        death = life[row["own"]][0]
        old = outcome(base, launch(base, lag, balance), remaining, death)
        if mode == "fast":
            # Evaluation only. Could paying more recover an otherwise lost shot?
            expensive = [
                bounds(life, old, outcome(h, launch(h, lag, balance), remaining, death))
                for h in result["menu"]
                if h["victim"] == base["victim"]
                and launch(h, lag, balance) + h["ticks"]
                < launch(base, lag, balance) + base["ticks"]
                and base["v"] < h["v"] <= row["energy"]
            ]
            counts["extra_cost"] += bool(expensive)
            counts["guaranteed_recovery"] += any(lo > 0 for lo, _ in expensive)
            counts["possible_recovery"] += any(hi > 0 for _, hi in expensive)
        curves = {p: curve(rate, feat) for p, feat in x.items()}
        alt = choose(base, result["menu"], curves, lag, row["energy"], mode, balance)
        if alt == base:
            continue
        counts["changed"] += 1
        counts["energy"] += alt["v"] - base["v"]
        counts["geom"] += int(alt["actual_victim"] is not None) - int(
            base["actual_victim"] is not None
        )
        new = outcome(alt, launch(alt, lag, balance), remaining, death)
        low, high = bounds(life, old, new)
        counts["low"] += low
        counts["high"] += high
        counts["won"] += low > 0
        counts["lost"] += high < 0
        counts["beat_by_rival"] += low == -1 and high == -1 and new[0] is not None
        for grace in [0, 12]:
            counts[grace] += label(new, life, grace) - label(old, life, grace)
    return counts


def report(rows, rate, live):
    losses = []
    for group in rows:
        choices = [
            (x[p], life[p]) for _, _, x, life in group for p in x if life[p][0] > 0
        ]
        losses.append(
            [mean(loss(rate, z[:k], y) for z, y in choices) for k in range(5)]
        )
    print("Censored NLL by depth", list(map(mean, zip(*losses))))
    delta = [a[-1] - a[1] for a in losses]
    print(
        "Full minus phase",
        median(delta),
        mean(delta),
        stdev(delta),
        sum(v < 0 for v in delta),
    )
    for arm in ["fit"] if live else ["fit", "fit_dense"]:
        for recharge in [True] if live else [False, True]:
            for mode in ("fast", "same", "cost", "cheap", "save"):
                groups = [compare(g, rate, arm, mode, recharge) for g in rows]
                totals = Counter()
                for counts in groups:
                    totals.update(counts)
                d = [c[0] for c in groups]
                print(
                    arm, recharge, mode, dict(totals), median(d), mean(d), stdev(d), d
                )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", type=Path)
    parser.add_argument("menus", type=Path)
    parser.add_argument("ledger", type=Path)
    args = parser.parse_args()
    games = json.loads(args.ledger.read_text())
    assert [g["seed"] for g in games] == [
        *range(517101, 517119),
        *range(518201, 518209),
    ]
    groups = [
        list(read(args.captures / f"{i}.db", args.menus / f"{i}.jsonl", g))
        for i, g in enumerate(games)
    ]
    live = "fit_dense" not in groups[0][0][0]["arms"]
    for train, test in ((groups[:18], groups[18:]), (groups[18:], groups[:18])):
        print("Train/test layouts", len(train), len(test))
        rate = fit((x[p], life[p]) for g in train for _, _, x, life in g for p in x)
        report(test, rate, live)
    if not live:
        decomposition(games, groups)


if __name__ == "__main__":
    main()

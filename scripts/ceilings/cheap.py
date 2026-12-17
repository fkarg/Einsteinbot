"""Cheaper same-target swaps at recorded paid launches. See docs/native-cheap.md."""

import argparse
import json
import sqlite3
from collections import Counter
from contextlib import closing
from pathlib import Path
from statistics import mean, median, stdev


def choose(base, menu, search, slack):
    """Minimize energy subject to the live wait and predicted arrival constraints."""

    def impact(hit):
        return max(search, hit["wait"]) + hit["ticks"]

    return min(
        [base]
        + [
            h
            for h in menu
            if h["victim"] == base["victim"]
            and h["v"] < base["v"]
            and impact(h) <= impact(base) + slack
        ],
        key=lambda h: (h["v"], impact(h)),
    )


def launches(game, captures, menus):
    """Link each recorded shot to the most recent matching decision since the previous launch."""
    pending = {}
    with closing(
        sqlite3.connect(captures.resolve().as_uri() + "?mode=ro", uri=True)
    ) as db:
        records = {
            s + 1: json.loads(j)
            for s, j in db.execute(
                "SELECT sequence,data_json FROM diagnostics WHERE capture_id=2 AND kind='shot_fired'"
            )
        }
        states = {
            s: json.loads(j)
            for s, j in db.execute(
                "SELECT sequence,data_json FROM diagnostics WHERE capture_id=2 AND kind='target_decision'"
            )
        }
    decisions = iter(map(json.loads, menus.read_text().splitlines()))
    row = next(decisions, None)
    for seq, ms, speed, _ in game["launches"]:
        shot = records[seq]
        assert shot["record"]["velocity"] == speed
        while row and row["seq"] < seq:
            c = row["arms"]["fit"]["choice"]
            if c:
                pending[c["v"], round(c["a"], 3)] = row
            row = next(decisions, None)
        selected = pending.get((speed, round(shot["angle_degrees"], 3)))
        pending.clear()
        if selected is None:
            continue
        record = states[selected["seq"]]
        state = record["bot_state"]
        assert (
            selected["clock"] == state["clock_ms"]
            and selected["own"] == game["own"] == state["own_id"]
        )
        life = {int(p): v[1] for p, v in state["players"]["score"].items()}
        own = life[game["own"]]
        if own != sum(event < seq for event, *_ in game["bal"]):
            continue
        arm = selected["arms"]["fit"]
        search = max(1, round(arm["us"] * 0.00006))
        tick = round(ms * 0.06) - 1
        menu = [
            h
            for h in record["decision"]["top_hits"]
            if (h.get("victim_doom") or 0) < 0.04
        ]
        for c, h in zip(arm["menu"], menu, strict=True):
            assert (
                c["a"] == h["angle_degrees"]
                and c["v"] == h["velocity"]
                and c["victim"] == h["victim"]
            )
            c["p"] = h["model_probability"] or 0.0
            c["miss"] = h["miss_distance"]
        held = max(
            0,
            min(
                int(selected["firing"]["held_ms"] * 0.06),
                tick + 1 - round((selected["clock"] - game["start"]) * 0.06) - search,
            ),
        )
        # Do not advance before a reward that helped pay for this launch.
        for event, when, _ in reversed(game["rewards"]):
            if event < seq:
                held = min(held, max(0, tick - when - 1))
                break
        yield own, tick, search, held, life, arm["choice"], arm["menu"]


def replay(game, rows, slack, grace=0, carry=True, screen=False, shift=0):
    """Reclaim up to actual held time at four energy per second. Keep command slots fixed."""
    stats = Counter()
    wins = set(map(tuple, game["wins"]))
    old, new = set(), set()
    previous = None
    balance = 0
    for i, (own, tick, search, held, life, base, menu) in enumerate(rows):
        if own != previous:
            previous = own
            balance = 0
        if screen:
            menu = [h for h in menu if h["p"] >= 0.90 and h["miss"] <= 1.0]
        alt = choose(base, menu, search, slack)
        saved = base["v"] - alt["v"]
        immediate = min(
            held, saved * 15, max(0, base["wait"] - max(search, alt["wait"]))
        )
        available = balance if carry else 0
        advance = min(held, immediate + available * 15, max(0, base["wait"] - search))
        stats["later_ticks"] += advance - immediate
        stats["later"] += advance > immediate
        stats["n"] += 1
        stats["changed"] += saved > 0
        stats["saved"] += saved
        if saved:
            # Diagnostic only. Do not select a shot using future waits.
            if any(
                later_life == own and wait > 0 and c["wait"] > lag
                for later_life, _, lag, wait, _, c, _ in rows[i + 1 :]
            ):
                stats["reusable"] += 1
                stats["reusable_energy"] += saved
            stats["geom_lost"] += (
                base["actual_victim"] is not None
                and alt["actual_victim"] != base["actual_victim"]
            )
            stats["geom_kept"] += (
                base["actual_victim"] is not None
                and alt["actual_victim"] == base["actual_victim"]
            )
        stats["geom"] += int(alt["actual_victim"] is not None) - int(
            base["actual_victim"] is not None
        )
        tick -= shift
        balance += saved
        for c, t, bucket in ((base, tick, old), (alt, tick - advance, new)):
            p = c["actual_victim"]
            if p is None or p == game.get("own"):
                continue
            key = p, life[p]
            deaths = game["lives"][str(p)]
            end = deaths[key[1]] if key[1] < len(deaths) else 2399
            if key in wins:
                end = min(2399, end + grace)
            if t + c["actual_ticks"] - 1 <= end:
                bucket.add(key)
    stats["original"] = len(old)
    stats["added"] = len(new - old)
    stats["lost"] = len(old - new)
    stats["gain"] = len(new) - len(old)
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", type=Path)
    parser.add_argument("menus", type=Path)
    parser.add_argument("ledger", type=Path)
    args = parser.parse_args()
    games = json.loads(args.ledger.read_text())
    panel = [
        (g, list(launches(g, args.captures / f"{i}.db", args.menus / f"{i}.jsonl")))
        for i, g in enumerate(games)
    ]
    for screen in [False, True]:
        for slack in [0, 3, 6, 12, 9999]:
            print("screen", screen, "slack", slack)
            for grace, carry, shift in [
                (0, False, 0),
                (0, True, 0),
                (0, True, 2),
                (12, False, 0),
                (12, True, 0),
                (2400, True, 0),
            ]:
                results = [
                    replay(g, rows, slack, grace, carry, screen, shift)
                    for g, rows in panel
                ]
                diff = [x["gain"] for x in results]
                totals = Counter()
                for r in results:
                    totals.update(r)
                print(
                    grace,
                    carry,
                    shift,
                    dict(totals),
                    median(diff),
                    round(mean(diff), 2),
                    round(stdev(diff), 2),
                    Counter(diff),
                )


if __name__ == "__main__":
    main()

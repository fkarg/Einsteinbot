"""Reconstruct the 40-second panel's ledger and score frozen-history schedules."""

import argparse
import json
import sqlite3
import sys
from bisect import bisect_left
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "harness"))
from metrics import referee


def ledger(directory):
    rows = referee(directory / "server.log")
    config = rows[0][1]
    assert float(config["rate"]) == 4 and int(config["roundtime"]) == 40
    (start,) = [int(r["wall_ms"]) for k, r in rows if k == "round_start"]
    kills = [r for k, r in rows if k == "kill"]
    with closing(
        sqlite3.connect(f"file:{directory}/einstein.sqlite3?mode=ro", uri=True)
    ) as db:
        events = [
            (s, t - start, json.loads(j)["event"])
            for s, t, j in db.execute("""
            SELECT sequence, timestamp_unix_ms, event_json FROM events
            WHERE capture_id=2 AND event_type IN
            ('own_id','player_position','shot_begin','own_energy') ORDER BY sequence""")
        ]
        plans = {
            s + 1: json.loads(j)["record"]["plan"]
            for s, j in db.execute("""
            SELECT sequence, data_json FROM diagnostics
            WHERE capture_id=2 AND kind='shot_fired'""")
        }
    (own,) = [e["player_id"] for s, t, e in events if e["type"] == "own_id"]

    # Free debris is the ten launches immediately preceding each respawn.
    debris = set()
    deaths = {}
    for i, (s, t, event) in enumerate(events):
        if event["type"] != "player_position" or i < 10:
            continue
        victim = event["player_id"]
        group = events[i - 10 : i]
        if all(
            e["type"] == "shot_begin"
            and e["player_id"] == victim
            and e["velocity"] == 3
            for _, _, e in group
        ):
            debris.update(seq for seq, _, _ in group)
            kill = kills[len(deaths)]
            assert victim == int(kill["victim"])
            deaths[s] = kill
    assert len(deaths) == len(kills)

    # Offset + completed ticks / 15 gives current energy. Launch tick estimates
    # are unnecessary since referee kill steps and event order fix all transfers.
    offset = defaultdict(lambda: 20.0)
    bal, rewards, launches, errors = [], [], [], []
    lives = defaultdict(list)
    wins = []
    ceiling = defaultdict(lambda: 20.0)
    for s, t, event in events:
        who = event["player_id"]
        if s in deaths:
            kill = deaths[s]
            killer = int(kill["killer"])
            step = int(kill["step"])
            lives[who].append(step)
            income = (step + 1) / 15
            amount = offset[who] + income
            assert amount >= -1e-8
            if who == own:
                bal.append((s, step, amount))
            if who != killer:
                offset[killer] += amount / 2
                ceiling[killer] += amount / 2
                assert ceiling[killer] + income < float(config["limit"])
                if killer == own:
                    wins.append((who, len(lives[who]) - 1))
                    rewards.append((s, step, amount / 2))
            assert ceiling[who] + income < float(config["limit"])
            ceiling[who] = offset[who] = 20 - income
        if event["type"] == "shot_begin" and s not in debris:
            v = event["velocity"]
            offset[who] -= v
            if who == own:
                launches.append((s, t, v, offset[who] + t * 0.004))
        if event["type"] == "own_energy":
            ticks = (event["energy"] - offset[own]) * 15
            assert abs(ticks - round(ticks)) < 1e-7
            errors.append(abs(ticks - t * 0.06))

    # Even all income with no spending stays below the cap in each life.
    assert max(ceiling.values()) + 160 < float(config["limit"])
    assert {s for s, *_ in launches} == set(plans)
    return {
        "seed": int(config["seed"]),
        "start": start,
        "own": own,
        "lives": lives,
        "wins": wins,
        "bal": bal,
        "launches": launches,
        "rewards": rewards,
        "terminal": offset[own] + 160,
        "replies": len(errors),
        "max_error": max(errors),
        "unknown": sum(p is None for p in plans.values()),
        "limited": [s for s, p in plans.items() if p and p["energy_limited"]],
    }


def schedule(slots, unlimited=False, greedy=False):
    """Maximize distinct opponent lives intercepted, at most one shot per slot.

    A state records kills and the already-covered lives that can recur. Among
    equivalent states only the lowest expenditure since our reset matters.
    """
    last = {key: t for t, _, _, menu in slots for key in menu}
    states = {(0, frozenset()): 0}
    previous = None
    for t, life, supply, menu in slots:
        updated = {}
        for (kills, covered), spent in states.items():
            if life != previous:
                spent = 0
            options = [
                (cost, key)
                for key, cost in menu.items()
                if key not in covered and (unlimited or spent + cost <= supply + 1e-8)
            ]
            if greedy and options:
                options = [min(options)]
            else:
                options.append((0, None))
            for cost, key in options:
                keep = frozenset(
                    k for k in covered | {key} if k is not None and last[k] > t
                )
                state = (kills + (key is not None), keep)
                used = 0 if unlimited else spent + cost
                if state not in updated or used < updated[state]:
                    updated[state] = used
        states = updated
        previous = life
    return max(k for k, _ in states)


def slots_for(game, rows, arm, lag, bonus=True, grace=0):
    lives = game["lives"]
    own = game["own"]
    slots = {}
    for row in rows:
        assert row["own"] == own
        step = round((row["clock"] - game["start"]) * 0.06)
        t = step + lag
        life = bisect_left(lives[own], step)
        if step < 0 or t >= 2400 or bisect_left(lives[own], t) != life:
            continue
        since = lives[own][life - 1] + 1 if life else 0
        reset_seq = game["bal"][life - 1][0] if life else -1
        supply = 20 + (t - since) / 15
        if bonus:
            supply += sum(
                r for seq, k, r in game["rewards"] if seq > reset_seq and k < t
            )
        _, _, _, menu = slots.setdefault(t, (t, life, supply, {}))
        result = row["arms"][arm]
        for hit in result["menu"] + ([result["choice"]] if result["choice"] else []):
            player = hit["actual_victim"]
            if player is None or player == own:
                continue
            index = bisect_left(lives[player], step)
            end = lives[player][index] if index < len(lives[player]) else 2399
            key = (player, index)
            if grace and key in game["wins"]:
                end = min(2399, end + grace)
            # The server integrates the first flight tick on the launch step.
            if t + hit["actual_ticks"] - 1 <= end:
                menu[key] = min(menu.get(key, hit["v"]), hit["v"])
    return [slots[t] for t in sorted(slots)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("games", nargs="+", type=Path)
    parser.add_argument(
        "--menus", type=Path, help="Directory with 0.jsonl, 1.jsonl, ... in game order"
    )
    parser.add_argument("--races", type=Path, help="Output from races.py")
    args = parser.parse_args()
    outcomes = {}
    if args.races:
        for row in json.loads(args.races.read_text()):
            outcomes[row["seed"], row["sequence"]] = row["actual"] not in (
                None,
                row["own"],
            )
    games = []
    for i, path in enumerate(args.games):
        game = ledger(path)
        if args.races:
            counts = Counter()
            failed_lives = set()
            for s, _, v, _ in game["launches"]:
                life = sum(seq < s for seq, _, _ in game["bal"])
                hit = outcomes[game["seed"], s]
                if s in game["limited"]:
                    counts["limited_after_miss"] += life in failed_lives
                    counts["limited_hits"] += hit
                if not hit:
                    failed_lives.add(life)
                    counts["miss_cost"] += v
                counts["kills"] += hit
            game["outcomes"] = counts
        if args.menus:
            rows = [
                json.loads(line)
                for line in (args.menus / f"{i}.jsonl").read_text().splitlines()
            ]
            game["schedules"] = {}
            for arm in rows[0]["arms"]:
                for lag in (0, 3, 6):
                    slots = slots_for(game, rows, arm, lag)
                    relaxed = slots_for(game, rows, arm, lag, grace=12)
                    game["schedules"][f"{arm}.{lag}"] = {
                        "relaxed": schedule(relaxed),
                        "relaxed_greedy": schedule(relaxed, greedy=True),
                        "greedy": schedule(slots, greedy=True),
                        "best": schedule(slots),
                        "free": schedule(slots, unlimited=True),
                        "no_bonus": schedule(
                            slots_for(game, rows, arm, lag, bonus=False)
                        ),
                    }
        games.append(game)
    print(json.dumps(games))


if __name__ == "__main__":
    main()

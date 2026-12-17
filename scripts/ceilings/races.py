"""Audit deliberate shots from the 26 single-round 60 Hz games in docs/ceiling-races.md."""

import argparse
import json
import sqlite3
import statistics
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "harness"))

from metrics import referee


def contact(points, x, y):
    """First tick whose recorded chord intersects the stationary target disk."""
    for i, b in enumerate(points[1:], 1):
        a = points[i - 1]
        ax, ay = a["x"] - x, a["y"] - y
        dx, dy = b["x"] - a["x"], b["y"] - a["y"]
        u = min(1, max(0, -(ax * dx + ay * dy) / max(1e-12, dx * dx + dy * dy)))
        if (ax + u * dx) ** 2 + (ay + u * dy) ** 2 <= 16.001:
            return i
    return None


def match_events(events, kills):
    # playerHit emits a finished shot, ten victim debris shots, then the new position.
    debris = set()
    finkill = {}
    for i, (seq, _, kind, event) in enumerate(events):
        if (
            kind == "player_position"
            and i >= 11
            and events[i - 11][2] == "shot_fin"
            and all(
                a[2] == "shot_begin"
                and a[3]["player_id"] == event["player_id"]
                and a[3]["velocity"] == 3
                for a in events[i - 10 : i]
            )
        ):
            debris.update(a[0] for a in events[i - 10 : i])
            finkill[events[i - 11][0]] = event["player_id"]
    assert len(kills) == len(finkill)
    pending = {}
    positions = {}
    finishes = {}
    launched = {}
    deaths = []
    for seq, time, kind, event in events:
        player = event.get("player_id")
        if kind == "player_position":
            positions[player] = (event["x"], event["y"])
        if kind not in ("shot_begin", "shot_fin"):
            continue
        key = (player, event["angle"], event["velocity"])
        if kind == "shot_begin":
            assert key not in pending, "ambiguous in-flight identity"
            pending[key] = seq
            launched[seq] = (time, event, positions.copy())
        else:
            launch = pending.pop(key)
            finishes[launch] = (seq, time, event["points"], finkill.get(seq))
            if seq in finkill:
                victim = finkill[seq]
                row = kills[len(deaths)]
                assert int(row["killer"]) == player and int(row["victim"]) == victim
                deaths.append((seq, int(row["wall_ms"]), victim, player, launch))
    return debris, launched, finishes, deaths


def game(root):
    r = referee(root / "server.log")
    assert sum(k == "round_start" for k, _ in r) == 1 and float(r[0][1]["rate"]) == 4
    seed = int(r[0][1]["seed"])
    end_ms = int(next(j["wall_ms"] for k, j in r if k == "round_end"))
    db = sqlite3.connect(
        (root / "einstein.sqlite3").resolve().as_uri() + "?mode=ro", uri=True
    )
    events = [
        (s, t, k, json.loads(j)["event"])
        for s, t, k, j in db.execute("""select sequence,timestamp_unix_ms,event_type,event_json from events
 where capture_id=2 and event_type in ('shot_begin','shot_fin','player_position','own_id')
 order by sequence""")
    ]
    own = next(j["player_id"] for s, t, k, j in events if k == "own_id")
    debris, launched, finishes, deaths = match_events(
        events, [j for k, j in r if k == "kill"]
    )
    decisions = []
    fired = {}
    for s, k, j in db.execute("""select sequence,kind,data_json from diagnostics
 where capture_id=2 and kind in ('target_decision','shot_fired') order by sequence"""):
        d = json.loads(j)
        if k == "target_decision":
            decisions.append((s, d))
        else:
            fired[s + 1] = d
    db.close()
    out = []
    for launch, (t, j, pos) in launched.items():
        if launch in debris or j["player_id"] != own:
            continue
        f = fired[launch]
        assert f["angle_degrees"] == j["angle"]
        rec = f["record"]
        ds, d = next(
            (a, c)
            for a, c in reversed(decisions)
            if a < launch
            and c["choice"]
            and c["choice"]["angle_degrees"] == j["angle"]
            and c["choice"]["velocity"] == j["velocity"]
        )
        ch = d["choice"]
        v = ch.get("predicted_victim")
        end, endtime, points, actual = finishes.get(launch, (None, None, None, None))
        row = {
            "seed": seed,
            "sequence": launch,
            "own": own,
            "actual": actual,
            "target": v,
            "finish": end,
            "launch_ms": t,
            "decision_sequence": ds,
            "velocity": j["velocity"],
            "predicted_flight": ch.get("flight_ticks"),
            "aim_ms": rec.get("aim_request_to_fire_ms"),
            "search_ms": d.get("search_duration_ms"),
        }
        following = [
            s
            for s, (_, a, _) in launched.items()
            if s > launch and a["player_id"] == own
        ]
        row["expires_ms"] = (
            launched[following[15]][0] - t if len(following) > 15 else None
        )
        row["remaining_ms"] = end_ms - t
        if len(following) > 15 and end:
            assert following[15] > end
        out.append(row)
        if v is None:
            continue
        prior = d["bot_state"]["player_positions"][str(v)]
        x, y = prior["x"], prior["y"]
        if max(abs(x - pos[v][0]), abs(y - pos[v][1])) > 0.01:
            row["stale"] = True
            continue
        victim_death = next((k for k in deaths if k[0] > launch and k[2] == v), None)
        row.update(doom=ch.get("victim_doom"), sent=rec["sent_to_fire_ms"])
        if victim_death:
            seq, ms, _, shooter, other = victim_death
            row.update(
                kill_seq=seq,
                shooter=shooter,
                other=other,
                lead_ms=ms - t,
                prelaunch=other < launch,
                preaim=launched[other][0] < d["bot_state"]["clock_ms"],
                debris=other in debris,
            )
        if not points:
            continue
        i = contact(points, x, y)
        row.update(contact=i, path_ticks=len(points) - 1)
        if actual == v and victim_death[0] == end:
            assert i == len(points) - 1
        elif i is not None:
            assert victim_death and seq <= end
            row.update(
                gap_ms=round(endtime - ms - (len(points) - 1 - i) * 1000 / 60, 2)
            )
    return out


def available(row, game):
    """Credit only time since the most recent energy change or paid launch."""
    launch = row["sequence"]
    t, post = next((m, b) for s, m, v, b in game["launches"] if s == launch)
    last = max(
        [m for s, m, v, b in game["launches"] if s < launch]
        + [w * 1000 / 60 for s, w, b in game["bal"] + game["rewards"] if s < launch]
        + [0]
    )
    return max(0, min(post * 250, t - last, row["aim_ms"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("games", nargs="+", type=Path)
    parser.add_argument("--energy", type=Path)
    args = parser.parse_args()
    games = [game(root) for root in args.games]
    rows = [a for g in games for a in g]
    seeds = {g[0]["seed"] for g in games}
    assert len(seeds) == len(games)
    races = [
        a
        for a in rows
        if "gap_ms" in a
        and a["actual"] in (None, a["own"])
        and a["shooter"] not in (a["own"], a["target"])
    ]
    keys = ["sent", "search_ms", "aim_ms"]
    if args.energy:
        energies = {g["seed"]: g for g in json.loads(args.energy.read_text())}
        for a in races:
            a["available"] = available(a, energies[a["seed"]])
        keys.append("available")
    print(
        "paid, finished, races, median gap (ms)",
        len(rows),
        sum(a["finish"] is not None for a in rows),
        len(races),
        statistics.median([a["gap_ms"] for a in races]) if races else None,
        file=sys.stderr,
    )
    for key in ["all"] + keys:
        for tol in [0] if key == "all" else [-1000 / 30, 0, 1000 / 30]:
            hits = {
                (a["seed"], a["kill_seq"])
                for a in races
                if key == "all" or a[key] > a["gap_ms"] + tol
            }
            by_seed = Counter(s for s, _ in hits)
            print(
                key,
                round(tol, 2),
                "deaths, games, median",
                len(hits),
                len(by_seed),
                statistics.median(by_seed[s] for s in seeds),
                file=sys.stderr,
            )
    json.dump(rows, sys.stdout)


if __name__ == "__main__":
    main()

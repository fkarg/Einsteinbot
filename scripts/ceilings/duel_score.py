"""Reconcile matched duel blocks with the native scorer and the client's capture."""

import csv
import json
import math
import re
import sqlite3
import statistics as s
import sys
from contextlib import closing
from pathlib import Path


def mean(xs):
    xs = [x for x in xs if x is not None]
    return round(s.mean(xs), 3) if xs else None


def arrival(h):
    return h["flight_ticks"] + h["wait_ticks"]


def pick(hits, scale, velocity):
    return min(
        hits,
        key=lambda h: (
            scale * arrival(h)
            + velocity * h["velocity"]
            + 5 * h["miss_distance"]
            - 55 * math.log1p(0.6 * (h["victim_bounty"] or 0))
        ),
    )


def compare_offers(decisions):
    """Count changes when rescoring only the surviving recorded menu."""
    rows = []
    for d in decisions:
        if not (d["choice"] and d["firing"] and d["choice"]["predicted_hit"]):
            continue
        hits = [
            h for h in d["decision"]["top_hits"] if (h["victim_doom"] or 0.0) < 0.04
        ]
        if not hits:
            continue

        a, b = pick(hits, 1, 0), pick(hits, 3, -1)
        choice = d["choice"]
        faster = [h for h in hits if h["velocity"] > choice["velocity"]]
        earlier = [h for h in faster if arrival(h) < arrival(choice)]
        rows.append(
            (
                a != b,
                arrival(a) - arrival(b),
                b["velocity"] - a["velocity"],
                b["wait_ticks"] - a["wait_ticks"],
                bool(faster),
                any(h["flight_ticks"] < choice["flight_ticks"] for h in faster),
                bool(earlier),
                any(h["wait_ticks"] == 0 for h in earlier),
                max((arrival(choice) - arrival(h) for h in earlier), default=0),
            )
        )
    return {
        "hit_menus": len(rows),
        "changed": sum(x[0] for x in rows),
        "earlier": sum(x[1] > 0 for x in rows),
        "later": sum(x[1] < 0 for x in rows),
        "saved_ticks": sum(x[1] for x in rows),
        "extra_speed": sum(x[2] for x in rows),
        "extra_wait": sum(x[3] for x in rows),
        "higher_speed": sum(x[4] for x in rows),
        "shorter_flight": sum(x[5] for x in rows),
        "earlier_after_wait": sum(x[6] for x in rows),
        "earlier_affordable": sum(x[7] for x in rows),
        "available_ticks": sum(x[8] for x in rows),
    }


def analyze(directory, arm, check):
    from score import read_block

    meta, [row], hits = read_block(directory)
    seed = meta["seed"]
    names = [entry["name"] for entry in meta["entries"]]
    e = names.index("Einstein")
    g = 1 - e
    r = meta["result"]
    key = (e, r["wells"], r["spawns"], r["seconds"])
    assert check.setdefault(seed, key) == key
    grav = (directory / f"bot-{g}.log").read_text()
    budgets = re.findall(r"remaining_budget=([0-9.]+) B refill_rate=([0-9.]+)", grav)
    assert budgets and all(float(x[1]) == 16 for x in budgets)
    with closing(
        sqlite3.connect(
            (directory / "e.sqlite3").resolve().as_uri() + "?mode=ro", uri=True
        )
    ) as db:
        events = [
            json.loads(d)["event"]
            for (d,) in db.execute(
                "SELECT event_json FROM events WHERE event_type IN ('shot_begin','player_position','planets') ORDER BY sequence"
            )
        ]
        shots = [[], []]
        for x in events:
            assert x["type"] != "planets"
            player = x["player_id"]
            if x["type"] == "shot_begin":
                shots[player].append(x["velocity"])
            elif shots[player]:
                assert shots[player][-10:] == [3.0] * 10
                del shots[player][-10:]

        def diagnostics(kind):
            return [
                json.loads(d)
                for (d,) in db.execute(
                    "SELECT data_json FROM diagnostics WHERE kind=? ORDER BY sequence",
                    (kind,),
                )
            ]

        decisions = diagnostics("target_decision")
        fired = [a["record"] for a in diagnostics("shot_fired")]
        choices = [d["choice"] for d in decisions if d["choice"] and d["firing"]]
        times = [
            t
            for (t,) in db.execute(
                "SELECT timestamp_unix_ms FROM diagnostics WHERE kind='shot_fired' ORDER BY sequence"
            )
        ]
        menus = [h for d in decisions for h in d["decision"]["top_hits"]]
        scale, v = (3.0, -1.0) if arm == "fast" else (1.0, 0.0)
        assert all(
            math.isclose(
                h["score"],
                scale * (h["flight_ticks"] + h["wait_ticks"])
                + v * h["velocity"]
                + 5 * h["miss_distance"]
                - 55 * math.log1p(0.6 * (h["victim_bounty"] or 0)),
                abs_tol=1e-6,
            )
            for h in menus
        )
        return {
            "seed": seed,
            "arm": arm,
            "seconds": r["seconds"],
            "seat": e,
            "cores": meta["entries"][e]["argv"][2],
            "wall_ms": r["wall_ms"],
            "kills": row["kills"]["Einstein"],
            "rival": row["kills"]["Gravitoast"],
            "points": row["points"]["Einstein"],
            "rivalpoints": row["points"]["Gravitoast"],
            "opening": sum(
                h["step"] < 900
                and h["killer"] == "Einstein"
                and h["victim"] == "Gravitoast"
                for h in hits
            ),
            "first_speed": shots[e][0] if shots[e] else None,
            "second_ms": times[1] - times[0] if len(times) >= 2 else None,
            "first_kill_tick": min(
                (
                    h["step"]
                    for h in hits
                    if h["killer"] == "Einstein" and h["victim"] == "Gravitoast"
                ),
                default=None,
            ),
            "shots": len(shots[e]),
            "speed": mean(shots[e]),
            "rivalshots": len(shots[g]),
            "rivalspeed": mean(shots[g]),
            "sparse": sum(x["map_source"] == "sparse" for x in decisions),
            "decisions": len(decisions),
            "candidates": len(menus),
            "chosen": len(choices),
            "flight": mean([x["flight_ticks"] for x in choices]),
            "wait": mean([x["wait_ticks"] for x in choices]),
            "fired": len(fired),
            "to_fire_ms": mean([x["aim_request_to_fire_ms"] for x in fired]),
            "limited": sum(x["plan"]["energy_limited"] for x in fired if x["plan"]),
            "budget": min(float(x[0]) for x in budgets),
            "telemetry": len(budgets),
            "recorded": sum(x["aim_request_to_fire_ms"] is not None for x in fired),
            "predicted_hits": sum(x["predicted_hit"] for x in choices),
            "hit_flight": mean(
                [x["flight_ticks"] for x in choices if x["predicted_hit"]]
            ),
            "hit_wait": mean([x["wait_ticks"] for x in choices if x["predicted_hit"]]),
            **compare_offers(decisions),
        }


if __name__ == "__main__":
    sys.path.insert(0, str(Path("n/scripts/tournament").resolve()))
    check = {}
    writer = None
    for folder in sys.argv[1:]:
        for block in sorted(Path(folder).glob("*/main-b*/block.json")):
            result = analyze(
                block.parent, block.parent.parent.name.split("-")[1], check
            )
            result = {"campaign": folder, **result}
            if writer is None:
                writer = csv.DictWriter(sys.stdout, list(result), lineterminator="\n")
                writer.writeheader()
            writer.writerow(result)

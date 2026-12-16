"""Reweight archived heuristic top hits against devtool aim-rank-data labels.

Use one database for both the export and this command. Input files are JSON
from devtool aim-rank-data CAPTURE:MAP. The roster stays fixed. The output
counts changed choices and paired outcomes by distinct planet layout. These
are decisions, including unfired ones, so the hit counts are not kills/min.
"""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import sqlite3


def choose(hits, weight):
    safe = []
    for h in hits:
        if (h.get("model_probability") is not None or h.get("victim_bounty") is None
                or h.get("victim_doom") is None or h.get("score") is None):
            return None
        # Reject versions with different scoring terms or weights. A missing
        # candidate could change the winner, so skip the entire menu.
        score = h["flight_ticks"] + 5 * h["miss_distance"]
        if not math.isclose(h["score"], score - 55 * math.log1p(h["victim_bounty"]), abs_tol=1e-5):
            return None
        if h["victim_doom"] < 0.04:
            cost = score - 55 * math.log1p(weight * h["victim_bounty"])
            safe.append((cost, h["velocity"], h))
    return min(safe, key=lambda x: x[:2])[2] if safe else None


def compare_menu(hits, labels, weight, min_flight=0):
    base, trial = choose(hits, 1), choose(hits, weight)
    if base is None or trial is None:
        return None

    if base["flight_ticks"] < min_flight:
        trial = base

    def key(h):
        return h["velocity"], h["angle_degrees"], h["victim"]

    outcomes = {key(h): h for h in labels}
    if key(base) not in outcomes or key(trial) not in outcomes:
        return None
    a, b = outcomes[key(base)], outcomes[key(trial)]
    counts = Counter(checked=1, base_hits=a["hit"], trial_hits=b["hit"],
                     gained=b["hit"] and not a["hit"], lost=a["hit"] and not b["hit"],
                     flight_delta=trial["flight_ticks"] - base["flight_ticks"],
                     speed_delta=trial["velocity"] - base["velocity"], changed=key(base) != key(trial))
    if a.get("wasted") is not None and b.get("wasted") is not None:
        before = a["hit"] and not a["wasted"]
        after = b["hit"] and not b["wasted"]
        counts.update(race_checked=1, base_available=before, trial_available=after,
                      race_gained=after and not before, race_lost=before and not after,
                      nominal_points_delta=after * (1 + trial["victim_bounty"])
                      - before * (1 + base["victim_bounty"]))
    return counts


def replay(db, panel, weight, min_flight):
    _, capture, _ = panel["world"].split(":")
    rev, = db.execute("SELECT metadata_json FROM captures WHERE id=?", (capture,)).fetchone()
    menus = {d["sequence"]: d["candidates"] for d in panel["decisions"]}
    counts = Counter(exported=len(menus))
    for seq, raw in db.execute("SELECT sequence, data_json FROM diagnostics "
                               "WHERE capture_id=? AND kind='target_decision'", (capture,)):
        if seq not in menus:
            continue
        hits = json.loads(raw)["decision"]["top_hits"]
        result = compare_menu(hits, menus[seq], weight, min_flight)
        if result is not None:
            counts.update(result)
    return dict(world=panel["layout"], capture=capture, build=json.loads(rev)["build"],
                weight=weight, min_flight=min_flight, **counts)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, default=Path("einsteinbot.sqlite3"))
    parser.add_argument("--weight", type=float, default=0.6)
    parser.add_argument("--min-flight", type=int, default=0,
                        help="only reweight if the baseline shot takes at least this many ticks")
    parser.add_argument("panels", nargs="+", type=Path)
    args = parser.parse_args()
    if not math.isfinite(args.weight) or args.weight < 0:
        parser.error("weight must be finite and nonnegative")
    if args.min_flight < 0:
        parser.error("minimum flight must be nonnegative")
    db = sqlite3.connect(args.db.resolve().as_uri() + "?mode=ro", uri=True)
    seen = set()
    for path in args.panels:
        panel = json.loads(path.read_text())
        if panel["layout"] not in seen:
            row = replay(db, panel, args.weight, args.min_flight)
            if row.get("checked"):
                seen.add(panel["layout"])
                print(json.dumps(row))

#!/usr/bin/env python3
"""Check kill reconstruction from a bot capture against the referee log (P27).

A bot connection sees every finished shot and every player position, not the score. The
rule used by Einsteinbot (src/map_change.rs, src/players.rs): a player whose position
changes right after a finished shot ended within KILL_RADIUS of its old position was killed
by that shot's owner (its own shot: a self-kill). This script applies that rule to an
Einsteinbot SQLite capture of a block and compares the per-round (killer slot, victim slot)
counts with the referee's kill lines in server.log. Rounds are matched by wall time (both
clocks are the same host's).

Usage: python3 reconstruct.py BLOCK_DIR [CAPTURE_NAME]   (default capture: E-full.sqlite3)
"""
import json
import math
import sqlite3
import sys
from collections import Counter
from pathlib import Path

KILL_RADIUS = 12.0


def referee(block_dir):
    rounds, kills = [], []
    for line in open(block_dir / "server.log", errors="replace"):
        if not line.startswith("REFEREE\t"):
            continue
        parts = line.rstrip("\n").split("\t")
        f = dict(p.partition("=")[::2] for p in parts[2:])
        if parts[1] == "round_start":
            rounds.append([int(f["round"]), int(f["wall_ms"]), None])
        elif parts[1] == "round_end" and rounds:
            rounds[-1][2] = int(f["wall_ms"])
        elif parts[1] == "kill":
            kills.append((int(f["round"]), int(f["killer"]), int(f["victim"])))
    return [r for r in rounds if r[2] is not None], kills


def reconstructed(capture):
    db = sqlite3.connect(f"file:{capture}?mode=ro", uri=True)
    pos, last_fin, kills = {}, None, []
    for t, js in db.execute("select timestamp_unix_ms, event_json from events where direction='inbound' "
                            "order by capture_id, sequence"):
        e = json.loads(js)["event"]
        kind = e["type"]
        if kind == "shot_fin" and e["points"]:
            end = e["points"][-1]
            last_fin = (e["player_id"], end["x"], end["y"])
        elif kind == "player_position":
            pid, x, y = e["player_id"], e["x"], e["y"]
            old = pos.get(pid)
            if old and (old[0], old[1]) != (x, y) and last_fin is not None:
                shooter, ex, ey = last_fin
                if math.hypot(ex - old[0], ey - old[1]) <= KILL_RADIUS:
                    kills.append((t, shooter, pid))
                    last_fin = None
            pos[pid] = (x, y)
        elif kind == "player_leave":
            pos.pop(e["player_id"], None)
    return kills


def main():
    block_dir = Path(sys.argv[1])
    capture = block_dir / (sys.argv[2] if len(sys.argv) > 2 else "E-full.sqlite3")
    rounds, ref = referee(block_dir)
    rec = reconstructed(capture)
    total = Counter()
    for number, start, end in rounds:
        want = Counter((k, v) for r, k, v in ref if r == number)
        got = Counter((k, v) for t, k, v in rec if start <= t <= end + 1000)
        matched = sum((want & got).values())
        missing = sum((want - got).values())
        extra = sum((got - want).values())
        total.update(referee=sum(want.values()), matched=matched, missing=missing, extra=extra)
        print(f"{block_dir.name} round {number}: referee {sum(want.values())}, reconstructed "
              f"{sum(got.values())}, matched {matched}, missing {missing}, extra {extra}")
    print(f"{block_dir.name} total: {dict(total)}")


if __name__ == "__main__":
    main()

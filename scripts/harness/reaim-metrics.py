#!/usr/bin/env python3
"""Summarize roster-triggered aim and launch latency for each scored pilot game."""
import json
import sqlite3
import statistics
import sys
from pathlib import Path

from metrics import referee


def game_metrics(game):
    rows = referee(game / "server.log")
    start = {int(row["round"]): int(row["wall_ms"]) for kind, row in rows
             if kind == "round_start"}
    windows = [(start[int(row["round"])], int(row["wall_ms"])) for kind, row in rows
               if kind == "round_end"]
    search, launch = [], []
    discarded = 0
    with sqlite3.connect(f"file:{game / 'einstein.sqlite3'}?mode=ro", uri=True) as db:
        for ts, kind, raw in db.execute(
            "select timestamp_unix_ms, kind, data_json from diagnostics "
            "where kind in ('target_decision', 'target_discarded')"
        ):
            if not any(lo <= ts <= hi for lo, hi in windows):
                continue
            data = json.loads(raw)
            trigger = (data.get("firing") or {}).get("trigger") or data.get("trigger")
            if trigger not in ("roster", "reaim"):
                continue
            if kind == "target_discarded":
                discarded += 1
            elif (data.get("choice") or {}).get("predicted_hit"):
                search.append(data["search_duration_ms"])

        # A kill of an opponent is a referee-observed respawn. Measure the next
        # own deliberate launch within one second, regardless of whom it targets.
        kills = sorted(int(row["wall_ms"]) for kind, row in rows if kind == "kill"
                       and row["victim_name"] != "Einstein"
                       and any(lo <= int(row["wall_ms"]) <= hi for lo, hi in windows))
        shot_times = sorted(ts for (ts,) in db.execute(
            "select timestamp_unix_ms from diagnostics where kind='shot_fired'"
        ) if any(lo <= ts <= hi for lo, hi in windows))
    for index, death in enumerate(kills):
        deadline = min(death + 1000, kills[index + 1] if index + 1 < len(kills) else death + 1000)
        next_shot = next((ts for ts in shot_times if death <= ts < deadline), None)
        if next_shot is not None:
            launch.append(next_shot - death)
    return {
        "game": game.name,
        "roster_hit_decisions": len(search),
        "roster_hit_search_ms": statistics.median(search) if search else None,
        "roster_discarded_aims": discarded,
        "opponent_respawns": len(kills),
        "launches_within_one_second": len(launch),
        "respawn_to_next_launch_ms": statistics.median(launch) if launch else None,
    }


if __name__ == "__main__":
    for game in sorted(Path(sys.argv[1]).glob("p*-*")):
        metadata = game / "game.json"
        if metadata.is_file() and json.loads(metadata.read_text()).get("ok"):
            print(json.dumps(game_metrics(game)))

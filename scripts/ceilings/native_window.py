"""Measure how much of each live game's opening the sparse fit covered."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from statistics import median

from metrics import referee


def window(folder):
    game = json.loads((folder / "game.json").read_text())
    deaths = [
        r
        for k, r in referee(folder / "server.log")
        if k == "kill" and r["round"] == "1"
    ]
    start = median(int(d["wall_ms"]) - int(d["step"]) * 1000 / 60 for d in deaths)
    uri = (folder / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        arrivals = {}
        for ts, event in db.execute(
            "SELECT timestamp_unix_ms,event_json FROM events WHERE capture_id=2 AND event_type='shot_fin' ORDER BY sequence"
        ):
            arrivals.setdefault(event, ts - start)
        decisions = [
            json.loads(d)
            for (d,) in db.execute(
                "SELECT data_json FROM diagnostics WHERE capture_id=2 AND kind='target_decision' ORDER BY sequence"
            )
        ]
        shots = [
            (ts - start, json.loads(d)["record"]["velocity"])
            for ts, d in db.execute(
                "SELECT timestamp_unix_ms,data_json FROM diagnostics WHERE capture_id=2 AND kind='shot_fired'"
            )
        ]
    times = list(arrivals.values())
    assert len(times) >= 96
    phase = []
    for lo, hi in [(0, 5000), (5000, 15000), (15000, 40000)]:
        aims = [r for r in decisions if lo <= r["bot_state"]["clock_ms"] - start < hi]
        paid = [v for ts, v in shots if lo <= ts < hi]
        phase.append(
            [
                len(aims),
                sum(r["map_source"] == "sparse" for r in aims),
                len(paid),
                sum(paid),
            ]
        )
    return {
        "seed": game["seed"],
        "arm": game["arm"],
        "ms": [times[i - 1] for i in [5, 30, 60, 96]],
        "phase": phase,
    }


if __name__ == "__main__":
    for p in sorted(Path(sys.argv[1]).glob("p*/game.json")):
        print(json.dumps(window(p.parent)))

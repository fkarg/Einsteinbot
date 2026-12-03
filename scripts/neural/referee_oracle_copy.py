"""Join one bot's captures to referee rounds in a separate offline scoring database."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import sqlite3

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("capture", type=Path)
parser.add_argument("referee_log", type=Path)
parser.add_argument("out", type=Path)
args = parser.parse_args()
starts, ends = {}, {}
planets = defaultdict(list)
for line in args.referee_log.read_text().splitlines():
    if not line.startswith("REFEREE\t"):
        continue
    _, kind, *items = line.split("\t")
    fields = dict(item.split("=", 1) for item in items if "=" in item)
    if kind == "round_start":
        starts[int(fields["round"])] = int(fields["wall_ms"])
    elif kind == "round_end":
        ends[int(fields["round"])] = int(fields["wall_ms"])
    elif kind == "planet":
        planets[int(fields["round"])].append({
            key: float(fields[key]) for key in ("x", "y", "radius", "mass")
        })
source = sqlite3.connect(f"{args.capture.resolve().as_uri()}?mode=ro", uri=True)
joins = []
# The referee and capture are recorded on the same host. The rollover event
# can reach the bot a few milliseconds after the referee logs the boundary.
BOUNDARY_SLACK_MS = 50
if not ends:
    raise ValueError(f"{args.referee_log}: no completed rounds")
for round_id, stop in sorted(ends.items()):
    start = starts[round_id]
    matches = source.execute(
        """select capture_id, min(timestamp_unix_ms) from events
           group by capture_id having abs(min(timestamp_unix_ms)-?) <= ?""",
        (start, BOUNDARY_SLACK_MS),
    ).fetchall()
    if len(matches) != 1 or not planets[round_id]:
        raise ValueError(f"round {round_id}: can't uniquely join capture and referee")
    (capture, observed_start), = matches
    joins.append((round_id, capture, start, stop, observed_start - start))

with args.out.open("xb"):
    pass
with sqlite3.connect(args.out) as dest:
    source.backup(dest)
    for round_id, capture, start, stop, lag in joins:
        dest.execute(
            "insert into events values (?, -1, ?, null, 'inbound', 'planets', ?)",
            (capture, start, json.dumps({"direction": "inbound", "event": {
                "type": "planets", "planets": planets[round_id],
            }})),
        )
        dest.execute(
            """delete from diagnostics where capture_id=? and kind='target_decision'
               and (timestamp_unix_ms < ? or timestamp_unix_ms >= ?)""", (capture, start, stop),
        )
        print(f"round {round_id}, capture {capture}, {len(planets[round_id])} planets, boundary {lag:+d} ms")

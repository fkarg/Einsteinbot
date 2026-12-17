"""Export each duel's fired choices and recorded feasible alternatives."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

for folder in sys.argv[1:]:
    for block in sorted(Path(folder).glob("*/main-b*/block.json")):
        d = json.loads(block.read_text())
        e = next(i for i, p in enumerate(d["entries"]) if p["name"] == "Einstein")
        with closing(
            sqlite3.connect(
                (block.parent / "e.sqlite3").resolve().as_uri() + "?mode=ro", uri=True
            )
        ) as db:
            prior = None
            events = []
            for (row,) in db.execute(
                "SELECT data_json FROM diagnostics WHERE kind='target_decision' ORDER BY sequence"
            ):
                item = json.loads(row)
                c = item["choice"]
                if not c or not item["firing"]:
                    continue
                players = item["bot_state"]["player_positions"]
                first = players != prior
                prior = players
                hits = [
                    h
                    for h in item["decision"]["top_hits"]
                    if (h["victim_doom"] or 0.0) < 0.04 and h["wait_ticks"] == 0
                ]
                outlook = item["firing"]["outlook"]
                balance = outlook["energy"] if outlook else item["energy"]
                events.append(
                    {
                        "first": first,
                        "players": players,
                        "chosen": c,
                        "hits": hits,
                        "balance": balance,
                    }
                )
            print(
                json.dumps(
                    {
                        "campaign": folder,
                        "seed": d["seed"],
                        "arm": block.parent.parent.name.split("-")[1],
                        "own": e,
                        "wells": d["result"]["wells"],
                        "events": events,
                    }
                )
            )

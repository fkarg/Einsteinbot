"""Export actual non-debris launches against the roster visible when the shot began."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

from metrics import referee


def export(path):
    game = json.loads((path / "game.json").read_text())
    own = game["seat"]
    planets = []
    for kind, r in referee(path / "server.log"):
        if kind == "planet" and r["round"] == "1":
            planet = {k: float(r[k]) for k in ("x", "y", "radius")}
            planet["mass"] = planet["radius"] * planet["radius"] * planet["radius"] / 10
            planets.append(planet)
    assert len(planets) == 24
    uri = (path / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
    players = {}
    shots = []
    with closing(sqlite3.connect(uri, uri=True)) as db:
        fired = {
            seq + 1
            for (seq,) in db.execute(
                "select sequence from diagnostics where capture_id=2 and kind='shot_fired'"
            )
        }
        for seq, raw in db.execute(
            "SELECT sequence,event_json FROM events WHERE capture_id=2 AND event_type IN ('own_id','player_position','shot_begin') ORDER BY sequence"
        ):
            e = json.loads(raw)["event"]
            i = e["player_id"]
            if e["type"] == "own_id":
                assert i == own
            elif e["type"] == "player_position":
                players[i] = [e["x"], e["y"]]
            elif i == own and seq in fired:
                shots.append(dict(e, players=players.copy()))
        assert len(fired) == len(shots), (path, len(fired), len(shots))
    return {
        "panel": path.parent.name,
        "seed": game["seed"],
        "arm": game["arm"],
        "planets": planets,
        "shots": shots,
    }


if __name__ == "__main__":
    for panel in sys.argv[1:]:
        for game in sorted(Path(panel).glob("p*/game.json")):
            print(json.dumps(export(game.parent)))

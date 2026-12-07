"""Audit deliberate shots overwritten in one-round NewtonWars harness captures."""

import argparse
from collections import Counter
import json
from pathlib import Path
import sqlite3

from metrics import is_debris, referee


SHOT_SLOTS = 16
DEBRIS_PER_DEATH = 10
SURVIVING_SLOTS = SHOT_SLOTS - DEBRIS_PER_DEATH


def audit(events, own):
    """Replay the launch ring and count one extra launch's exposure at its edge."""
    active = {}
    counts = Counter()
    ordinal = 0
    burst = 0
    last_death = 0
    last_launch_edge = None
    for event in events:
        if event.get("player_id") != own:
            continue
        kind = event["type"]
        if kind == "player_position":
            if burst not in (0, DEBRIS_PER_DEATH):
                raise ValueError(f"death had {burst} recorded debris launches")
            burst = 0
            continue
        if kind not in ("shot_begin", "shot_fin"):
            continue
        control = event["angle"], event["velocity"]
        debris = is_debris(*control)
        if kind == "shot_fin":
            match = next((n for n, shot in active.items() if shot == control), None)
            if match is None:
                counts["unmatched_finishes"] += 1
            else:
                del active[match]
                if not debris:
                    counts["completed"] += 1
            continue

        ordinal += 1
        if debris:
            if burst == 0:
                counts["deaths"] += 1
                airborne = sum(not is_debris(*shot) for shot in active.values())
                counts["deaths_over_six_active"] += airborne > SURVIVING_SLOTS
                # These are the launches that the ten upcoming ring writes displace.
                lost = [
                    n for n, shot in active.items()
                    if n < ordinal - SURVIVING_SLOTS and not is_debris(*shot)
                ]
                counts["deaths_with_evictions"] += bool(lost)
                counts["predicted_debris_evictions"] += len(lost)
                counts["prior_life_debris_evictions"] += sum(n < last_death for n in lost)
                counts["last_launch_marginal_losses"] += last_launch_edge in lost
                last_launch_edge = None
                last_death = ordinal
            burst += 1
        else:
            counts["launches"] += 1
            edge_ordinal = ordinal - SURVIVING_SLOTS
            edge = active.get(edge_ordinal)
            last_launch_edge = edge_ordinal if edge is not None and not is_debris(*edge) else None
            counts["next_launch_exposures"] += last_launch_edge is not None
            airborne = sum(not is_debris(*shot) for shot in active.values())
            counts["six_cap_deferrals"] += airborne >= SURVIVING_SLOTS

        overwritten = active.pop(ordinal - SHOT_SLOTS, None)
        if overwritten is not None and not is_debris(*overwritten):
            counts["debris_evictions" if debris else "ordinary_evictions"] += 1
        active[ordinal] = control
        if not debris:
            counts["max_active"] = max(
                counts["max_active"], sum(not is_debris(*shot) for shot in active.values())
            )

    if burst not in (0, DEBRIS_PER_DEATH):
        raise ValueError(f"last death had {burst} recorded debris launches")
    counts["remaining"] = sum(not is_debris(*shot) for shot in active.values())
    if counts["predicted_debris_evictions"] != counts["debris_evictions"]:
        raise ValueError("the predicted death-burst cutoff disagrees with the ring writes")
    return counts


def audit_game(game):
    meta = json.loads((game / "game.json").read_text())
    if meta["rounds"] != 1 or {"shots", "numdebris"} & set(meta["server_argv"]):
        raise ValueError("expected one round with the default slot and debris counts")
    rows = referee(game / "server.log")
    start = int(next(fields["wall_ms"] for kind, fields in rows if kind == "round_start"))
    end = int(next(fields["wall_ms"] for kind, fields in rows if kind == "round_end"))
    slot = next(int(fields["slot"]) for kind, fields in rows
                if kind == "name" and fields["name"] == "Einstein")
    deaths = sum(kind == "kill" and int(fields["victim"]) == slot for kind, fields in rows)
    # Both files share the harness host's wall clock, and sequence orders each capture.
    uri = (game / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
    with sqlite3.connect(uri, uri=True) as db:
        own = {
            json.loads(raw)["event"]["player_id"]
            for (raw,) in db.execute("SELECT event_json FROM events WHERE event_type = 'own_id'")
        }
        if own != {slot}:
            raise ValueError(f"capture own ids {own}, referee slot {slot}")
        events = (
            json.loads(raw)["event"]
            for (raw,) in db.execute(
                """SELECT event_json FROM events
                   WHERE direction = 'inbound' AND timestamp_unix_ms BETWEEN ? AND ?
                     AND event_type IN ('shot_begin', 'shot_fin', 'player_position')
                   ORDER BY sequence""",
                (start, end),
            )
        )
        counts = audit(events, slot)
    if counts["deaths"] != deaths:
        raise ValueError(f"capture recorded {counts['deaths']} deaths, referee recorded {deaths}")
    return {"arm": meta["arm"], "seed": meta["seed"], "game": game.name, **counts}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path, nargs="+")
    for run in parser.parse_args().runs:
        for game in sorted(run.glob("p*-*")):
            metadata = game / "game.json"
            if metadata.exists() and json.loads(metadata.read_text()).get("ok"):
                print(json.dumps({"run": run.name, **audit_game(game)}))


if __name__ == "__main__":
    main()

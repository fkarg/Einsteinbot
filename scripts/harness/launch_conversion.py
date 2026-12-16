"""Count targeting outcomes during scored rounds of pairs.py runs.

    python3 scripts/harness/launch_conversion.py RUN > launches.jsonl
    python3 scripts/harness/analyze.py launches.jsonl --base control --arm extra --metric launch_share

Each row covers one focal game. Each stage counts its own recorded events.
Expired prepared choices count once as discards. An outbound angle can be
superseded before launch. The firing controller attaches timing to the
command that actually fired, so repeated controls need no heuristic join.
Durations are means in milliseconds. The energy split uses the plan at fire.
The first launch request may include the pre-game pause, so also report
request-to-fire times excluding the first launch of each round.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import sqlite3
from statistics import fmean

from metrics import game_row, referee


def conversion(db, windows):
    counts = Counter(wait_low_energy=0, wait_own_hit_pending=0, wait_all_hits_doomed=0,
                     waits=0, discarded=0, choices=0, hit_choices=0, sent=0, launched=0)
    aim, held, requested = [], [], []
    wire, limited, ready = [], [], []
    after_opening = []
    for start, end in windows:
        first_launch = True
        counts["sent"] += db.execute(
            "SELECT count(*) FROM events WHERE direction='outbound' AND event_type='set_angle' "
            "AND timestamp_unix_ms BETWEEN ? AND ?", (start, end)
        ).fetchone()[0]
        # An expired prepared route logs both the decision and a linked discard.
        expired = set()
        for capture, raw in db.execute(
            "SELECT capture_id, data_json FROM diagnostics WHERE kind='target_discarded' "
            "AND timestamp_unix_ms BETWEEN ? AND ?", (start, end)
        ):
            counts["discarded"] += 1
            seq = json.loads(raw).get("decision_sequence")
            if seq is not None:
                expired.add((capture, seq))

        for capture, seq, kind, raw in db.execute(
            "SELECT capture_id, sequence, kind, data_json FROM diagnostics "
            "WHERE kind IN ('target_decision', 'shot_fired') AND timestamp_unix_ms BETWEEN ? AND ? "
            "ORDER BY sequence",
            (start, end)
        ):
            data = json.loads(raw)
            if kind == "shot_fired":
                counts["launched"] += 1
                record = data["record"]
                if record["plan"] is not None:
                    elapsed = record["aim_request_to_fire_ms"]
                    if not first_launch:
                        after_opening.append(elapsed)
                    requested.append(elapsed)
                    wire.append(record["sent_to_fire_ms"])
                    (limited if record["plan"]["energy_limited"] else ready).append(elapsed)
                first_launch = False
            elif (capture, seq) in expired:
                continue
            elif data["choice"] is None:
                counts["waits"] += 1
                counts["wait_" + (data["decision"].get("wait_reason") or "unknown")] += 1
            else:
                counts["choices"] += 1
                counts["hit_choices"] += data["choice"]["predicted_hit"]
                aim.append(data["search_duration_ms"] + data["aim_queue_delay_ms"])
                held.append(data["firing"]["held_ms"])

    aims = counts["discarded"] + counts["choices"] + counts["waits"]
    return dict(counts, aims=aims, launch_share=counts["launched"] / aims if aims else None,
                choice_aim_ms=fmean(aim) if aim else None, held_ms=fmean(held) if held else None,
                timed=len(requested), request_to_fire_ms=fmean(requested) if requested else None,
                after_opening_request_to_fire_ms=fmean(after_opening) if after_opening else None,
                sent_to_fire_ms=fmean(wire) if wire else None, limited_launches=len(limited),
                energy_limited_request_to_fire_ms=fmean(limited) if limited else None,
                ready_request_to_fire_ms=fmean(ready) if ready else None)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path, nargs="+")
    for run in parser.parse_args().runs:
        for game in sorted(run.glob("p*-*")):
            meta = game / "game.json"
            if not meta.exists() or not json.loads(meta.read_text()).get("ok"):
                continue
            row = game_row(game, [])
            rows = referee(game / "server.log")
            starts = {r["round"]: int(r["wall_ms"]) for k, r in rows if k == "round_start"}
            windows = [(starts[r["round"]], int(r["wall_ms"])) for k, r in rows if k == "round_end"]
            uri = (game / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
            with sqlite3.connect(uri, uri=True) as db:
                row.update(conversion(db, windows))
            print(json.dumps(row))

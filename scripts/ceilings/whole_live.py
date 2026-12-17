"""Look for changes to background search and launch timing in the paired games."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from statistics import median


def collect(directory, arm):
    late = []
    launches = []
    cpu = []
    for path in sorted(directory.glob(f"p*-{arm}")):
        meta = json.loads((path / "game.json").read_text())
        assert meta["ok"]
        cpu.append(meta["focal_cpu_s"])
        uri = (path / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
        with closing(sqlite3.connect(uri, uri=True)) as db:
            events = db.execute(
                "SELECT timestamp_unix_ms,event_json FROM events WHERE capture_id=2 AND event_type='shot_fin' ORDER BY sequence"
            )
            times = {}
            for ts, data in events:
                times.setdefault(data, ts)
            cutoff = list(times.values())[95]
            for ts, kind, raw in db.execute(
                "SELECT timestamp_unix_ms,kind,data_json FROM diagnostics WHERE capture_id=2 AND kind IN ('target_decision','shot_fired')"
            ):
                d = json.loads(raw)
                if kind == "shot_fired":
                    if ts >= cutoff:
                        launches.append(d["record"])
                elif d["bot_state"]["clock_ms"] >= cutoff:
                    late.append(d)

    def report(rows):
        routes = [d["route_search"] or {} for d in rows]
        return {
            "requests": len(rows),
            "ready": sum(r.get("state") == "ready" for r in routes),
            "safe_wave": sum(
                bool((r.get("cached_candidates") or {}).get("safe_wave_candidates"))
                for r in routes
            ),
            "predicted_hits": sum(
                bool(d["choice"] and d["choice"]["predicted_hit"]) for d in rows
            ),
            "search_ms": median(d["search_duration_ms"] for d in rows)
            if rows
            else None,
        }

    print(
        directory.name,
        arm,
        len(cpu),
        "CPU",
        sum(cpu),
        "launches",
        len(launches),
        "speed",
        sum(r["velocity"] for r in launches),
        "median request to launch",
        median(
            r["aim_request_to_fire_ms"]
            for r in launches
            if r["aim_request_to_fire_ms"] is not None
        ),
    )
    print("all", report(late))
    for source in ("online", "sparse"):
        print(source, report([d for d in late if d["map_source"] == source]))


if __name__ == "__main__":
    for directory in sys.argv[1:]:
        for arm in ("fixed", "refined"):
            collect(Path(directory), arm)

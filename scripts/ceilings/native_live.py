"""Verify paired sparse trials. Run with PYTHONPATH=scripts/harness."""

import csv
import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from statistics import median

from metrics import referee


def collect(directory):
    expected = {}
    seen = set()
    for path in sorted(directory.glob("p*/game.json")):
        game = json.loads(path.read_text())
        seed, arm, seat = game["seed"], game["arm"], game["seat"]
        assert game["ok"] and (seed, arm) not in seen
        seen.add((seed, arm))
        records = referee(path.parent / "server.log")

        def events(kind, records=records):
            return [r for k, r in records if k == kind and r["round"] == "1"]

        roster = {int(r["slot"]): r["name"] for r in events("score")}
        assert len(roster) == 4 and roster[seat] == "Einstein"
        layout = seat, roster, events("planet"), events("spawn")
        assert len(layout[2]) == 24 and len(layout[3]) == 4
        assert layout == expected.setdefault(seed, layout)
        kills = [
            int(k["step"])
            for k in events("kill")
            if int(k["killer"]) == seat and k["killer"] != k["victim"]
        ]
        db = (path.parent / "einstein.sqlite3").resolve().as_uri() + "?mode=ro"
        with closing(sqlite3.connect(db, uri=True)) as conn:
            decisions = [
                json.loads(raw)
                for (raw,) in conn.execute(
                    "SELECT data_json FROM diagnostics WHERE capture_id=2 "
                    "AND kind='target_decision' ORDER BY sequence"
                )
            ]
        uses = [r for r in decisions if r["map_source"] == "sparse"]
        assert bool(uses) == (arm not in {"control", "repeat"})
        for r in uses:
            assert r["map_belief_version"] is None and r["map_update_report"] is None
            assert r["map_belief"]["paths_fitted"] in (5, 8, 12, 16, 24, 32, 44, 60)
        times = [
            line.split()[1:]
            for line in (path.parent / "einstein.log")
            .read_text(errors="replace")
            .splitlines()
            if line.startswith("SPARSE ")
        ]
        assert bool(times) == bool(uses)
        yield [
            seed,
            arm,
            seat,
            game["cores"][0][0],
            len(kills),
            sum(k < 300 for k in kills),
            sum(k < 900 for k in kills),
            len(uses),
            sum(r["map_belief"]["paths_fitted"] == 60 for r in uses),
            median([r["search_duration_ms"] for r in uses]) if uses else "",
            median([r["map_pending_paths"] for r in decisions]),
            " ".join(":".join(t) for t in times),
        ]
    arms = {arm for _, arm in seen}
    assert len(arms) >= 2 and len(seen) == len(arms) * len(expected)


if __name__ == "__main__":
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        [
            "seed",
            "arm",
            "seat",
            "cpu",
            "kills",
            "first5",
            "first15",
            "uses",
            "uses60",
            "aim_ms",
            "pending",
            "fits",
        ]
    )
    writer.writerows(collect(Path(sys.argv[1])))

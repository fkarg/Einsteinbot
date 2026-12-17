"""Check observable handoff signals against recorded ordinary and refined sparse choices."""

import argparse
import json
import math
import sqlite3
from contextlib import closing
from pathlib import Path
from statistics import median

# A true value means keep ordinary. All inputs are available before aiming.
RULES = {
    "ordinary": lambda r: True,
    "sparse": lambda r: False,
    "pressure": lambda r: r["unmatched"] == 0 and r["pending"] < 3,
    "contact": lambda r: r["unmatched"] == 0,
    "fog": lambda r: r["fog"] < 1,
    "gate": lambda r: r["gate"] == "scale_below_threshold",
    "inactive": lambda r: r["gate"] is not None,
    **{
        f"scale<{t}": lambda r, t=t: r["scale"] < t
        for t in (0.0001, 0.001, 0.005, 0.01, 0.05)
    },
}


def read(folder, start):
    uri = (folder / "eval.db").resolve().as_uri() + "?mode=ro&immutable=1"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        raw = db.execute(
            "SELECT event_json FROM events WHERE capture_id=2 AND sequence=-1"
        ).fetchone()[0]
        truth = json.loads(raw)["event"]["planets"]
        records = {
            s: json.loads(r)
            for s, r in db.execute(
                "SELECT sequence,data_json FROM diagnostics WHERE capture_id=2 AND kind='target_decision'"
            )
        }
    rows = []
    for line in (folder / "correction.jsonl").read_text().splitlines():
        row = json.loads(line)
        if not (start <= row["k"] < 192 and row["fitted"] <= row["k"]):
            continue
        r = records[row["seq"]]
        assert r["map_source"] == "online"
        b = r["map_belief"]
        ps = b["planets"]
        assert len(ps) == row["disks"] and b["paths_fitted"] == row["fitted"]
        row.update(
            scale=b["residual_model"]["scale"],
            gate=b["residual_correction_unavailable_reason"],
            fog=b["fog"]["expected_unseen"],
            clock=r["bot_state"]["clock_ms"],
        )
        # Referee geometry labels the examples only. It never enters a rule.
        complete = len(ps) == len(truth) and all(
            any(math.hypot(t["x"] - p["x"], t["y"] - p["y"]) <= 2 for p in ps)
            for t in truth
        )
        rows.append((row, complete))
    times = [r["clock"] for r, _ in rows]
    assert times and times == sorted(times)
    return rows


def schedule(rows, ready, delay):
    deadlines = {}
    use = []
    for r in rows:
        stage = max(t for t in (60, 96, 128) if t <= r["k"])
        if stage not in deadlines:
            deadlines[stage] = math.inf if ready(r) else r["clock"] + delay
        # The stored sparse option is the most recent prefix available under
        # the original replay's 150 ms delay. Never fabricate a missing offer.
        use.append(r["clock"] >= deadlines.get(r["n"], math.inf))
    return use, sum(math.isfinite(x) for x in deadlines.values())


def report(games, delay):
    data = [pair for game in games for pair in game]
    print("layouts requests complete", len(games), len(data), sum(c for _, c in data))
    print(
        "rule ordinary_flags complete_flags fits sparse_uses hits commands speed median_vs_ordinary wins losses"
    )
    for label, ready in RULES.items():
        flags = [c for r, c in data if ready(r)]
        scores = []
        gains = []
        fits = uses = 0
        for g in games:
            rows = [r for r, _ in g]
            if delay is None:
                use = [not ready(r) for r in rows]
            else:
                use, num = schedule(rows, ready, delay)
                fits += num
            uses += sum(use)
            chosen = [r["both" if take else "ordinary"] for r, take in zip(rows, use)]
            scores.extend(chosen)
            gains.append(
                sum(v["hit"] - r["ordinary"]["hit"] for v, r in zip(chosen, rows))
            )
        print(
            label,
            len(flags),
            sum(flags),
            fits if delay is not None else "-",
            uses,
            sum(x["hit"] for x in scores),
            sum(x["paid"] for x in scores),
            sum(x["cmd"][0] for x in scores if x["cmd"]),
            median(gains),
            sum(x > 0 for x in gains),
            sum(x < 0 for x in gains),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--delay", type=int)
    parser.add_argument("start", type=int, choices=(60, 96))
    parser.add_argument("games", type=Path, nargs="+")
    args = parser.parse_args()
    report([read(p, args.start) for p in args.games], args.delay)

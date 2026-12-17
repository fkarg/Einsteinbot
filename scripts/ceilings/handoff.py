"""Aggregate devtool handoff output by layout, keeping snapshots together."""

import json
import statistics as s
import sys
from pathlib import Path


def choose(row, sparse="raw", ordinary="base"):
    """Vote on untouched paths observed since fitting. Ignore simultaneous arrivals."""
    wins = [
        a < b
        for a, b in row["errors"][: row["k"] - row["n"]]
        if a is not None and b is not None and a != b
    ]
    if len(wins) >= 3 and 2 * sum(wins) != len(wins):
        return ordinary if 2 * sum(wins) > len(wins) else sparse
    return ordinary if row["n"] >= 60 else sparse


def delayed(row, ms):
    return row["raw" if row["age_ms"] >= ms else "paced"]["hit"]


def report(folder, schedule=None):
    layouts = []
    for path in sorted(folder.glob("*.jsonl")):
        layout = [json.loads(line) for line in path.read_text().splitlines()]
        if schedule:
            last = (schedule / (path.stem + ".log")).read_text().splitlines()[-1]
            decisions = json.loads(last)["evidence"]["decisions"]
            by_seq = {d["seq"]: d for d in decisions if 8 <= d["paths"] < 96}
            assert len(layout) == len(by_seq)
            for row in layout:
                d = by_seq.pop(row["seq"])
                assert (
                    row["n"] <= d["paths"] < {8: 15, 15: 30, 30: 60, 60: 96}[row["n"]]
                )
                row.update(paced=d["paced"], settled=d["settled"])
        layouts.append(layout)
    for lo, hi in ((8, 15), (15, 30), (30, 60), (60, 96), (8, 96)):
        sample = [[r for r in layout if lo <= r["n"] < hi] for layout in layouts]
        rows = [r for g in sample for r in g]
        if not rows:
            continue

        if schedule:
            print(
                "paths",
                lo,
                hi,
                "paced",
                sum(r["paced"]["hit"] for r in rows),
                "settled",
                sum(r["settled"]["hit"] for r in rows),
            )
            for ms in (0, 100, 250, 500):
                diff = [
                    sum(delayed(r, ms) - r["paced"]["hit"] for r in g) for g in sample
                ]
                print(
                    ms,
                    "ms Δ hits vs paced, total median W T L",
                    sum(diff),
                    s.median(diff),
                    sum(x > 0 for x in diff),
                    diff.count(0),
                    sum(x < 0 for x in diff),
                )

        def select(row, name):
            if name == "fixed":
                return "base" if row["n"] >= 60 else "raw"
            if name == "vote":
                return choose(row)
            if name == "fixed-corrected":
                return "base" if row["n"] >= 60 else "corrected"
            if name == "vote-corrected":
                return choose(row, "corrected")
            if name == "vote-refresh":
                return choose(row, "updated", "ordinary")
            return name

        print(
            "paths",
            lo,
            hi,
            "decisions",
            len(rows),
            "vote changes",
            sum(choose(r) != select(r, "fixed") for r in rows),
        )
        print(
            "median refresh us, ordinary and sparse",
            *[s.median(r["correction_us"][i] for r in rows) for i in [2, 3]],
        )
        print("policy fired hits Δmedian mean sd min max W T L vs fixed")
        for arm in (
            "fixed",
            "base",
            "raw",
            "corrected",
            "updated",
            "ordinary",
            "vote",
            "fixed-corrected",
            "vote-corrected",
            "vote-refresh",
        ):
            shots = [r[select(r, arm)] for r in rows]
            d = [
                sum(r[select(r, arm)]["hit"] - r[select(r, "fixed")]["hit"] for r in g)
                for g in sample
            ]
            print(
                arm,
                sum(a["fired"] for a in shots),
                sum(a["hit"] for a in shots),
                s.median(d),
                round(s.mean(d), 2),
                round(s.stdev(d), 2) if len(d) > 1 else "-",
                min(d),
                max(d),
                sum(v > 0 for v in d),
                d.count(0),
                sum(v < 0 for v in d),
            )


if __name__ == "__main__":
    report(*map(Path, sys.argv[1:]))

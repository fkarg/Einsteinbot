"""Summarize paired pressure.patch schedules. Use one process per timing group."""

import json
import sys
from pathlib import Path
from statistics import mean, median, stdev


def score(rows, until):
    return sum(
        (r["sparse"] if r["n"] < until and r["sparse"] else r["ordinary"])["hit"]
        for r in rows
    )


def adaptive(row):
    """After path 30 defer to ordinary whenever it is within one observation."""
    n = row["n"]
    lag = n - row["ordinary"]["fitted"]
    use_sparse = n < 30 or (n < 96 and lag >= 2)
    return (row["sparse"] if use_sparse and row["sparse"] else row["ordinary"])["hit"]


def paired(delta):
    return [round(f(delta), 3) for f in (median, mean, stdev, min, max)] + [
        sum(d > 0 for d in delta),
        delta.count(0),
        sum(d < 0 for d in delta),
    ]


def report(games):
    fits = [f for g in games for f in g["fits"]]
    delays = sorted(f["delay"] for f in fits)
    print(
        "fits",
        len(fits),
        "median and p95 ms",
        round(median(delays), 1),
        round(delays[int(0.95 * len(delays))], 1),
    )
    print(
        "ordinary median and p90 lag ms",
        *[
            round(median(g[key] for g in games), 1)
            for key in ("median_lag_ms", "p90_lag_ms")
        ],
    )
    print(
        "process CPU per path ms", round(median(g["cpu_per_path_ms"] for g in games), 1)
    )
    print(
        "median average CPU cores during replay",
        round(
            median(g["cpu_per_path_ms"] * g["paths"] / g["wall_ms"] for g in games), 2
        ),
    )
    for group in zip(*(g["checkpoints"] for g in games)):
        n = group[0]["paths"]
        print(
            "checkpoint",
            n,
            "n maps, median lag, explored unexplored whole, recall2 spurious",
        )
        for arm, records in [
            ("ordinary", group),
            ("sparse", [r["sparse"] for r in group if "sparse" in r]),
        ]:
            if records:
                print(
                    arm,
                    len(records),
                    median(n - r["paths_fitted"] for r in records),
                    *[
                        round(median(r[key] / r[key + "_flat"] for r in records), 5)
                        for key in (
                            "field_explored_rmse",
                            "field_unexplored_rmse",
                            "field_whole_rmse",
                        )
                    ],
                    *[
                        median(r[key] for r in records)
                        for key in ("recall2", "spurious")
                    ],
                )
    for lo, hi in [(5, 8), (8, 30), (30, 60), (60, 96), (96, 132), (8, 96), (5, 96)]:
        group = [[r for r in g["aims"] if lo <= r["n"] < hi] for g in games]
        count = sum(map(len, group))
        avail = sum(r["sparse"] is not None for rows in group for r in rows)
        base = [score(rows, 0) for rows in group]
        print(
            "paths",
            lo,
            hi - 1,
            "requests",
            count,
            "available",
            avail,
            "ordinary",
            sum(base),
        )
        if hi == 96:
            delta = [sum(map(adaptive, rows)) - b for rows, b in zip(group, base)]
            print("adaptive", sum(base) + sum(delta), "delta", paired(delta), delta)
        for until in [30, 60, 96] if lo < 60 and hi > 60 else [hi]:
            delta = [score(rows, until) - b for rows, b in zip(group, base)]
            print(
                "switch", until, sum(base) + sum(delta), "delta", paired(delta), delta
            )


if __name__ == "__main__":
    ref = {}
    for folder in map(Path, sys.argv[1:]):
        groups = {}
        for path in folder.glob("*.log"):
            i, scale, threads = path.stem.split("-")
            arrival, summary = path.read_text().splitlines()[-2:]
            game = json.loads(summary)
            game["wall_ms"] = json.loads(arrival)["t_ms"]
            assert game["interval"] == float(scale) and game["paths"] == 132
            keys = [(r["seq"], r["n"]) for r in game["aims"]]
            assert ref.setdefault(i, keys) == keys
            assert all(f["delay"] >= 0 for f in game["fits"])
            assert [r["paths"] for r in game["checkpoints"]] == [8, 15, 30, 60, 96, 128]
            for r in game["checkpoints"]:
                assert r["paths_fitted"] <= r["paths"]
                if "sparse" in r:
                    assert r["sparse"]["paths_fitted"] <= r["paths"]
            groups.setdefault((scale, threads), {})[int(i)] = game
        for key, panel in sorted(groups.items()):
            print(folder.name, key)
            report([panel[i] for i in range(8)])
        if ("1", "10") in groups:
            deltas = []
            for i in range(8):
                one, ten = [groups[("1", t)][i]["aims"] for t in ("1", "10")]
                deltas.append(
                    sum(
                        b["ordinary"]["hit"] - a["ordinary"]["hit"]
                        for a, b in zip(one, ten)
                        if 8 <= a["n"] < 96
                    )
                )
            print("10 vs 1 threads at 8–95 paths", paired(deltas), deltas)

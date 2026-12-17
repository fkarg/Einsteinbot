"""Summarize late.patch output on the same captured decisions or path prefixes."""

import argparse
import json
from pathlib import Path
from statistics import mean, median, stdev


def field(m, kind="explored"):
    key = f"field_{kind}_rmse"
    return m[key] / m[f"{key}_flat"]


def future(m):
    values = [v for v in m["future"] if v is not None]
    return median(values) if values else None


def controls(games):
    print(
        "map explored future recall2 spurious unexplored whole microseconds better_vs_ordinary better_vs_fresh"
    )
    for n in ("12", "60", "128", "192"):
        rows = [g[n] for g in games if n in g]
        print(n, len(rows), "median prefix", median(r["n"] for r in rows))
        delta = [field(r["post1200"]) - field(r["fresh"]) for r in rows]
        print(
            "polish median delta, better/tied/worse ±.005",
            median(delta),
            sum(d < -0.005 for d in delta),
            sum(abs(d) <= 0.005 for d in delta),
            sum(d > 0.005 for d in delta),
        )
        complete = {
            key: {
                i
                for i, r in enumerate(rows)
                if r[key]["k"] == r[key]["recall2"] == r[key]["k_true"]
            }
            for key in ("ordinary", "fresh", "post1200")
        }
        print("all centers", {k: len(v) for k, v in complete.items()})
        joint = [rows[i] for i in complete["ordinary"] & complete["fresh"]]
        if joint:
            print(
                "joint",
                len(joint),
                sum(field(r["ordinary"]) < field(r["fresh"]) for r in joint),
                *[median(field(r[k]) for r in joint) for k in ("ordinary", "fresh")],
            )
        for key in (
            "ordinary",
            "frozen",
            "fresh",
            "post300",
            "post1200",
            "refit",
            "dense",
        ):
            if key not in rows[0]:
                continue
            metrics = [
                field,
                future,
                lambda m: m["recall2"],
                lambda m: m["spurious"],
                lambda m: field(m, "unexplored"),
                lambda m: field(m, "whole"),
                lambda m: m["us"],
            ]
            result = []
            for fn in metrics:
                vals = [v for r in rows if (v := fn(r[key])) is not None]
                result.append(f"{median(vals):.5g}" if vals else "n/a")
            print(
                key,
                *result,
                *(
                    sum(field(r[key]) < field(r[base]) for r in rows)
                    for base in ("ordinary", "fresh")
                ),
            )


def aim(games):
    for n in ("5", "8", "12", "16", "24", "32", "44", "60"):
        fits = [x[n] for x in games if n in x]
        if fits:
            print(
                n,
                len(fits),
                median(m["us"] for m in fits),
                *[
                    (
                        median(field(m[a]) for m in fits),
                        sum(not m[a]["valid"] for m in fits),
                    )
                    for a in ("fresh", "polish")
                ],
            )
    print(
        "prefix window, guard, decisions, hits/commands/speed, paired median mean sd wins losses min max"
    )
    for lo, hi in [(5, 16), (16, 44), (44, 96), (5, 96)]:
        for guard in (False, True):
            pairs = []
            deltas = []
            for g in games:
                delta = 0
                for d in g["choices"]:
                    if lo <= d["n"] < hi:
                        a = d["fresh"]
                        b = (
                            d["polish"]
                            if not guard or g[str(d["n"])]["polish"]["valid"]
                            else a
                        )
                        pairs.append((a, b))
                        delta += b["hit"] - a["hit"]
                deltas.append(delta)
            print(
                lo,
                hi,
                guard,
                len(pairs),
                [
                    [sum(d[i][k] for d in pairs) for k in ("hit", "fired", "v")]
                    for i in (0, 1)
                ],
                median(deltas),
                mean(deltas),
                stdev(deltas),
                sum(z > 0 for z in deltas),
                sum(z < 0 for z in deltas),
                min(deltas),
                max(deltas),
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--aim", action="store_true")
    parser.add_argument("files", type=Path, nargs="+")
    args = parser.parse_args()
    games = [json.loads(path.read_text()) for path in args.files]
    (aim if args.aim else controls)(games)

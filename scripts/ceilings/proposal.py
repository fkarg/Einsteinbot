"""Summarize paired frozen ordinary-estimator audits, one JSONL per layout."""

import json
import random
import statistics as stats
import sys
from pathlib import Path


def read(path):
    rows = {}
    with Path(path).open() as f:
        for record in map(json.loads, f):
            if "n" not in record:
                continue
            n = record["n"]
            assert n not in rows
            rows[n] = record
    assert set(rows) == {32, 60, 96, 128}, (path, rows.keys())
    return rows


def metrics(score):
    v = {}
    for region in ("explored", "unexplored", "whole"):
        k = f"field_{region}_rmse"
        v[region] = score[k] / score[k + "_flat"]
    v["recall"] = score["recall2"]
    v["spurious"] = score["spurious"]
    future = [x for x in score["future"] if x is not None]
    v["future"] = stats.median(future) if future else None
    return v


def compare(row, cached, budget):
    n = row["n"]
    source = {32: 24, 60: 32, 96: 60, 128: 60}[n] if cached else n
    candidate = row[str(source)]
    audit = candidate[str(budget)]
    published = row["published"]
    chosen = audit["new"] if audit["adopt"] else published
    old = row[str(n)]["12"]["old"]
    ms = audit["cpu_ms"]
    fit = 0 if cached else candidate["fit_ms"]
    result = {
        "adopt": audit["adopt"],
        "contacts": row["unmatched"] > 0,
        "cpu": ms,
        "fit": fit,
        "decisions": len(row["delay"]),
    }
    for key, score in (
        ("base", published),
        ("audit", chosen),
        ("raw", candidate["raw"]),
        ("refit", old),
    ):
        result[key] = metrics(score)
        assert len(score["hits"]) == result["decisions"]
        result[key]["hits"] = sum(x[0] for x in score["hits"])
        result[key]["commands"] = sum(x[1] for x in score["hits"])
        if key == "refit":
            continue
        ready = row["lag"] + {"base": 0, "audit": ms + fit, "raw": fit}[key]
        result[key]["delayed"] = sum(
            (x if t >= ready else b)[0]
            for t, x, b in zip(row["delay"], score["hits"], published["hits"])
        )
    return result


def summarize(rows):
    print(
        "snapshots",
        len(rows),
        "adopted",
        sum(r["adopt"] for r in rows),
        "contacts",
        sum(r["contacts"] for r in rows),
        "decisions",
        sum(r["decisions"] for r in rows),
    )
    for k in ("fit", "cpu"):
        times = sorted(r[k] for r in rows)
        print(
            k,
            "median / mean / p90",
            *[
                round(x, 2)
                for x in (
                    stats.median(times),
                    stats.mean(times),
                    times[int(0.9 * (len(times) - 1))],
                )
            ],
        )
    for arm in ("base", "refit", "raw", "audit"):
        keys = (
            ["hits", "commands"] if arm == "refit" else ["hits", "commands", "delayed"]
        )
        print(arm, " / ".join(keys), *[sum(r[arm][k] for r in rows) for k in keys])
    for k in (
        "explored",
        "unexplored",
        "whole",
        "recall",
        "spurious",
        "future",
        "hits",
    ):
        a = [
            (r["base"][k], r["audit"][k])
            for r in rows
            if r["base"][k] is not None and r["audit"][k] is not None
        ]
        if not a:
            continue
        d = [y - x for x, y in a]
        raw = [r["raw"][k] for r in rows if r["raw"][k] is not None]
        print(
            k,
            "pairs",
            len(a),
            "raw median",
            round(stats.median(raw), 6) if raw else None,
            "median base / audit / paired delta / min / max",
            *[
                round(x, 6)
                for x in (
                    stats.median(x for x, y in a),
                    stats.median(y for x, y in a),
                    stats.median(d),
                    min(d),
                    max(d),
                )
            ],
            "down / up",
            sum(x < 0 for x in d),
            sum(x > 0 for x in d),
        )


def equal_budget(games):
    """Use exactly the same 12-evaluation builder for either starting point."""
    deltas = []
    chosen = []
    accepted_better = missed_better = 0
    by_layout = []
    for game in games:
        gained = 0
        for n in (96, 128):
            row = game[n]
            trial = row[str(n)]["12"]
            old = trial["old"]
            new = trial["new"]
            winner = new if trial["adopt"] else old
            gained += sum(a[0] - b[0] for a, b in zip(winner["hits"], old["hits"]))
            better = metrics(new)["explored"] < metrics(old)["explored"]
            accepted_better += trial["adopt"] and better
            missed_better += not trial["adopt"] and better
            assert len(old["future"]) == len(new["future"])
            pairs = [
                (a, b)
                for a, b in zip(winner["future"], old["future"])
                if a is not None and b is not None
            ]
            chosen.extend(pairs)
            if pairs:
                deltas.append(
                    stats.median(a for a, b in pairs)
                    - stats.median(b for a, b in pairs)
                )
        by_layout.append(gained)
    rng = random.Random(42)
    boot = sorted(
        stats.median(rng.choices(by_layout, k=len(by_layout))) for _ in range(10000)
    )
    print("Matched 12-evaluation comparison, fresh at 96 and 128")
    print(
        "Better explored proposals accepted / rejected", accepted_better, missed_better
    )
    print("Future pairs / snapshot median delta", len(chosen), stats.median(deltas))
    print("Paired hits", by_layout)
    print(
        "Median / bootstrap 2.5% and 97.5% / mean / sample SD",
        stats.median(by_layout),
        boot[250],
        boot[9749],
        round(stats.mean(by_layout), 3),
        round(stats.stdev(by_layout), 3) if len(by_layout) > 1 else None,
    )


def report(games):
    equal_budget(games)
    for cached in (False, True):
        for budget in (0, 12):
            trials = [
                {n: compare(row, cached, budget) for n, row in game.items()}
                for game in games
            ]
            for n in (32, 60, 96, 128):
                print("cached", cached, "budget", budget, "prefix", n)
                summarize([trial[n] for trial in trials])
            for contacts in (False, True):
                print("96 and 128, contacts only", contacts)
                rows = [
                    [
                        trial[n]
                        for n in (96, 128)
                        if not contacts or trial[n]["contacts"]
                    ]
                    for trial in trials
                ]
                rows = [g for g in rows if g]
                flat = [r for g in rows for r in g]
                if not flat:
                    continue
                summarize(flat)
                for arm in ("raw", "audit"):
                    for k in ("hits", "delayed"):
                        d = [
                            sum(r[arm][k] - r["base"]["hits"] for r in g) for g in rows
                        ]
                        print(
                            arm,
                            k,
                            "delta median / mean / SD / range / better / tied / worse",
                            stats.median(d),
                            round(stats.mean(d), 3),
                            round(stats.stdev(d), 3) if len(d) > 1 else None,
                            min(d),
                            max(d),
                            sum(x > 0 for x in d),
                            d.count(0),
                            sum(x < 0 for x in d),
                        )


if __name__ == "__main__":
    report([read(p) for p in sys.argv[1:]])

"""Paired geometric hits per recorded game. Pass one CPU panel at a time."""

import json
import sqlite3
import sys
from contextlib import closing
from pathlib import Path
from statistics import mean, median, stdev


def report(games, lo, hi):
    samples = [[r for r in g if lo <= r["k"] < hi] for g in games]
    assert all(samples)
    print(lo, hi, len(samples), sum(map(len, samples)))
    print(
        "arm hits proposals sum_speed median mean sd min max W T L median_hit_rate_delta_pp n_rates"
    )
    for arm in (
        "fixed",
        "opening",
        "sparse",
        "polish",
        "both",
        "gate",
        "once",
        "corrected_gate",
        "pressure",
        "logged",
        *(("rank", "combo") if "rank" in samples[0][0] else ()),
    ):
        rates = []
        gains = []
        scores = []
        for game in samples:
            gain = 0
            shots = baseline_shots = hits = 0
            switched = False
            for r in game:
                early = r["k"] < 96
                base = r["sparse" if early else "ordinary"]
                if arm == "fixed":
                    score = base
                elif arm == "opening":
                    score = r["polish"] if early else base
                elif arm == "once":
                    switched |= not early and r["low"]
                    score = base if switched else r["polish"]
                elif arm in {"gate", "corrected_gate", "pressure"}:
                    prefer = (
                        r["low"]
                        if arm != "pressure"
                        else r["pending"] < 3 and r["unmatched"] == 0
                    )
                    alternative = r["both" if arm == "corrected_gate" else "polish"]
                    score = base if not early and prefer else alternative
                else:
                    score = r[arm]
                gain += score["hit"] - base["hit"]
                shots += score["paid"]
                baseline_shots += base["paid"]
                hits += score["hit"]
                scores.append(score)
            if shots and baseline_shots:
                rates.append(100 * (hits / shots - (hits - gain) / baseline_shots))
            gains.append(gain)
        print(
            arm,
            sum(r["hit"] for r in scores),
            sum(r["paid"] for r in scores),
            sum(r["cmd"][0] for r in scores if r["cmd"]),
            median(gains),
            round(mean(gains), 2),
            round(stdev(gains), 2),
            min(gains),
            max(gains),
            sum(x > 0 for x in gains),
            gains.count(0),
            sum(x < 0 for x in gains),
            round(median(rates), 2) if rates else None,
            len(rates),
        )


if __name__ == "__main__":
    games = []
    for path in sys.argv[1:]:
        data = [json.loads(line) for line in Path(path).read_text().splitlines()]
        uri = (
            Path(path).with_name("eval.db").resolve().as_uri() + "?mode=ro&immutable=1"
        )
        with closing(sqlite3.connect(uri, uri=True)) as db:
            low = {
                seq
                for seq, raw in db.execute(
                    "select sequence,data_json from diagnostics where capture_id=2 and kind='target_decision'"
                )
                if (json.loads(raw)["map_belief"] or {}).get(
                    "residual_correction_unavailable_reason"
                )
                == "scale_below_threshold"
            }
        for r in data:
            r["low"] = r["seq"] in low
        games.append(
            [
                r
                for r in data
                if r["k"] < 96 or (r["source"] == "online" and r["fitted"] <= r["k"])
            ]
        )
    for lo, hi in [
        (5, 96),
        (96, 192),
        (192, float("inf")),
        (96, float("inf")),
        (5, float("inf")),
    ]:
        report(games, lo, hi)

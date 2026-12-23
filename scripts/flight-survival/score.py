#!/usr/bin/env python3
"""Var minus Base per bot, paired within each match, with 95% intervals over matches.

    python3 score.py RUN_DIR...    (run directories of one line-up are pooled)
"""
import json
import math
import statistics as st
import sys
from pathlib import Path


def t95(df):
    table = {1: 12.7, 2: 4.3, 3: 3.18, 4: 2.78, 5: 2.57, 6: 2.45, 7: 2.36, 8: 2.31, 9: 2.26, 10: 2.23}
    return table.get(df, 1.96 + 2.5 / df)


def match_rows(block):
    """{metric: (mean of the Base bots, mean of the Var bots)} of one match."""
    result, seconds = block["result"], block["result"]["seconds"]
    arms = {slot: entry["name"][:3] for slot, entry in enumerate(block["entries"])}
    rows = {}

    def add(metric, values):
        rows[metric] = tuple(st.mean(v for slot, v in values.items() if arms[slot] == arm) for arm in ("Bas", "Var"))

    players = dict(enumerate(result["summary"]["players"]))
    minutes, shots = seconds / 60, {slot: max(1, p["shots"]) for slot, p in players.items()}
    add("kills/min", {s: p["kills"] / minutes for s, p in players.items()})
    add("points/min", {p["slot"]: p["points"] / minutes for p in result["players"]})
    add("deaths/min", {s: p["deaths"] / minutes for s, p in players.items()})
    add("shots/min", {s: p["shots"] / minutes for s, p in players.items()})
    add("hit %", {s: 100 * p["hits"] / shots[s] for s, p in players.items()})
    add("lost %", {s: 100 * p["overwritten"] / shots[s] for s, p in players.items()})
    add("kills/100 energy", {s: 100 * p["kills"] / max(1, p["energy_spent"]) for s, p in players.items()})
    for third in range(3):
        start, end = (seconds * 60 * third / 3, seconds * 60 * (third + 1) / 3)
        kills = dict.fromkeys(players, 0.0)
        for hit in result["hits"]:
            if hit["killer"] in kills and hit["killer"] != hit["victim"] and start <= hit["step"] < end:
                kills[hit["killer"]] += 3 / minutes
        add(f"kills/min, third {third + 1}", kills)
    return rows


def main():
    matches = [match_rows(json.loads(path.read_text()))
               for run in sys.argv[1:] for path in sorted(Path(run).glob("main-b*/block.json"))]
    print(f"{len(matches)} matches{'':12}{'Base':>7}{'Var':>7}   Var-Base")
    for metric in matches[0]:
        pairs = [rows[metric] for rows in matches]
        diffs = [var - base for base, var in pairs]
        half = t95(len(diffs) - 1) * st.stdev(diffs) / math.sqrt(len(diffs)) if len(diffs) > 1 else math.nan
        print(f"{metric:22}{st.mean(b for b, _ in pairs):7.1f}{st.mean(v for _, v in pairs):7.1f}"
              f"   {st.mean(diffs):+5.1f} ±{half:.1f}   better in {sum(d > 0 for d in diffs)}")


if __name__ == "__main__":
    main()

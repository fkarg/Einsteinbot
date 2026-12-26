#!/usr/bin/env python3
"""Score timeline runs and emit timeline.json + timeline.csv for interactive graphing.

    python3 scripts/timeline/score.py runs/timeline/run10 --json out/timeline.json --csv out/timeline.csv
"""

import argparse
import csv
import json
import math
import statistics as st
from pathlib import Path

METRICS = [
    "kills_per_min",
    "kills_0_20",
    "kills_20_60",
    "real_kills_per_min",
    "dummy_kills_per_min",
    "points_per_min",
    "deaths_per_min",
    "shots_per_min",
    "kills_per_shot",
    "energy_per_shot",
    "kills_per_100e",
    "lost_pct",
    "cpu_s",
]


def t95(df):
    table = {1: 12.706, 2: 4.303, 3: 3.182, 4: 2.776, 5: 2.571, 6: 2.447, 7: 2.365, 8: 2.306, 9: 2.262, 10: 2.228}
    return table.get(df, 1.96 + 2.5 / df)


def summarize(values):
    clean = [v for v in values if v is not None and not math.isnan(v)]
    if not clean:
        return {"n": 0, "mean": None, "median": None, "sd": None, "ci95": None, "values": values}
    mean = st.mean(clean)
    median = st.median(clean)
    if len(clean) > 1:
        sd = st.stdev(clean)
        ci95 = t95(len(clean) - 1) * sd / math.sqrt(len(clean))
    else:
        sd = 0.0
        ci95 = None
    return {
        "n": len(clean),
        "mean": round(mean, 4),
        "median": round(median, 4),
        "sd": round(sd, 4),
        "ci95": round(ci95, 4) if ci95 is not None else None,
        "values": [round(v, 4) if v is not None else None for v in values],
    }


def score_block(block_dir):
    meta = json.loads((block_dir / "block.json").read_text())
    result = meta["result"]
    seconds = result["seconds"]
    minutes = seconds / 60.0
    names = [e["name"] for e in meta["entries"]]
    by_slot_points = {p["slot"]: p["points"] for p in result["players"]}
    by_slot_deaths = {p["slot"]: p["deaths"] for p in result["players"]}
    summary_players = result["summary"]["players"] if result.get("summary") else None

    split_step = min(result["ticks"], 20 * 60)
    early_min = split_step / 3600.0
    late_min = max(0.0, (result["ticks"] - split_step) / 3600.0)

    kills = {n: 0 for n in names}
    kills_early = {n: 0 for n in names}
    kills_late = {n: 0 for n in names}
    real_kills = {n: 0 for n in names}
    dummy_kills = {n: 0 for n in names}

    for hit in result["hits"]:
        k, v = names[hit["killer"]], names[hit["victim"]]
        if k == v:
            continue
        kills[k] += 1
        if hit["step"] < split_step:
            kills_early[k] += 1
        else:
            kills_late[k] += 1
        if v.lower().startswith("dummy"):
            dummy_kills[k] += 1
        else:
            real_kills[k] += 1

    per_bot = {}
    for slot, name in enumerate(names):
        s = summary_players[slot] if summary_players else {}
        shots = s.get("shots", 0)
        overwritten = s.get("overwritten", 0)
        energy_spent = s.get("energy_spent", 0.0)
        cpu_path = block_dir / f"{name}.cpu.json"
        cpu_s = json.loads(cpu_path.read_text())["total_s"] if cpu_path.exists() else None

        per_bot[name] = {
            "kills_per_min": kills[name] / minutes,
            "kills_0_20": (kills_early[name] / early_min) if early_min > 0 else None,
            "kills_20_60": (kills_late[name] / late_min) if late_min > 0 else None,
            "real_kills_per_min": real_kills[name] / minutes,
            "dummy_kills_per_min": dummy_kills[name] / minutes,
            "points_per_min": by_slot_points[slot] / minutes,
            "deaths_per_min": by_slot_deaths[slot] / minutes,
            "shots_per_min": shots / minutes,
            "kills_per_shot": (kills[name] / shots) if shots > 0 else None,
            "energy_per_shot": (energy_spent / shots) if shots > 0 else None,
            "kills_per_100e": (100.0 * kills[name] / energy_spent) if energy_spent > 0 else None,
            "lost_pct": (100.0 * overwritten / shots) if shots > 0 else None,
            "cpu_s": cpu_s,
        }
    return {"seed": meta["seed"], "seconds": seconds, "bots": per_bot}


def collect_milestone(m_dir):
    info = json.loads((m_dir / "milestone.json").read_text())
    block_paths = sorted(m_dir.glob("**/main-b*/block.json"))
    matches = sorted((score_block(p.parent) for p in block_paths), key=lambda m: m["seed"])
    bots = sorted({name for m in matches for name in m["bots"]})
    agg = {}
    for bot in bots:
        agg[bot] = {
            metric: summarize([m["bots"][bot][metric] for m in matches if bot in m["bots"]])
            for metric in METRICS
        }
    return {
        **info,
        "matches_scored": len(matches),
        "seeds": [m["seed"] for m in matches],
        "bots": agg,
    }


def fmt(stat, digits=2):
    v = stat.get("mean")
    if v is None:
        return "   -  "
    return f"{v:{digits + 4}.{digits}f}"


def print_table(rows):
    header = (
        f"{'#':>2} {'Commit':<7} {'Date':<10} {'N':>2} "
        f"{'k/m':>6} {'±ci':>5} {'@0-20':>6} {'@20-60':>6} {'real':>6} {'dum':>6} "
        f"{'pts/m':>6} {'d/m':>6} {'sh/m':>6} {'k/sh':>6} {'e/sh':>6} {'k/100e':>6} {'lost%':>6} {'CPU':>6}  Label"
    )
    print(header)
    print("-" * len(header))
    for r in rows:
        c = r["bots"].get("Cand", {})
        if not c:
            continue
        ci = c["kills_per_min"].get("ci95")
        ci_s = f"{ci:5.1f}" if ci is not None else "    -"
        print(
            f"{r['index']:2d} {r['commit']:<7} {r['date']:<10} {r['matches_scored']:2d} "
            f"{fmt(c['kills_per_min'], 1)} {ci_s} {fmt(c['kills_0_20'], 1)} {fmt(c['kills_20_60'], 1)} "
            f"{fmt(c['real_kills_per_min'], 1)} {fmt(c['dummy_kills_per_min'], 1)} "
            f"{fmt(c['points_per_min'], 1)} {fmt(c['deaths_per_min'], 1)} {fmt(c['shots_per_min'], 1)} "
            f"{fmt(c['kills_per_shot'], 3)} {fmt(c['energy_per_shot'], 2)} {fmt(c['kills_per_100e'], 2)} "
            f"{fmt(c['lost_pct'], 1)} {fmt(c['cpu_s'], 1)}  {r['label']}"
        )


def write_csv(rows, path):
    fieldnames = ["index", "commit", "date", "kind", "label", "annotation", "matches"]
    for m in METRICS:
        fieldnames.extend([f"{m}_mean", f"{m}_ci95"])
    for ref in ("Anchor", "Gravitoast"):
        fieldnames.append(f"{ref.lower()}_kills_per_min_mean")
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=fieldnames)
        w.writeheader()
        for r in rows:
            c = r["bots"].get("Cand", {})
            out = {
                "index": r["index"],
                "commit": r["commit"],
                "date": r["date"],
                "kind": r["kind"],
                "label": r["label"],
                "annotation": r["annotation"],
                "matches": r["matches_scored"],
            }
            for m in METRICS:
                stat = c.get(m, {})
                out[f"{m}_mean"] = stat.get("mean")
                out[f"{m}_ci95"] = stat.get("ci95")
            for ref in ("Anchor", "Gravitoast"):
                out[f"{ref.lower()}_kills_per_min_mean"] = (
                    r["bots"].get(ref, {}).get("kills_per_min", {}).get("mean")
                )
            w.writerow(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run_dirs", nargs="+", type=Path)
    parser.add_argument("--json", dest="json_out", type=Path, default=None)
    parser.add_argument("--csv", dest="csv_out", type=Path, default=None)
    args = parser.parse_args()

    milestone_dirs = []
    for root in args.run_dirs:
        if (root / "milestone.json").exists():
            milestone_dirs.append(root)
        else:
            milestone_dirs.extend(sorted(p.parent for p in root.glob("*/milestone.json")))

    rows = sorted((collect_milestone(d) for d in milestone_dirs), key=lambda r: r["index"])
    print_table(rows)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps({"metrics": METRICS, "milestones": rows}, indent=2) + "\n")
    if args.csv_out:
        write_csv(rows, args.csv_out)


if __name__ == "__main__":
    main()

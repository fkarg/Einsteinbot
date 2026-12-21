#!/usr/bin/env python3
"""Paired analysis of metrics.py rows: ARM minus BASE per pair (seed), per metric and phase.

For each metric it prints the arm means, the mean within-pair difference with a 95% t interval
and a pair-bootstrap interval (scripts/paired_compare.py), the median, extremes, sample variance
and standard deviation of paired differences, the standard error of their mean, and win counts.
Each seed contributes one difference after averaging repeats within each arm. The pairing
check compares planets and initial spawns for every pair and round.

    python3 analyze.py pilot.jsonl --base old --arm new [--load runs/pilot/load.jsonl]
    python3 analyze.py pilot.jsonl --base old --arm new --plan kills_per_min --effect 2
"""
import argparse
import json
import math
import statistics as st
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import paired_compare  # noqa: E402  (scripts/paired_compare.py)

METRICS = ["kills_per_min", "deaths_per_min", "points_per_min", "shots_per_min", "kills_per_deliberate_launch",
           "kills_per_finished_launch", "eviction_rate", "energy_per_shot", "kills_per_100_energy",
           "flight_ticks", "late_ticks", "late_share", "shot_bytes_per_command",
           "shot_and_poll_bytes_per_min", "hit_deferrals_per_min"]


def t_quantile(p, df):
    """Quantile of Student's t (p > 0.5) by bisection on its CDF (Simpson integration)."""
    c = math.exp(math.lgamma((df + 1) / 2) - math.lgamma(df / 2)) / math.sqrt(df * math.pi)

    def cdf(x, n=2000):
        h = x / n
        f = [c * (1 + (i * h) ** 2 / df) ** (-(df + 1) / 2) for i in range(n + 1)]
        return 0.5 + h / 3 * (f[0] + f[-1] + 4 * sum(f[1:-1:2]) + 2 * sum(f[2:-1:2]))

    lo, hi = 0.0, 100.0
    for _ in range(60):
        mid = (lo + hi) / 2
        lo, hi = (mid, hi) if cdf(mid) < p else (lo, mid)
    return (lo + hi) / 2


def windows(rows):
    keys = set()
    for r in rows:
        keys.update(k for k in r if "@" in k)
    return [""] + sorted({"@" + k.split("@", 1)[1] for k in keys},
                         key=lambda w: (not w[1].isdigit(), float(w[1:].split("-")[0]) if w[1].isdigit() else 0, w))


def pairing(rows, base, arm):
    """Per round: (pairs with equal planets, equal spawns, pairs compared)."""
    by = defaultdict(dict)
    for r in rows:
        by[r["world"]][r["arm"]] = r
    out = defaultdict(lambda: [0, 0, 0])
    for games in by.values():
        if base in games and arm in games:
            a, b = games[base]["layout"], games[arm]["layout"]
            for rnd in a:
                if rnd in b:
                    out[rnd][0] += a[rnd]["planets"] == b[rnd]["planets"]
                    out[rnd][1] += a[rnd]["spawns"] == b[rnd]["spawns"]
                    out[rnd][2] += 1
    return dict(sorted(out.items()))


def compare(rows, metric, base, arm, boot):
    res = paired_compare.compare(rows, metric, base, arm, boot=boot)
    if res is None:  # e.g. fire lateness, which only the P6 build records
        only = {a: [r[metric] for r in rows if r["arm"] == a and r.get(metric) is not None]
                for a in (base, arm)}
        if not any(only.values()):
            return None
        return {"metric": metric, "pairs": 0, "only": {a: st.fmean(v) for a, v in only.items() if v}}
    d = [p["diff"] for p in res["per_layout"]]
    n = len(d)
    sd = st.stdev(d) if n > 1 else math.nan
    se = sd / math.sqrt(n) if n > 1 else None
    half = t_quantile(0.975, n - 1) * se if se is not None else math.nan
    low = min(res["per_layout"], key=lambda p: p["diff"])
    high = max(res["per_layout"], key=lambda p: p["diff"])
    return {"metric": metric, "pairs": n,
            "base_mean": st.fmean(st.fmean(p["base"]) for p in res["per_layout"]),
            "arm_mean": st.fmean(st.fmean(p["arm"]) for p in res["per_layout"]),
            "mean_diff": res["mean_diff"], "t_ci": (res["mean_diff"] - half, res["mean_diff"] + half),
            "boot_ci": res["mean_ci"], "sd_diff": sd,
            "median_diff": res["median_diff"], "variance_diff": st.variance(d) if n > 1 else None,
            "se_mean_diff": se, "min_diff": low["diff"], "min_world": low["world"],
            "max_diff": high["diff"], "max_world": high["world"],
            "up": sum(x > 0 for x in d), "down": sum(x < 0 for x in d), "equal": sum(x == 0 for x in d),
            "sign_test_p": paired_compare.sign_test_p(sum(x > 0 for x in d), sum(x < 0 for x in d))}


def fmt(x, digits=3):
    return "-" if x is None or (isinstance(x, float) and math.isnan(x)) else f"{x:.{digits}g}"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="+")
    ap.add_argument("--base", default="old")
    ap.add_argument("--arm", default="new")
    ap.add_argument("--metric", action="append", help=f"default: {', '.join(METRICS)}")
    ap.add_argument("--boot", type=int, default=4000)
    ap.add_argument("--load", action="append", default=[], help="pairs.py load.jsonl files")
    ap.add_argument("--plan", help="metric to size a confirmatory batch for, from the sd of its differences")
    ap.add_argument("--effect", type=float, action="append", default=[], help="smallest worthwhile effect(s)")
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args()
    rows = [r for r in paired_compare.load(args.files) if r["arm"] in (args.base, args.arm)]
    # Older result rows used a different name for the same referee-kill ratio.
    for row in rows:
        for key in list(row):
            name, sep, phase = key.partition("@")
            if name == "hits_per_shot":
                row.setdefault(f"kills_per_deliberate_launch{sep}{phase}", row[key])
    results = []
    for w in windows(rows):
        for m in args.metric or METRICS:
            res = compare(rows, m + w, args.base, args.arm, args.boot)
            if res:
                results.append(res)
    if args.json:
        print(json.dumps(results))
        return

    games = defaultdict(int)
    for r in rows:
        games[r["arm"]] += 1
    print(f"games: {dict(games)}; arms {args.arm} - {args.base}")
    print("pairing (round: equal planets / equal spawns / pairs): "
          + ", ".join(f"{k}: {v[0]}/{v[1]}/{v[2]}" for k, v in pairing(rows, args.base, args.arm).items()))
    loads = [json.loads(line)["load1"] for f in args.load for line in open(f) if line.strip()]
    loads += [r[k] for r in rows for k in ("load_start", "load_end")] if not loads else []
    if loads:
        q = st.quantiles(loads, n=10)
        print(f"1-min load: min {min(loads):.1f}, p10 {q[0]:.1f}, median {st.median(loads):.1f}, "
              f"p90 {q[-1]:.1f}, max {max(loads):.1f} ({len(loads)} samples)")
    cpu = defaultdict(list)
    for r in rows:
        if r.get("focal_cpu_s"):
            cpu[r["arm"]].append(r["focal_cpu_s"])
    print("focal CPU s per game: " + ", ".join(f"{a} {st.fmean(v):.0f}" for a, v in cpu.items()))
    print()
    print(f"| metric | seeds | {args.base} | {args.arm} | mean Δ | SE of mean Δ | "
          "95% t CI | 95% bootstrap CI | up/down/equal |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in results:
        if not r["pairs"]:
            only = ", ".join(f"{a} {fmt(v)}" for a, v in r["only"].items())
            print(f"| {r['metric']} | 0 | | | | | | | only one arm: {only} |")
            continue
        print(f"| {r['metric']} | {r['pairs']} | {fmt(r['base_mean'])} | {fmt(r['arm_mean'])} | "
              f"{r['mean_diff']:+.3g} | {fmt(r['se_mean_diff'])} | [{r['t_ci'][0]:+.3g}, {r['t_ci'][1]:+.3g}] | "
              f"[{r['boot_ci'][0]:+.3g}, {r['boot_ci'][1]:+.3g}] | "
              f"{r['up']}/{r['down']}/{r['equal']} |")
    print("\nPaired differences across seeds (repeats averaged within each arm)")
    print("| metric | median Δ | variance | SD | minimum Δ (seed) | maximum Δ (seed) |")
    print("|---|---|---|---|---|---|")
    for r in results:
        if r["pairs"]:
            print(f"| {r['metric']} | {r['median_diff']:+.3g} | {fmt(r['variance_diff'])} | "
                  f"{fmt(r['sd_diff'])} | {r['min_diff']:+.3g} ({r['min_world']}) | "
                  f"{r['max_diff']:+.3g} ({r['max_world']}) |")
    if args.plan:
        sd = next(r["sd_diff"] for r in results if r["metric"] == args.plan and r["pairs"])
        z = paired_compare.Z_ALPHA + paired_compare.Z_POWER
        print(f"\n{args.plan}: sd of pair differences {sd:.3g}")
        for e in args.effect:
            n = math.ceil((z * sd / e) ** 2)
            print(f"  effect {e:g}: {n} pairs for 80% power, two-sided 5% (normal approximation; "
                  f"about {n + 2} with the t correction)")


if __name__ == "__main__":
    main()

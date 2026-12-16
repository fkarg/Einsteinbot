#!/usr/bin/env python3
"""Paired comparison of replay arms with layouts as the unit and repeats nested.

Reads JSON lines with an arm, a repeat, a world and metrics, either flat
(`{"arm", "rep", "world", ...metrics}`, as `jq '. + {arm, rep}'` writes) or nested
(`{"arm", "rep", "world_arg", "r": {...}}`, as scripts/paced_panel.sh writes). Metrics are looked
up in the row, its `r`, and their `opening_quality`; dotted names index nested objects. A missing
`*_ms` time (threshold never reached) is censored at the end of the replay (`recorded_ms` or `paths * period_ms`).

For every metric and every arm against the base arm it reports the per-layout difference of the
repeat means; the panel mean and median difference with a layout-level bootstrap interval
(layouts resampled, then repeats within each layout and arm); sign-flip and Wilcoxon p-values;
win/loss counts; the noise split (repeat sd within a layout vs how the arm effect varies between
layouts, both robust to the occasional jumping run); and, per `--effect`, the power of the
Wilcoxon test against a shift on every layout at 12-80 layouts, simulated from this comparison's
per-layout differences, and the layouts a change of the mean needs at 1, 2 and 4 repeats (normal
approximation on the full variances, jumps and flips included).

    scripts/paired_compare.py runs.jsonl --base base --metric sustained_field_threshold_ms --effect 50
"""
import argparse
import json
import math
import random
import statistics as st
from collections import defaultdict

DEFAULT_METRICS = ["sustained_field_threshold_ms", "mean_explored_rmse_ratio", "recall2",
                   "final_explored_rmse"]
HIGHER_IS_BETTER = {"recall2", "recall15", "paths_fitted", "k", "completed"}
Z_ALPHA, Z_POWER = 1.959964, 0.841621  # two-sided 5%, 80% power


def load(paths):
    rows = []
    for path in paths:
        with open(path) as f:
            rows.extend(json.loads(line) for line in f if line.strip())
    return rows


def world(row):
    return row.get("world_arg") or row.get("world") or row.get("r", {}).get("world")


def value(row, metric):
    """The metric of a run, or None."""
    parts = metric.split(".")
    for scope in (row, row.get("r", {})):
        for obj in (scope, scope.get("opening_quality", {})):
            if parts[0] not in obj:
                continue
            v = obj
            for part in parts:
                v = v.get(part) if isinstance(v, dict) else None
            if v is None and metric.endswith("_ms"):
                r = row.get("r", row)
                if "recorded_ms" in r:
                    return float(r["recorded_ms"])
                if "paths" in r and "period_ms" in r:
                    return float(r["paths"] * r["period_ms"])
            return v
    return None


def cells(rows, metric):
    """{world: {arm: [values over repeats]}}, in first-seen world order."""
    out = defaultdict(lambda: defaultdict(list))
    for row in rows:
        v = value(row, metric)
        if v is not None:
            out[world(row)][row["arm"]].append(float(v))
    return out


def paired(by_world, base, arm):
    """[(world, base repeats, arm repeats)] for worlds that have both arms."""
    return [(w, arms[base], arms[arm]) for w, arms in by_world.items()
            if arms.get(base) and arms.get(arm)]


def diffs(pairs):
    return [st.fmean(b) - st.fmean(a) for _, a, b in pairs]


def bootstrap(pairs, stat, n, rng):
    """Percentile 95% interval of `stat` over layout-level resamples with nested repeats."""
    out = []
    for _ in range(n):
        sample = []
        for _ in pairs:
            _, a, b = pairs[rng.randrange(len(pairs))]
            sample.append(st.fmean(rng.choices(b, k=len(b))) - st.fmean(rng.choices(a, k=len(a))))
        out.append(stat(sample))
    out.sort()
    return out[int(0.025 * n)], out[min(n - 1, int(0.975 * n))]


def sign_flip_p(d, n, rng):
    """Two-sided p-value of the mean difference under random sign flips per layout (exact up to
    16 layouts)."""
    observed = abs(st.fmean(d))
    if len(d) <= 16:
        flips = ([1 if mask >> i & 1 else -1 for i in range(len(d))] for mask in range(2 ** len(d)))
        total = 2 ** len(d)
    else:
        flips = ([rng.choice((1, -1)) for _ in d] for _ in range(n))
        total = n
    hits = sum(abs(st.fmean([s * x for s, x in zip(signs, d)])) >= observed - 1e-12
               for signs in flips)
    return hits / total


def wilcoxon_p(d):
    """Two-sided Wilcoxon signed-rank p-value (normal approximation, zeros dropped, tied ranks
    averaged)."""
    d = [x for x in d if x != 0]
    n = len(d)
    if n == 0:
        return 1.0
    order = sorted(range(n), key=lambda i: abs(d[i]))
    ranks = [0.0] * n
    i = 0
    while i < n:
        j = i
        while j + 1 < n and abs(d[order[j + 1]]) == abs(d[order[i]]):
            j += 1
        for k in range(i, j + 1):
            ranks[order[k]] = (i + j) / 2 + 1
        i = j + 1
    w = sum(r for r, x in zip(ranks, d) if x > 0)
    sd = math.sqrt(n * (n + 1) * (2 * n + 1) / 24)
    z = max(0.0, abs(w - n * (n + 1) / 4) - 0.5) / sd
    return min(1.0, math.erfc(z / math.sqrt(2)))


def sign_test_p(wins, losses):
    n = wins + losses
    if n == 0:
        return None
    return min(1.0, 2 * sum(math.comb(n, i) for i in range(min(wins, losses) + 1)) / 2 ** n)


def jumpy(by_world, arms, factor=4.0):
    """(world, arm, range) of cells whose repeat range exceeds `factor` times the median cell
    range: runs that jump between outcomes."""
    ranges = [(w, a, max(v) - min(v)) for w, per in by_world.items() for a in arms
              for v in [per.get(a, [])] if len(v) >= 2]
    if not ranges:
        return []
    typical = max(st.median(r for _, _, r in ranges), 1e-9)
    return [(w, a, r) for w, a, r in ranges if r > factor * typical]


def noise(by_world, arms, skip=()):
    """Pooled within-layout repeat variance over the cells of `arms` with two or more repeats,
    except the (world, arm) cells in `skip`; and the number of cells pooled."""
    num, den, n = 0.0, 0, 0
    for w, per_arm in by_world.items():
        for arm in arms:
            v = per_arm.get(arm, [])
            if len(v) >= 2 and (w, arm) not in skip:
                num += st.variance(v) * (len(v) - 1)
                den += len(v) - 1
                n += 1
    return (num / den if den else None), n


def robust_variance(d):
    """Squared normal-consistent MAD: a variance that a few jumps do not dominate."""
    m = st.median(d)
    return (1.4826 * st.median(abs(x - m) for x in d)) ** 2


def interaction(pairs, within, robust=True):
    """Variance of the true per-layout effect: the variance of the per-layout differences (robust:
    the squared MAD, which ignores the few layouts that flip) minus the part the repeat noise
    explains."""
    if len(pairs) < 2 or within is None:
        return None
    d = diffs(pairs)
    repeat_part = st.fmean(within * (1 / len(a) + 1 / len(b)) for _, a, b in pairs)
    return max(0.0, (robust_variance(d) if robust else st.variance(d)) - repeat_part)


def layouts_needed(effect, between, within, repeats):
    """Layouts for 80% power of a two-sided 5% test of the mean difference (normal
    approximation) when the per-layout effect varies with variance `between` and one run's repeat
    noise has variance `within`."""
    var = between + 2 * within / repeats
    return math.ceil((Z_ALPHA + Z_POWER) ** 2 * var / effect ** 2)


def simulated_power(d, effect, layouts, rng, sims=1000):
    """Share of simulated panels where the Wilcoxon test detects `effect` (p < 0.05). Each panel
    draws `layouts` per-layout differences from `d` re-centred on `effect`, so it keeps the jumps
    and the spread between layouts, at the repeats behind `d`."""
    centre = st.median(d)
    shifted = [x - centre + effect for x in d]
    return sum(wilcoxon_p(rng.choices(shifted, k=layouts)) < 0.05 for _ in range(sims)) / sims


def compare(rows, metric, base, arm, tie=0.0, boot=2000, seed=1, effects=()):
    """`tie`: |diff| up to it counts as a tie in the win/loss counts."""
    rng = random.Random(seed)
    by_world = cells(rows, metric)
    pairs = paired(by_world, base, arm)
    d = diffs(pairs)
    if not d:
        return None
    sign = -1 if metric.split(".")[-1] in HIGHER_IS_BETTER else 1
    better = sum(sign * x < -tie for x in d)
    worse = sum(sign * x > tie for x in d)
    jumps = jumpy(by_world, [base, arm])
    within, steady = noise(by_world, [base, arm], {(w, a) for w, a, _ in jumps})
    between = interaction(pairs, within)
    # With the jumps and flips: what the mean difference actually has to beat.
    within_all, _ = noise(by_world, [base, arm])
    between_all = interaction(pairs, within_all, robust=False)
    result = {
        "metric": metric, "base": base, "arm": arm, "layouts": len(d),
        "repeats": st.fmean(len(a) + len(b) for _, a, b in pairs) / 2,
        "per_layout": [{"world": w, "diff": x, "base": a, "arm": b}
                       for (w, a, b), x in zip(pairs, d)],
        "mean_diff": st.fmean(d), "median_diff": st.median(d),
        "mean_ci": bootstrap(pairs, st.fmean, boot, rng),
        "median_ci": bootstrap(pairs, st.median, boot, rng),
        "sign_flip_p": sign_flip_p(d, boot, rng),
        "wilcoxon_p": wilcoxon_p(d),
        "better": better, "worse": worse, "ties": len(d) - better - worse,
        "sign_test_p": sign_test_p(better, worse),
        "within_sd": None if within is None else math.sqrt(within),
        "steady_cells": steady,
        "jumpy_cells": jumps,
        "between_sd": None if between is None else math.sqrt(between),
        "within_sd_all": None if within_all is None else math.sqrt(within_all),
        "between_sd_all": None if between_all is None else math.sqrt(between_all),
        "diff_sd": st.stdev(d) if len(d) > 1 else None,
        "power": [],
    }
    for effect in effects:
        power = {"effect": effect,
                 "simulated": {n: simulated_power(d, effect, n, rng) for n in (12, 24, 40, 80)}}
        if within_all is not None and between_all is not None and effect:
            power["layouts_needed"] = {r: layouts_needed(effect, between_all, within_all, r)
                                       for r in (1, 2, 4)}
        result["power"].append(power)
    return result


def fmt(x):
    if x is None:
        return "-"
    return f"{x:.4g}" if isinstance(x, float) else str(x)


def report(res):
    lines = [f"## {res['metric']}: {res['arm']} - {res['base']} "
             f"({res['layouts']} layouts, {res['repeats']:.1f} repeats per arm)"]
    for p in res["per_layout"]:
        lines.append(f"  {p['world']:<18} {p['diff']:+10.4g}   base {[round(v, 4) for v in p['base']]}"
                     f"  arm {[round(v, 4) for v in p['arm']]}")
    lo, hi = res["mean_ci"]
    mlo, mhi = res["median_ci"]
    lines.append(f"  mean {res['mean_diff']:+.4g} [{lo:+.4g}, {hi:+.4g}]   median {res['median_diff']:+.4g} "
                 f"[{mlo:+.4g}, {mhi:+.4g}]   p: sign-flip {fmt(res['sign_flip_p'])}, "
                 f"Wilcoxon {fmt(res['wilcoxon_p'])}")
    lines.append(f"  better {res['better']}, worse {res['worse']}, ties {res['ties']} "
                 f"(sign test p {fmt(res['sign_test_p'])})")
    lines.append(f"  sd: repeat within a layout {fmt(res['within_sd'])} ({res['steady_cells']} steady cells); "
                 f"effect between layouts {fmt(res['between_sd'])}; with jumps and flips: repeat "
                 f"{fmt(res['within_sd_all'])}, between {fmt(res['between_sd_all'])}; per-layout diff "
                 f"{fmt(res['diff_sd'])}")
    if res["jumpy_cells"]:
        lines.append(f"  jumpy cells, repeat range > 4x typical ({len(res['jumpy_cells'])}): "
                     + ", ".join(f"{w}/{a} {r:.4g}" for w, a, r in res["jumpy_cells"]))
    for p in res["power"]:
        sim = ", ".join(f"{n}: {v:.2f}" for n, v in p["simulated"].items())
        line = f"  effect {p['effect']:g}: shift on every layout, Wilcoxon power by layouts ({sim})"
        if "layouts_needed" in p:
            need = ", ".join(f"{r} rep: {n}" for r, n in p["layouts_needed"].items())
            line += f"; mean change, layouts for 80% power ({need})"
        lines.append(line)
    return "\n".join(lines)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("files", nargs="+")
    ap.add_argument("--base", help="base arm (default: the first arm seen)")
    ap.add_argument("--arms", help="comma-separated arms to compare (default: all others)")
    ap.add_argument("--metric", action="append",
                    help=f"repeatable (default: {', '.join(DEFAULT_METRICS)})")
    ap.add_argument("--tie", action="append", default=[], metavar="METRIC=X",
                    help="|diff| up to X counts as a tie for METRIC (repeatable; default 0)")
    ap.add_argument("--effect", type=float, action="append", default=[],
                    help="effect for the power estimate, in metric units (repeatable)")
    ap.add_argument("--boot", type=int, default=2000)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--json", action="store_true")
    args = ap.parse_args(argv)
    rows = load(args.files)
    arms = list(dict.fromkeys(r["arm"] for r in rows))
    base = args.base or arms[0]
    others = args.arms.split(",") if args.arms else [a for a in arms if a != base]
    ties = {k: float(v) for k, v in (t.split("=", 1) for t in args.tie)}
    out = []
    for metric in args.metric or DEFAULT_METRICS:
        for arm in others:
            res = compare(rows, metric, base, arm, ties.get(metric, 0.0), args.boot, args.seed, args.effect)
            if res:
                out.append(res)
                if not args.json:
                    print(report(res) + "\n")
    if args.json:
        print(json.dumps(out))


if __name__ == "__main__":
    main()

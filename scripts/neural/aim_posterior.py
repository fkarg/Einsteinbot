"""P5b: posterior model-error variance, miss spread by flight time, and aiming for the middle.

Reads menus exported by `devtool aim-rank-data CAPTURE:MAP --path-features --hit-probability ...`
(with the `reference` and `spread` fields). Every test layout is held out from fitting: Platt maps,
the learned baselines, the spread scale and the config choice (leave-one-layout-out Platt Brier on
the training layouts) use the training layouts only. Layouts are the unit of every interval.

Reports, as JSON:
- `methods`: Brier with its decomposition, log loss, within-menu hits and energy when ranking by
  the probability, and hits at the energy of the MLP (a per-unit energy penalty fitted on the pooled
  test menus);
- `paired`: layout-bootstrap differences against the MLP (Brier, hits, hits at equal energy);
- `spread`: whether the sampled spread at the nominal closest approach tracks the true map's error
  there (rank correlation, z coverage before and after a scale fitted on training), and how error
  and spread grow with flight ticks;
- `middle`: choosing among the menu by the probability mass of the sampled miss distribution on the
  victim and centring the chosen angle on it, against the current choice, at equal energy.
"""

import argparse
import json
import math
from pathlib import Path

import numpy as np

from aim_hit_probability import (Learned, available, bootstrap, brier_parts, by_layout, labels,
                                 logit, platt, ranking, recorded_order, sampled)
from aim_rank import fit_logistic, load_menus, probabilities

RADIUS = 4.0
TICK_BINS = (0, 15, 30, 45, 60, 90, 10_000)


def menus_by_layout(layouts, configs):
    """Per layout: menus restricted to candidates with every config and the P5b fields."""
    out = {}
    for shard in layouts.values():
        menus = []
        for decision in shard["decisions"]:
            shots = [s for s in decision["candidates"]
                     if available(s, configs) and "reference" in s["hit_probability"]]
            if shots:
                menus.append({**decision, "candidates": shots})
        out[shard["world"]] = menus
    return out


def flat(by_layout_menus):
    return [m for menus in by_layout_menus.values() for m in menus]


def shots_of(menus):
    return [s for m in menus for s in m["candidates"]]


def column(menus, getter):
    return np.asarray([getter(s) for s in shots_of(menus)], dtype=float)


def lolo(train, config, index, samples):
    """Leave-one-training-layout-out Platt Brier of a config."""
    se, n = 0.0, 0
    for held in train:
        fit = [m for w, ms in train.items() if w != held for m in ms]
        f, _ = platt(sampled(fit, config, index, samples), labels(fit))
        p = f(sampled(train[held], config, index, samples))
        y = labels(train[held])
        se += float(np.sum((p - y) ** 2))
        n += len(y)
    return se / n


def single_feature(train_menus, test_menus, getter):
    """Logistic on one feature (standardized on training)."""
    xtr, xte = column(train_menus, getter)[:, None], column(test_menus, getter)[:, None]
    mu, sd = xtr.mean(0), xtr.std(0)
    sd[sd == 0] = 1.0
    w = fit_logistic((xtr - mu) / sd, labels(train_menus))
    return probabilities((xte - mu) / sd, w)


def utility_pick(menu, scores, penalty):
    v = np.asarray([s["velocity"] for s in menu["candidates"]], dtype=float)
    return int(np.argmax(np.asarray(scores) - penalty * v))


def choose(menus, p, penalty=0.0, label=lambda s, i: s["hit"]):
    """Hits and energy when each menu takes the highest `p - penalty * velocity`."""
    hits = energy = 0
    start = 0
    for menu in menus:
        n = len(menu["candidates"])
        i = utility_pick(menu, p[start:start + n], penalty)
        start += n
        shot = menu["candidates"][i]
        hits += label(shot, i)
        energy += shot["velocity"]
    return hits, energy


def matched_penalty(menus, p, target):
    """Smallest per-unit energy penalty whose choices spend at most `target`."""
    for penalty in np.linspace(0.0, 0.05, 501):
        if choose(menus, p, penalty)[1] <= target:
            return float(penalty)
    return 0.05


def paired(test, a, b, penalties=(0.0, 0.0)):
    """Layout-paired a - b: Brier, hits, hits at the given energy penalties."""
    rows = {}
    for world, menus in test.items():
        y = labels(menus)
        rows[world] = {
            "n": len(y),
            "brier": float(np.sum((a[world] - y) ** 2) - np.sum((b[world] - y) ** 2)),
            "hits": ranking(menus, a[world], False)["hits"] - ranking(menus, b[world], False)["hits"],
            "hits_matched": choose(menus, a[world], penalties[0])[0]
            - choose(menus, b[world], penalties[1])[0],
        }
    brier = lambda r: sum(x["brier"] for x in r) / sum(x["n"] for x in r)
    total = lambda key: lambda r: sum(x[key] for x in r)
    return {
        "brier": brier(rows.values()), "brier_interval": bootstrap(rows, brier),
        "hits": total("hits")(rows.values()), "hits_interval": bootstrap(rows, total("hits")),
        "hits_matched": total("hits_matched")(rows.values()),
        "hits_matched_interval": bootstrap(rows, total("hits_matched")),
        "per_layout_brier": {w: r["brier"] / r["n"] for w, r in rows.items()},
    }


def average_ranks(values):
    """Ranks with ties sharing their mean rank."""
    _, inverse, counts = np.unique(values, return_inverse=True, return_counts=True)
    ends = np.cumsum(counts)
    return ((ends - counts + ends - 1) / 2.0)[inverse]


def spearman(a, b):
    a, b = np.asarray(a, dtype=float), np.asarray(b, dtype=float)
    ok = np.isfinite(a) & np.isfinite(b)
    if ok.sum() < 3:
        return None
    ra, rb = average_ranks(a[ok]), average_ranks(b[ok])
    if ra.std() == 0 or rb.std() == 0:
        return None
    return float(np.corrcoef(ra, rb)[0, 1])


def spread_rows(menus, config):
    """Per candidate whose true flight reached the nominal closest-approach tick: predicted cross
    and along spread there, the true error, the ticks and path summaries."""
    out = []
    for s in shots_of(menus):
        hp = s["hit_probability"]
        ref, sp = hp["reference"], hp["spread"][config]
        if ref["actual_cross"] is None or sp["reached"] < 8:
            continue
        path = s.get("path") or {}
        out.append({
            "ticks": ref["nominal"]["tick"],
            "cross_sd": sp["cross_sd"], "cross_mean": sp["cross_mean"],
            "along_sd": sp["along_sd"], "along_mean": sp["along_mean"],
            "cross": ref["actual_cross"], "along": ref["actual_along"],
            "miss": ref["actual"]["distance"],
            "posterior_sd_rms": ref["posterior_sd_rms"], "prior_sd_rms": ref["prior_sd_rms"],
            "fog_pull_rms": ref["fog_pull_rms"], "residual_rms": path.get("residual_rms") or 0.0,
        })
    return out


def z_scale(rows):
    """Scale on the predicted sd that gives the cross-track z unit root mean square (robust: from
    the median |z|)."""
    z = [(r["cross"] - r["cross_mean"]) / r["cross_sd"] for r in rows if r["cross_sd"] > 0]
    return float(np.median(np.abs(z)) / 0.6745) if z else float("nan")


def spread_report(train, test, config):
    tr, te = spread_rows(train, config), spread_rows(test, config)
    k = z_scale(tr)
    sd = np.asarray([r["cross_sd"] for r in te])
    err = np.asarray([r["cross"] - r["cross_mean"] for r in te])
    ok = sd > 0
    z_raw = err[ok] / sd[ok]
    z = z_raw / k
    # Reliability by predicted-sd decile: predicted (scaled) vs observed root mean square error.
    order = np.argsort(sd * k)
    table = []
    for chunk in np.array_split(order, 10):
        if len(chunk):
            table.append({"n": int(len(chunk)), "predicted_sd": float(np.median(k * sd[chunk])),
                          "observed_median_abs": float(np.median(np.abs(err[chunk]))),
                          "observed_rms": float(np.sqrt(np.mean(err[chunk] ** 2))),
                          "beyond_3sd": float(np.mean(np.abs(err[chunk]) > 3 * k * sd[chunk]))})
    ticks = np.asarray([r["ticks"] for r in te], dtype=float)
    by_ticks = []
    for lo, hi in zip(TICK_BINS[:-1], TICK_BINS[1:]):
        m = (ticks >= lo) & (ticks < hi)
        if m.sum() == 0:
            continue
        by_ticks.append({
            "ticks": [lo, hi], "n": int(m.sum()),
            "median_abs_cross_error": float(np.median(np.abs(err[m]))),
            "rms_cross_error": float(np.sqrt(np.mean(err[m] ** 2))),
            "median_predicted_sd": float(np.median(k * sd[m])),
            "spearman_sd_error": spearman(sd[m], np.abs(err[m])),
        })
    slope = lambda v: float(np.polyfit(np.log(ticks[ticks > 2]), np.log(v[ticks > 2] + 1e-3), 1)[0])
    abs_err = np.abs(err)
    return {
        "config": config, "train_rows": len(tr), "test_rows": len(te), "scale": k,
        "spearman_cross_sd_vs_error": spearman(sd, abs_err),
        "spearman_along_sd_vs_error": spearman(
            [r["along_sd"] for r in te], [abs(r["along"] - r["along_mean"]) for r in te]),
        "coverage_raw": {"1sd": float(np.mean(np.abs(z_raw) < 1)), "2sd": float(np.mean(np.abs(z_raw) < 2))},
        "coverage_scaled": {"1sd": float(np.mean(np.abs(z) < 1)), "2sd": float(np.mean(np.abs(z) < 2))},
        "reliability": table,
        "by_ticks": by_ticks,
        "log_slope_error_vs_ticks": slope(abs_err),
        "log_slope_sd_vs_ticks": slope(sd),
        "spearman_error_vs": {
            key: spearman([r[key] if r[key] is not None else np.nan for r in te], abs_err)
            for key in ("ticks", "posterior_sd_rms", "prior_sd_rms", "fog_pull_rms", "residual_rms")
        },
    }


def mass(shot, config, samples, scale):
    """Probability mass on the victim under the sampled closest-approach offsets: the passed
    fraction times the normal mass within the player radius (sd scaled by the training z scale)."""
    sp = shot["hit_probability"]["spread"][config]
    if sp["passed"] == 0:
        return 0.0, 0.0
    sd = max(scale * sp["offset_sd"], 0.05)
    phi = lambda x: 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))
    passed = sp["passed"] / samples
    nominal = passed * (phi((RADIUS - sp["offset_mean"]) / sd) - phi((-RADIUS - sp["offset_mean"]) / sd))
    centred = passed * (phi(RADIUS / sd) - phi(-RADIUS / sd))
    return nominal, centred


def offset_scale(menus, config):
    z = []
    for s in shots_of(menus):
        hp = s["hit_probability"]
        sp, actual = hp["spread"][config], hp["reference"]["actual"]
        if sp["passed"] >= 8 and sp["offset_sd"] > 0 and actual["passed"]:
            z.append((actual["offset"] - sp["offset_mean"]) / sp["offset_sd"])
    return float(np.median(np.abs(z)) / 0.6745) if z else 1.0


def middle_report(train, test, config, samples, p_hat, p_learned):
    """Aim for the middle on the test layouts. Rules choose within each menu; a centred rule
    replaces the chosen candidate's label by its centred angle's oracle outcome (same energy);
    `checked` keeps the centred angle only when it still hits on the believed map, as live
    refinement verifies its command. Every rule is compared at the current choice's energy
    (against the current choice) and at the MLP's (against the MLP)."""
    scale = offset_scale(flat(train), config)
    test_all = flat(test)
    m_nominal = np.asarray([mass(s, config, samples, scale)[0] for s in shots_of(test_all)])
    current = recorded_order(test_all)
    plain = lambda s, i: s["hit"]

    def centred(c, checked):
        def label(s, i):
            sp = s["hit_probability"]["spread"][c]
            if checked and not sp["refined_nominal_hit"]:
                return s["hit"]
            return sp["refined_oracle_hit"]
        return label

    rules = {
        "current": (current, plain),
        "mlp": (p_learned, plain),
        "p_hat": (p_hat, plain),
        "mass": (m_nominal, plain),
        "current+centred": (current, centred(config, False)),
        "current+centred_checked": (current, centred(config, True)),
        "current+centred_nominal_checked": (current, centred("nominal", True)),
        "mlp+centred_checked": (p_learned, centred(config, True)),
        "mlp+centred_nominal_checked": (p_learned, centred("nominal", True)),
        "mass+centred_checked": (m_nominal, centred(config, True)),
        "mass+centred_nominal_checked": (m_nominal, centred("nominal", True)),
    }
    out = {"config": config, "offset_scale": scale, "targets": {}}
    for target_name, base in (("current", "current"), ("mlp", "mlp")):
        target = choose(test_all, rules[base][0])[1]
        rows, per_layout = {}, {w: {} for w in test}
        for name, (p, label) in rules.items():
            fixed = name.split("+")[0] == base
            penalty = 0.0 if fixed else matched_penalty(test_all, p, target)
            hits, energy = choose(test_all, p, penalty, label)
            rows[name] = {"hits": hits, "energy": energy, "penalty": penalty}
            pl = by_layout(test, p)
            for w, menus in test.items():
                per_layout[w][name] = choose(menus, pl[w], penalty, label)[0]
        for name in rules:
            if name != base:
                diff = lambda r, n=name: sum(x[n] - x[base] for x in r)
                rows[name]["vs"] = diff(per_layout.values())
                rows[name]["interval"] = bootstrap(per_layout, diff)
        out["targets"][target_name] = {"energy": target, "rules": rows}
    # How often centring changed the angle and kept a believed hit, and the oracle outcomes.
    shots = shots_of(test_all)
    for c in (config, "nominal"):
        changed = [(s["hit"], s["hit_probability"]["spread"][c]) for s in shots
                   if s["hit_probability"]["spread"][c]["refined_angle"] != s["angle_degrees"]]
        kept = [(h, sp) for h, sp in changed if sp["refined_nominal_hit"]]
        out[f"centring_{c}"] = {
            "candidates": len(shots), "changed": len(changed), "changed_still_believed_hit": len(kept),
            "gained": sum(1 for h, sp in changed if sp["refined_oracle_hit"] and not h),
            "lost": sum(1 for h, sp in changed if h and not sp["refined_oracle_hit"]),
            "checked_gained": sum(1 for h, sp in kept if sp["refined_oracle_hit"] and not h),
            "checked_lost": sum(1 for h, sp in kept if h and not sp["refined_oracle_hit"]),
        }
    return out


def score(menus, p, target_energy):
    y = labels(menus)
    parts = brier_parts(p, y)
    parts.pop("table")
    hits, energy = choose(menus, p)
    penalty = matched_penalty(menus, p, target_energy)
    matched = choose(menus, p, penalty)
    return {**parts, "hits": hits, "energy": energy, "penalty": penalty,
            "hits_matched": matched[0], "energy_matched": matched[1]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("train", type=Path)
    parser.add_argument("test", type=Path)
    parser.add_argument("--no-mlp", action="store_true")
    args = parser.parse_args()
    train_layouts, test_layouts = load_menus(args.train), load_menus(args.test)
    if train_layouts.keys() & test_layouts.keys():
        parser.error("layout appears on both sides of the split")
    meta = next(iter(test_layouts.values()))["hit_probability"]
    configs = [c["name"] for c in meta["configs"]]
    samples, last = meta["samples"][-1], len(meta["samples"]) - 1
    train = menus_by_layout(train_layouts, configs)
    test = menus_by_layout(test_layouts, configs)
    train_all, test_all = flat(train), flat(test)
    y_train = labels(train_all)

    cv = {c: lolo(train, c, last, samples) for c in configs if c != "nominal"}
    posterior_configs = [c for c in cv if c.startswith(("post", "jpost", "jpf"))]
    chosen = min(cv, key=cv.get)
    chosen_posterior = min(posterior_configs, key=cv.get)
    chosen_posterior_alone = min((c for c in posterior_configs if c.startswith("post")), key=cv.get)

    probs = {}
    for c in configs:
        f, _ = platt(sampled(train_all, c, last, samples), y_train)
        probs[f"{c}+platt"] = f(sampled(test_all, c, last, samples))
    kinds = ["logistic"] + ([] if args.no_mlp else ["mlp"])
    for kind in kinds:
        probs[kind] = Learned(kind, train_all)(test_all)
        for c in sorted({chosen, chosen_posterior, chosen_posterior_alone}):
            extra_tr = logit(sampled(train_all, c, last, samples))
            extra_te = logit(sampled(test_all, c, last, samples))
            probs[f"{kind}+logit({c})"] = Learned(kind, train_all, extra_tr)(test_all, extra_te)
    residual = lambda s: (s.get("path") or {}).get("residual_rms") or 0.0
    posterior_sd = lambda s: math.log(s["hit_probability"]["reference"]["posterior_sd_rms"] + 1e-6)
    probs["residual_rms_only"] = single_feature(train_all, test_all, residual)
    probs["log_posterior_sd_rms_only"] = single_feature(train_all, test_all, posterior_sd)
    base = "mlp" if "mlp" in probs else "logistic"
    target = choose(test_all, probs[base])[1]
    methods = {name: score(test_all, p, target) for name, p in probs.items()}
    methods["recorded_order"] = dict(zip(("hits", "energy"), choose(test_all, recorded_order(test_all))))
    base_penalty = methods[base]["penalty"]
    paired_out = {
        name: paired(test, by_layout(test, p), by_layout(test, probs[base]),
                     (methods[name]["penalty"], base_penalty))
        for name, p in probs.items() if name != base
    }
    ms = [s["hit_probability"]["ms"] for s in shots_of(test_all)]
    posterior_ms = [d["hit_probability"]["posterior_ms"] for d in test_all
                    if "posterior_ms" in (d.get("hit_probability") or {})]
    report = {
        "samples": samples, "configs": configs,
        "train_layouts": list(train), "test_layouts": list(test),
        "train_candidates": len(y_train), "test_candidates": int(len(labels(test_all))),
        "test_menus": len(test_all),
        "test_menus_with_oracle_hit": sum(any(s["hit"] for s in m["candidates"]) for m in test_all),
        "lolo_brier": cv, "chosen": chosen, "chosen_posterior": chosen_posterior,
        "chosen_posterior_alone": chosen_posterior_alone,
        "methods": methods, "paired_vs_" + base: paired_out,
        "spread": {c: spread_report(train_all, test_all, c)
                   for c in sorted({chosen, chosen_posterior, chosen_posterior_alone, "sigma_s1"} & set(configs))},
        "middle": middle_report(train, test, chosen_posterior, samples,
                                probs[f"{chosen_posterior}+platt"], probs[base]),
        "middle_chosen": middle_report(train, test, chosen, samples, probs[f"{chosen}+platt"],
                                       probs[base]),
        "middle_posterior_alone": middle_report(train, test, chosen_posterior_alone, samples,
                                                probs[f"{chosen_posterior_alone}+platt"], probs[base]),
        "cost_ms_per_candidate_all_configs": {
            "median": float(np.median(ms)), "p95": float(np.percentile(ms, 95))},
        "posterior_ms_per_decision": {
            "median": float(np.median(posterior_ms)), "p95": float(np.percentile(posterior_ms, 95))},
    }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()

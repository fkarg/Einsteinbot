"""Score sampled hit probabilities (D7, P5) against the learned aim-rank baselines.

Reads menus exported by `devtool aim-rank-data CAPTURE:MAP --path-features --hit-probability ...`.
For every config the sampled estimate is `P = k / N`; a Platt map `sigmoid(a logit(p) + b)` with
`p = (k + 0.5) / (N + 1)` is fitted on the training layouts only. Every method is scored on the
test candidates whose estimate is available under every config: Brier with its 10-bin
reliability/resolution decomposition, log loss, and within-menu intended hits when ranking by the
probability alone and by the live score with its geometric miss term replaced by `-55 ln P`.
Layouts are the unit of the paired bootstrap intervals.
"""

import argparse
import json
import math
from pathlib import Path

import numpy as np

from aim_rank import features, fit_logistic, fit_mlp, load_menus, probabilities

HIT_TICKS_PER_EFOLD = 55.0
MISS_DISTANCE_TICKS = 5.0
BINS = 10


def smoothed(counts, samples):
    return (np.asarray(counts, dtype=float) + 0.5) / (samples + 1.0)


def logit(p):
    p = np.clip(p, 1e-6, 1 - 1e-6)
    return np.log(p / (1 - p))


def available(shot, configs):
    hp = shot.get("hit_probability") or {}
    if "configs" not in hp:
        return False
    return all(isinstance(hp["configs"].get(name), list) for name in configs)


def menus_of(layouts, configs):
    """Per layout: menus restricted to available candidates (menus left empty are dropped), and
    the count of unavailable candidates by reason."""
    out, missing = {}, {}
    for shard in layouts.values():
        menus = []
        for decision in shard["decisions"]:
            shots = []
            for shot in decision["candidates"]:
                if available(shot, configs):
                    shots.append(shot)
                    continue
                hp = shot.get("hit_probability")
                reason = ((decision.get("hit_probability") or {}).get("unavailable")
                          or (hp or {}).get("unavailable") or "config_unavailable")
                missing[reason] = missing.get(reason, 0) + 1
            if shots:
                menus.append({**decision, "candidates": shots})
        out[shard["world"]] = menus
    return out, missing


def counts(shot, config, index):
    return shot["hit_probability"]["configs"][config][index]


def labels(menus):
    return np.asarray([s["hit"] for m in menus for s in m["candidates"]], dtype=float)


def brier_parts(p, y):
    """Brier, reliability, resolution, uncertainty (10 equal-width bins) and the table."""
    p, y = np.asarray(p, dtype=float), np.asarray(y, dtype=float)
    base = y.mean()
    index = np.minimum((p * BINS).astype(int), BINS - 1)
    rel = res = 0.0
    table = []
    for k in range(BINS):
        mask = index == k
        n = int(mask.sum())
        if n == 0:
            table.append({"bin": k, "n": 0})
            continue
        f, o = p[mask].mean(), y[mask].mean()
        rel += n * (f - o) ** 2
        res += n * (o - base) ** 2
        table.append({"bin": k, "n": n, "forecast": float(f), "observed": float(o)})
    clipped = np.clip(p, 1e-6, 1 - 1e-6)
    return {
        "brier": float(np.mean((p - y) ** 2)),
        "reliability": rel / len(y),
        "resolution": res / len(y),
        "uncertainty": float(base * (1 - base)),
        "log_loss": float(np.mean(-y * np.log(clipped) - (1 - y) * np.log1p(-clipped))),
        "table": table,
    }


def pick(menu, p, penalized):
    """Index chosen in a menu: the highest probability, or the lowest live score with the miss
    term replaced by -55 ln p. Ties keep the recorded order."""
    if not penalized:
        return int(np.argmax(p))
    scores = []
    for shot, prob in zip(menu["candidates"], p):
        recorded_ticks = shot["flight_ticks"] + 1
        reward = 0.0
        if shot.get("score") is not None:
            reward = shot["score"] - recorded_ticks - MISS_DISTANCE_TICKS * shot["miss_distance"]
        scores.append(recorded_ticks - HIT_TICKS_PER_EFOLD * math.log(max(prob, 1e-6)) + reward)
    return int(np.argmin(scores))


def ranking(menus, p, penalized):
    out = {"menus": 0, "oracle_in_menu": 0, "hits": 0, "energy": 0, "ticks": 0}
    start = 0
    for menu in menus:
        n = len(menu["candidates"])
        choice = menu["candidates"][pick(menu, p[start:start + n], penalized)]
        start += n
        out["menus"] += 1
        out["oracle_in_menu"] += any(s["hit"] for s in menu["candidates"])
        out["hits"] += choice["hit"]
        out["energy"] += choice["velocity"]
        out["ticks"] += choice["flight_ticks"]
    return out


def recorded_order(menus):
    p = []
    for menu in menus:
        n = len(menu["candidates"])
        p.extend(np.linspace(1.0, 0.5, n) if n > 1 else [1.0])
    return np.asarray(p)


def feature_matrix(menus, extra=None):
    rows = [row for m in menus for row in features(m, True)]
    x = np.asarray(rows, dtype=float)
    if extra is not None:
        x = np.column_stack((x, extra))
    return x


class Learned:
    """Logistic or MLP over the existing and path features (optionally with logit P)."""

    def __init__(self, kind, train_menus, extra=None):
        x = feature_matrix(train_menus, extra)
        y = labels(train_menus)
        self.mean, self.scale = x.mean(axis=0), x.std(axis=0)
        self.scale[self.scale == 0] = 1.0
        z = (x - self.mean) / self.scale
        if kind == "mlp":
            self.predict, _ = fit_mlp(z, y)
        else:
            weights = fit_logistic(z, y)
            self.predict = lambda v: probabilities(v, weights)

    def __call__(self, menus, extra=None):
        return self.predict((feature_matrix(menus, extra) - self.mean) / self.scale)


def platt(train_p, train_y):
    weights = fit_logistic(logit(train_p)[:, None], train_y)
    return lambda p: probabilities(logit(p)[:, None], weights), [float(w) for w in weights]


def sampled(menus, config, index, samples):
    return smoothed([counts(s, config, index) for m in menus for s in m["candidates"]], samples)


def raw(menus, config, index, samples):
    return np.asarray(
        [counts(s, config, index) / samples for m in menus for s in m["candidates"]])


def bootstrap(per_layout, statistic, draws=4000, seed=631):
    """Percentile interval of `statistic(list of per-layout values)` over layouts resampled."""
    rng = np.random.default_rng(seed)
    keys = list(per_layout)
    values = []
    for _ in range(draws):
        sample = [per_layout[keys[i]] for i in rng.integers(len(keys), size=len(keys))]
        values.append(statistic(sample))
    return [float(np.percentile(values, 2.5)), float(np.percentile(values, 97.5))]


def paired(test, a, b):
    """Layout-paired difference (a - b) of Brier and hits with bootstrap intervals; `a` and `b`
    map a layout to its probabilities."""
    per_layout = {}
    for world, menus in test.items():
        y = labels(menus)
        per_layout[world] = {
            "n": len(y),
            "brier": float(np.sum((a[world] - y) ** 2) - np.sum((b[world] - y) ** 2)),
            "hits": ranking(menus, a[world], False)["hits"] - ranking(menus, b[world], False)["hits"],
            "hits_penalized": ranking(menus, a[world], True)["hits"]
            - ranking(menus, b[world], True)["hits"],
        }
    brier = lambda rows: sum(r["brier"] for r in rows) / sum(r["n"] for r in rows)
    total = lambda key: lambda rows: sum(r[key] for r in rows)
    return {
        "per_layout": per_layout,
        "brier_difference": brier(per_layout.values()),
        "brier_interval": bootstrap(per_layout, brier),
        "hits_difference": total("hits")(per_layout.values()),
        "hits_interval": bootstrap(per_layout, total("hits")),
        "hits_penalized_difference": total("hits_penalized")(per_layout.values()),
        "hits_penalized_interval": bootstrap(per_layout, total("hits_penalized")),
    }


def by_layout(test, values):
    out, start = {}, 0
    for world, menus in test.items():
        n = sum(len(m["candidates"]) for m in menus)
        out[world] = values[start:start + n]
        start += n
    return out


def score(test_menus, p):
    y = labels(test_menus)
    return {
        **brier_parts(p, y),
        "ranking": ranking(test_menus, p, False),
        "ranking_penalized": ranking(test_menus, p, True),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("train", type=Path)
    parser.add_argument("test", type=Path)
    parser.add_argument("--reference", type=Path,
                        help="test menus with more samples for the sample-count ablation")
    parser.add_argument("--chosen", help="config for the N ablation and the feature test")
    parser.add_argument("--no-mlp", action="store_true")
    parser.add_argument("--live", type=Path,
                        help="test menus carrying live_hit labels (joined by control and victim)")
    args = parser.parse_args()
    train_layouts, test_layouts = load_menus(args.train), load_menus(args.test)
    if train_layouts.keys() & test_layouts.keys():
        parser.error("layout appears on both sides of the split")
    meta = next(iter(test_layouts.values()))["hit_probability"]
    configs = [c["name"] for c in meta["configs"]]
    checkpoints = meta["samples"]
    samples, last = checkpoints[-1], len(checkpoints) - 1
    train_by_layout, train_missing = menus_of(train_layouts, configs)
    test, test_missing = menus_of(test_layouts, configs)
    train = [m for menus in train_by_layout.values() for m in menus]
    test_all = [m for menus in test.values() for m in menus]
    y_train = labels(train)
    report = {
        "samples": samples,
        "train_candidates": len(y_train),
        "test_candidates": int(len(labels(test_all))),
        "test_menus": len(test_all),
        "unavailable": {"train": train_missing, "test": test_missing},
        "methods": {},
    }
    test_probabilities = {}
    for config in configs:
        fitted, weights = platt(sampled(train, config, last, samples), y_train)
        p_raw = raw(test_all, config, last, samples)
        p_platt = fitted(sampled(test_all, config, last, samples))
        report["methods"][f"{config}"] = {**score(test_all, p_raw), "platt": weights}
        report["methods"][f"{config}+platt"] = score(test_all, p_platt)
        test_probabilities[f"{config}+platt"] = p_platt
    report["methods"]["recorded_order"] = {
        "ranking": ranking(test_all, recorded_order(test_all), False),
    }
    kinds = ["logistic"] + ([] if args.no_mlp else ["mlp"])
    for kind in kinds:
        model = Learned(kind, train)
        p = model(test_all)
        report["methods"][kind] = score(test_all, p)
        test_probabilities[kind] = p
    platt_scores = {k: v["brier"] for k, v in report["methods"].items() if k.endswith("+platt")}
    chosen = args.chosen or min(platt_scores, key=platt_scores.get)[: -len("+platt")]
    report["chosen"] = chosen
    base = "mlp" if "mlp" in test_probabilities else "logistic"
    report["paired_vs_" + base] = paired(
        test,
        by_layout(test, test_probabilities[f"{chosen}+platt"]),
        by_layout(test, test_probabilities[base]),
    )
    # P as an added feature of the learned models.
    extra_train = logit(sampled(train, chosen, last, samples))
    extra_test = logit(sampled(test_all, chosen, last, samples))
    for kind in kinds:
        model = Learned(kind, train, extra_train)
        p = model(test_all, extra_test)
        report["methods"][f"{kind}+p_hat"] = score(test_all, p)
        test_probabilities[f"{kind}+p_hat"] = p
    report["paired_mlp_p_hat_vs_" + base] = paired(
        test,
        by_layout(test, test_probabilities[f"{kinds[-1]}+p_hat"]),
        by_layout(test, test_probabilities[base]),
    )
    # Sample-count ablation: Brier and rank stability of the chosen config at each N against
    # the reference run's largest N (same draws: the first N samples are a prefix).
    if args.reference:
        reference_layouts = load_menus(args.reference)
        ref_meta = next(iter(reference_layouts.values()))["hit_probability"]
        ref_samples = ref_meta["samples"]
        reference, _ = menus_of(reference_layouts, [chosen])
        reference_all = [m for menus in reference.values() for m in menus]
        fitted, _ = platt(sampled(train, chosen, last, samples), y_train)
        top = fitted(sampled(reference_all, chosen, len(ref_samples) - 1, ref_samples[-1]))
        top_pick = [pick_index for pick_index in picks(reference_all, top)]
        rows = []
        for i, n in enumerate(ref_samples):
            p = fitted(sampled(reference_all, chosen, i, n))
            same = np.mean([a == b for a, b in zip(picks(reference_all, p), top_pick)])
            rows.append({
                "samples": n,
                "brier": brier_parts(p, labels(reference_all))["brier"],
                "mean_abs_difference": float(np.mean(np.abs(p - top))),
                "same_pick": float(same),
                "hits": ranking(reference_all, p, False)["hits"],
                "hits_penalized": ranking(reference_all, p, True)["hits"],
            })
        report["sample_ablation"] = rows
    if args.live:
        live = live_labels(load_menus(args.live))
        keys = [(m["world"], m["sequence"], s["velocity"], s["angle_degrees"], s["victim"])
                for m in tagged(test) for s in m["candidates"]]
        mask = np.asarray([k in live for k in keys])
        y_live = np.asarray([live[k] for k in keys if k in live], dtype=float)
        oracle = labels(test_all)[mask]
        report["live"] = {
            "fired_choices": int(mask.sum()),
            "live_hits": int(y_live.sum()),
            "oracle_hits_among_them": int(oracle.sum()),
            "oracle_hit_live_miss": int(np.sum((oracle == 1) & (y_live == 0))),
            "oracle_miss_live_hit": int(np.sum((oracle == 0) & (y_live == 1))),
            "methods": {name: brier_parts(p[mask], y_live) for name, p in test_probabilities.items()
                        if name in live_methods(chosen)},
        }
    print(json.dumps(report, indent=2))


def live_labels(layouts):
    out = {}
    for shard in layouts.values():
        for decision in shard["decisions"]:
            for shot in decision["candidates"]:
                if shot.get("live_hit") is not None:
                    key = (shard["world"], decision["sequence"], shot["velocity"],
                           shot["angle_degrees"], shot["victim"])
                    out[key] = shot["live_hit"]
    return out


def tagged(test):
    for world, menus in test.items():
        for menu in menus:
            yield {**menu, "world": world}


def live_methods(chosen):
    return {f"{chosen}+platt", "logistic", "mlp", "logistic+p_hat", "mlp+p_hat",
            "sigma_s1+platt", "nominal+platt"}


def picks(menus, p):
    start = 0
    for menu in menus:
        n = len(menu["candidates"])
        yield pick(menu, p[start:start + n], False)
        start += n


if __name__ == "__main__":
    main()

"""Fit an offline linear ranker to separately refined planet-birth candidates."""

import argparse
import json
from math import comb
from pathlib import Path

import numpy as np


FEATURES = ("alone_rank", "relative_log_chi2_gap", "radius", "clearance", "contact_seed")
# Several starts converge to the same mode. A difference smaller than one unit of
# log evidence is treated as a tie to avoid learning a solver's numerical noise.
EVIDENCE_TIE = 1.0


def read_layouts(directory):
    layouts = {}
    for path in sorted(directory.glob("*.log")):
        menus = []
        for line in path.read_text().splitlines():
            if not line.startswith("birth-labels "):
                continue
            record = json.loads(line.removeprefix("birth-labels "))
            if record["evidence_gain"] is None:
                continue
            gain = np.asarray(record["evidence_gain"], dtype=float)
            features = np.asarray(record["features"])
            menus.append((features, np.where(np.isnan(gain), -np.inf, gain)))
        if menus:
            layouts[path.stem] = menus
    if not layouts:
        raise ValueError(f"{directory}: no label logs")
    return layouts


def fit_ranker(menus):
    scale = np.concatenate([features for features, _ in menus]).std(axis=0)
    scale[scale == 0] = 1.0
    pairs, targets = [], []
    for features, gain in menus:
        best = gain.max()
        worse = gain < best - EVIDENCE_TIE
        if not worse.any():
            continue
        preferred = features[~worse].mean(axis=0)
        per_menu_scale = np.sqrt(worse.sum())
        pairs.append((preferred - features[worse]) / scale / per_menu_scale)
        targets.extend([1 / per_menu_scale] * worse.sum())
    if not pairs:
        raise ValueError("no birth candidate preferences in training layouts")
    design = np.concatenate(pairs)
    ridge = np.eye(design.shape[1]) * 0.1 * len(pairs)
    return np.linalg.solve(design.T @ design + ridge, design.T @ targets) / scale


def evaluate(menus, weights):
    results = {
        "menus": len(menus), "teacher_accepts": 0,
        "baseline_top1_accepts": 0, "learned_top1_accepts": 0,
        "baseline_top3_accepts": 0, "learned_top3_accepts": 0,
        "baseline_best_in_top3": 0, "learned_best_in_top3": 0,
        "random_expected_top1_accepts": 0.0, "random_expected_top3_accepts": 0.0,
        "random_expected_best_in_top3": 0.0,
    }
    for features, gain in menus:
        best = gain.max()
        if not np.isfinite(best):
            continue
        results["teacher_accepts"] += 1
        n = len(gain)
        k = min(n, 3)
        acceptable = int(np.isfinite(gain).sum())
        near_best = int((gain >= best - EVIDENCE_TIE).sum())
        results["random_expected_top1_accepts"] += acceptable / n
        results["random_expected_top3_accepts"] += 1 - comb(n - acceptable, k) / comb(n, k)
        results["random_expected_best_in_top3"] += 1 - comb(n - near_best, k) / comb(n, k)
        ranked = np.argsort(-(features @ weights), kind="stable")
        for arm, order in (("baseline", np.arange(len(gain))), ("learned", ranked)):
            results[f"{arm}_top1_accepts"] += int(np.isfinite(gain[order[0]]))
            results[f"{arm}_top3_accepts"] += int(np.isfinite(gain[order[:3]]).any())
            results[f"{arm}_best_in_top3"] += int(gain[order[:3]].max() >= best - EVIDENCE_TIE)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("train", type=Path, help="one birth-label log per training layout")
    parser.add_argument("test", type=Path, help="one birth-label log per held-out layout")
    parser.add_argument("--config-out", type=Path, help="write the opt-in devtool config")
    args = parser.parse_args()
    train, test = read_layouts(args.train), read_layouts(args.test)
    if train.keys() & test.keys():
        parser.error("layout appears on both sides of the split")
    menus = [menu for layout in train.values() for menu in layout]
    weights = fit_ranker(menus)
    report = {
        "features": FEATURES, "weights": weights.tolist(), "train_layouts": list(train),
        "train_menus": len(menus), "test": {key: evaluate(value, weights) for key, value in test.items()},
        "test_total": evaluate([menu for layout in test.values() for menu in layout], weights),
    }
    print(json.dumps(report, indent=2))
    if args.config_out:
        config = {"estimator": {"search": {"learned_birth_weights": weights.tolist()}}}
        args.config_out.write_text(json.dumps(config) + "\n")


if __name__ == "__main__":
    main()

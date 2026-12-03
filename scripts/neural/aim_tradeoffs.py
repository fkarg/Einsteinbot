"""Measure the joint hit-certainty, energy and flight-time tradeoff on fixed menus."""

import argparse
from itertools import product
import json
from pathlib import Path

import numpy as np

from aim_rank import features, fit_logistic, fit_mlp, load_menus, probabilities


ENERGY_PENALTIES = (0.0, 0.001, 0.002, 0.005, 0.01)
TICK_PENALTIES = (0.0, 0.0005, 0.001, 0.002, 0.005)
METRICS = ("hits", "energy", "ticks")


def metrics(shots):
    return {"hits": sum(shot["hit"] for shot in shots),
            "energy": sum(shot["velocity"] for shot in shots),
            "ticks": sum(shot["flight_ticks"] for shot in shots)}


def dominates(left, right):
    left_costs = (-left["hits"], left["energy"], left["ticks"])
    right_costs = (-right["hits"], right["energy"], right["ticks"])
    return all(a <= b for a, b in zip(left_costs, right_costs)) and left_costs != right_costs


def compare(test, predict):
    grid = []
    baseline = {}
    for energy, ticks in product(ENERGY_PENALTIES, TICK_PENALTIES):
        row = {"energy_penalty": energy, "tick_penalty": ticks, "layouts": {}}
        for shard in test.values():
            decisions = shard["decisions"]
            best, first = [], []
            for decision in decisions:
                shots = decision["candidates"]
                penalty = np.asarray([
                    energy * shot["velocity"] + ticks * shot["flight_ticks"] for shot in shots
                ])
                best.append(shots[int(np.argmax(predict(decision) - penalty))])
                first.append(shots[0])
            row["layouts"][shard["world"]] = metrics(best)
            baseline[shard["world"]] = metrics(first)
        row.update({name: sum(part[name] for part in row["layouts"].values()) for name in METRICS})
        grid.append(row)
    for row in grid:
        row["non_dominated"] = not any(dominates(other, row) for other in grid)
    return {
        "menus": sum(len(shard["decisions"]) for shard in test.values()),
        "baseline": {name: sum(part[name] for part in baseline.values()) for name in METRICS},
        "grid": grid,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("train", type=Path)
    parser.add_argument("test", type=Path)
    parser.add_argument("--model", default="logistic", choices=("logistic", "mlp"))
    args = parser.parse_args()
    train, test = load_menus(args.train), load_menus(args.test)
    if train.keys() & test.keys():
        parser.error("layout appears on both sides of the split")
    menus = [d for shard in train.values() for d in shard["decisions"]]
    x = np.asarray([row for d in menus for row in features(d, with_path=True)])
    y = np.asarray([shot["hit"] for d in menus for shot in d["candidates"]], dtype=float)
    mean, scale = x.mean(axis=0), x.std(axis=0)
    scale[scale == 0] = 1.0
    if args.model == "logistic":
        weights = fit_logistic((x - mean) / scale, y)

        def predict(values):
            return probabilities(values, weights)
    else:
        predict, _ = fit_mlp((x - mean) / scale, y)
    predictions = {
        id(d): predict((np.asarray(features(d, with_path=True)) - mean) / scale)
        for shard in test.values() for d in shard["decisions"]
    }
    print(json.dumps(compare(test, lambda d: predictions[id(d)]), indent=2))


if __name__ == "__main__":
    main()

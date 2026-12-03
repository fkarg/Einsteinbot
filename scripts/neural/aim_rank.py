"""Fit a small hit-confidence baseline over recorded targeting menus."""

import argparse
import json
from pathlib import Path

import numpy as np


FEATURES = (
    "flight_ticks",
    "impact_offset",
    "velocity",
    "flight_ticks_x_noise_scale",
    "flight_ticks_over_sqrt_paths",
)
PATH_FEATURES = (
    "path_available",
    "minimum_clearance",
    "covered_fraction",
    "residual_available",
    "residual_rms",
    "planet_only_hit",
)


def probabilities(x, weights):
    log_odds = np.clip(x @ weights[:-1] + weights[-1], -40.0, 40.0)
    return 1.0 / (1.0 + np.exp(-log_odds))


def fit_logistic(x, labels):
    design = np.column_stack((x, np.ones(len(x))))
    weights = np.zeros(design.shape[1])
    penalty = np.eye(design.shape[1]) * 0.01
    penalty[-1, -1] = 0.0
    for _ in range(20):
        prediction = probabilities(x, weights)
        gradient = design.T @ (prediction - labels) / len(x) + penalty @ weights
        curvature = prediction * (1.0 - prediction)
        hessian = (design.T * curvature) @ design / len(x) + penalty
        step = np.linalg.solve(hessian, gradient)
        weights -= step
        if np.max(np.abs(step)) < 1e-8:
            break
    return weights


def load_menus(directory):
    layouts = {}
    for file in sorted(directory.glob("*.json")):
        shard = json.loads(file.read_text())
        if shard["schema"] != 1 or shard["layout"] in layouts:
            raise ValueError(f"{file}: incompatible schema or duplicate layout")
        layouts[shard["layout"]] = shard
    if not layouts:
        raise ValueError(f"{directory}: no recorded menus")
    return layouts


def features(decision, with_path=False):
    paths = max(1, decision["paths_fitted"])
    noise = decision["noise_scale"]
    rows = []
    for shot in decision["candidates"]:
        row = [
            shot["flight_ticks"],
            shot["miss_distance"],
            shot["velocity"],
            shot["flight_ticks"] * noise,
            shot["flight_ticks"] / np.sqrt(paths),
        ]
        if with_path:
            path = shot.get("path") or {}
            residual = path.get("residual_rms")
            row.extend((
                bool(path),
                path.get("minimum_clearance", 0.0),
                path.get("covered_fraction", 0.0),
                residual is not None,
                0.0 if residual is None else residual,
                path.get("planet_only_hit", False),
            ))
        rows.append(row)
    return rows


def evaluate(layouts, mean, scale, weights, prevalence, *, energy_penalty=0.0, tick_penalty=0.0,
             with_path=False, predict=None):
    if predict is None:
        predict = lambda x: probabilities(x, weights)
    report = {}
    for shard in layouts.values():
        count = {
            "decisions": 0, "oracle_in_menu": 0, "current_hits": 0, "learned_hits": 0,
            "gained": 0, "lost": 0, "current_energy": 0, "learned_energy": 0,
            "current_predicted_ticks": 0, "learned_predicted_ticks": 0,
        }
        forecasts, actual = [], []
        for decision in shard["decisions"]:
            shots = decision["candidates"]
            prediction = predict((np.asarray(features(decision, with_path)) - mean) / scale)
            utility = prediction - np.asarray([
                energy_penalty * shot["velocity"] + tick_penalty * shot["flight_ticks"]
                for shot in shots
            ])
            current, learned = shots[0], shots[int(utility.argmax())]
            count["decisions"] += 1
            count["oracle_in_menu"] += any(shot["hit"] for shot in shots)
            count["current_hits"] += current["hit"]
            count["learned_hits"] += learned["hit"]
            count["gained"] += learned["hit"] and not current["hit"]
            count["lost"] += current["hit"] and not learned["hit"]
            count["current_energy"] += current["velocity"]
            count["learned_energy"] += learned["velocity"]
            count["current_predicted_ticks"] += current["flight_ticks"]
            count["learned_predicted_ticks"] += learned["flight_ticks"]
            forecasts.extend(prediction)
            actual.extend(shot["hit"] for shot in shots)
        labels = np.asarray(actual, dtype=float)
        count["candidates"] = len(labels)
        count["brier"] = float(np.mean((np.asarray(forecasts) - labels) ** 2))
        count["constant_brier"] = float(np.mean((prevalence - labels) ** 2))
        p = np.clip(forecasts, 1e-8, 1.0 - 1e-8)
        count["log_loss"] = float(np.mean(-labels * np.log(p) - (1 - labels) * np.log1p(-p)))
        report[shard["world"]] = count
    return report


def fit_mlp(x, labels):
    import torch

    torch.manual_seed(314)
    torch.set_num_threads(1)
    model = torch.nn.Sequential(
        torch.nn.Linear(x.shape[1], 16), torch.nn.Tanh(), torch.nn.Linear(16, 1),
    )
    optimizer = torch.optim.AdamW(model.parameters(), lr=0.003, weight_decay=0.01)
    x = torch.from_numpy(x.astype(np.float32))
    labels = torch.from_numpy(labels.astype(np.float32))
    for _ in range(25):
        for indices in torch.randperm(len(x)).split(256):
            optimizer.zero_grad()
            logits = model(x[indices]).squeeze(-1)
            loss = torch.nn.functional.binary_cross_entropy_with_logits(logits, labels[indices])
            loss.backward()
            optimizer.step()

    @torch.no_grad()
    def predict(values):
        tensor = torch.from_numpy(values.astype(np.float32))
        return torch.sigmoid(model(tensor).squeeze(-1)).numpy()

    return predict, {key: value.tolist() for key, value in model.state_dict().items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("train", type=Path)
    parser.add_argument("test", type=Path)
    parser.add_argument("--path-features", action="store_true")
    parser.add_argument("--model", default="logistic", choices=("logistic", "mlp"))
    parser.add_argument("--energy-penalty", type=float, default=0.0,
                        help="probability units to deduct per unit of launch energy")
    parser.add_argument("--tick-penalty", type=float, default=0.0,
                        help="probability units to deduct per predicted flight tick")
    args = parser.parse_args()
    if not all(np.isfinite(p) and p >= 0 for p in (args.energy_penalty, args.tick_penalty)):
        parser.error("penalties must be finite and nonnegative")
    train, test = load_menus(args.train), load_menus(args.test)
    if train.keys() & test.keys():
        parser.error("layout appears on both sides of the split")
    menus = [d for s in train.values() for d in s["decisions"]]
    if args.path_features and not any(
        shot.get("path") for menu in menus for shot in menu["candidates"]
    ):
        parser.error("path features were not exported for training")
    x = np.asarray([row for decision in menus for row in features(decision, args.path_features)])
    y = np.asarray([shot["hit"] for d in menus for shot in d["candidates"]], dtype=float)
    if not 0 < y.mean() < 1:
        parser.error("training requires hits and misses")
    mean, scale = x.mean(axis=0), x.std(axis=0)
    scale[scale == 0] = 1.0
    standardized = (x - mean) / scale
    if args.model == "mlp":
        predict, weights = fit_mlp(standardized, y)
    else:
        predict, weights = None, fit_logistic(standardized, y).tolist()
    reports = evaluate(
        test, mean, scale, weights, float(y.mean()),
        energy_penalty=args.energy_penalty, tick_penalty=args.tick_penalty,
        with_path=args.path_features, predict=predict,
    )
    print(json.dumps({
        "model": args.model, "features": FEATURES + (PATH_FEATURES if args.path_features else ()),
        "mean": mean.tolist(), "scale": scale.tolist(),
        "weights": weights, "train_candidates": len(y),
        "energy_penalty": args.energy_penalty, "tick_penalty": args.tick_penalty,
        "train": [row["world"] for row in train.values()],
        "test": reports,
    }, indent=2))


if __name__ == "__main__":
    main()

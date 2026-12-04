"""P7 offline screen: rerank the live search's hit pool with a path-feature hit model.

Input: `devtool aim-pool-data` panels (every ranked hit of the current search per recorded
decision, heuristic order, oracle label `hit`, recorded-game `wasted`). Models: logistic on all
path features, logistic on the reduced set, and the 16-unit tanh MLP. Policies: rerank the top K
of the heuristic order, optionally with slots reserved for other flight-time/energy ranges, by
`time_weight * (wait + flight) - 55 ln max(P, floor) - 55 ln(1 + bounty)`.

`screen` prints the comparison (training leave-one-layout-out and the test panel, layout
bootstrap); `freeze` fits one configuration on the given panels and writes the weights JSON the
bot reads (`src/strategy/hit_model.rs`) plus parity rows for the Rust test.
"""

import argparse
import json
import math
from pathlib import Path

import numpy as np

BASE = ("flight_ticks", "miss_distance", "velocity", "flight_ticks_x_noise_scale",
        "flight_ticks_over_sqrt_paths")
FULL = BASE + ("path_available", "minimum_clearance", "covered_fraction", "residual_available",
               "residual_rms", "planet_only_hit")
REDUCED = BASE + ("residual_available", "residual_rms", "planet_only_hit")
FEATURE_SETS = {"full": FULL, "reduced": REDUCED}
HIT_TICKS_PER_EFOLD = 55.0
DOOM_THRESHOLD = 0.04
BOUNTY_VALUE = 1.0
# Flight-time bins (wait + flight ticks) and velocity bins for reserved shortlist slots.
TIME_BINS = (30, 60, 90)
VELOCITY_BINS = (10, 20)


def feature_value(name, decision, shot):
    path = shot.get("path") or {}
    residual = path.get("residual_rms")
    ticks = shot["flight_ticks"]
    return {
        "flight_ticks": lambda: ticks,
        "miss_distance": lambda: shot["miss_distance"],
        "velocity": lambda: shot["velocity"],
        "flight_ticks_x_noise_scale": lambda: ticks * decision["noise_scale"],
        "flight_ticks_over_sqrt_paths": lambda: ticks / math.sqrt(max(1, decision["paths_fitted"])),
        "path_available": lambda: float(bool(path)),
        "minimum_clearance": lambda: path.get("minimum_clearance", 0.0),
        "covered_fraction": lambda: path.get("covered_fraction", 0.0),
        "residual_available": lambda: float(residual is not None),
        "residual_rms": lambda: 0.0 if residual is None else residual,
        "planet_only_hit": lambda: float(path.get("planet_only_hit", False)),
    }[name]()


def rows(decision, names):
    return np.asarray([[feature_value(n, decision, s) for n in names]
                       for s in decision["candidates"]], dtype=float)


def load(directory):
    layouts = {}
    for file in sorted(Path(directory).glob("*.json")):
        shard = json.loads(file.read_text())
        if shard["schema"] != 2:
            raise ValueError(f"{file}: not an aim-pool-data panel")
        # Decisions whose every hit is doomed fire nothing under any order.
        shard["decisions"] = [d for d in shard["decisions"] if any(
            (s["victim_doom"] or 0.0) < DOOM_THRESHOLD for s in d["candidates"])]
        layouts[shard["world"]] = shard
    return layouts


# ---- models -------------------------------------------------------------------------------

def sigmoid(z):
    return 1.0 / (1.0 + np.exp(-np.clip(z, -40.0, 40.0)))


def fit_logistic(x, y):
    design = np.column_stack((x, np.ones(len(x))))
    w = np.zeros(design.shape[1])
    penalty = np.eye(design.shape[1]) * 0.01
    penalty[-1, -1] = 0.0
    for _ in range(50):
        p = sigmoid(design @ w)
        gradient = design.T @ (p - y) / len(x) + penalty @ w
        hessian = (design.T * (p * (1 - p))) @ design / len(x) + penalty
        step = np.linalg.solve(hessian, gradient)
        w -= step
        if np.max(np.abs(step)) < 1e-10:
            break
    return {"coefficients": w[:-1].tolist(), "intercept": float(w[-1])}


def fit_mlp(x, y, seed=314):
    import torch

    torch.manual_seed(seed)
    torch.set_num_threads(1)
    model = torch.nn.Sequential(torch.nn.Linear(x.shape[1], 16), torch.nn.Tanh(),
                                torch.nn.Linear(16, 1))
    optimizer = torch.optim.AdamW(model.parameters(), lr=0.003, weight_decay=0.01)
    xt = torch.from_numpy(x.astype(np.float32))
    yt = torch.from_numpy(y.astype(np.float32))
    for _ in range(25):
        for batch in torch.randperm(len(xt)).split(256):
            optimizer.zero_grad()
            loss = torch.nn.functional.binary_cross_entropy_with_logits(
                model(xt[batch]).squeeze(-1), yt[batch])
            loss.backward()
            optimizer.step()
    state = {k: v.double().numpy() for k, v in model.state_dict().items()}
    return {"hidden_weights": state["0.weight"].tolist(), "hidden_bias": state["0.bias"].tolist(),
            "output_weights": state["2.weight"][0].tolist(), "output_bias": float(state["2.bias"][0])}


def predict(model, x):
    """Probability in float64 from the exported parameters (what the bot evaluates)."""
    z = (x - np.asarray(model["mean"])) / np.asarray(model["scale"])
    p = model["parameters"]
    if model["kind"] == "logistic":
        return sigmoid(z @ np.asarray(p["coefficients"]) + p["intercept"])
    hidden = np.tanh(z @ np.asarray(p["hidden_weights"]).T + np.asarray(p["hidden_bias"]))
    return sigmoid(hidden @ np.asarray(p["output_weights"]) + p["output_bias"])


def fit(kind, names, layouts):
    decisions = [d for shard in layouts for d in shard["decisions"]]
    x = np.vstack([rows(d, names) for d in decisions])
    y = np.asarray([s["hit"] for d in decisions for s in d["candidates"]], dtype=float)
    mean, scale = x.mean(axis=0), x.std(axis=0)
    scale[scale == 0] = 1.0
    z = (x - mean) / scale
    parameters = fit_logistic(z, y) if kind == "logistic" else fit_mlp(z, y)
    return {"kind": kind, "features": list(names), "mean": mean.tolist(),
            "scale": scale.tolist(), "parameters": parameters}


# ---- policies -----------------------------------------------------------------------------

def bin_of(shot):
    time = shot["wait_ticks"] + shot["flight_ticks"] + 1
    return (sum(time >= b for b in TIME_BINS), sum(shot["velocity"] >= b for b in VELOCITY_BINS))


def shortlist(shots, k, reserved):
    """Indices of the shortlist in heuristic order: the top `k - reserved`, then up to
    `reserved` best-ranked shots from (time, velocity) bins not represented yet."""
    if k is None:
        return list(range(len(shots)))
    chosen = list(range(min(len(shots), k - reserved)))
    bins = {bin_of(shots[i]) for i in chosen}
    for i in range(len(chosen), len(shots)):
        if len(chosen) >= min(k, len(shots)):
            break
        if bin_of(shots[i]) not in bins:
            chosen.append(i)
            bins.add(bin_of(shots[i]))
    return chosen


def model_score(shot, p, time_weight, floor, energy_penalty):
    time = shot["wait_ticks"] + shot["flight_ticks"] + 1
    bounty = shot["victim_bounty"] or 0
    return (time_weight * time - HIT_TICKS_PER_EFOLD * math.log(max(p, floor))
            - HIT_TICKS_PER_EFOLD * math.log1p(BOUNTY_VALUE * bounty)
            + energy_penalty * shot["velocity"])


def heuristic_score(shot, energy_penalty):
    return shot["score"] + energy_penalty * shot["velocity"]


def choose(decision, probabilities, policy, energy_penalty=0.0):
    """Index of the fired shot: the reranked shortlist then the rest in heuristic order, the
    first whose victim is not doomed."""
    shots = decision["candidates"]
    if probabilities is None:
        order = sorted(range(len(shots)), key=lambda i: (heuristic_score(shots[i], energy_penalty),
                                                         shots[i]["velocity"], i))
    else:
        short = shortlist(shots, policy["k"], policy["reserved"])
        ranked = sorted(short, key=lambda i: (model_score(
            shots[i], probabilities[i], policy["time_weight"], policy["floor"], energy_penalty),
            shots[i]["velocity"], i))
        rest = set(short)
        order = ranked + [i for i in range(len(shots)) if i not in rest]
    return next(i for i in order if (shots[i]["victim_doom"] or 0.0) < DOOM_THRESHOLD)


def outcome(layout_probabilities, layouts, policy, energy_penalty=0.0):
    """Per layout: hits, available hits (hit and victim not repositioned), energy, time."""
    out = {}
    for shard, probabilities in zip(layouts, layout_probabilities):
        tally = np.zeros(5)
        for d, p in zip(shard["decisions"], probabilities):
            s = d["candidates"][choose(d, p, policy, energy_penalty)]
            tally += (s["hit"], s["hit"] and not s["wasted"], s["velocity"],
                      s["wait_ticks"] + s["flight_ticks"] + 1, 1)
        out[shard["world"]] = tally
    return out


def matched_penalty(layout_probabilities, layouts, policy, energy):
    """Energy penalty (score units per velocity) at which the policy spends `energy`."""
    low, high = -20.0, 20.0
    spend = lambda pen: sum(v[2] for v in outcome(layout_probabilities, layouts, policy, pen).values())
    for _ in range(30):
        mid = (low + high) / 2
        if spend(mid) > energy:
            low = mid
        else:
            high = mid
    return (low + high) / 2


# ---- statistics ---------------------------------------------------------------------------

def bootstrap(per_layout, draws=4000, seed=7):
    """Sum over layouts and a 95% layout-bootstrap interval of the sum."""
    values = np.asarray(per_layout, dtype=float)
    rng = np.random.default_rng(seed)
    sums = values[rng.integers(0, len(values), size=(draws, len(values)))].sum(axis=1)
    return float(values.sum()), float(np.quantile(sums, 0.025)), float(np.quantile(sums, 0.975))


def brier_by_layout(layouts, layout_probabilities):
    out = []
    for shard, probabilities in zip(layouts, layout_probabilities):
        p = np.concatenate([np.asarray(x) for x in probabilities])
        y = np.asarray([s["hit"] for d in shard["decisions"] for s in d["candidates"]], float)
        out.append((float(((p - y) ** 2).sum()), len(y)))
    return out


def brier_ci(a, b=None, draws=4000, seed=7):
    """Pooled Brier (or difference a - b) with a layout-bootstrap interval."""
    se = np.asarray([x[0] for x in a]) - (0 if b is None else np.asarray([x[0] for x in b]))
    n = np.asarray([x[1] for x in a], dtype=float)
    rng = np.random.default_rng(seed)
    pick = rng.integers(0, len(n), size=(draws, len(n)))
    stats = se[pick].sum(axis=1) / n[pick].sum(axis=1)
    return float(se.sum() / n.sum()), float(np.quantile(stats, 0.025)), float(np.quantile(stats, 0.975))


# ---- commands -----------------------------------------------------------------------------

MODELS = {"logistic-full": ("logistic", FULL), "logistic-reduced": ("logistic", REDUCED),
          "mlp": ("mlp", FULL)}


def probabilities_for(model, layouts):
    return [[predict(model, rows(d, model["features"])) for d in shard["decisions"]]
            for shard in layouts]


def lolo(kind, names, layouts):
    """Leave-one-layout-out probabilities on the training layouts."""
    out = []
    for i in range(len(layouts)):
        model = fit(kind, names, layouts[:i] + layouts[i + 1:])
        out.append(probabilities_for(model, [layouts[i]])[0])
    return out


def policies():
    out = [{"name": "heuristic"}]
    for k, reserved in ((3, 0), (5, 0), (5, 2), (8, 0), (8, 2), (12, 0), (12, 3), (None, 0)):
        for time_weight in (0.0, 0.25, 0.5, 1.0):
            out.append({"name": f"K{k or 'all'}r{reserved}w{time_weight}", "k": k,
                        "reserved": reserved, "time_weight": time_weight, "floor": 0.01})
    return out


def report(label, layouts, model_probabilities, out):
    """For each model x policy: totals, differences to the heuristic with layout bootstrap, and
    hits at the heuristic's energy."""
    base = outcome([[None] * len(s["decisions"]) for s in layouts], layouts, None)
    worlds = [s["world"] for s in layouts]
    base_energy = sum(v[2] for v in base.values())
    out[label] = {"heuristic": {k: float(sum(v[j] for v in base.values()))
                                for j, k in enumerate(("hits", "available", "energy", "ticks",
                                                       "decisions"))}}
    for name, probabilities in model_probabilities.items():
        brier = brier_by_layout(layouts, probabilities)
        entry = {"brier": brier_ci(brier)}
        for policy in policies()[1:]:
            got = outcome(probabilities, layouts, policy)
            diff = lambda j, o=got: bootstrap([o[w][j] - base[w][j] for w in worlds])
            row = {"hits": diff(0), "available": diff(1), "energy": diff(2),
                   "mean_ticks": float(sum(got[w][3] for w in worlds) / sum(got[w][4] for w in worlds))}
            if policy["time_weight"] in (0.0, 0.5, 1.0) and policy["k"] in (5, 8, None):
                pen = matched_penalty(probabilities, layouts, policy, base_energy)
                matched = outcome(probabilities, layouts, policy, pen)
                row["at_heuristic_energy"] = {
                    "penalty": pen,
                    "hits": bootstrap([matched[w][0] - base[w][0] for w in worlds]),
                    "available": bootstrap([matched[w][1] - base[w][1] for w in worlds]),
                    "energy": float(sum(matched[w][2] for w in worlds)),
                }
            entry[policy["name"]] = row
        out[label][name] = entry
    out[label]["heuristic_mean_ticks"] = float(
        sum(v[3] for v in base.values()) / sum(v[4] for v in base.values()))


def screen(args):
    train = list(load(args.train).values())
    test = list(load(args.test).values())
    result = {"train": [s["world"] for s in train], "test": [s["world"] for s in test]}
    for label, layouts in (("train_lolo", train), ("test", test)):
        probabilities = {}
        for name, (kind, names) in MODELS.items():
            if label == "train_lolo":
                probabilities[name] = lolo(kind, names, train)
            else:
                probabilities[name] = probabilities_for(fit(kind, names, train), test)
        report(label, layouts, probabilities, result)
        # Model differences in Brier (layout bootstrap), each against the MLP.
        briers = {n: brier_by_layout(layouts, p) for n, p in probabilities.items()}
        result[label]["brier_minus_mlp"] = {
            n: brier_ci(b, briers["mlp"]) for n, b in briers.items() if n != "mlp"}
    # Availability by time to impact among oracle hits (the time cost the labels omit).
    hits = [(s["wait_ticks"] + s["flight_ticks"] + 1, s["wasted"])
            for shard in train + test for d in shard["decisions"] for s in d["candidates"]
            if s["hit"]]
    t = np.asarray([h[0] for h in hits], float)
    w = np.asarray([h[1] for h in hits], float)
    result["wasted_by_ticks"] = [
        {"ticks": f"{lo}-{hi}", "n": int(((t >= lo) & (t < hi)).sum()),
         "wasted": float(w[(t >= lo) & (t < hi)].mean()) if ((t >= lo) & (t < hi)).any() else None}
        for lo, hi in ((0, 30), (30, 60), (60, 90), (90, 120), (120, 400))]
    print(json.dumps(result, indent=1))


def freeze(args):
    layouts = [s for d in args.panels for s in load(d).values()]
    kind, names = MODELS[args.model]
    model = fit(kind, names, layouts)
    model.update({
        "version": 1,
        "model": args.model,
        "shortlist": args.k,
        "reserved": args.reserved,
        "time_weight": args.time_weight,
        "probability_floor": args.floor,
        "trained_on": [s["world"] for s in layouts],
        "candidates": int(sum(len(d["candidates"]) for s in layouts for d in s["decisions"])),
    })
    Path(args.weights).write_text(json.dumps(model, indent=1) + "\n")
    # Parity rows: a spread of real candidates with their features and float64 probability.
    rng = np.random.default_rng(11)
    cases = []
    for shard in layouts:
        for d in shard["decisions"]:
            for s in d["candidates"]:
                cases.append((d, s))
    picks = rng.choice(len(cases), size=min(args.parity_rows, len(cases)), replace=False)
    parity = []
    for i in sorted(picks):
        d, s = cases[i]
        row = rows({**d, "candidates": [s]}, names)
        parity.append({
            "flight_ticks": s["flight_ticks"], "miss_distance": s["miss_distance"],
            "velocity": s["velocity"], "noise_scale": d["noise_scale"],
            "paths_fitted": d["paths_fitted"], "path": s.get("path"),
            "features": row[0].tolist(), "probability": float(predict(model, row)[0]),
        })
    Path(args.parity).write_text(json.dumps(parity, indent=1) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    s = sub.add_parser("screen")
    s.add_argument("train", type=Path)
    s.add_argument("test", type=Path)
    f = sub.add_parser("freeze")
    f.add_argument("panels", type=Path, nargs="+")
    f.add_argument("--model", choices=MODELS, required=True)
    f.add_argument("--k", type=int, required=True)
    f.add_argument("--reserved", type=int, default=0)
    f.add_argument("--time-weight", type=float, required=True)
    f.add_argument("--floor", type=float, default=0.01)
    f.add_argument("--weights", type=Path, required=True)
    f.add_argument("--parity", type=Path, required=True)
    f.add_argument("--parity-rows", type=int, default=64)
    args = parser.parse_args()
    screen(args) if args.command == "screen" else freeze(args)


if __name__ == "__main__":
    main()

"""Offline screening of spatial models for the smoothed residual field."""

import json
import sys
import time
from pathlib import Path

import numpy as np
from scipy.linalg import solve


def kernel(x, y, scales, potential):
    """Mixed derivatives of a scalar covariance, or independent axes."""
    dx = x[:, 0, None] - y[:, 0]
    dy = x[:, 1, None] - y[:, 1]
    d2 = dx * dx + dy * dy
    a, b = 0.0, 0.0
    for scale in scales:
        z = np.exp(d2 * (-0.5 / scale**2)) / len(scales)
        a = a + z
        b = b + z / scale**2
    if not potential:
        return a
    cross = -dx * dy * b
    return np.block([[a - dx * dx * b, cross], [cross, a - dy * dy * b]])


def predict(rows, points, scales=(50.0, 150.0, 500.0), noise=0.1, potential=True):
    """Predict residual acceleration from x, y, smoothed ax and ay."""
    x = rows[:, :2]
    k = kernel(x, x, scales, potential)
    k.flat[:: len(k) + 1] += noise**2
    y = rows[:, 2:].T.reshape(-1) if potential else rows[:, 2:]
    w = solve(k, y, assume_a="pos")
    out = []
    for i in range(0, len(points), 1024):
        field = kernel(points[i : i + 1024], x, scales, potential) @ w
        out.append(field.reshape(2, -1).T if potential else field)
    return np.vstack(out)


def interpolate(field, p):
    x, y = p.astype(int).T
    u, v = (p - p.astype(int)).T[:, :, None]
    return (field[y, x] * (1 - u) + field[y, x + 1] * u) * (1 - v) + (
        field[y + 1, x] * (1 - u) + field[y + 1, x + 1] * u
    ) * v


def mask(points, planets, pad=0):
    keep = np.ones(len(points), dtype=bool)
    for p in planets:
        keep &= (points[:, 0] - p["x"]) ** 2 + (points[:, 1] - p["y"]) ** 2 > (
            p["radius"] + pad
        ) ** 2
    return keep


def acceleration(points, planets):
    field = np.zeros_like(points, dtype=float)
    for p in planets:
        dx = np.array([p["x"], p["y"]]) - points
        field += p["mass"] * dx / np.sum(dx**2, axis=1, keepdims=True) ** 1.5
    return field


def fit(g, path):
    if not g.get("rows"):
        return {}, {}
    nx, ny, c = g["nx"], g["ny"], g["cell"]
    lattice = np.indices((ny, nx))[::-1].reshape(2, -1).T * c + g["origin"]
    usable = mask(lattice, g["planets"], c)
    rows = np.asarray(g["rows"])
    _, ind, count = np.unique(
        np.round((rows[:, :2] - g["origin"]) / c),
        axis=0,
        return_inverse=True,
        return_counts=True,
    )
    data = np.zeros((len(count), 4))
    np.add.at(data, ind, rows)
    data /= count[:, None]
    # Keep one site per 15-unit cell, evenly subsampled in cell order.
    if len(data) > 800:
        data = data[np.linspace(0, len(data) - 1, 800, dtype=int)]
    result = {"base": np.asarray(g["values"]).reshape(ny, nx, 2)}
    cost = {}
    for variant in ["ind", "gp"]:
        t = time.perf_counter()
        values = np.zeros_like(lattice, dtype=float)
        values[usable] = predict(data, lattice[usable], potential=(variant == "gp"))
        cost[variant] = time.perf_counter() - t
        result[variant] = values.reshape(ny, nx, 2)
        path.with_suffix("." + variant).write_text(json.dumps(values.tolist()))
    return result, cost


def score(path):
    g = json.loads(path.read_text())
    truth = g.pop("truth")
    fields, cost = fit(g, path)
    cells = np.array(
        [
            (x, y)
            for x in range(int(g["width"] // 20))
            for y in range(int(g["height"] // 20))
        ]
    )
    cells = cells[mask(cells * 20 + 10, truth)]
    pts = cells * 20 + 10
    seen = set(map(tuple, g["cells"]))
    explore = np.array([tuple(x) in seen for x in cells])
    error = acceleration(pts, g["planets"]) - acceleration(pts, truth)
    scores = {"cost": cost, "length": g.get("length")}
    for arm in ["raw", "base", "gp", "ind"]:
        residual = error.copy()
        if arm in fields:
            residual += interpolate(fields[arm], (pts - g["origin"]) / g["cell"])
        norm = np.linalg.norm(residual, axis=1)
        assert np.isfinite(norm).all()
        scores[arm] = []
        for z in [norm[explore], norm[~explore], norm]:
            scores[arm].append(
                [
                    np.sqrt(np.mean(z**2)),
                    np.median(z),
                    np.quantile(z, 0.90, method="inverted_cdf"),
                    np.max(z),
                    len(z),
                ]
                if len(z)
                else None
            )
    return scores


if __name__ == "__main__":
    d = Path(sys.argv[1])
    stats = {p.stem: score(p) for p in d.glob("*.json")}
    (d / "scores").write_text(json.dumps(stats))

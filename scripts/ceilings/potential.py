"""Profile potential regression on sparse-fit residuals and score a cheaper raster."""

import json
import sys
import time
from pathlib import Path

import numpy as np
from gp import acceleration, interpolate, mask, predict


def regress(g, coarse_grid):
    # Coarsen x4 for prediction, then interpolate onto existing lattice.
    nx, ny, c = g["nx"], g["ny"], g["cell"]
    lattice = np.indices((ny, nx))[::-1].reshape(2, -1).T
    coarse = np.indices(((ny - 1) // 4 + 2, (nx - 1) // 4 + 2))[::-1].transpose(1, 2, 0)
    rows = np.asarray(g["rows"])
    _, idx, cnt = np.unique(
        np.round((rows[:, :2] - g["origin"]) / c),
        axis=0,
        return_inverse=True,
        return_counts=True,
    )
    data = np.zeros((len(cnt), 4))
    np.add.at(data, idx, rows)
    data /= cnt[:, None]
    data = data[
        np.linspace(
            0, len(data) - 1, min(len(data), 128 if coarse_grid else 800), dtype=int
        )
    ]
    keep = mask(lattice * c + g["origin"], g["planets"], c)
    if not coarse_grid:
        vals = np.zeros_like(lattice, dtype=float)
        vals[keep] = predict(data, lattice[keep] * c + g["origin"])
        return vals.reshape(ny, nx, 2)
    approx = predict(data, coarse.reshape(-1, 2) * c * 4 + g["origin"]).reshape(
        coarse.shape
    )
    vals = interpolate(approx, lattice / 4)
    vals[~keep] = 0
    return vals.reshape(ny, nx, 2)


def score(path, full):
    g = json.loads(path.read_text())
    truth = g.pop("truth")
    cpu = {}
    if g.get("rows"):
        if full:
            t = time.process_time()
            fine = regress(g, False)
            cpu["full"] = 1000 * (time.process_time() - t)
            np.testing.assert_allclose(
                fine.reshape(-1, 2),
                np.asarray(json.loads(path.with_suffix(".gp").read_text())),
            )
        t = time.process_time()
        values = regress(g, True)
        cpu["coarse"] = 1000 * (time.process_time() - t)
    cells = np.indices((int(g["width"] // 20), int(g["height"] // 20))).reshape(2, -1).T
    cells = cells[mask(cells * 20 + 10, truth)]
    seen = set(map(tuple, g["cells"]))
    known = np.array([tuple(x) in seen for x in cells])
    pts = cells * 20 + 10
    a = acceleration(pts, truth)
    err = acceleration(pts, g["planets"]) - a
    vec = np.stack(
        (
            a,
            err,
            err + interpolate(values, (pts - g["origin"]) / g["cell"]) if cpu else err,
        )
    )
    return {
        "cpu": cpu,
        "rmse": [
            np.sqrt(np.mean(np.sum(v * v, axis=2), axis=1)).tolist()
            for v in [vec[:, known], vec[:, ~known], vec]
        ],
    }


if __name__ == "__main__":
    for i, layout in enumerate(map(Path, sys.argv[1:])):
        scores = json.loads((layout / "scores").read_text())
        for n, s in scores.items():
            result = score(layout / f"{n}.json", i < 4)
            for region, (flat, raw, coarse) in enumerate(result["rmse"]):
                np.testing.assert_allclose(
                    raw, s["raw"][region][0], atol=1e-8, rtol=0.0
                )
                field = {
                    k: s[k][region][0] / flat for k in ("raw", "base", "ind", "gp")
                }
                print(
                    json.dumps(
                        {
                            "layout": layout.name,
                            "n": int(n),
                            "region": region,
                            "cpu": result["cpu"],
                            "field": dict(**field, coarse=coarse / flat),
                        }
                    )
                )

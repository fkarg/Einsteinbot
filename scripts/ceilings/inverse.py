"""Sparse gravity inversion with tangent-projected dictionary proposals."""

import json
import sqlite3
import sys
import time
from contextlib import closing
from pathlib import Path

import numpy as np
from scipy.spatial import cKDTree

SIZE = np.sqrt(np.array([2e6 * 16 / 9, 2e6 * 9 / 16]))


def field(points, p):
    """Return vector acceleration and the analytic Jacobian by (x, y, radius)."""
    x = p[:, 0] - points[:, 0, None]
    y = p[:, 1] - points[:, 1, None]
    r = p[:, 2]
    d = 1 / np.maximum(x * x + y * y, 1e-8)
    f = (r * r * r * 0.1) * d * np.sqrt(d)
    a = np.stack(((f * x).sum(1), (f * y).sum(1)), axis=1)
    j = np.empty((len(x), 2, len(p), 3))
    j[:, 0, :, 0] = f * (1 - 3 * x * x * d)
    j[:, 0, :, 1] = j[:, 1, :, 0] = -3 * f * x * y * d
    j[:, 1, :, 1] = f * (1 - 3 * y * y * d)
    j[:, 0, :, 2] = 3 * f * x / r
    j[:, 1, :, 2] = 3 * f * y / r
    return a, j.reshape(2 * len(x), 3 * len(p))


def windows(paths):
    """Drop the untimed terminal and duplicate launch. Use second differences."""
    rows = []
    for path in paths:
        t = path[:-1]
        if len(t) > 1 and np.array_equal(t[0], t[1]):
            t = t[1:]
        if len(t) >= 3:
            rows.append(np.stack((t[:-2], t[1:-1], t[2:])))
    l, m, r = np.concatenate(rows, axis=1)
    acc = r - 2 * m + l
    h = (r - l) / 2
    z = 0.4**0.5
    return np.stack((m, m + 0.2 * acc - z * h, m + 0.2 * acc + z * h)), acc


def estimate(nodes, p):
    # Three-node quadrature approximating the discrete Verlet triangle kernel.
    a, j = field(nodes.reshape(-1, 2), p)
    coeff = np.array([1 - 2 * 0.208, 0.208, 0.208])
    return np.einsum("i,ijk->jk", coeff, a.reshape(3, -1, 2)), np.einsum(
        "i,ijk->jk", coeff, j.reshape(3, 2 * nodes.shape[1], 3 * len(p))
    )


def loss(nodes, y, p):
    a, j = estimate(nodes, p)
    # Downweight the highest-curvature windows where a parabolic arc is inaccurate.
    w = 1 / (1 + np.sum(y * y, axis=1))
    e = ((y - a) * w[:, None]).ravel()
    return e @ e, e, j * np.repeat(w, 2)[:, None]


def adjust(nodes, y, p):
    cost, e, j = loss(nodes, y, p)
    damp = 0.001
    for _ in range(24):
        h = j.T @ j
        delta = np.linalg.solve(h + damp * np.diag(1e-7 + np.diag(h)), j.T @ e).reshape(
            -1, 3
        )
        if np.max(abs(delta)) < 1e-4:
            break
        q = p + np.clip(delta, -70, 70)
        q[:, 2] = q[:, 2].clip(20, 40)
        q[:, :2] = q[:, :2].clip(q[:, 2, None], SIZE - q[:, 2, None])
        v = loss(nodes, y, q)
        if v[0] < cost:
            p = q
            cost, e, j = v
            damp = max(1e-7, damp * 0.3)
        else:
            damp *= 5
    return p, cost, e, j


def complete(nodes, y, p, cap):
    """Add sources that explain residuals even after allowing old sources to move."""
    tree = cKDTree(nodes[0])
    grid = np.mgrid[25 : SIZE[0] : 30, 25 : SIZE[1] : 30].reshape(2, -1).T
    grid = grid[tree.query(grid)[0] > 18]
    n = len(y)
    chosen = np.linspace(0, n - 1, min(n, 160)).astype(int)
    idx = (2 * chosen[:, None] + np.arange(2)).ravel()
    x = grid[:, 0] - nodes[0, chosen, 0, None]
    z = grid[:, 1] - nodes[0, chosen, 1, None]
    d = 1 / (x * x + z * z)
    f = d * np.sqrt(d) / (1 + np.sum(y[chosen] ** 2, axis=1))[:, None]
    atoms = np.stack((f * x, f * z), axis=1).reshape(len(idx), -1)
    power = np.sum(atoms * atoms, axis=0)
    cost, e, j = loss(nodes, y, p)
    while len(p) < cap and cost > n * 2e-7:
        r = e[idx]
        h = j[idx]
        a = h.T @ atoms
        # Schur complement of a damped normal equation.
        b = np.linalg.solve(h.T @ h + np.diag(np.sum(h * h, axis=0) * 0.001 + 1e-12), a)
        norm = np.maximum(power - np.sum(a * b, axis=0), 1e-16)
        dot = r @ atoms - (h.T @ r) @ b
        mass = np.clip(dot / norm, 800, 6400)
        gain = (2 * dot - norm * mass) * mass
        if len(p):
            gain[cKDTree(p[:, :2]).query(grid)[0] < 48] = -np.inf
        accepted = False
        for _ in range(3):
            i = gain.argmax()
            if gain[i] < 0:
                break
            proposal = np.append(p, [[*grid[i], np.cbrt(mass[i] * 10)]], axis=0)
            q, v, res, jac = adjust(nodes, y, proposal)
            sep = cKDTree(q[:, :2]).query(q[:, :2], k=2)[0][:, 1]
            if (
                v < cost * 0.975
                and (sep >= 36).all()
                and (tree.query(q[:, :2])[0] > q[:, 2] - 5).all()
            ):
                p, cost, e, j = q, v, res, jac
                accepted = True
                break
            gain[np.sum((grid - grid[i]) ** 2, axis=1) < 75**2] = -np.inf
        if not accepted:
            break
    return p


def read(path):
    result = []
    with closing(sqlite3.connect(f"file:{path}?mode=ro", uri=True)) as db:
        for (j,) in db.execute(
            "select event_json from events where capture_id=2 and event_type='shot_fin' order by sequence"
        ):
            e = json.loads(j)["event"]
            if e not in result:
                result.append(e)
            if len(result) == 60:
                break
    return [
        np.array([[pt["x"], pt["y"]] for pt in e["points"]], dtype=np.float32).astype(
            float
        )
        for e in result
    ]


def planets(p):
    return [{"x": x, "y": y, "radius": r, "mass": r**3 / 10} for x, y, r in p]


def split(nodes, y, p, stable, points):
    cost, e, j = loss(nodes, y, p)
    variance = max(0.0006**2, cost / max(1, len(e) - len(j.T)))
    cov = np.linalg.inv(j.T @ j + 1e-14 * np.eye(j.shape[1])) * variance
    sd = np.sqrt(np.diag(cov).reshape(-1, 3)[:, :2].sum(1))
    close = cKDTree(nodes[0]).query(p[:, :2])[0]
    # Negative radius is local to inverse.patch. A diffuse source has no disk.
    core = planets(p[sd <= 2])
    shell = planets(p)
    for a, d, s in zip(shell, close, sd):
        if s > 2:
            a["radius"] = -max(a["radius"], 0.8 * d)
    # Preserve stable disks and avoid modifying gravity on unthinned evidence.
    guard = planets(p)
    matched = cKDTree(stable).query(p[:, :2])[0]
    nearby = cKDTree(points).query(p[:, :2])[0]
    for a, d, s, m in zip(guard, nearby, sd, matched):
        if s > 2 and m > 2:
            a["radius"] = -max(a["radius"], 0.8 * d)
    return {
        "core": core,
        "shell": shell,
        "guard": guard,
        "solid": [q for q in guard if q["radius"] > 0],
    }


if __name__ == "__main__":
    db, base, out = sys.argv[1:]
    paths = read(db)
    results = {}
    for row in json.loads(Path(base).read_text())["estimator"]["checkpoints"]:
        n = row["paths"]
        nodes, y = windows(paths[:n])
        take = np.linspace(0, len(y) - 1, min(len(y), 300)).astype(int)
        nodes, y = nodes[:, take], y[take]
        p = np.array([[a["x"], a["y"], a["radius"]] for a in row["planets"]]).reshape(
            -1, 3
        )
        results[n] = {}
        for label, start in (("extend", p), ("fresh", np.empty((0, 3)))):
            t = time.process_time()
            q = complete(nodes, y, start, 32)
            print(
                db,
                n,
                label,
                len(p),
                len(q),
                round(time.process_time() - t, 3),
                flush=True,
            )
            results[n][label] = planets(q)
            if label == "extend":
                points = np.concatenate([path[:-1] for path in paths[:n]])
                results[n].update(split(nodes, y, q, p[:, :2], points))
    Path(out).write_text(json.dumps(results))

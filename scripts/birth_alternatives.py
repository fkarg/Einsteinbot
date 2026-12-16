"""One row per frozen birth comparison on a one-candidate replay.

python3 scripts/birth_alternatives.py capture:55 capture:61 > menus.jsonl

Compare the best positive log-evidence gain in the first three starts to
the first start alone. Either may retain the parent (winner 0). All fits
use a separate budget. Scores describe one decision with no future refits.
Group by layout before drawing conclusions. Costs omit invalid fits.
"""
import argparse
import json
from pathlib import Path
from statistics import median
import subprocess
import tempfile


def compare(menu):
    parent = {"gain": 0, "result": menu["parent"]}
    fits = [parent] + [fit or parent for fit in menu["labels"]]
    winner = max(range(len(fits)), key=lambda i: fits[i]["gain"])
    first = fits[1] if fits[1]["gain"] > 0 else parent
    best = fits[winner]
    a, b = first["result"], best["result"]
    flat = a["field_explored_rmse_flat"]
    x, y = a["field_explored_rmse"], b["field_explored_rmse"]
    row = {"paths": menu["n"], "gap": menu["gap"], "winner": winner,
           "first_gain": first["gain"], "gain": best["gain"] - first["gain"],
           "field_delta": (y - x) / flat if flat and x is not None and y is not None else None,
           "recall_delta": b["recall2"] - a["recall2"],
           "spurious_delta": b["spurious"] - a["spurious"],
           "first_dist": first.get("new_dist"), "winner_dist": best.get("new_dist"),
           "first_ms": fits[1].get("ms"),
           "extra_ms": sum(fit["ms"] for fit in menu["labels"][1:] if fit)}
    for n in (8, 32, 64):
        pairs = [(u, v) for u, v in zip(a["errors"][:n], b["errors"][:n])
                 if u is not None and v is not None]
        row[f"pred{n}"] = (median(v for _, v in pairs) - median(u for u, _ in pairs)
                           if pairs and len(a["errors"]) >= n else None)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worlds", nargs="+")
    parser.add_argument("--bin", default="target/debug/devtool")
    parser.add_argument("--db", default="einsteinbot.sqlite3")
    parser.add_argument("--paths", type=int, default=64)
    parser.add_argument("--threads", type=int, default=1)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        config = Path(tmp) / "config.json"
        config.write_text(json.dumps({"estimator": {"search": {
            "joint_refits": 1, "trace_birth_labels": True}}}))
        for world in args.worlds:
            result = json.loads(subprocess.check_output([
                args.bin, "eval", "--mode", "estimator", "--no-cache",
                "--config", str(config), "--world", world, "--db", args.db,
                "--paths", str(args.paths), "--threads", str(args.threads)]))
            for menu in result["estimator"]["work"]["birth_menus"]:
                print(json.dumps({"world": world, **compare(menu)}), flush=True)


if __name__ == "__main__":
    main()

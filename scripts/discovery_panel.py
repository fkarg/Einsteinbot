#!/usr/bin/env python3
"""Emit paired JSON lines for scripts/paired_compare.py. Build devtool first."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

ARMS = {
    "base": {},
    "early_paths": {"removal_after_slices": 0},
    "clearance": {"spawn_removal": "clearance"},
    "early": {"spawn_removal": "clearance", "removal_after_slices": 0},
    "after2": {"spawn_removal": "clearance", "removal_after_slices": 2},
    "one": {"search": {"joint_refits": 1}},
    "contact": {"search": {"contact_seeds": True}},
    "rays": {"search": {"ray_seed": True}},
    "paths": {"search": {"ray_seed": True, "ray_paths": True}},
    "spawns": {"search": {"ray_seed": True, "ray_spawns": True}},
    "both": {"search": {"ray_seed": True, "ray_paths": True, "ray_spawns": True}},
    "potential": {"search": {"ray_seed": True, "ray_paths": True, "ray_spawns": True,
                             "ray_potential": True}},
}


def settled_metrics(rows):
    by_path = {}
    for row in rows:
        error, flat = row["field_explored_rmse"], row["field_explored_rmse_flat"]
        by_path[str(row["paths"])] = dict(
            row, explored_ratio=error / flat if flat and error is not None else None)
    return by_path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arms", choices=ARMS, nargs="+")
    parser.add_argument("--worlds", nargs="+", default=[
        f"capture:{i}" for i in [55, 61, 70, 78, 97, 186, 187, 185]])
    parser.add_argument("--bin", default="target/debug/devtool")
    parser.add_argument("--db", default="einsteinbot.sqlite3")
    parser.add_argument("--paths", type=int, default=32)
    parser.add_argument("--threads", type=int, default=4)
    parser.add_argument("--period-ms", type=int, default=85, help="0 for settled eval")
    parser.add_argument("--reps", type=int, default=1)
    args = parser.parse_args()
    if not args.period_ms and any("removal_after_slices" in ARMS[a] or
                                  "spawn_removal" in ARMS[a] for a in args.arms):
        parser.error("removal comparisons require paced replay (positive --period-ms)")
    with tempfile.TemporaryDirectory() as tmp:
        config = Path(tmp) / "config.json"
        for rep in range(args.reps):
            for i, world in enumerate(args.worlds):
                start = (i + rep) % len(args.arms)
                for arm in args.arms[start:] + args.arms[:start]:
                    config.write_text(json.dumps({"estimator": ARMS[arm]}))
                    cmd = [args.bin, "schedule" if args.period_ms else "eval",
                           "--config", str(config), "--world", world, "--db", args.db,
                           "--paths", str(args.paths), "--threads", str(args.threads)]
                    if args.period_ms:
                        cmd += ["--drain", "--opening-quality", "--period-ms", str(args.period_ms)]
                    else:
                        cmd += ["--mode", "estimator", "--no-cache", "--checkpoints", "8,12,16,32"]
                    output = subprocess.check_output(cmd, text=True)
                    result = json.loads(output.splitlines()[-1] if args.period_ms else output)
                    if not args.period_ms:
                        result["at"] = settled_metrics(result["estimator"].pop("checkpoints"))
                    print(json.dumps(dict(arm=arm, rep=rep, world_arg=world, r=result,
                                          threads=args.threads, settings=ARMS[arm])), flush=True)


if __name__ == "__main__":
    main()

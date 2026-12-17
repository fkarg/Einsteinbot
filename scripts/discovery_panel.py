#!/usr/bin/env python3
"""Emit paired JSON lines for scripts/paired_compare.py. Build devtool first."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

ARMS = {
    "base": {"search": {"joint_refits": 3}},
    "two": {"search": {"joint_refits": 2}},
    "early_paths": {"removal_after_slices": 0},
    "clearance": {"spawn_removal": "clearance"},
    "early": {"spawn_removal": "clearance", "removal_after_slices": 0},
    "after2": {"spawn_removal": "clearance", "removal_after_slices": 2},
    "adaptive": {"search": {"adaptive_joint": True, "joint_refits": 3}},
    "adaptive2": {"search": {"joint_refits": 2, "adaptive_joint": True}},
    "probe": {"search": {"joint_refits": 1, "probe_joint_births": True}},
    "one": {"search": {"joint_refits": 1}},
    "cap24": {"max_planets": 24, "search": {"joint_refits": 1}},
    "cap28": {"max_planets": 28, "search": {"joint_refits": 1}},
    "count24": {"planets": 24, "search": {"joint_refits": 1}},
    "learn": {"learn_planets": True, "search": {"joint_refits": 1}},
    "remove24": {"search": {"joint_refits": 1, "extra_removal": "at24"}},
    "unmatched24": {"search": {"joint_refits": 1, "extra_removal": "unmatched_at24"}},
    "contact": {"search": {"contact_seeds": True}},
    "rays": {"search": {"ray_seed": True}},
    "paths": {"search": {"ray_seed": True, "ray_paths": True}},
    "spawns": {"search": {"ray_seed": True, "ray_spawns": True}},
    "both": {"search": {"ray_seed": True, "ray_paths": True, "ray_spawns": True}},
    "potential": {"search": {"ray_seed": True, "ray_paths": True, "ray_spawns": True,
                             "ray_potential": True}},
}


def checkpoint_metrics(rows):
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
    parser.add_argument("--paths", type=int, default=160)
    parser.add_argument("--checkpoints", default="8,12,13,64,112,160")
    parser.add_argument("--threads", type=int, default=4)
    pace = parser.add_mutually_exclusive_group()
    pace.add_argument("--recorded", action="store_true", help="Replay original path timestamps")
    pace.add_argument("--period-ms", type=int, default=85, help="0 for settled eval")
    parser.add_argument("--single-refit", action="store_true",
                        help="Use the live breadth in historical discovery arms")
    parser.add_argument("--opening-quality", action="store_true")
    parser.add_argument("--reps", type=int, default=1)
    args = parser.parse_args()
    if args.single_refit and any(a in ("adaptive", "adaptive2", "two") for a in args.arms):
        parser.error("--single-refit would erase the breadth comparison")
    if not args.period_ms and any("removal_after_slices" in ARMS[a] or
                                  "spawn_removal" in ARMS[a] for a in args.arms):
        parser.error("removal comparisons require paced replay (positive --period-ms)")
    checkpoints = sorted({int(n) for n in args.checkpoints.split(",") if 0 < int(n) < args.paths}
                         | {args.paths})
    # Paced replay needs the next arrival to close the last observation gap.
    paths = args.paths + 1 if args.period_ms else args.paths
    with tempfile.TemporaryDirectory() as tmp:
        config = Path(tmp) / "config.json"
        for rep in range(args.reps):
            for i, world in enumerate(args.worlds):
                start = (i + rep) % len(args.arms)
                for arm in args.arms[start:] + args.arms[:start]:
                    settings = ARMS[arm].copy()
                    # Preserve the three-fit control for older timing and seed trials.
                    search = dict(settings.get("search", {}))
                    search.setdefault("joint_refits", 3)
                    if args.single_refit:
                        search["joint_refits"] = 1
                    settings["search"] = search
                    config.write_text(json.dumps({"estimator": settings}))
                    cmd = [args.bin, "schedule" if args.period_ms else "eval",
                           "--config", str(config), "--world", world, "--db", args.db,
                           "--paths", str(paths), "--threads", str(args.threads),
                           "--checkpoints", ",".join(map(str, checkpoints))]
                    if args.period_ms:
                        cmd += ["--drain"]
                        cmd += ["--recorded"] if args.recorded else ["--period-ms", str(args.period_ms)]
                        if args.opening_quality:
                            cmd.append("--opening-quality")
                    else:
                        cmd += ["--mode", "estimator", "--no-cache"]
                    output = subprocess.check_output(cmd, text=True)
                    result = json.loads(output.splitlines()[-1] if args.period_ms else output)
                    source = result if args.period_ms else result["estimator"]
                    result["at"] = checkpoint_metrics(source.pop("checkpoints"))
                    if str(args.paths) not in result["at"]:
                        raise ValueError(f"{world} has too few distinct paths for checkpoint {args.paths}")
                    print(json.dumps(dict(arm=arm, rep=rep, world_arg=world, r=result,
                                          threads=args.threads, settings=settings)), flush=True)


if __name__ == "__main__":
    main()

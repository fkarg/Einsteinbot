#!/usr/bin/env python3
"""Run and score relative head-to-head milestone pairs (2x New + 2x Old + 2x Dummy).

    python3 scripts/timeline/relative.py run --bin-dir runs/timeline/bin \
        --server TOURNAMENT --out runs/timeline/run12 --seed 84200 --rounds 3

    python3 scripts/timeline/relative.py score runs/timeline/run12

By default (no --pairs), runs all 27 consecutive milestone pairs from milestones.json.
Default Linux CPU allocation on a 16-core / 32-thread host:
  - 3 parallel lanes × 4 disjoint physical cores (1 core / 2 SMT threads per real bot:
    NewA, NewB, OldA, OldB), plus the remaining cores (4 cores on a 16-core host) shared
    by the 3 tournament servers and 6 Dummy bots.
"""

import argparse
import json
import math
import statistics as st
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import run as tl_run  # noqa: E402
import score as tl_score  # noqa: E402

def consecutive_pairs(manifest):
    return [(manifest[i]["commit"], manifest[i + 1]["commit"]) for i in range(len(manifest) - 1)]


def allocate_relative_lanes(physical_cores, lanes=3, bot_cores=1):
    """Allocate 4 disjoint real-bot slices per lane plus a shared server/dummy slice."""
    per_lane = 4 * bot_cores
    needed = lanes * per_lane + 1
    if len(physical_cores) < needed:
        raise RuntimeError(
            f"need at least {needed} physical cores for {lanes} lanes "
            f"({per_lane}/lane + 1 shared), found {len(physical_cores)}"
        )

    def flatten(cores):
        return ",".join(str(cpu) for core in cores for cpu in core)

    alloc = []
    idx = 0
    for _ in range(lanes):
        lane_map = {}
        for name in ("OldA", "OldB", "NewA", "NewB"):
            lane_map[name] = flatten(physical_cores[idx : idx + bot_cores])
            idx += bot_cores
        alloc.append(lane_map)
    shared = flatten(physical_cores[idx:])
    for lane in alloc:
        for d in ("Dummy1", "Dummy2"):
            lane[d] = shared
    return alloc, shared


def make_relative_roster(old_m, new_m, old_bin, new_bin, dummy_bin, cpu_map, record_db):
    def wrap(name, argv):
        cmd = [sys.executable, str(tl_run.MEASURE), "--out", f"{{out}}/{name}.cpu.json"]
        if cpu_map and cpu_map.get(name):
            cmd.extend(["--cpus", cpu_map[name]])
        cmd.append("--")
        cmd.extend(argv)
        return {"name": name, "argv": cmd}

    def ein_argv(binary, no_tui, extra=()):
        argv = [str(binary), "--host", "127.0.0.1", "--port", "{port}", "--name", "{name}"]
        if no_tui:
            argv.append("--no-tui")
        if record_db:
            argv.extend(["--db-path", "{out}/{name}.sqlite3"])
        else:
            argv.append("--no-record")
        argv.extend(extra)
        return argv

    old_argv = ein_argv(old_bin, old_m.get("no_tui", True), ("--target",))
    new_argv = ein_argv(new_bin, new_m.get("no_tui", True), ("--target",))
    dum_argv = ein_argv(dummy_bin, True, ("--dummy", "--no-target"))
    return [
        wrap("OldA", old_argv),
        wrap("OldB", old_argv),
        wrap("NewA", new_argv),
        wrap("NewB", new_argv),
        wrap("Dummy1", dum_argv),
        wrap("Dummy2", dum_argv),
    ]


def cmd_run(args):
    manifest_list = json.loads(args.manifest.read_text())
    manifest = {m["commit"]: m for m in manifest_list}
    pairs = (
        [tuple(p.split(":", 1)) for p in args.pairs]
        if args.pairs
        else consecutive_pairs(manifest_list)
    )
    lane_allocs = None
    if not args.no_pin:
        if not sys.platform.startswith("linux"):
            raise SystemExit("CPU pinning requires Linux; pass --no-pin on macOS")
        cores = tl_run.discover_physical_cores()
        lane_allocs, shared = allocate_relative_lanes(cores, lanes=args.lanes, bot_cores=args.bot_cores)
        print(f"Pinned {args.lanes} relative lanes (shared server/dummy CPUs={shared})", flush=True)

    dummy_bin = (args.bin_dir / args.dummy_commit).resolve()
    if not dummy_bin.exists():
        raise FileNotFoundError(f"missing dummy binary {dummy_bin}")
    args.out.mkdir(parents=True, exist_ok=True)

    for pair_idx, (old_c, new_c) in enumerate(pairs, start=1):
        old_m = manifest.get(old_c, {"commit": old_c, "no_tui": True, "label": old_c})
        new_m = manifest.get(new_c, {"commit": new_c, "no_tui": True, "label": new_c})
        old_bin = (args.bin_dir / old_c).resolve()
        new_bin = (args.bin_dir / new_c).resolve()
        for b in (old_bin, new_bin):
            if not b.exists():
                raise FileNotFoundError(f"missing binary {b}")

        p_out = (args.out / f"{pair_idx:02d}-{old_c}-vs-{new_c}").resolve()
        p_out.mkdir(parents=True, exist_ok=True)
        (p_out / "pair.json").write_text(json.dumps({
            "pair_index": pair_idx,
            "old": old_m,
            "new": new_m,
            "seed": args.seed,
            "rounds": args.rounds,
            "seconds": args.seconds,
            "lanes": args.lanes,
        }, indent=2) + "\n")

        slices = tl_run.split_seeds(args.seed, args.rounds, args.lanes)

        def run_lane(lane_idx, lane_seed, lane_rounds):
            lane_dir = p_out / f"lane-{lane_idx}"
            roster_path = p_out / f"roster-lane-{lane_idx}.json"
            cpu_map = lane_allocs[lane_idx] if lane_allocs else None
            roster = make_relative_roster(old_m, new_m, old_bin, new_bin, dummy_bin, cpu_map, args.record_db)
            roster_path.write_text(json.dumps(roster, indent=2) + "\n")
            cmd = [
                sys.executable, str(args.tournament_run.resolve()), str(roster_path), str(lane_dir),
                "--server", str(args.server.resolve()), "--seed", str(lane_seed),
                "--rounds", str(lane_rounds), "--seconds", str(args.seconds), "--jobs", "1",
            ]
            if args.resume and lane_dir.exists():
                cmd.append("--resume")
            subprocess.run(cmd, check=True)

        print(f"=== {old_c} ({old_m['label']}) vs {new_c} ({new_m['label']}) — {args.rounds}x{args.seconds}s ===", flush=True)
        with ThreadPoolExecutor(max_workers=len(slices)) as pool:
            futs = [pool.submit(run_lane, i, s, n) for i, (s, n) in enumerate(slices)]
            for f in as_completed(futs):
                f.result()


def pool_pairs(run_dirs):
    """Group the folders of the same OLD:NEW pair across runs, in the order of the first run."""
    groups = {}
    for root in run_dirs:
        for path in sorted(root.glob("*/pair.json")):
            meta = json.loads(path.read_text())
            groups.setdefault((meta["old"]["commit"], meta["new"]["commit"]), []).append(path.parent)
    return list(groups.values())


def score_pair(pair_dirs):
    """Score one pair over the matches of all its folders (runs with different seeds)."""
    meta = json.loads((pair_dirs[0] / "pair.json").read_text())
    blocks = [p for d in pair_dirs for p in d.glob("**/main-b*/block.json")]
    matches = sorted((tl_score.score_block(p.parent) for p in blocks), key=lambda m: m["seed"])
    summary = {}
    for metric in tl_score.METRICS:
        olds, news, diffs = [], [], []
        for m in matches:
            o_vals = [m["bots"][k][metric] for k in ("OldA", "OldB") if k in m["bots"] and m["bots"][k][metric] is not None]
            n_vals = [m["bots"][k][metric] for k in ("NewA", "NewB") if k in m["bots"] and m["bots"][k][metric] is not None]
            if o_vals and n_vals:
                om, nm = st.mean(o_vals), st.mean(n_vals)
                olds.append(om)
                news.append(nm)
                diffs.append(nm - om)
        ci = tl_score.t95(len(diffs) - 1) * st.stdev(diffs) / math.sqrt(len(diffs)) if len(diffs) > 1 else None
        summary[metric] = {
            "n": len(diffs),
            "old_mean": round(st.mean(olds), 4) if olds else None,
            "new_mean": round(st.mean(news), 4) if news else None,
            "diff_mean": round(st.mean(diffs), 4) if diffs else None,
            "diff_ci95": round(ci, 4) if ci is not None else None,
            "wins": sum(d > 0 for d in diffs),
        }
    return {**meta, "rounds": len(matches), "matches_scored": len(matches),
            "seeds": [m["seed"] for m in matches], "metrics": summary}


def cmd_score(args):
    rows = [score_pair(dirs) for dirs in pool_pairs(args.run_dirs)]
    for r in rows:
        km = r["metrics"]["kills_per_min"]
        es = r["metrics"]["energy_per_shot"]
        cpu = r["metrics"]["cpu_s"]
        ci = f"±{km['diff_ci95']:.1f}" if km["diff_ci95"] is not None else "±-"
        print(
            f"{r['old']['commit']} -> {r['new']['commit']} ({r['matches_scored']}m): "
            f"k/m {km['old_mean']:.1f} -> {km['new_mean']:.1f} ({km['diff_mean']:+.1f} {ci}, {km['wins']}/{km['n']}W)  "
            f"e/sh {es['old_mean'] or 0:.2f} -> {es['new_mean'] or 0:.2f}  "
            f"CPU {cpu['old_mean'] or 0:.1f} -> {cpu['new_mean'] or 0:.1f}s"
        )
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps({"pairs": rows}, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="sub", required=True)

    p_run = sub.add_parser("run")
    p_run.add_argument("--bin-dir", type=Path, required=True)
    p_run.add_argument("--out", type=Path, required=True)
    p_run.add_argument("--server", type=Path, default=tl_run.DEFAULT_TOURNAMENT_BIN)
    p_run.add_argument("--tournament-run", type=Path, default=tl_run.DEFAULT_TOURNAMENT_RUN)
    p_run.add_argument("--manifest", type=Path, default=tl_run.MANIFEST)
    p_run.add_argument("--dummy-commit", default="31f7473")
    p_run.add_argument("--pairs", nargs="+", default=None, help="OLD:NEW commit pairs (default: all 27 consecutive)")
    p_run.add_argument("--seed", type=int, default=84200)
    p_run.add_argument("--rounds", type=int, default=3)
    p_run.add_argument("--seconds", type=int, default=60)
    p_run.add_argument("--lanes", type=int, default=3)
    p_run.add_argument("--bot-cores", type=int, default=1)
    p_run.add_argument("--no-pin", action="store_true")
    p_run.add_argument("--record-db", action="store_true")
    p_run.add_argument("--resume", action="store_true")

    p_score = sub.add_parser("score")
    p_score.add_argument("run_dirs", nargs="+", type=Path)
    p_score.add_argument("--json", dest="json_out", type=Path, default=None)

    args = parser.parse_args()
    if args.sub == "run":
        cmd_run(args)
    else:
        cmd_score(args)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Run timeline milestones across 3 asymmetric-pinned lanes using NeumannWars' tournament runner.

    python3 scripts/timeline/run.py --bin-dir runs/timeline/bin --gravitoast /path/to/gravitoast \
        --server /path/to/tournament --out runs/timeline/run10 --pilot --seed 84000 --rounds 6

Default Linux CPU allocation on a 16-core / 32-thread host (e.g. jolly, Ryzen 9 9950X3D):
  - 3 parallel lanes, each owning 5 disjoint physical cores (10 SMT threads):
      Cand       = 3 physical cores (6 threads)
      Anchor     = 1 physical core  (2 threads)
      Gravitoast = 1 physical core  (2 threads)
  - Remaining physical core(s) (1 core / 2 threads on a 16-core host):
      shared by all 3 tournament servers and 3 Dummy bots.
Pass --no-pin on macOS or smaller hosts to run without sched_setaffinity pinning.
"""

import argparse
import json
import os
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

HERE = Path(__file__).resolve().parent
MANIFEST = HERE / "milestones.json"
MEASURE = HERE / "measure.py"
DEFAULT_TOURNAMENT_RUN = HERE.parents[2] / "NeumannWars" / "scripts" / "tournament" / "run.py"
DEFAULT_TOURNAMENT_BIN = HERE.parents[2] / "NeumannWars" / "target" / "release" / "tournament"


def discover_physical_cores():
    """Return sorted list of physical cores, each as a sorted list of its logical CPU IDs."""
    allowed = sorted(os.sched_getaffinity(0))
    by_core = defaultdict(list)
    for cpu in allowed:
        topo = Path(f"/sys/devices/system/cpu/cpu{cpu}/topology")
        key = (
            int((topo / "physical_package_id").read_text().strip()),
            int((topo / "core_id").read_text().strip()),
        )
        by_core[key].append(cpu)
    return [sorted(cpus) for _, cpus in sorted(by_core.items())]


def allocate_lanes(physical_cores, lanes=3, cand_cores=3, anchor_cores=1, toast_cores=1, yardstick="default"):
    """Split physical cores into disjoint per-lane bot slices plus a shared server/dummy slice."""
    per_lane = cand_cores + (anchor_cores if yardstick == "default" else 0) + toast_cores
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
        c_slice = physical_cores[idx : idx + cand_cores]
        idx += cand_cores
        lane_map = {"Cand": flatten(c_slice)}
        if yardstick == "default":
            a_slice = physical_cores[idx : idx + anchor_cores]
            idx += anchor_cores
            lane_map["Anchor"] = flatten(a_slice)
        t_slice = physical_cores[idx : idx + toast_cores]
        idx += toast_cores
        lane_map["Gravitoast"] = flatten(t_slice)
        alloc.append(lane_map)
    shared = flatten(physical_cores[idx:])
    for lane in alloc:
        if yardstick == "default":
            lane["Dummy"] = shared
        else:
            lane["DummyA"] = shared
            lane["DummyB"] = shared
    return alloc, shared


def split_seeds(seed, rounds, lanes):
    """Partition [seed, seed+rounds) into up to `lanes` contiguous (lane_seed, lane_rounds) slices."""
    active = min(lanes, rounds)
    base, rem = divmod(rounds, active)
    slices = []
    cur = seed
    for i in range(active):
        n = base + (1 if i < rem else 0)
        slices.append((cur, n))
        cur += n
    return slices


def make_roster(milestone, cand_bin, anchor_bin, gravitoast_bin, cpu_map, record_db, yardstick="default"):
    def wrap(name, argv):
        cmd = [sys.executable, str(MEASURE), "--out", f"{{out}}/{name}.cpu.json"]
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

    cand_argv = ein_argv(cand_bin, milestone.get("no_tui", True), ("--target",))
    anchor_argv = ein_argv(anchor_bin, True)
    dummy_argv = ein_argv(anchor_bin, True, ("--dummy", "--no-target"))
    toast_argv = [str(gravitoast_bin), "127.0.0.1", "--port", "{port}", "--name", "{name}"]

    if yardstick == "soft":
        return [
            wrap("Cand", cand_argv),
            wrap("Gravitoast", toast_argv),
            wrap("DummyA", dummy_argv),
            wrap("DummyB", dummy_argv),
        ]
    return [
        wrap("Cand", cand_argv),
        wrap("Anchor", anchor_argv),
        wrap("Gravitoast", toast_argv),
        wrap("Dummy", dummy_argv),
    ]


def run_milestone(milestone, args, lane_allocs):
    commit = milestone["commit"]
    cand_bin = (args.bin_dir / commit).resolve()
    anchor_bin = (args.bin_dir / args.anchor).resolve()
    if not cand_bin.exists():
        raise FileNotFoundError(f"missing candidate binary {cand_bin} (run build.py first)")
    if not anchor_bin.exists():
        raise FileNotFoundError(f"missing anchor binary {anchor_bin} (run build.py first)")

    m_out = (args.out / f"{milestone['index']:02d}-{commit}").resolve()
    m_out.mkdir(parents=True, exist_ok=True)
    (m_out / "milestone.json").write_text(json.dumps({
        **milestone,
        "anchor": args.anchor,
        "yardstick": args.yardstick,
        "seed": args.seed,
        "rounds": args.rounds,
        "seconds": args.seconds,
        "lanes": args.lanes,
        "pinned": not args.no_pin,
        "lane_cpus": lane_allocs,
    }, indent=2) + "\n")

    slices = split_seeds(args.seed, args.rounds, args.lanes)

    def run_lane(lane_idx, lane_seed, lane_rounds):
        lane_dir = m_out / f"lane-{lane_idx}"
        roster_path = m_out / f"roster-lane-{lane_idx}.json"
        cpu_map = lane_allocs[lane_idx] if lane_allocs else None
        roster = make_roster(
            milestone, cand_bin, anchor_bin, args.gravitoast.resolve(), cpu_map, args.record_db, args.yardstick
        )
        roster_path.write_text(json.dumps(roster, indent=2) + "\n")

        cmd = [
            sys.executable,
            str(args.tournament_run.resolve()),
            str(roster_path),
            str(lane_dir),
            "--server",
            str(args.server.resolve()),
            "--seed",
            str(lane_seed),
            "--rounds",
            str(lane_rounds),
            "--seconds",
            str(args.seconds),
            "--jobs",
            "1",
        ]
        if args.resume and lane_dir.exists():
            cmd.append("--resume")
        subprocess.run(cmd, check=True)

    print(f"=== [{milestone['index']:02d}] {commit} ({milestone['label']}) — {args.rounds}x{args.seconds}s ===", flush=True)
    with ThreadPoolExecutor(max_workers=len(slices)) as pool:
        futures = [
            pool.submit(run_lane, idx, l_seed, l_rounds)
            for idx, (l_seed, l_rounds) in enumerate(slices)
        ]
        for fut in as_completed(futures):
            fut.result()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--gravitoast", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--server", type=Path, default=DEFAULT_TOURNAMENT_BIN)
    parser.add_argument("--tournament-run", type=Path, default=DEFAULT_TOURNAMENT_RUN)
    parser.add_argument("--manifest", type=Path, default=MANIFEST)
    parser.add_argument("--anchor", default="31f7473")
    parser.add_argument("--seed", type=int, default=84000)
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--lanes", type=int, default=3)
    parser.add_argument("--cand-cores", type=int, default=3)
    parser.add_argument("--anchor-cores", type=int, default=1)
    parser.add_argument("--toast-cores", type=int, default=1)
    parser.add_argument("--yardstick", choices=("default", "soft"), default="default",
                        help="default: Cand+Anchor+Gravitoast+Dummy; soft: Cand+Gravitoast+2xDummy")
    parser.add_argument("--no-pin", action="store_true")
    parser.add_argument("--record-db", action="store_true", help="keep SQLite captures (default: --no-record)")
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--pilot", action="store_true")
    parser.add_argument("--non-pilot", action="store_true", help="run all milestones not in --pilot")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--commits", nargs="+")
    args = parser.parse_args()

    manifest = json.loads(args.manifest.read_text())
    if args.commits:
        by_hash = {m["commit"]: m for m in manifest}
        selected = [by_hash[c] for c in args.commits]
    elif args.all:
        selected = manifest
    elif args.non_pilot:
        selected = [m for m in manifest if not m.get("pilot")]
    elif args.pilot:
        selected = [m for m in manifest if m.get("pilot")]
    else:
        parser.error("specify one of --pilot, --non-pilot, --all, or --commits")

    lane_allocs = None
    if not args.no_pin:
        if not sys.platform.startswith("linux"):
            parser.error("CPU pinning requires Linux; pass --no-pin on macOS")
        cores = discover_physical_cores()
        lane_allocs, shared = allocate_lanes(
            cores,
            lanes=args.lanes,
            cand_cores=args.cand_cores,
            anchor_cores=args.anchor_cores,
            toast_cores=args.toast_cores,
            yardstick=args.yardstick,
        )
        print(f"Pinned {args.lanes} lanes ({len(cores)} physical cores total; shared server/dummy CPUs={shared}):", flush=True)
        for i, alloc in enumerate(lane_allocs):
            print(f"  lane {i}: {alloc}", flush=True)

    args.out.mkdir(parents=True, exist_ok=True)
    for milestone in selected:
        run_milestone(milestone, args, lane_allocs)


if __name__ == "__main__":
    main()

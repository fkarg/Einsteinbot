#!/usr/bin/env python3
"""Paired NewtonWars games on the compute host (see docs/usage.md, "Paired games on jolly").

A pair is one game per arm on the same fresh server seed, played at the same time on two
servers. Each game: a headless server (Xvfb) on its own port, the focal Einsteinbot `Einstein`
and the `--opponents`, all on loopback. Opponent kinds: `sample` (NewtonWars sample bot
nwbot.py, Sample1..), `newton` (Savo2610/newton-bot reconstructing planets itself, NewtonBot1..)
and `einstein` (Einsteinbot of the `--opponent` build: Bohr, Curie, Planck). The focal bot takes
slot 0, or with `--random-seat` a slot drawn per pair (the same in both games). Each game gets
its own block of `--cores`: the focal bot is pinned to `--focal-cores` of them, the Einsteinbot
and newton-bot opponents share the next `--opponent-cores` (both size their thread pools from
the affinity mask), so an arm's CPU use cannot slow its own opponents. The server (patched with nw-reseed.patch) draws every round's planets
and spawns from the seed, so both games of a pair start each round on the same layout; play then
diverges. A game is `--rounds` full rounds; then the bots are stopped (SIGINT first).

The exact preset --opponents gravitoast,einstein,anchor splits --opponent-cores equally
between ROOT/bin/gravitoast, ROOT/bin/NAME (from --opponent NAME), and ROOT/bin/anchor.
Each binary needs a sibling NAME.rev. Gravitoast uses a 16-byte/s action budget.

Writes OUT/pNNN-ARM/ (server.log, captures and logs, einstein.* for the focal bot, game.json)
and OUT/load.jsonl (1-minute load average every 10 s).

    python3 pairs.py --arm new --arm old --pairs 10 --concurrent 3 --seed-base 6000 --out runs/pilot
    python3 pairs.py --arm new --arm old --opponents newton,newton,einstein --random-seat \
        --focal-cores 2 --opponent-cores 4 --concurrent 2 --cores 0-23 --seed-base 8000 \
        --pairs 10 --out runs/pilot-newton
"""
import argparse
import json
import os
import queue
import random
import signal
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

# The mixed field has a dedicated CPU block per opponent. Keep their order
# fixed across arms, including when the focal seat is drawn at random.
MIXED = ["gravitoast", "einstein", "anchor"]


def mixed_field(cores, current):
    if not cores or len(cores) % 3:
        raise ValueError("the mixed field needs three equal nonempty opponent CPU blocks")
    n = len(cores) // 3
    return [
        ("Gravitoast", "gravitoast", cores[:n]),
        ("Bohr", current, cores[n:2 * n]),
        ("Curie", "anchor", cores[2 * n:]),
    ]


ROOT = Path(os.environ.get("HARNESS_ROOT", "/tmp/einstein-harness"))
SERVER_DIR = ROOT / "server"
FOCAL = "Einstein"
NAMES = {"sample": ["Sample1", "Sample2", "Sample3"], "newton": ["NewtonBot1", "NewtonBot2", "NewtonBot3"],
         "einstein": ["Bohr", "Curie", "Planck"]}  # names never reach other bots on the wire
NEWTON_BOT = ROOT / "bots" / "newton-bot"


def loadavg():
    return float(Path("/proc/loadavg").read_text().split()[0])


def cpu_seconds(pid):
    """User plus system CPU time of a live process, or None."""
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    except (FileNotFoundError, IndexError, ProcessLookupError):
        return None


def count(path, prefix):
    try:
        with open(path, "rb") as f:
            return sum(1 for line in f if line.startswith(prefix))
    except FileNotFoundError:
        return 0


def wait_for(path, prefix, timeout, proc=None):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if count(path, prefix):
            return True
        if proc is not None and proc.poll() is not None:
            return False
        time.sleep(0.1)
    return False


def stop(procs, sig, grace):
    for p in procs:
        if p.poll() is None:
            try:
                os.killpg(p.pid, sig)
            except ProcessLookupError:
                pass
    deadline = time.time() + grace
    for p in procs:
        try:
            p.wait(timeout=max(0.1, deadline - time.time()))
        except subprocess.TimeoutExpired:
            pass


def run_game(args, game_dir, arm, seed, port, display, cores, seat, http_base):
    """`cores`: (focal cores, opponent cores)."""
    """One game: `arm` as the focal bot in slot `seat`, the opponents in the other slots."""
    game_dir.mkdir(parents=True)  # never append to an earlier game's captures
    server_argv = ["./nw", "fullscreen", "0", "port", str(port), "seed", str(seed),
                   "rate", args.rate, "roundtime", str(args.roundtime),
                   "boardtime", str(args.boardtime), "startpause", str(args.startpause),
                   "planets", "24"]
    opponent_rev = (ROOT / "bin" / f"{args.opponent}.rev").read_text().strip() \
        if "einstein" in args.opponents else None
    binary, arm_env = args.binary[arm], args.env[arm]
    meta = {"arm": arm, "binary": binary, "arm_env": arm_env,
            "rev": (ROOT / "bin" / f"{binary}.rev").read_text().strip(), "seed": seed,
            "opponents": args.opponents, "opponent_rev": opponent_rev, "seat": seat, "port": port,
            "cores": cores, "rounds": args.rounds, "server_argv": server_argv,
            "load_start": loadavg(), "started_unix_ms": int(time.time() * 1000)}
    server_log = game_dir / "server.log"
    env = dict(os.environ, LP_NUM_THREADS="1")
    focal_cores, opponent_cores = cores

    def pin(cpus):
        return ["taskset", "-c", ",".join(map(str, cpus))]

    def einsteinbot(binary, name, cpus):
        # Einsteinbot sizes its thread pools from the affinity mask, so this also caps its threads.
        return pin(cpus) + [str(ROOT / "bin" / binary), "--host", "127.0.0.1", "--port", str(port),
                      "--name", name, "--no-tui", "--db-path", str(game_dir / f"{name.lower()}.sqlite3")]

    def newton_bot(name, http_port):
        config = game_dir / f"{name.lower()}.nb.json"
        config.write_text(json.dumps({
            "autoNetwork": False, "useServerPlanets": False, "energyRate": float(args.rate),
            "energyLimit": 200.01, "roundTime": args.roundtime, "boardTime": args.boardtime}))
        return pin(opponent_cores) + ["node", str(NEWTON_BOT / "src" / "server.js"), "--connect", "--host=127.0.0.1",
                      f"--port={port}", f"--name={name}", f"--http={http_port}", f"--config={config}"]

    # (name, argv, cwd, heavy): heavy bots are pinned, logged and stopped with SIGINT first.
    entrants = []
    if args.opponents == MIXED:
        field = mixed_field(opponent_cores, args.opponent)
        meta["references"] = {}
        for name, build, cpus in field:
            meta["references"][name] = {
                "binary": build, "rev": (ROOT / "bin" / f"{build}.rev").read_text().strip(),
                "cores": cpus,
            }
            if name == "Gravitoast":
                argv = pin(cpus) + [str(ROOT / "bin" / build), "127.0.0.1", "--port", str(port),
                                    "--name", name, "--action-byte-rate", "16"]
            else:
                argv = einsteinbot(build, name, cpus)
            entrants.append((name, argv, game_dir, True))
    else:
        seen = {kind: 0 for kind in NAMES}
        for kind in args.opponents:
            name = NAMES[kind][seen[kind]]
            seen[kind] += 1
            if kind == "sample":
                entrants.append((name, ["python3", "-I", str(ROOT / "bots" / "nwbot.py"), "127.0.0.1",
                                        str(port), name, str(seed * 10 + len(entrants) + 1)], game_dir, False))
            elif kind == "newton":
                entrants.append((name, newton_bot(name, http_base + len(entrants)), NEWTON_BOT, True))
            else:
                entrants.append((name, einsteinbot(args.opponent, name, opponent_cores), game_dir, True))
    entrants.insert(seat, (FOCAL, einsteinbot(binary, FOCAL, focal_cores), game_dir, True))
    meta["entrants"] = [{"slot": k, "name": n, "argv": a} for k, (n, a, _, _) in enumerate(entrants)]
    infra, bots, heavy = [], [], []
    try:
        # Another run on the same port would take our bots into its game.
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", port)) == 0:
                raise RuntimeError(f"port {port} is already in use; pick another --base-port")
        infra.append(subprocess.Popen(["Xvfb", display, "-screen", "0", "640x480x24"],
                                      stdout=subprocess.DEVNULL,
                                      stderr=open(game_dir / "xvfb.log", "w"),
                                      start_new_session=True))
        time.sleep(1.0)
        server = subprocess.Popen(server_argv, cwd=SERVER_DIR, stdout=open(server_log, "w"),
                                  stderr=subprocess.STDOUT, env=dict(env, DISPLAY=display),
                                  start_new_session=True)
        infra.insert(0, server)
        # The listening line comes after a successful bind; a failed bind exits the server.
        if not wait_for(server_log, b"waiting for connections", 10, server) or server.poll() is not None:
            raise RuntimeError(f"server on port {port} did not start, see {server_log}")
        time.sleep(0.5)
        # Join order fixes the slots: each entrant waits for the previous one to join.
        for k, (name, argv, cwd, is_heavy) in enumerate(entrants):
            out = open(game_dir / f"{name.lower()}.log", "w") if is_heavy else subprocess.DEVNULL
            err = subprocess.STDOUT if is_heavy else open(game_dir / f"{name.lower()}.err", "w")
            proc = subprocess.Popen(argv, cwd=cwd, stdout=out, stderr=err,
                                    env=dict(env, **arm_env) if name == FOCAL else env,
                                    start_new_session=True)
            bots.append(proc)
            if is_heavy:
                heavy.append((name, proc))
            if not wait_for(server_log, f"REFEREE\tjoin\tslot={k}\t".encode(), 10, proc):
                raise RuntimeError(f"{name} did not join as slot {k}")
        meta["joined_unix_ms"] = int(time.time() * 1000)
        if count(server_log, b"REFEREE\tround_start"):
            raise RuntimeError("a round started before every bot joined; raise --startpause")
        deadline = time.time() + args.startpause + args.rounds * (args.roundtime + args.boardtime) + 60
        while count(server_log, b"REFEREE\tround_end") < args.rounds:
            if server.poll() is not None:
                raise RuntimeError(f"server exited with {server.returncode}")
            for (name, _, _, _), proc in zip(entrants, bots):
                if proc.poll() is not None:
                    raise RuntimeError(f"{name} exited with {proc.returncode}")
            if time.time() > deadline:
                raise RuntimeError("rounds did not finish in time")
            time.sleep(0.5)
        meta["cpu_s"] = {name: cpu_seconds(proc.pid) for name, proc in heavy}
        meta["focal_cpu_s"] = meta["cpu_s"][FOCAL]
        meta["ok"] = True
    except Exception as error:
        meta["ok"] = False
        meta["error"] = repr(error)
        print(f"[{game_dir.name}] FAILED: {error!r}", flush=True)
    finally:
        meta["ended_unix_ms"] = int(time.time() * 1000)
        meta["load_end"] = loadavg()
        meta["exit_before_stop"] = {name: proc.poll() for name, proc in heavy}
        stop([proc for _, proc in heavy], signal.SIGINT, 20)
        stop(bots, signal.SIGKILL, 5)
        stop(infra, signal.SIGTERM, 5)
        stop(infra, signal.SIGKILL, 2)
        (game_dir / "game.json").write_text(json.dumps(meta, indent=1))
    return meta


def run_pair(args, pair, slot):
    seed = args.seed_base + pair
    rng = random.Random(seed)
    arms = list(args.arm)
    rng.shuffle(arms)  # start order within the pair
    seat = rng.randrange(len(args.opponents) + 1) if args.random_seat else 0  # shared focal slot
    k = args.focal_cores + args.opponent_cores
    results = {}
    threads = []
    for g, arm in enumerate(arms):
        index = 2 * slot + g
        block = args.cores[index * k:(index + 1) * k]
        cores = (block[:args.focal_cores], block[args.focal_cores:])
        game_dir = Path(args.out) / f"p{pair:03d}-{arm}"

        def play(arm=arm, game_dir=game_dir, index=index, cores=cores):
            results[arm] = run_game(args, game_dir, arm, seed, args.base_port + index,
                                    f":{args.display_base + index}", cores, seat,
                                    args.http_base + 10 * index)
        threads.append(threading.Thread(target=play))
        threads[-1].start()
        time.sleep(0.2)
    for t in threads:
        t.join()
    status = " ".join(f"{a}:{'ok' if results[a]['ok'] else 'FAILED'}" for a in arms)
    print(f"[pair {pair} seed {seed} seat {seat}] {status} load {results[arms[0]]['load_end']:.1f}", flush=True)


def parse_cores(text):
    out = []
    for part in text.split(","):
        lo, _, hi = part.partition("-")
        out.extend(range(int(lo), int(hi or lo) + 1))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--arm", action="append", required=True,
                    help="ARM or ARM=BINARY (binary under ROOT/bin, default ARM); give two")
    ap.add_argument("--arm-env", action="append", default=[], metavar="ARM:KEY=VALUE",
                    help="environment variable for that arm's focal bot only (repeatable)")
    ap.add_argument("--pairs", type=int, required=True)
    ap.add_argument("--first-pair", type=int, default=0)
    ap.add_argument("--concurrent", type=int, default=3, help="pairs played at the same time")
    ap.add_argument("--opponents", type=lambda t: t.split(","), default=["sample"] * 3,
                    help="three or five comma-separated opponents in join order: sample, newton, einstein "
                         "or gravitoast,einstein,anchor for three pinned references (default sample,sample,sample)")
    ap.add_argument("--opponent", default="old", help="binary under ROOT/bin for einstein opponents")
    ap.add_argument("--random-seat", action="store_true",
                    help="draw the focal slot per pair (default: slot 0)")
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--roundtime", type=int, default=60)
    ap.add_argument("--boardtime", type=int, default=7)
    ap.add_argument("--startpause", type=int, default=8)
    ap.add_argument("--rate", default="4")
    ap.add_argument("--cores", type=parse_cores, default=parse_cores("0-17"),
                    help="cores for the Einsteinbots, one block per game, e.g. 0-17")
    ap.add_argument("--focal-cores", type=int, default=3, help="cores of the focal bot per game")
    ap.add_argument("--opponent-cores", type=int, default=0,
                    help="opponent cores per game, shared except for the mixed preset")
    ap.add_argument("--seed-base", type=int, required=True,
                    help="pair p plays seed SEED_BASE + p; use fresh seeds for a confirmatory batch")
    ap.add_argument("--base-port", type=int, default=3700)
    ap.add_argument("--display-base", type=int, default=170)
    ap.add_argument("--http-base", type=int, default=8700, help="newton-bot panels")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    if len(args.arm) != 2:
        sys.exit("give exactly two --arm")
    args.binary = dict(a.split("=", 1) if "=" in a else (a, a) for a in args.arm)
    args.arm = list(args.binary)
    args.env = {a: {} for a in args.arm}
    for spec in args.arm_env:
        a, _, kv = spec.partition(":")
        key, _, value = kv.partition("=")
        if a not in args.env or not key:
            sys.exit(f"bad --arm-env {spec}")
        args.env[a][key] = value
    if args.opponents == MIXED:
        if args.focal_cores <= 0 or len(set(args.cores)) != len(args.cores):
            ap.error("the mixed field needs a positive focal CPU count and distinct cores")
        try:
            mixed_field(range(args.opponent_cores), args.opponent)
        except ValueError as error:
            ap.error(str(error))
    elif len(args.opponents) not in (3, 5) or not set(args.opponents) <= set(NAMES):
        sys.exit(f"--opponents needs three or five from {sorted(NAMES)}")
    elif any(args.opponents.count(kind) > len(names) for kind, names in NAMES.items()):
        sys.exit("--opponents supports up to three opponents of each kind")
    if 2 * args.concurrent * (args.focal_cores + args.opponent_cores) > len(args.cores):
        sys.exit("not enough --cores for --concurrent pairs")
    if args.opponent_cores == 0 and set(args.opponents) - {"sample"}:
        sys.exit("newton and einstein opponents need --opponent-cores")
    args.out = str(Path(args.out).resolve())
    Path(args.out).mkdir(parents=True, exist_ok=True)
    (Path(args.out) / f"run-{int(time.time())}.json").write_text(json.dumps(vars(args), indent=1))

    done = threading.Event()

    def sample_load():
        with open(Path(args.out) / "load.jsonl", "a") as f:
            while not done.is_set():
                f.write(json.dumps({"unix_ms": int(time.time() * 1000), "load1": loadavg()}) + "\n")
                f.flush()
                done.wait(10)
    threading.Thread(target=sample_load, daemon=True).start()

    pairs = queue.Queue()
    for p in range(args.first_pair, args.first_pair + args.pairs):
        pairs.put(p)

    def worker(slot):
        while True:
            try:
                p = pairs.get_nowait()
            except queue.Empty:
                return
            run_pair(args, p, slot)

    workers = [threading.Thread(target=worker, args=(s,)) for s in range(args.concurrent)]
    for w in workers:
        w.start()
        time.sleep(1.0)
    for w in workers:
        w.join()
    done.set()


if __name__ == "__main__":
    main()

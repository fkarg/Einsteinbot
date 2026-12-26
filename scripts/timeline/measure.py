#!/usr/bin/env python3
"""Run a bot with optional Linux CPU pinning and record its user+sys CPU time.

    python3 measure.py --out PATH [--cpus 0,16,1,17] -- CMD [ARGS...]

Writes JSON {"user_s": ..., "sys_s": ..., "total_s": ..., "wall_s": ..., "returncode": ...}
atomically to PATH once the child exits. Forwards SIGTERM and SIGINT to the child so
NeumannWars' tournament runner can stop wrapped bots cleanly.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path


def parse_cpus(raw):
    cpus = set()
    for part in raw.split(","):
        part = part.strip()
        if not part:
            continue
        if "-" in part:
            lo, hi = (int(x) for x in part.split("-", 1))
            cpus.update(range(lo, hi + 1))
        else:
            cpus.add(int(part))
    return cpus


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cpus", default=None, help="Linux CPU list/ranges for sched_setaffinity")
    parser.add_argument("cmd", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    cmd = args.cmd[1:] if args.cmd and args.cmd[0] == "--" else args.cmd
    if not cmd:
        parser.error("missing command after --")

    if args.cpus is not None and hasattr(os, "sched_setaffinity"):
        os.sched_setaffinity(0, parse_cpus(args.cpus))

    started = time.monotonic()
    proc = subprocess.Popen(cmd)

    def forward(signum, _frame):
        if proc.poll() is None:
            try:
                proc.send_signal(signum)
            except ProcessLookupError:
                pass

    signal.signal(signal.SIGTERM, forward)
    signal.signal(signal.SIGINT, forward)

    while True:
        try:
            _pid, status, rusage = os.wait4(proc.pid, 0)
            break
        except InterruptedError:
            continue

    wall_s = time.monotonic() - started
    returncode = os.waitstatus_to_exitcode(status)
    payload = {
        "user_s": round(rusage.ru_utime, 4),
        "sys_s": round(rusage.ru_stime, 4),
        "total_s": round(rusage.ru_utime + rusage.ru_stime, 4),
        "wall_s": round(wall_s, 4),
        "returncode": returncode,
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    tmp = args.out.with_suffix(args.out.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, indent=2) + "\n")
    tmp.replace(args.out)
    sys.exit(returncode if returncode >= 0 else 128 - returncode)


if __name__ == "__main__":
    main()

"""Run paired speed-weight duels on Jolly via the NeumannWars runner."""

import concurrent.futures
import json
import subprocess
import sys
from pathlib import Path


def play(job):
    pair, index, arm, c, seed, seconds, folder, probe = job
    root = Path.cwd()
    paths = root / folder
    out = paths / f"{pair}-{arm}"
    conf = paths / f"{arm}.json"

    def mask(start):
        return ",".join(str(n) for n in range(start, start + c))

    start = index * 2 * c
    rosters = [
        {
            "name": "Einstein",
            "argv": [
                "taskset",
                "-c",
                mask(start),
                str(root / arm)
                if probe
                else str(root / "e/target/release/einsteinbot"),
                "--host",
                "127.0.0.1",
                "--port",
                "{port}",
                "--name",
                "{name}",
                "--no-tui",
                "--targeting-settings",
                str(conf),
                "--db-path",
                "{out}/e.sqlite3",
            ],
        },
        {
            "name": "Gravitoast",
            "argv": [
                "taskset",
                "-c",
                mask(start + c),
                str(root / "gravitoast"),
                "127.0.0.1",
                "--port",
                "{port}",
                "--name",
                "{name}",
                "--threads",
                str(c),
                "--action-byte-rate",
                "16",
            ],
        },
    ]
    roster = paths / f"{pair}-{arm}.json"
    roster.write_text(json.dumps(rosters))
    subprocess.run(
        [
            sys.executable,
            "n/scripts/tournament/run.py",
            str(roster),
            str(out),
            "--seed",
            str(seed + pair),
            "--seconds",
            str(seconds),
        ],
        check=True,
    )
    print(pair, arm, flush=True)


if __name__ == "__main__":
    folder = sys.argv[1]
    seed, count, c, seconds = map(int, sys.argv[2:6])
    if sys.argv[6:] not in ([], ["--probe"]):
        raise SystemExit("Expected optional --probe after the duration")
    probe = bool(sys.argv[6:])
    variant = "probe" if probe else "fast"
    batch = 32 // (4 * c)
    Path(folder).mkdir()
    for arm, params in [
        ("base", {}),
        (
            variant,
            {} if probe else {"flight_cost_scale": 3.0, "velocity_cost_ticks": -1.0},
        ),
    ]:
        (Path(folder) / f"{arm}.json").write_text(json.dumps(params))
    with concurrent.futures.ThreadPoolExecutor(2 * batch) as pool:
        for i in range(0, count, batch):
            jobs = [
                (
                    j,
                    2 * (j - i) + (k + i // batch + j) % 2,
                    a,
                    c,
                    seed,
                    seconds,
                    folder,
                    probe,
                )
                for j in range(i, min(i + batch, count))
                for k, a in enumerate(("base", variant))
            ]
            list(pool.map(play, jobs))

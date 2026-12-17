"""Score handoff policies with past predictions of newly observed trajectories."""

import json
import sys
from collections import deque
from pathlib import Path
from statistics import median

from readiness import prefer_sparse


def selectors(rows):
    votes = deque(maxlen=6)
    sparse = False
    previous_busy = False
    for row in rows:
        for ordinary_error, sparse_error in row["incoming"]:
            votes.append(
                (ordinary_error > sparse_error) - (ordinary_error < sparse_error)
            )
        busy = row["pending"] >= 3 or row["unmatched"] > 0
        # A two-vote margin is required to change maps in either direction.
        if abs(sum(votes)) >= 2:
            sparse = sum(votes) > 0
        yield {
            "ordinary": False,
            "sparse": True,
            "pressure": busy,
            "contacts": row["unmatched"] > 0,
            "sustained": row["unmatched"] > 0 or (busy and previous_busy),
            "recent": prefer_sparse(row),
            "incoming": sparse,
            "pressure_until_evidence": busy if len(votes) < 2 else sparse,
        }
        previous_busy = busy


def report(paths, start):
    games = []
    for path in paths:
        rows = [json.loads(line) for line in path.read_text().splitlines()]
        panel = [
            (r, choices) for r, choices in zip(rows, selectors(rows)) if r["k"] >= start
        ]
        assert panel
        games.append(panel)
    print("games", len(games), "requests", sum(map(len, games)))
    print("arm hits commands switches median gains wins losses")
    for key in games[0][0][1]:
        hits = commands = changes = 0
        gains = []
        for game in games:
            last = None
            delta = 0
            for row, choices in game:
                use = choices[key]
                changes += last is not None and last != use
                last = use
                cmd = row["sparse" if use else "ordinary"]
                hits += cmd["hit"]
                commands += cmd["paid"]
                delta += cmd["hit"] - row["ordinary"]["hit"]
            gains.append(delta)
        print(
            key,
            hits,
            commands,
            changes,
            median(gains),
            sum(gains),
            sum(x > 0 for x in gains),
            sum(x < 0 for x in gains),
        )


if __name__ == "__main__":
    report([Path(p) for p in sys.argv[2:]], int(sys.argv[1]))

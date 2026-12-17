"""Score paired maps on snapshots after the normal handoff."""

import json
import sys
from pathlib import Path
from statistics import median

from pressure import paired


def switch(pending, unmatched):
    """Use a sparse fit if the ordinary fit lags or leaves unexplained contacts.

    >>> [switch(p, c) for p,c in [(2,0),(3,0),(0,1),(3,1),(0,None)]]
    [False, True, True, True, True]
    """
    return pending >= 3 or unmatched != 0


def report(games, lo, hi):
    panels = [[r for r in g["aims"] if lo <= r["n"] < hi] for g in games]
    rows = [r for p in panels for r in p]
    print(lo, hi - 1, len(rows))
    print(
        "available sparse",
        [(n, sum(r["sparse"]["fitted"] == n for r in rows)) for n in (60, 96, 128)],
    )
    for name in ("ordinary", "frozen", "sparse", "contact", "backlog", "either"):
        changes = uses = layouts = hits = shots = better = worse = 0
        delta = []
        for panel in panels:
            choices = []
            diff = 0
            for r in panel:
                u = r["ordinary"]["unmatched"]
                p = r["pending"]
                use = {
                    "ordinary": False,
                    "frozen": True,
                    "sparse": True,
                    "contact": u != 0,
                    "backlog": p >= 3,
                    "either": switch(p, u),
                }[name]
                if choices and choices[-1] != use:
                    changes += 1
                choices.append(use)
                aim = (
                    r["frozen" if name == "frozen" else "sparse"]
                    if use
                    else r["ordinary"]
                )
                hits += aim["hit"]
                shots += aim["fired"]
                d = aim["hit"] - r["ordinary"]["hit"]
                diff += d
                better += d > 0
                worse += d < 0
            delta.append(diff)
            uses += sum(choices)
            layouts += any(choices)
        print(
            name,
            hits,
            shots,
            uses,
            layouts,
            changes,
            "rescued/lost",
            better,
            worse,
            paired(delta),
            delta,
        )


if __name__ == "__main__":
    games = [
        json.loads((Path(sys.argv[1]) / f"{i}.log").read_text().splitlines()[-1])
        for i in range(8)
    ]
    for game in games:
        assert game["paths"] == 192 and game["interval"] == 1
        for r in game["aims"]:
            assert 96 <= r["n"] < 192
            assert r["frozen"]["fitted"] == 60
            assert 60 <= r["sparse"]["fitted"] <= r["n"]
            assert r["ordinary"]["fitted"] <= r["n"]
    for n in (96, 128):
        delays = [f["delay"] for g in games for f in g["fits"] if f["n"] == n]
        print(n, len(delays), median(delays), max(delays))
    for lo, hi in [(96, 128), (128, 192), (96, 192)]:
        report(games, lo, hi)

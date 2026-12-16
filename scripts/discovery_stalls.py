"""Find the first stalled and first infeasible map per capture, bot and epoch.

    python3 scripts/discovery_stalls.py einsteinbot.sqlite3

Reads published decisions only. A constant planet count does not prove that the
map stopped improving. Use the sequence to inspect or replay a candidate case.
"""
import argparse
import itertools
import json
import math
from pathlib import Path
import sqlite3


def screen(rows):
    """Scan (sequence, decision) pairs in order for one bot in one capture."""
    last = object()
    for sequence, decision in rows:
        belief = decision.get("map_belief") or {}
        n = belief.get("paths_fitted")
        planets = belief.get("planets")
        if not n or planets is None:
            continue
        epoch = decision.get("map_epoch")
        if epoch != last:
            last = epoch
            emitted = set()
            count = None
        if count != len(planets):
            count, since = len(planets), n
        lag = decision.get("map_pending_paths")
        unmatched = belief.get("unmatched_contacts")
        stalled = (n >= 96 and n - since >= 32 and lag is not None and lag <= 2
                   and unmatched is not None and unmatched >= 16)
        # Match the rejection boundary in estimator/fit.rs, including equality.
        overlap = max((a["radius"] + b["radius"] - math.hypot(a["x"] - b["x"], a["y"] - b["y"])
                       for a, b in itertools.combinations(planets, 2)), default=None)
        reasons = set()
        if stalled:
            reasons.add("stall")
        if overlap is not None and overlap >= 5:
            reasons.add("overlap")
        if reasons - emitted:
            emitted.update(reasons)
            yield dict(sequence=sequence, epoch=epoch, paths=n, planets=count, pending=lag,
                       unmatched=unmatched, stalled=stalled, max_overlap=overlap)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("databases", nargs="+", type=Path)
    for db in parser.parse_args().databases:
        connection = sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True)
        for capture, bot in connection.execute(
                "SELECT DISTINCT capture_id, bot_name FROM diagnostics WHERE kind='target_decision'"):
            rows = connection.execute(
                "SELECT sequence, data_json FROM diagnostics WHERE capture_id=? AND bot_name=? "
                "AND kind='target_decision' ORDER BY sequence", (capture, bot))
            for case in screen((seq, json.loads(data)) for seq, data in rows):
                print(json.dumps(dict(db=str(db), capture=capture, bot=bot, **case)))
        connection.close()


if __name__ == "__main__":
    main()

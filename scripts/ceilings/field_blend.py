"""One ordinary decision per fresh sparse checkpoint, paired within each layout."""

import json
import statistics as s
import subprocess
import sys
from pathlib import Path

from overlap import sparse_weight


def score(path, minimum, program):
    selected = {}
    for r in map(json.loads, path.read_text().splitlines()):
        n = r["n"]
        if n < minimum or r["fitted"] > r["k"] or n in selected:
            continue
        w = sparse_weight(r["ordinary"]["errors"], r["sparse"]["errors"])
        selected[n] = json.dumps([r["seq"], n, r["k"], w])
    out = subprocess.check_output(
        [program, path.parent / "eval.db"],
        input="\n".join(selected.values()),
        text=True,
    )
    return list(map(json.loads, out.splitlines()))


def report(games):
    print(
        "layouts snapshots paths",
        len(games),
        sum(map(len, games)),
        sum(len(r["shots"]) for g in games for r in g),
    )
    for metric in ("field", "position"):
        values = []
        for game in games:
            layouts = []
            for row in game:
                assert row["shots"]
                rows = [r[metric] for r in row["shots"]]
                hard = int(row["w"] > 0.5)
                layouts.append(
                    [s.median(x) for x in zip(*[r + [r[hard]] for r in rows])]
                )
            if layouts:
                values.append([s.median(x) for x in zip(*layouts)])
        for label, col in zip(
            ("ordinary", "sparse", "equal", "weighted", "squared", "switch"),
            zip(*values),
        ):
            d = [x - g[-1] for x, g in zip(col, values)]
            print(
                metric,
                label,
                *[
                    round(x, 6)
                    for x in [s.median(col), s.median(d), s.mean(d), s.stdev(d)]
                ],
                sum(x < 0 for x in d),
                sum(x > 0 for x in d),
            )


if __name__ == "__main__":
    root = Path(sys.argv[1])
    for arm in ("sparse", "control"):
        for panels in [
            ("native60", "nativefour"),
            ("confirm96",),
            ("cores1",),
            ("cores3",),
            ("cores10",),
        ]:
            group = []
            for panel in panels:
                for path in sorted((root / panel).glob(f"p*-{arm}/gate4.jsonl")):
                    group.append(
                        score(
                            path,
                            96 if arm == "sparse" and len(panels) == 1 else 60,
                            sys.argv[2],
                        )
                    )
            print(arm, panels, flush=True)
            report(group)

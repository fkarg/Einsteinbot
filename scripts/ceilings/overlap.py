"""Re-aimed ordinary and sparse commands in the same scene. See docs/overlap.md."""

import json
import statistics as s
import subprocess
import sys
from collections import defaultdict
from pathlib import Path


def close(a, b):
    return bool(a and b and a[0] == b[0] and abs((b[1] - a[1] + 180) % 360 - 180) <= 1)


def sparse_weight(errors_a, errors_b):
    ea, eb = (
        (s.median(errors_a), s.median(errors_b)) if errors_a and errors_b else (0, 0)
    )
    return ea / (ea + eb) if ea + eb else 0


def proposals(a, b, errors_a, errors_b, prefer_sparse):
    weight = sparse_weight(errors_a, errors_b)
    best = b if weight > 0.5 else a
    result = {
        "ordinary": a,
        "sparse": b,
        "either": b if prefer_sparse else a,
        "error": best,
        "mid": best,
        "weighted": best,
        "union": best or a or b,
        "cheap": min([a, b], key=lambda x: x[0]) if a and b and a[0] != b[0] else best,
    }
    if close(a, b):
        delta = (b[1] - a[1] + 180) % 360 - 180
        for label, w in [("mid", 0.5), ("weighted", weight)]:
            result[label] = [a[0], round((a[1] + delta * w) % 360, 3) % 360]
    return result


def report(label, paths, cutoff, program):
    groups = defaultdict(lambda: [0, 0, 0])
    totals = defaultdict(list)
    for path in paths:
        games = defaultdict(lambda: [0, 0, 0])
        queries = []
        records = []
        for r in map(json.loads, path.read_text().splitlines()):
            if not (cutoff <= r["k"] < 192 and r["fitted"] <= r["k"]):
                continue
            o = r["ordinary"]
            b = r["sparse"]
            a, c = o["cmd"], b["cmd"]
            mode = (
                "none"
                if not (a or c)
                else "sparse"
                if not a
                else "ordinary"
                if not c
                else "near"
                if close(a, c)
                else "other"
            )
            opts = proposals(
                a, c, o["errors"], b["errors"], r["unmatched"] > 0 or r["pending"] >= 3
            )
            groups[mode][0] += 1
            groups[mode][1] += o["hit"]
            groups[mode][2] += b["hit"]
            if mode == "near":
                queries.append(
                    json.dumps([r["seq"], [a, c, opts["mid"], opts["weighted"]]])
                )
            records.append((r, opts, mode))
        hits = dict(
            map(
                json.loads,
                subprocess.check_output(
                    [program, path.parent / "eval.db"],
                    input="\n".join(queries),
                    text=True,
                ).splitlines(),
            )
        )
        for r, opts, mode in records:
            a, b = r["ordinary"], r["sparse"]
            if mode == "near":
                actual = hits[r["seq"]]
                assert actual[:2] == [a["hit"], b["hit"]]
            w = sparse_weight(a["errors"], b["errors"])
            for i, feature in enumerate(("hit", "paid", "cmd")):
                x, y = a[feature], b[feature]
                if feature == "cmd":
                    x, y = (x or [0])[0], (y or [0])[0]
                games["soft"][i] += x + (y - x) * w
            for key, cmd in opts.items():
                if mode == "near" and key in ("mid", "weighted"):
                    y = actual[2 if key == "mid" else 3]
                else:
                    y = a["hit"] if cmd == a["cmd"] else b["hit"]
                games[key][0] += int(y)
                games[key][1] += int(cmd is not None)
                games[key][2] += cmd[0] if cmd else 0
        for key, v in games.items():
            totals[key].append(v)
    print(label, len(paths), dict(groups))
    for k, outcomes in totals.items():
        d = [x[0] - y[0] for x, y in zip(outcomes, totals["error"])]
        print(
            k,
            [round(sum(v), 3) for v in zip(*outcomes)],
            s.median(d),
            round(s.mean(d), 3),
            round(s.stdev(d), 3),
            min(d),
            max(d),
            sum(x > 0 for x in d),
            sum(x < 0 for x in d),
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
            paths = sorted(
                p
                for panel in panels
                for p in (root / panel).glob(f"p*-{arm}/gate4.jsonl")
            )
            report(
                (panels, arm),
                paths,
                96 if arm == "sparse" and len(panels) == 1 else 60,
                sys.argv[2],
            )

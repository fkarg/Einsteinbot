"""Validate referee traces, then vary one command at a time in offline replay."""

import argparse
import json
import sqlite3
import subprocess
from collections import defaultdict
from pathlib import Path


def trace(lines, end):
    frames, launches, kills = [], [], []
    for line in lines:
        if line.startswith("FRAME "):
            _, t, digest = line.split()
            if int(t) >= end:
                break
            assert int(t) == len(frames)
            frames.append(digest)
        elif line.startswith("LAUNCH "):
            _, t, p, v, a = line.split()
            if int(t) < end:
                launches.append((int(t), int(p), float.fromhex(v), float.fromhex(a)))
        elif line.startswith("REFEREE\tkill\t"):
            d = dict(x.split("=", 1) for x in line.split("\t")[2:])
            kills.append(
                tuple(int(d[k]) for k in ("step", "killer", "victim", "points"))
            )
    return frames, launches, kills


def replace_action(actions, i, old_speed, speed, angle):
    """Replace one aim. Preserve the velocity intended for the next aim."""
    _, t, _, p, _, ce = actions[i].split()
    if speed is None:
        return actions[:i] + actions[i + 1 :]
    out = actions[:i] + [
        f"ACTION {t} V {p} {speed} 0",
        f"ACTION {t} A {p} {angle} {ce}",
    ]
    for j in range(i + 1, len(actions)):
        _, next_t, op, q, _, _ = actions[j].split()
        if q == p:
            if op == "A":
                out.append(f"ACTION {next_t} V {p} {old_speed} 0")
            return out + actions[j:]
        out.append(actions[j])
    return out


def choices(game):
    with sqlite3.connect(
        (game / "einstein.sqlite3").resolve().as_uri() + "?mode=ro", uri=True
    ) as db:
        previous = defaultdict(list)
        for kind, payload in db.execute("""SELECT kind,data_json FROM diagnostics
                WHERE kind in ('target_decision','shot_fired') AND capture_id=2 ORDER BY sequence"""):
            d = json.loads(payload)
            if kind == "target_decision":
                if c := d["choice"]:
                    previous[c["velocity"], round(c["angle_degrees"], 3)].append(
                        (c, d["decision"]["top_hits"])
                    )
            else:
                key = d["record"]["velocity"], round(d["angle_degrees"], 3)
                yield key, previous[key]
                previous.clear()


def evaluate(exe, game, validate):
    meta = json.loads((game / "game.json").read_text())
    assert meta["ok"] and meta["rounds"] == 1
    own = meta["seat"]
    args = meta["server_argv"][1:]
    start = int(args[args.index("startpause") + 1]) * 60
    end = start + int(args[args.index("roundtime") + 1]) * 60
    lines = (game / "server.log").read_text().splitlines()
    actions = [l for l in lines if l.startswith("ACTION ") and int(l.split()[1]) < end]

    def run(commands):
        out = subprocess.check_output(
            [exe, *args], input="\n".join(commands) + "\n", text=True
        )
        return trace(out.splitlines(), end)

    frames, launches, kills = trace(lines, end)
    assert len(frames) == end
    assert (frames, launches, kills) == run(actions), game
    print(
        json.dumps(
            {
                "game": game.name,
                "seed": meta["seed"],
                "frames": len(frames),
                "launches": len(launches),
                "kills": len(kills),
            }
        ),
        flush=True,
    )
    if validate:
        return
    decisions = choices(game)
    by_command = defaultdict(list)
    for i, action in enumerate(actions):
        _, t, op, q, a, _ = action.split()
        if int(q) == own and op == "A" and int(t) >= start:
            by_command[float.fromhex(a)].append((int(t), i))

    def paid(ls):
        return [
            (t, v, a)
            for t, p, v, a in ls
            if p == own and t >= start and not (v == 3 and a % 1)
        ]

    for (launch, v, a), (key, hits) in zip(paid(launches), decisions, strict=True):
        t, i = max(pair for pair in by_command[a] if pair[0] <= launch)
        assert key == (v, round(a, 3)), (game, launch, key, v, a)
        variants = {"skip": (None, None, None)}
        if len(hits) == 1:
            c, menu = hits[0]
            same = [h for h in menu if h["victim"] == c["predicted_victim"]]
            faster = [h for h in same if h["flight_ticks"] < c["flight_ticks"]]
            cheaper = [h for h in same if h["velocity"] < v]
            for label, options, key in [
                ("fast", faster, "flight_ticks"),
                ("cheap", cheaper, "velocity"),
            ]:
                if options:
                    alt = min(options, key=lambda h: (h[key], h["score"]))
                    arrival_delta = (
                        alt["wait_ticks"]
                        + alt["flight_ticks"]
                        - c["wait_ticks"]
                        - c["flight_ticks"]
                    )
                    variants[label] = (
                        alt["velocity"],
                        round(alt["angle_degrees"], 3),
                        arrival_delta,
                    )
        for mode, (speed, angle, arrival_delta) in variants.items():
            f, l, k = run(replace_action(actions, i, v, speed, angle))
            assert frames[:t] == f[:t] and frames[t] != f[t], (game, i, t, mode)
            horizon = min(end, t + 120)

            def window(events, t=t, horizon=horizon):
                return [x for x in events if t <= x[0] + start < horizon]

            def score(events):
                return sum(p == own and p != q for _, p, q, _ in events)

            next_aim = next(
                (
                    int(x.split()[1])
                    for x in actions[i + 1 :]
                    if x.split()[2:4] == ["A", str(own)]
                ),
                horizon,
            )
            fired = next(
                (
                    u
                    for u, w, b in paid(l)
                    if t <= u < min(horizon, next_aim) and (w, b) == (speed, angle)
                ),
                None,
            )
            base = window(kills)
            new = window(k)
            print(
                json.dumps(
                    {
                        "game": game.name,
                        "tick": t,
                        "launch": launch,
                        "old": v,
                        "new": speed,
                        "mode": mode,
                        "matches": len(hits),
                        "fired": fired,
                        "predicted_arrival_delta": arrival_delta,
                        "change": score(new) - score(base),
                        "delta_launches": sum(t <= u < horizon for u, _, _ in paid(l))
                        - sum(t <= u < horizon for u, _, _ in paid(launches)),
                        "kill_log_changed": base != new,
                        "full": horizon == t + 120,
                    }
                ),
                flush=True,
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--validate", action="store_true")
    parser.add_argument("exe")
    parser.add_argument("games", nargs="+", type=Path)
    args = parser.parse_args()
    for game in args.games:
        evaluate(args.exe, game, args.validate)


if __name__ == "__main__":
    main()

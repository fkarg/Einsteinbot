#!/usr/bin/env python3
"""Per-game metrics of the focal bot from a pairs.py run, one JSON line per game.

Kills, deaths and points come from the server's REFEREE kill lines (authoritative); shots,
velocities and flight ticks from the focal bot's capture (own `shot_begin` / `shot_fin`, kill
debris excluded), and fire lateness from its `shot_fired` diagnostics (builds with the P6 firing
controller only). Only the played rounds 1..R count; every rate is per minute of playing time
(the configured round length). Shots still in flight at a round end get no `shot_fin`, so long
late flights are missing from `flight_ticks`. A game where a player left during play is skipped.
`kills_per_deliberate_launch` includes all referee-credited kills in its numerator, including
debris kills. It measures scoring yield per deliberate launch.

Each metric is reported for the whole game and per phase: `--phases 0,20,60` splits every round
by seconds since its start into 0-20 and 20-60 (keys `kills_per_min@0-20`, ...), and the rounds
are split into the first and the later ones (`@round1`, `@later`). A row also carries each
round's layout fingerprint (planets and spawns) for the pairing check in analyze.py.

    python3 metrics.py runs/pilot --phases 0,20,60 > pilot.jsonl
"""
import argparse
from decimal import Decimal
import hashlib
import json
import sqlite3
import statistics as st
import sys
from pathlib import Path


def referee(path):
    rows = []
    for line in open(path, errors="replace"):
        if line.startswith("REFEREE\t"):
            parts = line.rstrip("\n").split("\t")
            rows.append((parts[1], dict(p.split("=", 1) for p in parts[2:] if "=" in p)))
    return rows


def is_debris(angle, velocity):
    """The bot's own rule (src/players.rs `is_debris`): a kill launches ten debris shots owned by
    the victim, at the server's debris speed 3 and a random fractional angle."""
    return velocity == 3.0 and angle % 1 != 0


def budget_metrics(db):
    """Shot and poll wire bytes, and predicted-hit attempts deferred by the client."""
    commands = []
    for ts, kind, raw in db.execute(
        "select timestamp_unix_ms, event_type, event_json from events "
        "where direction='outbound' and event_type in "
        "('set_angle', 'set_velocity', 'request_energy')"
    ):
        if kind == "request_energy":
            size = len("u\n")
        else:
            event = json.loads(raw, parse_float=Decimal)["event"]
            key = "angle" if kind == "set_angle" else "velocity"
            prefix = "" if kind == "set_angle" else "v "
            size = len(f"{prefix}{Decimal(event[key]).normalize():f}\n")
        commands.append((ts, kind, size))
    deferrals = [
        ts for ts, raw in db.execute(
            "select timestamp_unix_ms, data_json from diagnostics "
            "where kind='byte_budget_deferred'"
        )
        if json.loads(raw).get("priority") == "Hit"
    ]
    return commands, deferrals


def capture(path):
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    own = {json.loads(e)["event"]["player_id"]
           for (e,) in db.execute("select event_json from events where event_type='own_id'")}
    if len(own) != 1:
        raise ValueError(f"{path}: own ids {own}")
    own = own.pop()
    begins, fins = [], []
    for ts, kind, e in db.execute("select timestamp_unix_ms, event_type, event_json from events "
                                  "where event_type in ('shot_begin', 'shot_fin')"):
        ev = json.loads(e)["event"]
        if ev["player_id"] != own or is_debris(ev["angle"], ev["velocity"]):
            continue
        if kind == "shot_begin":
            begins.append((ts, ev["velocity"]))
        else:
            ticks = len(ev["points"]) - 1
            fins.append((ts - ticks * 1000 / 60, ticks))  # the server records one point a step
    lateness = []
    has_firing = False
    for ts, data in db.execute("select timestamp_unix_ms, data_json from diagnostics "
                               "where kind='shot_fired'"):
        has_firing = True
        rec = json.loads(data).get("record") or {}
        if rec.get("lateness_ticks") is not None and (rec.get("plan") or {}).get("energy_limited"):
            lateness.append((ts, rec["lateness_ticks"]))
    commands, deferrals = budget_metrics(db)
    db.close()
    return own, begins, fins, lateness, has_firing, commands, deferrals


def game_row(game_dir, bounds):
    meta = json.loads((game_dir / "game.json").read_text())
    rows = referee(game_dir / "server.log")
    rounds = meta["rounds"]
    start = {int(f["round"]): int(f["wall_ms"]) for k, f in rows if k == "round_start"}
    end = {int(f["round"]): int(f["wall_ms"]) for k, f in rows if k == "round_end"}
    played = [r for r in range(1, rounds + 1) if r in start and r in end]
    if len(played) != rounds:
        raise ValueError(f"{game_dir}: rounds {sorted(end)}")
    left = [f["name"] for k, f in rows if k == "leave"
            and any(start[r] <= int(f["wall_ms"]) <= end[r] for r in range(1, rounds + 1))]
    if left:  # a player missing from the paired game changes both layout and opposition
        raise ValueError(f"{game_dir}: left during play: {left}")
    focal = [int(f["slot"]) for k, f in rows if k == "name" and f["name"] == "Einstein"][-1]
    own, begins, fins, lateness, has_firing, commands, deferrals = capture(game_dir / "einstein.sqlite3")
    if own != focal:
        raise ValueError(f"{game_dir}: capture own id {own}, server slot {focal}")
    # Exposure is the configured round length (game time: the server plays a fixed number of
    # steps per round); the wall length of each round is kept to show stalls.
    roundtime = float(next(f["roundtime"] for k, f in rows if k == "start"))
    wall = [(end[r] - start[r]) / 1000 for r in played]

    def place(ts):
        """(round, seconds into it) of a capture time, or None outside play."""
        for r in played:
            if start[r] <= ts <= end[r]:
                return r, (ts - start[r]) / 1000
        return None

    kills, deaths = [], []
    for k, f in rows:
        if k != "kill" or int(f["round"]) not in played:
            continue
        at = (int(f["round"]), int(f["step"]) / 60)
        if int(f["killer"]) == focal and int(f["victim"]) != focal:
            kills.append((at, int(f["points"])))
        if int(f["victim"]) == focal:
            deaths.append(at)
    shots = [(place(ts), v) for ts, v in begins]
    flights = [(place(ts), t) for ts, t in fins]
    late = [(place(ts), x) for ts, x in lateness]
    sent = [(place(ts), kind, size) for ts, kind, size in commands]
    deferred = [place(ts) for ts in deferrals]

    windows = {"": (lambda at: True, len(played) * roundtime)}
    for lo, hi in zip(bounds, bounds[1:]):
        windows[f"@{lo:g}-{hi:g}"] = (lambda at, lo=lo, hi=hi: lo <= at[1] < hi,
                                      len(played) * (min(hi, roundtime) - lo))
    windows["@round1"] = (lambda at: at[0] == 1, roundtime)
    windows["@later"] = (lambda at: at[0] > 1, (len(played) - 1) * roundtime)

    out = {"arm": meta["arm"], "rev": meta["rev"], "world": str(meta["seed"]), "rep": 0,
           "game": game_dir.name, "rounds": len(played), "roundtime_s": roundtime,
           "round_wall_s": wall,
           "focal_cpu_s": meta.get("focal_cpu_s"), "load_start": meta["load_start"],
           "load_end": meta["load_end"],
           "layout": {str(r): layout(rows, r) for r in played}}
    for suffix, (inside, seconds) in windows.items():
        if seconds <= 0:  # e.g. no later rounds in a one-round game
            continue
        minutes = seconds / 60
        k = [p for at, p in kills if inside(at)]
        s = [v for at, v in shots if at and inside(at)]
        fl = [t for at, t in flights if at and inside(at)]
        lt = [x for at, x in late if at and inside(at)]
        out[f"kills_per_min{suffix}"] = len(k) / minutes
        out[f"points_per_min{suffix}"] = sum(k) / minutes
        out[f"deaths_per_min{suffix}"] = sum(1 for at in deaths if inside(at)) / minutes
        out[f"shots_per_min{suffix}"] = len(s) / minutes
        out[f"kills_per_deliberate_launch{suffix}"] = len(k) / len(s) if s else None
        out[f"energy_per_shot{suffix}"] = st.fmean(s) if s else None
        out[f"flight_ticks{suffix}"] = st.fmean(fl) if fl else None
        out[f"late_ticks{suffix}"] = st.fmean(lt) if lt else None
        out[f"late_share{suffix}"] = sum(x >= 1 for x in lt) / len(lt) if lt else None
        out[f"energy_limited_shots{suffix}"] = len(lt) if has_firing else None
        tx = [(kind, size) for at, kind, size in sent if at and inside(at)]
        angle_count = sum(kind == "set_angle" for kind, _ in tx)
        out[f"shot_bytes_per_command{suffix}"] = (
            sum(size for kind, size in tx if kind != "request_energy") / angle_count
            if angle_count else None
        )
        out[f"shot_and_poll_bytes_per_min{suffix}"] = sum(size for _, size in tx) / minutes
        out[f"hit_deferrals_per_min{suffix}"] = sum(bool(at and inside(at)) for at in deferred) / minutes
    return out


def layout(rows, r):
    planets = sorted((f["x"], f["y"], f["radius"]) for k, f in rows
                     if k == "planet" and int(f["round"]) == r)
    spawns = {f["slot"]: (f["x"], f["y"]) for k, f in rows if k == "spawn" and int(f["round"]) == r}
    return {"planets": hashlib.sha1(repr(planets).encode()).hexdigest()[:12],
            "spawns": hashlib.sha1(repr(sorted(spawns.items())).encode()).hexdigest()[:12],
            "spawn_slots": spawns}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("runs", nargs="+", help="pairs.py output directories")
    ap.add_argument("--phases", default="0,20,60", help="phase bounds in seconds into a round")
    args = ap.parse_args()
    bounds = [float(x) for x in args.phases.split(",")]
    for run in args.runs:
        for game_dir in sorted(Path(run).glob("p*-*")):
            if not (game_dir / "game.json").exists():  # still running
                continue
            meta = json.loads((game_dir / "game.json").read_text())
            if not meta.get("ok"):
                print(f"skipping {game_dir}: {meta.get('error')}", file=sys.stderr)
                continue
            try:
                print(json.dumps(game_row(game_dir, bounds)))
            except ValueError as error:
                print(f"skipping {error}", file=sys.stderr)


if __name__ == "__main__":
    main()

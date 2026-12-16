"""Audit BEST bounty estimates from complete paired-game referee logs.

Reconstruct the server on perfect kill observations. Compare with recomputing
the leader on each death, both with true points and with self-inferred points.
With --matches the unprefixed results use referee history. The learned_ and
assumed_ results use client events and either a measured length or a 60-second
guess. On those same first maps unknown_ also tests equal votes over possible
refresh phases, breaking ties with the bot's prediction. Divide squared_error_sum
by matched for mean squared error. The vote share is not calibrated.
"""
import argparse
from collections import Counter, defaultdict
import json
import math
import sqlite3
from pathlib import Path

from metrics import referee


def leaders(scores):
    # Each entry is (points, negative deaths), so ties prefer fewer deaths.
    best = max(scores.values())
    if best == (0, 0):
        return set()
    return {player for player, score in scores.items() if score == best}


def client_history(db, capture, start_ms):
    """Infer deaths as PlayerLedger does. Assume a paced 60 Hz local server."""
    finishes = defaultdict(list)
    positions = {}
    last = None
    deaths = []
    for ts, kind, raw in db.execute(
        "SELECT timestamp_unix_ms, event_type, event_json FROM events WHERE capture_id=? "
        "AND event_type IN ('shot_fin','player_position') ORDER BY sequence", (capture,)
    ):
        event = json.loads(raw)["event"]
        player = event["player_id"]
        if kind == "shot_fin":
            finishes[player, event["velocity"], event["angle"]].append(ts)
            last = (player, event["points"][-1]) if event["points"] else None
            continue
        old = positions.get(player)
        if old and last:
            shooter, point = last
            if math.hypot(point["x"] - old["x"], point["y"] - old["y"]) <= 12:
                # The first simulated step ends one tick after round start and has index zero.
                deaths.append((round((ts - start_ms) * .06) - 1, shooter, player))
        positions[player] = event
        last = None
    return positions.keys(), deaths, finishes


def matched_kills(db, capture, start_ms, kills, finishes):
    """Match fired controls to the first finish and a unique same-victim kill within half a tick."""
    pending = {}
    for ts, kind, raw in db.execute(
        "SELECT timestamp_unix_ms, kind, data_json FROM diagnostics WHERE capture_id=? "
        "AND kind IN ('target_decision','shot_fired') ORDER BY sequence", (capture,)
    ):
        data = json.loads(raw)
        if kind == "target_decision":
            choice = data["choice"]
            if choice:
                pending[choice["velocity"], choice["angle_degrees"]] = data
            continue
        key = (data["record"]["velocity"], data["angle_degrees"])
        decision = pending.pop(key, None)
        if not decision:
            continue
        choice, state = decision["choice"], decision["bot_state"]
        if not choice["predicted_hit"] or choice["victim_bounty"] is None:
            continue
        own, victim = state["own_id"], choice["predicted_victim"]
        finish = next((t for t in finishes[(own,) + key] if t >= ts), None)
        if finish is None:
            continue
        matches = [k for k in kills if int(k["killer"]) == own and int(k["victim"]) == victim
                   and abs(int(k["wall_ms"]) - finish) <= 8]
        if len(matches) == 1:
            step = round((state["clock_ms"] - start_ms) * 60 / 1000)
            # Round the bot's 60 ms launch allowance to four referee ticks.
            # The launch position is the first sample, before any flight step.
            duration = choice["wait_ticks"] + (choice["flight_ticks"] - 1) + 4
            yield step, duration, victim, choice["victim_bounty"], int(matches[0]["bounty"])


class BestScore:
    """The referee awards points immediately and refreshes BEST every 64 remaining ticks."""

    def __init__(self, players, ticks):
        self.scores = dict.fromkeys(players, (0, 0))
        self.bonus = set()
        self.refresh = ticks % 64 or 64

    def death(self, step, killer, victim):
        while self.refresh <= step:
            self.bonus = leaders(self.scores)
            self.refresh += 64
        extra = victim in self.bonus
        if killer != victim:
            points, neg_deaths = self.scores[killer]
            self.scores[killer] = (points + 1 + extra, neg_deaths)
        self.bonus.discard(victim)
        points, neg_deaths = self.scores[victim]
        self.scores[victim] = (points, neg_deaths - 1)
        return extra


def forecasts(players, ticks, deaths, matches):
    """Use only the score before each decision. Keep that score fixed until impact."""
    # Round durations are whole seconds. At 60 ticks/s, the 64-tick refresh
    # cycle can therefore start at any multiple of gcd(60, 64) = 4. Each
    # phase needs its own ledger because bonuses change later standings.
    phases = range(4, 65, 4) if ticks is None else [ticks]
    models = [BestScore(players, phase) for phase in phases]
    pending = sorted(matches, reverse=True)
    counts = Counter()
    for step, killer, victim in deaths:
        while pending and pending[-1][0] <= step:
            at, duration, target, recorded, award = pending.pop()
            if at < 0:
                continue
            frozen = leading = forecast = 0
            for model in models:
                current = leaders(model.scores)
                leading += target in current
                frozen += target in (current if model.refresh <= at else model.bonus)
                forecast += target in (current if model.refresh <= at + duration else model.bonus)

            def wrong(votes):
                margin = 2 * votes - len(models)
                return int((recorded if margin == 0 else margin > 0) != award)

            counts.update(matched=1, recorded_errors=int(recorded != award),
                          frozen_errors=wrong(frozen), leader_errors=wrong(leading),
                          forecast_errors=wrong(forecast),
                          squared_error_sum=(forecast / len(models) - award) ** 2)
        for model in models:
            model.death(step, killer, victim)
    return counts


def audit_round(players, ticks, kills):
    actual = dict.fromkeys(players, (0, 0))
    inferred = actual.copy()
    model = BestScore(players, ticks)
    counts = Counter()
    for event in kills:
        step, killer, victim, bounty = (
            int(event[k]) for k in ("step", "killer", "victim", "bounty")
        )
        periodic = model.death(step, killer, victim)
        if killer != victim:
            guess = victim in leaders(inferred)
            current = victim in leaders(actual)
            counts.update(kills=1, awards=bounty, false_positive=int(guess and not bounty),
                          false_negative=int(bounty and not guess),
                          wrong_with_true_scores=int(current != bounty),
                          wrong_periodic=int(periodic != bounty))
            for scores, extra in ((actual, bounty), (inferred, guess)):
                points, deaths = scores[killer]
                scores[killer] = (points + 1 + extra, deaths)
        for scores in (actual, inferred):
            points, deaths = scores[victim]
            scores[victim] = (points, deaths - 1)
    return counts


def audit_game(path, db=None):
    rows = referee(path)
    config = next(f for k, f in rows if k == "start")
    if config["extrapoints"] != "3":
        raise ValueError(f"{path} requires BEST scoring")
    totals = Counter()
    for kind, end in rows:
        if kind != "round_end":
            continue
        events = [(k, f) for k, f in rows if f.get("round") == end["round"]]
        players = [int(f["slot"]) for k, f in events if k == "spawn"]
        kills = [f for k, f in events if k == "kill"]
        start = next(int(f["wall_ms"]) for k, f in events if k == "round_start")
        ticks = int(config["roundtime"]) * 60
        totals.update(audit_round(players, ticks, kills))
        if db is not None:
            captures = db.execute("SELECT id FROM captures WHERE abs(started_at_unix_ms - ?) < 1000",
                                  (start,)).fetchall()
            if len(captures) != 1:
                raise ValueError(f"expected a single focal capture for round starting at {start}")
            capture = captures[0][0]
            raw = db.execute("SELECT data_json FROM diagnostics WHERE capture_id=? "
                             "AND kind='target_decision' ORDER BY sequence LIMIT 1", (capture,)).fetchone()
            clock = json.loads(raw[0])["bot_state"]["round_clock"]
            origin = clock["map_started_ms"]
            roster, deaths, finishes = client_history(db, capture, origin)
            matches = list(matched_kills(db, capture, origin, kills, finishes))
            truth = [(int(k["step"]), int(k["killer"]), int(k["victim"])) for k in kills]
            totals.update(forecasts(players, ticks, truth, matches))
            if [(p, v) for _, p, v in truth] != [(p, v) for _, p, v in deaths]:
                totals["death_sequence_mismatches"] += 1
            mode = "learned" if clock["play_ms"] else "assumed"
            duration = round(clock["play_ms"] / 1000) if clock["play_ms"] else 60
            wire = forecasts(roster, duration * 60, deaths, matches)
            totals.update({f"{mode}_{key}": value for key, value in wire.items()})
            if mode == "assumed":
                vote = forecasts(roster, None, deaths, matches)
                totals.update({f"unknown_{key}": value for key, value in vote.items()})
        totals["rounds"] += 1
    return totals


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path, help="server.log files from complete games")
    parser.add_argument("--matches", action="store_true",
                        help="compare recorded choices with referee and client forecasts "
                             "(60 Hz, first round assumed 60 s)")
    args = parser.parse_args()
    total = Counter()
    for log in args.logs:
        if args.matches:
            db = sqlite3.connect(log.with_name("einstein.sqlite3").resolve().as_uri() + "?mode=ro", uri=True)
            total.update(audit_game(log, db))
            db.close()
        else:
            total.update(audit_game(log))
    print(json.dumps(total, sort_keys=True))

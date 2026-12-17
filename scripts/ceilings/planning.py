"""Estimate the value of carrying energy to uncertain future opportunities."""

import argparse
import json
from bisect import bisect_left
from collections import Counter
from pathlib import Path
from statistics import mean, median, stdev


def future_values(transitions, horizon):
    """Expected intercepts from each post-shot energy, stopping at death.

    Draw the next opportunity and energy gain jointly from training histories.
    None represents death or round end. Entries are integer energy buckets.
    """
    values = [[0.0] * 201]
    for _ in range(horizon):
        old = values[-1]
        new = [0.0] * 201
        for transition in transitions:
            if transition is None:
                continue
            gain, menu = transition
            for energy in range(201):
                e = min(energy + gain, 200)
                best = old[e]
                for cost, p in menu:
                    if cost <= e:
                        best = max(best, p + old[e - cost])
                new[energy] += best
        values.append([v / len(transitions) for v in new])
    return values


def choose(options, energy, continuation):
    """Choose from visible controls. None for continuation uses hit rate per energy."""
    best = None
    score = 0 if continuation is None else continuation[energy]
    for shot, probability in options:
        cost = shot["v"]
        if cost > energy:
            continue
        value = (
            probability / cost
            if continuation is None
            else probability + continuation[energy - cost]
        )
        if value > score or (
            value == score
            and best
            and (cost, shot["ticks"]) < (best["v"], best["ticks"])
        ):
            score, best = value, shot
    return best


def replay(game, rows, continuation, lag=3, bonus=True, grace=0, mode="full"):
    """Spend on every selected launch. Use truth only to count distinct intercepts."""
    lives = {int(k): v for k, v in game["lives"].items()}
    own = lives[game["own"]]
    won = set(map(tuple, game.get("wins", [])))
    paid = 0
    last_life = None
    pending = {}
    credits = set()
    ready = launches = 0
    for step, options in rows:
        t = step + lag
        life = bisect_left(own, step)
        if step < ready or t >= 2400 or bisect_left(own, t) != life:
            continue
        if life != last_life:
            paid = 0
            last_life = life
        since = own[life - 1] + 1 if life else 0
        energy = 20 + (step - since) / 15 - paid
        if bonus:
            energy += sum(
                amount for _, tick, amount in game["rewards"] if since <= tick < step
            )
        available = []
        for hit, p in options:
            victim = hit["victim"]
            key = victim, bisect_left(lives[victim], step)
            if pending.get(key, -1) < step and t + hit["ticks"] <= 2400:
                available.append((hit, p))
        budget = min(int(energy + 1e-8), 200)
        choice = choose(available, budget, continuation)
        if (mode == "gate" and choice) or (mode == "force" and not choice):
            choice = choose(available, budget, [0] * 201)
        if not choice:
            continue
        launches += 1
        ready = t + 1
        paid += choice["v"]
        victim = choice["victim"]
        pending[victim, bisect_left(lives[victim], step)] = t + choice["ticks"] - 1
        player = choice["actual_victim"]
        if player is None or player == game["own"]:
            continue
        index = bisect_left(lives[player], step)
        end = lives[player][index] if index < len(lives[player]) else 2399
        if (player, index) in won:
            end = min(end + grace, 2399)
        if t + choice["actual_ticks"] - 1 <= end:
            credits.add((player, index))
    return len(credits), launches


def features(paths, ticks):
    return bisect_left([59, 127], paths), bisect_left([20, 40, 60, 90, 120], ticks)


def labels(training, races):
    """Only recorded launches with observed outcomes, no oracle labels."""
    paths = {
        (game["seed"], r["seq"]): r["paths"] for game, rows in training for r in rows
    }
    for shot in races:
        n = paths.get((shot["seed"], shot["decision_sequence"]))
        if n is None or shot["target"] is None or shot["predicted_flight"] is None:
            continue
        key = features(n, shot["predicted_flight"] - 1)
        yield key, shot["actual"] not in (None, shot["own"])


def estimate(training, races):
    totals, hits = Counter(), Counter()
    for key, success in labels(training, races):
        totals[key] += 1
        hits[key] += success
    print("training launches", sum(totals.values()))
    return {key: (hits[key] + 1) / (count + 2) for key, count in totals.items()}


def opportunities(game, rows, probabilities):
    slots = []
    for row in rows:
        result = row["arms"]["fit"]
        menu = result["menu"]
        if result["choice"]:
            menu = [result["choice"], *menu]
        options = [
            (shot, probabilities[features(row["paths"], shot["ticks"])])
            for shot in menu
            if shot["victim"] is not None
        ]
        if options:
            slots.append((round((row["clock"] - game["start"]) * 0.06), options))
    return slots


def transitions(training, probabilities):
    samples = []
    for game, rows in training:
        own = game["lives"][str(game["own"])]
        slots = opportunities(game, rows, probabilities)
        for index, (u, menu) in enumerate(slots[1:]):
            t = slots[index][0]
            if bisect_left(own, t) != bisect_left(own, u):
                samples.append(None)
            else:
                samples.append(
                    (round((u - t) / 15), {(hit["v"], p) for hit, p in menu})
                )
        if slots:
            samples.append(None)
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("menus", type=Path)
    parser.add_argument("ledger", type=Path)
    parser.add_argument("races", type=Path)
    args = parser.parse_args()
    games = json.loads(args.ledger.read_text())
    panel = [
        (
            game,
            [
                json.loads(line)
                for line in (args.menus / f"{i}.jsonl").read_text().splitlines()
            ],
        )
        for i, game in enumerate(games)
    ]
    assert [g["seed"] for g, _ in panel] == [
        *range(517101, 517119),
        *range(518201, 518209),
    ]
    races = json.loads(args.races.read_text())
    evaluate(panel[:18], panel[18:], races)
    evaluate(panel[18:], panel[:18], races)


def evaluate(train, test, races):
    probabilities = estimate(train, races)
    validation = [(probabilities[key], outcome) for key, outcome in labels(test, races)]
    print(
        "launches, predicted, observed, Brier",
        len(validation),
        mean(p for p, _ in validation),
        mean(y for _, y in validation),
        mean((p - y) ** 2 for p, y in validation),
    )
    samples = transitions(train, probabilities)
    print("transitions", len(samples), "terminal", samples.count(None))
    values = future_values(samples, 16)
    for h in (1, 8, 16):
        print(
            h,
            "extra value of 5 at 0,5,10,15,20",
            [round(values[h][e + 5] - values[h][e], 3) for e in range(0, 21, 5)],
        )
    cases = [(game, opportunities(game, rows, probabilities)) for game, rows in test]
    print("test opportunities", sum(len(rows) for _, rows in cases))
    for lag, bonus, grace in [
        (3, True, 0),
        (0, True, 0),
        (6, True, 0),
        (3, False, 0),
        (3, True, 12),
        (3, True, 30),
    ]:
        print("lag, bonus, grace", lag, bonus, grace)
        for h in (0, 1, 2, 4, 8, 16, "efficiency", "gate", "force"):
            mode = h if h in ("gate", "force") else "full"
            continuation = (
                values[h]
                if isinstance(h, int)
                else (None if h == "efficiency" else values[8])
            )
            scores, launches = zip(
                *(
                    replay(g, rows, continuation, lag, bonus, grace, mode)
                    for g, rows in cases
                )
            )
            if h == 0:
                reference = scores
            changes = [x - y for x, y in zip(scores, reference)]
            print(
                h,
                "intercepts",
                scores,
                "launches",
                sum(launches),
                "median,mean,sd",
                median(changes),
                mean(changes),
                round(stdev(changes), 2),
            )


if __name__ == "__main__":
    main()

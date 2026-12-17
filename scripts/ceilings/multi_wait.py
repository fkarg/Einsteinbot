"""Exploratory energy test after previous-map disagreement, frozen Jolly layouts."""

from bisect import bisect_left


def skip(choice, available, policy):
    if policy == "base":
        return False
    speed, _, p = choice
    if p[0] is None:
        return False
    if policy == "none_agree":
        return p[0] not in p[1:]
    if p[1] == p[0]:
        return False
    return policy == "disagree" or available - speed < 10


def score(game, menu, policy, delay, bonus=False):
    """Charge each command before learning whether it hits on the recorded map."""
    lives = game["lives"]
    own = lives[str(game["own"])]
    covered = set()
    shots = total = 0
    spent = {}
    last = -1
    for step, choice, actual, extra in menu:
        t = step + delay + extra
        life = bisect_left(own, step)
        if t <= last or t >= 2400 or bisect_left(own, t) != life:
            continue
        since = own[life - 1] + 1 if life else 0
        if life not in spent:
            spent[life] = sum(
                v
                for _, ms, v, _ in game["launches"]
                if since <= round(ms * 0.06) < menu[0][0]
            )
        available = 20 + (t - since) / 15 - spent[life]
        if bonus:
            available += sum(v for _, k, v in game["rewards"] if since <= k < t)
        speed = choice[0]
        if available + 1e-8 < speed or skip(choice, available, policy):
            continue
        last = t
        spent[life] += speed
        shots += 1
        total += speed
        victim, ticks = actual
        if victim is not None:
            deaths = lives[str(victim)]
            i = bisect_left(deaths, step)
            if t + ticks - 1 <= (deaths[i] if i < len(deaths) else 2399):
                covered.add((victim, i))
    return shots, total, len(covered)

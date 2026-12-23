# Experiments waiting for jolly

Matches here need more computing time than a laptop should give. Each entry says what we expect, why, and what to do with either result. Move finished ones to the [experiment guide](experiment-guide.md).

## Shorter flights in fast games

In a lobby of four Einsteinbots everyone dies about 50 times a minute. A long shot then mostly arrives after its target died, or loses its slot when its shooter dies twice. The branch `flight-survival` refuses a shot when the chance that it outlasts neither is below 18.5 %, from each player's recent death rate. In a lobby of equals that is a flight of 1.25 average lifetimes: 90 ticks at 50 deaths a minute, and no limit below about 25.

### Measured so far (M4 laptop, 2026-12-23, 60 s matches)

| Rule against the bot without it | Matches | Kills/min per bot | Hit share | Lost shots |
| --- | ---: | ---: | ---: | ---: |
| Fixed cutoff at 90 ticks, 4 Einsteinbots | 24 | **+5.5 ± 2.7** | +13 pts | −12 pts |
| Scaled by the lobby's pace, 4 Einsteinbots | 24 | +2.0 ± 2.6 | +5 pts | −5 pts |
| Scaled by the lobby's pace, 1 v 1 with 2 Gravitoasts | 24 | +2.9 ± 3.2 | +5 pts | −2 pts |
| Flight time costs twice as much in the ranking | 9 | −0.4 ± 3.7 | +3 pts | −2 pts |

- The scaled rule matched the cutoff in the last third (+7.1 both) and trailed it before, because it warmed up slowly. The branch fixes that and tracks players separately. **That version has only played two test matches.**
- Of 5,372 shots without the rule, those the bot was at least 97 % sure of killed 89 % of the time under 50 ticks of flight, 57 % at 50–75, 29 % at 75–90, 20 % at 90–110 and 8 % beyond.
- The laptop was throttling. Both sides shared every match, so this should not favour either.

### The runs

One release build of `flight-survival` plays every arm; the arms are settings. Put it, NeumannWars' `tournament` and Gravitoast on jolly, then:

```sh
python3 scripts/flight-survival/rosters.py BOT GRAVITOAST runs/flight
python3 ../NeumannWars/scripts/tournament/run.py runs/flight/roster-1-scaled.json runs/flight/1 \
    --seed 80000 --rounds 80 --seconds 60 --cpu-lanes '0,1,2,3,4;5,6,7,8,9;10,11,12,13,14'
python3 scripts/flight-survival/score.py runs/flight/1
```

Three lanes give each bot one physical core, about what it had on the laptop. A 60 s match takes about 65 s, so 80 matches take half an hour and resolve about ±1.4 kills/min. Line-up 5 has six players: use two lanes of seven CPUs. Judge a run once, when it is complete.

| # | Question | Line-up, seeds, matches | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 1 | Does the scaled rule beat no rule? | `1-scaled`, 80000, 80 | 30 min | +4 to +6 | Go to 3 | Interval includes 0: run 2, then decide between the cutoff and nothing |
| 2 | Does it match the fixed cutoff in fast games? | `2-cutoff`, 80100, 80 | 30 min | −1 to +1 | Keep the scaled rule | Clearly worse, and in the first third: start from an assumed pace instead of zero |
| 3 | Is it harmless against other bots? | `3-gravitoast`, 80200, 80 | 30 min | +1 to +4 | **Merge** (kills up or level, and most other numbers better) | Clearly negative: do not merge; find which targets it stops shooting at |
| 4 | Is 18.5 % the right threshold? | `4-tight` 80300 and `4-loose` 80400, 80 each | 1 h | tight 0 to +2, loose −2 to 0 | One is clearly better: take it, then try one step further | Keep 18.5 % |
| 5 | Is tracking each player worth it? | `5-uneven`, 80500, 80 | 45 min | level | Level or better with the lobby average (Var): use it and delete the per-player part | Lobby average clearly worse: keep per player |
| 6 | Does it hold in full rounds? | `1-scaled`, 80600, 24 with `--seconds 300` | 45 min | +5 to +7, since the warm-up matters less | Quote this number in the README | Less than run 1: look at the thirds for the reason |

Runs 1 and 3 decide the merge, one hour together. The rest only tunes.

### Not worth a run

- **Refusing shots with a low hit chance.** Fewer than one shot in twenty had an estimated chance below 60 %, and a hard gate on it already failed (see the experiment guide).
- **Counting the wait before launch in the survival chance.** `ring_s5` did that and lost 4.8 kills/min.
- **Preferring targets that just respawned.** Players do rarely die in their first half second, but our shots at them kill no more often than at older targets of the same flight time (10,676 shots).
- **Making long flights cost more in the ranking.** It changes which shot is fired, not whether one is; that did nothing.

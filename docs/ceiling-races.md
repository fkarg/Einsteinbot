# Could launching the same shot earlier win the race?

> This study predates the sparse opening. The [fixed-evidence comparison](evidence-review.md) tests how much the bot could recover while staying blind.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Only five observed losses in four of 26 games look reversible by eliminating
the entire wait from aim request to launch while respecting the recorded energy
supply.** That gives a median of zero opportunities per game. This estimate
covers completed shots with a known target. It cannot measure the value of
choosing a different shot, starting to aim earlier, or firing more often.

## Where the losses came from

**Observed.** The 26 historical 40-second games include 1,293 deliberate
Einstein launches. Of the 1,020 with a recorded final path, 607 killed another
player, two killed Einstein, and 411 hit no player. We matched the killing
projectile for all 2,052 referee deaths across all players, including debris.

**Reconstructed.** In 83 cases a finished path crossed the intended victim's
old position after that victim died. One shot killed someone else anyway and
one lost to Einstein's own projectile. The remaining 81 shots lost to a third
party. They involve 80 distinct deaths in 25 games, a median of three deaths
per game. Two shots targeting the same life can only win once.

- In 62 of 81 losses the winner launched **after** Einstein. In another 16
  the winning launch preceded Einstein's launch but its receipt did not
  precede the decision snapshot clock. Only three clearly predated that clock.
  All 81 decisions assigned zero doom to the victim. A perfect detector of
  already visible threats would address only a small share of these losses.
- Median flight to the vacated position took 75 ticks, compared with 42 ticks
  to a credited non-self kill. Median launch speeds were 10 and 12 respectively.
  The median losing margin was 433 ms. Target distance, available energy and
  map geometry may explain the difference. This comparison does not establish
  that higher speed would pay for itself.

## Same-shot timing sensitivity

**Assumption.** Shift just this path earlier, keep other players and projectiles
on their recorded schedules until the first changed event, and count the death
if the shift strictly exceeds the losing margin. Each row is a separate
scenario. Counts overlap. The range varies the required margin by two ticks
in each direction to probe timestamp and chord errors. It is not a confidence
interval.

| Time removed | Distinct deaths | ±2 tick range | Games affected | Median per game |
|---|---:|---:|---:|---:|
| Command sent to launch receipt | 2 | 0–5 | 2 | 0 |
| Targeting search duration | 6 | 5–9 | 5 | 0 |
| Entire aim request to launch receipt | 13 | 13–20 | 10 | 0 |
| Same interval, constrained by energy and event order | 5 | 5–10 | 4 | 0 |

For the last row, limit the advance to the time since the last paid launch,
own death, kill reward or round start, and to post-launch energy divided by
the recharge rate of four per second. This preserves the order of those events
and may be conservative if an intervening reward was unnecessary. Receipt lag
can overstate the available energy. The five shots cost 19–21 each. Their
(seed, launch sequence) pairs were (517108, 1366), (517109, 231),
(517113, 1214), (517113, 1424) and (517116, 1790).

These are opportunities, not a projected change in kills/min. A faster
decision may lack observations the original shot required. A changed launch
can hit someone else first or alter later energy, spawns and target choices.

## Missing paths matter

**Observed.** Another 273 launches have no finished path. For 221, the same
player launched at least 16 more shots, including debris, before round end.
NewtonWars reuses the projectile slot on the 16th subsequent launch. Respawn
alone leaves missiles live but generates ten debris launches. The remaining
52 paths are censored at round end. See `../NewtonWars/simulation.c` functions
`initPlayer`, `spawnDebris` and `stepSimulation`, and `src/in_flight.rs`.

**Inferred.** Among the 216 overwritten shots with a predicted victim, 122
had a predicted flight longer than the time to slot reuse. In 45 of the 52
round-end cases, predicted flight exceeded remaining time. These comparisons
use receipt timestamps and predicted flight, with uncertain geometry.
They do not prove that the projectile would have reached the victim.
The timing table excludes all 273. A broader test of projectile lifetime
would need to replay those trajectories against the true map and track
the earliest of target death, slot reuse, collision and round end.

## Reproduction

Run from the repository root with the archived Jolly game directories.
Each contains `server.log` and `einstein.sqlite3` with the played round in
capture 2. Seeds span 517101–517118 and 518201–518208. The script assumes
one round, 60 Hz, radius four, ten debris particles and 16 slots.

```bash
set -- /tmp/ein-adapt.ThXR6Y/fresh/p*-single /tmp/ein-count.WAB3BI/pilot/runs/p*-control
python3 scripts/ceilings/energy.py "$@" > energy.json
python3 scripts/ceilings/races.py --energy energy.json "$@" > races.json
python3 -m unittest discover -s scripts/ceilings -p test_races.py
```

The timing table goes to stderr. JSON rows use seed and deliberate
`shot_begin` sequence as the key. We match launches to finishes by owner,
angle and velocity, rejecting ambiguous identities. We identify the killing
finish immediately before ten debris launches and a respawn, then verify
killer and victim in referee order. Decisions use the latest preceding
matching angle and velocity. Eight shots lack a predicted victim and two
have a different target position at launch. They remain in the totals but
cannot supply a race.

For each eligible path, find the first segment intersecting the target's
radius-four disk at decision time. Backdate the finish receipt by the
remaining segment count at 60 Hz, then subtract the referee death timestamp
to get `gap_ms`. This approximates the server's substeps by straight chords.
As a positive control, all 602 shots killing the predicted victim in the
same life intersected it on the final tick. No inferred crossing of a
still-living target contradicted the logs. The positive control checks
detection at impact, not the accuracy of hypothetical earlier impacts.

# Does paying more for faster duel shots help?

**Keep the current weights.** On 12 new duel layouts the default bot
outkilled Gravitoast by a median 1.5 kills/min at both CPU budgets.
Giving earlier arrivals more weight produced no median lift at either
budget. The alternative barely changed the speed of selected shots.
More expensive shots that actually arrive sooner are scarce in the
recorded menus.

## Live comparisons

We ran 48 blind 40-second matches on Jolly. Each of 12 seeds (734601–12)
had two arms at two CPU allocations. We checked equal seats, initial
positions, planet layouts and duration across each set of four. The
[NeumannWars runner](tournament.md) used the normal 60 Hz simulation,
two energy per second and per-connection input limits. Its scorer reconciled
every kill ledger against the final scores. Kills exclude suicide.
Mean rates below are totals divided by eight playing minutes per row.

| Logical CPUs per bot | Einsteinbot weights | Einstein kills/min | Gravitoast kills/min | Einstein points/min | Gravitoast points/min |
| ---: | --- | ---: | ---: | ---: | ---: |
| 2 | Default | 7.75 | 3.75 | 9.63 | 6.38 |
| 2 | Earlier arrival | 5.75 | 2.38 | 7.25 | 4.25 |
| 4 | Default | 6.25 | 2.63 | 7.38 | 4.63 |
| 4 | Earlier arrival | 4.88 | 1.75 | 5.63 | 3.00 |

| Earlier arrival minus default, Einstein kills/min | Median [95% interval] | Mean ± sample SD | Better / tied / worse | Range |
| --- | ---: | ---: | ---: | ---: |
| 2 CPUs | 0 [−5.25, +.75] | −2.00 ± 4.93 | 3 / 4 / 5 | −12 to +6 |
| 4 CPUs | 0 [−3.75, 0] | −1.38 ± 3.35 | 2 / 5 / 5 | −7.5 to +4.5 |
| Average both budgets per seed | −1.13 [−3.38, +.38] | −1.69 ± 3.91 | 3 / 2 / 7 | −9.75 to +5.25 |

We resampled the 12 paired layouts 10,000 times with Python
`Random(42).choices`, using the outer 2.5% quantiles of the medians.
There is one game per arm per layout and budget. A changed hit can reset
a player's energy and create new opportunities for both bots. The two
budgets also ran at different concurrency. These rows cannot isolate
CPU scaling or rule out a small benefit from faster aiming.

## What changed on the wire?

The alternative sets `flight_cost_scale=3` and `velocity_cost_ticks=-1`.
The heuristic triples the cost of **wait plus flight** and subtracts a
tick per unit of speed. The learned reranker sees the time multiplier
but omits the explicit velocity term. We checked all 1,659 logged
candidate scores against each arm's heuristic formula. The sparse map
was active on 2,215 of 3,048 recorded decisions.

| CPUs and arm | Paid shots | Mean speed | Gravitoast mean speed | Predicted flight / wait ticks | Request to launch ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2 default | 170 | 10.18 | 15.32 | 91.0 / 13.1 | 266 |
| 2 earlier | 160 | 9.51 | 14.29 | 93.6 / 17.0 | 319 |
| 4 default | 169 | 9.38 | 14.34 | 94.2 / 16.9 | 324 |
| 4 earlier | 155 | 9.45 | 14.26 | 94.4 / 16.3 | 318 |

Speeds use recorded launches after removing the ten debris shots before
each respawn. Flight and wait are means for choices marked as predicted
hits with a firing record. Launch timing uses 653 of 654 recorded shots
with a measured delay.

Rescoring the surviving recorded menus using just the heuristic would
change 23 of 606 predicted-hit decisions. For 165 of the 606, a higher
speed could shorten flight. Only **14** offered earlier arrival after
recharge, and 13 of these required no wait. These are truncated menus
and omit possible shots the search never found. The treatment did not
reliably increase launch speed, so this cannot reject every speed policy.

## Would a speed floor on openers help?

Gravitoast's [direct-root planner](https://github.com/Xyz00777/Gravitoast/blob/7aecdfee2b3bf6685191ab0933b5a42181f46247/src/strategy/direct_root.rs#L197-L233)
can exclude openers below speed 15 when a faster plan exists under
competitive pressure. That branch inspired the floor below. We did
not identify which planner produced each Gravitoast launch.

We counted the first command of a match and the first command after
either player's recorded position changed as openers. We retained the
original whenever there was no qualifying recorded alternative. We
excluded doomed candidates, required zero wait and checked speed against
the decision's energy outlook, falling back to search energy when no
outlook was recorded. We scored each command against the referee wells
with both players frozen at the original positions.

* **Initial shot.** All 48 game openers already used speed 18–20.
  None hit on the disclosed geometry. These repeat only 12 layouts.
* **At least 15.** Of 263 openers, 165 were below 15. Only 47 had
  enough energy for 15. Just two offered a recorded affordable hit at
  15 or more. Both came from the same layout (734608), once per CPU
  budget. Switching from 11 to 16 preserved both hits and saved ten
  ticks each.
* **Highest affordable speed.** Preferring a faster recorded hit whenever
  possible changed 22 openers. Those choices went from 12 to 12 geometric
  hits and cost an extra 41 energy. Within the default arm alone, 15
  changed and hits went from eight to nine. Among 391 follow-ups just
  three changed, losing one hit.

**Inference.** The most promising speed question here concerns the cost
of the very first blind observation. A cheaper probe could leave enough
energy to exploit incoming evidence earlier. Its path may also take
longer to finish, delaying that evidence. The frozen replay cannot
measure this tradeoff or predict kills after a changed launch.

## Builds and reproduction

On 17 December 2026, `git ls-remote` returned [7aecdfee](https://github.com/Xyz00777/Gravitoast/tree/7aecdfee2b3bf6685191ab0933b5a42181f46247)
for Gravitoast HEAD. The native binary matched the
[previously recorded SHA-256](ceiling-gravitoast.md#reference-check-and-reproduction).
The build identity relies on that earlier manifest. We set threads equal
to the affinity size and used the same 16 B/s action budget. All 1,488
telemetry samples showed that refill and at least 377.9 bytes remaining.
Einsteinbot `1e9e768` and NeumannWars `ff46532` were fresh locked release
builds. All 32 logical CPUs were allocated to bots with contiguous masks,
two siblings per physical core. Servers shared the host. The runner
alternated arm order across pairs and batches. Eight games ran together
at two CPUs and four at four CPUs.

[Raw rows](../scripts/ceilings/duel.csv) call these campaigns `pilot` and
`wide`. Run the following in a directory with `e/` and `n/` holding
those release builds and `./gravitoast` the reference. Copy the
[launcher](../scripts/ceilings/duel.py), [scorer](../scripts/ceilings/duel_score.py)
and [exporter](../scripts/ceilings/duel_export.py) there. Use a fresh
directory for each campaign. Jolly's study was in `/tmp/ein-duel.Rjgbzuo`.

```sh
python3 duel.py pilot 734601 12 2 40
python3 duel.py wide 734601 12 4 40
python3 duel_score.py pilot wide > duel.csv
python3 duel_export.py pilot wide > offers.jsonl
```

Build [duel_floor.rs](../scripts/ceilings/duel_floor.rs) as a temporary
`src/bin/duel_floor.rs` in a separate Einsteinbot copy and run
`cargo run --bin duel_floor < offers.jsonl > floor.jsonl`. Its simulator
was unchanged between the study copy at `694b41b` and the live revision.
Run [duel_summary.py](../scripts/ceilings/duel_summary.py) with
`floor.jsonl` as its argument and `duel.csv` alongside the script.

## Slower blind openers

**Cap the first blind duel shot at speed 10.** This reserves energy
for a second attempt without changing ordinary shot weights. The bot
uses the visible roster at decision time. A third player who has yet
to appear cannot influence the decision. The cap requires two visible
players including ourselves, no belief, no trajectory coverage, no
known shot from our current placement and no own shot in flight. A
map change clears the evidence. Flex modes keep their existing rules.

We ran 48 more blind 40-second games against the same Gravitoast
release on 12 fresh layouts at two and four CPUs per bot. In the
[paired records](../scripts/ceilings/duel-probe.csv) all 24 control
openers used speed 18. The 24 capped openers used speeds 8–10. The
time between the first two launches fell in 21 of 24 pairs. The
median first flight length on frozen geometry rose from 32 to 70
ticks. Neither the first nor the second command hit on that geometry
in either arm. A shorter wait for the next shot can still leave the
bot shooting before much new information has arrived.

| CPUs | Median change in time to second launch | Kills in first 15 s, base → probe | Median Δ kills/min [95% bootstrap interval] | Mean ± SD | Better / tied / worse |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | −1.97 s | 7 → 9 | 0 [−1.5, 3.75] | +.75 ± 4.55 | 4 / 4 / 4 |
| 4 | −1.84 s | 5 → 8 | +.75 [−3, 3.75] | +1.25 ± 5.34 | 6 / 2 / 4 |

Average the two kill-rate differences per seed before resampling the
12 layouts. The median was zero [−1.13, +1.88], mean +1.00, sample
SD 4.00, five gains, three ties and four losses. The timing improvement
is clearer than any effect on kills. We did not tune the cap.

**Reproduction.** Use the same Jolly setup as above. Put the release
build of `b318a53` at `./base` and the capped build at `./probe`.
Both arms use default settings. The first eight layouts used the cap
in ordinary candidate search, including wave proposals. The four fresh
layouts also applied it during standalone prepared-route verification.
Standard duels used the normal wave policy. The final implementation
also handles nonfinite energy conservatively in the prepared check.

```sh
python3 duel.py small 735301 8 2 40 --probe
python3 duel.py large 735301 8 4 40 --probe
python3 duel.py repeat2 735401 4 2 40 --probe
python3 duel.py repeat4 735401 4 4 40 --probe
python3 duel_score.py small large repeat2 repeat4 > duel-probe.csv
python3 duel_probe.py duel-probe.csv
```

The [summary](../scripts/ceilings/duel_probe.py) imports
`duel_summary.py`. Use the same exporter and frozen flight check
described above with the four new directories. Independent review
(Claude Sonnet 5.5) added checks for distant targets, changing rosters,
flex rules, invalid launcher arguments and time to the second shot.
We retained separate executable paths for both arms so the baseline
includes the latest estimator changes. OpenCode returned no result.

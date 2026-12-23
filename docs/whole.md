# Which estimator should aim after the opening?

> This study explains the current policy. See the [live selection rules](estimator-and-targeting.md#which-map-and-which-pull) for the exact conditions.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**With one ordinary estimator worker, keep refining sparse throughout
the map. With more, retain the original handoff at 96 paths.** The
[live comparison](#live-strength) changed the decision. At ten CPUs
the median shooting gain disappeared and kills fell on both batches.
At two CPUs the measured medians improved. These trials compare one
and seven ordinary workers. The boundary at one worker is conservative.
We have no live measurements at two through six estimator workers.

## Decision rule

For a blind client with the default planet prior, the bot uses
the actual worker allocation at startup. One to three visible logical
CPUs currently give ordinary estimation one worker. With more workers
the bot runs the [original opening](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/switchover.md) without extra
refinement and hands off at 96 paths. The following is the new policy
for a single estimator worker and the `refined` experimental arm.

* Keep both estimators running. Use ordinary until the first nonempty
  sparse publication.
* Sparse starts fresh at 5, 8, 12, 16, 24, 32, 44, 60, 96 and 128 paths
  and every 64 thereafter. Discover on 300 acceleration samples and
  refine the resulting planets jointly on up to 1,200 samples, with a
  budget of 24 additional optimizer attempts. Keep the 300-sample result
  if the new centers violate spacing or sampled trajectory clearance.
* From 96 distinct paths, prefer ordinary on each decision where it reports
  `ScaleBelowThreshold`. This means its estimate of remaining gravity is
  too small to justify residual correction. Ordinary can lose that status
  on new evidence. No planet count, truth or permanent handoff
  enters the rule. [How often this detects a complete map](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/complete.md)

This uses the quality of the estimate as an indirect measure of how much
work ordinary has finished. The bot continues to pay for both estimators.
The sparse worker coalesces queued fits and receives each distinct path
once. It builds quadrature only for selected windows. The two copies of
the sparse path history grow with the map. Duplicate detection still
scans prior paths. No change was made to oracle aiming. Several clients in one process
follow the same rule since 2026-12-23 and share one sparse worker.

## Recorded decisions

We replayed 60 captures covering 36 layouts. The initial 24 games had
originally handed off at 60 paths, the 12 confirmation games at 96.
Three CPU panels repeat eight confirmation layouts. Each comparison
holds the available observations, roster, energy and request fixed.
We allowed 150 ms for each sparse publication. Before 96 paths the
baseline uses unrefined sparse, then the ordinary map from the recording.
Each replay runs a fresh search on the selected map. We count a hit when
a command intersects another player on disclosed geometry. Waiting counts
as zero. Hits are opportunities, including repeated decisions that could
never all launch. Changes to energy, prepared routes, timing and future
observations require live games.

**Replay correction.** The earlier [correction study](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-correction.md)
rebuilt ordinary gravity correction without restoring the noise model
used by the learned shot ranker or the contact points used by collision
checks. We restored both and reran ordinary aiming. Sparse uses heuristic
ranking in play. Even after this fix the 10-CPU recorded commands score
347 hits after 96 paths against 325 in fresh ordinary search. Live search
can use prepared candidates and different timing. The replay does not
establish why those totals differ.

**Observed full-game geometric hits.** The final four columns compare
the low-residual rule with the old fixed handoff. Each layout contributes
one paired difference. SD is the sample standard deviation of those
differences. The two-CPU row combines 24 initial and 12 confirmation
layouts. Other rows reuse layouts and should be read separately.

| CPUs | Layouts | Fixed hits / commands | Always refined | Low-residual rule | Median | Mean ± SD | Better / tied / worse | Range |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 8 | 264 / 382 | 334 / 405 | 334 / 405 | +9.5 | +8.75 ± 4.80 | 8 / 0 / 0 | +1 to +14 |
| 2 | 36 | 1,296 / 1,707 | 1,541 / 1,928 | 1,545 / 1,912 | +2.5 | +6.92 ± 8.10 | 28 / 6 / 2 | −2 to +26 |
| 3 | 8 | 320 / 407 | 390 / 474 | 383 / 460 | +1.5 | +7.88 ± 15.43 | 4 / 2 / 2 | −3 to +43 |
| 10 | 8 | 375 / 417 | 356 / 460 | 373 / 423 | 0 | −.25 ± 1.16 | 2 / 4 / 2 | −2 to +1 |

For the same rule, median changes in hits per proposed command were
+14.92, +1.30, −4.72 and −3.15 percentage points at one, two, three
and ten CPUs. Extra geometric hits can come from more proposals even
when the fraction hitting goes down.

At two CPUs the initial and confirmation medians were +2.5 and +4.
From 192 paths alone, the rule scored 1,129 versus 960 with 19 wins,
17 ties and no losses. At ten CPUs after 96 paths, always refined lost
one median hit and ten in the worst case. The low-residual rule tied
seven layouts and lost two hits on one. Its advantage here comes at a
cost. At two and three CPUs, always refined had higher full-game medians
of +4 and +4.5. For live testing we chose the rule that kept every CPU panel at least
level on the median and limited losses on individual layouts. The
10-CPU comparison informed that choice.

## Which part helps?

On the 36 two-CPU layouts, adding refinement alone and still switching
at 96 gave 1,327 hits, a median gain of zero. Keeping unrefined sparse
all game gave 1,526 hits, a median gain of 4.5. The main gain comes from
continuing to discover planets. Extra precision raised the total by 15
and added 48 commands. We keep the geometry check and the extra fit for
the [improved physical field](late-mechanism.md).

Adding residual correction to always-refined sparse gave 1,587 hits
on 1,917 proposals and a median gain of 5.5 over fixed. It also helped
at one and three CPUs. At ten CPUs its median was −.5, with 374 hits
on 467 commands against 375 on 417. Using the low-residual rule with
corrected sparse still gave −.5. This remains a promising lower-compute
experiment. The replay charges no extra time for building the correction.

We separately fed the sparse residual model to the learned shot ranker.
On the 12 confirmation and eight ten-CPU games, respectively, hits went
from 553 to 552 and 356 to 354. With correction enabled too they went
from 558 to 562 and 374 to 374. The noise estimate uses fitted history,
unlike ordinary's estimates on incoming paths. This test provides little
reason to enable that ranker on sparse maps.

**One-way handoff.** We also tried trusting ordinary permanently on
its first low-residual decision from path 96. This gave 334, 1,542,
382 and 375 hits at one, two, three and ten CPUs. Paired medians were
+9.5, +2.5, +1 and 0. Its worst loss across all panels was three hits.
This is selection on recorded offers, so any time saved by stopping
the sparse worker is unmeasured.

## Reproduction

Apply [whole.patch](../scripts/ceilings/whole.patch) after the
[correction replay patches](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-correction.md#reproduction) on
`db959bc`, then build the release devtool. Keep each game's evaluation
database and JSONL in the same folder. Run one CPU panel at a time.
The `gate` row uses the low-residual decision rule and `once` makes it
permanent. The `both` row combines refinement and correction. The
`rank` and `combo` rows test learned ranking without and with correction.
We ran the additional ranking arms only on confirmation and ten CPUs.
The combined reproduction patch matched every relevant command from
the separate runs on the first confirmation layout.

```sh
target/release/devtool gate "$game/eval.db" > "$game/whole.jsonl"
python3 scripts/ceilings/whole.py "$panel"/p*-sparse/whole.jsonl
```

For live comparisons we used the [native protocol](native-opening.md#reproduction)
to match the four-player opponents, energy rate 4 and 40-second
rounds in the captures. The duel study uses the newer NeumannWars
runner and energy rate 2. On Jolly both focal arms used the same
release devtool built from `1e9e768` plus this change. Compare
`play-sparse refined` with `play-sparse 96`. Use the same randomized
seat, alternating which arm gets the first CPU block each pair.
Give the opponents six logical CPUs per game. Run one concurrent
pair with ten focal CPUs or two with two. Check rosters, wells and
spawns before scoring. The newer seeds start at 523201 and 523301.

```sh
PYTHONPATH=scripts/harness python3 scripts/ceilings/native_live.py "$panel" > panel.csv
python3 scripts/ceilings/native_pairs.py panel.csv refined fixed
python3 scripts/ceilings/whole_live.py "$panel"
```

## Live strength

**Observed.** The new arm used reversible selection on low residuals
and kept fitting throughout. The control was the original unrefined
96-path handoff. Positive numbers favor the new arm. Intervals are
the 2.5% and 97.5% quantiles of 10,000 resampled paired medians using
`native_pairs.py`. These small samples leave considerable uncertainty.
Do not count the first eight seeds twice when combining CPU budgets.

| Panel | Median Δ kills/min [interval] | Mean ± SD | Better / tied / worse | Range | Receipt to fitted map ms, median / p95 / max |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Two CPUs](../data/ceilings/hp2.csv) | +2.25 [−3, 16.5] | +5.81 ± 10.86 | 5 / 0 / 3 | −6 to +24 | 90 / 162 / 228 |
| [Ten CPUs](../data/ceilings/hp10.csv) | −5.25 [−13.5, 0] | −5.25 ± 8.14 | 1 / 1 / 6 | −13.5 to +10.5 | 53 / 79 / 105 |
| [Ten CPUs, fresh layouts](../data/ceilings/again10.csv) | −7.5 [−9, 3] | −3.19 ± 8.23 | 3 / 0 / 5 | −12 to +12 | 53 / 69 / 113 |
| Ten CPUs, all 16 | −6.75 [−9.75, 0] | −4.22 ± 7.98 | 4 / 1 / 11 | −13.5 to +12 | 53 / 76 / 113 |

We also flew the actual launch commands against the player positions
visible at shot start on each game's own timeline. This measures
opportunities on shots that actually left the bot. It includes the
effect of firing more or fewer times. It ignores later movement,
interceptions by earlier shots and the end of the round. The C referee
logs round the planet coordinates and radii to three decimal places.
We matched each firing diagnostic with the following own launch to
exclude debris. Use [whole_launch.py](../scripts/ceilings/whole_launch.py)
with `PYTHONPATH=scripts/harness` and the panel directories. Pipe its
JSONL output to [whole_launch.rs](../scripts/ceilings/whole_launch.rs)
built as a temporary binary in the replay copy.

In the first two-CPU panel the median paired change was +3.5 such hits
and +4 launches per game. The median hit fraction changed by −.07
percentage points. At ten CPUs the changes were −7.5 hits, −5 launches
and −5.59 percentage points. Keeping the numerator and denominator
separate matters here. The fresh ten-CPU batch lost a median four
hits despite gaining 1.5 launches. Across all 16 ten-CPU layouts the
median losses were seven hits and 4.14 percentage points of accuracy.
Use `python3 scripts/ceilings/whole_shots.py data/ceilings/whole-shots.csv hp10 again10`
on the [per-game launches](../data/ceilings/whole-shots.csv), or substitute `hp2` for
both panel names.

**Timing check.** After the 96th distinct finish on the first ten-CPU
panel, the new arm launched 317 times versus 345. Median request to
launch rose from 50 to 63 ms. Background routes were ready for
858/980 requests versus 909/1,043. This does not support a large
collapse in route availability. The new arm changed map source
4–18 times. Seed 523202 lost nine kills with four source changes and
523204 lost two with 18. The switch count alone cannot identify the
cause. At two CPUs launches went from 313 to 329 and median request to
launch from 80 to 76 ms. The fresh ten-CPU batch
showed almost unchanged launch delay (42 ms in both arms) and 322
versus 340 launches after path 96. This weakens a latency-only
explanation. The two budgets used different concurrency.

**Release check.** Two additional 23-second pairs on seed 523401
checked automatic selection in the normal binary. At two CPUs the bot
aimed with sparse fits through 192 paths. At ten CPUs its last sparse
fit used 60 paths and ordinary reached 315 paths. We excluded these
checks from the strength comparison.

## Decision checks

The initial independent review (Claude Sonnet 5.5) recommended requiring
non-inferiority of the mean at every CPU budget. We kept the requested
paired median and added separate horizon and precision comparisons,
late requests, launch counts, tails and live timing. A second review
by Claude Sonnet 5.5 challenged promotion on the first negative live
panel. It added a one-way replay check and a comparison of switch counts
with outcomes. It also suggested identical-bot controls. The earlier
[control repeats](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-scaling.md#how-much-can-two-identical-players-differ)
had a sample SD of 10.85 kills/min at two CPUs. They used different
layouts and cannot establish noise on the new ones. OpenCode returned
no result on either review. The separate code review found the missing
ranking inputs in replay, which led to the corrected comparisons above.

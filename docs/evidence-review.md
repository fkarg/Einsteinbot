# What can Einsteinbot learn from the evidence it already has?

> This study tests what the earlier bot could learn or do with the same observations. See the [Rust implementation and live games](native-opening.md) for what carried over.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**The largest demonstrated opening opportunity is a different gravity fit.**
The first 15 completed paths often constrain gravity very accurately along
the routes players actually take. The current estimator leaves much of
that information unused even with its deadlines removed. By 60 paths the
ordinary fit can be excellent if it has time to finish.

The [original review](ceiling-disclosure.md) measured the advantage of
seeing the true map. Here we keep the bot blind. The evidence supports a
native opening experiment. The live policy stays unchanged.

**Follow-up.** The [native opening trial](native-opening.md) measures Rust
fit latency and paired live games, with separate tests of the handoff,
route reliability, aiming, residuals and convergence.

## Where does the advantage come from?

**Observed.** We matched all 388 decision IDs across the two studies
below. The sparse fit used only its last checkpoint. The ordinary fit
could use every arrival. Both had the same target roster, search budget,
angle spacing and 2,000-sample referee flight limit.

| Paths received | Decisions | Timed ordinary | Settled after each arrival | Wider search | Sparse from scratch | Ordinary with 15 future paths | True map |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8–29 | 203 | 24 | 31 | 31 | 70 | 73 | 107 |
| 30–59 | 185 | 32 | 68 | 70 | 69 | 85 | 95 |

At 8–29 paths, sparse versus settled gained a median one geometric hit
per layout, mean 1.50, SD 1.75, with 15 wins, 11 ties and no losses.
At 30–59 the median gain was zero, mean .04, SD 1.40, with seven wins,
13 ties and six losses. The comparison changes the fit, correction and
update frequency together. The same-prefix controls below separate some
of those effects.

**Inferred.** During the opening, fitting sparse masses from existing
evidence got close to giving the ordinary estimator 15 future paths.
By midgame letting the ordinary estimator finish was about as useful.
This suggests testing a handoff around 30 paths, with the actual switch
based on how well the ordinary map predicts newly observed routes.

## From path bends to better shots

**Observed.** We developed a [sparse inverse solver](evidence-inverse.md)
on eight Caeli layouts. On 26 separate Jolly layouts it improved explored
gravity and prediction of subsequent deliberate shots on **every layout**
at both 8 and 15 paths. At 15, median explored error fell from .191 to
.0056 relative to predicting zero gravity. Median future position error
fell from 83.88 to .64 world units. The solver tries adding a mass where
it explains bends that moving known planets cannot explain. It then
refits all the masses together. Even a poorly located mass can predict
gravity well along a nearby route.

We ran the 8° targeting policy again, freezing each fit from path 8, 15,
30 or 60 until the next threshold or path 96. Each entry counts choices
that hit any opponent on referee geometry with the recorded roster
stationary. A wait with no choice scores zero. The same victim can count
repeatedly. These are geometric opportunities.

| Fit | 8–14 | 15–29 | 30–59 | 60–95 | Total 8–59 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Requests | 86 | 117 | 185 | 170 | 388 |
| Settled planets with rebuilt correction | 9 | 7 | 40 | 64 | 56 |
| Sparse fit from scratch, all disks solid | 29 | 41 | 69 | 62 | 139 |
| Extend settled planets, all solid | 28 | 44 | 72 | 70 | 144 |
| Extend and rebuild correction | 28 | 49 | 73 | 74 | 150 |
| Extend with diffuse uncertain masses | 29 | 39 | 66 | 61 | 134 |
| Keep only confident masses | 0 | 5 | 10 | 27 | 15 |
| Disclosed map for targeting | 49 | 58 | 95 | 83 | 202 |

The from-scratch fit found 139 hits with **194** commands against 56 with
238. Paired by layout it gained a median 3 hits [2, 4], mean 3.19, sample
SD 2.33, range −2 to +9, with 24 wins, one tie and one loss. Extending
with correction gained a median 3.5 with 25 wins and one tie. On the
eight development layouts the corresponding totals were 33 and 29
against 9 in 125 requests, with 60 for disclosed targeting.

We checked the event order of all 558 Jolly decisions. The last fitting
event preceded the decision in sequence. Dropping equal millisecond
timestamps left 373 early requests and 53, 132 and 142 hits for control,
from scratch and extended with correction. These comparisons use the
same recorded search budget, which can include 60 ticks of future
recharge. Snapshot replay omits live energy outlook, route cache and
fog. We rebuilt corrections from the same prefix without the original
noise model. The baseline here uses ordinary offline evaluation without
extra quiet recovery. It differs from the continuously updated fits below.

**Inferred.** The opening advantage survives a cold start and a change of
scoring metric. Solid disks at every fitted mass can still produce severe
errors in unexplored regions. Removing those masses also removes useful
gravity. Uncertainty about collision geometry deserves separate treatment
from uncertainty about acceleration. The remaining gap to disclosure is
an upper reference for this search. It cannot tell us how much information
is genuinely missing.

## Does the benefit survive live play?

**Observed.** In 40 new games on Jolly, the typical layout gained two
kills in the first 15 seconds in both batches. The full-round advantage
was less consistent. We compared **paired differences** on distinct
layouts. Positive favors the sparse fit. Intervals use the 2.5 and 97.5
percentiles of 10,000 resampled layout medians with Python
`random.Random(42).choices`, restarting per row. The same method applies
to the from-scratch hit interval above. These intervals describe sampling
variation under the observed mix of layouts and run conditions.

| Sample | Median Δ kills/min [95% interval] | Mean ± sample SD | Better / tied / worse | Range |
| --- | ---: | ---: | ---: | ---: |
| Pilot, 8 | +6 [−7.5, 10.5] | +1.88 ± 11.64 | 6 / 0 / 2 | −22.5 to +12 |
| Fresh follow-up, 12 | 0 [−3, 12] | +3.88 ± 11.85 | 5 / 4 / 3 | −16.5 to +27 |
| Combined, 20 | +3 [0, 9.75] | +3.08 ± 11.50 | 11 / 4 / 5 | −22.5 to +27 |

| Window | Median Δ kills [95% interval] | Mean ± sample SD | Better / tied / worse |
| --- | ---: | ---: | ---: |
| First 5 seconds | 0 [0, .5] | +.35 ± .59 | 6 / 14 / 0 |
| First 15 seconds | +2 [0, 3] | +1.45 ± 2.89 | 13 / 2 / 5 |
| Remaining 25 seconds | 0 [−2, 4] | +.60 ± 6.92 | 10 / 0 / 10 |

We [repeated the extremes](../data/ceilings/evidence-repeats.csv) four more times each.
On 520108 the original −15 kills became +1, +4, −1 and +2. On 520204
the original +18 became −17, +9, −2 and +15. Neither extreme was
consistent. Both layouts had a positive median opening difference among
the repeats. We selected them after seeing the results, kept the same
seat and used the follow-up CPU order, fixed within each set of repeats.
They add no independent layouts. The size of the swings warrants
replication across the full panel before claiming a durable gain.

Both arms ran the same optimized study build based on `cb6ac61`. Both
kept the ordinary estimator running. In one arm a Python process shared
the focal CPU allocation and fitted all-solid planets from scratch after
5, 8, 12, 16, 24, 32 and 44 distinct completed paths. Median worker times
were 105, 145, 184, 204, 218, 227 and 257 ms excluding startup, queueing
and delivery. The most recent available fit replaced the ordinary map
for targeting and route preparation until path 60, without correction or
fog. This tests that entire intervention including the extra CPU cost.
It differs from the diffuse model that scored best on several field metrics.
The first 15 seconds can include time after the switch back to ordinary
estimation. Later events depend on the opening.

We checked the focal seat, roster, 24 planets, four initial spawns and
actual use of the alternative in decision records. [Raw pairs](../data/ceilings/evidence-live.csv)
count referee kills excluding suicide, split at steps 300 and 900. Each
round lasted 40 seconds. Multiply kills by 1.5 for kills/min. Opponents
were native Gravitoast `7aecdfe`, Bohr `9cb828c` and Curie `e3379be`,
two logical CPUs each including the focal player. Two paired layouts ran
concurrently. Some offline replays shared the host. One run per arm per
layout leaves substantial game noise. Longer rounds remain untested.

## How much does extra compute buy?

We replayed recorded arrival times on one estimator thread and then
refitted every prefix independently of the clock. Each offline estimator
retains its own history across prefixes. All receive the same distinct
trajectories and preceding player updates. We disable background audits
and slice timeouts offline and allow ordinary work and quiet recovery
to finish at each prefix. Deep permits 16 times the ordinary slices.
Wide also doubles proposal seeds, candidates and rounds, quadruples the
row cap and uses three joint refits. None guarantees a global optimum.

**Observed on Jolly.** The first table shows median explored field error
for the physical map alone, normalized to zero gravity. We score paced
publication by the next path's arrival. Times are median cumulative CPU
seconds to reach a prefix, excluding targeting.

| Paths | Layouts | Paced | Settled | Deep | Wide | Settled s | Wide s |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 26 | 0.31155 | 0.30480 | 0.31121 | 0.31121 | 0.16 | 0.18 |
| 15 | 26 | 0.21266 | 0.18933 | 0.18933 | 0.18929 | 0.74 | 0.73 |
| 30 | 26 | 0.16453 | 0.08620 | 0.08620 | 0.08105 | 3.74 | 4.33 |
| 60 | 26 | 0.08470 | 0.00014 | 0.00016 | 0.00007 | 12.49 | 19.05 |
| 96 | 26 | 0.10771 | 0.00004 | 0.00005 | 0.00003 | 21.25 | 42.80 |
| 128 | 26 | 0.10474 | 0.00003 | 0.00003 | 0.00002 | 29.57 | 54.61 |

The median hides an important exception. On 518205 the wide run spent
80.3 CPU seconds by path 60 against 13.4 for settled. By path 128 it had
found all 24 centers within two units and used 113.1 seconds in total.
Settled and deep still had 23 and had spent **471.9 and 393.1 seconds**.
This is consistent with earlier discovery saving later search work.
The timing alone cannot establish the cause. A separate 75-path replay
confirmed the high early wide cost (79.8 seconds by path 60).

These geometric hits use each decision's latest prefix, unlike the
checkpoint holds in the sparse comparison. The future control gives
the settled estimator 15 additional trajectories and intervening roster
updates. It deliberately looks ahead. All arms aim at the original
roster with the original budget. No paced map claimed more fitted paths
than had arrived. The disclosed search can still overlook routes.

| Arrived paths | Requests | Paced | Settled | Deep | Wide | Future | Disclosed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1–7 | 97 | 1 | 2 | 2 | 2 | 20 | 53 |
| 8–14 | 86 | 9 | 11 | 11 | 11 | 28 | 49 |
| 15–29 | 117 | 15 | 20 | 20 | 20 | 45 | 58 |
| 30–59 | 185 | 32 | 68 | 68 | 70 | 85 | 95 |
| 1–59 | 485 | 57 | 101 | 101 | 103 | 178 | 255 |
| 60–95 | 170 | 39 | 75 | 74 | 82 | 78 | 83 |
| 96–130 | 148 | 35 | 52 | 51 | 54 | 54 | 52 |

Before path 60, settled gained a median one hit per layout over paced
(mean 1.69, sample SD 1.52, range 0–5, 21 wins and five ties).

**Inferred.** Removing deadlines helped much more at 30–59 paths than
in the first 15. Further increasing the ordinary solver's search budget
bought little in the opening. The large improvement from future paths
also reflects how much easier they make the current solver's task. The
sparse results show why attributing this entire difference to missing
observations would be misleading.

Caeli's eight development games produced 12, 24, 26, 26, 49 and 76
hits respectively in 149 early requests. At 60 paths median explored
error was .150 paced and .002 settled. The machines used different
layouts, builds (Jolly release, Caeli dev) and co-tenancy. These data
cannot rank the machines or predict the effect of adding a live worker.

### Does the ordinary solver just need a restart?

**Observed.** We rebuilt the ordinary map from zero on all 26 Jolly
layouts, freezing its learned noise at the settled fit. We then changed
only the scale of the smooth noise term during reconstruction, retaining
white noise and length scale. The table shows median explored errors.
Hits use the frozen maps over the next eight arrivals at each checkpoint.
Adjacent windows can overlap.

| Paths | Settled | Restart | Quarter scale | 1/16 scale | Hits, settled → 1/16 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8 | .305 | .343 | .195 | .114 | 11 → 15 of 95 |
| 15 | .189 | .195 | .137 | .072 | 7 → 16 of 70 |

At both checkpoints 1/16 won on explored error on every layout.
Choosing between these fits by the largest log evidence under the
original noise model produced only 11 and 7 hits. By 30 paths the small
scale raised median unexplored error from .519 to 1.369. **Inferred.**
The usual fit may attribute coherent gravity to smooth error. A fixed
global reduction can also invent planets. This result gives a reason to
study the objective separately from search breadth.

## What else can we extract?

| Study | Observed result | Implication |
| --- | --- | --- |
| [Predict a shared gravitational potential](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-gp.md) | Opening extrapolation improved on 16 of 16 layouts. Median geometric gain was zero. | Useful control for residuals after sparse fitting. |
| [Keep several plausible maps](evidence-ensemble.md) | Four maps and nearby angles raised opening hits from 11 to 20 of 102. Gains reached five layouts. | Test disagreement between fits where their route predictions actually differ. |
| [Predict whether a target survives](evidence-survival.md) | Only 36 of 1,243 choices offered an earlier, more expensive arrival after recharge. Cheaper successes captured 99 of the 126 extra hindsight intercepts in a separate schedule. | Look for a cheaper reliable hit on the same target first. |
| [Plan energy without hindsight](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-planning.md) | Eight steps ahead lost a median .5 intercept on eight held-out layouts. Using planning for waiting alone gained .5, with only one extra intercept in total. | No compelling case for longer planning. |
| [Change commands on the real server](evidence-branching.md) | All 11,520 original ticks matched. In 76 full windows with shorter predicted flights, four gained kills and 28 lost kills. Of 60 replacements launched, 36 left later. | Account for actual launch time. Subsequent commands were held fixed, limiting the comparison to a short intervention. |

**Recommendation.** Compare a native opening fit against ordinary
targeting on identical CPU budgets. First check whether the projected
proposal alone suffices, then test the full joint fit. Use prediction
errors on incoming paths and consistency with observed free space to
decide when to hand back to ordinary estimation. Score the switch on
new layouts, including long games, and repeat large losses. Resolve
how to represent uncertain masses before giving them collision disks.
The experiments have yet to demonstrate that active probing is necessary.

## Reproduction and limits

Use the [evaluation captures](ceiling-replay.md#limits-and-reproduction)
at capture 2. Run the fixed-prefix experiment from this revision with
`devtool schedule --world capture:2 --db "$db" --recorded --paths 145
--threads 1 --evidence --checkpoints 8,15,30,60,96,128`. The last JSON
line contains `evidence.scores` and `evidence.decisions`. The command
explicitly includes oracle targeting and future-data controls. Disclosed
planets enter evaluation and that oracle only.

Apply each study patch **alone** in a separate copy. For [cold](../scripts/ceilings/cold.patch)
run `devtool cold "$db"`. For [aim](../scripts/ceilings/aim.patch) run
`devtool import "$db" base.json candidates.json` with the files from
[the inverse experiment](evidence-inverse.md#reproduction). This patch
handles diffuse sources in both gravity loops. Use these two patches
on the revision containing the evidence command. For [live](../scripts/ceilings/sparse-live.patch),
build the release client, set `STUDY_PYTHON` to a Python interpreter
with NumPy and SciPy and `STUDY_SOLVER` to the absolute path of
[sparse_worker.py](../scripts/ceilings/sparse_worker.py). The archived
patch parameterizes the paths used on Jolly. Set `SPARSE=0` or `1`
for the focal client. In Jolly's pairs harness use the same trial binary
for each arm, random seat, rate 4, board time 7, start pause 8, one
40-second round, two concurrent pairs, opponents gravitoast,einstein,anchor
and six opponent CPUs. Seeds 520101–08 used cores 0–31. Seeds 520201–12
used blocks 8–15, 0–7, 24–31, 16–23.

The [alternating sparse measure approach](https://arxiv.org/abs/1507.01562)
motivates alternating atom selection with continuous refinement.
Our nonlinear constraints, discretization and stopping rule carry no
optimality guarantee. For the potential approach see the
[field mapping](https://arxiv.org/abs/2310.16574) and
[Helmholtz GP](https://arxiv.org/abs/2302.10364) comparisons.

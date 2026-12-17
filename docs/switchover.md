# Choosing the aiming map after a sparse opening

**The sparse opening became the default at `93769ae`.** This study kept
the fixed return at 96. The [full-game follow-up](whole.md) tests later fits. Switching according to the
ordinary worker's backlog and unexplained contacts helped in the first
ten-CPU batch. The independent repeat split four wins to four losses.
Both policies keep the ordinary estimator working from the first shot.

## What the two estimators do well

The [ordinary estimator](how-it-works.md) carries a map forward as
observations arrive. Given time, it can refine existing planets with
all the evidence, check geometry and model remaining local gravity.
The sparse solver starts over at each checkpoint. It can recover from
an earlier wrong guess without first removing a planet, but fits only
300 rows. The last fit can also age quickly. A comparison with a sparse
fit frozen at 60 paths exaggerates the advantage of ordinary estimation.

**Observed in the [same-prefix study](late-mechanism.md).** At roughly
128 paths on two CPUs, ordinary found all 24 centers on 10/36 layouts.
Fresh sparse found all 24 on 22/36. On the eight where both found
them, ordinary had lower physical field error seven times. On ten CPUs
ordinary found them on 6/8 and fresh sparse on 3/8. Extra compute helps
ordinary finish the search that makes its later precision possible.

A final refinement on 1,200 rows cut median explored error for sparse
from .002211 to .000203 at 128 paths on the two-CPU panel. Opening
replay still gained zero median hits and proposed 66 extra shots over
648 decisions. This is worth separating from changes to the cutoff.

A second contribution comes from [residual correction](late-correction.md).
Holding the ordinary planets fixed and removing the learned local
correction reduced geometric hits from 59 to 41 in 12 confirmation
games after handoff. Adding it to fresh sparse fits raised hits from
69 to 73. Both effects vary with available compute.

## Live comparison

The first build in [the native study](native-opening.md) offered fixed
handoffs at 60 and 96. We then enabled 96 in the normal single-client
binary and added two comparison arms to devtool. The ordinary estimator
runs throughout. A sparse publication can be selected only after the
worker has completed it on the current map.

| Arm | Until path 60 | 60–95 | 96–191 | From 192 |
| --- | --- | --- | --- | --- |
| Early | Sparse | Ordinary | Ordinary | Ordinary |
| Fixed | Sparse | Sparse | Ordinary | Ordinary |
| Adaptive | Sparse | Check pressure | Check pressure | Ordinary |
| Recover | Sparse | Sparse | Check pressure | Ordinary |

The pressure test uses sparse if the ordinary publication has any
unmatched contact or the queue holds at least three pending paths.
It also uses sparse when ordinary has no publication yet. It can switch
back and forth. Adaptive and recover both fit at 96 and 128 regardless
of which map is selected, so these trials charge for keeping both
estimates ready. No arm consults disclosed planets. Every shot uses
one map. The actual work budget affects the decision through what the
ordinary worker has managed to explain.

We judge by the median within-layout difference in full-game kills/min,
with wins, ties, losses and the worst loss alongside it. Each round is
40 seconds at rate 4 against Gravitoast, Bohr and Curie on Jolly. Intervals
are descriptive percentile bootstraps of the paired median as in the
[native trial](native-opening.md). Six or eight layouts give coarse
intervals. Each layout has a single game per arm per budget.

**Early versus fixed.** On [six fresh ten-CPU layouts](sw60.csv), the
60 cutoff changed kills/min by +12, +4.5, −21, −13.5, −6 and −9
relative to 96. Median −7.5 [−17.25, +8.25], mean −5.5, SD 12.02.
This does not support shortening the opening on CPU count alone.

**Adaptive versus fixed.** On [another six ten-CPU layouts](swhigh.csv),
the differences were −4.5, +16.5, +10.5, +9, +7.5 and +9 kills/min.
Median +9 [+1.5, +13.5], mean +8, SD 6.88. The median gain was half
a kill in the first 15 seconds and 5.5 kills in the remaining 25.
Adaptive switched between estimators six times on the median layout
and 14 times at most. Fixed switched twice, including entry into sparse.

We selected adaptive for an independent ten-CPU check on eight more
layouts, alternating CPU blocks. A positive median in the repeat is
the minimum evidence for replicating the direction. Inspect losses
of at least 15 kills/min and the other budget before considering a
different default. Keep the two batches separate.

**Four policies at two CPUs.** We replayed those same six seeds as
[simultaneous live games](swlow.csv). We verified the seat, roster,
planet positions and initial spawns across the ten- and two-CPU runs.
Shots, subsequent spawns and the estimator's evidence can all differ.

| Arm vs fixed | Paired median Δ kills/min [95% interval] | Mean ± SD | Better / tied / worse | Worst |
| --- | ---: | ---: | ---: | ---: |
| Early | −5.25 [−20.25, 1.5] | −8 ± 11.21 | 1 / 0 / 5 | −27 |
| Adaptive | +3.75 [−9, 6.75] | +.5 ± 8.98 | 4 / 0 / 2 | −16.5 |
| Recover | +2.25 [−22.5, 6] | −4.75 ± 14.24 | 3 / 1 / 2 | −27 |

Adaptive used a fit with at least 96 paths 65 times at two CPUs and
15 times at ten. Its median number of switches was eight and six
respectively. This is direct evidence that the rule responds to the
workload. It does not show that each change of map was helpful.

| CPUs | Arm | Kills | Launches | Sum of launch speeds |
| ---: | --- | ---: | ---: | ---: |
| 2 | Fixed | 171 | 312 | 3,387 |
| 2 | Early | 139 | 282 | 3,122 |
| 2 | Adaptive | 173 | 315 | 3,407 |
| 2 | Recover | 152 | 314 | 3,354 |
| 10 | Fixed | 190 | 332 | 3,513 |
| 10 | Adaptive | 222 | 354 | 3,927 |

The table sums six games per row. In the first 15 seconds at ten
CPUs both arms launched 92 shots. Only five of 827 subsequent adaptive
requests used sparse. Most of the extra kills came in this later
window, when the clients were already playing out different situations.
The opening can change later play and the experiment cannot attribute
the gain specifically to those five requests. The [identical-bot
check](native-scaling.md#how-much-can-two-identical-players-differ)
also shows how much late scores vary without a policy change.

### Independent ten-CPU repeat

**Observed on [eight fresh layouts](swconfirm.csv).** Adaptive
changed kills/min by −3, +3, +9, −4.5, −1.5, −3, +30 and +9.
Median +.75 [−3, 9], mean +4.88, sample SD 11.47. Four games improved
and four worsened. The largest gain on 522307 accounts for 30 of the
39 summed rate points. The median gain remained positive but a single
result heavily influenced the mean. The repeat provides little evidence
for the size of the original effect.

Across the two ten-CPU batches the descriptive median was +8.25
[−2.25, 9], mean +6.21, SD 9.58, nine wins and five losses. These are
14 independent layouts. The two-CPU comparison reuses six of them.
The combined figure
includes the batch that motivated the repeat.

**Inference.** The current evidence favors keeping both solvers running
in parallel during the opening, with one map for aiming. It gives no
clear winner between adaptive selection and the 96 cutoff. The fixed
cutoff avoids two extra fits and repeated map changes. A direct way to
test whether the occasional late return helps would be to start both
arms from the same game state at handoff and let the bots respond to
changed shots. The [server branching study](evidence-branching.md)
holds later commands fixed, so its replay cannot answer that question.

## Where the other approaches stand

| Approach | What changed the decision |
| --- | --- |
| [Mix the forces](field-blend.md) | Weighted interpolation worsened future position error on nine of twelve confirmation layouts. A small contribution from the worse map can dominate. |
| [Mix the commands](overlap.md) | Nearby commands already worked. Weighted angular interpolation tied the hard switch on every sparse layout. Scoring both searches was free in replay. |
| [Select on new trajectory errors](incoming.md) | Out-of-sample voting lost hits to the simpler pressure check. Requiring sustained backlog reduced map changes. |
| [Keep several plausible maps](native-multi.md) | Agreement is predictive. A strict veto lost opportunities. A backup search recovered eight hits and gained zero on the median layout. |
| [Shared-potential Gaussian process](native-potential.md) | Small local field gains did not pay for the CPU cost. Ordinary residual correction won 209 to 196 geometric hits. |
| [Faster aiming](native-aim.md) | Early screening cut median CPU from 68 to 22 ms offline, then lost six of eight live games against the unscreened 96 arm. Fractional rescue gained one median hit and zero median timely intercepts. |
| [Faster shots](evidence-branching.md) and [survival](evidence-survival.md) | Only 13 of 76 faster replacements arrived sooner after recharge. Better survival prediction alone did not reliably improve decisions. |
| [Cheaper shots](native-cheap.md) and [energy planning](evidence-planning.md) | Most savings could not advance the next useful shot. Eight-step planning lost half a median intercept on one validation split and tied on the other. |
| [Seed the ordinary search with an old sparse map](native-stall.md) | On one pathological layout an audit recovered all 24 centers and cut cumulative CPU from 95.71 to 25.98 seconds. This remains a separate recovery experiment. |

## Reproduction and limits

Use the [Jolly live protocol](native-opening.md#reproduction) with
one group at a time, CPUs 0–31, six opponent CPUs per game and
random focal seat. Same opponents and server settings as that study.
Use release builds. The first six pairs (522101–06) used the earlier
`fourdev` build from the native four-way test with `play-sparse 60`
versus `play-sparse 96`. The later runs used the live changes from
`93769ae` built on `db959bc` before the offline replay and explicit
planet-count compatibility edits. All games used the default count
prior and one targeting client. The fixed arm ran the production
binary. The other arms ran `devtool play-sparse` with `adaptive`,
`recover` or `60` as appropriate.

* At ten CPUs use the paired harness with adaptive then fixed on
  522201–06, shuffling with the existing seed logic.
* At two CPUs use the four-arm rotation from the native trial on the
  same seeds with fixed, adaptive, recover, early. Consume one shuffle
  of a two-item list before drawing the seat to match the paired harness.
* For confirmation use 522301–08 at ten CPUs. Alternate the order
  instead of shuffling. Start with adaptive then fixed. Draw each seat
  directly from the seeded generator.

Use [native_live.py](../scripts/ceilings/native_live.py) with
`PYTHONPATH=scripts/harness` on each output directory. In the CSVs
`uses96plus` counts decisions using a fit with at least 96 paths.
`switches` counts changes of source in decision sequence order.
`launches` and `speed_sum` use recorded shot-fired events. Only the
devtool prints individual fit timings. Use [native_window.py](../scripts/ceilings/native_window.py)
for the approximate launch windows. Referee steps determine kill times.
For example, to calculate the adaptive effects separately run

```sh
python3 scripts/ceilings/native_pairs.py docs/swhigh.csv adaptive fixed
python3 scripts/ceilings/native_pairs.py docs/swlow.csv adaptive fixed
python3 scripts/ceilings/native_pairs.py docs/swconfirm.csv adaptive fixed
```

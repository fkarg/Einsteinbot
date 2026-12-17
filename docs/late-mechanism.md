# Why does the ordinary map catch up?

> This study compares handoff strategies. The [later live trials](whole.md#live-strength) changed the choice for one ordinary estimator worker.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**The ordinary estimator is often more precise once it finds all the
planets. It does not always find them.** At the first recorded decision
with at least 128 fitted paths in 36 two-CPU controls, both solvers
recovered every center on eight layouts. Ordinary had lower explored
field error on seven of those eight. Across all 36 layouts a fresh
sparse solve won 21. Keeping the sparse map from path 60 won only nine.

This distinguishes three effects. A frozen map misses new evidence.
A fresh sparse fit can still use too little of that evidence. And with
enough compute, the ordinary estimator can both recover the right
sources and refine them accurately.

## Compare maps on the same prefix

**Observed.** We took the first recorded ordinary aiming map at or
above each fitted path count in the [live controls](native-opening.md).
We gave the sparse solver that exact count of distinct completed paths.
Only the ordinary solver had access to the other live signals such as
player locations. Sparse fitting is offline and has no deadline here.

Cells are median physical vector RMSE on explored areas divided by
the zero-field RMSE. The measurement excludes residual correction.
The first four rows use all 36 two-CPU layouts. The ten-CPU runs reuse
eight confirmation layouts with different trajectories.

| CPUs | Threshold | Median fitted | Ordinary | Frozen at 60 | Fresh sparse | Fresh + polish |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 12 | 14 | .23253 | — | .005295 | .002308 |
| 2 | 60 | 64 | .05467 | .03200 | .02922 | .003533 |
| 2 | 128 | 131 | .05130 | .14050 | .002211 | .000203 |
| 2 | 192 | 196 | .08891 | .32969 | .000665 | .000179 |
| 10 | 12 | 14.5 | .23450 | — | .013021 | .004820 |
| 10 | 60 | 63.5 | .001677 | .07202 | .001000 | .000440 |
| 10 | 128 | 129.5 | .000276 | .28261 | .000905 | .000168 |
| 10 | 192 | 192 | .000273 | .38704 | .000473 | .000171 |

In the ten-CPU games at 128, ordinary won six of eight paired
comparisons against fresh sparse. Against polished sparse it won four.
At 192 it won five against polished sparse despite the lower median
error of polished sparse. The tails can be large. One ten-CPU case at
192 got .097 worse with polishing.

At 128 we counted maps with 24 fitted sources and all 24 true centers
recovered within two units. Ordinary, fresh and polished achieved this
on 10, 22 and 26 of 36 two-CPU layouts, respectively. On ten CPUs
it was six, three and five of eight. In the eight two-CPU cases where
both ordinary and fresh met that test, their median errors were .000200
and .000795. This is a retrospective subgroup, unavailable for live
selection. It measures centers and source count, without certifying
disk edges or collision timing.

## How much does row selection matter?

The [ordinary estimator](../src/estimator/mod.rs) keeps its state from
one arrival to the next, uses a windowed discrete gravity kernel and
refits on all rows when it has time. The [sparse solver](../src/estimator/sparse.rs)
starts over, approximates acceleration from triples of points, selects
up to 300 rows and ranks proposals on 160. With long histories its
sample can skip important short passages. These are separate differences.

**Observed in two-CPU controls.** After ordinary sparse discovery we
ran up to 24 extra joint optimization steps, keeping the source count
fixed. The solver could move centers and change radii. All time figures
below are release wall milliseconds on Caeli with four concurrent
replay jobs. Each time is a separate median. Extra time excludes the
initial fit.

| Sparse fitting method | Error at 60 | Time | Error at 128 | Time |
| --- | ---: | ---: | ---: | ---: |
| Normal, 300 rows | .02922 | 64 | .002211 | 65 |
| Then polish on the same rows | .02567 | +2 | .002211 | +.3 |
| Then polish on up to 1,200 rows | .003533 | +11 | .000203 | +5 |
| Use 1,200 rows from scratch | .000382 | 161 | .000219 | 170 |

The larger final fit reduced error on 36/36 at 60 and 35/36 at 128.
Using a .005 tie band gives 24 better, 12 tied and none worse at 60,
then 13 better, 23 tied and none worse at 128. At 192 it gives eight
better, 26 tied and two worse. Reoptimizing ordinary maps with the
same sparse objective at 128 gave .05867. Polishing cannot add a
missing planet. More rows help explain the precision gap even when
the source search is unchanged.

**Cross-checks at 128 on two CPUs.** Ordinary, fresh and polished had
median unexplored ratios .310, .00493 and .000516, and whole-field
ratios .296, .00367 and .000392. Median future path position RMSE was
.760, .00690 and .00406. We took each game's median over up to 24
subsequent paths with a matching launch event after that decision,
excluding noninteger-angle speed-three debris. These position errors
exclude the last sample. Earlier extrapolation can get worse. At the
12-path threshold the corresponding unexplored ratios were .823,
4.35 and 5.24. Unexplored scores are sensitive to spurious gravity
singularities.

## Does polishing improve aiming?

**Observed in the sparse arms of the same 36 games.** On each actual
sparse decision we replayed search twice, using the recorded planets
and then the same planets polished on up to 1,200 rows of that prefix.
The 648 requests yielded 136 versus 154 geometric hits. Fourteen
layouts improved, 18 tied and four worsened. Paired median gain was
zero, mean +.50, SD 1.00 and range −1 to +3. Proposed shots rose from
245 to 311 and summed speeds from 2,016 to 2,272. Rejecting polished
fits that failed the original spacing or trajectory clearance tests
on the larger sample gave 153 hits from 308 shots. On the ten-CPU
sparse games, raw and polished both scored 51 hits on 217 requests.
Proposals rose from 73 to 84.

The [replay limitations](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-readiness.md) apply here too. Both
arms re-aim with the same recorded energy budget and logged or inferred
outlook. The original decision time is fixed and added latency is free.
This does not show a live kill-rate improvement. Test a guarded final
polish separately from any change to the handoff.

## Reproduction

Apply [late.patch](../scripts/ceilings/late.patch) alone to an isolated
copy of `db959bc` and build `cargo build --release --bin devtool`.
Use [capture 2 evaluation databases](ceiling-replay.md#limits-and-reproduction)
from the controls and corresponding sparse arms of native60, nativefour
and confirm96. For nativefour choose the arm named sparse, which hands
off at 60. Repeat separately for cores10. The scorer sees disclosed
planets only for evaluation. Keep one panel per directory. The summary
script lives in the checkout containing this report.

```sh
target/release/devtool sparse "$control_db" > "results/$seed.json"
target/release/devtool sparse "$sparse_db" aim > "aim/$seed.json"
python3 scripts/ceilings/late.py results/*.json
python3 scripts/ceilings/late.py --aim aim/*.json
```

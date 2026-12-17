# Can the bot tell when the ordinary map is complete?

**Low estimated residual gravity is useful for skipping a fit. It
does not reliably identify the better aiming map.** Under the largest
CPU allocation, testing the existing residual threshold before each
late fit skipped ten of 16 jobs and retained the aggregate hit count
in replay. Only one layout gained hits against ordinary and one lost.
At one CPU the same rule skipped no jobs.

**Scope.** These early shooting comparisons used heuristic ranking on
both maps. The [full-game follow-up](whole.md) restores ordinary
learned ranking and contact points. The completeness counts here
depend only on recorded maps.

## Which signal detects a complete map?

We reused the [residual correction study](late-correction.md) on games
that opened with sparse fitting. For evaluation we label a recorded
ordinary map complete when the number of sources matches and every
true center has an estimated center within two units. No rule sees
these labels, the true count or any referee geometry. Center recovery
does not establish radius precision or field accuracy.

The [residual model](../src/estimator/residual.rs) already reports
`ScaleBelowThreshold` when its maximum model-error standard deviation
is below .0002 acceleration units. We tested that flag as a reason to
trust ordinary. For comparison, the pressure rule trusts ordinary
with zero unmatched contacts and fewer than three pending paths.

**Observed.** Each fraction is the number of complete maps among
the decisions in the column. Decisions from the same layout are
correlated. The three repeat panels use the first eight confirmation
seeds. The initial games cover 60–191 paths, the others 96–191.

| Panel | CPUs | All | Low residual scale | Low pressure |
| --- | ---: | ---: | ---: | ---: |
| Initial 24 | 2 | 135/555 | 71/76 | 92/223 |
| Confirmation 12 | 2 | 50/191 | 28/40 | 33/71 |
| Repeat 8 | 1 | 1/98 | 0/3 | 1/9 |
| Repeat 8 | 3 | 36/123 | 18/18 | 22/48 |
| Repeat 8 | 10 | 114/177 | 86/114 | 95/139 |

The scale flag missed 64 of the 135 complete cases on the first
panel. On ten CPUs, 28 of 114 flagged cases were incomplete. An
unseen mass with little influence on observed trajectories may leave
little measured residual gravity.

## Selecting a map versus deciding to compute one

Ordinary includes its local residual correction. Sparse uses the
1,200-row final refinement plus correction where eligible. The first
experiment precomputes every fit with the original 150 ms delay
from prefix arrival. On each request we choose ordinary if its
residual scale is low, sparse otherwise.

**Observed geometric hits.** This selector provided no consistent
advantage over simply using the latest refined sparse fit.

| Panel | Ordinary | Refined sparse | Select by scale |
| --- | ---: | ---: | ---: |
| Initial | 138 | 199 | 200 |
| Confirmation | 59 | 73 | 72 |
| One CPU | 30 | 51 | 51 |
| Three CPUs | 37 | 58 | 56 |
| Ten CPUs | 48 | 49 | 47 |

The second experiment delays the decision to request a fit until the
first visible ordinary decision in each interval. We cannot inspect
the ordinary map earlier while the sparse map is selected. Request a
fit of the interval's starting prefix unless the ordinary map reports
low residual scale. The prefixes are 96 and 128, plus 60 for the
initial panel. Use a proposed fit once both the original replay offers
it and 150 ms have passed since the request. When that prefix is
unavailable or skipped, use ordinary. This comparison therefore also
changes what happens near a boundary.

**Observed.** The first two columns give hits and fits requested. The
last columns compare scheduling by scale against ordinary alone.

| Panel | Request every fit | Schedule by scale | Commands | Median hit gain | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial | 184 / 72 | 183 / 65 | 257 | +1.5 | 16 / 3 / 5 |
| Confirmation | 69 / 24 | 67 / 21 | 77 | 0 | 4 / 7 / 1 |
| One CPU | 49 / 16 | 49 / 16 | 53 | +2 | 7 / 1 / 0 |
| Three CPUs | 54 / 16 | 54 / 14 | 70 | +1 | 4 / 3 / 1 |
| Ten CPUs | 50 / 16 | 51 / 6 | 56 | 0 | 1 / 6 / 1 |

A 300 ms delay yielded 177, 66, 48, 52 and 51 hits respectively.
We also explored raw scale thresholds between .0001 and .05. At
.001 the five panels gave identical aggregate hits to the native
flag at 150 ms, saving another 3, 1, 1, 1 and 1 fits. At .005 the
ten-CPU total fell to 47. This is too little evidence to tune another
threshold. The scale flag is worth comparing live as an alternative
to scheduling every refined fit. The replay holds later observations,
rosters and energy fixed, and charges no CPU contention. It cannot
show a net game-strength gain or quantify actual CPU savings.

## Reproduction

Pair each original evaluation database named `eval.db` with its
[correction replay](late-correction.md#reproduction) named
`correction.jsonl` in the same game directory. Run the
[summary](../scripts/ceilings/complete.py) separately per panel,
substituting 60 for 96 on the initial one.

```sh
python3 scripts/ceilings/complete.py 96 "$panel"/p*-sparse
python3 scripts/ceilings/complete.py --delay 150 96 "$panel"/p*-sparse
python3 scripts/ceilings/complete.py --delay 300 96 "$panel"/p*-sparse
```

# Do two simultaneous aiming solutions improve the handoff?

**Prefer a switch.** On stored sparse openings, nearby commands already
hit almost every time. Averaging the angles bought nothing. Randomly
choosing between maps according to recent errors was slightly worse
than choosing the lower-error map outright.

## Observed replay results

We reused the [readiness replay](native-readiness.md). Both maps see
the same position snapshot, budgets and available paths. Sparse fits
become available after 150 ms. The reconstructed ordinary estimator
includes residual correction for aiming. Recent error is the median
position RMSE on the most recent six usable trajectories without
correction. Both estimators can train on these paths.

A hard switch chooses the map with lower recent error, ordinary on
ties or missing data. Let w be ordinary error divided by the sum of both
errors, zero for missing comparisons or a zero denominator. We tested
three alternatives.

* Choose sparse with probability w. Report the exact expected number
  of hits on these frozen requests.
* When both commands have the same speed and differ by at most 1°,
  try the midpoint along the shorter arc, rounded to .001°. Otherwise
  keep the hard switch.
* In the same window interpolate from ordinary to sparse by w.

Each entry counts geometric hits on referee geometry. An unoffered shot
scores zero. The contact rule selects sparse with an unmatched contact
or at least three pending paths. All rows use games that opened with
sparse estimation, after switching back to ordinary. The first 24 games
cover 60–191 paths, the others 96–191. The eight-layout rows reuse
the first eight confirmation seeds at other CPU allocations.

| Layouts | CPUs | Requests | Ordinary | Sparse | Contact rule | Hard switch | Random | Midpoint | Weighted angle |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial 24 | 2 | 555 | 138 | 178 | 182 | 182 | 176.1 | 181 | 182 |
| Confirmation 12 | 2 | 191 | 59 | 69 | 70 | 68 | 67.1 | 68 | 68 |
| Repeat 8 | 1 | 98 | 30 | 52 | 51 | 50 | 47.6 | 50 | 50 |
| Repeat 8 | 3 | 123 | 37 | 54 | 54 | 54 | 52.3 | 54 | 54 |
| Repeat 8 | 10 | 177 | 48 | 49 | 49 | 50 | 48.4 | 50 | 50 |

Weighted angles tied the hard switch on every layout in these five
rows. Random selection lost a median .33 expected hits per layout on
the initial panel and tied at the median on confirmation. We also
checked the control games from the same seeds. Weighted angles matched
the switch on both two-CPU panels. At one and ten CPUs they gained
one hit each across eight controls, at three CPUs zero.

## Where the commands disagree

On the initial 24 games, nearby proposals hit 87/90 times on ordinary
and 88/90 on sparse. Confirmation gave 50/53 and 51/53. The other
dual offers diverged more sharply. On one CPU, ordinary hit 8/23 and
sparse 23/23. At ten CPUs, ordinary hit 8/15 and sparse 5/15. The
requests and histories differ. This is a reason to test readiness
under different loads, with too few observations to infer a cutoff.

When the hard switch chose to wait, accepting any other available
command gained eight hits for 42 extra shots on the initial panel and
two hits for five extra shots on confirmation. Median gains were zero
on both. Taking the cheaper of two unequal speeds saved 129 energy
across the initial panel but lost 21 hits, median −.5 per layout.
It saved 12 energy and tied on total hits in confirmation.

**Inference.** There is little room to improve close commands by
interpolating their angles. These studies leave actual field blending
and collision uncertainty open. Dual aiming gets both searches for
free here. Real clients also pay for computation, launch delays, energy
and the effects of earlier decisions on later observations.

## Reproduction

Prepare the readiness replay at delay 150 with a `gate4.jsonl` file
beside each `eval.db` under `$root/{native60,nativefour,confirm96,cores1,cores3,cores10}/pNNN-{control,sparse}`.
Copy [overlap.rs](../scripts/ceilings/overlap.rs) to `src/bin/` in an
isolated checkout at 694b41b. Run `cargo build --bin overlap`, then
`python3 scripts/ceilings/overlap.py "$root" "$binary"` from the study
revision. The selectors consume only proposals, recent errors and
estimator status. The scorer re-flies both endpoints and both blends
and checks every endpoint against the earlier result. Run
`python3 -m unittest discover -s scripts/ceilings -p test_overlap.py`.

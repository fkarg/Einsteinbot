# Does blending gravity help during handoff?

**Keep the fields separate.** Mixing their forces hurt prediction on
subsequent trajectories. In the 12 confirmation games that opened with
sparse fitting, the error-weighted blend worsened nine layouts against
a hard switch. Sparse alone improved four layouts and tied on eight.

## Observed trajectory prediction

We froze both maps at the first ordinary decision after a new sparse
fit was available in the [readiness replay](native-readiness.md). We
scored the next eight qualifying paths, requiring a matching launch
after that decision. Each cell gives median coordinate RMSE in world
units, lower is better. Take the median across shots per snapshot,
then across snapshots per layout, then across layouts. These rows
use sparse openings. The last three repeat the first eight confirmation
seeds. CPU counts describe the live recordings on Jolly. We fit and
scored the alternatives offline on Caeli.

| Layouts | CPUs | Snapshots | Ordinary | Sparse | Hard switch | Equal blend | Weighted | Squared |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial 24 | 2 | 71 | 3.331 | .0234 | .0731 | 1.694 | 1.154 | .898 |
| Confirmation 12 | 2 | 24 | 1.439 | .0191 | .0324 | .723 | .410 | .115 |
| Repeat 8 | 1 | 16 | 15.939 | .0112 | .0142 | 8.008 | 3.012 | .451 |
| Repeat 8 | 3 | 16 | 5.104 | .0175 | .0243 | 2.463 | .843 | .142 |
| Repeat 8 | 10 | 16 | .0361 | .0094 | .0095 | .0267 | .0124 | .0116 |

On the initial 24, weighted minus hard switch had a paired median of
+.345, mean +2.13 and sample SD 4.51, with six layouts better and
18 worse. On confirmation, the median rose by .071 while the mean
fell by .005 with SD 1.94. At ten CPUs the comparison split four
to four. The ordinary-only control games on the two-CPU panels also
favored the switch over weighting on 20/24 and 7/12 layouts.

The same pattern appeared in the force itself. On the confirmation
sparse openings, median acceleration RMSE along observed future routes
divided by the zero-gravity error was .0144 for ordinary, .000252
for sparse, .000739 for the switch, .00919 for equal blending, .00736
for weighting and .00192 for squared weighting. Only this metric uses
the rounded referee planets for scoring.

## What was mixed

As in the [angle experiment](overlap.md), the ordinary and sparse
errors A and B are the median RMSE on up to six recent trajectories.
The switch uses sparse if B is smaller. We mixed the force vectors
at every integration substep by scaling the ordinary masses by 1−w
and sparse masses by w. We tried .5, A/(A+B) and A²/(A²+B²). Missing
comparisons or two zero errors give ordinary full weight for the
error-based policies. These weights only see past observations.
Both maps omit residual smoothing. A blended map here has no usable
collision geometry. The simulation integrates through disks, as in
the ordinary trajectory score.

The ordinary map is the recorded publication. The sparse map is a
native full fit on 60, 96 or 128 completed paths, with 150 ms assumed
availability delay. Games that opened sparse through 95 use only
the last two checkpoints. We require both event sequence and clock
to precede dispatch for the fitting prefix. For evaluation we require
eight or more samples, drop speed-three fractional-angle launches as
likely debris, and require a subsequent matching shooter, speed and
angle. We omit the untimed terminal sample. Nearby snapshots can
score some of the same paths. This measures a short window after a
refresh. It cannot establish how long that map stays useful, what
a local spatial blend could do, or which method wins more games.

## Reproduce

Use the directory structure and inputs from [overlap](overlap.md#reproduction).
In an isolated tree at `16418fd`, copy
[field_blend.rs](../scripts/ceilings/field_blend.rs) to `src/bin/`.
Run `cargo test --bin field_blend` and `cargo build --bin field_blend`.
From the study revision run
`python3 scripts/ceilings/field_blend.py "$root" "$binary"`.
The columns after each metric and method give the median, the paired
median, mean and sample SD relative to switching, and counts improved
and worsened.

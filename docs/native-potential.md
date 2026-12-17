# Does a shared potential still help after sparse inversion?

**Keep the potential regression offline.** It improved explored gravity
on almost every active opening layout, but the improvement over the
usual residual correction was tiny on most maps. The extrapolation gain
seen [on the old estimator](evidence-gp.md) did not carry over to sparse
fits. The shared potential also lost 13 geometric hits across 558
requests compared with ordinary correction, with a median change of
zero per layout.

## Shooting on the same recorded decisions

We replayed the 26 historical layouts from the [sparse study](evidence-review.md),
seeds 517101–18 and 518201–08. Each map starts from the same
from-scratch all-solid sparse fit. At each checkpoint we compare
four choices. We test no correction, Einsteinbot’s ordinary residual correction,
and two [Gaussian processes](evidence-gp.md) that replace only how those
smoothed path residuals spread into space. One models horizontal and
vertical acceleration separately. The other fits the gradient of one
shared scalar potential. Both use up to 800 sites. When the ordinary
residual gate declines to publish a correction all four use the physical
field alone.

| Arrived paths | Requests | No correction | Ordinary | Independent GP | Potential GP |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8–14 | 86 | 29 | 29 | 32 | 31 |
| 15–29 | 117 | 41 | 45 | 40 | 39 |
| 30–59 | 185 | 69 | 70 | 68 | 67 |
| 60–95 | 170 | 62 | 65 | 61 | 59 |
| All | 558 | 201 | 209 | 201 | 196 |
| Commands chosen | | 279 | 279 | 279 | 276 |
| Sum of selected speeds | | 2,397 | 2,440 | 2,437 | 2,405 |

The potential GP beat ordinary correction on two layouts, tied on 17
and lost on seven. The mean paired change was −0.50 hits, sample SD
1.45, range −4 to +3. This sample leaves small effects unresolved.
Ordinary correction beat no correction on seven layouts, tied on 15
and lost on four. We independently matched every uncorrected hit and
speed from the previous sparse replay and both ordinary and uncorrected
hit flags from the parallel handoff study.

We held the fit and residuals fixed from the last checkpoint. The search
used 8° spacing, recorded roster and projected energy, with no prepared
routes or live energy outlook. A hit means that the selected shot struck
an opponent on the referee map with players frozen. A wait scores zero.
Repeated decisions can hit the same player. This replay charges no time
for fitting or aiming. It cannot measure kills/min.

## Field quality and computation

The [field score](estimator-evaluation.md#gravity-field-accuracy) below
includes the correction. We report the median of each layout’s vector
RMSE divided by zero-gravity RMSE. The 20-unit grid excludes true planet
interiors. A spurious solid mass can dominate the error on unseen cells.
The learned planets, collision disks and coverage stay identical across
the four arms. Disclosure enters only scoring.

| Paths | Corrections active | Explored, raw | Ordinary | Independent GP | Potential GP | Coarse potential |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 21/26 | .004460 | .003703 | .003651 | .003646 | .003803 |
| 15 | 17/26 | .003552 | .003289 | .003221 | .003220 | .003500 |
| 30 | 15/26 | .025275 | .022617 | .022054 | .021665 | .025270 |
| 60 | 12/26 | .007602 | .007187 | .007208 | .007196 | .007523 |

The paired median change in explored error from ordinary to potential
at 8 paths was −.0000136, with a layout bootstrap interval of
[−.0000313, −.0000039] and two-sided Wilcoxon p=.000092.
Twenty of 21 active layouts improved, all by less than .005. At 15,
30 and 60 paths the counts better / tied / worse within .005 were
2/24/0, 1/25/0 and 0/25/1. This is exploratory testing on reused layouts.
The interval uses the 2.5th and 97.5th percentiles of 10,000 resampled
medians in seed order with NumPy `default_rng(42)`.

| Paths | Unexplored ordinary → potential | Whole ordinary → potential |
| ---: | ---: | ---: |
| 8 | 5.07712 → 5.07712 | 5.00167 → 5.00167 |
| 15 | 5.31492 → 5.31492 | 4.99977 → 4.99977 |
| 30 | 1.56964 → 1.56862 | 1.39982 → 1.39889 |
| 60 | .53570 → .53561 | .44924 → .44917 |

The paired median change was below .000001 in magnitude outside
explored areas and over the whole field at each checkpoint. The
largest local gain at 15 paths came on seed 517102, where the explored
error fell by .035 while unexplored error rose by .132. One plausible
explanation is that a smooth residual cannot repair misplaced singular
gravity sources. A comparison with diffuse uncertain masses would
address a different question.

We also tested a cheaper approximation on field accuracy alone. It uses
up to 128 training sites and predicts on a 60-unit raster before
bilinear interpolation onto the existing 15-unit raster. It still masks
raster nodes within 15 units of a fitted disk. Both changes apply together.

On the first four layouts, across 11 active checkpoints, median
Python CPU for potential regression and rasterization fell from
364 ms to 11 ms. The coarse method lost the small local advantage.
At 30 paths seven layouts regressed by more than .005 versus ordinary,
none improved by that much. We did not re-aim with the coarse model.
Times exclude producing smoothed rows, I/O and serialization. For scale,
Rust reconstruction of the ordinary correction took a median 12–16 ms
of CPU depending on checkpoint, including cases where the gate stopped
early. These measurements on Caeli do not estimate native GP latency.

## Reproduction

Use an isolated copy of `694b41b` plus the study files referenced
below. Obtain each layout's evaluation database and `candidates.json`
from [the inverse procedure](evidence-inverse.md#reproduction). Use
absolute paths. The driver takes only the `fresh` entries. Apply the
estimator exports from [gp.patch](../scripts/ceilings/gp.patch) and
the [sparse replay patch](../scripts/ceilings/potential.patch).
The Python scripts need NumPy and SciPy.

```bash
git apply --include='src/estimator/*' scripts/ceilings/gp.patch
git apply scripts/ceilings/potential.patch
cargo build --release --bin devtool
export VECLIB_MAXIMUM_THREADS=1 OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1
repo=$PWD
binary=$repo/target/release/devtool
# Repeat this subshell per layout in a fresh directory, i=0..25 in seed order.
(
  mkdir "$i" && cd "$i"
  "$binary" potential "$db" "$candidates"
  python3 "$repo/scripts/ceilings/gp.py" .
  GP_READ=1 "$binary" potential "$db" "$candidates" > choices
)
python3 scripts/ceilings/potential.py {0..25} > records
python3 -m unittest discover -s scripts/ceilings -p test_potential.py
```

[The scoring script](../scripts/ceilings/potential.py) emits one row per
layout, checkpoint and region (0 explored, 1 unexplored, 2 whole).
It verifies the raw field scores and profiles the full model on the first
four layouts, checking that the generated values agree with the original
GP run. The `choices` rows store hit and shot speed per method and request.

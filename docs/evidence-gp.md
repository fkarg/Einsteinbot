# Spatial prediction from the same trajectory residuals

**Both regressions improved local gravity prediction. A shared potential
also improved opening extrapolation on all 16 layouts.** The median
change in frozen hits was zero. Test the cost of producing these fields
before making a live policy decision.

Can the bot infer more from bends in completed paths without discovering
another planet? We changed one step in [the targeting correction](estimator-and-targeting.md#6-aiming-on-an-imperfect-map).
We kept the estimated planets, collision disks and smoothed acceleration
residuals on each path fixed. We compared the current spatial spread with
two Gaussian process (GP) regressions. One treats horizontal and vertical
acceleration separately. The other learns a single potential whose
gradient gives the residual acceleration.

This last model can infer how a bend measured along one direction changes
the acceleration in a different direction. The construction follows
[scalar potential mapping](https://arxiv.org/abs/2310.16574) and
[vector field inference](https://arxiv.org/abs/2302.10364). We require
a conservative continuous field before masking and interpolation. We
do not assume that its two-dimensional divergence vanishes. The force
law samples a plane through a three-dimensional inverse-square field.

## Field results

Each layout contributes its mean vector RMSE over 4, 8, 12 and 15
completed paths for the opening, then 30, 48 and 60 for the next phase.
We used the [20-unit scoring grid](estimator-evaluation.md#gravity-field-accuracy)
and excluded true planet interiors for every arm. Grid occupancy comes
from timed segments and excludes the launch cell. All scores include
the same physical field. Only the targeting correction changes.

The first panel used eight Caeli layouts, seeds 516301–08. The table
gives medians across layouts, followed by the median within-layout
change for the potential GP relative to current spread. Lower is better.

| Phase and location | Planets alone | Current | Independent | Potential | Paired Δ | Improved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Opening, explored | .19454 | .05767 | .05372 | .05447 | −.00197 | 6/8 |
| Opening, unexplored | .55020 | .54329 | .54428 | .53669 | −.01149 | 8/8 |
| Opening, whole | .54218 | .53485 | .53582 | .52620 | −.01127 | 8/8 |
| Later, explored | .03350 | .00851 | .00712 | .00745 | −.00043 | 7/8 |
| Later, unexplored | .14609 | .14054 | .14092 | .13853 | −.00257 | 6/8 |
| Later, whole | .13379 | .12629 | .12752 | .12413 | −.00234 | 6/8 |

On opening explored cells the paired potential GP change averaged
−.00251 (SD .00313, range −.00904 to +.00106). The 95% layout bootstrap
interval for its median was [−.00462, +.00003]. Independent axes improved
all eight here, median −.00255. On unexplored cells the potential GP
averaged −.01397 (SD .01207), with a median interval of
[−.01869, −.00480]. Most remaining error lies beyond this correction.

**Subsampling matters.** We started with 200 training sites. The later
explored error increased on all eight layouts, median +.00195. With a
cap of 800 the direction reversed on seven. Removing the shortest length
scale at that higher cap also lost the later gain (median +.00066).
This is an exploratory panel where we changed the method after looking
at the scores. Bootstrap intervals use 20,000 draws of eight layouts
with replacement, NumPy seed 998. They cannot correct for method selection.

## Replication on eight other layouts

We held the 800-site method fixed and repeated the evaluation on Caeli
with Jolly captures 517101–08. These layouts have been used for other
studies. We did not tune the GP on them.

| Phase and location | Current | Independent | Potential | Potential paired Δ | Improved |
| --- | ---: | ---: | ---: | ---: | ---: |
| Opening, explored | .06899 | .06196 | .06084 | −.00187 | 7/8 |
| Opening, unexplored | .53218 | .53347 | .52069 | −.00944 | 8/8 |
| Opening, whole | .51594 | .51711 | .50477 | −.00908 | 8/8 |
| Later, explored | .00876 | .00743 | .00764 | −.00039 | 7/8 |
| Later, unexplored | .25359 | .25305 | .24869 | −.00151 | 6/8 |
| Later, whole | .22405 | .22352 | .21951 | −.00145 | 6/8 |

On opening explored cells the paired potential GP change averaged
−.00628 (SD .00771, range −.02120 to +.00012). The median bootstrap
interval was [−.01215, −.00095], two-sided Wilcoxon p=.016.
The independent GP had paired median −.00228 and improved seven layouts.

The results suggest two distinct benefits. Both GP models improve local
interpolation. The scalar potential gives more reliable extrapolation.
Across both panels the potential GP reduced opening unexplored RMSE on
16/16 layouts, median −.01030, while the independent model did so on
8/16, median +.000001. The independent model improved **explored** error
on 15/16 layouts in each phase. We ran several comparisons. Treat these
as signals to replicate, with particular caution around small differences.

## Does this change shots?

We re-aimed at each recorded decision with 4–60 paths available strictly
before its dispatch clock. Each arm used the most recent settled checkpoint
at or below that count, 8° search, the same recorded roster and energy,
and no prepared routes. Each selected command was flown against the
disclosed map and fixed player positions. A wait scores zero.

| Panel | Requests | Planets alone | Current | Independent | Potential |
| --- | ---: | ---: | ---: | ---: | ---: |
| Caeli | 140 | 12 | 19 | 21 | 21 |
| Jolly | 148 | 15 | 20 | 29 | 26 |
| Both, through path 15 | 93 | 0 | 3 | 12 | 10 |
| Both, through path 60 | 288 | 27 | 39 | 50 | 47 |
| Sum of selected speeds through path 60 | | 1,372 | 1,289 | 1,317 | 1,289 |

The independent GP gained a median 0.5 hits per Jolly layout and zero
on Caeli. Over both panels it gained a mean 0.69 (SD 1.45), with six
wins, nine ties and one loss. The potential model gained a mean 0.50
(SD 1.26), with five wins, nine ties and two losses. Both pooled medians
were zero. One Jolly layout contributed four extra hits for each model.

Repeated requests can count the same opportunity. Keeping only the first
request at each distinct path count within each layout left 243 requests,
35 current hits, 43 independent and 40 potential. Keeping just the first
per checkpoint left 87 requests with 15 current hits and 18 for each GP.
The early gains warrant a cheaper implementation experiment. This study
leaves the live policy unchanged. No replay here charges for producing
a correction, reacts to alternative launches, credits actual kills or
models projectile races. In particular, even a settled checkpoint can
be several paths behind a request.

## What the regression actually learns

We settled the ordinary estimator after each distinct completed path
and retained the current trajectory smoother, including its exclusion
of rows within 20 units of a fitted surface. If the correction was
unavailable, all models kept the physical field. Otherwise we averaged
position and smoothed acceleration within each 15-unit raster cell.
We retained up to 800 sites, evenly sampled from the occupied cells
sorted by x then y.

Let `d = x − y` and `r = exp(−‖d‖² / (2ℓ²))`. The two kernels average
three components equally, at length scales ℓ of 50, 150 and 500 units.

* Independent axes use `r I`.
* The potential model uses `r (I − d dᵀ / ℓ²)`. This is the mixed derivative
  with respect to x and y of the scalar covariance `ℓ² r`.

For both, the correction is `K(query, sites) (K(sites, sites) + .01 I)⁻¹ y`,
where `y` is the smoothed residual field. We solved this system by
Cholesky factorization. The regularizer is fixed relative to unit prior
variance. Neither model propagates the smoother's full uncertainty.
Both zero the predicted values at raster nodes within 15 units of a
fitted disk and interpolate bilinearly. Masking and interpolation can
break the exact gradient property.

Computing the full 194 × 139 raster for the potential GP in Python took
a median 203 ms early and 575 ms later on Caeli when active. These are
wall times for regression and prediction with two concurrent replays,
excluding the common estimator and serialization. They are unsuitable
for a direct live comparison. A cheaper experiment could predict only
where candidate shots actually go, but must still account for its latency.

## Reproduction

Apply [gp.patch](../scripts/ceilings/gp.patch) to an isolated copy at
`cb6ac61` and run `cargo build --release --bin devtool`. The patch
changes offline evaluation and forces one estimator thread. Use a
fresh directory for each layout. Set `repo` to the checkout containing
the Python scripts, `binary` to the absolute path of this patched
devtool and `db` to a capture 2 evaluation copy as described in the
[ceiling replay](ceiling-replay.md#limits-and-reproduction). The Python
environment needs NumPy and SciPy.

```bash
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1
args=(eval --no-cache --world capture:2 --db "$db" --mode estimator
      --checkpoints 4,8,12,15,30,48,60 --paths 60 --threads 1)
"$binary" "${args[@]}" > run0.out
python3 "$repo/scripts/ceilings/gp.py" .
GP_READ=1 "$binary" "${args[@]}" > run1.out
python3 -m unittest discover -s "$repo/scripts/ceilings" -p test_gp.py
```

The `scores` file lists explored, unexplored and whole-field statistics
in order, each with vector RMSE, median, 90th percentile, maximum and
cell count. The arms are `raw`, `base`, `ind` and `gp`. In `run1.out`,
each entry under `choices` gives the collision flag and speed by arm.
We checked that both passes reproduced the same explored physical
error and planet count, and that Python matched Rust physical RMSE
within 10⁻⁸ on both explored and unexplored cells. The study inputs
and results were in `/tmp/ein-gp.NkIzEWIK/{large,hold}` on Caeli.

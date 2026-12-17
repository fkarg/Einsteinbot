# How much more gravity can we infer from the same observations?

> This study tests what the earlier bot could learn or do with the same observations. See the [Rust implementation and live games](native-opening.md) for what carried over.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**The opening contains substantially more usable information than the settled
estimator extracts.** On all 26 validation layouts, an alternative fit at
both 8 and 15 completed paths reduced gravity error in explored areas and
improved prediction of subsequent deliberate shots. The important distinction
was between inferring a gravitational influence and confidently locating a
solid planet.

This is an offline result. The alternative changed the objective, proposals,
representation and computation together. It does not isolate a single cause,
show that the procedure can run within live deadlines or establish a kill rate.

## Results on independent layouts

We developed the procedure on eight layouts recorded on Caeli (516301–08),
then evaluated the frozen procedure on 26 other layouts recorded on Jolly
(517101–18 and 518201–08). All computations ran on Caeli. The controls were
the ordinary settled estimator at each prefix, including its roster evidence.
The alternative started from those fitted planets and used only the same
prefix of completed trajectories. A separate fit started from zero planets.

Each cell shows the median across 26 layouts, ordinary → alternative
(`shell`). Field errors are [vector RMSE divided by the flat model's
RMSE](estimator-evaluation.md#gravity-field-accuracy), lower is better.
For future position error we take the median per-shot coordinate RMSE
within each layout first, in world units. We simulate the full timed path
from its recorded origin, speed and angle, without terminating on collisions
or adding either method's targeting residual correction.

| Paths | Explored | Unexplored | Whole field | Future position error | Solid centers within 2 |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | .305 → .0052 | .858 → .697 | .834 → .679 | 90.68 → 8.38 | 5 → 9.5 |
| 15 | .191 → .0056 | .762 → .588 | .733 → .562 | 83.88 → .64 | 11 → 14 |
| 30 | .086 → .081 | .519 → .452 | .469 → .399 | 22.21 → .23 | 18.5 → 17.5 |
| 60 | .0002 → .064 | .005 → .245 | .004 → .219 | .0093 → .0058 | 24 → 21 |

The early improvement survives pairing. Resample whole layouts in numeric
order 10,000 times with NumPy `default_rng(42)`, using percentiles 2.5
and 97.5 of the resampled medians. Negative changes favor the alternative.

| Paths | Paired median explored change [95% interval] | Mean ± sample SD | Wins / ties / losses at .005 | Paired median future change |
| ---: | ---: | ---: | ---: | ---: |
| 8 | −.273 [−.336, −.234] | −.273 ± .130 | 26 / 0 / 0 | −83.71 |
| 15 | −.162 [−.202, −.137] | −.176 ± .069 | 26 / 0 / 0 | −64.10 |
| 30 | −.009 [−.068, +.057] | +.007 ± .117 | 13 / 2 / 11 | −22.14 |
| 60 | +.047 [0, +.112] | +.071 ± .078 | 3 / 8 / 15 | 0 |

The two-sided Wilcoxon signed-rank p-value for explored change is below
.000001 at both early checkpoints, .98 at 30 and .00025 at 60. These
are descriptive comparisons on a reused historical panel. The paired
intervals do not account for model development. Hold out new games for
policy decisions. Even at 15 paths the unexplored error rose by .171 on
one layout. Whole-field gains do not imply reliable unseen trajectories.

At 8 paths, 247 true centers were within two units of a predicted solid
center across the panel versus 144 for the ordinary estimator. Two
predicted solid centers were more than 15 units from any true center
versus four in the control. At 15 paths these counts were 356 vs 260
and three vs two. No solid disks overlapped in the shell runs. Use
`core` to score solid geometry. The generic map scorer counts diffuse
sources too, so its geometry columns on `shell` are inappropriate.

## How the alternative works

1. Remove duplicate launches and untimed endings. Fit observed second
   differences with a three-node approximation to the velocity Verlet
   acceleration integral over a parabolic arc. Use at most 300 evenly
   spaced rows and downweight the most sharply curved segments.
2. Consider a unit gravity source every 30 units. On at most 160 rows,
   compute how much each could explain **after the existing planets
   are allowed to move**. Given weighted residual e, fitted Jacobian J
   and candidate field a, use the damped projection
   `P = I − J (JᵀJ + D)⁻¹ Jᵀ`. Score mass m by
   `2m aᵀPe − m² aᵀPa`, maximizing over 800 to 6,400. The grid only
   seeds the continuous fit.
3. Jointly adjust all centers and radii with a damped Newton step on
   the linearized residual. Require at least 2.5% improvement, approximate
   clearance from observed positions and 36 units of center separation.
   This last criterion alone cannot guarantee feasible disks. Stop after
   three failed proposals per level, reaching the error floor or 32
   sources. No true planet count or disclosed location enters this fit.
4. Calculate the estimated center uncertainty from a regularized local
   covariance with a residual SD floor of .0006. A combined x/y SD
   above two units marks an uncertain source. This heuristic does not
   represent uncertainty over competing maps. Keep its mass but remove
   collision geometry. Inside a radius R equal to the larger of the
   fitted radius and 80% of the nearest selected row distance, replace
   the point source with a uniform sphere. Its acceleration vector is
   `mass × displacement / max(distance, R)³`. Outside R nothing changes.

On Caeli at 15 paths the median spurious source lay 234 units from
the nearest selected row with estimated center SD 24.5. Correctly localized
sources were 55 units away with SD .12. This motivated the split before
examining the validation scores.

## Which changes mattered?

At 15 paths on the Jolly layouts, using all inferred sources as solid
planets (`extend`) gave median explored error .0029, future error .56
and **unexplored error 5.31**. Four spurious disks per layout was typical.
Starting from empty (`fresh`) still reached .0036 explored error and .38
future error, with the same severe extrapolation problem. Discarding all
uncertain sources (`core`) raised explored error to .118 and future
error to 71.2. The diffuse sources preserve useful information even when
their fitted coordinates are unreliable.

The 60-path regression matters. Thinning can omit close approaches, and
the local uncertainty test can discard planets already accurately fitted
by the control. In a follow-up on the same panel, `guard` kept a solid disk
when its center agreed with the settled fit within two units and sized
diffuse spheres using **all** nonterminal positions. Median explored error
at 8, 15, 30 and 60 became .0040, .0029, .0025 and .0002 respectively.
At 30 it improved 20 layouts but worsened one by .094. At 60 the paired
median change was zero with a worst loss of .032. This follow-up was
informed by the validation results and needs independent confirmation.

Median extra Python CPU time for the extension alone was 143, 140, 76
and 4 ms respectively, excluding baseline fitting, setup, classification
and scoring. A fresh CPU budget per checkpoint is assumed. The strongest
next comparison is a timed opening-only fit, scoring actual choices and
separating gains from additional solver time, proposal ranking and the
diffuse field.

## Reproduction

Use an isolated copy at `cb6ac61` and apply the [study patch](../scripts/ceilings/inverse.patch)
alone. It overloads a negative radius to encode a diffuse source **only
for offline scalar field and sampled-position scoring**. Do not feed
these maps into ordinary collision or optimized targeting code. Use
Python 3.13 with NumPy 2.5.5 and SciPy 1.18.1. The input is one of the
[disclosed evaluation copies](ceiling-replay.md#limits-and-reproduction)
with the played map in capture 2. In the fitting script, only the settled
planet list and prefix count are read from each checkpoint.

```sh
cargo build --release --bin devtool
python -m unittest discover -s scripts/ceilings -p test_inverse.py
export VECLIB_MAXIMUM_THREADS=1
set -- target/release/devtool eval --world capture:2 --db "$db" \
    --mode estimator --checkpoints 8,15,30,60 --paths 60 --threads 1 --no-cache
"$@" --out base.json
python scripts/ceilings/inverse.py "$db" base.json candidates.json
CANDIDATES=candidates.json "$@" --out scored.json
```

Checkpoints include the first 24 subsequent **completed** non-debris paths
whose exact shooter, angle and speed match a launch after the prefix.
Omit paths too short for position error. This gives 623 usable paths
at each of 8, 15 and 30 and 624 at 60. These groups overlap and
exclude unfinished shots. Scoring uses rounded referee planets for the
field only and recorded positions for future path errors. The experiment
does not measure elite players' response, hidden uncertainty calibration
or live kills. Temporary data were under `/tmp/ein-inverse.EioCxBya` on
Caeli, with the Jolly panel in `hold/`.

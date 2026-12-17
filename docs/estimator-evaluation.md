# Estimator evaluation

The main score is gravity error where shots have already passed. The project
also measures error elsewhere, planet geometry, prediction quality, and how
quickly an updated belief becomes available. The score definitions below
include design proposals for diagnostics that do not yet have a single scorer.

For a settled replay of a disclosed capture with 60 accepted paths available:

```sh
cargo run --release --bin devtool -- eval --world capture:186 --paths 60 --mode estimator --checkpoints 8,12,16,32,60 --no-cache --out metrics.json
```

Use [`devtool schedule`](usage.md#devtool) to measure publication under timed
arrivals. Use a recorded decision's belief when the question is what was
actually available to the player. The [research archive](research-archive.md) records the historical builds and commands.

## Objective and scope

The primary estimator target is **accuracy of the gravity field in explored areas**. Also evaluate the whole field and extrapolation into unexplored areas; improved extrapolation is valuable and must remain visible. Planet collision geometry is a separate important target. Uncertainty, trajectories and other state estimates are useful secondary diagnostics. For the downstream targeting and strategy system, shot outcomes and game strength are the ultimate targets; that does not make them the sole estimator score.

Keep separate values rather than hiding field, geometry, calibration and outcome failure in a single weighted number. Measure change after each observation and over real elapsed time, including the age of the latest published map. Performance and stale map age are reported alongside accuracy, not substituted for it.

## Comparing variants in replay

Adopted 2026-12-04 (policy U5). Evidence: P4 in the [compute-tiers log](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#p4-measurements).

**What the noise is.** In a paced replay (`devtool schedule --opening-quality`, 32 paths at 85 ms), the same binary on the same layout repeats within 5–8 ms (sd) on most runs. About 5% of runs jump 60–200 ms later, which is one or two path periods. Layouts differ from each other by 250–300 ms (sd), so every comparison must be paired by layout. The large term is the change itself: a code change shifts most layouts by under 10 ms but flips a few by 100–300 ms. The flips repeat on every run, so they are real effects of that layout, not timing noise. The panel mean follows those few flips; the median and win/loss counts do not.

**Which replay to use.**
- Settled `devtool eval` is deterministic (one run per layout, no repeats). Use it first for changes to the fit, the search or its constants. Report explored RMSE relative to flat and recall at checkpoints 8, 12, 16 and 32.
- Paced `devtool schedule` is needed for changes to scheduling, budgets or pre-emption. Settled replay cannot judge those: for the deferred-backup change (P1), settled and paced per-layout differences were uncorrelated (Spearman about 0 over 40 layouts).
- Changes to the fit can still move paced timing, so finish them with a paced panel.

**Panel and repeats.** Use 40 layouts: 24 synthetic seeds and 16 disclosed captures, the default of `scripts/paced_panel.sh`. Run 2 repeats per arm in a paced replay, interleaved, with the 1-minute load below 6.5 on a 10-core machine. One repeat already gives most of the power: more repeats shrink only the small within-layout term, never the layout-to-layout spread. The second repeat is there to expose jumps. More layouts with fewer repeats beats few layouts with many repeats. For P1, detecting a 50 ms change of the mean needs about 79, 55 or 43 layouts at 1, 2 or 4 repeats, so one repeat costs the fewest runs. `devtool games --min-paths 32` lists 93 usable captures if more layouts are needed.

**Metrics.**
- Primary (paced): `sustained_field_threshold_ms` and `mean_explored_rmse_ratio`, the time-weighted mean explored RMSE relative to flat. Primary (settled): explored RMSE ratio at 12 and 32 paths.
- Secondary: `first_field_threshold_ms`, final `recall2`, final explored RMSE, CPU per path, publish lag and `slice_stops`.
- Final explored RMSE and recall jump between runs too: 27% and 12% of repeats lie off their layout's median by more than 0.01 and 1.5. Do not use them alone.

**Reading a comparison.** Run `scripts/paired_compare.py runs.jsonl --base BASE --tie sustained_field_threshold_ms=10 --tie mean_explored_rmse_ratio=0.005`.
- Report the per-layout median difference with its layout-bootstrap interval, the Wilcoxon p-value, and wins, losses and ties within the tie band.
- List the layouts that flip by more than 100 ms in either direction.
- A change counts as better when the median interval excludes 0 in its favour and flips do not favour the base.
- Quote the mean only together with the flips. Without a tie band, even an A/A run gave a "significant" sign test (28 to 12, p = 0.017) on a median difference of 0.0007.
- Under U1, one layout never decides.

## Frozen evidence and scoring fields

Compare estimators on the same recorded paths, map epoch, evaluation positions and checkpoints. For a predictive check of a shot, freeze the belief and all fit/selection data **before that shot is launched**, not when it completes. At a reset, clear the snapshot and its explored mask; never combine different map epochs. For a complete manager capture use the established shared-event/session attribution contract. Also report submitted/processed watermarks and age when available: a published stale belief and an offline replay using every completed path are different evaluations.

When valid disclosed truth is unavailable, oracle field and physical-geometry scores are unavailable, not zero. An empty or absent disclosure is not proof of a flat world unless the run configuration establishes that fact. Oracle-based scorer settings must not change estimator input, beliefs or candidate choice.

The primary field score evaluates fitted planets. Measure the targeting residual correction separately when comparing path predictions. A settled replay completes its allotted work at each observation checkpoint. A live decision uses the latest publication available at dispatch, which can lag behind arrivals. Label a flat-field fallback separately from any uncertainty measurement.

## Gravity-field accuracy

For a frozen, common set of valid evaluation locations `x_i`, let `e_i = ||g_est(x_i) - g_truth(x_i)||_2`. The baseline scalar for a stratum is vector RMSE `sqrt(sum_i w_i * e_i² / sum_i w_i)` in acceleration units. Also report median, 90th percentile and maximum vector-error magnitude, number of sampled locations, finite-prediction fraction and any invalid/singular evaluation count. If any required estimate is invalid or non-finite, record a failure and do not produce an apparently good score by silently dropping it. Vector RMSE is `sqrt(2)` times this project's per-coordinate RMSE for the same set of 2-D vectors; name units and normalization explicitly.

**Working spatial design:** use a fixed 20-unit grid, aligned with the existing coverage cells, and score each included cell center with equal weight. This approximates equal-area sampling; clipped edge cells have smaller area. Classify cells from prior timed trajectory segments: an explored cell intersects at least one such segment; reuse the coverage traversal's explicit launch-cell and untimed-terminal exclusions. Clip to the battlefield and exclude oracle planet interiors from *all* models' field samples: actual impacts are scored as geometry/trajectory outcomes instead. Grid-center evaluation is an approximation to an explored area, not an assertion that the center itself was sampled or that nearby gravity is known. A finer-grid sensitivity check and a score evaluated directly at timed path positions can expose grid aliasing and near-surface errors.

```text
       One grid for both estimators
     +-----+-----+-----+-----+-----+
     |  .  |  .  |  .  |  .  |  .  |
     +-----+-----+-----+-----+-----+
     |  *  |  *  |  *  |  .  |  .  |   *  explored cell
     +-----+-----+-----+-----+-----+   .  unexplored cell
     |  .  |  .  |  *  |  *  |  .  |   #  sample excluded: inside a true planet
     +-----+-----+-----+-----+-----+
     |  #  |  .  |  .  |  .  |  .  |
     +-----+-----+-----+-----+-----+
```

A path through the middle rows sets the explored mask. Score gravity at the
same eligible cell centres in both arms. The whole-field score uses both
`*` and `.`.

At each checkpoint report separately:

- **Explored:** equal weight per explored cell, the primary field metric. Repeated passes and high tick sampling do not multiply a cell's weight. No explored cells means unavailable, with a zero cell count, not a perfect score.
- **Unexplored:** equal weight per remaining valid cell, with its coverage fraction and count. This is the explicit extrapolation score; it is not folded into the primary score or assigned a bonus coefficient yet.
- **Whole field:** equal weight per valid cell, with the same spatial domain for every candidate. Report coverage fraction separately.

The mask is computed from a frozen common observation history, not from a candidate's claimed confidence or choice to abstain; otherwise candidates can improve their score by shrinking what they label explored. If policies acquire different trajectories, report each policy's coverage and score on its own history **and** compare estimators on a shared fixed history/mask; do not confuse exploration strategy with estimation accuracy. The 20-unit coverage grid is a spatial convenience/diversity heuristic, not a posterior, residual support, or full evidence-availability metric. Nonlocal constraints from observed paths can make gravity far from a path identifiable; outside the mask is not proof of uncertainty.

For robustness, add an evaluator-owned offset lattice and report field error in distance bands from the observed timed paths, including directly on-path and nearby-but-not-on-path positions. Freeze its offset and band boundaries before comparing candidates. This checks whether a result depends on alignment with the 20-unit coverage grid, and separates interpolating the observed path from nearby generalization. Distances to straight chords are approximations between timed positions; an oracle re-simulation can be an additional diagnostic but is not assumed to be the actual live path when simulator parity is uncertain.

Absolute vector error is primary; it preserves force direction and magnitude. Optionally report magnitude error and angular error, but angular error is unavailable when either vector is too small for a fixed, declared numerical/noise floor. A relative error or flat-field skill is an additional comparison, not a replacement: for a nonzero flat-field MSE, `skill = 1 - MSE(model)/MSE(flat)`, with higher better. Report the denominator and mark skill unavailable in flat/near-zero cases instead of dividing by zero or an arbitrary tiny value.

Surface-adjacent points can dominate squared error. Keep them in the declared primary domain; report distance-to-truth-surface strata and robust percentiles alongside RMSE instead of quietly clipping errors. Compare sensitivity to grid resolution and within-cell placement. Do not select a surface cutoff, importance weights, normalized scale or threshold after seeing which one favors a candidate.

## Geometry and contacts

Score the estimated **physical collision disks**. For the existing viewer-compatible metric, pair physical disks one-to-one using its current closest-pair-first rule and 80-unit center cutoff; report matched count, missed true disks and unmatched/duplicate estimated disks, center and radius absolute-error distributions, and mass/relative-mass error where meaningful. Explicitly label that greedy matching can miss a better global assignment; do not silently replace the viewer's rule. If maximum-cardinality/minimum-cost matching or GOSPA is adopted later, document the cutoff and units, compare both on ambiguous crowded cases, and coordinate any viewer contract change.

Add a set-level geometry diagnostic such as symmetric-difference area of true and predicted collision disks, including unmatched disks. Score terminal-contact boundary distances and contact association on held-out contacts where classification is available; a likely endpoint is not automatically a confirmed planet. Keep uncertain associations visible. Disclosed geometry is scoring input only.

## Trajectories and outcomes

Replay **fixed, independently launched held-out shots** against the pre-launch belief. Compare predicted positions with observed regular timed samples over declared shared horizons; report the error-versus-horizon curve and number of paths still observable at each horizon, plus per-path coordinate RMSE (existing convention), median and tail across paths, unmatched samples and prediction failures. Give each distinct path equal weight in across-path summaries; many correlated ticks do not make one path many independent observations. The existing `compare_trajectories` returns zero RMSE for zero compared points; an evaluator must not interpret that as a successful prediction.

Separate fixed-horizon no-termination integration, useful for diagnosing gravity, from collision-aware bounded replay, useful for actual flight. Report predicted versus observed termination class and time, first-termination mismatch, and where identifiable the hit/miss and collided-object confusion counts. Do not pad a terminated prediction with fabricated positions or average only successfully predicted prefixes without reporting failures and censoring. For player hits, use only player-state information available at launch and distinguish moving-player/timing errors from gravity or geometry error. Same-simulator synthetic paths test inference under the assumed simulator; also assess disclosed live captures and simulator/engine parity separately.

## Uncertainty and distributions

Do not score a heuristic as a calibrated probability. Evaluate nominal field error and reported support/uncertainty separately; disclose fraction of locations and worlds for which each is available. Complete physical parameter covariance is conditional on the selected physical topology and omits unknown planets and association uncertainty. Approximate or rank-deficient covariance may omit null directions; label it partial and never treat zeros in those directions as certainty or as a complete two-dimensional field distribution.

Once an estimator outputs a defensible probability distribution/ensemble of vector fields, evaluate it at fixed common locations with a proper multivariate score, such as the energy score `mean_j ||G_j-g_truth|| - 0.5 * mean_jk ||G_j-G_k||` (lower is better). This is the score of the finite empirical distribution; when comparing differently sized random ensembles, account for finite-ensemble bias or use the same ensemble size. Report the spatial marginal score, ensemble support/availability and calibration together. For full-rank distributions, evaluate empirical 50%, 90% and 95% predictive-region coverage and sharpness across independent worlds, stratified by explored/unexplored region; a single map's many correlated cells are not independent calibration trials. Aggregate or resample at world/capture level and show sample counts. Joint-field dependence needs a separate diagnostic: pointwise marginal scores alone do not evaluate correlations across locations; a variogram-style score is one possible supplement.

KL divergence requires two specified probability distributions and consistent support; against deterministic point truth and a continuous forecast it is generally not a finite KL. A log density score requires an explicit continuous predictive density and observation/noise model; it can become infinite for a forecast assigning zero density to truth. Normalizing spatial gravity magnitudes into a distribution permits a KL/Jensen–Shannon comparison, but changes the question and discards overall force scale and direction. None of those scores substitutes for vector error, and heuristic alternative weights must not be described as posterior probabilities. Sources: [Gneiting and Raftery, proper scoring rules](https://stat.uw.edu/research/tech-reports/strictly-proper-scoring-rules-prediction-and-estimation); [Scheuerer and Hamill, variogram scores](https://journals.ametsoc.org/doi/10.1175/MWR-D-14-00269.1).

## Falsifiers before relying on the scorecard

- Exact truth model must give only the known numerical/oracle floor; flat/no-source truth must not make normalized scores divide by zero.
- Duplicates and missed planets must be counted.
- Replaying a path at higher point density or repeating it cannot artificially multiply its explored-area weight; changing an estimator's claimed confidence cannot change the fixed evaluation mask.
- A deliberately wrong planet must worsen fixed common-field metrics even if it can claim low support; invalid or singular predictions must surface as failures.
- A prediction that is accurate only after seeing the held-out launch or completion must fail the pre-launch snapshot check. An early collision or unmatched terminal path must not improve the path RMSE by truncation.
- Unknown/approximate/rank-deficient uncertainty must remain unavailable or explicitly partial; a model that always reports broad uncertainty should be distinguishable from one that is both calibrated and sharp.
- Include near-surface paths, short/late contacts, closely spaced sources, two-versus-three-source mismatch, no-source worlds, known-planet perturbations, measurement noise and withheld live captures. Freeze evaluation positions, worlds and thresholds before comparing variants; use independent worlds or captures, not ticks, for uncertainty around aggregate results.

See [selected benchmarks](benchmarks.md) and the [historical scorecard runs](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-evaluation.md#v2-estimator-first-slice-results-2026-11-26).

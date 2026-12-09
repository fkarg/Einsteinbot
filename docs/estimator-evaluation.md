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
actually available to the player. The dated results at the end used historical
builds and commands.

## Objective and scope

The primary estimator target is **accuracy of the gravity field in explored areas**. Also evaluate the whole field and extrapolation into unexplored areas; improved extrapolation is valuable and must remain visible. Planet collision geometry is a separate important target. Uncertainty, trajectories and other state estimates are useful secondary diagnostics. For the downstream targeting and strategy system, shot outcomes and game strength are the ultimate targets; that does not make them the sole estimator score.

Keep separate values rather than hiding field, geometry, calibration and outcome failure in a single weighted number. Measure change after each observation and over real elapsed time, including the age of the latest published map. Performance and stale map age are reported alongside accuracy, not substituted for it.

## Comparing variants in replay

Adopted 2026-12-04 (policy U5). Evidence: P4 in the [compute-tiers log](brainstorms/2026-12-04-compute-tiers-and-precompute.md#p4-measurements).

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

## v2 estimator first-slice results (2026-11-26)

Observed with `field_scorecard` in a release build on the baseline databases (hashes unchanged from `estimator-baseline.md`), last completed-path checkpoint, vector RMSE; flat is the same scorer on an empty map. The v2 estimator models at most one planet, so multi-planet worlds are fitted by one compromise planet or none.

| Case | v2 explored / unexplored / whole | flat explored / unexplored / whole | v2 planets | cumulative fit ms (v1 baseline) |
| --- | --- | --- | ---: | --- |
| Synthetic 1, flat | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0.49 (0.60) |
| Synthetic 12, two flybys | 0.190 / 1.727 / 1.683 | 0.203 / 0.217 / 0.216 | 1 | 282 (77) |
| Synthetic 18, W7 | 0.630 / 4.198 / 4.032 | 0.612 / 0.622 / 0.621 | 1 | 3961 (60104) |
| Live 44, 8-path prefix | 0.853 / 0.564 / 0.572 | 0.854 / 0.566 / 0.574 | 1 | 670 (322) |
| Live 49, 8-path prefix | 5.678 / 0.652 / 1.539 | 0.595 / 0.613 / 0.612 | 1 | 1295 (2105) |

Reading: on the one-planet and flat fixtures v2 recovers the planet (centre error below 1 unit, radius below 0.1 on captures 2, 6, 10; no planet on capture 1). On the multi-planet cases it is worse than flat in unexplored area (12, 18) and in explored area on live 49, where the single inferred planet matched none of the 24 disclosed planets within 50 units. This is the one-planet model's misspecification, not yet fixed; it is the main open issue of this slice. Per-update wall time (10 cores) peaked at about 0.9 s on W7 (9 paths), 0.18 s on live 44, 0.41 s on live 49. These are single runs on an unisolated machine.

Held-out prediction (`targeting_report --fit-planets`, full-path coordinate RMSE of the next shot, using only earlier shots, v2 / flat): capture 2 0.000025 / 110.2; capture 6 0.000017 / 39.0; capture 10 0.051 / 9.93 (later shots 0.094/9.93, 0.278/32.3). These synthetic paths share the bot's simulator, so near-zero error says inference works under the assumed simulator, not that it works on the live engine.

## v2 windowed-field estimator results (P2', 2026-11-26)

Estimation now compares the model field with the observed path's field (`src/estimator/window.rs`, `fit.rs`, `search.rs`); see the README for the method. Grades: *observed* unless marked. Timings were taken on a laptop in low-power mode with other jobs running at times, so treat them as upper bounds. Databases are local; SHA-256 `einsteinbot.sqlite3` 5c9c0bae8458e82862940e66e8244b6cdb22bae28c7bc6822daee0108f5547ed, `learning-scenarios.sqlite3` b31afed8e553a158e6d59b320c717955adfb0bf5258db68d45dd99a6b724a557 (unchanged); source base `bb50f1a` plus the uncommitted P2' changes.

**Residual scale against disclosed truth** (`cargo test --release measure_residual_scale -- --ignored --nocapture`): chi-square per coordinate of the true map on every path, whitened with the f32 rounding covariance plus the interpolation variance. Live captures with disclosed planets (5,886 distinct paths): median 0.90, p75 0.98, p90 1.05, p95 1.11, max 20.9; synthetic paths from the bot's own engine copy (233): median 0.97, p95 1.09, max 1.2. So the live engine matches the "f32 rounding only" model; the model-mismatch allowance measured this way is 0, and no STOP condition arose. Three findings were needed to get there: the interpolation error between ticks (true-map chi-square p90 33 and max 3e5 per degrees of freedom without a variance term), debris shots (the engine starts them with a stale acceleration, which breaks a launch-velocity row, so there is none) and debris shots whose first dot is duplicated (the first tick is dropped). The few remaining outliers (about 0.2% of paths above 5) are debris shots and 6-9-tick high-speed hits; their cause was not isolated.

**Window policy.** One-tick rows plus a per-row interpolation-error variance estimated from the observed ticks (4th difference times the observed acceleration gradient, scale 1/15), not per-path or per-candidate window lengths. Evidence: with one-tick rows and no variance term the true map had p90 chi-square/dof 28 and p95 483 on synthetic paths (all near passes); 8-tick windows gave p90 23, p95 281; the variance term with scale 1/384, 1/100, 1/40, 1/15 gave p95 14.9, 4.6, 1.6, 1.10. Scale 1/15 was chosen on those synthetic paths and checked on the live captures (above). The probe's near-pass calibration claim for 8-tick windows concerned parameter z-scores, not the chi-square of the true map.

**Scorecard** (`field_scorecard`, release build, last completed-path checkpoint, vector RMSE explored / unexplored / whole; flat is the same scorer on an empty map; default 5 s update budget, cap 24; synthetic 1 and 12 are not budget-limited):

| Case | v2 W | planets | update ms median / max | P1 (K<=1) | v1 | flat |
| --- | --- | ---: | --- | --- | --- | --- |
| Synthetic 1, flat | 0 / 0 / 0 | 0 | 1 / 1 | 0 / 0 / 0 | 0 / 0 / 0 | 0 |
| Synthetic 12 | 0.0005 / 0.0003 / 0.0003 | 2 | 17 / 159 | 0.190 / 1.727 / 1.683 | 0.034 / 0.408 / 0.398 | 0.203 / 0.217 / 0.216 |
| Synthetic 18, W7 | 0.444 / 5.617 / 5.391 | 19 | 5013 / 5031 (budget) | 0.630 / 4.198 / 4.032 | 0.564 / 3.364 / 3.231 | 0.612 / 0.622 / 0.621 |
| Live 44, 8 paths | 0.226 / 6.860 / 6.785 | 13 | 295 / 5002 (budget) | 0.853 / 0.564 / 0.572 | 0.808 / 99.25 / 98.15 | 0.854 / 0.566 / 0.574 |
| Live 49, 8 paths | 0.159 / 4.883 / 4.732 | 19 | 5003 / 5015 (budget) | 5.678 / 0.652 / 1.539 | 0.779 / 3.559 / 3.454 | 0.595 / 0.613 / 0.612 |

Explored RMSE beats flat on all four multi-path cases and synthetic 12 is far better than v1's 0.034. **Unexplored and whole RMSE are 8-14 times worse than flat** on the multi-planet cases (planets placed in unexplored space where the data do not constrain them), and the update time sits at the budget on the 24-planet cases. Single runs; with a 3 s budget the same cases gave explored 0.27 / 0.31 / 0.16 (Kmax 24), so the numbers move by run and budget.

**Noise level (historical; replaced 2026-11-27 by the relative noise cascade of E9/E9c, P11, which P13 replaced by the floor plus a model-error process).** The measured allowance is 0, but with it (and with an annealed 0.3, 0.03, 0 schedule) the multi-planet cases are far worse. Single-level sweep, explored / unexplored (3 s budget, cap 24; syn18, live44, live49): level 0.3: 0.382 / 8.86, 0.112 / 2.73, 0.743 / 9.93; level 1.0: 0.475 / 4.14, 0.572 / 47.2, 0.717 / 4.97; level 0.1: 0.258 / 3.92, 0.226 / 6.86, 0.158 / 3.92; annealed 0.3 -> 0.03 -> 0: 0.672 / 7.68, 0.458 / 130, 0.447 / 164. At chi-square/row of the final models against the data in the exact-noise setting, the 24-planet cases sit at 1e7 to 1e12 (the truth is at about 0.9): the greedy search does not reach the truth basin, and the likelihood at exact noise is too sharp to navigate. The code ships level 0.1 (explored beats flat on all four cases); that value comes from this sweep, not from a measurement.

**Kmax and time budget (historical: the per-update time budget no longer exists; P11 bounds work per slice instead)** (3 s budget; explored / unexplored; syn18, live44, live49; planets; update ms median): cap 4: 1.66 / 19.1, 0.891 / 3.82, 0.689 / 12.2 (4 planets; 197, 17, 131 ms; cap reached); cap 8: 0.626 / 24.5, 0.544 / 8.73, 0.535 / 45.9 (8; 1555, 176, 838); cap 16: 0.901 / 5.92, 0.313 / 4.08, 0.144 / 7.76 (15-16; 3008, 294, 3003); cap 24: 0.274 / 8.24, 0.312 / 4.32, 0.157 / 6.74 (16-20; 3015, 294, 3003; budget reached). Explored error falls with K but not monotonically (syn18 cap 16 is worse than cap 8); no cap makes the update cheap on the 24-planet cases. Default: cap 24 (the game default planet count), 5 s budget, chosen from these curves as the point where more planets stopped paying off on live 44/49; not a validated optimum.

**Other measurements.** Flat false-planet rate (`measure_flat_false_planet_rate`, 16 flat worlds x 4 paths, level 0.1): 0 of 16 at extra noise 0, 1e-3, 1e-2 and 0.1. Held-out (`measure_held_out_on_learning_captures`, belief from earlier paths only, position RMSE per later path, learned / flat): capture 2 0.0001 / 110.2; capture 6 0.0000 / 39.0; capture 10 0.067, 0.070, 0.024 / 9.93, 9.93, 32.3; all three keep one planet. Synthetic paths share the bot's simulator.

**Known gaps.** The 24-planet fits are search-limited and time-limited; unexplored-area error is much worse than flat; one-path ambiguity no longer appears at level 0.1 (a scan over distance, speed and length found no ambiguous regime, so the ambiguity acceptance test was removed, not met); the multi-level noise machinery was removed with the P11 replacement (the likelihood now has one noise model per path: rounding and interpolation floor plus, since P13, a data-estimated model-error process for unseen planets; the relative term is gone).

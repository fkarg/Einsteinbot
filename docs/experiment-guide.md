# Experiments and lessons

[Follow a shot](how-it-works.md) for a visual introduction. This guide
explains where the bot spends its time, what it learned to skip,
[which older ideas still teach us something](#ideas-we-outgrew), and
[which Wave-1 and Wave-2 dead ends not to repeat](#dead-ends-and-reversed-ideas-so-we-dont-repeat-them).

## What makes Einsteinbot fast?

A shot can miss because the map was wrong, the aim took too long, or
somebody else got there first. The bot works on all three problems.
Follow any idea for the explanation and evidence.

| Idea in use | How it works | What it buys |
| --- | --- | --- |
| [Read the bend](#two-ways-to-find-planets) | Measure the change in direction and speed along everyone's shots. | A miss still teaches the bot about gravity. |
| [Redraw and bridge the map](#two-ways-to-find-planets) | Warm-start sparse fits from path 3 (`35`-unit exclusion, overlap resolution), hand off quietly at path 48, and bridge de-subsidized proposals into ordinary at 12/24/48/96 paths. | 2.73× faster sparse (15–22× at `n >= 32`), +30% early hits (`< 16` paths, 21W/9T/0L), −30–68% late sparse CPU, −80% spurious. |
| [Make a planet earn its place](#when-is-a-bend-enough-evidence) | Check what the old map predicted, discount repeated errors with bounded noise sweeps, and reuse LM QR triangles for evidence. | False finds fell from 7 to 2 across 13 worlds; 12.2× faster `Part::Noise` and 12.3× faster `Part::Evidence` at 120 paths. |
| [Keep the strongest clues](#keeping-up-with-incoming-shots) | Save the sharpest bends in each patch of space. | Preparing the search took 4.59 → 0.31 ms on one long recording. |
| [Interrupt and resume](#keeping-up-with-incoming-shots) | Let a new shot interrupt a long fit, then pick up where it stopped with zero-alloc resume and physical GN stopping. | 5.5× faster `Part::Polish`, 9.8× faster `Part::BirthJoint`, and 3.74× lower paced p90 lag (53.5 → 14.3 ms). |
| [Give the best guess more time](#discovery-under-continuous-arrivals) | Try several planets cheaply, adjust around the leader, and skip hopeless death refits ($\Delta\chi^2 > 200$). | 77.5% less death-trial CPU at 1t and +17 recall at 60 paths. |
| [Check impossible crossings](#stalls-and-the-overlap-barrier) | If a shot went through a supposed planet, try removing it in quiet time. | A second chance to fix a stalled map. |
| [Learn from where players appear](#spawn-positions-as-map-evidence) | A new player needs empty space around them. | A better picture of where planets might still hide. |
| [Use the leftover pull](#correct-the-flight-before-discovering-every-planet) | Smooth unexplained bends with an upper-triangular Kalman + matrix-free Bryson–Frazier pass and read them through a 1-cell register cursor. | 3.33× faster residual builds and ~95% fewer grid loads per flight. |
| [Search while recharging](#route-reliability-and-wider-search) | Trace wave rays over 72-byte quadratic Taylor cells into a flat `u16` tile grid, cache the spatial `Wave` across opponent respawns, and prioritize round leaders. | 4.5× faster respawn wave compute (~45× lower cooldown wall latency), 2.23× less memory, higher live scoring. |
| [Check the promising shots first](#where-faster-computation-helped) | Order routes from 16 paths with AVX2/NEON RKN4, then verify in 25-substep Verlet with bit-exact AVX2/NEON 4-wide gravity. | 2.31–3.11× faster gravity on x86_64, 7.7–11.7× faster opening aims, zero drift. |
| [Learn which hits to trust](#which-hit-should-we-take) | Partition doomed targets *before* reranking so all 8 `HitModel` shortlist slots go to live targets, reusing their already-simulated paths. | Avoids fragile shots without 8 redundant simulations or wasted shortlist slots. |
| [Aim for the middle](#which-hit-should-we-take) | Nudge the angle with short passage-truncated probes and check the rounded command again. | More room for error on a grazing hit at a fraction of the probe cost. |
| [Race the shots already flying](#which-hit-should-we-take) | Forecast who will reach each player first using worker-local incremental `FlightPaths` (deliberate + debris) with per-tick bounding boxes. | 81 → 37 wasted shots in replay and 55–128× faster warm forecast bursts (`1,279 → 10 µs` p50). |
| [Save energy for a better chance](#when-speed-costs-time) | Curb high-speed energy dumps strictly above `v = 12` (disabled when doomed or in the last 3 s), add 16-slot and round-end hazards, and hold fallback approaches until 15 energy. | −0.88 `energy/shot`, +11.8% live `kills/100e`, and +4.83 `kills/min` in targeted 18-pair ablation. |
| [Count the wait](#when-speed-costs-time) | Compare recharge plus flight time, wake every +1 energy (`ENERGY_STEP = 1`), and save energy on the first blind duel shot. | An earlier arrival or an earlier second attempt. |
| [Send just before the energy arrives](#firing-on-time) | Learn the server clock and predict the first affordable step. | Less delay between being able to fire and actually firing. |
| [Stop obsolete work](#firing-on-time) | Read the network during search, cancel an aim when players move, and ignore own-debris / own-kill `ShotFin` so kills don't abort a fresh aim right before respawn. | Less time aiming at an empty spot and no wasted post-kill re-aims. |
| [Share the arithmetic](#speeding-up-the-inner-loops) | Fuse field + Jacobian, bridge 3-pt and 49-pt with exact 7-pt split Gauss–Radau (−98.7% grazing fallbacks), use AVX2/NEON LM QR, and cache distance transforms. | 2.35–3.21× faster 60p `eval` and 4.20× faster 120p `eval` than Wave-1 (168/168 recall, 0 spurious). |
| [Save the history once](#keeping-the-game-responsive) | Record new events in the background and remember which ones each decision saw. | 30.73 → 10.04 MiB for one recorded minute. |
| [Spot a new map](#keeping-the-game-responsive) | Watch for a sudden reshuffle of the players. | All 294 recorded map changes detected without seeing the planets. |
| [Budget every byte](#keeping-the-game-responsive) | Omit unchanged settings and recheck shorter angles when credit runs low. | Room to send a good shot on a rate-limited connection. |

These ideas do different jobs. A faster calculation can leave the shot
unchanged. A better prediction in replay can still lose a live race.
The [benchmarks](benchmarks.md) separate those outcomes.

For a closer look at the code, [Engineering the last millisecond](engineering.md)
shows why the bot sometimes does 75 additions to save a single tick.

## Ideas we outgrew

The [earlier overview](https://github.com/fkarg/Einsteinbot/blob/417fb24f549c78b0ed6d54a48277af9aaa49fc66/README.md)
shows how the bot played before the sparse solver. Here are some ideas
that changed along the way and the parts worth keeping.

- **[Keep improving one map](#two-ways-to-find-planets).** The last
  best guess is a cheap starting point for the next shot. But if it puts
  one big planet between two real ones, small adjustments may never split
  it in two. The sparse solver gets a fresh start alongside that running fit.
- **[Allow more error where gravity is strong](#when-is-a-bend-enough-evidence).**
  This let the search tolerate an incomplete map. It couldn't tell a
  hundred separate errors from one long unexplained curve. The working
  map now models how errors persist along a path.
- **[Refine three competing planets](#discovery-under-continuous-arrivals).**
  Keeping backups protected against a misleading first impression.
  With shots pouring in, the comparisons often couldn't finish.
  The live search funds one joint fit. Offline audits can still try three.
- **[Wait for a fresher map](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#historical-map-wait-experiments).**
  A fixed pause gave the estimator time to catch up. Shorter waits on
  mature maps reduced the delay. Now aiming starts on the latest published
  map while fitting continues, and the client checks the world before sending.
- **[Start a search on an energy reply](#firing-on-time).** A reply
  tells us exactly what we can afford. By the time the search finishes
  we may already have enough for a better shot. The bot now looks a
  second ahead and uses replies to keep its predictions in sync.
- **[Prefer a short flight](#when-speed-costs-time).** Short flights
  leave less time for errors to grow. That insight still matters, but it
  missed the time needed to afford the shot and the risk of losing a race.
- **[Hand off at 96 paths on every machine](benchmarks.md#live-policy-comparisons).**
  The fresh sketch bought time for the ordinary fit to catch up.
  With Wave-2 (`623d48d`), a quiet ordinary map (`ScaleBelowThreshold`) can
  now take over as early as **48 paths** and pause background sparse refits
  while ordinary stays quiet. With four or more hardware threads, a single
  client still switches permanently to ordinary by 96 paths; with fewer
  threads, it can still fall back to warm-started sparse if ordinary's
  residual flares up again.

An older [optional aiming mode](runtime-contracts.md#aim-dispatch-and-background-work)
still offers a useful comparison. It prepares routes to individual
targets on mature maps and tries to fire the best verified one. Today's
background search starts at placement and feeds its discoveries into
the regular competition between shots.

Two tempting **experiments** also explain the current design. A
[GPU search](benchmarks.md#gpu-screening-experiments) could run the
arithmetic quickly but lost time moving small batches back and forth.
[Blending maps](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/field-blend.md)
gave worse predictions than choosing a single map on nine of twelve
layouts. Neither became the default.

## Dead ends and reversed ideas (so we don't repeat them)

Several reasonable-looking Wave-1 and Wave-2 optimizations failed in
measurement — some even won offline before breaking in live play. Recording
them here prevents anyone from re-implementing the same traps.

### Wave-1 rejected sub-hypotheses

| Idea tried | What happened | Why it failed (and what we do instead) |
| --- | --- | --- |
| **5° RKN4 screening + time-aware `seed_score` + unfired-rival hazard** (`ebd5eb0`, reverted in `9bc7b21`) | Gained **+7 true hits** (`h/100e` 6.150 → 6.193) on frozen-roster offline replay, but in 18 live paired games on Jolly (`seeds 521100–521117`) inflated `energy/shot` from 11.6 to 12.2 (**+0.571**, 95% boot CI `[+0.073, +1.09]`, 13/5), dropped `shots/min` 90.3 → 86.9 and `kills/min` 46.2 → 44.3 (`−6.44` at 15–30 s), and swung `mostly_online` games by **−3.43 kills/min** (+2.04 → −1.39). | Frozen-energy offline replays hide live energy starvation: nudging seeds and rankings toward faster shots makes the live bot spend more energy per shot, slowing its next recharge. Always check `energy/shot` and live pairs before keeping speed-favoring heuristics. |
| **`< 2%` LOO cost pruning + strict 5-unit full-tick clearance in `sparse.rs` at high path counts** (fixed in `342fb6b`) | Improved offline accuracy through `n = 128`, but at ~350 paths in live 4-player games deleted **1.5–2.1 real planets** (`rec2` 22.9 → 20.8–21.4), costing **−8.25 kills/min** on games that remained on sparse maps. | Relative cost pruning deletes quiet remote real planets once a few high-curvature near-planet rows dominate total cost, and strict 5-unit clearance over thousands of ticks drops slightly displaced real disks. Keep 36-unit row stratification to the opening (`<= 64` paths), drop `< 2%` pruning, and remove only deep (`margin = 10`) contradictions. |
| **Raw unpruned whole-map sparse→ordinary adoption** (`B1`) | Hit 24/24 by `n = 60` on wide synthetic maps, but regressed real captures: spurious planets jumped **0.0 → 2.5** at `n = 32` and capture recall dropped **21.5 → 20.7**. | **The subsidy loophole:** real planets discovered by sparse earn enough Laplace log evidence to pay the complexity penalty for fake far-field sparse planets bundled in the same proposal. Fixed by stripping LOO-weak (`< 35` $\chi^2$) planets before the Laplace gate (`B1-pruned`, landed in `d794c78`). |
| **`nalgebra::tr_mul` instead of `transpose_to` + `gemm` in `sparse.rs`** | **2.4× slower** (33.6 ms vs 14.0 ms on `600×72`). | `nalgebra::tr_mul` misses `matrixmultiply::dgemm`'s fast SIMD kernel; explicitly transposing into a scratch buffer and calling `gemm` hits the fast path. |
| **1-planet (`3×3` Cholesky) pre-fit before joint LM in `sparse.rs`** | Hurt recall (**81.8% → 80.0%**) and increased spurious planets (**2.22 → 2.58**). | Fitting a candidate while freezing existing planets overrides `Dictionary::rank`'s Jacobian-projected ordering and pulls seeds into bad local basins. |
| **Strict full-tick clearance during greedy sparse discovery** | Collapsed recall from **81.8% → 19.1%** (**5.4%** at `n = 128`). | Early `K = 1..5` fits are transiently biased 8–15 units off-center by unmodeled neighbors; enforcing full-tick clearance mid-discovery rejects real planets before later discoveries pull them onto their true centers. |
| **Unblocking low-energy (`< 15`) fractional fallback + pure `miss_distance` fractional seeding** | Lost **−17 true hits** across 5 captures (1,179 → 1,162). | Firing low-probability 120–150 tick speed-6 shots burns the energy needed for real hits; waiting for `APPROACH_MIN_ENERGY` (15) preserves the energy budget. |
| **Unconditional Rayon parallelism in `in_flight::predict_kills` (`shots >= 4`)** | Caused **22.6 ms** cold-pool latency spikes, broke `--threads 1` isolation, and worsened `choose_ms` p95 (**197 → 266 ms**). | Spawning work on the global Rayon pool for small in-flight batches adds wakeup jitter and steals threads from single-thread budgets; single-pass zero-allocation `simulate_first_future_hit` beat it serially without spikes. |
| **Per-planet bilinear quadtree (`d >= 120`) vs 72-byte quadratic Taylor (`d >= 90`)** | Bilinear lost **−53** cached routes on `prepared-verify`, whereas quadratic Taylor **gained +15** cached routes and filled faster. | Linear interpolation across a 30-unit cell misses the curvature of inverse-square gravity at medium distances; storing the 9-coefficient center Taylor expansion captures both slope and curvature in one compact cache-friendly struct. |

### Wave-2 rejected and non-default sub-hypotheses

| Idea tried | What happened | Why it failed (and what we do instead) |
| --- | --- | --- |
| **`f32` NEON in `src/strategy/screen.rs`** | Sped up isolated `planet_acceleration` **1.65×** (16.41 → 9.97 ns) with 0/740 choice diffs, but produced **zero end-to-end `prepared-verify` win** while adding 3 `Vec<f32>` allocations and cross-arch precision drift. | `Screen::passage` is only ~2.5% of `search_us`. Kept `f64` NEON/AVX2 SIMD (`8aa5e5f`) with portable fallback. |
| **Naive 1-pt quadrature on full paths & any `< 3pt` (`1pt`/`2pt`) tier on thinned paths (`window.rs`)** | On full paths, banded $D^{-1}$ double-integration amplified 1-pt curvature error up to **250σ whitened L2** ($\Delta\chi^2 = 63,000$); even tightened `2pt` (`C=5, min=250`) or thinned `1pt` perturbed a borderline `capture:186` birth (`24 → 21/24`). | Second-difference whitening magnifies low-frequency quadrature bias on smooth arcs. Kept unified `3pt(60, 5.6v) + 7pt split Gauss–Radau(20, 2.2v) + 49pt` (`6510060`) with a branchless whole-path 3-pt fast loop. |
| **Hooke–Jeeves exponential/diagonal search and `step > 0.05` stopping in `noise.rs`** | Broke dyadic `Series::cache` grid reuse and shifted the ridge optimum on `capture:186`, dropping 60p recall **24 → 21/24**. | Non-dyadic steps miss cached exact-bit likelihood evaluations and stop short along the Matérn-3/2 ridge. Kept bounded dyadic coordinate sweeps (`12` at `step >= 1`, `3` below) + above-floor white guard (`c73af71`). |
| **Unconditional single-step GN stopping (`small_steps >= 1`) in `fit.rs`** | Converged prematurely on 3-planet starts before the basin settled. | One small damped step can occur while trust-region damping is adjusting. Kept `warm_settled` (`used <= 3`) + 2 consecutive small steps (`<= 5e-4`) (`c73af71`). |
| **Flat linear `velocity_cost_ticks = 1.5` + 5° RKN4 screen (`H1`)** | Won offline (+2 hits, +19.2% `hits/100e`), cut live `energy/shot` by `−0.44` (11.1 → 10.7), and raised `shots/min` +3.25 (90.8 → 94.1), **but dropped `kills/launch` 0.504 → 0.489 (−1.5 pp) and `kills/min` 46.0 → 45.9 (−0.08, 10W/8L)** across 18 Jolly pairs. | A flat linear cost penalizes cheap, high-accuracy `v <= 12` shots alongside wasteful dumps. Strictly outperformed by `1C` (`197aeb6`)'s nonlinear `> 12` hinge (+4.83 `kills/min`, +4.66 pp `kills/launch`). |
| **Cheap short fractional rescue (`H2`)** | Zero change on `prepared-verify` and `−0.01 avg_v` on `eval`. | Short (`<= 45`-tick) corridors already span at least 1° and are reliably hit by integer angles. |
| **Extra estimator headroom (`slices_per_path = 8`, `sparse_bridge@160`, `H4`) on 1 worker** | Hurt 1-worker (2-CPU Jolly default) `schedule` recall (**95.0% → 93.8% / 87.9%**), helping only at `>= 2` estimator workers (97.5% / 97.1%). | Spending extra discovery slices on a single worker starves timely publication and full refits under arrival load. Not enabled globally. |
| **Hard `LOW_ENERGY_MIN_HIT_PROB = 0.15` gate, `ENERGY_RESERVE = 25`, `energy_value > 0`, and shorter `HORIZON_TICKS` (60 → 30/15)** | Hard probability gate inside `rank_hits` triggered fallback to full search (p95 **121 → 219 ms**, **−2** hits); `ENERGY_RESERVE` and `energy_value > 0` strictly worsened `hits/100e`; shorter `HORIZON_TICKS` broke low-energy pre-aiming (**−107** shots). | Hard gates inside shortlist ranking destroy valid cheap hits and trigger expensive fallbacks, while shrinking the recharge horizon blinds the bot to soon-affordable hits. Kept `HORIZON_TICKS = 60` and soft nonlinear `ScoreContext` penalties (`197aeb6`). |
| **Unprojected initial mass, 300-row dictionary, `30u` exclusion radius, and mid-window opening checkpoints (`10, 20`) in `sparse.rs` / `opening.rs`** | Unprojected initial mass raised spurious planets (**6.3 → 8.5**); 300-row dictionary was **1.9× slower** and dominated by `fit_with_prev + 35u`; `30u` exclusion admitted illegal overlaps (`< 35`); checkpoints `10, 20` delayed `12, 24` under bursty arrivals (**19W/9T/2L** vs **21W/9T/0L**). | Kept projected initial ranking on 160 rows, `35.0`-unit exclusion (matching legal minimum `r_min + r_min - 5`), `fit_with_prev`, and checkpoints `3 | 4 | 6 | 8 | 12 | 16 | 24 | 32 | 44 | 60 | 96` (`623d48d`). |
| **Cross-map agreement reranking (`H3`: `sparse` vs `ordinary`, 55-tick disagreement penalty)** | Won **+19 true hits** (`1,183 → 1,202`, 5W/0T/0L, `h/100e` `7.188 → 7.301`) on frozen-roster offline `eval` and `+2` hits on `prepared-verify reuse` (+2.6% search time, zero extra sparse CPU), **but lost live on 24 Jolly pairs (`seeds 522100–522123` vs `7866fd2`)**: `kills/deliberate launch` dropped **0.525 → 0.498 (−2.77 pp, 95% *t* CI `[−5.51, −0.03]` pp, 95% boot CI `[−5.46, −0.26]` pp, 9/15)**, `kills/min` **49.6 → 46.7 (−2.94; `−5.0` at 20–60 s)**, `points/min` **57.6 → 54.6 (−2.94)**, while `flight_ticks` rose **+1.57 (+2.98 at 20–60 s)**. | On frozen offline rosters, penalizing disagreement avoids map-specific misses with no race penalty. Live on 2 CPUs, a lagging or paused alternative map vetoes fast ~45-tick direct hits and pushes shots onto longer routes (+3 ticks at 20–60 s) that lose live races to rivals. Do not ship cross-map agreement reranking. |
| **5° RKN4 screen + hinge-aware `seed_score` + `&ranked[..8]` on top of `197aeb6`'s nonlinear `> 12` hinge** | On live `prepared-verify reuse` (`n = 1,013`), gained **+0 oracle hits** (`805 → 805`; 4 newly fired shots hit only 1/4), lowered `h/100e` (`7.108 → 7.067`), and raised `p50` search time **+10.4%**; on `ordinary` (no wave hints) still inflated `avg_v` by **+0.456** inside the flat `v <= 12` region. | Live `1.25°` Wave hints already cover the extra corridors 5° RKN4 finds, while denser screening shifts selections toward faster `v = 10..12` shots where the `> 12` hinge is inactive. |
| **Re-tested estimator headroom (`slices_per_path = 8`, `sparse_bridge@160`) & finer Wave density (`360`/`576` angles) on `7866fd2`** | `7866fd2` already reached **97.1% (`t=1`) / 98.8% (`t=2`)** recall across 10 worlds (`±2` planet swings flipped sign across thread counts); `1.0°` (`360`) and `0.625°` (`576`) Waves burned **+17.1% / +80.7%** build time and **+25% / 2.0×** RAM for **+0 / −1** oracle hits and lower `h/100e`. | Both the estimator and the `1.25°` Wave are already past the knee of the accuracy-vs-compute curve; spending extra headroom there buys noise rather than kills. |
| **Adaptive 16-slot ring-buffer survival policies (`ring_s2`, `ring_s4`, `ring_s5`) vs `7866fd2` (82 Jolly pairs across `rate = 4` and `rate = 2`)** | Exact `own_doom`-conditioned Erlang-2/Poisson survival matched empirical `rate = 2` ring lifetimes to 2 decimal places (`F = 60..180t`) and cut high-doom Brier error 17–18% offline, **but** live: relaxing the `> 12` curb (`ring_s2`, 16p `r=4`) lost **−4.88 `kills/min`** (`energy/shot +0.51`, `ev% +1.48 pp`); penalizing pre-launch `wait_ticks` (`ring_s5`, 10p `r=4`) lost **−4.80 `kills/min`** (`ev% +5.60 pp`, firing `v < 10` immediately); keeping the `> 12` curb + `100t` floor with lobby-pooled death rate (`ring_s4`, 56p: 40 `r=4` + 16 `r=2`) won `@0–20 s` (**`ev% −4.71 pp`** 38/17, **`kills/launch +3.19 pp`**) but leaked `v = 17+` dumps at `@20–60 s` (`energy/shot +0.31`), leaving full-round results near-flat (**+0.79 `kills/min`**, 95% *t* `[−2.14, +3.71]`, `points/min +0.02`, `energy/shot +0.225`). | `197aeb6`'s static `> 12` curb + `100t` slot floor + `own_doom >= 0.25` dump already sits on the live velocity–eviction–energy Pareto ridge: in `40–50 deaths/min` lobbies, repeat own-death debris bursts (10 of 16 slots per death) turn over the ring every ~90 ticks regardless of small speed shifts, while pushing speed high enough to match Gravitoast's 11% eviction (`v ≈ 15+`) destroys fire rate and `kills/min`. Tracked permanently via `eviction_rate`, `kills_per_finished_launch`, and `kills_per_100_energy` in `scripts/harness/metrics.py` (`0cc2cd1`); kept `197aeb6` as default. |
| **Better model of the server's `f32` rounding** (ceiling test, `diagnose_measurement_ceiling`) | Real launches from 12 disclosed captures, flown again in `f64`. At 64 paths, unrounded ticks kept **55.0/60** later launches within 4 units of the true flight against **53.7** (5W/7T/0L); at 16 and 32 paths there was no clear gain. True positions between ticks gave **54.6** (4W/8T/0L), both together **57.6** (one game supplies 22 of the 47 extra launches). | No rounding model can recover the lost digits, so its gain must be smaller than that ceiling. Undiscovered planets dominate until about 64 paths, and by then the median planet is already within about 0.002 units. Launches include debris; contacts, sparse maps and live kills were not tested. |
| **The same ceilings late in a round and on long flights** (`diagnose_late_measurement_ceiling`: 240 paths, 19 games, fans of 36 directions) | Among flights of at least 400 ticks, those still within 4 units at tick 400: ordinary fit **91.2%**, unrounded ticks 92.9%, true positions between ticks 92.7%, positions integrated between the received ticks on the current map 92.7%. A perfect map with only the launch point rounded reaches 93.5%. | A converged complete map is already near the launch-rounding limit. Compare only converged fits: with two noise/fit rounds instead of four, the same test showed a false 20-point gain. |
| **Not adopted yet: refit the late ordinary map with re-estimated noise** (`diagnose_late_refit`: 240 paths, 16 games) | In the 12 games with 24 planets found, one extra full fit (median 0.12 s, one thread) cut the median planet error from 2.9e-4 to 7.7e-5 and raised flights on target at 200 ticks from **97.5% to 99.7%** (10W/0L) and at 400 from **65.8% to 88.6%** (11W/0L). In the 4 games with a wrong count it did not help. | The published fit still carries model-error noise far above what the complete map needs. Re-estimating it on fitted paths is overconfident while planets are missing, so it needs a completeness gate. Only about 2-3% of recorded player shots last 200 ticks and at most 0.3% last 400. |
| **Taking every completed full refit back into the working map** (`diagnose_refresh`, `refresh_every`) | Settled replays of 7 captures: at 32 paths **89%** of flights were still on target at tick 100 against 2%, but by 128 paths two games had lost to today's bot. At live pace on one thread (120 ms per path) it had 12.4 real planets after 16 paths against 7.4, plus about 9 that do not exist against 1. | The noise measured on just-fitted paths is overconfident while planets are missing, and some false planets stay. The default takes a refit back at least 16 paths apart: 75.5% against 65.8% at 64 paths, 100% against 88.4% at 128, no false planets left at 128 and the same CPU. Live kills were not measured. |
| **Build the aiming correction only from path sections on new ground** (`diagnose_new_ground`) | True maps of 8 captures with planets removed or misplaced, up to 720 later flights each. At 1,700 paths the sections hold 17% of the rows: 15.7 → 4.3 ms per build, flights on target at tick 100 **90.3% → 91.5%** with one planet missing (8W/0L) and **63.5% → 68.5%** with four (7W/1L). With every planet present but 0.3 units off it is unchanged (94.1%). Whole paths with at least 25% new rows gained less (90.7% and 64.2%), and context rows around a section added nothing. In one-thread live-pace replays of captures 286 and 287 (1,800 paths, one run each), building corrections took 17.5 → 6.8 s of a minute and p90 publication lag fell from 525 to 250 ms and from 302 to 261 ms. | The correction averages the rows around a cell, so repeated paths cost time and let busy cells outweigh their neighbours. Full refits used the freed time. Live kills were not measured. |
| **Settle the finished map: record paths, refit every 3 s** (`settled_refit`, `devtool schedule --recorded --threads 1`) | Live-pace replays of captures 285, 286 and 287 (1,800 paths, one run each). Median planet error in the last three quarters fell from **2-4e-3 to 2e-5-4.5e-4** units, estimator CPU per path from 27 to 9-11 ms and median publication lag from about 105 to 8 ms; the worst lag rose from 350-390 to 500-620 ms. A prototype with the same rules ended settled with 24 of 24 planets on all 11 captures replayed for 900 paths. | Local adjustments use at most 1,000 rows and undo a refit's accuracy, and under load no full refit finished any more. Three details mattered: refit at once on an unexplained path, count the interval from the last refit taken back, and force no refit in the first 20 s (forcing them delayed the complete map from path 111 to 158 on capture 89 and from 53 to 63 on 285). A 10 s interval recovered too slowly. In 24 live matches of 300 s on Jolly it scored +0.4 ± 1.0 kills/min against its parent (run 9). |
| **Not adopted: plan with a measured server latency instead of 60 ms** (`FIRE_LATENCY_MS`) | 24,600 affordable shots from captures 171-287, on this machine and on 192.168.8.8, the Raspberry Pi of the match evenings (1, 8 and 9 December). From sending a shot to its `ShotBegin`: median **10 ms** local and 19 ms Pi, p90 19 and 33 ms, server step included. From the start of the aim: median 37 and 44 ms, p90 99 and 222 ms; at least 94% of launches slower than 120 ms were slow because of the aim, not the network. 1,789 recorded decisions replayed with launches 40 ms after the decision: planning with 0, 40 or 60 ms gave 1,013, 1,010 and 1,009 useful hits, 200 ms gave 987, 500 ms 995. | An error of 20 ms is about one tick and changes almost no choice. Measuring becomes worthwhile on a server more than about 100 ms away; then the send lead of 2 ticks also has to grow, since held shots arrive late by the round trip beyond it. The replay moves only the planned launch, not the players' reactions. |
| **Shorter flights in fast games** (`min_flight_survival`) | A flight is refused when the chance that it outlasts neither its target nor its shooter is below 18.5%, at the pace players die lately. Jolly, 80 matches of 60 s per comparison with two bots a side, kills/min per bot: against no rule **+3.8 +/- 1.2** (better in 57 matches); against a fixed cutoff at 90 ticks +1.2 +/- 1.5; one bot a side with two Gravitoasts +0.6 +/- 2.2 (hit share +4.1 +/- 1.9 points). A stricter 25.5% gave +0.3 +/- 1.4, a looser 11.9% gave -1.1 +/- 1.3. With two passive players in the lobby, the average death rate of all players did as well as each player's own (+0.3 +/- 1.4). | Adopted with 18.5% and the average rate. The per-player rates were deleted. In full 5-minute rounds (24 matches, two bots a side) the rule gained **+5.3 +/- 1.4** kills/min (51.5 to 56.8, better in 22), with 9% fewer shots and a hit share of 72% instead of 60%. All of these are builds of `b86124a`, with the rule switched off by a setting for the comparison. That build still had the per-player rates. |
| **Not adopted: a steeper price for speed** (`excess_speed_ticks` 4 instead of 2, branch `speed-price`) | Jolly, 80 matches of 60 s, two bots a side: +1.1 +/- 1.3 kills/min (52.5 to 53.5, better in 44). Shots became more frequent (+3.9 +/- 1.5 a minute) and hit less often (-1.7 +/- 1.2 points). | The rule set beforehand asked for an interval above 0. The replay had predicted a gain of 0 to 2, which fits, so a small gain is still possible; about 200 matches would show one of 1 kill/min. |
| **Firing clock follows the step rate measured from flights** | In about half the Raspberry Pi matches the server ran at only 46-52 steps a second (energy round trips: median 13-22 ms, p99 mostly 40-110 ms, single stalls up to 0.93 s). The clock kept its early 60-step period, because it measured itself only on 300 steps of undisturbed energy replies, which kills and deaths left 0-3 times per match. There 3-6.5% of all shots were sent more than 100 ms before they fired. Test: tournament server slowed from 60 to 46-52 steps a second after 15 s, bots behind a proxy adding about 16 ms of round trip with jitter and stalls of 50-400 ms, 4 matches of 75 s with two bots of each build. Of the shots that waited for energy, 39 of 75 were sent more than 100 ms early before and 1 of 20 after; ticks late p90 13 to 2. At a steady 60 steps (3 matches) 0 of 27 and 1 of 28, that one behind a 181 ms network gap. | Adopted. The clock switches when flights disagree by more than 5%, and an energy chain takes over again when one completes. One of six bots at a steady 60 lost its exact clock to a stalled flight, and was back within about 2% after 2 s. So each flight now counts as at most 10% off the running average, which moves it by at most 1%. Replayed on the recorded matches, the average is more than 5% off 0.14% of the time instead of 0.43% (steady 60 with jitter), 4.1% instead of 5.0% (slowed) and 4.65% instead of 4.89% (46 Pi matches), with flight-end errors unchanged. A median of the last 5-31 flights follows real changes worse on the Pi (7-11%). No effect on points shown (597 against 603 slowed, 458 against 452 steady; far too few games). Baseline `e178ab7`, release builds, laptop; the matches were played without the cap. `nw.fkarg.de` (2026-12-26, two bots, 75 s) runs at 60 steps a second: energy round trips median 31 ms, max 50 ms, all 56 shots fired within 54 ms and 3 ticks. |

## Learning the map

Here's the [opening picture](../README.md) with one change. Bright areas
now show where Einsteinbot got gravity **wrong**. Look at the bottom left.

[![Gravity error in game 57. Three bright spots cluster in the bottom left where the bot missed planets.](images/game-57-error.jpg)](images/viewer-57-error.jpg)

Even after 363 paths the bot had found only 19 of 24 planets. Many shots
repeated the same routes. A planet away from the action could stay hidden
for most of the game.

<details markdown="1">
<summary>How can I see this in my own games?</summary>

Start the [local server](usage.md#local-newtonwars-server) with
`sendplanets 1`. The server shares the real planets for comparison.
By default the bot still has to work them out from the shots.

Open the [inspector](map-inspector.md#layers) and switch from **Gravity
belief** to **Belief error**. Try the same spot near the start and end
of the round. The **Unseen planets** layer, when available, shows where
the bot suspects a planet might be hiding based on the paths so far.

</details>

### Two ways to find planets

The simplest approach is to simulate a shot on a guessed map and move the
planets until the flight matches. This can work on short, clean paths. On a long
shot a tiny error near launch can spoil every later comparison. Fitting
the pull along the observed path lets the bot reuse every bend without
repeating the flight. [Original comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/likelihood-value-probe.md#recommendation)
· [Derivation](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

A bot with default settings tries two approaches. The ordinary
estimator keeps adjusting the same map. The sparse solver starts over
every few shots in the opening. The challenge is deciding which map to
trust in time for the next shot.

```mermaid
flowchart TD
    P[Finished shots] --> A[Adjust the working map]
    P --> B[Start a fresh sketch]
    A --> C[Choose one map for this aim]
    B --> C
    C --> D[Try possible shots]
```

<details markdown="1">
<summary>How well did the two approaches work?</summary>

**Keep a map and improve it.** The ordinary estimator can spend each new
burst of compute refining the last result. It used to treat a string of
similar errors as independent evidence for another planet. Allowing for
smooth missing gravity reduced spurious planets from seven to two across
13 held-out worlds at 60 paths, though recall dipped at 16 and 32.
[Counts and tradeoff](benchmarks.md#estimator-planets-found) ·
[Ablation on the current build](benchmarks.md#what-the-correlated-error-model-contributes)

**Periodically start again.** Rebuilding with the ordinary solver cost too
much. The sparse solver asks a cheaper question. Which few new masses
explain the bends that shifting known planets can't? In the [offline
prototype](evidence-inverse.md), median explored gravity error at 15 paths
fell from 19.1% to 0.56% of the error from ignoring gravity on 26 layouts.
At 60 paths the ordinary fit had lower median explored error. The prototype
allowed diffuse mass. The live solver uses solid planets and smaller budgets.

**Keep both fits independent.** In [36 recorded layouts](late-mechanism.md)
at 128 or more paths, both fits found every centre on only eight layouts.
Ordinary had lower explored error on seven of those eight. Fresh sparse
won on 21 of all 36. Getting the right collection of planets and precisely
refining their positions are different skills.

</details>

<details markdown="1">
<summary>Why choose one map instead of combining them?</summary>

- [Averaging the forces](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/field-blend.md) made future flight predictions worse
  on nine of 12 layouts versus choosing one map. Two plausible curves can
  pass on opposite sides of a planet. Their average can run straight into it.
- [Restarting ordinary with sparse proposals](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/proposal.md) improved some fits
  but the extra comparison took time. On 281 historical requests the fresh
  map alone retained 94 hits after charging for delay, versus 71 with joint
  refinement and selection. These are replay opportunities.
- [Live play](benchmarks.md#live-policy-comparisons) settled the default.
  Start sparse alongside ordinary. Keep refining it throughout the round
  only when ordinary has one worker.

</details>

### When is a bend enough evidence?

Suppose a planet is missing far to the left. For a long stretch,
every shot bends a little farther left than predicted. A solver that
counts each dot as a fresh vote can become very confident in a phantom
planet that happens to explain just that stretch.

The ordinary estimator measures errors **before** learning from each
new path. It uses recent prediction errors to learn how big an unexplained
pull usually is and how far it tends to persist. An extra planet must
improve the fit enough to justify the extra freedom it gives the model.
At 60 paths, spurious finds fell from seven to two across 13
[held-out worlds](benchmarks.md#estimator-planets-found). The tradeoff
was missing more real planets at some earlier checkpoints.
[Noise and complexity penalties](estimator-and-targeting.md#3-likelihood-what-the-residuals-really-are)

### Keeping up with incoming shots

A busy corridor can contain thousands of nearly identical bends.
Ordinary discovery keeps the strongest two per 14-unit square and
uses at most 1,000. It updates that selection as shots arrive. After
2,000 paths on one [recorded map](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#long-round-compute),
preparing the same rows took a median 0.31 ms instead of 4.59 ms.

The other measurements still matter. A quick local update moves nearby
planets first. A slower pass revisits all the bends to refine the whole
map and estimate uncertainty. Incoming paths can interrupt that pass.
If the data changed, the next fit can start from the progress already
made. If interruptions keep coming, the full pass eventually gets
priority. [Scheduling rules](runtime-contracts.md#estimator-and-residual-field)

### Discovery under continuous arrivals

Trying three promising new planets sounds safer than trying one. Each
joint fit takes time, and another path can arrive before the comparison
finishes. Trying just the leader let discovery advance further.

<details markdown="1">
<summary>How much accuracy did that buy?</summary>

On 24
recorded layouts at 45 ms per path, mean explored error relative to flat
at path 160 fell from .491 to .194. Mean p90 publication lag rose from
47 to 101 ms. An [18-layout live check](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#one-candidate-in-live-play-and-recorded-timing)
left room for either a loss or a gain. This preceded the overlap fix.

</details>

### Stalls and the overlap barrier

A stalled fit can have very different causes. In one game, rounding a
radius made the initial map violate the solver's overlap limit by less
than .00002 units. Further fits couldn't even start. Since `e328c4a` the
solver keeps the legal starting map if it never evaluated a feasible
replacement. [Reconstruction](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#stalls-and-the-overlap-barrier)

A legal map can still contain a phantom planet. If a shot passed deep
inside one, the bot can use quiet time to refit with and without it.
Giving both versions the same chance to move protects real planets with
misplaced centres. Later fit improved in 22 of 23 accepted windows, all
from just three layouts. None of eight subsequent live trials published
a recovery map. [Removal test](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#rechecking-contradicted-planets)
· [Live frequency](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#live-recovery-under-load-on-jolly)

### Spawn positions as map evidence

A player appearing rules out nearby planet centres and limits possible
radii. Applying those restrictions to fog reduced mean squared error for
unseen pull **at spawns** by about 12% on 65 historical layouts and eight
separate layouts. Whole-map error changed by less than 0.1%. This improves
a local uncertainty estimate in the inspector. Default aiming does
not use fog to choose shots.
[Spawn study](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#spawn-positions-as-map-evidence)

## Aiming and firing

The bot can improve its aim even when the map stays incomplete.
It can use unexplained bends to correct a flight, or spend the time
between launches looking for another route.

### Correct the flight before discovering every planet

The ordinary fit used to simulate only known planets. Now it also estimates
the smooth pull they leave unexplained along observed paths and extends
it a short distance sideways. Median error after 40 ticks fell from .052
to .0053 units in a [held-out test](benchmarks.md#targeting). A more
elaborate [shared gravitational potential](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-potential.md) improved some
field estimates on sparse maps but lost 13 geometric hits across 558
requests, with zero median change per layout.

### Route reliability and wider search

The bot used to wait for map updates and then search. Now it explores
angles in the background, feeds promising routes into the ordinary
ranking and checks them against the current players. If the launch
point and map are unchanged, the bot can reuse a saved flight path.
With a revised map it has to simulate the shot again. The route still
has to earn its place alongside other shots. In eight six-player pairs
at energy rate 8, kills/min rose from 35.1 to 45.1.
[Timing and live games](benchmarks.md#live-targeting)

Searching more angles on demand cost time. A [wider search](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#route-reliability-and-wider-search)
gained a median .75 kills/min on eight layouts and lost 7.5 on the next
eight. Across all 16 the median was −.75. A better reason to search
again might be disagreement between maps. An [earlier sparse fit](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-multi.md)
agreed on the victim for 113 hits in 119 attempts. With disagreement only
26 of 75 hit. Vetoing all disagreement also threw away timely hits.

### Which hit should we take?

Imagine eight angles that all seem to hit. One grazes a planet, one
crosses unfamiliar territory, and one misses if we turn off the
correction for unexplained gravity. On ordinary maps a small trained
model can use those differences to reorder the shortlist. Sparse maps
lack the required noise estimate, so they keep the simpler ranking.

For a promising angle the bot can also ask how far the shot would pass
from the target's centre. Try a tiny change, measure how the crossing
moves, then estimate the angle that would put the shot through the
middle. The bot checks the rounded command with every player back in
the simulation. [Scoring and angular correction](estimator-and-targeting.md#6-aiming-on-an-imperfect-map)

A geometrically perfect hit can still be wasted. The bot avoids firing
twice at a player its own projectile should hit. It skips a hit if a
rival is predicted to arrive first. It also reconstructs scores to
recognize a leader worth extra points. The [bonus gets a partial weight](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#replaying-the-discount-across-versions)
because spending more time chasing points can cost kills.

In [recorded decisions](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#p9-results-2026-12-04)
the rival forecast cut wasted shots from 81 to 37. In two separate
[60-pair live comparisons](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#h2-results)
neither centring plus forecasts nor adding the learned ranking produced
a clear change in kills per minute.

### When speed costs time

![A slower shot can arrive first because the faster one has to wait for energy.](images/recharge.svg)

[Gravitoast](ceiling-gravitoast.md) took shorter successful flights on all
26 layouts of an earlier multiplayer study. But in [duels](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md),
165 of 606 recorded menus offered a shorter flight and only 14 arrived
sooner after recharge. Rewarding earlier arrival more gained a median
zero kills/min at two and four CPUs. Default Einsteinbot led Gravitoast
by a median 1.5 kills/min at both budgets in this 12-layout sample.

What if nothing looks like a hit? With less than 15 energy in the
search budget the bot waits. At 15 it can try a near miss, hoping the
map error works in its favour. This threshold applies to the budget
the search looks ahead to, so it can plan while recharging.

The first blind shot is different. With no map or trajectory coverage,
saving energy brings the next attempt forward. The [speed cap](benchmarks.md#live-policy-comparisons)
did exactly that. A slower projectile also finishes later, so the second
shot may still go out before the bot learns from the first.

Even once the map is known, paying extra energy for a marginal speed gain can
starve later kills. A flat linear penalty on launch velocity (`H1`) cut energy
per shot, but it also discouraged cheap, reliable `v <= 12` shots and left
live `kills/min` flat. Instead, Wave-2 (`197aeb6`) applies a **nonlinear
excess-speed hinge** of `2.0 ticks/energy` strictly above `v = 12`, turning it
off when the bot is imminently doomed (`own_doom >= 0.25`) or in the final
three seconds of a round — alongside a 16-slot ring-buffer eviction hazard
past 100 flight ticks and a soft `+200`-tick penalty for shots that would
arrive after the buzzer. In the [18-pair Jolly ablation](benchmarks.md#targeted-live-18-pair-ablation-on-jolly-c73af71-baseline),
that policy (`1C`) lifted `kills/launch` by +4.66 pp and `kills/min` by +4.83.
Permanent 16-slot ring-buffer eviction tracking (`eviction_rate`,
`kills_per_finished_launch`, `kills_per_100_energy` in `scripts/harness/metrics.py`,
`0cc2cd1`) later confirmed that `26–35%` of deliberate launches in `40–50 deaths/min`
lobbies are overwritten mid-air by repeat own-death debris bursts (10 slots/death) —
accounting for Gravitoast's higher raw `kills/shot` while Einsteinbot leads on
finished-launch yield (`0.867` vs `0.790`) — and [82 live pairs](benchmarks.md#16-slot-ring-buffer-eviction-audit-and-adaptive-survival-ablation-82-jolly-pairs)
verified that `197aeb6` already sits on the live Pareto ridge without extra adaptive
ring-survival complexity.

### Firing on time

Waiting for an energy reply before starting to aim costs a round trip
and a search. The client learns how quickly the server advances, tracks
energy step by step and can send an angle two steps early. The server
holds it until the shot is affordable. Before the clock is reliable,
the bot waits for confirmation.

The socket stays responsive during search. A player moving can invalidate
an aim, so the bot stops obsolete work and checks the live state again
before sending. These guards matter even for a player well away from
our path. Their new position might intercept a different projectile
that was about to kill our target.

In four alternating local pairs, the clock, energy tracking and removal
of the map wait together cut the median delay after a shot became
affordable from 42 game steps to one. Separately, cancelling stale aims
cut the 95th percentile of request-to-launch time for affordable shots
from 334 to 200 ms on eight layouts. [Live tests](benchmarks.md#live-targeting)

### Speeding up the inner loops

The same distance to a planet tells us whether a shot hit it and how
strongly it pulls. Computing both in one pass preserved all 324 decisions
on three maps and cut the slow end of [replay search time](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#long-round-compute)
from 270 to 247 ms at the 95th percentile.

The estimator skips checking a planet against a path if the disk can't
reach even the rectangle enclosing that path. When adjusting a planet's
horizontal position, vertical position and radius, it runs the three
calculations together so they share the same noise filter coefficients.
Across three synthetic worlds those two changes cut single-worker wall
time from [14.68 to 11.96 seconds](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#estimator-cpu-time)
with matching accuracy.

When building the correction grid, a planet can affect only some rows.
Skipping the rest cut [that step](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#residual-raster)
by 43% on seven Mac games and 53% on eight Linux games. The whole
estimator barely sped up. This is why we measure both the individual
calculation and the time until a useful shot.

### Keeping the game responsive

A decision needs the history the bot had when it started aiming.
Copying that history into each recording makes every new decision
more expensive than the last. A background writer stores each new
piece once. Each decision remembers how much of the history it saw,
even if a later decision finishes first. On [one recorded minute](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#december-runtime-measurements)
the database shrank from 30.73 to 10.04 MiB. All 4,410 records matched
after reconstruction.

A change of map makes the whole history obsolete. One player moving
usually means a respawn. Everyone moving in quick succession tells a
different story. In [recorded games](benchmarks.md#map-changes) the bot
caught all 294 later map changes with no false resets. Recognising the
scoreboard was harder. A lull in shots finishing fooled it into pausing
13 times, costing 6.7 seconds in total.

Remote servers can disconnect a client that sends too many bytes.
Einsteinbot tracks the allowance, reserves credit for predicted hits
and omits the speed when the server already has it. When credit runs low
it tries fewer decimal places, but only sends a shortened angle after
checking the shot again. [Wire rules](runtime-contracts.md#transport-recording-and-round-boundaries)
· [Rate-limit test](benchmarks.md#server-byte-budget)

### Where faster computation helped

A slow search changes the next few decisions. For three seconds after
a search takes at least 250 ms, the bot can start screening routes on
younger maps and let ordinary discovery run longer before forcing a
full refit. On one core this raised mean scoring from 40.7 to 43.4
kills/min across [18 paired layouts](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#measured-aim-pressure).
At half a core, searches sped up but the scoring change was inconclusive.

- **Rank cheaply, verify carefully.** On 173 mature decisions, ordering
  candidates with a faster integrator cut the 95th percentile of serial
  search from 445 to 75 ms. The server-style check still decides hits.
  [Replay](benchmarks.md#candidate-search-and-verification)
- **Measure once per worker.** Different processors preferred different
  gravity loops. Each worker tests 16 pairs of flights on maps with at
  least 12 planets. Adding gravity two planets at a time has to win by
  over 3% at least 12 times. Any disagreement keeps the original loop.
  The choice lasts across maps. Together with a change to the distance
  transform, this reduced replay CPU time from 43.57 to 40.44 s
  on seven Mac captures and barely changed it on three Jolly captures.
  All 1,251 menus and choices matched. [Calibration](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#choosing-a-gravity-loop)
- **Count launches too.** A second aiming worker finished 738 decisions
  instead of 658 across four games. Launches went from 251 to 240.
  More decisions were waits for projectiles already in flight.
  [Launch breakdown](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#what-happened-to-faster-decisions)

[What to test next](performance-ceilings.md) · [Research archive](research-archive.md#lessons-from-earlier-experiments)

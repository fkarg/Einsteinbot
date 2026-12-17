# Experiments and lessons

Use this guide to find out why a technique is in the bot, why another stayed a
prototype, or what a test could actually tell us. The linked reports carry the
workloads, builds, and caveats. Some commands in the dated logs belong to the
experiment's revision. For current tools, start with [Usage](usage.md#offline-tools).

See the [performance ceiling review](performance-ceilings.md) for the live map experiment, historical shot and energy analysis, Gravitoast comparison and limits of paired games.

## Learning the map

| Idea | What we learned |
|---|---|
| Fit sparse gravity sources from scratch in the opening | The [native trial](native-opening.md) gained a median 4.5 kills in the first 15 seconds on 12 fresh layouts at two CPUs. The full-game gain was less certain. [Available compute](native-pressure.md) affected when the ordinary map caught up. The [full-game comparison](whole.md) separates refinement from handoff timing. [Precision and discovery](late-mechanism.md) · [Overlap](overlap.md) · [Force blending](field-blend.md) · [Prediction before update](incoming.md) · [Late replay](pressure-late.md) |
| Seed ordinary estimation with a new sparse fit | In the [38-layout audit](proposal.md), accepting a sparse restart improved later trajectory prediction. Using sparse directly gave more hits after charging for the extra work. |
| Fit whole trajectories by simulation | Short simulated fits can be useful on clean simple worlds, but cost more and can amplify a small early error. The bot fits local bends along observed paths. [Likelihood comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/likelihood-value-probe.md#recommendation) |
| Count nearby samples as independent evidence | Smooth missing gravity made neighbouring errors move together. The old likelihood treated this as too many votes for extra planets. Correlated model error cut spurious finds, with a recall dip midway through the held-out replays. [Before and after](benchmarks.md#estimator-planets-found) |
| Rebuild the map from scratch as more paths arrive | Rebuilds sometimes found better maps, but interrupted the flow of fresh beliefs. A resumable search kept maps available under timed arrivals. Later audits under the new likelihood showed too little benefit for their cost and are off by default. [Resumable search and audit history](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md#results) |
| Start a planet candidate at an unexplained impact | Some contacts helped the estimator discover a planet earlier under a tight work budget. Extra layouts exposed losses in final recall and field accuracy. The option remains an offline prototype. [Contact experiment](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md#unmatched-contacts-as-birth-seeds) |
| Reuse the previous noise fit's starting point | The warm start saved compute but sometimes steered the planet search toward a worse field. A guard removed most of the time savings and still left accuracy losses, so the default kept its prior start. [Paired archive replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#noise-warm-start-across-the-disclosed-archive) |

## Aiming and firing

| Idea | What we learned |
|---|---|
| Spend more on speed in duels | Against [Gravitoast on 12 layouts](duel-speed.md), prioritizing earlier arrivals gave zero median gain at two and four CPUs. Of 165 shorter flights, only 14 arrived earlier after recharge. A [slower blind opener](duel-speed.md#slower-blind-openers) advanced the second shot by about two seconds with zero median change in kills/min. |
| Wait for a better map before aiming | A staged wait reduced delays against a fixed wait. Both policies are historical. The live bot starts with the latest published belief for the round and lets the estimator work in parallel. [Staged wait trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#historical-map-wait-experiments) · [Current dispatch contract](runtime-contracts.md#aim-dispatch-and-background-work) |
| Build routes before energy arrives | Background proposals can help, but giving a prepared hit a separate shortcut changed which shots won. Using wave candidates inside ordinary search retained its ranking and improved kills/min in the rate-8 six-player panel. [Policy comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#why-ordinary-and-prepared-wave-targeting-play-differently) · [Paired games](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave) |
| Skip the slower full search when a shortlist finds nothing | The gate saved many exact integrations in replay. In paired games it showed no clear improvement in launch timing or strength, so full fallback stayed. [Exact fallback pilot](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#exact-targeting-fallback) |
| Re-aim every time an opponent launches | The pilot cancelled far more work and showed no clear strength gain. A selective version found very few viable replacements in the archive. [Blanket trigger](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#opponent-launch-re-aim) · [Selective trigger](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#selective-replacement-on-an-opponent-launch) |
| Veto a queued shot using a fresher map | New beliefs often gave a better prediction for the same shot. Even a veto requiring two successive predictions of a miss would have blocked real kills in the fresh layouts. [Fresh-belief trace and shadow test](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#fresh-belief-before-the-send) |
| Spend energy to learn the field | Probe paths often improved field estimates near the path. On the observed probe sample they did not change replayed shot outcomes, and opening speed-3 probes lost kills in a small live screen. [Value of a public trajectory](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#marginal-value-of-a-public-trajectory) · [Opening probe trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen) |
| Poll sooner for energy confirmation | Shorter waits helped in some layouts. In the byte-accounted canary it reduced some held-shot delays, but the improvement across layouts missed the all-launch timing target. The existing cadence stayed. [Byte-accounted canary](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#december-9-confirmation-poll-canary-with-referee-byte-accounting) |
| Move the coarse screen to the GPU | Kernel timings alone missed the cost of staging and reading results back. The measured CPU screen remained faster in the opening batches tested on M4. [GPU trials](benchmarks.md#gpu-screening-experiments) |

## Estimator CPU time

The estimator skips the interior penalty scan when the planet cannot reach the
bounding box of a path’s tick segments. It also filters three derivative columns
per axis together, sharing the filter coefficients and keeping separate states.

We compared release builds of `devtool` on arm64 macOS. Each cell sums three
independent synthetic worlds (seeds 7001–7003), with one run per world and build.
We alternated build order and ran each replay separately.

| Workers | Wall seconds before (`3332b0a`) | Wall seconds after (`cb06497`) | CPU seconds before | CPU seconds after |
|---:|---:|---:|---:|---:|
| 1 | 14.68 | 11.96 | 14.68 | 11.94 |
| 2 | 9.89 | 8.18 | 15.03 | 12.36 |
| 4 | 7.38 | 6.20 | 16.51 | 13.53 |

Run `devtool eval --mode estimator --world synth:7001:24 --paths 32 --threads 1 --no-cache`
with each seed and worker count. All nine pairs matched on reported accuracy and
evaluation counts. Worker count limits estimator parallelism. These replays let
each fit finish and do not measure live targeting contention on a pinned core
or kills per minute.

### Residual raster

When spreading the residual correction, skip planets whose padded disks
cannot reach the current row. Test the remaining cells with the original
distance formula inside each disk’s bounding box. No change to grid spacing,
smoothing, or search budgets.

We timed both versions of `spread` in one release build against `07fd8d6`,
alternating order on identical smoothed rows from `devtool aim-pool-data`.
The main and short-range grids and main peak magnitude compared equal on
every rebuild. Multiple decisions can reuse a belief.

| Host | Independent games | Rebuilds | Total raster wall time before → after |
|---|---:|---:|---:|
| arm64 macOS, captures 79–85 | 7 | 454 | 854 → 487 ms |
| Jolly, rate 8 baseline captures from the re-aim pilot | 8 | 1,208 | 6,855 → 3,218 ms |

Jolly ran one replay per pinned core concurrently. These totals measure
reconstruction at recorded decisions. Live estimation can publish several
times between decisions or reuse a publication across aims.

Repeating the 32-path synthetic comparison above on macOS gave 11.68 → 11.64,
12.46 → 12.30 and 14.44 → 14.44 estimator CPU seconds with one, two and four
workers respectively. All nine pairs matched on checkpoint accuracy and
evaluation counts. One pass per build gives little evidence of spare CPU
for a larger search. We did not measure live scoring here.

### Distance transform

The estimator finds the nearest possible planet centre by searching each row,
then combining rows. A row with no possible centres cannot win at any point.
Skipping those rows in both passes preserves the original grid coordinates
and tie order.

In an instrumented release build, alternating the old and new transforms on
the same input preserved every nearest-node index. Across the 716 calls for
synthetic seeds 7001–7003 (32 paths), total transform time fell from 187 to
161 ms on arm64 macOS and 228 to 203 ms on Jolly. Reconstructing decisions
in captures 79, 82 and 85 on macOS took 98 → 68 ms for 201 transforms.

The effect on the whole estimator was small. Against `e3379be`, all nine
settled replay pairs matched on accuracy and evaluation count. The standard
40-world paced panel (two workers, 32 paths at 85 ms, two repeats per build)
had a median paired change of −0.03 ms CPU per path (95% bootstrap interval
−1.02 to +0.79). Median time to sustained half-flat error changed by −0.48 ms
(−1.55 to +1.01). No layout moved by over 100 ms. Time-averaged explored
RMSE relative to flat changed by +0.00031 (−0.00028 to +0.00080).

### Choosing a gravity loop

Computing two planet contributions together while adding them in server
order cut CPU by 6.4% on seven Mac captures with heuristic ranking. Batches
of four gave no benefit. Always using pairs with model ranking on eight
different Jolly captures increased CPU by 0.8%. These workloads differ, so
the results alone cannot identify the cause of the difference.

We compared release builds of `devtool aim-pool-data --ranker model` against
`e3379be`, including both the distance transform change and the
[per-worker selector](runtime-contracts.md#target-selection-and-shot-verification).
Each capture ran in a fresh process with one Rayon worker. We alternated
build order. All exported values except timings matched.

| Host and workload | Menus | Process CPU seconds before → after | Paired loop selected |
|---|---:|---:|---:|
| arm64 macOS, captures 79–85, rate 4 | 808 | 43.57 → 40.44 | 7 of 7 |
| Jolly, first three baseline games of the re-aim pilot, rate 8, one pinned core | 443 | 76.80 → 76.32 | 2 of 3 |

The selector counts came from instrumented builds, in a separate run on
macOS. These are replay costs including calibration and export. The Jolly
difference is too small to establish a speedup. The live rate-4 games below
used the original loop throughout.

### Rate 4 on two and four cores

Release builds on Jolly compared one change at a time with `e3379be`.
Each pair played a 60-second round at energy rate 4 on the same planets,
initial spawns and seat. Three unchanged Einsteinbots shared two other
physical cores per game. The two-core trials ran two pairs concurrently.
The four-core trials ran one pair at a time.

| Change | Focal cores | Layouts | Baseline → variant kills/min | Paired differences |
|---|---:|---|---:|---|
| Wait ×1.5, flight ×0.5 in the score | 2 | 491380–83 | 35.0 → 32.0 | +4, −15, +3, −4 |
| Same weights | 4 | 491380–82 | 39.7 → 49.7 | +4, +27, −1 |
| Same weights, fresh seats | 4 | 491501–04 | 41.0 → 40.5 | +1, +8, −8, −3 |
| Disable aim pressure | 2 | 491380–83 | 41.0 → 27.5 | −16, −16, −14, −8 |
| Disable aim pressure | 4 | 491380–82 | 35.0 → 50.7 | +19, +24, +4 |
| Second targeting worker, keep both estimator workers | 4 | 491466–69 | 35.5 → 35.5 | −3, −12, −4, +19 |

These 22 pairs cover 12 independent layouts. The first four seeds all drew
seat 3. Each fresh four-layout panel used every seat once. We excluded an
initial build that also changed race timing and replaced two scheduling
pairs that overlapped other work on the opponents’ cores.

Keep equal weights. The fresh panel launched 75.25 → 80 shots/min but
kills per launch fell from 0.549 to 0.503. Earlier offline rankings had
held future observations and opponent movements fixed.

Keep the adaptive thresholds. Disabling them held shortlisting at 96 paths
and the forced refit interval at eight. The four-core score gap is hard to
attribute to the change. The fixed build led on every layout before the
first recorded search of at least 250 ms in either game. One adaptive game
had no such search. The two-core results favour adaptation on these layouts,
but even repeated baseline games on the same seeds varied substantially.

The extra targeting worker cut mean aim time from 60.6 to 40.7 ms and the
mean of per-game p95s from 150 to 94 ms, including discarded aims. The focal
process averaged 1.81 → 1.90 cores during play. Mean pending paths at
decisions with beliefs rose from 3.03 to 3.32. The faster search did not
produce more kills overall, so the worker allocation stays unchanged.

### CPU limits in live games

The same three synthetic worlds took 17.60 CPU seconds to fit on Jolly
(Ryzen 9 9950X3D, Linux, one pinned worker) before the change and 15.04 after
it. Both builds agreed on evaluation counts, accuracy and targeting results
(`--mode both --situations 8`). The optimized build took 11.33 CPU seconds on
Caeli (M4, macOS) in the same trial. The two platforms performed slightly
different numbers of evaluations, so compare builds within each platform.

On Jolly we also ran the two release builds against three sample bots at rate
8. Each pair used the same 24 planets, initial spawns and random focal seat for
one 60-second round. The bots had dedicated physical cores with unused SMT
siblings. Servers and sample bots ran on separate cores. The half-core trial
limited each focal process to 5 ms every 10 ms on one core.

| CPU budget | Baseline kills/min | Optimized kills/min | Paired difference (95% t interval) |
|---|---:|---:|---:|
| Half | 17.0 | 19.2 | +2.2 (−2.5 to +6.8) |
| One | 33.0 | 44.0 | +11.0 (+0.6 to +21.4) |
| Two | 41.3 | 47.0 | +5.7 (−10.2 to +21.5) |
| Four | 46.0 | 50.7 | +4.7 (−3.4 to +12.7) |

All four pilot rows reuse the same six seeds (482130–482135). We repeated
the one-core comparison on 18 fresh seeds (482240–482257). The optimized
build scored more on 15 layouts, with 708 kills versus 598 over 18 minutes
per build. That is **39.3 versus 33.2 kills/min** (paired difference +6.11,
95% t interval +2.94 to +9.28). Both used about 54 CPU seconds per round.
Mean pending paths at decision time went from 1.70 to 1.79 (difference
+0.09, interval −0.08 to +0.26).

The one-minute host load ranged from 1.7 to 9.7 for the whole-core pilots,
4.0 to 13.5 for the half-core and priority trials, and 10.4 to 18.9 for
confirmation. All rounds took 59.99–60.00 seconds rounded to hundredths.
Compare builds within a CPU budget. The trials used different core groups
and concurrency, and the sample opponents do not represent a tournament lobby.

Lowering just the estimator thread’s Linux priority (nice +10) on one core
reduced mean aim time from 164 to 110 ms on the optimized build. The mean
number of pending paths at decision time rose from 1.84 to 2.08. Scoring
went from 41.2 to 37.0 kills/min on the six pilot seeds (paired difference
−4.2, 95% t interval −11.0 to +2.7). We kept normal scheduling.

### Measured aim pressure

Live clients share a [three-second pressure signal](runtime-contracts.md#aim-dispatch-and-background-work)
after a search takes at least 250 ms. During the opening this lets targeting
screen candidates from 16 fitted paths and gives the estimator more chances
to find missing planets before a forced full refit. Exact hit verification,
full fallback and local fitting still run. Once the map has 96 paths both
schedules use the same targeting screen. Larger pools can still lend a worker
to targeting when the estimator has caught up and aims queue.

We compared release builds `cb06497` and `d32cf12` on Jolly with the same
rate-8 setup above. Both budgets used the **same 18 layouts** (483000–483017).
We matched planets, initial spawns and seat within each pair. The one-minute
load ranged from 1.9 to 18.2. Aim times average per-game means for decisions
with a map belief. Intervals are paired 95% t intervals for kills/min.

| CPU budget | Kills/min before → after | Difference | Mean aim (ms) | Kills/min in first 20 s |
|---|---:|---:|---:|---:|
| Half | 21.44 → 23.00 | +1.56 (−2.76 to +5.87) | 333 → 280 | 13.00 → 17.00 |
| One | 40.72 → 43.39 | +2.67 (+0.45 to +4.88) | 192 → 171 | 21.17 → 24.33 |

Most of the aim savings came in the first 20 seconds. Mean aim time fell
from 464 to 242 ms at half a core and from 222 to 148 ms on one core. Later
it changed from 286 to 297 ms and 183 to 178 ms respectively. The share of
opening decisions with covariance on the published map dropped from 29% to
23% and from 35% to 30%. These are per-game averages over decisions with a
belief, grouped by the time the decision was recorded.

The median per-game 95th percentile across all recorded aims fell from 789
to 725 ms at half a core and from 423 to 382 ms on one core. The bot used
roughly the same CPU time. The targeting worker used about one CPU second
less per round at each budget.

We scored the inferred planets against referee truth offline at the last
decision before each checkpoint. At half a core, median explored field RMSE
relative to a flat field fell from 0.475 to 0.395 at 20 seconds and from
0.457 to 0.415 at 60 seconds. On one core it fell from 0.105 to 0.033 at
20 seconds and finished near 0.0002 in both builds. The worst two one-core
games averaged 0.34 → 0.58 at 40 seconds and 0.60 → 0.34 at 60 seconds.
Each game explores its own cells, so these live scores include changes in
play. On a separate 40-world paced replay with identical arrivals, extending
the refit interval alone improved time-averaged explored error by at least
0.005 on 12 worlds and worsened it by that much on two.

A separate two-core pilot (483200–483205) went from 42.3 to 37.2 kills/min
(95% interval for the difference −13.8 to +3.4). This leaves a possible
regression unresolved. A follow-up had a port conflict and is excluded.

#### Work we tried dropping

Stopping background estimation at 96 paths cost map accuracy in a six-layout
half-core pilot. On 18 different one-core layouts, parking optional estimation
after 96 paths only when residuals were low also showed no strength gain
(37.1 → 36.4 kills/min). Delaying background route proposals until 48 paths
showed no improvement in the pilot. We retained both kinds of background work.

On top of the adaptive build, excluding debris from opponent forecasts at
half a core saved 9 ms per aim on average, with an interval spanning zero.
Scoring changed from 25.4 to 22.9 kills/min (18 layouts, 483100–483117).
Excluding debris from estimation on the first 12 of those layouts reduced
the average fitted path count from 393 to 186. Mean final planet recall
within two units rose from 19.7 to 22.2 of 24, but aims took 15 ms longer.
The scoring change was +2.7 kills/min (95% interval −3.7 to +9.1).
The bot still used about 28 CPU seconds in a minute. A smaller path count
does not measure available CPU time.

## Mixed-field rate-4 pilots

On Jolly, each paired game had a release focal build against Gravitoast
[`7aecdfe`](https://github.com/Xyz00777/Gravitoast/tree/7aecdfee2b3bf6685191ab0933b5a42181f46247),
current Einsteinbot `0eab3da` and earlier Einsteinbot `e3379be`. Each bot had
two physical cores and a 16-byte/s refill cap. The server hid all 24 planets.
The [mixed preset](usage.md#paired-games-on-jolly) ran two games concurrently.
Each trial used four fresh 60-second layouts with one pair per focal seat.
Planet and initial spawn fingerprints matched within each pair.

| Change from `0eab3da` | Seeds | Kills/min, control → trial | Points/min | Trial minus control kills by seed |
|---|---|---:|---:|---|
| Expand after a disagreement | 512023–25, 512029 | 45.50 → 39.75 | 51.25 → 48.75 | −1, −5, −7, −10 |
| Bounty weight 1 → 0.6 | 512065–68 | 39.25 → 46.25 | 48.50 → 55.75 | +7, +4, +7, +10 |
| Same discount, fresh layouts | 512079–82 | 35.50 → 36.00 | 44.50 → 45.00 | −14, +14, +11, −9 |

The mean end-of-game one-minute loads were 10.37, 9.67 and 9.15 respectively.
Across the eight discount pairs the gain was 3.75 kills/min (paired 95% t
interval −4.58 to +12.08) and 3.88 points/min (−4.19 to +11.94). Reweighting
safe candidates among the recorded top five where the original winner's victim
could be reproduced changed the victim on 6/690 and 10/599 decisions. This
misses changes to the shortlist itself. The trial changed
only `TargetingSettings::default().bounty_value`. To replay the former baseline use
`devtool eval --mode targeting --config full.json` with
`{"targeting":{"bounty_value":1.0}}`.

Treat these as screens. Two identical builds differed by 11 kills/min
on seed 512008 over two rounds. Seed 512022 overlapped the second identical-build
pair (512009) on the same cores. We replaced it with 512029 in the same seat.

The expansion build rechecked the first eight candidates’ centred winner with
the 150-unit residual correction when available. If it terminated differently
from the predicted victim (excluding the sample limit), it checked the rest of
the top 32, keeping the original as fallback. Of 12 logged comparisons, two
changed the command, both in the same game. Both were sent. Timing and divergent
play make the other three losses hard to interpret.

A separate Caeli replay of 1,716 predicted hits from the identical-build and
expansion games scored centred choices against rounded referee planets with
players fixed. The replay reconstructed decisions without live wave proposals.
Among the first eight ranked safe hits, 51 choices with a contact flag or a
residual disagreement had a clear alternative within 15 extra ticks of wait
plus flight. We allowed unavailable residual checks. Both the original and the
first clear alternative hit 22 times, with 16 each after excluding races lost
in the recorded game. Uniform choice among all distinct alternatives in that
window also averaged 22 hits. These are repeated decisions across eight layouts.
The evidence gives little reason to widen the search or veto a flagged route.

### Replaying the discount across versions

Repeat seeds 512079–82 gave +15, +4, −12 and −1 kills/min. Averaging
repeats within each layout gives +1 on those four layouts and +4 including
the original four that motivated the test (median +5.5, sample variance
27.5, SD 5.24, SE 1.85). The worst layout averaged −5. The first four
are a screening sample.

The earlier Gravitoast build lacked the upstream native CPU flags. In a
separate test with those flags on seeds 512095–98, each layout had one
discount pair and one identical-build pair. All four games on a layout
had the same planets, initial spawns and focal seat. Pair order alternated.
Each pair ran concurrently on separate physical cores.

| Trial minus paired control | Kills/min by seed | Mean | Median | Sample variance | SD | SE | Points/min |
|---|---|---:|---:|---:|---:|---:|---:|
| Weight 0.6 | −7, −8, +9, −6 | −3 | −6.5 | 64.7 | 8.04 | 4.02 | −5.5 |
| Weight 1 again | 0, +12, +8, −9 | +2.75 | +4 | 86.2 | 9.29 | 4.64 | +1.5 |

The discount cost 0.19 extra energy per shot. Comparing it to the mean of
all three weight-1 runs per layout instead gives +1.75 kills/min (SE 2.53)
and −0.67 points/min. The sign depends on which controls we use. Only
8 of 661 reproducible top-five decisions changed victim. The provisional
default is now 0.6 to favor earlier hits. The effect on live kills/min
remains uncertain. Track energy per shot and launch frequency together.

To compare historical heuristic menus, export one file per capture map
and pass files from the same database together. The first usable capture
of each distinct planet layout counts once.

```sh
devtool aim-rank-data 80:0 > /tmp/aim-80.json
python3 scripts/harness/bounty_replay.py --weight 0.6 --min-flight 60 /tmp/aim-80.json
```

The scorer rejects incompatible scores, model-ranked menus and missing
winner labels. It compares immediate shots against disclosed planets with
players fixed. The extra `wasted` label checks recorded repositions up to
the simulated impact using the measured step rate and launch latency.
It excludes kills from our own shots begun after the decision. Missing
rates exclude that pair from the timing comparison. Nominal points use
the bounty recorded at decision time.

On Caeli, captures 80–84, 86–87, 89–96, 98, 183 and 185–187 covered 20
layouts from five builds. Of 5,562 menus, 5,190 were comparable. At
weight 1, 4,528 hit the intended player and 3,752 also arrived before a
recorded reposition. All deltas below are totals relative to weight 1.

| Weight | Minimum original flight (ticks) | Changed | Fixed hits Δ | Hits before reposition Δ | Nominal points Δ | Launch energy Δ |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 0 | 458 | +8 | +131 | −107 | +434 |
| 0.3 | 0 | 305 | +7 | +97 | −52 | +437 |
| 0.6 | 0 | 158 | +7 | +64 | −4 | +353 |
| 0.8 | 0 | 72 | +4 | +33 | +6 | +218 |
| 1.2 | 0 | 48 | −1 | −15 | +9 | −130 |
| 0.6 | 45 | 119 | +6 | +55 | +11 | +309 |
| 0.6 | 60 | 56 | +2 | +29 | +14 | +127 |
| 0.6 | 75 | 29 | +2 | +14 | +6 | +67 |

At 0.6, 17 layouts gained and three tied, with 45 of 64 net gains from
one revision (`a9f3876`). The flight thresholds were explored after
seeing the aggregate results. These menus include unfired decisions and
overlap the ranker's training data. They isolate one choice without
simulating subsequent energy, other players' reactions or changed scores.

A second, temporary release replay ran both full model searches on
3,498 comparable decisions from the 32 Jolly discount and identical-build
games above (12 layouts, excluding the repeat of 512079–82). It used the
captured energy plus one second at rate 4, reconstructed beliefs and
rounded referee planets for scoring only, without live wave proposals.
Restore the recorded player ledger when replaying hidden maps in isolation.
The initial events-only reconstruction missed the boundary and gave every
victim an unknown bounty. We discarded it.

Weight 0.6 changed 22 controls and 18 victims, gaining five static hits
and nine after timing (six layouts gained, six tied), costing 23 energy.
Limiting the change to baseline flights of at least 45 ticks kept all nine
gains but cost 32 energy. A 60-tick threshold kept seven and cost 31.
The flight threshold did not save energy here.

### Gravitoast and worker allocation

The older Jolly campaign used Gravitoast `1e92d73`. On Jolly, the
upstream `7aecdfe` native release on loopback and a temporary build forcing
its remote energy policy both had a 16-byte/s cap. In four rate-4 pairs
(512084–87) the remote policy changed Gravitoast kills/min from 23.25 to
27.50 (−5, +3, +9, +10), energy polls from 251 to 69 and CPU seconds from
12.65 to 21.16 per minute. Launches barely moved (43.25 to 42.50).
The two policies averaged 1 and 1.5 launches below speed 10, versus 34
for Bohr. See the upstream [strategy](https://github.com/Xyz00777/Gravitoast/blob/7aecdfee2b3bf6685191ab0933b5a42181f46247/src/strategy.rs)
for the speed floor. Keep the unmodified native build as the reference.
This comparison isolates a policy on loopback. It cannot measure network
latency or the independent effect of native compilation.

On Caeli, a temporary paced release replay at `c374c0e` shared real map
updates and targeting workers across recorded requests. It omitted transport,
log writes, live wave proposals and cancellations. With five clients
(captures 79–80, 142 requests, 402 incoming paths), switching from two
estimator workers and one aiming worker to one estimator and two aiming
workers reduced p95 aim latency from 293 to 189 ms but raised maximum
publication lag from 98 to 282 ms. Keeping two of each gave 183 ms and
109 ms respectively. Mean explored field RMSE relative to a zero-gravity
prediction was 0.150, 0.188 and 0.148. The replay used rate 4 in place
of roughly 5. On capture 90 (eight clients), adding an aiming worker cut
p95 from 256 to 150 ms, leaving 12 paths pending instead of zero.
One solo replay of capture 187 diverged despite no pending paths. The
relative error jumped from 0.017 to 3.116. A reversed-order repeat and
four further runs did not reproduce it. The cause remains unknown.

We then tested one versus two aiming workers with two estimator workers
in live four-core Jolly games. The temporary release changed only the
four-core split in `live_compute_workers` at `0eab3da`. We ran each
45-second game separately on the same cores, alternating order across
seeds 512105–08. The three references had two physical cores each, with
native Gravitoast. All planet and initial spawn fingerprints matched.

| Per-game averages | One aiming worker | Two |
|---|---:|---:|
| p95 search plus aim queue (ms) | 178 | 99 |
| Discarded share of completed and discarded aims | 25.2% | 20.2% |
| p95 consecutive energy request to reply (ms) | 37.25 | 37.50 |
| Mean pending paths at decision | 3.25 | 3.17 |
| CPU seconds | 83 | 84 |
| Shots/min | 83.7 | 80.0 |
| Kills/min | 43.3 | 38.0 |

Sampling published physical fields at decisions at least 800 ms apart,
explored RMSE relative to flat averaged 0.183 versus 0.193 at 2–15 s
and 0.0126 versus 0.0029 thereafter. The final samples averaged 0.00027
and 0.00026. Both arms had transient errors and saw different paths.
Latency improved on every layout. Kills/min changed by −14.7, −10.7,
−4 and +8 (mean −5.33, median −7.33, variance 98.4, SD 9.92, SE 4.96).
Keep the current split. Check how often faster aims are actually sent
before spending the saved time on more search.

### Predicting the bounty at impact

The server's BEST rule clears a bounty on death and refreshes the set of
leaders whenever the remaining time is divisible by 64 ticks. Einsteinbot
recomputes leaders after each kill. This affects both the points it credits
and the bonus it expects for its next kill.

Run `python3 scripts/harness/bounties.py --matches RUN/p*/server.log` on
complete 60 Hz games with adjacent focal captures. Without `--matches` it
checks just the referee history. The scheduled reconstruction uses each death
to infer the award. The forecast keeps the current bounty if impact precedes
the next refresh. Otherwise it projects the current standings to that refresh,
assuming no intervening kills. Estimated arrival uses recorded wait and flight
plus four launch ticks. The client replay infers deaths from shot endpoints and
respawns, with step zero ending one tick after the recorded map start.

We matched a fired velocity and angle to the first corresponding finish, then
required a unique referee kill of the predicted victim within 8 ms. This
selects successful shots and can misattribute reused controls. It measures
bonus prediction on those kills and says little about routes lost in races.

| Panel | Matched kills | Recorded errors | Freeze referee bounty at decision | Forecast from referee history | Forecast from client events |
|---|---:|---:|---:|---:|---:|
| Identical builds and expansion | 597 | 57 | 78 | 25 | 25 |
| Bounty weight pilot | 312 | 34 | 45 | 11 | 11 |
| Fresh discount layouts | 256 | 23 | 43 | 11 | 11 |

Across the 32 rounds (16 layouts) the periodic rule reproduced all 4,557
non-self kill awards. Recomputing the leader after each event with inferred
scores disagreed 565 times. The recorded client events reproduced the
referee's killer and victim sequence in every round.

Only four second maps supplied a learned duration, rounded to the nearest
second. Client forecasts made 7 errors there versus 16 recorded on 141 kills.
The remaining maps assumed a 60-second round. On the first panel, sweeping
all 64 offsets of the referee refresh schedule averaged 57.7 errors. Getting
the phase right matters. Check the client clock under realistic network delay
and measure how many choices actually change before testing a live forecast.

A sensitivity check delayed each inferred death independently by a uniform
integer from zero to N ticks while preserving event order, keeping the
original decisions, clock and award labels fixed. On the first 909 matches,
32 draws per setting averaged 55, 62, 69 and 83 errors for N = 1, 2, 4 and 8.
The undelayed forecast made 36 errors against 91 recorded. This isolates
stale observations without simulating network transport or changed play.

The extended Jolly archive covered 244 distinct layouts in 164 runs.
We kept complete games with matching client and referee death sequences
and checked the scoring rule. Among 9,140 matched kills the recorded
prediction was wrong 250 times. The client forecast made 146 errors.
On 2,313 matches with a learned duration it reduced errors from 39 to 19.
On the other 6,827 it reduced errors from 211 to 127 assuming 60 seconds,
but on 165-second rounds that guess made 19 errors versus 13 recorded.

For unknown durations, `--matches` also reports `unknown_*`. It gives
equal weight to all 16 possible refresh phases for whole seconds at 60 Hz,
with separate scores for each and ties retaining the recorded decision.
That made 164 errors. The fractional vote's mean squared error was 0.0167,
versus 0.0186 for the binary 60-second guess. These weights are uncalibrated.

On 512095–98 the forecast assuming 60 seconds made 23 errors versus 72
recorded on 574 matched kills. Including misses, we checked the scheduled
bonus at nominal arrival for 875 launches whose targets had not already
moved. Errors fell from 97 to 34. We used the actual death time for a
matching own kill within five ticks of expected arrival. This diagnostic
uses recorded play after dispatch to label the forecast.

We also tested the forecast in a temporary model replay on those same
four layouts. We supplied the client forecast at the hit ranking step,
leaving the earlier search screen unchanged. The baseline reproduced
all 1,726 previous model choices. The forecast changed 39 controls and
17 victims. Three hits gained and three lost after accounting for timing.
It saved 38 energy and gained 17 estimated points (+5, +6, +4, +2 by
layout) using the recorded referee bonus at simulated arrival. Shifting
only that bonus lookup by −8, −4, −1, +1, +4 and +8 ticks gave gains
of 7–18 points. This holds the subsequent game fixed, including kills
that could disappear under a different choice. The case for better
bonus prediction is stronger than the case for more kills/min.

### What happened to faster decisions?

The [launch conversion script](../scripts/harness/launch_conversion.py)
counts each stage in scored play. On 512105–08 the second aiming worker
cut mean request-to-launch time after the opening from 159 to 136 ms.
Every layout improved (paired mean −22.5 ms, median −25.4, SD 12.3,
SE 6.17). Opening requests can include several seconds of pre-game pause.

| Across four games | One aiming worker | Two |
|---|---:|---:|
| Completed decisions | 658 | 738 |
| Waiting for our pending hit | 28 | 68 |
| All hits doomed | 50 | 90 |
| Low energy | 326 | 337 |
| Selected commands | 254 | 243 |
| Launches | 251 | 240 |

Both kinds of wait for a predicted kill increased on every layout.
Counts do not measure time spent waiting. More searches while the same
shots are pending can inflate them. On the separate 512095–98 discount
games, relative to all three controls per layout, 0.6 gained 3.89 percentage
points in kills per launch (SE 1.84) but lost 2.75 launches/min (SE 2.37).
Low-energy waits increased on all four layouts.

### Can idle targeting workers help the estimator?

Across 32 distinct recent control layouts, 744.6 of 1,779.9 seconds fell
between a completed wait (low energy, a pending hit or doomed targets)
and the next recorded aim request or round end. Only 64.9 seconds combined
unmatched contacts with zero queued paths at dispatch. Excluding recent
slow aims and stopping at the first new projectile finish since dispatch
left 24.8 seconds (1.39% of play, median 0.99% per layout), including 90
windows of at least 50 ms. Unlogged cancellations, other CPU work and
unknown remaining search budgets make these approximate opportunities.
Recovery can also run while targeting is active on its own workers.
Counting all completed aim requests with no pending paths, unmatched
contacts and no recent slow aim at dispatch, then taking the longest
interval before each distinct next finish or round end, gave 216 windows.
Only 24 lasted at least 500 ms and four lasted a second. These intervals
also include time that ordinary estimator work may still need.

With the same roster, belief version and integer energy after a wait,
222 of 223 consecutive completed decisions waited again. They consumed
9.78 seconds of search time. The exception fired after a projectile
finished. Reusing geometric candidates while checking updated race and
energy information is safer than skipping requests. None of 473 completed
placement-triggered decisions had prepared routes ready, and no respawn
among 1,052 repeated a known position. Caching by earlier launch position
looks unpromising.

### Recovery after ingesting the available paths

A temporary release replay of capture 187 stopped after 165 paths. Giving
the estimator one step per eight events exhausted its work budget with
13 planets, 28 unmatched contacts and explored RMSE/flat of 0.498.
Increasing the allowance from six to 64 slices allowed 28 steps, found
23 planets, cleared all unmatched contacts and reached 0.00468 at a cost
of 6.47 versus 1.15 seconds. Six lighter batching schedules found all 24.
This demonstrates a budget failure. The original 3.116 outlier remains
unexplained.

We then tested continuing the existing search after the normal six slices
and full refit. Two concurrent release replays with two estimator threads
each ingested eight events per batch and ran one ordinary step per batch.
Arrivals stopped after the batch containing path 165. We scored the same
state after ordinary settlement and again with up to 24 extra attempts.
The 20 distinct disclosed layouts were captures 80–84, 86–87, 89–96, 98,
183 and 185–187. The score uses the fitted planets without residual correction.

| Mean per layout | Ordinary | After recovery |
|---|---:|---:|
| Explored vector RMSE / flat | 0.500 | 0.039 |
| Unexplored vector RMSE | 0.445 | 0.111 |
| Whole-field vector RMSE | 0.398 | 0.084 |
| Centres within two units | 12.05 | 22.60 |
| Unmatched contacts | 38.0 | 0.4 |
| Wall seconds spent stepping after arrivals | 0.71 | 4.33 |
| Process CPU seconds after arrivals | 1.14 | 7.21 |

Explored error fell on all 20 layouts. The paired change averaged −0.461
(SD 0.106), median −0.479 (95% layout bootstrap −0.526 to −0.421).
Worst final error fell from 0.673 to 0.098. The mean extra work was 11.3
attempts, maximum 19. On 187, discovery stopped with zero unmatched
contacts at 0.027 and 22 localised centres. Continuing without a contact
gate can improve further on that layout.

At 500 ms beyond ordinary settlement the last completed refits improved
all 20 layouts in this run. A second run with removal disabled and some
concurrent compilation improved 18, tied one and worsened one. On 89 the
first update lost a localised centre and increased error by 0.021 before
the next refit improved on the original at 501 ms. Both runs improved
all 20 by one second. Shorter gaps and new arrivals can interrupt this
process, so the final accuracy is a stress result, not a live expectation.

### What timed openings measure

The release comparison with `9cb828c` used the standard 40-layout paced
opening (32 paths, 85 ms apart, six estimator threads, two interleaved
repeats). The initial recovery build checked the polished map for removal.
The only layout with a mean shift over 100 ms was synthetic seed 36009,
+173 ms from one slow repeat (538 and 883 ms versus 537 and 537 ms).
This version of `schedule` omitted player positions. That suppresses
surface contacts, so these results only check overhead and timing noise.
An instrumented repeat confirmed zero extra discovery attempts on all
40 openings.

| Paired change | Mean | Median [95% layout bootstrap] | Wilcoxon p | Wins/losses/ties |
|---|---:|---:|---:|---:|
| Sustained threshold, ms (±10) | +4.93 | −0.13 [−1.19, +0.96] | 0.973 | 3/5/32 |
| Time-weighted explored RMSE/flat (±0.005) | +0.000115 | +0.000060 [−0.000633, +0.000620] | 0.856 | 3/6/31 |
| CPU per path, ms | −0.60 | +0.045 [−2.41, +2.39] | 0.856 | 20/20/0 |
| p90 publication lag, ms | −0.19 | −0.45 [−1.18, +0.35] | 0.173 | 24/16/0 |

We fixed `devtool schedule` to apply roster updates in order and repeated
the 16 captures with the same release binary, comparing discovery on and
off with removal disabled. Only capture 60 attempted recovery (four steps
in both repeats). Its threshold time changed by −301 ms on average, the
only shift over 100 ms. Its two control runs took 784 and 184 ms, compared
with 183 ms in both recovery runs. The mean paired change was −15.54 ms
but the median was +2.81 ms [0.45, 4.91], Wilcoxon p=0.009, 1/1/14 at
±10 ms. Mean explored RMSE/flat changed by −0.00145, median −0.00008
[−0.00194, 0.00138], p=0.485, 3/1/12 at ±0.005. Median p90 lag changed
by +0.014 ms. Mean CPU/path increased 4.22 ms, median +1.83 [−0.35,
4.44]. The two largest CPU increases were on 16 and 185, neither of which
attempted recovery. The cause remains unclear. Treat the standard opening
as a timing check. The stress replay is what exercises continued discovery.

A focused repeat with both features on versus the original budget took
184/184 ms versus 778/785 ms on 60, adding 11.6 ms CPU per path on
average. Threshold times differed by under 5 ms on 16 and 185. The
first pass used 22 and 40 ms more CPU per path there with zero recovery
steps. Reversing the order reduced the differences to within 2 ms.

### Rechecking contradicted planets

A separate frozen-map check found a minimum-radius planet with an
observed nonterminal path sample less than 10 units from its centre.
Removing such planets improved explored field error on all 220 triggered
snapshots out of 12,070 sampled across 65 distinct disclosed layouts.
Only four layouts triggered (70, 78, 97 and 186), including 193 snapshots
on 186. At 3,112 fitted paths on 186, six paths had crossed the extra
planet. Removal reduced RMSE/flat from 0.989 to 0.00126. Simulating
subsequent launches on the frozen planet map without residual correction
improved predictions within 12 units at tick 60 from 25/50 to 50/50
there. On 97 the median tick-30 error worsened from 17.94 to 18.81.

Across 65 layouts, none of 3,960,827 samples between launch and termination
fell inside a disclosed disk. Small penetrations of fitted disks were common.
The deep crossing triggers a comparison, never an unconditional deletion.
In all 220 flagged snapshots the suspect already ranked among the two
weakest planets. The ordinary search tries those removals after a birth
or at the count cap, so the opportunity is to revisit a stale map.

With 1,000 selected rows and 24 evaluations per fit, deletion beat the
refitted parent in 214/220 comparisons before geometry checks. Comparing
against the stale parent would have accepted three more deletions on 97
where moving a real planet explained the evidence better. In 211/220
cases the recorded map had no full refit yet. Check the maintained map
even when the published refit has moved the suspect.

A release replay restored 41 flagged maps as the maintained search state
with their historical path prefixes and noise. The guarded trial accepted
14/14 on 186, 5/5 on 78 and 4/10 on 97 in one pass. All 12 on 70 already
violated the overlap constraint. One late trial on 186 timed out in a
separate pass. On 186 the median step including publication took 182 ms
with two estimator threads. Eight evaluations took 134 ms and made the
same choices here, but wrongly deleted a real planet in the synthetic
two-planet regression test.

The accepted fits reduced error (χ²) on the next up to 32 paths in 22 of
23 windows. One on 97 got worse. Windows can overlap or repeat, and only
three layouts contributed accepted trials. This checks later evidence on
a fixed capture. It cannot establish how often live scheduling reaches the
trial, whether later actions would change, or an effect on kills/min.

### Live recovery under load on Jolly

We ran release builds of `9cb828c` and `e0cc82d` (with temporary recovery
logging) on seeds 512201–08. Each simultaneous pair played 45 seconds
at rate 4 against native Gravitoast `7aecdfe`, Einsteinbot `9cb828c`
and `e3379be`. Each bot had two dedicated physical cores. The server
reported identical planets, initial spawns and focal seat within each
pair. The opponents could respond differently after the opening.

The new focal build led in kills on seven layouts. Kills/min rose from
34.33 to 39.83 (paired mean +5.50, median +6.00, variance 64.73, SD 8.05,
SE 2.84, 95% layout bootstrap interval −0.33 to +10.00). The differences
in seed order were +14.67, +10.67, +5.33, +2.67, −12.00, +10.67,
+5.33 and +6.67. Mean CPU per game rose from 56.53 to 57.28 seconds.
Mean pending paths at completed decisions rose from 3.39 to 3.88.

None of the eight new games published a recovery map. The worker checked
minimum-radius planets 32 times across five games, found no deep crossing
and ran no extra discovery slices. The score difference therefore cannot
be attributed to recovered maps. On 512202 the new bot had processed all
763 paths at shutdown with 18 planets. A second of ordinary settlement
found a nineteenth and still left work pending. Recovery waits behind
that work even when the path queue is empty.

Two control games supplied a separate offline test. We restored the
recorded map and fitted path prefix at decisions with a deep crossing,
then ran the guarded trial in a one-thread release build on Caeli.
On 512205 it accepted 98/108 trials, all improving explored RMSE/flat
against referee planets. Median error across the 108 fell from 0.671 to
0.553. On 512203 it rejected all 53 trials. The initial maps already
exceeded the five-unit overlap tolerance by about 0.000015. Only three
flagged decisions per layout had zero pending paths. These repeated
snapshots measure possible repairs, not independent wins. Test whether
checking contradictions before ordinary settlement is worth the cost.

### Spawn positions as map evidence

NewtonWars `simulation.c` (`calcGPot`, `potentialEvaluation`, `initPlayer`)
accepts spawns with potential Σ mass/distance in a map-specific interval
of width 40. It also checks clearance from planets and other players.
[Wave preparation](../src/wave/spawn.rs) already uses a padded version of
the interval. The reverse test needs no estimate of the lower bound.
The largest and smallest potentials at known spawns can differ by at most
40 on the true map.

All 6,470 distinct within-map positions before the last projectile finish
on 65 disclosed layouts satisfied this test (maximum spread 39.9843,
minimum clearance beyond planet radius plus 4 was 0.779). Including the
capture tail broke the test on 28 layouts. Positions can arrive before
the following map disclosure.

On 186 all 193 flagged snapshots exceeded the band using only positions
available before the decision. Static removal restored it in every case,
including 73 where no observed spawn violated planet clearance. At 1,088
paths, the spread over 124 positions fell from 66.45 to 39.10. On 70 and
97 both alternatives exceeded the band, and on 78 both passed. Missing
mass can distort these differences. This is a useful diagnostic on a
nearly complete map, with one discriminating layout so far.

The estimator now confirms the active roster only when accepting a
distinct finished path. This retained all 6,470 positions and excluded
the rollover burst. The fog calculation assumes the server's default
four-unit player radius with 0.001 units of rounding slack. For each
possible centre it keeps only radii that clear all confirmed spawns.
It weights that centre by the surviving fraction of the uniform 20–40
radius range and conditions the mass moment on the same range. The count
model still uses path coverage. Old recordings without `fog_model.spawns`
retain their original fog.

**Paired replay.** We compared the release fog calculation at `b0c71c7`
with the spawn constraint on Caeli, holding fitted planets and paths fixed.
We sampled the first available decision in path-count bands starting at
8, 16, 32, 64, 128, 256 and 512, excluding the separate removal trials.
Older captures with no fitted count use the available path prefix.
We scored missing planets (no fitted centre within 10 units) against
disclosure or referee truth. Each layout gets equal weight after averaging
positions within snapshots, snapshots within games and games per layout.

| Sample | Mean squared error of estimated RMS pull vs missing field magnitude at spawns | Layouts improved | Brier score for a missing centre within 100 units |
| --- | --- | --- | --- |
| 358 historical snapshots, 65 layouts | 0.01948 → 0.01710 | 61/65 | 0.04252 → 0.04212 |
| 110 Jolly snapshots, 16 games on seeds 512201–08 | 0.01205 → 0.01059 | 8/8 | 0.01115 → 0.01080 |

Historical pull error differences averaged −0.00238 (median −0.00151,
SD 0.00279, worst +0.00020). On Jolly the mean was −0.00146 (median
−0.00126, SD 0.00085). On a 50-unit grid outside true and fitted disks
plus two units the historical change was small, 0.11887 → 0.11880.
These are local magnitude scores, not tests of interval calibration.
Median fog construction with prepared coverage rose from 97 to 106 µs
(median of seven builds per snapshot). The serialized model grew by
about 294 bytes on average. No targeting or kills/min effect was measured.

**Guarded removal.** In `devtool schedule --config`, set
`estimator.spawn_removal` to `clearance` or `clearance_and_potential`
to try additional suspects after the ordinary path check. The default
`off` retains path-only removal. Both trials require a minimum-radius
planet and the existing paired trajectory refit. The potential arm
requires that omitting exactly one eligible suspect restores the band.

Of 12,070 sampled historical decisions, 44 offered an additional trial
on three layouts. On 186 the one-thread release refit reduced explored
field RMSE relative to flat on all 38 snapshots (median 0.194 → 0.00054).
Mean per-path position RMSE over the next up to 20 paths improved on 28.
Clearance alone caught nine, with five improving on later paths.
On 61 one repeated fit slightly improved the field but raised later
position error from 162 to 837. On 55 the trial failed with default
noise because the recording lacked noise parameters. No additional
proposal passed the guard in the 16 Jolly games. These offline tests
restore published maps as search inputs. Adjacent windows overlap and
live scheduling may never reach the same trial.

### Discovery under continuous arrivals

[Replay commands and arms](usage.md#discovery-replay-panel). These are
screening runs using the dev profile on Caeli with four estimator workers
and historical captures 55, 61, 70, 78, 97, 186, 187 and 185. The panel
includes known failure cases. There are no concurrent aims. Use the
[full comparison protocol](estimator-evaluation.md#comparing-variants-in-replay)
before selecting a default.

**Earlier contradiction checks.** At 45 ms per path over 96 paths per
capture, all three arms allowed both deep crossings and spawn clearance.
Each check used one of the same 24 recovery slices. Moving the check from
after settlement to before ordinary discovery raised checks from 9 to 55.
Only one check reached a paired refit (97), which rejected the removal.
Waiting for two ordinary slices yielded only one early check and nine
quiet checks. No arm accepted a removal. This experiment measures access
to the trial. It does not show whether a repaired map would last.

In the quiet control 575 of 760 arrivals after the first path found
ordinary work pending. At 469 arrivals there were outstanding joint fits
or comparisons, including death trials. A total of 182 previously finished
fits were reopened. Joint birth fitting took 12.93 seconds across the
eight replays, compared with 0.64 for individual candidates and 0.032
for proposing them. After arrivals stopped, ordinary settlement took a
median 975 ms and raised the total number of true centres localized within
two units from 125 to 157. This includes work for the final path.
Deadline cuts, preemptions and the per-path slice cap are separate.
Finishing the ordinary budget does not guarantee discovery is complete.

**Birth proposals.** The current search guesses three radii along each
strong residual direction. The experimental start intersects two forward
directions from different paths and estimates mass from both magnitudes.
It ranks pairs by the weaker significance and mass agreement, and can
exclude starts covering a surviving tick or a confirmed spawn. These are
proposal filters only. The solver can move the disk, and the same joint
evidence test applies. A new start replaces a nearby raw seed or the last
seed. Deduplication can still change the number of fits.

With both screens, settled replay made 17 proposals, recorded 11 shortlist
placements and accepted three births through path 32. Mean explored field
RMSE relative to flat matched the baseline through checkpoints 8, 12 and
16. At 32 it went from 0.10824 to 0.10598 (paired median difference zero,
SD 0.00430). Only 55 and 186 materially changed. Whole-field error relative
to flat fell from 2.70 to 1.30 and unexplored error from 2.90 to 1.39,
dominated by 186. Recall stayed at 103 across the panel. Spurious centres
more than 15 units from truth rose from six to eight, both extras on 55.
The per-capture median error on the next finished path was unchanged.
This is a fixed evidence replay, not a launch-time prediction test.

**Shortlist size under pressure.** We compared the default, one joint
birth candidate instead of three, and the two-path start with both screens.
Each replay had 48 paths at 45 ms spacing, twice per layout, rotating arm
order. Narrowing the shortlist cut joint birth time from 10.04 to 5.23 s
over 16 runs. Death trials rose from 2.53 to 4.48 s and polish from 3.63
to 4.99 s. Reopened joint fits fell from 187 to 48. CPU per path fell from
72.5 to 69.0 ms. The median time to finish ordinary work after arrivals
stopped fell from 496 to 164 ms.

At the last arrival the narrow arm localized 1.875 more planets per map
on average (paired median +2, 95% layout bootstrap interval for the mean
+0.94 to +3.00, Wilcoxon p=0.022, seven wins and a tie). The time-weighted
explored error ratio on the opening region changed by −0.00393 on average
(95% interval −0.01041 to +0.00434, paired median −0.00520, Wilcoxon
p=0.18). Four layouts improved beyond 0.005, three tied and 61 worsened
by 0.01992. The two-path arm changed that ratio by +0.00051 on average
(median −0.00009, seven ties and one loss). Neither arm shifted sustained
threshold time by even 10 ms on any layout. These samples suggest that
joint fits compete with later discoveries. They do not establish that
one candidate is best when more time is available.

On the two selected movers (55 and 186), replaying the intersection
proposal alone, adding either clearance screen, adding both and then
adding the potential penalty gave the same explored scores to six decimals
at 32 paths. This isolates the improvement to intersecting the residual
directions in those examples. It says little about later snapshots where
many more spawn positions are available.

**Default regression check.** Release builds of `8a5d498` and the
instrumented default matched every accuracy metric at paths 8, 12 and
16 on 55, 61, 97 and 186 with four workers. CPU totals were 1.523 vs
1.614 seconds on the first pass, then 6.259 vs 6.185 seconds over four
additional interleaved passes. No consistent CPU difference emerged.
Evaluation counts in `devtool eval` now include unfinished work since
the last publication. Live defaults are unchanged.

### How many candidates should get a joint fit?

We replayed 24 distinct layouts twice per arm on Jolly, using a release
build based on `f88c145`, two physical cores per replay, eight concurrent
replays and a path every 45 ms. We rotated arm order across layouts and
repeats. The panel combined captures 55, 61, 70, 78, 97, 186, 187, 185,
59, 60, 68, 76, 84, 90, 93 and 96 with the eight recovery games from
seeds 512201–08. The primary comparison was explored gravity RMSE
divided by flat-field RMSE at 160 paths. Lower is better. Each row
scores the map available before the next arrival on the same prefix
for every arm. Coverage grows between rows, so an increase need not
mean that the estimator forgot an area it already knew.

| Paths | Three candidates | Adaptive | One candidate |
| ---: | ---: | ---: | ---: |
| 8 | .316 | .322 | .318 |
| 12 | .271 | .271 | .266 |
| 13 | .282 | .282 | .278 |
| 32 (diagnostic) | .389 | .313 | .243 |
| 64 | .406 | .270 | .165 |
| 112 | .467 | .380 | .175 |
| 160 | .491 | .349 | .194 |

One candidate beat three on every layout at both 64 and 112 paths.
At 160 paths it won on 23 layouts and lost on one (ties within .005).
The paired mean change was −.297 (95% nested
bootstrap interval −.380 to −.195), median −.318 (−.413 to −.247),
layout SD .204, Wilcoxon p=.00017. On seed 512202 the two runs scored
1.491 and .178 against .485 and .375. Even the better average policy
can miss badly. Mean counts of true centres localized within two units
rose from 13.83 to 20.23, but spurious centres over 15 units from truth
also rose from .10 to .31. Whole-field error fell from .638 to .464
and unexplored error from .744 to .597.

Adaptive improved 20 layouts, tied one and lost three. Its paired mean
change was −.142 (−.201 to −.081), median −.122 (−.245 to −.038),
Wilcoxon p=.00042. On seed 512206 one run reached 3.844 at 112 paths.
Across 48 replays it deferred alternatives 372 times after the opening,
widened 14 times on a later slice and fell back 24 times after weak
evidence. Backups won eight comparisons. Events are counted when they
occur, so a shortlist started at path 12 can generate a later fallback.

**Where the time went.** With three, adaptive and one candidate,
respectively, mean reopened fits were 101, 53 and 19 per replay.
Comparing three to one, joint birth work fell from 3.22 to .71 s,
death trials rose from .22 to 1.63 s and polish from 1.36 to 2.04 s.
CPU per path only fell from 67.7 to 65.8 ms. Mean per-run p90 publication
lag rose from 47 to 101 ms (74 adaptive). These totals include arrival
161. On Caeli, one pass over the first eight captures at 85 ms with three
workers in the dev build gave .096, .028 and .0014 at 160, with p90
lag around 73–74 ms in all arms. Several conditions changed together.

**Without interruptions.** On Caeli we also gave every path its full
search budget on seeds 512201–08, with three workers and no wall-clock
cuts. At 160 paths seven layouts tied within .005. On 512205 the ratio
fell from 3.407 to .501. At 64 paths one layout instead lost .141.
Mean CPU fell from 70.9 to 61.6 s per replay. The median paired change
in median path prediction RMSE was +.046. This suggests that avoiding
interrupted fits accounts for much of the consistent paced gain.

**Earlier contradictions and guided births.** A separate single pass
over the same 24 layouts on Jolly held the shortlist at one. Immediate
checks with paths alone or with spawn clearance ran 427 and 381 times.
Each arm attempted one removal and accepted none. The intersection,
both-screen and potential arms accepted 29, 28 and 30 trajectory seeds
respectively. Mean errors at 160 were .123 for control, .163 and .275
for early checks and .161, .187 and .169 for guided starts. Guided
median differences were all below .0001 in magnitude. Even the control
moved appreciably between panels. Timing and occasional large errors
limit attribution. These runs give no reason to promote either change.

**Live check.** Eight paired 40-second rounds on Jolly used fresh seeds
516301–08, rate 4, two physical cores per bot and matched layouts,
initial spawns and seats. We compared the instrumented three-candidate
release based on `f88c145` with the same build using one. Opponents were
native Gravitoast `7aecdfe` and Einsteinbot `9cb828c` and `e3379be`.
Kills/min rose from 32.25 to 33.375. Paired changes were +4.5, +7.5,
+9, −1.5, −10.5, +6, −4.5 and −1.5. The mean was +1.125 (95% paired
bootstrap interval −3.375 to +5.25), median +1.5, sample variance 45.48,
SD 6.74 and SE 2.38. Points/min went from 39.56 to 39.75. Focal CPU
fell from 49.25 to 45.98 s and mean pending paths per decision rose from
3.22 to 3.48. This pilot does not establish a strength gain.

The last decision by 39 seconds localized 21.75 planets on average in
both arms. On 516307 one candidate localized 10 versus 20. At its final
decision it had processed 423 paths with only two pending, yet 164
contacts remained unexplained and the map had just 13 planets. This
is a case for testing whether persistent contradictions justify widening
the search even when the queue is short. On 516305 the narrow arm had
all 24 by 30 seconds but fired 51 times versus 64 and scored 24 kills
versus 31. The bots encounter different paths once play diverges.

We replayed both path histories from 516307 twice at 45 ms on Jolly.
At 160 paths the three-candidate, adaptive and single-candidate mean
errors were .489, .400 and .654 on the control history and .620, .487
and .544 on the narrow arm’s history. Even three candidates localized
only 10–11 planets on that second history. Narrowing alone cannot
explain the live gap. These are two histories of one selected layout.

### One candidate in live play and recorded timing

The live default changed in `773e0d1`. The independent audit still tries
three. The main question was whether narrowing hurt kills per minute.
The earlier eight pairs informed that choice and are excluded from the
fresh check.

**Live regression check.** We fixed the sample at 18 new paired layouts
(seeds 517101–18) and reused the two release binaries and mixed field
above. Each game lasted 40 seconds at rate 4. Each bot had two logical
CPUs. Two pairs ran simultaneously on Jolly, sharing physical cores via
SMT. Arm order and focal seat were randomized. All 18 pairs matched
layouts, initial spawns and seats. One-minute load at game boundaries
ranged from 0.78 to 17.95. These runs precede the overlap correction.

| Mean per layout | Three | One |
| --- | ---: | ---: |
| Kills/min | 32.33 | 34.75 |
| First 15 seconds, kills/min | 12.89 | 16.22 |
| Remaining 25 seconds, kills/min | 44.00 | 45.87 |
| Points/min | 39.67 | 40.00 |
| Shots/min | 75.42 | 72.75 |
| Focal CPU seconds | 51.70 | 50.89 |
| Pending paths per decision | 3.37 | 3.76 |
| Centres localized by 20 s | 20.06 | 22.11 |

Paired kills/min changes in seed order were +22.5, −1.5, +7.5, −7.5,
+15, +9, +9, −9, 0, +16.5, +7.5, +3, −9, −6, +7.5, −16.5, −19.5
and +15. Ten wins, seven losses and a tie. Mean +2.42, median +5.25,
sample variance 139.54, SD 11.81, SE 2.78. The exact one-sided paired
sign-flip test for a decrease gave p=.811. Grouping by simultaneous
pair batches gave p=.852. The paired 95% bootstrap interval for the
mean was −3.08 to +7.58. The one-sided 95% lower Student t bound was
−2.43. This rules out neither a small loss nor bad individual games.
The correlation between changes in mean queued paths and kills/min was
+.51. A busy game can create both, so this does not establish a benefit
from staleness.

**Recorded timing.** The same 24 historical layouts as the earlier
45 ms experiment ran once per arm on Jolly with two workers on separate
physical cores per replay. The release build based on `773e0d1`
included the new replay tools and an experimental high-precision retry
for infeasible starts, identical across arms. The retry was subsequently
dropped (see below). The numbers compare breadth within that build.
Timestamps preserve bursts, though replay processes paths individually
and the live client may batch them. The deadline is the next recorded
path arrival. Lower explored RMSE relative to flat is better.

| Paths | Three | One | Wins / losses / ties for one (±.005) |
| ---: | ---: | ---: | ---: |
| 8 | .3349 | .3368 | 0 / 1 / 23 |
| 12 | .2678 | .2624 | 2 / 2 / 20 |
| 13 | .2541 | .2567 | 1 / 2 / 21 |
| 24 | .1721 | .1741 | 1 / 3 / 20 |
| 48 | .1484 | .0954 | 14 / 0 / 10 |
| 64 | .0985 | .0440 | 14 / 1 / 9 |
| 112 | .0337 | .0174 | 10 / 0 / 14 |
| 160 | .0319 | .0029 | 8 / 0 / 16 |

At 160 the mean change was −.0290 (95% layout bootstrap interval −.0557
to −.0078), median −.00033 (−.00763 to −.00005), sample SD .0601,
Wilcoxon p=.0026. Most layouts were already accurate. CPU dropped on
all 24, averaging 108.4 to 92.0 ms/path. Reopened fits dropped from
27.4 to 4.3. Mean p90 lag changed from 70.4 to 66.8 ms. Mean p99 fell from 182 to 162 ms. A separate
Caeli dev pass on 55, 93, 512202 and 512208 before the overlap fix gave
.199 vs .208 at 160, two wins each, 98.7 vs 89.6 ms CPU/path and 176
vs 215 ms mean p90 lag. Build, load and layouts differ between hosts.

**Value of backups.** A separate Caeli release experiment based on
`e061487` used one active candidate through 64 settled paths on the 24
layouts. We gave each distinct start up to 90 extra evaluations offline.
The comparison covers 734 shortlists, not 734 independent layouts.
The runner in `48bd561` reproduced the first nine comparisons on 55.
The alternatives took 67.6 seconds of summed fit time vs 33.1 for the
leaders, excluding invalid fits. On 97 shortlists a backup improved
log evidence by at least one over the better of leader and parent. Rank
two won 74 and rank three won 23. In 86 of 97 cases the leader already
beat the parent by at least one. On eight held-out captures (59, 60, 68,
76, 84, 90, 93, 96) a gap below .1 in log relative chi-square found
11 of 24 such wins while consuming 47% of extra time. Neither signal
reliably selects the valuable alternatives.

Equal-weighted by layout, choosing the best evidence instead of the
leading start changed immediate explored error by −.00085 (median
−.00053, sample SD .00244). Median trajectory position RMSE changed by
−.221, +.033 and +.032 on the next 8, 32 and 64 paths respectively.
These comparisons freeze each candidate map. They exclude effects on
subsequent discovery and the opportunity cost of fitting backups.

**What stale maps cost.** On Caeli we replayed the eight control histories
from seeds 516301–08, three workers, recorded intervals before path 161,
rotating arm order. This used the pre-correction dev build. All 286
dispatches matched across policies. Each re-aim used the same historical
clock, roster and energy, default targeting, no precomputation or
energy-wait forecast, and no feedback. These are geometric hits.

| Policy | Shots | Hits | Hits per 100 energy | Median flight ticks on hits |
| --- | ---: | ---: | ---: | ---: |
| Three | 135 | 62 | 4.74 | 47 |
| Adaptive | 136 | 63 | 4.86 | 47 |
| One | 137 | 66 | 5.18 | 52 |
| Oracle | 155 | 155 | 11.70 | 83 |

One vs three gained 1.30 percentage points in hits per dispatch averaged
by layout (95% bootstrap interval −.62 to +3.42, median 0, SD 3.15).
Through path 15 one found 3 hits vs 32 oracle. At 16–48 it found 9 vs
53, at 49–96 it found 23 vs 34, at 97–128 it found 18 vs 19 and at
129–160 it found 13 vs 17. Planets caused 67 of 71 misses. Through
48 paths, 19 of 51 obstructing disks contained a prior recorded endpoint
within radius plus .1. Later, 14 of 16 did. An endpoint alone does not
identify a planet, but these cases are worth checking for missed evidence.

On the same 232 dispatches with enough history for every lag, holding the
map back another 0, 1, 2, 4, 8 or 16 paths yielded 62, 67, 62, 60, 50
and 47 hits. Eight and sixteen paths cost hits on seven layouts and tied
on one. The one-path gain came from only three layouts. Keep targeting
on the freshest map.

**Conditional breadth.** On 55, 61, 90, 93 and seeds 512202, 512204,
512205 and 512208 we compared one candidate with two, adaptive up to
three, adaptive up to two, and a short joint probe of two followed by
one full fit. At 64 paths one scored .046 against .055, .055, .053 and
.059. At 160 paths the means were .030, .019, .042, .037 and .004.
The probe looked promising but its median change was only −.00005.
A separate check on Caeli with the final solver on 60, 68, 84, 96 and
512201, 512203, 512206 and 512207 found .084 vs .036 at 64 but .0138
vs .0145 at 160. The probe helped 96 about as much as it hurt 60.
Keep this in devtool. Neither the mean nor the direction of a large
change on one layout appears stable enough to tune a threshold.

**Long histories.** We repeated the eight layouts from the conditional
breadth check to 384 paths. With the experimental retry, one run on
512205 ended at 7.220 times flat error with ten spurious planets. The
other seven were all below .002. The table shows a fresh replay with
the committed solver and devtool from `31d8b3b`, same host and cadence.
At 384, one candidate localized all 24 planets on all eight histories.
It beat three on two layouts with six ties within .005. Capture 90 was
worse at 160 (.141 vs .0001), recovering by 256. Timing alone changes
fit order, so one pass does not establish a cure for every late failure.

| Paths | Three | One |
| ---: | ---: | ---: |
| 12 | .2087 | .2087 |
| 24 | .1785 | .1820 |
| 48 | .1825 | .1049 |
| 64 | .0974 | .0550 |
| 112 | .0629 | .0248 |
| 160 | .0536 | .0375 |
| 256 | .0904 | .0038 |
| 384 | .0462 | .0003 |

**Compute sweep.** This small screen used just 55 and 512202 at 64
paths, one pass each. Each cell gives three candidates / one candidate
on Jolly, release build with the final guard. Each worker group had its
own physical cores. At 20 ms, four to eight workers only reduced the
one-candidate error from .170 to .168 while increasing CPU per path
from 35 to 41 ms. We have no clear crossover in favour of three.

| Workers | 20 ms | 45 ms | 85 ms | 160 ms |
| ---: | ---: | ---: | ---: | ---: |
| 1 | .609 / .542 | .251 / .193 | .120 / .069 | .069 / .068 |
| 2 | .585 / .271 | .251 / .121 | .069 / .069 | .034 / .034 |
| 4 | .301 / .170 | .121 / .087 | .069 / .069 | .069 / .034 |
| 8 | .262 / .168 | .075 / .069 | .069 / .069 | .034 / .034 |

On Caeli, the dev build with the experimental retry gave .604 / .567,
.185 / .089 and .071 / .069 for one worker at 20, 85 and 160 ms.
With four workers it gave .640 / .570, .141 / .088 and .069 / .034.
Other local workloads ran concurrently. These checks do not determine
an optimal live worker count with targeting, I/O and noise estimation.

### Stalls and the overlap barrier

The [stall screen](../scripts/discovery_stalls.py) flags a planet count
unchanged over 32 paths at or beyond 96, at least 16 unmatched contacts
and at most two pending paths. These are selection criteria for review,
not a live trigger. It also flags pairs overlapping by at least five
units. The latter happened in 85 of 118,578 eligible recorded decisions,
all from the single-candidate game on seed 516307 (195 captures scanned).

**Mechanism.** The bounded solver's encoding can turn a legal radius
of 20 into 20.00002. In a regression fixture with centres 35.000001
apart this invalidated the initial evaluation. With no valid result,
the solver returned its invalid starting coordinates to the local fit.
Further joint fits reject overlaps of five or more before taking a step.
On 516307 the published pair overlapped by 5.00001846 from path 24.
We infer the same cause from the radius, overlap and frozen search.
In a reconstruction at 409 paths, moving one centre outward by .000020
changed 10 localized centres to 24 and error from .618 to .0067 after
nine discovery slices. At 99 paths moving it by .000010 was insufficient.

**Correction.** In `e328c4a` an invalid decoded fallback with no feasible
solver evaluation gives way to the original legal map. The overlap
threshold stays unchanged. Two-worker settled release replay on Caeli
against `773e0d1` at 160 paths gave the following explored ratios.

| History | Original | Retry at machine epsilon | Keep legal map |
| --- | ---: | ---: | ---: |
| 516307 single | .585 | 2.070 | .234 |
| 512205 | .501 | .00002 | .246 |

The retry was too sensitive to the history. Retrying at 1e−8 gave the
same checkpoint results as just keeping the map in these two cases.
The simpler guard still left ten spurious planets on each of these
selected histories at 160. It prevents this invalid update, without
guaranteeing recovery from a poor feasible map. At 32 paths on 55, 61,
97, 186 and 512202, 512205, 512206 and 512208 the final comparison
used 20.02 vs 20.16 total CPU seconds. Seven layouts matched at all
five checkpoints. Only 512205 changed, improving at 32 paths.

**Recovery experiments.** We selected 12 snapshots across 10 layouts
(179, 183, 92, 94, 97 and 516301, 516302, 516305, 516306, 516307).
A temporary one-worker release experiment rebuilt the prefix from the
published planets and residual noise, discarded partial fits and gave
discovery up to 24 uninterrupted slices without a final polish. This
approximates a restart and cannot restore the complete live solver.
Mean error fell from .265 to .0679 with one candidate and .0672 with
three. Stepping used 1.09 vs 2.45 CPU seconds on average. Mean median
prediction error on the next 16 paths fell from 14.10 to 9.95 and 9.99.
A blank restart scored .397. Resetting noise to the prior scored .064
but worsened 516306 from .020 to .364. On the invalid 516307 snapshot,
more seeds, more rows and widening to six did not unlock the map.
Test restarting partial work on valid stalled maps before adding any
automatic reset. Low unmatched counts alone can conceal a bad field.

**Count and starting locations.** Giving the final estimator the known
server count of 24 in settled replay localized all 24 without spurious
planets at path 160 on both selected failure histories. This setting
changes both the cap and the missing-gravity model. Assuming 24 on
unknown servers would be unsafe. We also ran a synthetic control in the
temporary branch harness on seeds 7001–06. Each got 96 observations at
once, the same prior noise and up to 24 slices. Starting empty localized
23.5 planets on average in 2.44 CPU seconds. Knowing the count alone
gave 23.67 in 2.43 seconds. With the count and synthetic centres displaced
by four units at angles equal to their index in radians, all starting
radii 30, the fit found all 24 in .41 seconds. Mean error ratios were
.0184, .0339 and .00056. This deliberately favourable synthetic start
measures the cost of discovery. It does not show how to generate those
starting positions from observations.

### Which estimator errors cost hits?

Release replay of `9fc202b` on Caeli used the 286 dispatches from
516301–08, recorded arrival times through path 161, three threads and
zero added lag. Timing changes which estimate is ready, so this is a
fresh sample. Of 135 launches, 73 hit a player and 57 struck a planet.
For the 56 predicted hits blocked by a planet, we kept the launch and
roster fixed and changed one part of the world at a time.

| What revealed a planet block? | Launches |
| --- | ---: |
| Only disclosed gravity | 43 |
| Only disclosed collision disks | 3 |
| Either substitution | 5 |
| Neither alone | 5 |

Gravity revealed more blocks on all eight layouts. Disclosed disks alone
still predicted a player hit in 17/21 cases before path 16 and 11/13
after path 48. A block can involve a different planet. These substitutions
diagnose sensitivity and cannot assign independent blame to radius and mass.
Use [the offline oracle](usage.md#replaying-decisions-and-discarded-fits)
to repeat the split.

A temporary replay retained 219 affordable alternatives within 20 ticks
of 134 predicted hits, excluding targets already likely to die. Even
choosing with hindsight gained one hit overall and rescued none of the
26 blocked shots with alternatives. Two clearance rules changed one and
six launches for zero gains. Picking the largest clearance lost four
hits and minimizing accumulated fog lost three. Keep the ranking.
Testing genuinely different trajectories would be more informative than
reordering this shortlist. Frozen hits do not measure kills/min.

### Route reliability and wider search

We replayed recorded arrivals through path 161, freezing the roster and
energy at each dispatch. Temporary optimized builds used the `9fc202b`
solver and targeting baseline. Caeli used three threads on 516301–08.
Jolly used two on 517101–18 (single) and 518201–08 (control). We scored
285 and 940 decisions with a published estimate respectively. Controls
were selected before scoring against the disclosed layout. These replays
cannot spend saved energy later, observe a replacement shot or model a
player moving after dispatch.

**Predicting misses.** Of 444 predicted hits on Jolly, 236 hit an
opponent and 199 struck a planet. The table gives the fraction of
miss–hit pairs where the miss scored riskier, counting ties as half
(AUROC). The last column averages within-layout scores equally.

| Signal | Caeli | Jolly | Jolly within layout |
| --- | ---: | ---: | ---: |
| Fewer fitted paths | .818 | .797 | .815 |
| Longer flight | .726 | .777 | .767 |
| Lower planet clearance | .527 | .509 | .465 |
| Fewer hits on three earlier estimates | .909 | .877 | .879 |
| Summed fog risk | .871 | .893 | .883 |
| Time-weighted unseen pull | .875 | .906 | .912 |

The [offline diagnostics](usage.md#replaying-decisions-and-discarded-fits)
explain these scores. The earlier-map score counts positive checks, so
missing history can also lower it. With all three checks available,
58 launches failed all three on Jolly. Nine actually hit opponents.
An exploratory fog risk sum of at least eight flagged 91 launches
across all 26 layouts. Of these 89 hit planets and one hit an opponent.
On Caeli 35 of 37 hit planets and two hit opponents. On Jolly 88 of
91 flags came by path 48. A veto might also suppress useful exploration.

We also applied a coherent acceleration perturbation throughout each
flight, along each signed axis at 0.1 and 1 times the local RMS unseen
pull. The two failure counts gave .733 and .607 on Jolly. Running all
eight perturbations on the baseline candidate pool cost an additional
7.69 times baseline targeting CPU. Reject this approximation.

**Finding alternatives.** We called a route different when positions
at 25%, 50% and 75% of modeled flight differed by over 40 units RMS.
We allowed up to 20 extra ticks. With hindsight across all five menus,
31 of 199 planet blocks were recoverable on Jolly. Requiring no extra
energy cut that to 13. Preferring strictly more older-map hits under
that energy limit gained three hits and lost three. Reranking only
the default shortlist by agreement also broke even.

| Jolly policy | Launches | Hits | Energy | Relative targeting CPU |
| --- | ---: | ---: | ---: | ---: |
| Current | 446 | 236 | 4,231 | 1.00 |
| Screen from first nonempty map at 5° | 437 | 242 | 4,314 | .77 |
| 4° with separated controls | 453 | 251 | 4,386 | .84 |
| 2° | 473 | 265 | 4,792 | 1.18 |
| 1°, check up to 32 together | 507 | 289 | 5,220 | 1.95 |
| 5°, repeat at 1° for hits ≥90 ticks away | 437 | 253 | 4,508 | .88 |
| Same with older-map reranking | 437 | 254 | 4,483 | .92 |

The selective repeat rule came from four Caeli histories. The simpler
version without reranking gained 17 hits on Jolly (35 gained, 18 lost).
Mean paired layout difference +.65, median 0, SD 1.85, 95% layout
bootstrap interval 0 to +1.42. Fifteen net hits came from 518201–08.
On Caeli a fresh run gave 66 vs 67 hits. Relative Jolly targeting CPU
was .73 through path 48 and 1.32 after path 96. These are replay
thread CPU times, excluding scoring. Live pressure can already activate
the baseline screen at 16 paths. Compare live before inferring savings.

**Live widening.** Two groups of eight new layouts on Jolly used
519201–08 and 519301–08. The second group repeated the same policy
after a promising first result. Each arm ran on a separate server for
40 seconds at rate 4 with native Gravitoast 7aecdfe, Einsteinbot
9cb828c and e3379be. Two pairs ran concurrently with two logical CPUs
per bot. Layout, starting positions and focal seat matched in each
pair. None overlapped the 26 Jolly replay layouts.

The temporary releases used the `9fc202b` solver. The live control
starts at 8° for the first client, while isolated replay uses 10°.
The experimental build used the selective repeat without reranking,
now available in `devtool play-wide`. Median paired change measures a
typical layout. The difference between the two marginal medians
answers a separate question.

| Kills/min | Control median | Wider median | Paired median Δ | Paired mean Δ | Wins/ties/losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| First eight | 28.50 | 33.75 | +.75 | +6.56 | 4/1/3 |
| Next eight | 41.25 | 30.75 | −7.50 | −7.50 | 2/1/5 |
| All 16 | 36.75 | 32.25 | −.75 | −.47 | 6/2/8 |

Paired differences in order were +9, −6, +22.5, +31.5, 0, −4.5,
+1.5, −1.5, −4.5, +1.5, −15, −25.5, 0, −15, −10.5 and +9.
Sample variance 196.72 and SD 14.03. Resampling concurrent batches
gave a 95% bootstrap interval of −9.75 to +5.25 for the paired median.
Removing any single batch left the median between −3 and zero.

CPU seconds per game rose from 49.64 to 52.11. After 96 fitted paths
mean queue plus targeting time rose from 97 to 120 ms and mean
per-game p95 from 218 to 252 ms. The estimator's mean p95 backlog
there fell from 12.44 to 11.38 paths. Most live decisions came after
96 paths, beyond the range where the repeat rule saved CPU in replay.
This is a plausible contributor to the reversal. Keep the current
search and avoid a blanket switch to wider initial screening.

**Waiting on high fog exposure.** Of the 91 Jolly launches with a
risk sum of at least eight, just five misses could be recovered with
hindsight even using all five menus at no extra energy and at most
20 extra ticks. On Caeli that number was zero of 35 misses. Waiting
on all flagged hits would have withheld a median 14.5 energy per
Jolly layout in replay. That calculation ignores the value of the
observations and the bot's next decision.

We tested that rule alone on seeds 519401–08 with the same live
opponents, timing and server settings as the widening pilot. The
temporary build logged 42 vetoes, including repeat decisions. The
first trial gained 7.5, −13.5, 21, −18, 37.5, −7.5, 12 and −6
kills/min. The paired median was +.75 and the mean +4.13.
All four first pairs in concurrent batches improved and all four
second pairs lost. To check for a CPU assignment effect we repeated
the layouts and seats with CPU groups 0–15 and 16–31 exchanged.

The repeat gave −1.5, −6, −7.5, +7.5, +1.5, −13.5, +1.5 and +18
kills/min. The split by CPU group did not reproduce. Neither run
showed a consistent winner. The median paired change was zero in
the repeat, as was its mean.

| Median kills/min | Control | Wait | Median paired change |
| --- | ---: | ---: | ---: |
| All 16 games per arm | 36.00 | 38.25 | 0 |
| Eight layouts after averaging repeats | 37.50 | 34.50 | +4.50 |

With one vote per layout, waiting won five and lost three. The paired
mean was +2.06, SD 10.11. The median paired change had a 95% bootstrap
interval of −3.38 to +6.38 resampling the four concurrent batches.
Dropping the last batch changed that median to −1.13. The two arms
can have different middle layouts, which is why subtracting their
medians can even give a different sign. The data are too sparse to
call a reliable median gain.

In the first 15 seconds the paired median change in launch energy
was −28 in the first run and +1 in the repeat. Over the whole round
it was +12 and +14 respectively. Energy withheld in frozen replay
does not translate directly into lower spending in games. The
comparison is available as `devtool play-fog-wait`.

### Discovery follow-ups with one joint fit

The following release experiments use explored gravity RMSE divided by
flat-field RMSE (lower is better). Disclosures enter only when scoring.
Temporary solver changes were tested against `9fc202b`.

**Impact-guided placement.** On Caeli we tried 17 directions and nine
radii around up to four recent unexplained contacts. Rank placements by
how much of the residual acceleration they explain in up to 12 nearby
trajectory windows. Reject disks contradicted by a surviving path or
spawn clearance, then require a trajectory χ² gain of at least one and
the ordinary evidence test. On 16 historical layouts and 512201–08,
one-worker settled replay produced 349 proposals and 260 accepted births.
Surviving paths vetoed 3,650 placements and spawns added no vetoes at
the tested stage.

| Paths | Default | Proposed | Paired median Δ | 95% layout bootstrap interval for mean Δ |
| --- | ---: | ---: | ---: | ---: |
| 1–15, averaged within layout | .31050 | .30247 | ≈0 | −.02200 to +.00231 |
| 48 | .05004 | .04829 | 0 | −.00437 to +.00074 |
| 64 | .00482 | .00709 | 0 | +.00015 to +.00510 |

Opening differences had SD .032. Capture 70 and 512203 drove much of
the gain. At 64 paths three layouts regressed by over .005 and none
improved that much. Capture 78 gained 14 spurious planets. Stopping new
proposals after path 24 still hurt 78 and 60. Reject both versions.

**Restarting partial discovery.** A temporary fork kept the maintained
map and noise and either continued queued work or cleared it. We allowed
up to 24 slices of 300 evaluations. In 20 recorded histories on 18
layouts only one reached 96 paths with an unchanged count for 32 paths
and at least 16 unmatched contacts. At path 139 it scored .312. After
four slices continuing reached .120 and restarting .121. Across layouts
including controls, continuing scored .02615 vs .02743 after draining.
Restarting cost less CPU (.45 vs .69 seconds) but discarded a useful
removal on 512204.

We also forced pauses with pending joint work after finding at least
ten planets on 15 layouts. At six slices continuing won .201 to .224.
At drain restarting won .059 to .080, almost entirely from one layout.
That gain repeated at 96, 100 and 104 paths, but next-16 trajectory
error got slightly worse each time. Across layouts mean median prediction
error rose from 10.79 to 11.02. Keep queued work during quiet recovery.

### Is 24 a useful trigger for reconsidering planets?

Four of 26 distinct disclosed layouts with recorded estimates ever
exceeded 24 estimated planets. At the first dispatch with at least 160
fitted paths (median 168), none of 25 exceeded 24 but four contained
a centre more than 15 units from any true planet. This screen used
mixed historical builds, one disclosed layout per capture, deduplicated
by centres and radii. A plausible count can hide a misplaced planet.

**Fixed limits.** Jolly replayed eight histories (61, 90, 93, 97,
512202, 512205, 512206, 516307) and eight synthetic maps (seeds
8200–07 with 12, 18, 24, 28, 32, 16, 24 and 30 planets) to 160 paths
with one worker per settled release run. For 516307 the default scored
.300 with ten spurious planets. Capping at 24 scored .000058. Capping
at 28 scored .251. Giving the noise model a total of 24 while keeping
the default cap scored .198, giving both 24 scored .235 and learning
from 24 scored .291. The learner started fresh on each map. On this
machine 512205 already solved with the default. We cannot separate
platform and worker effects from this comparison.

The 24 cap missed four, six and eight planets in the 28, 30 and 32
planet cases, with errors .209, .293 and .342. The default localized
all their planets within two units. Reject a universal 24 or 28 cap.
Learning the count also localized all synthetic planets by 160 but at
48 the mean error was .02553 against .01131. On the historical eight
it gave .03694 against .03801 at 160 and .03794 against .02532 at 64.
Keep the broad prior for unknown servers.

**Removal after fitting.** At path 160 on 20 histories we compared
the maintained map against each feasible single deletion and nearby
pair merge. We froze noise and contacts and allowed the parent and
each child 24 refit evaluations on up to 1,000 rows. The merge kept
mass and centre of mass, analogous to the
[flux-preserving merge in PCAT-DE](https://github.com/RichardFeder/pcat-de/blob/033aa43eaa41aa453edda912e4d584c65feaded7/pcat-de/pcat_main.py#L2074-L2134).
We tested separations up to 100 and resulting radii at most 40.
Only one of 490 deletions beat its refitted parent
on log evidence (512204, explored error down .00487 and next-16
median prediction error down .083). None of 39 merges won. Neither
rescued 516307. Keeping the first 24 published planets worsened all
three overfull layouts. Publication order can change during refits.

**Earlier removal.** Reaching the cap also triggers a weak-planet
removal trial. We isolated that check at 24 while permitting births
up to 32. On Caeli with two workers the two selected failures
516307 and 512205 went from .234 and .246 to below .0001 at path
160. Requiring an unmatched impact still recovered 516307 but left
512205 at .246. On the synthetic set the unconditional check cost
37% more solver evaluations with practically unchanged final error.

On 17 additional Jolly histories (55, 59, 60, 68, 70, 76, 78, 84,
96, 185–187, 512201, 512203, 512204, 512207 and 512208), the
unconditional check eliminated four spurious planets. Average error
at 64 paths went from .01033 to .01246, at 96 from .00209 to .00623
and at 160 from .00083 to .00176. The last difference was driven by
capture 60 (+.0285). Mean median next-path prediction error improved
slightly from 4.334 to 4.310. Evaluations rose from 22,977 to 29,395.
Here each path is predicted before fitting it and the median covers
the entire prefix.

**Requiring an unmatched impact.** The extra check changed three of
the 25 historical replays. At 160 paths it removed all 14 spurious
planets on these three layouts. The remaining 22 matched at all nine
checkpoints through 160 on accuracy and evaluation count. The check
also matched all eight synthetic controls. The 25 histories used
557,411 evaluations vs 586,906, a 5% saving concentrated on three maps.

| History | Explored error at 160, default → gated | Evaluations saved |
| --- | ---: | ---: |
| 516307 | .29977 → .00005 | 10,125 |
| 512204 | .00325 → .00003 | 13,906 |
| 187 | .00952 → .00008 | 5,464 |

On 512204 there was a temporary loss at 64 paths (.01890 → .03616).
On the 17 additional layouts the mean paired change at 160 was
−.000745, median zero, SD .00237, 95% layout bootstrap interval
−.00205 to zero. A separate one-worker check on all 18 single-fit
histories from seeds 517101–18 changed only 517109. Its error at 160
went from .000020 to .000023 and it saved 260 evaluations. The five
spurious planets on 517108 survived. Recovery is possible but rare.

**Paced replication.** On Caeli we replayed 60, 70, 93, 97, 187,
512204, 512205 and 516307 at 85 ms per arrival. Each layout ran twice
with four simultaneous two-worker builds including two identical
controls. We reversed order on the second pass and averaged repeats
within layout. These are selected stress cases.

| Mean explored error | 64 | 96 | 112 | 128 | 160 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Control A | .1173 | .0600 | .1747 | .1877 | .1264 |
| Control B | .1045 | .0611 | .1060 | .0690 | .0656 |
| Extra check | .0931 | .0390 | .0763 | .0656 | .0809 |
| Require unmatched impact | .0891 | .0654 | .0642 | .0496 | .0426 |

At 160 the gated change against the average control was −.0535,
median −.00018, SD .230, 95% layout bootstrap interval −.223 to
+.051. The controls differed by .0608. At 96, 112, 128 and 160
combined, excluding 516307 reverses the mean gain. Timing alone
can change the result. Keep the two [offline comparisons](usage.md#discovery-replay-panel)
available in `39fcbe9`.

**Live regression screen.** Eight Jolly pairs (518201–08) used release
builds of the same search as `39fcbe9`, with extra removal off or
requiring an unmatched impact. Each played one 40-second round at rate
4 against native Gravitoast 7aecdfe, Einsteinbot 9cb828c and e3379be.
Each bot had two logical CPUs, two pairs ran at once, and boundary
load ranged from 8.5 to 17.33. All eight distinct layouts matched on
planets, starting positions and focal seat.

| Mean across pairs | Off | Require unmatched impact |
| --- | ---: | ---: |
| Kills/min | 36.94 | 32.63 |
| Shots/min | 78.38 | 71.44 |
| Points/min | 42.56 | 39.00 |
| Centres within two units at 20 seconds | 22.63 | 23.38 |
| Focal CPU seconds | 51.70 | 51.24 |

Paired kills/min differences were −1.5, +7.5, −4.5, −13.5, +9, −16.5,
−19.5 and +4.5. Mean −4.31, median −3, sample variance 123.71, SD
11.12 and SE 3.93. A 95% paired bootstrap interval for the mean was
−11.63 to +2.81. The exact one-sided sign-flip test for a decrease
gave p=.160, or .125 grouping simultaneous pairs. These games do
not exclude substantial harm.

Among dispatches with a nonempty estimate, zero of 929 control and
ten of 871 experimental dispatches had 24–31 planets and an unmatched
impact. All ten came from 518203 and contained a spurious planet.
The maintained map during search can differ from the published map.
This proxy cannot count actual attempts or attribute a loss to one.

### Learned BEST experiment and independent replays

The [replay index](../scripts/harness/replay-panel.csv) identifies 172
distinct layouts by the planet fingerprint in `metrics.py` (x, y and
radius at three decimals). Match by fingerprint and build, since capture
IDs are local to a database. `time` is configured seconds, `rate` is
energy per second, and `play_ms` is the bot's previous measured duration
when available. Exclusions covered the 25 local training maps and 23
possible training rounds from Jolly. The index includes older versions
for timing checks. Only the 32 newer layouts below were used in this
temporary four-way release replay on Caeli.

For one recorded game per layout we repeated model targeting with the
same state and energy at rate 4. We compared weight 0.6, scheduled BEST
at impact, and both to the current policy. We reconstructed the bonus
from preceding client deaths, used the learned duration where available
and tried a 60-second assumption elsewhere **only in replay**. We scored
on rounded referee planets, excluding arrivals after the round or after a
recorded reposition. Points use the referee bonus at estimated arrival.
Subsequent events stayed fixed. The search omitted live wave proposals.

| Layouts and paired decisions | Change | Commands changed | Hits gained / lost | Estimated points Δ | Energy Δ |
|---|---|---:|---:|---:|---:|
| 20 screen, 2,160 | Discount | 11 | 3 / 0 | +4 | +27 |
| | Forecast | 31 | 0 / 1 | +14 | −4 |
| | Both | 37 | 3 / 2 | +13 | +23 |
| 8 held out, 798 | Discount | 8 | 2 / 0 | +1 | −8 |
| | Forecast | 13 | 1 / 1 | +4 | −46 |
| | Both | 17 | 2 / 1 | +3 | −45 |
| 4 new learned, 284 | Discount | 2 | 0 / 0 | 0 | +23 |
| | Forecast | 4 | 0 / 0 | +2 | +1 |
| | Both | 5 | 0 / 0 | +1 | +22 |

The eight held-out layouts had previously been used for timing and energy
experiments. They were new to the model comparison. A second baseline
run reproduced all 2,958 commands on the first 28 layouts. The four
new learned layouts came from the control arm of the following pilot.

On Jolly, seeds 512133–36 used the mixed field with native Gravitoast,
two physical cores per bot, rate 4 and two 40-second rounds. The
`622fdba` experimental release enabled the schedule on all 488 second-round
forecast decisions and none in the opening rounds. All four paired
layouts and initial spawns matched in each round. Mean one-minute load
at game boundaries ranged from 3.2 to 9.6. Second-round kills/min changed
by +12, +12, −19.5 and −12 (mean −1.88, median 0, variance 266, SD 16.3,
SE 8.16), points/min by −1.5. Even the unchanged first-round policy
differed by −4.88 kills/min (SE 8.38).

That pilot and the earlier audit included the launch sample in the
flight duration. The committed `devtool play-best` and Python audit
subtract it. This changed three forecast commands in 2,958 replays.
The corrected version is the one in the table above. Across 80 earlier
learned-duration maps it still made 19 errors on 2,313 matched kills
versus 39 recorded. Within four ticks of a predicted refresh both made
five errors on 299 kills. The replay clock assumes paced 60 Hz rounds.
Local capture 280 ended near 44.5 Hz. Keep this arm experimental.

## Full records

The links above point to the evidence for each decision. Use the
[benchmark summary](benchmarks.md) for representative measurements of the
current design and the [tournament protocol](tournament.md#9-history-and-strength-tournament-protocol)
for live strength comparisons.

The [main session log](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md),
[estimator experiment tables](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md), and
[performance studies](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md)
are preserved at Git revision `b066bbb`.

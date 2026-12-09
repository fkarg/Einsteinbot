# Benchmark results

**Provenance.** The original benchmark series through 2026-11-27 used main at `58abdf9`. The fog of war and P24 results are from 2026-11-28, on branches p26 and p24. Later entries identify their build or comparison separately. They come from the experiment logs in [`docs/estimator-experiments.md`](estimator-experiments.md) and the landing notes in [`docs/brainstorms/2026-11-13-newtonwars-bot.md`](brainstorms/2026-11-13-newtonwars-bot.md).

**How to read them.**

- Unless stated otherwise each cell is **one run**.
- Recall, spurious, true hits, worlds and truth are as defined in [Terms](estimator-and-targeting.md#terms).
- Captures 54 (second map) and 55 are the same game seen from two connections, so they count as one independent game.

## Estimator: planets found

P13 ([correlated likelihood](estimator-and-targeting.md#3-likelihood-what-the-residuals-really-are)) against the previous estimator (commit 16adc7f, noise proportional to the observed acceleration). Deterministic replays with default settings. Totals over 14 dev worlds (8 synthetic, 6 live captures) and, once, over 13 held-out worlds (8 synthetic, 5 live). Cells are recall / spurious.

| set | 8 paths | 16 paths | 32 paths | 60 paths | CPU |
|---|---|---|---|---|---|
| dev, before | 41 / 79 | 229 / 50 | 296 / 17 | 313 / 8 | 2726 s |
| dev, P13 | 104 / 1 | 179 / 1 | 276 / 3 | 321 / 4 | 592 s |
| held-out, before | 30 / 65 | 173 / 49 | 246 / 19 | 272 / 7 | 3221 s |
| held-out, P13 | 97 / 1 | 159 / 0 | 238 / 0 | 283 / 2 | 466 s |

- Spurious planets almost disappear and CPU falls 4.6-6.9 times.
- Recall is much higher at 8 paths and equal or higher at 60, but lower at 16-32 paths (see [limitations](#known-limitations)).
- Later changes, one run each on the dev set: the white excess-noise term moved 32-path recall 276 → 283. Fixes after code review gave 60-path recall 321 with 6 spurious, CPU 716 s on a shared machine.
- The [parallel QR solver](estimator-and-targeting.md#5-search-and-solver) (P12b) kept the maps (dev recall at 60 paths 300 vs 299 in its own baseline run) and cut CPU 711 → 301 s.

![Belief error layer: magnitude of the difference between the estimated and the true gravity field](images/viewer-57-error.jpg)
*Belief error on capture 57: where the estimated field differs from the truth. The missing planets dominate it.*

## Estimator: keeping up in real time

Capture 55, first map, replayed at its recorded rate of one path every 110 ms (about 9 paths/s, 545 paths, 10 threads on a Mac):

| | result |
|---|---|
| P13 | all 24 planets within 2 units after 128 paths (14 s), none spurious |
| previous estimator | 18 planets (16 within 2 units) after all 545 paths, because it fell behind |

Publish lag is the time from a path's arrival to the publication of a belief that includes it. P18 made the per-path work faster. Two runs each:

| | median | 90th percentile | worst |
|---|---|---|---|
| before P18 | 99-101 ms | 183-184 ms | 462-600 ms |
| after P18 | 62-71 ms | 134-142 ms | 216-317 ms |
| P18 build, jolly quiet | 61-70 ms | 175-176 ms | 278-293 ms |
| slices and refit pre-empted, no refit guard, jolly quiet | 30-31 ms | 81-93 ms | 148-164 ms |
| main f42a6e7, jolly busy | 98-118 ms | 236-266 ms | 386-476 ms |
| fixes branch (pre-emption, refit guard, folded evidence), jolly busy | 30-49 ms | 97-122 ms | 278-296 ms |
| main 72af23e, jolly at load 57-70 | 66-91 ms | 233-293 ms | 359-712 ms |
| P29 resumable full-row refit, jolly at load 57-70 | 61-76 ms | 244-281 ms | 402-862 ms |

At most 1-2 paths are queued with the fixes (3-4 on main when busy). Capture 55 is one game. The first two rows are the Mac; the rest are jolly pinned to 10 cores, "quiet" with nothing else running, "busy" at load average 29-36 from other work (three alternating runs each); compare rows on the same machine and load only. With pre-emption a path that arrives during a search slice or the full-row refit no longer waits for it. Pre-emption alone starved the full-row refit (and with it the covariance and the count-limit check) for up to 300 paths; the guard runs a refit uninterrupted once 8 paths have passed without one (10-15 paths between refits in the busy runs), which costs some of the worst-lag gain. Recall was unchanged at 16, 64, 128, 256 and 545 paths. P29 made the full-row refit resumable. Before, a cut refit was dropped and redone. Now it continues where it stopped. In the last two rows (a tournament was running on jolly), the refit evaluations thrown away fell from 14-60% to 0-1.2%. Estimator CPU per path fell from 216-247 ms to 180-220 ms. Lag is unchanged within the noise at that load.

## Estimator: planet count

In the disclosed-map replays, the default count prior (24 ± 4) and the correct fixed count gave similar results within run-to-run variation. The count-warning and learning tests are recorded in [planet count](estimator-experiments.md#planet-count-in-the-readme-until-2026-11-28).

## Estimator: fog of war

The fog spreads expected unseen planets across locations where the paths so far
might have missed them. Its estimates depend on both the inferred count and how
well the paths cover a location. See the [count and fog contract](runtime-contracts.md#estimator-and-residual-field)
for how these quantities are computed.

Calibration against truth on recorded beliefs (cells of a 15-unit grid off every planet; a cell counts as "observed" when a truth planet missing from the belief has its centre within 100 units). Design: captures 58 (four maps), 60, 67 and 69, 45 decisions; held out: 15 other recorded maps (captures 53, 55-57, 59, 61-64, 66, 68, 70, 71, 73, 76), 103 decisions, run once:

| set | predicted / observed, by bin | Brier (climatology) | unseen count: bias, 90% interval coverage |
|---|---|---|---|
| design | 0.02/0.01, 0.15/0.12, 0.25/0.25, 0.31/0.34 | 0.0675 (0.0806) | -0.06, 0.98 |
| held out | 0.02/0.03, 0.15/0.14, 0.25/0.25, 0.31/0.30 | 0.0677 (0.0759) | -0.94, 0.86 |

The exponent 1.5 was chosen on the design set; held out, the prior alone (no coverage evidence) had a better log score for the unseen count (-2.14 against -2.31) but worse fog reliability (Brier 0.0706). The pull of the unseen planets (root mean square, for hover) covers the missing planets' true field within twice its value on 93% of held-out cells but only 67% within 100 units of a missing planet: their pull is heavy-tailed. Details: [P26 results](estimator-experiments.md#p26-results).

## Targeting

Measured by replaying each recorded decision with the belief the bot had at that moment, then flying the chosen shot on the true map.

| change | what | true hits, before → after | independent games |
|---|---|---|---|
| P15 | rank hits by flight time, wait for energy, 500 ms map wait | 15 → 37 (capture 53), 49 → 91 (54), 22 → 47 (55); hits per 100 energy 11-48% higher | 2 |
| P17 | residual correction | 79 → 84, 143 → 153, 97 → 104, 42 → 47, 109 → 141 on five recorded maps of captures 53-57, with the estimator's work finished before each decision | 4 |
| P20 | skip targets predicted to die first (in-flight shots of all players) | 87 → 93 (53), 95 → 104 (55), 44 → 47 (56), 76 → 78 (57), 252 → 315 (58, four maps; wasted hits 112 → 62, hits per 100 energy 5.1 → 6.1) | 5 |
| P24 | value the round leader's bounty in the hit ranking | points (kills weighted by the inferred bounty) 1,140 → 1,165 and true hits 995 → 985 on captures 53 and 55-68; held out 69-71: points 250 → 262, hits 205 → 208 | 18 maps (54 skipped as a duplicate), 3 more held out |

Caveats:

- P15's ranking was picked among about 9 variants on the same captures, so selection bias is possible.
- P17's gain is almost all in the first half of each map. Counting repeated hits on the same victim position once, it is small but in the same direction. It costs 2-6% estimator time and about 10 ms per decision. Its spreading off the paths was designed on the same captures.
- P20's 0.15 threshold was chosen on the same captures; its kill chances were overconfident beyond 60 ticks of flight (P24 recalibrated them and kept P20's behaviour with a 0.04 threshold). Each decision is replayed separately, not as one continuous game played with the new rule. Cost about 5 ms per decision (worst 53 ms).
- P24's points use the bounty the bot itself infers (the server does not send it), so they assume upstream's default extra-points mode and correct kill attribution. P24 also measured and left out: spending energy near the round end (true hits 1,001 → 1,001), firing before a predicted own death (1,001 → 982), steeper flight ranking while threatened (979 → 981), valuing a kill's energy (995 → 994), and probing unexplored space without a predicted hit (closed loop: 416 kills against 460 without probes over 61 maps, standard error 0.51 per map). Recalibrating the kill chances alone, at P20's threshold, lost 16 true hits (5 held out), so the threshold now keeps P20's behaviour.
- The replays hold the game still while the bot waits, so they overstate the value of waiting.
- **Live**, one run on a shared local server with different opponents: 0.154 hits per decision after P15, against 0.114 in capture 55. Indicative only.

### Historical map-wait experiments

The current client dispatches on the latest belief for the round without a map wait. These measurements describe earlier builds. [Current dispatch contract](runtime-contracts.md#aim-dispatch-and-background-work)

**Staged map wait (P31).** Two independent layouts on Jolly each ran a paired 38-second self-play test with eight targeting clients. Both policies used the same P31 release binary (`d0b4d7071e58`). At 96–191 fitted paths, median pending request age fell from 352 to 161 ms and from 334 to 162 ms. At 192 or more it fell from 503 and 409 ms to 0 ms in both pairs. In seconds 15–38, estimated energy-to-recorded-decision p95 fell from 957 to 584 ms and from 1,089 to 736 ms. This ends before command send. Search alone still took 463 and 470 ms at p95 with staged wait on. All bots used the same policy within each round, so these runs measure live timing under self-play. See [P31 experiment details](brainstorms/2026-11-13-newtonwars-bot.md#p31-verification).

**Opening map wait.** In this pilot, for the first five seconds of an observed round, online targeting used the latest belief immediately once the player positions and map agree on the boundary. On two paired Jolly layouts against Savo, median first launch fell from **956 to 565 ms** and median opening map wait fell from **301 to 0 ms** (release builds `e63b09724a81` and `035c535e2903`, SHA-256 prefixes). In a separate four-layout screen, adding three speed-3 probes raised our five-second completed paths from 7 to 15 and lowered round kills from 24 to 18. [Opening trial setup and results](brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen)

### Candidate search and verification

**Why short flights win.** Map error grows along the path. On capture 55, the bot's shots replayed on the true map hit in:

| flight time (ticks) | true hits |
|---|---|
| under 30 | 5 of 7 |
| 30-60 | 9 of 17 |
| 60-100 | 3 of 20 |
| 100 or more | 1 of 32 |

**Newton candidate experiment.** Two damped Newton steps use the simulated change in a shot's endpoint to refine its launch velocity. In a single-core release replay on Jolly (`ade1c6a63b10`, simulator `36b9bed`), they found **355 confirmed hits versus 338** for three fixed-point corrections on 480 mature inputs from three independent held-out maps. Both methods used the same exact collision verifier and bounded projectile race check. Whole-shortlist p95 from a prepared snapshot rose from 12.79 to 13.26 ms. Confirmed choices ready within 9 ms fell from 148 to 139. [Replay setup and results](brainstorms/2026-11-13-newtonwars-bot.md#differential-equation-follow-up)

A separate live experiment (`e2b39963d6fe`) ran both methods on two new layouts with eight clients. A background worker received snapshots at ordinary aim dispatch and only logged its choices. Neither method returned a pick within 9 ms of energy receipt. The shadow timing includes the time before dispatch, which the snapshot replay excludes. [Live shadow results](brainstorms/2026-11-13-newtonwars-bot.md#differential-equation-follow-up)

**RK4 ordering in ordinary targeting.** An Apple Silicon release replay used 173 decisions from four independent maps (captures 183, 185, 186 and 187) with 96 or more fitted paths. The RK4 implementation confirmed 128 shots on the disclosed maps, up from 125, and selected the same controls on 164 decisions. Serial aim median/p95 fell from 169/445 ms to 13/75 ms (baseline binary `25eed45ac81a3ece`, candidate `2769e71ed070d745`). Of 137 selected shots, 133 came from the first eight exact checks. The 38 decisions that reached the full search took 186 ms at p95, up from 157 ms for the same decisions. On a 106-decision subset with three aim workers, median/p95 fell from 61/149 ms to 7/30 ms and confirmations rose from 73 to 74 (`9516850bb1de09db` and `b5292d22469bf009`). The replay measured the production targeting policy on recorded snapshots with fixed player positions. It includes aim work and excludes worker queueing and command delivery.

**Legacy Newton preparation.** These trials compared candidate integration, route verification, and background scheduling. See the [runtime reference](runtime-contracts.md#aim-dispatch-and-background-work) for the current preparation options.

An Apple Silicon release replay based on `cb7222a` (binary SHA-256 prefix `7c8566605a93`) used 538 late decisions from two independent disclosed maps (captures 186 and 187). The adaptive solver confirmed 243 shots on the disclosed maps with recorded rosters, compared with 242 for coarse Verlet and 252 for fixed one-tick RK4. Of those, 120, 118 and 126 flew at least 24 ticks. Median paired preparation time rose 1.3% from coarse Verlet, and preparation plus verification p95 rose from 20.63 to 21.09 ms. All three methods chose the same shots on the 16 mid-game decisions in these captures. A second release replay using the runtime solver (`9c0c3a4a812f`) reproduced the adaptive results on all 151 repeated decisions.

In an M4 release replay of 300 mature snapshots from three maps (captures 95, 96 and 98), excluding debris from 300 cold cache refreshes raised the number of deliberate paths cached from 90 to 625 and removed 1,108 debris paths. Race predictions were identical. Forecast p95 rose from 5.79 to 6.41 ms because debris goes through fresh simulation. The replay used the recorded physical maps and rosters without residual grids, and compared `a058697` with the debris exclusion.

On an eight-client Jolly layout, moving recording to a batched writer brought mature prepared-shot latency from **71–126 ms to 14–16 ms p95** across two runs in reversed order (110 baseline and 154 queued sends, releases `3e868a6c`, `80a75f1d` and `0e55ec8d`). Worker wakeups were active in both arms. Exact verification took **14–16 ms p95** in the queued runs. A separate generation-only comparison across two layouts changed mature latency by −20 ms and +144 ms at p95. These runs used the opt-in prepared-shot lane. [Live latency and route preparation experiments](brainstorms/2026-11-13-newtonwars-bot.md#prepared-targeting-and-firing-latency-experiments)

The energy–time–offset shortlist confirmed **165 vs 145** prepared hits across 320 matched decisions from four disclosed captures. With the independent forecast worker, **57 of 181** mature prepared sends finished within 10 ms at eight-client load on two Jolly layouts (release `4290c608`). Receipt to socket write was **16–17 ms p95**. In a separate trace on the same two layouts, sending velocity and angle in one write raised actual next-tick launches from **73/172 to 152/165** matched mature prepared shots. [Frontier, forecast, and server timing experiments](brainstorms/2026-11-13-newtonwars-bot.md#prepared-shot-frontier-and-continuous-projectile-forecasts)

**Fractional fallback.** A local angular correction gained **26 oracle race-safe hits and lost one** across 53 sampled ordinary fallback decisions from two disclosed replay groups, while preserving ordinary predicted hits. Candidate-only p95 was about 1 ms on M4. Adding precise Newton headings also preserved 168 previous prepared choices and filled 12 of 320 matched decisions, with 11 oracle race-safe hits. Verification p95 was 5.95→6.14 ms in the prepared replay. Both paths keep integer energy and verify the exact .001° wire angle. [Fractional and opening experiments](brainstorms/2026-11-13-newtonwars-bot.md#fractional-follow-up-and-opening-probe-experiments)

When fallback refinement yields no hit, aiming can now retry a recent measured near miss from the same placement. In 49 recent Savo fallbacks, the prototype found two fit-confirmed candidates. The duel server withheld its planets, so this replay did not confirm a live gain. In the runtime regression for capture 124, the exact speed-10 choice changed to 157.013°. The paired release replay of that decision added 0.90 ms median worker time (M4, runtime change from `045d154`). [Measured retry results](brainstorms/2026-11-13-newtonwars-bot.md#background-work-measured-retries-and-spawn-waves)

Prepared verification checks up to three close choices against a shorter-range residual from the same belief. The signal can prefer an agreeing route to the same target without vetoing a hit. In an M4 release replay of 145 decisions on 16 disclosed layouts, the extra checks ran on 20 decisions and added 0.11 ms p95 in those cases. Both versions yielded 59 oracle race-safe hits. [Disagreement measurement](brainstorms/2026-11-13-newtonwars-bot.md#background-work-measured-retries-and-spawn-waves)

![One decision with its shot review: predicted versus observed path](images/viewer-57-d937.jpg)
*Decision #937 on capture 57: the bot predicted a hit on player 6 (dashed path, simulated on its map). The observed shot (white) leaves that prediction after 19 ticks and ends on a planet surface. Six true planets were still missing at this point (dashed red rings, several near the launch). The inspector exists to show this gap between prediction and reality.*

## Residual correction on held-out shots

An Apple Silicon release replay based on `a18a099` rebuilt the recorded residual fields from the fitted path prefixes. The captures (179, 183, 185, 186 and 187) used build `71fddf5` and represent five distinct layouts. The comparison used the same fitted planets and 25-substep Verlet simulation with the correction enabled and disabled. It scored deliberate shots launched after the belief snapshot and excluded terminal samples.

For correction peaks below 0.002 acceleration units and launches over 20 units from earlier deliberate launches, median 40-tick error fell from **0.052 to 0.0053 world units**. The correction helped in 355 of 377 shot–snapshot pairs, from 156 distinct shots on three layouts. The disclosed-map replay had median error of about 0.000046 units on the same pairs. These are trajectory measurements on held-out launches.

On the same five layouts, replaying 1,071 predicted-hit decisions with current targeting changed one choice when checking the shorter-range residual and two when checking the planets alone. All three switches preserved the disclosed-map geometry and race result under the frozen dispatch roster.

## Long-round compute

Targeting now ranks predicted hits before checking old planet impacts. The chosen shot's diagnostic and the fallback policy query a shared spatial index. SQLite stores append-only history chunks and each decision's dispatch-time prefixes.

A local headless referee on Apple M4 ran one seeded round per workload for release build `06764a0` and this change. Each pair used the same disclosed planet layout and an eight-player lobby, filled with dummy clients as needed. These timings cover recorded aims and referee kills in the final 15 seconds of play.

| Targeting clients | Round length | Aim p95 before → after | Non-self kills by targeting clients before → after |
|---:|---:|---:|---:|
| 1 | 36 s | 198 → 93 ms | 14 → 15 |
| 4 | 36 s | 618 → 136 ms | 34 → 39 |
| 8 | 105 s | 4,509 → 245 ms | 15 → 62 |

The eight-client candidate's opening aim p95 was 212 ms. The capture recorded 3,941 completed paths, up from 2,108, and late median pending paths rose from 4 to 12. The median late decision row shrank from 349 KiB to 70 KiB, excluding the separately stored history chunks. The matches generate different trajectories, so the results measure the combined change under live load. Game strength and the contribution of each individual optimization need separate comparisons.

Search maintains the best two rows per cell as paths arrive. On local capture 96, preparing the same 1,000 rows after 2,000 paths (121,625 observed rows) took **4.59 ms before and 0.31 ms after**, medians of alternating release-build measurements against `06764a0`. All five checkpoints retained the same rows and order. The search keeps every surface likelihood term.

Full-row polish and residual correction retain all fitted paths and still grow with the accumulated evidence. An isolated five-worker replay across 14 hit decisions on eight local maps held the planet geometry and noise mask fixed. A 12,000-row budget for residual smoothing kept all 14 shot choices and reduced late median smoothing from about 19 ms to 3.7 ms. That experiment measured aiming on a frozen map with a stratified sample of whole paths. Fit quality and covariance still need evaluation with a bounded evidence set.

Targeting now checks for planet collisions in the same pass that sums gravity. In a paired single-core release replay on Jolly (binary `f8489881e36b`), fusing the passes reduced mature aim p95 from **270 to 247 ms** compared with the algorithm in `1d7cfbb`. All 324 full decisions agreed across three independent disclosed maps. The comparison uses the same captured input for both variants and measures search time without live worker or socket contention.

## Server byte budget

- **Its real rate.** The refill is the server's step rate divided by three. Measured on jolly from a LAN address (P28): 19.9 bytes per second with `throttle 16` (59.7 steps per second), more than 187 bytes per second for an unthrottled server under Xvfb. A Mac server measured at 30.5 steps per second refills only about 10 bytes per second.
- **How much is used.** Over 59 recorded sessions (captures up to 78, local servers with `rate 5`), a bot sent 7.2 bytes per second on average and 10 at most; energy requests took 21% of the bytes, and 23% of the shots repeated the previous velocity, which the client now omits. Replayed through a 10-byte-per-second allowance, no session dropped below 460 of 512 bytes. In normal play the budget does not bind; it protects against slow servers and long bursts.
- **Closed loop with the limit enforced (P28, jolly).** Three single-connection bots, each from its own non-exempt address (LAN IPv4, LAN IPv6, Tailscale), server `throttle 16 rate 3 limit 200.01 roundtime 45`, 50 minutes, 44 full maps. No connection was closed for the rate limit and no shot was deferred. Each bot sent 4.3-4.5 bytes per second (worst 10 s: 98 bytes, worst 60 s: 351); the client's allowance never fell below 506 bytes, and the outbound log replayed through a 10-byte-per-second server allowance never below 498. The velocity line was omitted on 6% of shots in these games (23% in the older local captures). The step-rate estimate, and with it the assumed refill, dipped to 7-8 bytes per second at times on the loaded host (true refill 19.9): conservative, but it means the measured step rate can read low under load.
- **Bursts revisited.** P24 dropped spending the energy before the round end and firing before a predicted own death after replays that ignored the byte limit. Neither needs more than one shot per energy report, about 10 bytes per second, and the allowance stayed above 498 bytes at every moment of the closed loop, round ends and own deaths included. The limit therefore removes nothing these policies would fire, and P24's results (no gain, and a loss) stand. Deciding again 250 ms after a predicted hit instead of a second later, to fire several hits in a burst, was measured in the same closed loop against the default and left out: kills 296 against 326 (-0.68 ± 0.42 per map).

[P28 landing notes](brainstorms/2026-11-13-newtonwars-bot.md#p28-landed-2026-11-28-branch-p28-fe6e246-merged-e26966c-fmt--tests-green)

## Map changes

Detection of [map boundaries and end cards](runtime-contracts.md#transport-recording-and-round-boundaries) (P19), tested on recorded captures with the `Planets` messages hidden:

- 294 of 294 later map boundaries detected, with no false detection.
- 11 of 11 end cards caught, median 2.4 s after the last finished shot and at most 4.7 s.
- 13 false end-card detections that paused firing (6.7 s in total) in captures 36–57. The slower games in captures 2–21 had 71 false detections and 331 s of pauses.

## December runtime measurements

### Estimation, recording and display

- **Opening birth priority.** In an optimized M4 replay at 85 ms per path, the first useful field estimate arrived a median **6.8 ms earlier** across four distinct recorded maps and **20 ms earlier** across eight synthetic maps, with two repeats per layout. The threshold is half the flat-map error in explored space. The captured median final field error was effectively unchanged. [Build, workloads, and limitations](brainstorms/2026-12-03-performance-architecture.md#broader-m4-opening-replay)
- **Estimator noise fit.** Accumulating each innovation as the Kalman filter computes it reduced median mature noise-fit time from **11.4–11.8 ms to 8.9 ms** in two optimized M4 replays of the same recorded map. Deterministic estimator checkpoints agreed on three distinct layouts. [Noise-fit experiments](brainstorms/2026-12-03-performance-architecture.md#december-9-noise-fit-follow-up)
- **Capture recording.** In a paced one-minute replay of capture 280, the optimized recorder with coverage history and 50 ms batches wrote **41.42 MiB**, down from **93.92 MiB** at `af4b39e`. The resulting database shrank from **30.73 to 10.04 MiB**. All 4,410 records matched after restoring decision history. This was one recorded map and one run per build. The measurement counted SQLite writes including the rollback journal, with no socket traffic or aim searches. [Recording format](usage.md#recording)
- **Concurrent capture access.** In a second optimized comparison on that same recorded minute, enabling WAL reduced SQLite writes from **41.49 MiB** at `8b0aa35` to **35.89 MiB**, including checkpoints and close. Both builds used full commit synchronization, retained the same **10.04 MiB** database, and reproduced all 4,410 records. One run per build, with no concurrent viewers, socket traffic, or aim searches. [Live viewer access](usage.md#recording)
- **Terminal display.** In an optimized macOS arm64 test with 16 bots and 40 input messages, the median snapshot and redraw fell from **108 to 93 µs** at 120×40 and from **64 to 57 µs** at 80×24 versus `82afcb0`. Five batches per size used a Ratatui test backend, without terminal I/O or gameplay. [Live view](usage.md#live-view)

### Live targeting

- **Firing control.** Counting energy locally, arming shots two ticks ahead and dropping the map wait cut the median delay from affordable energy to launch from **42 ticks to 1**. The test used four alternating pairs of 120-second runs on a local server at rate 4, one bot against three sample bots, with 10 maps per arm and development builds on a loaded host. Kills per minute showed no loss: a paired mean of +1.4, against a pair spread of about 9. A pre-registered follow-up of 60 seeded pairs with identical maps (against an older build that also lacked one later fix) measured **+0.75 kills per minute** [+0.06, +1.44]. [Live results](brainstorms/2026-12-04-compute-tiers-and-precompute.md#p6-results)
- **Hit model, hit centring and opponent shot forecasts (P7–P9).** In disclosed-map replays the hit model added 97 true hits and the forecasts cut shots at already-doomed targets from 81 to 37. In games, 60 seeded pairs each against three sample bots showed no significant kills/min change: +0.42 [−0.40, +1.23] for centring plus forecasts, then +0.13 [−0.82, +1.09] for the hit model. [Results](brainstorms/2026-12-04-compute-tiers-and-precompute.md#h2-results)
- **Background wave candidates.** In Jolly release builds on 16 independent six-player layouts, eight pairs per rate, supplementing ordinary search raised kills/min from **35.1 to 45.1 at rate 8** and from **25.0 to 29.7 at rate 4**. The rate-4 interval still allowed a small loss. Search p95 changed by +2 and −3 ms, respectively. [Builds, workloads and timing](brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave)
- **Cancel obsolete aims.** On eight fresh paired six-player rate-8 layouts on Jolly, cancelling ordinary aims after a roster change cut the already-affordable request-to-launch p95 from **334 to 200 ms**. Every layout had a lower share of these launches taking at least 200 ms. Kills/min rose from 44.8 to 47.4, with a paired 95% interval of −7.9 to +13.1 for the difference. [Builds and timing](brainstorms/2026-11-13-newtonwars-bot.md#cancelling-obsolete-aims-and-searching-nearly-affordable-controls-first)

## GPU screening experiments

The live bot uses CPU workers. Shadow tests on eight recorded tournament decisions measured coarse physical trajectory simulation through GPU readback. On Apple M4, three CPU workers took 2.5–3.8 ms median for opening batches of 92–138 candidates, versus 9.4–24.7 ms for Metal. Mature batches of 736–1,518 candidates sometimes improved median time, but Metal plus CPU hit confirmation improved p90 on only one of four snapshots. Shortening the horizon to 48 samples still lost to CPU at p90. The full-horizon Metal pass recovered 32 of 33 Rust-predicted hits. CPU confirmation can reject an inaccurate GPU prediction, but it cannot recover a candidate the GPU omitted.

The native Vulkan probe on jolly’s RTX 3070 took 7.1–14.4 ms median and matched all 33 hits against its scalar C reference. The two prototypes used separate native shaders. Neither measured full targeting, near-miss retention for refinement, or contention with the live estimator. A portable backend needs measurements on both M4 and x86 NVIDIA. A useful follow-up would test whether extra CPU-confirmed candidates improve mature-round shots within the existing decision deadline.

The early estimator replay found that three CPU workers could improve map quality on the same evidence under timed arrivals. Doubling the allowed slices made no difference when each path could settle. The sampled fit reports spent more time jointly fitting candidate planets than generating or screening them, so the measurements favor testing opening CPU allocation before a GPU seed-screening pass. The [experiment notes](brainstorms/2026-11-13-newtonwars-bot.md#targeting-latency-and-opening-map-compute-2026-11-28) record the fixtures, timings, and limitations.

## Known limitations

- Recall dips at 16-32 paths, mostly on synthetic worlds the old estimator had already completed. The estimated model-error [scale $s$](estimator-and-targeting.md#3-likelihood-what-the-residuals-really-are) then sits at its upper bound and absorbs part of the missing planets' signal. At about 9 paths/s this window passes in 2-4 s.
- The default cap is 32 planets. Servers with more than 32 planets need `--planets N` or `--learn-planets`; the count-limit warning says so once the map is at the cap (tested up to 28 planets). A misplaced planet at a correct cap could also raise it; no such case was seen.
- Information probes are off. The covariance-based probe of earlier builds rarely fired, because the covariance was usually not available yet at decision time (since the fixes branch it exists more often). P24 replaced it with a cheap coverage probe, which cost kills in a closed-loop game.
- The evidence prior (1/20 per planet), the planet-count prior, the interpolation variance and the prior on the noise scalars are heuristics.
- The fog of war and its count posterior are heuristics with measured calibration on 24-planet maps only; held out they under-predict the unseen count by about one planet, and the pull near a missing planet is often larger than shown.
- Most cells above are one run, and live worlds vary by several planets between runs of similar configurations.
- Bit-for-bit parity of the bot's simulator with the engine is not established; an audit on two captures matched most shots closely but had individual errors up to 13.46 units ([details](map-inspector.md#simulator-parity-with-the-engine)).

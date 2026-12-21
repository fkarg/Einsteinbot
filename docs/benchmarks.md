# Benchmark results

Selected measurements behind the current design. Each result describes the
builds and workload in its linked report. The live measures come from paired
games; replay measures hold the input paths or decision snapshots fixed.

## Live policy comparisons

Each row compares two release policies on matched initial layouts on Jolly.
Subtract control from variant **within each layout**, then take the median.
Brackets show 95% bootstrap intervals for that median. SD is the sample
standard deviation of the differences. The counts show better / tied / worse.
All rounds here lasted 40 seconds.

| Change and unit | Logical CPUs | Layouts | Median [interval] | Mean ± SD | Counts | Range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sparse until 96 vs ordinary, kills in first 15 s | 2 | 12 | +4.5 [+0.5, +5] | +3.67 ± 3.37 | 9 / 2 / 1 | −1 to +10 |
| Same games, kills/min over full round | 2 | 12 | +10.5 [−7.5, +17.25] | +5.12 ± 15.29 | 8 / 1 / 3 | −19.5 to +21 |
| Continuing refinement vs switch at 96, kills/min | 2 | 8 | +2.25 [−3, +16.5] | +5.81 ± 10.86 | 5 / 0 / 3 | −6 to +24 |
| Same refinement comparison, kills/min | 10 | 16 | −6.75 [−9.75, 0] | −4.22 ± 7.98 | 4 / 1 / 11 | −13.5 to +12 |
| First blind duel shot capped at 10 vs uncapped, kills/min | 2 and 4 | 12 | 0 [−1.13, +1.88] | +1.00 ± 4.00 | 5 / 3 / 4 | See separate budgets in report |
| Wave-1 optimizations (`342fb6b` vs `aa35d26`), kills/min | 2 | 18 | +2.25 [−3.83, +7.58] | +2.08 ± 12.8 | 11 / 1 / 6 | −30 to +25.5 |

- [Opening](native-opening.md) used the `16418fd` policy at energy rate 4 against
  Gravitoast `7aecdfe` and Einsteinbot `9cb828c` and `e3379be`. The gain
  in early kills is clearer than the full-round effect.
- [Refinement](whole.md) used `1e9e768` plus the refinement changes in the
  same four-player format. The ten-CPU panel repeats all eight two-CPU
  layouts and adds eight new ones. The comparison changes both fitting
  and selection. The live default since `b318a53` continues refinement
  with one ordinary worker. Two through six ordinary workers remain untested
  in this comparison.
- [Duel comparison](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md) used Einsteinbot `1e9e768` against
  Gravitoast `7aecdfe` at rate 2. Across 12 other layouts, default Einsteinbot
  led by a median 1.5 kills/min at both two and four CPUs.
- [Duel opener](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md#slower-blind-openers) compared the cap in `54004c2`
  with `b318a53` against Gravitoast at energy rate 2. We averaged both
  budgets per layout. The time between launches fell in 21/24 pairs,
  by a median 1.97 s at two CPUs and 1.84 s at four. Neither of the
  first two commands hit on frozen geometry in either arm. The cap saves
  time to the next launch. Its effect on kills remains uncertain.
- **Wave-1 (`342fb6b` vs `aa35d26`)** ran 18 paired 40 s self-play rounds
  (`seeds 521300–521317`, 18/18 matched planets and spawns, 24 hidden planets,
  energy rate 4, 2 logical CPUs per focal bot against three `aa35d26`
  opponents). Details and combined offline measurements are immediately below.

## Wave-1 algorithmic and systems optimizations (`aa35d26` vs `342fb6b`)

All numbers below compare `--release` builds of `342fb6b` against the `aa35d26`
baseline on Apple M4 (`aarch64`) and Jolly (AMD Ryzen 9 9950X3D, `x86_64`).
See [Engineering the last millisecond](engineering.md) for how each change works
and [Dead ends and reversed ideas](experiment-guide.md#dead-ends-and-reversed-ideas-so-we-dont-repeat-them)
for the sub-hypotheses that were rejected or reverted along the way.

### Live 18-pair self-play on Jolly (2 CPUs, 40 s, rate 4, 24 hidden planets)

| Metric (`342fb6b` vs `aa35d26`) | Baseline → Wave-1 | Mean Δ | Median Δ [95% boot CI] | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: |
| Focal CPU per game | 55 → 51 s | −7.3% | — | — |
| Full-round `kills/min` | 37.8 → 39.9 | +2.08 (SD 12.8) | +2.25 [−3.83, +7.58] | 11 / 1 / 6 |
| Full-round `points/min` | 46.5 → 49.7 | +3.17 (SD 12.7) | +6.75 [−2.92, +8.50] | 12 / 1 / 5 |
| Full-round `shots/min` | 82.2 → 86.5 | +4.33 (SD 14.4) | +6.0 | 11 / 0 / 7 |
| Full-round `energy/shot` | 11.6 → 11.5 | −0.061 | −0.055 [−0.373, +0.261] | 8 / 0 / 10 |
| `@0–15 s` `kills/min` | 24.9 → 25.6 | +0.67 | 0 | 8 / 2 / 8 |
| `@0–15 s` `shots/min` | 66.2 → 72.0 | +5.78 | +6.0 | 11 / 1 / 6 |
| `@15–30 s` `kills/min` (handoff + `sparse_bridge`) | 44.7 → 51.8 | +7.11 | +6.0 [−1.78, +15.8] | 10 / 3 / 5 |
| `@15–30 s` `points/min` | 53.8 → 62.2 | +8.44 | +10.0 [−0.67, +16.7] | 13 / 2 / 3 |
| `@15–30 s` `kills/deliberate launch` | 0.484 → 0.524 | +0.040 | +0.054 | 12 / 0 / 6 |

As an 18-seed self-play pilot, the full-round `kills/min` confidence interval
still spans zero (`[−3.83, +7.58]`, 95% *t* CI `[−4.29, +8.46]`, range `−30` on
seed 521305 to `+25.5` on seed 521314). Focal CPU, mid-game accuracy and points
during the 15–30 s ordinary handoff, and every offline workload below all move
in the same positive direction without inflating `energy/shot`.

### Combined offline workloads (`342fb6b` vs `aa35d26`, `--release`)

| Hardware | Workload (independent worlds / captures) | Metric | Baseline → Wave-1 | Change |
| --- | --- | --- | ---: | ---: |
| Apple M4 | Deterministic `eval` (7 worlds: `synth:7001..7004:24`, `capture:179,185,186`, 60p, 1t) | CPU / recall@2 / spurious / unexp. RMSE | 46.54 → 29.29 s / 152 → 155 / 6 → 5 / 1.299 → 0.671 | **1.59×** CPU, −14.9% evals, **1.94×** lower RMSE |
| Apple M4 | Non-LM overhead (`capture:186`, 160p, `period=0`, 1t) | `cpu/p` / `residual_corr` / `diagnostics` | 4.55 → 2.43 ms / 404.6 → 114.9 ms / 83.6 → 50.5 ms | **1.87×** / **3.52×** / **1.66×** |
| Apple M4 | Paced `schedule` `t=1` (same 7 worlds, 120p @ 45 ms) | recall@2 / `deaths_ms` / `oq_ratio` | 141 → 159 / 1255 → 168 ms / 0.1448 → 0.1035 | **+18** recall, **7.47×** deaths, **−28.5%** `oq_ratio` |
| Apple M4 | Paced `schedule` `t=2` (same 7 worlds, 120p @ 45 ms) | `deaths_ms` / `p90_lag` / `oq_ratio` | 1061 → 168 ms / 67.9 → 52.7 ms / 0.1276 → 0.1010 | **6.30×** deaths, **−22.4%** p90 lag |
| Apple M4 | `prepared-verify` (5 captures `179,181,183,185,186`, 185 cases) | `wave_build` / `reuse` / early ordinary p50 (16–95p) | 6.65 → 3.73 s / 3.24 → 2.04 s / 42.21 → 4.91 ms | **1.78×** / **1.59×** (hits 145→146, `avg_v` 18.72) / **8.60×** |
| Apple M4 | `wave-replay` (live `1.25°`, 20 cases) | total wave / RAM / oracle hits | 390.2 → 220.2 ms / 4649 → 2089 KB / 265 → 271 | **1.77×** wave (**2.61×** `filter_setup`), **2.23×** less RAM, **+6** hits |
| Jolly (9950X3D) | Deterministic `eval synth:7001:24` (60p, 1t) | CPU / recall@2 | 7.55 → 3.94 s / 24/24 | **1.92×** CPU, RMSE identical to 11 digits |
| Jolly (9950X3D) | Paced `schedule synth:7001:24` (120p @ 45 ms, 2t) | `deaths_ms` / `oq_ratio` | 1261.9 → 83.7 ms / 0.1699 → 0.1040 | **15.1×** deaths, **−38.8%** `oq_ratio` |

**Overlap vs orthogonality.** Individual Wave-1 commit speedups (fused LM
derivatives, Bryson–Frazier smoothing, $O(K)$ death pruning, and the sparse
bridge) share estimator CPU budgets and cannot be multiplied together — the
combined `342fb6b` vs `aa35d26` table above is the authoritative end-to-end
measure. By contrast, changes across separate subsystems (exact gravity and
RKN4 screening in targeting, quadratic Taylor cells in the background wave,
and LM/smoother/death optimizations in the estimator) are largely orthogonal
and compose on their respective workers.

The following component studies used earlier builds. Each isolates a
different change. Their improvements cannot be added to predict today's score.

## Estimator: planets found

The correlated-noise model reduced spurious planets from **7 to 2** at 60 paths
in a held-out panel of 13 worlds (eight synthetic and five captured), while
total true planets found within two units rose from **272 to 283**. Recall was
lower at the 16- and 32-path checkpoints. [Panel and build details](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-planets-found)

## Estimator: keeping up in real time

On a timed replay of capture 55's first map, feeding one completed path every
110 ms, the estimator found all **24 planets within 2 units after 128 paths**.
The preceding fit had found 16 within two units after all 545 paths because it
fell behind. This result is one independent game. [Timed replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-keeping-up-in-real-time)

## Estimator: fog of war

The inspector's fog model was calibrated on 24-planet maps. In the held-out
set it underestimated the number of unseen planets by about one on average.
Unseen-planet risk and local fit uncertainty are separate displays.
[Calibration](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-fog-of-war)

## Targeting

Adding the residual field improved disclosed-map hit counts on five maps from
four independent games, with most of that gain in the first half of each map.
In a separate held-out trajectory test, small corrections reduced median
40-tick path error from **0.052 to 0.0053 world units**.
[Hit replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#targeting) · [Held-out trajectories](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#residual-correction-on-held-out-shots)

### Candidate search and verification

On 173 mature decisions from four independent maps, using RK4 to order proposals
cut serial search p95 from **445 to 75 ms**. Confirmed hits rose from 125 to 128.
The replay fixed player positions and measured search time without worker
queueing or command delivery. [Builds and fallbacks](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#candidate-search-and-verification)

### Live targeting

- **Background wave candidates.** Eight paired six-player layouts at rate 8 went from **35.1 to 45.1 kills per minute**. Eight separate rate-4 pairs went from **25.0 to 29.7**, with the interval still allowing a small loss. [Workload and builds](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave)
- **Firing control.** The energy ledger, scheduled sends and removal of the map wait reduced median affordability-to-launch delay from **42 ticks to 1** in four alternating local run pairs. A separate 60-pair follow-up found **+0.75 kills/min** with a 95% interval of +0.06 to +1.44 against an older build that also lacked one later fix. [Firing trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#p6-results) · [Confirmation](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#h1-results-harness-and-p6-confirmatory-2026-12-04)
- **Stale aim cancellation.** In eight fresh paired rate-8 layouts, already-affordable request-to-launch p95 fell from **334 to 200 ms**. The change in kills per minute was inconclusive. [Roster changes](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#cancelling-obsolete-aims-and-searching-nearly-affordable-controls-first)

## Server byte budget

A 50-minute loop with three bots on non-exempt addresses (44 full maps)
logged no rate-limit disconnect or byte-deferred shots. The lowest modeled
credit was 506 of 512 bytes. [Settings and limitations](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#server-byte-budget)

## Map changes

With disclosures hidden, the detector found **294 of 294** recorded later
boundaries with no false boundary. It found all 11 end cards, with a median
delay of 2.4 seconds from the last finished shot. Thirteen false end-card
detections caused 6.7 seconds of pauses in captures 36–57. [Replay results](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#map-changes)

## GPU screening experiments

On eight recorded decisions, Metal readback made the opening screen slower than
three M4 CPU workers. A few mature batches ran faster, but the improvement was
inconsistent once CPU hit confirmation was included. [Hardware and workloads](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#gpu-screening-experiments)

See [Experiments and lessons](experiment-guide.md) for trials that did not earn
a place in the default. The [full benchmark archive](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md)
includes recording overhead, UI timings, and other component comparisons.

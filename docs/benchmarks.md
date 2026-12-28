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
| Wave-2 targeting `1C` (`197aeb6` vs `c73af71`), kills/min | 2 | 18 | +3.0 [+0.67, +9.33] | +4.83 | 12 / 0 / 6 | See ablation below |
| Cumulative Wave-1 + Wave-2 (`7866fd2` vs `aa35d26`), kills/min | 2 | 24 | +10.5 [+0.63, +10.2] | +5.50 ± 12.0 | 15 / 0 / 9 | −16.5 to +25.5 |
| Same cumulative games, `@0–20 s` kills/min | 2 | 24 | +9.0 [+1.50, +15.6] | +8.62 | 18 / 0 / 6 | See breakdown below |

- [Opening](native-opening.md) used the `16418fd` policy at energy rate 4 against
  Gravitoast `7aecdfe` and Einsteinbot `9cb828c` and `e3379be`. The gain
  in early kills is clearer than the full-round effect.
- [Refinement](whole.md) used `1e9e768` plus the refinement changes in the
  same four-player format. The ten-CPU panel repeats all eight two-CPU
  layouts and adds eight new ones. The comparison changes both fitting
  and selection. The live default since `b318a53` continues refinement
  with one ordinary worker. Two through six ordinary workers were untested
  in this comparison; see [the later runs on margo](#sparse-refinement-against-the-switch-at-96-paths).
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
  opponents).
- **Cumulative Wave-1 + Wave-2 (`7866fd2` vs `aa35d26`)** ran 24 fresh paired
  40 s self-play rounds (`seeds 521600–521623`, 24/24 equal planets and spawns,
  24 hidden planets, rate 4, 2 logical CPUs per focal bot against three
  `aa35d26` opponents). The targeted **Wave-2 targeting ablation** ran 18
  paired rounds (`seeds 521500–521517`) in the same setup against `c73af71`.
  Full breakdowns and offline workloads follow immediately below.

### Sparse refinement against the switch at 96 paths

Two builds of `31f7473` played in the same matches on margo (Core Ultra 5 125H
laptop, 2026-12-29, 60 s): one always keeps refining sparse, the other always
switches to ordinary at 96 paths. The live bot refines with one ordinary worker
(up to 3 logical CPUs) and switches with more. Kills/min, mean with 95% margin
over matches:

| CPUs per bot | Matches | Refine | Switch | Switch minus refine | Switch better |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 E-core | 13 | 44.4 | 36.2 | **−8.3 ± 6.6** | 3 |
| 2 E-cores | 13 | 55.8 | 48.0 | **−7.8 ± 5.5** | 2 |
| 2 P-cores (4 threads) | 13 | 62.8 | 60.1 | −2.8 ± 5.6 | 5 |
| 2 P-cores and 4 E-cores (8 threads) | 12 | 41.2 | 38.9 | −2.3 ± 8.2 | 6 |

The first three rows had two bots per policy at each level (four for one
E-core) and two dummies. The last had one bot per policy, so its kills do not
compare with the others. Clocks fell during the runs, equally for both.
No level favours the switch, but the last two margins allow a gain of 3 and
6 kills/min. Refining already adapts to the machine: from 50 to 60 s,
sparse was behind 99%, 78%, 48% and 17% of its aiming decisions, because it uses ordinary
whenever that map is quiet. Faster machines with four or more CPUs are untested
with this version.

### Sparse opening for several clients

Until 2026-12-23 only a lone client ran the sparse opening. Now every aiming
client does. Four clients in one process played six seeded 20 s openings both
ways on an M4 laptop, energy rate 2, planets hidden. Kills/min per bot, mean
paired difference with 95% *t* intervals. They count the whole lobby, so they
show faster learning rather than an advantage over other bots.

| Seconds | Off | On | Difference |
| --- | ---: | ---: | ---: |
| 0–5 | 0.0 | 2.5 | +2.5 ± 3.0 |
| 5–10 | 2.0 | 28.0 | +26.0 ± 15.9 |
| 10–15 | 16.5 | 53.0 | +36.5 ± 13.8 |
| 15–20 | 41.5 | 52.0 | +10.5 ± 29.3 |
| 0–20 | 15.0 | 33.9 | **+18.9 ± 11.4** (6 of 6 better) |

The runs used the experiment build `65a10bf`, with one sparse worker per client.
The default now shares one worker among them. On the same six seeds the shared
build (this change) and the per-client build (`cbb60d9`) scored 301 and 314 kills:
−1.6 ± 9.6 kills/min per bot, too few games to exclude a small loss. Mean aim
search was 49.2 against 49.4 ms. Play after 20 s was not measured. In ten 20 s matches between lone
clients, `devtool play-sparse 96` beat `ordinary` by 8.4 ± 6.5 kills/min.

## Cumulative Wave-1 + Wave-2 optimizations (`aa35d26` vs `7866fd2`)

All numbers below compare `--release` builds of `7866fd2` against the `aa35d26`
baseline (plus the targeted `c73af71` ablation) on Apple M4 (`aarch64`) and
Jolly (AMD Ryzen 9 9950X3D, `x86_64`). Wave-2 (`342fb6b..7866fd2`) added
respawn-cached spatial waves and incremental worker-local `FlightPaths`
(`db0ff51`), runtime-dispatched AVX2/FMA and NEON SIMD kernels (`8aa5e5f`),
bounded noise sweeps with QR-triangle evidence reuse and physical GN stopping
(`c73af71`), warm-started path-3 sparse opening with quiet handoff at path 48
(`623d48d`), closed-form 7-point split Gauss–Radau quadrature with a branchless
3-point fast path (`6510060`), and nonlinear `> 12` excess-speed curbing with
slot/round-end hazards and post-kill re-aim guards (`197aeb6`, test update
`7866fd2`). See [Engineering the last millisecond](engineering.md) for the
mechanisms and [Dead ends and reversed ideas](experiment-guide.md#dead-ends-and-reversed-ideas-so-we-dont-repeat-them)
for every Wave-1 and Wave-2 sub-hypothesis that was rejected.

### Cumulative live 24-pair self-play on Jolly (`7866fd2` vs `aa35d26`)

Fresh `seeds 521600–521623`, 24/24 equal planets and spawns, 40 s rounds,
energy rate 4, 24 hidden planets, 2 focal CPUs against three `aa35d26`
opponents. Intervals in the table below are 95% bootstrap CIs for the paired
mean (with 95% *t* CIs noted in the text).

| Metric (`7866fd2` vs `aa35d26`) | Baseline → Wave-2 | Mean Δ | Median Δ [95% boot CI] | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: |
| Focal CPU per game | 57 → 42 s | **−26.3%** | — | — |
| Full-round `kills/min` | 42.7 → 48.2 | **+5.50** (SE 2.45, SD 12.0) | **+10.5** [+0.63, +10.2] | **15 / 0 / 9** |
| Opening `@0–20 s` `kills/min` | 33.2 → 41.9 | **+8.62** | **+9.0** [+1.50, +15.6] | **18 / 0 / 6** |
| Opening `@0–20 s` `shots/min` | 75.0 → 86.6 | **+11.6** | +15.0 (95% *t* [+3.53, +19.7]) | **18 / 1 / 5** |
| Opening `@0–20 s` `points/min` | 41.2 → 48.6 | **+7.38** | +9.0 | **18 / 1 / 5** |
| Full-round `points/min` | 51.8 → 55.3 | +3.56 | +6.0 [−1.38, +8.31] | 14 / 1 / 9 |
| Full-round `shots/min` | 84.6 → 92.9 | **+8.38** | +13.5 (95% *t* [+2.53, +14.2]) | **16 / 1 / 7** |
| Full-round `kills/deliberate launch` | 0.503 → 0.519 | +1.64 pp | — | 14 / 0 / 10 |
| Full-round `energy/shot` | 11.6 → 10.7 | **−0.877** | **−0.835** [−1.25, −0.53] | **19 lower / 5 higher** |
| Derived `kills/100e` | 4.34 → 4.85 | **+11.8%** | — | — |
| Full-round `deaths/min` | 41.2 → 40.4 | −0.88 (`@20–60 s`: 51.9 → 47.6, −4.25) | — | — |

Both parametric and bootstrap intervals clear zero for full-round `kills/min`
(95% *t* CI `[+0.43, +10.6]`, range `−16.5` to `+25.5`), opening `@0–20 s`
`kills/min` (95% *t* CI `[+1.19, +16.1]`), full-round `shots/min`, and
`energy/shot` (95% *t* CI `[−1.26, −0.49]`). The bot fires more often, scores
more per launch, spends less energy per shot, and uses over a quarter less CPU.

### Targeted live 18-pair ablation on Jolly (`c73af71` baseline)

Fresh `seeds 521500–521517` in the same 4-player setup, isolating Wave-2
targeting policy `1C` (`197aeb6`, nonlinear `> 12` hinge + slot/round-end
hazards + post-kill guard) against an alternative flat linear velocity penalty
(`H1`: 5° RKN4 + `&ranked[..8]` + flat `velocity_cost_ticks = 1.5`).

| Variant vs `c73af71` | Focal CPU | `kills/min` (Mean Δ / Med Δ / 95% boot CI) | `points/min` | `kills/launch` | `energy/shot` | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`1C` (`197aeb6`, shipped)** | 44 → 42 s | 43.6 → **48.4** (**+4.83**, med +3.0, `[+0.67, +9.33]`, 12W/6L) | 51.4 → **54.7** (+3.25, `[+0.17, +6.75]`, 11W/1T/6L) | 0.482 → **0.529** (**+4.66 pp**, 95% *t* `[+0.0029, +0.0904]`, boot `[+0.0087, +0.0866]`, 12W/1T/5L) | 11.0 → 10.9 | **Default** |
| **`H1` (flat linear cost, rejected)** | 44 → 44 s | 46.0 → 45.9 (−0.08, 10W/8L) | — | 0.504 → 0.489 (−1.5 pp) | 11.1 → 10.7 (−0.44, 95% CI `[−0.73, −0.16]`, `shots/min` 90.8 → 94.1) | **Rejected** |
| **`H3` (cross-map 55t vs `7866fd2`, 24 pairs `522100–522123`)** | 42 → 42 s | 49.6 → 46.7 (−2.94, med −1.5, `[−6.88, +0.81]`, 11W/1T/12L; −5.0 at 20–60 s) | 57.6 → 54.6 (−2.94) | 0.525 → 0.498 (**−2.77 pp**, 95% *t* `[−5.51, −0.03]` pp, boot `[−5.46, −0.26]` pp, 9W/15L) | 10.8 → 10.8 | **Rejected** |

Flat linear velocity cost (`H1`) trimmed energy per shot and raised fire rate
but penalized cheap `v <= 12` shots, lowering `kills/launch` and leaving
`kills/min` flat. Cross-map agreement reranking (`H3`) gained `+19` true hits
offline on frozen rosters but pushed live shots onto slower (+3 ticks at
20–60 s) routes that lost races (`−2.77 pp` `kills/launch`). `1C`'s nonlinear
hinge curbs only `v > 12` dumps (and turns off when `own_doom >= 0.25` or in
the last 3 s), converting saved energy and cleaner shortlists into higher hit
rate and +4.83 `kills/min`.

### 8-player 2:2:2 (+2 dummies) live arena on Jolly (6 × 60 s, 5 CPUs/bot, rate 4, 24 planets)

Six independent 60-second rounds (`seeds 522000–522005`, 12 bot-minutes per
team, randomized join order and dedicated 5-CPU `taskset` blocks per real bot,
unlimited loopback byte budget on `Gravitoast`). `Einstein_New` (`7866fd2`)
won all **6 of 6** games.

| Team (2 bots each) | `kills/min` | `@0–20 s` | `@20–60 s` | Non-dummy `k/m` | `points/min` | `shots/min` | `kills/shot` | `energy/shot` | `kills/100e` | CPU/game |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`Einstein_New` (`7866fd2`)** | **73.42** | **64.50** | **77.88** | **50.17** | **79.17** | 116.1 | 0.632 | **9.99** | **6.33** | 139.3 s |
| **`Einstein_Old` (`aa35d26`)** | 60.00 | 55.50 | 62.25 | 45.00 | 68.92 | 105.0 | 0.571 | 10.84 | 5.27 | 152.9 s |
| **`Gravitoast` (`18e9acb`, `--threads 5`)** | 41.92 | 34.00 | 45.88 | 29.67 | 46.58 | 60.6 | **0.692** | 15.35 | 4.51 | 17.6 s |
| **`Dummy` (`--dummy`)** | 2.17 | 2.00 | 2.25 | 2.08 | 2.17 | 58.6 | 0.037 | 5.13 | 0.72 | 0.1 s |

### 16-slot ring-buffer eviction audit and adaptive survival ablation (82 Jolly pairs)

Exact replay of NewtonWars's 16-slot per-player circular projectile buffer
(`scripts/harness/metrics.py`, `0cc2cd1`) showed that in high-death lobbies
(`40–50 deaths/min`, where each own death injects 10 debris slots), **`25.7–29.7%`**
of Einsteinbot's deliberate launches are overwritten mid-air (`91–100%` by repeat
own-death debris, median eviction age `~91 ticks` vs `1.5–7.9%` in calm `3–12 d/m`
remote `rate = 2` lobbies). In the 8-player arena above, `Einstein_New` lost `25.7%`
of deliberate launches to eviction vs `11.3%` for `Gravitoast` (`v = 15.35`), yet led
`Gravitoast` on **finished-launch conversion** (`0.867` vs `0.790` `kills/finished`).
Mid-air eviction also explained ~100% of `H1`'s live `kills/launch` drop (`ev%`
`26.5% → 28.6%`, `kills/finished` unchanged `0.723 → 0.722`) and ~75% of `H3`'s
(`ev%` `28.5% → 30.7%`).

Three adaptive `own_doom`-conditioned Erlang-2/Poisson ring-survival variants were
tested live against `wave2_final` (`7866fd2`, 4-player self-play vs 3× `aa35d26`,
2 focal CPUs, fresh seeds `522200–522215`, `522300–522323`, `522400–522415`):

| Variant vs `7866fd2` | Pairs / regime | `kills/min` Δ | `points/min` Δ | `eviction_rate` Δ | `energy/shot` Δ | `kills/100e` Δ | Outcome |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| **`ring_s2`** (own-tempo survival + relaxed `> 12` curb, no `100t` floor) | 16 (`r=4`, 40 s) | **−4.88** (4/12) | −1.97 | +1.48 pp | **+0.51** | −0.34 | **Rejected** |
| **`ring_s5`** (`ring_s4` + pre-launch `wait_ticks` death penalty) | 10 (`r=4`, 40 s) | **−4.80** (`[−9.6, −0.3]`) | **−3.75** | **+5.60 pp** (`+11.1 pp @0–20 s`) | −0.03 | −0.39 | **Rejected** |
| **`ring_s4`** (lobby-pooled survival + `100t` floor, keeping `> 12` curb) | 40 (`r=4`, 40 s) | +0.23 (`[−3.41, +3.86]`) | −1.05 | −1.80 pp (25 down / 15 up) | **+0.293** (`[+0.088, +0.498]`) | +0.02 | Borderline |
| **`ring_s4`** (same build, standard energy rate) | 16 (`r=2`, 60 s) | +2.19 (med +4.0, 10/5/1) | +2.69 (11/5) | −0.05 pp (`@0–20 s`: **−8.63 pp**, 13/3) | +0.054 (med −0.114) | +0.13 (`@0–20 s`: **+0.54**) | Borderline |
| **`ring_s4` pooled** | **56** (`r=4` + `r=2`) | **+0.79** (`[−2.14, +3.71]`, 28/26/2) | **+0.02** (25/27/4) | −1.30 pp (`@0–20 s`: **−4.71 pp**, 38/17) | **+0.225** (`[+0.046, +0.403]`) | +0.05 | **Not defaulted** |

Across all 56 `ring_s4` pairs, opening `@0–20 s` improved cleanly (`ev% −4.71 pp`,
95% *t* `[−7.98, −1.44]`; `kills/launch +3.19 pp`, `[+0.02, +6.35]`), while `@20–60 s`
saturated `own_death_rate` near `45–50 d/m`, overpowering the `> 12` curb (`v = 17+`
share rose in all three batches, `energy/shot +0.31`) and leaving overall scoring flat.
`7866fd2` (`197aeb6`) remains the simpler default on the live Pareto ridge.

### Cumulative offline workloads (`7866fd2` vs `aa35d26`, `--release`)

| Hardware | Workload (independent worlds / captures) | Metric | Baseline → Wave-2 | Change |
| --- | --- | --- | ---: | ---: |
| Apple M4 | Deterministic `eval` (7 worlds, 60p, 1t) | CPU / evals / recall@2 / spurious / unexp. RMSE | 50.59 → 21.52 s / 89,224 → 67,908 / 161 → 163/168 / 2 → 1 / 0.3995 → 0.2171 | **2.35×** CPU, −23.9% evals, **1.84×** lower RMSE |
| Apple M4 | Deterministic `eval` (7 worlds, 120p, 1t) | CPU / recall@2 / spurious | 237.01 (Wave-1 `342fb6b`) → **56.37 s** / **168/168** / **0** | **4.20×** faster than Wave-1, perfect recall |
| Apple M4 | Paced `schedule` `t=1` (7 worlds, 120p @ 45 ms) | recall@2 / `mean_p90` / `mean_oq` / `deaths_ms` / `noise_ms` | 142 → 165/168 / 96.3 → 52.2 ms / 0.1462 → 0.0907 / 8,723 → 1,054 ms / 3,125 → 1,716 ms | **+23** recall, **−45.8%** p90, **−38.0%** `oq`, **8.27×** deaths, **1.82×** noise |
| Apple M4 | Paced `schedule` `t=2` (7 worlds, 120p @ 45 ms) | recall@2 / `mean_p90` / `mean_oq` / `deaths_ms` / `noise_ms` | 161 → 165/168 / 53.5 → **14.3 ms** / 0.1187 → 0.0853 / 7,267 → 1,029 ms / 4,070 → 1,753 ms | **3.74×** lower p90, **−28.1%** `oq`, **7.06×** deaths, **2.32×** noise |
| Apple M4 | `prepared-verify` (5 captures `179,181,183,185,186`, 149 cases) | `wave_build` / `reuse` (`search_s`, exact, hits, `avg_v`, `hits/100e`) | 5.09 → 2.93 s / 2.57 → 1.59 s, 13,265 → 9,360, 112 → 113/119, 17.88 → 12.84, 5.263 → 7.395 | **1.74×** wave, **1.62×** reuse, −29.4% exact, −28.2% `avg_v`, **+40.5%** `hits/100e` |
| Apple M4 | Same `prepared-verify` (`ordinary` arm, 149 cases) | `search_s` / hits / `avg_v` / `hits/100e` | 2.56 → 1.84 s / 110/119 → 111/117 / 15.10 → 12.38 / 6.121 → 7.660 | **1.39×** search, **+25.1%** `hits/100e` |
| Jolly (9950X3D) | Deterministic `eval synth:7001:24` (60p / 120p, 1t) | CPU / recall@2 | 7.55 → **2.35 s** (60p, 24/24); **5.93 s** (120p, 24/24, `exp_rmse 4.76e-6`) | **3.21×** CPU at 60p |
| Jolly (9950X3D) | Paced `schedule synth:7001:24` (120p @ 45 ms, 2t) | `deaths_ms` / `p90_lag` / `oq` / recall@2 | 1,261.9 → **47.2 ms** / **9.1 ms** / 0.1032 / 24/24 | **26.7×** deaths |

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

### What the correlated error model contributes

Devtool can switch only this model off (`estimator.correlated_errors: false`).
The ablation still estimates how large the errors from undiscovered planets
are, but treats every row of a path as an independent error. Both arms ran
build `045350d` on the same 22 maps with 24 planets each: captures 179, 181,
183, 185, 186 and 187, and `synth:8101:24` to `synth:8116:24`. The table sums
over all 22 maps (528 planets). *Found* means within two units, *spurious*
means no true planet within 15.

| Paths | Spurious, independent → correlated | Found, independent → correlated | Maps with more / equal / fewer found |
| ---: | ---: | ---: | ---: |
| 16 | 28 → **1** | 197 → **277** | 20 / 2 / 0 |
| 32 | 15 → **3** | 397 → **434** | 16 / 3 / 3 |
| 60 | 13 → **8** | 491 → **506** | 3 / 19 / 0 |
| 120 | 2 → **1** | 525 → 525 | 0 / 22 / 0 |

The model helps while many planets are missing. An undiscovered planet bends a
whole stretch of a path, and counting its rows as separate evidence pays for a
planet that isn't there. With enough paths both arms find the same planets.

Limits: this is the deterministic `eval` replay of the ordinary estimator,
without a wall clock. Live rounds also use the sparse solver for the opening,
so the table does not measure live kills. All 8 spurious planets left at 60
paths are on three captures (179, 183 and 187), none on the synthetic maps.
The Kalman filter evaluates the model in linear time. The ablation tests the
correlation, not the filter as an algorithm.

```sh
echo '{"estimator": {"correlated_errors": false}}' > independent.json
cargo run --release --bin devtool -- eval --world synth:8101:24 --mode estimator \
  --paths 120 --checkpoints 16,32,60,120 --threads 1 --config independent.json --out independent-8101.json
```

Leave out `--config` for the default arm, then compare `spurious` and `recall2`
at each checkpoint.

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

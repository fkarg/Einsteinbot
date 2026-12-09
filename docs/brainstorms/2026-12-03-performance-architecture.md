# Einsteinbot performance architecture

The strongest learning candidates are shot confidence and early planet-hypothesis priority. Take measurements around the decision and publication boundaries so extra work competes fairly with the existing search. This review also found conventional opportunities in map waiting, the three-scalar noise fit, and long-history processing.

## What we observed

- On the M4, paced replay of the first 96 paths from two independent captures (186 and 187, six estimator workers) localized 16–17 of 24 planets at 85 ms between paths and 12–13 at 40 ms. Publication lag p90 at 85 ms was 35–36 ms. Search quality can fall under dense arrivals even when the estimator continues publishing efficiently. These are isolated dev-profile runs, one per map and pace.
- The 1,103 mature decisions across captures 183, 185, 186, and 187 (older build `71fddf5`) recorded median pending-before-dispatch time of 506 ms, median search time of 131 ms, and aim queue delay of 3 ms at p95. The pending time includes several causes. Compare current staged waiting and belief age before attributing live latency to targeting kernels.
- Across 1,086 distinct mature publications visible in the same captures, the reported noise phase was 34 ms median and 215 ms p95. Residual publication work was 34 ms median and 60 ms p95. Phase totals can include multiple path calls. Split the noise timer into mask, series preparation, and optimization when testing previous-fit initialization or a lower refresh cadence. [Noise fitter](../../src/estimator/noise.rs) · [Existing benchmarks](../benchmarks.md)

## Experiment order

1. **Hit confidence.** Export existing recorded candidate menus from causal dispatch snapshots. Score each candidate on the disclosed map against the same frozen roster and intended victim. Start with a logistic scorer and compare to the recorded pre-race geometric order on the same menu. Group captures by disclosed layout, measure within-menu oracle headroom and calibration, and keep energy and flight time visible. Prioritize a small neural scorer or path-support features if the initial comparison exposes useful signal.
2. **Planet birth priority.** Compare alone-fit ordering with a short, exactly scored joint trial over a slightly larger distinct shortlist. Charge trial evaluations to the existing slice budget. Keep the existing Laplace evidence acceptance. Measure explored-field error, recovered and spurious planets, wall time, and work under the same budgets. A learned ranker can later predict which candidates deserve a joint trial. [Estimator search](../../src/estimator/search.rs) · [Learned warm starts](https://www.jmlr.org/beta/papers/v25/23-1174.html)
3. **Bounded residual correction.** Compare a learned acceleration grid with the existing full smoother and an equally bounded conventional smoother. Target sparse maps and the publications immediately after planet additions or moves. Keep corrections paired with their input field. An earlier bounded smoother cut late median smoothing from 19 to 3.7 ms and preserved the selected shot in 14 cases. [Bounded smoothing screen](../benchmarks.md#long-round-compute)
4. **Fallback targeting proposals.** Compare the existing search plus a neural shortlist with the same extra time spent on conventional proposals. The mature RK4 screen already found 133 of 137 selected shots in the first eight exact checks. Start with fallback or low-energy cases. [RK4 benchmark](../benchmarks.md#targeting) · [Targeting pilot](../superpowers/plans/2026-12-02-newtonwars-neural-pilot.md)

Waiting and exploration are candidates for later closed-loop experiments. Past standalone probes produced more paths and fewer kills. Exact collision verification, protocol framing, map boundaries, and command budgets remain explicit. For tooling, replay deduplication scans earlier paths and the inspector rebuilds state from an event prefix on each snapshot. Hash indexing and replay checkpoints are conventional alternatives. These last two paths have yet to be timed.

Use the existing degradation test to separate missing or misplaced planets, uncertain radius, and stale roster effects. Compare the same targeting implementation on the recorded belief and disclosed map with a fixed roster and compute budget. This isolates what further proposal, ranking, or estimator work could recover. [Degradation results](../estimator-experiments.md)

## First experiment results

**Shot confidence.** Train on captures 79, 82, 85, 87, 90, 94–98 and test on
179, 183, 185–187. The exporter checks legal, affordable shots from the recorded
online menu, in its original pre-race geometric order. It labels the first
collision on the disclosed map with the roster frozen at dispatch. The
disclosed layout hash prevents the same layout entering both splits. The labels
measure snapshot accuracy. Respawns, moving targets, and firing feedback belong
in a separate closed-loop test.

| Measure on five held-out layouts | Recorded order | Logistic scorer |
| --- | ---: | ---: |
| Oracle-verified intended hits out of 1,111 decisions | 1,017 | 1,018 |
| Total velocity cost | 17,148 | 18,378 |
| Mean predicted flight ticks | 49.3 | 49.5 |

The menu contained a valid hit in 1,048 decisions. Reranking gained five hits
and lost four. Candidate-level Brier loss was 0.0570 on 4,741 held-out
candidates, against 0.0914 for predicting the training hit rate everywhere.
Leave the scorer offline. Before trying a larger model, test whether path-local
support improves ranking at the same energy cost. Use held-out layouts again.

Reproduce with `devtool aim-rank-data 179:0` for each game (the second
argument optionally selects a capture database). Save each JSON result in a
train or test directory and run
`python scripts/neural/aim_rank.py TRAIN_DIR TEST_DIR > ranking.json` with
NumPy installed. The report includes the weights and feature scaling.

An exploratory rerun on the same held-out menus subtracted independent energy
and predicted-flight costs from the hit probability:

| Cost per unit of launch energy | Cost per flight tick | Intended hits | Energy | Mean predicted ticks |
| ---: | ---: | ---: | ---: | ---: |
| 0.002 | 0 | 1,019 | 16,592 | 49.7 |
| 0.005 | 0 | 1,016 | 14,440 | 52.5 |
| 0.010 | 0 | 1,016 | 12,890 | 57.0 |
| 0 | 0.002 | 1,017 | 18,096 | 48.5 |

Use `--energy-penalty` and `--tick-penalty` to reproduce. The cheapest
setting spent about 25% less than the recorded order with one fewer hit and
7.7 more predicted ticks per shot. That makes separate launch-energy and
flight-time weights worth testing in game. Use new layouts and measured
launches and hits before selecting a weight. The sweep reused the test set
after inspecting the original results.

**Planet birth priority.** The opt-in probe tries one joint solver iteration
over up to twice the usual shortlist. It charges the work to the slice and
falls back to the original ranking when the trial cannot finish for the whole
group. At 32 settled paths, with four workers on the M4 dev build:

| Layout | Planets within two units | Explored RMSE, baseline → probe | Evaluations, baseline → probe |
| --- | ---: | ---: | ---: |
| Capture 186 | 16 → 16 | 0.0242 → 0.0440 | 13,330 → 13,510 |
| Capture 187 | 11 → 11 | 0.1082 → 0.1082 | 4,418 → 4,326 |
| Synthetic seed 27341 | 24 → 24 | 0.000978 → 0.000978 | 11,357 → 11,315 |

Spurious counts were 1, 0, and 0 in both arms. One paced run per arm with
six workers and 96 paths at 85 ms intervals yielded 21 → 21 and 22 → 20
recovered planets on captures 186 and 187. Publication-lag p90 was about
22–23 ms across those four runs. The timing sample is too small to infer a
latency effect. Keep the probe off by default. This tested one joint step as a
ranking signal for this shortlist and budget.

To reproduce, use `devtool eval --world capture:186 --paths 32 --checkpoints 8,16,32 --threads 4 --mode estimator --no-cache`
and `devtool schedule --world capture:186 --paths 96 --period-ms 85 --threads 6`.
Use `capture:187` and, for settled replay, `synth:27341:24` as additional
layouts. Repeat with `--config probe.json` containing
`{"estimator":{"search":{"probe_joint_births":true}}}`.

## Jolly tournament smoke run

Run directory on Jolly is `~/nw-tournament/runs/options-smoke-20261203-f753158`.
A detached tmux session of the same name builds and runs the tracked
`f753158` source. The directory preserves the source, launcher, binary hash,
per-block settings and seeds, referee logs, and per-variant SQLite captures.
Check `runner.log`, `exit-status`, and `score/` for the outcome. Detached
follow-up steps write `capture-check.log` for the referee comparison and
`launch-costs.csv` for actual paid launches and energy by variant and round.

The main league runs two blocks of two 90-second rounds with undisclosed
planets and four pinned cores per heavy bot. Each lobby contains the four
combinations of residual correction and bounty weighting, NewtonBot, and two
upstream sample bots. Check complete joins, referee scores, and how closely
captures track the referee before interpreting paired differences. This is a
short screen after the runtime changes since the first pilot. Energy and
flight-time weights remain open. The bounty switch changes the value of the
target, independently of the energy required to launch.

All four 90-second rounds completed. All seven bots were present throughout,
the scoreboard agreed with the referee kill lines, and each Einsteinbot
variant's capture reconstructed all 705 referee kills. NewtonBot led the first
round and averaged 10.00 points/min. The updates since the first pilot make
this lobby suitable for another screening run. The two pilots differ in
round length, opponent mix, and bot builds.

| Einsteinbot settings | Points/min | Kills/min | Paid launches | Energy spent |
| --- | ---: | ---: | ---: | ---: |
| Default | 30.17 | 26.00 | 256 | 3,225 |
| Bounty weight zero | 32.00 | 30.50 | 259 | 3,335 |
| Residual correction off | 27.83 | 25.50 | 250 | 3,101 |
| Both off | 26.50 | 24.00 | 230 | 3,080 |

Bounty weight zero led with residual correction on. With correction off,
bounty weighting had the better mean score. The sign change is a reason to
keep the options crossed in a larger sample. Four rounds leave the individual
paired differences unresolved. The smoke run supports retaining the current
defaults while testing separate launch-energy and flight-time weights.

## Follow-up experiments

The firing policy reserves targets our own in-flight shots are predicted to
hit. An earlier duplicate hit adds no benefit. Ordinary and prepared targeting
already apply this rule. [Ordinary targeting](../../src/strategy.rs#L990) ·
[Prepared targeting](../../src/strategy/prepared.rs#L53)

### Confidence from the shot path

Train on captures 79, 82, 85, 87, 90, 94, 95, 96 (7,970 candidate labels).
Test on the four fresh E-full tournament layouts (256 menus, 1,099 candidates).
Use the recorded belief to reconstruct the path. Measure clearance from its
sampled segments to estimated planet surfaces, covered cells along the
path, RMS residual correction where reconstructible, and whether the
planet-only model hits the same victim. The correction is rebuilt from the
recorded parameters and fitted prefix, using only observations before
dispatch. Differences in offline deduplication can affect that reconstruction.
The referee logged planets to three decimal places. They enter only the
fixed-roster oracle labels.

| Model on fresh layouts | Intended hits | Energy | Predicted ticks/shot | Brier loss |
| --- | ---: | ---: | ---: | ---: |
| Recorded menu order | 200 | 3,225 | 51.3 | |
| Logistic, existing features | 203 | 3,262 | 50.7 | 0.0877 |
| Logistic, with path features | 206 | 3,098 | 53.4 | 0.0357 |
| 16-unit MLP, existing features | 204 | 3,193 | 50.7 | 0.0846 |
| 16-unit MLP, with path features | 206 | 2,747 | 55.5 | 0.0324 |

The oracle finds a hit in 213 menus. Both path models picked up five hits on
the first layout and one on the second, with no losses. A control that
shuffled each menu's path feature bundles before training and testing got 202
hits with either model. A logistic ablation using only residual magnitude
and planet-only agreement added to the existing features also got 206 hits
(Brier 0.0421). Clearance alone got 202 and coverage alone 204. This points
to residual disagreement as the first feature to price in runtime. The MLP
used about 15% less energy than the recorded order and selected flights
about four ticks longer. The game effect of that delay still needs a paired
test. All training ran locally on CPU.

For the fresh evaluation database, pass the saved E-full SQLite capture and
server log to `scripts/neural/referee_oracle_copy.py CAPTURE REFEREE_LOG OUT`.
The original is opened read-only. Export each joined round using
`devtool aim-rank-data CAPTURE:0 --path-features OUT` and give the JSON
`world` field a distinct run/block/capture identifier when combining blocks.
Train with `python scripts/neural/aim_rank.py TRAIN TEST --path-features`.
Add `--model mlp` for the one-hidden-layer PyTorch model. All four models use
the same menu labels. The shuffle control permuted each menu's path bundles
with a seeded PRNG (631).

### Fractional launch velocity

The reference server parses decimal velocity, stores and charges it as a
double, and broadcasts it as a double. Capture 179 includes inbound launch
velocities 14.95 and 15.05. The SDL HUD truncates displayed energy to an
integer. Prepared Newton search computes a continuous launch vector and
then quantizes speed for integer candidates. [Server parser](../../../NewtonWars/network.c#L711) ·
[Launch and debit](../../../NewtonWars/simulation.c#L275) ·
[Integer HUD](../../../NewtonWars/display.c#L168) ·
[Prepared proposal](../../src/strategy/prepared.rs#L248)

`devtool aim-fractional-data CAPTURE:MAP [DB]` compares adding integer
offsets of ±1 with adding half-step offsets of ±0.5 around the first recorded
legal shot. Both arms use the same angle offsets and number of trajectories.
Verification uses the estimated planets without residual correction, so the
experiment requires the seed to still verify. The disclosed map labels the
winner after selection.

| Layouts | Comparable menus | Seed hits | Integer probe hits | Half-step probe hits |
| --- | ---: | ---: | ---: | ---: |
| Five prior capture layouts | 935 / 1,111 | 920 | 917 | 915 |
| Four fresh Jolly layouts | 183 / 256 | 176 | 176 | 174 |

The two arms each used 9,677 extra trajectories across the nine maps.
The integer and half-step simulations returned about 801,000 and 776,000
ticks respectively. Half steps modestly reduced selected energy, by 43.5
and 9 units on the two sets. The offsets cover different ranges at the same
candidate count. This tests local perturbations and the geometric ranking,
so the result leaves the value of a continuous Newton proposal unresolved.

### Learned birth priority and opening wall time

Label each of up to six starts on the same thinned observations with up to
90 evaluations for an independent joint fit, followed by exact evidence and
eligibility checks. Train a linear pairwise ranker on 57 menus from four
captures and six synthetic maps. Its inputs are alone-fit rank, relative
fit gap, radius, clearance, and source type. The test uses captures 186 and
187 and synthetic seeds 34011–34013. On 26 held-out menus, both rankings put
an acceptable candidate first in all 23 menus where the teacher found one.
Both put a start within one log-evidence unit of the best in the top three
on 22/23. Uniform random order would achieve 21 and 17.85 in expectation
for the respective measures.

A usable opening publication in this replay means the physical planet field
reaches half the flat-map RMSE in the fixed area explored by the first
12 paths. Score the publications after the timed replay. On the M4, in two
85-ms paced trials per arm with six workers:

| Layout | Baseline | Learned | One-step exact probe |
| --- | ---: | ---: | ---: |
| Capture 186 | 191–214 ms | 187–204 ms | 196–198 ms |
| Capture 187 | 438–440 ms | 439–462 ms | 441–453 ms |
| Synthetic 34012 | 1,036–1,465 ms | 1,141–1,295 ms | 1,290–1,988 ms |

The three settled 32-path runs had identical metrics and evaluation counts
with the learned and baseline orderings. Some paced trials overlapped
capture export. An alternating recheck after export finished gave 190–199 ms
learned versus 200 ms baseline on capture 186, and 943 ms versus 946–960 ms
on the synthetic map. Final localized recall was lower in each recheck pair
by one or two planets. These small first-crossing differences do not support
switching the default ordering. Fitting only one birth candidate saved evaluations
on all three layouts, improved the synthetic layout, and worsened explored
RMSE on capture 186. The margin for learning appears greater in deciding
when a backup fit is worth the compute. This field threshold is a proxy for
targeting readiness. [Search imitation precedent](https://arxiv.org/abs/1906.01629) ·
[Fixed-target benchmark methodology](https://arxiv.org/abs/1605.03560)

Collect teacher output with `devtool eval --mode estimator --world WORLD --paths 20 --no-cache --config teacher.json`
and `{"estimator":{"search":{"trace_birth_labels":true}}}`. Put stderr
logs in separate train and test directories, and run
`python scripts/neural/birth_ranking.py TRAIN TEST --config-out learned.json`.
Compare `devtool schedule --world WORLD --paths 32 --period-ms 85 --threads 6 --opening-quality`
with and without `--config learned.json`.

The independent Claude check added the shuffled-feature control, random birth
comparison, and reporting of simulated ticks alongside candidate counts. Its
synthetic-only suggestion for the velocity pilot was based on the possibility
that old menus cannot label new speeds. The Rust oracle can simulate those
new candidates on the disclosed layouts, so we retained the recorded states.
OpenCode returned an error without a review.

## Joint certainty, energy and flight-time sweep

The offline experiment reranks the same candidates by estimated hit probability
minus independently weighted launch energy and predicted flight ticks.
`scripts/neural/aim_tradeoffs.py TRAIN TEST --model mlp` (or `logistic`)
evaluates a 5 × 5 grid, saves layout-level results, and identifies settings
that are not beaten on all three observed outcomes. These are exploratory
comparisons on the four previously scored Jolly layouts.

| Selection | Intended hits | Energy | Predicted ticks/shot |
| --- | ---: | ---: | ---: |
| Recorded menu order | 200 | 3,225 | 51.3 |
| MLP probability alone | 206 | 2,747 | 55.5 |
| MLP with 0.001 energy and 0.001 tick penalties | 206 | 3,073 | 50.8 |
| MLP with 0.002 energy and 0.001 tick penalties | 206 | 2,793 | 52.5 |
| MLP with 0.002 energy and 0.002 tick penalties | 206 | 3,084 | 50.6 |

The reported tick cost is over all selected candidates, from the recorded
prediction. The game experiment reports flight ticks on credited kills and
whole-game scores separately. Probability alone preferred substantially slower
shots. Combined penalties can retain the six additional oracle hits with flight
time near the geometric baseline, at a smaller energy saving.

### Closed-loop first-round screen

Run `scripts/tournament/energy_sweep.py --bin-dir BIN --out GAMES` on Jolly.
It uses one focal Einsteinbot per game, crossed launch cost of 0 or 2 ticks
per energy unit and flight cost of 1× or 2×, and distinct four- and eight-player
rosters with one sample bot either retained or replaced by Savo. Each cell has
two seeds, and each variant gets a fresh server's first round. This avoids
later maps diverging because shots and respawns advance the server RNG.
The scorer verifies the referee's planet list and player seats before pairing.
The focal policy reranks shots that the existing candidate search verifies.
The flight-time and offset score plus existing simulation checks supply the
live hit proxy. The offline probability model was evaluated separately.

Use the saved score (points/min on the equal-length rounds) to compare
policies. Keep actual paid launches, energy, matched credited-hit ticks,
first kill, and first 20-second kills, deaths, and energy reports as
diagnostics. Hit ticks are only observed for shots credited with a hit,
and the shots selected can use different targets. Model opponent identity as
an assigned change in this pilot. Same-round final K/D depends on the
treatment. In later prediction tests, use prior or lagged kills and deaths
per exposure separately, shrink them to a lobby baseline, and test whether
they add predictive value above distance and geometry. Death rate could
inform target survival, while kill rate could inform how valuable the target
is to remove. A high-skill opponent can also reduce the focal bot's available
energy by suppressing early kills and refunds. [Randomized blocks](https://www.itl.nist.gov/div898/handbook/pri/section3/pri332.htm) ·
[Common random numbers](https://doi.org/10.1287/mnsc.38.6.884) ·
[Kills, deaths and exposure in TrueSkill 2](https://www.microsoft.com/en-us/research/wp-content/uploads/2018/03/trueskill2.pdf#page=16)

The independent Claude check added an identical-policy repeat across the four
rosters on seed 41211. The rerun estimates divergence between repeated games
with paired initial conditions. OpenCode returned an error. Bounty stays at 1
during this experiment. In the previous four-round test removing it with
residual correction on gained 1.83 points/min (paired interval −1.50 to +4.33);
with correction off the sign reversed. An intermediate bounty weight is
a separate test.

Run directory on Jolly is `~/nw-tournament/runs/energy-flight-20261203`.
The detached session saves its source, binary hash, manifests, referee logs,
per-game SQLite captures, `report.json`, and the repeat's `aa-report.json`.

### Opening birth work and publication

The first-start guard tries the highest-ranked joint candidate first for
the first 12 paths. A valid candidate needs to beat its parent by at least
one log-evidence unit to skip backups. Weaker evidence and rejected geometry
fall back to the original shortlist. A separate setting yields the search
slice after an accepted opening birth so that a new map can be published
earlier. Exact acceptance still applies. Yield consumes the nominal slice.
The next slice resumes other pending work, and the unused evaluation
allowance is not rolled forward.

Six settled development-profile layouts (captures 186 and 187, synthetic
seeds 34012 and 34021–34023) saved 10.4–24.3% of evaluations through path 12
with the first-start guard. Localized and spurious counts matched at path
12 and explored-field error was nearly identical. At path 32, capture
186's explored RMSE increased from 0.0242 to 0.0313, compared with 0.0430
when always fitting only one start.

In sequential M4 dev-profile paced replay, the guard alone changed median
time to half-flat explored field RMSE by −4.2 ms at 85 ms between paths
and −1.4 ms at 45 ms. Combining it with early publication changed
the median by −26.3 ms across 12 pairs at 85 ms and −1.8 ms across six
pairs at 45 ms. It reached the threshold sooner in 10/12 and 5/6 pairs
respectively. Final localized recall varied in both directions. Yield alone
took 720 ms against 295 ms for one capture 186 pair.

The optimized-build check used captures 186 and 187 and synthetic maps
34021 and 34023 on the M4, with the same six workers and 85 ms path cadence.
Eight alternating pairs per arm gave a median first-useful-field change of
−5.2 ms for the guard and −9.8 ms for the combination. Synthetic 34021
accounted for both large wins (−229 and −161 ms with the combination).
The four capture pairs ranged from −2 to +3 ms with the combination.
It lost one localized planet at path 32 in three optimized pairs and
matched in the other five. Median p90 publication lag rose by 1.0 ms and
CPU per path fell by 1.2 ms. That small panel left both changes experimental.

For settled work, use `devtool eval --mode estimator --world WORLD --paths 32 --checkpoints 8,12,16,32 --threads 4 --no-cache`.
For paced publication, use `devtool schedule --world WORLD --paths 32 --period-ms 85 --threads 6 --opening-quality`.
To reproduce the earlier ablation, build `devtool` from `12ec97b` and repeat with `--config` containing
`{"estimator":{"search":{"opening_birth_paths":12,"yield_opening_birth_paths":12}}}`,
or enable only one setting. The scorer computes the field metrics after
the replay. Development-profile logs are in `/tmp/einstein-opening-budget.XaSmd9`
and `/tmp/einstein-opening-yield.xMhyAA`.

### Closed-loop and fresh replay results

All 32 first-round games finished, with all eight seed-and-roster groups
passing the planet, seat, and scoreboard pairing checks. The archived Rust
targeting source matches the two files in `af80564` byte for byte. The
existing capture reconstruction matched 1,236 of 1,239 focal credited kills
to paid shots.

| Roster | Default points/min | Energy penalty | Double flight weight | Both |
| --- | ---: | ---: | ---: | ---: |
| 4 players, samples | 27.0 | 38.6 | 24.0 | 25.7 |
| 4 players, Savo | 30.9 | 29.2 | 23.1 | 28.3 |
| 8 players, samples | 41.6 | 42.4 | 39.4 | 39.0 |
| 8 players, Savo | 42.4 | 41.6 | 33.4 | 38.6 |

The energy penalty alone gained 10 and 17 points on the two small
sample-only games. In the other three rosters its paired deltas ranged from
−5 to +3 points. Doubling flight weight alone scored 11 and 10 fewer points
in the two eight-player Savo games. These are first-pass results from two
seeds. The larger room is more productive in absolute points, so compare
policies inside each roster before drawing a conclusion about player count.

Across the four default games with Savo, the first 20 seconds produced
11 Einsteinbot kills to Savo's 9. Across the full rounds it was 165 to 86.
Under both penalties the opening was 3 to 10. The average final opening
energy report in the eight-player Savo games was 21.2 under default and 4.8
with both penalties. These are outcomes of closed-loop play. They are
consistent with opening energy and kills influencing later opportunities.

A second fixed-menu check used the eight baseline captures from this
experiment, trained on the same eight earlier layouts. It froze the MLP's
combined penalties at 0.001 per unit of launch energy and 0.001 per predicted
tick before reading the fresh results. The sample has two distinct seeds
and four rosters per seed. The aggregate counts describe decisions, with
repetition of layouts across rosters.

| Selection | Intended hits out of 409 | Total energy | Predicted ticks/shot |
| --- | ---: | ---: | ---: |
| Recorded menu order | 333 | 5,895 | 57.5 |
| MLP probability alone | 333 | 5,220 | 62.7 |
| MLP with both penalties | 333 | 5,576 | 58.8 |

The joint scorer traded about 5.4% less energy for 1.3 predicted ticks per
shot, with flat oracle hits overall. It gained one hit in the smaller
sample lobby and lost one in the larger Savo lobby. This is a conservative
starting point for a game test of actual probability scores. The live
flight-cost experiment instead used the current geometry proxy.

The four identical-settings repeats on seed 41211 scored −1, −31, −1,
and 0 points relative to their original baselines, in the order shown in
the game table. Opening differences were 0, −6, +1, and +3 points. The
small Savo game can diverge more under identical settings than the policy
effects seen here. The small sample-only result is worth retesting with
fresh seeds. The repeats do not establish an interaction between player
count and opponent strength. They confirmed that the paired layout and seat
checks hold across reruns.

## Broader M4 opening replay

The optimized M4 build ran the original search, the guarded first fit,
and the guard plus early publication on four new captured layouts and
eight synthetic maps. Use the first 32 paths at 85 ms intervals and six
workers. Each layout ran twice with reversed order. The capture layouts
are the baseline games for the four-player Savo and eight-player sample
lobbies on Jolly seeds 41211 and 41237. The synthetic maps use seeds
35411–35418. Elapsed time starts at the first finished path. The threshold
and fixed 12-path explored area are the same as in the earlier pilot.

| Group | Layouts | Guard median change to first useful field | Guard + publication median change | Combination earlier |
| --- | ---: | ---: | ---: | ---: |
| Captures | 4 | −6.8 ms | −6.8 ms | 7/8 repeats |
| Synthetic | 8 | −2.3 ms | −20.0 ms | 16/16 repeats |
| Combined | 12 | −3.2 ms | −15.7 ms | 23/24 repeats |

The combined setting reached six localized planets 7.5 ms earlier at the
median on captured games. Final recall in those eight pairs improved twice,
matched five times, and worsened once. Median final captured field RMSE
was effectively unchanged. Repeats share layouts, so the repeat win counts
are descriptive. The combined setting is now the sole opening behavior.
It applies a fixed rule for 12 paths and reads no weights. The replay times
field publication and scores the published belief. Game-score impact remains
unmeasured.

After making it unconditional, an optimized M4 recheck used two alternating
pairs each on the first-seed four-player Savo map, second-seed eight-player
sample map, and synthetic 35414. It kept the 32-path, 85 ms, six-worker
setup. The first useful field was about 0–3 ms earlier on the Savo map,
55 ms earlier on the sample map, and 149–150 ms earlier on the synthetic
map. Final recall matched or improved on both captures. On the synthetic
map it fell from 18 to 16 planets in both runs and final explored RMSE
rose from about 0.069 to 0.078–0.079. The comparison used release
`devtool` SHA-256 prefixes `a66d48110d36` (old default) and
`87b2ee04a73a` (unconditional opening priority).

### Sustained opening field and yielded slices

The first-useful-field time records the first publication under the
threshold, even when later publications rise above it again.
`devtool schedule --opening-quality` now also reports
`sustained_field_threshold_ms`: the first publication from which every
later one in the replay stays under the threshold. On capture 186 the
unconditional rule crossed at about 193 ms but only stayed under from
about 694 ms. The previous default stayed under from 198 ms. A guard-only
and yield-only ablation (two paced runs each, `12ec97b` with the old
config switches) traced the late field to the first-start guard: 695 ms
with the guard, 193–196 ms without it.

Until now, a slice that yielded to publish an opening birth still counted
as one of the six slices owed for the path, and its unused evaluations
were lost. In settled replay this caused the only quality difference
of the opening rule. On capture 186 at path 32 it found 19 planets
instead of 20, with explored RMSE 0.031 instead of 0.024. Yield alone
produced the same loss. The yielded slice no longer counts. Settled
beliefs then matched the previous default on captures 186 and 187 and
synthetic maps 34021, 34023 and 35414 at path 32. The refund added 1,000–1,300 evaluations
through 32 paths, except on capture 187, where the count was unchanged.

Paced M4 release replay, 32 paths at 85 ms, six workers, four rotated
repeats per arm, run alternately in one session. Sustained-threshold times are in ms:

| Layout | Previous default | Unconditional rule | With slice refund |
| --- | ---: | ---: | ---: |
| Capture 186 | 198 | 693–694 | 700–703 |
| Capture 187 | 445–449 | 446–450 | 441–450 |
| Synthetic 34021 | 717–722 | 622–658 | 425–641 |
| Synthetic 34023 | 887–2,068 | 919–2,066 | 919–934 |
| Synthetic 35411 | 780–874 | 727 | 723–729 |
| Synthetic 35414 | 1,044–1,049 | 900–901 | 723–724 |
| Synthetic 35415 | 326–332 | 313–321 | 312–333 |

Final path-32 recall with the refund matched or exceeded the unconditional
rule's on 34023 and 35415. Elsewhere it was within the run-to-run spread.
Median CPU per path and p90 publish lag were similar across arms. The refund
does not address the guard's cost on capture 186. Removing the guard
restored about 195 ms there but gave up most of the synthetic gains:
35414 rose to about 1,020 ms, and 34021 and 35411 also got later.
Later repeats of that comparison ran under unrelated
machine load and were discarded. Running the full-row refit right after
each yielded birth before the remaining slices made capture 186 and
three synthetic maps later and was rejected. The open question is a guard
bar between one nat and none that keeps the synthetic gains without
the capture 186 delay.

### Deferred opening backups

Not adopted. The code is on branch `worktree-agent-a4c9c0085ebc8a364` (`e00e348`).

Decision D1 kept the early publication of the first-ranked birth and
used later slices to finish the backups it skipped. A finished backup
replaces the map when its evidence beats the map's on the current rows,
and the switch is published like a birth. The design choices are:

- The backups run before the death trial of the birth, so the trial
  tests whichever map wins. No seeding or new birth starts meanwhile.
- New paths reset the backups' rounds, as for any partial. The decision
  scores the backups and the map on the rows of that slice.
- Backups still pending when the 12-path window ends are finished and
  compared. Nothing new is deferred after the window.
- An audit adoption or `finish` drops them with the rest of the pending
  work. No other birth or death can run while they are pending.

The first version kept every backup. A deterministic count on the settled
replay showed 158 first-ranked opening births across the 12 layouts below,
of which 79 were later replaced by a backup. A backup can be another
planet that coexists with the birth, so a switch may remove one real
planet to add another. The count did not record how often that happened.
The second version (`near`) keeps only backups
whose planet overlaps the one born. The others are dropped and can return
as ordinary births on top of the new map.

Paced replay used release `devtool`: the base at `0251797` (SHA-256 prefix
`b1febeec13e6`), all backups (`62430aa5c825`), overlapping backups
(`0ad9319e38ab`), and an optional arm that fits only the runner-up with
the first start before publishing (`cfdf225f93f0`). Each run used 32 paths at
85 ms intervals with six workers. Arm order was rotated per layout and repeat,
and every block waited for a one-minute load under 4. Session 1 ran in Low
Power Mode, four repeats per arm. One synthetic 34023 block had p90 lag of
168–241 ms in all arms and was discarded. Low Power Mode was then turned off.
Session 3 ran three repeats per arm at full power. Session 2 repeated the
same arms, and session 3 reproduced its results within a few ms.
Sustained-threshold medians in ms:

| Layout | S1 base | S1 all backups | S1 runner-up | S3 base | S3 all backups | S3 overlapping |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Capture 186 | 708 | 708 | 713 | 701 | 700 | 699 |
| Capture 187 | 454 | 450 | 452 | 447 | 444 | 445 |
| Synthetic 34021 | 657 | 684 | 536 | 459 | 582 | 377 |
| Synthetic 34023 | 925 | 863 | 998 | 737 | 734 | 733 |
| Synthetic 35411 | 726 | 804 | 742 | 660 | 670 | 653 |
| Synthetic 35412 | 396 | 479 | 410 | 373 | 362 | 361 |
| Synthetic 35413 | 587 | 684 | 626 | 540 | 552 | 545 |
| Synthetic 35414 | 724 | 1,009 | 1,019 | 711 | 980 | 978 |
| Synthetic 35415 | 318 | 332 | 321 | 293 | 300 | 296 |
| Synthetic 35416 | 607 | 665 | 638 | 570 | 590 | 588 |
| Synthetic 35417 | 841 | 943 | 926 | 804 | 782 | 782 |
| Synthetic 35418 | 800 | 804 | 806 | 791 | 790 | 790 |
| Median change vs base | | +43 | +15 | | +3 | −1 |

First-threshold times equalled sustained times except for 34023 with
overlapping backups, which first crossed at 572 ms. Panel medians of final
recall, explored RMSE, CPU per path and p90 lag stayed within the run spread.
In session 1, all backups improved final explored RMSE on 35415 (0.129 to
0.038) and 35417. They worsened it on 35413 and 35414.

Settled `devtool eval` with four threads and no cache matched the base
at path 12 on every layout. The one exception was 34023 with overlapping
backups: 15 planets and recall 14 instead of 14 and 13, and explored RMSE
0.104 instead of 0.135. Median evaluations through 12 paths rose from 5,001
to 5,929 with all backups and to 5,470 with overlapping backups. At path
32, 35412 improved from recall 21 with one spurious planet to 24 without
one. Capture 186 got worse: explored RMSE rose from 0.024 to 0.031 with all
backups and to 0.043 with overlapping backups.

Neither version fixes capture 186. Every arm that does extra joint-fit
work before the next birth gives back the guard's gain on 35414, about
270 ms. Overlapping backups win on 34021 and roughly break even elsewhere.
At full power the panel median is flat and the sum over layouts is later.
The 35414 loss is inferred to come from the backup refits delaying the next
birth; no trace confirmed it. The panel has 12 layouts and no game-score
measurement.

## Dynamic launch cost and opponent pressure

Run `python scripts/tournament/pressure_check.py GAMES` on the saved
energy-flight games and again with `--baseline-only`. For each distinct
victim in a menu, take the longest recorded verified flight horizon.
The bot snapshot supplies distance, round age and roster. The inbound
protocol prefix supplies paid launch rates and recently reconstructed raw
kills. The capability proxy excludes the focal bot and candidate victim.
The referee supplies only the first future removal and round boundaries.
An own or self kill ends observation of that life. Snapshots within 50 ms
of a victim's death are skipped to avoid ambiguous ordering across clocks.

A regularized exponential hazard estimates third-party removal over the
observed at-risk exposure. Its loss uses exact observed exposure up to
censoring. This is a cause-specific descriptive model under the historical
policies. Own-shot censoring can be selective, and the proxy cannot recover
what would have happened after a different shot. No same-round final K/D or
opponent identities are model features.

| Prior games | Target menus | External removals | Geometry and phase loss, by held-out seed | Add count | Add prior launch and kill rates |
| --- | ---: | ---: | --- | --- | --- |
| All four policies | 2,699 | 96 | 16.0 / 15.4 | 15.9 / 15.4 | 15.2 / 14.2 |
| Default policy only | 676 | 19 | 11.8 / 16.3 | 11.9 / 16.3 | 28.6 / 15.8 |

Loss is negative log likelihood per 100 rows, lower is better. Rates
helped across both held-out seeds in the pooled policies but transferred
poorly in one default-only fold. In the first 20 seconds the four-player
and eight-player Savo rooms each had six observed third-party removals,
while the sample-only rooms had none. Larger rooms alone supplied little
predictive improvement. This favors testing observed attack pressure
over scaling flight cost by player count alone. The older data are still
too small to fit a live scale or an opponent-specific coefficient. An
energy shadow price can use the bot's own reserve and expected income
separately from estimated risk of losing a target while the shot is in
flight. [Competing risks](https://doi.org/10.1080/01621459.1999.10474144)

The design peer added explicit censoring checks and emphasized that race
loss is only one part of shot value. We keep full-round score as the
closed-loop primary outcome because energy, launch frequency, and the
ability to choose different targets matter. Censored preemption and opening
results explain its movement. OpenCode returned no review.

For confirmation, compare the frozen dynamic rule with both default and a
fixed weight matching its average, blocked on fresh seed and matched roster
and seat. Randomize run order and repeat the default in a subset of blocks,
including Savo. Combine the equally weighted roster contrasts within each
seed before inference. Use a prespecified five-point-per-70-second minimum
effect and one final paired interval and randomization test. Twelve pilot
seeds can estimate paired variance without looking at policy effects for
sizing. For scale, paired seed SD of 8 or 15 points gives roughly 21 or
71 fresh confirmation seeds for 80% power at that minimum effect under a
normal planning approximation. Two old seeds and one large repeat cannot
estimate the sample size reliably. Choose a cap before confirmation and
report the resulting uncertainty if the cap binds. Analyze count and
opponent-strength interactions as secondary results. [Randomized blocks](https://www.itl.nist.gov/div898/handbook/pri/section3/pri332.htm) ·
[Matched permutations](https://doi.org/10.2307/2347314)

## Additional birth-ranker training

The original 152-byte config is versioned as
[birth-ranker-v1.json](../../scripts/neural/weights/birth-ranker-v1.json).
The default opening rule runs independently of the learned weights.
[birth-ranker-v2.json](../../scripts/neural/weights/birth-ranker-v2.json)
uses the same five inputs and training objective, with 291 teacher-labelled
menus across 40 training layouts. The expansion used synthetic seeds
54101–54130 in addition to the ten original layouts. Multiples of five used
12 planets, seeds ending in remainder one used 36, and the rest used 24.
Teacher collection replayed 20 paths per world using two workers on the
M4 release build and the same exact joint-fit labels.

The holdouts had 26 existing menus, 49 menus across the four new referee
layouts, and 103 menus from twelve fresh synthetic seeds 54201–54212
with the same planet-count assignment. All 178 menus had the same top
candidate and same set of top-three candidates under the baseline and both
learned versions. The baseline already selected an acceptable first fit
in 159 of 163 menus where the teacher found a valid improvement. These
weights are experimental checkpoints. The widened data support spending
effort on compute allocation and teacher labels that distinguish backup
value before training another ranker on the same features.

## Opening rule on the 40-layout panel

2026-12-04, re-judged under the [replay protocol](../estimator-evaluation.md#comparing-variants-in-replay)
(P4). The opening rule has a first-start guard and a yield that publishes
each opening birth. The refund (`0251797`) stops a yielded slice from counting
against the path's slice budget. Grades: *observed* unless marked.

Arms, release `devtool` (SHA-256 prefixes in brackets):
- `none`: `12ec97b`, default config, rule off (`1cee0e1913d4`).
- `rule`: `52ec039`, guard and yield (`186f7dadffd7`).
- `main`: `b77e340`, guard, yield and refund (`883cfd23e46a`).
- `noguard`: `main` with `self.opening_first_only = false`, i.e. yield and refund (`c75c1a1d7464`).

The two old trees got current main's `src/bin/devtool/schedule.rs` without
`slice_stops`, so every arm computes the opening metrics the same way.
Settled `devtool eval` at `0251797` (refund only) matched `main` bit for bit
on all 40 layouts. A paced check on the 8 layouts where `main` and `rule`
differed most reproduced `main`'s results with the refund-only build. So the
`main` − `rule` difference is the refund.

Paced: `scripts/paced_panel.sh`, default 40 layouts, 2 repeats, 4 arms, 320
runs, 32 paths at 85 ms, six workers. Each world block also waited until no
`einsteinbot` process ran. The 1-minute load was 2.6–6.1 at block starts.
Settled: `devtool eval --mode estimator --paths 32 --checkpoints 12,32
--threads 4 --no-cache` on the same 40 layouts. Statistics come from
`scripts/paired_compare.py`, with ties within 10 ms and 0.005 (settled
ratio: 0.005 too). Differences are arm − base, so negative is better.

Paced primary metrics, median difference with its layout-bootstrap interval:

| Pair | Sustained threshold, ms | better / tie / worse | Mean explored ratio | better / tie / worse |
| --- | ---: | ---: | ---: | ---: |
| `rule` − `none` (guard + yield) | −40 [−82, −22] | 30 / 7 / 3 | −0.014 [−0.028, −0.002] | 24 / 12 / 4 |
| `main` − `rule` (refund) | +1 [−1, +2] | 5 / 30 / 5 | +0.002 [+0.0001, +0.010] | 5 / 19 / 16 |
| `main` − `none` (all) | −39 [−86, −24] | 32 / 6 / 2 | −0.002 [−0.009, +0.0002] | 17 / 16 / 7 |
| `noguard` − `main` (guard removed) | +15 [+3, +23] | 3 / 14 / 23 | +0.0005 [−0.0005, +0.006] | 11 / 13 / 16 |

Means, with the flips that drive them. Sustained-threshold flips over 100 ms:

| Pair | Mean, ms | Earlier by > 100 ms | Later by > 100 ms |
| --- | ---: | --- | --- |
| `rule` − `none` | −57 [−102, −15] | capture 96 (−547), 36004 (−308), 36005, 36006, 35414, 35413, 36003, 34021, 35411 | capture 186 (+499) |
| `main` − `rule` | −20 [−57, +5] | capture 60:0 (−600), 35414 (−181), 35412 (−101) | none |
| `main` − `none` | −77 [−129, −27] | capture 96 (−549), capture 60:0 (−507), 36004 (−353), 35414 (−312), 35417, 36006, 36005, 35413, 36009, 36014, 35411 | capture 186 (+507) |
| `noguard` − `main` | +41 [−5, +101] | capture 186 (−508) | 35417 (+516), 34023 (+399), 36008 (+313), 35414 (+295) |

In `noguard` − `main`, the 35417 and 34023 flips come from one jumping repeat
each. The 36008 and 35414 flips repeat.

Mean explored ratio, means and the layouts that moved by more than 0.1:
- `rule` − `none`: −0.024 [−0.040, −0.009]. Better: capture 96 (−0.22), 36001 (−0.11). Worse: 36005 (+0.10).
- `main` − `rule`: +0.052 [+0.012, +0.107]. Worse: 36010 (+0.80), 35416 (+0.44), 36014 (+0.25), 35414 (+0.23), 35418 (+0.19). Better: 36005 (−0.11). Both repeats agree on all five regressions, and the refund-only build reproduced them. Without the five, the median is +0.0007 (11 worse, 5 better). Thirteen of the 16 regressions are on synthetic layouts.
- `main` − `none`: +0.028 [−0.011, +0.079]. The refund's regressions cancel the rule's gain.
- `noguard` − `main`: −0.018 [−0.050, +0.008]. Removing the guard undoes `main`'s regressions on 35416, 36014 and 35414, but not on 36010 (0.94–0.99 against 0.37 for `rule`).

On 36010 the refund's mean ratio of 1.15–1.35 means the early field was
worse than flat. A diagnostic run showed `main` publishing 5 planets after
path 2 with one of them true; `rule` published 3 with one true. The time
between path 2 and the sustained threshold is under a third of the replay,
so those early maps must have errors several times the flat field. Inferred:
the refunded evaluations accept extra, wrong births on two or three paths,
and the uncapped RMSE near a wrong planet inflates the score. No trace
showed which births were accepted.

Settled, explored RMSE ratio (better / tie / worse):
- `rule` − `none`: at 12 paths 9 / 31 / 0, mean −0.014 [−0.026, −0.005]. Gains on capture 18:1 (−0.17), 36004, capture 90:0, 36003, capture 96:0 and capture 45:0. Recall at 12 paths improved on 7 layouts. At 32 paths 1 / 37 / 2.
- `main` − `rule`: 1 / 38 / 1 at 12, 2 / 37 / 1 at 32 (36004 −0.049, capture 186 −0.011, 35412 +0.020). Evaluations through 32 paths +387 at the median.
- `noguard` − `main`: 0 / 39 / 1 at 12, 1 / 39 / 0 at 32.
- All medians are 0: settled replay changes few layouts.

Secondary, paced: `rule` lowered CPU per path by 8 ms at the median against
`none`; the refund added 1.3 ms [−0.1, +3.2], removing the guard added
8.6 ms. Median p90 publish lag was 35–36 ms in every arm, with no paired
difference. Recall and final explored RMSE favour `rule` over `none` (recall
19 / 17 / 4) and are within their jumps for the other pairs.

Verdicts under the protocol:
- **Guard plus yield: supported.** Both paced primaries improve, the median intervals exclude 0, and the flips favour the rule 9 to 1. Settled gains are confined to the 12-path checkpoint. The known cost is capture 186, about +500 ms.
- **Guard: supported, measured with the refund on.** Removing it makes the sustained threshold later (median +15 ms, 23 layouts worse, 3 better; repeating flips 2 to 1 against). The mean ratio is unchanged. The guard alone without the refund was not measured.
- **Yield: not tested alone.** It is supported only as part of the rule. No arm ran yield without guard and without refund.
- **Refund: harmful on the mean explored ratio, and not supported on sustained time.** The ratio median interval excludes 0 against it and its flips favour the base. Sustained time has no median effect, but its three flips favour the refund, including capture 60:0 (−600 ms). Settled replay is neutral.

Recommendation: run `rule`, i.e. revert `0251797` and keep guard and yield.
This gives up the refund's three sustained-threshold wins, of which capture
60:0 is large. In exchange it avoids repeatable early maps worse than flat on
five synthetic layouts. Whether those early wrong maps cost shots is unmeasured.

Limitations: one shared machine, two repeats; 16 captures and 24 synthetic
layouts, no game-score measurement. The large ratio regressions sit on
synthetic layouts and may partly reflect the uncapped near-planet error. The
36010 mechanism is inferred from one trace. Yield alone, and the guard without
the refund, were not measured. An independent review (Codex) agreed with the
direction and raised the trade against the three sustained wins. That led to
the refund-only paced check and the sensitivity numbers above. Data are in
`/tmp/einstein-rejudge/` (not kept).

## December 9 noise fit follow-up

Profiled the current three-scalar likelihood fit on two disclosed maps (captures 55 and 186) and synthetic seed 35412. The optimized M4 build was based on `43dfdde`. Each arm replayed the first 96 paths at 85 ms per arrival with six estimator threads. The fit itself accounted for 92% of timed noise work over the 288 baseline paths. The admissible raster and residual-series prep made up the rest. The median/p95 per-path fit time was 4.22/9.85 ms cold, 2.37/7.75 ms from the previous estimate, and 2.31/8.38 ms from the previous estimate with a smaller first step. Both warm arms keep the same prior and use the same second-stage white-noise fit.

The ordinary warm arm improved p90 publication lag on the three pilot layouts (19.1 → 16.9, 20.1 → 17.1, and 35.3 → 29.7 ms). In a separate deterministic replay on eight layouts (captures 179, 185, 187 and synthetic 37211–37215), most explored-field errors were similar. Capture 187 had 2.75× the baseline explored-field RMSE and localized 19 vs 20 planets at 64 paths. Keep the prior-based start. A faster likelihood search can change the next estimate's residuals and subsequent map if it converges to different parameters.

The exact alternative computes the same likelihood while forming the Kalman gains, accumulating squared innovations as they arrive. It still stores gains for later residual and Jacobian calculations that reuse them. The bitwise test covers the stored and streaming likelihood over multiple noise scales, lengths, and white levels with missing rows. Three deterministic 64-path replays (capture 187, synthetic 37211, and W1 37215) produced the same noise parameters and checkpoint metrics.

| Optimized M4 release replay | Paths | Median fit (ms) | p95 fit (ms) | p90 publication lag (ms) |
| --- | ---: | ---: | ---: | ---: |
| Capture 55, first run | 384 | 7.72 → 6.31 | 31.81 → 29.26 | 43.14 → 40.11 |
| Capture 187 | 128 | 3.75 → 3.50 | 9.79 → 12.53 | 24.38 → 27.20 |
| Synthetic 37211 | 128 | 9.23 → 7.44 | 34.99 → 27.60 | 38.49 → 33.25 |
| Capture 55, reversed order | 384 | 8.10 → 6.37 | 34.13 → 26.75 | 43.89 → 39.75 |

The repeated capture 55 is one independent map. Past path 96 there, median fit time fell from 11.82 to 8.89 ms and 11.42 to 8.86 ms. The pace was 85 ms with six estimator threads. These times isolate the noise fit and estimator publication. They include no targeting or socket work, and the wall-clock search can take different slices. Raw commands, traces and quality comparisons are in `/private/tmp/einstein-noise.FtqNc1/` on the Mac.

## December 9 targeting pilots

### Opponent-launch re-aim

The original 12300–12309 run ended while waiting for the earlier confirmation's analysis and contained no games. We reran the historical prototype `41ecf39` against its base `da5e74c` on Jolly, with two NewtonBots and one older Einsteinbot in the pool, two pairs concurrent, and three 60-second rounds at rate 4 per game. All 20 games completed and every pair had matching initial planets and spawns in all 30 rounds. Scores aggregate the three rounds within each seed pair.

Kills/min were 29.5 → 31.5, a paired change of +2.07 (95% t interval −2.57 to +6.71, six pairs up out of ten). Points/min changed by +2.50 (−1.73 to +6.73) and deaths/min by +0.60 (−1.32 to +2.52). Mean focal CPU time rose from 238 to 256 seconds per game. Target discards rose from 17.67 to 43.97 per minute, paired +26.30 (22.05 to 30.55), and cancellations from 74 to 772. The p95 completed search took 282 → 298 ms. Keep the blanket trigger out of the default. These are exploratory results on an older targeting build. Raw games are in `jolly:/tmp/einstein-harness/runs/opponent-launch-rerun-12300.o3zqGW`.

### Exact targeting fallback

Widening the mature shortlist from 32 to 128 exact verifications kept all choices on 205 dispatch snapshots from six disclosed captures. It removed two fallbacks to the full search, both selecting the same controls as the baseline and both missing the frozen oracle. Total exact evaluations rose from 16,705 to 18,901. Of the 35 baseline fallbacks, 24 had low energy and no exact safe hit, seven reported all hits doomed, and four had a fallback choice with a victim.

A narrower experiment kept the mature screen and deferred the exact fallback only when it had checked at least one route, found no predicted hit, had under 15 energy, and had no active wave hints or information probes. Across the disclosed panel and 142 additional snapshots from two independent rate-8 timing games, it skipped 50 fallbacks. Exact evaluations dropped from 50,436 to 30,766, and the 237 frozen-oracle hits were unchanged. It removed two predicted hits that missed the oracle and changed one wait reason. These do not measure subsequent real-game aim latency or shot opportunities.

Lowering the screen's map-readiness gate from 96 to 16 fitted paths saved more exact work on an early replay but lost one frozen-oracle hit (42 → 41 across eight layouts and 115 decisions). The low-energy subgroup showed no oracle loss and is exploratory. We did not combine the early gate and the mature fallback experiment. Offline runs are in `/private/tmp/einstein-fallback.dtMHX3/`; the separate current-HEAD live fallback pilot is in `jolly:/tmp/einstein-fallback-69840-v1/`.

On Jolly, the live fallback rule ran paired six-player rate-8 games on eight fresh seeds (69840–69847), one 75-second round per arm, with all initial maps and spawns matched. The rule deferred 182 searches across all eight layouts. The symmetric control diagnostic saw 102 eligible full-search aims and two corresponding launches, both frozen-oracle misses with no compatible referee kill. In the eligible dispatches, pooled search p95 fell from 200 to 45 ms. Overall focal CPU time changed from 103 to 101 s/round, and pooled search p95 from 188.9 to 178.7 ms. Already-affordable matched launch p95 changed from 250.7 to 284.2 ms, conditional on a launch. Scheduled lateness p95 remained two ticks. Kills/min were 45.6 → 44.7, a paired change of −0.9 (95% t interval −12.9 to +11.1). Keep the full exact fallback in the default. The search work saved did not yield a demonstrated gain in live shot timing or strength.

### Selective opening energy

On 56 historical Savo maps, ordinary approaches accounted for 60 of 655 matched launches and 628 of 6,998 spent energy in the first 30 seconds. Only six approaches fell in the first 10 seconds, accounting for about 2% of early spending. Three approaches came within 4.1 units of a rival's recorded endpoint position, including the immediately replaced position. This is a geometric check rather than a referee kill. All three had a predicted miss distance within eight world units.

The staged arm withholds only approaches past eight units of predicted miss during the first 30 seconds of a known round. It keeps predicted hits and promoted retries. The historical screen would skip 32 launches and 352 energy, 5% of the measured opening spend. The seeded two-player pilot uses six fresh layouts, 45-second rounds, and the pinned Savo NewtonBot. Its artifacts are in `jolly:/tmp/einstein-opening-energy.JwPnPj/`.

A cross-check of the eight six-player fallback-control games found zero ordinary approaches among 304 classified focal launches in the first 30 seconds. One further launch was untimed. This separate pool also gave no evidence of enough exposure to test the opening rule.

All six pairs (27430–27435) matched initial layout, spawns and Savo's first three angles. There were four treatment waits on two layouts. Baseline fired three eligible approaches for 40 energy, all on one layout. Focal first-30-second energy spend was 1,036 → 1,048. Focal kills by phase were 5/22/34 → 6/33/20 over 0–15/15–30/30–45 s. Whole-round kills/min were 13.56 → 13.11, with paired change −0.44 (95% t interval −5.26 to +4.38). Savo launched 468 → 489 shots and scored zero kills in either arm. A later check found repeated startup failures in both Savo workers in every game. The score therefore describes play against a broken opponent. See the [healthy Savo follow-up](#selective-opening-energy-in-healthy-games) for the corrected launcher and fresh pairs.

### Independent checks

Claude's noise review added the timing split and a causal quality check. The warm-start state only used the previous estimate. This includes the previous path's white fit, which is already past evidence for the current decision. Claude's fallback review added a symmetric control diagnostic and an exposure check. The rate parameter changes regeneration in this harness, so the proposed concern about wall-clock acceleration did not apply. The opening review suggested a ten-second gate. The historical launch match showed too little affected energy in that window, so the pilot used thirty seconds and preserved all three observed close approaches. OpenCode returned errors for the peer calls.

## December 9 parallel follow-ups

Each track used an isolated copy of `9d3779c`. The screens used layout blocks as the unit of evidence, with mirrors averaged within a layout and distinct capture views deduplicated. Jolly workloads used disjoint physical CPU sets including their SMT siblings. Competitive pilot quantities use fixed referee game time. We reported availability, opponent health, and activation separately from score instead of filtering valid treatment games by events that the treatment itself might change.

The temporary pilot runner records binary hashes, settings, CPU topology, focal seat, arm order and mirrors. Its analyzer validates joins, every mirror's starting geometry, score reconciliation and availability before summarizing layout-level differences. Slow but otherwise valid games stay visible as pace outcomes. Four fixture tests passed, and the runner's analyzer checked 12 existing referee rounds. It supports the existing FFA launcher and can separate active and passive victims when roles are supplied. These were FFA pilots, including a duel without passive targets, using the existing referee. Runner, tests and instructions are in `/private/tmp/einstein-pilot.ziCKoQ/`.

### Selective replacement on an opponent launch

Across all 275 local recordings and two disclosed timing controls, 167 recordings had decisions without firing-plan timing and 47 had no targeting decisions. The 63 compatible recordings formed 55 inferred layout groups, including 51 multiplayer groups with 401.4 recorded focal-bot-minutes. Concurrent views and continuing reconnect segments were grouped. There were 29,831 timed predicted-hit sends and 1,849 holds with at least 250 ms slack. The conservative first-collision check flagged 17 launches across 10 layouts. Sixteen had observed endpoints and repositioning consistent with the rival arriving first. None had disclosed or referee verification. At 150 ms slack it flagged 36 launches.

On the frozen original snapshots, adding only the new launch produced three different eligible replacement forecasts, all on capture 278. Two alternatives took 171–172 predicted flight ticks. This opportunity estimate uses holds that actually survived to send. A controlled test passed the threat, harmless launch, no viable or timely replacement, insufficient energy/bytes and stale-roster cases without canceling the original hold. The sparse, unscored positives do not support a new live strength panel for this gate. Keep the current policy. Full manifest, sensitivities and controlled test are in `/private/tmp/einstein-selective-reaim.NeEzCC/`.

### Bounded or resumed exact fallback

Replayed the previous eight-pair fallback pilot and linked 284 covered aims. Only 6/182 deferred aims had the same belief, roster and deliberate projectile identities at the next recorded dispatch. Comparing the physical planet and residual summaries as well as versions did not rescue additional opportunities. Full fallback produced two direct launches from eligible control aims, both oracle misses. A reused heading would still need fresh ranking, energy and race checks.

The older pooled request-to-launch p95 is sensitive to what launches. Long post-search holds rose from 8/342 to 16/337, and map-reset requests included delays of several seconds. A post hoc subset omitting holds of at least 100 ms and map resets gave p95 216 → 206 ms, whereas the unfiltered 251 → 284 ms comparison went the other way. The conditional subset is descriptive. Already-affordable aim queue p95 stayed at 2 ms and worker p95 improved. Only 1/35 slow treatment launches had an identifiable previous deferral in the same life within one second. The earlier pooled timing does not identify a worker-queue penalty caused by the cutoff.

The 275-capture census found no actual experimental cutoff outside the Jolly pilot. A historical proxy calibrated against the symmetric control matched 99 of 102 instrumental positives and 99 of its 102 identifications were true positives. It found 17,280 comparable aims in 23 deduplicated intervals. Only 1,315 (7.6%) had a next logged aim within one second with the same roster, recorded map and deliberate projectiles. Interval median was 6.7%. These counts estimate how often a resume might be possible. Measuring the effect of a cutoff still requires the live paired pilot. Keep the full exact fallback. Report and reproduction are in `/private/tmp/einstein-fallback-followup.5sHFlZ/RESULTS.md`.

### Where late launches spend time

Of 275 recordings, 228 carried compatible stage timings and 35 carried launch times. Deduplicating overlapping views left 29 timing-capable layout clusters and 13,886 joined launches. The old ledger classified 2,029 launches as affordable with at least 200 ms of request-to-receipt time. Pending before dispatch was the dominant component on 21 of the 27 clusters with such a launch. Search dominated three, hold two and send-to-receipt one. Pooling launches gives 940 search-dominated and 914 pending-dominated cases, but three captures at `af4b39e` supplied 913 of the 940 search cases. These archive stages are estimated from client timings and lack authoritative affordability and attempt lineage.

The optimized Jolly trace at `9d3779c` pairs three 75-second six-player rate-8 layouts, one normal and one instrumented client run per layout on identical core masks. The referee records per-tick energy and associates accepted input ordinal with actual launches. Client memory-sidecar events preserve the attempt ID across dispatch, cancellation, hold, send and receipt. The headless referee uses the same game and network code with graphics disabled in both arms. Both processes flush their trace outside scored play.

All 298 traced launches joined across the client and referee. In 295 non-opening launches, 97 took at least 200 ms from request to receipt. Only 18 still took that long from the selected speed's first referee-affordable tick after request. Six were search-dominated across all three seeds. The other 12 were held on seed 74203 while the firing clock was still unmeasured. In all 12, the prior energy reply was below the selected speed and the next was sufficient. The median final poll interval was 255.5 ms. The server could afford these shots 15–16 ticks before launch. The archived proxy surfaced in 117 launches across 12 timing-capable clusters and three earlier builds, including five in the newest recording.

Counting from the earlier shot opportunity, 32 launches passed 200 ms after the final speed was first affordable. Fourteen were dominated by previous candidates, 12 waiting for a different speed to afford and two searching. The other 18 were the same final-attempt delays. This opportunity analysis is retrospective about speed. It also tracks 59 ends at death and three at round end, with one sent command dropped by death. Across the three pairs, instrumented CPU time changed by +2.25, +3.11 and −9.95 seconds. Tick p95 differed by at most 0.08 ms. Play diverged within each pair, so this check cannot resolve small instrumentation effects. The measurements use loopback and a fixed six-player roster. See `/private/tmp/einstein-current-latency.ksNSut/METHOD.md` and the copied panel traces in the same directory.

The targeted timing candidate is to shorten the follow-up poll when the firing clock is unmeasured, the rate is known and a held shot still needs an affordability reply. Compare the 250 ms path with the existing 100 ms minimum spacing within the same byte budget. Measure both waits and extra polls. Claude's independent check raised missing rate estimates as a second cause of the same poll cadence. The preceding reply already recorded a learned rate for all 12 traced cases and for 91 of the 117 archive proxy events. A separate slower-step server run could check whether the delay follows wall-clock poll spacing or a fixed number of ticks. OpenCode model discovery failed.

### Selective opening energy in healthy games

The 27430–27435 launcher caused both Savo workers to crash repeatedly in all 12 games. The new file-based launcher used Savo `90f07b9`, hidden planets, two active entries, one physical CPU and sibling per bot, and 45 scored seconds per game. Every new game verified that both Savo workers returned results. The 24-planet/rate-5 control on three layouts (72700–72702) passed the frozen health and opportunity gate. Across both seats it gave six eligible launches of 116 and 81 of 1,392 opening energy (5.82%). Savo scored five opening kills and ten total active kills.

The fresh paired pilot (72710–72712) completed all 12 rounds. It used the same cores sequentially for both arms, swapped seats and balanced arm order. Initial geometry and spawns matched, scores reconciled and Savo scored an opening kill on every layout. The six baseline games had one eligible launch out of 101, representing 12 of 1,137 opening energy (1.1%). Treatment waited zero times in 423 opening decisions. Opening energy spent was 1,137 → 1,129, focal active kills 65 → 61 and Savo active kills 11 → 9. The three mirror-averaged point-margin differences were +0.5, +4.5 and −6.5 per round, with mean −0.5 and descriptive 95% t interval −14.3 to +13.3. The zero treatment waits preclude attributing the swings to the rule.

The wider archive supplied 145 distinct main-database openings with known boundaries and adequate duration after grouping matching starting spawns. It found 50 eligible launches among 5,731 classified, and one among 978 classified in the newest 20 openings. Fifteen additional condition games supplied 430 classified launches with zero eligible. Some condition cells share layout seeds. The 103 main recordings without known opening boundaries cannot be used for a first-30-second gate. No policy change. The raw live games are in `jolly:/tmp/einstein-opening-coverage-eqphxy/paired24`, with manifests, screening and paired analysis in `/private/tmp/einstein-opening-coverage.eqphxy/`.

### Noise warm-start across the disclosed archive

The archive census found 373 representatives with disclosed truth and at least one path from 95 captures, after dropping overlapping observations of the same game. Of these, 93 had at least 32 paths and 75 at least 64. One repeated planet layout belongs to one statistical block, leaving 92 distinct layouts in the larger panel and 74 at path 64. Another 62 games had 8–31 paths, and 218 with fewer than eight could never activate the guard. The estimator consumed the recorded paths in order and disclosed truth was used only for scoring.

The optimized `9d3779c` variant compared the current prior start, an ordinary fit from the previous complete estimate, and a guarded fit. The guard stays cold for the first 32 paths and while planet count is changing. It tries a shorter first-stage step after a stable count, and retries cold when a log parameter moves by more than 0.125 or the posterior is nonfinite. All three arms use the exact streaming likelihood. Every main recording triple ran on one physical CPU at a time with rotating arm order and a deterministic work budget. Error changes below are in percentage points of each capture's flat-field RMSE, so the scale does not explode when cold-start error is near zero.

The separate paced workload used 24 hash-selected untouched layouts that reach 64 paths, two repeats per arm, and observations every 85 ms. Across layout blocks, the median paired change in p90 publication lag after path 32 was −2.97 ms for ordinary warm start (95% bootstrap interval −3.49 to −1.23 ms) and +0.77 ms for the guard (−0.72 to +1.52 ms). The worst per-layout changes were +51.9 and +77.6 ms. Both had zero median change in arrivals left waiting. Whole estimator CPU per path changed by −0.114 and −0.018 ms at the median. Ordinary time-weighted explored error crossed a 0.5-point change on three layouts in the better direction and five in the worse direction. The guard crossed it on three better and one worse. These are estimator-only timing results at a fixed arrival pace, with no live targeting load.

A 96-path sensitivity used six selected untouched layouts and challenge capture 187. All 18 overlapping non-timing checkpoints at paths 32, 48 and 64 matched the shorter Jolly prefixes. At path 96, both variants exceeded the 0.5-point loss threshold on one untouched layout (capture 36), with zero improvement cases at that threshold. The guard lost one localized planet on a different untouched layout (capture 58). On challenge capture 187, ordinary and guarded explored error deltas fell to +0.13 and +0.37 points respectively. Ordinary still localized two fewer planets there. The primary panel and this sensitivity share layouts.

All 155 eligible triples completed with 154 distinct geometries, including 62 short games on a separate lane. The guard exactly matched cold through path 32. Among the 86 untouched layouts with a post-32 checkpoint, ordinary warm start improved explored error by at least 0.5 points somewhere on 13 layouts and worsened it by that much on 21. The guard improved five and worsened seven. Among the 69 untouched layouts that reached 64, ordinary had nine losses on consecutive checkpoints and the guard two. This includes transient errors that are gone by the last checkpoint.

| Untouched layouts at path 64 (69) | Ordinary warm | Guarded warm |
| --- | ---: | ---: |
| Explored error at least 0.5 points better / worse | 3 / 9 | 2 / 3 |
| Median explored error change | about 0 | about 0 |
| Mean explored error change | +0.59 points | −0.01 points |
| Worst explored error change | +28.83 points | +2.40 points |
| Planets localized within 2 units, fewer / more | 11 / 8 | 5 / 6 |
| Spurious planets, fewer / more | 8 / 11 | 7 / 4 |

The prior challenge loss recurred on Jolly. At path 64 both warm variants increased explored error by about 2.49 points of flat error on capture 187, or 2.75× its small cold-start error. Several layout outcomes differed between the Mac and Linux runs, so the two host cohorts were analyzed separately.

In the 92-layout primary panel, median paired total fit time fell 39.9% ordinary and 3.4% guarded, including retries. After path 32 the median reductions were 35.1% and 6.3%. The median change in per-layout post-32 fit p95 was −2.78 ms ordinary and +1.24 ms guarded. The guard retried 790 of 2,082 warm attempts. On 24 fixed-input replays from 23 layouts, it used nearly the same total fit time as cold and raised pooled fit p95 from 7.78 to 8.81 ms. Its accepted fits could have lower scores than cold, and the first diverging fit on challenge 187 had a better posterior despite the later field penalty. Claude's independent review added the score and retry-cost checks. OpenCode model discovery failed.

Keep the prior start. The simpler warm variant has consistent fit savings with more accuracy losses. The guard cuts the number of these losses but its retries leave little fit-time saving, and the paced run showed no supported improvement in publication p90 or backlog. Recordings, scored checkpoints, build and run manifests, and reproduction commands are in `jolly:/tmp/einstein-guarded-noise-9d3779c-zjqxSE/` and `/private/tmp/einstein-guarded-noise.zjqxSE/`.

### Experiment protocol checks

The tournament protocol's matched starts, fixed referee game time, seed-level aggregation and seat swaps were used where applicable. Claude's review added the check for instrumentation overhead and the separate validation of mechanism, availability and exposure. It confirmed the reason to keep valid games with zero treatment exposure and report that exposure alongside overall scores. OpenCode returned a run error. The archive establishes where each intervention could plausibly matter. Effects on live strength need fresh paired games.

## December 9 decision experiments

The five experiments used independent isolated builds from documented baseline `8417620`. A replay scores choices against disclosed truth with the recorded world and candidate availability held fixed. Trace runs establish when a result, belief or energy reply was actually available. Referee matches measure behavior once the policy itself changes play. We kept these comparisons separate. Repeated recordings and seats of one layout belong to one layout block.

Claude's independent review added a dispatch-versus-itself control for the freshness experiment and suggested checking both belief age and the number of intervening observations. It also suggested randomization within energy strata for a live launch-now policy study and retaining valid zero-exposure games in the policy estimate. The client timing experiments use monotonic availability and the live timing analyses use authoritative referee ticks, so the proposed exclusion of every unmeasured client clock was unnecessary. OpenCode model discovery failed.

### More candidates or more checks under one deadline

The archive had 275 disclosed game instances with decisions and 14,455 eligible aims among 17,151 rows. The phase-stratified frozen sample contained 3,052 aims on 252 distinct layouts. The three policies shared one completed incumbent. Extra work had at most 20 ms and ended at 120 ms total. Slow incumbents still completed and left zero extra allowance on 425 aims. Another 376 received a reduced allowance. The current-build replay reconstructed dispatch state and belief. It matched the recorded control in 500 of the 2,737 cases with one, so this is a paired comparison on reconstructed inputs. A candidate had to finish before the cutoff to replace the incumbent.

The wider search added 45 frozen oracle wins and lost 13. The equal-layout mean moved +3.00 percentage points (95% layout bootstrap interval +1.73 to +4.39), but the many brief maps in old capture 47 supplied 38 gains and six losses. The rest of the archive had seven gains and seven losses, or +0.01 points by layout (−0.32 to +0.32). Treating each of the 67 captures as one block gave +0.10 points (−0.15 to +0.39). The post-ready-time race sensitivity changed one of the gains. Verification under recorded map uncertainty was eligible on 206 aims in 41 layouts, changed 58 choices and added one frozen oracle win while losing three. The two methods had 205 aims of common positive-budget availability. Breadth made zero net win changes there.

The denser reference evaluated 995 selected aims on 215 layouts. In the 472 misses that had a winning reference control, the incumbent menu already contained a truth winner on 45. Another 36 had a winning control outside the menu that the original belief also recognized. In 391, the winning reference was a miss or lost race on the original belief. Of those, 387 changed or lost the geometric victim and four were pure race losses. The reference is a finer search, and its counts diagnose disagreements within the controls searched. These replays compare first hits and arrival races on frozen state.

The diversity follow-up compared eight covariance draws with a mixed set of eight that inserted one plausible planet in four draws using frozen fog evidence. Both variants were available on 186 aims in 26 layouts. Mixed draws changed 43 recommendations relative to covariance-only voting and added one oracle win while losing two (−0.59 points by layout, 95% interval −2.24 to +0.77). Covariance-only added one and lost seven against the incumbent. The mixed arm added zero and lost seven. Greater label disagreement did not improve decisions on this set. In a separate check, 101 of 119 mature changes between winning controls spent more energy in the wider arm. See `/private/tmp/einstein-search-budget.Gvcn55/RESULTS.md` and the downloaded raw outputs.

### Fresh belief before the send

The archive supplied 13,886 joined launches across 29 timing-capable representative recordings. In 3,175 (22.9%), a completed path arrived at least 25 ms inside the dispatch-to-send window. The archive has no complete map publication series. The Jolly experiment therefore traced map version and fitted path count at actual publication and compared those monotonic timestamps with the write. It used the same menu and frozen world to grade the dispatch and latest available beliefs, with disclosed truth used after candidate formation. Re-scoring the dispatch belief reproduced 183 of 183 original hit labels.

On four primary 48-second Jolly layouts, 533 dispatches led to 183 writes and 181 launches linked to the referee. Fresh belief was available before 133 writes. It changed the original control's hit or race label 39 times, improving agreement with disclosed geometry 34 times and worsening it four times. Choosing the winner again from the fixed menu gave 69 oracle wins, compared with 71 under the dispatch belief. A single physical-miss prediction would have vetoed 36 launched shots, including two linked referee kills.

A stricter shadow veto requires two post-dispatch beliefs with different fitted-path counts to predict a miss before send, with at least 20 ms of lead. In the four primary layouts it flagged 24 launches with zero linked referee kills, representing 218 of 1,944 spent energy. Those paths may help future aims, and the energy total bounds exposure without measuring how the resulting policy spends it. The matched instrumentation check found trace-minus-base focal CPU differences of +0.11, +0.68, −0.25 and +1.67 s. Server tick p95 differed by at most 0.053 ms across each pair. The two arms started with identical geometry and spawns and played divergent games.

Four additional predeclared trace layouts falsified the broad veto. Across eight layouts, 285 of 382 scored writes had newer belief and 75 changed the fixed control's hit or race forecast, with 66 improvements and six regressions in agreement with truth. Re-ranking the fixed menu gave 152 oracle wins under the latest belief and 157 at dispatch. The repeated-miss veto flagged 49 launches, including three linked kills on two additional layouts. The flagged shots used 436 of 3,995 energy. All three kills occurred in the first 15 seconds. Applying a late-only restriction retrospectively left 13 non-kill launches across six layouts.

The fresh late-only shadow froze eligibility at aim dispatch at least 15 seconds after the first authoritative active tick. Four independent 42-second layouts produced 161 joined launches, 102 from late aims. The repeated-miss gate flagged seven shots across all four layouts, costing 57 of the 1,061 energy from late aims. Six completed without a nearby own kill. One had a nearby own kill with unresolved projectile attribution. Median publication lead was 127.7 ms. Fresh-belief ranking retained 62 oracle wins while issuing eight fewer recommendations in this small panel. The exposure and unresolved kill leave this as a shadow result. Keep the existing firing policy. The cutoff test, traces and matched instrumentation results are in `/private/tmp/einstein-fresh-belief.KhhLQC/`.

### Shorter confirmation polls while the firing clock is unmeasured

The 250 → 100 ms experiment changes only follow-up polls after an insufficient reply for the current held shot. It requires a known regeneration rate, an unmeasured firing clock and credit outside tight mode. The confirmation still requires a reply showing sufficient energy. The 10 traced Jolly games used one binary, five paired conditions on four layouts, matching starts and fixed affinity. The known provoking layout ran at the normal 60 Hz and about 47 Hz. The three remaining layouts were fresh.

| Layout and tick condition | Held shots at least 200 ms after referee affordability, 250 → 100 | Polls expedited in the 100 ms arm |
| --- | ---: | ---: |
| 74203 normal | 13 → 3 | 17 |
| 74311 normal | 0 → 3 | 12 |
| 74312 normal | 0 → 0 | 3 |
| 74203 slow | 5 → 2 | 52 |
| 74313 slow | 4 → 1 | 58 |

The faster arm advanced 142 poll commands compared with the same-state 250 ms deadline. Normal-rate layout 74311 rose from 818 to 1,015 outbound bytes, and observed client credit fell from 350.0 to 191.8 bytes. The fast arm spent between 9.294 and 9.702 of its 45 seconds in the tight-credit region. Its 12 expedited requests account for at most 24 direct bytes while holding the command history fixed. Changes in later shot and poll history prevent a causal attribution of the remaining gross difference.

One fast-arm re-aim command overlapped a launch the client had not yet received. The server accepted a speed-3 angle at 1.8 energy after the previous speed-10 shot had spent energy, then waited ten ticks to launch. Its preceding poll was ordinary. The original timing study had seen a baseline overlap with sufficient replacement energy. This is a separate ordering mechanism. The order of these events rules out the immediately preceding poll as a direct trigger and leaves possible indirect effects unresolved.

The credit follow-up compared the 100 ms arm with one requiring 320 bytes of modeled credit before expediting. Two matched layouts completed. All expedited polls from either arm had sufficient credit to pass the new threshold. On the fresh layout, the more conservative arm still entered tight mode later while issuing 941 outbound bytes versus 632 in the other arm. These rounds did not exercise the differentiating credit band. Claude suggested a per-hold zero-refill view and a fixed-schedule check to remove closed-loop command differences. The live comparison pursued the cumulative credit lead with an absolute gate, then checked the discriminating band in a deterministic fixture. At 300 bytes, the 256-byte guard admitted a poll at +100 ms and the 320-byte guard waited to +250 ms in the same held shot. Each spent two poll bytes. The higher reserve deferred that spend rather than eliminating it. The exact boundary and fixed-schedule checks passed with all 27 firing tests in scratch. OpenCode model discovery failed. Keep the current cadence. See `/private/tmp/einstein-confirm-poll.OPncjd/RESULTS.md`.

### Affordable shot now versus waiting

The read-only archive scan joined 28,256 launches to decisions, sends and wire receipts. Accounting for overlapping recordings left 55 inferred layout blocks and 25,897 observations fit for the target-survival analysis. The chronological holdout contained 20 layout blocks. Rival-attributed target exits before the impact band rose from 8/2,474 below 30 flight ticks to 523/1,527 at 120 or more. The wire proxy found all 95 before-band rival kills in four existing referee layouts. Own early hits were a separate outcome. Recent rival traffic improved a flight-only forecast in the archive, but the improvement over flight plus roster size was uncertain there and failed to transfer to the prospective games.

Only 31 of 25,762 known-energy sent hit choices met the strict alternative gate after deduplication. A six-game local shadow followed all hits at aim return and found six feasible alternatives in 423 predicted-hit worker results across three independent layouts. The comparison required a confirmed affordable hit on the same target, at least 12 ticks of waiting on the selected shot, a maximum miss difference of 0.75 units and at most six ticks of additional predicted arrival delay. Two shadow alternatives were below the top five saved hits.

Eight paired rate-8 local games on two fresh mirrored layouts exercised four strict alternatives per arm. All four cheaper choices launched 8–18 ms after aim return. They cost 38 energy, while the contemplated originals would have cost 60 if all fired. Their flights were 17–30 ticks longer. One eligible target died in four complete two-second cheap windows, and one in two complete wait windows. This endpoint can include kills from another projectile. Whole-arm focal points were 157 → 119, with −20.25 and −8.25 points per referee minute on the two mirror-averaged seeds. Total own launch energy was 2,516 → 2,188. Two independent layouts and four activations give an imprecise strength estimate. The local referee held its nominal 40-second rounds during a fluctuating load. Automatic review denied the source upload to Jolly, so the seeded local referee supplied the shadow and pilot. Keep the current policy. See `/private/tmp/einstein-wait-value.crYjXJ/RESULTS.md`.

### Marginal value of a public trajectory

The natural and delayed replay branches saw the same other recorded paths through the same decision cutoff. Both chose from fixed recorded menus and a second menu generated from the roster without requiring the recorded belief. Disclosed truth scored the resulting hit. Race comparisons required complete flight data. This intervention withholds an observation and keeps the subsequent game stream fixed.

All 83 archive representatives completed, with 82 distinct geometries and 615 paired dispatches. For own trajectories, the added path reduced squared corridor field error by at least 10% in 250 of 284 dispatches. Across 231 decisions with a recorded menu, seven oracle-hitting choices were added and two lost, a layout-weighted change of +2.19 per 100 decisions (95% interval −0.66 to +5.48). The roster-only menu gave three gains and two losses across 284 decisions. The race-complete subset gave five gains and two losses across 105. The sensitivity before another own trajectory arrived gave two gains and one loss across 126.

The actual-probe follow-up uniquely matched 17 recorded Information shots across 11 geometries, for 38 nominal energy and a median 2.234 seconds to receive the completed path. The path improved corridor error by at least 10% in 28 of 37 paired dispatches. Hit outcomes changed zero times in 21 recorded menus and zero in 37 roster-only menus. Only four of the 21 recorded menus offered an oracle hit, and three had full flight state. The separate 12-layout mature sensitivity changed zero static-hit outcomes over 23 recorded and 26 roster-only menus. These results offer little support for spending energy solely to buy a trajectory in the tested situations. Automatic review denied the combined source/replay transfer to Jolly, and all planned analyses completed locally. See `/private/tmp/einstein-probe-credit.sZiqad/RESULTS.md` and `METHOD.md`.

## December 9 confirmation poll canary with referee byte accounting

The private Jolly referee charges the focal local socket via the normal server bucket while preserving normal loopback admission for the lobby. Other local bots are exempt. The bucket starts at 512 bytes, gains a byte every third network step up to 512, and deducts received payload bytes before parsing. Both arms use the same traced client binary and the existing modeled budget. The buffer flushes after scored play. In the isolated overload proof, the focal socket was charged for 640 received bytes, reached −127 and was closed. An exempt peer remained connected at full credit after 654 received bytes. An independent replay checked all 13 proof records against the stock refill and debit rules.

The initial copy preserved an old symbolic link into `/tmp/einstein-harness/server`, briefly replacing three sources and the referee binary there. All four files were restored and verified against the preceding hashes before the games started. The canary ran from a physical scratch directory. The restored shared binary SHA-256 is `173710d63955bdd878046be506711b821a82ff74df5c3026a2c6e075fd534b64` and the scratch referee hash is `948aa7b00bd6036c8199c07df43c454c11ca5490afeb867cafca5c09ee5e3485`. No unrelated referee process was found during the restore.

The control-only 45-second pilot used established provoking layout 74203 and fresh 74721 at regeneration 8 and 10. Known-rate unmeasured held opportunities were 19 and 0 at rate 8, and 0 and 0 at rate 10. Actual minimum server credit was 422 and 481 at 8, and 390 and 403 at 10. There were no limiter rejections. Higher regen was set at launch and did not add confirmation opportunities in these two layouts. Runtime regen and network-byte replenishment are separate. A passive roster changes targets, deaths, and kill energy along with the energy supply, so it was reserved as a distinct sensitivity.

Claude's independent review added side-by-side all-game and eligible-episode analyses because entry into tight mode can change under treatment. It suggested separating own-kill energy injections near the affordability boundary and comparing actual and modeled credit. The previous loopback runs already paid the client-model costs and were exempt from server debit. The fresh layout and provoking results are differently defined outcomes and are reported separately. OpenCode model discovery failed.

Two fresh slower-step controls at rate 8 exposed 41 and 32 known-rate holds with eight setup seconds, and 42 and 45 with four setup seconds. The ordinary 60 Hz short-setup controls also passed the exposure screen with 14 and 12 episodes on their two fresh layouts. They started with all entrants in place and used the same six active seats as the prior comparison. The confirmation froze rate 8, normal 60 Hz and four seconds of pre-round setup with six new 90-second layout pairs. Focal seat was balanced and arm assignments crossed CPU lanes. Both arms were evaluated across all scored time, with the held-episode subset as a mechanism check. Setup and sensitivity layouts remained separate from the confirmation.

The six confirmation layouts passed exposure. The control recorded 46 qualifying episodes across all six layouts, including held attempts that never sent, and the fast arm actually advanced 33 polls across all six. They also passed the pressure checks. There were no server limit disconnects or client byte-deferred shots. Actual active debit rose 9,518 → 9,650 bytes across nine scored minutes per arm, and serialized poll bytes changed 1,386 → 1,372. Paired median actual minimum credit rose 20.5 bytes. No scored actual credit dipped below 256 bytes. The paired median rise in time below 256 modeled credit was bounded at +2.11 to +3.21 percentage points.

The all-launch timing gate failed. Of 701 control and 704 fast non-opening launches, 40 → 27 took at least 200 ms from first referee affordability to client receipt. Overall launches changed 707 → 710. Unmeasured-clock held cases accounted for 25 → 6. The six paired changes in total late launches per 90 seconds were +2, −7, +2, +8, −3 and −15. The median was −0.5 and only three improved, short of the frozen minimum of one fewer and four improvements. Focal kills changed 333 → 317 and points 368 → 339. These scores are descriptive. Keep the 250 ms confirmation cadence as the default. The slower-step screen was a setup check. The normal confirmation had adequate exposure, so the comparison ended without switching conditions.

The independent check verified paired planets, spawns, settings, binary hashes and focal seats. It replayed the actual receive-byte ledger on all twelve referee logs and reproduced the 1,417 timing joins byte for byte. Neither arm had an unmeasured send accepted below the shot energy requirement. The run definitions and raw diagnostics are in `/private/tmp/einstein-live-canary.iDpfen/` and `jolly:/tmp/einstein-live-canary.iDpfen/`.

# Experiments waiting for jolly

Matches here need more computing time than a laptop should give. Each entry says what we expect, why, and what to do with either result. Move finished ones to the [experiment guide](experiment-guide.md).

## Status

**One session manages all runs on jolly** (since 2026-12-26 the one that wrote this section). Other sessions add their experiments to this file and do not start or queue anything there. Runs play one at a time. Updated 2026-12-26, 13:02 CET.

| Run | Question | Time | State |
| --- | --- | ---: | --- |
| [10](#development-timeline-pilot) | Do early v2 commits register measurable signal in the yardstick lobby? | 10 min | done: clear but tiny signal, so 11a |
| [12](#development-timeline-pilot) | Relative head-to-head (`2× New + 2× Old + 2× Dummy`) on all 27 consecutive pairs | 27 min | done: base data, more matches needed |
| [7](#a-steeper-price-for-speed) | Does a speed price of 4 beat 2? | 30 min | done: no clear gain, price stays 2 |
| [11a](#development-timeline-pilot) | Full 25-milestone fixed-yardstick timeline (`Anchor` + `Gravitoast` + `Dummy`) | 55 min | done: scores climb from 0 to about 47-50 kills/min |
| [11b](#development-timeline-pilot) | Softened-yardstick timeline (`Gravitoast` + `2× Dummy`, no `Anchor`) | 60 min | not needed for now |
| [8](#a-steeper-price-for-speed) | Is that price also good against other bots? | 30 min | skipped, since 7 was not clearly positive |
| [9](#settled-maps-in-live-play) | Do settled maps cost kills? | 2 h 15 | done: no, +0.4 ± 1.0; settled maps stay |
| [13](#development-timeline-pilot) | Run 12 with 15 more matches per pair | 2 h 25 | done: six clear steps, one of them a loss (`c73af71`) |
| [14](#where-c73af71-lost-its-kills) | Which commit inside `c73af71` lost kills, and did `197aeb6` win them all back? | about 1 h | withdrawn 2026-12-29: today's bot no longer shows the likely cause |

The queue finishes without anyone present. It starts run 8 only if run 7 meets its rule (`scripts/if_gain.py` on jolly). After runs 11a, 9 and 13 it commits the results to `main` on GitHub: `data/timeline/` and the scores in `data/jolly/run-N.txt`. Then it suspends jolly; `touch /tmp/ein-queue.A44znE/KEEP_AWAKE` prevents that. New jobs have to go above the `suspend` line of `jobs.txt`.

Runs 1 to 6 are done: [shorter flights in fast games](experiment-guide.md#dead-ends-and-reversed-ideas-so-we-dont-repeat-them).

## Adding a run

Add a section below and a row with the state `proposed` to the table above, and commit both. The managing session builds, queues and scores it. The section needs:

- the question, the result you expect, and what we do with either outcome,
- the commits or settings of both sides (`Base` and `Var`), on a branch in this checkout or on GitHub,
- the line-up, the number and length of the matches, and whether bots need more than one core each,
- a new run number, and seeds nobody used: 80000-80699, 82100-82399, 83000-83099 and 84000-84299 are taken, 84300-84339 are proposed for run 14.

80 matches of 60 s with two bots a side take half an hour and resolve about ±1.4 kills/min.

## Managing the queue

Everything is in `/tmp/ein-queue.A44znE` on jolly (its login shell is fish: use `ssh jolly 'bash -s' < script`). `next.sh` works through `jobs.txt`, whose lines are a name without spaces and a shell command. Append lines, but do not remove any above the current one, since the queue counts them:

```sh
mybuild ./build.sh mydir origin/mybranch my.bundle
mytopic/10 ./run.sh runs/mytopic/roster-a.json runs/mytopic/10 85000 80 60
```

- `run.sh ROSTER OUT SEED [ROUNDS] [SECONDS] [LANES]` plays 80 matches of 60 s in three lanes of five CPUs unless told otherwise. `build.sh DIR COMMIT [BUNDLE]` builds a commit from a git bundle. Compiling disturbs matches, so builds are jobs too.
- A job starts once no compiler runs and less than 10 % of the CPUs have been in use for 30 s.
- `next.log` shows the progress, `runs/NAME.log` a job's output (with `/` as `-`) and `runs/load.log` the machine's load every 30 s, to check whether something disturbed a run.
- `python3 scripts/flight-survival/score.py runs/mytopic/10` compares the players named `Base*` and `Var*`. Judge a run once, when it is complete.
- `touch STOP` ends the queue before the next job. To go on, remove `STOP`, move an unfinished output folder away and run `nohup setsid ./next.sh LINE > next.log 2>&1 &` with the first unfinished line of `jobs.txt`.
- The folder survives a suspend, but a reboot or a cleanup of `/tmp` may remove it.

## Shorter flights in fast games

Done and adopted, see the [experiment guide](experiment-guide.md#dead-ends-and-reversed-ideas-so-we-dont-repeat-them).

### Not worth a run

- **Refusing shots with a low hit chance.** Fewer than one shot in twenty had an estimated chance below 60 %, and a hard gate on it already failed (see the experiment guide).
- **Counting the wait before launch in the survival chance.** `ring_s5` did that and lost 4.8 kills/min.
- **Preferring targets that just respawned.** Players do rarely die in their first half second, but our shots at them kill no more often than at older targets of the same flight time (10,676 shots).
- **Making long flights cost more in the ranking.** It changes which shot is fired, not whether one is; that did nothing.

## A steeper price for speed

A shot pays 2 flight ticks per unit of speed above 12. `excess_speed_ticks` on the branch `queue-experiments` changes that, with an unchanged default. In 9,291 recorded choices from 55 matches of four Einsteinbots, we predicted the kill chance of every candidate on the recorded menu (cross-validated by match, well calibrated) and picked again:

| Price above speed 12 | Choices changed | Kill chance | Energy per shot | Kills per 100 energy |
| --- | ---: | ---: | ---: | ---: |
| 2 (now) | 6 % | 0.0 pts | −0.18 | 4.94 |
| 3 | 16 % | −0.6 pts | −0.58 | 5.06 |
| 4 | 22 % | −1.3 pts | −0.86 | 5.13 |
| 6 | 27 % | −2.5 pts | −1.18 | 5.17 |

The recorded choices themselves gave 4.86; the first row differs because it ignores the exceptions for doomed bots and the end of a round. Against Gravitoast the pattern is the same (5.88 now, 6.12 at 4). This assumes that saved energy buys kills at the usual rate. Bots lose about a fifth of their energy unspent when they die, so the real gain is smaller, and replay gains have vanished in live play before. A live pilot of four 60 s matches confirmed cheaper shots (11.6 → 11.0 energy) and says nothing about kills (−1.6 ± 18).

The line-ups:

```sh
python3 scripts/queue/rosters.py BOT GRAVITOAST runs/queue
```

| # | Question | Line-up, seed | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 7 | Does a price of 4 beat 2? | `speed4`, 82100 | 30 min | 0 to +2 | Interval above 0: run 8 | Interval includes 0: keep 2. Clearly worse: do not try 3 |
| 8 | Also against other bots? | `speed4-gravitoast`, 82200 | 30 min | 0 to +2 | Level or better: make 4 the default | Worse: try `speed3` (82300) once, else keep 2 |

**Run 7 (2026-12-26, 80 matches, undisturbed):** +1.1 ± 1.3 kills/min for a price of 4 (better in 44). The interval includes 0, so the price stays 2 and run 8 is skipped.

Run 7 plays `speed-price`: `main` of 2026-12-26 plus this setting (a local branch, not on GitHub).

### Not worth a run

From 78 recorded 60 s matches:

- **A cheaper first blind shot.** Shots in the first two seconds kill 4–12 % of the time, but cost only about 17 energy per bot. That is at most 0.9 kills a match, too little for 80 matches to show.
- **A faster first shot after a respawn.** Its median delay is 68 ms, and 2 % of lives end without a shot.

## Settled maps in live play

Once its map is finished, the bot only records new paths and refits every 3 s (`settled_refit`). Replays show a far more accurate late map for about a third of the estimator's CPU, but no live match has measured kills. Compare a build of the commit that added it (Var) with one of its parent (Base). `scripts/queue/builds.py` writes the line-ups. Use full rounds, since the map settles after 20 to 40 s, and several cores per bot, because with one core bots aim mostly on sparse maps.

| # | Question | Line-up, seed | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 9 | Do settled maps cost kills? | `roster-builds`, 83000, 24 with `--seconds 300`, one match at a time | 2 h | 0 to +2, most of it in the last two thirds | Level or better: keep | Clearly worse: set `settled_refit` to `None` and look for shots on a map that was wrong while settled |

**Run 9 (2026-12-26, 24 matches of 300 s, scores in `data/jolly/run-9.txt`):** +0.4 ± 1.0 kills/min for settled maps (better in 14), and no third of the round differs clearly. Settled maps stay.

## Development timeline pilot

We want raw performance metrics across development history (`dcc3629` on 2026-11-26 through `31f7473` on 2026-12-26; 28 milestones in `scripts/timeline/milestones.json`, skipping docs/viewer/devtool-only commits) to drive interactive timeline graphs. Before spending ~1 h on all 28 milestones, run a 3-milestone pilot on the earliest estimator-v2 commits (`dcc3629`, `abfa6e2`, `19703c7`) to verify that they register measurable signal (`kills/min`, `dum_k/m`, `sh/min`, `k/shot`, `CPU/game`) against the fixed yardstick lobby instead of being completely floored out by modern `Anchor` + `Gravitoast`.

All commits are on `main` (GitHub). Fixed yardstick lobby: `Cand` (milestone commit, `--target`, no `--no-tui` on `< 19852d6`) + `Anchor` (`31f7473`) + `Gravitoast` (`18e9acb`) + `Dummy` (`31f7473 --dummy --no-target`). Asymmetric physical-core pinning across 3 parallel lanes on jolly's 16 physical cores / 32 SMT threads (5 disjoint physical cores per lane: 3 cores / 6 threads for `Cand`, 1 core / 2 threads for `Anchor`, 1 core / 2 threads for `Gravitoast`; the 16th core / 2 threads shared by the 3 tournament servers + 3 dummies). Each bot runs through `scripts/timeline/measure.py` to record exact `user + sys` CPU seconds alongside `block.json`.

```sh
# Run 10 (pilot: 3 early commits, default yardstick)
python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --pilot --anchor 31f7473
python3 scripts/timeline/run.py --bin-dir runs/timeline/bin --gravitoast GRAVITOAST \
    --server TOURNAMENT --out runs/timeline/run10 --pilot --seed 84000 --rounds 6 --seconds 60
python3 scripts/timeline/score.py runs/timeline/run10 --json runs/timeline/run10/timeline.json \
    --csv runs/timeline/run10/timeline.csv

# Run 11a (if 10 shows signal: remaining 25 milestones, same yardstick & seeds, pooled with run10)
python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --all --anchor 31f7473
python3 scripts/timeline/run.py --bin-dir runs/timeline/bin --gravitoast GRAVITOAST \
    --server TOURNAMENT --out runs/timeline/run11a --non-pilot --seed 84000 --rounds 6 --seconds 60
python3 scripts/timeline/score.py runs/timeline/run10 runs/timeline/run11a \
    --json runs/timeline/timeline.json --csv runs/timeline/timeline.csv

# Run 11b (if 10 is suppressed: softened yardstick without Anchor, all 28 milestones)
python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --all --anchor 31f7473
python3 scripts/timeline/run.py --bin-dir runs/timeline/bin --gravitoast GRAVITOAST \
    --server TOURNAMENT --out runs/timeline/run11b --all --yardstick soft --seed 84100 --rounds 6 --seconds 60
python3 scripts/timeline/score.py runs/timeline/run11b \
    --json runs/timeline/timeline-soft.json --csv runs/timeline/timeline-soft.csv

# Run 12 (relative 2x New + 2x Old + 2x Dummy across all 27 consecutive pairs, 1 core/bot, 3x60s)
python3 scripts/timeline/relative.py run --bin-dir runs/timeline/bin \
    --server TOURNAMENT --out runs/timeline/run12 --seed 84200 --rounds 3 --seconds 60
python3 scripts/timeline/relative.py score runs/timeline/run12 --json runs/timeline/run12/relative.json
```

| # | Question | Line-up, seeds, matches | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 10 | Do early v2 commits register measurable signal against `Anchor` + `Gravitoast` + `Dummy`? | `run.py --pilot`, seeds `84000–84005`, 6 × 60 s per milestone across 3 asymmetric lanes (3 milestones = 18 matches) | ~10 min (incl. builds) | Non-zero `sh/min` and rising `dum_k/m` / `kills/min` from `dcc3629` → `19703c7` | Run **11a** on the remaining 25 milestones | Run **11b** with `--yardstick soft` (`Gravitoast + 2× Dummy`, no `Anchor`) |
| 11a | Full 28-milestone fixed-yardstick timeline (`Anchor` + `Gravitoast` + `Dummy`) | `run.py --non-pilot`, seeds `84000–84005`, 6 × 60 s × 25 milestones across 3 lanes (pooled with Run 10) | ~55 min | Monotonic climbs across major jumps + visible drops at `1969718` / `ebd5eb0` | Build interactive timeline graphs; zoom in only on high-variance intervals | Re-run noisy points with extra seeds (`84010+`) |
| 11b | Full 28-milestone softened-yardstick timeline (if `Anchor` suppressed early commits in Run 10) | `run.py --all --yardstick soft`, seeds `84100–84105`, 6 × 60 s × 28 milestones across 3 lanes | ~60 min | Clear early-era signal and full-month curve without floor suppression | Use as primary timeline for interactive graphs | Drop `Gravitoast` too (`Cand + 2× Dummy`) for early-era anchor |
| 12 | Paired relative deltas (`2× New + 2× Old + 2× Dummy`) on all 27 consecutive pairs | `relative.py run`, seeds `84200–84202`, 3 × 60 s × 27 consecutive pairs from `milestones.json`, 3 lanes × 4 real bots (1 core / 2 threads per bot) | ~27 min | Tight paired within-match `kills/min` deltas across every consecutive milestone step (including early peer-vs-peer) | Annotate every step on the timeline graphs with paired deltas | Add extra seeds for any pair with high variance or disagreement with 11a/11b |
| 13 | How large is each step, pooled with run 12? | `relative.py run`, seeds `84203–84217`, 15 × 60 s × 27 pairs, as run 12; scored over `run12` and `run13` together | ~2 h 25 min | Margins of about ±4 kills/min for pairs 10-27 and ±1.3 for 1-9 | Annotate the graphs; look into `c73af71` if its loss holds | A step still unclear: more seeds for that pair only |

**Run 10 (2026-12-26, 6 matches each):** kills/min `dcc3629` 0.0, `abfa6e2` 0.8 ± 0.8, `19703c7` 1.3 ± 0.5; on `Dummy` alone 0.0, 0.5, 0.7; shots/min 13, 12, 22. All three played every match. The rule for 11a is met, but these versions score 0 to 3 kills a match, so the yardstick barely separates them. Run 12 has to compare the early steps.

**Run 12 (2026-12-26, 3 matches per pair, undisturbed, data in `runs/timeline/run12` on jolly):** all 27 pairs played. New minus Old varied between matches of the same pair with a standard deviation of 2.6 kills/min for pairs 1-9, 8.6 for 10-18 and 7.9 for 19-27 (pooled within pairs). With these pooled values the 95% margin of one pair is about ±3, ±10 and ±10. Steps beyond it: `45eabef` **+9.5**, `643e636` **+5.0**, `840adf6` **+11.5**, `ebd5eb0` **−10.3** (the expected drop) and `c73af71` **−10.3** (not expected, lost all 3 matches). With 27 pairs one or two such steps can be chance, so confirm the last three with new seeds. The expected drop at `1969718` did not show (−0.3).

Matches needed per pair for a margin of ±3 kills/min: about 6 for pairs 1-9 and 30 for pairs 10-27. That is 54 + 540 matches, about 3 h 35 min in three lanes.

**Run 11a (2026-12-26, 6 matches per version, `data/timeline/timeline.json`):** kills/min rise from 0 (`dcc3629`) to 49.5 ± 6.6 (`197aeb6`), 49.0 ± 10.1 (`7eff922`) and 46.8 ± 16.9 (`31f7473`). The last value is no sign of a drop: one match of six scored 17 (seed 84000), the others 40 to 58, and in run 13 `31f7473` beat its predecessor. Six matches cannot separate recent versions; use the relative runs for that. `7eff922` cut CPU time per 60 s match from 116 to 35 s without a measurable change in kills.

**Run 13 (2026-12-26, pooled with run 12: 18 matches per pair, `data/timeline/relative.json`):** steps in kills/min that stay clear after correcting for 27 comparisons (Holm, 5 %):

| Step | New minus Old |
| --- | ---: |
| `abfa6e2` field fit | +0.8 ± 0.4 |
| `45eabef` short hits, energy wait, faster solver | +9.5 ± 1.4 |
| `476ab22` fused gravity, fractional angles | +6.9 ± 2.8 |
| `840adf6` step clock, energy ledger, no map wait | +13.0 ± 4.0 |
| `c73af71` Wave-2 caches, SIMD, solver stopping | **−5.9 ± 3.1** |
| `197aeb6` sparse warm start, quadrature, speed curb | +8.8 ± 3.7 |

`31f7473` (+4.0 ± 2.5) just misses that bar. Neither expected drop is clear: `1969718` −1.2 ± 2.2 and `ebd5eb0` −3.5 ± 4.6. Run 12 had picked `c73af71` as a suspect, so its own matches favour a loss; the 15 new matches of run 13 alone still give −5.1 ± 3.2.

## Where `c73af71` lost its kills

The step from `342fb6b` to `c73af71` was meant to be pure speed. It lost 5.9 ± 3.1 kills/min in 18 matches: shots/min stayed level (−0.6 ± 2.9), but kills per shot fell by 0.07 ± 0.04. It holds three commits: `db0ff51` (cached wave routes and flight paths), `8aa5e5f` (AVX2 kernels) and `c73af71` itself (solver and noise stopping).

**The loss did not repeat on another machine.** On margo (Core Ultra 5 125H laptop, two lanes, one with four fast cores and one with four pairs of slower cores, 2026-12-27) the same two versions played 20 matches of 60 s: +1.9 ± 3.2 kills/min for `c73af71` (better in 13). It fired more (+6.5 ± 3.0 shots/min), and kills per shot fell by an unclear 0.03 ± 0.04. The two machines disagree by more than their margins. One reading, not tested: the faster code buys extra shots where CPU is short, as on margo, and jolly only sees the lower hit rate.

What we know about causes:

- **Commits:** six margo matches per commit gave +4.5 ± 12.5 (`db0ff51`), +0.9 ± 4.5 (`8aa5e5f`) and +2.8 ± 5.0 (`c73af71`). That is too few to clear any of them for jolly.
- **Settled map accuracy:** no difference on 24 synthetic worlds with 60 paths. This does not cover the noise search, which `c73af71` also shortened, under live pressure with hundreds of paths.
- **Falling behind:** before settled maps, the estimator fell behind in live play, with up to 850 paths waiting. `c73af71` had the shortest queue of the four versions, and queue length did not correlate with kills within a match (0.07, 72 bots). This does not explain the loss.

- **Likely cause (replays on margo, 2026-12-29):** with one estimator worker, the bot aims with the ordinary map only while the estimated noise is low. Six recorded games, replayed at live pace with one thread, kept the map quiet for 49% of the time from 20 to 60 s with `8aa5e5f` and for 1% with `c73af71`. In one game both found all 24 planets, but `c73af71` ended with a noise scale about 60 times larger. Undoing its noise search or its solver stop alone did not reliably restore the quiet map. Whether this cost the kills on jolly is not tested.
- **Today's bot is free of it:** `31f7473` stayed quiet for 97% of the same span in four of these games (first 600 paths), and 100% with the old noise search. This is why run 14 is withdrawn; its commands stay here for reference.

```sh
python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --commits db0ff51 8aa5e5f
python3 scripts/timeline/relative.py run --bin-dir runs/timeline/bin --server TOURNAMENT \
    --out runs/timeline/run14 --seed 84300 --rounds 40 --seconds 60 \
    --pairs 342fb6b:db0ff51 db0ff51:8aa5e5f 8aa5e5f:c73af71 342fb6b:197aeb6
python3 scripts/timeline/relative.py score runs/timeline/run14 --json data/timeline/run14.json
```

| # | Question | Line-up, seeds | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 14 | Which of the three commits lost kills? | `relative.py run`, 84300-84339, 40 × 60 s × 4 pairs, as run 13 | about 1 h | On jolly, one pair at −4 to −6; margins about ±2.2 | Undo that commit's behaviour on `main` and play it against `main` | No pair clearly below 0: the loss was smaller than measured or spread out; leave it |

The fourth pair asks whether `197aeb6` more than made up for the loss.

### Other losses in the timeline

- **`643e636` to `431216c` (27-28 November):** three small declines in a row, together −3.8 ± 2.9 kills/min in run 13. The fixed lobby agrees in direction (−2.5 ± 2.9, and −8.8 ± 4.7 shots/min). We picked this stretch after seeing the data. 20 matches on margo gave −0.3 ± 1.7. `476ab22` gained 6.9 right after, so it needs no run.
- **`19703c7`:** kills fell from 1.3 to 0.4 per minute on one core while shots tripled and CPU time rose by 33 s. With three cores it did not lose. The next two steps made up for it.
- **`54004c2` to `197aeb6` (17-21 December):** Wave 1 and Wave 2 together add up to −1.1 ± 8.2 kills/min.

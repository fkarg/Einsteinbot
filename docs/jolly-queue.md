# Experiments waiting for jolly

Matches here need more computing time than a laptop should give. Each entry says what we expect, why, and what to do with either result. Move finished ones to the [experiment guide](experiment-guide.md).

## Status

**One session manages all runs on jolly** (since 2026-12-26 the one that wrote this section). Other sessions add their experiments to this file and do not start or queue anything there. Runs play one at a time. Updated 2026-12-26, 11:53 CET.

| Run | Question | Time | State |
| --- | --- | ---: | --- |
| [6](#shorter-flights-in-fast-games) | Do shorter flights still pay in full rounds? | 45 min | running since 11:11 |
| [10](#development-timeline-pilot) | Do early v2 commits register measurable signal in the yardstick lobby? | 10 min | queued after 6 |
| [7](#a-steeper-price-for-speed) | Does a speed price of 4 beat 2? | 30 min | queued after 10 |
| [11a](#development-timeline-pilot) | Full 25-milestone fixed-yardstick timeline (`Anchor` + `Gravitoast` + `Dummy`) | 55 min | after 7, if 10 shows clear signal |
| [11b](#development-timeline-pilot) | Softened-yardstick timeline (`Gravitoast` + `2× Dummy`, no `Anchor`) | 60 min | after 7 instead of 11a, if 10 is suppressed |
| [8](#a-steeper-price-for-speed) | Is that price also good against other bots? | 30 min | after 11, only if 7 is clearly positive |
| [12](#development-timeline-pilot) | Relative head-to-head (`2× New + 2× Old + 2× Dummy`) on key era jumps | 15 min | queued after 11 |
| [9](#settled-maps-in-live-play) | Do settled maps cost kills? | 2 h 15 | queued after 12 |

Runs 1 to 5 are done: [shorter flights in fast games](experiment-guide.md#dead-ends-and-reversed-ideas-so-we-dont-repeat-them).

## Adding a run

Add a section below and a row with the state `proposed` to the table above, and commit both. The managing session builds, queues and scores it. The section needs:

- the question, the result you expect, and what we do with either outcome,
- the commits or settings of both sides (`Base` and `Var`), on a branch in this checkout or on GitHub,
- the line-up, the number and length of the matches, and whether bots need more than one core each,
- a new run number, and seeds nobody used: 80000-80699, 82100-82399, 83000-83099 and 84000-84299 are taken.

80 matches of 60 s with two bots a side take half an hour and resolve about ±1.4 kills/min.

## Managing the queue

Everything is in `/tmp/ein-queue.A44znE` on jolly (its login shell is fish: use `ssh jolly 'bash -s' < script`). `next.sh` works through `jobs.txt`, whose lines are a name without spaces and a shell command. Append lines, but do not remove any above the current one, since the queue counts them:

```sh
mybuild ./build.sh mydir origin/mybranch my.bundle
mytopic/10 ./run.sh runs/mytopic/roster-a.json runs/mytopic/10 85000 80 60
```

- `run.sh ROSTER OUT SEED [ROUNDS] [SECONDS] [LANES]` plays 80 matches of 60 s in three lanes of five CPUs unless told otherwise. `build.sh DIR COMMIT [BUNDLE]` builds a commit from a git bundle. Compiling disturbs matches, so builds are jobs too.
- A job starts once no compiler runs and the load has been at most 4 for two minutes.
- `next.log` shows the progress, `runs/NAME.log` a job's output (with `/` as `-`) and `runs/load.log` the machine's load every 30 s, to check whether something disturbed a run.
- `python3 scripts/flight-survival/score.py runs/mytopic/10` compares the players named `Base*` and `Var*`. Judge a run once, when it is complete.
- `touch STOP` ends the queue before the next job. To go on, remove `STOP`, move an unfinished output folder away and run `nohup setsid ./next.sh LINE > next.log 2>&1 &` with the first unfinished line of `jobs.txt`.
- The folder survives a suspend, but a reboot or a cleanup of `/tmp` may remove it.

## Shorter flights in fast games

The bot refuses a flight when the chance that it outlasts neither its target nor its shooter is below 18.5 %, from the game's recent death rate. In a lobby of four Einsteinbots that is about 90 ticks at 50 deaths a minute, and no limit below about 25. In 60 s matches this gained 3.8 ± 1.2 kills/min.

| # | Question | Line-up, seeds, matches | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 6 | Does it hold in full rounds? | `1-scaled`, 80600, 24 with `--seconds 300` | 45 min | +5 to +7, since the warm-up matters less | Quote this number in the README | Less than run 1: look at the thirds for the reason |

A first try was thrown away after three minutes, because a nix build was using every core. Runs 1 to 6 play a build of the branch `flight-survival`, which still has the per-player rate that run 5 made us delete.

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

# Run 12 (after 11: relative 2x New + 2x Old + 2x Dummy across 7 key era transitions, 1 core/bot)
python3 scripts/timeline/relative.py run --bin-dir runs/timeline/bin \
    --server TOURNAMENT --out runs/timeline/run12 --seed 84200 --rounds 6 --seconds 60
python3 scripts/timeline/relative.py score runs/timeline/run12 --json runs/timeline/run12/relative.json
```

| # | Question | Line-up, seeds, matches | Time | Expected | If yes | If no |
| --- | --- | --- | ---: | --- | --- | --- |
| 10 | Do early v2 commits register measurable signal against `Anchor` + `Gravitoast` + `Dummy`? | `run.py --pilot`, seeds `84000–84005`, 6 × 60 s per milestone across 3 asymmetric lanes (3 milestones = 18 matches) | ~10 min (incl. builds) | Non-zero `sh/min` and rising `dum_k/m` / `kills/min` from `dcc3629` → `19703c7` | Run **11a** on the remaining 25 milestones | Run **11b** with `--yardstick soft` (`Gravitoast + 2× Dummy`, no `Anchor`) |
| 11a | Full 28-milestone fixed-yardstick timeline (`Anchor` + `Gravitoast` + `Dummy`) | `run.py --non-pilot`, seeds `84000–84005`, 6 × 60 s × 25 milestones across 3 lanes (pooled with Run 10) | ~55 min | Monotonic climbs across major jumps + visible drops at `1969718` / `ebd5eb0` | Build interactive timeline graphs; zoom in only on high-variance intervals | Re-run noisy points with extra seeds (`84010+`) |
| 11b | Full 28-milestone softened-yardstick timeline (if `Anchor` suppressed early commits in Run 10) | `run.py --all --yardstick soft`, seeds `84100–84105`, 6 × 60 s × 28 milestones across 3 lanes | ~60 min | Clear early-era signal and full-month curve without floor suppression | Use as primary timeline for interactive graphs | Drop `Gravitoast` too (`Cand + 2× Dummy`) for early-era anchor |
| 12 | Paired relative deltas (`2× New + 2× Old + 2× Dummy`) on 7 major era transitions | `relative.py run`, seeds `84200–84205`, 6 × 60 s × 7 pairs (`dcc3629:19703c7`, `47671b6:6fed147`, `840adf6:da5e74c`, `7feab00:93769ae`, `54004c2:342fb6b`, `342fb6b:197aeb6`, `197aeb6:31f7473`), 3 lanes × 4 real bots (1 core / 2 threads per bot) | ~15 min | Tight paired within-match `kills/min` deltas confirming each era jump (including early peer-vs-peer) | Annotate the timeline graphs with paired era deltas | Add extra pairs for any interval where 11a/11b and 12 disagree |

# A native opening estimator under live load

> Opening trials. The policy tested here preceded the [worker-dependent choice](whole.md#decision-rule) used today.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**The native sparse estimator improved the opening on fresh layouts.**
On Jolly with two logical CPUs, using it until path 96 gained a median
4.5 kills in the first 15 seconds of 12 confirmation pairs. The median
full-game gain was 10.5 kills/min, with losses as large as 19.5. The
[compute study](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-scaling.md) repeats eight layouts with different
CPU budgets. The [Caeli replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-pressure.md) controls observation
timing, and the [handoff replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-readiness.md) tests whether the
ordinary map was ready at the decision itself.

**Follow-up.** The [live switchover trials](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/switchover.md) compare
the new default at `93769ae` with switching according to ordinary
estimator pressure. They also cover mixing fields and commands,
residual correction, and the other research directions. The original
experiments below predate default activation.

## Run it

Build with `cargo build --release --bin devtool`. For one targeting
client, use ordinary connection options after the mode.

```sh
target/release/devtool play-sparse 96 --host 127.0.0.1 --port 3490 --no-tui
```

- **60** replicates the [Python intervention](evidence-review.md) with
  native Rust. Fit from scratch on 5, 8, 12, 16, 24, 32 and 44 distinct
  completed trajectories. Replace the aiming map when the fit finishes.
  Return to ordinary estimation on arrival 60.
- **96** also fits path 60 and returns on arrival 96.
- **96-screen** additionally enables the fast trajectory screen for
  decisions using a sparse fit. Exact simulation still verifies hits.

The ordinary estimator continues to learn and supplies the fallback.
The worker uses the newest pending prefix, so it can skip checkpoints
if it falls behind. Old results cannot cross map boundaries. All fitted
masses count as solid disks and carry no residual correction or fog.
Flight caches from other beliefs are ineligible. The sparse worker can
still finish obsolete work. Its timing excludes the next socket loop
and targeting. Only the single targeting client is supported by this
experiment. The default binary has no new switch.

## Live results

We chose the paired difference in first-15-second kills as the primary
test of the earlier opening signal, with full-round kills/min as the
game-strength check. Each game lasted 40 seconds. Every layout had
the same initial roster, seat, 24 planets and four spawns across arms.
Einstein faced native Gravitoast `7aecdfe`, Bohr `9cb828c` and Curie
`e3379be`. Each player had two logical CPUs, including all of Einstein's
estimation and targeting workers. Referee kills exclude suicides.
All comparisons use one difference per seed. The intervals are layout
bootstrap percentiles 2.5 and 97.5 from 10,000 resampled medians using
Python `random.Random(42).choices`, restarted for each row.

**Observed in [16 fresh pairs](../data/ceilings/native60.csv), seeds 521101–16.**
Both clients were release builds of the same source. Only the devtool
arm ran the new estimator. Two pairs ran concurrently with shuffled arm
order. We measured the full intervention including contention. We did
not isolate pure CPU overhead with a shadow worker.

| Window | Paired median [95% interval] | Mean ± sample SD | Better / tied / worse | Range |
| --- | ---: | ---: | ---: | ---: |
| 0–5 s, kills | 0 [0, 1] | +.50 ± .73 | 6 / 10 / 0 | 0 to +2 |
| 0–15 s, kills | 0 [−1, 1] | +.62 ± 3.46 | 7 / 3 / 6 | −5 to +9 |
| 15–40 s, kills | −1.5 [−3.5, 2.5] | +.94 ± 8.44 | 7 / 0 / 9 | −11 to +19 |
| Full game, kills/min | 0 [−6, 4.5] | +2.34 ± 14.01 | 8 / 0 / 8 | −15 to +33 |

Across 112 fits the 95th percentile from receipt to completion was
143 ms and the maximum 175 ms. The median of each game's median
ordinary queue size was three pending paths in both arms. Equal medians
do not rule out interference. Each game used the new fit on a median
13 decisions. The median 60th path arrived at 8.72 seconds in the sparse
arm and 11.97 seconds in control. The difference is partly endogenous.
Kills create debris which itself contributes completed paths. The
15-second window mixes both estimators. Of 501 sparse-arm requests
during that window, 222 actually used a sparse fit. There were 219
recorded launches against 222 for control. Arrival times use the
referee's median wall-clock offset from kill steps and are approximate.

### How long should the opening last?

**Observed in [eight four-way comparisons](../data/ceilings/nativefour.csv), seeds
521201–08.** Each row compares with the same control games. Six layouts
placed Einstein in seat two. The two longer variants add a fit at 60
and keep using it until path 96.

| Variant | First 15 s median kills gained | Full median kills/min gained | Mean ± SD, kills/min | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: |
| 60 (sparse) | +3 | 0 | +1.69 ± 8.58 | 4 / 0 / 4 |
| 96 (long) | +3.5 | +9 | +7.50 ± 7.86 | 5 / 2 / 1 |
| 96-screen (screen) | +4 | +3 | +1.88 ± 14.60 | 5 / 0 / 3 |

Directly comparing the two cutoffs, 96 beat 60 on seven layouts with a
median gain of 3.75 kills/min. Screening cut the median of game median
search times on sparse decisions from 89 to 61 ms, yet lost to 96 on
six layouts by a median 8.25 kills/min across all eight. Its worst loss
to control was 27 kills/min. We chose 96 for a fresh test.

**Observed in [12 confirmation pairs](../data/ceilings/confirm96.csv), seeds 521301–12.**
Here the CSV arm called sparse uses cutoff 96. Two pairs ran concurrently.

| Window | Paired median [95% interval] | Mean ± sample SD | Better / tied / worse | Range |
| --- | ---: | ---: | ---: | ---: |
| First 15 s, kills | +4.5 [.5, 5] | +3.67 ± 3.37 | 9 / 2 / 1 | −1 to +10 |
| Last 25 s, kills | +1.5 [−7.5, 6] | −.25 ± 8.08 | 6 / 1 / 5 | −13 to +10 |
| Full game, kills/min | +10.5 [−7.5, 17.25] | +5.12 ± 15.29 | 8 / 1 / 3 | −19.5 to +21 |

The three losses were on 521304, 521308 and 521310. The opening
differences there were −1, 0 and 0 kills. Most of the downside appeared
after 15 seconds. The game state depends on all earlier choices, so
this cannot attribute the losses to switching maps.

Including the eight layouts used for selection gives a descriptive
20-layout median gain of four kills [2, 5] in 15 seconds and nine
kills/min [0, 14.25] overall. Full-game mean gain was 6.08 with SD
12.63 and 13 wins, three ties and four losses. Across 160 fits, time
from receipt to completion was 61 ms at the median, 128 ms at p95
and 194 ms at maximum. Across the 24 layouts with a 60 arm the median
full-game gain was zero with 12 wins and 12 losses. Only the eight
four-way games per arm support a direct comparison of cutoffs.

## What the native port preserved

The [solver](../src/estimator/sparse.rs) follows the [original derivation](evidence-inverse.md).
For the projection, first solve for the part of the residual explained
by existing masses. Discard proposed positive masses with nonpositive
remaining correlation. For the other proposals use a single triangular
solve. With `LLᵀ = JᵀJ + D`, the amount removed from each squared column
norm is `||L⁻¹Jᵀa||²`. A rejected joint update reuses the Gram matrix
and right-hand side. Damping and double precision matter because
[normal equations amplify conditioning problems](https://ceres-solver.readthedocs.io/latest/nnls_solving.html#dense-qr).
This procedure resembles [alternating sparse measure fitting](https://arxiv.org/abs/1507.01562)
with local refinement. It has no guarantee of optimality.

**Observed.** We compared four fixed prefixes on 26 historical Jolly
layouts and eight Caeli layouts. Every native fit had the Python source
count. In 133 of 136 fits every ordered center coordinate and radius
matched within .01 units. The other three had different sampled rows.
Rust uses exact integer spacing where floating-point linspace can fall
just below an integer. The largest difference in median future position
error on a Jolly layout was .039 world units. All **731** geometric hit
or miss outcomes matched, 201 hits on Jolly and 47 on Caeli. The search
used fixed rosters and the same recorded budgets without energy outlook
as in the [original study](evidence-review.md). This is separate from
the later [aiming replay](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-aim.md) which restores or infers waits.

On Jolly, median wall time per fit across the live checkpoints ranged
from 31 to 58 ms in eight concurrent release replays. On Caeli, two
concurrent release replays gave 33 to 53 ms through 44 paths. These
are different layouts and loads. Both use the same Rust algorithm.
At 96 paths Jolly's median was 57 ms. The bot never waits synchronously
for a fit.

### Which work can we skip?

All arms start empty and fit the identical prefix. The full fit uses
300 rows, up to 160 for ranking and up to 24 joint steps per proposal.
Hits are across the 558 Jolly requests at 8–95 paths. Other columns are
medians at 15 paths. Future error uses up to 24 subsequent deliberate
shots with a matching launch after the prefix. Field error is explored
vector RMSE divided by zero-gravity RMSE.

| Arm | Fit ms | Field error | Future position error | Hits |
| --- | ---: | ---: | ---: | ---: |
| Full | 51 | .00355 | .376 | 201 |
| Without projection | 24 | .03294 | 4.08 | 135 |
| 160 rows and 12 steps | 31 | .05614 | 2.01 | 161 |
| Reduced and without projection | 10 | .11388 | 7.93 | 124 |
| Only one joint step | 16 | .23242 | 50.95 | 74 |

The 60-path regression in the previous report concerns a particular
diffuse treatment of uncertain masses. The all-solid native fit reached
median explored error .0076 at 60 and .0022 at 96. Unexplored error
was still .536 at 60 and 5.31 at 15. Those errors include gravitational
singularities around spurious disks. High accuracy along observed routes
does not make the entire map safe to trust.

## Independent investigations

- [Handoff and residual correction](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-handoff.md). At 60–95 paths,
  the sparse fit scored 62 hits against 39 paced and 75 settled. One
  ordinary correction raised 62 to 65. Frequent updates gave 62. Voting
  on recent physical prediction errors produced a median zero gain.
- [Potential regression](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-potential.md). A shared potential slightly
  improved local gravity but produced 196 hits against 209 with ordinary
  correction. The full GP was expensive. Leave it offline.
- [Earlier fits as alternative maps](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-multi.md). Commands that
  agreed with the previous sparse fit hit 113/119 times. On disagreement
  they hit 26/75. A veto lost opportunities. A backup search recovered
  eight geometric hits and a median zero. Disagreement is a promising
  way to prioritize spare targeting work.
- [Aiming](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-aim.md). Early screening preserved all 731 geometric
  outcomes and cut median targeting CPU on the Jolly layouts from 68
  to 22 ms in the offline replay. Fractional rescue gained one median
  geometric hit per layout and zero median distinct timely intercepts.
- [Cheaper shots](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-cheap.md). Of 91 cheaper hits only 17 preceded
  a useful recharge wait. Server replay had one loss and 13 ties.
- [Pathological convergence](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-stall.md). On 518205 a noise-window
  change triggered five full refinements in one arrival. An ordinary
  audit accepted the cached 30-path sparse proposal at path 60. It
  recovered all 24 centers and cut cumulative CPU through 68 paths
  from 95.71 to 25.98 seconds. This is a selected failure and a
  promising separate use for old fits.

## Reproduction

The live and replay study builds started from `694b41b`. The native
implementation is in `16418fd`. The first pair study preceded adding
early screening and clearing the last result on worker disconnection.
The four-arm study included both. No disconnection was observed. Later
test and offline scoring changes do not affect live selection.

Use the [evaluation databases](ceiling-replay.md#limits-and-reproduction)
from capture 2. Run `target/release/devtool sparse "$db" > native.json`.
Keys are prefix lengths. The five planet arrays are `native`, `plain`,
`short`, `quick` and `one` in the order of the table above. The
`metrics` object records field and center scores, wall microseconds
for fitting, and future position errors. To repeat the aiming comparison
use an isolated copy of `694b41b` with
[aim.patch](../scripts/ceilings/aim.patch) and run
`devtool import "$db" base.json native.json` with the
[ordinary baseline](evidence-inverse.md#reproduction).
Match choices to the earlier study by capture and decision sequence.
Compare `choice.actual_victim` against null, counting no choice as a miss.

The live harness ran the normal client as control and shell wrappers
that execute the release devtool with the specified mode and pass through
all client arguments. Use the mixed field in [pairs.py](../scripts/harness/pairs.py),
rate 4, round time 40, one round, board time 7, start pause 8, random
seat, CPU list 0–31, two focal and six opponent CPUs per game.
Use two concurrent pairs in the first batch. In a separate copy for
the second batch accept four arms, use four in the core count and
slot stride, and rotate the ordered list control, sparse, long, screen
left by the layout index modulo four in place of shuffling. Use one
concurrent group. These are simultaneous games on the same host.

```sh
export PYTHONPATH=scripts/harness
python3 scripts/ceilings/native_live.py "$runs" > games.csv
python3 scripts/ceilings/native_window.py "$runs" > windows.jsonl
```

[The game collector](../scripts/ceilings/native_live.py) verifies the
roster, initial conditions, successful games, arm usage and map source.
In the CSV, `cpu` identifies the first focal CPU, `uses` counts decisions
using the sparse fit, and `uses60` counts those using the 60-path result.
`aim_ms` is the game median search duration on sparse decisions only.
`pending` is the median ordinary pending path count on all decisions.
Each entry in `fits` lists path count, computation microseconds and
receive-to-fit microseconds. [The window collector](../scripts/ceilings/native_window.py)
uses approximate game time to count decisions and confirmed launches.
Use referee steps for kills. The small panels, short rounds, single
opponent mix and shared host limit what the results can establish.

For paired statistics, supply one or more triples of CSV, candidate
and comparator. Use disjoint seeds and the same game duration.

```sh
python3 scripts/ceilings/native_pairs.py data/ceilings/confirm96.csv sparse control
python3 scripts/ceilings/native_pairs.py data/ceilings/nativefour.csv long sparse
python3 scripts/ceilings/native_pairs.py data/ceilings/nativefour.csv long control data/ceilings/confirm96.csv sparse control
```

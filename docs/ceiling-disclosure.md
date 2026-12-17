# What if the bot could see the planets?

> This is the original live experiment on build `b2a6f3e`. Read the [opening trial](native-opening.md) to see what the blind bot later recovered.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

December 2026 · Build `b2a6f3e` · No change to the live policy

**Follow-up.** The [fixed-evidence study](evidence-review.md) found that a
different gravity fit can recover much of the opening opportunity. It
also tests the result in live games and revisits shot speed after recharge.

## What the evidence supports

**Prioritize the opening.** The most useful next experiment is to determine
how early Einsteinbot can turn *available* observations into a first
reliable kill. The map experiment gives the bot information it could
never have at the start. Only some of that advantage may be recoverable.

| Question | Finding | Implication |
| --- | --- | --- |
| [Where do kills go?](ceiling-replay.md) | The first 485 of 2,935 recorded decisions accounted for 193 of 402 extra geometric hits from disclosing the map. [Race analysis](ceiling-races.md) found 62 of 81 winning rivals fired later. | Separate map error from being overtaken. Removing all aim delay recovered only five plausible opportunities across 26 games under energy and event constraints. |
| [Are we optimizing the right thing?](ceiling-energy.md) | The median life between deaths contained two paid shots. With immediate outcomes known, perfect planning gained a median zero over greedy at 8° and one at 1°. | The useful decision is often whether a shot can arrive before a target disappears at a cost that preserves the next launch. Long plans are hard to justify in this field. |
| [What does Gravitoast do better?](ceiling-gravitoast.md) | Shorter successful flights on all 26 layouts. It also took roughly half as many shots. | Keep cheap shots. Blindly replacing a command with the shortest flight within the projected energy budget to its victim added a median zero in replay. |
| [Is one map enough?](ceiling-uncertainty.md) | Fog and sensitivity to the residual correction predicted misses. Nearby routes often failed together. Ranking by individual hit probability gained three geometric hits on Jolly and lost two on Caeli. | A single fitted map leaves uncertainty over missing planets unresolved. Require an alternative model to predict when one route succeeds where another fails. |
| [Can our experiments resolve a gain?](ceiling-measurement.md) | A previous eight-layout comparison changed winner on four layouts when repeated. | Use live pilots for large effects and mechanism checks. Keep smaller improvements unresolved when the data allow substantial loss. |

## Live disclosure experiment

**Immediate disclosure beat both controls on all eight layouts.** The
median paired improvement was **15 kills/min**. Against control A alone
it was +18.75 and against B alone +20.25. For the primary comparison
we average A and B on each layout before subtracting. A and B themselves
differed by a median absolute 8.25 kills/min. We counted all non-self
referee kills, including kills by debris.

| Give targeting the map after | First recorded use, median s | Median kills/min | Median paired Δ | Mean Δ ± sample SD | Paired range | Wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Never, averaged controls | — | 33.38 | — | — | — | — |
| 0 paths | 0.23 | 50.25 | +15.00 | +21.66 ± 13.62 | +6 to +41.25 | 8/8 |
| 15 paths | 5.72 | 42.75 | +13.88 | +13.97 ± 10.15 | +2.25 to +29.25 | 8/8 |
| 30 paths | 8.21 | 37.50 | +6.00 | +7.03 ± 12.28 | −6.75 to +30 | 5/8 |
| 60 paths | 13.90 | 42.00 | +10.88 | +10.59 ± 12.67 | −9.75 to +27 | 6/8 |

The strongest signal was **when** the extra kills came. For immediate
disclosure the typical layout gained three kills in the first five
seconds and 10.75 by second 15. Every layout gained at least 7.5 by
then. In the remaining 25 seconds the median gain was just 0.75 kills
(range −3.5 to +14). Delaying disclosure until path 15 sacrificed a
median five kills by second 15 compared with immediate disclosure,
with losses on all eight layouts. Full-round rankings are noisier.
The 60-path result beating 30 does not establish a benefit from delay.
The two arms played different histories and reached the thresholds at
different times. These short rounds favor early gains.

[Per-game observations](../data/ceilings/ceiling-live.csv) give the first logical CPU
of the focal pair, kills before step 300, from 300 through 899 and
from 900 onward, decision counts by map source and milliseconds to the
first recorded oracle decision. Multiply kills by 1.5 for kills/min.
Control B is labeled `repeat`. The two marginal medians differ by
16.875 kills/min for immediate disclosure. That is a different statistic
from the median of the eight paired changes.

As a sensitivity check, keep adjacent seed pairs together because they
shared the machine. Enumerate the 256 ordered ways of resampling four
such pairs with replacement, computing the paired median each time.
The central 95% of medians (sorted ranks 7 and 250) span +13.50 to
+25.88, +4.13 to +22.13, +0.38 to +17.25 and −2.25 to +17.63 in
threshold order. With only four groups, overlapping execution windows
and layouts reused from replay, these describe sensitivity to this
panel. They cannot establish a precise population effect.

### What changed in the game

We played 48 single-round games on Jolly across eight layouts, seeds
517101–08, with 24 hidden planets, rate 4 and 40 seconds per round.
Each bot had two logical CPUs. Two pairs ran concurrently. Reference
players were native Gravitoast `7aecdfe` with 16 B/s, Bohr `9cb828c`
and Curie `e3379be`. Each layout had the same seat, roster, starting
positions and planets across all six runs. We verified these from the
game manifests and referee logs, and checked that recorded decisions
changed source in only one direction.

The [study patch](../scripts/ceilings/live.patch) applies to a separate
source copy at `b2a6f3e`. All six arms used the same optimized binary.
The ordinary estimator kept running. At the threshold, new targeting
and preparation requests used true planet positions, masses and radii
without residual corrections. The count used for search maturity still
came from the estimator. We reset route hints at the switch. Previously
armed shots, results already in progress and projectiles could carry
over. The counter counts distinct valid completed paths from all players,
including debris. It stops at 60. The two controls set `AT=999`.

For reproduction, use the [mixed harness](usage.md#paired-games-on-jolly).
The temporary directory on Jolly was `/tmp/ein-ceiling.P4zIl5Iz/pilot`.
The focal build's SHA-256 begins `85a5e7dc673f0e2d`. For each seed, use
Python `Random(seed)` to shuffle the labels `control, repeat, 0, 15, 30, 60`,
then draw the seat with `randrange(4)`. Play the first two labels on
all eight layouts, then the next two, then the last two. The wrapper
used three blocks of eight harness pair indices. The actual seed and
seat are in each game manifest. The harness progress log prints the
outer loop counter and its preliminary seat instead.

We generated full-precision planet arrays by running a separate copy of
the reseeded headless server with the same seed, eight-second start pause,
seven-second board time and 24 planets. After `initSimulation()`, call
`reinitialize()` once and exit, omitting network startup and printing the
planet fields at 17 significant digits. Pass the JSON array of x, y,
radius and mass objects as `GEOMETRY` only to the focal process in each
arm. Check all 24 entries against the game's rounded referee coordinates.
The normal game server and opponents never received extra disclosure.
The experiment does not separate collision geometry from gravity.

## Follow-up questions from the original review

1. **Measure recoverable opening information.** Freeze the first 15, 30
   and 60 paths and roster updates. Compare the timed publication with a
   converged fit of exactly that prefix, an estimate using three seconds
   of future evidence and the disclosed map. Hold the search and energy
   fixed. This separates unfinished computation from evidence that had
   yet to arrive. On Caeli, three seconds of future estimation recovered
   just 16 of 61 extra early geometric hits. Removing 127 paid trajectories
   from the fit moved the median by zero. A deliberate probe would have
   to outperform both ordinary shooting and free observations.
2. **Measure which replacement shots are recognizable.** With hindsight,
   same-or-cheaper alternatives added five median intercepts per layout
   in the measured-delay schedule. Separate shots with correct geometry
   but a disappearing target from genuine map misses. Use only visible
   launches, positions and energy at decision time to predict target
   survival. Evaluate on new layouts and charge for the next shot.
   Stop if gains vanish when later rival launches are hidden.
3. **Require a live check for either mechanism.** Preselect fresh layouts,
   rotate physical CPUs, and compare equal numbers of repeats. Report
   the median paired change first, then mean, spread, tails and the share
   of layouts improved. A mean decline can be acceptable for a better
   typical layout. A large repeatable loss on a class of maps needs its
   own explanation. Check longer rounds before generalizing the opening
   advantage. No new tournament or default change is implied.

### Why these are separate comparisons

A changed shot changes the next observations, energy, roster and opponents'
decisions. [Historical replay](https://arxiv.org/abs/1003.5956) has strong
assumptions about randomized logging and contexts. [Sequential evaluation](https://arxiv.org/abs/1511.03722)
also needs to account for the policy generating the history. Those guarantees
do not apply here. Following the [TIDE discussion of interactions](https://arxiv.org/abs/2008.08115),
we measured map and compute separately and jointly from the same starting
point. We never sum the gaps. A schedule with hindsight, zero delay and
perfect map knowledge could still miss opportunities absent from the log.
The [small-sample evaluation study](https://arxiv.org/abs/2108.13264)
motivates reporting distributions and sensitivity alongside point estimates.

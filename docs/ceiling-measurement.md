# Q5. Can we tell whether the bot got stronger?

> This study predates the sparse opening. The [tournament protocol](tournament.md) applies its lessons about repeats and independent layouts.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**The paired games can catch large changes. They cannot reliably resolve
a small gain in kills/min at pilot scale.** Even with the same policy,
seed and seat, control scores moved by a median absolute 12.75 kills/min
between two runs. Use frozen decisions to find mechanisms, then test the
most promising change on fresh paired games.

## What repeated games actually reproduced

We checked 64 games on Jolly across 24 distinct layouts. Each was one
40-second round at rate 4 against native Gravitoast `7aecdfe` and
Einsteinbot `9cb828c` and `e3379be`. The two policies in each pair had
matching planet fingerprints, starting positions and focal seats. We
recounted non-self kills from each referee log. One kill moves the rate
by 1.5 kills/min.

Each row below gives the candidate minus control in kills/min. For the
repeated layouts, first average each arm's two scores on that layout,
then take their difference. Give each layout one vote. The paired median
describes the typical layout and the mean describes average scoring.

| Candidate | Layouts | Mean Δ | Median Δ | Sample SD | Wins / ties / losses |
| --- | ---: | ---: | ---: | ---: | ---: |
| Wider search, first panel | 8 | +6.56 | +0.75 | 13.61 | 4 / 1 / 3 |
| Wider search, fresh panel | 8 | −7.50 | −7.50 | 11.11 | 2 / 1 / 5 |
| Wider search, both panels | 16 | −0.47 | −0.75 | 14.03 | 6 / 2 / 8 |
| Wait on high fog risk, first run | 8 | +4.13 | +0.75 | 18.94 | 4 / 0 / 4 |
| Same risk rule, CPU masks exchanged | same 8 | 0 | 0 | 9.72 | 4 / 0 / 4 |
| Risk rule, repeats averaged | 8 | +2.06 | +4.50 | 10.11 | 5 / 0 / 3 |

The risk rule won on the same layout in both runs just twice. Four of
eight layouts changed winner. The median absolute change in the paired
effect was **17.25 kills/min**, and its correlation between runs was
−0.12. Eight observations cannot establish a negative relationship.
The marginal medians after averaging the repeats were 37.5 for control
and 34.5 for waiting. Subtracting these gives −3, the opposite sign
from the median of matched differences.

Two concurrent pairs shared physical cores. The repeat exchanged
logical CPUs 0–15 with 16–31, their sibling threads on Jolly. Each arm
stayed on the same physical cores. This checks sensitivity to assignment
and run variation together. It cannot separate those causes or rule
out a persistent difference between physical cores.

Treat consecutive seed pairs as concurrent batches, keeping both runs
of each layout together. Resampling the four batches gives a 95%
percentile interval of −3.375 to +6.375 for the risk rule's median.
Omitting the last batch alone moves it to −1.125. With only four
batches this is a sensitivity check. The widening pilot's corresponding
interval was −9.75 to +5.25. Neither result supports promotion.

## What a pilot can detect

For planning a one-sided test of a **mean** decrease, assume independent
layout differences, 5% false positives, 80% power and a known SD. The
normal approximation needs about `((1.645 + 0.842) × SD / effect)²`
pairs. At the widening pilot's measured SD of 14.03, 16 pairs detect
about 8.7 kills/min. Detecting 5, 3 or 2 kills/min takes roughly 49,
136 or 305 pairs respectively. These estimates depend on the policy,
opponents, workload and round length. Concurrent games may be dependent.
The SD of the averaged risk-rule differences already costs two pairs
per layout, so using it to plan single runs would be optimistic.

A separate check asks how often a policy wins. With 16 independent
non-tied pairs a one-sided exact sign test at 5% needs at least 12
wins. A policy winning 60% of such pairs passes only 16.7% of the time.
The first sample size reaching 80% power is 158 non-ties. Compute the
smallest win count with binomial upper tail ≤.05 under 50%, then
evaluate that tail under 60%. This tests win frequency and discards
effect size. Report ties, lower-tail losses and paired magnitudes too.

For the next comparison, freeze the builds, seeds, sample size, primary
metric and acceptable loss before play. Randomize physical core blocks
and seat within each pair, verify the matches, then report a one-sided
lower bound for the [paired mean](https://www.itl.nist.gov/div898/handbook/prc/section3/prc311.htm)
alongside the paired median and batch sensitivity. A non-significant
drop leaves all losses down to that bound plausible. Keep a fresh
confirmation panel separate from any layouts used to choose the rule.

## How far can a branch share the same state?

The [round seeding patch](../scripts/harness/nw-reseed.patch) synchronizes
map generation and initial spawns. In **six of eight control repeats**
the first referee kill already differed in step, killer or victim. The
median length of the common prefix of all inbound `ShotBegin` messages
was just 2.5 launches, comparing player, angle and velocity in arrival
order. Even that ignores differences in launch time.

- **A single decision can branch now.** Save one dispatch and try several
  actions against the same published map, roster, energy and recorded
  history. Score geometry and flight time separately on the disclosed
  field. [Recorded replay](usage.md#discovery-replay-panel) also lets
  us change map age. A shot that hits a stationary player does not prove a
  live kill. Waiting changes subsequent choices and available evidence.
- **A whole game cannot branch faithfully from these captures.** The
  clients lack exact server state and the opponents' internal histories.
  A short simulation could replay logged commands from a server checkpoint
  until the first changed collision, energy constraint or respawn. First
  require the unchanged branch to reproduce every launch and collision
  tick. Beyond divergence, continuing with recorded commands would model
  unresponsive opponents. A closed-loop comparison would also need
  reproducible bot state, random streams, clocks and message delivery.
  For now use matched live games for that question.

## Reproducing the estimates

The persisted [route experiment record](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#route-reliability-and-wider-search)
lists all paired effects in seed order. For the two risk-rule vectors
`a` and `b`, compute `median(abs(x-y) for x,y in zip(a,b))` for the
repeat swing. Split the eight averages into four consecutive pairs and
enumerate all 256 ordered draws of four pairs with replacement. Take
the median of the eight values per draw and the 2.5th and 97.5th
percentiles across draws.

The original temporary Jolly directory was
`/tmp/ein-route.XOCGTkHP/pilot`. Reports `summary.json`, `second.json`,
`fog.json` and `swap.json` correspond to `runs`, `confirm`, `fogtest`
and `swap`. Build labels were `9e58f92-route-control`,
`9e58f92-screen5-long90` and `9fc202b-fog8`. For a new measurement
use the [mixed harness](usage.md#paired-games-on-jolly) with eight pairs,
two concurrent pairs, two logical CPUs per bot, randomized seats and seed
bases 519201, 519301 and 519401. Repeat the last panel with
`--cores 16-31,0-15` instead of `--cores 0-31`. Preserve the run
manifests, binary hashes, `game.json`, referee logs and captures.
Check every repeat's pairing before pooling. The current
[`pairing` helper](../scripts/harness/analyze.py) retains only the last
row per world and arm for its layout check.

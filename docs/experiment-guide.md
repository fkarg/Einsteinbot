# Experiments and lessons

[How the bot plays](how-it-works.md) · [Learning the map](#learning-the-map) · [Aiming and firing](#aiming-and-firing)

## Learning the map

Here's the [opening picture](../README.md) with one change. Bright areas
now show where Einsteinbot got gravity **wrong**. Look at the bottom left.

[![Gravity error in game 57. Three bright spots cluster in the bottom left where the bot missed planets.](images/game-57-error.jpg)](images/viewer-57-error.jpg)

Even after 363 paths the bot had found only 19 of 24 planets. Many shots
repeated the same routes. A planet away from the action could stay hidden
for most of the game.

<details>
<summary>How can I see this in my own games?</summary>

Start the [local server](usage.md#local-newtonwars-server) with
`sendplanets 1`. The server shares the real planets for comparison.
By default the bot still has to work them out from the shots.

Open the [inspector](map-inspector.md#layers) and switch from **Gravity
belief** to **Belief error**. Try the same spot near the start and end
of the round. The **Unseen planets** layer, when available, shows where
the bot suspects a planet might be hiding based on the paths so far.

</details>

### Two ways to find planets

The simplest approach is to simulate a shot on a guessed map and move the
planets until the flight matches. This can work on short, clean paths. On a long
shot a tiny error near launch can spoil every later comparison. Fitting
the pull along the observed path lets the bot reuse every bend without
repeating the flight. [Original comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/likelihood-value-probe.md#recommendation)
· [Derivation](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

A single bot with default settings tries two approaches. The ordinary
estimator keeps adjusting the same map. The sparse solver starts over
every few shots in the opening. The challenge is deciding which map to
trust in time for the next shot.

```mermaid
flowchart TD
    P[Finished shots] --> A[Adjust the working map]
    P --> B[Start a fresh sketch]
    A --> C[Choose one map for this aim]
    B --> C
    C --> D[Try possible shots]
```

<details>
<summary>How well did the two approaches work?</summary>

**Keep a map and improve it.** The ordinary estimator can spend each new
burst of compute refining the last result. It used to treat a string of
similar errors as independent evidence for another planet. Allowing for
smooth missing gravity reduced spurious planets from seven to two across
13 held-out worlds at 60 paths, though recall dipped at 16 and 32.
[Counts and tradeoff](benchmarks.md#estimator-planets-found)

**Periodically start again.** Rebuilding with the ordinary solver cost too
much. The sparse solver asks a cheaper question. Which few new masses
explain the bends that shifting known planets can't? In the [offline
prototype](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/evidence-inverse.md), median explored gravity error at 15 paths
fell from 19.1% to 0.56% of the error from ignoring gravity on 26 layouts.
At 60 paths the ordinary fit had lower median explored error. The prototype
allowed diffuse mass. The live solver uses solid planets and smaller budgets.

**Keep both fits independent.** In [36 recorded layouts](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/late-mechanism.md)
at 128 or more paths, both fits found every centre on only eight layouts.
Ordinary had lower explored error on seven of those eight. Fresh sparse
won on 21 of all 36. Getting the right collection of planets and precisely
refining their positions are different skills.

</details>

<details>
<summary>Why choose one map instead of combining them?</summary>

- [Averaging the forces](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/field-blend.md) made future flight predictions worse
  on nine of 12 layouts versus choosing one map. Two plausible curves can
  pass on opposite sides of a planet. Their average can run straight into it.
- [Restarting ordinary with sparse proposals](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/proposal.md) improved some fits
  but the extra comparison took time. On 281 historical requests the fresh
  map alone retained 94 hits after charging for delay, versus 71 with joint
  refinement and selection. These are replay opportunities.
- [Live play](benchmarks.md#live-policy-comparisons) settled the default.
  Start sparse alongside ordinary. Keep refining it throughout the round
  only when ordinary has one worker.

</details>

### Discovery under continuous arrivals

Trying three promising new planets sounds safer than trying one. Each
joint fit takes time, and another path can arrive before the comparison
finishes. Trying just the leader let discovery advance further.

<details>
<summary>How much accuracy did that buy?</summary>

On 24
recorded layouts at 45 ms per path, mean explored error relative to flat
at path 160 fell from .491 to .194. Mean p90 publication lag rose from
47 to 101 ms. An [18-layout live check](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#one-candidate-in-live-play-and-recorded-timing)
left room for either a loss or a gain. This preceded the overlap fix.

</details>

### Stalls and the overlap barrier

A stalled fit can have very different causes. In one game, rounding a
radius made the initial map violate the solver's overlap limit by less
than .00002 units. Further fits couldn't even start. Since `e328c4a` the
solver keeps the legal starting map if it never evaluated a feasible
replacement. [Reconstruction](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#stalls-and-the-overlap-barrier)

A legal map can still contain a phantom planet. If a shot passed deep
inside one, the bot can use quiet time to refit with and without it.
Giving both versions the same chance to move protects real planets with
misplaced centres. Later fit improved in 22 of 23 accepted windows, all
from just three layouts. None of eight subsequent live trials published
a recovery map. [Removal test](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#rechecking-contradicted-planets)
· [Live frequency](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#live-recovery-under-load-on-jolly)

### Spawn positions as map evidence

A player appearing rules out nearby planet centres and limits possible
radii. Applying those restrictions to fog reduced mean squared error for
unseen pull **at spawns** by about 12% on 65 historical layouts and eight
separate layouts. Whole-map error changed by less than 0.1%. This improves
a local uncertainty estimate. It doesn't locate a new planet.
[Spawn study](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#spawn-positions-as-map-evidence)

## Aiming and firing

The bot can improve its aim even when the map stays incomplete.
It can use unexplained bends to correct a flight, or spend the time
between launches looking for another route.

### Correct the flight before discovering every planet

The ordinary fit used to simulate only known planets. Now it also estimates
the smooth pull they leave unexplained along observed paths and extends
it a short distance sideways. Median error after 40 ticks fell from .052
to .0053 units in a [held-out test](benchmarks.md#targeting). A more
elaborate [shared gravitational potential](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-potential.md) improved some
field estimates on sparse maps but lost 13 geometric hits across 558
requests, with zero median change per layout.

### Route reliability and wider search

The bot used to wait for map updates and then search. Now it explores
angles in the background, feeds promising routes into the ordinary
ranking and checks them against the current players. The route still
has to earn its place alongside other shots. In eight six-player pairs
at energy rate 8, kills/min rose from 35.1 to 45.1.
[Timing and live games](benchmarks.md#live-targeting)

Searching more angles on demand cost time. A [wider search](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#route-reliability-and-wider-search)
gained a median .75 kills/min on eight layouts and lost 7.5 on the next
eight. Across all 16 the median was −.75. A better reason to search
again might be disagreement between maps. An [earlier sparse fit](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/native-multi.md)
agreed on the victim for 113 hits in 119 attempts. With disagreement only
26 of 75 hit. Vetoing all disagreement also threw away timely hits.

### When speed costs time

![A slower shot can arrive first because the faster one has to wait for energy.](images/recharge.svg)

[Gravitoast](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/ceiling-gravitoast.md) took shorter successful flights on all
26 layouts of an earlier multiplayer study. But in [duels](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md),
165 of 606 recorded menus offered a shorter flight and only 14 arrived
sooner after recharge. Rewarding earlier arrival more gained a median
zero kills/min at two and four CPUs. Default Einsteinbot led Gravitoast
by a median 1.5 kills/min at both budgets in this 12-layout sample.

The first blind shot is different. With no map or trajectory coverage,
saving energy brings the next attempt forward. The [speed cap](benchmarks.md#live-policy-comparisons)
did exactly that. A slower projectile also finishes later, so the second
shot may still go out before the bot learns from the first.

### Where faster computation helped

- **Rank cheaply, verify carefully.** On 173 mature decisions, ordering
  candidates with a faster integrator cut the 95th percentile of serial
  search from 445 to 75 ms. The server-style check still decides hits.
  [Replay](benchmarks.md#candidate-search-and-verification)
- **Measure once per worker.** Different processors preferred different
  gravity loops. Timing both once cut replay CPU from 43.57 to 40.44 s
  on seven Mac captures and barely changed it on three Jolly captures.
  All 1,251 menus and choices matched. [Calibration](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#choosing-a-gravity-loop)
- **Count launches too.** A second aiming worker finished 738 decisions
  instead of 658 across four games. Launches went from 251 to 240.
  More decisions were waits for projectiles already in flight.
  [Launch breakdown](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#what-happened-to-faster-decisions)

[What to test next](performance-ceilings.md) · [Full experiment records](research-archive.md)

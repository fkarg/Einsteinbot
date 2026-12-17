# Engineering the last millisecond

How long does it take to save up five energy? At four energy per second
and 60 server steps per second, the obvious answer is 75 steps.
Try it with the arithmetic the game actually uses.

```python
energy = 20.0
for _ in range(75):
    energy += 4 / 60

print(energy)                # 24.999999999999982
print(20.0 + 75 * (4 / 60))  # 25.0
```

The server tests `energy >= 25`. Only the second calculation says we
can fire. So one of Einsteinbot's timing optimizations is to do **75
additions instead of one multiplication**.

Elsewhere the bot happily replaces 49 samples with three. This tour
explores where we can get away with shortcuts, where a single bit matters
and how we check the difference. For the broader story, start with
[Experiments and lessons](experiment-guide.md).

| Pick a problem | Inside the implementation |
| --- | --- |
| [Fire on the right step](#fire-on-the-right-step) | Clock drift, early commands, socket wakeups and shorter angles |
| [Search before we can shoot](#search-before-we-can-shoot) | Partial results, cache lifetimes, two ways to correct an angle |
| [Make a flight cheaper](#make-a-flight-cheaper) | Approximate physics, shared distances and a CPU race |
| [Keep up with incoming shots](#keep-up-with-incoming-shots) | Interruptible fits, spatial indexes and a shortcut involving parabolas |
| [Fit more map with less arithmetic](#fit-more-map-with-less-arithmetic) | Three-point integration, a sparse search, eight sums and a rounding trap |

The measurements below come from different builds and workloads. Each
answers a local question. Adding the savings together would count some
of the same work twice.

## Fire on the right step

**Learn the clock from replies.** The server tells us how much energy
we have. It doesn't send a step number. Worse, gaining four energy in
one second could mean rate 4 at 60 steps per second or rate 8 at 30.
Each step adds the configured rate divided by 60, even on a slow server.
Shot lengths help distinguish them. Between interruptions such as kills,
the bot uses successive energy readings to count steps. A third reading
can confirm a candidate regeneration rate.

Network delay pushes an observation later. To place step boundaries,
the [clock](../src/firing.rs) takes the earliest implied arrival among
recent observations after accounting for the steps between them.
A server running close to 60 Hz gets a fixed period. On slower servers
the clock uses a shorter history so it can follow drift.

**Let the server wait for us.** The server checks affordability before
adding energy. Once the clock is reliable, the client can send a command
two steps before it expects the shot to fire. The server keeps it armed.

```text
Example above, assuming the command arrives two steps early

increments so far     energy at check       server action
        74               24.933…            hold, regenerate
        75               24.999…            hold, regenerate
        76               25.066…            fire, debit, regenerate
```

A kill gives us some of the victim's energy. Our running balance becomes
a lower bound and we ask for a fresh reading. Together, the new clock,
energy accounting and removal of a wait for a fresher map took median
launch delay from **42 steps to one** in [four local pairs](benchmarks.md#live-targeting).

**Wake the network thread from the aiming thread.** A worker may finish
while the network thread is waiting for data. The [session](../src/client/wake.rs)
can wait on both the server socket and a local socket connected to the
worker, with a timeout for the next timer check. If both sockets are
ready, game events go first. A respawn can invalidate a result that
finished microseconds earlier.

**Spend bytes like energy.** The server can disconnect a client that
exhausts its 512-byte allowance. The [client](../src/rate_limit.rs)
keeps a conservative estimate, omits unchanged speeds and reserves
96 bytes for predicted hits. Even the number of decimal places on an
angle depends on the balance.

| Credit remaining | What ordinary targeting does |
| --- | --- |
| Below 96 bytes | Start checking neighbouring tenths of a degree. |
| Below 48 | Prefer an affordable tenth and check whole degrees too. |
| Below 24 | Prefer an affordable whole degree. |

Rounding can change the first player hit. Each [shorter command](../src/strategy.rs)
must hit the same victim at the same speed by the original impact tick.
While the full command fits, the extra distance from the victim's centre
may be at most one unit. This is insurance. In the [recorded budget test](benchmarks.md#server-byte-budget)
the balance never even fell below 506 bytes.

## Search before we can shoot

**Publish an unfinished search.** Imagine a sheet with speed down the
side and angle across the top. Each entry describes a flight. A background
[worker](../src/client/routes.rs) starts filling it as soon as the bot
is placed. A shallow tree approximates gravity for proposals. The worker
shares results after 4, 8 and 17 speed rows, looking up to 144 ticks ahead.
Ordinary targeting can use whichever batch exists when it wakes.

**Give each shortcut its own expiry date.** A player can move without
changing gravity. A better map can change gravity without moving a player.
That distinction determines how much work we can keep.

| What changed? | What survives? |
| --- | --- |
| An opponent respawned | A stored flight on the same map from the same launch point. Check the current players along it again. |
| The map estimate improved | The speed and angle are still useful suggestions. Simulate them again. |
| The saved path ends before we know the outcome | A promising prefix earns another simulation. It cannot certify a hit. |
| We respawned | Drop the route batch and the list of controls already tried from our old position. A projectile we fired may still be flying. |

The distinction matters in live play. Background proposals raised scoring
from 35.1 to 45.1 kills/min in eight paired six-player games at energy
rate 8. At rate 4 the smaller sample gain was [less conclusive](benchmarks.md#live-targeting).
That tests the feature as a whole, including the cost of the worker.

**Use a miss as a measuring instrument.** Suppose a real shot passed
six units above a player. Our map got the bend wrong, yet it
might still predict how much a small turn changes the crossing.

```text
measured flight       ───────────────→
                             ↕ 6 units
target                       ●

simulated change      +0.05° moves the crossing 0.5 units toward ●
estimated correction  +0.60°  =  6 ÷ (0.5 / 0.05°)
```

This illustrative calculation assumes the response stays roughly linear.
The [retry](../src/strategy/near_miss.rs) probes both sides at ±0.05°.
The two slopes must agree in sign and differ by at most 30% of the
magnitude of their average. The turn is limited to 1°. Only the last
four eligible paths are kept, and a finish over five seconds old is out.
This retry is a fallback when the ordinary search and its attempt to
refine a close approach fail. The rounded shot still has to predict a hit
near the measured encounter.

A [grazing predicted hit](../src/strategy/fractional.rs) gets a different
treatment. Here both the miss distance and the response come from the
simulation. One 0.15° probe estimates a turn towards the centre. If the
rounded correction fails verification, we can still fire the original.

## Make a flight cheaper

**Use two integrators.** A slight error can be harmless when sorting
thousands of angles and fatal when deciding whether one just clears a
planet. Ordinary targeting can use a [Runge–Kutta approximation](../src/strategy/screen.rs)
to put promising routes first. A [server-style simulation](../src/simulation.rs)
then takes 25 substeps per tick to check hits on the estimated map.

The shortcut needs a nonempty map and normally 96 fitted paths. On 173
mature decisions the slow end of the search (95th percentile) went from
[445 to 75 ms](benchmarks.md#candidate-search-and-verification). A bad
ordering can still hide a better shot. Exact verification only checks
what we get around to trying.

**Share a distance.** For each planet, the squared distance to its centre
tells us whether we hit the disk. We also need that distance to compute
gravity. Fusing those loops saved a second walk over the planets. Across
[324 replay decisions](experiment-guide.md#speeding-up-the-inner-loops)
the choices stayed the same and the 95th percentile fell from 270 to 247 ms.

**Let the CPU choose its loop.** Preparing two planets' contributions
together gives the processor more independent work. The bot still adds
them in server order. Some CPUs benefit more than others, so each worker
runs a [small experiment](../src/simulation/gravity.rs) on real trajectories.

- Below 12 planets use the original loop. Otherwise time both versions
  on the first eligible flight and every 128th thereafter, alternating
  which runs first. Return the original result while measuring.
- Any difference in trajectory ends the trial in favour of the original.
  The paired loop needs a win of over 3% on at least 12 of 16 comparisons.
- Keep the decision across maps for the life of the thread. Choose the
  loop once per flight, outside the substeps.

The [replay comparison](experiment-guide.md#where-faster-computation-helped)
preserved all 1,251 menus and choices. It included another change to the
map calculation, so it cannot isolate the CPU savings from this trick.

## Keep up with incoming shots

**Make two queues cooperate.** Imagine an expensive map fit that takes
longer than the gap between incoming shots. Restarting it every time
means it may never finish. Ignoring new evidence leaves the bot aiming
with an old map.

The ordinary estimator first adjusts nearby planets. It can process up
to eight already queued events before publishing once. A longer fit
can yield at a solver checkpoint. If the observations changed, the next
fit can use the saved parameters as a starting guess, provided they
still fit at least as well as the current map.

When an ordinary search finishes after at least 250 ms, including
queue time, the bot changes two decisions for the next three seconds.

| Decision | Normally | Under pressure |
| --- | ---: | ---: |
| Allow approximate route screening after this many fitted paths | 96 | 16 |
| Prioritize an overdue full fit after this many paths without one | 8 | 32 |

The longer interval gives discovery more room but can delay uncertainty
updates. Idle time still allows an immediate refit. [Scheduling rules](runtime-contracts.md#estimator-and-residual-field)
· [One-core and half-core results](experiment-guide.md#where-faster-computation-helped)

**Keep the strongest bends incrementally.** A corridor full of shots can
crowd out the only observation of a remote planet. For ordinary discovery,
[each 14-unit square](../src/estimator/rows.rs) keeps its two strongest
bends. The global search takes up to 1,000. Ties use the original shot
and row order, so updating the winners as new shots arrive reproduces
the old stable sort. On one map after 2,000 paths, median preparation
time fell from [4.59 to 0.31 ms](experiment-guide.md#keeping-up-with-incoming-shots).
Full fits can still use the other observations.

**Reverse the spatial query.** Two superficially similar collision
questions have very different cheap answers.

- *Could this planet intersect an observed path?* Enclose the path in
  a rectangle. A disk that misses the rectangle misses every segment
  inside. Only the survivors need detailed [crossing checks](../src/estimator/fit.rs).
- *Did this proposed flight pass near an old impact before reaching
  the target?* Store impacts in [16-unit cells](../src/strategy/contact_grid.rs).
  Expand each segment's bounding box by five units and visit only the
  cells it touches. An exact circle-entry test settles close calls,
  including which encounter came first.

**Find empty space with parabolas.** To estimate unexplained gravity,
the ordinary estimator needs the distance to the nearest place a planet
centre could still be. Observed positions rule out nearby grid points.
The bot marks those exclusions as shots arrive. It also accounts for
the planets currently on the map.

For a fixed column, suppose the nearest allowed point in row A is
three squares sideways, while row B has one directly in the column.

```text
             column
                ↓
row A   y=0     ·  ·  ·  ●       squared distance from y = 9 + y²
        y=1     ?
        y=2     ?
        y=3     ?
row B   y=4     ●                squared distance from y = (4 − y)²
```

At y=0, A wins (9 versus 16). Just one square down, B wins (10 versus
9). Each row contributes a parabola. The [distance transform](../src/estimator/noise.rs)
keeps the stretches where each parabola is lowest. A row with no allowed
point contributes nothing, so it can be skipped as a source in both
passes. It still gets answers for every cell.

That last shortcut took the isolated step from 187 to 161 ms on the Mac
and 228 to 203 ms on Jolly. Every nearest-point index matched. The
[40-world comparison](https://github.com/fkarg/Einsteinbot/commit/c4692f8ba079b4ba1ace3ab40cc13f2f61f19ffa)
found no reliable improvement in the estimator overall.

## Fit more map with less arithmetic

**Spend samples where gravity changes quickly.** To explain a bend, the
ordinary estimator needs a weighted average of gravity along a short
piece of the observed flight. Close to a planet it evaluates all 49
sample positions. A distant planet's pull changes smoothly enough to
use three. Their positions and weights preserve how the original average
responds to constant, quadratic and fourth-degree terms. Symmetry takes
care of odd powers.

This decision is made **per planet**. The same bend can cost 49 samples
for one planet and three for each of its neighbours. The sparse solver
uses its own three-point approximation throughout. [Derivation and distance rule](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

**Learn the error before correcting it.** A string of ten consecutive
leftward errors might be one missing pull. Treating them as ten
independent surprises can make a new planet look irresistible. The
ordinary solver measures the errors on a new path before fitting it
and learns how far similar errors tend to persist.

The arithmetic has a shortcut too. The search revisits the same guesses
for the strength, length scale and independent part of that noise.
Each [series](../src/estimator/noise.rs) remembers its score for the
exact bit patterns of those three numbers. Nearby values get separate
entries. The [penalty for adding a planet](estimator-and-targeting.md#4-model-selection-how-many-planets)
then weighs improved fit against the extra freedom of a new centre and radius.

**Ask whether an existing planet could do the job.** The sparse solver
tests possible centres on a grid. A strong match to the unexplained
pull is less exciting if nudging an existing planet would produce the
same pattern. Refitting every planet for every grid point would be
expensive. Instead, estimate what small movements could explain once,
then reuse that calculation across the grid.

<details>
<summary>How the sparse solver avoids a matrix inverse</summary>

Let each column of $J$ describe the change in predicted bends when we
nudge one parameter. Let $a$ be a candidate's unit-mass pull pattern.
The [ranking code](../src/estimator/sparse.rs) factors the damped matrix
$J^\top J+D=LL^\top$ once per ranking pass. It adjusts the error vector
once too. For each surviving centre, it needs the following quantity.

```math
q = \lVert a\rVert^2 - \lVert L^{-1}J^\top a\rVert^2
```

The second term measures overlap with changes the current planets can
already make. Solve the triangular system $Lu=J^\top a$ for many
candidates together, then subtract each column's squared length. The
solver uses this adjusted strength and the match to the adjusted error
to propose a mass. The most promising starts get a continuous fit,
so the grid never dictates the final positions. [Full derivation](estimator-and-targeting.md#sparse-discovery)

</details>

**Share three filters, then shrink the problem.** A planet has three
adjustable quantities. For each axis the [ordinary fit](../src/estimator/fit.rs)
runs their effects through the same noise filter. It advances three
independent states together, reusing the coefficients. Combined with
the rectangle check above, this cut single-worker wall time from 14.68
to 11.96 seconds across [three synthetic worlds](https://github.com/fkarg/Einsteinbot/commit/cb064974b3d75530b7094c13046f1c890a9eca4c).

The resulting table of derivatives has one column per parameter, but
can have thousands of rows. Workers reduce blocks of rows to small
triangles using [QR factorization](../src/estimator/lm.rs). The final
solver stacks those triangles and decides which columns to tackle first.
It can do that because the rotations and reflections used in QR preserve
lengths. The full table never has to exist in memory at once.

Even the humble dot product gets special treatment. One running sum
makes every addition wait for the previous one. The solver maintains
eight partial sums and combines them at the end. This changes rounding
order, a freedom the server-matching gravity loop deliberately avoids.

**Keep a legal answer outside the optimizer.** The solver converts
bounded quantities into coordinates it can adjust freely. A radius
exactly at the lower limit, 20, can become 20.00002 on the round trip.
If two planets were already at the legal overlap limit, the solver can
reject its starting map before it takes a single useful step.

The fix was to retain the original legal map as a fallback. On one
[recorded failure](https://github.com/fkarg/Einsteinbot/commit/e328c4a25105a6153ee09e649d3491905bae8375)
at 160 paths, explored gravity error fell from 58.5% to 23.4% of the
error from ignoring gravity. Seven of eight shorter checks were unchanged.
A rare rounding problem can look like a shortage of compute for hundreds
of shots.

---

[What still limits the bot?](performance-ceilings.md) · [Benchmark results](benchmarks.md) · [Mathematical model](estimator-and-targeting.md)

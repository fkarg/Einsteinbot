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
| [Fire on the right step](#fire-on-the-right-step) | Clock drift, early commands, socket wakeups, post-kill guards and shorter angles |
| [Search before we can shoot](#search-before-we-can-shoot) | Respawn-cached waves, quadratic Taylor cells, incremental forecasts and energy-aware ranking |
| [Make a flight cheaper](#make-a-flight-cheaper) | Three-stage RKN4, AVX2/NEON bit-exact gravity and a one-cell register cursor |
| [Keep up with incoming shots](#keep-up-with-incoming-shots) | Warm-started sparse openings, interruptible fits, sparse Kalman + matrix-free smoothing and cached distance transforms |
| [Fit more map with less arithmetic](#fit-more-map-with-less-arithmetic) | 7-pt split Gauss–Radau, bounded noise sweeps, QR-triangle evidence reuse, physical GN stopping and AVX2/NEON LM QR |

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

**Wake the network thread from the aiming thread — and don't cancel on your own kill.**
A worker may finish while the network thread is waiting for data. The
[session](../src/client/wake.rs) can wait on both the server socket and a
local socket connected to the worker, with a timeout for the next timer check.
If both sockets are ready, game events go first. A respawn can invalidate a
result that finished microseconds earlier.

Two small Wave-2 firing refinements keep the bot responsive without thrashing
([`firing.rs`](../src/firing.rs), [`client.rs`](../src/client.rs)):

- *Wake every single energy point (`ENERGY_STEP` 2.0 → 1.0).* After a search
  that finds no shot, re-checking every +1 horizon energy instead of +2 lets
  the bot spot newly affordable cheap shots 15 ticks sooner at rate 4.
- *Ignore own debris and own-kill `ShotFin`.* When one of our own projectiles
  finishes, the client normally drops a held shot and re-aims because our
  in-flight race just changed. But when our shot finishes by **killing** an
  opponent (endpoint within 4.5 units of another player) or is just debris,
  the victim's respawn packet is about to arrive milliseconds later anyway.
  Guarding `own_projectile_finished` against own debris and own kills stops
  the bot from aborting a live search only to cancel it again on respawn.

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

**Replace four corners with one Taylor patch.** The background wave traces
thousands of approximate rays on a 30-unit grid. Previously each tile stored
gravity at its four corners and blended them linearly, which forced the ray
tracer to evaluate any moderately nearby planet directly at every step.

A smooth inverse-square field curves gently across a 30-unit box once a planet
is at least 90 units away. The [quadtree](../src/wave/quadtree.rs) now stores
one **72-byte quadratic Taylor expansion** (value, Jacobian and symmetric
Hessian — nine `f64` numbers) at each cell centre, folding both far multipole
clusters and smooth individual planets (`d >= 90`) into those nine numbers and
lowering the direct-planet guard to 2.0. That cut near-field direct planet
evaluations **13.5×** while being *more* accurate than bilinear interpolation:
on 40 decisions from capture 186, cached routes actually **rose** from 1,756
to 1,771 while wave build time fell 1.64× (33.6 to 20.5 ms).

**Drop `hypot` and hash maps from the wave.** Two small structural leaks
accounted for much of the remaining wave overhead:

- *Spawn filtering* ([`spawn.rs`](../src/wave/spawn.rs)) checked distances to
  every planet across a 160×120 grid with `libm::hypot`. Comparing squared
  distances first and unrolling two `sqrt`s at a time cut setup **2.52×**
  (1,084 to 430 µs).
- *Tile indexing* ([`rays.rs`](../src/wave/rays.rs)) stored ray crossings in a
  `HashMap` of `usize` pairs. Replacing it with a flat 2D grid of `(u16, u16)`
  ray/tick indices, a single-scan three-tier shortlist and lazy slope math cut
  retained wave memory **2.23×** (4,649 to 2,089 KB) and total wave build
  **1.79×** (414.7 to 231.8 ms across 20 live-density cases, gaining +7 oracle
  hits).
- *Respawn-cached spatial waves* ([`wave.rs`](../src/wave.rs),
  [`routes.rs`](../src/client/routes.rs)): when an opponent respawns, our
  launch position and the gravity field have not changed — only the targets we
  look up in the finished tile grid moved. `WaveCache` (keyed per `own_id` on
  `(epoch, life_generation, belief_version, origin, samples, planets,
  ResidualCorrection::same_field)` plus `SpawnCells::covers_targets`) now
  reuses the entire spatial `Wave` across opponent respawns, skipping
  `SpawnCells`, quadtree construction, the 4,896-ray trace, and the 9× duty
  cooldown. That cuts wave compute **4.5×** (15.89 to 3.51 ms) and wall latency
  during cooldown by **~45×**, while `Wave::shortlist_tiers_with_priority`
  ensures inferred round leaders always make the shortlist.

**Forecast flying shots once, then extend them tick by tick.** Before firing,
the bot simulates every shot already in the air to see whether a target is
about to die anyway. Earlier code could restart a projectile's simulation up
to three times as it stepped past elapsed ticks and checked roster collisions.
A zero-allocation single-pass [`simulate_first_future_hit`](../src/simulation.rs)
and per-tick bounding boxes on `ProjectilePath` in [`in_flight.rs`](../src/in_flight.rs)
cut worst-case forecast latency **3.51×** (15.1 to 4.3 ms) with 100% choice
parity. Wave-2 (`db0ff51`) goes a step further with a worker-local
self-validating `FlightPaths` cache (covering both deliberate shots and debris
via `FlightKey::of_any`) and bit-exact incremental `ProjectilePath::extend`
from the saved `end_state`. On `capture:186` it maintains **100% replay
parity**, runs **1.03×** faster even under 97.6% cold misses, and speeds up
warm forecast bursts **55–128×** (1,279 to 10 µs p50).

**Curb expensive speed dumps without starving cheap shots.** Faster shots
shrink flight time, but paying 18–25 energy when a 10–12 energy shot also hits
empties the tank for the next kill. A flat linear velocity penalty (`H1`) cut
energy per shot yet penalized reliable `v <= 12` shots too. Instead,
[`strategy.rs`](../src/strategy.rs) (`197aeb6`) adds a context-aware
`ScoreContext` penalty to both heuristic and learned rankings:

- *Nonlinear excess-speed hinge:* `2.0 ticks/energy` strictly above `v = 12`,
  turning **off** automatically when we are imminently doomed
  (`own_doom >= 0.25`) or in the final 3 seconds of a round (when unspent
  energy is forfeited).
- *16-slot ring-buffer eviction & round-end hazards:* `+1.0 tick` per flight
  tick past 100 (where the server's 16-slot projectile ring buffer and rival
  races accelerate) plus a soft `+200`-tick penalty if predicted arrival
  overshoots `round_time_left_ms + 250 ms`.
- *Cleaner shortlists:* wave hints are pre-filtered for `race_safe` (no own hit
  pending, not rival-doomed) and sorted by `ScoreContext` before `.take(12)`,
  and doomed victims are partitioned out *before* `HitModel` reranking so all
  eight neural shortlist slots evaluate live targets.

In an 18-pair Jolly ablation against `c73af71`, these targeting and firing
changes (`1C`) raised `kills/launch` by **+4.66 pp** (0.482 to 0.529) and
scoring by **+4.83 kills/min** (43.6 to 48.4) while trimming focal CPU.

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

**Don't re-fly a hit you already simulated.** A [grazing predicted hit](../src/strategy/fractional.rs)
gets one 0.15° probe to estimate a turn toward the target's centre; if the
rounded correction fails verification, we still fire the original. Previously
both the probe and the check simulated all 180 ticks even for a 25-tick shot.
`centered_angle` now stops right past the crossing window (`flight_ticks + 2`
for the nominal pass and `passage + 9` samples for the shifted probe and check).

Likewise, the [hit reranker](../src/strategy/hit_model.rs) used to re-simulate
each of the top eight hits *twice* — once with the residual correction and once
with planets alone — and contact diagnostics simulated the winner yet again.
Keeping the exact trajectories produced during search inside [`strategy.rs`](../src/strategy.rs)
eliminates those eight redundant corrected flights (and runs the remaining
planet-only checks in parallel) as well as the extra contact simulation.

## Make a flight cheaper

**Use a three-stage integrator made for gravity.** A slight error can be
harmless when sorting thousands of angles and fatal when deciding whether one
just clears a planet. Ordinary targeting uses a fast approximate integrator to
put promising routes first, then runs the [server-style 25-substep Verlet simulator](../src/simulation.rs)
to verify hits on the estimated map.

Standard 4th-order Runge–Kutta (RK4) evaluates forces **four** times per step
because general differential equations depend on velocity as well as position.
Gravity depends **only on position** ($x'' = a(x)$). A **3-stage 4th-order
Runge–Kutta–Nyström (RKN4)** step in [`screen.rs`](../src/strategy/screen.rs)
reaches the same 4th-order accuracy with **25% fewer force calls**, reusing the
cached launch acceleration on tick 0, 4-wide single-division gravity (with
runtime-dispatched `x86_64` AVX2 4-wide `f64` at 13.19 ns/call / 0.61 ms/sweep,
`aarch64` `f64` NEON FMA, and a clean portable fallback) and squared-distance
target filters. Screening also accounts for recharge `wait_ticks` and now turns
on after just **16 fitted paths** instead of 96. Combined with trajectory reuse,
opening decisions (16–95 paths) sped up **7.7–8.2×** at median (34.6 to 4.3 ms)
and **11.7×** at p95 (75.5 to 6.4 ms) with identical oracle hits. A bad ordering
can still hide a better shot, because exact verification only checks what rises
to the top.

**Share a distance.** For each planet, the squared distance to its centre
tells us whether we hit the disk. We also need that distance to compute
gravity. Fusing those loops saved a second walk over the planets. Across
[324 replay decisions](experiment-guide.md#speeding-up-the-inner-loops)
the choices stayed the same and the 95th percentile fell from 270 to 247 ms.

**Compute four planets at once, sum them one by one — with AVX2 and NEON.**
Floating-point addition is not associative: reordering `a + b + c + d` can flip
the last bit, and a single bit near a planet grazing edge can change whether a
verified shot hits. For maps with 8 to 64 planets, `#[repr(C, align(32))]`
[`GravitySoa`](../src/map.rs) copies planet coordinates, masses and squared
radii into four aligned stack arrays (`xs`, `ys`, `masses`, `radii_sq`). On
each substep the CPU computes four planets' distances, collision flags and
force vectors in parallel — dispatching at runtime to a strictly non-FMA
`x86_64` AVX2 kernel, an `aarch64` NEON kernel (including a 2-wide NEON tail),
or an architecture-independent portable 4-wide fallback — then adds those four
forces into `(rx, ry)` strictly in server order `0, 1, 2, 3, …`:

```text
parallel lanes (no reordering risk):   AVX2 [p0..p3] or NEON [p0, p1] + [p2, p3] → dx, dy, d², √d², a0..a3
strict server-order sum (bit-exact):   (((rx + a0) + a1) + a2) + a3
```

Because each individual operation matches IEEE-754 without FMA contraction and
the accumulation order never changes, every trajectory is **bit-for-bit
identical** to the scalar server loop across 0–64 planets. On Jolly (Ryzen 9
9950X3D), the AVX2 kernel sped up `GravitySoa` **3.11×** on independent calls
(71.64 to 23.00 ns/call) and **2.31×** on dependent trajectory steps (74.60 to
32.33 ns/call); on Apple M4 (`aarch64`), NEON runs **1.49× faster** than scalar.
Maps outside `GravitySoa`'s range still fall back to the per-worker
[paired calibration loop](../src/simulation/gravity.rs).

**Keep the residual tile in registers.** A projectile moves less than a unit
per substep, while the residual correction lives on a 15-unit grid. That means
roughly 20 consecutive substeps stay inside the **same grid cell**.
[`ResidualCursor`](../src/estimator/residual.rs) caches the current cell's
indices and four corner vectors in local variables (registers), reloading from
memory only when the shot crosses a cell boundary. That eliminates ~95% of
residual-grid memory loads during integration while returning the exact same
bilinear value. Together with `GravitySoa` and post-search reuse, mature
targeting p50 dropped **2.31×** (18.87 to 8.18 ms) with **zero choice drift**
across 1,361 recorded decisions.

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
queue time, the bot changes its background scheduling for the next three
seconds. (Route screening already starts at 16 fitted paths normally.)

| Decision | Normally | Under pressure |
| --- | ---: | ---: |
| Prioritize an overdue full fit after this many paths without one | 8 | 32 |
| Run optional quiet recovery or sparse-bridge checkpoints | Allowed | Deferred |

The longer interval gives discovery more room and stops optional work from
competing with aiming, though it can delay uncertainty updates. Idle time
still allows an immediate refit. [Scheduling rules](runtime-contracts.md#estimator-and-residual-field)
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
and 228 to 203 ms on Jolly. Every nearest-point index matched.

Building on that, three exact caching changes removed almost all remaining
bookkeeping overhead during publication:

- **Smooth backwards without inverting a matrix — and skip zero Kalman columns.**
  Building the residual correction needs the smoothed unexplained pull at every
  tick along every observed path. The textbook Rauch–Tung–Striebel (RTS)
  backward pass solves a 5×5 linear system (`P_pred⁻¹`) at every row — roughly
  **24,000 Cholesky or SVD solves per publish** on a busy map. The
  mathematically identical **Bryson–Frazier adjoint smoother** in
  [`residual.rs`](../src/estimator/residual.rs) propagates a 5-element adjoint
  vector backward with **zero matrix inversions** (~15 FLOPs/row), reusing the
  forward Kalman gains and sharing process transitions across `x` and `y`.
  Combined with an upper-triangular sparse 5×5 Kalman update in
  [`noise.rs`](../src/estimator/noise.rs) / [`residual.rs`](../src/estimator/residual.rs)
  (exploiting the structural identity `p[0..4][4] == 0`), active-cell blurring
  and a `d²` Matérn lookup table, `residual_correction` sped up **3.33×**
  (419.9 to 125.9 ms on a 160-path replay of capture 186).
- **Cache the empty-space map and shrink the transform.** The estimator used
  to rebuild the 60,000-cell admissible-space distance transform from scratch
  for noise updates, coverage and fog even when neither the path count nor
  the planet list had changed. [`mod.rs`](../src/estimator/mod.rs) now keeps
  a 2-slot LRU cache of `Arc<Admissible>`, `Search` caches thinned+whitened
  shots without cloning raw observations, and [`noise.rs`](../src/estimator/noise.rs)
  / [`count.rs`](../src/estimator/count.rs) use a transposed `u16` pass-1
  buffer plus sub-rectangle EDTs for `Coverage` and `Fog`.
- **Precompute fog mass weights.** Evaluating [`Fog::pull_at`](../src/estimator/fog.rs)
  used to run `sqrt` and `powi(7)` on every grid cell within 400 units to
  compute the expected squared mass of a hidden planet. Because over 98.5% of
  cells lie at distance `d >= 40` (where no hidden disk can cover the query
  point), precomputing `weighted_m2` once in `Fog::build` made `Fog::build`
  **2.76×** faster (0.478 to 0.173 ms) and `Fog::pull_at` **2.98×** faster
  (12.29 to 4.13 µs, bit-exact).

**Warm-start the opening sketch from path 3 and hand off quietly at 48.** The
background sparse worker used to wait until path 5, rebuild every checkpoint
from an empty map, and keep running at paths 60, 96, 128, … even after the
ordinary estimator had already converged. Wave-2 (`623d48d`) changes both
halves of that lifecycle:

- *Warm-start and tighter geometry* ([`sparse.rs`](../src/estimator/sparse.rs)):
  `fit_with_prev` warm-starts each checkpoint from the previous sparse map with
  a `2e-8` fast-path, `Dictionary` lowers its exclusion radius from 48 to
  `35.0` units (matching the legal minimum `r_min + r_min - 5`), and `Refined`
  mode resolves any pair overlaps via `resolve_overlaps`. Together these cut
  sparse solve time **2.73×** overall (674.8 to 246.9 ms) and **15–22×** at
  `n >= 32` (down to 2.6–5.0 ms) while raising `n = 96` hit rate from 88.0% to
  99.0% and cutting explored RMSE 100×.
- *Earlier checkpoints and quiet handoff* ([`opening.rs`](../src/live_map/opening.rs),
  [`live_map.rs`](../src/live_map.rs)): opening checkpoints now start at
  `3 | 4 | 6 | 8 | 12 | 16 | 24 | 32 | 44 | 60 | 96`, lifting hits **+30%** at
  `< 16` paths and **+15%** at `< 96` (**21W/9T/0L** across 30 captures even at
  2× latency). Once the round reaches `QUIET_HANDOFF_PATHS = 48` and ordinary
  reports `ScaleBelowThreshold`, aiming switches to ordinary and background
  sparse dispatch pauses while ordinary stays quiet (336/336 hits, −30–68% late
  sparse CPU).

## Fit more map with less arithmetic

**Bridge 3 points and 49 points with 7-point split Gauss–Radau.** To explain a
bend, the ordinary estimator needs a triangle-weighted average of gravity along
a two-tick stretch of the observed flight. Previously it only had two gears:
a cheap **3-point** rule for distant planets (`> 60` units) and a full
**49-point** sum for every closer pass. Even a planet 25–55 units away paid for
all 49 evaluations.

Wave-2 ([`window.rs`](../src/estimator/window.rs), `6510060`) inserts an exact
closed-form **7-point split Gauss–Radau** middle tier on the discrete
velocity-Verlet half-triangle (exact through degree 6 on `[-1, 0]` and `[0, 1]`
separately):

```text
distance d from row centre:
  d >= max(60, 5.6v)   →  3-point rule  (whole-path branchless fast loop when planet clears bbox)
  d >= max(20, 2.2v)   →  7-point split Gauss–Radau  (shares all 3 interior Hermite nodes across adjacent rows = 48 B/row)
  closer grazing pass  →  49-point discrete Verlet sum  (−98.7% fewer fallbacks)
```

Because the three interior nodes `[0.5 - δ, 0.5, 0.5 + δ]` are symmetric around
each tick midpoint, interval `s` serves both row `s - 1` (right half) and row
`s` (left half in reverse). Paired with a whole-path branchless 3-pt fast loop
(testing the planet once against the path's bounding box), single-division
`inv_r`, and precomputed Hermite tangents, this cut 49-pt fallbacks by
**−98.7%**, reduced uncontended 7-world `eval` CPU by **−4.8%** while lifting
recall (`159 → 164/168`) and cutting spurious planets (`6 → 1`), and cut
`sched1` window time by **−67.5%** (`oq_ratio −10.0%`). The sparse solver uses
its own three-point parabola rule throughout.
[Derivation and distance rule](estimator-and-targeting.md#2-rows-compare-fields-not-simulated-paths)

**Stop noise ridge zig-zagging, reuse LM triangles, and stop GN physically.**
Once Wave-1 squeezed out the big matrix-free and death-trial savings, 120-path
profiling exposed three surprisingly quiet time sinks:

1. *Bounded noise sweeps* ([`noise.rs`](../src/estimator/noise.rs)): the
   Matérn-3/2 noise likelihood has a long diagonal ridge between scale `s` and
   length `l`, so unconstrained coordinate search zig-zagged for up to 200
   evaluations per step. Bounding per-level coordinate sweeps (`12` at
   `step >= 1`, `3` below) and adding an above-floor white-noise guard stops
   the zig-zagging while preserving the dyadic `Series::cache` grid — speeding
   up `Part::Noise` **12.2×** in 120-path `eval` and **4.5–6.1×** in paced
   `schedule`.
2. *QR-triangle reuse and lazy covariance for evidence* ([`fit.rs`](../src/estimator/fit.rs),
   [`search.rs`](../src/estimator/search.rs), [`audit.rs`](../src/estimator/audit.rs)):
   scoring a converged LM fit used to re-evaluate the entire Jacobian just to
   form $H = J^\top J$, and `log_evidence` inverted the full $3K \times 3K$
   posterior covariance even when only the scalar log-evidence was needed.
   Reusing LM's already-folded QR triangle (`evidence_after`), switching
   standalone `information_and_chi2` to direct blocked `gemm_tr`, and computing
   covariance lazily sped up `Part::Evidence` **12.3×**.
3. *Physical Gauss–Newton stopping and zero-alloc resume* ([`fit.rs`](../src/estimator/fit.rs),
   [`mod.rs`](../src/estimator/mod.rs)): polishing already-settled planets used
   to burn extra iterations chasing sub-millipixel parameter moves. Stopping
   once a warm fit settles (`warm_settled`) or two consecutive physical steps
   stay below `5e-4`, plus making `resume_polish` zero-allocation, sped up
   `Part::Polish` **5.5×** and `Part::BirthJoint` **9.8×**. Together these
   `c73af71` changes cut total 120-path `eval` CPU **3.04×** (237.0 to 78.1 s)
   with identical **168/168** recall.

**Ask whether an existing planet could do the job — in two stages.** The
sparse solver tests possible centres on a grid. A strong match to the
unexplained pull is less exciting if nudging an existing planet would produce
the same pattern. Refitting every planet for every grid point would be
expensive. Instead, estimate what small movements could explain once, then
reuse that calculation across the grid.

Previously, [`sparse.rs`](../src/estimator/sparse.rs) swept the entire 30-unit
grid on every step and solved the projection per candidate. Now it pre-solves
$Q^\top = L^{-1}J^\top$ **once** per ranking pass, batch-projects surviving
candidates with a single matrix multiply (DGEMM), and scans a **coarse 60-unit
grid** first — expanding only the top 16 non-maximum-suppressed peaks into
3×3 fine 30-unit neighborhoods (cached lazily). Splitting error-only and
Jacobian evaluations also skips Jacobian assembly on rejected LM steps. That
cut sparse discovery time by **26%** (53.1 to 39.0 ms), while fixing the
overlap guard from a hardcoded `36²` to exact `(r_i + r_j - 5)²` and using
36-unit stratified rows during the opening (`<= 64` paths) boosted early
recall (`+10.4%` at 16 paths, `+9.2%` at 60 paths).

<details markdown="1">
<summary>How the sparse solver avoids a matrix inverse</summary>

Let each column of $J$ describe the change in predicted bends when we
nudge one parameter. Let $a$ be a candidate's unit-mass pull pattern.
The [ranking code](../src/estimator/sparse.rs) factors the damped matrix
$J^\top J+D=LL^\top$ once per ranking pass and pre-solves $Q^\top = L^{-1}J^\top$
and the adjusted error vector once too. For each surviving centre, it needs:

```math
q = \lVert a\rVert^2 - \lVert Q^\top a\rVert^2
```

The second term measures overlap with changes the current planets can already
make. Multiplying $Q^\top A$ for a batch of candidate columns via DGEMM and
subtracting each column's squared length computes every candidate's adjusted
strength at once. The most promising starts get a continuous fit, so the grid
never dictates the final positions. [Full derivation](estimator-and-targeting.md#sparse-discovery)

</details>

**Close the subsidy loophole when bridging sparse into ordinary.** Sometimes
the ordinary estimator gets stuck in a local basin while the fresh sparse map
already sees the right layout. At path checkpoints **12, 24, 48 and 96**,
[`mod.rs`](../src/estimator/mod.rs) and [`search.rs`](../src/estimator/search.rs)
now let a sparse map propose a whole-map jump: merge in any unmatched ordinary
planets, polish briefly on thinned rows, and adopt only if Laplace log evidence
strictly rises by more than 1.

There was a subtle trap in the naive version: **subsidy**. If sparse found
three real planets ordinary had missed *plus* two phantom far-field disks, the
massive evidence gain from the three real planets easily paid the complexity
bill for the two phantoms, smuggling bogus planets into the ordinary map.
Stripping any planet whose leave-one-out $\Delta\chi^2$ is below **35** *before*
the Laplace gate closes the loophole: across 12 worlds at 1 thread (45 ms/path),
final recall jumped from 22.58 to 23.67 (6/6 synthetic worlds hitting 24/24),
explored RMSE at 128 paths dropped **28×**, and spurious planets fell **80%**
(3.75 to 0.75) in deterministic checks.

**Fuse the derivative pass, drop three dead states and fold triangles.** Every
Levenberg–Marquardt step used to evaluate gravity twice (field and Jacobian),
run a 5-state Kalman filter on thinned search paths, and reduce full dense
blocks by QR. Three exact shortcuts cut 60-path single-thread estimator CPU by
**27–30%** while keeping explored RMSE identical to **11 digits**:

- *Single-pass fused field + Jacobian* ([`window.rs`](../src/estimator/window.rs),
  [`fit.rs`](../src/estimator/fit.rs)): replace `libm::hypot` and three
  divisions with one division + `sqrt`, accumulate `(fx, fy, dxx, dxy, dyy)`
  in one 5-sum loop per planet, and derive $\partial a/\partial r = (3/r)a$
  once *after* summing the kernel weights. Line-search probes use an
  allocation-free `residual_norm_squared`.
- *2-state thinned Kalman* ([`noise.rs`](../src/estimator/noise.rs)): full
  paths carry three extra Kalman states to track correlated `f32` rounding
  between neighbouring ticks. Thinned search paths drop cross-row rounding
  terms, so those three states are **identically zero**. Specializing `Gains`
  to a 2-state `[f, f']` filter (and sharing process transitions across `x`
  and `y`) eliminates dead arithmetic.
- *Triangular-aware QR + tree-fold* ([`lm.rs`](../src/estimator/lm.rs)):
  workers emit only active interior/overlap/contact rows, fold blocks in place
  with a 4-column unrolled Householder kernel that skips the already-zero
  lower triangle, and tree-fold worker triangles together so the final serial
  pivoted QR only touches an $n \times n$ matrix. On capture 186 (120 paths,
  45 ms/path, 1 thread), p90 publication lag dropped **78%** (77.9 to 17.2 ms).

Even the humble dot product gets special treatment. One running sum
makes every addition wait for the previous one. [`lm.rs`](../src/estimator/lm.rs)
dispatches `dot`, `axpy`, `dot4` and `axpy4` at runtime to `x86_64` AVX2+FMA
or `aarch64` NEON FMA kernels — speeding up `eval` **1.068×** on Apple M4 and
**1.22×** on Jolly (`eval synth:7001:24`, 3.94 to 3.23 s, 11-digit identical
RMSE) — with a clean portable 8-accumulator fallback elsewhere. This freedom
to reorder sums is something the server-matching gravity loop deliberately
avoids.

**Don't try to delete rock-solid planets.** After a birth (or at the cap), the
ordinary estimator checks whether removing a weak planet improves evidence.
Profiling showed `Part::Deaths` was burning **38–40% of total estimator CPU**
running full joint refits to test deleting clearly real planets that explained
massive trajectory bends.

Two changes cut death overhead dramatically without missing real cleanups:

1. *$O(K)$ exact death screening* ([`fit.rs`](../src/estimator/fit.rs)):
   because gravity and whitening are linear, subtracting planet $i$'s whitened
   contribution from the full map residual gives the exact leave-one-out
   increase $\Delta\chi^2_i = \chi^2(\theta \setminus \{i\}) - \chi^2(\theta)$
   for all $K$ planets in **$O(K)$** passes instead of $O(K^2)$ — **4.1× to
   12.0× faster** (50.8 to 4.2 ms on capture 186).
2. *Prune hopeless death trials* ([`search.rs`](../src/estimator/search.rs)):
   live search tests only the single weakest planet (`death_trials = 1`) and
   skips any non-cap death refit whose $\Delta\chi^2 > 200$ (`DEATH_DELTA_CAP`).
   Four safety exceptions always bypass the cap: planets near minimum radius
   ($r \le 21$), overlapping planets, planets crossed by a surviving path, and
   cap removals. In a 685-trial trace, **46 of 46** genuinely accepted deaths
   passed this filter, while `Part::Deaths` CPU dropped **77.5%** at 1 thread
   (845.7 to 190.0 ms across 13 worlds), freeing enough time for real births to
   raise 60-path recall by +17 planets (246 to 263).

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

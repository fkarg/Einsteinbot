# Estimator and targeting model

This reference explains the physics, likelihood, incremental planet search, and shot selection. See the [runtime contracts](runtime-contracts.md) for implementation guarantees and [benchmarks](benchmarks.md) for measurements.

## Terms

These terms are also used in the benchmark report.

- **Path**: the positions of one shot, one per game tick (the server computes each tick in 25 substeps), from launch until it hits a player or a planet or leaves the battlefield (the playing field). Every player sees every shot, so all paths are data.
- **Map**: one set of planets. The server switches to a new map from time to time, usually without saying so. A **map boundary** is the moment the bot detects a switch; it then forgets everything about the old map.
- **End card**: the scoreboard shown when a round ends. The server stops moving shots then, so the bot stops firing.
- **Belief**: the bot's current estimate of the map, a list of planets with centre, radius, and mass. The estimator **publishes** as it fits new paths. Targeting aims with a published snapshot.
- **Row, residual**: each tick of a path gives one equation, a *row*, that compares the observed bend of the path with the bend the belief predicts there. The *residual* is observed minus predicted.
- **Unseen planets**: true planets the belief does not contain yet.
- **Fog of war**: where unseen planets could still be: per place, the chance that an unseen planet's centre lies within 100 units ([fog of war](benchmarks.md#estimator-fog-of-war)).
- **Birth, death**: the search adding a planet to the belief or removing one.
- **Evidence**: the score that decides how many planets the belief has: how well the map explains the rows, minus a penalty per planet ([section 4](#4-model-selection-how-many-planets)).
- **Cap**: the most planets the belief may hold: $N$ if you pass a known planet count with `--planets N`, otherwise 32.
- **Residual correction**: extra pull that targeting adds where observed paths bend in a way the belief does not explain yet ([section 6](#6-aiming-on-an-imperfect-map)).
- **Capture**: one map recording in SQLite with shared world events and per-bot decisions. Captures are numbered ("capture 55").
- **World**: one map used for measurement. *Live* worlds are captures of real games; *synthetic* worlds are generated maps with simulated shots. *Dev* worlds were used while tuning; *held-out* worlds were run once afterwards, to check that the tuning did not just fit the dev worlds.
- **Truth**: the real planets, known for synthetic worlds and for live games run with `sendplanets 1`. It only scores the bot, never feeds it.
- **Replay**: feeding recorded observations or decision snapshots to the bot offline. Determinism depends on the replay settings and whether wall-clock limits affect the work.
- **Recall, spurious**: recall counts true planets with an estimated planet within 2 units; spurious counts estimated planets with no true planet within 15 units.
- **True hit**: a replay flies the shot the bot chose on the true map; it is a true hit if it hits a player there.
- **$\chi^2$/row**: the sum of squared residuals, each divided by its modelled noise variance, per row. About 1 means the residuals look like the modelled noise; much more means the map or the noise model is wrong.
- **P-numbers** (P13, P15, ...): numbered project changes. Estimator changes have their measurements in [docs/estimator-experiments.md](estimator-experiments.md), the others in the [design log](brainstorms/2026-11-13-newtonwars-bot.md).

## Derivation

### 1. The physics model

The bot assumes the NewtonWars physics, taken from the source; the server does not disclose it. Planet $j$ has centre $c_j$, radius $r_j$ and mass $m_j = r_j^3/10$. A shot at position $p$ accelerates with

```math
a(p) = \sum_j m_j \frac{c_j - p}{\lVert c_j - p\rVert^3}.
```
The engine integrates with velocity Verlet at $n = 25$ substeps of length $h$ per tick. The protocol reports positions once per tick, as f32 (32-bit floats, so rounded). So the unknowns are the planet parameters $\theta = (x_j, y_j, r_j)_{j=1..K}$, with $c_j = (x_j, y_j)$, and their number $K$; everything else is fixed.

### 2. Rows: compare fields, not simulated paths

Velocity Verlet has the exact identity $x_{m+1} - 2x_m + x_{m-1} = h^2 a(x_m)$, where $x_m$ is the position after substep $m$. Tick $s$ ends at substep $ns$, so the reported tick position is $X_s = x_{ns}$. Summing the identity over one tick gives

```math
X_{s+1} - 2X_s + X_{s-1} = h^2 \sum_{\lvert i\rvert < n} \bigl(n - \lvert i\rvert\bigr)\, a\bigl(x_{ns+i}\bigr).
```
In words: the observed second difference of a tick equals a triangle-weighted sum of the field at the 49 substep positions $x_{ns+i}$ around it.

```text
weight n-|i|               25
                          /\
                        /    \
                      /        \
                    /            \
                1 /                \ 1
   substeps   x(ns-24) .... x(ns) .... x(ns+24)
   ticks    X(s-1)          X(s)           X(s+1)
```

Each such equation is one row. The server does not report the substep positions, so the bot estimates them with a cubic Hermite interpolant through the observed ticks and evaluates the right side on the belief's field there ([`src/estimator/window.rs`](../src/estimator/window.rs)). This has three useful consequences:

- A row depends only on the field within one tick of the path, so an error early in a path does not spread to later rows.
- The residual (left side minus right side) is a smooth function of $\theta$, and its derivatives (the Jacobian $J$) have closed forms.
- Every observed tick is data.

### 3. Likelihood: what the residuals really are

The *likelihood* says how probable the observed residuals are under a map. It needs a model of the residuals that even the true map would leave. A row residual has four parts, and the bot models each one ([`src/estimator/noise.rs`](../src/estimator/noise.rs)).

| Part | Cause | Model |
|---|---|---|
| Rounding | positions are f32 | uniform error per tick, sd $\mathrm{ulp}/\sqrt{12}$ (ulp: the spacing of f32 values at that coordinate); neighbouring rows share ticks, so this floor is correlated over a few neighbouring rows, and the bot accounts for that exactly |
| Interpolation | the Hermite interpolant is inexact near planets | per-row variance estimated from the observed ticks alone |
| Unseen planets | planets not found yet | a correlated Gaussian process along each path (below) |
| White excess | position noise beyond rounding | one sd for independent (white) noise per row, near zero on exact f32 captures |

The bot *whitens* the residuals: it transforms them so that their modelled noise is independent with unit variance, which makes $\chi^2$ a plain sum of squares. Without the interpolation term, the *true* map has a $\chi^2$/row of $10^3$ to $10^5$ on paths that pass close to a planet.

**Why unseen planets need a correlated model.** The field of unseen planets is smooth along a path, so its residuals are strongly correlated. With the bot's earlier likelihood (independent noise proportional to the observed acceleration), a map missing 4 planets had whitened residuals whose correlation between neighbouring rows (lag-1 autocorrelation) was 0.85-0.97 along each path, and $\chi^2$/row of $10^3$ to $2.7\times10^4$ (measured). Treating such rows as independent counts $N$ rows as $N$ votes. A series in which each value has correlation $\rho$ with the next (an AR(1) process) carries only about

```math
N_\text{eff} \approx N\,\frac{1-\rho}{1+\rho}
```
independent ones, about $N/19$ at $\rho = 0.9$. The overconfident likelihood then pays for almost any extra planet that soaks up the correlated residual, and the search grows spurious planets.

**The unseen-planet process.** Suppose the unseen planets are point masses scattered independently and uniformly (a Poisson field) over the region $U$ where an unseen planet's centre could still be: inside the battlefield, clear of the found planets and of every observed tick. Campbell's theorem (the variance of a sum over a Poisson field) then gives a field variance at distance $d$ from $U$ that falls as $1/d^2$, and by scaling the correlation length grows in proportion to $d$. So along each path, per axis, the bot models this *model error* as a Matérn-3/2 process in arc length: a smooth Gaussian process whose correlation at separation $t$ is $(1 + \sqrt{3}t/\ell)e^{-\sqrt{3}t/\ell}$. Its sd and correlation length $\ell$ at row centre $c$ are

```math
\mathrm{sd}(c) = s\,\frac{100}{\max(d_U(c), \rho_0)}, \qquad \ell(c) = l\,\frac{\max(d_U(c), \rho_0)}{100}, \qquad \rho_0 = \sqrt{\frac{\lvert U\rvert}{\pi N_u}}.
```
```text
 sd(c)                               ℓ(c)
   |________                           |                 /
   |        \    falls as 1/d          |   grows as d  /
   |         `.                        |             /
   |           `-.__                   |___________/
   |                ``--..___          |
   +--------+-----------------> d_U    +--------+-----------> d_U
           ρ0                                  ρ0
```

- $d_U(c)$ is the distance of row centre $c$ to $U$, and $\lvert U\rvert$ is the area of $U$.
- $N_u$ is the expected number of unseen planets (see below), so $\rho_0$ is the radius that holds one unseen planet on average.
- $s$ and $l$ are the sd and the correlation length at distance 100. They are estimated from the data (below).

The process stands only for the *distant* population: a single planet nearer than $\rho_0$ leaves a local signature that a planet birth must explain, not background noise.

<details>
<summary>How the noise scalars are estimated, and the calibration evidence</summary>

- **Estimating $s$, $l$ and the white sd** (the excess-noise row of the table). They maximize the probability of the residuals given these scalars, times a weak log-normal prior on the scalars (a type-II maximum a posteriori estimate). The residuals are *prequential*: each of the last 8 paths' residuals against the map as it was just before that path was fitted. A new path is fitted under scalars estimated from earlier paths only, so its own signature cannot be absorbed as noise.
- **Exact whitening in linear time.** The rounding floor and the process form one linear-Gaussian state-space model (a linear recursion along the path) per path and axis. A Kalman filter therefore whitens residuals and Jacobian columns exactly in $O(\text{rows})$, with gains that do not depend on the data.
- **Calibration with maps held fixed** (2 synthetic worlds and 1 live capture, 32 paths). True maps give $\chi^2$/row 0.82-0.84 and lag-1 autocorrelation about -0.07. Maps missing 4 planets give 0.89-0.98 and -0.01 to 0.26, scored on rows farther than $\rho_0$ from a missing planet (nearer rows are left to births). Adding the $\rho_0$ cutoff raised recall after 8 paths on the dev worlds from 62 to 103 (P13 in [`docs/estimator-experiments.md`](estimator-experiments.md)).
- **Expected unseen count $N_u$.** It is $N - K$ when the planet count $N$ is given (`--planets`). Otherwise it is the mean of $N - K$ under a prior on $N$: a Gaussian on the integers with centre 24 (the NewtonWars default count) and sd 4, conditioned on $N \ge K$. That prior is a choice, not calibrated.

</details>

### 4. Model selection: how many planets

A map with $K$ planets is scored by its evidence $Z_K$: the probability of the rows under $K$ planets, averaged over all planet parameters under their prior. The Laplace approximation computes it from the best fit $\hat\theta$ and the curvature there ([`src/estimator/fit.rs`](../src/estimator/fit.rs)):

```math
\log Z_K \approx \underbrace{-\tfrac12 \chi^2(\hat\theta)}_{\text{fit}} \;\underbrace{-\;\tfrac12 \log\det\!\big(I + S^{1/2} J^\top J\, S^{1/2}\big)}_{\text{Occam factor}} \;\underbrace{-\;K \ln 20}_{\text{prior odds}}.
```
- $\chi^2(\hat\theta)$ is the whitened sum of squared residuals at the best fit, and $J$ the whitened Jacobian there.
- $S$ is the covariance of a Gaussian prior on the parameters, as wide as a uniform prior over the battlefield and radii 20-40; $I$ is the identity.
- The Occam factor makes a planet pay for the prior volume it gives up: the more tightly the data pin a planet down, the more it costs.
- The $1/20$ prior odds per planet are a heuristic. A Poisson(24) prior on the count instead made weakly constrained planets free and grew five planets in a corner of a test world without planets.

The noise scalars are computed once from the estimator's current map and held fixed while maps are compared. Every compared map then has the same noise log-determinant, so evidence differences need only $\chi^2$ and the Occam factor. The evidence ranks maps; it is not a calibrated probability.

### 5. Search and solver

A planet is born only from path data ([`src/estimator/search.rs`](../src/estimator/search.rs)). One birth works like this:

1. **Seed.** Place a candidate where the unexplained mean acceleration of the rows is most significant. The residual points at the missing mass, and $|a| = m/d^2$ gives its distance for a few trial radii.
2. **Fit alone.** Fit the candidate against what the current planets leave unexplained.
3. **Refit jointly.** Refit the best seeds together with all planets.
4. **Adopt on evidence.** Keep the best one if the evidence rises.
5. **Death trial.** Drop a weak planet, refit, and compare.

A shot that ends on a planet's surface is evidence that a surface is there, within one substep of travel. It never creates a planet, and a contact that no found planet explains costs the same bounded amount for every map, so it neither drags nor repels planets. An observed tick inside a planet disk is penalized.

Maps obey the geometry of the NewtonWars map generator (`initPlanets`). Every centre lies at least its radius inside the battlefield, and no two planets touch. The fit enforces the first and penalizes any overlap; it never steps to, and the search never keeps, an overlap of 5 units or more (the 5 units allow for estimation error).

**Scheduling.** The search is resumable. For each new path:

```mermaid
sequenceDiagram
    participant G as Game
    participant E as Estimator
    participant T as Targeting
    G->>E: completed path
    E->>E: local refit of planets within 100 units
    E->>T: publish map at once
    loop up to 6 slices of 300 evaluations, 250 ms ceiling each
        E->>E: continue pending births and deaths
    end
    E->>E: full-row refit of the published map
    E->>T: publish map with covariance
```

- One *evaluation* computes the residuals for one trial map. Evaluation counts, not wall time, bound the work, so a replay is deterministic unless a 250 ms ceiling cuts a slice.
- The search fits *thinned* rows: at most 1000, two per 14-unit cell. The *full-row refit* (also called the *polish*) refits the published map on all rows and also gives the parameter covariance, the belief's uncertainty.

**Solver.** Every fit is Levenberg-Marquardt, the standard method for nonlinear least squares, in logistic coordinates that keep each centre and radius in its allowed range. It is a port of Moré's MINPACK trust region ([`src/estimator/lm.rs`](../src/estimator/lm.rs)) whose QR factorization of the whitened Jacobian $J$ is computed in parallel, one block of paths at a time. That gives the same pivoted QR as the dense method, without forming $J$ in one piece or the normal equations $J^\top J$ (P12b in [`docs/estimator-experiments.md`](estimator-experiments.md)).

### 6. Aiming on an imperfect map

**Residual correction.** While the map is incomplete, the model-error process of section 3 is not just noise. Given a path's residuals, a Kalman filter (forward) plus a Rauch-Tung-Striebel smoother (backward) gives the exact posterior mean of the unexplained field along that path ([`src/estimator/residual.rs`](../src/estimator/residual.rs)). Targeting adds that correction to the planet field near observed paths. Spreading it off the paths (Matérn-3/2 decay at the correlation length $\ell$ on a 15-unit grid, zero near planets) is a heuristic, not a 2-D posterior. When the largest process sd, $100s/\max(\rho_0, 20)$, is below $2\times10^{-4}$ (about one unit of drift over 100 ticks), as on a complete map, the correction is neither built nor applied.

**Shot search** ([`src/strategy.rs`](../src/strategy.rs)). The bot considers every integer launch speed that its energy and the server's speed limit allow, at angles in 8–12° steps refined to 1°. Once the map has planets and at least 96 fitted paths, two-tick RK4 ranks those launch controls. The bot checks eight controls with the server's 25 Verlet substeps per tick, expanding to 32 if needed. The exact search handles maps below the threshold and decisions with no usable short-listed hit. Predicted hits rank by

```math
\text{score} = \text{flight ticks} + 5 \times \text{predicted miss distance},
```
then by lower speed, which costs less energy.

**Why short flights win.** Map error grows along the path. On capture 55, the bot's shots replayed on the true map hit in:

| flight time (ticks) | true hits |
|---|---|
| under 30 | 5 of 7 |
| 30-60 | 9 of 17 |
| 60-100 | 3 of 20 |
| 100 or more | 1 of 32 |

**Doomed targets** ([`src/in_flight.rs`](../src/in_flight.rs)). Every shot in flight, from every player, is simulated on the current map to predict who dies and when. Each prediction comes true with a chance that falls with its flight time (P24, measured on 1,265 predictions: 0.72 under 40 ticks, then 0.57, 0.37, 0.25, 0.10, and 0.05 beyond 120). A predicted hit is skipped if any in-flight shot is predicted to kill its victim before our shot lands (threshold 0.04, below every chance). If our shot lands first, it still counts. Skipping only the likelier kills (threshold 0.15 on the measured chances) lost hits in replays, so the threshold acts as a decision rule, not as a calibrated probability.

**Waiting.** Without a predicted hit the bot waits until it has 15 energy rather than spend small shots that almost never hit. By default it waits for the estimator to catch up and for 300 ms of map quiet, with a 500 ms deadline. The experimental `--staged-map-wait` switches to a 150 ms deadline at 96 fitted paths and skips map waiting at 192. The bot aims with the same published belief that sets its wait tier. See [runtime options](usage.md#targeting).

### 7. Map changes and round ends

At a new map the server moves every player in one step. The bot treats these as a map boundary ([`src/map_change.rs`](../src/map_change.rs)):

- an uninterrupted run of player-position messages that moves every known player (at least two);
- a lone player's move, unless a shot just ended at its old position (a self-kill);
- any later `Planets` message (the true planets, sent only with `sendplanets 1`).

At a boundary it resets its map and shot history and starts a new capture.

During the end card no shot finishes. So once at least 3 shots have begun and none of anyone's shots has finished for 1.5 s, the bot stops sending shot commands.

More detail on the estimator, targeting and their settings is in [docs/usage.md](usage.md#how-the-estimator-and-targeting-behave-at-run-time).

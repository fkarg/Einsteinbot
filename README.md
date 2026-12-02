# Einsteinbot

Einsteinbot is a Rust bot for [NewtonWars](https://github.com/Draradech/NewtonWars), a multiplayer game where you shoot through a field of planets whose gravity bends every shot. The server never tells the bot where the planets are. The bot works out the planets from the paths of every shot it sees, keeps one best-estimate map, and aims by simulating candidate shots on that map.

![Map inspector: the bot's gravity belief on live capture 57, every path of the map coloured by outcome, one glyph per true planet](docs/images/viewer-57-latest.jpg)
*The bot's estimated gravity field after 363 shot paths on one map of a recorded game (capture 57, four bots): 19 of 24 planets found, 5 missing, 1 extra estimate. Paths are coloured by outcome (red: hit a player, orange: hit a planet, white: left the field).*

## Quick start

You need a Rust toolchain and the NewtonWars source checked out next to this repository at `../NewtonWars`.

1. **Start a local server** (build then start, skip this if one is already running on port 3490):

   ```sh
   cd ../NewtonWars
   ./build-<system>.sh
   ./nw <optional parameters>
   ```

   `sendplanets 1` makes the server disclose the true planets. The bot never uses them to fit its map; the tools use them to score it.

2. **Run the bot** (it aims by default):

   ```sh
   cargo run                     # one bot
   cargo run -- --clients 3      # three bots on one local server
   ```

   The default server is `localhost:3490`. Use `--host` and `--port` to connect elsewhere, or run `cargo run -- --help` for available options. The bot records gameplay and decisions to `einsteinbot.sqlite3`. Press Ctrl+C once to stop and print a per-map report.

3. **Inspect what it believed**:

   ```sh
   cargo run --bin map_viewer -- --db-path einsteinbot.sqlite3
   ```

   Then open <http://127.0.0.1:8765>.

All options, the recording format and the offline tools are in [docs/usage.md](docs/usage.md). The inspector is documented in [docs/map-inspector.md](docs/map-inspector.md).

## Terms

The rest of this README uses these words in a fixed sense.

- **Path**: the positions of one shot, one per game tick (the server computes each tick in 25 substeps), from launch until it hits a player or a planet or leaves the battlefield (the playing field). Every player sees every shot, so all paths are data.
- **Map**: one set of planets. The server switches to a new map from time to time, usually without saying so. A **map boundary** is the moment the bot detects a switch; it then forgets everything about the old map.
- **End card**: the scoreboard shown when a round ends. The server stops moving shots then, so the bot stops firing.
- **Belief**: the bot's current estimate of the map, one list of planets (centre and radius). The estimator **publishes** as it fits new paths. Targeting aims with a published snapshot.
- **Row, residual**: each tick of a path gives one equation, a *row*, that compares the observed bend of the path with the bend the belief predicts there. The *residual* is observed minus predicted.
- **Unseen planets**: true planets the belief does not contain yet.
- **Fog of war**: where unseen planets could still be: per place, the chance that an unseen planet's centre lies within 100 units ([fog of war](#estimator-fog-of-war)).
- **Birth, death**: the search adding a planet to the belief or removing one.
- **Evidence**: the score that decides how many planets the belief has: how well the map explains the rows, minus a penalty per planet ([section 4](#4-model-selection-how-many-planets)).
- **Cap**: the most planets the belief may hold: $N$ if you pass a known planet count with `--planets N`, otherwise 32.
- **Residual correction**: extra pull that targeting adds where observed paths bend in a way the belief does not explain yet ([section 6](#6-aiming-on-an-imperfect-map)).
- **Capture**: a recording (SQLite file) of one map as one bot saw it: positions, paths, the bot's decisions. Captures are numbered ("capture 55").
- **World**: one map used for measurement. *Live* worlds are captures of real games; *synthetic* worlds are generated maps with simulated shots. *Dev* worlds were used while tuning; *held-out* worlds were run once afterwards, to check that the tuning did not just fit the dev worlds.
- **Truth**: the real planets, known for synthetic worlds and for live games run with `sendplanets 1`. It only scores the bot, never feeds it.
- **Replay**: feeding a capture to the bot offline; deterministic.
- **Recall, spurious**: recall counts true planets with an estimated planet within 2 units; spurious counts estimated planets with no true planet within 15 units.
- **True hit**: a replay flies the shot the bot chose on the true map; it is a true hit if it hits a player there.
- **$\chi^2$/row**: the sum of squared residuals, each divided by its modelled noise variance, per row. About 1 means the residuals look like the modelled noise; much more means the map or the noise model is wrong.
- **P-numbers** (P13, P15, ...): numbered project changes. Estimator changes have their measurements in [docs/estimator-experiments.md](docs/estimator-experiments.md), the others in the [design log](docs/brainstorms/2026-11-13-newtonwars-bot.md).

## How it works

### Overview

```mermaid
flowchart LR
    A[Observed shot paths] --> B[Curvature rows<br/>one per tick]
    B --> C[Likelihood<br/>rounding + interpolation<br/>+ unseen planets]
    C --> D[Planet search<br/>births and deaths<br/>ranked by evidence]
    D --> E[Belief: one map<br/>plus residual correction]
    E --> F[Simulate candidate shots]
    F --> G[Fire the best predicted hit]
    G -. new path .-> A
```

1. **Watch the shots.** Every shot by every player is reported as a list of positions, one per game tick. A shot bends towards each planet, so its path carries information about the planets near it.
2. **Read the curvature.** At each tick the bot measures how much the path bends. That bend is the gravity at that point, up to known factors. Each tick becomes one equation, called a *row*. The bot never has to simulate a whole shot to fit the map.
3. **Say how wrong a row can be.** A row can be off for three reasons: the positions are rounded, the bot has to interpolate the substep positions the server does not report, and unseen planets still pull on the shot. The bot models all three. The last one matters most: without it, the search invents planets to soak up the pull of distant ones.
4. **Search for planets.** The bot adds a planet where the rows point to missing mass, removes one that no longer earns its place, and keeps a change only if it raises the evidence. Background search runs in resumable *slices*. The estimator fits newly received paths first and can publish once for a batch of up to eight queued events. [Estimator runtime](docs/usage.md#estimator)
5. **Aim on the belief.** The bot simulates every shot it may fire (angle and speed, within its energy) on its current map, plus the residual correction. It prefers short flights, because map errors grow along a path, and it skips targets that someone else's shot already in flight will kill first.
6. **Notice new maps.** The server starts a new map without saying so. The bot recognises the moment when every player is moved at once, and starts a fresh map.

### The smart parts, in brief

Each item says what the bot does, why it helps, and what it measured. The math behind each is in the next section.

| | What it does | Why it helps | Measured |
|---|---|---|---|
| **Reads gravity from curvature** | Turns each tick of every observed shot (anyone's) into an exact equation for the local gravity, instead of simulating whole shots. | Exact, cheap, and every shot in the game becomes data. | True map fits the rows to rounding noise ($\chi^2$/row ≈ 0.9 on 5,886 live paths). |
| **Knows what it doesn't know** | Treats the pull of planets it has not found yet as a smooth, correlated error along each path, sized by how far away an unseen planet could be. | Without it, the fit counts one systematic error as thousands of independent clues and invents phantom planets. | Spurious planets after 8 paths, summed over 14 dev worlds: 79 → 1. |
| **Learns its own noise level honestly** | Sizes that error from how badly the current map *predicts* each new path before fitting it. | Fitted residuals understate the error; predictions don't. The error shrinks by itself as the map completes. | Residuals look like noise again ($\chi^2$/row ≈ 1, correlation of neighbouring residuals ≈ 0 instead of 0.85-0.97). |
| **Fits new paths first** | Pauses background planet search when paths arrive, fits them, and publishes the updated map. | Targeting can keep using a published belief while the estimator works. | Median 30–49 ms from a path to a belief that includes it, at 9 paths/s on a busy 10-core machine (98–118 ms before paths could interrupt search slices). One live game found all 24 planets after 128 paths (14 s). |
| **Pays for every extra planet** | Adds or removes a planet only when the evidence rises, which includes a penalty per planet. | Planets come from evidence, not from the search's appetite. | Same recall as before at the end of a map, with fewer spurious planets. |
| **Only proposes possible maps** | Never lets two estimated planets overlap or a planet cross the edge, exactly as the server's map generator requires. | A planet the generator could not produce is wrong by construction; it was splitting one real planet into three. | The split is gone; the default cap rose to 32 without new spurious planets; CPU on one capture 476 s → 39 s. |
| **Notices when its planet cap is too low** | When the map is at its planet cap (`--planets N`, else 32) and the unexplained pull along the paths is still planet-sized, it warns that the map may have more planets than that (in the report printed on Ctrl+C, the live terminal view and the inspector). It never raises the cap itself. | A wrong `--planets` silently costs the missing planets; the warning tells you to raise it. | Raised in 26 of 26 replays whose cap was 1-4 below the true count, a median of 2 paths after reaching the cap; never in 20 replays with the right count at the cap. |
| **Can learn the planet count** (opt-in, `--learn-planets`) | Starts at 24 (or at `--planets N`) and adjusts by one: up when the count-limit warning fires, down when the map looks complete below the count and the missing planets would all have to hide where no shot has been. The learned count and a prior on it carry over to the next maps; the prior narrows by one per full map (`--no-carry-planets` turns this off). | A server's count is fixed but never sent; the bot finds it without `--planets`. | Count too high: lowered in 30 of 33 replays. Started at 26 on 15 held-out 24-planet maps: reached 24 in 14. 26-planet worlds started at 24: reached 26 in 6 of 7 (one stopped at 27). |
| **Maps its own ignorance** (fog of war) | For every place, the chance that a planet it has not found yet lies within 100 units, from a posterior on how many planets are still unseen and where paths would still have missed them. Where every planet is accounted for, the fog is gone, even where no shot flew. | Shows where the map can still surprise a shot, and what each path taught (bits). | Held out on 15 recorded maps: predicted 0.15 / 0.25 / 0.31, observed 0.14 / 0.25 / 0.30 (reliability bins). |
| **Aims with what it can't explain yet** | Adds the still-unexplained pull seen along observed paths to its shot simulation; switches off once the map is complete. | Early in a map, paths near earlier shots are bent by planets the map lacks. | +5 to +32 true hits per replayed game, almost all early in the map. |
| **Prefers short shots** | Ranks predicted hits by flight time first, miss distance second. | Map errors grow along a path; long shots rarely hit. | The ranking alone: true hits 15 → 23, 49 → 61, 22 → 46 on replayed games. |
| **Doesn't shoot the doomed** | Simulates every shot in flight (all players, its own included) and skips targets that will die before its shot lands, unless its shot wins the race. | In busy games many shots hit where a player *was*. | Capture 58: true hits 252 → 315, wasted hits 112 → 62. |
| **Hunts the leader** | Reconstructs each round's scoreboard from the kills it sees and treats a hit on the round leader, who carries a one-point bounty, as worth two kills. | The server never sends the score to bots, but a kill on the leader scores double. | Replays: points 1,140 → 1,165 (captures 53, 55-68) and 250 → 262 held out (69-71). |
| **Never trips the byte limit** | Mirrors the server's per-connection allowance (512 bytes, one byte per three server steps) from the step rate it measures, sends the velocity only when it changes, keeps a 96-byte reserve that only predicted hits may spend, and defers a command rather than overrun. | A remote server does not drop excess input: it disconnects the bot and blocks its address for about 10 s. Loopback is exempt, so local games never showed this. | Server refill measured from a LAN address on jolly: 19.9 bytes/s at 60 steps/s. Recorded bots send 4.5-7 bytes/s (10 at most per session). In a 50-minute closed loop from non-exempt addresses (44 maps) no bot was disconnected, nothing was deferred and the allowance never fell below 506 of 512 bytes; kills were unchanged against the old limiter (-0.36 ± 0.61 per map). |

### The math, step by step

#### 1. The physics model

The bot assumes the NewtonWars physics, taken from the source; the server does not disclose it. Planet $j$ has centre $c_j$, radius $r_j$ and mass $m_j = r_j^3/10$. A shot at position $p$ accelerates with

```math
a(p) = \sum_j m_j \frac{c_j - p}{\lVert c_j - p\rVert^3}.
```
The engine integrates with velocity Verlet at $n = 25$ substeps of length $h$ per tick. The protocol reports positions once per tick, as f32 (32-bit floats, so rounded). So the unknowns are the planet parameters $\theta = (x_j, y_j, r_j)_{j=1..K}$, with $c_j = (x_j, y_j)$, and their number $K$; everything else is fixed.

#### 2. Rows: compare fields, not simulated paths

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

Each such equation is one row. The server does not report the substep positions, so the bot estimates them with a cubic Hermite interpolant through the observed ticks and evaluates the right side on the belief's field there ([`src/estimator/window.rs`](src/estimator/window.rs)). This has three useful consequences:

- A row depends only on the field within one tick of the path, so an error early in a path does not spread to later rows.
- The residual (left side minus right side) is a smooth function of $\theta$, and its derivatives (the Jacobian $J$) have closed forms.
- Every observed tick is data.

#### 3. Likelihood: what the residuals really are

The *likelihood* says how probable the observed residuals are under a map. It needs a model of the residuals that even the true map would leave. A row residual has four parts, and the bot models each one ([`src/estimator/noise.rs`](src/estimator/noise.rs)).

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
- **Calibration with maps held fixed** (2 synthetic worlds and 1 live capture, 32 paths). True maps give $\chi^2$/row 0.82-0.84 and lag-1 autocorrelation about -0.07. Maps missing 4 planets give 0.89-0.98 and -0.01 to 0.26, scored on rows farther than $\rho_0$ from a missing planet (nearer rows are left to births). Adding the $\rho_0$ cutoff raised recall after 8 paths on the dev worlds from 62 to 103 (P13 in [`docs/estimator-experiments.md`](docs/estimator-experiments.md)).
- **Expected unseen count $N_u$.** It is $N - K$ when the planet count $N$ is given (`--planets`). Otherwise it is the mean of $N - K$ under a prior on $N$: a Gaussian on the integers with centre 24 (the NewtonWars default count) and sd 4, conditioned on $N \ge K$. That prior is a choice, not calibrated.

</details>

#### 4. Model selection: how many planets

A map with $K$ planets is scored by its evidence $Z_K$: the probability of the rows under $K$ planets, averaged over all planet parameters under their prior. The Laplace approximation computes it from the best fit $\hat\theta$ and the curvature there ([`src/estimator/fit.rs`](src/estimator/fit.rs)):

```math
\log Z_K \approx \underbrace{-\tfrac12 \chi^2(\hat\theta)}_{\text{fit}} \;\underbrace{-\;\tfrac12 \log\det\!\big(I + S^{1/2} J^\top J\, S^{1/2}\big)}_{\text{Occam factor}} \;\underbrace{-\;K \ln 20}_{\text{prior odds}}.
```
- $\chi^2(\hat\theta)$ is the whitened sum of squared residuals at the best fit, and $J$ the whitened Jacobian there.
- $S$ is the covariance of a Gaussian prior on the parameters, as wide as a uniform prior over the battlefield and radii 20-40; $I$ is the identity.
- The Occam factor makes a planet pay for the prior volume it gives up: the more tightly the data pin a planet down, the more it costs.
- The $1/20$ prior odds per planet are a heuristic. A Poisson(24) prior on the count instead made weakly constrained planets free and grew five planets in a corner of a test world without planets.

The noise scalars are computed once from the estimator's current map and held fixed while maps are compared. Every compared map then has the same noise log-determinant, so evidence differences need only $\chi^2$ and the Occam factor. The evidence ranks maps; it is not a calibrated probability.

#### 5. Search and solver

A planet is born only from path data ([`src/estimator/search.rs`](src/estimator/search.rs)). One birth works like this:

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

**Solver.** Every fit is Levenberg-Marquardt, the standard method for nonlinear least squares, in logistic coordinates that keep each centre and radius in its allowed range. It is a port of Moré's MINPACK trust region ([`src/estimator/lm.rs`](src/estimator/lm.rs)) whose QR factorization of the whitened Jacobian $J$ is computed in parallel, one block of paths at a time. That gives the same pivoted QR as the dense method, without forming $J$ in one piece or the normal equations $J^\top J$ (P12b in [`docs/estimator-experiments.md`](docs/estimator-experiments.md)).

#### 6. Aiming on an imperfect map

**Residual correction.** While the map is incomplete, the model-error process of section 3 is not just noise. Given a path's residuals, a Kalman filter (forward) plus a Rauch-Tung-Striebel smoother (backward) gives the exact posterior mean of the unexplained field along that path ([`src/estimator/residual.rs`](src/estimator/residual.rs)). Targeting adds that correction to the planet field near observed paths. Spreading it off the paths (Matérn-3/2 decay at the correlation length $\ell$ on a 15-unit grid, zero near planets) is a heuristic, not a 2-D posterior. When the largest process sd, $100s/\max(\rho_0, 20)$, is below $2\times10^{-4}$ (about one unit of drift over 100 ticks), as on a complete map, the correction is neither built nor applied.

**Shot search** ([`src/strategy.rs`](src/strategy.rs)). The bot considers every integer launch speed that its energy and the server's speed limit allow, at angles in 8–12° steps refined to 1°. Once the map has planets and at least 96 fitted paths, two-tick RK4 ranks those launch controls. The bot checks eight controls with the server's 25 Verlet substeps per tick, expanding to 32 if needed. The exact search handles maps below the threshold and decisions with no usable short-listed hit. Predicted hits rank by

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

**Doomed targets** ([`src/in_flight.rs`](src/in_flight.rs)). Every shot in flight, from every player, is simulated on the current map to predict who dies and when. Each prediction comes true with a chance that falls with its flight time (P24, measured on 1,265 predictions: 0.72 under 40 ticks, then 0.57, 0.37, 0.25, 0.10, and 0.05 beyond 120). A predicted hit is skipped if any in-flight shot is predicted to kill its victim before our shot lands (threshold 0.04, below every chance). If our shot lands first, it still counts. Skipping only the likelier kills (threshold 0.15 on the measured chances) lost hits in replays, so the threshold acts as a decision rule, not as a calibrated probability.

**Waiting.** Without a predicted hit the bot waits until it has 15 energy rather than spend small shots that almost never hit. By default it waits for the estimator to catch up and for 300 ms of map quiet, with a 500 ms deadline. The experimental `--staged-map-wait` switches to a 150 ms deadline at 96 fitted paths and skips map waiting at 192. The bot aims with the same published belief that sets its wait tier. See [runtime options](docs/usage.md#targeting).

#### 7. Map changes and round ends

At a new map the server moves every player in one step. The bot treats these as a map boundary ([`src/map_change.rs`](src/map_change.rs)):

- an uninterrupted run of player-position messages that moves every known player (at least two);
- a lone player's move, unless a shot just ended at its old position (a self-kill);
- any later `Planets` message (the true planets, sent only with `sendplanets 1`).

At a boundary it resets its map and shot history and starts a new capture.

During the end card no shot finishes. So once at least 3 shots have begun and none of anyone's shots has finished for 1.5 s, the bot stops sending shot commands.

More detail on the estimator, targeting and their settings is in [docs/usage.md](docs/usage.md#how-the-estimator-and-targeting-behave-at-run-time).

## How well it works

**Provenance.** Numbers as of 2026-11-27, main at 58abdf9; the fog of war and P24 rows as of 2026-11-28 (branches p26, p24). Each item names the change (P-number) it measured. They come from the experiment logs in [`docs/estimator-experiments.md`](docs/estimator-experiments.md) and the landing notes in [`docs/brainstorms/2026-11-13-newtonwars-bot.md`](docs/brainstorms/2026-11-13-newtonwars-bot.md).

**How to read them.**

- Unless stated otherwise each cell is **one run**.
- Recall, spurious, true hits, worlds and truth are as defined in [Terms](#terms).
- Captures 54 (second map) and 55 are the same game seen from two connections, so they count as one independent game.

### Estimator: planets found

P13 (the likelihood of section 3) against the previous estimator (commit 16adc7f, noise proportional to the observed acceleration). Deterministic replays with default settings. Totals over 14 dev worlds (8 synthetic, 6 live captures) and, once, over 13 held-out worlds (8 synthetic, 5 live). Cells are recall / spurious.

| set | 8 paths | 16 paths | 32 paths | 60 paths | CPU |
|---|---|---|---|---|---|
| dev, before | 41 / 79 | 229 / 50 | 296 / 17 | 313 / 8 | 2726 s |
| dev, P13 | 104 / 1 | 179 / 1 | 276 / 3 | 321 / 4 | 592 s |
| held-out, before | 30 / 65 | 173 / 49 | 246 / 19 | 272 / 7 | 3221 s |
| held-out, P13 | 97 / 1 | 159 / 0 | 238 / 0 | 283 / 2 | 466 s |

- Spurious planets almost disappear and CPU falls 4.6-6.9 times.
- Recall is much higher at 8 paths and equal or higher at 60, but lower at 16-32 paths (see limitations).
- Later changes, one run each on the dev set: the white excess-noise term moved 32-path recall 276 → 283. Fixes after code review gave 60-path recall 321 with 6 spurious, CPU 716 s on a shared machine.
- The parallel QR solver of section 5 (P12b) kept the maps (dev recall at 60 paths 300 vs 299 in its own baseline run) and cut CPU 711 → 301 s.

![Belief error layer: magnitude of the difference between the estimated and the true gravity field](docs/images/viewer-57-error.jpg)
*Belief error on capture 57: where the estimated field differs from the truth. The missing planets dominate it.*

### Estimator: keeping up in real time

Capture 55, first map, replayed at its recorded rate of one path every 110 ms (about 9 paths/s, 545 paths, 10 threads on a Mac):

| | result |
|---|---|
| P13 | all 24 planets within 2 units after 128 paths (14 s), none spurious |
| previous estimator | 18 planets (16 within 2 units) after all 545 paths, because it fell behind |

Publish lag is the time from a path's arrival to the publication of a belief that includes it. P18 made the per-path work faster. Two runs each:

| | median | 90th percentile | worst |
|---|---|---|---|
| before P18 | 99-101 ms | 183-184 ms | 462-600 ms |
| after P18 | 62-71 ms | 134-142 ms | 216-317 ms |
| P18 build, jolly quiet | 61-70 ms | 175-176 ms | 278-293 ms |
| slices and refit pre-empted, no refit guard, jolly quiet | 30-31 ms | 81-93 ms | 148-164 ms |
| main f42a6e7, jolly busy | 98-118 ms | 236-266 ms | 386-476 ms |
| fixes branch (pre-emption, refit guard, folded evidence), jolly busy | 30-49 ms | 97-122 ms | 278-296 ms |
| main 72af23e, jolly at load 57-70 | 66-91 ms | 233-293 ms | 359-712 ms |
| P29 resumable full-row refit, jolly at load 57-70 | 61-76 ms | 244-281 ms | 402-862 ms |

At most 1-2 paths are queued with the fixes (3-4 on main when busy). Capture 55 is one game. The first two rows are the Mac; the rest are jolly pinned to 10 cores, "quiet" with nothing else running, "busy" at load average 29-36 from other work (three alternating runs each); compare rows on the same machine and load only. With pre-emption a path that arrives during a search slice or the full-row refit no longer waits for it. Pre-emption alone starved the full-row refit (and with it the covariance and the count-limit check) for up to 300 paths; the guard runs a refit uninterrupted once 8 paths have passed without one (10-15 paths between refits in the busy runs), which costs some of the worst-lag gain. Recall was unchanged at 16, 64, 128, 256 and 545 paths. P29 made the full-row refit resumable. Before, a cut refit was dropped and redone. Now it continues where it stopped. In the last two rows (a tournament was running on jolly), the refit evaluations thrown away fell from 14-60% to 0-1.2%. Estimator CPU per path fell from 216-247 ms to 180-220 ms. Lag is unchanged within the noise at that load.

### Estimator: planet count

On real games the default count prior (24 ± 4) and a known fixed count give the same maps within noise. The bot also warns when the map may hold more planets than its cap, and `--learn-planets` adjusts the count across maps. Details and numbers: [planet count](docs/estimator-experiments.md#planet-count-in-the-readme-until-2026-11-28).

### Estimator: fog of war

The fog (P26) spreads the unseen planets over the places where paths would still have missed them: a possible centre $d$ units from the nearest observed tick is missed with probability $P_\text{miss}(d)$, a logistic fitted to how often true planets were still missing from recorded beliefs at that distance (it includes the estimator's own search lag). How many are unseen comes from a posterior on the total count $N$: the count prior times $\binom{N}{K} f^{N-K}$ for $K$ found, with $f$ the average miss probability raised to the power 1.5 (paths bend toward planets and end on them, so space no path visited holds fewer planets than its share). The fog at a place is $1 - \mathrm{E}[(1 - \pi_{100})^{N-K}]$, $\pi_{100}$ being one unseen planet's chance to lie within 100 units. It is a heuristic with measured calibration, not a derived posterior.

Calibration against truth on recorded beliefs (cells of a 15-unit grid off every planet; a cell counts as "observed" when a truth planet missing from the belief has its centre within 100 units). Design: captures 58 (four maps), 60, 67 and 69, 45 decisions; held out: 15 other recorded maps (captures 53, 55-57, 59, 61-64, 66, 68, 70, 71, 73, 76), 103 decisions, run once:

| set | predicted / observed, by bin | Brier (climatology) | unseen count: bias, 90% interval coverage |
|---|---|---|---|
| design | 0.02/0.01, 0.15/0.12, 0.25/0.25, 0.31/0.34 | 0.0675 (0.0806) | -0.06, 0.98 |
| held out | 0.02/0.03, 0.15/0.14, 0.25/0.25, 0.31/0.30 | 0.0677 (0.0759) | -0.94, 0.86 |

The exponent 1.5 was chosen on the design set; held out, the prior alone (no coverage evidence) had a better log score for the unseen count (-2.14 against -2.31) but worse fog reliability (Brier 0.0706). The pull of the unseen planets (root mean square, for hover) covers the missing planets' true field within twice its value on 93% of held-out cells but only 67% within 100 units of a missing planet: their pull is heavy-tailed. Details: [P26 results](docs/estimator-experiments.md#p26-results).

### Targeting

Measured by replaying each recorded decision with the belief the bot had at that moment, then flying the chosen shot on the true map.

| change | what | true hits, before → after | independent games |
|---|---|---|---|
| P15 | rank hits by flight time, wait for energy, 500 ms map wait | 15 → 37 (capture 53), 49 → 91 (54), 22 → 47 (55); hits per 100 energy 11-48% higher | 2 |
| P17 | residual correction | 79 → 84, 143 → 153, 97 → 104, 42 → 47, 109 → 141 on five recorded maps of captures 53-57, with the estimator's work finished before each decision | 4 |
| P20 | skip targets predicted to die first (in-flight shots of all players) | 87 → 93 (53), 95 → 104 (55), 44 → 47 (56), 76 → 78 (57), 252 → 315 (58, four maps; wasted hits 112 → 62, hits per 100 energy 5.1 → 6.1) | 5 |
| P24 | value the round leader's bounty in the hit ranking | points (kills weighted by the inferred bounty) 1,140 → 1,165 and true hits 995 → 985 on captures 53 and 55-68; held out 69-71: points 250 → 262, hits 205 → 208 | 18 maps (54 skipped as a duplicate), 3 more held out |

Caveats:

- P15's ranking was picked among about 9 variants on the same captures, so selection bias is possible.
- P17's gain is almost all in the first half of each map. Counting repeated hits on the same victim position once, it is small but in the same direction. It costs 2-6% estimator time and about 10 ms per decision. Its spreading off the paths was designed on the same captures.
- P20's 0.15 threshold was chosen on the same captures; its kill chances were overconfident beyond 60 ticks of flight (P24 recalibrated them and kept P20's behaviour with a 0.04 threshold). Each decision is replayed separately, not as one continuous game played with the new rule. Cost about 5 ms per decision (worst 53 ms).
- P24's points use the bounty the bot itself infers (the server does not send it), so they assume upstream's default extra-points mode and correct kill attribution. P24 also measured and left out: spending energy near the round end (true hits 1,001 → 1,001), firing before a predicted own death (1,001 → 982), steeper flight ranking while threatened (979 → 981), valuing a kill's energy (995 → 994), and probing unexplored space without a predicted hit (closed loop: 416 kills against 460 without probes over 61 maps, standard error 0.51 per map). Recalibrating the kill chances alone, at P20's threshold, lost 16 true hits (5 held out), so the threshold now keeps P20's behaviour.
- The replays hold the game still while the bot waits, so they overstate the value of waiting.
- **Live**, one run on a shared local server with different opponents: 0.154 hits per decision after P15, against 0.114 in capture 55. Indicative only.

**Staged map wait (P31).** Two independent layouts on Jolly each ran a paired 38-second self-play test with eight targeting clients. Both policies used the same P31 release binary (`d0b4d7071e58`). At 96–191 fitted paths, median pending request age fell from 352 to 161 ms and from 334 to 162 ms. At 192 or more it fell from 503 and 409 ms to 0 ms in both pairs. In seconds 15–38, estimated energy-to-recorded-decision p95 fell from 957 to 584 ms and from 1,089 to 736 ms. This ends before command send. Search alone still took 463 and 470 ms at p95 with staged wait on. All bots used the same policy within each round, so these runs measure live timing under self-play. See [P31 experiment details](docs/brainstorms/2026-11-13-newtonwars-bot.md#p31-verification).

**Opening map wait.** For the first five seconds of an observed round, online targeting uses the latest belief immediately once the player positions and map agree on the boundary. On two paired Jolly layouts against Savo, median first launch fell from **956 to 565 ms** and median opening map wait fell from **301 to 0 ms** (release builds `e63b09724a81` and `035c535e2903`, SHA-256 prefixes). In a separate four-layout screen, adding three speed-3 probes raised our five-second completed paths from 7 to 15 and lowered round kills from 24 to 18. [Opening trial setup and results](docs/brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen)

**Newton candidate experiment.** Two damped Newton steps use the simulated change in a shot's endpoint to refine its launch velocity. In a single-core release replay on Jolly (`ade1c6a63b10`, simulator `36b9bed`), they found **355 confirmed hits versus 338** for three fixed-point corrections on 480 mature inputs from three independent held-out maps. Both methods used the same exact collision verifier and bounded projectile race check. Whole-shortlist p95 from a prepared snapshot rose from 12.79 to 13.26 ms. Confirmed choices ready within 9 ms fell from 148 to 139. [Replay setup and results](docs/brainstorms/2026-11-13-newtonwars-bot.md#differential-equation-follow-up)

A separate live experiment (`e2b39963d6fe`) ran both methods on two new layouts with eight clients. A background worker received snapshots at ordinary aim dispatch and only logged its choices. Neither method returned a pick within 9 ms of energy receipt. The shadow timing includes the time before dispatch, which the snapshot replay excludes. [Live shadow results](docs/brainstorms/2026-11-13-newtonwars-bot.md#differential-equation-follow-up)

**RK4 ordering in ordinary targeting.** An Apple Silicon release replay used 173 decisions from four independent maps (captures 183, 185, 186 and 187) with 96 or more fitted paths. The RK4 implementation confirmed 128 shots on the disclosed maps, up from 125, and selected the same controls on 164 decisions. Serial aim median/p95 fell from 169/445 ms to 13/75 ms (baseline binary `25eed45ac81a3ece`, candidate `2769e71ed070d745`). Of 137 selected shots, 133 came from the first eight exact checks. The 38 decisions that reached the full search took 186 ms at p95, up from 157 ms for the same decisions. On a 106-decision subset with three aim workers, median/p95 fell from 61/149 ms to 7/30 ms and confirmations rose from 73 to 74 (`9516850bb1de09db` and `b5292d22469bf009`). The replay measured the production targeting policy on recorded snapshots with fixed player positions. It includes aim work and excludes worker queueing and command delivery.

**Prepared targeting.** `--precompute-targets` runs two Newton corrections in the background at several energy levels once the online map reaches 96 fitted paths. Each correction propagates the shot and its launch-velocity tangent with one RK4 step per tick. The solver takes two half-steps when the projected segment comes within 20 units of a planet's surface, with one extra unit of clearance for curvature. It keeps shots that trade off energy, flight time and impact offset. A second worker integrates deliberate in-flight shots from all players. Exact checks use the server's 25 Verlet substeps per tick and the current roster, and reuse a projectile path only with matching map physics. Missing or stale paths and debris get integrated on demand. Ordinary search handles cold or stale routes. [Runtime setup](docs/usage.md#targeting)

An Apple Silicon release replay based on `cb7222a` (binary SHA-256 prefix `7c8566605a93`) used 538 late decisions from two independent disclosed maps (captures 186 and 187). The adaptive solver confirmed 243 shots on the disclosed maps with recorded rosters, compared with 242 for coarse Verlet and 252 for fixed one-tick RK4. Of those, 120, 118 and 126 flew at least 24 ticks. Median paired preparation time rose 1.3% from coarse Verlet, and preparation plus verification p95 rose from 20.63 to 21.09 ms. All three methods chose the same shots on the 16 mid-game decisions in these captures. A second release replay using the runtime solver (`9c0c3a4a812f`) reproduced the adaptive results on all 151 repeated decisions.

In an M4 release replay of 300 mature snapshots from three maps (captures 95, 96 and 98), excluding debris from 300 cold cache refreshes raised the number of deliberate paths cached from 90 to 625 and removed 1,108 debris paths. Race predictions were identical. Forecast p95 rose from 5.79 to 6.41 ms because debris goes through fresh simulation. The replay used the recorded physical maps and rosters without residual grids, and compared `a058697` with the debris exclusion.

On an eight-client Jolly layout, moving recording to a batched writer brought mature prepared-shot latency from **71–126 ms to 14–16 ms p95** across two runs in reversed order (110 baseline and 154 queued sends, releases `3e868a6c`, `80a75f1d` and `0e55ec8d`). Worker wakeups were active in both arms. Exact verification took **14–16 ms p95** in the queued runs. A separate generation-only comparison across two layouts changed mature latency by −20 ms and +144 ms at p95. Background preparation remains opt-in. [Live latency and route preparation experiments](docs/brainstorms/2026-11-13-newtonwars-bot.md#prepared-targeting-and-firing-latency-experiments)

The energy–time–offset shortlist confirmed **165 vs 145** prepared hits across 320 matched decisions from four disclosed captures. With the independent forecast worker, **57 of 181** mature prepared sends finished within 10 ms at eight-client load on two Jolly layouts (release `4290c608`). Receipt to socket write was **16–17 ms p95**. In a separate trace on the same two layouts, sending velocity and angle in one write raised actual next-tick launches from **73/172 to 152/165** matched mature prepared shots. [Frontier, forecast, and server timing experiments](docs/brainstorms/2026-11-13-newtonwars-bot.md#prepared-shot-frontier-and-continuous-projectile-forecasts)

**Fractional fallback.** A local angular correction gained **26 oracle race-safe hits and lost one** across 53 sampled ordinary fallback decisions from two disclosed replay groups, while preserving ordinary predicted hits. Candidate-only p95 was about 1 ms on M4. Adding precise Newton headings also preserved 168 previous prepared choices and filled 12 of 320 matched decisions, with 11 oracle race-safe hits. Verification p95 was 5.95→6.14 ms in the prepared replay. Both paths keep integer energy and verify the exact .001° wire angle. [Fractional and opening experiments](docs/brainstorms/2026-11-13-newtonwars-bot.md#fractional-follow-up-and-opening-probe-experiments)

When fallback refinement yields no hit, aiming can now retry a recent measured near miss from the same placement. In 49 recent Savo fallbacks, the prototype found two fit-confirmed candidates. The duel server withheld its planets, so this replay did not confirm a live gain. In the runtime regression for capture 124, the exact speed-10 choice changed to 157.013°. The paired release replay of that decision added 0.90 ms median worker time (M4, runtime change from `045d154`). [Measured retry results](docs/brainstorms/2026-11-13-newtonwars-bot.md#background-work-measured-retries-and-spawn-waves)

Prepared verification checks up to three close choices against a shorter-range residual from the same belief. The signal can prefer an agreeing route to the same target without vetoing a hit. In an M4 release replay of 145 decisions on 16 disclosed layouts, the extra checks ran on 20 decisions and added 0.11 ms p95 in those cases. Both versions yielded 59 oracle race-safe hits. [Disagreement measurement](docs/brainstorms/2026-11-13-newtonwars-bot.md#background-work-measured-retries-and-spawn-waves)

![One decision with its shot review: predicted versus observed path](docs/images/viewer-57-d937.jpg)
*Decision #937 on capture 57: the bot predicted a hit on player 6 (dashed path, simulated on its map). The observed shot (white) leaves that prediction after 19 ticks and ends on a planet surface. Six true planets were still missing at this point (dashed red rings, several near the launch). The inspector exists to show this gap between prediction and reality.*

### Long-round compute

Targeting now ranks predicted hits before checking old planet impacts. The chosen shot's diagnostic and the fallback policy query a shared spatial index. SQLite stores append-only history chunks and each decision's dispatch-time prefixes.

A local headless referee on Apple M4 ran one seeded round per workload for release build `06764a0` and this change. Each pair used the same disclosed planet layout and an eight-player lobby, filled with dummy clients as needed. These timings cover recorded aims and referee kills in the final 15 seconds of play.

| Targeting clients | Round length | Aim p95 before → after | Non-self kills by targeting clients before → after |
|---:|---:|---:|---:|
| 1 | 36 s | 198 → 93 ms | 14 → 15 |
| 4 | 36 s | 618 → 136 ms | 34 → 39 |
| 8 | 105 s | 4,509 → 245 ms | 15 → 62 |

The eight-client candidate's opening aim p95 was 212 ms. The capture recorded 3,941 completed paths, up from 2,108, and late median pending paths rose from 4 to 12. The median late decision row shrank from 349 KiB to 70 KiB, excluding the separately stored history chunks. The matches generate different trajectories, so the results measure the combined change under live load. Game strength and the contribution of each individual optimization need separate comparisons.

Search maintains the best two rows per cell as paths arrive. On local capture 96, preparing the same 1,000 rows after 2,000 paths (121,625 observed rows) took **4.59 ms before and 0.31 ms after**, medians of alternating release-build measurements against `06764a0`. All five checkpoints retained the same rows and order. The search keeps every surface likelihood term.

Full-row polish and residual correction retain all fitted paths and still grow with the accumulated evidence. An isolated five-worker replay across 14 hit decisions on eight local maps held the planet geometry and noise mask fixed. A 12,000-row budget for residual smoothing kept all 14 shot choices and reduced late median smoothing from about 19 ms to 3.7 ms. That experiment measured aiming on a frozen map with a stratified sample of whole paths. Fit quality and covariance still need evaluation with a bounded evidence set.

Targeting now checks for planet collisions in the same pass that sums gravity. In a paired single-core release replay on Jolly (binary `f8489881e36b`), fusing the passes reduced mature aim p95 from **270 to 247 ms** compared with the algorithm in `1d7cfbb`. All 324 full decisions agreed across three independent disclosed maps. The comparison uses the same captured input for both variants and measures search time without live worker or socket contention.

### Map changes

Detection of map boundaries and end cards (P19, section 7), tested on recorded captures with the `Planets` messages hidden:

- 294 of 294 later map boundaries detected, with no false detection.
- 11 of 11 end cards caught, median 2.4 s after the last finished shot.
- 13 false end-card detections that paused firing (6.7 s in total) in captures 36-57.

### Known limitations

- Recall dips at 16-32 paths, mostly on synthetic worlds the old estimator had already completed. The estimated model-error scale $s$ (section 3) then sits at its upper bound and absorbs part of the missing planets' signal. At about 9 paths/s this window passes in 2-4 s.
- The default cap is 32 planets. Servers with more than 32 planets need `--planets N` or `--learn-planets`; the count-limit warning says so once the map is at the cap (tested up to 28 planets). A misplaced planet at a correct cap could also raise it; no such case was seen.
- Information probes are off. The covariance-based probe of earlier builds rarely fired, because the covariance was usually not available yet at decision time (since the fixes branch it exists more often). P24 replaced it with a cheap coverage probe, which cost kills in a closed-loop game.
- The evidence prior (1/20 per planet), the planet-count prior, the interpolation variance and the prior on the noise scalars are heuristics.
- The fog of war and its count posterior are heuristics with measured calibration on 24-planet maps only; held out they under-predict the unseen count by about one planet, and the pull near a missing planet is often larger than shown.
- Most cells above are one run, and live worlds vary by several planets between runs of similar configurations.
- Bit-for-bit parity of the bot's simulator with the engine is not established; an audit on two captures matched most shots closely but had individual errors up to 13.46 units ([details](docs/map-inspector.md#simulator-parity-with-the-engine)).

## Further documentation

| Document | Contents |
|---|---|
| [docs/usage.md](docs/usage.md) | options, config file, recording format, stopping report, run-time behaviour of the estimator and targeting, offline tools, build profiles |
| [docs/runtime-contracts.md](docs/runtime-contracts.md) | developer reference for transport, recording, estimation, and targeting contracts |
| [docs/map-inspector.md](docs/map-inspector.md) | the map and targeting inspector |
| [docs/estimator-evaluation.md](docs/estimator-evaluation.md) | how estimator quality is measured |
| [docs/estimator-experiments.md](docs/estimator-experiments.md) | experiment logs behind the numbers above |
| [docs/brainstorms/2026-11-13-newtonwars-bot.md](docs/brainstorms/2026-11-13-newtonwars-bot.md) | design state, decisions and open questions |

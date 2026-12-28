# Estimator and targeting model

Optional mathematical detail for [How Einsteinbot learns and aims](how-it-works.md). This page derives the gravity measurements, likelihood, and model selection, and closes with [the numerical, algebraic, and hardware subtleties](#8-numerical-algebraic-and-hardware-subtleties) behind why the fast implementation works (and why naive shortcuts break). See the [runtime contracts](runtime-contracts.md) for operational invariants and [benchmarks](benchmarks.md) for measurements.

Both solvers measure bends (§§1–2). [Sparse discovery](#sparse-discovery)
asks which new planet would explain a pattern across many paths. The
ordinary estimator (§§3–5) asks whether a change to the current map is
worth its complexity given the noise. [Selection rules](runtime-contracts.md#where-the-state-lives)
determine which map reaches targeting.

| Stage | Sparse fit | Ordinary fit |
| --- | --- | --- |
| [Measure](#2-rows-compare-fields-not-simulated-paths) | Three points on a parabola | Interpolate the path; 3-pt far, 7-pt split Gauss–Radau near, 49-pt grazing |
| [Discover](#sparse-discovery) | Score a 2-stage grid from scratch or warm-start via `fit_with_prev` | [Follow unexplained pull](#5-search-and-solver) from the current fit |
| Decide whether to add a planet | Relative improvement and clearance checks | [Noise, geometry and a complexity penalty](#4-model-selection-how-many-planets) |
| [Aim](#6-aiming-on-an-imperfect-map) | Solid disks and heuristic ranking | Can also correct unexplained pull and rerank a shortlist |

<details markdown="1">
<summary>Glossary of game, estimator and replay terms</summary>


These terms are also used in the benchmark report.

- **Path**: the positions of one shot, one per game tick, from launch to termination. The server broadcasts the path when it finishes.
- **Map**: one set of planets. The server switches to a new map from time to time, usually without saying so. A **map boundary** is the moment the bot detects a switch; it resets the active fit, though a learned count prior can carry over.
- **End card**: the scoreboard shown when a round ends. The server stops moving shots then, so the bot stops firing.
- **Belief**: the bot's current estimate of the map, a list of planets with centre, radius, and mass. The estimator **publishes** as it fits new paths. Targeting aims with a published snapshot.
- **Row, residual**: each usable interior tick of a path gives one equation, a *row*, that compares the observed bend of the path with the bend the belief predicts there. The *residual* is observed minus predicted.
- **Unseen planets**: true planets the belief does not contain yet.
- **Fog of war**: where unseen planets could still be: per place, the estimated chance that an unseen planet's centre lies within 100 units ([fog of war](benchmarks.md#estimator-fog-of-war)).
- **Birth, death**: the search adding a planet to the belief or removing one.
- **Evidence**: the score that decides how many planets the belief has: how well the map explains the rows, minus a penalty per planet ([section 4](#4-model-selection-how-many-planets)).
- **Cap**: the most planets the belief may hold. See [planet-count settings](usage.md#planet-count).
- **Residual correction**: extra pull that targeting adds where observed paths bend in a way the belief does not explain yet ([section 6](#6-aiming-on-an-imperfect-map)).
- **Capture**: one map recording in SQLite with shared world events and per-bot decisions. Captures are numbered ("capture 55").
- **World**: one map used for measurement. *Live* worlds are captures of real games; *synthetic* worlds are generated maps with simulated shots. *Dev* worlds were used while tuning; *held-out* worlds were run once afterwards, to check that the tuning did not just fit the dev worlds.
- **Truth**: the real planets, known for synthetic worlds and for live games run with `sendplanets 1`. It scores estimator and targeting results. Explicit oracle targeting can also aim using the disclosed planets.
- **Replay**: feeding recorded observations or decision snapshots to the bot offline. Determinism depends on the replay settings and whether wall-clock limits affect the work.
- **Recall, spurious**: recall counts true planets with an estimated planet within 2 units; spurious counts estimated planets with no true planet within 15 units.
- **True hit**: a replay flies the shot the bot chose on the true map; it is a true hit if it hits a player there.
- **$\chi^2$/row**: the sum of squared whitened bend errors per scalar observation. Whitening accounts for correlations between measurements. About 1 means the residuals look like the modelled noise; much more means the map or the noise model is wrong.
- **P-numbers** (P13, P15, ...): numbered project changes. The [experiment guide](experiment-guide.md) links to the original records.

</details>

## Derivation

### 1. The physics model

The bot assumes the NewtonWars physics, taken from the source; the server does not disclose it. Planet $j$ has centre $c_j$, radius $r_j$ and mass $m_j = r_j^3/10$. A shot at position $p$ accelerates with

```math
a(p) = \sum_j m_j \frac{c_j - p}{\lVert c_j - p\rVert^3}.
```
Both solvers fit $K$ planets with continuous parameters $(x_j,y_j,r_j)$
and radii from 20 to 40. The mass tie means that changing a radius
changes both gravity and collision geometry.

For launch speed $v$ and angle $\alpha$, the initial velocity is
$v(\cos\alpha,-\sin\alpha)$ in screen coordinates. The [simulator](../src/simulation.rs)
uses velocity Verlet with $n=25$ substeps per tick and $h=1/n$.

```math
p'=p+hu+\tfrac12 h^2 a(p),\qquad
u'=u+\tfrac12 h\big(a(p)+a(p')\big).
```

Here $u$ is velocity. The bot checks collisions at substeps, but only
receives positions rounded to 32-bit floats once per tick, plus the
terminal point. The terminal point may fall between ticks.

### 2. Rows: compare fields, not simulated paths

In exact arithmetic, velocity Verlet has the identity $x_{m+1} - 2x_m + x_{m-1} = h^2 a(x_m)$, where $x_m$ is the position after substep $m$. Tick $s$ ends at substep $ns$, so before rounding the tick position is $X_s = x_{ns}$. Combining the differences over two adjacent ticks gives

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

The physics identity is exact before rounding. Evaluating it on an
observed path is approximate. Both solvers drop the terminal point and
skip a duplicate launch sample. Both compare the bend $B_s$ on the left
with a weighted prediction on the right, using the observed path to
place the samples. This prevents a simulation error at launch from
contaminating all later measurements.

**Ordinary windows.** [`window.rs`](../src/estimator/window.rs) needs at
least five regular positions to estimate interpolation error. It precomputes
cubic Hermite tangents once and selects per-planet quadrature by distance from
the row centre (with local speed $v = \lVert X_{s+1}-X_{s-1}\rVert/2$):

- **3-point symmetric rule** when $d \ge \max(60, 5.6v)$ (with a whole-path
  branchless fast loop whenever the planet clears the path's bounding box by
  the path-wide maximum threshold).
- **7-point split Gauss–Radau rule** when $d \ge \max(20, 2.2v)$: the centre
  tick plus 3 symmetric interior nodes on each half-interval, exact through
  degree 6 on $[-1, 0]$ and $[0, 1]$ separately, cutting 49-point fallbacks by
  98.7%.
- **All 49 discrete nodes** only for extreme grazing passes closer than
  $\max(20, 2.2v)$.

<details markdown="1">
<summary>Where do the 3-point and 7-point split Gauss–Radau rules come from?</summary>

Let $M_k=\sum_{|i|\lt n} h^2(n-|i|)(ih)^k$ be the moments of the
triangle in tick units. The weights sum to one. A symmetric three-point
rule at $0,\pm t$ matches its second and fourth moments when
$2wt^2=M_2$ and $2wt^4=M_4$. Therefore

```math
t=\sqrt{M_4/M_2},\qquad w=M_2^2/(2M_4),\qquad w_0=1-2w.
```

For the **7-point split Gauss–Radau rule** ($n \ge 4$), split the triangle at
$0$ into its two symmetric halves and factor out the endpoint at $u = 0$. The
modified measure $\tilde w_k = (k/n)(n-k)/n^2$ for $k = 1,\dots,n-1$ is
symmetric about $u = \tfrac12$, so its 3-point Gaussian quadrature has
closed-form nodes $u \in \{\tfrac12 - \delta,\ \tfrac12,\ \tfrac12 + \delta\}$
with $\delta = \sqrt{\tilde M_4 / \tilde M_2}$ and weights
$w_j = \tilde w_j / u_j$ (plus $w_{\rm centre} = 1 - 2\sum_j w_j$). Because
$u_0 + u_2 = 1$ and $u_1 = \tfrac12$, all three Hermite positions on tick
interval $s$ are shared between row $s-1$ (right half) and row $s$ (left half
in reverse), costing only 48 bytes per row on full paths. Sparse uses fixed
rounded weights and a different curve, described below.

</details>

**Derivatives.** For the pull $a_j$ from one planet, put $d=c_j-p$
and $R=\lVert d\rVert$. Away from a singularity,

```math
\frac{\partial a_j}{\partial c_j}
=\frac{m_j}{R^3}\left(I-3\frac{dd^\top}{R^2}\right),\qquad
\frac{\partial a_j}{\partial r_j}=\frac{3a_j}{r_j}.
```

Apply the same sample weights to these derivatives to see how nudging a
planet changes the predicted bend. The resulting matrix is the Jacobian.
The geometry penalties below have their own derivatives.

### Sparse discovery

Think of a candidate planet as a pattern of arrows, one pull at every
sample. A candidate earns credit when its arrows point along many of
the remaining errors. It gets less credit for a pattern we could already
produce by moving the planets on the map.

[`sparse.rs`](../src/estimator/sparse.rs) samples up to 300 three-position
windows across all available paths: in the opening (`<= 64` paths), up to half
of the budget is reserved for the strongest bend in each 36-unit spatial cell
and the rest is filled uniformly; beyond 64 paths, windows are spaced evenly
across all paths. It only needs three regular positions on a path. Write
$X=X_s$, $B=X_{s+1}-2X+X_{s-1}$. The parabola through those three positions
gives the following rule.

```math
p_\pm=X+0.2B\pm\tfrac12\sqrt{0.4}(X_{s+1}-X_{s-1}),
\qquad
\widehat B=0.584a(X)+0.208\big(a(p_-)+a(p_+)\big).
```

Stack $e_s=(B-\widehat B)/(1+\lVert B\rVert^2)$ into $e$ and minimize
$L=e^\top e$. Weighting **before** squaring limits the influence of sharp
bends where the approximation is weakest. Sparse uses this loss throughout,
without the ordinary solver's noise model, contact rows or evidence penalty.

**Which planet to try next?** On up to 160 windows, stack the weighted
errors into $e$. Let $J$ describe how the predicted pulls change when
we adjust existing planets. A two-stage dictionary scans a coarse 60-unit
grid first, then expands the top 16 non-maximum-suppressed peaks into 3×3
neighborhoods on the fine 30-unit grid (caching fine atoms lazily). For each
trial centre, $a$ is the weighted pull of a unit mass at the window middles.
With mass $m$ and small changes $u$ to existing planets, minimize

```math
\lVert e-Ju-ma\rVert^2+u^\top D u.
```

With $G=J^\top J$, the diagonal $D_{ii}=0.001G_{ii}+10^{-12}$
discourages large changes. Substituting
$u=(G+D)^{-1}J^\top(e-ma)$ leaves a quadratic in $m$. Define

```math
P=I-J(J^\top J+D)^{-1}J^\top,\quad b=a^\top P e,\quad q=a^\top P a.
```

The predicted drop in loss is $2mb-m^2q$. For $b>0$, try $m=b/q$
clipped to 800–6400 (radii 20–40), with $q$ floored at $10^{-16}$.
With no planets yet, $P=I$ and this is just fitting one arrow pattern.
Because of damping, $P$ only partially removes patterns explained by
existing planets. The code factors $G+D=LL^\top$, pre-solves
$Q^\top=L^{-1}J^\top$ once per ranking pass, and batch-projects surviving
candidates with DGEMM without constructing $P$. If factorization fails it
falls back to $P=I$.

**Move off the grid.** Recompute the weighted prediction and Jacobian
on all discovery windows. For the existing planets and one proposed
addition together, solve

```math
\left(G+\lambda\,\operatorname{diag}(G_{ii}+10^{-7})\right)
\Delta=J^\top e.
```

Here $J$ differentiates the weighted **prediction**, so a positive step
reduces $e$ to first order. This small damped system uses Cholesky.
The ordinary solver instead uses QR. A trial that lowers $L$ makes the
next step bolder. A failed trial increases damping and retries.

<details markdown="1">
<summary>Candidate filters and numerical limits</summary>

- The grid begins at (25, 25) with spacing 30. Require more than 18
  units from sampled middles and at least 35 from existing centres (matching
  the legal minimum $r_{\min} + r_{\min} - 5 = 35$).
  Discard negative predicted gains. After a failed trial, exclude other
  starts within 75 units of that seed.
- Start each adjustment with $\lambda=0.001$. On success multiply by
  0.3 with a floor of $10^{-7}$. On rejection multiply by five.
  Stop at 24 attempts, a failed factorization or
  $\lVert\Delta\rVert_\infty<10^{-4}$. Limit each coordinate change
  to ±70 before keeping the disk inside the field and the radius in range.
- Stop adding planets once $L$ per sampled vector is at most
  $2\times10^{-7}$ (or $2\times10^{-8}$ on the `fit_with_prev` warm-start
  fast-path). The cap and acceptance tests below can stop it earlier.

</details>

**What keeps the planet?** The grid only supplies starting points.
Try up to three candidate regions. Adjust all centres and radii continuously
and accept a drop greater than 2.5% in weighted squared error if every planet
pair obeys the exact overlap tolerance $\lVert c_i-c_j\rVert \ge r_i+r_j-5$
and sampled middles stay farther than $r-5$ from each centre. Successive
opening checkpoints warm-start from the previous fit via `fit_with_prev` (with
a $2\times10^{-8}$ per-row fast-path that skips unnecessary discovery).
Discovery stops at 32 planets or earlier when the error is small or no trial
qualifies. Refined mode spends up to 24 extra attempts on up to 1,200 uniform
windows on the same path prefix, resolves any remaining pair overlaps
(`resolve_overlaps`) by dropping the weaker planet in the colliding pair and
refitting, and keeps the original discovery fit if geometry checks fail.
Finally, a post-fit pass drops only planets deeply contradicted by surviving
observed ticks (margin 10 units inside the fitted disk) and refits.
[Measured tradeoffs](benchmarks.md#live-policy-comparisons)

### 3. Likelihood: what the residuals really are

The *likelihood* says how probable the observed residuals are under a map. It needs a model of the residuals that even the true map would leave. A row residual has four parts, and the bot models each one ([`src/estimator/noise.rs`](../src/estimator/noise.rs)).

| Part | Cause | Model |
|---|---|---|
| Rounding | positions are f32 | uniform error per tick, sd $\mathrm{ulp}/\sqrt{12}$ (ulp: the spacing of f32 values at that coordinate); neighbouring rows share ticks, so their rounding errors are correlated |
| Interpolation | the Hermite interpolant is inexact near planets | per-row variance estimated from the observed ticks alone |
| Unseen planets | planets not found yet | a correlated Gaussian process along each path (below) |
| White excess | independent residual variation beyond the floor | one sd for independent (white) noise per row, near zero on exact f32 captures |

The bot *whitens* the residuals: it transforms them so that their modelled noise is independent with unit variance, which makes $\chi^2$ a plain sum of squares. Without the interpolation term, the *true* map has a $\chi^2$/row of $10^3$ to $10^5$ on paths that pass close to a planet.

For raw bend errors $e$ with covariance $C$, the squared whitened error
is $e^\top C^{-1}e$. The full pass tracks the effect of shared rounded
positions. For example, with equal independent position variance
$\sigma^2$, second differences have variance $6\sigma^2$ and covariance
$-4\sigma^2$ one step apart. [Thinned search](../src/estimator/rows.rs)
keeps the marginal rounding variance and drops those cross-row terms.
The smooth process still advances by the distance along the path.

**Why unseen planets need a correlated model.** The field of unseen planets is smooth along a path, so its residuals are strongly correlated. With the bot's earlier likelihood (independent noise proportional to the observed acceleration), a map missing 4 planets had whitened residuals whose correlation between neighbouring rows (lag-1 autocorrelation) was 0.85-0.97 along each path, and $\chi^2$/row of $10^3$ to $2.7\times10^4$ (measured). Treating such rows as independent counts $N$ rows as $N$ votes. A series in which each value has correlation $\rho$ with the next (an AR(1) process) carries only about

```math
N_\text{eff} \approx N\,\frac{1-\rho}{1+\rho}
```
independent ones, about $N/19$ at $\rho = 0.9$. The overconfident likelihood then pays for almost any extra planet that soaks up the correlated residual, and the search grows spurious planets.

**The unseen-planet process.** Suppose the unseen planets are point masses scattered independently and uniformly (a Poisson field) over the region $U$ where an unseen planet's centre could still be: inside the battlefield, clear of the found planets and of every observed tick. For an idealized uniform population outside a disk of radius $d$, the variance scales like $\int_d^\infty r^{-4}r\,dr=1/(2d^2)$. This motivates the distance scaling on the actual finite map. So along each path, per axis, the bot models this *model error* as a Matérn-3/2 process in arc length: a smooth Gaussian process whose constant-parameter correlation at separation $t$ is $(1 + \sqrt{3}t/\ell)e^{-\sqrt{3}t/\ell}$. Its sd and correlation length $\ell$ at row centre $c$ are

```math
\rho_0=\sqrt{\frac{|U|}{\pi N_u}},\quad
D(c)=\max(20,d_U(c),\rho_0),\quad
\mathrm{sd}(c)=\frac{100s}{D(c)},\quad
\ell(c)=l\frac{D(c)}{100}.
```
```text
 sd(c)                               ℓ(c)
   |________                           |                 /
   |        \    falls as 1/d          |   grows as d  /
   |         `.                        |             /
   |           `-.__                   |___________/
   |                ``--..___          |
   +--------+-----------------> d_U    +--------+-----------> d_U
      max(20, ρ0)                         max(20, ρ0)
```

- $d_U(c)$ is the distance of row centre $c$ to $U$, and $\lvert U\rvert$ is the area of $U$.
- $N_u$ is the expected number of unseen planets (see below), so $\rho_0$ is the radius that holds one unseen planet on average.
- $s$ and $l$ are the sd and the correlation length at distance 100. They are estimated from the data (below).

An empty admissible region disables the smooth term. Otherwise the
filter rescales its state along the path as the local parameters change.
The process stands only for the *distant* population: a single planet nearer than $\rho_0$ leaves a local signature that a planet birth must explain, not background noise.

<details markdown="1">
<summary>How the noise scalars are estimated, and the calibration evidence</summary>

- **Estimating $s$, $l$ and the white sd** (the excess-noise row of the table). They maximize the probability of the residuals given these scalars, times a weak log-normal prior on the scalars (a type-II maximum a posteriori estimate). Coordinate search uses bounded dyadic sweeps (`12` at `step >= 1`, `3` below) plus an above-floor white-noise guard to avoid zig-zagging along the Matérn-3/2 $(s, l)$ ridge while preserving exact-bit `Series::cache` reuse. The residuals are *prequential*: each of the last 8 paths' residuals against the map as it was just before that path was fitted. The smooth-process parameters are fitted from earlier paths. A second joint fit can include the current path. Only its white-noise estimate is kept, so a smooth bend on that path cannot widen the smooth model used to fit it.
- **Exact whitening in linear time.** The rounding floor and the process form one linear-Gaussian state-space model (a linear recursion along the path) per path and axis. A Kalman filter (using an upper-triangular sparse 5×5 covariance update that exploits `p[0..4][4] == 0` on full paths, and a 2-state `[f, f']` specialization on thinned paths) therefore whitens residuals and Jacobian columns exactly in $O(\text{rows})$, with gains fixed once the path geometry and noise parameters are known.
- **Calibration with maps held fixed** (2 synthetic worlds and 1 live capture, 32 paths). True maps give $\chi^2$/row 0.82-0.84 and lag-1 autocorrelation about -0.07. Maps missing 4 planets give 0.89-0.98 and -0.01 to 0.26, scored on rows farther than $\rho_0$ from a missing planet (nearer rows are left to births). Adding the $\rho_0$ cutoff raised recall after 8 paths on the dev worlds from 62 to 103 ([P13 results](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md)).
- **Expected unseen count $N_u$.** For the noise model, use $N - K$ when the count is fixed. Otherwise take the mean of $N - K$ under a discrete Gaussian prior (centre 24, scale 4, counts 1–64), conditioned on $N \ge K$. The noise model floors this value at 0.5. See the [count contract](runtime-contracts.md#estimator-and-residual-field) for the prior and the separate fog estimate.

</details>

### 4. Model selection: how many planets

The ordinary estimator asks whether a better fit is worth the extra
parameters. A planet can reduce error just by giving the fit three more
knobs. The [evidence score](../src/estimator/fit.rs) charges for that
freedom. Sparse discovery uses the separate relative improvement rule above.

#### What counts as error?

Start with the whitened bend errors. Append one residual per path and
fitted planet for the deepest crossing, one per planet pair for overlap,
and one per likely surface contact. With $[x]_+=\max(0,x)$, the first two
geometry residuals are

```math
r_{\rm path}=\frac{[r_j-d_{\rm path}]_+}{0.5},
\qquad r_{\rm pair}=\frac{[r_i+r_j-\lVert c_i-c_j\rVert]_+}{0.5}.
```

Here $d_{\rm path}$ is the shortest distance from the centre to any
straight segment joining consecutive regular ticks. A fast shot can
cross a disk between samples. The ordinary solver keeps each disk inside
the arena and rejects overlap of five units or more. Smaller overlaps
incur a penalty. The server generator is stricter and separates disks.

<details markdown="1">
<summary>How an uncertain endpoint constrains a surface</summary>

[`contacts.rs`](../src/estimator/contacts.rs) excludes unknown rosters,
nonfinite paths, trail limits, boundary exits and likely player impacts.
For a remaining endpoint use the nearest surface by absolute distance.
Let $g$ be signed distance from it, positive outside. The shot can stop
slightly inside a disk. Estimate the allowance as $A=\max(0.5,2s/25)$
for last regular step length $s$ (zero if unavailable).

For a uniform penetration between zero and $A$ blurred by Gaussian
noise with standard deviation 0.25, the relative likelihood uses the
standard normal cumulative distribution $\Phi$. Add a small background
$\epsilon=10^{-5}$ for an impact on a planet we haven't found.

```math
L(g)=\Phi((g+A)/0.25)-\Phi(g/0.25),\quad
r_{\rm contact}^2=2\log\frac{1+\epsilon}{L(g)/L(-A/2)+\epsilon}.
```

The cost bottoms out halfway into the allowance and saturates near 23.
So a faraway impact needn't drag a known planet across the map.
The code estimates the slope of the signed residual by central differences.
The separate 15-unit threshold for reporting unmatched contacts never
enters this equation.

</details>

#### How much does an extra planet cost?

Let $\chi^2$ be the sum of squares of this **whole** residual vector,
$J$ its Jacobian in centre and radius coordinates, and $H=J^\top J$.
The prior covariance $S$ repeats a diagonal block
$\operatorname{diag}(W^2,H_{\rm arena}^2,20^2)/12$ per planet, using
the battlefield width, height and allowed radius range.

```math
\log Z_K \approx -\tfrac12\chi^2
-\tfrac12\log\det(I+S^{1/2}HS^{1/2})-K\log 20.
```

The determinant is the Laplace complexity penalty. A fit that requires
precisely tuned parameters gets less credit than one that works over
a broad range. The last term is a heuristic prior cost per planet.
This ranks candidate maps under the same frozen noise model. It gives
neither calibrated odds nor a distribution over all possible maps.

#### How precisely is a planet located?

The ordinary full refit also estimates covariance. With $M$ vector bend
windows, inflate the noise when the fit is worse than expected.

```math
c=\max\left(1,\frac{\chi^2}{\max(1,2M-3K)}\right),
\qquad C=(H/c+S^{-1})^{-1}.
```

Inflation affects covariance only. The denominator counts bend coordinates,
even though the numerator includes geometry. Publish $\Sigma=TCT^\top$
with blocks $T_j=\operatorname{diag}(1,1,0.3r_j^2)$ to convert radius
to mass. For field Jacobian $G$ in these published coordinates the
[fit uncertainty](../src/map.rs) is $\sqrt{\operatorname{tr}(G\Sigma G^\top)}$.
This linear approximation is conditional on the fitted planets. A planet
stuck at a bound or mostly constrained by the prior deserves extra caution.

### 5. Search and solver

A planet is born only from path data ([`src/estimator/search.rs`](../src/estimator/search.rs)). One birth works like this:

1. **Seed.** Place a candidate where the unexplained mean acceleration of the rows is most significant. The residual points at the missing mass, and $|a| = m/d^2$ gives its distance for a few trial radii.
2. **Fit alone.** Fit the candidate against what the current planets leave unexplained.
3. **Refit jointly.** Refit the leading candidate together with all planets.
4. **Adopt on evidence.** Keep the best one if the evidence rises.
5. **Death trial.** Score all $K$ leave-one-out $\Delta\chi^2$ increases in $O(K)$; in live search, test removing the single weakest planet (`death_trials = 1`) when $\Delta\chi^2 \le 200$ (always testing $r \le 21$, overlapping, path-crossing, or cap removals), refit, and compare.

At path checkpoints 12, 24, 48 and 96 (when not under aim pressure and below
the cap), the ordinary estimator also runs an evidence-gated **sparse bridge**:
it merges unmatched maintained planets into a fresh `sparse::fit(Mode::Full)`
proposal, polishes briefly on thinned rows, strips LOO-weak (`< 35` $\chi^2$)
planets so strong real planets cannot subsidize spurious ones, and adopts the
map only when Laplace log evidence strictly rises by more than 1.

The default search tries radii 20, 30 and 40. It keeps up to two
strong bends per 14-unit square and up to 1,000 in total, while keeping
the contact terms. New paths get local updates first. A later full pass
refines the published parameters and estimates covariance. In quiet time,
a path cutting deep through a minimum-radius planet can trigger a guarded
comparison of the map with and without that planet. Both get a refit.
[Scheduling and limits](runtime-contracts.md#estimator-and-residual-field)

**Ordinary solver.** [Levenberg–Marquardt](../src/estimator/lm.rs) works
in logistic coordinates to respect the bounds and stops physically once a warm
fit settles (`warm_settled`) or two consecutive physical steps stay below
$5\times10^{-4}$ (with zero-allocation `resume_polish`). Field and Jacobian
evaluations are fused into a single pass per planet across the 3-pt / 7-pt
split Gauss–Radau / 49-pt quadrature tiers, and thinned search paths use a
2-state Kalman filter (dropping the three zero tick-rounding states). Each
worker reduces active rows into small triangles with triangular-aware
Householder QR — accelerated by runtime-dispatched `x86_64` AVX2+FMA and
`aarch64` NEON FMA `dot`/`axpy`/`dot4`/`axpy4` kernels with portable fallback —
and tree-folds them so the final serial pivoted QR runs only on an $n \times n$
matrix. Evidence after an LM solve reuses that already-folded QR triangle
(`evidence_after`) and computes covariance lazily; standalone
`information_and_chi2` forms $H = J^\top J$ directly via blocked `gemm_tr`.

### 6. Aiming on an imperfect map

#### Which map and which pull?

By default all aiming clients of a process share [`opening.rs`](../src/live_map/opening.rs).
It starts warm-started sparse fits (`sparse::fit_with_prev`) after 3, 4, 6, 8, 12,
16, 24, 32, 44 and 60 distinct completed paths. Ordinary estimation runs
independently and supplies the fallback until a nonempty sparse map arrives.
Newer checkpoints can supersede queued ones without losing observations. The
default [worker allocation](../src/strategy.rs) gives a single client one
ordinary worker with up to three available hardware threads, multiple workers
with four or more.

- **Multiple ordinary workers** use sparse discovery alone through path
  95 once available, except that from `QUIET_HANDOFF_PATHS = 48` a quiet
  ordinary map (`ScaleBelowThreshold`) takes over aiming and pauses further
  sparse dispatch while it stays quiet. At 96 the ordinary map takes over
  permanently.
- **One ordinary worker** adds denser sparse refinement (with
  `resolve_overlaps`) from the first fit and continues at 96, 128 and every 64
  paths thereafter. From path 48, each aim prefers ordinary whenever its
  residual gate reports `ScaleBelowThreshold` (and pauses background sparse
  dispatch while quiet); a later aim can fall back to sparse if ordinary's
  residual flares up again.

For ordinary maps, [`residual.rs`](../src/estimator/residual.rs) runs
a forward Kalman filter and exact backward Bryson–Frazier adjoint smoother
(mathematically identical to Rauch–Tung–Striebel without any 5×5 matrix
inversions) per path and axis. The state contains the unknown pull, its slope
and three position rounding errors. It estimates the conditional mean of the
unexplained pull, excluding measurements within 20 units of fitted disks.

The extension into two dimensions is heuristic. Bin vectors on a 15-unit
grid, blur their sums and counts with a Gaussian of width one cell and
divide at observed nodes. Spread the nearest observed node's vector to
distance $d$ with factor $(1+z)e^{-z}$ where $z=\sqrt3 d/\ell_{\rm median}$
uses the median row length scale. Zero grid nodes within 15 units of
disks. Bilinear interpolation (cached in a 1-cell `ResidualCursor` along each
flight) supplies the extra acceleration. It cannot create a collision surface.

The distinction between two small numbers matters for map selection.
For $\rho_0>0$, a peak process standard deviation $100s/\max(20,\rho_0)$ below
$2\times10^{-4}$ skips construction (`ScaleBelowThreshold`). A built
grid whose largest vector norm is below that same cutoff stays unused
(`MagnitudeBelowThreshold`). If $\rho_0\le0$ or no usable rows
remain, the result is `NoEvidence`. Only `ScaleBelowThreshold` can
trigger the one-worker switch. Sparse maps have no such
correction, fit covariance or fog.

#### Where could an unseen planet hide?

[Inspector fog](../src/estimator/fog.rs) answers a different question
from fit uncertainty. Default aiming uses neither the fog nor the
parameter covariance to rank shots. On a 10-unit grid, a possible centre $u$ at
distance $d$ from the nearest observed tick receives weight
$w(u)=1/(1+\exp(-(d-68)/8))$. Set it to zero within 20 units of
a path sample or fitted disk. Let $f$ be the mean weight over the grid.
For $K$ fitted planets and total count $N$ in the allowed range,
[the count model](../src/estimator/count.rs) uses

```math
p(N\mid K,f)\propto p(N)\binom{N}{K}(f^{1.5})^{N-K}.
```

The exponent is empirical. This posterior is separate from the count
used to set the ordinary noise floor in §3. Known counts and the
[optional learned count](usage.md#planet-count) change the prior or limits.

A confirmed spawn a distance $d_s$ from a candidate allows radii up to
$R(u)=\operatorname{clip}(d_s-3.999,20,40)$ using the closest spawn,
or 40 with no spawns. Weight locations by the fraction of radii still
possible, $\pi(u)\propto w(u)(R(u)-20)/20$, leaving the count unchanged.
If all weights vanish, fall back to the surviving radius fractions.
Assuming independent unseen centres, the displayed risk at $p$ is

```math
1-\mathbb E_N\left[(1-\pi(B_{100}(p)))^{N-K}\right],
```

where $\pi(B_{100}(p))$ sums the normalized weights within 100 units.
The location entropy is $\mathbb E[N-K]H_2(\pi)$ bits. Neither quantity
is the probability that a shot will miss.

<details markdown="1">
<summary>How strong could the missing pull be?</summary>

A nearby unseen planet matters more than a distant one. The fog model
also estimates a typical acceleration by adding squared pulls, ignoring
cross terms between different planets. Put $D_u=\lVert p-u\rVert$.
For a radius uniformly distributed from 20 to $R(u)$ and mass $m=r^3/10$,
the estimate is

```math
\sqrt{\mathbb E[N-K]\sum_{0<D_u\le400}
\pi(u)\frac{\mathbb E[m^2\mathbf 1_{r<D_u}\mid u]}{D_u^4}}.
```

The indicator excludes planets that would cover the point. The square
root returns the answer to acceleration units. This estimates magnitude
only. The residual correction above also provides direction.

</details>

#### Which command wins?

The default [targeting policy](../src/strategy.rs) uses the substeps in §1
to verify hits (with 4-wide bit-exact AVX2/NEON/portable `GravitySoa` for 8–64
planets). Ordinary search starts with exact simulations at 10° intervals and
refines promising angles. On a nonempty map with at least 16 fitted paths
(`screen_after = 16`), it first screens candidates with 3-stage 4th-order RKN4
(AVX2 4-wide `f64` / NEON FMA / portable) using wait-time-aware quality
scoring. It checks player collisions within radius 4 once the shot has left
radius 5 around the shooter. The following scores describe normal search
including background proposals.

**Recharge, hazards and aim.** For integer speed $v$, projected next-step
energy $E$ and positive gain $g$ per step, let
$W=\max(0,\lceil(v-E)/g-10^{-9}\rceil)$. Without a usable outlook the
ranking uses zero wait. Let $F$ be the stored flight sample count
**including launch**, $b$ the inferred leader bonus (zero if unknown)
and $d$ the impact offset. For a nonzero final segment, $d$ is the
perpendicular distance from the victim's centre to the line through it.
`ScoreContext` adds three situational penalties $P_{\rm ctx}(v,F,W)$:

- **Excess-speed hinge:** $2\max(0, v - 12)$ when energy conservation is
  active, turning off when `own_doom >= 0.25` or remaining round time is in
  $(0, 3000]\text{ ms}$.
- **16-slot ring-buffer eviction hazard:** $\max(0, F - 100)$ ticks.
- **Round-end overshoot:** $+200$ ticks when predicted arrival
  ($60\text{ ms} + (W + F)/\text{step\_rate}$) exceeds remaining round time
  plus $250\text{ ms}$.

Lower scores win:

```math
T=W+F+P_{\rm ctx}(v,F,W)-55\ln(1+0.6b),\qquad S_{\rm hit}=T+5d.
```

A one-point bonus buys about 26 ticks in this ranking. The linear launch-speed
weight and victim-energy weight stay zero by default (so $v \le 12$ shots pay
no energy penalty). Lower speed breaks score ties. The first blind duel shot
has a separate [speed cap of 10](runtime-contracts.md#target-selection-and-shot-verification).

**Learned shortlist.** Doomed victims are partitioned out *before* reranking so
all eight shortlist slots evaluate live targets. When the belief contains a
noise model and path count, a [frozen network](../src/strategy/hit_model.rs)
can reorder the first eight live hits. Its [11 standardized inputs](../scripts/neural/weights/aim-ranker-v1.json)
include flight duration ($F-1$), offset, speed, route clearance, coverage
and whether the hit survives without the residual correction. Two
inputs put flight time in context by multiplying it by the noise scale
or dividing it by the square root of the fitted path count.
With input $z$, 16 hidden
units and logistic output $P$,

```math
P=\operatorname{sigmoid}\left(\operatorname{clip}
(w^\top\tanh(Az+c)+b_0,-40,40)\right),\quad
S_{\rm learned}=T-55\ln\max(P,0.01).
```

This replaces the offset penalty on the shortlist while keeping $P_{\rm ctx}$
inside $T$. Missing inputs or a failed feature calculation leave the original
order in place. Sparse maps therefore use the heuristic even after many paths.

**Races.** Targets covered by an own projectile are excluded even if
a new shot could arrive sooner. With a clock, compare the proposed impact
at now plus 60 ms plus $W+F$ steps with [in-flight predictions](../src/in_flight.rs)
timed from their actual launches using elapsed steps. For shots predicted
to kill the victim strictly earlier, combine their heuristic probabilities
as $1-\prod_i(1-p_i)$. Skip the hit at 0.04 or above. Even the smallest
individual probability is 0.05, so one such prediction suffices.
If all hits lose the race, the bot waits.

**Fine aim.** At speed 4 or higher, a [centering step](../src/strategy/fractional.rs)
can improve the chosen hit. Let $f(\alpha)$ be signed transverse offset
at the same target-plane passage simulated without player collisions.
One secant step gives

```math
\Delta\alpha=-\frac{0.15^\circ f(\alpha)}
{f(\alpha+0.15^\circ)-f(\alpha)}.
```

Require $0.007^\circ\le |\Delta\alpha|\le0.55^\circ$, round to
0.001° and require offset at most 1.5 units. Recheck the rounded shot
against the roster and race before accepting it. When no hit is found,
[approach shots and measured retries](runtime-contracts.md#target-selection-and-shot-verification)
follow separate rules. Actual dispatch uses the [step-by-step energy ledger](runtime-contracts.md#firing-control-p6)
rather than relying on the ranking estimate of $W$.

### 7. Map changes and round ends

The [map boundary and board-mode rules](runtime-contracts.md#transport-recording-and-round-boundaries)
describe when observations stop belonging to the current map and when the
client pauses firing.

### 8. Numerical, algebraic, and hardware subtleties

The equations in §§1–6 define *what* Einsteinbot computes; making them fast
enough to run inside a 60 Hz real-time game without losing accuracy required
solving six places where floating-point arithmetic, numerical analysis,
statistical inference, and CPU microarchitecture interact non-obviously.

#### Bit-exact IEEE-754 SIMD without FMA ([`map.rs`](../src/map.rs))

NewtonWars integrates trajectories at 25 substeps per tick (1,500 substeps per
second). Near planets, inverse-square gravity is chaotic: a **single rounding
difference in the 53rd significand bit of an `f64`** (1 ULP, $\approx 10^{-16}$)
can flip whether a 100-tick grazing orbit hits a target or clips a planet.

Standard SIMD vectorization breaks bit-exactness with the scalar C server in
two ways:

1. **Fused multiply-add (FMA)** computes `a * b + c` with **one** rounding
   instead of two (`round(a * b) + c`). That is mathematically more accurate,
   which makes it *disagree* with the server's unfused arithmetic.
2. **Floating-point addition is non-associative:**
   `((a0 + a1) + a2) + a3` is not bit-identical to `(a0 + a2) + (a1 + a3)`.

`GravitySoa` solves both while still evaluating 4 planets per cycle on `x86_64`
AVX2 (and 2–4 wide on `aarch64` NEON):

- Planets are stored on the stack in 32-byte-aligned Structure-of-Arrays
  buffers (`xs`, `ys`, `masses`, `radii_sq`) so one 256-bit vector load pulls
  4 planets with zero pointer chasing.
- The AVX2 kernel uses strictly **non-FMA** IEEE-754 instructions
  (`_mm256_sub_pd`, `_mm256_mul_pd`, `_mm256_add_pd`, `_mm256_sqrt_pd`,
  `_mm256_div_pd`) and branchless comparison masks (`_CMP_LE_OQ` OR-accumulated
  into `_mm256_movemask_pd`).
- The four lanes are unpacked **in registers** (`_mm256_extractf128_pd` +
  `_mm_unpackhi_pd`, avoiding stack store-to-load forwarding stalls) and added
  to `(ax, ay)` in exact server planet order `0 → 1 → 2 → 3`.

Every output matches the scalar server loop bit-for-bit (`f64::to_bits()`)
while running **3.11× faster** on independent points (**2.31×** along chained
trajectories) on `x86_64` AVX2.

#### The 250σ double-integration trap & closed-form 7-point split Gauss–Radau ([`window.rs`](../src/estimator/window.rs))

Two subtleties govern the quadrature of the Verlet triangle (§2):

1. **Why a naive 1-point far rule explodes by 250σ ($\Delta\chi^2 = 63{,}000$).**
   Positions arrive rounded to `f32` ($p_t + \epsilon_t$). Taking the second
   difference $B_s = p_{s+1} - 2p_s + p_{s-1}$ applies the difference operator
   $D = [1, -2, 1]$ to the rounding noise, producing correlated covariance
   $D \Lambda D^\top$. When the Kalman filter whitens a full path (§3), it
   applies $D^{-1}$ — **discrete double integration**. A tiny, smooth 1-point
   quadrature bias ($< 0.03$ marginal `floor_sd` per row) gets integrated
   *twice* along a 400-tick flight, growing as $O(T^2)$ into a massive phantom
   signal. Even a 2-point rule perturbed a borderline thinned birth on
   `capture:186` (`24 → 21/24`), so Einsteinbot keeps **3-point** as its
   coarsest tier and asserts strict whitened-$L_2$ accuracy in unit tests.
2. **Why the 7-point near rule needs no eigensolver and half the storage.**
   Standard Gauss quadrature loses accuracy across $[-1, 1]$ because both the
   Verlet tent kernel $1 - |u|$ and the piecewise cubic Hermite path have a
   kink at $u = 0$. Splitting into $[-1, 0]$ and $[0, 1]$ and pinning one node
   at $u = 0$ leaves the modified half-interval measure
   $\tilde w_k = k(n - k) / n^3$, which is **perfectly symmetric around
   $u = \tfrac12$** for every $n \ge 4$. All odd central moments vanish, giving
   closed-form 3-point Gaussian nodes
   $u \in \{\tfrac12 - \delta,\ \tfrac12,\ \tfrac12 + \delta\}$ with
   $\delta = \sqrt{\tilde M_4 / \tilde M_2}$. Because $u_0 + u_2 = 1$ and
   $u_1 = \tfrac12$, the exact same 3 Hermite points on tick interval
   $[s, s+1]$ serve as the right half of row $s$ and (in reverse) the left half
   of row $s+1$ — 48 bytes per row, exact to degree 6 on each half, cutting
   49-point grazing fallbacks by **98.7%**.

#### Matrix-free Bryson–Frazier adjoint smoothing & structural sparsity ([`residual.rs`](../src/estimator/residual.rs), [`noise.rs`](../src/estimator/noise.rs))

Textbook Rauch–Tung–Striebel (RTS) smoothing propagates the conditional mean
backward via $C_k = P_{k|k} F^\top P_{k+1|k}^{-1}$, which requires solving a
$5\times 5$ Cholesky or SVD system at every single tick. The **Bryson–Frazier**
formulation instead propagates a 5-element adjoint (Lagrange multiplier) vector
$\lambda_k$ backward using the scalar innovation variance $S_k$ and Kalman gain
$K_k$ already computed during the forward pass:

```math
\lambda_k = H^\top S_k^{-1} e_k + (F - K_k H)^\top \lambda_{k+1},
\qquad
\hat x_{k|N} = \hat x_{k|k-1} + P_{k|k-1}\lambda_k.
```

That eliminates every matrix inversion while producing the exact same posterior
mean (**3.5× faster** residual builds). Two structural zeros shrink the Kalman
loop further:

- On **thinned paths**, sampled rows do not share ticks, so the three `f32`
  rounding states $[n_r, n_{r+1}, n_{r+2}]$ are identically zero — collapsing
  the $5\times 5$ filter to a $2\times 2$ specialization over $[f, f']$.
- On **full paths**, column 4 of $P$ is structurally zero before each
  prediction step and $P$ is symmetric, so only the upper triangle of the
  active block is updated.

#### Recycling converged LM QR triangles for free Laplace evidence ([`fit.rs`](../src/estimator/fit.rs), [`lm.rs`](../src/estimator/lm.rs))

Evaluating Laplace evidence (§4) requires the Gauss–Newton Hessian
$H = J_\theta^\top J_\theta$ at the converged map. Previously, after
Levenberg–Marquardt finished converging (iterating all the way to machine
epsilon $30\varepsilon \approx 6.6 \times 10^{-15}$), the estimator discarded
its factorized Jacobian, re-evaluated every row's Jacobian from scratch, ran a
fresh Householder QR, formed $R^\top R$ in a triple loop, and inverted the
$3K \times 3K$ posterior covariance even in search/audit callers that only read
$\log Z_K$.

Because LM operates in bounded sigmoid coordinates $u$ whose Jacobian differs
from physical coordinates only by a diagonal column scaling
$J_u = J_\theta D(u)$, caching the upper-triangular worker factors $R_t$ from
LM's final interior step recovers the exact physical Hessian directly:

```math
J_\theta^\top J_\theta
= D(u)^{-1}\!\left(\sum_t R_t^\top R_t + J_{\rm global}^\top J_{\rm global}\right)\!D(u)^{-1}.
```

Paired with physical convergence stopping (settling once a warm start moves
$\le 10^{-3}$ on step 1 or two consecutive steps stay $\le 5\times 10^{-4}$
world units), lazy covariance (`log_evidence_after` skips the $3K\times 3K$
inversion when covariance is unneeded), and blocked `gemm_tr` for standalone
`information_and_chi2`, `Part::Evidence` runs **12.3× faster** and 120-path
offline estimator CPU drops **3.04×**.

#### The Matérn-3/2 diagonal valley in noise estimation ([`noise.rs`](../src/estimator/noise.rs))

Once most planets are localized, the type-II MAP likelihood over the unseen-pull
hyperparameters $(s, l)$ forms a narrow diagonal valley along $s \propto l^{1.5}$
(larger correlation length can be traded against larger amplitude). Unbounded
axis-aligned coordinate search walked that diagonal ridge in tiny alternating
staircase steps — burning up to **200+ sweeps (~1,200 objective evaluations =
9,328 Kalman filter passes = 1.77 million rows)** on a single bullet arrival!

Replacing coordinate search with diagonal Hooke–Jeeves steps broke the dyadic
grid that `Series::cache` relies on and nudged `capture:186` into a worse basin
(`24 → 21/24` recall). Instead, capping per-level dyadic sweeps (`12` at
`step >= 1`, `3` below) and skipping the redundant second 3D search whenever
`white` is already below the measurement floor cut `Part::Noise` by **12.2×**
while preserving exact cache-grid hits.

#### Quadratic Taylor gravity tiles & the Bayesian subsidy loophole ([`quadtree.rs`](../src/wave/quadtree.rs), [`search.rs`](../src/estimator/search.rs))

Two final math-meets-systems tricks close the loop between the estimator and
targeting:

- **72-byte quadratic Taylor tiles.** During background wave generation, linear
  (bilinear) interpolation across 30-unit cells missed inverse-square gravity
  curvature and lost 53 cached routes. Folding every smooth planet
  $\ge 90$ units from a tile into its cell-centre 2nd-order Taylor expansion —
  acceleration $\mathbf{a}_0$, Jacobian $\nabla\mathbf{a}$, and symmetric
  Hessian $\nabla^2\mathbf{a}$ (9 `f64`s = 72 bytes, roughly one cache line) —
  captures both slope and tidal curvature in registers, cutting direct
  near-field planet evaluations **13.5×** and wave RAM **2.23×** while
  *gaining* oracle hits.
- **The Bayesian subsidy loophole.** Laplace log-evidence (§4) scores an entire
  planet configuration at once. When bridging whole-map sparse proposals into
  the ordinary estimator, 3 newly discovered real planets (earning e.g. `+500`
  log-evidence each) could easily pay the `-20` complexity penalty for a fake
  far-field planet bundled in the same proposal, pushing capture spurious
  planets from `0 → 2.5`. Stripping every planet whose leave-one-out
  $\Delta\chi^2 < 35$ *before* the Laplace gate closes the subsidy loophole
  while keeping the basin-escape wins.

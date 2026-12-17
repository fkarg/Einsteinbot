# How compute pressure changes the useful life of an opening fit

**On eight recorded layouts the sparse fit won early even with ten
ordinary estimator workers.** More compute let the ordinary estimator
catch up sooner. Test an earlier handoff when the ordinary map is
current. The results count geometric hits with a static roster. They
cannot establish a live kill-rate advantage.

## One thread with different arrival intervals

These replays use the same eight Caeli layouts, seeds 516301–08. At
0.5× intervals the estimator has half the time between observations.
We also scaled the decision deadlines by the same factor. Every replay
sees exactly the same observations and decisions in the same order.
Three games ran concurrently, with some unrelated activity on the host.

**Observed.** The opening advantage was insensitive to arrival speed.
Across all three conditions the same 19 of 68 requests at 8–29 paths
hit with sparse fits, versus four ordinary hits. Giving the ordinary
estimator more time mattered from 30 paths onwards.

| Interval | Ordinary hits 8–29 | 30–59 | 60–95 | 96–131 | Publication lag ms, median / p90 | Sparse fit ms, median / p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.5× | 4 | 7 | 13 | 19 | 23 / 140 | 52 / 77 |
| 1× | 4 | 9 | 17 | 15 | 20 / 136 | 58 / 96 |
| 2× | 4 | 17 | 22 | 20 | 16 / 40 | 55 / 84 |
| Sparse, all intervals | 19 | 14 | 14 | 17 | | |
| Requests | 68 | 57 | 48 | 46 | | |

Publication lag measures the ordinary estimator's time from the scheduled
arrival to finishing the initial update, including backlog. We take the
median of the eight layout medians and of their p90s. Sparse delay uses
all 64 fits per condition from scheduled arrival to availability. Through
95 paths every request from path 8 had a sparse fit ready. Nine of 173
requests used a different sparse prefix across conditions, yet none
changed hit or firing status. At 96–131 the sparse row keeps using the
60-path fit as an offline sensitivity check beyond the trial cutoff.

**Observed at 8–95 paths.** Each entry is total hits among 173 requests.
The final columns describe the paired gain for switching at 60 versus
ordinary only, using the same timed publications.

| Interval | Ordinary | Switch at 30 | At 60 | At 96 | Backlog rule | Median Δ | Mean ± SD | Range | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.5× | 24 | 39 | 46 | 47 | 43 | +3 | +2.75 ± 2.05 | 0 to +5 | 6 / 2 / 0 |
| 1× | 30 | 45 | 50 | 47 | 47 | +3 | +2.50 ± 1.77 | 0 to +5 | 6 / 2 / 0 |
| 2× | 43 | 58 | 55 | 47 | 58 | +1.5 | +1.50 ± 2.56 | −3 to +5 | 5 / 2 / 1 |

The exploratory backlog rule uses sparse until 30. From 30 through 95
it uses sparse whenever the ordinary publication trails by at least two
paths. It can switch repeatedly. We chose the threshold after inspecting
the interval sweep and before scoring the serial comparison. It recovered
the loss on the slowest arrivals but gave up three hits for each other
interval relative to the 60 cutoff.

### Gravity accuracy

Median physical explored-field RMSE divided by zero-gravity RMSE, scored
just before the next arrival. Lower is better. These scores exclude
targeting's residual correction. A sparse fit can be older than the
checkpoint. For example, at 15 paths the latest sparse fit used 12 paths
on the median layout.

| Paths | Ordinary 0.5× | Ordinary 1× | Ordinary 2× | Sparse 0.5× | Sparse 1× | Sparse 2× |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | .388 | .388 | .388 | .0051 | .0051 | .0051 |
| 15 | .240 | .226 | .226 | .0326 | .0326 | .0326 |
| 30 | .201 | .201 | .187 | .0167 | .0167 | .0167 |
| 60 | .064 | .083 | .0042 | .228 | .205 | .0096 |
| 96 | .076 | .010 | .00030 | .013 | .013 | .013 |
| 128 | .076 | .0016 | .00013 | .014 | .014 | .014 |

At 60 paths the sparse map was typically still fitted to 44 paths at
0.5× and 1×. At 2× the 60-path fit was usually ready. The 96 and 128
scores reuse the last sparse fit, including in areas first explored
since then. Early extrapolation remains hazardous. At 8 paths and
1×, median unexplored error was 13.01 versus .86 for ordinary,
whole-field error 12.81 versus .84 and spurious disk count 7.5 versus
zero. Median counts of true centers recovered within two units were
eight versus five. Better local gravity coexists with false obstacles.

## One, seven or ten workers with one game at a time

Caeli reported ten physical cores, four performance and six efficiency.
At the original arrival intervals we replayed one game at a time,
alternating which of one and ten workers ran first. We then ran the same
layouts with seven workers. The [live allocation](../src/strategy.rs)
for one client on ten cores starts with seven workers for estimation,
two for targeting and one core reserved for other work. The
[live estimator](../src/live_map.rs) can cede another worker to targeting.
Here those settings stay fixed. The ordinary estimator uses
up to the specified worker count for parallel phases. A separate worker
runs sparse fits intermittently in all comparisons. There is also a timer
thread. There is no CPU pinning. We did not constrain the total process
to the named number of logical CPUs.

**Observed over 173 requests at 8–95 paths.** Each cutoff names the
first path count that returns to the ordinary map. Paired statistics
compare the backlog rule to ordinary on each layout.

| Workers | Ordinary | Switch at 30 | At 60 | At 96 | Backlog rule | Median Δ | Mean ± SD | Range | Better / tied / worse |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 31 | 46 | 51 | 47 | 47 | +2.5 | +2.00 ± 1.77 | 0 to +4 | 5 / 3 / 0 |
| 7 | 33 | 47 | 50 | 47 | 49 | +2.5 | +2.00 ± 1.85 | 0 to +5 | 5 / 3 / 0 |
| 10 | 39 | 54 | 51 | 47 | 56 | +2.5 | +2.13 ± 1.96 | 0 to +5 | 5 / 3 / 0 |

With seven workers, switching at 60 gained a median 2.5 hits per
layout, mean 2.13, SD 1.73, six wins, two ties and no losses. Ordinary
and sparse hits were 5 versus 19 at 8–29, 11 versus 14 at 30–59 and
17 versus 14 at 60–95. These runs came after the other two settings.
They share layouts and differ in run order and timing.

Going from one to ten yielded **zero median change** in ordinary
geometric hits across these layouts. The mean was +1, SD 2.98. Paired
differences in seed order were +1, 0, 0, +1, +8, 0, −2, 0. At 8–29
paths both ordinary settings had four hits versus 19 for sparse. The
additional eight hits in aggregate all came from 30–59. At 60–95 the
ordinary settings both had 18 hits, versus 14 for sparse.

| Workers | Ordinary lag ms, median / p90 | Sparse fit ms, median / p95 | CPU ms per path | Average cores | Ordinary explored error at 30 / 60 / 96 / 128 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 21 / 93 | 59 / 93 | 73 | .54 | .201 / .04391 / .00467 / .00041 |
| 7 | 19 / 39 | 65 / 94 | 143 | 1.10 | .198 / .01320 / .00043 / .00010 |
| 10 | 15 / 31 | 63 / 97 | 156 | 1.17 | .201 / .00417 / .00043 / .00012 |

CPU is process time across the timed estimator and sparse worker.
Average cores is that time divided by wall time through the 132nd
update, including idle gaps in the denominator. The table gives layout
medians. A high worker limit can reduce latency without saturating the
machine throughout a game. At 60 paths the ten-thread ordinary fit was
already roughly ten times more accurate on the median layout, despite
the aggregate tie in subsequent geometric hits.

**Inferred.** This is evidence for spending extra ordinary estimation
compute in midgame. It gives little reason to postpone the opening
sparse fit. At normal speed the backlog rule avoided all losses versus ordinary on these
eight layouts but trailed the fixed 60 cutoff on one and seven workers.
The repeated layouts and frozen opportunities make this a mechanism
test. Use fresh live layouts to judge a policy change.

### Varying arrival speed with seven workers

We repeated the interval sweep with the ordinary worker allocation
for a single client on Caeli. These runs used one game at a time.
Each row covers the same 173 requests. The final columns give the
paired gain in geometric hits from switching at 60 versus ordinary.

| Interval | Ordinary | Switch at 30 | At 60 | At 96 | Backlog rule | Median Δ | Mean ± SD | Range |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.5× | 34 | 48 | 53 | 47 | 48 | +2.5 | +2.38 ± 1.92 | 0 to +5 |
| 1× | 33 | 47 | 50 | 47 | 49 | +2.5 | +2.13 ± 1.73 | 0 to +5 |
| 2× | 45 | 60 | 55 | 47 | 58 | +1.5 | +1.25 ± 3.11 | −5 to +5 |

At 8–29 paths, sparse had 19 hits at all speeds against five, five
and four. At 30–59 it had 14 against nine, eleven and 19. At 60–95 it
had 14 against 20, 17 and 22. In the slowest stream, switching at 30
gained seven hits over switching at 60 on layout 516305 and lost one
each on two other layouts. The two policies tied on five. The best
aggregate cutoff changes, but that reversal rests on one layout.

The ordinary p90 delay was 42, 39 and 41 ms respectively. The average
CPU use across the replay was a median 1.66, 1.10 and .71 cores.
At fast arrivals the ordinary map still beat the normal-speed run by
one hit. Earlier completion does not guarantee a better map.

## Method and limitations

We used release builds of [the native study](native-opening.md) at
`16418fd`. The timer preempts ordinary work at each completed trajectory
and queues a sparse job at 5, 8, 12, 16, 24, 32, 44 and 60 distinct paths.
The worker uses only the requested prefix, takes the newest waiting job
and timestamps every completed nonempty full fit. It uses preloaded
observations. Queue delays count. Client copying, delivery and the next
socket loop are absent. The ordinary estimator gets all intervening
roster updates in the same batches as `devtool schedule`.

We score only after timing. At each original decision we restore the
snapshot, search budget and latest available ordinary or sparse map at
the scaled deadline. A sparse arm falls back to the same ordinary map
before its first publication and from the named cutoff onward. Both the
60 and 96 cutoffs use the same timing trace, which includes the 60-path
fit even for the 60 cutoff. The one-thread baseline also includes the
background cost of sparse work. These are choices between published maps
under a common load. They cannot isolate the cost of adding a worker to
the bot.

Each hit is a geometric collision with an opponent on the static referee
map and roster. Repeated hits are possible. We use 8° search without
early screening. As in the [evidence replay](evidence-review.md), this
omits the live energy outlook and route cache. Aim searches happen after
replay and cannot slow estimation. Recharge, target survival and reactions
to changed commands require a live comparison. Referee planets only
enter scoring.

## Reproduction

Apply [pressure.patch](../scripts/ceilings/pressure.patch) alone on
`16418fd` in an isolated copy. Build `cargo build --release --bin devtool`.
Use the [evaluation databases](ceiling-replay.md#limits-and-reproduction)
for the eight Caeli layouts indexed 0–7 in numeric seed order. For each
run set `scale` to 0.5, 1 or 2 and `threads` to 1, 7 or 10. Keep the three
experiments in separate output directories.

```sh
INTERVAL=$scale target/release/devtool schedule --world capture:2 \
    --db "$db" --recorded --threads "$threads" --paths 132 \
    --checkpoints 8,15,30,60,96,128 >"$out/$i-$scale-$threads.log"
python3 scripts/ceilings/pressure.py sweep serial seven
```

For the concurrent sweep enumerate the layouts in order 3, 0, 6, 2,
4, 7, 5, 1 three times. On pass j starting at zero choose interval
[0.5, 1, 2] at index `(i + j) % 3`. For serial runs use numeric order
and start with ten threads on even indices. Run seven workers separately
after those pairs. For the final seven-worker sweep run intervals
0.5 and 2 in numeric layout order, reversing interval order on odd
indices. Reuse the serial 1× result. The scoring script checks
that each layout has identical decision sequences and arrival counts
across runs. Timing and the maps published before a deadline can vary.

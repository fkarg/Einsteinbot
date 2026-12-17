# Can the next trajectory identify the better map?

**The previous map's prediction error did not improve handoff decisions.**
Unmatched contacts and a queue of at least three paths gave more
geometric hits in every panel. Requiring two consecutive signs of
pressure reduced switching at little cost in this replay.

## Predict before observing

The [earlier selector](native-readiness.md) scores recent paths that
may already have influenced the maps. Here we retain both physical maps
from the preceding decision. At the next decision we score newly
completed paths against those old maps, before comparing the current
proposals. Require strictly later receipt than the preceding decision
clock and strictly earlier receipt than the new clock. Skip trajectories
under eight samples and require errors from both maps. Each lower
position RMSE earns one vote, regardless of the size of the miss.
Keep the last six votes. Start on ordinary and change maps only when
the other leads by at least two. The rule tests the persistence of a
method's advantage across publications.

This follows the prediction-before-update principle of
[progressive validation](https://github.com/online-ml/river/blob/main/river/evaluate/progressive_validation.py).
[PX4's estimator selector](https://github.com/PX4/PX4-Autopilot/blob/main/src/modules/ekf2/EKF2Selector.cpp)
also limits the influence of a single error and requires accumulated
evidence to switch. Our thresholds are exploratory.

## Observed results

Each entry gives geometric hits / changes between maps. We score
consecutive eligible requests within each game. We exclude the initial
choice from transition counts. Each policy chooses the same re-aimed
ordinary and sparse alternatives as in the [overlap study](overlap.md).
We reproduced the original rows exactly after dropping the added
prediction errors, including the rows outside the scoring window.

| Panel | Requests | Pressure | Recent training error | New path votes | Sustained pressure | Contacts alone |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial 24, 2 CPUs | 555 | 182 / 100 | 182 / 103 | 173 / 83 | 183 / 68 | 176 / 47 |
| Confirmation 12, 2 CPUs | 191 | 70 / 45 | 68 / 48 | 66 / 33 | 69 / 25 | 68 / 5 |
| Repeat 8, 1 CPU | 98 | 51 / 5 | 50 / 12 | 48 / 15 | 51 / 3 | 51 / 2 |
| Repeat 8, 3 CPUs | 123 | 54 / 21 | 54 / 30 | 48 / 20 | 52 / 15 | 52 / 4 |
| Repeat 8, 10 CPUs | 177 | 49 / 44 | 50 / 61 | 48 / 29 | 48 / 17 | 48 / 4 |

The first panel starts at 60 paths and the others at 96, all ending
before 192. These are sparse-opening games. Repeats use the first
eight confirmation seeds at other budgets. The pressure rule activates
on any unmatched contact or three pending paths. After seeing how
often it switched we tested requiring pressure on the preceding
decision as well for a queue-only activation. A contact still activates
immediately. This gave 15 better layouts and nine ties against
ordinary on the initial panel and four better and eight ties on
confirmation. At ten CPUs the sustained rule matched ordinary hit
totals on every layout and made three extra proposals. The contact-only
rule gave the same hit count without extra proposals.

Switching is free in this test. It does not simulate contention or the
effect of a different launch. The evidence supports keeping the
decision simple. A sparse fit can change dramatically after one new
path, so the previous pair's errors can be out of date.

## Reproduction

Apply [readiness.patch](../scripts/ceilings/readiness.patch) then
[incoming.patch](../scripts/ceilings/incoming.patch) on `db959bc`.
Build the release devtool in isolation. Use the same evaluation
databases and 150 ms delay as the readiness study.

```sh
target/release/devtool gate "$db" > "$panel/$seed.jsonl"
python3 scripts/ceilings/incoming.py 96 "$panel"/*.jsonl
```

Use 60 as the first argument for the initial 24 games.

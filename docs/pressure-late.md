# Late sparse fits under Caeli's ordinary estimator allocation

**The recovery rule hardly activated on these eight layouts.** Between
96 and 191 paths the ordinary map reported no unmatched contact at any
of 138 decisions. Six decisions had at least three pending paths. All
six retained the same hit and command status after switching maps.
This leaves the contact rule untested here. It also limits the evidence
for or against recovery on a well-provisioned machine.

## Which shots changed?

**Observed.** Each cell in the first three result columns gives
hits / commands. The final two columns cover the entire 96–191 window.

| Rule | 96–127, 40 requests | 128–191, 98 requests | Total | Sparse selections | Transitions |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary | 18 / 19 | 30 / 36 | 48 / 55 | 0 | 0 |
| Frozen at 60 | 17 / 22 | 27 / 37 | 44 / 59 | 138 | 0 |
| Always take newest sparse | 17 / 19 | 32 / 36 | 49 / 55 | 138 | 0 |
| Unmatched contact | 18 / 19 | 30 / 36 | 48 / 55 | 0 | 0 |
| Queue or combined rule | 18 / 19 | 30 / 36 | 48 / 55 | 6 | 9 |

The combined rule used sparse across five layouts. Four of those six
decisions waited with both maps and two hit with both. Always using the
newest sparse fit gained four geometric hits and lost three against
ordinary. Paired layout differences in seed order were 0, −2, −1, 0,
0, 0, +4, 0. The median was zero, mean +.13 and sample SD 1.73.
All four additional hits came on 516307. The aggregate difference is
too dependent on one layout to support extending every opening.

Selections count requests using a sparse fit. Transitions count changes
between ordinary and sparse on consecutive requests in this window
within a game. The first request of a game starts a new sequence.
Changing from one sparse fit to another stays on the sparse estimator.
Hits count geometric collisions with any opponent at its recorded
position, including repeated opportunities against the same target.
Commands are proposed shots. Neither quantity accounts for actual
recharge, launch, target survival or responses to changed shots.

## What was available when aiming?

All eight 96-path fits completed, with median delay 61 ms and maximum
73 ms. At 128 paths these times were 60 and 63 ms. Three requests still
had only the 60-path fit, 38 had the 96-path fit and 97 had the 128-path
fit. We measured delay from the scheduled arrival to fit completion.

The queue rule uses sparse with at least three pending paths. The
contact rule uses sparse with at least one unmatched contact in the
latest ordinary publication. The combined rule uses either condition.
Both see the newest available sparse publication, including the 60-path
fit while the next fit runs. The ordinary comparator is the map actually
available at the same replay deadline. Every comparison shares the cost
of the sparse worker. This isolates map selection under a common load.
It cannot measure the net effect of running that worker.

We replayed the same eight historical Caeli layouts as the
[pressure experiment](native-pressure.md), seeds 516301–08. The ordinary
estimator used up to seven workers with one extra intermittent sparse
worker. One game ran at a time. Recorded arrivals drove real wall-clock
updates. Pending counts include distinct paths received and still queued
or in progress at the snapshot deadline. The [live feed](../src/live_map.rs)
can batch updates. The schedule processes one path per update and lacks
client I/O and concurrent targeting. A real queue can differ.

Like the [readiness replay](native-readiness.md), we use only completed
paths strictly earlier than the decision clock and diagnostic sequence,
restore the firing outlook when available, and otherwise infer current
energy as the search budget minus four floored at zero, with regeneration
of 4/60 per step. Aiming runs after publication timing with 8° search
and the recorded search budget. The referee map is for scoring only.

## Reproduction

In an isolated checkout of `db959bc` apply [pressure.patch](../scripts/ceilings/pressure.patch)
and then [pressure_late.patch](../scripts/ceilings/pressure_late.patch).
Build `cargo build --release --bin devtool`. Run serially on capture 2
of the same eight [evaluation databases](ceiling-replay.md#limits-and-reproduction)
in seed order, indexed 0–7. The schedule explicitly requests fits at
96 and 128 paths in addition to the earlier checkpoints.

```sh
mkdir late
for i in 0 1 2 3 4 5 6 7
do
    INTERVAL=1 target/release/devtool schedule --world capture:2 \
        --db "$panel/$i.db" --recorded --threads 7 --paths 192 \
        --checkpoints 96,128,160,191 > "late/$i.log"
done
python3 scripts/ceilings/pressure_late.py late
```

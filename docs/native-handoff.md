# When to hand targeting back to the ordinary estimator

**A fresh fit at 60 paths still helped against the paced estimator on
Jolly.** Against an ordinary fit with time to finish every update the
sparse advantage disappeared by then. Test keeping the 60-path result
available through 95 paths when compute is scarce. These are replay
comparisons with the original Python solver. A live test must measure
the extra CPU cost and any delay to ordinary fitting.

## How long can a fit take?

We matched the [fixed-evidence study](evidence-review.md) by layout
and decision sequence. Each sparse fit starts from scratch and treats
every mass as solid. Keep the map fixed from completed path 8, 15, 30
or 60 until the next threshold or path 96. For the delay test use the
paced ordinary estimator until the new fit is ready at each threshold.
There is no carryover from an earlier sparse fit. Both ordinary columns
use the latest available publication at decision time, with the settled
column allowing all search and recovery work to finish at every arrival.

**Observed on 26 Jolly layouts.** Cells count geometric hits out of
all requests. The last three columns use the delayed sparse fit with
the paced fallback. Each arm aims with identical roster and search
budget. A command can lose a race, wait on recharge or never launch.

| Paths | Requests | Paced | Settled | Sparse immediately | 100 ms | 250 ms | 500 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8–29 | 203 | 24 | 31 | 70 | 65 | 62 | 56 |
| 30–59 | 185 | 32 | 68 | 69 | 67 | 64 | 61 |
| 60–95 | 170 | 39 | 75 | 62 | 61 | 59 | 56 |
| All | 558 | 95 | 174 | 201 | 193 | 185 | 173 |

At 250 ms the paired improvement over paced was a median 3 hits per
layout, mean 3.46, sample SD 3.09, range −4 to +11, with 24 wins and
two losses. At 60–95 alone it was a median 1, mean .77, SD 1.24, range
−2 to +4, with 15 wins, eight ties and three losses. On the eight Caeli
layouts, 250 ms gave 42 versus 25 hits overall and 14 versus 14 at 60–95.
The layout sets, builds and co-tenancy differ. This is a sensitivity
check on the time until a new map becomes usable. It omits queueing and
any slowdown to targeting or ordinary estimation caused by that work.

## Does residual correction help?

The [earlier 60-path field regression](evidence-inverse.md) involved
turning uncertain masses into diffuse sources and dropping their collision
disks. The live prototype instead used the all-solid fit from scratch.
We tested the standard residual correction on that fit, either once at
each threshold or rebuilt using all paths already available at each
decision. The ordinary controls now **also freeze their planets** at
each threshold, using ordinary offline fits without extra quiet recovery.
This distinguishes the correction from updating the physical map.

**Observed on Jolly.** Each column counts geometric hits. Both sparse
columns with correction use the same physical masses as the raw arm.

| Paths | Sparse raw | Sparse corrected once | Sparse refreshed | Ordinary corrected once | Ordinary refreshed |
| --- | ---: | ---: | ---: | ---: | ---: |
| 8–29 | 70 | 74 | 70 | 16 | 22 |
| 30–59 | 69 | 70 | 71 | 40 | 38 |
| 60–95 | 62 | 65 | 62 | 64 | 68 |
| All | 201 | 209 | 203 | 120 | 128 |

The once-corrected sparse fit produced the same total number of commands
as raw (279). Its extra eight hits came with a paired median change of
zero, mean +.31, SD 1.01, range −1 to +3, seven wins, 15 ties and four
losses. At 60–95, the correction was active for 73 of 170 requests.
Four layouts gained one hit each and one lost a hit. Refreshing sparse
corrections needed a median 38 ms wall time per request in that window
on Caeli with three concurrent replays. We did not charge this delay
against the targets. On the eight Caeli layouts the three sparse arms
scored 47, 45 and 47 overall and 14 each at 60–95. A one-time correction
merits a separate timed comparison. Repeated rebuilding looks expensive
for the observed return.

## Can newly arrived paths decide the handoff?

Each path completed after a checkpoint casts a vote for the physical map
with smaller position RMSE. Simulate both from the recorded launch,
ignore the untimed final sample, and drop exact ties and unscorable
paths. Only observations strictly earlier than the decision clock and
sequence can vote. Require at least three votes and a strict majority.
Otherwise use the fixed rule, sparse until 60 and ordinary thereafter.
Start a new vote at each checkpoint. The vote uses the physical maps
alone, including when aiming uses residual correction.

**Observed.** The vote changed the map source on 71 of 558 Jolly
requests. Hits rose from 203 to 205, paired median zero, mean +.08,
SD .48, range −1 to +1, four wins, 20 ties and two losses. At 60–95 the
vote changed 56 map selections and gave 66 versus 64 hits. With a one-time
correction on both maps the vote tied the fixed rule at 208 hits overall.
On Caeli it tied the fixed rule at 47 without sparse correction and
45 with it. These tests choose between two maps frozen at the same path
count. A live ordinary estimator can be either behind or further ahead.

**Inferred.** This vote has little evidence of a benefit. The apparent
60-path crossover depends strongly on whether the ordinary estimator
has finished its search. Keep this distinction in live comparisons.
We have yet to test prediction-based switching with both maps updated
asynchronously.

## Reproduction

In an isolated copy at `694b41b`, apply [handoff.patch](../scripts/ceilings/handoff.patch)
alone and build `cargo build --release --bin devtool`. Use the same
evaluation database, `base.json` and `candidates.json` as the
[inverse experiment](evidence-inverse.md#reproduction). Run
`target/release/devtool handoff "$db" base.json candidates.json > "$out/$i.jsonl"`
for each layout, then `python3 scripts/ceilings/handoff.py "$out"`.
For the delay test pass a second directory with the corresponding
[recorded schedule](evidence-review.md#reproduction-and-limits)
outputs named `$i.log`. We reused those earlier timed publications.
The original runs joined checkpoint timestamps from the captures to the
earlier snapshot clocks. The patch also emits the same difference in
milliseconds directly. Residual corrections use `BeliefRecord` with
noise estimated from the available prefix. The arms share the same 8°
aim policy and 2,000-sample referee flight limit. No live defaults change.

# Why seed 518205 became expensive

**A sparse map computed at 30 paths rescued the ordinary estimator when
we offered it again at 60.** On this layout the estimator rejected that
same candidate at 30. The original [compute study](evidence-review.md)
found an unusually expensive fit here. This follow-up isolates one
failure with offline replays. It cannot estimate how often it happens.

## What triggered the stall?

**Observed.** Path 57 produced an unmatched impact. By path 65, the
ordinary fit still placed one radius-40 disk between two actual planets
and had 21 of 24 centers within two units. Arrival 66 hit a different
planet. The eight preceding paths used for [smooth error estimation](../src/estimator/noise.rs)
changed from 57–64 to 58–65. The fitted noise scale fell from .644 to
.060 while the length rose from 138 to 659. White noise also changed.
The estimator added five net disks and fitted 28 in total. Recall
stayed at 21. It ran five full-row refinements on this single arrival.

| Intervention | Path 66 CPU seconds | Evaluations counted | Fitted disks | Centers within 2 | Explored error |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary | 44.97 | 5,565 | 28 | 21 | .12207 |
| Freeze all three noise parameters at 65 for this update | .59 | 40 | 23 | 21 | .08731 |
| Disable quiet recovery | 4.00 | 2,240 | 25 | 22 | .06052 |
| Compare the 30-path sparse map at 60 | 1.21 | 584 | 24 | 24 | .00009 |

The noise intervention isolates a trigger for the burst. It leaves the
map wrong. Disabling recovery also deferred work. At 68 it had 29 disks
and seven spurious centers. The ordinary run spent 79% of recorded
phase wall time at 66–68 in full-row refinement. This fraction excludes
nested timers, and is distinct from process CPU time. A repeated failed
birth alone would not explain the extra disks or the five refinements.

**Inferred.** The short window can forget a locally bad fit and make
previously tolerated residuals look highly significant. Accepted changes
then repeatedly trigger expensive polishing. The experiment does not
separate the effects of scale, length and white noise or establish that
a longer window would help in general.

## Reusing an old opening fit

We used the [sparse solver's](evidence-inverse.md) all-solid fit from
scratch. The ordinary [audit comparison](../src/estimator/audit.rs)
refits both candidates on the latest evidence under the same noise,
checks overlap and adopts the winner if its log evidence is higher.
Only that comparison ran. The regular audit rebuild remained disabled.

| Intervention | CPU through path 68, s | Centers within 2 | Spurious | Explored | Unexplored | Whole |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Ordinary | 95.71 | 21 | 6 | .15395 | 3.20997 | 2.54572 |
| No quiet recovery | 57.16 | 21 | 7 | .13067 | 2.22909 | 1.76841 |
| Compare at 30, rejected | 97.59 | 21 | 6 | .15395 | 3.20997 | 2.54572 |
| Adopt at 30 unconditionally | 19.53 | 24 | 0 | .00002 | .00004 | .00004 |
| Compare new fit at 60 | 25.07 | 24 | 0 | .00006 | .00020 | .00017 |
| Compare cached 30-path fit at 60 | 25.98 | 24 | 0 | .00006 | .00020 | .00017 |

Errors are physical gravity RMSE relative to zero gravity. A spurious
center lies over 15 units from any true one. CPU includes ordinary
updates and audit comparisons, excluding sparse generation and scoring.
These single-thread dev builds ran concurrently on Caeli with no wall
ceiling and all available quiet recovery by default. Contention varied.
Even the 59 identical pre-intervention maps cost different CPU times on
repeat. These numbers do not estimate live latency or kills.

A shorter comparison with 12 refit evaluations per map instead of 1,500
still accepted the cached proposal. Its comparison alone took .52 CPU
seconds. Across paths 60–65, the two runs' corresponding x, y and radius
values differed by under .000002 units. Even this shorter comparison
would need to run off the live decision path.

**Limits and recommendation.** At 30 only six of 26 historical sparse
fits localized every center within two units and three had overlapping
disks. At 60 the ordinary audit rejected two deliberately difficult
sparse proposals on 517104 and 517114, retaining 24 correct centers on
each. This small selected sample supports testing a cached opening
candidate when unexplained contacts persist. We should measure adoption
and damage on unseen maps before feeding it into ordinary estimation.

## Reproduce

Apply [stall.patch](../scripts/ceilings/stall.patch) alone to an isolated
copy at `694b41b`. Use capture 2 of the evaluation copy and the
`candidates.json` from the inverse study on that same game. Disclosed
planets are for scoring only. The optional last argument selects a
previous candidate prefix. Output is one JSON record per completed path.

```sh
cargo build --bin devtool
tool=target/debug/devtool
"$tool" stall "$db" 68 '{}'
FREEZE=1 "$tool" stall "$db" 66 '{}'
"$tool" stall "$db" 68 '{"recovery_slices":0}'
"$tool" stall "$db" 68 '{}' 30 candidates.json
DIRECT=1 "$tool" stall "$db" 68 '{}' 30 candidates.json
"$tool" stall "$db" 68 '{}' 60 candidates.json
"$tool" stall "$db" 68 '{}' 60 candidates.json 30
SHORT_AUDIT=1 "$tool" stall "$db" 65 '{}' 60 candidates.json 30
```

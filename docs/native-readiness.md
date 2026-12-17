# Is the ordinary map ready for the handoff?

**Updating a sparse fit is more promising than extending its lifetime.**
On the 12 [confirmation](native-opening.md) games that actually opened
with sparse fitting, the ordinary estimator scored 59 geometric hits
after handoff. Keeping the last sparse fit gave 58. Fitting again at
96 and 128 gave 69. Three layouts gained and nine tied. This is a lead
for recovering particular bad maps. The median gain was zero.

## What changes with the evidence?

We took snapshots of actual live decisions once the client was using
an ordinary map. For each snapshot we re-aimed on that map and on a
new sparse estimate from exactly the paths that would have been
available. We scored each proposed shot against the referee planets and
snapshot roster. A hit means contact with any other player. Repeated
hits count and launches are hypothetical. Neither a kill nor the next
decision follows from this score.

**Observed at two logical CPUs.** The first 24 controls come from the
initial and four-way trials. We examined them before running the same
analysis on 12 fresh controls. The final row uses the other arm on the
same 12 seeds. It includes only decisions after the actual handoff.
These games contain different observations, which the bot helped create.

| Games | Paths | Decisions | Ordinary | Last fit up to 60 | Refit through 128 | Recent error rule |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 24 controls | 44–59 | 99 | 17 | 29 | 29 | 29 |
| | 60–95 | 144 | 25 | 48 | 48 | 48 |
| | 96–191 | 394 | 114 | 129 | 155 | 154 |
| 12 fresh controls | 44–59 | 53 | 5 | 18 | 18 | 17 |
| | 60–95 | 79 | 16 | 18 | 18 | 18 |
| | 96–191 | 179 | 51 | 55 | 68 | 70 |
| 12 sparse openings | 96–191 | 191 | 59 | 58 | 69 | 68 |

The final row produced 72, 86, 79 and 80 commands respectively.
Updating the fit at 96 produced one extra hit over 70 decisions before
128. The remaining nine came from 121 decisions at 128–191. These
windows depend on when new fits become available. They do not isolate
the incremental effect of fitting at 128 alone.

## Can we tell which map to trust?

The recent error rule chooses sparse only if its median position RMSE
is lower on the last six observed paths of at least eight points. We
score the two physical planet maps without residual smoothing. A tie
or missing comparison uses ordinary. This test reuses training paths
and the ordinary fit can include more recent ones. Treat it as a
diagnostic of disagreement. It cannot estimate unseen trajectory error.

**Observed at 60–191 paths.** Each cell gives hits / commands. The
backlog rule switches to sparse with at least three pending paths. The
contact rule switches with any unmatched contact in the ordinary map.

| Selector | 24 controls, 538 decisions | 12 fresh controls, 258 decisions |
| --- | ---: | ---: |
| Ordinary | 139 / 222 | 67 / 113 |
| Backlog | 159 / 238 | 72 / 117 |
| Contact | 179 / 243 | 74 / 116 |
| Either | 185 / 249 | 78 / 119 |
| Sparse with refits | 203 / 256 | 86 / 135 |
| Recent error | 202 / 249 | 88 / 131 |

On the first 24 games the error rule gained a paired median two hits,
17 better, six tied and one worse. On the fresh games the median fell
to half a hit, six better, four tied and two worse. Always taking the
newest sparse fit had the same fresh median, with six better, two tied
and four worse. There is little evidence for choosing between them.
Queue depth missed cases where ordinary estimation had caught up but
the map remained poor.

**Delay sensitivity.** We offered fits at 32, 44, 60, 96 and 128 paths
after a fixed 150 ms delay. With delays of 60, 150, 400 and 1000 ms, the
same 258 fresh requests produced 86, 86, 87 and 81 hits for sparse, and
88, 88, 89 and 85 for the error rule. Each request uses the most recent
eligible fit. This models availability, excluding CPU contention, worker
coalescing and the effect of changed shots on future observations.

## Checks and limitations

Only observations with timestamps and sequence numbers strictly before
the decision clock and diagnostic sequence enter the available prefix.
Same-millisecond arrivals can be lost. Two ordinary decisions in the
sparse arm therefore appeared just before the nominal cutoff and were
excluded from the post-handoff analysis. We verify ordered path times,
skip missing fitted counts and exclude any ordinary count ahead of the
available prefix. On the 12 fresh controls no such ahead case occurred.
Pending counts equalled the inferred path deficit on 164/311 decisions
and were within one on 294. Reversing the search order on the first two
controls gave identical rows.

The replay rebuilds ordinary residual correction from recorded planets,
model and fitted path count. It omits fog and cached routes. Both arms
use 8° search, the logged energy budget and, when available, the firing
outlook. Where absent we infer energy as budget minus four, floored at
zero, with 4/60 per step. On the fresh controls the replay agreed on
whether to propose a command 308/311 times, but matched exact velocity
and angle within .000001° on only 84 of 134 logged commands. Changes
in shot selection can materially affect these comparisons.

We therefore separately flew the logged proposals against the same
referee map. At 60–191 they scored 151 hits on the first 24 controls
versus 139 on reconstruction, then 72 versus 67 on the fresh 12. On
the sparse arm after handoff the logged commands scored 59, matching
the aggregate reconstruction with one layout better and one worse.
Small differences between selectors can be smaller than the effect
of reconstructing the ordinary search.

## Does this transfer to other CPU budgets?

**Observed at 60–191 paths, [eight matched control layouts](native-scaling.md).**
Each cell is hits / commands. Within a row all policies see the same
decisions. Across rows the games unfolded differently. Only the two-CPU
row overlaps the previous table, using its first eight fresh seeds.

| CPUs | Decisions | Logged | Re-aimed ordinary | Refit through 128 | Recent error rule |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 136 | 52 / 71 | 50 / 71 | 47 / 75 | 48 / 76 |
| 2 | 162 | 48 / 74 | 44 / 73 | 56 / 89 | 57 / 87 |
| 3 | 190 | 63 / 79 | 60 / 78 | 70 / 116 | 67 / 92 |
| 10 | 195 | 57 / 65 | 54 / 62 | 47 / 87 | 52 / 70 |

On ten CPUs the latest sparse map lost a median one hit versus
re-aiming on ordinary, with two better, one tied and five worse. The
error rule cut the extra commands from 25 to eight but improved no
layout. At 60–95 alone the counts were 12 logged, 13 re-aimed and
11 sparse. The largest deficit came at 128–191, when logged commands
hit 34 times and sparse hit 22. This argues against extending the
opening for everyone. It also shows why the opening win in the live
experiment cannot settle the best cutoff on its own.

## Why replay both arms?

**Observed at 96–191 paths after an actual sparse opening.**
Here the fallback is the logged ordinary command, including a wait
if the client proposed none. The contact and backlog rules use the
same thresholds as above. Each entry is geometric hits / proposals.

| CPUs | Decisions | Logged | Always refit | Unmatched contact | Contact or backlog | Recent error |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 98 | 35 / 52 | 52 / 53 | 51 / 54 | 51 / 54 | 50 / 53 |
| 2 | 118 | 38 / 49 | 48 / 54 | 47 / 56 | 48 / 55 | 46 / 53 |
| 3 | 123 | 42 / 61 | 54 / 66 | 56 / 66 | 57 / 65 | 54 / 65 |
| 10 | 177 | 50 / 60 | 49 / 77 | 49 / 59 | 50 / 66 | 51 / 66 |

On one CPU the new fits beat logged choices on seven layouts and
tied one, median +2, mean +2.13 and SD 1.36. The corresponding
one-CPU controls had 34 versus 35 hits on 83 decisions, median zero.
In the sparse games the ordinary map reported unmatched contacts
on 83/98 decisions versus 24/83 in controls. At ten CPUs the counts
were 8/177 versus 2/146. Evidence can change because different shots
generate different debris and the background estimators compete.
The data cannot separate those mechanisms.

**Cross-check on earlier games.** We then scored all 24 sparse arms
that handed off at 60 on two CPUs. At 60–191 the logged choices hit
141 times on 232 proposals over 555 requests. Always refitting gave
178/277 with 15 better layouts and five worse. Switching only with
unmatched contacts gave 177/257 with 12 better and one worse. Contact
or backlog yielded 184/267, a median gain of one, 17 better and two
worse. The error rule gave 182/259, also a median gain of one. These
are different captures on already studied layouts. Searching several
selectors increases the chance of a lucky result.

**Inference.** The next live test should keep the early sparse fit and
compare returning at 96 with offering fresh fits at 96 and 128 when
ordinary estimation still reports unmatched contacts or at least three
pending paths. At ten CPUs that selector spent six extra commands for
no gain here. It needs a live check for lost energy and CPU competition
before adoption. Counting only the recorded control games would have
hidden the strongest case for recovery.

## Reproduction

Apply [readiness.patch](../scripts/ceilings/readiness.patch) to an
isolated copy of `16418fd`. Build the release devtool. Use one
[evaluation database](ceiling-replay.md#limits-and-reproduction) per
game with the referee planets in capture 2. Truth is used only to score
shots. Keep a separate output directory per panel. The optional delay
argument is in milliseconds.

```sh
target/release/devtool gate "$db" 150 > "$panel/$seed.jsonl"
python3 scripts/ceilings/readiness.py "$panel"/*.jsonl
python3 scripts/ceilings/readiness.py --baseline logged "$panel"/*.jsonl
```

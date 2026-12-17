# Can the ordinary estimator use a sparse restart?

**Fresh sparse maps often rescue the ordinary fit. Refining both maps
before choosing costs enough to lose much of the shooting benefit.**
The [single-layout rescue](native-stall.md) motivated a wider test of
the same principle. This experiment evaluates a one-time replacement.
It doesn't tell us how well the ordinary estimator stays on track after
adoption, or whether the extra work increases kills/min.

## The comparison

We replayed two Jolly capture panels on Caeli. The historical games
are the [26 inverse-study layouts](evidence-inverse.md), seeds 517101–18
and 518201–08. The other 12 are the sparse arms of the [opening
confirmation](native-opening.md), seeds 521301–12. All 38 referee
layouts were distinct. Both panels have been studied before. The
ordinary estimator ran afresh from events even in the sparse games.

At 32, 60, 96 and 128 completed trajectories, freeze the ordinary
estimator immediately before processing the next arrival. Run the
following comparisons offline on that same prefix.

- **Published** keeps the ordinary belief. **Raw** aims directly with
  the physical sparse map, with no residual correction.
- **Evidence only** compares the maintained and sparse planets under
  the same ordinary noise model on all available rows. Accept a
  non-overlapping candidate with higher Laplace evidence, or valid
  evidence when the maintained score is unavailable. Rebuild accepted
  maps with ordinary residual correction. Otherwise keep published.
- **Refined** allows up to 12 optimization evaluations on each side
  before that comparison. Failed refits fall back to their inputs.
  **Cached** uses the sparse fit from 24, 32, 60 and 60 trajectories
  respectively. Fresh fits use the entire current prefix.

The primary windows follow 96 and 128 because the opening policy
handed off at 96. Freeze each map for recorded targeting requests
with strictly more completed paths than the prefix and fewer than
the next boundary (60, 96, 128 or 160). Require arrival before both
the decision clock and its event sequence. All 4,480 recorded
requests had clocks. Use the recorded roster, energy and outlook,
an eight-degree search and stationary opponents. A hit means contact
with any opponent on referee geometry. Multiple commands can hit
the same player. All arms use identical requests. Neither player
behavior nor subsequent evidence responds to hypothetical shots.

The published map retains its learned shot ranking and contact
metadata. Raw sparse maps lack the noise scale needed for learned
ranking. Both rebuilt maps set the fitted path count and include
residual correction when available, but omit the noise metadata
and contact diagnostics, so both use heuristic ranking. The
comparison itself includes surface contacts on both sides.

## What survives a delay?

Observed totals for the two primary windows. Commands exclude waits.
CPU is median extra milliseconds for comparison alone. Fresh proposals
also cost 172 ms to generate on the historical panel and 165 ms on the
opening panel. Cached generation is assumed already paid.

| Panel | Choice | Accepted | Hits / commands | Delayed hits | CPU ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Historical, 281 requests | Published | — | 63 / 154 | 63 | — |
| | Fresh raw | — | 102 / 121 | 94 | — |
| | Fresh evidence only | 38 / 52 | 100 / 123 | 91 | 92 |
| | Fresh refined | 40 / 52 | 88 / 126 | 71 | 660 |
| | Cached refined | 40 / 52 | 79 / 125 | 66 | 673 |
| Opening, 127 requests | Published | — | 18 / 74 | 18 | — |
| | Fresh raw | — | 43 / 48 | 38 | — |
| | Fresh evidence only | 18 / 24 | 43 / 50 | 36 | 78 |
| | Fresh refined | 20 / 24 | 45 / 54 | 28 | 556 |
| | Cached refined | 14 / 24 | 32 / 59 | 23 | 519 |

Delayed hits keep the published choice until the recorded arrival
plus measured replay lag plus the extra single-thread CPU time.
This sensitivity check assumes immediate CPU availability, omits
residual construction and scoring, and leaves the published choice
available even during lag. It also freezes ordinary progress.
CPU comes from a dev build on a shared machine. These figures cannot
predict live release latency.

Five historical layouts ran twice when we increased concurrency.
The table uses the first completed replay of each. Substituting
the second replays moves published hits from 63 to 65, delayed raw
hits stay at 94 and delayed refined hits move from 71 to 72.
The paired hit differences below stay identical.

## Is the gain just extra fitting?

The control rebuilds both maps identically with the same 12-evaluation
budget and uses the refitted ordinary map on rejection. This isolates
the benefit of offering a fresh starting point given that both fits
are available. It excludes cost and delay. We sum hit differences
across the two windows per layout and resample whole layouts 10,000
times for the median's percentile interval.

| Panel | Better / tied / worse | Median [2.5%, 97.5%] | Mean | Sample SD |
| --- | ---: | ---: | ---: | ---: |
| Historical | 14 / 9 / 3 | +1 [0, 1] | +0.96 | 1.56 |
| Opening | 9 / 3 / 0 | +2 [0.5, 4] | +2.33 | 2.35 |

Restricting to requests in the first five additional path arrivals
still yields 19 vs 14 hits on 42 historical requests and nine vs
three on 16 opening requests. These comparisons assume zero delay.
The gate accepted 39 of 44 historical and 20 of 21 opening proposals
that improved explored error over a matched ordinary refit.

## Accuracy and failure modes

Physical field error is gravity RMSE divided by zero-gravity RMSE
in each region. Recall counts centers within two units. Spurious
centers lie over 15 units from any true one. Future error is median
position RMSE without residual correction on the next 12 eligible
paths with matching launch events after the prefix, excluding likely
debris (speed three and fractional angle). The referee map is used
only for evaluation.
Numbers are snapshot medians across both primary windows.

| Panel | Choice | Explored | Unexplored | Whole | Recall | Spurious | Future |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Historical | Published | .270 | .510 | .426 | 18 | 0 | 10.39 |
| | Fresh raw | .00166 | .00715 | .00546 | 24 | 0 | .005 |
| | Fresh refined | .0101 | .0284 | .0224 | 24 | 0 | .562 |
| Opening | Published | .279 | .514 | .431 | 17.5 | 0 | 16.00 |
| | Fresh raw | .00138 | .00195 | .00169 | 24 | 0 | .014 |
| | Fresh refined | .0123 | .111 | .0934 | 23 | 0 | .662 |

Among 40 accepted fresh refined historical maps, 39 improved explored
error and all 40 improved future prediction relative to published.
Six worsened unexplored error and six increased spurious centers.
All 20 accepted fresh refined maps in the opening panel improved
explored error and future prediction over published. Six worsened
unexplored error and seven increased spurious centers. Seed 521306
at 128 illustrates the risk. Unexplored error rose from .623 to 16.56
with four spurious disks, while both choices hit twice. The metric
excludes true interiors and can sample very close to a false mass.
Even evidence alone let through one historical increase of 1,463
in normalized unexplored error. Neither gate certifies geometry.
Earlier, seven of seven accepted proposals at 32 and six of eight at
60 increased spurious centers in the opening panel. It had 10 raw
hits vs five refined at 32 and 26 vs 17 at 60. The historical panel
had 58 vs 28 at 32 and 55 vs 40 at 60.

**Inference.** Prioritize testing fresh sparse aiming during slow
handoffs. Check adoption into the maintained fit separately by
continuing estimation after a restart. Further optimization can
make predictions worse even before latency, and an attractive local
fit can still invent solid planets. The cached rescue on one layout
doesn't justify paying for two refits on every map.

## Reproduction

Copy [proposal.patch](../scripts/ceilings/proposal.patch),
[proposal.py](../scripts/ceilings/proposal.py) and
[test_proposal.py](../scripts/ceilings/test_proposal.py) into
`scripts/ceilings/` in an isolated copy of `1e9e768`.
The timing run used the same algorithm
before adding a chronology assertion and excluding offline work from
the unrelated schedule summary. Replays ran concurrently, usually
two and up to five, with one estimator thread each. The number of
refinements completed before each arrival can vary.

```sh
git apply scripts/ceilings/proposal.patch
cargo build --offline --bin devtool
target/debug/devtool schedule --db "$db" --threads 1 --recorded \
  --world capture:2 --paths 129 > "$panel/$seed.jsonl"
# Repeat per database, then summarize separately for each panel.
python3 scripts/ceilings/proposal.py "$panel"/*.jsonl
python3 -m unittest discover -s scripts/ceilings -p test_proposal.py
```

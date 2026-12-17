# Q4. Can the bot tell which routes it can trust?

> This study predates the sparse opening. The [fixed-evidence comparison](evidence-review.md) tests how much the bot could recover while staying blind.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Keep the current policy.** The bot has useful information about whether
a shot will hit. It has much less evidence that a replacement will hit
when the first shot misses. Even a perfect selector had just 15 chances
to rescue a miss on 444 predicted hits at the same or lower energy cost
with a substantially different route and at most 20 extra ticks.

## What the estimates predict

We rescored the [recorded wider searches](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#route-reliability-and-wider-search).
Each label says whether the shot hit any opponent on the disclosed map
with the roster frozen at dispatch. We held out one entire Jolly layout
at a time when fitting probabilities. All 444 scores below are for
default launches on the 26 omitted layouts in turn. We then applied a
fit on all 26 to 140 default launches on eight different Caeli layouts.
The Brier score averages squared probability error, so lower is better.
AUROC measures how often a hit outranks a miss, counting ties as half.

| Inputs, added in order | Jolly Brier | Jolly AUROC | Caeli Brier |
| --- | ---: | ---: | ---: |
| Fitted path count and predicted flight time | .144 | .873 | .167 |
| Fog exposure and time-weighted unseen pull | .121 | .909 | .144 |
| Agreement on earlier maps | .118 | .916 | .117 |
| Still hits with residual gravity correction disabled | .110 | .928 | .104 |
| Eight signed acceleration perturbations | .111 | .926 | .104 |

Fog improved mean Brier score on 18 of 26 layouts. The mean paired
change across layouts was −.022 (95% bootstrap interval −.037 to −.008).
Earlier maps added −.004 [−.015, +.008]. Disabling the correction for
one extra simulation added −.007 [−.013, −.002]. The perturbations added
+.0004 [−.0003, +.0011]. **Sensitivity to the correction is a useful
diagnostic.** These results give no reason to disable it for aiming.

The model through the correction check did well at the extremes. In
the lowest probability fifth of the scale it predicted 6% and 11/141
hit. In the highest it predicted 95% and 162/172 hit. In the 40–60%
bin it predicted 52% but only 16/41 hit. Before path 16, fog and the
two basic inputs alone scored .058 vs .071 with the extra map checks.
After path 128 those scores were .073 and .048. A single overall
accuracy figure hides that change.

## How often do routes fail together?

For each default launch we chose the quickest predicted hit in each
distance group, if available. A nearby route differs by at most 40
world units RMS, sampled at one quarter, half and three quarters of
each modeled flight. We subtracted each shot's predicted probability
from its binary outcome, then measured Pearson correlation between the
two errors. A positive value means the two shots tended to do better
or worse than predicted together.

| Jolly alternative | Pairs | Both miss | Only alternative hits | Only default hits | Both hit | Error correlation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Nearby | 232 | 85 | 4 | 6 | 137 | .71 |
| Farther away | 168 | 63 | 12 | 17 | 76 | .20 |

Treating the two predictions as independent would suggest 18 recoveries
in **each** row, summing the default miss probability times the
alternative hit probability. On the 89 dispatches offering both kinds
of replacement, correlations were .89 and .27. The paired difference
was .63 [.29, .88]. The direction held on Caeli, but even distant
routes there had highly correlated errors (.82 nearby, .76 farther
away, 61 and 52 pairs). The 40-unit rule does not guarantee independent
routes. Shared errors could reflect missing gravity, unmeasured layout
difficulty or imperfect calibration on the alternative shots.

## Can we spend that information?

Picking the highest predicted probability among the default and all
farther alternatives changed 76 Jolly decisions. It gained ten hits,
lost seven and saved 90 energy. The model forecast 8.3 extra hits.
Observed mean gain per layout was .12, median zero, SD .82, 95% interval
−.19 to +.42. On Caeli it changed 29 decisions, gained one hit, lost
three and saved 36 energy. The calculation grants all five searches
for free. It cannot value the saved energy, later observations, movement
or races for kills. It gives little support for shipping this reranker.

The earlier estimates reuse much of the same evidence. Removing the
residual field or applying a uniform directional perturbation also
keeps the fitted planets fixed. None of these checks samples competing
planet configurations conditional on the same observations. A useful
next test for such configurations is whether they predict **which
route succeeds when the other fails** on new layouts. A lower Brier
score alone would leave the decision question open.

## Reproduction and limits

- Use the temporary five-menu replay described in the linked experiment,
  through arrival 161 on Jolly seeds 517101–18 and 518201–08 and Caeli
  seeds 516301–08. Keep default predicted hits confirmed on the current
  estimate. Deduplicate alternatives by speed and angle. Restrict to
  affordable predicted hits with doom below .04 and enforce the speed
  and time limits above. Break quickest-route ties by speed then angle.
  Keep the default on probability ties. The ordinary replay command
  does not export the full alternate menus. Timing affects publications.
- Fit logistic regression on default launches only. Apply `ln(1+x)`
  to fitted count, modeled ticks, summed fog risk and summed pull
  weighted by remaining samples including the current one. Add counts
  of hits and missing estimates at lags 1, 4 and 12, the correction-off
  hit indicator, then hit counts on four signed axes at each of 0.1
  and 1 times local unseen pull. Use the same command and current
  roster for every check. Standardize by training mean and sample SD.
  Minimize summed log loss plus half the squared coefficient norm,
  excluding the intercept. Use the model through the correction check
  for the pair and selection analyses.
- Resample whole layouts with replacement 4,000 times (Python
  `Random(938)`, numeric file order). Report percentile intervals
  conditional on the fitted predictions. Dispatches can repeat, and
  training sets overlap. Both panels have seen prior exploration.
  The numbers describe recorded games and cannot establish a live
  kills/min effect or a theoretical limit on uncertainty estimation.

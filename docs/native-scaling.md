# Does the live opening improvement depend on compute?

**The sparse opening helped at both ends of the compute range.** The
median full-game gain was positive at all four budgets, but eight
layouts leave considerable uncertainty. At ten CPUs the median gain
was six kills/min. The [handoff replay](native-readiness.md) shows
why extending the sparse window on every machine looks risky.

## Test and decision rule

We repeated [the 96 trial](native-opening.md) on the first eight
confirmation layouts at one, three and ten logical CPUs on Jolly. We
chose these checks after seeing the two-CPU results. Before reading
the other scores, we chose the median paired difference in full-game
kills/min as the main measure here. Inspect the first 15 seconds and
the remaining kills separately. Report losses of at least 15 kills/min
and compare their frequency with pairs of identical controls. The
threshold comes from the three losses in confirmation. A majority of
losses at any budget or a pooled median interval spanning zero calls for
more evidence before changing the default.

Each seed counts once when resampling. Use all four budgets on each
of the eight shared layouts, resample entire layouts with replacement
and take the median over all the paired differences in the sample.
Weighting budgets equally is a sensitivity check. The first eight seeds
are a subset of confirmation. The other four only have two-CPU data
and stay in the original confirmation report.

## Paired live results

**Observed.** The sparse opening improved the median at every budget
on these eight layouts. The differences did not increase steadily
with CPU count. All four full-game intervals include zero.

| CPUs | First 15 s median Δ kills | Last 25 s median Δ kills | Full median Δ kills/min [95% interval] | Mean ± sample SD | Better / tied / worse | Worst Δ kills/min |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | +2 | +4 | +9.75 [−1.5, 15] | +7.12 ± 8.92 | 6 / 0 / 2 | −9 |
| 2 | +4.5 | −.5 | +9 [−15, 16.5] | +4.12 ± 14.60 | 5 / 1 / 2 | −19.5 |
| 3 | +3 | −2.5 | +1.5 [−4.5, 10.5] | +2.25 ± 7.81 | 4 / 2 / 2 | −10.5 |
| 10 | +3.5 | +3.5 | +6 [−3, 19.5] | +8.06 ± 13.10 | 6 / 0 / 2 | −9 |

The median across all 32 paired differences was +5.25 kills/min
[0, 11.25] with mean +5.39 and sample SD 11.15. There were 21 wins,
three ties and eight losses. Both losses of at least 15 kills/min
occurred at two CPUs. Seed 521304 lost on three budgets but won at
one CPU. Seed 521308 lost at two and won everywhere else. This panel
cannot distinguish a persistent vulnerability on a layout from
variation between runs.

**What did more compute buy?** Compared directly on each seed,
ten CPUs beat one on eight of eight sparse games by a paired median
7.5 kills/min and seven of eight ordinary games by a median 6.
Comparing ten to three gave medians of +3 and −2.25 respectively,
both with wide intervals spanning zero. These comparisons change
placement and host load too.

| CPUs | Sparse fit ms, median / p95 | Aim ms on sparse maps | Pending paths control / sparse | Decisions in 15 s control / sparse | Launches in 15 s control / sparse | Path 96 arrival s control / sparse |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 140 / 264 | 121 | 3.5 / 3.5 | 219 / 236 | 116 / 107 | 13.97 / 11.14 |
| 2 | 64 / 154 | 83.5 | 2.5 / 2.25 | 237 / 286 | 109 / 126 | 13.03 / 11.35 |
| 3 | 53 / 83 | 89.25 | 2.5 / 2 | 274 / 282 | 118 / 139 | 13.45 / 11.94 |
| 10 | 44 / 58 | 41 | 1 / 1 | 305 / 331 | 122 / 123 | 13.62 / 14.31 |

Each budget completed all 64 fits. Fit delay starts at receipt.
Aim and pending columns are medians of game medians. Decision and
launch counts sum eight games per arm using the approximate clock
in [native_window.py](../scripts/ceilings/native_window.py).
Path arrival is the median across games. At ten CPUs the opening
gain came with one extra launch across eight games. At one CPU the
bot gained kills on fewer launches. More decisions do not reliably
turn into more shots. The data are compatible with better shot quality.

## How much can two identical players differ?

**Observed in [eight two-CPU pairs](aapairs.csv)** with the ordinary
binary in both slots on the same layouts. We designated the second
label as the candidate before comparing. The first 15 seconds gave
median zero kills, mean +.25, SD .89 and range −1 to +2. The full-game
median was −3.75 kills/min, mean zero, SD 10.85 and range −7.5 to
+25.5. There were no losses of 15 kills/min or more but there was one
difference of that size in the other direction. The labels are
arbitrary. Eight pairs cannot bound the risk of large losses.

**Sensitivity check.** Compare each two-CPU candidate with the median
of its three controls, including these two repeats. The first 15 seconds
gave median +3.5 kills and the full game +5.25 kills/min [−3, 15].
The losses on 521304 and 521308 shrank from −19.5 and −15 to −6 and
−3 kills/min. The repeat games have different CPU placement. This check
does not replace the simultaneous comparison or prove the losses were
random.

## Does the lead grow in a longer game?

**Observed in [four fresh 90-second pairs](long90.csv)** on two CPUs,
seeds 521401–04. The first 15 seconds gained 4, 1, 5 and 2 kills.
The remaining 75 seconds changed by −16, +39, +3 and −3 kills,
a median of zero. Full-game differences were −8, +26.67, +5.33
and −.67 kills/min. The median was +2.33, mean +5.83 and sample
SD 14.92. A single game drove most of the mean. This gives another
opening replication and little evidence about sustained play.

## What the budgets mean

Each number is the CPU affinity limit for the entire Einstein client.
The one, two and three CPU cases run one ordinary estimator worker,
one targeting worker, session work and the intermittent sparse fitter.
Even a one-CPU bot can therefore be oversubscribed. With ten logical
CPUs the normal single-client split is seven estimator workers, two
targeting workers and a core reserved for session work. The bot can
lend one more worker to targeting. Sparse jobs are additional.

These are Jolly games. Its simultaneous multithreading pairs logical
CPUs 0 and 16 and so on. In the one, three and ten CPU trials the two
arms shared physical cores with each other. In confirmation they
shared with a different pair. Each opponent kept two logical CPUs.
We checked the same initial planet, spawn, seat and score roster
records across the matched runs. The harness shuffles the two arms
from the seed. The control occupied the first block six times in eight.
Placement and co-tenancy can affect timings. There is only one live
game per arm, seed and budget.

Caeli has four performance cores and six efficiency cores. The
[Caeli timing study](native-pressure.md) tests its actual hardware at
fixed evidence and varying observation rates. The seven-worker runs
match the ordinary estimator's initial allocation on that machine.
Targeting is scored afterwards, so the two experiments answer different
questions.

## Reproduction

Follow the [live protocol](native-opening.md#reproduction) with seeds
521301–08. Each simultaneous pair needs two blocks of the focal count
plus six opponent CPUs. Run one pair at a time for each of the following
CPU lists. Run the one and three CPU studies together and the ten CPU
study separately.

| Focal CPUs | Harness CPU list | Paired scores |
| ---: | --- | --- |
| 1 | 0-6,16-22 | [one](cores1.csv) |
| 2 | 0-31, two concurrent pairs | [confirmation](confirm96.csv), first eight seeds |
| 3 | 7-15,23-31 | [three](cores3.csv) |
| 10 | 0-31 | [ten](cores10.csv) |

```sh
python3 scripts/ceilings/native_pairs.py docs/cores10.csv sparse control
python3 scripts/ceilings/native_scaling.py
```

For the identical controls use two copies of the ordinary build with
labels control and repeat on CPUs 0-7,16-23. Run the longer games
at the same time on 8-15,24-31 with labels control and sparse using
cutoff 96. Use one concurrent pair per study and two CPUs per player.

```sh
python3 scripts/ceilings/native_pairs.py docs/aapairs.csv repeat control
python3 scripts/ceilings/native_pairs.py --seconds 90 docs/long90.csv sparse control
```

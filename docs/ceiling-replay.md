# What could a different decision have achieved?

> This study predates the sparse opening. The [fixed-evidence comparison](evidence-review.md) tests how much the bot could recover while staying blind.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

On the 26 historical Jolly layouts, **better map knowledge helped most early in play.**
Wider search also found many more hits. The latter advantage largely disappeared
when we charged search time and asked which shots could beat competing projectiles.

## One dispatch at a time

We reran estimation from the captured observations with build `b2a6f3e`.
At each eligible dispatch we gave four searches the same recorded roster,
energy and history. We varied the map and the search effort, then flew
the selected command on the referee map. An opponent collision counts even
if it hits someone other than the intended target. A wait scores zero.
This measures an opportunity to hit a stationary target. A later request
can cover the same target, even the same shot.

| Completed paths at dispatch | Requests | Estimated 8° | Disclosed 8° | Estimated 1° | Disclosed 1° |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1–14 | 183 | 10 | 102 | 13 | 122 |
| 15–29 | 117 | 15 | 58 | 19 | 66 |
| 30–59 | 185 | 37 | 95 | 47 | 102 |
| 60–95 | 170 | 45 | 83 | 54 | 102 |
| 96–127 | 140 | 40 | 52 | 50 | 70 |
| 128+ | 2,140 | 804 | 963 | 939 | 1,102 |
| Total geometric hits | 2,935 | 951 | 1,353 | 1,122 | 1,564 |
| Commands selected | | 1,307 | 1,359 | 1,499 | 1,564 |
| Median search ms | | 61 | 64 | 113 | 111 |
| 90th percentile ms | | 138 | 130 | 412 | 388 |

The first 485 requests account for 193 of the 402 additional hits at 8°.
The late gap matters too. After 128 paths, disclosure still added 159 hits,
with a median of three per layout and a maximum of 26. The three
most important distinctions are how often a shot is found, whether the
map supports it, and whether it arrives in time.

| Start disclosing at path | Median extra 8° hits per layout | Mean | Sample SD | Range |
| --- | ---: | ---: | ---: | ---: |
| 0, first eligible request | 14.5 | 15.46 | 7.21 | 5 to 31 |
| 15 | 11 | 11.92 | 6.93 | 1 to 29 |
| 30 | 8.5 | 10.27 | 7.00 | 1 to 27 |
| 60 | 5 | 8.04 | 6.76 | 1 to 26 |
| 96 | 3 | 6.58 | 6.77 | 0 to 26 |
| 128 | 3 | 6.12 | 6.54 | 0 to 26 |

The 1° search gained a paired median of five geometric hits on the estimate
and 7.5 with disclosure. For each layout we subtracted the 1° gain on the
estimate from the gain with disclosure. This interaction had median zero,
mean +1.54 and SD 4.42, ranging from −5 to +17. We cannot assume either that
the effects add or that more compute requires perfect gravity to be useful.

## Which opportunities survive the race?

We used the [energy schedule](ceiling-energy.md) to choose when to launch,
charging one shot per slot and at most one kill per victim life. In one
version it can skip or fire only the policy's choice. In the other it can
also pick any of the search's reported hits. Both have hindsight about
geometry, competing kills and future income. We used two delays, either
three ticks for everyone or each search's measured wall time rounded to
60 Hz ticks with a minimum of one. In the latter test concurrent decisions
get free workers and simultaneous completions compete for one slot.

Each cell is the median **paired change in distinct intercepts per 40 s**
on 26 layouts. The second number allows 12 extra ticks for lives Einstein
actually won. Its recorded arrival otherwise sets the replacement's own
deadline. The relaxed case permits physically impossible late arrivals and
serves only to show how the choice of deadline affects the result.

| Eligible controls | Delay | Disclose map at 8° | Widen on estimate | Widen on disclosed map |
| --- | --- | ---: | ---: | ---: |
| All returned hits plus choice | Three ticks | +2 / +2 | +5.5 / +4 | +6 / +4.5 |
| All returned hits plus choice | Measured | +2 / +2 | 0 / +3.5 | 0 / +3 |
| Choice alone | Three ticks | +1.5 / +2 | 0 / −2 | +1 / −1 |
| Choice alone | Measured | +2 / +2 | −4 / −3 | −3 / −2 |

On the fitted map with measured delay and only the selected command, widening
won three layouts, tied two and lost 21 under strict deadlines. Mean change
was −3.35, SD 2.91, range −8 to +2. The full set of alternatives won 13,
lost 13 and had no ties. The geometric gains are real in the replay. A
credible improvement must retain them through selection and launch.

### Are we choosing shots that are too slow?

At 8° with measured delays, we restricted replacements to requests that
already chose a command. Here the spending cap is the recorded search budget, which can include
60 ticks of projected regeneration. It can exceed the current balance.
The scheduler separately checks cumulative spending against income.
See the [server replay](evidence-branching.md) for what happens to actual
launch times.
The scheduler can still skip any launch, including a bad replacement.
These are separate comparisons against having only the selected command.

| Alternative available | Strict paired median | Mean ± SD | Layouts improved | Median with grace |
| --- | ---: | ---: | ---: | ---: |
| Any shot costing at most the selected speed | +5 | +4.85 ± 2.49 | 26 | +6 |
| Any shot at the same intended victim | +4 | +4.15 ± 2.24 | 25 | +4.5 |
| Substitute the fastest predicted route to that victim if strictly faster | 0 | −0.04 ± 0.45 | 2 | 0 |

Hindsight with a cost cap gained one to nine intercepts per layout. Even
with identical targets the fastest predicted route changed the scheduled
count by at most one either way. This weakens the case for copying
[Gravitoast's preference for high speed](ceiling-gravitoast.md).
The first two rows can exploit perfect foreknowledge of other players,
reuse cheaper shots to fund later launches and pick a different target
in the first row. Neither row tells us how many of those decisions were
recognizable from the bot's information.

## Limits and reproduction

- We used the two historical cohorts in the [reference check](ceiling-gravitoast.md#reference-check-and-reproduction).
  The old bots generated the requests. New estimates use the newest publication
  available at the snapshot clock, starting the clock at the first distinct
  completed path and excluding requests at or beyond the last. No fitted
  count exceeded the corresponding arrival count. The disclosed arms replace
  both gravity and collision geometry, drop the residual correction and retain
  fitted count. Offline planets come from referee output rounded to .001.
- The 8° search uses first-client spacing with ordinary offline settings.
  At 1° we also enable screening from the beginning and check up to 32
  shortlisted controls in the first batch. This is a finite compute
  comparison. Replaying a single policy call omits prepared routes, live
  budget checks, refresh and queue behavior. Up to 4,096 ranked hits
  are retained. The time covers the decision and recording those hits,
  excluding evaluation against truth. Twelve concurrent release replays
  ran on Jolly, one replay thread each. The order of the four searches
  was fixed. Timing and wall-clock estimator publications can vary.
- In an isolated source copy at `b2a6f3e`, apply
  [menus.patch](../scripts/ceilings/menus.patch) alone. This is an offline
  study build. Run `cargo build --release --bin devtool`. For each game use
  a copy of capture 2 with the round's referee planets inserted as a
  `planets` event at sequence −1 for evaluation. The estimator receives
  position, leave and completed path events only. Original evaluation
  copies on Jolly were `/tmp/ein-route.XOCGTkHP/{0..25}.db`.

```sh
target/release/devtool schedule --world capture:2 --db "$i.db" --paths 9999 \
    --recorded --target-lags 0 --target-oracle --threads 1 |
    tail -1 | python3 -c 'import json,sys
for d in json.load(sys.stdin)["target_lags"]["decisions"]:
    print(json.dumps(d))' > "$menus/$i.jsonl"
```

Generate `energy.json` with the [ledger commands](ceiling-energy.md#scope-and-reproduction),
then run `python3 scripts/ceilings/menus.py "$menus" energy.json`. The
original Jolly directory was `/tmp/ein-ceiling.P4zIl5Iz`. Outputs are
temporary. Statistics are median, mean, sample SD, minimum and maximum,
then wins and ties where applicable. The four contrasts in order are
disclosure at 8°, widening on the estimate, widening with disclosure and
disclosure at 1°. The script cross-checks fixed-delay schedules against
the ledger.

## How much information could arrive soon?

On Caeli we used eight other layouts (516301–08), 200 paths each and
347 matched requests. We held the roster, energy and 8° search fixed
and replaced only the estimate with the latest publication by a later
deadline. The last publication carries forward if the replay ends first.
This grants future evidence and compute without delaying a launch.

| Estimate | Geometric hits | First 59 paths, 149 requests | Paired median change | Mean ± SD |
| --- | ---: | ---: | ---: | ---: |
| On time | 83 | 15 | — | — |
| One second ahead | 101 | 24 | +1 | +2.25 ± 2.96 |
| Three seconds ahead | 111 | 31 | +3.5 | +3.50 ± 2.45 |
| Disclosed | 163 | 76 | +8 | +10.00 ± 5.98 |
| Omit our paid paths | 86 | 15 | 0 | +0.38 ± 2.88 |
| Repeat on time | 89 | 15 | 0 | +0.75 ± 1.39 |

The three-second estimate improved seven layouts and tied one. It
recovered 16 of 61 extra opening hits in aggregate. The later estimate
might already contain the result of the shot being scored. Waiting
three seconds would also let the roster change. This is a measure of
how much subsequent learning mattered, with no case for adding a wait.

For the omission test we dropped 127 of 1,600 estimator inputs, keeping
our debris, other players' paths, position updates and arrival deadlines.
The median effect was zero and the range was −3 to +6. A second full
replay moved two layouts by +3 apiece. **The historical trajectories
give weak evidence for firing purely to collect information.** This does
not measure a deliberately chosen probe, the effects of earlier kills
on the stream of debris or play with fewer opponents.

To repeat, use the same release replay on the Caeli panel with
`--paths 200`, four games at a time. In the menu patch replace the dense
arms with 8° snapshots at elapsed time plus 1,000 and 3,000 ms. Repeat
with and without suppressing the focal player's observations at
`observe_path`, retaining roster events. Identify debris by speed 3 and
fractional angle. The temporary source and outputs for these three runs
were in `/tmp/ein-ceiling.WIFikdoI` on Caeli.

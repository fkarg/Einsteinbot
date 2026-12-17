# Can we afford better aiming on sparse maps?

**Try the existing fast trajectory screen as soon as a sparse map is
available.** In replay it preserved every geometric hit and miss across
731 requests, while cutting median CPU time on the Jolly layouts from
68 to 22 ms. Test a fractional correction as a separate arm. It found
additional hits, but many could not beat the next death of the target.

## Observations

We froze the all-solid Python `fresh` map as in the
[fixed-evidence study](evidence-review.md) and reran targeting on Caeli.
For each decision we took the last checkpoint at 8, 15, 30 or 60 paths.
The following results cover 558 decisions before path 96 across 26
historical Jolly layouts. A hit means an opponent collision on referee
geometry with a stationary roster. Repeated opportunities count.
CPU covers policy evaluation, including exact checks and fallback,
excluding fitting, loading and referee evaluation.

| Search | Hits | Commands | Sum of speeds | CPU ms median / mean / p90 | Distinct intercepts at 3 ticks / measured delay |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary 8° | 194 | 278 | 2,067 | 67.8 / 76.6 / 140.8 | 78 / 70 |
| Screen early | 194 | 281 | 2,074 | 21.8 / 42.4 / 92.5 | 79 / 81 |
| Fractional, always | 229 | 345 | 2,566 | 17.1 / 33.0 / 79.1 | 80 / 81 |
| Fractional, rescue only | 231 | 345 | 2,459 | 17.8 / 33.1 / 76.4 | 82 / 85 |
| Screen at 1° | 217 | 328 | 2,550 | 61.5 / 108.8 / 264.1 | 87 / 85 |

Rescue gained 38 hits and lost one. Per layout it gained a median **one**
hit (mean +1.42, SD 1.92, range 0 to +7, 15 wins and 11 ties). Always
adding fractional candidates gained 49 hits and lost 14. Both increased
energy demand. With measured search delay, rescue gained a median **zero**
distinct intercepts over ordinary targeting (mean +.58, SD .81, 11 wins
and 15 ties). Early screening alone accounts for 11 of the 15 extra
intercepts in aggregate. The rows use different shot choices.

| Paths | Requests | Ordinary / screen / rescue hits | Ordinary / screen / rescue measured intercepts |
| --- | ---: | ---: | ---: |
| 8–59 | 388 | 137 / 137 / 157 | 57 / 64 / 66 |
| 60–95 | 170 | 57 / 57 / 74 | 19 / 25 / 29 |

Each window scores lives and energy separately. Counts cannot be added.
On the eight Caeli development layouts (173 requests), ordinary and
early screen both hit 45 times, rescue 54 and always adding fractional
candidates 56. Rescue gained a median half a hit and lost no hits.

## How the experiment works

Ordinary offline targeting runs single-threaded without aim pressure.
It normally waits until path 96 to screen. Live pressure can activate
screening at 16, so these savings may overstate what live play can gain.
Screening ranks trajectories using approximate Runge–Kutta integration
and checks promising controls using exact server integration. If neither
the first eight nor the next 24 produces a usable hit, ordinary targeting
still checks the full grid. The 1° comparison checks all 32 at once.

For the fractional variants take the 12 closest screened near misses
between 4 and 40 world units, excluding speed 3 to avoid the debris
convention. Probe each at +0.1°. If the nearest victim is unchanged and
the nearest passage moved at most four ticks, take one secant step towards
zero signed miss. Limit the change to 4°, round to the wire angle and
verify the complete shot exactly. In the rescue arm we do this only
after both shortlists fail. In the always arm we add the candidates to
the first batch. A successful correction can avoid a full grid search.

We restored the recorded energy outlook where present. For 301 of 558
requests it was missing, so we assumed four units of projected recharge
over 60 ticks and subtracted that from the recorded search budget, floored
at zero. This assumption can fail for a pending charge. The previous
[replay](evidence-review.md) omitted the outlook, explaining why the
ordinary 8–59 count differs. A preliminary run using only available
outlooks got 138 hits for both ordinary and screen, 158 for always adding
fractional candidates, and 148 for 1°. We devised rescue after seeing
lost hits on this panel. These are exploratory comparisons.

For distinct intercepts use the recorded life indices and referee death
ticks. Launch after the larger of recharge and search delay. Count the
first simulated flight tick at launch, require the shooter to survive to
launch and the victim to impact. Use the [energy schedule](ceiling-energy.md)
with the recorded income to maximize distinct lives covered by the
selected shots, permitting each to be skipped with hindsight. This
overlooks wasted launches and adaptive changes to future opportunities.
The measured delay comes from wall time in a shared dev build run with
four replays concurrently. The three-tick case tests timing sensitivity.
Neither models a live queue, prepared routes or opponents adapting.

## Reproduction

In an isolated copy at `694b41b`, apply [aimopt.patch](../scripts/ceilings/aimopt.patch)
alone. Prepare the capture 2 evaluation databases and [sparse candidates](evidence-inverse.md#reproduction).
Run the following for each layout in numeric seed order, numbering the
files from zero. The optional final argument to the
[summary](../scripts/ceilings/aimopt.py) is the corresponding
[energy ledger](ceiling-energy.md) for all layouts in that order.
The Rust experiment rotates search order by decision sequence.

```sh
cargo test --lib screen_can_recover
cargo build --bin devtool
target/debug/devtool aimopt "$db" "$candidates" > "$out/$i.jsonl"
python3 scripts/ceilings/aimopt.py "$out" energy.json
```

The summary prints paired median, mean, sample SD, wins, ties, minimum
and maximum changes relative to ordinary 8°. The local replay outputs
were in `/tmp/ein-aimopt.PHmwFw5O/{hold,caeli}`.

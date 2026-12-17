# How much does residual correction help after handoff?

**Removing the ordinary map's local correction hurts aiming.** On
24 two-CPU games, 20 layouts lost geometric hits and four tied.
Adding the same correction to fresh sparse fits had smaller and less
consistent effects. In particular it lost two hits on the ten-CPU
replays. Keep correction on the ordinary map. There is no clear case
for adding it to every sparse fit.

The replay below used heuristic shot ranking on both maps. See the
[full-game replay](whole.md) for ordinary aiming with the recorded
noise model and contacts restored.

## Observed

The [readiness study](native-readiness.md) restored the recorded
ordinary planets and rebuilt their residual correction. Here we strip
that correction from the same planets. On the alternative side we
fit at 32, 44, 60, 96 and 128 paths, applying a 150 ms delay. We
compare the standard sparse map against three modifications, using
only the observations through the selected fit.

* **Corrected** estimates noise on the sparse map and lets the ordinary
  residual builder add a local correction when eligible.
* **Polished** runs up to 24 extra joint optimization steps on at most
  1,200 rows with a fixed source count, as in the
  [precision study](late-mechanism.md).
* **Both** polishes first, then rebuilds the correction on that map.

Each cell gives geometric hits / proposed commands. The first 24
sparse-opening games use 60–191 paths, the remaining panels 96–191.
Each repeat uses the same eight of the twelve confirmation layouts
under a different live CPU budget. Within each panel all alternatives
see identical requests. We verified that the two starting policies
reproduced the previous replay exactly.

| Layouts | CPUs | Requests | Ordinary raw | Ordinary corrected | Sparse raw | Corrected | Polished | Both |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial 24 | 2 | 555 | 84 / 300 | 138 / 228 | 178 / 277 | 187 / 256 | 190 / 289 | 199 / 269 |
| Confirmation 12 | 2 | 191 | 41 / 91 | 59 / 72 | 69 / 79 | 73 / 79 | 70 / 81 | 73 / 81 |
| Repeat 8 | 1 | 98 | 12 / 68 | 30 / 50 | 52 / 53 | 52 / 53 | 51 / 54 | 51 / 52 |
| Repeat 8 | 3 | 123 | 23 / 80 | 37 / 57 | 54 / 66 | 51 / 64 | 54 / 66 | 58 / 71 |
| Repeat 8 | 10 | 177 | 44 / 68 | 48 / 57 | 49 / 77 | 47 / 75 | 44 / 56 | 49 / 55 |

The ordinary correction gained a median two hits per initial layout
(mean +2.25, SD 1.75) and one on confirmation (mean +1.50, SD 1.83).
In confirmation it was active in 147 of 191 requests, versus 51 for
corrected sparse. Adding the correction to sparse gained a median zero
hits in every panel. The ten-CPU combination gave the same total hits
as unmodified sparse with 22 fewer proposals and a summed speed of
583 versus 693. The four combinations were exploratory, and the extra
work costs no time in this replay. A smaller sum of speeds does not
establish an energy advantage during play.

**Inference.** The conventional estimator can get useful shots out
of an imperfect physical map by compensating along observed paths.
This helps explain why the [physical prediction gap](field-blend.md)
is much larger than the aiming gap. The ablation does not explain
every difference. Physical accuracy alone omits collision geometry,
which routes targeting chooses and how often the bot decides to wait.

## Reproduction

In an isolated tree at `db959bc`, apply
[readiness.patch](../scripts/ceilings/readiness.patch), then just the
`src/estimator/sparse.rs` part of [late.patch](../scripts/ceilings/late.patch)
with `git apply --include=src/estimator/sparse.rs`, then
[correction.patch](../scripts/ceilings/correction.patch). Build the
release devtool and use the sparse-opening evaluation databases from
the readiness replay. Use 60 as the first argument of the summary for
the initial panel and 96 for each of the others.

```sh
target/release/devtool gate "$db" > "$panel/$seed.jsonl"
python3 scripts/ceilings/correction.py 96 "$panel"/*.jsonl
```

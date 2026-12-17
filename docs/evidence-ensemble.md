# Which routes fail together on plausible maps?

> This study tests what the earlier bot could learn or do with the same observations. See the [Rust implementation and live games](native-opening.md) for what carried over.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Alternative maps predicted joint failures better than independent hit
probabilities. The most useful decisions changed when we also considered
nearby angles.** On Jolly, four maps and eight extra angles raised early
geometric hits from 11 to 20 across 102 decisions. The gains were confined
to five of 26 layouts. Only two extra victim lives remained within reach
when we used work that fit inside the bot's planned wait. Across the whole
sample the median layout gained zero hits. Keep this as an offline test.

## What we measured

The inputs are historical decisions with a predicted hit, a recorded fog
estimate and 1–160 fitted paths. We replayed the actual published map and
command, including planned waits. Rebuilding the residual correction made
every original command hit an opponent on its own estimate. The score is a
collision with any opponent on the referee map, holding positions fixed.
The same victim can contribute multiple times. A planned shot may never
launch. These are different samples from the [fresh search replay](ceiling-replay.md).

| Sample | Decisions | Original hits | Four maps, expanded menu | Median paired gain | Mean ± sample SD | Worst to best |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Jolly, before path 16 | 102 | 11 | 20 | 0 | +0.35 ± 0.80 | 0 to +3 |
| Caeli, before path 16 | 28 | 2 | 4 | 0 | +0.25 ± 0.46 | 0 to +1 |
| Jolly, through path 160 | 431 | 206 | 218 | 0 | +0.46 ± 1.24 | −1 to +4 |
| Caeli, through path 160 | 126 | 44 | 52 | +1 | +1.00 ± 0.76 | 0 to +2 |

We used Jolly seeds 517101–18 and 518201–08, and eight Caeli layouts
516301–08. The recordings come from earlier clients. We developed and
checked this experiment on both panels, so neither is a fresh confirmation.
The first four maps are one exploratory cost comparison. Dividing the 24
maps into six groups of four gave five to nine extra early hits on Jolly
and zero to three on Caeli. The groups share candidate planets and games.

## What changes the prediction?

Each ensemble member starts with the recorded fitted planets. Draw
additional planets using the recorded expected unseen count with stochastic
rounding. The pool contains up to 256 planets with uniform radius 20–40 and
the server mass law. Reject overlaps with fitted and selected planets,
previously reported player positions and nonterminal path samples. This
excludes impossible disks at those points but leaves some impossible
worlds, including disks between samples and incompatible contact events.

At up to 96 path bends spaced at least 100 units apart and at least 35 from
known surfaces, estimate the residual pull from the second difference of
full-tick positions minus the fitted planets' pull. Minimize the sum of
squared vector errors between the extra sources' pull and that residual,
dividing each vector by `0.01 + 0.15 × residual magnitude`. Run six sweeps,
trying 24 random replacements per extra source, accepting only improvements.
These weights and search budgets are heuristic. Each member is a local fit
starting from a random completion. They do not sample a calibrated posterior.

Finally, rebuild the bot's ordinary residual correction separately for each
member, with the recorded model scalars and the same prefix. Simulate all
commands on each member to preserve dependence. We only use the disclosed
map for scoring. The Brier score is the mean squared error of the fraction
of 24 maps predicting a hit by the original command.

| Input | Jolly Brier | Expected hits / observed | Caeli Brier | Expected hits / observed |
| --- | ---: | ---: | ---: | ---: |
| Random permitted completions | .298 | 60.5 / 206 | .185 | 17.7 / 44 |
| After exchanges | .214 | 105.3 / 206 | .099 | 33.3 / 44 |
| After exchanges and residual correction | .081 | 206.4 / 206 | .078 | 54.3 / 44 |

Exchanges improved Brier score on all 34 layouts relative to random
completions. Correction brought total predicted hits close to observations
on Jolly but overpredicted on Caeli. Matching the total alone says little
about calibration on individual decisions.

## Does the dependence matter?

Compare the original shot with the quickest different recorded hit costing
no more, taking at most 20 extra ticks and with recorded victim doom below
.04. Break time ties by speed. Treat the two outcomes as four categories
and sum squared probability errors across all four. Joint probabilities
count outcomes in the same maps. Independent probabilities multiply the
same ensemble's marginal rates.

| Panel | Pairs | Independent score | Joint score | Expected rescues, independent → joint | Actual rescues |
| --- | ---: | ---: | ---: | ---: | ---: |
| Jolly | 338 | .224 | .213 | 12.25 → 6.21 | 3 |
| Caeli | 102 | .192 | .169 | 3.83 → 1.42 | 1 |

A rescue means the alternative hits when the original misses. Across
layouts the mean change in four-category error was −.0107 on Jolly
(95% layout bootstrap −.0167 to −.0042) and −.0209 on Caeli (−.0340
to −.0085). The original and alternative still tended to fail together
more often than the model expected. Choosing a backup by joint rescue
probability instead of marginal hit probability gained nothing in total
on either panel. Both found six rescues on Jolly and one on Caeli.

## Choosing a different angle

Selecting the highest hit fraction among the original and qualifying
recorded hits, with ties favoring the original, gained only three hits on
Jolly and one on Caeli using 24 maps. Even hindsight found only ten and
two possible rescues. Adding the original speed at angle offsets of
±0.1°, ±0.3°, ±1° and ±3° raised those opportunities to 48 and 23.
Offsets can miss even on the current estimate. Across this larger set,
24 maps gained 24 hits and lost 14 on Jolly. Caeli gained seven and lost
none. Four maps gave the results in the first table.

As a separate check, we took the first eligible decision at or after
each [guarded inverse fit](evidence-inverse.md) on Jolly. With the scalar
integrator we applied the softened force inside diffuse spheres and excluded
them from collision checks. We tried choosing the first hit on that map,
falling back to the original if none hit. Another selector added its
binary prediction to the hit fraction of the 24 corrected maps.

| Prefix | Median fitted paths by decision | Original | Guarded fit alone | Combined |
| --- | ---: | ---: | ---: | ---: |
| 8 | 10 | 5 | 6 | 7 |
| 15 | 19 | 12 | 14 | 14 |
| 30 | 35 | 11 | 16 | 16 |
| 60 | 69.5 | 17 | 19 | 20 |

Each row covers 26 layouts. Prefixes can reuse a decision. This exploratory
comparison grants the guarded fit for free and combines an older settled
fit with a later live estimate. The stronger fit merits testing in its own
right. The small additional benefit from combining them is inconclusive.

## Can the shot arrive in time?

On Jolly we counted distinct opponent lives reachable by the selected
commands. Estimate launch at the later of planned energy availability and
search completion, at least one tick after dispatch. Drop launches across
our own death and arrivals after the victim's next recorded death or round
end. The first integration occurs at launch. Count ties. For work during a
wait we count only ensemble members that finished by planned availability,
falling back to the recorded shot when none finished.

| Paths | Maps | Median additional ms | Original | Free selection | Charge measured time | Use only planned wait |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1–15 | 4 | 29 | 9 | 11 | 10 | 11 |
| 1–15 | 24 | 167 | 9 | 12 | 11 | 12 |
| 1–160 | 4 | 60 | 115 | 114 | 48 | 114 |
| 1–160 | 24 | 356 | 115 | 116 | 33 | 115 |

All nine early rescues with four maps involved a planned wait. This gives
a specific opportunity to test, but repeated requests, later roster changes,
traffic and competing compute can erase it. The counts ignore interactions
among our shots, changed income, slot overwrites and stale observations.
Deadlines set by our own historical kills are especially restrictive.
The measured timing covers drawing planets, exchange, correction and
simulation. It excludes data preparation, alternative ablations and scoring.
A live implementation would need a way to interrupt unfinished work.

## Reproduction

In an isolated copy of `cb6ac61`, copy [ensemble.rs](../scripts/ceilings/ensemble.rs)
to `src/bin/ensemble.rs`. Use capture 2 of the [evaluation copies](ceiling-replay.md#limits-and-reproduction).
The replay reads the first N distinct completed paths for a decision with
N fitted paths, checking their receipt times, and positions received strictly
before its clock. Generate one file per layout in numeric seed order. The
optional [energy ledger](ceiling-energy.md#scope-and-reproduction) must match
that order. Use a single logical CPU per process for timing. Six concurrent
processes ran on Jolly and three on Caeli. On Caeli we set the temporary
estimator worker count to one.

```sh
cargo test --release --bin ensemble
cargo build --release --bin ensemble
target/release/ensemble "$db" > "$panel/$i.jsonl"
python3 scripts/ceilings/ensemble.py "$panel" --energy energy.json
python3 -m unittest discover -s scripts/ceilings -p test_ensemble.py
```

Bootstrap summaries use 2,000 whole-layout draws with Python seed 938.
The optional guarded-fit check used the temporary scalar simulator in
`/tmp/ein-ensemble.Mjbi1mHc/src/bin/shellcheck.rs` on Caeli and the
`hold/g*.json` fits. The ordinary ensemble script needs neither.

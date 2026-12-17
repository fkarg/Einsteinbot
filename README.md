# Einsteinbot

Einsteinbot is a Rust bot for [NewtonWars](https://github.com/Draradech/NewtonWars), a multiplayer artillery game where planets bend each shot. The bot learns a map from the trajectories all players produce, then uses that map to choose shots through the gravity field.

![Map inspector: the bot's gravity belief on live capture 57, every path of the map coloured by outcome, one glyph per true planet](docs/images/viewer-57-latest.jpg)
*The bot's estimated gravity field after 363 shot paths on one map of a recorded game (capture 57, four bots): 19 of 24 planets found, 5 missing, 1 extra estimate. Paths are coloured by outcome (red: hit a player, orange: hit a planet, white: left the field).*

## Quick start

Build and start [a local NewtonWars server](docs/usage.md#local-newtonwars-server) from the sibling checkout at `../NewtonWars`, or reuse an existing listener on port 3490. From this checkout:

```sh
cargo run                 # Aim and record on localhost:3490
cargo run -- --clients 3  # Run three bots on one local server
```

Press Ctrl+C once to stop and print the map report. To inspect the recorded decisions, run the viewer and open <http://127.0.0.1:8765>.

```sh
cargo run --bin map_viewer -- --db-path einsteinbot.sqlite3
```

## How it works

The bot reads the local pull from bends in completed shots, including shots from
other players. It fits planets that explain those bends, then uses its latest
map to simulate shots and choose when to fire. [Walk through one decision](docs/how-it-works.md)

## How well it works

The default single client uses a [sparse opening fit](docs/how-it-works.md#use-the-map-while-it-is-still-incomplete)
while the ordinary estimator learns in parallel. With one ordinary estimator
worker, the bot now [keeps refining sparse maps](docs/whole.md). Release
trials of the two policies on `1e9e768` plus the refinement changes gave
a median +2.25 kills/min on eight paired layouts at two CPUs. At ten CPUs
the same change lost a median 6.75 kills/min across 16 layouts, including
the first eight. The bot retains the 96-path handoff with multiple
estimator workers. Intermediate worker counts remain untested live.

In [duels against Gravitoast](docs/duel-speed.md#slower-blind-openers),
capping the first blind shot at speed 10 brought the second shot forward
by a median 1.8–2.0 seconds. Across 12 fresh paired layouts at two and
four CPUs, the median kill-rate difference was zero versus `b318a53`
after averaging the two budgets per layout.

In the earlier opening trial
(`16418fd` policy versus ordinary estimation), the paired median gain
was 4.5 kills in the first 15 seconds across 12 fresh layouts at rate 4
with two logical CPUs. Full-game results were less certain. The
[compute comparisons](docs/native-scaling.md) reuse eight of those layouts.

In one timed replay, the estimator found all 24 planets within 2 units after
128 paths. In a separate six-player live comparison at rate 8, adding background
wave candidates to ordinary search raised kills per minute from 35.1 to 45.1
across eight paired layouts. [Estimator workload and results](docs/benchmarks.md#estimator-keeping-up-in-real-time) · [Live targeting comparison](docs/benchmarks.md#live-targeting)

On three synthetic 24-planet worlds (seeds 7001–7003, 32 paths each), the
single-worker estimator took 11.96 seconds in total on arm64 macOS, down from
14.68 seconds in the baseline build (`3332b0a` → `cb06497`). All reported
accuracy metrics matched. [Results with one, two and four workers](docs/experiment-guide.md#estimator-cpu-time)

In [live games pinned to one core](docs/experiment-guide.md#cpu-limits-in-live-games),
the same change raised scoring from 33.2 to 39.3 kills/min against three sample
bots at rate 8. The optimized build scored more on 15 of 18 fresh paired layouts.

Skipping planets outside each raster row cut [residual field construction time](docs/experiment-guide.md#residual-raster)
by 43% on seven recorded games on macOS and 53% on eight others on Jolly.
This measures the raster step alone. Full estimator CPU time changed little.

Skipping empty rows in the [distance transform](docs/experiment-guide.md#distance-transform)
saved 14% of that step on macOS and 11% on Jolly across the same three
synthetic worlds. The 40-world paced replay showed no clear total CPU gain.

[One-time gravity calibration](docs/experiment-guide.md#choosing-a-gravity-loop)
cut replay CPU from 43.57 to 40.44 seconds on seven Mac captures. Three
Jolly captures showed little change (76.80 → 76.32 seconds). All 1,251
exported shot menus and choices matched the `e3379be` baseline.

With [adaptive search and refit timing](docs/experiment-guide.md#measured-aim-pressure)
(`cb06497` → `d32cf12`), one-core scoring rose from 40.7 to 43.4 kills/min on
18 other paired layouts. On the same layouts at half a core, mean aim time
fell from 333 to 280 ms. The half-core scoring difference was inconclusive.

Using [player spawns](docs/experiment-guide.md#spawn-positions-as-map-evidence)
in the uncertainty map reduced mean squared error for unseen pull at those
locations by 12.2% on 65 historical layouts and 12.1% on eight separate
Jolly layouts. The comparison used the fog calculation from `b0c71c7` as
baseline. Whole-map error changed by less than 0.1%.

[Refitting one new planet candidate](docs/experiment-guide.md#how-many-candidates-should-get-a-joint-fit)
instead of three reduced mean explored gravity error relative to a flat field
from .491 to .194 at 160 paths on 24 distinct recorded layouts. The two-worker
release comparison on Jolly used the three- and one-candidate builds based on
`f88c145` at 45 ms per path. Mean p90 publication lag rose from 47 to 101 ms.
In [18 fresh paired layouts](docs/experiment-guide.md#one-candidate-in-live-play-and-recorded-timing)
using those builds against Gravitoast and two Einsteinbot versions,
kills/min went from 32.33 to 34.75. The paired 95% bootstrap interval for
the difference spans −3.08 to +7.58. These games preceded the
[overlap fix](docs/experiment-guide.md#stalls-and-the-overlap-barrier)
in `e328c4a`.

## Where to go next

- [Run the bot or replay a capture](docs/usage.md) for setup, options, recording, and offline tools.
- [Inspect an aim](docs/map-inspector.md) to compare the estimated map and predicted shot with what happened.
- [Read the math](docs/estimator-and-targeting.md) for the gravity model, path measurements, and planet fitting.
- [Check the runtime contracts](docs/runtime-contracts.md) for how the estimator, targeting, and client work together.
- [Browse experiments and lessons](docs/experiment-guide.md) for failed ideas, adopted changes, and links to the detailed records.

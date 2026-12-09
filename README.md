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

```mermaid
flowchart LR
    A[Observed shot paths] --> B[Curvature rows<br/>one per tick]
    B --> C[Likelihood<br/>rounding + interpolation<br/>+ unseen planets]
    C --> D[Planet search<br/>births and deaths<br/>ranked by evidence]
    D --> E[Belief: one map<br/>plus residual correction]
    E --> F[Simulate candidate shots]
    F --> G[Fire the best predicted hit]
    G -. new path .-> A
```

NewtonWars computes gravity as the sum of the planets’ pulls, $a(p) = \sum_j m_j(c_j-p)/\lVert c_j-p\rVert^3$. The estimator compares each shot’s observed curvature with the weighted field over its neighboring ticks. The likelihood accounts for rounded positions, interpolation between samples, and the smooth pull of planets still missing from the map. A resumable background search adds or removes planets when the evidence improves, and publishes updated beliefs as paths arrive.

Targeting adds a residual correction learned from observed paths to the fitted gravity field. It ranks candidate hits by flight time, impact offset, and the target’s inferred bounty, then checks who will still be there when the shot lands. RK4 orders promising controls on mature maps. Final collision checks use the server’s 25-substep velocity-Verlet scheme. The bot resets its belief when it detects a new map. [Model and derivation](docs/estimator-and-targeting.md) · [Runtime contracts](docs/runtime-contracts.md)

## How well it works

Disclosed-map replays score fitted maps and candidate shots against the true planets. Live rounds also include player movement, competing shots, and command timing.

- **Planet discovery.** In the P13 replay of capture 55’s first map, all 24 planets were within 2 units after 128 paths, with no spurious planets. The prior estimator found 16 within 2 units after all 545 paths under the same arrival pacing. Across the wider held-out set, P13 cut spurious estimates from 7 to 2 at 60 paths, with a recall dip at 16–32 paths. [Estimator results](docs/benchmarks.md#estimator-planets-found) · [Real-time replay](docs/benchmarks.md#estimator-keeping-up-in-real-time)
- **Opening birth priority.** In an optimized M4 replay at 85 ms per path, the first useful field estimate arrived a median **6.8 ms earlier** across four distinct recorded maps and **20 ms earlier** across eight synthetic maps, with two repeats per layout. The threshold is half the flat-map error in explored space. The captured median final field error was effectively unchanged. [Build, workloads, and limitations](docs/brainstorms/2026-12-03-performance-architecture.md#broader-m4-opening-replay)
- **Estimator noise fit.** Accumulating each innovation as the Kalman filter computes it reduced median mature noise-fit time from **11.4–11.8 ms to 8.9 ms** in two optimized M4 replays of the same recorded map. Deterministic estimator checkpoints agreed on three distinct layouts. [Noise-fit experiments](docs/brainstorms/2026-12-03-performance-architecture.md#december-9-noise-fit-follow-up)
- **Capture recording.** In a paced one-minute replay of capture 280, the optimized recorder with coverage history and 50 ms batches wrote **41.42 MiB**, down from **93.92 MiB** at `af4b39e`. The resulting database shrank from **30.73 to 10.04 MiB**. All 4,410 records matched after restoring decision history. This was one recorded map and one run per build. The measurement counted SQLite writes including the rollback journal, with no socket traffic or aim searches. [Recording format](docs/usage.md#recording)
- **Concurrent capture access.** In a second optimized comparison on that same recorded minute, enabling WAL reduced SQLite writes from **41.49 MiB** at `8b0aa35` to **35.89 MiB**, including checkpoints and close. Both builds used full commit synchronization, retained the same **10.04 MiB** database, and reproduced all 4,410 records. One run per build, with no concurrent viewers, socket traffic, or aim searches. [Live viewer access](docs/usage.md#recording)
- **Terminal display.** In an optimized macOS arm64 test with 16 bots and 40 input messages, the median snapshot and redraw fell from **108 to 93 µs** at 120×40 and from **64 to 57 µs** at 80×24 versus `82afcb0`. Five batches per size used a Ratatui test backend, without terminal I/O or gameplay. [Live view](docs/usage.md#live-view)

### Targeting

- **Residual correction.** P17 improved disclosed-map hit counts on five maps from four independent games, mostly in the first half of each map. In a later replay, small corrections cut median 40-tick error from 0.052 to 0.0053 world units on shots from different launch sites. [Hit replay](docs/benchmarks.md#targeting) · [Held-out trajectories](docs/benchmarks.md#residual-correction-on-held-out-shots)
- **RK4 proposal ordering.** On 173 mature decisions from four independent maps, serial aim p95 fell from **445 to 75 ms** and confirmations rose from 125 to 128. The replay fixed player positions and measured aim compute. It excluded queueing and command delivery. [Builds, fallbacks and worker comparison](docs/benchmarks.md#targeting)
- **Long-round compute.** In one paired 105-second, eight-client run on the same layout, aim p95 fell from **4,509 to 245 ms** and non-self kills rose from 15 to 62. [Workloads and build details](docs/benchmarks.md#long-round-compute)
- **Firing control.** Counting energy locally, arming shots two ticks ahead and dropping the map wait cut the median delay from affordable energy to launch from **42 ticks to 1**. The test used four alternating pairs of 120-second runs on a local server at rate 4, one bot against three sample bots, with 10 maps per arm and development builds on a loaded host. Kills per minute showed no loss: a paired mean of +1.4, against a pair spread of about 9. A pre-registered follow-up of 60 seeded pairs with identical maps (against an older build that also lacked one later fix) measured **+0.75 kills per minute** [+0.06, +1.44]. [Live results](docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#p6-results)
- **Hit model, hit centring and opponent shot forecasts (P7–P9).** In disclosed-map replays the hit model added 97 true hits and the forecasts cut shots at already-doomed targets from 81 to 37. In games, 60 seeded pairs each against three sample bots showed no significant kills/min change: +0.42 [−0.40, +1.23] for centring plus forecasts, then +0.13 [−0.82, +1.09] for the hit model. [Results](docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#h2-results)
- **Background wave candidates.** In Jolly release builds on 16 independent six-player layouts, eight pairs per rate, supplementing ordinary search raised kills/min from **35.1 to 45.1 at rate 8** and from **25.0 to 29.7 at rate 4**. The rate-4 interval still allowed a small loss. Search p95 changed by +2 and −3 ms, respectively. [Builds, workloads and timing](docs/brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave)
- **Cancel obsolete aims.** On eight fresh paired six-player rate-8 layouts on Jolly, cancelling ordinary aims after a roster change cut the already-affordable request-to-launch p95 from **334 to 200 ms**. Every layout had a lower share of these launches taking at least 200 ms. Kills/min rose from 44.8 to 47.4, with a paired 95% interval of −7.9 to +13.1 for the difference. [Builds and timing](docs/brainstorms/2026-11-13-newtonwars-bot.md#cancelling-obsolete-aims-and-searching-nearly-affordable-controls-first)

## Further documentation

| Document | Contents |
|---|---|
| [Usage](docs/usage.md) | Server setup, configuration, recordings, reports, and tools |
| [Map inspector](docs/map-inspector.md) | Inspect beliefs, uncertainty, and shot outcomes |
| [Runtime contracts](docs/runtime-contracts.md) | Transport, recording, estimation, and targeting behavior |
| [Estimator and targeting model](docs/estimator-and-targeting.md) | Terminology, physics, likelihood, search, and aiming |
| [Benchmark results](docs/benchmarks.md) | Measured results, build provenance, and limitations |
| [Estimator evaluation](docs/estimator-evaluation.md) | Scorecard and measurement semantics |
| [Estimator experiments](docs/estimator-experiments.md) | Detailed experiment logs |
| [Design log](docs/brainstorms/2026-11-13-newtonwars-bot.md) | Decisions, research, and open questions |

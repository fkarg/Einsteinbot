# Einsteinbot

Einsteinbot is a Rust bot for [NewtonWars](https://github.com/Draradech/NewtonWars), a multiplayer artillery game where planets bend each shot. The bot learns a map from the trajectories all players produce, then uses that map to choose shots through the gravity field.

## Quick start

These commands assume a [NewtonWars](https://github.com/Draradech/NewtonWars)
server on `localhost:3490`. [Set up a local server](docs/usage.md#local-newtonwars-server)
if you need one. From this checkout, use a Rust toolchain with Cargo and
support for the 2024 edition. Pick one command to build and join.

```sh
cargo run                 # Another player is already there
cargo run -- --clients 3  # Empty local server that accepts multiple clients
```

A lone bot waits for a target. When shots start landing, the terminal
shows the paths seen and the number of planets the bot thinks it found.
Three clients share one estimate. A single client also tries a second
way of [finding hidden planets](docs/how-it-works.md#use-the-map-while-it-is-still-incomplete).

## Inspect a game

Let at least three shots finish on the same map. Shorter recordings are
discarded. Press Ctrl+C once for the map report, then run

```sh
cargo run --bin map_viewer -- --db-path einsteinbot.sqlite3
```

Open <http://127.0.0.1:8765>, select a capture and click a path.
On maps with fog estimates, the orange shading shows where that shot
helped rule out hidden planets.
Use Shift+← and Shift+→ to step through decisions. [Review a miss](docs/map-inspector.md#shot-review)
or [learn how the bot reads a bend](docs/how-it-works.md).

For the comparison with real planets shown below, start the server with
`sendplanets 1`. The bot still learns the map from shots.

![Map inspector: the bot's gravity belief on live capture 57, every path of the map coloured by outcome, one glyph per true planet](docs/images/viewer-57-latest.jpg)
*After 363 paths the bot found 19 of 24 planets and added one that wasn't
there. In this overview red paths hit players, orange paths hit planets
and white paths left the field.*

## How well does it play?

In [duels on 12 maps](docs/experiment-guide.md#when-speed-costs-time),
Einsteinbot led [Gravitoast](https://github.com/Xyz00777/Gravitoast)
by a median 1.5 kills per minute at both CPU budgets tested.

One of the biggest gains came from redrawing the map from scratch as the
first shots arrived. In a separate four-player test on 12 maps, that change
gained a median **4.5 kills in the first 15 seconds**. The advantage over
a full round was less certain. [Builds, conditions and results](docs/benchmarks.md#live-policy-comparisons)

## Follow a question

| Question | Start here |
| --- | --- |
| How can you aim around something invisible? | [One decision, from observation to launch](docs/how-it-works.md) |
| Which shortcuts work, and what did they replace? | [Experiments and lessons](docs/experiment-guide.md) |
| How do the two solvers extract gravity? | [Derivations and worked equations](docs/estimator-and-targeting.md) |
| What would unlimited compute buy? | [Performance limits and open experiments](docs/performance-ceilings.md) |
| How do I reproduce a result? | [Tools and options](docs/usage.md) · [Estimator scorecard](docs/estimator-evaluation.md) · [Tournament protocol](docs/tournament.md) · [Research archive](docs/research-archive.md) |
| Where does the code make each decision? | [Runtime contracts and source map](docs/runtime-contracts.md) |

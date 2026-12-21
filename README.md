# Einsteinbot

**How do you aim around planets you can't see?**

Einsteinbot plays [NewtonWars](https://github.com/Draradech/NewtonWars),
a multiplayer artillery game. It watches how gravity bends everyone's
shots, sketches the hidden planets and tries out routes to the next target.

[![A recorded NewtonWars round. Hundreds of curved shots weave between bright islands of gravity.](docs/images/game-57.jpg)](docs/images/viewer-57-latest.jpg)

*Each thin line is a shot. The bright spots are where the bot thinks
gravity is strongest. Can you spot the planets it missed?*
[Reveal the gaps](docs/experiment-guide.md#learning-the-map)

## Quick start

With a NewtonWars server on `localhost:3490`, run **one** of these from
the checkout using Rust and Cargo with 2024 edition support.

```sh
cargo run                 # Join another player
cargo run -- --clients 3  # Give an empty local game three players
```

A lone bot waits for an opponent. [Set up a local server](docs/usage.md#local-newtonwars-server)
if you need one.

## Replay a shot

Let at least three shots finish on the same map so the bot keeps the
recording. Press Ctrl+C once, then start the inspector.

```sh
cargo run --bin map_viewer -- --db-path einsteinbot.sqlite3
```

Open <http://127.0.0.1:8765> and choose a recording. Click one of your
bot's paths and select **Open decision #…**. Compare the dashed prediction
with the solid white flight. Use Shift+← and Shift+→ to step between decisions.

## Explore

- [How it works](docs/how-it-works.md) — see how a predicted hit turned into a miss.
- [What makes it fast?](docs/experiment-guide.md#what-makes-einsteinbot-fast) — browse the shortcuts that worked and the ideas they replaced.
- [What's still hard](docs/performance-ceilings.md) — compare live play with more compute, a revealed map and hindsight.

<details>
<summary>How well does it play?</summary>

In duels on 12 maps, Einsteinbot led [Gravitoast](https://github.com/Xyz00777/Gravitoast)
by a median 1.5 kills per minute at both CPU budgets tested.

In a separate four-player test on 12 maps, redrawing the map early gained
a median **4.5 kills in the first 15 seconds**. The full-round advantage
was less certain.

In an 18-pair four-player self-play test (`342fb6b` vs `aa35d26`, 2 CPUs,
40 s, rate 4), Wave-1 optimizations cut focal CPU by **7.3%** (55 → 51 s/game)
and moved full-round scoring from **37.8 to 39.9 kills/min** (median +2.25,
95% CI [−3.83, +7.58], 11/1/6), with the strongest gain in the 15–30 s handoff
window (+7.11 kills/min, 10/3/5), backed by **1.59–1.92×** faster offline
estimator fits and **1.77–8.60×** faster wave and targeting workloads.
[Builds, conditions and results](docs/benchmarks.md#live-policy-comparisons)

</details>

<details>
<summary>Technical reference</summary>

- [Client options and offline tools](docs/usage.md) · [Inspector controls](docs/map-inspector.md)
- [Engineering the last millisecond](docs/engineering.md) — a tour of the shortcuts inside the bot.
- [Mathematical derivations](docs/estimator-and-targeting.md) · [Code and runtime behaviour](docs/runtime-contracts.md)
- [Estimator scorecard](docs/estimator-evaluation.md) · [Tournament protocol](docs/tournament.md) · [Research archive](docs/research-archive.md)

</details>

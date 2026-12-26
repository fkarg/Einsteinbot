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

Refusing shots that would probably arrive after the target or the shooter died
raised scoring from **51.5 to 56.8 kills/min** per bot (+5.3 ± 1.4, better in
22 of 24 full five-minute rounds between four Einsteinbots, build `b86124a`).

In a separate four-player test on 12 maps, redrawing the map early gained
a median **4.5 kills in the first 15 seconds**. The full-round advantage
was less certain.

With four clients in one process, giving them the fast opening map raised
scoring in the first 20 seconds from **15 to 34 kills/min** per bot on six
matched maps. The rest of the round was not measured.

In a 24-pair four-player self-play test (`7866fd2` vs `aa35d26`, 2 CPUs,
40 s, rate 4, 24 hidden planets), cumulative Wave-1 + Wave-2 optimizations
cut focal CPU by **26.3%** (57 → 42 s/game), raised full-round scoring from
**42.7 to 48.2 kills/min** (+5.50 mean, median +10.5, 95% boot CI
[+0.63, +10.2], 15W/0T/9L), lifted opening (`0–20 s`) scoring from **33.2 to
41.9 kills/min** (+8.62, 18W/0T/6L), and trimmed energy per shot from **11.6
to 10.7** (+11.8% kills per 100 energy). Offline, estimator fits are
**2.35–3.21×** faster (4.20× faster than Wave-1 at 120 paths), paced p90 lag
dropped **3.74×** (53.5 → 14.3 ms), and replay hits per 100 energy rose
**25–40%**.
[Builds, conditions and results](docs/benchmarks.md#live-policy-comparisons)

</details>

<details>
<summary>Technical reference</summary>

- [Client options and offline tools](docs/usage.md) · [Inspector controls](docs/map-inspector.md)
- [Engineering the last millisecond](docs/engineering.md) — a tour of the shortcuts inside the bot.
- [Mathematical derivations](docs/estimator-and-targeting.md) · [Code and runtime behaviour](docs/runtime-contracts.md)
- [Estimator scorecard](docs/estimator-evaluation.md) · [Tournament protocol](docs/tournament.md) · [Research archive](docs/research-archive.md)

</details>

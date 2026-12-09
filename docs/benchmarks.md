# Benchmark results

Selected measurements behind the current design. Each result describes the
builds and workload in its linked report. The live measures come from paired
games; replay measures hold the input paths or decision snapshots fixed.

## Estimator: planets found

The correlated-noise model reduced spurious planets from **7 to 2** at 60 paths
in a held-out panel of 13 worlds (eight synthetic and five captured), while
total true planets found within two units rose from **272 to 283**. Recall was
lower at the 16- and 32-path checkpoints. [Panel and build details](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-planets-found)

## Estimator: keeping up in real time

On a timed replay of capture 55's first map, feeding one completed path every
110 ms, the estimator found all **24 planets within 2 units after 128 paths**.
The preceding fit had found 16 within two units after all 545 paths because it
fell behind. This result is one independent game. [Timed replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-keeping-up-in-real-time)

## Estimator: fog of war

The inspector's fog model was calibrated on 24-planet maps. In the held-out
set it underestimated the number of unseen planets by about one on average.
Unseen-planet risk and local fit uncertainty are separate displays.
[Calibration](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#estimator-fog-of-war)

## Targeting

Adding the residual field improved disclosed-map hit counts on five maps from
four independent games, with most of that gain in the first half of each map.
In a separate held-out trajectory test, small corrections reduced median
40-tick path error from **0.052 to 0.0053 world units**.
[Hit replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#targeting) · [Held-out trajectories](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#residual-correction-on-held-out-shots)

### Candidate search and verification

On 173 mature decisions from four independent maps, using RK4 to order proposals
cut serial search p95 from **445 to 75 ms**. Confirmed hits rose from 125 to 128.
The replay fixed player positions and measured search time without worker
queueing or command delivery. [Builds and fallbacks](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#candidate-search-and-verification)

### Live targeting

- **Background wave candidates.** Eight paired six-player layouts at rate 8 went from **35.1 to 45.1 kills per minute**. Eight separate rate-4 pairs went from **25.0 to 29.7**, with the interval still allowing a small loss. [Workload and builds](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave)
- **Firing control.** The energy ledger, scheduled sends and removal of the map wait reduced median affordability-to-launch delay from **42 ticks to 1** in four alternating local run pairs. A separate 60-pair follow-up found **+0.75 kills/min** with a 95% interval of +0.06 to +1.44 against an older build that also lacked one later fix. [Firing trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#p6-results) · [Confirmation](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-04-compute-tiers-and-precompute.md#h1-results-harness-and-p6-confirmatory-2026-12-04)
- **Stale aim cancellation.** In eight fresh paired rate-8 layouts, already-affordable request-to-launch p95 fell from **334 to 200 ms**. The change in kills per minute was inconclusive. [Roster changes](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#cancelling-obsolete-aims-and-searching-nearly-affordable-controls-first)

## Server byte budget

A 50-minute loop with three bots on non-exempt addresses (44 full maps)
logged no rate-limit disconnect or byte-deferred shots. The lowest modeled
credit was 506 of 512 bytes. [Settings and limitations](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#server-byte-budget)

## Map changes

With disclosures hidden, the detector found **294 of 294** recorded later
boundaries with no false boundary. It found all 11 end cards, with a median
delay of 2.4 seconds from the last finished shot. Thirteen false end-card
detections caused 6.7 seconds of pauses in captures 36–57. [Replay results](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#map-changes)

## GPU screening experiments

On eight recorded decisions, Metal readback made the opening screen slower than
three M4 CPU workers. A few mature batches ran faster, but the improvement was
inconsistent once CPU hit confirmation was included. [Hardware and workloads](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#gpu-screening-experiments)

See [Experiments and lessons](experiment-guide.md) for trials that did not earn
a place in the default. The [full benchmark archive](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md)
includes recording overhead, UI timings, and other component comparisons.

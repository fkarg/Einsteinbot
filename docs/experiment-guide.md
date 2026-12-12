# Experiments and lessons

Use this guide to find out why a technique is in the bot, why another stayed a
prototype, or what a test could actually tell us. The linked reports carry the
workloads, builds, and caveats. Some commands in the dated logs belong to the
experiment's revision. For current tools, start with [Usage](usage.md#offline-tools).

## Learning the map

| Idea | What we learned |
|---|---|
| Fit whole trajectories by simulation | Short simulated fits can be useful on clean simple worlds, but cost more and can amplify a small early error. The bot fits local bends along observed paths. [Likelihood comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/likelihood-value-probe.md#recommendation) |
| Count nearby samples as independent evidence | Smooth missing gravity made neighbouring errors move together. The old likelihood treated this as too many votes for extra planets. Correlated model error cut spurious finds, with a recall dip midway through the held-out replays. [Before and after](benchmarks.md#estimator-planets-found) |
| Rebuild the map from scratch as more paths arrive | Rebuilds sometimes found better maps, but interrupted the flow of fresh beliefs. A resumable search kept maps available under timed arrivals. Later audits under the new likelihood showed too little benefit for their cost and are off by default. [Resumable search and audit history](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md#results) |
| Start a planet candidate at an unexplained impact | Some contacts helped the estimator discover a planet earlier under a tight work budget. Extra layouts exposed losses in final recall and field accuracy. The option remains an offline prototype. [Contact experiment](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md#unmatched-contacts-as-birth-seeds) |
| Reuse the previous noise fit's starting point | The warm start saved compute but sometimes steered the planet search toward a worse field. A guard removed most of the time savings and still left accuracy losses, so the default kept its prior start. [Paired archive replay](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#noise-warm-start-across-the-disclosed-archive) |

## Aiming and firing

| Idea | What we learned |
|---|---|
| Wait for a better map before aiming | A staged wait reduced delays against a fixed wait. Both policies are historical. The live bot starts with the latest published belief for the round and lets the estimator work in parallel. [Staged wait trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/benchmarks.md#historical-map-wait-experiments) · [Current dispatch contract](runtime-contracts.md#aim-dispatch-and-background-work) |
| Build routes before energy arrives | Background proposals can help, but giving a prepared hit a separate shortcut changed which shots won. Using wave candidates inside ordinary search retained its ranking and improved kills/min in the rate-8 six-player panel. [Policy comparison](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#why-ordinary-and-prepared-wave-targeting-play-differently) · [Paired games](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#six-player-confirmation-of-the-client-wave) |
| Skip the slower full search when a shortlist finds nothing | The gate saved many exact integrations in replay. In paired games it showed no clear improvement in launch timing or strength, so full fallback stayed. [Exact fallback pilot](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#exact-targeting-fallback) |
| Re-aim every time an opponent launches | The pilot cancelled far more work and showed no clear strength gain. A selective version found very few viable replacements in the archive. [Blanket trigger](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#opponent-launch-re-aim) · [Selective trigger](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#selective-replacement-on-an-opponent-launch) |
| Veto a queued shot using a fresher map | New beliefs often gave a better prediction for the same shot. Even a veto requiring two successive predictions of a miss would have blocked real kills in the fresh layouts. [Fresh-belief trace and shadow test](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#fresh-belief-before-the-send) |
| Spend energy to learn the field | Probe paths often improved field estimates near the path. On the observed probe sample they did not change replayed shot outcomes, and opening speed-3 probes lost kills in a small live screen. [Value of a public trajectory](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#marginal-value-of-a-public-trajectory) · [Opening probe trial](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#five-second-opening-dispatch-and-speed-3-probe-screen) |
| Poll sooner for energy confirmation | Shorter waits helped in some layouts. In the byte-accounted canary it reduced some held-shot delays, but the improvement across layouts missed the all-launch timing target. The existing cadence stayed. [Byte-accounted canary](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md#december-9-confirmation-poll-canary-with-referee-byte-accounting) |
| Move the coarse screen to the GPU | Kernel timings alone missed the cost of staging and reading results back. The measured CPU screen remained faster in the opening batches tested on M4. [GPU trials](benchmarks.md#gpu-screening-experiments) |

## Estimator CPU time

The estimator skips the interior penalty scan when the planet cannot reach the
bounding box of a path’s tick segments. It also filters three derivative columns
per axis together, sharing the filter coefficients and keeping separate states.

We compared release builds of `devtool` on arm64 macOS. Each cell sums three
independent synthetic worlds (seeds 7001–7003), with one run per world and build.
We alternated build order and ran each replay separately.

| Workers | Wall seconds before (`3332b0a`) | Wall seconds after (`cb06497`) | CPU seconds before | CPU seconds after |
|---:|---:|---:|---:|---:|
| 1 | 14.68 | 11.96 | 14.68 | 11.94 |
| 2 | 9.89 | 8.18 | 15.03 | 12.36 |
| 4 | 7.38 | 6.20 | 16.51 | 13.53 |

Run `devtool eval --mode estimator --world synth:7001:24 --paths 32 --threads 1 --no-cache`
with each seed and worker count. All nine pairs matched on reported accuracy and
evaluation counts. Worker count limits estimator parallelism. These replays let
each fit finish and do not measure live targeting contention on a pinned core
or kills per minute.

## Full records

The links above point to the evidence for each decision. Use the
[benchmark summary](benchmarks.md) for representative measurements of the
current design and the [tournament protocol](tournament.md#9-history-and-strength-tournament-protocol)
for live strength comparisons.

The [main session log](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md),
[estimator experiment tables](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/estimator-experiments.md), and
[performance studies](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-12-03-performance-architecture.md)
are preserved at Git revision `b066bbb`.

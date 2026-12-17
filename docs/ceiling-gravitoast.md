# What does Gravitoast consistently do better?

> This study predates the sparse opening. The [duel follow-up](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/duel-speed.md) tests faster shots against Gravitoast after accounting for recharge.
> [Research archive](research-archive.md) · [Current limits](performance-ceilings.md) · [Original snapshot](https://github.com/fkarg/Einsteinbot/tree/54004c22ff79aa00e69164049371be9613a73fbe/docs)

**Gravitoast lands its successful shots sooner. Einsteinbot earns more kills per minute on 23 of 26 layouts.** The most promising question is when a faster shot would win a contested target before it moves, at a cost that still leaves a good next shot.

## Observed in the same games

Each column gives the median over 26 rounds. The difference is the median of within-round differences, Gravitoast minus Einsteinbot. They shared a map and opponents but occupied different positions and had different energy histories.

| Per round | Gravitoast | Einsteinbot | Paired difference | Gravitoast higher |
|---|---:|---:|---:|---:|
| Kills/min | 21 | 36 | −15.75 | 2, one tie |
| Points/min | 26.25 | 42 | −15 | 3 |
| Seconds to first kill | 11.58 | 8.01 | +3.37 | 21 |
| Deliberate launches | 25.5 | 51.5 | −23 | 0 |
| Mean launch speed | 15.76 | 10.59 | +5.03 | 26 |
| Kills per deliberate launch | 0.521 | 0.475 | +0.023 | 14 |
| Kills per 100 launch energy | 3.28 | 4.42 | −1.48 | 3 |
| Points per kill | 1.30 | 1.13 | +0.16 | 20 |
| Median distance to selected target, reconstructed | 582 | 654 | −78 | 3, one tie |
| Median successful path length in samples, reconstructed | 27.25 | 42 | −16 | 0 |

The paired kills/min difference averaged −15.06 with sample SD 9.28. Its median was −15 in the 18-game cohort and −21 in the eight-game cohort. Gravitoast made 353 kills from 694 deliberate launches and Einsteinbot 614 from 1,290. These yields include debris kills. This comparison uses launch receipts strictly before the referee round end. The [energy ledger](ceiling-energy.md) counts three more Einsteinbot launches received exactly at the boundary or 16 and 34 ms later, for 1,293 in total. Gravitoast fired below speed 10 only 14 times, Einsteinbot 616 times. Faster flight came with fewer attempts and a later first kill.

**The apparent bounty advantage largely disappears when comparing common victims.** Against Bohr and Curie, 51 of 252 Gravitoast kills paid a bonus (20.2%), as did 86 of 411 Einsteinbot kills (20.9%). Against each other, the figures were 51/101 and 7/203. NewtonWars rewards killing the leader, with deaths breaking ties (`simulation.c`, `CONFIG_EXTRAPOINTS_BEST`). A bot that leads often is itself a valuable target. The aggregate gives little reason to copy a bounty policy.

## Where the approaches disagree

**Reconstructed from launch records.** For each Bohr or Curie spawn that both bots targeted, compare their first launches at that location. In 60 cases across 25 games they fired within 200 ms of each other. Each bot got the next kill on that victim 24 times. Another outcome or the round ending accounts for 12. The closer shooter took 40 of the 48 credited to the pair. Of those wins, we could link the opening projectile itself to 23 for Gravitoast and 12 for Einsteinbot. Unmatched wins can include follow-ups, incidental hits and incomplete attribution.

Widening the window to 500 ms gives 123 contests and a 58–46 edge for Gravitoast. The closer shooter took 80 of those 104. **Gravitoast won from farther away 12 times. In ten of those Einsteinbot launched below speed 10.** In the same situations where Einsteinbot was closer and used a cheap shot, Einsteinbot also won 13 times. These are selected events within games. Neither player had the other's menu of shots.

**Inference and test.** A blanket speed floor would discard many opportunities. The narrower question is whether a more expensive route was already affordable when a competitor was about to beat a cheap one. Replay all shared contests, including the cheap wins. Freeze information at decision time, reconstruct the fastest feasible alternative to the same spawn and include its wait to launch. Score against observed target disappearance and charge the added energy against the next launch. Count layouts with a net gain. Exclude cases where the alternative arrives only after disappearance. A replay can identify races worth testing live, but cannot resolve ensuing respawns or energy transfers.

## Reference check and reproduction

- On 2026-12-17 the GitHub default branch pointed to [7aecdfee](https://github.com/Xyz00777/Gravitoast/tree/7aecdfee2b3bf6685191ab0933b5a42181f46247). Both Jolly binaries labeled `7aecdfe-native` had SHA-256 `c353b2feb67363465a45bf040d515eff93b53d564a9e86583117e14b2839e253`. This checks identity across runs. Build provenance relies on the manifests.
- The [hidden-field solver](https://github.com/Xyz00777/Gravitoast/blob/7aecdfee2b3bf6685191ab0933b5a42181f46247/src/strategy.rs#L1660-L1705) is hybrid. In exact mode it sums planet forces near flybys and, with 24 fitted planets and adaptive tiles off, throughout the grid domain. Other samples can use interpolated gravity. [The speed gate](https://github.com/Xyz00777/Gravitoast/blob/7aecdfee2b3bf6685191ab0933b5a42181f46247/src/bot.rs#L4716-L4721) generally applies after four paths, with [exceptions for short verified shots](https://github.com/Xyz00777/Gravitoast/blob/7aecdfee2b3bf6685191ab0933b5a42181f46247/src/strategy.rs#L59-L81). These measurements cannot isolate gravity accuracy from shot policy.
- Both cohorts used loopback, two cores per bot, 24 hidden planets, rate 4 and 40 seconds per round. Gravitoast ran with `--action-byte-rate 16`. All 1,035 sampled telemetry reports showed 16 B/s refill and at least 300.2 bytes remaining. Sustained byte starvation looks unlikely. The [earlier remote-policy comparison](https://github.com/fkarg/Einsteinbot/blob/54004c22ff79aa00e69164049371be9613a73fbe/docs/experiment-guide.md#gravitoast-and-worker-allocation) found different CPU use and kill rates. This result applies to this configuration and field.
- On Jolly use `/tmp/ein-adapt.ThXR6Y/fresh/p000-single` through `p017-single` (517101–18, `f88c145-breadth-single`) and `/tmp/ein-count.WAB3BI/pilot/runs/p000-control` through `p007-control` (518201–08, `9fc202b-removal-off`). Both include Bohr `9cb828c` and Curie `e3379be`. Read `game.json`, round 1 referee kills excluding suicides from `server.log`, and both players' in-round `shot_begin` events in `einstein.sqlite3`, excluding debris as in [the harness](../scripts/harness/metrics.py). Sum launch speeds for energy. Count a bonus when points exceed one.
- Match Gravitoast by speed and unique logged aim within 0.006° in `gravitoast.log`, snapping target coordinates to a reported position within 0.08 units (681/694). Use Einsteinbot's most recent matching speed and angle within 0.003° in `target_decision.choice` from 2 s before to 10 ms after launch and its predicted victim's current position (1,282/1,290). Exclude stale locations from contests. Use the first referee death of that victim from 10 ms before the later launch onward.
- For successful flight length, require a unique deliberate `shot_fin` for the killer within 12 ms of the kill. Match the launch by player, angle and speed, breaking ties by elapsed time closest to the trace length at 60 Hz. This links 331/353 and 568/614 kills. Repeating with 6 and 20 ms preserved shorter Gravitoast median paths on every layout and the 23–12 opening-projectile result. Raw logs are temporary workstation artifacts.

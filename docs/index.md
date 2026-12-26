# Einsteinbot

**How do you aim around planets you can't see?**

Einsteinbot plays [NewtonWars](https://github.com/Draradech/NewtonWars), a multiplayer artillery game. It watches how gravity bends everyone's shots, sketches the hidden planets, maintains map uncertainty, and uses the latest belief to choose shots.

[![A recorded NewtonWars round. Hundreds of curved shots weave between bright islands of gravity.](images/game-57.jpg)](images/viewer-57-latest.jpg)

## Start here

- [How Einsteinbot learns and aims](how-it-works.md) — visual walkthrough of a shot, gravity inference, and aiming.
- [Interactive performance timeline](timeline.md) — points/min, kills/min, shot efficiency, CPU/game, and consecutive head-to-head deltas across development history.
- [Experiments and lessons](experiment-guide.md) — what makes the bot fast, measured tradeoffs, and dead ends not to repeat.
- [Engineering the last millisecond](engineering.md) — inner-loop shortcuts behind map fitting, targeting, and firing.
- [Benchmarks](benchmarks.md) — live self-play, arena, and offline workload numbers.
- [Performance ceilings](performance-ceilings.md) — comparing live play with more compute, a revealed map, and hindsight.
- [Usage and development builds](usage.md) — running the bot, local server setup, and offline tools.

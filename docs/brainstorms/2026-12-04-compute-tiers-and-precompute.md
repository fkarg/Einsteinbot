# Compute tiers, opening fits and targeting precompute

Started 2026-12-04. Follows [performance architecture](2026-12-03-performance-architecture.md#sustained-opening-field-and-yielded-slices).

## Goal and scope

Use spare CPU to raise accuracy early and mid game while keeping shot latency low late game. Scope covers the opening birth search, compute tiers and priority, targeting precompute after a spawn is known (wave, Pareto shot sets, cheaper verification), cache keys that match random spawns, and energy-poll cadence.

## Execution

- Mode: sequential with parallel subagents on disjoint files. The main session orchestrates, reviews and talks to the user.
- Checkout policy: concurrent writers use worktrees under `.claude/worktrees/` (repo convention, global CLAUDE.md git section). Reviewed work lands on local `main`; no push without a request.

## Facts (2026-12-04)

- Live, M4 Low Power Mode, 1 bot vs 3 sample bots, 4 min: 1.9 of 10 cores on average (0.05–3.8 per 10 s). No thread QoS is set. Low Power Mode roughly halves throughput; compare arms, not absolute ms.
- Spawns: every spawn and respawn is a fresh uniform draw inside a potential band `[0.9·mean, +40]` with 208-unit spacing (NewtonWars `simulation.c:136-197`); planets re-roll every round. 99.4% of 1,913 recorded spawns fall in the recomputed band. Own respawns land within 20 units of an earlier own spawn 3% of the time (chance level). Own position is fixed for a life.
- Targeting on a mature map: 13/75 ms median/p95 serial; recomputed from scratch on each 1 s energy poll. `--precompute-targets` (off) prepares up to 4 nearest opponents at energy caps 12/24/50; its warm shadow had 0 usable of 238 aims. No Pareto frontier over accuracy, ticks and energy is precomputed at spawn time.
- Offline spawn wave: 24–26 oracle race-safe choices vs 23 fresh Newton vs 8 stale routes on 80 moved-target pairs; build 2.6 ms, verification 3.9 ms. Not wired live.
- Opening guard: bars of 3, 5, 10 nats did not fix capture 186 (stays ~700 ms sustained); no guard gives ~195 ms on 186 but loses synthetic gains (35414 ~1,020 vs ~723 ms).

## User policies

- **U1 Edge cases** (2026-12-04, on capture 186): judge changes across the layout panel; do not over-optimize for a single odd layout.
- **U2 Delayed information** (2026-12-04, on verification and waves): precomputed targeting data may use a somewhat stale map if it is recomputed regularly and on substantial map updates. Exact checks against the current state remain where a shot is fired.
- **U3 Spawn reality** (2026-12-04): caching and precompute must assume random spawns. Keys by previous spawn locations are to be cleaned up.

## Decisions

- D1 Opening: publish the first-ranked birth early, then fit the skipped backups with spare budget and switch when one is better on the same rows (user: "try the approach").
- D2 Wire the spawn wave live and keep following it up (user). How it combines with the Pareto precompute and verification is open (Q2).

## Backlog

- Q1 Energy-poll cadence: poll densely early in a round to learn the energy rate and timing, then count locally and poll only when needed (after hits, before shots, at intervals). Ready after investigation I3.
- Q2 Targeting precompute architecture: Pareto shot set per (own life, opponent) at spawn time, wave index, cached verification with regular recompute. Ready after investigation I2.
- Q3 Compute priority and QoS tiers (peer: event-based priority — aim when due, then new paths, then preemptible background). Blocked on measurements M1/M2.
- M1 Count estimator work stopped by budget vs by pre-emption. M2 Aim cost of the first decision after own respawn vs later ones.

## Proposals and work

| ID | Scope | Status |
| --- | --- | --- |
| P1 | Deferred opening backup (D1) | accepted 2026-12-04, delegated |
| P2 | Spawn-cache cleanup (U3) | accepted 2026-12-04, delegated |
| I2 | Read-only: targeting precompute, Pareto set, wave wiring, verification cost | running |
| I3 | Read-only: energy rate, timing and polling | running |

## Peer record

- 2026-12-04 Codex `gpt-6.2-sol`, design mode, tiers brief: proposed the deferred backup independently (D1 matched), added M1/M2 (added verification), argued against fixed early/mid/late settings and against audits and respawn speculation in the first budget. OpenCode failed.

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
- Targeting on a mature map: 13/75 ms median/p95 serial; recomputed from scratch on each 1 s energy poll. `--precompute-targets` (off) prepares up to 4 nearest opponents at energy caps 12/24/50; its warm shadow had 0 usable of 238 aims. A Pareto filter over launch velocity, flight ticks and geometric miss offset exists only in that opt-in lane (`prepared.rs:22-31, 216-301`); it refreshes on a 300 ms timer, not on spawns, and its accuracy axis is not a hit confidence (I2).
- Verification (I2): re-simulates every prepared route with diagnostics (repeating the preparation's simulation), forecasts own-projectile races, may repeat for fractional routes, then checks residual agreement. 6–7 ms p95 in M4 replay, 14–16 ms p95 at eight clients on Jolly; no per-stage breakdown. Prepared shots are rejected on any `world_revision` change (any player's position, shot or planet event). Shadow 0/238 breakdown: 128 no batch, 102 world events, 3 belief change.
- Offline spawn wave: 24–26 oracle race-safe choices vs 23 fresh Newton vs 8 stale routes on 80 moved-target pairs; build 2.6 ms, verification 3.9 ms. Not wired live.
- Opening guard: bars of 3, 5, 10 nats did not fix capture 186 (stays ~700 ms sustained); no guard gives ~195 ms on 186 but loses synthetic gains (35414 ~1,020 vs ~723 ms).

- Energy (I3): server adds `rate/60` per step (default rate 4, cap 200); shot costs its velocity; kill gives half the victim's energy; death and new map reset to 20. The server keeps a sent shot pending and fires it on the first step with enough energy (`simulation.c:441-447`). Replies only on request (`u`, 16-byte reply). Remote byte budget about 20 B/s, loopback exempt; polls are 21% of sent bytes. Measured rate: local exactly 4.00/s; remote LAN server 1.60–2.01/s (sd 4.4% within a capture). Local count predicts the next report to p99 0.07 (local) / 0.42 (remote) between kills and deaths; own kills and deaths break it by about 10. 24% of 7,636 recent decisions waited on low energy. `PlayerLedger` already counts energy for every player.

## User policies

- **U1 Edge cases** (2026-12-04, on capture 186): judge changes across the layout panel; do not over-optimize for a single odd layout.
- **U2 Delayed information** (2026-12-04, on verification and waves): precomputed targeting data may use a somewhat stale map if it is recomputed regularly and on substantial map updates. Exact checks against the current state remain where a shot is fired.
- **U3 Spawn reality** (2026-12-04): caching and precompute must assume random spawns. Keys by previous spawn locations are to be cleaned up.

- **U4 Test, don't ask** (2026-12-04): anything that can be settled experimentally is tested, not asked.
- **U5 Measurement first** (2026-12-04, on P1): paced-replay gains so far are statistical with high variance. Record setup and result, try more obvious optimizations first, and build more statistically sound measurement before chasing further noisy gains.
- **U6 Tuned default** (user, 2026-12-04, asking why verified improvements were off by default): the main application is the tuned optimum. Measured improvements become the default; configurable options and experiment switches belong in devtool, not the bot. A/Bs compare builds of commits. Applied: P8, P9, P7 default on, `EINSTEINBOT_CENTRE_HITS`/`_OPPONENT_FORECAST`/`_RANKER`/`_ARM_LEAD_TICKS` removed, P7's separate `wait_cost_scale` dropped (`4be73d5`, `da5e74c`). Recorded in AGENTS.md.
- Context (2026-12-04): Low Power Mode is off from now on; earlier numbers ran under it.

## Decisions

- D1 Opening: publish the first-ranked birth early, then fit the skipped backups with spare budget and switch when one is better on the same rows (user: "try the approach").
- D2 Wire the spawn wave live and keep following it up (user). How it combines with the Pareto precompute and verification is open (Q2).

- D3 (Q1, user 2026-12-04): learn the energy rate in an early fast-poll phase, then count locally and fire tick-precisely: target one tick between enough energy and the shot. Sending ahead of affordability risks dying before the shot fires, so arm at most about a tick early. Firing control runs continuously, ranking targets and making wait-vs-slow-shot calls even while energy is short.
- D4 (Q2, user): build a finer wave at own spawn, cached per client; from it refine exact trajectories into a Pareto list for every opponent; rebuild on larger map changes or continuously in the background. Other caches mostly not.
- D5 (Q3, user): exact at fire time: own life and position, target position, blockers, own shots in flight, energy, using the stored path when the map version matches; the map itself may be delayed. Fractional refinements get a full check.
- D6 (Q4, user, mostly with the peer): both a cheap detector and an accurate per-path check, chosen by measurement; invalidate and re-simulate paths in areas the map change affected, when that is cheap to know.
- D7 (Q5, user): rank by hit probability integrated over map uncertainty along the trajectory, for example a calibrated tight Gaussian perturbation from local uncertainty. Priority over wave extras (D4 beyond basics).
- Idea (user, interpretation pending): late game, compute the energy plane (potential band where spawns can land) and precompute toward it.
- Spawn route retention (user, confirmed by P4): routes from other observed spawns never serve as-is (6.7% still hit from 20 units away); the Q-FV retention clause is removed from the coordination contract. The Q-SPAWN viewer overlay stays as a diagnostic.

- D8 (user, 2026-12-04, on P6): the local server is pinned to 60 steps/s; the live server may lack that fix and runs on a Raspberry Pi, so the step clock must adapt to an unknown, possibly irregular step rate. Firing control may sleep until discrete wakeups: approaching energy levels (early enough to pre-target), a number of events, target respawns that bring new options to weigh against the others, or a timeout. Losing energy to a pending shot whose target dies is acceptable if earlier firing nets more hits; the user expects up to ~0.5 s earlier firing on average. Kinks are to be measured, not asked.

- D9 (user, 2026-12-04, revised the same day after the jitter explanation): pre-arm 2 ticks early, never more, also live. Reply timing within a step jitters about 5–7 ms sd even locally, so one tick would fire late in roughly 10–15% of shots; network latency (LAN, under about 4 ms) is not the limit. A small lead keeps our open decision window small. P6 builds the E2/E3 learnings into code: exact 1000/60 ms clock where the server is pinned, re-anchoring on every energy reply and own ShotBegin elsewhere, a ledger that repeats the server's double arithmetic from a reply's exact value, polls after own kills and otherwise sparse. P6 logs fire lateness per shot so a missed tick shows up.

- Assumption (session, 2026-12-04, from D7's wording): D7's goal is better shot choices with calibrated probabilities; explicit marginalization is the user's suggested means, kept while it earns its place by measurement.

- D10 (user, 2026-12-04, on P5): worth including if we get a proper uncertainty estimate from the leftover map correction along the path (as far as known) plus a term for what we don't know, calibrated to accuracy or at least to a spread measure by flight ticks. Use it to aim for the middle: pick or refine controls that centre the predicted spread on the target. Added to P5b.

- D11 (user, 2026-12-04, on P6): remove the wait for the map to settle; it does not settle live, settles in the background while energy accumulates where it can, and only delays shots. Searches use the latest belief; the exact fire-time check stays. Also confirmed: no early send while the rate or period is unknown; P6's option-book and map-wait-overlap choices agreed. Added to P6.

- D12 (user, 2026-12-04, after P6 landed): run P7 and the follow-ups (P6 shots/kills delta by game phase, local model-error amplitude, fired-vs-recorded centring check). The user reads more energy for more shots, plus kills/min, as a solid indicator; the death rise is expected with more kills and is noise. RJ's check was valuable; the refund revert is noted.
- Context (user, 2026-12-04): `ssh jolly` (NixOS, x86_64, 32 cores) is for compute-heavy work: panels, training, many parallel games. Its timings correlate with but differ from this M4 (caeli), where the live competition runs, so latency numbers come from the M4. jolly is not the remote server; remote (Raspberry Pi) testing is next Tuesday (2026-12-08). The `~/Coding/einsteinbot` checkout on jolly is stale (`b086a87`); work there goes to scratch copies, not that checkout.

- P7 plan, session assessment before peer (2026-12-04): (a) freeze offline, on all 29 menu layouts, two live candidates: a small logistic on the existing features plus `residual_rms` and planet-only agreement (an earlier ablation matched the MLP's hits with just these), and the 16-unit path-feature MLP; pick by leave-one-layout-out Brier and hits at equal energy. (b) Live: keep the heuristic search, rerank its top K candidates with the model (path features need a corrected and a planet-only flight per candidate), score = −55·ln P_model plus the existing wait, velocity and reward terms in place of the flight-tick and miss-distance proxy; a Rust/Python parity test on exported rows; an environment switch for the A/B. (c) Paired games on jolly: many parallel local servers, both arms on the same maps (same game, swapped slots, against sample bots) so map variance cancels; outcomes kills/min, hits per shot, shots/min, energy per kill; same harness reruns P6 longer to split the shots/kills delta by game phase.

- P7 peer (Codex, 2026-12-04, design mode, attacks named; OpenCode failed): **changed the decision** on the game design: separate games with one focal bot against the same three sample bots, paired on a reproduced initial layout (seat balanced, order randomized), not same-game head-to-head, because the two arms change each other's opportunities. Primary endpoint kills/min over a fixed duration, smallest worthwhile effect and sample size fixed after a pilot (with sd 9 per pair: ~36 pairs for +1.4, ~71 for +1.0), no peeking. **Added verifications:** screen model and shortlist on frozen-menu replay first (full-path logistic vs reduced logistic vs MLP; plain top-K vs top-K with slots reserved for other flight-time/energy ranges), at equal feature budget; M4 check of feature cost and affordable-to-fire delay; fallback to the old order when the rerank is not ready. **Changed the score:** −55·ln P_model replaces the miss-distance and velocity terms (both inside the model), wait/flight time cost and reward terms stay; the time weight is checked on matched menus. Session agrees; the same-game design is dropped.

- D13 (user, 2026-12-04): also judge in games against semi-equivalent competition; energy and timing nuances may not show against sample bots, which lose heavily either way. H1 gains an Einsteinbot-reference opponent pool (pinned build). P8 accepted ("build the experiment"). Idea to explore if straightforward: time shots to hit an enemy just before it can afford a reasonable shot (deny its shot); read-only exploration T1 uses the existing per-opponent energy ledger (`players.rs`).
- D13 addendum (user): the idea is mainly energy harvesting: wait, even when affordable, so the kill lands just before the victim spends its banked energy (a kill pays half of it). The alternative, hitting as early as possible, may win on average; the user is unsure which. Settle by measurement (U4): T1 adds the extra reward available, the predictability of the victim's next shot, the cost of waiting, and an expected-value comparison per opponent type.

- Finding (session, 2026-12-04, on the user's question "if the server announces it we should simulate it"): every launch is broadcast (`ShotBegin`: shooter, angle, velocity; NewtonWars `network.c:500`, `simulation.c:294`), and `src/in_flight.rs` tracks every player's shots. P20 used all of them for doomed-target avoidance (replays: hits up in all 5 games, wasted shots 112 -> 62 on capture 58). Commit `f753158` (2026-12-02, "Use only own projectiles in targeting forecasts") restricted firing forecasts to own shots; no rationale is recorded in the docs. The tournament ablation E-nodoom vs E-full (-0.21 [-1.13, +0.73] points/min) was uninterpretable because the bots lagged 15-90 s. Proposed P9: restore opponent-shot forecasts behind a switch (doomed-target skip, victim state at impact for T1), A/B in both H1 pools. Asked the user whether `f753158` had a reason.

- User (2026-12-04) answered "yeah" to P9 (session reads it as acceptance; no reason for `f753158` given) and added: opponents shoot at different energies, and may spend banked energy when they know a shot is coming at them, which shrinks the harvest gain exactly against reactive opponents. Relayed to T1 (measure launch-velocity spread, banking, and reaction to incoming fire). P9 running in its own worktree behind `EINSTEINBOT_OPPONENT_FORECAST`, forecasts use each shot's announced velocity.

- Reason for `f753158` (user, 2026-12-04): forecasting from other players' shots only makes sense if that information comes from the server for every bot, not just between our own bots; otherwise we optimize against ourselves. Checked (observed): upstream Draradech/NewtonWars master is `5f25791` (2025-01-07), the base of the local server; it broadcasts `MSG_SHOTBEGIN` (shooter, angle, velocity) from `initShot` to every connection that negotiated bot protocol >= 5 (`network.c:500-510`, `simulation.c:294`); our bot negotiates `b 8`, appleBot `b 9`. The local server differs from upstream only in config defaults (rate 4, round 60 s, board 7 s, windowed) and the wall-clock pacing commit; no protocol change. So P9's information is public to every bot under the unmodified protocol. Same concern applied to H1: the semi-equivalent pool now prefers third-party newton-bot (scripts/tournament) over Einsteinbot copies.

## T1 results (2026-12-04, read-only; scripts and reports in /tmp/einstein-threat/)

Verdict: neither deny-shot nor harvest timing is worth a paired A/B now.
- Ledger accurate (observed): |error| p90 0.04 sample, 0.07 Savo, 0.12 sibling Einsteinbots, <=0.7 remote 179-187. Remote 172-176: median error 15-93, unexplained (open flag, owner session).
- Opponents bank little (observed, ledger minus velocity at launch, median/p90): sample 0.5/10 (always v10, fire when affordable after their last shot ends), Savo 5.8/15.5, siblings 5.7/15.4, remote 6.7/44.7. Victim energy at our kills: median 5-24.
- Next-shot timing of strong opponents is unpredictable (observed): Savo p50 +9, p90 +71 ticks even with oracle velocity; "fires within 30 ticks" precision 0.23 vs base 0.19 (Savo), 0.36 vs 0.30 (siblings), chance on remote. That spread matches our flight times (median kill flight 27-49 ticks).
- Harvest (inferred under "peak = usual velocity"): +2 energy per kill vs sample bots (needs ~72-tick waits), 0.27 Savo, 1.4 siblings, 0.05 remote; we spend 17-30 energy per kill.
- No reaction to incoming fire found for Savo (shot-rate ratio 1.08); the sibling ratio 2.0 is mutual targeting, not reaction.
- Waiting cost (observed rates): target-state change per s 0.005 sample vs 0.23 siblings (~36% per 60 ticks in crowded games); 53-90% of changes within 60 ticks are already in flight at decision time, so P9's forecasts cover short waits.
- Denial stakes: deaths where an unchosen recorded top-5 hit on the killer would have landed before its launch: 0.4% Savo, 13% remote, 7% siblings (upper bound; options are predicted hits only).
- Side finding: `hit_score` charges `wait_ticks` at the flight rate, as if waiting lowered hit chance; the real cost is churn. Relayed to P7: keep wait and flight weights separate settings for the game A/B.
- If pursued later: offline screen of a ~30-line denial bonus on Savo/remote captures, then an A/B against third-party opponents only.

## P8 results (2026-12-04)

Landed on main `b4bf752`, `d3782b0` (from `5157448`, `87cd10b`), off by default: `EINSTEINBOT_CENTRE_HITS=1` or `targeting.centre_hits`. Centres the chosen predicted hit on both hit returns (RK4 shortlist and full search) with the unchanged `fractional::centered_angle`; keeps it only if an exact full-roster flight still hits the same victim, the victim is not doomed first and the shot is not known (`check_refined`, factored out of `confirm`); else fires the integer angle. Diagnostic `decision.centring` (from/to angle, change, kept, elapsed_us).
- Parity with P5b's offline rule (observed, captures 80, 83, 186, 97): same angle within 20 mdeg on ~90% of candidates; top-scored-hit oracle hits integer/live/offline 81/82/82, 91/92/92, 154/155/153, 809/829/827. Difference: offline clamps changes above 0.55° to 0.55°, live rejects them (0-13 top hits per capture). Session decision: keep live's reject (no change to the shared fallback rule; the clamp adds ~11 of 2,988 candidate hits on 97).
- M4 cost (release, load 12-55, n=535): p50 0.46 ms, p95 1.03 ms, p99 1.5 ms per firing decision; 481 kept, 54 no step in limits. Fire lateness not measured live (listener down).
- Codex diff review: "cancellation during centring can still fire" rejected as false positive (client marks results whose search was cancelled and never fires them, `client.rs` ~1378 and ~821); "`centring: null` in JSON when off" rejected (same as `observed_retry`, additive key); deadline recomputed twice: nit, not changed. OpenCode failed.
- Game A/B pending via H1.

## P9 results (2026-12-04)

Landed on main off by default (`c39c2fa` from `1124ba0`, plus a review fix), `EINSTEINBOT_OPPONENT_FORECAST=1` or `targeting.opponent_forecast`. With it on, ordinary targeting runs `predict_kills` on every other player's in-flight shot (announced angle/velocity, debris included) once per search; the kills join the race-rule doom check, `all_hits_doomed`, P8's `check_refined`, `own_doom` (diagnostic only) and the victim's energy at impact (half of a player whose first predicted death is by the victim's shot). Own-shot suppression and the prepared lane stay own-only. Diagnostic `decision.opponent_forecast` (shots, micros, kills, doomed_skips, energy_gains). `devtool eval --mode targeting` with the switch on also runs the off arm and reports changed outcomes, true hits, wasted shots and forecast cost.
- What `f753158` removed (observed from its diff): the all-player input to ordinary forecasts (one line), the prepared lane's other-shooter race forecast and race-aware cheaper-route choice, and the flight worker's start on others' `ShotBegin`. No fix was undone; rationale per the user: only worth it if the server tells every bot (confirmed, see above).
- Offline (observed; recorded-belief replays of remote captures 179, 181, 183, 185, 186, 187, 1,661 decisions, P20 method): 65 changed outcomes; on those, true hits 54 vs 10 and wasted shots 2 vs 46. All decisions: true hits 1,471 vs 1,427 (+3.1%), wasted 37 vs 81, energy equal; better on every capture. Replay holds the recorded game still; not game strength.
- M4 cost (release, serial, load 6-30): forecast p50 1.3-1.7 ms, p95 3.2-3.8 ms per search (~1.5% of a 105-123 ms search); under concurrent load p95 8-16 ms, max 47 ms. Send-time checks do no forecasting.
- Codex diff review: **unique defect, fixed:** energy credit could count one death twice (two predicted kills of the same life) or credit a shot that loses the race to another killer; now only each player's first predicted death counts (test `a_victims_energy_gain_counts_each_death_once_and_only_for_its_first_killer`). Rejected: `opponent_forecast: null` in switch-off JSON (additive key, as P8's `centring`); `own_doom` now including opponent shots (diagnostic only, which is what it measured before `f753158`); a one-tick difference between ranking and refinement energy cutoffs (diagnostic only while `energy_value` is 0). Noted: the replay's "changed" counts outcomes, not per-call decisions. OpenCode failed.
- Open: searches are not triggered by an opponent's `ShotBegin`, so a launch between our search and send is seen only at the next search (a P6 trigger change, if the A/B is positive). Game A/B pending via H1.

- P7 landing (2026-12-04): `26b078e`, `0fb45bd`, `da5e74c` on main; model ranker default. Review: Codex diff review **unique defect, fixed:** the separate `wait_cost_scale` changed heuristic ranking at non-default `flight_cost_scale` (dropped under U6). Checked and rejected: "offline feature handoff not shared" (both `aim-pool-data` and `aim-rank-data` call `hit_model::path_features`; weights compiled in via `include_str!`); `rerank: null` JSON (additive). Noted, not changed: the composition test does not make the first reranked hit doomed; an empty shortlist reports `applied`. Cost measured by the agent: rerank p50 0.9 ms, p95 2.1 ms. OpenCode failed. Game A/B by build: `9f4fcc1` (P6) vs `4be73d5` (+P8, P9) vs `da5e74c` (+P7).

## H1 results: harness and P6 confirmatory (2026-12-04)

Harness on main `db16a76`, `fff2a59`, `4206b02` (`scripts/harness/`, docs/usage.md "Paired games on jolly"): seeded scratch server (`nw-reseed.patch`: every round reseeds, so both games of a pair share planets and spawns in every round; verified 70/70 pairs), one focal bot per game, both arms concurrently on pinned cores, arms are commits (`deploy.sh LABEL=REV`). Fresh-context review found debris counted as own shots, shared cores, reused dirs, wall-time exposure; fixed before unblinding.

P6 confirmatory, sample pool (pre-registered: new `fda25df` = 9f4fcc1 source vs old `d9274f4`, dev builds, rate 4, 60 s rounds, 3 rounds/game, seeds 7000-7059, N = 60 from pilot sd 2.23, worthwhile effect 1.0; load median 14):
- kills/min +0.75 [+0.06, +1.44] (35/19/6), below the pre-registered worthwhile 1.0 but above zero; sd of differences 2.67.
- shots/min +4.84 [+4.07, +5.62] (57/3); hits/shot -0.050; energy/shot -1.09; flight ticks +5.9; deaths +0.03 (ns). Lateness (new only): mean 0.09 ticks, 4.4% late >= 1 tick.
- By phase of each 60 s round: 0-15 s shots +10.5/min, kills -0.40 [-1.02, +0.22]; 15-30 s shots +3.5, kills +0.13; 30-60 s shots +2.7, kills **+1.63 [+0.45, +2.82]** (41/17), hits/shot unchanged.
- Answer to the user (inferred): the extra shots are front-loaded in exploration (cheap, low-hit, no extra kills); the kill gain comes on the mature map, where the bot shoots ~9% more at an unchanged hit rate.
- Confound: d9274f4 also lacks 8a23781 and P5b tooling commits. Sample bots only.
- Newton-bot pool (2 newton-bot + 1 d9274f4 reference, random seat): smoke pair ran (competitive, ~9 cores per pair); the pilot was blocked three times by the auto-mode classifier on the agent's `ssh jolly ... pairs.py`; needs the user. Open flag, owner user.
- Possible follow-up: early-phase shots (0-15 s) now fire faster but cheaper and with lower hit rate and no kill gain; the early exploration policy may be worth a look.

- User (2026-12-04): started the newton-pool pilot on jolly themselves (resolves the classifier block for that run). Observation: Savo / newton-bot looked stronger than Einsteinbot in the early and mid game in the last duel seen. Consistent with the P6 phase split (no kill gain in 0-30 s). Candidate study: per-phase kills focal vs newton-bot in the pilot, and Savo duels 99-170.

## H2 results

P8+P9 and P7 in games, 2026-12-04, run by the harness agent. Metric rows: /tmp/einstein-harness-local/{cmp1,cmp2,pilot-newton}.jsonl.

Pre-registered like the P6 confirmatory: sample pool, dev builds, rate 4, 60 s rounds, 3 rounds per game, N = 60 pairs, primary endpoint kills/min (t CI). Every pair had identical planets and spawns.

| comparison | kills/min diff | 95% CI | up/down | pair sd |
|---|---|---|---|---|
| P8+P9 (`4be73d5`) − P6 (`9f4fcc1`), seeds 10000–10059 | +0.42 | [−0.40, +1.23] | 31/27 | 3.15 |
| P7 (`da5e74c`) − P8+P9 (`4be73d5`), seeds 11000–11059 | +0.13 | [−0.82, +1.09] | 25/34 | 3.69 |

- Neither detects a kills/min change; neither excludes +1.0. Deaths/min fell slightly in both (ns).
- P7 fires 0.73 fewer shots/min [−1.44, −0.03], mostly in 0–15 s (−2.5/min), at +0.15 energy/shot, with hits/shot +0.050 [+0.005, +0.095] in 15–30 s and late share −0.013. P8+P9 round 1 kills +1.67 [+0.19, +3.14] is one hit among ~30 secondary windows (chance level).
- Wasted shots (victim already dead) were not measured: the referee log has no shot records.
- **U6 application (session call):** no default lost, so P7, P8 and P9 stay on. Their offline replay gains (hits, wasted shots) stand; games show no harm and positive point estimates.
- **Newton pilot** (user run, 8 clean pairs; pairs 0–1 contaminated, see incident): P6 (`fda25df`) − `d9274f4` kills/min +9.83 [+2.26, +17.4], 8/0, pair sd 9.06; gain mostly 30–60 s (+16.8). Detecting 1.0 needs ~650 pairs, 2.0 ~160 (~12 h): not testable at this sd. Newton-bot never outscores the focal bot in any phase at 60 s rounds (closest in 0–15 s); the real competitor in that pool is the old Einsteinbot. Newton-bot defaults target 300 s rounds (inferred).
- **Incident:** the agent's first comparison-1 launch reused ports 3700–3703 while the user's pilot ran; its focal bots joined two pilot games for ~10–14 s. Partial output set aside as `runs/aborted-cmp-p6-p89`; `metrics.py` drops the 4 affected games. Fixed in `93631cb` (harness refuses a busy port and waits for the server's listening line).

## Follow-ups at wind-down (session recommendation, 2026-12-04; user: do not start, list only)

In priority order:
1. Interpret the running sample-pool A/Bs (9f4fcc1 vs 4be73d5 for P8+P9, 4be73d5 vs da5e74c for P7); under U6 revert any default that loses; update the README performance section with P6's +0.75 kills/min and these.
2. Before the remote test (2026-12-08): explain the ledger mismatch on remote captures 172-176 (P9 victim energy and doom timing use it); dry-run the current build against rate 2 and an unpinned step clock; check lateness, byte budget, re-anchoring.
3. Newton-pool confirmatory sized from the user's pilot sd (longer games or a larger effect bar if N is too large); the pool where energy/timing nuances show.
4. Early-game gap: per-phase focal vs newton-bot kills from the pilot, then Savo duels 99-170 (energy spent, shots, time to first localized planets in 0-30 s). P6's extra early shots (+10.5/min) bought no kills.
5. Opponent `ShotBegin` as a search trigger (P9 limitation), A/B by build.
6. P7 robustness: retrain with several seeds and on fresh harness captures (gain concentrated in capture 97); try the local model-error amplitude feature there.
7. Lower: live covariance carry-forward (COV); D4 per-spawn wave and Pareto list after measuring first-decision-of-life cost in games; Q3 QoS tiers; T1 denial-bonus screen; untested opening variants.
8. Cleanup (user, Safety Net blocks agents): worktrees under `.claude/worktrees/`, `/tmp/einstein-yield-refund/wt`, `/tmp/einstein-rejudge/*`, stash@{0} (scratch schedule.rs).

## Backlog

- Q1 Energy-poll cadence: poll densely early in a round to learn the energy rate and timing, then count locally and poll only when needed (after hits, before shots, at intervals). Ready after investigation I3.
- Q2 Targeting precompute architecture: Pareto shot set per (own life, opponent) at spawn time, wave index, cached verification with regular recompute. Ready after investigation I2.
- Q3 Compute priority and QoS tiers (peer: event-based priority — aim when due, then new paths, then preemptible background). Blocked on measurements M1/M2.
- M1 Count estimator work stopped by budget vs by pre-emption. M2 Aim cost of the first decision after own respawn vs later ones.

## P4 measurements

2026-12-04, M4 without Low Power Mode, shared with other agents' jobs (1-minute load 3–6.5 during the paced runs, recorded per row). Data and scripts are in `/tmp/einstein-p4/` (not kept); the tools are `scripts/paced_panel.sh`, `scripts/paired_compare.py` and `devtool schedule`'s `slice_stops`. Grades: *observed* unless marked.

**Replay noise (U5).** Panel: 40 layouts (24 synthetic seeds, 16 disclosed captures), 2 repeats each of the base build run as two arms (A/A, 4 runs per layout) and P1, i.e. 240 runs of 32 paths at 85 ms. Older data (`sched3`, `sched5`, `paced*`, 7–12 layouts × 3–4 repeats) agree.
- Same build, same layout: sustained-threshold sd 5–8 ms on steady runs. 5% of runs (8 of 160, on 8 layouts) jump 57–206 ms later, never earlier, about one to two path periods. The jumps did not track load. Inferred cause: wall-clock pre-emption moves when a birth is accepted, so a publication slips by a path or two; not traced per publication.
- Layouts differ by 250–290 ms (sd) in sustained time, so comparisons must be paired.
- Per-layout effect of a real change (P1 vs base): most layouts move under 10 ms (robust spread 8 ms), but 7 of 40 move more than 50 ms. 35414 is +274 ms on every run (a reproducible flip); capture 18:1 has one P1 run at 2,394 ms against ~970. The per-layout difference sd is 124 ms, against 28 ms for A/A.
- Result on P1 at 40 layouts: median +1 ms [−3, +4], 22 ties within 10 ms, 7 better and 11 worse, Wilcoxon p 0.39. Mean +28 ms [−5, +85], driven by the flips. This confirms "not adopted" with a narrower interval than the 12-layout runs.
- Other metrics: `mean_explored_rmse_ratio` (new) has about twice the effect-to-repeat-noise ratio of sustained time (0.015 vs 0.0065, against 8 vs 7.7 ms). It still jumps: 16% of runs lie more than 0.02 off their layout median. Final explored RMSE and recall are more jumpy (27% and 12% of runs off by more than 0.01 and 1.5 units).
- Power, for a 50 ms change of the mean at P1-like flips: about 79, 55 or 43 layouts at 1, 2 or 4 repeats. A 25 ms uniform shift is found by Wilcoxon with 80% power at 12 layouts. So more layouts beat more repeats.
- Settled `devtool eval` is deterministic (two layouts re-run bit-identical). It changed only 9–18 of the 40 layouts under P1, uncorrelated with the paced differences (Spearman −0.2 to +0.3). It replaces paced replay for fit and search changes, not for schedule changes.
- Protocol: [estimator evaluation, "Comparing variants in replay"](../estimator-evaluation.md#comparing-variants-in-replay).

**M1, why search slices stop** (`slice_stops`, base build).
- Opening stress, 85 ms per path, 32 paths, 160 runs: finished 39%, yielded a birth 27%, pre-empted by a path 22%, evaluation budget 12%, wall ceiling 0%. On synthetic layouts pre-emption is 29%, on captures 11%. Refits: 113 cut by a path, 1 by the ceiling.
- Live-like periods, 60 paths on 6 layouts. At 300 ms: finished 60%, budget 14%, birth 17%, pre-empted 7%, ceiling 3%. At 1 s: pre-empted 1.5%, ceiling 6%. Ceiling stops sit on captures (31 of 34 at 1 s), and 16 of them came from one run at load 20, so they partly signal machine contention.
- Reading: pre-emption costs work only at opening path rates; later the search mostly finishes before the next path. Compute priority (Q3) matters mainly in the opening and under contention.

**Captures** (`einsteinbot.sqlite3`, 196 captures 2026-11-13 to 12-03). Local: 181 captures (127.0.0.1), mostly 3 to 8 sibling bots. Remote: 15 captures 171–187, one bot against one LAN server, 8 players per map, median map length 320 s.
- Event rates (per bot-second; belief publications per map-second from `map_belief_version` steps in decisions):

  | | Local | Remote |
  |---|---|---|
  | Own spawns | 0.153/s | 0.046/s |
  | Opponent spawns | 0.66/s | 0.97/s |
  | Belief publications | 4.6/s | 4.3/s |

  By time since map start (0–30 s / 30–120 s / 120 s+), remote opponent spawns are 0.51 / 1.04 / 1.01 per s and publications 6.0 / 5.4 / 3.2 per s. Locally publications peak at 5.3/s mid-map.
- Spawn to our next decision and shot (median, p10–p90; local / remote):
  - Opponent spawn → next decision: 869 [228–3724] / 545 [156–1007] ms.
  - Opponent spawn → next shot: 1264 / 668 ms. Another spawn intervenes in 69% / 37% of these windows.
  - Opponent spawn → first decision aimed at that player: 5.1 s / 2.1 s.
  - Own spawn → decision: 1348 / 1150 ms, never under about 600 ms. Inferred: the energy-report cadence plus the ~500 ms map wait.
- M2, first decision of a life after a respawn vs later ones (search ms median/p90; candidates; fired-shot hit rate). Hits are attributed heuristically: the shot ends within 5 units of a player who respawns within 1 s.

  | | first | 2nd | 3rd+ |
  |---|---|---|---|
  | Local search ms | 182 / 1368 | 120 / 975 | 83 / 487 |
  | Local candidates | 1021 | 605 | 513 |
  | Local hit rate | 77% | 65% | 47% |
  | Remote search ms | 159 / 246 | 103 / 223 | 125 / 235 |
  | Remote hit rate | 97% | 94% | 93% |

  The first decision of a life costs 1.5–2.2 times more search locally and has about twice the candidates. It is confounded with energy: a respawn resets energy to 20, which bounds the menu differently, and later decisions in a life come later in the map. Map-start lives are a separate case (first-decision hit rate 6% local, 13% remote, before the map is learned).
- Prepared shots: `route_search` is null in every recorded decision, so no capture exercised the precompute lane.

**Spawn route retention.**
- On maps with disclosed planets, NewtonWars' spawn rule (band of potential [min, min+40], 208 units from active players) contains 4,669 of 4,709 local and all 102 remote own respawns.
- Within 5 / 20 / 50 units of an earlier spawn of any player on the same map: local 1.4 / 18.2 / 53.2% against 1.6 / 18.7 / 53.3% for uniform draws in that band. Remote: 0 / 21.6 / 67.6% against 1.7 / 27.4 / 69.3%. Own earlier spawns only: 4.9% within 20 against chance 4.9% (remote 2.0% against 2.5%). The earlier "3%, chance level" holds.
- Hits grow over a map because earlier positions accumulate: within 20 units is 3% in the first 30 s and 44% after 120 s locally.
- Validity, simulated on the true planets (a Python port of `simulation.rs`, max deviation 1.2e-4 from recorded points). An unchanged hitting route launched d units away still hits (≤4 units) 73% at d = 1, 27% at 5, 6.7% at 20 and 2.9% at 50. The median miss is about 1.3·d; shots passing within two planet radii (29% of our hits) amplify it up to about 10 times. Used as a seed for a ±4° angle scan at the same speed it recovers a hit 91% at 5 units, 76% at 20, 21% at 50, against 5% for a random angle at 20.
- Conclusion: kept routes as-is never serve (usable only within about 1–5 units, about 1% of respawns). From 20 units they are a good seed for a 1-D refinement, which the wave and Newton search already provide from scratch. This supports removing the retention note (user decision pending).

**Limitations.** One shared machine under other agents' load. The A/A and P1 panel has 2 repeats. M1 at live-like periods covers 6 layouts, one run each. Capture statistics mix many builds and bot counts. Local opponents are mostly sibling bots. The remote sample is one server on one day. M2 hit attribution is heuristic and confounded with energy and map age.

## Firing experiment results (2026-12-04; captures 186/187 remote rate 2, 195–199 local rate 4)

- E1 lateness, fire step minus first affordable step: local energy-limited median 38 ticks (p90 62, n=342), other 46; remote energy-limited 50 (p90 81, n=63), other 45. Reply-to-send accounts for about 25–30 ticks, dominated by the map wait (median `map_wait_ms` about 400–500 ms, inferred). 45% of local shots and 16% of remote shots were energy-limited.
- E2 step clock: local steps are exactly 60 Hz (shot length over duration 16.667 ms in every local capture); a reply timestamp jitters about 5–7 ms sd, a floor of about 1 step at p90. Remote period drifts between segments (16.65–16.76 ms); no learned constant holds ±1 step beyond 2–5 s, so re-anchor on every reply or own ShotBegin. Zero-byte (shot-length) clocks are biased low remotely.
- E3 ledger over 3 s replies: regen, own shots and own deaths stay within 0.13 at p90, except missed kills; own kills are off by >1 in 68% (local) and 14% (remote) of intervals. Poll after every own kill.
- L4 live probes: a shot sent early fires on the first affordable step (4/4); the ledger must repeat the server's double arithmetic (energy 24.999999999999982 fired a step later than exact arithmetic). A map reset drops a pending shot (observed); death does the same by source (`simulation.c:151, 248`). A re-sent angle or `v` replaces the pending shot. `v 0` cancels for free but fires a visible 0-velocity dud that occupies a shot slot for about 2000 steps; the estimator would need to ignore it.
- Implications for P6: have the decision ready before energy suffices; arm 2 ticks early locally and 3–4 remotely (within about 5 s of the last anchor); re-aim by replacement; poll after own kills, otherwise every 5 s or less; use 1000/60 ms locally, re-anchor remotely. The user's D3 one-tick limit is tighter than needed given D8's acceptance of lost shots.

## Proposals and work

| ID | Scope | Status |
| --- | --- | --- |
| P1 | Deferred opening backup (D1) | not adopted 2026-12-04: panel median flat (−1 ms at full power), 35414 gives back ~270 ms, 34021 −81 ms, 186 unchanged; settled path 32 better on 35412, worse on 186. Code on branch `worktree-agent-a4c9c0085ebc8a364`; results in the performance log, "Deferred opening backups" |
| P2 | Spawn-cache cleanup (U3): route batches and the known-shot index scoped to one own life | landed `f6c53f7`, `6d09951`; Codex diff review: death-gap and same-coordinate findings graded non-blocking (no regression; zero exact spawn repeats), nits applied. Live check 2026-12-04 (2 min, `--precompute-targets`, 3 sample bots, 2 maps): 57 decisions, no panics, one prepared shot used. `observed_spawn_locations` (viewer and coordination contract) left for the user |
| I2 | Read-only: targeting precompute, Pareto set, wave wiring, verification cost | reported 2026-12-04; options A/B/C feed Q2 |
| P3 | Cheaper verification (I2 fixes) | landed `8ba8679`..`1cfe8f4` 2026-12-04. Codex diff review: two fixes applied (any position change rejects; covered routes must pass the current roster); stale ranking after a belief change and no fire-time version check accepted under D5. Same-belief replay 1,289/1,289 identical choices, simulations per decision 7.7 → 0.05, p50 360 → 73–90 µs; race forecast now dominates p95 |
| P4 | Measurements and paired-statistics protocol (U5); event rates, spawn-to-decision, M1, M2, spawn route retention | reported 2026-12-04, see "P4 measurements"; protocol in the estimator scorecard; tools `scripts/paced_panel.sh`, `scripts/paired_compare.py`, `slice_stops` |
| I5 | Read-only: calibrated hit probability over map uncertainty (D7) | reported 2026-12-04: Laplace covariance, unseen-mass fog and the noise shape exist but targeting ignores them; `hit_score` already reads as −55·ln P; recommends posterior Monte Carlo plus a correlated unseen-mass process, linearization only as a pre-filter; baseline Brier 0.0324 (path-feature MLP) |
| P5 | Offline calibration of sampled P(hit) | tooling landed `634d4a0`, `52a6c56`. Failed alone (Brier 0.0614 vs MLP 0.0324, 4 test layouts); signal is mostly residual-correction magnitude; live covariance `not_computed` on ~85% of decisions. Not integrated |
| RJ | Re-judge the opening rule on the 40-layout panel | done 2026-12-04: guard + yield supported (sustained median −40 ms [−82, −22], 30/7/3; flips 9:1, capture 186 +499); guard supported with refund on; yield not tested alone; refund harmful on mean explored ratio (+0.002 [+0.0001, +0.010], 16 worse vs 5 better) and neutral on sustained time, so reverted. Results in the performance log, "Opening rule on the 40-layout panel" |
| P7 | Live ranking from path features: price the residual-correction magnitude (or the path-feature model) into `hit_score`, judged in paired games | accepted 2026-12-04 (D12). Screen and live rerank done, see "P7 results": frozen MLP, top-8 rerank, time weights 1; test panel +97 [+15, +237] oracle hits, +72 [+13, +161] available hits at equal energy. Behind `EINSTEINBOT_RANKER=model` (default heuristic); game A/B via H1 pending |
| H1 | Paired-game harness on jolly (seeded scratch server, one focal bot vs 3 sample bots, pilot then pre-registered N); first use: P6 confirmatory with per-phase shots/kills deltas | landed 2026-12-04 (`db16a76`..`4206b02`); P6 kills/min +0.75 [+0.06, +1.44]; newton pool blocked (see H1 results) |
| C1 | Read-only: fired vs recorded angles, is P5b's centring gain already live | reported 2026-12-04: no. Centring runs only on fallbacks; every sent angle equals the menu angle (5,499/5,499); local panel captures predate the refinement (4eae5ba). Scripts in /tmp/einstein-centring/ |
| P8 | Centre the chosen predicted hit geometrically (`fractional::centered_angle` + the roster check in `confirm`) before firing; game A/B via H1 | landed off by default 2026-12-04 (`b4bf752`, `d3782b0`); game A/B pending via H1 (see P8 results) Offline +33 [+5, +72] of 4,945, +7 without captures 97/98; costs a few extra exact flights per shot, timing to be checked on the M4 |
| T1 | Read-only: deny-shot timing, predictability of opponents' next shot from the energy ledger, stakes, minimal design | reported 2026-12-04: not worth an A/B (see T1 results) |
| P9 | Restore opponent-shot forecasts in ordinary targeting (doomed skip, victim state at impact) behind `EINSTEINBOT_OPPONENT_FORECAST`; A/B in both H1 pools | landed off by default 2026-12-04 (`c39c2fa` + fix); offline +3.1% true hits, wasted 81 -> 37; game A/B pending via H1 |
| COV | Read-only: why live covariance is missing | reported 2026-12-04: each path update publishes without covariance and replaces the polished belief (4,963 of 5,012 missing cases); presence 64% under 50 paths, 6% at 50–800, ~0 at 800+; strongly tied to quiet time. Polish slowness under live contention unverified. Options: carry the last polished covariance forward with staleness fields, rebuild on demand (54/124 ms), keep the last polished belief alongside, scale `POLISH_STARVED_PATHS` with path rate (live 12.5–21 paths/s vs 9 assumed). Deferred until P5b shows whether uncertainty earns a place in ranking. Also: 2,640 of 3,291 mature decisions hit the 500 ms map-wait fallback with paths queued (forwarded to P6) |
| P5b | Posterior model-error variance from the residual smoother, larger held-out panel; D10 spread and aim for the middle | reported 2026-12-04, see "P5b posterior variance results": sampled P̂ fails alone (best 0.085 vs MLP 0.0449, 21 layouts); MLP + logit P̂ (posterior only) −0.0007 [−0.0014, −0.0002] with hits +4 [−1, +9], group chosen after a partial look, so unconfirmed; spread ranks true error (ρ 0.73–0.79) but is heavy-tailed; spread centring equals geometric centring. Not integrated |
| I6 | Read-only: tick-precise firing and continuous firing control (D3) | running |
| I6 | Read-only: tick-precise firing (D3) | reported 2026-12-04: death drops a pending shot and a new angle or `v` replaces it, so early arming risks only the shot; energy replies pin the step index exactly; step 16.67 ms local and remote; today's lateness inferred at 0.5–1 s for low-energy waits |
| E1–E3, L4 | Firing experiments (scripts `/tmp/einstein-e1/`) | reported 2026-12-04, see below |
| P6 | Firing controller (D3, D8, D9, D11) | live A/B 2026-12-04 (local, rate 4, 4 alternating pairs, loaded host): energy-limited lateness median 42 → 1 tick (all pairs, −38 to −50); kills/min +1.4 paired mean (no loss shown); bytes 6.2 → 5.7 B/s; no panics; lead 1 fired 1 of 69 late, lead 2 none of 68. Map wait and `--staged-map-wait` removed. Three Codex review rounds resolved (round-3 must-fix graded a false positive, made structural). Deaths 0.13 → 0.38/min attributed: all from sample bots, Poisson noise. Landed `3e9e392`..`840adf6` |
| P-wave | Finer per-client wave at own spawn feeding per-opponent Pareto lists (D4) | waits for P3 (same files) and I5 (ranking) |
| I3 | Read-only: energy rate, timing and polling | reported 2026-12-04; feeds Q1 |

## Round 1 (prepared 2026-12-04)

Session assessment before the peer:
- Q1 energy: ledger-triggered decisions with a sparse poll (I3 design 1): poll fast for the first seconds of a map to learn the rate, after own kills and deaths, and every 3 s otherwise; trigger decisions when the ledger says a useful shot is affordable. Server-side arming later, as its own closed-loop test.
- Q2 architecture: B (wave plus per-opponent Pareto set, rebuilt on own spawn, opponent spawn and substantial map change), after I2's architecture-independent fixes (stored exact paths per belief version, lazy rank-order verification, narrowed invalidation, diagnostics only for the chosen shot).
- Q3 fire-time check: roster, blockers, own projectiles and energy exact at fire time (µs on a stored path); map may be stale within the change detector and timer.
- Q4 change detector: planet-set change plus a timer first; per-path field-change bound as a follow-up experiment.
- Q5 accuracy axis: keep the geometric offset now; add a hit-probability score once measured.
- Decided by the session (small): precompute threads at utility QoS, verification and estimator at user-initiated.

## P3 results

Branch `worktree-agent-a17d1b7071d3fb113`: `7c6d6c9` adds per-stage timing (`route_search.verification_stages`) and `devtool prepared-verify`; `42522ea` is the change. Each prepared route stores its exact substep path through the victim. Verification forecasts races once, ranks eligible routes with current energy and races, and verifies in rank order until the first race-safe hit plus up to two close same-victim alternatives for the residual agreement check. An integer route prepared on the dispatch belief version only re-tests its stored path against the current roster; a newer version or a fractional angle is simulated again (the peer's Q3 point; a prepared fractional path is tied to its exact wire angle, so this could be relaxed later). Diagnostics run only for verified hits; they feed recording and console output only. The socket thread's blanket `world_revision` rejection is replaced by checks on our id, position and projectiles, and on any player's position; other players' shots no longer reject. Epoch, boundary and the 200 ms age stay (no reason found to change the age). `world_revision` remains for the observed-retry check. Review fixes (cross-model review): a first version tested only the roster along the stored path, which missed a respawn elsewhere changing which of our projectiles reaches the victim first, so any position change rejects again; and a target covered by our own projectile keeps the result (for the `own_hit_pending` wait) only when one of its routes still confirms on the current roster, as before.

Replay (M4, release, single-threaded verification, flight cache off): `devtool prepared-verify` on disclosed captures 179, 183, 185, 186 and 187, every recorded decision with at least 96 fitted paths, recorded energy and roster. Arm `same` prepares and verifies on the decision's belief; arm `changed` prepares on the previous decision's belief. Statistics over decisions with an eligible route (719 and 716). One run per build (base `7c6d6c9`, after `42522ea`); times in µs.

| Stage | same, before p50/p95 | same, after p50/p95 | changed, before p50/p95 | changed, after p50/p95 |
| --- | --- | --- | --- | --- |
| total | 360 / 1,324 | 73 / 909 | 354 / 1,292 | 117 / 980 |
| confirm (sims, path checks) | 230 / 786 | 2 / 19 | 224 / 772 | 46 / 121 |
| diagnostics | 22 / 67 | 8 / 19 | 17 / 57 | 5 / 18 |
| race forecast | 0 / 842 | 0 / 876 | 0 / 843 | 0 / 893 |
| residual agreement | 1 / 93 | 0 / 103 | 0 / 90 | 0 / 105 |
| simulations per decision (mean) | 7.70 | 0.05 | 7.69 | 1.39 |

Chosen shot, wait reason and verified/unverified agree on 1,289/1,289 `same` decisions. On `changed`, 1,283/1,284 shots agree; the one difference (capture 183) is the expected cost of ranking by prepared flight time and offset before re-simulation. The race forecast now dominates p95; live it reads the flight cache. Limitations: one timing run per build, no flight cache, firing control at the verification clock (live it re-ranks up to 200 ms later on the verified prefix only), and the `changed` arm keeps the roster fixed.

Live check (2026-12-04, local server, 150 s each, release, `--precompute-targets` with recording into a scratch database, three sample bots, default map wait): after 140 decisions, 6 prepared shots (5 re-simulated after a belief update, 1 on a stored path, one simulation each), no discards, no panics, `energy_to_write_us` 374–525 ms; main `57ec073` 136 decisions, 12 prepared shots, no discards, no panics, 315–521 ms. Energy-to-write is dominated by the 300/500 ms map wait in both. Most ready batches had no eligible route (energy or moved victims). The runs are too short to show the rejection change.

## P6 results

Branch `worktree-agent-a83b59b0fa3d3ab1e`, `62ac66e`; contracts in [runtime contracts](../runtime-contracts.md#firing-control-p6).

Design as built: a pure `FiringController` (`src/firing.rs`) inside the session loop, with the step clock, an exact energy ledger, the search triggers and deadlines, holding and arming, and the poll schedule; the session keeps socket I/O, the worker, the map wait and the fire-time check, and wakes at the controller's next deadline (at most 20 ms). Decisions now start on named events and deadlines, not on energy replies; the reply-triggered `PendingEnergy` path and its 1 s / 3 s poll are deleted. Interpretations made (not re-decided): the option book is the ranked candidate set of the latest search (`top_hits`, prepared Pareto routes) rather than a store kept across searches, because D5's exact roster makes a stored alternative unusable without a new simulation after the respawn that would trigger it, and every such event searches again at once; the map wait is unchanged as policy but counts from the search request, so in energy-limited shots it lies before the send time and costs nothing, while refreshes, re-aims and retries skip it (as the prepared retry already did). Stricter than before: any player that moved during an ordinary search rejects its result (`roster_changed`, D5), not only with an own projectile in flight. New switch: `EINSTEINBOT_ARM_LEAD_TICKS` (1 or 2) for the lead A/B only.

Offline replay (`devtool firing-replay`, debug build, main DB captures 186-187 remote rate 2 and 195-199 local rate 4, 22 bot sessions): every reply is first checked against the controller (the step its energy pins, the ledger energy there, when the clock expected that step), then every Nth reply anchors it. A shot sent `lead` ticks early counts as late when the step's messages arrive more than `lead` steps earlier than predicted or the ledger counted a step's energy too little. No free anchors from armed shots (the old build armed nothing), so N = 5 (about the 5 s poll) is pessimistic.

| Server, anchors | Replies checked | Rate learned | Ledger misses (residual > rate/120) | Late, lead 0 | Lead 1 | Lead 2 |
| --- | --- | --- | --- | --- | --- | --- |
| local, every reply | 657 | after 3 replies (5 in 2 sessions) | 0 | 21.6% | 4.3% | 0.0% |
| local, every 5th | 488 | after 3 anchoring replies | 0 | 37.7% | 9.4% | 0.4% |
| remote, every reply | 266 | after 3 replies | 0 | 17.3% | 0.4% | 0.0% |
| remote, every 5th | 241 | after 3 anchoring replies | 0 | 29.9% | 4.6% | 0.4% |

(After the review fixes below. The first version, which measured the period across clock-labelled anchors, read 0.0% at lead 2 locally but stayed at 60 Hz on servers slower than about 57 steps/s.)

The ledger is exact (residual p99 below 1e-14 energy between kills and deaths). Local arrival jitter around the pinned clock is under a millisecond for most replies; the late cases are almost all exactly one step, from step labels that disagree by one between the clock and an energy chain started after a death or kill (the clock labels the first reply of a chain). Lead 2 absorbs them; lead 1 would fire a tick late in about 3-12% of shots, in line with D9's estimate. E1's lateness (energy-limited median 38 ticks local, 50 remote) is not replayable offline: it is dominated by the reply wait and the map wait, which only a live run measures.

Review (fresh-context Claude reviewer on `62ac66e`, attacks named): found a unique defect class that changed the code. Fixed: the period was measured from steps the clock had labelled itself, so a server slower than about 57 steps/s stayed at 60 Hz, the rate was dropped every 5 s and sends came early (now per-chain period, rate-learning step labels, a wider step window and the shot-length step rate as nominal); a busy loop on deadlines the session could not act on yet (map wait, board mode); a stale armed shot's later replacement was dropped (now held); over-age held results were sent while their refresh ran, and prepared ages were measured from receipt instead of dispatch; a shot reported after a reply could escape its charge; the free anchor did not require an exact ledger. Not changed: "lead 2 arrives about one tick early in practice" is the send-time semantics chosen to never arm early (documented in the contracts; for the live A/B). Rejected as minor: reply steps ignore the energy cap (ledger and clock shift together).

Codex diff review (round 2, via the coordinator), fixed in `9b290f8` with a test each that fails without its fix: no pre-arming on the assumed 60 Hz clock before the period is measured (a reply must show the shot affordable); no energy-derived reply step when regeneration may have been clipped at the cap (double charge); the learned rate is relearned when the shot-length step rate contradicts it; a held shot past its age limit is never sent; a `ShotBegin` is matched by velocity and angle, and the stale original firing keeps its pending replacement tracked; an own projectile finishing drops a held shot; passive sessions keep the fixed poll cadence. Confirmed by the user: option book = the latest search's ranked candidates plus prepared routes; lead = send when step A-2's messages arrive.

D11 (user, 2026-12-04) in `23a01f3`: no map wait. Searches start at once on the latest published belief; the fire-time check stays exact on roster and own state. Removed: the 300/500 ms wait, the opening bypass, `--staged-map-wait` (flag, environment, config key, capture metadata), the `map_wait_*` decision fields and the `MapWait` activity.

Live A/B (2026-12-04, local server 127.0.0.1:3490, rate 4, dev builds: `23a01f3` "new" vs main `d9274f4` "main", one bot `Einstein` against three sample bots, scratch DBs `/tmp/einstein-p6/ab*.sqlite3`). Eight alternating 120 s runs, new and main in pairs (n m m n n m m n), 10 maps per arm, then lead 1 and lead 2 once more. The host was loaded (another agent's job at about 7 cores, 1-minute load up to about 30), the same for both arms. "E1 lateness" is `/tmp/einstein-e1` hindsight (fire step minus first affordable step; energy-limited = the crossing came after the previous shot or respawn); "own" is `shot_fired.lateness_ticks` for shots planned before they were affordable.

| Arm | Min | Kills/min | Deaths/min | Shots/min | Bytes/s | E1 energy-limited p50 / p90 (n) | E1 other p50 / p90 (n) | Own lateness, late >= 1 tick |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| main | 7.9 | 16.65 | 0.13 | 31.4 | 6.22 | 42 / 79 (153) | 42 / 72 (90) | n/a |
| new (lead 2) | 8.0 | 17.98 | 0.38 | 34.6 | 5.67 | 1 / 17 (220) | 2 / 9 (48) | 0 of 138 |
| new, lead 1 | 2.0 | 16.70 | 0.51 | 34.9 | 5.49 | 0 / 8 (54) | 5 / 22 (15) | 1 of 69 (all shots) |
| new, lead 2 reference | 2.0 | 13.01 | 0.50 | 34.0 | 5.48 | 1 / 23 (56) | 5 / 19 (9) | 0 of 68 (all shots) |

- Lateness: energy-limited median 42 -> 1 tick (E1 baseline on older captures 38), lower in all 4 pairs (-38 to -50 ticks per pair, paired mean -43.8, sign test 4 of 4; `scripts/paired_compare.py` with pairs as units). About 0.7 s earlier per energy-limited shot, beyond the user's 0.5 s expectation.
- Strength: kills per minute +1.4 (paired mean; 3 of 4 pairs better, one -11), shots per minute +3.2 (3 of 4). Four 2-minute pairs cannot separate this from noise (per-pair spread about 9 kills/min); the A/B shows no loss, not a measured gain.
- Waits on low energy: new 650 of 925 decisions, main 176 of 423. Not comparable as a share: the new build searches on events and energy steps, so most searches end in a wait.
- Bytes sent: 5.7 vs 6.2 B/s (fewer polls; about a third of the remote budget). Panics: none in any run.
- Lead 1 vs 2 (one run each): lead 1 fired 1 of 69 shots a tick late, lead 2 0 of 68 (the controller's own measure). With lead 1 a shot sent on time is never "energy-limited" in the record (it is read in its affordable step), so the comparison is over all shots. Consistent with D9 and the replay (lead 1 misses ticks sometimes, lead 2 not); lead 2 stays.
- Deaths 0.13 -> 0.38 per minute (1 vs 3 deaths): every death in all ten runs was a sample bot's shot (none self-inflicted, none with a sent shot still pending); 3 vs 1 is within Poisson noise.
- Review round 3 (Codex via the coordinator), fixed with a test each that fails without its fix: a re-aim with the armed controls sends no replacement (no double shot); near the cap an unmeasured clock does not count reply steps from energy; after a boundary, dispatch waits until the live map is the new round's and the roster is usable (restores the coverage the removed opening test gave); the slow-server test now requires a confirming reply and a read after the affordable step. Graded false positive: "an immediately affordable prepared replacement bypasses the fire-time check" (every result with a shot runs `fire_time_rejection`, including `fire_time_change`, before `search_finished`; the replacement path now also runs the shared send-time check, so no test fails before).
- Limitations: short runs, one machine under heavy unrelated load, sample bots only (they rarely kill: deaths 0.1-0.5/min), local pinned server only (no remote or Raspberry Pi test), D11 and the controller measured together.

## Peer record

- 2026-12-04 Codex `gpt-6.2-sol`, design mode, tiers brief: proposed the deferred backup independently (D1 matched), added M1/M2 (added verification), argued against fixed early/mid/late settings and against audits and respawn speculation in the first budget. OpenCode failed.
- 2026-12-04 Round 1, Codex `gpt-6.2-sol`, design mode (OpenCode failed again). Impact: Q1 added a distinction (deciding on predicted energy vs sending on it; a sent shot cannot be cancelled), adopted. Q2 matched B. Q3 added that the fast path must be tied to the exact outgoing control (fractional adjustments need exact verification), adopted. Q4 dissent: geometry trigger on active paths plus maximum age and coalescing, vs session's planet-set change plus timer. Q5 dissent: robustness score over a panel of belief perturbations, vs session's keep-offset-for-now. Five falsifications named.
- 2026-12-04 Q6 (firing structure), Codex `gpt-6.2-sol` (OpenCode failed). Session view before the peer: build A now behind B's interface (I6's suggestion). Peer: B inside the session loop with A's step clock first; rescoring driven by a named list of relevant events and deadlines rather than every wake. Impact: changed the plan to B-in-loop, which also matches the user's D3 wording, so Q6 is resolved by D3 and not asked. Added verifications: the exact-threshold case (energy reached by the end-of-step increment fires at step N+1), deadline-aware wake (a 20 ms timer can miss a tick), and early arming vs fire-time checks (a move after arming does not disarm; re-send or validate close to send). Four falsifications named.
- 2026-12-04 P5 results, Codex `gpt-6.2-sol`, premise mode (OpenCode failed). Agreed with not integrating the sampled probability on its own. Added verifications, all run: configuration chosen on training layouts only, a `residual_rms`-only control, energy-matched hits. It also noted that fired-only live labels cannot rank alternatives. Five falsifications named.
- 2026-12-04 P5b results, Codex `gpt-6.2-sol`, premise mode (OpenCode failed). Agreed: not integrating; MLP as benchmark. Added verifications, all run: per-layout effects and leaving out the two large layouts, overlap of the shots centring gains or loses, provenance of menu angles. Its point that the posterior-only gain is exposed to the partial look is recorded as unconfirmed. Its alternative explanation for the residual signal (a proxy for hard routes rather than local amplitude) is not ruled out. Six falsifications named.

## P5 calibration results

Offline only (D7). Live targeting is unchanged. Tooling: commit `569c6af` on branch `worktree-agent-a3ad5b1e737809cae`.

**Setup.**
- Estimate: P̂ = k/N, the fraction of N joint samples in which the exact flight hits the intended victim (frozen roster, the same flight as the oracle label).
- A joint sample combines two draws:
  - a Laplace draw of `[x, y, radius]` (mass 0.1 r³), applied to planets within 300 units of the nominal path, with radii clamped to 20–40;
  - a per-axis Matérn-3/2 acceleration process over the nominal path's arc length, applied per tick, with the length taken from `Noise::shape`.
- Process sd sources:
  - `shape`: `Noise::shape`, the estimator's prior model-error sd;
  - `fog`: the fog's RMS unseen pull divided by √2;
  - `correction`: |residual correction|/√2. This is an ad hoc source added under U4.
- The residual correction stays in every sample. Each menu uses common random numbers.
- Scales: Σ multiplies the covariance and `unseen` multiplies the process sd.
- Σ is rebuilt offline from the recorded map, prefix, residual model and contacts (`estimator::belief_uncertainty`, a new public accessor). On every decision that recorded a covariance, every offline/live sd ratio was 1.00 (b00-2 checked in full; the devtool reports the check per decision). The live Σ was `not_computed` on about 85% of decisions, so every candidate uses the rebuilt Σ. No candidate was unavailable.
- Platt scaling on logit((k+0.5)/(N+1)) was fitted on the training layouts.
- Data: train is captures 79–96 (8 layouts, 7,970 candidates). Test is the four fresh E-full layouts (1,099 candidates, 256 menus, 213 of them with an oracle hit), as in "Confidence from the shot path".
- Builds: dev profile for the exports, release for cost.
- Commands:
  - `devtool aim-rank-data CAPTURE:0 --path-features --hit-probability NAME=SIGMA,UNSEEN[,shape|fog|correction]... --samples N DB`
  - `python scripts/neural/aim_hit_probability.py TRAIN TEST [--live DIR] [--reference DIR_N1024] [--chosen NAME]`

**Results on the oracle labels, test layouts, pooled.**

| Method | Brier | Reliability | Resolution | Log loss | Hits by P | Energy | Hits, live score with −55 ln P |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| MLP, path features | 0.0324 | 0.0026 | 0.128 | 0.112 | 206 | 2,747 | 204 |
| Logistic, path features | 0.0357 | 0.0019 | 0.124 | 0.131 | 206 | 3,098 | 205 |
| Recorded order | | | | | 200 | 3,225 | |
| P̂ Σ×1 + correction×0.25, Platt (chosen) | 0.0614 | 0.0029 | 0.099 | 0.218 | 205 | 3,190 | 203 |
| P̂ correction×0.25 only, Platt | 0.0654 | 0.0053 | 0.097 | 0.228 | 205 | 3,199 | 204 |
| P̂ Σ×1 + shape×0.1, Platt | 0.0896 | 0.0019 | 0.069 | 0.275 | 204 | 3,209 | 201 |
| P̂ Σ×1 + fog×0.1, Platt | 0.0947 | 0.0091 | 0.073 | 0.449 | 205 | 3,237 | 201 |
| P̂ Σ only, Platt | 0.1186 | 0.0072 | 0.046 | 0.433 | 202 | 3,217 | 200 |
| MLP + logit P̂ (chosen) | 0.0320 | 0.0012 | 0.127 | 0.110 | 208 | 2,672 | 206 |
| Logistic + logit P̂ | 0.0353 | 0.0024 | 0.125 | 0.129 | 208 | 3,026 | 205 |

- Uncertainty is 0.158 on every row.
- Reliability table for the chosen P̂ with Platt, as (n, forecast, observed) per tenth: (55, .05, .04), (59, .15, .15), (45, .25, .16), (38, .34, .34), (31, .46, .71), (24, .56, .67), (30, .65, .73), (29, .75, .83), (25, .85, .84), (763, .99, .98).
- The same table for the MLP: (128, .03, .02), (56, .14, .12), (12, .25, .17), (9, .34, .67), (5, .47, .60), (10, .56, .40), (9, .67, .67), (25, .75, .88), (41, .86, .71), (804, .99, 1.00).

**Ablations (U4), test Brier after Platt.**
- `shape` process:
  - every joint Σ{0.5,1,2} × unseen{0.5,1,2} cell and unseen-only gave 0.090–0.097 and 198–200 hits;
  - the raw P̂ is far too low (mean 0.07 at ×1): the prior-level sd scrambles flights;
  - ×0.05–0.25 gave 0.0896–0.0901.
- Σ scale barely matters: Σ-only is 0.1191, 0.1186 and 0.1185 at ×0.5, ×1 and ×2.
- `correction`: 0.0614–0.0681 across scales 0.125–2. Adding Σ helps a little (correction ×0.25 alone 0.0654, with Σ×1 0.0614).
- Choosing the configuration by leave-one-layout-out Platt CV on the training layouts alone also picks Σ×1 + correction×0.25 (CV Brier 0.0409), so the choice did not leak from the test layouts.
- Control: a logistic model on `residual_rms` alone scores 0.0651 with 207 hits at energy 2,799. That is almost the same signal as the chosen P̂, and cheaper. Adding logit P̂ to it gives 0.0541.
- Energy matched by a per-unit penalty:
  - P̂ drops to 202 hits at 2,329, because its probabilities saturate near 1;
  - the MLP gets 206 at 2,562 and MLP + P̂ gets 208 at 2,547.
- Sample count, against N=1024 on the test layouts (same draws, Platt fitted at N=256):

  | N | 16 | 32 | 64 | 128 | 256 | 512 | 1024 |
  | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
  | Brier | 0.0650 | 0.0633 | 0.0627 | 0.0615 | 0.0614 | 0.0612 | 0.0613 |
  | Same top pick as N=1024 | 88% | 90% | 90% | 93% | 95% | 96% | 100% |
  | Hits | 205 | 205 | 204 | 205 | 205 | 206 | 206 |

  Σ-only is stabler: 95% at N=16 and 98% at N=256.

**Layout-paired statistics (U5).** Layout bootstrap, 4 layouts, 4,000 draws; `scripts/paired_compare.py` was not on this branch.
- Chosen P̂ minus MLP: Brier +0.029 [+0.007, +0.069], hits −1 [−6, +3]. Per layout, P̂ has Brier 0.090/0.005/0.010/0.018 on b00-2/b00-3/b01-2/b01-3 and hits −2/0/+1/0.
- MLP + P̂ minus MLP: Brier −0.0004 [−0.0023, +0.0017], hits +2 [0, +4] (+1 on b00-2 and b01-2).

**Live outcomes (separate).** The labels cover the fired choice of each menu: the next own shot with the same control, a hit when it ended within 4.1 units of the victim's tracked position.
- 240 fired choices: 153 hits live and 187 under the oracle. 34 were oracle hits but live misses; there was no case the other way.
- Brier against the live labels: logistic 0.172, logistic + P̂ 0.170, MLP + P̂ 0.171, MLP 0.175, chosen P̂ 0.185, Σ-only 0.247.
- All the models were trained on oracle labels, so they are overconfident live. Fired-only labels cannot rank the alternatives that were not fired.

**Cost.** Release build, one thread, b00-2 and b01-3 (531 candidates, mean 58 flight ticks). The shared M4 was loaded (load average 13) while other agents ran.
- Per candidate, median/p95: 4.4/10.1 ms at N=64 and 16.9/40.0 ms at N=256.
- Per menu: 18/42 ms at N=64 and 70/166 ms at N=256.
- Rebuilding Σ, the noise shape and the fog: 54/124 ms per decision. Live, Σ exists only after a full-row refit.

**Verdict.**
- P̂ on its own fails the pass criterion: Brier 0.0614 against 0.0324, and fewer hits at equal energy.
- The physically motivated parts, the Laplace Σ and the estimator's prior unseen process, carry little ranking signal on these menus. Almost all of P̂'s signal comes from the size of the residual correction along the path, which `residual_rms` already captures.
- As an added feature, P̂ technically passes with the chosen configuration (MLP + P̂ 0.0320, 208 hits, 75 less energy). The Brier gain is inside noise, and with correction×0.5 the same test gives 0.0327, a fail. Treat it as unconfirmed.

**Limitations.**
- Only 4 test layouts.
- The `correction` source is a heuristic, not a posterior variance.
- The process is indexed by the nominal path.
- Each Σ draw is held fixed against an unchanged correction.
- Radii are clamped, and 14 of 255 candidates on b00-2 moved an `AtBound` planet.
- Live labels exist only for fired choices.
- Cost was measured on a loaded machine.

## P5b posterior variance results

Offline only (D7, D10). Live targeting and ranking are unchanged. Tooling is in commits `b5c5ac8`, `741e232` and `519a80e` on branch `worktree-agent-ad6fd143d16f452d1`.

**Setup.**
- Posterior variance: the residual smoother (RTS) now also returns the smoothed variance of the model-error process at each observed row. A unit test checks it against dense Gaussian conditioning and checks that the published mean is bit-identical. Off the paths, `ResidualPosterior` conditions on the nearest observed cell only: relative variance `1 − ρ(d)²(1 − u_row)`, times the prior sd `Noise::shape`. It is built offline (`estimator::residual_posterior`); the live build is unchanged.
- Sources for the sampler's per-tick process sd:
  - `posterior` (new);
  - `correction` (P5);
  - the fog pull;
  - the prior shape.

  The fog pull can also be added in quadrature, as the term for what we don't know (D10 point 1). The Laplace Σ draw is optional, as in P5.
- Flights now pass through the victim. A sample hits when its closest approach is within the player radius, which is the same outcome as the flight that stops there. Perturbations still follow the stopping nominal path. The counts reproduce P5's exactly (b00-2, all candidates). The closest approach also gives a signed miss offset per sample.
- Spread (D10 point 2): the sd of sampled positions at the nominal closest-approach tick, along and across the path. It is compared with the true-map flight's error at that tick, from oracle replay of the true map against the belief.
- Centring (D10 point 3):
  - The angle changes by −(mean sampled offset) / (d offset / d angle), with ±0.15° probes. The change is capped at 0.55° and rounded to millidegrees; speed 3 is left alone.
  - `checked` keeps the new angle only if it still hits on the believed map, as the live fractional refinement does.
  - Geometric centring on the nominal path is the control.
  - Ranking by mass on the victim uses the passed fraction times the normal mass within radius 4, with the offset sd scaled on training.
- N = 128 and 14 configs. Platt scaling and the config choice (leave-one-layout-out Brier) use the 8 training layouts only. Layout bootstrap uses 4,000 draws. `scripts/paired_compare.py` is not on main.
- Commands:
  - `devtool aim-rank-data CAPTURE:0 --path-features --hit-probability NAME=SIGMA,UNSEEN[,SOURCE[,FOG]]... --samples 128 DB`
  - `python scripts/neural/aim_posterior.py TRAIN TEST`
- Working data is in `/tmp/einstein-p5b/`: `tools/export.sh`, `panel/` and `report.json`.

**Layouts.**
- Train: the 8 P5 layouts, captures 79, 82, 85, 87, 90, 94, 95 and 96 (7,970 candidates).
- Test: 21 layouts, 24,886 candidates, 5,991 menus, 5,139 of them with an oracle hit.
  - The 4 jolly E-full layouts from P5.
  - 12 local captures with disclosed planets and recorded menus: 80, 81, 83, 84, 86, 88, 89, 91, 92, 93, 97 and 98. Captures 97 and 98 are large, with 4,958 and 4,156 candidates.
  - 5 remote captures: 179, 183, 185, 186 and 187. Capture 180 repeats 179's layout and is counted once.
- Excluded:
  - capture 99, with 14 candidates;
  - captures 100–178 and 188–200, which disclose no planets;
  - captures before 79, which have no recorded menus.
- Synthetic worlds were not needed. Only captures have recorded menus and beliefs, and these give 5 times the P5 panel.

**Calibration (test, pooled; uncertainty term 0.139).**

| Method | Brier | Reliability | Resolution | Hits by P | Energy | Hits at MLP energy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| MLP, path features | 0.0449 | 0.0005 | 0.094 | 5,005 | 72,127 | 5,005 |
| Logistic, path features | 0.0465 | 0.0005 | 0.093 | 5,001 | 81,042 | 5,001 |
| Recorded order | | | | 4,945 | 82,626 | |
| `residual_rms` only | 0.0690 | 0.0060 | 0.076 | 4,895 | 69,422 | 4,895 |
| log posterior sd RMS only | 0.0926 | 0.0026 | 0.048 | 4,900 | 70,150 | 4,900 |
| P̂ Σ + correction ×0.25 (LOLO choice overall) | 0.0776 | 0.0109 | 0.072 | 4,977 | 82,383 | 4,953 |
| P̂ posterior ×0.5 | 0.0850 | 0.0023 | 0.056 | 4,968 | 82,509 | 4,884 |
| P̂ posterior ×0.1 (LOLO choice, posterior alone) | 0.0898 | 0.0032 | 0.052 | 4,956 | 82,583 | 4,827 |
| P̂ Σ + posterior ×0.1 (LOLO choice among posterior configs) | 0.1008 | 0.0073 | 0.046 | 4,933 | 82,332 | 4,865 |
| P̂ Σ + posterior ×0.25 + fog ×0.1 | 0.1059 | 0.0040 | 0.036 | 4,945 | 82,328 | 4,903 |
| P̂ Σ only | 0.1141 | 0.0108 | 0.036 | 4,926 | 82,264 | 4,845 |
| MLP + logit P̂ posterior ×0.1 | 0.0442 | 0.0008 | 0.096 | 5,010 | 74,089 | 5,009 |
| MLP + logit P̂ Σ + posterior ×0.1 | 0.0451 | 0.0016 | 0.095 | 5,006 | 72,716 | 5,007 |
| MLP + logit P̂ correction | 0.0453 | 0.0024 | 0.096 | 5,013 | 69,969 | 5,013 |

- Every P̂ on its own is worse than the MLP, with intervals that exclude zero; for posterior ×0.5 the difference is +0.040 [+0.007, +0.080]. At the MLP's energy, the posterior configs get 121–178 fewer hits, because P̂ saturates near 1.
- Σ helps in the training LOLO (posterior + Σ 0.0448 against posterior alone 0.0472) but hurts on test (0.101 against 0.090).
- The fog term makes Brier worse at every scale. The fog pull barely tracks the error (ρ 0.09–0.16).
- MLP + logit P̂, each against the MLP alone:
  - posterior + Σ, the training choice: +0.0001 [−0.0017, +0.0033], hits +2 [−6, +9] at equal energy;
  - correction: +0.0004 [−0.0040, +0.0089];
  - posterior alone: −0.0007 [−0.0014, −0.0002], hits +5 [−1, +11], and +4 [−1, +9] at equal energy. It is better on 16 of 21 layouts, and −0.0008 without captures 97 and 98.

  I added the posterior-alone group after a partial run on 18 layouts showed the Σ-free configs ahead on test. Within the group, the training LOLO picked the config. Treat this result as unconfirmed until it holds on a fresh panel.
- On the 4 old layouts alone, MLP + Σ + posterior looked like a pass: −0.0013 [−0.0020, −0.0009]. It did not replicate on 21 layouts. Under U5, the small panel misled.

**Spread by flight time (D10 point 2; test, 23,290 candidates whose true flight reached the closest-approach tick).**
- The predicted cross-track sd ranks the true error well:
  - Spearman ρ is 0.77 for Σ + posterior, 0.79 for correction, 0.73 for posterior alone and 0.72 for Σ alone;
  - along the path, ρ is 0.75–0.80;
  - flight ticks alone give ρ 0.59. Within tick bins, ρ stays at 0.41–0.82, so the spread adds more than duration.
- Growth with ticks, for Σ + posterior:

  | Ticks | n | Median absolute cross error | Median predicted sd | RMS error |
  | --- | ---: | ---: | ---: | ---: |
  | 0–15 | 1,762 | 0.001 | 0.002 | 1.2 |
  | 15–30 | 6,096 | 0.004 | 0.008 | 7.3 |
  | 30–45 | 4,516 | 0.014 | 0.032 | 16 |
  | 45–60 | 3,043 | 0.040 | 0.114 | 26 |
  | 60–90 | 3,591 | 0.117 | 0.372 | 43 |
  | 90+ | 4,282 | 0.567 | 1.755 | 85 |

  The median error grows as ticks^2.4, and so does the predicted sd.
- The shape is not Gaussian. Errors are mostly tiny deviations plus some route divergences, where the true flight passes a planet differently; the divergences dominate the RMS.
  - With a scale fitted on training, |z| < 1 for 57–70% of candidates, and |z| < 2 for 66–76% (a Gaussian gives 68% and 95%).
  - In the upper deciles the predicted sd is about 5–10 times the median error.
- So the spread is a usable ranking and spread measure, but not a calibrated error model.

**Aim for the middle (D10 point 3; oracle hits on the test layouts).**

| Rule (posterior ×0.1 alone unless noted) | Hits | Energy | Against the recorded choice, at its energy | Against the MLP, at MLP energy |
| --- | ---: | ---: | ---: | ---: |
| Recorded choice | 4,945 | 82,626 | | −97 [−201, −32] |
| MLP | 5,005 | 72,127 | +60 [+21, +115] | |
| Mass on the victim | 4,992 | 82,054 | +47 [+22, +74] | −82 [−191, −9] |
| Mass on the victim, correction source | 5,001 | 82,263 | +56 [+22, +99] | −21 [−39, −6] |
| Recorded choice, spread-centred, unchecked | 4,927 | 82,626 | −18 [−59, +21] | |
| Recorded choice, spread-centred, checked | 4,978 | 82,626 | +33 [+8, +70] | |
| Recorded choice, geometric centring, checked | 4,978 | 82,626 | +33 [+5, +72] | |
| MLP, spread-centred, checked | 5,037 | 72,127 | | +32 [+4, +73] |
| MLP, geometric centring, checked | 5,038 | 72,127 | | +33 [+0, +79] |

- Spread centring without the check loses hits: −127 with Σ + posterior and −166 with correction. It moves angles toward samples that are blocked or skewed.
- With the check, spread centring gains the same as geometric centring. On the MLP's picks, the two share 61 of their 63–65 gained shots and 26 of their 31–32 lost ones.
- The centring gain sits mostly in capture 97 (+21); without captures 97 and 98 it is +7.
- The recorded menu angles are integers (7 of 24,886 are fractional). **Corrected by C1 (2026-12-04):** the live fractional refinement does *not* centre menu hits. `centered_angle` has one call site (`strategy.rs` ~1488), on the fallback seed after `rank_hits` found no predicted hit; a predicted hit fires at its integer angle. All 5,499 sent angles on the 17 panel captures equal the recorded choice (observed, `set_angle` joined to `target_decision`), so the +33 is not realized live.
- Choosing by mass on the victim beats the recorded order, but loses to the MLP at equal energy.

**Cost.** Release build on the shared M4 (load average 5–13); b00-2 and b01-3, 531 candidates, one posterior config.
- Building the posterior: 77/197 ms per decision (median/p95), multithreaded.
- P̂ with the spread fields: 19/31 ms per candidate at N=64 and 36/60 ms at N=128. Per menu: 86/124 ms and 167/246 ms.
- Flights that pass through the victim run on to the tick limit, which makes the sampler about 4 times P5's hit-only cost (4.4 ms per candidate at N=64).
- The MLP and the path features cost microseconds.

**Verdict.**
- Pass criterion:
  - P̂ alone fails (best 0.0850 against 0.0449, with fewer hits at equal energy);
  - as an added feature, the training choice (Σ + posterior) fails;
  - posterior alone passes nominally (Brier −0.0007, interval excluding zero; hits +4 [−1, +9]), but its group was chosen after a partial look at the test layouts, so it is unconfirmed.
- Why the principled variance does not help (inferred): a Gaussian posterior variance depends only on where the observed rows lie, not on how large their residuals were. So it cannot see the local misfit, such as an unfound planet, that makes shots miss. The ad hoc correction magnitude can, which is why it ranks better. The peer's alternative explanation is not ruled out: residual size may simply mark hard routes.
- D10:
  - the spread works as a spread measure by flight ticks (ρ 0.73–0.79; error grows as ticks^2.4) but not as a calibrated probability;
  - aiming for the middle adds nothing over geometric centring with a believed-hit check, which the live bot does not do for menu hits (C1); the gain is still available.
- Recommendation: do not integrate the sampled P̂ or spread centring.
- Next steps, if pursued:
  - a local, data-dependent model-error amplitude (for example scaled by residual size around the path), frozen first and then tested against the MLP on a fresh panel;
  - comparing fired angles with recorded ones, to confirm that live centring already captures the centring gain.

**Limitations.**
- The posterior conditions on the nearest observed row only, which overstates the variance between paths.
- The process is indexed by the nominal path, and only its sd changes, not its correlation.
- Labels are oracle labels on nominal-hit menus with a frozen roster.
- Energy matching uses one penalty fitted on the pooled test set.
- Captures 97 and 98 hold 37% of the test candidates; the key effects are also reported without them.
- Captures 79–87 recorded no live correction, so their P̂ has no correction mean.
- Cost was measured on a shared machine.


## P7 results

Branch `worktree-agent-ae75912c2b00f7213`. Offline screen (Stage 1) and live rerank (Stage 2); the game A/B runs through the paired-game harness, not here.

**Setup.**
- Data: `devtool aim-pool-data` (new) re-runs the current search on every recorded online decision and exports every predicted hit it ranks, in heuristic order, not only the five recorded `top_hits` (most decisions had more than five hits). The state is replayed from events, the belief is the recorded map with its correction rebuilt from the fitted prefix, the search energy is the recorded energy plus one second of regeneration with the wait to affordability ranked (rate 4 local, 2 remote; an emulation of P6 firing control, since these captures predate it). Labels: the oracle hit on the frozen roster, and `wasted` when the recorded game repositioned the victim (not by our own later shot) between our fire and impact times. The path features come from the library function the bot uses.
- Panels as in P5b: train 8 layouts (79, 82, 85, 87, 90, 94, 95, 96; 2,071 decisions with an undoomed hit; 15,228 ranked hits exported); test 21 layouts (6,728 decisions; 41,463 hits). Export on jolly at 10 threads, about 3 minutes. Working data in `/tmp/einstein-p7/` on both machines (not kept).
- Models (`scripts/neural/aim_ranker.py`): logistic on the base features plus all six path features, reduced logistic (base plus `residual_available`, `residual_rms`, `planet_only_hit`), and the 16-unit tanh MLP on all features. Equal feature budget means equal shortlist K: every model needs the same two simulations per shortlisted hit.
- Policy: take the shortlist of the `hit_score` order (top K, optionally with slots reserved for unrepresented flight-time/velocity bins), order it by `w·(wait + flight) − 55 ln max(P, 0.01) − 55 ln(1 + bounty)`, then skip doomed victims as live. "Available" counts oracle hits whose victim was not repositioned before impact. Equal energy: a per-velocity penalty on both arms' scores matched to the heuristic's total energy. Layout bootstrap, 4,000 draws, 95% intervals.

**Results, test panel (models fitted on the 8 training layouts; K = 8, no reserved slots, w = 1).** Heuristic: 5,515 hits, 4,564 available, energy 89,798, mean wait plus flight 61.8 ticks.

| Model | Brier | Brier minus MLP | Hits | Available | Energy | Hits at heuristic energy | Available at heuristic energy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| MLP | 0.0465 [0.0287, 0.0671] | | +97 [+15, +237] | +87 [+24, +180] | +2,345 | +91 [+10, +230] | +72 [+13, +161] |
| Logistic, full | 0.0496 [0.0315, 0.0697] | +0.0031 [+0.0016, +0.0052] | +76 [+5, +200] | +74 [+17, +162] | +2,639 | +70 [+2, +187] | +57 [+7, +136] |
| Logistic, reduced | 0.0554 [0.0347, 0.0785] | +0.0088 [+0.0052, +0.0126] | +58 [−7, +169] | +58 [+8, +134] | +2,941 | +59 [−8, +173] | +44 [−4, +116] |

- Paired against the MLP at K = 8: full logistic −21 [−39, −6] hits and −13 [−26, −1] available; reduced −39 [−71, −17] and −29 [−50, −10]. The MLP wins outside noise, so the simpler-model preference does not apply.
- Training leave-one-layout-out (heuristic 1,651 hits, 1,350 available): Brier MLP 0.0421, full logistic 0.0445 (+0.0024 [+0.0015, +0.0041]), reduced 0.0471 (+0.0049 [+0.0026, +0.0093]); hits / available at K = 8, w = 1: MLP +27 / +22, full +24 / +22, reduced +21 / +23 (each interval excludes zero).
- Concentration: capture 97 holds +63 of the MLP's +97 hits; without 97 and 98, +33 hits and +40 available. 12 layouts better, 3 worse (186 −4, 88 −2, b01-3 −1), 6 tied.
- Shortlist (MLP, w = 1, test, hits / available): K3 +72 / +68, K5 +87 / +78, K8 +97 / +87, K12 +98 / +87, all +100 / +89. K8 minus K5: +10 [+2, +20] hits. Reserved slots added nothing (K5 r2 +89 / +79, K8 r2 +95 / +84). LOLO: K3 +25 / +26, K5 +28 / +23, K8 +27 / +22.
- Time weight (MLP, K8, test, hits / available / mean ticks): w 0 +98 / −26 / 73.6; 0.25 +88 / −4 / 65.8; 0.5 +93 / +33 / 64.3; 1 +97 / +87 / 62.4. Lower weights buy oracle hits with longer flights that the recorded games then waste: oracle hits' victims were repositioned before impact in 6.6% (0–30 ticks), 13% (30–60), 17% (60–90), 29% (90–120) and 43% (120+) of cases. The marginal waste rate alone would price about 0.2 per tick, but w = 1 wins on available hits in both LOLO and test (inferred cause: at low w the bounty reward outweighs time and the model chases contested leaders). So the retained time weight is today's 1.
- Probability floor 0.01 vs 0.001: within 1 hit.

**Frozen configuration (recorded before Stage 3).** MLP on all eleven features, top-8 shortlist of the `hit_score` order, no reserved slots, flight and wait weights 1 (today's), floor 0.01, no energy penalty, reward terms unchanged. Weights refitted on all 29 layouts (56,691 hits) in `scripts/neural/weights/aim-ranker-v1.json`; parity rows in `aim-ranker-v1-parity.json`. Reasons: best Brier and hits in both training LOLO and test, gain holds at equal energy, K8 beats K5 on test and ties on LOLO, and the mature search's first batch is 8 controls, so K8 reranks that whole batch.

**Live (Stage 2).** Built behind `EINSTEINBOT_RANKER` with a separate `wait_cost_scale`; both removed at landing under U6 (the model ranker is the default, `Ranker::Heuristic` stays for offline comparison; the wait cost is again `flight_cost_scale` × (wait + flight), which Codex flagged as a heuristic-mode change otherwise). Contract in the [runtime contracts](../runtime-contracts.md#target-selection-and-shot-verification).

**Limitations.** Oracle labels on a frozen roster; "wasted" reads the recorded game, whose later events depended on what we actually fired. The rerun emulates P6 energy on pre-P6 captures. Captures 97 and 98 hold about 40% of the test decisions and most of the gain. The final weights are refitted on the test layouts too, so the test numbers describe the 8-layout fit, not the shipped one. MLP training uses one seed.

**M4 timing (Stage 3).** Release `devtool aim-pool-data --ranker heuristic|model` on the same build (P7 before the P8/P9 rebase; the rerank path is unchanged by them), one thread (`RAYON_NUM_THREADS=1`), captures 186 and 187 (remote, rate 2) and 92, 93 and 97 (local, rate 4), two repeats with the arms alternating per capture: 2,762 decisions with a predicted hit, each run twice per arm. The host was shared with other agents: 1-minute load 47 at the start, falling to 3–5 (recorded per run in `/tmp/einstein-p7/timing/load.log`, not kept).
- Rerank cost (features for up to 8 hits, two simulations each, plus the model): p50 0.91 ms, p95 2.09 ms, p99 2.57 ms, max 17 ms (one outlier under load). Applied on every model-arm decision (5,524 of 5,524).
- Whole search, paired per decision (median over repeats): +0.68 ms at the median, +2.1 ms at p95. Unpaired p50 9.2 → 9.9 ms; the unpaired p95 is lower for the model arm (59 → 53 ms), which is load noise, not a gain.
- The model changed the chosen hit in 859 of 2,762 decisions (31%).
- Affordable-to-fire delay: not measured live; no NewtonWars listener was up on 127.0.0.1:3490, and starting one was out of scope. Inferred: firing control searches ahead (energy 60 steps ahead) and holds a result until step `A − 2`, so the extra 0.7–2.1 ms, well under one 16.7 ms tick, can only delay a shot whose search ends within that margin of its send time (immediate re-searches of an affordable shot). Expect `lateness_ticks` unchanged; the game A/B records it per shot and should confirm it.

## Local follow-up while jolly is unavailable

- **P7 seed sensitivity (observed, retrospective).** Refit the 16-unit MLP on the original eight training layouts with seeds 314, 17, 47, 101 and 271. Replay the original 21 test layouts with the frozen top-eight policy. Relative to the heuristic at 89,798 energy, the fitted policies spend within 14 energy and gain 86–98 oracle hits and 68–85 available hits. Excluding captures 97 and 98 after matching energy on the full panel, the gains are 26–34 oracle hits and 28–40 available hits. Brier spans 0.04580–0.04653. This checks sensitivity to initialization and minibatch order on the original split. The frozen production model was fitted on all 29 layouts. None of the 43 local captures after 187 disclose planets, and the locally available harness summaries do not contain the decision data needed for this replay. Fresh-layout retraining, testing a local model-error amplitude feature and comparing to the shipped model remain open.
- **Live covariance (observed).** Of 1,380 decisions recorded in captures 220 onward, 292 have covariance. Of the 1,088 without it, 992 have an earlier decision in the same capture, bot and map epoch with covariance and the same planet count. The number drops to 434 within 1 s and 248 within 500 ms, and to zero when requiring identical planet parameters. This samples covariance seen by targeting and may miss intervening publications. Equal count is an optimistic bound on compatibility. Carry-forward needs a consumer, a planet correspondence check and an explicit age limit.
- **First decision after respawn and CPU tiers.** The archived M2 comparison above measured a slower first search. In captures 220 onward, excluding the first decision of each map epoch and grouping by changes in the bot’s recorded position, the 37 first recorded searches after placement instead take 15 ms median and 60 ms p90, versus 33 ms and 71 ms for 1,337 later searches. These are completed decisions pooled across games, with about 36 times as many later searches. Energy, map maturity and omitted discarded searches limit the comparison. The kill cost of latency remains unmeasured. The CPU-priority measurements above point to opening path bursts as the place to retest if contention becomes material.
- **Denial timing (observed, archived T1 decisions).** In the recorded top-five candidates, a different predicted hit could have reached the eventual killer before its launch, with the original 60 ms allowance, in 2 of 450 Savo deaths and 1 of 199 remote deaths when restricting decisions to the preceding second. Within 500 ms the counts are 1 and 0; within 250 ms both are zero. This uses the actual later launch and killer as hindsight, and covers only recorded candidates. The short-window ceiling within those menus is small. A denial policy score and game A/B remain unmeasured.
- **Opening guard and yield in isolation (observed, pilot).** Used the historical release replay builds from the 40-layout study: neither at `12ec97b`, both at `52ec039`, and two builds of the latter with one behavior disabled (guard-only SHA-256 prefix `f39066c8562d`, yield-only `2d00be12c2cc`). Refund disabled throughout. Eight deliberately selected layouts from that panel (synthetic 35411, 35414, 35417, 36004, 36010 and captures 186, 187, 96:0), one repeat each, 32 paths at 85 ms, six threads, rotated order, load 2.39–2.92. Versus neither, median sustained threshold differences were −3 ms guard-only, −32 ms yield-only and −39 ms combined. Median mean explored RMSE ratio differences were −0.002, −0.010 and −0.016 respectively. Removing the guard from the combination avoids the roughly 500 ms regression on capture 186, but yields a higher explored error ratio on all eight layouts in this run. A selected panel with one repeat can screen variants for a full replay and cannot establish generalization or repeatability.

## Remote test preparation and stronger-pool comparison

- **Historical energy mismatch (observed replay, server cause inferred).** The T1 script selects one modal wall-time regeneration slope for a capture. In 172–176, positive undisturbed replies before the final projectile finish have median slopes of 1.59–1.88 energy/s. The corresponding medians after the last finish are 1.999–2.000, with 16–18 samples per capture. The script selects 2.0 for the entire capture. Active samples in 179, 183 and 185–187 instead have medians of 1.99–2.01. The server source increments by `rate / 60` per loop step, so the leading explanation is a slower active loop in the earlier group. The historical captures lack an independent server tick counter and do not establish why the earlier loop ran slower. Holding all event accounting fixed but using active-rate estimates of 1.50–1.64/s brings median absolute first-six-minute errors from 15.16–98.07 to 0.57–1.91 energy. These rates were chosen from the same captures and some discrete errors remain. Claude Sonnet 5.5 added checks for active versus tail behavior, a server regime change across captures and residual jumps at kills. Active/tail and later-capture comparisons support the slope explanation. OpenCode model discovery failed.
- **Rate-2 closed-loop dry run, seed 48021 (observed).** Current source at `21fdf77`, local headless referee server, actual 512-byte bucket enforced for loopback. Scheduled sleeps of 16–24 ms plus 50 ms every 89 steps. The two 3,600-step rounds took 88.9 and 91.6 s. Focal traffic averaged 5.5 and 3.9 B/s, with at most 97 bytes per 10 s and 351 per 60 s, and at least 474 server credits remaining. Of 44 client launch diagnostics, 43 were within one estimated tick and one was two ticks late. All were classified as already affordable. Only 1 of 207 energy replies could count steps from energy and the clock period stayed at 16.67 ms, so the reported lateness does not validate the energy-limited one-tick target at this pace.
- **Newton pilot phase split (observed).** Across eight clean games in the P6 arm, focal kills/min at 0–15, 15–30 and 30–60 s were 7.00, 28.83 and 44.42. The individual NewtonBots scored 2.17–3.00, 3.00–3.17 and 4.08–5.00; Bohr scored 6.17, 14.17 and 22.17. Focal P6 versus old was −2.00, +7.66 and +16.84 across the three windows. The early convergence is with the old Einsteinbot opponent. This pool did not reproduce a NewtonBot lead.
- **Savo duels (observed protocol replay).** 56 captures in 99–170 start at a map boundary with exactly two recorded players and at least 30 s of exposure. In 0–15 s, Einstein/Savo averaged 61.9/57.1 energy spent, 6.23/10.21 deliberate shots and 0.36/0.29 inferred kills per map. In 15–30 s the corresponding figures are 62.8/51.9, 5.43/5.39 and 1.39/1.54. A first inferred kill by 30 s occurred on 35/41 maps, with median time 17.12/18.10 s among those maps. Einstein's first recorded decisions on beliefs with 1, 3 and 6 fitted planets occurred at medians 1.23, 1.95 and 4.52 s. The fits are unverified and there is no Savo map estimate in the wire stream. Only capture 99 discloses truth and it joins mid-map. Kill attribution uses the finish endpoint followed by a victim reposition. The 56 eligible maps come from four sessions. In three sessions Einstein spent more and had fewer inferred kills in 15–30 s. The largest session contributes 28 of the 56 maps.
- **P7 on fresh harness layouts (observed offline; no runtime change).** First full round from 20 independent P7-arm games of the prior sample pool A/B. Train on seeds 11000–11007 (603 decisions), hold out 11008–11019 (864 decisions), with referee-oracle copies used only for scoring. Five training seeds as above. Also tested peak residual-correction magnitude along the candidate path as a cheap local model-error proxy alongside the existing RMS. The shipped model scores 567 available hits at 8,927 energy. All refits lose 7–8 available hits at within 10 energy of shipped. With the peak feature, the same-seed change is 0 or −1 available hits. This tests that proxy on sample-pool openings, not a local predictive variance or strong-opponent games.
- **Stronger-pool runs.** Preregistered on jolly in `/tmp/einstein-harness/runs/newton-confirm-12000/prereg.md`. Three comparisons, 30 fresh pairs each, 5 kills/min target effect at the pilot SD of 9.06. The selected effect is larger than the changes seen against sample bots.
- **Calibrated rate-2 dry run, seed 48022 (observed).** Same instrumented server with 13–21 ms scheduled sleeps and the same 50 ms stalls. Allowed 23 s of quiet startup for the focal clock before joining three targeting bots. The two rounds averaged 46.40 and 45.44 steps/s. All 21 energy-limited launch diagnostics matched unique server launches within 25 ms and at the same velocity. The server measured a launch energy surplus of 0–1 regeneration increments above their threshold (15 with less than one increment, six with one). The client wall-clock diagnostic reported 8 of 21 more than a tick late, up to 5 ticks. These quantities measure different things: the server's affordability threshold and the time forecast made when sending. Focal traffic averaged 6.17 and 12.86 B/s during play, peaked at 219 bytes in a 10 s bucket and 958 in a 60 s bucket, and retained at least 381 of 512 server credits at all times. This passes the byte budget and affordability check in a calibrated run. The less favorable 40 steps/s run above leaves clock acquisition under regular play open.
- **Opponent launch trigger prototype.** Isolated commit `41ecf39` based on `da5e74c`. Deliberate opponent launches cancel the active search, expire a held shot or mark an armed shot stale, and request a replacement using existing firing control. Debris leaves this trigger alone. Formatting and all non-ignored Rust tests passed. A ten-pair stronger-pool pilot (seeds 12300–12309) was queued on jolly behind the confirmation run. Production stays on the measured build pending comparison.
- **Current P9 ledger replay (observed).** Replayed the Rust `BotState` and map detector on 172–176, comparing each own-energy report to the prediction just before applying the report. Median absolute residuals are 0.081–0.230 energy and p90 is 0.298–0.826. The controller gets frequent exact own-energy anchors in these captures, so this check does not bound errors for opponents between respawns. The original 15–93 report came from the offline replay, rather than a measurement of current P9 predictions.
- **Opponent launch wire smoke (observed).** The isolated build completed a short local game and recorded decisions triggered by `opponent_launch` and `reaim`. This checks the event path into actual targeting. The paired pilot will measure any effect on kills and the cost of discard/replan under stronger opponents.

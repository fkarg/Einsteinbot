# Using Einsteinbot

Operational reference: how to run the bot, what it records, how the estimator and targeting behave at run time, and the offline tools. For why the bot works and how well, see the [README](../README.md). The inspector has its own page, [map-inspector.md](map-inspector.md).

## Contents

- [Local NewtonWars server](#local-newtonwars-server)
- [Running the client](#running-the-client)
- [Options and configuration](#options-and-configuration)
- [Planet count](#planet-count)
- [Live view](#live-view)
- [Stopping and the stop report](#stopping-and-the-stop-report)
- [Recording](#recording)
- [How the estimator and targeting behave at run time](#how-the-estimator-and-targeting-behave-at-run-time)
- [Offline tools](#offline-tools)
- [Paired games on jolly](#paired-games-on-jolly)
- [Development builds](#development-builds)

## Local NewtonWars server

The client does not start a server. From the NewtonWars checkout, the macOS source build is:

```sh
cd ../NewtonWars
./build-mac.sh
./nw fullscreen 0 sendplanets 1 throttle 16
```

- `sendplanets 1` is required if the server should disclose planet positions.
- If a local server is already running, connect to it; do not start another copy.
- Local NewtonWars connections may run side by side. `cargo run -- --clients 3` launches three parameter variants under one manager.

## Running the client

Each bot session opens one TCP connection. It reads the server's text welcome prompt, enters bot protocol 8, prints parsed game events, and asks for its energy when the firing controller needs it (see Firing control below; passive and dummy sessions once per second).

```sh
cargo run                        # aims with the targeting policy (default, same as --target)
cargo run -- --no-target         # passive: watches and records
cargo run -- --dummy             # small random shots
cargo run -- --clients 3
```

| Mode | Flag | Behaviour |
|---|---|---|
| targeting | (default; `--target`) | aims by simulating candidate shots on the estimated map |
| passive | `--no-target` | watches and records, never shoots |
| dummy | `--dummy` | an integer velocity between 2 and `min(8, floor(energy))` and an integer angle from -180 through 180, at most one shot per energy response, once energy is at least 2; takes precedence over targeting |
| oracle | `--oracle-map` | uses the server's disclosed planets for local target simulation (explicit opt-in, for diagnosis) |

Defaults:

- The client connects to `127.0.0.1:3490`.
- It picks a random name from a curated list of well-known scientists (excluding Newton). Custom names must be printable ASCII and at most 15 bytes, matching the NewtonWars server limit.
- It records parsed events to `einsteinbot.sqlite3` (see [Recording](#recording)).

**Several clients.** By default one invocation starts one session. `--clients N` requests up to 16 sessions. Loopback sessions start concurrently. For remote hosts, the first session starts immediately and the manager waits 22 seconds after each confirmed join before trying the next. This allows for NewtonWars' 600-step connection cooldown at both 60 and roughly 30 steps per second. A server that still restricts active connections to one per IP will refuse the next bot. The manager then stops trying to add bots and keeps the sessions already admitted. The clients use the same targeting policy with 8°, 10° and 12° angle-step variants.

**macOS connection failures.** If the initial TCP connection fails, the bot prints a startup network report to stderr with the OS version, bot PID, and code-signing details. For a numeric destination, it shows the route, the IPv4 address on the route's interface when available, and two TCP probes with `/usr/bin/nc`. One uses Apple's `connectx` default and the other uses `connect` via `-O`, the same socket call as the bot. Each probe has a three-second timeout and sends no game commands. The bot still reports its original connection error.

**Rate limit and byte budget** ([`src/rate_limit.rs`](../src/rate_limit.rs)).

- **The server's limit.** NewtonWars gives every remote connection a 512-byte allowance and adds one byte every three loop steps, up to 512. Every byte it receives counts, newlines included. When a read takes the allowance below zero, the server closes the connection. `127.0.0.1` and `::1` are exempt. The upstream server separately starts a 600-step same-IP cooldown on each remote connection attempt.
- **Its real rate.** The refill is the server's step rate divided by three. Measured on jolly from a LAN address (P28): 19.9 bytes per second with `throttle 16` (59.7 steps per second), more than 187 bytes per second for an unthrottled server under Xvfb. A Mac server measured at 30.5 steps per second refills only about 10 bytes per second.
- **The client's mirror.** Each connection keeps its own copy of the allowance: it starts at 512 bytes and refills at 90% of the step rate measured on this connection divided by three (30.5 steps per second until measured), at most 16 bytes per second. It applies the same budget on loopback, where the server would not enforce it.
- **What a command costs.** A shot is the angle line, for example `-45\n` (2-5 bytes), plus `v 5\n` (4-5 bytes) only when the velocity differs from what the server holds. The server resets the velocity to 10 on join and on a new map, both of which move the player, so the client sends the velocity again after any update of its own position. An energy request `u\n` is 2 bytes. Setup is `n NAME\n` and `b 8\n`, once.
- **Spending.** Nothing waits for credit: a command the budget cannot cover is deferred (a `byte_budget_deferred` diagnostic) and the firing controller searches again a second later. Predicted hits may spend the budget down to zero. Everything else (energy requests, approach and probe shots, the dummy policy) leaves 96 bytes for hits, about ten shots. Targeting sessions poll energy every 250 ms until the energy rate is learned (about three replies), then after own kills and placements and every 5 s (15 s while fewer than 256 bytes remain); passive and dummy sessions every second, every three seconds below 256 bytes. Each `target_decision` records `byte_budget` (`level_bytes`, `refill_bytes_per_second`) before the shot is sent.
- **Shorter angles under pressure.** Below 96 bytes, ordinary targeting starts checking the neighboring tenths of a degree. Below 48 bytes, it prefers an affordable tenth and starts checking neighboring whole degrees. Below 24 bytes, it prefers an affordable whole degree. While the full command fits, a cheaper angle may add at most one unit of predicted impact offset. If the full command does not fit, the bot tries the verified tenth first and then the whole degree before deferring. Each candidate keeps the original velocity, predicts the same first victim, and arrives by the original impact tick. Successful substitutions appear as `BudgetAngle` in the client log. The paired-game runner in `scripts/harness/short-angles.sh` compares this fallback with the `devtool play-full-angles` control.
- **How much is used.** Over 59 recorded sessions (captures up to 78, local servers with `rate 5`), a bot sent 7.2 bytes per second on average and 10 at most; energy requests took 21% of the bytes, and 23% of the shots repeated the previous velocity, which the client now omits. Replayed through a 10-byte-per-second allowance, no session dropped below 460 of 512 bytes. In normal play the budget does not bind; it protects against slow servers and long bursts.
- **Closed loop with the limit enforced (P28, jolly).** Three single-connection bots, each from its own non-exempt address (LAN IPv4, LAN IPv6, Tailscale), server `throttle 16 rate 3 limit 200.01 roundtime 45`, 50 minutes, 44 full maps. No connection was closed for the rate limit and no shot was deferred. Each bot sent 4.3-4.5 bytes per second (worst 10 s: 98 bytes, worst 60 s: 351); the client's allowance never fell below 506 bytes, and the outbound log replayed through a 10-byte-per-second server allowance never below 498. The velocity line was omitted on 6% of shots in these games (23% in the older local captures). The step-rate estimate, and with it the assumed refill, dipped to 7-8 bytes per second at times on the loaded host (true refill 19.9): conservative, but it means the measured step rate can read low under load.
- **Bursts revisited.** P24 dropped spending the energy before the round end and firing before a predicted own death after replays that ignored the byte limit. Neither needs more than one shot per energy report, about 10 bytes per second, and the allowance stayed above 498 bytes at every moment of the closed loop, round ends and own deaths included. The limit therefore removes nothing these policies would fire, and P24's results (no gain, and a loss) stand. Deciding again 250 ms after a predicted hit instead of a second later, to fire several hits in a burst, was measured in the same closed loop against the default and left out: kills 296 against 326 (-0.68 ± 0.42 per map).
- **Known limit.** The mirror follows the measured step rate, which adapts over several shots. If a server slows down by more than the 10% margin and the bot then spends heavily, the mirror is optimistic; routine traffic still keeps 96 bytes in reserve, so only a sustained run of predicted hits could reach the real limit.

## Options and configuration

Options come from a TOML file, environment variables and command-line arguments. Later sources override earlier ones: config file, then environment, then command line.

```toml
# einsteinbot.toml
host = "127.0.0.1"
port = 3490
name = "Einstein"
record = true
db_path = "einsteinbot.sqlite3"
dummy = false
targeting = true
oracle_map_for_policy = false
precompute_targets = false
clients = 1
# planets = 24   # known planet count of the server's maps; omit to estimate
# learn_planets = true   # learn the count over the session (from planets when given)
# carry_planets = false  # with learn_planets: start every map afresh (servers whose count varies)
```

```sh
cargo run -- --config einsteinbot.toml
```

| Setting | Flag | Environment | Default |
|---|---|---|---|
| config file | `--config PATH` | `EINSTEINBOT_CONFIG` | none |
| host | `--host HOST` | `EINSTEINBOT_HOST` | `127.0.0.1` |
| port | `--port PORT` | `EINSTEINBOT_PORT` | `3490` |
| name | `--name` | `EINSTEINBOT_NAME` | random scientist |
| recording | `--no-record` | `EINSTEINBOT_RECORD` | on |
| database | `--db-path PATH` | `EINSTEINBOT_DB_PATH` | `einsteinbot.sqlite3` |
| dummy | `--dummy`, `--no-dummy` | `EINSTEINBOT_DUMMY` | off |
| targeting | `--target`, `--no-target` | `EINSTEINBOT_TARGETING` | on |
| oracle map | `--oracle-map`, `--no-oracle-map` | `EINSTEINBOT_ORACLE_MAP` | off |
| background target preparation | `--precompute-targets` selects legacy Newton preparation, `--no-precompute-targets` turns preparation off | `EINSTEINBOT_PRECOMPUTE_TARGETS` | progressive wave with ordinary online targeting |
| clients | `--clients N` | `EINSTEINBOT_CLIENTS` | 1 |
| planet count | `--planets N` | `EINSTEINBOT_PLANETS` | estimated |
| learn planet count | `--learn-planets` | `EINSTEINBOT_LEARN_PLANETS` | off |
| carry the learned count to the next map | `--no-carry-planets` | `EINSTEINBOT_CARRY_PLANETS` | on |
| live view | `--tui`, `--no-tui` | `EINSTEINBOT_TUI` | on when stdout is a terminal |

`cargo run -- --help` prints the same list.

For example, `record = false`, `EINSTEINBOT_RECORD=false` or `--no-record` all disable recording; `dummy = true`, `EINSTEINBOT_DUMMY=true` or `--dummy` all enable dummy shots.

During the first 12 completed paths in each map, a strong exact planet fit can skip its backup fits, and each accepted planet birth ends the current search slice for earlier publication. The estimator uses the existing evidence check and needs no model file. [M4 replay results](brainstorms/2026-12-03-performance-architecture.md#broader-m4-opening-replay)

### Flex mode

`--flex` enables every flex rule. Try individual rules with flags such as
`--flex-orbit` and `--flex-single-projectile`. Debris does not count toward
the projectile limit. A full orbit is a signed 360° turn around one planet
before the predicted player impact.

The other switches are `--flex-half-orbit`, `--flex-blocked-loop`,
`--flex-s-curve`, `--flex-fixed-speed`, `--flex-overtake`, and
`--flex-long-goodbye`. Run `einsteinbot --help` for their eligibility rules.
Individual switches combine as requirements. With Overtake enabled, a
qualifying follow-up may fly alongside the first deliberate projectile.
The cap then prevents a third shot in flight. The S-curve flag checks opposite
90° sweeps around distinct planets and at least 30° of heading change in each
direction. Long Goodbye uses predicted incoming
hits, with the expected death between launch and impact.

Shape restrictions start after 96 fitted paths on each map, or immediately
with an explicit disclosed oracle map. Single-projectile and fixed-speed
limits also apply in the opening. The client uses full targeting search when
a rule requires shot shape, timing, or fixed speed. The flags are set at
launch.

#### Estimated gameplay penalties

Each rule was screened on its own across 120 mature decisions, sampled evenly
from five maps with disclosed planets (captures 179, 183, 185, 186, and 187).
Both the ordinary search and the expanded search verified 87 hits. The replay
applies the projectile cap to ordinary choices and draws shape and fixed-speed
candidates from the expanded search. It freezes the roster and energy at each
decision, so the percentages estimate lost hit opportunities. Match kills per
minute also depend on how long the bot waits and which targets survive until
impact.

| Rule | Replay result |
| --- | --- |
| Full orbit | 8 verified hits, **91% fewer** |
| Half orbit | 82 verified hits, **6% fewer** |
| Single projectile | 54 verified hits, **38% fewer**. In the 701–307 match, dropping overlapping launches on their original schedule retained 299 of 633 deliberate kills, **53% fewer**. |
| Blocked loop | 2 verified hits, **98% fewer** |
| S-curve | 54 verified hits, **38% fewer** |
| Fixed speed | 47 verified hits, **46% fewer** |
| Overtake | Candidate pairs in 69 of 120 decisions (**58%**). The screen assumes a one-second launch gap and holds both targets fixed. It does not verify the paired hits. |
| Long Goodbye | 2 verified loop hits had a simulated impact after the shooter's recorded respawn, **98% fewer** than the unrestricted hits. This uses the recorded respawn as a proxy for the live incoming-hit forecast. |

To repeat the screen, run `cargo run --bin devtool -- flex-replay CAPTURE 24`
for each of the five captures and compare their mature results.
[Experiment details](brainstorms/2026-11-13-newtonwars-bot.md#flex-mode-replay-screen)

## Planet count

NewtonWars generates `planets` planets per map (server option, 1-64, default 24) and never sends the number.

- **If you know it**, pass `--planets N` (`planets = N`, `EINSTEINBOT_PLANETS`). The estimator then uses it as fixed: with $K$ planets found, $N - K$ are still unseen, and it never fits more than $N$.
- **To learn it over the session**, pass `--learn-planets` (see below). With `--planets N --learn-planets` the learning starts from `N` instead of 24.
- **Without either**, the unseen count is the mean excess over $K$ of a broad prior on the total: a discrete Gaussian centred on 24 with sd 4 over 1-64, conditioned on at least $K$ planets. That is about 2.9 unseen once 24 are found. The cap is `DEFAULT_MAX_PLANETS` (32, the top of the prior's plausible range). The prior is a choice, not calibrated.

Measured on replays (P18, P21, [estimator-experiments.md](estimator-experiments.md)): a wrong fixed count costs planets when it is too low (the cap) and little when it is too high. A server with more than 32 planets needs `--planets`.

**Count-limit warning (P23).** When the map holds as many planets as the cap allows and still leaves a planet-sized unexplained pull, the estimator flags the map as *count limited*: the residual correction (the smoothed unexplained pull along the observed paths) exceeds 0.03 acceleration units on 3 of the last 5 fully refit maps at the cap. The flag stays for the rest of the map. It is a warning only: the cap is never raised automatically; restart with a larger `--planets` if you see it. On replays it was raised 2 paths after reaching the cap (median) whenever 1-4 planets were left out, and never in 20 replays with the right count at the cap. It uses the correction the estimator computes anyway, so it costs nothing measurable. A map below its cap is never flagged, and no flag is not proof that the count is right (a planet no path passes near leaves no pull), and a misplaced planet at a correct cap could in principle raise it (not seen).

**Learning the count (P25, `--learn-planets`).** The estimator works with a fixed count $N$, as with `--planets`, starting at 24. When the count-limit warning comes up, $N$ goes up by one, the warning starts over and the same map continues with the larger cap. When the map looks complete below $N$, $N$ goes down by one (the *too-high signal*, below). The learned $N$ carries over to the next maps of the session, since a server's count does not change. The stop report prints it on a `count` line (`learned 25 (start 24): 24→25 map 0 path 48`), and the live view shows `N 25 learned`. `--planets N` alone keeps the count exactly `N`; `--planets N --learn-planets` starts learning from `N` (P26). The default without either flag is unchanged (the prior above).

**Count prior across maps (P26).** The learning mode also keeps a prior on the count: 24 ± 4 in the first map (or `N` ± 4 with `--planets N`). After each map it is re-centred on the count in use and, if the map had at least 32 paths, made one narrower (4, 3, 2, 1, then 0.5 and no narrower, so the evidence of a map can still move it). Within a map the *count posterior* is this prior times the likelihood of the $K$ planets found, $\binom{N}{K} f^{N-K}$ with $f$ the average chance that a planet would still be missing (below) raised to the power 1.5 (paths bend toward planets and end on them, so space no path has visited holds fewer planets than its share; 1.5 calibrated best, see [estimator-experiments.md](estimator-experiments.md#p26-results)), restricted to counts the signals allow (at least the highest count a raise reached; at most the count a too-high signal lowered to in this map). The posterior drives the fog of war and is shown in the inspector; the count the estimator fits with still moves only by the two signals above, because the posterior alone cannot tell planets no path has reached from planets the search has not found yet. `--no-carry-planets` (`carry_planets = false`, `EINSTEINBOT_CARRY_PLANETS=false`) starts every map from the starting count and prior, for servers whose count changes between maps. Without `--learn-planets` the fog uses the 24 ± 4 prior (or the known count) in every map.

**Fog of war (P26).** Every published belief carries a fog: for each place, the chance that a planet the map does not hold yet has its centre within 100 units (`MapBelief::unseen_risk_at`), and the root mean square pull such planets could add there (`unseen_pull_at`). The unseen planets are the count posterior's $N - K$, each placed where the paths so far would still have missed it: a possible centre $d$ units from the nearest observed tick would be missed with probability $P_{\text{miss}}(d - 30)$, a logistic (centre 38, scale 8) fitted to how often true planets were still missing from recorded maps at that gap. Where every planet is accounted for (a known count, all found) the fog is zero everywhere, flown over or not. The belief records `fog_model` (prior and bounds) and `paths_fitted`, so a recorded decision rebuilds the same fog; the cost is one distance transform when a path was added and one pass over about 18,000 possible centres per publication (1.5-1.8 ms measured on jolly, counted in the `diagnostics` part of the update report). Targeting does not use the fog yet.

The too-high signal fires on a fully refit map with $K < N$ planets when all of these hold:

- the residual correction stayed below 0.01 on the last 8 refit maps, so no planet-sized pull is left;
- $K$ has not changed for 8 refit maps;
- $N - 1$ planets explain the map better than $N$: with $f$ the fraction of possible planet centres farther than 200 units from every observed path tick (and not overlapping a found planet), the $N - K$ missing planets would all have to hide there, and $N f / (N - K) < 1$.

The last condition is a likelihood ratio: for $N$ planets placed uniformly, the chance that exactly $K$ are within reach and the rest hidden is $\binom{N}{K}(1-f)^K f^{N-K}$. After a raise to $v$ the count never drops below $v$, so it cannot oscillate. Measured on replays (P25, [estimator-experiments.md](estimator-experiments.md)), one run each:

- With the count too high by 1-4, the signal fired in 30 of 33 runs, 32-75 paths into a synthetic map and 43-123 into a real game. The 3 misses were maps the estimator itself never completed.
- Started at 26 on 15 held-out 24-planet maps (12 real games), the count reached 24 in 14 and 25 in one within 160 paths.
- With the right count it never fired in 16 design runs. In 15 held-out runs it fired once, on a real game, and the count-limit warning raised the count back 9 paths later. The final rule (a window of 8 instead of 5) would not have fired there.
- Started at 24, 22-planet worlds went to 22 (4 of 4). 26-planet worlds went to 26 and stayed there in 6 of 7. In the seventh the count-limit warning fired at the right count, just after the 26th planet was found, and the count stopped at 27. The floor keeps it there; a count one too high costs little (P18).
- No run changed direction more than once.

Not tested: real servers with other counts than 24, and more than one map per session (unit-tested only).

## Live view

When stdout is a terminal, the client shows a live terminal view instead of the scrolling log:

- **Per bot:** last reported energy, activity, deliberate launches and their energy cost, and inferred hits among deliberate shots that finished in the current map. The hit percentage uses those finished shots. The stop report uses the same counts.
- **Current map:** map age, capture ID and belief revision, estimated and disclosed planet counts, estimated unseen planets, paths seen and searched, queue and publication lag. The last published update shows its evaluation count, local refit and polish times when available, and any timing overruns. The count-limit warning and learned count appear when applicable.
- **Recent events:** up to five map, end-card, or connection messages. The complete log goes to disk.

It redraws four times a second on its own thread from fixed-size snapshots of counters already maintained by the bot. If a counter lock is busy, the display keeps its last reading and shows `cached readings`. The client reports the display thread's CPU use when the view closes. While it is up, stdout and stderr go to a run log next to the SQLite file (`einsteinbot.log` by default, appended). The log rotates at 32 MiB, checked at start and on every redraw. The previous log becomes `einsteinbot.log.1`. Ctrl+C restores the terminal before printing the stop report. Errors and panics also restore the terminal. `--no-tui` (`tui = false`, `EINSTEINBOT_TUI=false`) keeps plain logging, which is also used when stdout is not a terminal.

## Stopping and the stop report

```mermaid
flowchart LR
    A[First Ctrl+C<br/>or lost connection] --> B[No new shots;<br/>connections close]
    B --> C[Print in-memory state<br/>for the last 3 maps]
    C --> D[Each map's estimator gets<br/>up to 1 s to settle]
    D --> E[Print settled state,<br/>newest map first]
    E --> F[Exit]
    A2[Second Ctrl+C] -.-> F
```

The first Ctrl+C stops every session and prints a report for each recent map (the last three map boundaries detected in this run, each with its capture id when recording). Statistics go to stderr.

**At once, from memory:**

- the estimator state: planets $K$, paths, search state, the model-error scalars, the unseen count and $\rho_0$, the expected total;
- the covariance, or why it is unavailable, with each planet's centre sd;
- the residual correction state;
- at the cap: the count-limit warning (with the path it was raised at), or that there is no sign of more planets;
- the map lag: queued paths and publish lag;
- the last update's work;
- each bot's shots, hits (an own shot ending within 4.1 units of another player) and energy spent (the sum of the shots' velocities).

**After settling** (each recent map's estimator gets up to 1 s to finish pending work; printed as soon as ready, newest map first):

- the post-match planet count: found and expected total;
- when the server disclosed the planets: recall within 2 and 15 units, mean centre and radius error, spurious planets, and the gravity-field RMSE in explored and unexplored cells.

Then the client exits.

- A second Ctrl+C exits at once, printing the in-memory part first if it is not out yet. The SQLite capture is then left without its end time.
- An established connection that goes away (for example `Broken pipe`) counts as the first Ctrl+C. The run stops with the same report and exits normally. A refused remote extra stops further joins while the admitted clients keep playing.

## Recording

Recording is on by default. `--no-record` disables it; `--db-path PATH` picks another database file. Raw TCP bytes are not stored.

The live recorder uses SQLite write-ahead logging (WAL) so read-only map viewers on the same host can stay open while it commits. The first recording against an older database switches it to WAL. If startup reports a lock during that switch, let active queries finish and retry. The journal mode persists across runs.

Keep the database and its SQLite sidecar files in a writable local directory. Long viewer requests can delay checkpointing and temporarily grow the WAL file. Use SQLite's backup command to copy a capture database. The WAL file can still contain committed records after the recorder exits.

### One capture per map

The database stores one capture per map. Each event gets a sequence number (per capture) and a timestamp.

- Sessions enqueue records in sequence order. A dedicated thread gathers up to 64 records per SQLite transaction, waiting up to 50 ms for arrivals. Map changes and normal shutdown flush pending records before continuing. An immediate exit, including a second Ctrl+C, can lose uncommitted records. A writer that fails or cannot keep up stops the run and reports the error.
- Detailed console output runs separately and may skip lines if its own queue backs up. SQLite captures still contain the events the recorder accepted.
- Each parsed shared world event is recorded once. Each bot's own events (identity, energy) and semantic outbound commands are tagged by bot name.
- With several clients, the first connection writes shared world events and rolls the capture over at each map boundary it detects. Every connection writes its own tagged events into the current capture. Events another connection sends around a boundary can land on either side of it.
- Older databases are upgraded by adding a nullable `bot_name` column; single-client events remain untagged.
- Captures recorded before 2026-11-27 hold a whole connection, possibly several maps; tools still split those at each `Planets` message.

**Capture metadata.**

| Key | Meaning |
|---|---|
| `session.id` | shared by all captures of one invocation |
| `session.map_index` | map number in the run; 0 is the map in progress when the bot connected |
| `initial_state.events` | count of known-state events a capture starts with at a map change (game mode, each bot's `own_id`, the new map's player positions received up to the boundary); the new map's `Planets`, when disclosed, follows |
| `initial_state.energies` | the bots' latest energies at the boundary |
| `map.started_by` | `connect` or `boundary`, with `boundary_source` |
| `map.ended_by` | `boundary` or `disconnect` |
| `map.duration_ms` | set only for a map observed from one boundary to the next; otherwise null, and `duration_unavailable_reason` says why (`joined_mid_map`, `disconnected_before_map_end`) |
| build revision, `source_changes` | the Git revision embedded at build time, and whether `src`, `Cargo.toml`, `Cargo.lock` or `build.rs` had tracked or untracked changes then. Unrelated files are excluded; either value can be null when Git was unavailable. This identifies the build, not the checkout at run time. |

The `map` object also records the map's start and end times and its completed paths. A capture that starts at a map change replays on its own.

A capture with fewer than 3 completed paths (`MIN_COMPLETED_PATHS`, any player, debris included) is deleted when it closes; this happens, for example, after joining on the end card, where the server simulates nothing.

### Map boundaries and the end card

Map changes are detected from the event stream ([`src/map_change.rs`](../src/map_change.rs)), also without `Planets` (servers without `sendplanets 1`). NewtonWars moves every player in one server step at a new map, so these count as a boundary:

- an uninterrupted run of position events that moves every known player (at least two);
- a lone player's move, unless a shot just ended at its old position (a self-kill);
- a `Planets` message after the connection's first one.

On the 57 recorded captures this found all 294 later `Planets` boundaries without reading `Planets`, with no false detection. Each boundary resets the bots' targeting state and, on the first connection, the live map fit and the capture.

**End card (board mode).** The server stops simulating, so no trajectory finishes, while shots still launch and energy still grows. A bot assumes board mode once at least 3 shots began (kill debris excluded) and no shot of any player finished for 1.5 s since the oldest of them. It then sends no commands except energy requests, until a shot finishes or the next map starts.

- On the recorded captures it caught all 11 round ends with a board phase, at most 4.7 s after the last finished shot (median 2.4 s).
- During play it paused falsely 13 times in captures 36-57 (6.7 s in total), and much more in the slow early games of captures 2-21 (71 times, 331 s).
- Each bot records its board-mode changes as `board_mode` rows in the `diagnostics` table (`active`, `reason`).

### Decision diagnostics

New live captures store each bot's newly covered cells once per map. A decision references the coverage it saw at aim dispatch. The inspector and offline tools restore the sorted cell list, including for older captures that stored it inline.

The `diagnostics` table records each targeting decision with the same per-capture sequence counter as protocol events. Its JSON holds:

- energy, the bot's player and shot history, spatial coverage;
- the complete map belief and covariance used, whether a fit was pending, search duration;
- `map_belief_version`, which numbers online publications within each `map_epoch` (captures before D11 also hold `map_wait_policy`, `map_wait_tier`, `map_wait_ms` and `map_wait_fallback`);
- the selected choice (with its `flight_ticks`, `wait_ticks`, `victim_doom` and the victim's inferred `victim_energy`), or null when the policy waits;
- `firing` for a sent shot: the trigger of its search, the searched energy, the energy outlook, how long the result was held, and the plan it was sent with (first affordable step, send step, lead);
- `decision`: why it waits when the choice is null (`wait_reason`: `low_energy`, `all_hits_doomed`, `no_target`, `no_candidate`, `cancelled`), the candidate and predicted-hit counts, the five best predicted hits before doomed ones are skipped (`top_hits`: shot, victim, flight ticks, miss distance, ranking score, doom chance, victim energy, and the in-flight shots predicted to kill that victim first with their predicted impact time and chance), the chance that an in-flight shot kills us within 1.5 s (`own_doom`), and the estimated playing time left in the round (`round_time_left_ms`, null until a full map was observed).

To reconstruct ordering, join or union `diagnostics` and `events` by capture ID and sequence. Older captures have no such rows. The viewer-facing fields are listed in [coordination/viewer-estimator-contract.md](coordination/viewer-estimator-contract.md).

## How the estimator and targeting behave at run time

The [README](../README.md#how-it-works) explains the method. This section lists the run-time rules and settings.

### Estimator

The canonical connection feeds player positions and completed trajectories to a background planet estimator ([`src/estimator/`](../src/estimator/)).

```mermaid
sequenceDiagram
    participant G as Game
    participant E as Estimator thread
    participant T as Targeting
    G->>E: completed path
    E->>E: local refit (planets within 100 units)
    E->>T: publish map (covariance not_computed)
    loop up to 6 slices, while no event waits
        E->>E: 300 evaluations, 250 ms ceiling: births, deaths
    end
    E->>E: guarded full-row refit
    E->>T: publish map with covariance
```

**What is fitted.**

- The default belief is a flat world with no planets.
- $K$ planets (x, y, radius; mass tied to radius cubed) are fitted jointly by Levenberg-Marquardt with analytic Jacobians. The QR of the tall Jacobian is reduced per group of paths in parallel ([`src/estimator/lm.rs`](../src/estimator/lm.rs)).
- The fit compares the model's field with the field implied by the observed paths. No dynamics are simulated in the fit.
- Rows are whitened by the exact rounding covariance, an interpolation-error variance estimated from the observed ticks, and the model-error process for planets not found yet. The process's two scalars are estimated from the residuals of the previous 8 paths, each against the maintained map just before that path's refit. The white excess-noise term (near zero for exact f32 captures) also uses the current path. All are frozen within each fit comparison.
- $K$ grows on an approximate evidence: Laplace/Occam plus 20:1 prior odds against each planet, so a flat world is favoured.
- It uses no disclosed planet values as fit input.

**How the search is scheduled.**

- Each new path first gets a local refit of the planets within 100 units of it, and that map is published at once.
- Search slices then continue the planet search on a thinned row set: at most 1000 rows, 2 per 14-unit cell, strongest observed acceleration first.
- A slice has 300 evaluations and a 250 ms wall ceiling; up to 6 run per path, on the estimator thread, whenever no event waits. A slice seeds candidates where the unexplained acceleration is most significant, fits them alone against the current map, refits the best joint partials and adopts the best if the evidence rises. A death trial follows each birth. Pending work survives new paths and later slices.
- The published map then gets a refit on all rows under the same likelihood, which also yields the covariance. It is the Laplace posterior under the same Gaussian prior the evidence uses, `(H / c + S^-2)^-1` (`c` inflates the likelihood when chi-square per row exceeds 1), so it exists for every planet: a planet the data barely see keeps sds near the prior's instead of removing the covariance of the whole map. `planet_identifiability` says per planet whether the data determine it (`identified`: every sd at most half the prior's), the prior still carries much of it (`prior_dominated`) or it sits at a bound of the radius range or the battlefield (`at_bound`, where the Gaussian approximation does not hold). Without planets, or before the first full-row refit, the covariance stays unavailable (`no_planets`, `not_computed`), never zero.
- Candidate refits within a slice run in parallel; observations and fits stay ordered.
- **Audit** (`Settings::audit_enabled`, off by default and in the live map since P13). When enabled, at 8 paths and then every 16, a background audit rebuilds the map from scratch (births on thinned rows, then births and deaths on all rows). It replaces the maintained map only if the rebuild has higher evidence on all rows. It runs on its own thread with half of the threads and never delays publication.

**Limits and what the belief reports.**

- The belief holds one map and no alternatives.
- $K$ is capped: `--planets N` when given, else `DEFAULT_MAX_PLANETS` (32).
- Maps obey the generator's geometry: centres lie at least their radius inside the battlefield, and no two planets overlap by 5 units or more (the generator allows no overlap at all; the 5 units allow for estimation error). Fits never step into such an overlap, and seeds, candidates and adopted maps that overlap are rejected.
- `MapBelief::search_limit` reports the cap (`planet_cap`), an unfinished search (`work_budget`) or a slice cut by its wall ceiling (`time_budget`).
- Surface contacts are terminal points not explained by a known player, the margin or the trail limit. They enter the joint fit as a likelihood: a contact lies on the surface of the planet it hit, inside by at most its penetration allowance (one substep of travel), with a small slack; or it comes from a planet the map does not hold yet. The cost grows with the distance from that allowance and stops growing about a unit beyond it, so a contact the map does not explain costs the same fixed amount for every map and never drags or repels a planet (the earlier gated term pushed planets away from contacts 15-40 units off their surface). A contact never creates a planet; one farther than 15 units from every planet surface is counted in `unmatched_contacts`.
- Covariance is a local approximation for the published map. It is unavailable, with a recorded reason, for a flat map (`no_planets`), before the full-row refit (`not_computed`; a map published right after a path reports this), or when the refit ran but its evidence or posterior could not be factored (`factorization_failed`, not seen so far). Otherwise every planet has one, marked by `planet_identifiability`; captures before 2026-11-28 also carry `under_identified`, when one planet left the whole map without covariance. It does not describe missing planets.
- Every detected map boundary clears prior evidence. Replays of captures from before 2026-11-27 still use `Planets` messages as epoch boundaries.

**Assumptions.** Contact classification and planet fitting assume NewtonWars source defaults, including player radius 4, the 2,000-sample trail limit and generated planet radii 20-40. The interpolation-error scale, the model-error hyperprior, the contact background density and slack, the prior and the 8-path refit guard are heuristics (the background density 1e-5 is an order-of-magnitude estimate, not fitted), listed in [`src/estimator/`](../src/estimator/). The server does not disclose all of these settings.

**Throughput.** At about 9 paths per second (capture 55 replayed in real time, P18), the serial work per path (model-error estimate, local refit, publication with the residual correction) stays below the 110 ms arrival period, so paths no longer queue up. A path that arrives while a search slice or the full-row refit runs pre-empts it: the slice stops at its next solver evaluation and keeps its pending work for the next slice, and the full-row refit keeps its solver state and continues at the next refit (neither publishes; the path's own update does; P29, below). Measured on jolly (10 cores, same replay, two runs each): worst publish lag 278-293 ms -> 148-164 ms, p90 175-176 -> 81-93 ms, median 61-70 -> 30-31 ms; recall at 16, 64, 128 and all 545 paths unchanged (at 32 paths 10 found and none spurious, against 11-12 with 2 spurious). What is left of the worst lag is serial: the model-error estimate of a path (up to about 100 ms late in the map) and the covariance computation of a full-row refit, which is not pre-empted once it has started (up to about 140 ms with the dense single-threaded Jacobian; its information matrix is now folded in parallel from the same row-block triangles the solver uses, which took the evidence step of slow refits from a median of 69-111 ms to 27-58 ms on the contended jolly, with identical deterministic replays). Only the live map's worker sets the pre-emption flag, so deterministic replays are unchanged. Pre-emption alone starved the full-row refit at this rate (up to 272-300 paths between two completed refits, so no covariance and no count-limit check for half a minute), so once 8 paths have arrived since the last completed refit, the next one goes before the search slices and is not pre-empted by paths (8 is a heuristic, chosen as about one second at 9 paths/s, not tuned). Every refit keeps the 250 ms wall ceiling on its solver: a refit cut by it publishes nothing and continues at the next refit; once the solver has finished, the evidence step runs and publishes even past the ceiling or with a path waiting. That bounds the gap at the cost of delaying one path in about eight by one refit. Final branch against main on the busy jolly (load 29-36, three alternating runs each): median 30-49 against 98-118 ms, p90 97-122 against 236-266 ms, worst 278-296 against 386-476 ms, 10-15 paths between completed refits, recall unchanged.

**Resumable full-row refit (P29).** A cut refit (pre-empted by a path, or cut by its ceiling) is no longer dropped: its Levenberg-Marquardt state (point, scaling, trust region, damping, pending trial step and evaluation count) is kept, and on unchanged rows the next refit continues exactly where it stopped, ending at the point and evaluation count of an uncut run (tested). When paths arrived in between, it continues on the new rows from its point: each maintained planet that matches a planet of the kept refit takes the refined value, moved as the local refit moved it, and the solver keeps its scaling and evaluation count but sets its trust region anew (keeping the shrunk radius made the continuation slower in a test, 17 evaluations against 11). The 600 evaluations bound a refit across all its cuts, and every refit makes at least one evaluation, so the refit always completes. If the warm point fits all rows worse than the maintained map, the refit starts from the map and its work counts as wasted. A completed refit warm-starts the next one, and a finished evidence step is published even when a path waits. On capture 55 at 110 ms per path (jolly, 10 threads, three alternating runs each while a tournament kept the load average at 57-70): refit evaluations thrown away 14-60% before, 0-1.2% after; estimator CPU per path 216-247 ms before, 180-220 ms after; completed refits 52-96 before, 71-96 after, with 23-34 against 16-30 paths at most between two completed refits; lag unchanged within the noise at this load (median 61-76 against 66-91 ms, worst 402-862 against 359-712 ms). Earlier runs with load 4-11 (an intermediate build) measured 29-35% wasted before and 0.04-0.1% after, with CPU per path 353-365 against 301-312 ms. Recall and spurious planets on the dev set (synthetic 7001-7003 and captures 33, 36, 40 to 60 paths; deterministic, so without pre-emption) are identical at every checkpoint.

### Targeting

Targeting is on by default; `--no-target` (`targeting = false`) makes the bot passive.

**Candidate search.**

- It scans legal integer velocities up to the available energy and the server speed limit, using 8°, 10° or 12° angle steps and refining promising angles to 1°.
- The simulator checks planet and player collisions at physics substeps, using the latest known player positions.
- It simulates against the physical planet map plus the residual correction (below).

**Ranking.**

- Predicted hits rank by flight time to impact, shorter first, with the predicted impact offset as a small penalty (5 ticks per unit) and lower velocity as the tie-breaker. Map error grows along the path, so short flights hit far more often than central long ones.
- Replaying the decisions of captures 53-55 against the true maps (truth used for scoring only), this ranking raised true hits per shot from 0.10-0.21 to 0.15-0.28.
- Player positions are snapshots and can move before impact. A nominal hit is not a calibrated hit probability.
- A kill on the round leader scores two points (the server's default extra-points mode `best`: a bounty of one on the player with the most kills, then fewest deaths). The bot infers the round score from the kills it sees (below) and ranks such a hit as worth two kills: `HIT_TICKS_PER_EFOLD` (55 flight ticks) times ln 2, about 38 ticks of bonus (`bounty_value` 1). In the replays (P24) this scored 2% more points on captures 53 and 55-68 (1,140 → 1,165, true hits 995 → 985) and 5% more on held-out 69-71 (250 → 262, hits 205 → 208).
- The same ranking can value the energy a kill transfers (`energy_value`, off): it changed nothing measurable (true hits 995 → 994, energy gained +3%).

**Without a predicted hit.**

- If no information shot applies, the bot waits for energy: it fires its best approach shot only once it has at least 15 energy (`APPROACH_MIN_ENERGY`), and otherwise skips that energy report. Cheap approach shots almost never hit (capture 55: 5 of 58 on the true map), and by about 15 energy the policy nearly always finds a predicted hit.
- If it sees no opponent, it does not fire.
- Information probes are off (`information_threshold` infinite). With a threshold, a bot without a predicted hit fires the shot whose predicted path crosses the most coverage cells no observed path has crossed yet, per unit of energy, if it crosses at least that many (`ShotReason::Information`). This replaced the covariance-based score (P24), which needed a parameter covariance that is usually not computed at decision time and fired 58 times in captures 53-71 (44 of them at velocity 2). In a closed-loop game on a local server (P24: three managers of two bots each in the same games, 61 full maps; kills counted from the recorded events), probing at 10 new cells cost kills: 416 kills against 460 for the same build without probes over 61 maps (-0.72 per map, standard error 0.51), with 3,086 shots against 2,138 and fewer deaths (695 against 790). Approach shots at 15 energy still prefer unexplored space (coverage, below).

**Coverage.** Completed trajectories from all players populate a 20-unit spatial coverage grid, reset at each map boundary. The policy discounts probes by their fraction of new cells, and adds up to 40 world units of miss-distance penalty to covered non-hit approaches. Predicted hits still take priority. This is a diversity heuristic, not evidence of higher hit probability.

**Contacts.** The settled policy rule is that possible contacts do not veto shots, since impacts can provide useful observations. The current ranking still deprioritizes paths passing near a recorded contact point, so the implementation does not yet fully match that rule.

**Residual correction** ([`src/estimator/residual.rs`](../src/estimator/residual.rs)). Along every observed path, the unexplained field (what the published planets do not account for) is estimated as the posterior mean of the estimator's model-error process. The simulation adds it near those paths: strongest on them, fading with distance at the process's correlation length, never inside a planet. This lets aiming learn from observed paths where the map is still wrong or incomplete. When the model error is negligible (for example on a complete map) the correction is neither built nor applied. The belief records why (`residual_correction_unavailable_reason`) and the model scalars needed to rebuild it from a capture (`residual_model`).

**Doomed targets** ([`src/in_flight.rs`](../src/in_flight.rs)). Every bot tracks every player's shots in flight, its own included (shooter, angle and velocity from `ShotBegin`, launch point from the shooter's tracked position). From 2026-12-02 to 2026-12-04 ordinary targeting forecast only its own shots; since P9 it forecasts everyone's. Each decision with a predicted hit simulates them on the current map (with the residual correction) to predict who dies and when, at the server step rate measured from this connection (about 30.5 steps per second locally).
- A prediction counts with a heuristic chance by flight time: 0.72 under 40 ticks, 0.57 up to 59, 0.37 up to 79, 0.25 up to 99, 0.10 up to 119, else 0.05 (P24: recalibrated on 1,265 predictions of captures 53 and 55-68; held-out captures 69-71 gave 0.78, 0.65, 0.50, 0.35, 0.21, 0.05).
- A predicted hit is skipped when its victim is predicted to die before our shot lands with at least `doom_threshold` (0.04 since P24, just below the lowest chance, so any predicted kill dooms its victim; this is the P20 behaviour, whose 0.15 sat below every old chance). Kills predicted after our impact do not count: we win the race. All players stay targetable. Letting kills predicted more than 100 ticks away through (the new chances at the old 0.15) cost 16 true hits in the replays of captures 53 and 55-68 and 5 on held-out 69-71: the doom rule works as a decision threshold, not as a calibrated probability.
- If every predicted hit is doomed, the bot waits for the next energy report (`wait_reason` `all_hits_doomed`). The decision records the victim's doom chance, how many doomed hits were skipped, and for the best hits which in-flight shots doom their victims and when (`top_hits[].doomed_by`).
- Shots the server drops silently (a 17th shot reusing a player's slot) are dropped from the list too.
- A higher energy bar early in a map was measured and left out.

**Round time, energies and scores (P24)** ([`src/round_clock.rs`](../src/round_clock.rs), [`src/players.rs`](../src/players.rs)). The server sends none of these to bots, so each bot infers them from the broadcast events:

- Round time: the playing phase of the latest map observed from its boundary to its last finished shot (at least 10 s) estimates the current one; before a full map it is unknown, never guessed. Recorded as `round_time_left_ms`; rounds measured on one server varied by a few seconds with its step pace.
- Energies: 20 at every spawn (new map, respawn, join), minus each shot's velocity (a shot proves its shooter had at least that much), plus half the victim's energy for a kill, plus the regeneration rate measured from the bot's own energy reports, capped at 200. Players already present when the bot joined stay unknown until they respawn. Checked against the energies the manager's other bots recorded at the same moments (captures 55-71): median absolute error 1.7-2.5 energy (5.1 on capture 71), 90th percentile 10-17, on average about 2 too high. Debris of a kill is free and not charged.
- Scores: kills (1 plus the victim's bounty) and deaths per player since the observed boundary, a death only when a shot ended at the victim. Other extra-points modes (`random`, `oldest`, `off`) are not detected; on such servers the bounty is a guess.

Measured and left out (P24 replays; game state held still while the bot waits):

- Spending the remaining energy in the last 3 or 6 s of the estimated round (any energy, no wait for doomed targets, only hits landing before the end): true hits 1,001 → 1,001 and 999 on captures 53 and 55-68. Weak shots near the end do not hit.
- Firing whatever it has when an in-flight shot is predicted to kill the bot within 1.5 s (chance at least 0.3; weak approach shots allowed, the best doomed hit if all were doomed): true hits 1,001 → 982, fewer on 11 of 15 captures and more on none. In three captures examined, the doomed hits it fired were all wasted (17 of 17) and its weak approach shots all missed (49 of 49). A respawn refills the energy to 20 anyway, and the bot's newest shot survives its first death (debris takes the victim's ten oldest shot slots; a second death before impact destroys it). Ranking hits by flight time more steeply while threatened changed true hits by 2 of 979. The decision records the threat (`own_doom`).
- Aiming at likely respawn points: the server respawns players uniformly at random over the battlefield (`initPlayer`: within the spawn potential range, more than 208 units from every other player, outside planets), so there is no predictable point.

**Timing.**

- Each targeting connection has a socket thread and a targeting worker. The worker searches a snapshot while the socket thread processes new events. The socket thread checks the result against live state and owns all command writes. A map reset, board transition, or own respawn invalidates outstanding work. An own debris launch starts the respawn wait even if the new position is in a later read. Firing resumes after that position arrives; energy is counted from the spawn energy until the next reply confirms it.
- Targeting workers share a bounded CPU pool. The opening split reserves one logical CPU by count for I/O, gives about a third of the compute budget to targeting and caps targeting at one more worker than the client count. With ten logical CPUs, that is 7 estimator and 2 targeting workers for one client, or 6 estimator and 3 targeting workers for four or eight.
- The estimator can lend one worker after 15 seconds and 48 fitted paths, if the oldest queued path is younger than 250 ms, at most four are pending, and at least two aims waited 10 ms for a pool slot in the last three seconds. It reclaims the worker if more than eight paths wait, the oldest wait reaches 500 ms, aim activity stops, or the map resets. A handoff briefly pauses new aim admission while existing searches finish. After reclaiming a worker, it waits at least three seconds before lending again. The estimator changes the split between work calls. Small allocations and oracle mode use fixed splits.
- The estimator can process up to eight already queued events in arrival order and publish once for that batch. Each path still gets its own noise update and local refit. Recorded decisions include `aim_queue_delay_ms` and the capture records rejected results as `target_discarded`.
- There is no map wait (D11, 2026-12-04, replacing P15 and the opt-in staged wait of P31): a search starts at once on the latest published belief; in live play the map rarely settles, and where it does it settles in the background while energy accumulates. The fire-time check against the roster and our own state stays exact (D5).
- The default background wave starts at placement and gradually supplies candidates to ordinary online targeting. It uses a shallow quadtree to propose angles and ordinary simulation to check them. A refit keeps the controls as proposals for fresh simulation. A new placement starts a fresh batch. Use `--no-precompute-targets` for ordinary search alone.
- The legacy `--precompute-targets` option prepares Newton trajectories once the online fit has seen 96 paths. A shared worker keeps the short routes that trade off energy, flight time and impact offset. A separate lower-duty worker integrates active deliberate shots after `ShotBegin` and periodically refreshes paths. The session applies the current roster to matching cached physics and integrates missing paths and debris afresh for collision forecasts. Debris contributes to gravity fitting and spatial coverage. Firing control uses the actual energy and race clock. When an in-flight shot threatens the chosen target, a near-equal verified route can save energy if it preserves a one-tick estimated lead. Routes belong to the current life: a respawn or new map drops them and the worker prepares fresh ones for the new placement. A stale or unavailable route goes through ordinary search. Verification ranks the eligible routes first and checks them in that order until the first race-safe hit. A route prepared on the current map version only re-tests its stored path against the current players; a newer map version or a fractional angle is simulated again. The socket thread discards a prepared shot when our position or projectiles change, any player moves, joins or leaves, the round changes, or it is older than 200 ms; other players' shots no longer discard it. The `route_search` diagnostic reports readiness, refresh, exact verification (with per-stage timing in `verification_stages`) and final selection. `devtool prepared-verify` replays recorded decisions through preparation and verification. Prepared shots still pass the normal byte budget and socket checks.
- Centring (P8) centres a chosen predicted hit on its victim before firing, with the approach refinement's limits, and keeps the centred angle only if it still hits the same victim with the current players. Decisions record `centring` (angle change, kept, time).
- When ordinary targeting would send an approach, it first tries to refine that angle. If that fails, it can try one recent observed near miss from up to four completed own paths. The path must have finished within five seconds at the same player placements and its original speed must still be affordable. The worker adjusts the heading using the measured miss, then checks the exact trajectory, encounter tick and race. Prepared targeting also tries precise Newton headings after exhausting safe whole-degree routes. Speed stays integral, and the captured angle matches the checked command to .001°.
- Prepared verification can check up to three close race-safe candidates against a residual field that decays over at most 150 world units. It can prefer an agreeing shot at the same victim within four nominal ranking ticks. The normal field still confirms every hit, and an inconclusive check or a single available hit keeps its normal priority. The socket thread only consumes the verified results.
- The bot keeps firing with the latest published belief while fitting proceeds, using a flat field before the first fit. A map reset clears the old belief.

**Firing control (P6).**

- The bot counts its own energy per server step instead of deciding on each energy reply. One reply pins the server's step: energy grows by exactly `rate / 60` per step, and the client repeats the server's double arithmetic. The rate is learned from the first three replies. The step clock uses exactly 1000/60 ms when the server is pinned to 60 steps per second (detected) and re-anchors on every reply and every own shot that waited for energy otherwise (an irregular server, D8).
- Searches start on events rather than replies: an own shot, a respawn of anyone, a death, a kill, a new map, an own projectile finishing, and while no shot is found whenever the energy 60 steps ahead rose by 2 or after a second. A search covers the energy available 60 steps ahead and ranks hits by the steps until affordable plus flight ticks.
- The chosen shot is held and sent so it arrives 2 ticks before the first step with enough energy; the server keeps it pending and fires it exactly then. An affordable shot goes out at once. A respawn of any player while a shot is held makes the bot search again at once; a held ordinary result older than 1 s at its send time (prepared: 150 ms) is searched again just before.
- Opponent forecasts (P9): other players' in-flight shots count in ordinary targeting's doomed-target check and victim energy ([runtime contract](runtime-contracts.md)). For offline comparison, `devtool eval --world capture:ID --mode targeting --paths 100000 --compare-opponent-forecast` also replays the decisions with `opponent_forecast` off and reports the changed decisions and the forecast's cost under `targeting.opponent_forecast`.
- Hit ranking (P7): the best 8 predicted hits are reranked with the frozen path-feature hit model (see the runtime contracts). Decisions record `rerank` and per-hit `model_probability`.
- `devtool aim-pool-data CAPTURE[:MAP] [--rate R] [--ranker heuristic|model] [--db PATH]` re-runs the current search on each recorded online decision and exports every predicted hit with path features, oracle label and whether the recorded game repositioned the victim before impact; `python scripts/neural/aim_ranker.py screen TRAIN TEST` compares models and shortlists and `freeze` writes the weights.
- Captures record `shot_fired` per own launch (`record.lateness_ticks`: fire step minus planned first affordable step, from the `ShotBegin` arrival; `record.plan`), `energy_reply` per reply (ledger prediction and residual) and a `firing` object in each sent decision (trigger, search energy, held time, plan).
- `devtool firing-replay [--anchor-every N] CAPTURE...` replays the step clock and ledger on recorded replies and estimates how often a lead of 0, 1 or 2 ticks would arrive late.
- `map_updating=true` in `TargetChoice` means the shot used a belief that may lag behind the most recent observations.
- `TargetChoice` logs also include covariance availability, covered fraction, and whether a known contact is near the predicted route.

### GPU experiments

The live bot uses CPU workers. Shadow tests on eight recorded tournament decisions measured coarse physical trajectory simulation through GPU readback. On Apple M4, three CPU workers took 2.5–3.8 ms median for opening batches of 92–138 candidates, versus 9.4–24.7 ms for Metal. Mature batches of 736–1,518 candidates sometimes improved median time, but Metal plus CPU hit confirmation improved p90 on only one of four snapshots. Shortening the horizon to 48 samples still lost to CPU at p90. The full-horizon Metal pass recovered 32 of 33 Rust-predicted hits. CPU confirmation can reject an inaccurate GPU prediction, but it cannot recover a candidate the GPU omitted.

The native Vulkan probe on jolly’s RTX 3070 took 7.1–14.4 ms median and matched all 33 hits against its scalar C reference. The two prototypes used separate native shaders. Neither measured full targeting, near-miss retention for refinement, or contention with the live estimator. A portable backend needs measurements on both M4 and x86 NVIDIA. A useful follow-up would test whether extra CPU-confirmed candidates improve mature-round shots within the existing decision deadline.

The early estimator replay found that three CPU workers could improve map quality on the same evidence under timed arrivals. Doubling the allowed slices made no difference when each path could settle. The sampled fit reports spent more time jointly fitting candidate planets than generating or screening them, so the measurements favor testing opening CPU allocation before a GPU seed-screening pass. The [experiment notes](brainstorms/2026-11-13-newtonwars-bot.md#targeting-latency-and-opening-map-compute-2026-11-28) record the fixtures, timings, and limitations.

## Offline tools

### Learning scenarios

```sh
cargo run --bin learning_scenarios
```

Compares flat, learned and oracle-map targeting on deterministic synthetic worlds.

- The ladder covers flat controls, single-planet flybys and contacts, repeated contacts, partly learned two-planet fields, and established multi-planet shots.
- Each training path is checked for its intended termination; each target has a collision-checked witness.
- Reports include actual shot outcome, held-out path error, inferred planet error, and fit/search time.
- It writes inspectable SQLite captures to `learning-scenarios.sqlite3`, once per scenario and clean git revision. Captures from uncommitted source are skipped, so each recorded version has an unambiguous git revision. Open them with `cargo run --bin map_viewer -- --db-path learning-scenarios.sqlite3`.
- `--db-path PATH` chooses another capture database; `--no-captures` prints results without recording.

### devtool

`devtool` collects the offline evaluation and diagnosis tools (P14; it replaces `field_scorecard`, `targeting_report`, `capture_learning_scenarios` and the `diagnose_replay`/`diagnose_baseline` test harnesses). Truth (disclosed or generated planets) only scores; it never reaches the estimator or the policy's belief. `cargo run --bin devtool -- <subcommand> --help` lists each subcommand's options.

```sh
cargo run --release --bin devtool -- eval --world synth:7001:24 --paths 60 --out metrics.json
cargo run --release --bin devtool -- eval --world capture:59 --config tuned.json --mode targeting --belief recorded
cargo run --release --bin devtool -- degrade --worlds synth:7001:24,capture:60 --situations 16
cargo run --release --bin devtool -- games --from 53
```

- **`eval`** runs one configuration on one world at one fidelity (`--paths N`) and writes a metrics JSON. Worlds: `synth:SEED[:K]` (the W7 generator, K = 24 by default), `w1:SEED[:DISTANCE]` (W1: three planets plus one more at least DISTANCE from them that no path touches), `capture:ID[:MAP]` (a recorded map; MAP counts maps with different planets within the capture).
  - Deterministic: slices are never cut by the wall clock (the config's `slice_ceiling_ms` is ignored) and no audit runs. Beliefs do not depend on `--threads` (checked on synthetic worlds at 8-24 paths).
  - Estimator metrics at each checkpoint: recall within 2 and 15 units, spurious planets (no true planet within 15), chi2 of the exact likelihood relative to the truth's, field RMSE explored/unexplored/whole (`field_score`, flat-map references in `*_flat`), prequential path RMSE (each new path against the map before it), the P23 count-limit flag, and work (evaluations, CPU seconds, slowest update).
  - Targeting (`--mode targeting|both`): on captures it replays the recorded decisions (P20 method: recorded bot state, waits advance with the recorded game, energy +2.55/s up to 52); beliefs are the recorded ones (`--belief recorded`) or this configuration's estimator replay (`--belief refit`); a true hit whose victim the recorded game killed first is `wasted`. On synthetic worlds it scores `--situations` generated decisions (shooter, three opponents, energy 10-52) at every checkpoint. Reports true hits, wasted, hits per 100 energy, predicted-hit rate and the overconfidence gap.
  - `--config cfg.json` sets estimator settings (`estimator`, incl. `estimator.search` constants) and targeting constants (`targeting`); missing keys take the defaults, unknown keys are errors. Results are cached in `target/devtool-cache` by (git revision, config hash, world, fidelity, mode); builds from uncommitted source are not cached.
- **`degrade`** runs the D1-D6 degradation ladders: the belief is the true map with one controlled error (D1 drop planets, D2 displace the planet nearest the shot, D3 resize it, D4 add a phantom, D5 targets moved after the decision, D6 jitter every planet); the chosen shot flies on the true map. Per rung: hit rate, predicted-hit rate, overconfidence gap, perfect-map hits lost, median miss distance.
- **`games`** lists the independent games of a database: maps with the same planets that share a recorded path are one game (for example capture 54's maps are captures 53 and 55).
- **`capture-report`** (formerly `targeting_report`) analyzes recorded paths without fitting: exact repeats, spatial overlap, short paths, oracle path RMSE; `--compare-policy` compares the coverage penalty against zero on the same histories.
- **`schedule`** replays a world under live timing (one path every `--period-ms`, slices in between) and reports the publish lag. Not deterministic. The summary's `slice_stops` counts why each search slice ended (search finished, evaluation budget, pre-empted by a path, yielded an opening birth, wall ceiling) and why full-row refits were cut. `--opening-quality` adds field-accuracy times on the first-12-path region, including `mean_explored_rmse_ratio`, the time-weighted mean explored RMSE over the replay relative to flat (continuous, so it jumps less than the threshold times). `scripts/paced_panel.sh` runs arms over a layout panel and `scripts/paired_compare.py` compares them ([protocol](estimator-evaluation.md#comparing-variants-in-replay)).
- **Tuning loop.** `scripts/p14_study.py` tunes estimator search constants and targeting constants with Optuna (TPE, Wilcoxon racing over worlds, CPU and spurious-planet constraints) on `devtool eval` metrics, keeps the default configuration in every comparison and evaluates a fixed held-out set once at the end; `scripts/p14_holdout_report.py` prints the paired comparison (`docs/estimator-experiments.md`, "P14 results").

### Library modules

- `map` computes NewtonWars planet acceleration and its first and second spatial derivatives.
- `simulation` reproduces the source's 25-substep velocity-Verlet path and exposes position and reconstructed-acceleration residuals.
- The `estimator` module's evaluation helpers (`shot_observations`, `position_rmse`, `shot_position_rmse`) score a map against recorded paths.

## Paired games on jolly

`scripts/harness/` compares two builds by game outcome: many short games in parallel on the compute host `jolly`, paired by server seed. Use it for game strength; leave latency claims to the competition machine.

```sh
scripts/harness/deploy.sh new=main old=d9274f4      # from this checkout: build server, bots, arms
ssh jolly                                          # then, in /tmp/einstein-harness:
python3 harness/pairs.py --arm new --arm old --pairs 10 --concurrent 4 --cores 0-23 \
    --seed-base 6000 --out runs/pilot
python3 harness/metrics.py runs/pilot --phases 0,15,30,60 > pilot.jsonl
python3 harness/analyze.py pilot.jsonl --base old --arm new --load runs/pilot/load.jsonl \
    --plan kills_per_min --effect 1
```

- **Setup** (`deploy.sh`). Everything lives under `/tmp/einstein-harness` on the host. The server is the referee fork of NewtonWars (wall-clock pacing at 60 steps/s, `REFEREE` log lines for joins, kills, rounds, planets) with `nw-reseed.patch`. With an explicit `seed`, the patch reseeds at every round start and ignores last round's positions when spawning, so both games of a pair get the same planets and initial spawns in every round. Kill respawns then differ, as play does. Each arm is a dev-profile build of the given commit.
- **A pair** (`pairs.py`) is one game per arm on the same fresh seed, both played at the same time. A game is `--rounds` full rounds (default 3 of 60 s, rate 4, board 7 s, as the local server). The focal bot `Einstein` plays against `--opponents`: `sample` (the NewtonWars sample bot), `newton` ([newton-bot](https://github.com/Savo2610/newton-bot), reconstructing planets itself) or `einstein` (a pinned Einsteinbot build, `--opponent`). An arm can be a binary under another label with its own environment, so one build serves two arms that differ by a switch: `--arm base=main --arm centre=main --arm-env centre:EINSTEINBOT_CENTRE_HITS=1` (the variable reaches only that arm's focal bot). Each game writes its server log, one capture per Einsteinbot and `game.json`. The run writes the 1-minute load every 10 s to `load.jsonl`.
- **CPU.** Each game gets its own block of `--cores`: the focal bot is pinned to `--focal-cores` of them and the Einsteinbot and newton-bot opponents share the next `--opponent-cores`, so a build that uses more CPU cannot slow its own opponents. Both bots size their thread pools from the pinned cores. A dev-build focal bot used about 0.9 cores on average against sample bots; a game with two newton-bots and two Einsteinbots about 4-5. Choose `--concurrent` so that the load stays within the share of the host you may use, and report the load with the results: play is timing-sensitive.
- **Larger lobbies.** For six players, use five opponents, for example `--opponents einstein,sample,einstein,sample,einstein`. Both games in a pair use the same focal seat, including when that seat is drawn from all six slots.
- **Metrics** (`metrics.py`). Kills, deaths and points from the server's kill lines; shots, energy per shot and flight ticks from the focal capture; fire lateness from `shot_fired` (P6 builds only). Rates are per minute of play, for the whole game, per phase in seconds into a round (`--phases`) and for round 1 against later rounds. Kill debris (ten shots at speed 3 from each victim) is not counted as shots. Each row carries a fingerprint of every round's planets and spawns; a game where a player left during play is skipped.
- **Analysis** (`analyze.py`). First checks that both games of each pair had the same planets and spawns in every round. Then, per metric, the mean within-pair difference with a t interval and a pair-bootstrap interval (`scripts/paired_compare.py`), the sd of the differences and the up/down counts. `--plan METRIC --effect X` gives the pairs needed for 80% power.
- **Procedure.** Run a pilot of about 10 pairs for the sd of the differences. Then fix the endpoint, the smallest worthwhile effect, N, the phases and fresh seeds (`--seed-base`) in writing before the confirmatory batch, and do not look at arm differences until it has finished.

## Development builds

| Command | Use it for |
|---|---|
| `cargo run ...` (dev profile) | local bot sessions, map inspection, scenario tools |
| `cargo check` | quick type and borrow checking; skips final code generation, so it does not report every code-generation error ([reference](https://doc.rust-lang.org/cargo/commands/cargo-check.html)) |
| `cargo test` | behaviour checks |
| `--release` | comparing optimized runtime or measuring performance only |

The Cargo `dev` profile uses `opt-level = 1` for Einsteinbot and `opt-level = 2` for dependencies. This modest optimization makes local CPU-heavy fitting less sluggish without applying maximum optimization across the dependency graph; it has not been benchmarked against the previous profile yet. Debug information and incremental compilation keep Cargo's defaults. Cargo notes that higher optimization can improve runtime at the cost of compile time, and recommends measuring levels for the project rather than assuming level 3 wins ([profile reference](https://doc.rust-lang.org/cargo/reference/profiles.html)).

There is no faster linker and no reduced debug information. This checkout runs on macOS, and neither build timing nor debugger needs have been measured well enough to justify those tradeoffs. If build latency becomes a problem:

- First separate clean-build, incremental-build and link time.
- Reduced debug info (for example `debug = "line-tables-only"`) is a candidate if debug-info generation dominates, but it removes variable-level debugger detail.
- A platform-specific linker is worth trying only if linking is a measured bottleneck. Do not add Linux-only `mold` settings to this macOS project.
- Keep `opt-level = 3` for a benchmarked case, not as a blanket dev default.

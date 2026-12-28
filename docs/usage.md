# Using Einsteinbot

[Set up a server](#local-newtonwars-server) · [Join a game](#running-the-client) · [Inspect a recording](map-inspector.md)

<details markdown="1">
<summary>All client settings and development tools</summary>

- [Options and configuration](#options-and-configuration)
- [Planet count](#planet-count)
- [Live view](#live-view)
- [Stopping and the stop report](#stopping-and-the-stop-report)
- [Recording](#recording)
- [How the estimator and targeting behave at run time](#how-the-estimator-and-targeting-behave-at-run-time)
- [Offline tools](#offline-tools)
- [Paired games on jolly](#paired-games-on-jolly)
- [Development builds](#development-builds)

</details>

## Local NewtonWars server

Already have a game on port 3490? [Join it](#running-the-client).

**1. Get the game.** Start in the Einsteinbot folder on a machine with
a graphical desktop. If you already have [NewtonWars](https://github.com/Draradech/NewtonWars)
next to Einsteinbot, skip the clone.

```sh
git clone https://github.com/Draradech/NewtonWars.git ../NewtonWars
```

**2. Build once.** Run the script for your system from the game folder.

```sh
cd ../NewtonWars
./build-mac.sh    # On Linux use ./build-linux.sh instead
```

<details markdown="1">
<summary>What does the build need?</summary>

The [macOS script](https://github.com/Draradech/NewtonWars/blob/HEAD/build-mac.sh)
uses the OpenGL and GLUT frameworks. The [Linux script](https://github.com/Draradech/NewtonWars/blob/HEAD/build-linux.sh)
needs GCC and the development files for OpenGL, GLU and GLUT.

</details>

**3. Start the server.** Stay in the game folder so it can find its assets.

```sh
./nw fullscreen 0 sendplanets 1 throttle 16
```

Leave the game window open. The [server settings](https://github.com/Draradech/NewtonWars/blob/HEAD/config.c)
let you compare the bot's guesses with the real planets in the inspector.
The bot still learns from shots. Use `sendplanets 0` to hide the real map.

## Running the client

In a second terminal in **Einsteinbot**, choose one command.

```sh
cargo run                 # Join another player
cargo run -- --clients 3  # Start three bots on an empty local server
```

Watch the number of paths grow in the [live view](#live-view).
A lone bot waits for an opponent. When you're done,
[replay a shot](../README.md#replay-a-shot).

<details markdown="1">
<summary>Other modes, defaults and connection details</summary>

Each bot session opens one TCP connection using bot protocol 8.
The [firing controller](runtime-contracts.md#firing-control-p6) decides
when to ask the server for energy.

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

**Clients and dummies together.** `--dummies N` adds N dummy sessions, named `Dummy1`, `Dummy2` and so on, beside the clients. `--clients 3 --dummies 4` starts three aiming bots and four dummies. Clients and dummies together are limited to 16. Dummies join last, never feed the map, and take no computing threads from the clients. The capture treats them like any other opponent, so they don't count towards the bots' own statistics.

**macOS connection failures.** If the initial TCP connection fails, the bot prints a startup network report to stderr with the OS version, bot PID, and code-signing details. For a numeric destination, it shows the route, the IPv4 address on the route's interface when available, and two TCP probes with `/usr/bin/nc`. One uses Apple's `connectx` default and the other uses `connect` via `-O`, the same socket call as the bot. Each probe has a three-second timeout and sends no game commands. The bot still reports its original connection error.

**Rate limits.** Remote servers limit the number of bytes each connection can
send. The bot tracks its allowance and may shorten a verified shot angle or
defer the shot if credit is low. Look for `BudgetAngle` in the output or
`byte_budget_deferred` in the capture. See the [transport contract](runtime-contracts.md#transport-recording-and-round-boundaries)
for the budget rules and [server byte-budget measurements](benchmarks.md#server-byte-budget)
for the enforced-limit runs.

</details>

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
dummies = 0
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
| added dummies | `--dummies N` (or `--dummys N`) | `EINSTEINBOT_DUMMIES` | 0 |
| planet count | `--planets N` | `EINSTEINBOT_PLANETS` | estimated |
| learn planet count | `--learn-planets` | `EINSTEINBOT_LEARN_PLANETS` | off |
| carry the learned count to the next map | `--no-carry-planets` | `EINSTEINBOT_CARRY_PLANETS` | on |
| live view | `--tui`, `--no-tui` | `EINSTEINBOT_TUI` | on when stdout is a terminal |

`cargo run -- --help` prints the same list.

For example, `record = false`, `EINSTEINBOT_RECORD=false` or `--no-record` all disable recording; `dummy = true`, `EINSTEINBOT_DUMMY=true` or `--dummy` all enable dummy shots.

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
[Experiment details](https://github.com/fkarg/Einsteinbot/blob/b066bbba5fb2dce43984cc731bd01488cea37292/docs/brainstorms/2026-11-13-newtonwars-bot.md#flex-mode-replay-screen)

## Planet count

Leave the count unset unless you know the server's setting or want to estimate a
count across rounds. The ordinary prior is centred on 24 planets and the search
can fit up to 32. For a server with more than 32 planets, pass its count explicitly.

- `--planets N` fixes the count. If the count is too small, the estimator cannot fit all the planets.
- `--learn-planets` starts with 24 and adjusts the count as evidence accumulates. Add `--planets N` to choose another starting count.
- `--no-carry-planets` starts each map from the original count and prior. Use it with learning when the server's count varies from map to map.

The live view, stop report, and inspector can show a count-limit warning when
the fit reaches its cap and still sees a sustained unexplained pull. With a
fixed count, check the setting if this warning appears. With learning enabled,
the same signal can increase the count. A missing planet can go unflagged until shots pass near it.

See [runtime contracts](runtime-contracts.md#estimator-and-residual-field) for
the adjustment rules and the [benchmark results](benchmarks.md#estimator-fog-of-war)
for how the inspector's unseen-planet estimate performed.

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

The first Ctrl+C stops every session and prints a report for each recent map (up to the current map and the two previous maps, each with its capture id when recording). Statistics go to stderr.

**At once, from memory:**

- the estimator state: planets $K$, paths, search state, the model-error scalars, the unseen count and $\rho_0$, the expected total;
- the covariance, or why it is unavailable, with each planet's centre sd;
- the residual correction state;
- at the cap: the count-limit warning (with the path it was raised at), or that there is no sign of more planets;
- the map lag: queued paths and publish lag;
- the last update's work;
- each bot's deliberate launches, inferred hits among those shots, and energy spent on them.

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

- Map changes and normal shutdown flush accepted records. An immediate exit, including a second Ctrl+C, can lose uncommitted records. A writer that fails or cannot keep up stops the run and reports the error.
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

The client detects transitions even on servers that keep planets hidden.
It starts a new capture at each boundary and pauses firing on the end card.
The [runtime reference](runtime-contracts.md#transport-recording-and-round-boundaries)
gives the detection rules and the [benchmark report](benchmarks.md#map-changes)
records the observed false pauses.

### Decision diagnostics

The inspector reconstructs a decision's snapshot at dispatch, including the
belief it used, the players and in-flight shots it knew about, and covered space.
It also shows which shot it chose or why it waited. Recent live captures store
shared history once and reference the appropriate prefix from each decision.
Use the inspector or hydrating reader to recover the full snapshot.

To reconstruct ordering, join or union `diagnostics` and `events` by capture ID
and sequence. For field definitions and compatibility notes, see the
[viewer interface](coordination/viewer-estimator-contract.md#3-terminology-and-data-contract).

## How the estimator and targeting behave at run time

Start with [How Einsteinbot learns and aims](how-it-works.md) for a walkthrough
of the pipeline or the [runtime contracts](runtime-contracts.md) for implementation
rules and defaults.

### Targeting

See [options and configuration](#options-and-configuration) to choose passive
mode, oracle targeting, or background preparation. For current search and firing
behavior, see [shot verification](runtime-contracts.md#target-selection-and-shot-verification),
[firing control](runtime-contracts.md#firing-control-p6), and
[aim dispatch](runtime-contracts.md#aim-dispatch-and-background-work).

## Offline tools

```mermaid
flowchart TD
    Q{"What do you want to check?"}
    Q -->|Why a shot missed| I["Map inspector: open the recorded decision"]
    Q -->|Estimator accuracy on the same paths| E["devtool eval: settled replay"]
    Q -->|Belief lag under incoming shots| S["devtool schedule: timed replay"]
    Q -->|A small reproducible map| L["learning_scenarios: synthetic fixtures"]
    Q -->|Kills or points in live play| G["Paired games: compare by layout"]
```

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

`devtool` runs offline evaluation and diagnosis. Disclosed or generated planets score the default replays. Explicit oracle and degradation experiments can also provide known or modified geometry to targeting. Estimator fits always learn from observations. `cargo run --bin devtool -- <subcommand> --help` lists each subcommand's options.

```sh
cargo run --release --bin devtool -- eval --world synth:7001:24 --paths 60 --out metrics.json
cargo run --release --bin devtool -- eval --world capture:59 --config tuned.json --mode targeting --belief recorded
cargo run --release --bin devtool -- degrade --worlds synth:7001:24,capture:60 --situations 16
cargo run --release --bin devtool -- games --from 53
```

- **`eval`** runs one configuration on one world at one fidelity (`--paths N`) and writes a metrics JSON. Worlds: `synth:SEED[:K]` (the W7 generator, K = 24 by default), `w1:SEED[:DISTANCE]` (W1: three planets plus one more at least DISTANCE from them that no path touches), `capture:ID[:MAP]` (a recorded map; MAP counts maps with different planets within the capture).
  - Deterministic: slices are never cut by the wall clock (the config's `slice_ceiling_ms` is ignored) and no audit runs. Beliefs do not depend on `--threads` (checked on synthetic worlds at 8-24 paths).
  - Estimator metrics at each checkpoint: recall within 2 and 15 units, spurious planets (no true planet within 15), chi2 of the exact likelihood relative to the truth's, field RMSE for explored, unexplored, and whole-map samples (for example `field_explored_rmse`, with flat-map references in `*_flat`), prequential path RMSE (each new path against the map before it), the P23 count-limit flag, and work (evaluations, CPU seconds, slowest update).
  - Targeting (`--mode targeting|both`): on captures it replays the recorded decisions (P20 method: recorded bot state, waits advance with the recorded game, energy +2.55/s up to 52); beliefs are the recorded ones (`--belief recorded`) or this configuration's estimator replay (`--belief refit`), each with its fitted path count, noise model and the correction of exactly those paths. Until 2026-12-26 the count and noise model were missing on ordinary maps, so results from before then measured the full search without the fast screen or the learned ranking; do not compare them with newer ones; a true hit whose victim the recorded game killed first is `wasted`. On synthetic worlds it scores `--situations` generated decisions (shooter, three opponents, energy 10-52) at every checkpoint. Reports true hits, wasted, hits per 100 energy, predicted-hit rate and the overconfidence gap.
  - `--config cfg.json` sets estimator settings (`estimator`, incl. `estimator.search` constants) and targeting constants (`targeting`); missing keys take the defaults, unknown keys are errors. Results are cached in `target/devtool-cache` by (git revision, config hash, world, fidelity, mode); builds from uncommitted source are not cached.
  - `{"estimator": {"correlated_errors": false}}` is the ablation of the correlated error model for undiscovered planets: errors keep an estimated size but are independent from row to row ([results](benchmarks.md#what-the-correlated-error-model-contributes)).
- **`degrade`** runs the D1-D6 degradation ladders: the belief is the true map with one controlled error (D1 drop planets, D2 displace the planet nearest the shot, D3 resize it, D4 add a phantom, D5 targets moved after the decision, D6 jitter every planet); the chosen shot flies on the true map. Per rung: hit rate, predicted-hit rate, overconfidence gap, perfect-map hits lost, median miss distance.
- **`games`** lists the independent games of a database: maps with the same planets that share a recorded path are one game (for example capture 54's maps are captures 53 and 55).
- **`capture-report`** analyzes recorded paths without fitting: exact repeats, spatial overlap, short paths, oracle path RMSE; `--compare-policy` compares the coverage penalty against zero on the same histories.
- **`schedule`** replays a world under live timing (one path every `--period-ms`, slices in between) and reports the publish lag. Not deterministic. The summary's `slice_stops` counts why each search slice ended (search finished, evaluation budget, pre-empted by a path, yielded an opening birth, wall ceiling) and why full-row refits were cut. `--opening-quality` adds field-accuracy times on the first-12-path region, including `mean_explored_rmse_ratio`, the time-weighted mean explored RMSE over the replay relative to flat (continuous, so it jumps less than the threshold times). `scripts/paced_panel.sh` runs arms over a layout panel and `scripts/paired_compare.py` compares them ([protocol](estimator-evaluation.md#comparing-variants-in-replay)).
  - Capture replays apply player positions and departures before each distinct path so the estimator can identify possible surface contacts. Synthetic worlds lack a roster. Between arrivals, `schedule` can continue discovery after ordinary settlement. Use `--config` with `{"estimator":{"recovery_slices":0}}` for the original budget. Set `estimator.targeted_removal` to `false` to disable just the collision check. That check requires at least 48 evaluations per slice. The summary counts optional attempts in `recovery_steps`, including interrupted attempts. This replay has no competing aims and ends at the last path. Deterministic `eval` and stop-time settlement use only ordinary work.
  - `--drain` times the remaining ordinary work separately after the last arrival. `drain.slice_stops` is cumulative. The timed scores exclude drain publications. `pending_at_arrival` counts gaps ending with ordinary work pending. `slice_stops.arrivals_during_joint` counts arrivals with joint birth or death work outstanding, including fits awaiting comparison. `reopened_fits` counts previously finished fits made stale by new paths. `part_ms` includes unpublished work. Phase times are wall times, while nested leaf times like Jacobian evaluations sum over workers.
  - Set `estimator.removal_after_slices` to 0 or 2 to move the first eligible check ahead of ordinary discovery or after two slices. This borrows a recovery slice when a minimum-radius suspect is present. A starved polish and incoming paths retain priority. `slice_stops.removal_checks` includes early checks, while `recovery_steps` counts only optional work after settlement. Trials, interrupted trials and accepted removals have separate counters. Use paced replay to compare scheduling.
- **Targeting and firing diagnostics.** `aim-pool-data` exports ranked hits, path features and disclosed-map labels from recorded decisions. `eval --mode targeting --compare-opponent-forecast` compares the race forecasts against an arm with those forecasts disabled. `prepared-verify` reports preparation and verification cost on recorded decisions. `firing-replay` replays the energy ledger and step clock, including how often different send leads would arrive late.
- **Tuning loop.** `scripts/p14_study.py` tunes estimator search constants and targeting constants with Optuna (TPE, Wilcoxon racing over worlds, CPU and spurious-planet constraints) on `devtool eval` metrics, keeps the default configuration in every comparison and evaluates a fixed held-out set once at the end; `scripts/p14_holdout_report.py` prints the paired comparison (see [archived estimator experiments](estimator-experiments.md)).

### Discovery replay panel

Run [discovery experiments](experiment-guide.md#discovery-under-continuous-arrivals) with four estimator workers per replay by default. The script rotates arm order and emits one JSON line per run.

```sh
cargo build --bin devtool
python3 scripts/discovery_panel.py base one two adaptive adaptive2 probe --recorded --threads 2 > recorded.jsonl
python3 scripts/discovery_panel.py clearance early after2 --paths 96 --period-ms 45 > timing.jsonl
python3 scripts/discovery_panel.py base adaptive one --threads 2 --period-ms 45 --reps 2 > paced.jsonl
python3 scripts/paired_compare.py paced.jsonl --base base --metric at.160.explored_ratio --tie at.160.explored_ratio=0.005
python3 scripts/discovery_panel.py base rays paths spawns both potential --period-ms 0 > births.jsonl
python3 scripts/paired_compare.py births.jsonl --base base --metric at.112.explored_ratio
```

The `one` arm is the live default. The historical `base` arm and the timing and guided discovery arms keep three candidates for reproducibility. Use `--single-refit` when comparing those arms at the live breadth. The `two` arm fits two. The `probe` arm ranks two with short joint fits when budget permits and fully refits one.

The default checkpoints are 8, 12, 13, 64, 112 and 160 paths. Override them with `--checkpoints` and set the final checkpoint with `--paths`. Paced replay needs one extra path. At checkpoint N it scores the latest map published by the next arrival against coverage from the first N paths. That deadline is N × period for fixed pacing. With `--recorded` the first distinct path sets time zero, simultaneous timestamps stay together and backwards timestamps fail. Check `at.N.paths_fitted` for lag. Summary timing, work counters and drain include the extra arrival. Pass `--opening-quality` for the older time-weighted opening metrics. With `--period-ms 0`, each checkpoint uses a settled fit.

The `adaptive` arm starts with the leading candidate when another path arrives with discovery still pending. It can compare backups after weak evidence or on a second slice without a new arrival after the opening. The `adaptive2` arm keeps one backup instead of two.

The timing arms hold spawn clearance fixed. Use `base early_paths` for the same comparison with only path crossings. The `rays` arm tries one centre where unexplained accelerations from distinct paths intersect. The `paths` and `spawns` arms additionally screen that proposal against surviving ticks or spawn clearance. The `both` arm uses both screens. The `potential` arm also downranks a potential spread beyond 40. The ordinary evidence comparison still decides adoption. The `rays` counters track new proposals, shortlist placements (including reuse and backups) and accepted births. A later fit may move or remove an accepted planet.

To isolate the planet limit from the missing-gravity prior, compare
`one cap24 cap28 count24 learn` with `--period-ms 0 --threads 1`.
All five use one joint fit. The caps alone leave the prior unchanged.
`count24` supplies 24 to both, and `learn` adapts the count during the map.
Each invocation starts fresh. Include worlds such as `synth:8207:30`
where 24 is wrong.

`remove24` starts the usual weak-planet removal trial at 24 or more
estimated planets once per path, while still permitting more births.
`unmatched24` also requires at least one impact outside the estimated
surface tolerance for that extra trial. Neither changes the hard cap.
Both use one joint fit. For a paced comparison, run

```sh
python3 scripts/discovery_panel.py one remove24 unmatched24 --period-ms 85 --threads 2 --checkpoints 12,48,64,96,112,128,160 --reps 2
```

### Replaying decisions and discarded fits

```sh
target/debug/devtool schedule --world capture:186 --paths 161 --threads 3 --recorded --target-lags 0,1,2,4,8,16 --target-oracle > shots.jsonl
python3 scripts/birth_alternatives.py capture:55 capture:61 --threads 2 > alternatives.jsonl
python3 scripts/discovery_stalls.py einsteinbot.sqlite3 > stalls.jsonl
```

The last schedule row contains `target_lags.decisions` for the recorded dispatches before the last path arrival. Each lag requests the newest map at least that many fitted paths behind the latest available publication. Missing older maps omit that lag. Compare the same dispatches across lags. A null choice means the policy did not fire. The optional oracle gives targeting the disclosed map. These geometric outcomes use default targeting on a frozen roster with the recorded energy and no prepared shots, energy-wait forecast or simulated feedback. Estimator config still applies.

With `--target-oracle`, a predicted hit from a map estimate that strikes a
planet in truth also reports `choice.planet_blocks`. Each check keeps the
same launch. `true_field` uses disclosed gravity with estimated disks.
`true_disks` uses disclosed disks with estimated gravity and its residual
correction. True means the shot hit any planet. Both checks can succeed
or fail together. A null value means that simulation failed.

For lag zero, `--target-oracle` also reports three pre-launch signals on
predicted hits, including successful ones. All use the recorded roster.

- `choice.predicted_ticks` counts intervals on the current modeled path.
  `ticks` counts intervals on the disclosed map.
- `choice.previous_hits` holds the same launch on estimates at least
  1, 4 and 12 fitted paths older. Each entry gives the actual fitted count
  and whether any opponent was hit within the targeting horizon. Missing
  estimates and failed simulations give null. Publication gaps can repeat
  a map, so these checks are correlated.
- `choice.route_fog` sums the estimated chance of an unseen centre nearby
  at each point (`risk_sum`) and the estimated RMS pull of unseen planets
  times the number of samples remaining, including that point
  (`weighted_pull`). Both include the launch point. These are ranking
  scores, not calibrated miss probabilities. Missing fog gives null.

For one targeting client with the default planet prior, the regular
binary keeps [refining sparse fits](benchmarks.md#live-policy-comparisons) throughout the map when
ordinary estimation has one worker. Otherwise it hands off at 96 paths.
To compare policies run `devtool play-sparse MODE [client options]`. Mode
`refined` forces the single-worker policy with timing logs. Mode `always` keeps
refined sparse even when ordinary has low residual gravity. Modes
`ordinary`, `60` and `96` disable sparse or end unrefined sparse at that path count.
`96-screen` screens trajectories earlier. The experimental modes
`adaptive` and `recover` refit at 96 and 128. From 60 or 96 respectively
through path 191 they choose sparse only when the ordinary map is
missing, has unmatched contacts or has at least three pending paths.
Recorded evaluation preserves the uncorrected sparse map. The
`aim-pool-data` and `aim-rank-data` training exports require a recorded
ordinary noise model and skip sparse decisions.

For paired games, `devtool play-wide [client options]` screens at 5°
from the first nonempty estimate. On a full search predicting a hit
at least 90 ticks away it replaces the decision with a 1° search
checking up to 32 shortlisted controls together. The second pass may
choose to wait. It does not use earlier maps or disclosed planets.
See [route experiments](experiment-guide.md#route-reliability-and-wider-search).

`devtool play-fog-wait [client options]` uses the ordinary targeting
search and waits when the chosen hit's modeled route has a fog risk
sum of at least eight. It checks the centered launch before any angle
shortening for the command budget. Missing fog leaves the choice alone.
This arm does not widen search.

The alternatives script scores a frozen first choice and its backups on explored gravity and up to 64 subsequent paths. Use disclosed captures with at least 64 additional paths for complete horizons. The stall screen reports the first plateau and the first infeasible map per capture, bot and epoch. See [measurements and limitations](experiment-guide.md#stalls-and-the-overlap-barrier).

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

For a mixed field, put a release build of [Gravitoast](https://github.com/Xyz00777/Gravitoast)
at `bin/gravitoast` under the harness root. Put the current and earlier Einsteinbot
builds at `bin/current` and `bin/anchor`. Each binary needs its revision in a
sibling file with `.rev` appended. Use the same build profile for both arms and
both Einsteinbot references. The preset gives each opponent a third of the
opponent cores and records each revision and CPU mask in `game.json`.
Pick a fresh seed range and output directory for each run.

```sh
python3 harness/pairs.py --arm control=current --arm trial=candidate \
    --opponents gravitoast,einstein,anchor --opponent current --random-seat \
    --focal-cores 2 --opponent-cores 6 --cores 0-15 --concurrent 1 \
    --pairs 4 --rounds 1 --rate 4 --seed-base 513000 --out runs/mixed
```

For the BEST bounty experiment, wrap `devtool play-best "$@"` as the
candidate executable with its own `.rev`. Use the 60 Hz referee with
`--rounds 2` or more. The first map learns the playing duration. Compare
`kills_per_min@later` on subsequent maps. At each death, the experimental
ledger credits the scheduled bonus and removes it from the victim. For
ranking, it projects the current standings through any refresh before
arrival. The initial candidate screen still uses the current leader.
Variable-speed servers and rounds of changing length can invalidate the
phase estimate. The ordinary client retains its existing policy.

To trace the time from targeting to launch, run
`python3 scripts/harness/launch_conversion.py RUN > launches.jsonl`
from this checkout with access to the game directories. Feed this to
`analyze.py` with `--metric after_opening_request_to_fire_ms` and
`--metric launch_share`. The timing excludes the first launch per round,
whose request can include the pre-game pause. Counts cover scored play
and describe stages independently. A wait is one decision, regardless
of its duration.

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

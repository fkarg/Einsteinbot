# Bot tournament: opponents, rating and plan

For new seeded local matches, use the tournament runner and scorer in the
sibling checkout at `../NeumannWars/scripts/tournament/README.md`. It runs
the Rust arena headlessly, withholds planets and starts after all entrants
have negotiated. It can also score the earlier C referee league logs in a
separate report. The C referee campaigns now live under
`../NeumannWars/scripts/tournament/legacy/`. Einsteinbot keeps its own build,
capture and estimator analysis scripts under `scripts/harness/`.

The [December 9 tournament protocol](#9-history-and-strength-tournament-protocol) covers the Git history ladder, flex modes, passive targets, and compute limits. The protocol describes the planned strength comparison.

The November 28 pilot and its pause are historical. See [harness usage](#6-harness-p27-how-to-run) for that pilot's runner and [the December 9 protocol](#9-history-and-strength-tournament-protocol) for the later match formats and comparison rules.

Pilot announcement (P27, 2026-11-28 01:40 local): main league 2 parallel servers x 2 blocks x
5 rounds (20 rounds of 300 s) and oracle league 1 server x 2 blocks x 5 rounds, concurrently
on jolly. Expected wall time about 1 h; CPU at most about 30 cores for that hour (12 heavy bots
pinned to 2 cores each plus servers and light bots), so at most about 30 core-hours.

Sections 1–8 preserve the November research, harness, and pilot. Claims are marked
**observed** (checked in source or on the registry on 2026-11-28), **reported** (the author's own
claim, not reproduced) or **inferred**.

## 1. Known NewtonWars bots

The search covered GitHub repository, README and code search (`newtonwars`, `newton wars`,
protocol strings such as `MSG_SHOTFIN`, `MSG_PLANETPOS`, the server welcome text), all 22 forks of
`Draradech/NewtonWars` (compared with upstream: none adds a bot), the upstream issues and pull
requests, the c3pb GitLab mirror, gitlab.com, Codeberg and a web search. The stargazer list of
upstream is no longer readable through the API, so it was not scanned. Public bots are rare. If the
user knows of stronger bots, they are not public under these names.

| Bot | Language, licence | Last commit | Protocol | Needs `sendplanets 1`? | How it aims | Plausibly strong? |
|---|---|---|---|---|---|---|
| [Savo2610/newton-bot](https://github.com/Savo2610/newton-bot) | JavaScript (Node 18+, no dependencies), MIT | 2026-11-12 (1 commit) | `b 9` | No. It reconstructs the planets from the paths. **But** its default `useServerPlanets: true` uses disclosed planets whenever the server sends them. | Planets from second differences of path points (NNLS on a 22-px grid, then joint Levenberg-Marquardt fit of x, y, m, r, constraints from free paths and impacts). Aims with angle sweeps per velocity, golden-section refinement, hit-window bisection, and a hit probability from an ensemble of perturbed maps. Multicore. Scores targets by probability × value / (energy + flight time). | **Yes, the strongest found.** It was written for a bot championship without disclosed planets. The author reports 236 kills and 5 deaths in one 5-minute round at that event, and 24 of 24 planets found with 0.03 px median error (**reported**). The design matches ours in depth (**observed** in source). |
| [LinuxlasGNUleaf/appleBot](https://github.com/LinuxlasGNUleaf/appleBot) | Python 3 + numpy, numba, scipy; no licence file | 2023-01-21 | `b 9` | **Yes.** It does not simulate until it has received planets (**observed**). The same author added `sendplanets` to the server (upstream PR #16). | Brute-force scan over angle and velocity with a numba simulator on the true map; targets the nearest player. | Only in an oracle league. With true planets, an exact simulator is strong by construction (**inferred**). Without them it does not shoot. |
| Upstream example bots, [`bots/`](https://github.com/Draradech/NewtonWars/tree/master/bots) (`nwbot.py`, `nwbot_oop.py`, `nwbot.pl`, `nwbot.hs`) | Python, Perl, Haskell; repository licence | 2016-2017 | `b` (version 4) or `b 8` | No | Random first angle, then fixed angle steps. | No. Useful as baseline opponents and as live targets. |
| [memo42/newtonwars_client](https://github.com/memo42/newtonwars_client) | Python, no licence | 2016-05-08 | text only | No | Fixed-step or random angles; `mux` starts several random bots. | No (baseline). |
| `tools/dummies.js` in newton-bot | JavaScript | 2026-11-12 | text only | No | Random angles every few seconds. | No (baseline). |
| Einsteinbot (this repository) | Rust | current | `b 8` | No. `--oracle-map` exists for diagnosis only. | See [README](../README.md). | Ours. Variants: angle step 8/10/12, `--dummy`. |

Clients that are not bots: [lubro/NewtonWars-GUI](https://github.com/lubro/NewtonWars-GUI),
[chaostreff-flensburg/nw-client](https://github.com/chaostreff-flensburg/nw-client),
[Grauly/NewtonWarsClient](https://github.com/Grauly/NewtonWarsClient) (manual clients);
[chaostreff-flensburg/node-newton-wars](https://github.com/chaostreff-flensburg/node-newton-wars)
is a separate reimplementation of the game, not compatible. False positives checked and dropped:
`lordPitsaed/nwbot` (a Telegram bot), `Advanced-Panic-Programming/*` (another planet game).

**Launching the opponents locally** (commands from their READMEs and source):

| Bot | Command |
|---|---|
| newton-bot | `npm start -- --connect --host=127.0.0.1 --name=NewtonBot --http=8091 --config=nb.json --allow-sleep` with `nb.json` = `{"autoNetwork": false, "useServerPlanets": false}`. Without `autoNetwork: false` it may try to set a static Wi-Fi address on macOS. Each instance needs its own `--http` port and config file. |
| appleBot | `pip install -r requirements.txt && python main.py`. Host, port and protocol are constants in `main.py` (`127.0.0.1:3490`); there is no CLI. |
| upstream bots | `python3 bots/nwbot_oop.py`; host and name are hard-coded (`nwbot.py` even targets `192.168.2.123`), so edit a copy. |
| Einsteinbot | `cargo run --release -- --name E8 ...`, or `--clients N` for the angle-step variants. |

## 2. What the server gives a referee

These facts decide the harness design (all **observed** in `../NewtonWars`, upstream commit
`5f25791` as inspected on November 28):

| Fact | Consequence |
|---|---|
| Per round the server counts `kills` and `deaths`. A kill adds `1 + victim's extrapoints`; with the default `extrapoints` mode the round leader is worth +1. A self-hit is a death. The killer gains half the victim's energy. | "Score" is points including bounty, not raw kills. Deaths are not subtracted. |
| The scoreboard is only drawn on screen. "A killed B" text goes only to non-bot telnet clients; every connection is a player on the field. | No network source of authoritative scores. A passive observer connection would itself be a target. |
| Server stdout prints each received command line with the player's name and slot index (unless `fastmode`). | Slot to bot-name mapping is available from the server log without a patch. |
| Bot connections receive every shot's full path, shot begin/end, all player positions (a victim moves on respawn) and their own slot. They do not receive names. | Kills can be reconstructed from any bot's capture (Einsteinbot already detects kills this way in `src/map_change.rs`), then named via the server log. |
| `sendplanets 1` sends the true map to every bot connection (server-wide switch). | Planet disclosure cannot be given to some bots only. It must be a league setting. |
| `127.0.0.1` and `::1` count as local: no rate limit, and admin commands (`t` adds 100 energy to a slot, `F` fast mode, `T` throttle, `z`, `D`, `p`, `a`). Remote clients: one connection per IP, 512-byte burst then one byte per three loop steps, about 10 s IP block after a connect. | Bots on loopback are not under competitive conditions. Other addresses such as `127.0.0.2` are not on the local list (**inferred** from the `strcmp` list), so separate addresses or containers give remote rules on one host. |
| A joining player starts at 0:0 with 20 energy; all players are reset when the next round starts. | Join between rounds; treat mid-round presence as partial exposure. |

The local checkout carries uncommitted user changes (`rate 5`, `roundTime 30`, board pause 5 s
instead of 20 s, `sendplanets 1`, windowed). Tournament settings should be passed as `nw`
arguments, not taken from that build's defaults.

## 3. Rating: recommendation

Elo is not the right primary tool here. A round is one joint outcome of up to 12 players with
correlated results: one bad spawn drives all of a player's pairwise "games". Splitting it into
pairwise Elo games counts the same evidence many times, and there is no calibrated uncertainty
([Ebtekar & Liu, Elo-MMR](https://arxiv.org/abs/2101.00400)). Online systems (Elo, Glicko-2,
TrueSkill, OpenSkill) also depend on game order. For a small fixed pool that can be refit after
every session, a batch fit is simpler and at least as accurate: on 95.5k Halite games, a batch
Plackett-Luce fit had lower pairwise prediction error than TrueSkill or Weng-Lin
([janzert's Halite rating report](http://janzert.com/halite/rating-report/), secondary but
data-driven).

| Question | Method | Why |
|---|---|---|
| Leaderboard: who wins rounds | **Batch Plackett-Luce** on each round's finishing order by server points (ties by fewer deaths, as the server's own leader rule), with a bootstrap over rounds for intervals. Library: [`choix`](https://github.com/lucasmaystre/choix) 0.4.1 (MIT), MM algorithm of [Hunter 2004](https://projecteuclid.org/journals/annals-of-statistics/volume-32/issue-1/MM-algorithms-for-generalized-Bradley-Terry-models/10.1214/aos/1079120141.full). | Uses the game's own scoring, handles any lobby size, independent of order. |
| Who beats whom, with partial presence | **Pairwise kill model**: kills of i on j ~ Poisson/negative-binomial with log(seconds both present) as offset; strength per bot. `statsmodels` GLM, or Bradley-Terry on the head-to-head kill counts in `choix`. | Uses every kill, handles mid-round joins and lobby mixes. Kill counts are overdispersed ([TrueSkill 2](https://www.microsoft.com/en-us/research/publication/trueskill-2-improved-bayesian-skill-rating-system/), section on kill counts), so use the bootstrap, not Poisson standard errors. |
| Is variant A better than B | **Paired round-level difference**: in rounds where both played the whole round, A's points/min minus B's, mean and bootstrap interval over rounds. | Answers the actual question directly; the map and lobby are shared within a round, so pairing removes most map noise. |
| Readable sanity table | Points/min, kills/min, deaths/min, hit rate, self-hits, per bot, with round-bootstrap intervals. | Catches model artefacts. K/D alone would penalise self-hits that cost no points. |
| Live display (optional) | [`openskill`](https://openskill.me/en/stable/manual.html) 6.2.0 (MIT), `PlackettLuce`, `rate(teams, ranks=...)`. In Rust: [`skillratings`](https://docs.rs/skillratings) 0.29.3, `weng_lin_multi_team`. | Only for a running leaderboard; the batch fit is the result. Avoid the `trueskill` Python package (0.4.5, unmaintained since 2018, trademark limited to non-commercial use). |

The resampling unit is always the round, never the kill or shot. Analysis is offline in Python
over a results table; nothing needs to be in the bot's Rust code.

**How many rounds.** Coarse placement needs few rounds: the TrueSkill authors give about 3
games per player for an 8-player free-for-all, two to three times that in practice
([MSR TrueSkill page](https://www.microsoft.com/en-us/research/project/trueskill-ranking-system/)).
Separating close variants needs far more. Run a pilot (about 20 rounds of 300 s, about 2 hours
with the 20 s pause), measure the spread of the paired A-B difference, then choose the round
count for the interval width wanted. Do not fix a count in advance.

## 4. Runnable plan

**Leagues.**

| League | Server | Who |
|---|---|---|
| Main | `sendplanets 0` | newton-bot, Einsteinbot variants, baselines |
| Oracle (optional) | `sendplanets 1` | appleBot, newton-bot with server planets, Einsteinbot `--oracle-map`. Measures aiming only. |

Never mix results of the two leagues.

**Server settings for both leagues** (passed as arguments): upstream defaults `rate 2`,
`limit 200`, 24 planets, 12 players maximum, `roundtime 300`, plus `throttle` if the display does
not vsync (the remote rate limit and the energy rate are per loop step, so the loop pace must be
the same in every session). Record the full command line with the results. Open question:
whether to use the user's 30 s rounds instead.

**Fair network conditions.** Run each bot from its own address so that every bot is treated as
remote: one container per bot on a Docker bridge network (works for all bots without changes),
or on Linux bots bound to `127.0.0.2`, `127.0.0.3`, ... if a bot supports a source address. The
server can run headless under Xvfb, as in
[jandie1505/NewtonWars-Docker](https://github.com/jandie1505/NewtonWars-Docker). The orchestrator
itself may use loopback only to read stdout; it sends no commands.

**Harness outline.** One orchestrator script (Python) owns everything:

1. Build the server once from the clean upstream commit (a separate copy, not `../NewtonWars`) and
   start it with the league settings; keep its stdout as `server.log`.
2. Draw the lobby for the next block of rounds from a fixed schedule: every bot (or variant) in
   every lobby when there are at most 12 entries; otherwise balanced incomplete lobbies where each
   pair meets equally often. Shuffle connection order (the slot) per block.
3. Start the lobby's bots during the board pause; keep them connected for the block of rounds
   (reconnects cost an IP block). Record each bot's connect and disconnect time.
4. One Einsteinbot instance in every lobby records the SQLite capture (it already stores
   everything a bot connection sees, one capture per map). Its slot-to-name mapping comes from
   `server.log` (the `n name` lines).
5. After the block, an offline extractor builds one row per bot per round: slot, name, seconds
   present, shots, hits, kills by victim, deaths by killer, self-hits, reconstructed points
   (1 + bounty per kill), and an `ambiguous` count where a death cannot be matched to exactly one
   shot. Kills are a shot ending within player radius of a player who then moves.
6. Validation before trusting it: for the pilot rounds, compare the reconstructed per-round
   kills and deaths with the server scoreboard (screenshot of the board screen, or a one-line
   `printf` in `playerHit` in the referee copy, see open questions). Report any mismatch.
7. Fit the methods of section 3 on all rows; publish the table, the Plackett-Luce ranking with
   intervals, and the paired variant comparisons.

## 5. Open questions for the user

1. **Referee patch.** May the referee copy of the server get a single logging line in
   `playerHit` (round, killer, victim, bounty)? It makes scores authoritative and removes the
   attribution risk. Without it, the plan relies on reconstruction validated against screenshots.
2. **Round length.** Upstream 300 s rounds and 20 s pause, or the local 30 s rounds? Short
   rounds favour bots that learn the map fast; newton-bot reports needing about 20-30 s.
3. **Which opponents count.** The search found one strong public opponent (newton-bot). Do you
   have names or links for the other strong bots you know of? Many may be private or event-only.
4. **Network isolation.** Docker containers per bot (simplest, fully fair), or plain loopback
   with the understanding that bots are then rate-limit-free and could use admin commands?
5. **Oracle league.** Worth running at all, or main league only?
6. **Variants.** Which Einsteinbot variants to enter, and what margin between variants matters
   (it sets the number of rounds)?

## 6. Harness (P27): how to run

The historical runner lives under `../NeumannWars/scripts/tournament/legacy/`. The run host is jolly (32 cores, NixOS), root
`~/nw-tournament` (persistent; override with `NW_TOURNAMENT_ROOT`).

| Piece | What it does |
|---|---|
| Server fork | `fkarg/NewtonWars` branch `referee` (local clone `../NewtonWars-fork`, not pushed yet), on top of the fork's `fix-loop-timing` (wall-clock pacing at 60 steps/s; without it a headless server's pace depends on rendering). Adds one tab-separated `REFEREE` line on stdout per join (slot, IP, local flag), name change, leave, round start (with the planets), kill (killer and victim slot and name, points, bounty) and round end (server score per player), and the options `port`, `boardtime`, `startpause` (board pause before the first round so that all bots join before it starts) and `seed`. Must run from its own directory (it reads `font24.raw`). |
| `bindshim.c` | `LD_PRELOAD` shim: binds each bot's outgoing socket to `NW_BIND_ADDR`. The server exempts only the exact strings `127.0.0.1`, `::ffff:127.0.0.1` and `::1` (**observed**, `network.c`), so bots on `127.0.S.K` are remote: rate limit (and disconnect when exceeded), no admin commands, one connection per address, the 5-minute idle drop. The referee log shows `local=0` for every bot (**observed**). No root or containers needed; works for Rust, Node, Python and Perl. |
| `setup.sh` | Builds the server, the shim and the Einsteinbot release binary; clones newton-bot and appleBot (uv venv with numpy/numba/scipy), writes port-and-name copies of the upstream example bot. |
| `run.py` | Orchestrator. `--servers N` parallel server instances (one Xvfb each), `--blocks B` server runs of `--rounds R` rounds, lobby shuffled per block (connection order = slot), heavy bots pinned to `--cores-heavy` cores each (`taskset`; Einsteinbot and newton-bot size their thread pools from the affinity mask). Writes `OUT/<league>-bNN/` with `server.log`, bot logs, Einsteinbot captures and `block.json` (settings, seed, lobby, addresses, cores, revisions, missing joins). |
| `score.py` | Per-round rows from the referee log (slot to entry by join address; presence by connection interval), self-check of the server's end-of-round scores against the summed kill lines, sanity table, Plackett-Luce (choix ILSR, alpha 0.05), paired per-round effects in points/min against `--reference` (use `E-full` for the pilot), rounds needed per interval width, kill matrix, `ratings.png`. `--resample block` bootstraps whole blocks (use it once there are 10 or more blocks). |
| `reconstruct.py` | Applies the capture-side kill rule (a reposition right after a shot ended within 12 units of the old position) to an Einsteinbot capture and compares per-round (killer, victim) counts with the referee. |

**Server settings** (all leagues, passed as arguments and recorded): `rate 3` (the user asked
for slightly less than the local 5; 3 is between upstream's 2 and 5), `limit 200.01`, 24
planets, 12 players, `roundtime 300`, `boardtime 20`, `startpause 30`, `extrapoints best`,
`sendplanets 0` (main) or `1` (oracle).

**Leagues** (`LEAGUES` in `run.py`):

| League | Entries |
|---|---|
| main | `E-full` (defaults), `E-noresid` (`residual_correction: false`: aim on the planet map alone), `E-nodoom` (`doom_threshold: 2`: no doomed-target avoidance), `E-nobounty` (`bounty_value: 0`: no leader bounty in the ranking), `E-p15` (no doom avoidance and no bounty: P15's ranking), `NewtonBot` (`useServerPlanets: false`, told the server's rate, limit, round and board times), `Stupobot-A`/`-B` (upstream `nwbot_oop.py`). |
| oracle | `appleBot`, `NewtonBot-O` (server planets), `E-oracle` (`--oracle-map`). |

Einsteinbot variants are one binary with `--targeting-settings FILE` (JSON of
`TargetingSettings`; new key `residual_correction`); all run as single clients (angle step 8).
Upstream `nwbot.pl` and `nwbot.py` exceed the remote rate limit within a minute and are
disconnected (**observed** in the smoke run), so they are not entered. `nwbot_oop.py` cannot
parse the planets message: in the oracle league it stops sending and the server drops it after
5 minutes (**observed** drop, cause **inferred**), so the oracle league has no baselines.

**Commands** (on jolly; use `bash`, the login shell is fish):

```
# once, and after changing the bot or the fork (the fork is copied in, not pulled):
rsync -a --exclude target --exclude .git ./ jolly:nw-tournament/einsteinbot-src/   # from the worktree
rsync -a ../NewtonWars-fork/ jolly:nw-tournament/NewtonWars-fork/
rsync -a ../NeumannWars/scripts/tournament/ jolly:nw-tournament/tournament/
ssh jolly "cd ~/nw-tournament && EINSTEINBOT_REV=$(git rev-parse HEAD) bash tournament/legacy/setup.sh"
# a run (main: 6 heavy bots x 2 cores = 12 cores per server; oracle: 6 cores):
python3 tournament/legacy/run.py --league main --servers 2 --blocks 8 --rounds 5 --out runs/NAME
python3 tournament/legacy/run.py --league oracle --servers 1 --blocks 2 --rounds 5 --out runs/NAME \
  --cpu-offset 24 --base-port 3610 --display-base 110 --http-base 8700
uv run --with numpy --with scipy --with choix --with matplotlib python tournament/score.py runs/NAME --reference E-full
uv run --with numpy --with scipy --with choix --with matplotlib python tournament/score.py runs/NAME --league oracle --reference E-oracle
python3 tournament/legacy/reconstruct.py runs/NAME/main-b00
```

A block takes about `startpause + R x (roundtime + boardtime)` plus about 25 s to stop: 27.5
min for 5 rounds. Rounds per hour: about 10.9 per main server.

## 7. Pilot (P27, 2026-11-28)

Run `runs/pilot1` on jolly: main league 2 servers x 2 blocks x 5 rounds = 20 rounds; oracle
league 1 server x 2 blocks x 5 rounds = 10 rounds; concurrently, 01:35-02:30 local (55 min
wall). Heavy bots on 2 pinned cores each (30 cores in use). jolly also ran other sessions'
jobs at the time (a `devtool` process and three other binaries at about 150% CPU each, load
average up to 65 on 32 cores), so the pinned cores were not exclusive (**observed** with
`top`).

**Harness checks (observed).** Every round lasted 300.0 s of wall time (the server kept 60
steps/s under that load). Every bot joined from its own address with `local=0`; no bot
exceeded the rate limit; no bot left during a main-league round. The server's own
end-of-round scores equal the summed referee kill lines in all 30 rounds. Kill
reconstruction from the `E-full` capture against the referee, per block: 848/877, 866/894,
909/1001 and 933/971 kills found, none attributed to the wrong killer or victim; oracle
league 1075/1077 and 1056/1058. The misses and the per-round mismatches come from the
capture side, not the rule: the main-league Einsteinbots processed events 15-90 s behind
the server (next paragraph), so kills near a round end carry later timestamps and the last
minute of a block was never processed before the bot was stopped (**inferred** from the
measured lag). Matching against the 16 latest finished shots instead of the latest one
changed nothing: concurrent kills are not a problem for the rule.

**Main league result** (20 rounds; 95% bootstrap intervals over rounds):

| entry | points/min | deaths/min | Plackett-Luce log-worth | paired vs E-full (points/min) | sd of the paired difference |
|---|---|---|---|---|---|
| NewtonBot | 28.80 [25.97, 31.99] | 1.29 | +3.57 [+3.52, +3.75] | +27.15 [+24.30, +30.35] | 7.25 |
| E-nobounty | 2.07 [1.37, 2.81] | 5.24 | +0.39 [+0.02, +0.85] | +0.42 [-0.14, +1.06] | 1.37 |
| E-p15 | 1.65 [0.97, 2.39] | 4.78 | -0.25 [-0.58, +0.13] | +0.00 [-0.91, +0.89] | 2.14 |
| E-nodoom | 1.44 [0.80, 2.23] | 4.87 | -0.30 [-0.92, +0.36] | -0.21 [-1.13, +0.73] | 2.14 |
| E-noresid | 1.55 [0.93, 2.25] | 4.91 | -0.37 [-0.86, +0.17] | -0.10 [-0.95, +0.73] | 2.03 |
| E-full | 1.65 [0.89, 2.47] | 5.47 | -0.51 [-1.21, +0.14] | (reference) | |
| Stupobot-B | 0.30 [0.20, 0.41] | 5.33 | -1.24 [-1.75, -0.93] | -1.35 [-2.08, -0.66] | 1.72 |
| Stupobot-A | 0.43 [0.27, 0.62] | 5.54 | -1.29 [-2.02, -0.76] | -1.22 [-2.12, -0.42] | 2.00 |

NewtonBot won all 20 rounds and made 3233 of the 3743 kills (about 80 per round on each other
player). No Einsteinbot variant differs from `E-full` beyond noise; the ablation is not
interpretable in this state, because every main-league Einsteinbot reacted to a game state
15-90 s old: the bot's capture timestamps of kills trail the referee's by 0.3 s at the start
of a block, then 12-90 s (**observed**, `E-full` and `E-p15` in blocks 0 and 1). The decisions
waited for the map and fell back almost every time (`map_wait_ms` 500-2200, `fallback=true`
in the log), and the bot fired about 13 shots per minute. `E-oracle` (no estimator) lagged
about 1 s in the oracle league. The cause is the session thread, not the cores: in a
check run with 5 cores per heavy bot (`runs/cores5`, below) the lag still grew to 33 s within
the first round, the session thread ran at 100% of one core while the estimator thread used
about 60% (**observed**, per-thread CPU), and `perf` on the session thread put about 60% of
its time in `TargetingPolicy::choose_with_check`'s per-target closure (51% in the `min_by`
fold at `src/strategy.rs` around line 745, which for every candidate path and every target
scans all `belief.contact_points` with `first_circle_entry` over the whole predicted path)
and about 30% in simulation (`simulation::field`, `simulate_shot_with_players`,
`ResidualCorrection::at`) (**observed**, 1021 samples over 8 s). Contact points accumulate
with every surface contact of every player's shot, and this lobby produces about 2265
finished paths per map (mostly NewtonBot's), so decisions get slower during a map while
events queue in the socket; the decision runs synchronously in the read loop
(`src/client.rs`). Inferred fix direction: bound or index the contact check (spatial grid,
or only contacts near the path), and keep reading events while a decision is computed.

**Oracle league** (10 rounds; the Stupobots dropped out after round 1 of each block):
`appleBot` 20.46 [19.32, 21.76] points/min, `E-oracle` 18.98 [17.16, 20.50], `NewtonBot-O`
14.12 [12.40, 15.96]; Plackett-Luce `E-oracle` +1.55 [+1.16, +2.11], `appleBot` +1.54
[+0.02, +2.49], `NewtonBot-O` -0.25 [-3.71, +1.00]; paired `appleBot` minus `E-oracle` +1.48
[-0.78, +4.50] points/min (sd 4.56). With the true map, Einsteinbot's aiming is on par with
appleBot and better than newton-bot's.

**Variance and rounds needed.** The per-round sd of a paired Einsteinbot-variant difference
was 1.4-2.1 points/min here, at a mean level of about 1.6 points/min. For a 95% interval of
half-width h the count is about (1.96 sd / h)^2: 116-283 rounds for h = 0.25 points/min,
720-1770 for h = 0.1. These numbers describe the lagging bot; once the lag is fixed the
scores, and probably the sd, will be much larger, so re-measure the sd on a short run first
(10 rounds are enough to estimate it to about +-25%). With 2 servers a round costs 2.75 min
of wall time on average (21.8 rounds per hour), so 120 rounds take about 5.5 h.

**Compute check (`runs/cores5`, stopped early by the pause).** Main league, 1 server, 5 cores
per heavy bot, planned 3 rounds; stopped at 02:46 local after 3 round ends (NewtonBot full in
only 2). Einsteinbot variants scored 2.7-6.9 points/min (vs 1.4-2.1 on 2 cores), NewtonBot
45.8; the `E-full` event lag still grew to 33 s within round 1. Indicative only (3 rounds):
more cores help somewhat, they do not remove the lag.

## 8. State and how to resume (2026-11-28, paused by the user)

All processes on jolly are stopped. Data stays in `jolly:~/nw-tournament/runs/`:
`pilot1/` (complete: main-b00..b03, oracle-b00..b01, each with `server.log`, bot logs,
Einsteinbot captures and `block.json`; scorer output in `pilot1/score-main/` and
`pilot1/score-oracle/`), `cores5/` (partial, 3 rounds), `smoke1/` and `smoke2/` (45 s
smoke rounds). The server fork's branch `referee` is committed only in the local clone
`/Users/felix/Coding/NewtonWars-fork` (not pushed; jolly has a copy in
`~/nw-tournament/NewtonWars-fork`).

Left to do, in order:
1. Fix the Einsteinbot session-thread bottleneck (section 7; `src/strategy.rs` contact check,
   synchronous decisions in `src/client.rs`), otherwise the main league measures the lag and
   not the ablated parts. Re-check with `reconstruct.py` and the lag numbers (capture minus
   referee time of matched kills should stay near 1 s).
2. Re-run a 10-round main-league check to re-measure the paired sd, then size the ablation
   run with (1.96 sd / h)^2.
3. Decide whether the ablation lobby should include NewtonBot (it takes about 80% of all kills
   and compresses every other score) or run the variants in a separate lobby with baselines
   and keep NewtonBot for an open league.
4. Push the fork branch after review; then `setup.sh` could clone it instead of the rsync.

## 9. History and strength tournament protocol

The tournament should answer three questions. How strong are current and historical Einsteinbot builds against other capable bots? Which ideas raised strength when they landed? How do flex rules and reduced compute change those results?

### Match formats

| Format | Role | Setup |
|---|---|---|
| Four active players with passive targets | Candidate reference format | Assign two nominal duels within ordinary FFA. Compare two, three, and four passive targets, and match the first nominal duel to standalone games. |
| 1v1 with passive targets | Secondary format for individual strength | Start with two passive targets. Check whether a larger count improves repeatability before expanding this panel. |
| 1v1 without passive targets | Sensitivity check | Use a smaller panel. A spawn or early energy advantage can compound through kills and respawns, so report how often the margin changes across layouts. |
| Open FFA | Multiplayer placement | Start with six active seats, two instances each from three entries, and at least two passive targets. Everyone plays for their own score. Rotate the entries and balance the seats. |

The working hypothesis is that four active players yield more stable strength estimates per host-hour. All four can target each other. The nominal pairs share the same layout, combat and energy economy. Carry both pairs and both seat mirrors together as one layout block. Compare the direct first-pair margin to a standalone duel on the same planet layout and active starting positions.

Passive targets drain input, send keepalives, never send firing commands and respawn under the normal rules. They provide alternate shots and energy from kills. Keep the full referee scores and separate direct-pair, other active, same-side and passive-victim points and kills. Opposing-active points share helps separate pace from performance. Compare each passive count as a distinct game condition because its energy and respawns also affect active combat. Passive debris kills still belong in the referee total.

### Format and duration pilot

1. Use current Einsteinbot, one older Einsteinbot anchor, and the two external candidates in `../NewtonBots`. At planning time the local checkouts were `savo-bot` at `90f07b9` and `Gravitoast` at `1e92d73`. Record the exact revisions and binary hashes when building. Hold the referee, hidden planets, network rules, energy settings, and nominal compute constant.
2. Compare passive counts on the same initial planet layouts and seat assignments. Start with about 12 independent layouts of 300 seconds, with seats mirrored within each layout. Record margins at 60, 120, 180, and 300 seconds. A mirror, repeat, or second capture of a game belongs to the same layout block.
3. Choose the reference count and duration using both precision and discrimination. Compare how accurately early margins predict final margins, how often matches reverse order across layouts, and how well the format separates the anchors per host-hour. Check that the stable format still distinguishes active-opponent strength. If shorter games look competitive on these measures, confirm with actual shorter rounds before changing the reference duration.
4. Use the pilot to choose the smallest worthwhile point difference and the sample size for the main ladder. Freeze the scoring rules, configurations, and fresh evaluation layouts before the confirmatory games.

Recent captures with roughly five to seven minutes between observed boundaries motivate the longer starting duration. Multiple recordings can refer to the same game, and opponent mix, flex settings, penalties, and Low Power Mode can differ. Use those captures to choose pilot conditions. Estimate comparative variance from controlled referee games. [Earlier roster and penalty comparisons](brainstorms/2026-12-03-performance-architecture.md#closed-loop-and-fresh-replay-results)

### Score share and predicted margins

Keep authoritative points, kills, deaths, and the active/passive target split. For standalone duels and the four-active format, test an offline strength rating from each side's share of combined referee points. Anchor a pinned reference build at zero. In the reference format a 100-point rating gap doubles the expected scoring odds, corresponding to two-thirds of the combined points. Fit total scoring pace separately by format and duration. For example, two-thirds of 120 combined points implies a predicted score of 80–40. Keep scoreless matches in pace and draw summaries.

Fit on whole layout blocks and check on held-out layouts and at least one opponent pairing. Allow format-specific calibration and check for persistent matchup effects. Publish the expected point margin, a prediction interval for one fresh match, and an interval for the mean over a stated number of fresh layouts. Report separate ratings if the shared scale consistently mispredicts a format. Keep the existing Plackett–Luce placement leaderboard for open FFA.

### Git history and flex

1. Walk first-parent history and group commits by idea. Use code and design notes to identify the last build before an idea and the first build with the complete, runnable implementation. Keep the commit range and reason for each selection. Skip documentation-only commits as entrants while retaining their evidence in the milestone record.
2. Screen roughly 8–12 milestones spanning estimator, targeting, firing, and wave changes. Give each the same opponent anchors and starting layouts. Compare every milestone to a common reference so that changes in later match schedules cannot move the whole scale.
3. Add before/after points where the coarse curve jumps, reverses, or is too uncertain. Sample within some flat intervals to check for gains that were undone before the next checkpoint. Confirm important differences on fresh layouts. Historical improvements can depend on what was already implemented, so report the observed change on that branch of history. Use targeted ablations on a modern build to measure whether the idea still helps, and test combinations only where there is evidence of an interaction.
4. Measure flex on matched games with the same build and opponents, starting with unrestricted play, the full preset, and each individual rule. Compare historical flex-capable builds only under the same effective rule definitions and activation conditions. Record the exact flags and rule version, points, and qualifying kills wherever they can be independently verified. Prior replay screens estimated opportunities under frozen game state. [Flex rules and replay](usage.md#flex-mode)

### Compute sensitivity and harness checks

- Start with a small compute sweep of the current build, the nearest external anchors, and one older milestone. Compare three candidate budgets, such as one, two, and four pinned logical CPUs per bot, subject to Jolly's CPU topology. Report the exact affinity, explicit thread cap if available, observed CPU use, host load, and server tick pace. Keep competing processes on disjoint CPU sets or run sequentially. Treat Low Power Mode as its own condition.
- Run equal-budget matches to compare entries under a common constraint. In a separate comparison, lower just the focal bot's budget against fixed opponents to measure its own degradation. Report the change in points and rating, plus receive lag and missed or late actions where measured. Keep compute sensitivity out of the reference rating unless the reference budget changes.
- The history runner freezes entrant builds, roles, seats, passive count, seed, duration, energy and bounty settings, flags and compute allocation in its manifest and runtime record. The scorer verifies mirrored planets and spawns, admission, round completion and referee scores. It reports pace, disconnects and availability alongside results.
- Keep the working-strength panel separate from experiments with energy penalties, flex rules, or low power. Archive the manifest, referee logs, and per-layout results so the same panel can be rerun after future changes.

The execution order is format and duration pilot, coarse history ladder, targeted before/after confirmations, then flex and compute follow-ups.

### Running the format pilot

The commands below refer to the original deployments on Jolly. For new deployments, copy the full legacy folder so `history_run.py` has `lanes.py` alongside it.

Use `../NeumannWars/scripts/tournament/legacy/history_plan.py` to freeze 12 layout seeds and both seat orientations. The 104 scheduled games include 72 four-active games across the three passive counts, 24 standalone duels with two passives and eight standalone duels without passives. Each scored game runs 300 seconds with hidden planets at regeneration rate 3. The four-game smoke uses its own seed and runs 75 scored seconds per game.

The reference uses one process per active seat and one physical CPU per active process. Each connection has its own source address and is charged by the normal referee limiter. Einsteinbot's `--clients 2` shares a belief, process CPU allocation and source address under the current shim and uses different targeting angle grids on the two sessions. A shared-estimator comparison would need its own network setup and manifest.

The December 9 smoke passed all four mirrored games on seed 89200 with official score reconciliation, complete remote-limited rosters, passive keepalives and no passive angle commands. All active bots issued angles, and Savo reported model and aim-worker results. The operator pause drained both active games and left two pending. Resume completed the remaining games with the same supervisor. The format pilot uses seeds 89300–89311 and started with two disjoint physical CPU lanes.

On Jolly, the pinned builds, `entrants.json`, generated manifests, `run-smoke` and `run-pilot` are under `~/nw-tournament/history-20261209`. The full supervisor uses tmux session `nw-history-pilot`. From that directory, operate the run with these commands:

```sh
python3 runner/history_run.py status pilot
python3 runner/history_run.py pause pilot
python3 runner/history_run.py resume pilot
python3 runner/history_score.py pilot > pilot-score.json
```

Status shows when each active game began setup, when the referee started its scored
round, and its expected finish in UTC. The estimate appears once scoring starts and
uses the configured round duration. The latest completed game shows its actual
referee finish time, including after the tournament ends.

Pause stops scheduling and drains active games, which can take up to the remainder of a five-minute round plus cleanup. Check that status reaches `paused` or `complete` before suspending Jolly. Resume clears the persistent marker. If the supervisor exited, rerun the same `run-pilot` recipe in tmux to continue with the frozen manifest and build hashes. Completed games stay completed, and interrupted or failed attempts remain visible in availability. Use the drain command for routine interruption.

A drained supervisor can restart with `--extend-cpu-lanes` and an expanded `--cpu-lanes` list. Keep the existing lanes in order and append lanes of the same size on unused physical cores. The runner preserves the previous runtime in `runner-before-N-lanes.json` and verifies that the manifest, binaries, and other runtime settings still match. Each game's result records its own CPU assignment.

With explicit `--allow-smt`, different lanes can use opposite logical siblings of a physical core. The runner still requires unique logical IDs across the tournament and distinct physical cores within each game. The six-game Jolly configuration uses 30 logical CPU slots with one logical CPU per active bot. Output under the earlier physical-only configuration stays attached to its original runtime record. Compare referee pace and availability across the transition when interpreting scores.

### December 9 results and follow-up

The [final pilot scoreboard](tournament-results/2026-12-09-format-pilot-final.csv)
records official points and deaths for all 616 seats in 104 games, including
points the referee awarded to passive debris. All 52 mirrored condition blocks
passed validation across 12 independent layouts. The frozen manifest and
referee logs are under `pilot/` on Jolly. `pilot-score.json` contains the
reconciled scoreboards and checkpoints. Entrants were Einsteinbot `322de14`,
Einsteinbot `da5e74c`, Savo `90f07b9`, and Gravitoast `1e92d73`.
The original manifest SHA-256 is
`0bb1063bb442bab52255af0831c26d0805a940e724b602f29bb9ca98035286fc`.
The reconciled report SHA-256 is
`218240c6afeb00ec7cd6ffe555b2873de2485937c49971edcca39d86732f8740`.

Use four-active FFA with four passives for coarse screening. Keep five-minute
mirrored 1v1 with two passives for confirmation. In the pilot, half of opposing
active points crossed nominal duels. With four passives the first nominal
duel's final share differed from its standalone match by 4.6 percentage points
on average. Shuffling within the same matchup gave 4.8 points. Two additional
passives raised total scoring from 123.1 to 130.6 points/min and lowered
opposing-active scoring from 47.3 to 35.4. Excluding seed 89300, which crossed
scheduling configurations, left those conclusions unchanged. The proposed
100-points-per-doubling scale still needs calibration, with `da5e74c` at zero.

The first ladder tranche uses eight fresh layouts (89400–89407), five-minute
rounds, four passive targets, and one logical CPU per active seat. Each candidate
faces the same field of `da5e74c`, Savo, and Gravitoast. Candidates are
`431216c` (socket responsiveness), `476ab22` (respawn handling), `52ec039`
(opening planet birth ordering), `3e9e392` (initial firing clock),
`9341236` (map wait removed), `2c3dae7` (progressive waves), and `322de14` (current
pilot build). These are historical snapshots with overlapping changes. Use
fresh 1v1s before attributing a difference to one idea.

The compute tranche uses two fresh layouts (89500–89501) for each mirrored
cell, across current–old Einsteinbot, current–Gravitoast, old–Savo, and
Savo–Gravitoast. Symmetric arms allocate 1, 2, or 4 physical cores to each bot.
In unilateral arms, one bot stays at 2 while the other gets 1 or 4. Cores are
assigned with affinity and their SMT siblings are outside other tournament
lanes. The scorer reports active-opponent share, points/min, process CPU
seconds per scored minute, and matched deltas against 2-vs-2. CPU time includes
worker threads in the entrant process and excludes separate child processes.
Treat two layouts per matchup as a screen. Calibrate Caeli Low and High Power
separately before mapping Jolly's CPU budgets onto them.

From `~/nw-tournament/history-20261209` on Jolly:

```sh
python3 campaign/history_run.py status ladder
python3 campaign/history_run.py pause ladder
python3 campaign/history_run.py resume ladder
python3 campaign/history_run.py status compute
python3 campaign/history_run.py pause compute
python3 campaign/history_run.py resume compute
python3 campaign/history_score.py compute
```

Pause both queues before suspending Jolly and wait for each to report
`paused` or `complete`. Pause drains current games before it stops scheduling.
The tmux sessions are `nw-history-ladder-verified` and `nw-history-compute`.
If a supervisor exited, rerun `bash campaign/run-ladder-verified ladder` or
`bash campaign/run compute` inside tmux, then clear the pause marker using
`resume`. During startup, use `ladder-smoke` or `compute-smoke` as the status
target until the main manifest is frozen.

For commit-level follow-up, sample intermediate commits even across a flat
ladder interval. Scores can regress and then recover. First checks are
`032f8e3` → `2c3dae7` for waves, `c9bb255` → `7feab00` for stale aims, and
`d82487e` → `9341236` for the map wait. On one current binary,
`--no-precompute-targets` is the available control for disabling prepared
targeting. That tests the whole prepared path, while the historical pair
isolates the switch to progressive waves. Include same-build repeats on
some layouts to establish the run-to-run noise floor.

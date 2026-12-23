//! Game statistics per capture (one map epoch), inferred from the recorded protocol events the
//! way the VonNeumannWars recorder counts them: kills, deaths, accuracy, shot outcomes, lives,
//! energy and the decision mix of our bots. The server reports neither kills nor scores to bots,
//! so a kill is a player's respawn right after a shot ended at its old position (as
//! `players::PlayerLedger` infers it); unexplained respawns (a new map) are not kills.
//!
//! `light` stats (for the sessions table) read only path endpoints and lengths through SQLite's
//! JSON functions; `detailed` stats also parse every path for its flight distance. Both are
//! cached per capture and invalidated when the capture grows (a live recording).
use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// A shot ending this close to a player's old position killed them (`players::KILL_RADIUS`).
const KILL_RADIUS: f64 = 12.0;
/// A finished shot ending this close to another player's centre hit it even without an observed
/// respawn (player radius 4 plus slack; the end card or a disconnect can hide the respawn).
const HIT_DISTANCE: f64 = PLAYER_RADIUS + 2.0;
/// Upstream `maxSegments`: a path with this many samples stopped at the trace limit.
const TRACE_LIMIT: i64 = 2000;
/// Upstream `debrisSpeed`; debris begins with a random fractional angle.
const DEBRIS_SPEED: f64 = 3.0;
/// Upstream default energy `limit`.
const ENERGY_CAP: f64 = 200.0;

fn is_debris(angle: f64, velocity: f64) -> bool {
    velocity == DEBRIS_SPEED && angle.fract() != 0.0
}

/// What became of a deliberate launch (`shots[*][SHOT_FATE]`, `FATE_KEYS` for the names).
///
/// The fates without an end follow upstream `simulation.c`: each player's 16 shot slots form a
/// ring that every launch, debris included, advances (`currentShot`), so a launch silently ends
/// the shooter's 16th-latest shot (`Evicted`). A killed player's 10 debris particles are
/// launched into the victim's own ring, so dying takes the next 10 slots and ends the oldest of
/// its shots still in flight (`LostOnDeath`): the newest shot outlives one death unless six more
/// launches follow it, and never a second. The end card stops the simulation (`simulate()` runs only while playing) and
/// the next map clears every slot, so shots in flight at the end card, and launches made on it,
/// never end (`EndCard`). A leaving player's shots stop (`Left`); a capture that stopped while
/// shots flew leaves them `InFlight`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fate {
    Hit = 0,
    SelfHit = 1,
    Planet = 2,
    Escaped = 3,
    Limit = 4,
    Evicted = 5,
    LostOnDeath = 6,
    EndCard = 7,
    Left = 8,
    InFlight = 9,
}

pub const FATE_KEYS: [&str; 10] = [
    "hits",
    "self_hits",
    "planet",
    "escaped",
    "limit",
    "evicted",
    "lost_on_death",
    "end_card",
    "left",
    "in_flight",
];

impl Fate {
    fn finished(self) -> bool {
        (self as u8) <= Fate::Limit as u8
    }
}

/// Upstream `numShots`: the shot slots per player.
const SHOT_SLOTS: u64 = 16;
/// Upstream spawn energy, and the default regeneration until measured (energy per second).
const SPAWN_ENERGY: f64 = 20.0;
const DEFAULT_RATE: f64 = 2.5;
/// Energy samples per player kept for the chart (the step grows with the game's length).
const ENERGY_SAMPLES: i64 = 800;

/// Columns of a `shots` row.
const SHOT_COLUMNS: [&str; 11] = [
    "launch_ms",
    // The end, or for a launch without one, when it stopped existing.
    "end_ms",
    "player",
    "velocity",
    "angle",
    "fate",
    "samples",
    "begin_seq",
    "fin_seq",
    "victim",
    "energy_before",
];

#[derive(Default, Clone, Copy)]
struct Bin {
    shots: u32,
    hits: u32,
}

impl Bin {
    fn json(self) -> Value {
        json!({"shots": self.shots, "hits": self.hits})
    }
}

#[derive(Default)]
struct Player {
    name: Option<String>,
    first_ms: Option<i64>,
    last_ms: Option<i64>,
    spawn_ms: Option<i64>,
    shots: u32,
    fates: [u32; 10],
    debris_kills: u32,
    kills: u32,
    deaths: u32,
    self_kills: u32,
    energy_spent: f64,
    energy_before_sum: f64,
    energy_before_n: u32,
    distance: f64,
    lives: Vec<i64>,
    first_kill_ms: Option<i64>,
    streak: u32,
    best_streak: u32,
    quarters: [Bin; 4],
    by_speed: [Bin; 3],
    by_flight: [Bin; 3],
    by_distance: [Bin; 3],
    victims: BTreeMap<u32, u32>,
}

/// One launch (debris included: it advances the shot ring and can kill).
struct Launch {
    player: u32,
    angle: f64,
    velocity: f64,
    debris: bool,
    begin_ms: Option<i64>,
    begin_seq: Option<i64>,
    end_ms: Option<i64>,
    fin_seq: Option<i64>,
    end: Option<(f64, f64)>,
    samples: i64,
    distance: Option<f64>,
    fate: Option<Fate>,
    victim: Option<u32>,
    /// Another player within `HIT_DISTANCE` of the endpoint when the shot ended.
    near_player: bool,
    energy_before: Option<f64>,
    /// When a launch without an end stopped existing (evicted, lost, end card, left).
    gone_ms: Option<i64>,
}

/// One inbound event as the stats need it (no path points unless `detailed`).
struct Row {
    sequence: i64,
    ms: i64,
    bot: Option<String>,
    kind: String,
    player: Option<u32>,
    x: Option<f64>,
    y: Option<f64>,
    angle: Option<f64>,
    velocity: Option<f64>,
    energy: Option<f64>,
    end: Option<(f64, f64)>,
    samples: i64,
    distance: Option<f64>,
}

fn read_rows(connection: &Connection, capture_id: i64, detailed: bool) -> Result<Vec<Row>, String> {
    let mut statement = connection
        .prepare(
            "SELECT sequence, timestamp_unix_ms, bot_name, event_type,
                    json_extract(event_json,'$.event.player_id'),
                    json_extract(event_json,'$.event.x'), json_extract(event_json,'$.event.y'),
                    json_extract(event_json,'$.event.angle'), json_extract(event_json,'$.event.velocity'),
                    json_extract(event_json,'$.event.energy'),
                    CASE WHEN event_type='shot_fin' THEN json_extract(event_json,'$.event.points[#-1].x') END,
                    CASE WHEN event_type='shot_fin' THEN json_extract(event_json,'$.event.points[#-1].y') END,
                    CASE WHEN event_type='shot_fin' THEN json_array_length(event_json,'$.event.points') END,
                    CASE WHEN ?2 AND event_type='shot_fin' THEN json_extract(event_json,'$.event.points') END
             FROM events WHERE capture_id=?1 AND direction='inbound'
               AND event_type IN ('own_id','player_position','player_leave','shot_begin','shot_fin','own_energy','planets')
             ORDER BY sequence",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(params![capture_id, detailed], |row| {
            let end = match (
                row.get::<_, Option<f64>>(10)?,
                row.get::<_, Option<f64>>(11)?,
            ) {
                (Some(x), Some(y)) => Some((x, y)),
                _ => None,
            };
            let distance = row
                .get::<_, Option<String>>(13)?
                .and_then(|text| serde_json::from_str::<Vec<Point>>(&text).ok())
                .map(|points| {
                    points
                        .windows(2)
                        .map(|w| f64::from(w[1].x - w[0].x).hypot(f64::from(w[1].y - w[0].y)))
                        .sum()
                });
            Ok(Row {
                sequence: row.get(0)?,
                ms: row.get(1)?,
                bot: row.get(2)?,
                kind: row.get(3)?,
                player: row.get::<_, Option<i64>>(4)?.map(|id| id as u32),
                x: row.get(5)?,
                y: row.get(6)?,
                angle: row.get(7)?,
                velocity: row.get(8)?,
                energy: row.get(9)?,
                end,
                samples: row.get::<_, Option<i64>>(12)?.unwrap_or(0),
                distance,
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

/// When the end card began: the latest `board_mode` entry our client recorded that no later
/// exit cancelled. `None` when none was recorded.
fn end_card_start(connection: &Connection, capture_id: i64) -> Result<Option<i64>, String> {
    let mut statement = connection
        .prepare(
            "SELECT timestamp_unix_ms, json_extract(data_json,'$.active') FROM diagnostics
             WHERE capture_id=?1 AND kind='board_mode' ORDER BY sequence",
        )
        .map_err(|error| error.to_string())?;
    let mut start = None;
    let rows = statement
        .query_map([capture_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<bool>>(1)?))
        })
        .map_err(|error| error.to_string())?;
    for row in rows {
        match row.map_err(|error| error.to_string())? {
            (ms, Some(true)) => {
                start.get_or_insert(ms);
            }
            (_, _) => start = None,
        }
    }
    Ok(start)
}

/// The regeneration rate our bots measured, from the last decision's ledger (`None` when absent).
fn bot_rate(connection: &Connection, capture_id: i64) -> Result<Option<f64>, String> {
    connection
        .query_row(
            "SELECT json_extract(data_json,'$.bot_state.players.rate_per_s') FROM diagnostics
             WHERE capture_id=?1 AND kind='target_decision' ORDER BY sequence DESC LIMIT 1",
            [capture_id],
            |row| row.get::<_, Option<f64>>(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(|error| error.to_string())
}

/// Per-bot counts of the recorded decisions: shot reasons and wait reasons.
fn decision_mix(connection: &Connection, capture_id: i64) -> Result<Value, String> {
    let mut statement = connection
        .prepare(
            "SELECT bot_name, json_extract(data_json,'$.choice.reason'),
                    json_extract(data_json,'$.decision.wait_reason'), COUNT(*)
             FROM diagnostics WHERE capture_id=?1 AND kind='target_decision' GROUP BY 1,2,3",
        )
        .map_err(|error| error.to_string())?;
    let mut bots: BTreeMap<String, Value> = BTreeMap::new();
    let rows = statement
        .query_map([capture_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    for row in rows {
        let (bot, reason, wait, count) = row.map_err(|error| error.to_string())?;
        let entry = bots
            .entry(bot)
            .or_insert_with(|| json!({"total": 0, "shots": {}, "waits": {}}));
        entry["total"] = json!(entry["total"].as_i64().unwrap_or(0) + count);
        let (group, key) = match reason {
            Some(reason) => ("shots", reason),
            None => ("waits", wait.unwrap_or_else(|| "not_recorded".to_owned())),
        };
        let previous = entry[group][&key].as_i64().unwrap_or(0);
        entry[group][&key] = json!(previous + count);
    }
    Ok(json!(bots))
}

fn median(values: &mut [i64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let n = values.len();
    Some((values[(n - 1) / 2] + values[n / 2]) as f64 / 2.0)
}

/// Energy regeneration per second measured from our bots' reports: the median over pairs of
/// consecutive reports of one player with nothing but regeneration between them (no own launch,
/// finish or respawn, both below the cap). `None` without such a pair.
fn measured_rate(rows: &[Row]) -> Option<f64> {
    let mut last: BTreeMap<u32, (f64, i64, bool)> = BTreeMap::new();
    let mut samples = Vec::new();
    for row in rows {
        let Some(id) = row.player else { continue };
        match row.kind.as_str() {
            "own_energy" => {
                let Some(energy) = row.energy else { continue };
                if let Some((previous, at, false)) = last.get(&id).copied()
                    && row.ms - at >= 500
                    && energy >= previous
                    && energy < ENERGY_CAP - 1.0
                {
                    samples.push((energy - previous) / ((row.ms - at) as f64 / 1000.0));
                }
                last.insert(id, (energy, row.ms, false));
            }
            "shot_begin" | "shot_fin" | "player_position" => {
                if let Some(entry) = last.get_mut(&id) {
                    entry.2 = true;
                }
            }
            _ => {}
        }
    }
    samples.sort_by(f64::total_cmp);
    samples.get(samples.len() / 2).copied()
}

/// Every player's energy, modelled from the upstream rules (spawn 20, a launch costs its
/// velocity, a killer gains half the victim's energy, regeneration clamped at the cap after every
/// step) and reset to the exact value at each of our reports. Unknown until a spawn is seen.
struct Energy {
    rate: f64,
    state: BTreeMap<u32, (f64, i64)>,
    wasted: BTreeMap<u32, f64>,
    capped_ms: BTreeMap<u32, i64>,
    known_ms: BTreeMap<u32, i64>,
    integral: BTreeMap<u32, f64>,
    earned: BTreeMap<u32, f64>,
    samples: usize,
    series: BTreeMap<u32, Vec<Option<f32>>>,
}

impl Energy {
    fn new(rate: f64) -> Self {
        Self {
            rate,
            state: BTreeMap::new(),
            wasted: BTreeMap::new(),
            capped_ms: BTreeMap::new(),
            known_ms: BTreeMap::new(),
            integral: BTreeMap::new(),
            earned: BTreeMap::new(),
            samples: 0,
            series: BTreeMap::new(),
        }
    }

    fn advance(&mut self, id: u32, to: i64) {
        let Some((energy, at)) = self.state.get_mut(&id) else {
            return;
        };
        let dt = to - *at;
        if dt <= 0 {
            return;
        }
        let gain = self.rate * dt as f64 / 1000.0;
        let before = *energy;
        let after = before + gain;
        let mut capped = 0;
        if after > ENERGY_CAP {
            *self.wasted.entry(id).or_default() += after - ENERGY_CAP;
            capped = if before >= ENERGY_CAP || gain <= 0.0 {
                dt
            } else {
                (dt as f64 * (after - ENERGY_CAP) / gain) as i64
            };
        }
        let end = after.min(ENERGY_CAP);
        *self.capped_ms.entry(id).or_default() += capped;
        *self.known_ms.entry(id).or_default() += dt;
        *self.integral.entry(id).or_default() += (before.min(ENERGY_CAP) + end) / 2.0 * dt as f64;
        *energy = end;
        *at = to;
    }

    fn get(&mut self, id: u32, at: i64) -> Option<f64> {
        self.advance(id, at);
        self.state.get(&id).map(|s| s.0)
    }

    fn set(&mut self, id: u32, energy: f64, at: i64) {
        self.advance(id, at);
        self.state.insert(id, (energy, at));
    }

    fn spend(&mut self, id: u32, velocity: f64, at: i64) {
        if let Some(energy) = self.get(id, at) {
            // The server fires only with enough energy: an underestimate is corrected.
            self.state.insert(id, (energy.max(velocity) - velocity, at));
        }
    }

    fn earn(&mut self, id: u32, amount: f64, at: i64) {
        if let Some(energy) = self.get(id, at) {
            self.state.insert(id, (energy + amount, at));
            *self.earned.entry(id).or_default() += amount;
        }
    }

    fn sample(&mut self, at: i64) {
        let ids: Vec<u32> = self
            .state
            .keys()
            .chain(self.series.keys())
            .copied()
            .collect();
        for id in ids {
            let value = self.get(id, at).map(|e| (e * 10.0).round() as f32 / 10.0);
            let series = self.series.entry(id).or_default();
            if series.len() == self.samples + 1 {
                continue;
            }
            series.resize(self.samples, None);
            series.push(value);
        }
        self.samples += 1;
    }
}

/// Computes the statistics of one capture.
pub fn compute(
    connection: &Connection,
    capture_id: i64,
    metadata: &Value,
    detailed: bool,
) -> Result<Value, String> {
    let rows = read_rows(connection, capture_id, detailed)?;
    let world = WorldParameters::default();
    let single_bot = metadata["client_name"]
        .as_str()
        .filter(|names| !names.contains(','))
        .map(str::to_owned);
    // A capture that began at a map boundary saw every player spawn; one that began on connect
    // joined a running map, so other players' energy is unknown until they respawn.
    let joined_running = metadata["map"]["started_by"] == "connect";
    let start_ms = rows.first().map_or(0, |row| row.ms);
    let end_ms = rows.last().map_or(start_ms, |row| row.ms);
    let duration = (end_ms - start_ms).max(1);
    let board_start = end_card_start(connection, capture_id)?.or_else(|| {
        // Before board-mode diagnostics: a map that ended at a boundary had its end card after
        // the last finished shot.
        (metadata["map"]["ended_by"] == "boundary")
            .then(|| {
                rows.iter()
                    .rev()
                    .find(|row| row.kind == "shot_fin")
                    .map(|row| row.ms)
            })
            .flatten()
    });
    let rate = measured_rate(&rows).or(bot_rate(connection, capture_id)?);
    let mut energy = Energy::new(rate.unwrap_or(DEFAULT_RATE));
    let step_ms = ((duration / ENERGY_SAMPLES).max(250) + 249) / 250 * 250;
    let mut next_sample = start_ms;
    let mut players: BTreeMap<u32, Player> = BTreeMap::new();
    let mut positions: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
    let mut launches: Vec<Launch> = Vec::new();
    // Per player: launches counted (the ring position) and the slots in use (ordinal -> launch).
    let mut rings: BTreeMap<u32, (u64, BTreeMap<u64, usize>)> = BTreeMap::new();
    // Finished launches since each player's latest position report (kill candidates).
    let mut recent_fins: Vec<usize> = Vec::new();
    let mut kills: Vec<Value> = Vec::new();
    let mut bots: BTreeMap<String, u32> = BTreeMap::new();
    let mut truth = false;
    let mut last_sequence = 0;
    // Ends every shot in `ring` that has no end yet with `fate`.
    fn end_all(launches: &mut [Launch], ring: &BTreeMap<u64, usize>, fate: Fate, at: i64) {
        for &index in ring.values() {
            if launches[index].fate.is_none() && launches[index].end_ms.is_none() {
                launches[index].fate = Some(fate);
                launches[index].gone_ms = Some(at);
            }
        }
    }
    for row in &rows {
        last_sequence = row.sequence;
        while detailed && next_sample <= row.ms {
            energy.sample(next_sample);
            next_sample += step_ms;
        }
        let bot = row.bot.clone().or_else(|| single_bot.clone());
        match row.kind.as_str() {
            "planets" => {
                truth = true;
                // A new map clears every slot after the end card.
                for (_, ring) in rings.values() {
                    end_all(
                        &mut launches,
                        ring,
                        Fate::EndCard,
                        board_start.unwrap_or(row.ms),
                    );
                }
                rings.clear();
            }
            "own_id" => {
                if let (Some(bot), Some(id)) = (bot, row.player) {
                    bots.insert(bot.clone(), id);
                    players.entry(id).or_default().name = Some(bot);
                }
            }
            "own_energy" => {
                if let (Some(id), Some(value)) = (row.player, row.energy) {
                    energy.set(id, value, row.ms);
                }
            }
            "player_position" => {
                let (Some(id), Some(x), Some(y)) = (row.player, row.x, row.y) else {
                    continue;
                };
                let player = players.entry(id).or_default();
                player.first_ms.get_or_insert(row.ms);
                player.last_ms = Some(row.ms);
                let old = positions.insert(id, (x, y));
                let Some(old) = old.filter(|old| (old.0 - x).hypot(old.1 - y) > 0.5) else {
                    if old.is_none() {
                        player.spawn_ms.get_or_insert(row.ms);
                        // Joining a running map lists the players already there: energy unknown.
                        if !joined_running || row.ms - start_ms > 2000 {
                            energy.set(id, SPAWN_ENERGY, row.ms);
                        }
                    }
                    continue;
                };
                // A respawn: the latest finished shot ending at the old position killed them.
                let killer = recent_fins.iter().rev().copied().find(|&index| {
                    launches[index]
                        .end
                        .is_some_and(|end| (end.0 - old.0).hypot(end.1 - old.1) <= KILL_RADIUS)
                });
                recent_fins.retain(|&index| launches[index].player != id);
                let Some(index) = killer else {
                    // A new map without a disclosed planet list: a fresh life and a cleared ring.
                    player.spawn_ms = Some(row.ms);
                    if let Some((_, ring)) = rings.remove(&id) {
                        end_all(
                            &mut launches,
                            &ring,
                            Fate::EndCard,
                            board_start.unwrap_or(row.ms),
                        );
                    }
                    energy.set(id, SPAWN_ENERGY, row.ms);
                    continue;
                };
                recent_fins.retain(|&other| other != index);
                let shot = &mut launches[index];
                let shooter = shot.player;
                shot.victim = Some(id);
                if !shot.debris {
                    shot.fate = Some(if shooter == id {
                        Fate::SelfHit
                    } else {
                        Fate::Hit
                    });
                }
                let (fin_sequence, debris) = (shot.fin_seq, shot.debris);
                let launched = shot.begin_ms.map(|ms| ms - start_ms);
                let victim = players.entry(id).or_default();
                victim.deaths += 1;
                victim.streak = 0;
                if let Some(spawn) = victim.spawn_ms.replace(row.ms) {
                    victim.lives.push(row.ms - spawn);
                }
                let victim_energy = energy.get(id, row.ms);
                energy.set(id, SPAWN_ENERGY, row.ms);
                let killer = players.entry(shooter).or_default();
                if shooter == id {
                    killer.self_kills += 1;
                } else {
                    killer.kills += 1;
                    killer.debris_kills += u32::from(debris);
                    killer.first_kill_ms.get_or_insert(row.ms - start_ms);
                    killer.streak += 1;
                    killer.best_streak = killer.best_streak.max(killer.streak);
                    *killer.victims.entry(id).or_default() += 1;
                    match victim_energy {
                        Some(value) => energy.earn(shooter, value / 2.0, row.ms),
                        // Unknown victim energy: the killer's energy is unknown too.
                        None => {
                            energy.state.remove(&shooter);
                        }
                    }
                }
                kills.push(json!([
                    row.ms - start_ms,
                    shooter,
                    id,
                    u8::from(debris),
                    fin_sequence,
                    launched
                ]));
            }
            "player_leave" => {
                if let Some(id) = row.player {
                    positions.remove(&id);
                    players.entry(id).or_default().last_ms = Some(row.ms);
                    if let Some((_, ring)) = rings.remove(&id) {
                        end_all(&mut launches, &ring, Fate::Left, row.ms);
                    }
                    energy.state.remove(&id);
                }
            }
            "shot_begin" => {
                let (Some(id), Some(angle), Some(velocity)) = (row.player, row.angle, row.velocity)
                else {
                    continue;
                };
                let debris = is_debris(angle, velocity);
                let index = launches.len();
                let (count, slots) = rings.entry(id).or_default();
                *count += 1;
                if let Some(old) = count
                    .checked_sub(SHOT_SLOTS)
                    .and_then(|ordinal| slots.remove(&ordinal))
                    && launches[old].end_ms.is_none()
                    && launches[old].fate.is_none()
                {
                    launches[old].fate = Some(if debris {
                        Fate::LostOnDeath
                    } else {
                        Fate::Evicted
                    });
                    launches[old].gone_ms = Some(row.ms);
                }
                slots.insert(*count, index);
                let energy_before = (!debris).then(|| energy.get(id, row.ms)).flatten();
                if !debris {
                    let player = players.entry(id).or_default();
                    player.shots += 1;
                    player.energy_spent += velocity;
                    player.last_ms = Some(row.ms);
                    if let Some(value) = energy_before {
                        player.energy_before_sum += value;
                        player.energy_before_n += 1;
                    }
                    energy.spend(id, velocity, row.ms);
                }
                launches.push(Launch {
                    player: id,
                    angle,
                    velocity,
                    debris,
                    begin_ms: Some(row.ms),
                    begin_seq: Some(row.sequence),
                    end_ms: None,
                    fin_seq: None,
                    end: None,
                    samples: 0,
                    distance: None,
                    fate: None,
                    victim: None,
                    near_player: false,
                    energy_before,
                    gone_ms: None,
                });
            }
            "shot_fin" => {
                let (Some(id), Some(angle), Some(velocity)) = (row.player, row.angle, row.velocity)
                else {
                    continue;
                };
                let debris = is_debris(angle, velocity);
                // The oldest slot in use with this shot's velocity and angle.
                let slot = rings.get(&id).and_then(|(_, slots)| {
                    slots
                        .iter()
                        .find(|(_, index)| {
                            let l = &launches[**index];
                            l.end_ms.is_none() && l.angle == angle && l.velocity == velocity
                        })
                        .map(|(ordinal, index)| (*ordinal, *index))
                });
                let index = match slot {
                    Some((ordinal, index)) => {
                        rings.get_mut(&id).map(|(_, slots)| slots.remove(&ordinal));
                        index
                    }
                    None => {
                        // Begun before the capture started.
                        players.entry(id).or_default().shots += u32::from(!debris);
                        launches.push(Launch {
                            player: id,
                            angle,
                            velocity,
                            debris,
                            begin_ms: None,
                            begin_seq: None,
                            end_ms: None,
                            fin_seq: None,
                            end: None,
                            samples: 0,
                            distance: None,
                            fate: None,
                            victim: None,
                            near_player: false,
                            energy_before: None,
                            gone_ms: None,
                        });
                        launches.len() - 1
                    }
                };
                let shot = &mut launches[index];
                shot.end_ms = Some(row.ms);
                shot.fin_seq = Some(row.sequence);
                shot.end = row.end;
                shot.samples = row.samples;
                shot.distance = row.distance;
                shot.near_player = row.end.is_some_and(|(x, y)| {
                    positions
                        .iter()
                        .any(|(other, p)| *other != id && (p.0 - x).hypot(p.1 - y) <= HIT_DISTANCE)
                });
                recent_fins.push(index);
                // Hits are decided by the victim's respawn; keep the window short.
                if recent_fins.len() > 64 {
                    recent_fins.remove(0);
                }
            }
            _ => {}
        }
    }
    if detailed {
        while next_sample <= end_ms {
            energy.sample(next_sample);
            next_sample += step_ms;
        }
    }
    let unended = if board_start.is_some() {
        Fate::EndCard
    } else {
        Fate::InFlight
    };
    for shot in launches.iter_mut().filter(|s| s.fate.is_none()) {
        if shot.end_ms.is_none() {
            shot.fate = Some(unended);
            shot.gone_ms = Some(board_start.unwrap_or(end_ms));
            continue;
        }
        let Some((x, y)) = shot.end else {
            shot.fate = Some(Fate::Planet);
            continue;
        };
        shot.fate = Some(if shot.near_player {
            Fate::Hit
        } else if x <= -world.margin + 30.0
            || y <= -world.margin + 30.0
            || x >= world.battlefield_width + world.margin - 30.0
            || y >= world.battlefield_height + world.margin - 30.0
        {
            Fate::Escaped
        } else if shot.samples >= TRACE_LIMIT {
            Fate::Limit
        } else {
            Fate::Planet
        });
    }
    let mut shots = Vec::new();
    for shot in launches.iter().filter(|s| !s.debris) {
        let fate = shot.fate.unwrap_or(Fate::InFlight);
        let player = players.entry(shot.player).or_default();
        player.fates[fate as usize] += 1;
        if let Some(distance) = shot.distance {
            player.distance += distance;
        }
        let launch = shot
            .begin_ms
            .or_else(|| shot.end_ms.map(|end| end - shot.samples * 1000 / 60))
            .unwrap_or(start_ms);
        let hit = u32::from(fate == Fate::Hit);
        let quarter = (((launch - start_ms) * 4 / duration).clamp(0, 3)) as usize;
        let speed = [10.0, 20.0].partition_point(|&n| n <= shot.velocity);
        for bin in [&mut player.quarters[quarter], &mut player.by_speed[speed]] {
            bin.shots += 1;
            bin.hits += hit;
        }
        if fate.finished() {
            let flight = [100, 300].partition_point(|&n| n <= shot.samples);
            player.by_flight[flight].shots += 1;
            player.by_flight[flight].hits += hit;
            if let Some(d) = shot.distance {
                let bin = &mut player.by_distance[[500.0, 1500.0].partition_point(|&n| n <= d)];
                bin.shots += 1;
                bin.hits += hit;
            }
        }
        if detailed {
            shots.push(json!([
                launch - start_ms,
                shot.end_ms.or(shot.gone_ms).map(|end| end - start_ms),
                shot.player,
                shot.velocity,
                shot.angle,
                fate as u8,
                shot.samples,
                shot.begin_seq,
                shot.fin_seq,
                shot.victim,
                shot.energy_before.map(|e| (e * 10.0).round() / 10.0),
            ]));
        }
    }
    shots.sort_by(|a, b| a[0].as_i64().cmp(&b[0].as_i64()));
    let players_json = players
        .iter_mut()
        .map(|(id, p)| {
            let present_ms = match p.first_ms {
                Some(first) => {
                    let last = if positions.contains_key(id) {
                        end_ms
                    } else {
                        p.last_ms.unwrap_or(end_ms)
                    };
                    (last - first).max(1)
                }
                None => duration,
            };
            let per_min = |n: u32| f64::from(n) * 60_000.0 / present_ms as f64;
            let mean_life = (!p.lives.is_empty())
                .then(|| p.lives.iter().sum::<i64>() as f64 / p.lives.len() as f64);
            let finished: u32 = p.fates[..=Fate::Limit as usize].iter().sum();
            let hits = p.fates[Fate::Hit as usize];
            let known = energy.known_ms.get(id).copied().unwrap_or(0);
            let mut out = json!({
                "id": id,
                "name": p.name,
                "ours": p.name.is_some(),
                "present_ms": present_ms,
                "first_ms": p.first_ms.map(|ms| ms - start_ms),
                "shots": p.shots,
                "finished": finished,
                "no_end": p.shots.saturating_sub(finished),
                "kills": p.kills,
                "debris_kills": p.debris_kills,
                "deaths": p.deaths,
                "self_kills": p.self_kills,
                "kills_per_min": per_min(p.kills),
                "deaths_per_min": per_min(p.deaths),
                "accuracy": (p.shots > 0).then(|| f64::from(hits) / f64::from(p.shots)),
                "finished_accuracy": (finished > 0).then(|| f64::from(hits) / f64::from(finished)),
                "energy_spent": p.energy_spent,
                "energy_wasted": energy.wasted.get(id).copied().unwrap_or(0.0),
                "energy_earned": energy.earned.get(id).copied().unwrap_or(0.0),
                "energy_mean": (known > 0).then(|| energy.integral.get(id).copied().unwrap_or(0.0) / known as f64),
                "cap_share": (known > 0).then(|| energy.capped_ms.get(id).copied().unwrap_or(0) as f64 / known as f64),
                "energy_known_ms": known,
                "energy_at_launch": (p.energy_before_n > 0).then(|| p.energy_before_sum / f64::from(p.energy_before_n)),
                "mean_velocity": (p.shots > 0).then(|| p.energy_spent / f64::from(p.shots)),
                "distance": detailed.then_some(p.distance),
                "mean_life_ms": mean_life,
                "median_life_ms": median(&mut p.lives),
                "first_kill_ms": p.first_kill_ms,
                "best_streak": p.best_streak,
                "quarters": p.quarters.map(Bin::json),
                "by_speed": p.by_speed.map(Bin::json),
                "by_flight": p.by_flight.map(Bin::json),
                "by_distance": detailed.then(|| p.by_distance.map(Bin::json)),
                "victims": p.victims.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            });
            for (key, count) in FATE_KEYS.iter().zip(p.fates) {
                out[*key] = json!(count);
            }
            out
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "capture_id": capture_id,
        "detailed": detailed,
        "started_at_unix_ms": start_ms,
        "duration_ms": end_ms - start_ms,
        "last_sequence": last_sequence,
        "truth": truth,
        "end_card_ms": board_start.map(|ms| ms - start_ms),
        "bots": bots,
        "players": players_json,
        "kills": kills,
        "fates": FATE_KEYS,
        "shot_columns": SHOT_COLUMNS,
        "shots": detailed.then_some(shots),
        "energy": {
            "rate": energy.rate,
            "rate_source": if rate.is_some() { "measured" } else { "default" },
            "cap": ENERGY_CAP,
            "step_ms": step_ms,
            "series": detailed.then(|| energy.series.iter().map(|(id, s)| (id.to_string(), json!(s))).collect::<serde_json::Map<_, _>>()),
        },
        "decisions": decision_mix(connection, capture_id)?,
    }))
}

type Cache = Mutex<HashMap<(PathBuf, i64, bool), (i64, Value)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The highest sequence recorded for a capture: the cache key of everything derived from it.
pub fn last_sequence(connection: &Connection, capture_id: i64) -> Result<i64, String> {
    connection
        .query_row(
            "SELECT COALESCE(MAX(sequence), -1) FROM events WHERE capture_id=?1",
            [capture_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())
}

/// Cached `compute`. A light request is answered from the detailed cache when that is fresh.
pub fn cached(
    path: &PathBuf,
    connection: &Connection,
    capture_id: i64,
    metadata: &Value,
    detailed: bool,
) -> Result<Value, String> {
    let last = last_sequence(connection, capture_id)?;
    {
        let cache = cache().lock().map_err(|_| "cache poisoned")?;
        for want in [true, detailed] {
            if let Some((seen, value)) = cache.get(&(path.clone(), capture_id, want))
                && *seen == last
            {
                return Ok(value.clone());
            }
        }
    }
    let value = compute(connection, capture_id, metadata, detailed)?;
    cache()
        .lock()
        .map_err(|_| "cache poisoned")?
        .insert((path.clone(), capture_id, detailed), (last, value.clone()));
    Ok(value)
}

/// `GET /api/game-stats?id=`: detailed statistics of one capture.
pub fn game_stats_request(
    path: &PathBuf,
    parameters: &BTreeMap<&str, &str>,
) -> Result<Value, String> {
    let capture_id = required_id(parameters, "id")?;
    let connection = open_database(path)?;
    let metadata: String = connection
        .query_row(
            "SELECT metadata_json FROM captures WHERE id=?1",
            [capture_id],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    let metadata: Value = serde_json::from_str(&metadata).unwrap_or(Value::Null);
    let mut stats = cached(path, &connection, capture_id, &metadata, true)?;
    stats["metadata"] = metadata;
    Ok(stats)
}

/// Whether a player aims: it hits with at least a tenth of its shots. Dummies firing at random stay
/// near 1 %, aiming bots above 30 %.
fn aims(player: &Value) -> bool {
    let (shots, hits) = (
        player["shots"].as_f64().unwrap_or(0.0),
        player["hits"].as_f64().unwrap_or(0.0),
    );
    shots >= 5.0 && hits >= 0.1 * shots
}

/// The team summary of light stats for the sessions table: our bots' kills, deaths, shots and
/// hits, and the best opponent's kill rate.
pub fn summary(stats: &Value) -> Value {
    let players = stats["players"].as_array().cloned().unwrap_or_default();
    let ours: Vec<&Value> = players.iter().filter(|p| p["ours"] == true).collect();
    let sum = |list: &[&Value], key: &str| list.iter().filter_map(|p| p[key].as_f64()).sum::<f64>();
    let minutes = stats["duration_ms"].as_f64().unwrap_or(0.0) / 60_000.0;
    let (kills, deaths, launched, hits) = (
        sum(&ours, "kills"),
        sum(&ours, "deaths"),
        sum(&ours, "shots"),
        sum(&ours, "hits"),
    );
    let opponents: Vec<&Value> = players
        .iter()
        .filter(|p| p["ours"] != true && p["shots"].as_u64().unwrap_or(0) > 0)
        .collect();
    // Who else was in the game: rivals that aim, and targets that never fire or fire at random.
    let (rivals, others): (Vec<&Value>, Vec<&Value>) = players
        .iter()
        .filter(|p| p["ours"] != true)
        .partition(|p| aims(p));
    let targets = others
        .iter()
        .filter(|p| ["shots", "deaths"].iter().any(|k| p[*k].as_u64() > Some(0)))
        .count();
    let best_opponent = opponents
        .iter()
        .filter_map(|p| p["kills_per_min"].as_f64())
        .fold(None, |best: Option<f64>, v| {
            Some(best.map_or(v, |b| b.max(v)))
        });
    let known = sum(&ours, "energy_known_ms");
    let cap_share = (known > 0.0).then(|| {
        ours.iter()
            .filter_map(|p| Some(p["cap_share"].as_f64()? * p["energy_known_ms"].as_f64()?))
            .sum::<f64>()
            / known
    });
    json!({
        "duration_ms": stats["duration_ms"],
        "bots": ours.len(),
        "opponents": opponents.len(),
        "energy_rate": (stats["energy"]["rate_source"] == "measured")
            .then(|| stats["energy"]["rate"].clone()),
        "aiming": ours.iter().filter(|p| aims(p)).count(),
        "rivals": rivals.len(),
        "targets": targets,
        "rival_kills": sum(&rivals, "kills") + 0.0,
        "kills": kills,
        "deaths": deaths,
        "shots": sum(&ours, "shots"),
        "all_shots": players.iter().filter_map(|p| p["shots"].as_f64()).sum::<f64>(),
        "hits": hits,
        "accuracy": (launched > 0.0).then(|| hits / launched),
        "kills_per_min": (minutes > 0.0 && !ours.is_empty()).then(|| kills / minutes),
        "kills_per_min_per_bot": (minutes > 0.0 && !ours.is_empty()).then(|| kills / minutes / ours.len() as f64),
        "best_opponent_kills_per_min": best_opponent,
        "opponent_kills": sum(&opponents, "kills") + 0.0,
        "lost_on_death": sum(&ours, "lost_on_death"),
        "evicted": sum(&ours, "evicted"),
        "end_card": sum(&ours, "end_card"),
        "no_end": sum(&ours, "no_end"),
        "energy_wasted": sum(&ours, "energy_wasted"),
        "cap_share": cap_share,
        "names": players.iter().filter(|p| p["ours"] == true).filter_map(|p| p["name"].as_str()).collect::<Vec<_>>(),
        "truth": stats["truth"],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(events: &[(&str, Option<&str>, Value)]) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE events (capture_id INTEGER, sequence INTEGER, timestamp_unix_ms INTEGER,
                   bot_name TEXT, direction TEXT, event_type TEXT, event_json TEXT);
                 CREATE TABLE diagnostics (capture_id INTEGER, sequence INTEGER, timestamp_unix_ms INTEGER,
                   bot_name TEXT, kind TEXT, data_json TEXT);",
            )
            .unwrap();
        for (i, (kind, bot, event)) in events.iter().enumerate() {
            connection
                .execute(
                    "INSERT INTO events VALUES (1, ?1, ?2, ?3, 'inbound', ?4, ?5)",
                    params![
                        i as i64,
                        1000 * i as i64,
                        bot,
                        kind,
                        json!({"direction": "inbound", "event": event}).to_string()
                    ],
                )
                .unwrap();
        }
        connection
    }

    #[test]
    fn kills_come_from_respawns_after_a_shot_ended_at_the_victim() {
        let pos = |id: u32, x: f64, y: f64| {
            (
                "player_position",
                None,
                json!({"type": "player_position", "player_id": id, "x": x, "y": y}),
            )
        };
        let connection = store(&[
            (
                "own_id",
                Some("Einstein"),
                json!({"type": "own_id", "player_id": 0}),
            ),
            pos(0, 100.0, 100.0),
            pos(1, 500.0, 100.0),
            (
                "shot_begin",
                None,
                json!({"type": "shot_begin", "player_id": 0, "angle": 0.0, "velocity": 12.0}),
            ),
            (
                "shot_begin",
                None,
                json!({"type": "shot_begin", "player_id": 1, "angle": 90.0, "velocity": 8.0}),
            ),
            (
                "shot_fin",
                None,
                json!({"type": "shot_fin", "player_id": 0, "angle": 0.0, "velocity": 12.0,
                "points": [{"x": 100.0, "y": 100.0}, {"x": 499.0, "y": 101.0}]}),
            ),
            pos(1, 900.0, 600.0),
            (
                "shot_fin",
                None,
                json!({"type": "shot_fin", "player_id": 1, "angle": 90.0, "velocity": 8.0,
                "points": [{"x": 500.0, "y": 100.0}, {"x": 520.0, "y": 300.0}]}),
            ),
            (
                "own_energy",
                Some("Einstein"),
                json!({"type": "own_energy", "player_id": 0, "energy": 30.0}),
            ),
        ]);
        let stats = compute(&connection, 1, &json!({"client_name": "Einstein"}), true).unwrap();
        let players = stats["players"].as_array().unwrap();
        let (us, them) = (&players[0], &players[1]);
        assert_eq!(us["name"], "Einstein");
        assert_eq!(
            (us["kills"].as_u64(), us["hits"].as_u64()),
            (Some(1), Some(1))
        );
        assert_eq!(them["deaths"], 1);
        assert_eq!(
            (them["kills"].as_u64(), them["planet"].as_u64()),
            (Some(0), Some(1))
        );
        assert_eq!(us["victims"]["1"], 1);
        assert_eq!(stats["kills"][0][1], 0);
        assert!((us["distance"].as_f64().unwrap() - 399.0f64.hypot(1.0)).abs() < 1e-3);
        let light = compute(&connection, 1, &json!({"client_name": "Einstein"}), false).unwrap();
        assert_eq!(light["players"][0]["kills"], 1);
        assert!(light["shots"].is_null() && light["players"][0]["distance"].is_null());
        let team = summary(&light);
        assert_eq!(
            (team["kills"].as_f64(), team["bots"].as_u64()),
            (Some(1.0), Some(1))
        );
    }

    #[test]
    fn a_game_counts_aiming_rivals_apart_from_dummies_and_idle_players() {
        let player = |ours: bool, shots: u64, hits: u64, deaths: u64| json!({"ours": ours, "shots": shots, "hits": hits, "deaths": deaths, "kills": hits});
        let team = summary(&json!({"duration_ms": 60_000, "players": [
            player(true, 80, 40, 20),
            player(false, 30, 20, 9), // aims
            player(false, 77, 2, 28), // a dummy
            player(false, 0, 0, 12),  // never fires
            player(false, 0, 0, 0),   // only watched
        ]}));
        assert_eq!(
            ["bots", "aiming", "rivals", "targets"].map(|k| team[k].as_u64().unwrap()),
            [1, 1, 1, 2]
        );
        assert_eq!(team["rival_kills"].as_f64(), Some(20.0));
    }

    #[test]
    fn launches_without_an_end_are_evicted_lost_on_death_or_stopped_by_the_end_card() {
        let begin = |id: u32, angle: f64, velocity: f64| {
            (
                "shot_begin",
                None,
                json!({"type": "shot_begin", "player_id": id, "angle": angle, "velocity": velocity}),
            )
        };
        let pos = |id: u32, x: f64, y: f64| {
            (
                "player_position",
                None,
                json!({"type": "player_position", "player_id": id, "x": x, "y": y}),
            )
        };
        let mut events = vec![pos(0, 100.0, 100.0), pos(1, 900.0, 900.0)];
        // Player 0: 17 launches, the 17th takes the 1st one's slot.
        for k in 0..17 {
            events.push(begin(0, f64::from(k), 5.0));
        }
        // Player 1: two shots, then killed by player 0's 17th shot; its debris overwrites them.
        events.push(begin(1, 10.0, 6.0));
        events.push(begin(1, 20.0, 6.0));
        for k in 0..14 {
            events.push(begin(1, 30.0 + f64::from(k), 7.0));
        }
        events.push((
            "shot_fin",
            None,
            json!({"type": "shot_fin", "player_id": 0, "angle": 16.0, "velocity": 5.0,
                "points": [{"x": 100.0, "y": 100.0}, {"x": 900.0, "y": 900.0}]}),
        ));
        for k in 0..10 {
            events.push(begin(1, 0.5 + f64::from(k), 3.0));
        }
        events.push(pos(1, 300.0, 300.0));
        let connection = store(&events);
        let stats = compute(
            &connection,
            1,
            &json!({"map": {"ended_by": "boundary"}}),
            true,
        )
        .unwrap();
        let (p0, p1) = (&stats["players"][0], &stats["players"][1]);
        assert_eq!(p0["evicted"], 1);
        assert_eq!(p0["hits"], 1);
        // 16 shots left without an end on 0; 15 still flew when the end card began.
        assert_eq!(p0["end_card"], 15);
        assert_eq!(p1["lost_on_death"], 10);
        assert_eq!(p1["end_card"], 6);
        assert_eq!(p1["deaths"], 1);
        let fates = stats["shots"].as_array().unwrap();
        assert_eq!(fates.len(), 33);
    }

    #[test]
    fn debris_is_free_and_a_move_without_a_shot_is_no_death() {
        assert!(is_debris(12.345, 3.0) && !is_debris(12.0, 3.0) && !is_debris(12.5, 4.0));
        let connection = store(&[
            (
                "player_position",
                None,
                json!({"type": "player_position", "player_id": 2, "x": 1.0, "y": 1.0}),
            ),
            (
                "player_position",
                None,
                json!({"type": "player_position", "player_id": 2, "x": 300.0, "y": 300.0}),
            ),
            (
                "shot_begin",
                None,
                json!({"type": "shot_begin", "player_id": 2, "angle": 33.25, "velocity": 3.0}),
            ),
        ]);
        let stats = compute(&connection, 1, &Value::Null, false).unwrap();
        let p = &stats["players"][0];
        assert_eq!(
            (p["deaths"].as_u64(), p["shots"].as_u64()),
            (Some(0), Some(0))
        );
    }
}

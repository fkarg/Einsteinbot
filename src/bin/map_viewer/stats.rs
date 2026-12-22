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
/// Energy samples kept per bot for the chart.
const ENERGY_POINTS: usize = 600;

fn is_debris(angle: f64, velocity: f64) -> bool {
    velocity == DEBRIS_SPEED && angle.fract() != 0.0
}

/// Shot outcome codes in `shots` rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Hit = 0,
    SelfHit = 1,
    Planet = 2,
    Escaped = 3,
    Limit = 4,
}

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
    finished: u32,
    hits: u32,
    self_hits: u32,
    planet: u32,
    escaped: u32,
    limit: u32,
    debris_kills: u32,
    kills: u32,
    deaths: u32,
    self_kills: u32,
    energy_spent: f64,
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

struct Flight {
    player: u32,
    angle: f64,
    velocity: f64,
    begin_ms: i64,
}

struct Fin {
    sequence: i64,
    player: u32,
    begin_ms: Option<i64>,
    end_ms: i64,
    velocity: f64,
    debris: bool,
    end: Option<(f64, f64)>,
    samples: i64,
    distance: Option<f64>,
    outcome: Option<Outcome>,
    victim: Option<u32>,
    /// Another player within `HIT_DISTANCE` of the endpoint when the shot ended.
    near_player: bool,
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
    let start_ms = rows.first().map_or(0, |row| row.ms);
    let end_ms = rows.last().map_or(start_ms, |row| row.ms);
    let duration = (end_ms - start_ms).max(1);
    let mut players: BTreeMap<u32, Player> = BTreeMap::new();
    let mut positions: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
    let mut flights: Vec<Flight> = Vec::new();
    let mut fins: Vec<Fin> = Vec::new();
    // Index into `fins` of the finished shots since each player's latest position report.
    let mut recent_fins: Vec<usize> = Vec::new();
    let mut kills: Vec<Value> = Vec::new();
    let mut bots: BTreeMap<String, u32> = BTreeMap::new();
    let mut energy: BTreeMap<String, Vec<(i64, f64)>> = BTreeMap::new();
    let mut truth = false;
    let mut last_sequence = 0;
    for row in &rows {
        last_sequence = row.sequence;
        let bot = row.bot.clone().or_else(|| single_bot.clone());
        match row.kind.as_str() {
            "planets" => truth = true,
            "own_id" => {
                if let (Some(bot), Some(id)) = (bot, row.player) {
                    bots.insert(bot.clone(), id);
                    players.entry(id).or_default().name = Some(bot);
                }
            }
            "own_energy" => {
                if let (Some(bot), Some(value)) = (bot, row.energy) {
                    energy
                        .entry(bot)
                        .or_default()
                        .push((row.ms - start_ms, value));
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
                    player.spawn_ms.get_or_insert(row.ms);
                    continue;
                };
                // A respawn: the latest finished shot ending at the old position killed them.
                let killer = recent_fins.iter().rev().copied().find(|&index| {
                    fins[index]
                        .end
                        .is_some_and(|end| (end.0 - old.0).hypot(end.1 - old.1) <= KILL_RADIUS)
                });
                recent_fins.retain(|&index| fins[index].player != id);
                let Some(index) = killer else {
                    // A new map or a reposition without a kill: a fresh life, not a death.
                    player.spawn_ms = Some(row.ms);
                    continue;
                };
                recent_fins.retain(|&other| other != index);
                let fin = &mut fins[index];
                let shooter = fin.player;
                fin.victim = Some(id);
                if !fin.debris {
                    fin.outcome = Some(if shooter == id {
                        Outcome::SelfHit
                    } else {
                        Outcome::Hit
                    });
                }
                let fin_sequence = fin.sequence;
                let debris = fin.debris;
                let victim = players.entry(id).or_default();
                victim.deaths += 1;
                victim.streak = 0;
                if let Some(spawn) = victim.spawn_ms.replace(row.ms) {
                    victim.lives.push(row.ms - spawn);
                }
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
                }
                kills.push(json!([
                    row.ms - start_ms,
                    shooter,
                    id,
                    u8::from(debris),
                    fin_sequence
                ]));
            }
            "player_leave" => {
                if let Some(id) = row.player {
                    positions.remove(&id);
                    players.entry(id).or_default().last_ms = Some(row.ms);
                }
            }
            "shot_begin" => {
                let (Some(id), Some(angle), Some(velocity)) = (row.player, row.angle, row.velocity)
                else {
                    continue;
                };
                if is_debris(angle, velocity) {
                    continue;
                }
                let player = players.entry(id).or_default();
                player.shots += 1;
                player.energy_spent += velocity;
                player.last_ms = Some(row.ms);
                flights.push(Flight {
                    player: id,
                    angle,
                    velocity,
                    begin_ms: row.ms,
                });
            }
            "shot_fin" => {
                let (Some(id), Some(angle), Some(velocity)) = (row.player, row.angle, row.velocity)
                else {
                    continue;
                };
                let debris = is_debris(angle, velocity);
                let begin_ms = (!debris)
                    .then(|| {
                        flights.iter().position(|f| {
                            f.player == id && f.angle == angle && f.velocity == velocity
                        })
                    })
                    .flatten()
                    .map(|index| flights.remove(index).begin_ms);
                fins.push(Fin {
                    sequence: row.sequence,
                    player: id,
                    begin_ms,
                    end_ms: row.ms,
                    velocity,
                    debris,
                    end: row.end,
                    samples: row.samples,
                    distance: row.distance,
                    outcome: None,
                    victim: None,
                    near_player: row.end.is_some_and(|(x, y)| {
                        positions.iter().any(|(other, p)| {
                            *other != id && (p.0 - x).hypot(p.1 - y) <= HIT_DISTANCE
                        })
                    }),
                });
                recent_fins.push(fins.len() - 1);
                // Hits are decided by the victim's respawn; keep the window short.
                if recent_fins.len() > 64 {
                    recent_fins.remove(0);
                }
            }
            _ => {}
        }
    }
    // Shots without an observed respawn: classify the endpoint.
    for fin in fins
        .iter_mut()
        .filter(|fin| fin.outcome.is_none() && !fin.debris)
    {
        let Some((x, y)) = fin.end else {
            fin.outcome = Some(Outcome::Planet);
            continue;
        };
        fin.outcome = Some(if fin.near_player {
            Outcome::Hit
        } else if x <= -world.margin + 30.0
            || y <= -world.margin + 30.0
            || x >= world.battlefield_width + world.margin - 30.0
            || y >= world.battlefield_height + world.margin - 30.0
        {
            Outcome::Escaped
        } else if fin.samples >= TRACE_LIMIT {
            Outcome::Limit
        } else {
            Outcome::Planet
        });
    }
    let mut shots = Vec::new();
    for fin in fins.iter().filter(|fin| !fin.debris) {
        let outcome = fin.outcome.unwrap_or(Outcome::Planet);
        let player = players.entry(fin.player).or_default();
        player.finished += 1;
        match outcome {
            Outcome::Hit => {
                // Kills were counted on the respawn; an endpoint hit without one still counts.
                player.hits += 1;
            }
            Outcome::SelfHit => player.self_hits += 1,
            Outcome::Planet => player.planet += 1,
            Outcome::Escaped => player.escaped += 1,
            Outcome::Limit => player.limit += 1,
        }
        if let Some(distance) = fin.distance {
            player.distance += distance;
        }
        let launch = fin.begin_ms.unwrap_or(fin.end_ms);
        let hit = outcome == Outcome::Hit;
        let quarter = (((launch - start_ms) * 4 / duration).clamp(0, 3)) as usize;
        let speed = [10.0, 20.0].partition_point(|&n| n <= fin.velocity);
        let flight = [100, 300].partition_point(|&n| n <= fin.samples);
        let mut bins = vec![
            &mut player.quarters[quarter],
            &mut player.by_speed[speed],
            &mut player.by_flight[flight],
        ];
        let distance_bin = fin
            .distance
            .map(|d| [500.0, 1500.0].partition_point(|&n| n <= d));
        if let Some(bin) = distance_bin {
            bins.push(&mut player.by_distance[bin]);
        }
        for bin in bins {
            bin.shots += 1;
            bin.hits += u32::from(hit);
        }
        shots.push(json!([
            launch - start_ms,
            fin.player,
            fin.velocity,
            outcome as u8,
            fin.samples,
            fin.sequence,
            fin.victim,
        ]));
    }
    // Launches without an observed end: replaced in a full shot slot table, or in flight when the
    // capture ended (the protocol does not tell the two apart).
    let players_json = players
        .iter_mut()
        .map(|(id, p)| {
            let present_ms = match (p.first_ms, p.last_ms) {
                (Some(first), _) => {
                    let last = if positions.contains_key(id) { end_ms } else { p.last_ms.unwrap_or(end_ms) };
                    (last - first).max(1)
                }
                _ => duration,
            };
            let per_min = |n: u32| f64::from(n) * 60_000.0 / present_ms as f64;
            let mean_life = (!p.lives.is_empty())
                .then(|| p.lives.iter().sum::<i64>() as f64 / p.lives.len() as f64);
            json!({
                "id": id,
                "name": p.name,
                "ours": p.name.is_some(),
                "present_ms": present_ms,
                "shots": p.shots,
                "finished": p.finished,
                "no_end": p.shots.saturating_sub(p.finished),
                "hits": p.hits,
                "self_hits": p.self_hits,
                "planet": p.planet,
                "escaped": p.escaped,
                "limit": p.limit,
                "kills": p.kills,
                "debris_kills": p.debris_kills,
                "deaths": p.deaths,
                "self_kills": p.self_kills,
                "kills_per_min": per_min(p.kills),
                "deaths_per_min": per_min(p.deaths),
                "accuracy": (p.shots > 0).then(|| f64::from(p.hits) / f64::from(p.shots)),
                "finished_accuracy": (p.finished > 0).then(|| f64::from(p.hits) / f64::from(p.finished)),
                "energy_spent": p.energy_spent,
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
            })
        })
        .collect::<Vec<_>>();
    let energy_json = energy
        .iter()
        .map(|(bot, samples)| {
            // Time at the cap: the share of time between reports that started at the cap.
            let capped: i64 = samples
                .windows(2)
                .filter(|w| w[0].1 >= ENERGY_CAP - 0.5)
                .map(|w| w[1].0 - w[0].0)
                .sum();
            let span = samples.last().map_or(0, |s| s.0) - samples.first().map_or(0, |s| s.0);
            let stride = samples.len().div_ceil(ENERGY_POINTS).max(1);
            let points: Vec<Value> = samples
                .iter()
                .step_by(stride)
                .map(|(t, e)| json!([t, (e * 10.0).round() / 10.0]))
                .collect();
            let mean = (!samples.is_empty())
                .then(|| samples.iter().map(|s| s.1).sum::<f64>() / samples.len() as f64);
            (
                bot.clone(),
                json!({"points": points, "cap_share": (span > 0).then(|| capped as f64 / span as f64), "mean": mean}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    Ok(json!({
        "capture_id": capture_id,
        "detailed": detailed,
        "started_at_unix_ms": start_ms,
        "duration_ms": end_ms - start_ms,
        "last_sequence": last_sequence,
        "truth": truth,
        "bots": bots,
        "players": players_json,
        "kills": kills,
        "shots": detailed.then_some(shots),
        "energy": energy_json,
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
    let best_opponent = opponents
        .iter()
        .filter_map(|p| p["kills_per_min"].as_f64())
        .fold(None, |best: Option<f64>, v| {
            Some(best.map_or(v, |b| b.max(v)))
        });
    json!({
        "duration_ms": stats["duration_ms"],
        "bots": ours.len(),
        "opponents": opponents.len(),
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

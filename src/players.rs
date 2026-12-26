//! Every player's energy and round score, inferred from the broadcast events.
//!
//! The server reports only our own energy (`OwnEnergy`). The rules (NewtonWars
//! `simulation.c`): every player gains the same energy per step up to a limit (default 200), a
//! shot costs its velocity, a spawn (join, respawn after a kill, new map) sets 20, and a killer
//! gains half of the victim's energy (`playerHit`; a self-kill gains nothing). Shots and kills
//! are broadcast (`ShotBegin`, the killing shot's `ShotFin` ending at the victim, then the
//! victim's new `PlayerPosition`), so a player's energy is known from their first observed
//! spawn on. Players first seen without a spawn (already present when we joined) stay unknown,
//! never guessed. The regeneration rate is measured from our own energy.
//!
//! The score is not sent to bots either (only drawn on the server's screen). Upstream's
//! default extra-points mode (`best`) puts a bounty of one point on the round leader (most
//! kills, then fewest deaths; none at 0:0): a kill scores 1 plus the victim's bounty, a
//! self-kill is a death. Kills and deaths reset with every new map, so the leader is known only
//! for a round observed from its boundary. Other servers may use another mode; the bounty is
//! then a guess.

use crate::protocol::Point;
use std::collections::BTreeMap;

pub const SPAWN_ENERGY: f64 = 20.0;
/// Upstream default `limit`; a server may configure another.
pub const ENERGY_LIMIT: f64 = 200.0;
/// Energy per second until measured (local servers: about 2.5 at 30.5 steps per second).
pub const DEFAULT_ENERGY_RATE: f64 = 2.5;
/// A shot ending this close to a player's old position killed them (as `map_change`).
pub(crate) const KILL_RADIUS: f32 = 12.0;
/// How far back `death_rate` looks: deaths count less with age, by a factor e per this time.
const PACE_MEMORY_MS: f64 = 20_000.0;
/// The least time `death_rate` spreads deaths over, so that the first one is not a fast pace.
const MIN_PACE_MS: f64 = 5_000.0;
/// Upstream default `debrisSpeed`.
const DEBRIS_SPEED: f64 = 3.0;

fn faded(at_ms: i64, now_ms: i64) -> f64 {
    (-(now_ms - at_ms).max(0) as f64 / PACE_MEMORY_MS).exp()
}

pub(crate) fn is_debris(angle_degrees: f64, velocity: f64) -> bool {
    velocity == DEBRIS_SPEED && angle_degrees.fract() != 0.0
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PlayerLedger {
    /// Energy and the local time it was known at, per player with a known energy.
    known: BTreeMap<u32, (f64, i64)>,
    /// Energy per second measured from our own energy reports.
    rate_per_s: Option<f64>,
    /// Our latest energy report, and whether anything but regeneration changed it since (a
    /// shot, a respawn, a kill).
    last_own: Option<(f64, i64, bool)>,
    /// Our player, from our energy reports.
    own_id: Option<u32>,
    /// The latest finished shot (shooter, end point), the candidate killer of the next
    /// reposition.
    last_shot_end: Option<(u32, Point)>,
    /// A map boundary was observed: every player seen for the first time since spawned (at
    /// the boundary or by joining) with `SPAWN_ENERGY`.
    seen_boundary: bool,
    /// Round score and deaths per player since the observed boundary (empty when joined
    /// mid-round).
    #[serde(default)]
    score: BTreeMap<u32, (u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    best: Option<BestRefresh>,
    /// Every player's recent deaths, each fading over `PACE_MEMORY_MS`, and the latest one's
    /// time. Kept across maps: the same players usually go on.
    #[serde(default)]
    recent_deaths: BTreeMap<u32, (f64, i64)>,
    /// When we first saw a player: `recent_deaths` covers no time before it.
    #[serde(default)]
    watching_since: Option<i64>,
}

/// Experimental BEST schedule for the harness's paced 60 Hz rounds.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
struct BestRefresh {
    start_ms: i64,
    next_tick: i64,
    holders: Vec<u32>,
}

impl BestRefresh {
    fn tick(&self, now_ms: i64) -> i64 {
        ((now_ms - self.start_ms) as f64 * 0.06).round() as i64
    }
}

impl PlayerLedger {
    pub fn rate_per_s(&self) -> f64 {
        self.rate_per_s.unwrap_or(DEFAULT_ENERGY_RATE)
    }

    /// The energy of `player` at `now_ms`, or `None` when it is not known.
    pub fn energy(&self, player: u32, now_ms: i64) -> Option<f64> {
        let (energy, at_ms) = self.known.get(&player)?;
        let regen = self.rate_per_s() * (now_ms - at_ms).max(0) as f64 / 1000.0;
        Some((energy + regen).min(ENERGY_LIMIT.max(*energy)))
    }

    /// The bounty on killing `player` (1 for a round leader, else 0); `None` when the round's
    /// score is not known.
    pub fn bounty(&self, player: u32) -> Option<u32> {
        let (kills, deaths) = *self.score.get(&player)?;
        let max_kills = self.score.values().map(|score| score.0).max()?;
        let min_deaths = self
            .score
            .values()
            .filter(|score| score.0 == max_kills)
            .map(|score| score.1)
            .min()?;
        let leads = (max_kills > 0 || min_deaths > 0) && (kills, deaths) == (max_kills, min_deaths);
        Some(u32::from(leads))
    }

    pub(crate) fn forecast_best(&mut self, start_ms: i64, play_ms: i64) {
        let ticks = ((play_ms + 500) / 1000) * 60;
        self.best = Some(BestRefresh {
            start_ms,
            next_tick: (ticks - 1) % 64 + 1,
            holders: Vec::new(),
        });
    }

    /// Assume no more kills before arrival. The current leaders take
    /// the bonus at the next refresh. Until then the old holders keep it.
    pub(crate) fn bounty_at(&self, player: u32, now_ms: i64, ticks: usize) -> Option<u32> {
        if let Some(best) = &self.best
            && best.tick(now_ms) + (ticks as i64) < best.next_tick
        {
            return self
                .score
                .get(&player)
                .map(|_| u32::from(best.holders.contains(&player)));
        }
        self.bounty(player)
    }

    /// Deaths per millisecond of `player` at the recent pace: its own by `own_share`, the rest
    /// the average of `players`, since a few seconds of one player's deaths are noisy.
    pub(crate) fn death_rate(
        &self,
        player: u32,
        players: impl ExactSizeIterator<Item = u32>,
        own_share: f64,
        now_ms: i64,
    ) -> f64 {
        let deaths = |id: u32| {
            self.recent_deaths
                .get(&id)
                .map_or(0.0, |&(deaths, at_ms)| deaths * faded(at_ms, now_ms))
        };
        let count = players.len().max(1) as f64;
        let average = players.map(deaths).sum::<f64>() / count;
        // The fading memory's length so far: short after joining, `PACE_MEMORY_MS` in the end.
        let watched = self
            .watching_since
            .map_or(0.0, |since| PACE_MEMORY_MS * (1.0 - faded(since, now_ms)));
        (own_share * deaths(player) + (1.0 - own_share) * average) / watched.max(MIN_PACE_MS)
    }

    /// Round score (kill points, deaths) of `player`; `None` when not known.
    pub fn score(&self, player: u32) -> Option<(u32, u32)> {
        self.score.get(&player).copied()
    }

    /// A new map: every listed player respawns with `SPAWN_ENERGY` and a clean score.
    pub fn new_map(&mut self, players: impl IntoIterator<Item = u32>, now_ms: i64) {
        self.known = BTreeMap::new();
        self.score = BTreeMap::new();
        self.best = None;
        for id in players {
            self.known.insert(id, (SPAWN_ENERGY, now_ms));
            self.score.insert(id, (0, 0));
        }
        self.last_shot_end = None;
        self.seen_boundary = true;
        if let Some(own) = &mut self.last_own {
            own.2 = true;
        }
    }

    /// A shot began. The server fires only with at least the velocity in energy, which corrects an
    /// underestimate. Debris of a kill is free: it begins as the victim's shots (velocity
    /// `DEBRIS_SPEED`, a random fractional angle) between the killing shot's end and the
    /// victim's respawn, and must not lower the energy the killer gains.
    pub fn shot_begin(&mut self, player: u32, angle_degrees: f64, velocity: f64, now_ms: i64) {
        if is_debris(angle_degrees, velocity) {
            return;
        }
        if let Some(energy) = self.energy(player, now_ms) {
            self.known
                .insert(player, (energy.max(velocity) - velocity, now_ms));
        }
        self.disturb_own(player);
    }

    /// The next energy report does not measure the rate if `player` is us.
    fn disturb_own(&mut self, player: u32) {
        if Some(player) == self.own_id
            && let Some(last) = &mut self.last_own
        {
            last.2 = true;
        }
    }

    pub fn shot_finished(&mut self, player: u32, end: Option<&Point>) {
        self.last_shot_end = end.map(|end| (player, end.clone()));
    }

    /// `player` moved from `old` (`None`: first sighting). A move is a respawn; a shot that
    /// just ended at the old position was the kill, and its shooter gains half the energy.
    /// A first sighting is a spawn too once a boundary was seen; before that (players present
    /// when we joined) the energy is unknown.
    pub fn repositioned(&mut self, player: u32, old: Option<&Point>, now_ms: i64) {
        let shot_end = self.last_shot_end.take();
        self.watching_since.get_or_insert(now_ms);
        let Some(old) = old else {
            if self.seen_boundary {
                self.known.insert(player, (SPAWN_ENERGY, now_ms));
                self.score.entry(player).or_insert((0, 0));
            }
            return;
        };
        let victim_energy = self.energy(player, now_ms);
        self.known.insert(player, (SPAWN_ENERGY, now_ms));
        self.disturb_own(player);
        let killer = shot_end.and_then(|(shooter, end)| {
            ((end.x - old.x).hypot(end.y - old.y) <= KILL_RADIUS).then_some(shooter)
        });
        // Every death ends a shot at the victim; a move without one is a new map's respawn.
        if let Some(killer) = killer {
            let recent = self.recent_deaths.entry(player).or_insert((0.0, now_ms));
            *recent = (recent.0 * faded(recent.1, now_ms) + 1.0, now_ms);
            let bounty = if let Some(mut best) = self.best.take() {
                // Step zero finishes one tick after the boundary. Refresh
                // before crediting this death, even across several quiet periods.
                let step = best.tick(now_ms) - 1;
                if step >= best.next_tick {
                    best.holders = self
                        .score
                        .keys()
                        .copied()
                        .filter(|&p| self.bounty(p) == Some(1))
                        .collect();
                    best.next_tick += ((step - best.next_tick) / 64 + 1) * 64;
                }
                let award = u32::from(best.holders.contains(&player));
                best.holders.retain(|&p| p != player);
                self.best = Some(best);
                award
            } else {
                self.bounty(player).unwrap_or(0)
            };
            if killer != player
                && let Some(score) = self.score.get_mut(&killer)
            {
                score.0 += 1 + bounty;
            }
            if let Some(score) = self.score.get_mut(&player) {
                score.1 += 1;
            }
        }
        if let Some(killer) = killer.filter(|killer| *killer != player) {
            self.disturb_own(killer);
            match (victim_energy, self.energy(killer, now_ms)) {
                (Some(victim), Some(energy)) => {
                    self.known.insert(killer, (energy + victim / 2.0, now_ms));
                }
                _ => {
                    self.known.remove(&killer);
                }
            }
        }
    }

    pub fn player_left(&mut self, player: u32) {
        self.known.remove(&player);
        self.score.remove(&player);
        if let Some(best) = &mut self.best {
            best.holders.retain(|&id| id != player);
        }
    }

    /// Our energy as reported by the server: exact, and a rate sample when nothing but
    /// regeneration happened since the previous report.
    pub fn own_energy(&mut self, player: u32, energy: f64, now_ms: i64) {
        if let Some((previous, at_ms, disturbed)) = self.last_own
            && !disturbed
            && now_ms - at_ms >= 500
            && energy < ENERGY_LIMIT
            && energy >= previous
        {
            let sample = (energy - previous) / ((now_ms - at_ms) as f64 / 1000.0);
            self.rate_per_s = Some(match self.rate_per_s {
                Some(rate) => 0.8 * rate + 0.2 * sample,
                None => sample,
            });
        }
        self.last_own = Some((energy, now_ms, false));
        self.own_id = Some(player);
        self.known.insert(player, (energy, now_ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    #[test]
    fn death_rates_follow_each_players_recent_deaths_and_the_games() {
        let mut ledger = PlayerLedger::default();
        let rate = |ledger: &PlayerLedger, id, now| {
            60_000.0 * ledger.death_rate(id, [1, 2, 3].into_iter(), 0.5, now)
        };
        assert_eq!(rate(&ledger, 2, 0), 0.0);
        // Player 2 dies every second, the other two never: 60 and 0 a minute, 20 on average.
        // The first ten seconds already show the full pace.
        for death in 0..200 {
            if death == 10 {
                assert!((35.0..45.0).contains(&rate(&ledger, 2, 9_000)));
            }
            ledger.shot_finished(1, Some(&at(0.0, 0.0)));
            ledger.repositioned(2, Some(&at(0.0, 0.0)), death * 1000);
        }
        let now = 199_000;
        assert!((rate(&ledger, 2, now) - 40.0).abs() < 2.0);
        assert!((rate(&ledger, 1, now) - 10.0).abs() < 1.0);
        // A move without a shot ending there is a new map, not a death.
        ledger.repositioned(3, Some(&at(500.0, 0.0)), now);
        assert!((rate(&ledger, 3, now) - 10.0).abs() < 1.0);
        // A quiet spell calms it again.
        assert!(rate(&ledger, 2, now + 40_000) < 6.0);
    }

    #[test]
    fn forecast_refreshes_before_impact_and_clears_on_death() {
        let mut ledger = PlayerLedger::default();
        ledger.new_map([1, 2, 3], 1000);
        ledger.forecast_best(1000, 60_000);
        // 3600 % 64 = 16. The kill at step 1 makes 1 the next leader.
        ledger.shot_finished(1, Some(&at(0.0, 0.0)));
        ledger.repositioned(2, Some(&at(0.0, 0.0)), 1033);
        assert_eq!(ledger.bounty_at(1, 1250, 0), Some(0));
        assert_eq!(ledger.bounty_at(1, 1250, 1), Some(1));
        ledger.shot_finished(3, Some(&at(0.0, 0.0)));
        ledger.repositioned(1, Some(&at(0.0, 0.0)), 1283);
        assert_eq!(ledger.score(3), Some((2, 0)));
        let snapshot = serde_json::to_value(&ledger).unwrap();
        assert_eq!(
            snapshot["best"],
            serde_json::json!({
                "start_ms": 1000, "next_tick": 80, "holders": []
            })
        );
        let mut ledger: PlayerLedger = serde_json::from_value(snapshot).unwrap();
        assert_eq!(ledger.bounty_at(1, 1283, 0), Some(0));
        assert_eq!(ledger.bounty_at(3, 1283, 62), Some(0));
        assert_eq!(ledger.bounty_at(3, 1283, 63), Some(1));
        ledger.new_map([1, 2, 3], 80000);
        ledger.shot_finished(1, Some(&at(0.0, 0.0)));
        ledger.repositioned(2, Some(&at(0.0, 0.0)), 80033);
        assert_eq!(ledger.bounty_at(1, 80033, 0), Some(1));
        assert!(serde_json::to_value(&ledger).unwrap().get("best").is_none());
    }

    #[test]
    fn energy_follows_spawns_shots_kills_and_regeneration() {
        let mut tracker = PlayerLedger::default();
        // Players already present when we joined are unknown until they spawn.
        tracker.repositioned(2, None, 0);
        assert_eq!(tracker.energy(2, 0), None);

        // Our reports measure the rate: 5 energy in 2 s.
        tracker.own_energy(1, 10.0, 0);
        tracker.own_energy(1, 15.0, 2_000);
        assert!((tracker.rate_per_s() - 2.5).abs() < 1e-12);

        // A new map: everybody has 20, then regenerates.
        tracker.new_map([1, 2, 3], 10_000);
        assert_eq!(tracker.energy(3, 12_000), Some(25.0));

        // A shot proves its shooter had at least the velocity in energy.
        tracker.shot_begin(1, 0.0, 30.0, 10_000);
        assert_eq!(tracker.energy(1, 10_000), Some(0.0));

        // Player 3 shoots with velocity 15, then player 2 kills player 3 (the shot ends at
        // player 3, who respawns): 2 gains half of 3's energy, 3 restarts at 20.
        tracker.shot_begin(3, 0.0, 15.0, 12_000);
        assert_eq!(tracker.energy(3, 12_000), Some(10.0));
        tracker.shot_finished(2, Some(&at(503.0, 100.0)));
        // The victim's free debris begins before its respawn.
        tracker.shot_begin(3, 123.456, DEBRIS_SPEED, 12_000);
        tracker.repositioned(3, Some(&at(500.0, 100.0)), 12_000);
        assert_eq!(tracker.energy(3, 12_000), Some(20.0));
        assert_eq!(tracker.energy(2, 12_000), Some(30.0));

        // A respawn with no shot ending there (e.g. a self-kill elsewhere) transfers nothing.
        tracker.shot_finished(2, Some(&at(900.0, 900.0)));
        tracker.repositioned(3, Some(&at(10.0, 10.0)), 12_000);
        assert_eq!(tracker.energy(2, 12_000), Some(30.0));

        // After a boundary a newcomer (a join) spawns with 20.
        tracker.repositioned(5, None, 12_000);
        assert_eq!(tracker.energy(5, 12_000), Some(20.0));

        // The round score: 2 killed 3 once (3's other death was a respawn without a kill).
        assert_eq!(tracker.score(2), Some((1, 0)));
        assert_eq!(tracker.score(3), Some((0, 1)));
        assert_eq!(tracker.bounty(2), Some(1));
        assert_eq!(tracker.bounty(3), Some(0));
        // Killing the leader scores two: 3 takes the lead (2 points, 1 death) from 2.
        tracker.shot_finished(3, Some(&at(503.0, 100.0)));
        tracker.repositioned(2, Some(&at(500.0, 100.0)), 12_000);
        assert_eq!(tracker.score(3), Some((2, 1)));
        assert_eq!((tracker.bounty(3), tracker.bounty(2)), (Some(1), Some(0)));

        // Energy is capped at the server limit.
        assert_eq!(tracker.energy(2, 1_000_000), Some(ENERGY_LIMIT));
        tracker.player_left(2);
        assert_eq!(tracker.energy(2, 12_000), None);
    }
}

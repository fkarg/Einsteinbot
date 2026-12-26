//! Newton route proposals are generated before energy is known. Only revalidated paths
//! reach firing control, which ranks them using the latest ledger and race clock.
use super::*;
use crate::in_flight::{FlightPaths, InFlightShot, PredictedKill, predict_kills_with_paths};
use crate::simulation::ProjectilePath;
use std::time::{Duration, Instant};

pub(super) const MAX_TICKS: usize = 48;
const ENERGY_CAPS: [i32; 3] = [12, 24, 50];
const RESIDUAL_AGREEMENT_QUALITY_WINDOW_TICKS: f64 = 4.0;
const RESIDUAL_AGREEMENT_CHECKS: usize = 3;
const NEAR_PLANET_CLEARANCE: f64 = 20.0;
pub(crate) const VERIFICATION_AGE: Duration = Duration::from_millis(200);

/// A control that hit `victim` on the preparation belief, with its exact path through the hit.
#[derive(Clone)]
pub struct PreparedRoute {
    victim: u32,
    /// The victim's position at preparation; the route only applies while it holds.
    position: Point,
    /// Our launch position at preparation.
    pub(super) origin: Point,
    /// The exact result on the preparation belief, without diagnostics.
    pub(super) hit: ShotChoice,
    pub(super) path: Arc<ProjectilePath>,
}

impl PreparedRoute {
    fn fractional(&self) -> bool {
        self.hit.angle_degrees.fract() != 0.0
    }

    #[cfg(test)]
    pub(crate) fn victim(&self) -> u32 {
        self.victim
    }
}

/// Pareto order over energy, time and impact offset. The offset is a geometric
/// margin proxy. It does not estimate error in the gravity field.
fn dominates(a: &ShotChoice, b: &ShotChoice) -> bool {
    a.velocity <= b.velocity
        && a.flight_ticks <= b.flight_ticks
        && a.miss_distance <= b.miss_distance
        && (a.velocity < b.velocity
            || a.flight_ticks < b.flight_ticks
            || a.miss_distance < b.miss_distance)
}

/// Cost of one fire-time verification by stage, for the `route_search` diagnostic and replays.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct VerificationTiming {
    pub routes: usize,
    /// Affordable routes at an unmoved victim that we have not fired yet.
    pub eligible: usize,
    /// Stored paths re-tested against the current roster.
    pub path_checks: usize,
    /// Full trajectory simulations of prepared routes.
    pub simulations: usize,
    /// Path checks plus simulations.
    pub confirm_us: u64,
    pub diagnostics_us: u64,
    pub race_us: u64,
    /// The whole fractional pass, when it runs (its confirms are also counted above).
    pub fractional_us: u64,
    pub agreement_us: u64,
    pub total_us: u64,
}

fn micros(since: Instant) -> u64 {
    since.elapsed().as_micros() as u64
}

#[derive(Clone)]
pub struct VerifiedRoutes {
    hits: Vec<ShotChoice>,
    residual_agreement: Vec<(i32, f64, bool)>,
    kills: Vec<PredictedKill>,
    own: u32,
    /// Every player's position at verification, ours included.
    positions: BTreeMap<u32, Point>,
    own_projectiles: Vec<InFlightShot>,
    settings: TargetingSettings,
    verified_at_ms: i64,
}

impl VerifiedRoutes {
    fn current_at(&self, now_ms: i64) -> bool {
        (0..=VERIFICATION_AGE.as_millis() as i64)
            .contains(&now_ms.saturating_sub(self.verified_at_ms))
            && self.kills.iter().all(|kill| kill.impact_ms > now_ms as f64)
    }

    pub(crate) fn can_fire(&self, shot: ShotChoice, step_rate: f64, now_ms: i64) -> bool {
        let deadline = race_deadline(shot, now_ms, 1000.0 / step_rate);
        self.current_at(now_ms)
            && shot.predicted_victim.is_some_and(|victim| {
                !own_hit_pending(&self.kills, self.own, victim)
                    && doom_probability(&self.kills, victim, deadline)
                        < self.settings.doom_threshold
            })
    }

    /// Why `shot` can no longer fire as verified: our identity, placement or projectiles in
    /// flight changed, or any player moved, joined or left (the victim, a blocker on the path,
    /// or a player our own projectile's race depends on). Other players' shots do not matter
    /// here; the caller still checks energy, the round and the age.
    pub(crate) fn fire_time_change(
        &self,
        shot: ShotChoice,
        state: &BotState,
    ) -> Option<&'static str> {
        if state.own_id != Some(self.own)
            || state.player_positions.get(&self.own) != self.positions.get(&self.own)
        {
            return Some("prepared_own_changed");
        }
        if !state.own_projectiles().eq(self.own_projectiles.iter()) {
            return Some("prepared_projectiles_changed");
        }
        let victim = shot.predicted_victim?;
        if state.player_positions.get(&victim) != self.positions.get(&victim) {
            return Some("victim_changed");
        }
        (state.player_positions != self.positions).then_some("prepared_roster_changed")
    }

    /// Set the race and value fields `compare_hit_quality` ranks by.
    fn annotate(&self, hit: &mut ShotChoice, state: &BotState, now_ms: i64) {
        let ms_per_tick = 1000.0 / state.step_rate();
        let victim = hit.predicted_victim.expect("verified hits have a victim");
        hit.wait_ticks = state.wait_ticks(hit.velocity);
        let deadline = race_deadline(*hit, now_ms, ms_per_tick);
        let impact = deadline - ms_per_tick;
        hit.victim_energy = state.player_energy(victim, impact as i64);
        hit.victim_bounty = state.impact_bounty(victim, hit, now_ms);
        hit.victim_doom = Some(doom_probability(&self.kills, victim, deadline));
    }

    fn ranked_hits(&self, state: &BotState, energy: f64, now_ms: i64) -> Vec<ShotChoice> {
        let mut hits = self
            .hits
            .iter()
            .copied()
            .filter(|hit| {
                energy >= f64::from(hit.velocity)
                    && !own_hit_pending(&self.kills, self.own, hit.predicted_victim.unwrap())
            })
            .collect::<Vec<_>>();
        for hit in &mut hits {
            self.annotate(hit, state, now_ms);
        }
        hits.sort_by(|a, b| compare_hit_quality(a, b, &self.settings));
        hits
    }

    fn check_residual_agreement(
        &mut self,
        state: &BotState,
        energy: f64,
        now_ms: i64,
        agrees: impl Fn(ShotChoice) -> Option<bool>,
    ) {
        let mut safe = self
            .ranked_hits(state, energy, now_ms)
            .into_iter()
            .filter(|c| c.victim_doom.unwrap() < self.settings.doom_threshold);
        let Some(best) = safe.next() else { return };
        let quality_limit =
            hit_score(&best, &self.settings) + RESIDUAL_AGREEMENT_QUALITY_WINDOW_TICKS;
        let mut nearby = safe
            .filter(|hit| {
                hit.predicted_victim == best.predicted_victim
                    && hit_score(hit, &self.settings) <= quality_limit
            })
            .take(RESIDUAL_AGREEMENT_CHECKS - 1)
            .peekable();
        if nearby.peek().is_some() {
            self.residual_agreement
                .extend(std::iter::once(best).chain(nearby).filter_map(|shot| {
                    agrees(shot).map(|agrees| (shot.velocity, shot.angle_degrees, agrees))
                }));
        }
    }

    fn residual_agreement(&self, shot: ShotChoice) -> Option<bool> {
        self.residual_agreement
            .iter()
            .find(|&&(speed, angle, _)| (speed, angle) == (shot.velocity, shot.angle_degrees))
            .map(|&(_, _, agrees)| agrees)
    }

    pub fn choose(&self, state: &BotState, energy: f64, now_ms: i64) -> Decision {
        let mut decision = Decision::default();
        if !self.current_at(now_ms) {
            return decision;
        }
        let ms_per_tick = 1000.0 / state.step_rate();
        decision.round_time_left_ms = state.round_time_left_ms(now_ms);
        decision.flight_limit_ticks = state
            .player_positions
            .keys()
            .filter(|&&id| id != self.own)
            .map(|&id| state.flight_limit(&self.settings, id))
            .max();
        decision.own_doom = state
            .own_id
            .map(|own| doom_probability(&self.kills, own, now_ms as f64 + THREAT_HORIZON_MS));
        if state.player_positions.len() > 1
            && state
                .player_positions
                .keys()
                .all(|&id| id == self.own || own_hit_pending(&self.kills, self.own, id))
        {
            return decision.waiting(WaitReason::OwnHitPending);
        }
        let hits = self.ranked_hits(state, energy, now_ms);
        decision.candidates = hits.len();
        decision.hits = hits.len();
        let skipped = hits
            .iter()
            .filter(|c| c.victim_doom.unwrap() >= self.settings.doom_threshold)
            .count();
        decision.top_hits = hits
            .iter()
            .take(RECORDED_HITS)
            .map(|c| {
                let victim = c.predicted_victim.unwrap();
                let deadline = race_deadline(*c, now_ms, ms_per_tick);
                hit_summary(c, victim, &self.settings, &self.kills, Some(deadline))
            })
            .collect();
        let mut safe = hits
            .iter()
            .copied()
            .filter(|c| c.victim_doom.unwrap() < self.settings.doom_threshold);
        if let Some(mut shot) = safe.next() {
            let quality_limit =
                hit_score(&shot, &self.settings) + RESIDUAL_AGREEMENT_QUALITY_WINDOW_TICKS;
            if self.residual_agreement(shot) == Some(false)
                && let Some(candidate) = safe.find(|&candidate| {
                    candidate.predicted_victim == shot.predicted_victim
                        && hit_score(&candidate, &self.settings) <= quality_limit
                        && self.residual_agreement(candidate) == Some(true)
                })
            {
                shot = candidate;
            }
            shot.doomed_hits_skipped = skipped;
            return decision.firing(shot);
        }
        decision
    }
}

/// Path length includes the initial sample. Adding one tick to the physical
/// flight time avoids depending on the server's same-tick shot slot order.
fn race_deadline(shot: ShotChoice, now_ms: i64, ms_per_tick: f64) -> f64 {
    now_ms as f64 + FIRE_LATENCY_MS + (shot.wait_ticks + shot.flight_ticks) as f64 * ms_per_tick
}

fn roster(state: &BotState) -> Vec<(u32, Vec2)> {
    state
        .player_positions
        .iter()
        .map(|(&id, p)| (id, Vec2::new(f64::from(p.x), f64::from(p.y))))
        .collect()
}

impl TargetingPolicy {
    /// Set the prepared-route simulation window, including the launch sample.
    /// The ordinary targeting limit still bounds the window.
    pub fn with_prepared_route_samples(mut self, samples: usize) -> Self {
        self.prepared_route_samples = samples.max(2);
        self
    }

    pub(crate) fn refresh_projectiles(&self, state: &BotState, paths: &mut FlightPaths) {
        let Some(belief) = state.map_belief.as_ref() else {
            return;
        };
        let rate = state.step_rate();
        paths.refresh(
            &state.own_projectiles().cloned().collect::<Vec<_>>(),
            &belief.map,
            self.route_correction(Some(belief)),
            state.clock_ms.unwrap_or_default(),
            rate,
            self.world,
            forecast_horizon(rate, MAX_TICKS + 1),
            4,
        );
    }

    fn route_correction<'a>(
        &self,
        belief: Option<&'a MapBelief>,
    ) -> Option<&'a crate::estimator::ResidualCorrection> {
        belief
            .filter(|_| self.settings.residual_correction)
            .and_then(|b| b.residual_correction.as_ref())
    }

    pub fn prepare_routes(&self, state: &BotState) -> Vec<PreparedRoute> {
        let Some(own) = state.own_id else {
            return Vec::new();
        };
        let Some(origin) = state.player_positions.get(&own) else {
            return Vec::new();
        };
        let start = Vec2::new(f64::from(origin.x), f64::from(origin.y));
        let players = roster(state);
        let empty = PlanetMap {
            planets: Vec::new(),
        };
        let map = state.map_belief.as_ref().map_or(&empty, |b| &b.map);
        let correction = self.route_correction(state.map_belief.as_ref());
        let mut targets = players
            .iter()
            .filter(|&&(id, _)| id != own)
            .map(|&(id, p)| ((p.x - start.x).hypot(p.y - start.y), id, p))
            .collect::<Vec<_>>();
        targets.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut seen = BTreeSet::new();
        let mut routes = Vec::new();
        for (distance, victim, target) in targets.into_iter().take(4) {
            let mut candidates = Vec::new();
            for cap in ENERGY_CAPS {
                let t_min = (distance / f64::from(cap)).max(1.0);
                for ratio in [1.02, 1.26, 1.60] {
                    let time = (t_min * ratio).ceil() as usize;
                    if time > MAX_TICKS.min(self.settings.max_simulation_ticks.saturating_sub(1)) {
                        continue;
                    }
                    let v = corrected_velocity(map, correction, start, target, time, cap);
                    let speed = v.x.hypot(v.y);
                    let angle = (-v.y).atan2(v.x).to_degrees();
                    let precise = fractional::wire_angle(angle);
                    let mid = angle.round() as i32;
                    let neighbor = mid + if angle >= f64::from(mid) { 1 } else { -1 };
                    for velocity in [
                        speed.round() as i32,
                        if speed >= speed.round() {
                            speed.ceil() as i32
                        } else {
                            speed.floor() as i32
                        },
                    ] {
                        let velocity = velocity.clamp(2, cap);
                        let angles = [
                            Some(fractional::wire_angle(f64::from(mid))),
                            Some(fractional::wire_angle(f64::from(neighbor))),
                            (velocity >= fractional::MIN_SPEED).then_some(precise),
                        ];
                        for angle in angles.into_iter().flatten() {
                            if !seen.insert((victim, velocity, angle_key(angle)))
                                || state.is_known_shot(velocity, angle)
                            {
                                continue;
                            }
                            candidates.extend(self.trace(state, &players, velocity, angle, victim));
                        }
                    }
                }
            }
            routes.extend(
                candidates
                    .iter()
                    .filter(|route| {
                        !candidates.iter().any(|alternate| {
                            (route.fractional() || !alternate.fractional())
                                && dominates(&alternate.hit, &route.hit)
                        })
                    })
                    .cloned(),
            );
        }
        routes
    }

    /// Confirm proposed wire controls with the same exact path as the Newton producer.
    pub fn prepare_route_controls(
        &self,
        state: &BotState,
        controls: impl IntoIterator<Item = (u32, i32, i32)>,
    ) -> Vec<PreparedRoute> {
        let players = roster(state);
        controls
            .into_iter()
            .filter_map(|(victim, speed, millidegrees)| {
                let angle = f64::from(millidegrees) / 1000.0;
                if state.is_known_shot(speed, angle) {
                    return None;
                }
                self.trace(state, &players, speed, angle, victim)
            })
            .collect()
    }

    /// Verify prepared routes against `state` at fire time. Routes are ranked with the current
    /// energy and races first and verified in that order until the first race-safe hit (and the
    /// close same-victim alternatives the residual agreement check compares it with), integer
    /// routes before fractional ones. An integer route prepared on the current belief
    /// (`prepared_on_current_belief`, from the same launch position) is exact on its stored path,
    /// so only the current roster is re-tested there; every other route is simulated again.
    pub fn verify_routes(
        &self,
        state: &BotState,
        energy: f64,
        routes: &[PreparedRoute],
        prepared_on_current_belief: bool,
        paths: Option<&FlightPaths>,
    ) -> (Option<VerifiedRoutes>, VerificationTiming) {
        let started = Instant::now();
        let mut timing = VerificationTiming {
            routes: routes.len(),
            ..VerificationTiming::default()
        };
        let verified = self.verify_ranked(
            state,
            energy,
            routes,
            prepared_on_current_belief,
            paths,
            &mut timing,
        );
        timing.total_us = micros(started);
        (verified, timing)
    }

    fn verify_ranked(
        &self,
        state: &BotState,
        energy: f64,
        routes: &[PreparedRoute],
        prepared_on_current_belief: bool,
        paths: Option<&FlightPaths>,
        timing: &mut VerificationTiming,
    ) -> Option<VerifiedRoutes> {
        let own = state.own_id?;
        let origin = state.player_positions.get(&own)?;
        let now = state.clock_ms.unwrap_or_default();
        let players = roster(state);
        let limit = self.velocity_limit(state, energy);
        let eligible = routes
            .iter()
            .filter(|route| {
                route.hit.velocity <= limit
                    && state.player_positions.get(&route.victim) == Some(&route.position)
                    && !state.is_known_shot(route.hit.velocity, route.hit.angle_degrees)
            })
            .collect::<Vec<_>>();
        timing.eligible = eligible.len();
        if eligible.is_empty() {
            return None;
        }
        let empty = PlanetMap {
            planets: Vec::new(),
        };
        let map = state.map_belief.as_ref().map_or(&empty, |b| &b.map);
        let correction = self.route_correction(state.map_belief.as_ref());
        let rate = state.step_rate();
        let own_projectiles = state.own_projectiles().cloned().collect::<Vec<_>>();
        let race_started = Instant::now();
        let kills = predict_kills_with_paths(
            map,
            correction,
            &own_projectiles,
            &players,
            now,
            rate,
            self.world,
            |_| self.settings.max_simulation_ticks,
            self.settings.target_radius,
            paths,
        );
        timing.race_us = micros(race_started);
        let short_range = correction.and_then(|field| Some((field, field.short_range()?)));
        let empty_result = VerifiedRoutes {
            hits: Vec::new(),
            residual_agreement: Vec::new(),
            kills,
            own,
            positions: state.player_positions.clone(),
            own_projectiles,
            settings: self.settings,
            verified_at_ms: now,
        };
        // Prefer exact and race-safe integer routes over the fractional set.
        let mut integer = empty_result.clone();
        let integer_safe = self.verify_in_rank_order(
            state,
            &players,
            eligible.iter().copied().filter(|route| !route.fractional()),
            prepared_on_current_belief,
            short_range.is_some(),
            &mut integer,
            timing,
        );
        let mut verified = if integer_safe {
            integer
        } else {
            let started = Instant::now();
            let mut fractional = empty_result;
            let fractional_safe = self.verify_in_rank_order(
                state,
                &players,
                eligible.iter().copied().filter(|route| route.fractional()),
                false,
                short_range.is_some(),
                &mut fractional,
                timing,
            );
            timing.fractional_us = micros(started);
            // Like an integer hit, a confirmed route at a target our own projectiles cover keeps
            // the result, so firing control can report the `own_hit_pending` wait.
            let covered = |route: &&PreparedRoute| {
                !route.fractional()
                    && own_hit_pending(&integer.kills, own, route.victim)
                    && self
                        .confirm(state, &players, route, prepared_on_current_belief, timing)
                        .is_some()
            };
            if fractional_safe {
                fractional
            } else if !integer.hits.is_empty() || eligible.iter().any(covered) {
                integer
            } else {
                return None;
            }
        };
        if verified.hits.len() > 1
            && let Some((field, short)) = short_range
        {
            let started = Instant::now();
            verified.check_residual_agreement(state, energy, now, |shot| {
                let path = simulate_corrected_targeting_shot(
                    map,
                    Some(short),
                    &ShotObservation {
                        player_id: own,
                        angle_degrees: shot.angle_degrees,
                        velocity: f64::from(shot.velocity),
                        points: vec![origin.clone()],
                    },
                    self.world,
                    self.route_samples(state, shot.predicted_victim.unwrap()),
                    &players,
                    self.settings.target_radius,
                )
                .ok()?;
                if path.termination == Termination::SampleLimit
                    || !path.points.iter().any(|point| {
                        let p = Vec2::new(f64::from(point.x), f64::from(point.y));
                        field.at(p) != short.at(p)
                    })
                {
                    return None;
                }
                if path.termination == Termination::PlayerCollision(shot.predicted_victim.unwrap())
                {
                    // A slower alternate hit cannot certify the nominal race deadline.
                    (path.points.len() <= shot.flight_ticks).then_some(true)
                } else {
                    Some(false)
                }
            });
            timing.agreement_us = micros(started);
        }
        Some(verified)
    }

    /// Verify `routes` in ranking order into `into` and stop after the first race-safe hit,
    /// or, with `alternatives`, after the close same-victim hits the residual agreement check
    /// compares it with. Returns whether a race-safe hit was found. Ranking uses the prepared
    /// flight time and impact offset, which are exact when `stored` holds.
    #[allow(clippy::too_many_arguments)]
    fn verify_in_rank_order<'a>(
        &self,
        state: &BotState,
        players: &[(u32, Vec2)],
        routes: impl Iterator<Item = &'a PreparedRoute>,
        stored: bool,
        alternatives: bool,
        into: &mut VerifiedRoutes,
        timing: &mut VerificationTiming,
    ) -> bool {
        let now = into.verified_at_ms;
        let mut ranked = routes
            .filter(|route| !own_hit_pending(&into.kills, into.own, route.victim))
            .map(|route| {
                let mut hit = route.hit;
                into.annotate(&mut hit, state, now);
                (hit, route)
            })
            .collect::<Vec<_>>();
        ranked.sort_by(|a, b| compare_hit_quality(&a.0, &b.0, &self.settings));
        let wanted_alternatives = if alternatives {
            RESIDUAL_AGREEMENT_CHECKS - 1
        } else {
            0
        };
        let mut best: Option<ShotChoice> = None;
        let mut found_alternatives = 0;
        for (ranked_hit, route) in ranked {
            if let Some(best) = best {
                if found_alternatives == wanted_alternatives
                    || hit_score(&ranked_hit, &self.settings)
                        > hit_score(&best, &self.settings) + RESIDUAL_AGREEMENT_QUALITY_WINDOW_TICKS
                {
                    break;
                }
                if ranked_hit.predicted_victim != best.predicted_victim {
                    continue;
                }
            }
            let Some(confirmed) = self.confirm(state, players, route, stored, timing) else {
                continue;
            };
            let started = Instant::now();
            let diagnosed = self.diagnose(state, players, &confirmed);
            timing.diagnostics_us += micros(started);
            let Some(mut hit) = diagnosed else {
                continue;
            };
            into.annotate(&mut hit, state, now);
            let safe = hit.victim_doom.unwrap() < self.settings.doom_threshold;
            into.hits.push(hit);
            match best {
                None if safe => best = Some(hit),
                Some(_) if safe => found_alternatives += 1,
                _ => {}
            }
        }
        best.is_some()
    }

    /// Whether `route` still hits its victim on the current roster. With `stored` (prepared on
    /// the current belief) and an unchanged launch position the stored path is exact, so only
    /// the roster is re-tested; otherwise the route is simulated again.
    fn confirm(
        &self,
        state: &BotState,
        players: &[(u32, Vec2)],
        route: &PreparedRoute,
        stored: bool,
        timing: &mut VerificationTiming,
    ) -> Option<PreparedRoute> {
        let started = Instant::now();
        let own = state.own_id?;
        let confirmed = if stored && state.player_positions.get(&own) == Some(&route.origin) {
            timing.path_checks += 1;
            route
                .path
                .first_hit(
                    own,
                    players,
                    self.settings.target_radius,
                    self.route_samples(state, route.victim),
                )
                .filter(|&hit| hit == (route.victim, route.hit.flight_ticks - 1))
                .map(|_| route.clone())
        } else {
            timing.simulations += 1;
            self.trace(
                state,
                players,
                route.hit.velocity,
                route.hit.angle_degrees,
                route.victim,
            )
        };
        timing.confirm_us += micros(started);
        confirmed
    }

    fn route_samples(&self, state: &BotState, victim: u32) -> usize {
        self.prepared_route_samples
            .min(state.flight_limit(&self.settings, victim))
    }

    /// Simulate one control from our position on `state`'s belief, through its first player
    /// hit on `roster`. A route results only when that hit is `victim`.
    fn trace(
        &self,
        state: &BotState,
        roster: &[(u32, Vec2)],
        velocity: i32,
        angle: f64,
        victim: u32,
    ) -> Option<PreparedRoute> {
        let own = state.own_id?;
        let origin = state.player_positions.get(&own)?;
        let position = state.player_positions.get(&victim)?;
        let empty = PlanetMap {
            planets: Vec::new(),
        };
        let belief = state.map_belief.as_ref();
        let map = belief.map_or(&empty, |b| &b.map);
        let samples = self.route_samples(state, victim);
        let path = ProjectilePath::integrate(
            map,
            self.route_correction(belief),
            &ShotObservation {
                player_id: own,
                angle_degrees: angle,
                velocity: f64::from(velocity),
                points: vec![origin.clone()],
            },
            self.world,
            samples,
            roster,
            self.settings.target_radius,
        )?;
        let (hit, _) = path.initial_hit()?;
        if hit != victim {
            return None;
        }
        let points = path.tick_points(origin.clone());
        let ticks = points.len();
        let end = &points[ticks - 1];
        let before = &points[ticks - 2];
        let dx = f64::from(end.x - before.x);
        let dy = f64::from(end.y - before.y);
        let length = dx.hypot(dy);
        let tx = f64::from(position.x - end.x);
        let ty = f64::from(position.y - end.y);
        let miss_distance = if length > 0.0 {
            (tx * dy - ty * dx).abs() / length
        } else {
            tx.hypot(ty)
        };
        Some(PreparedRoute {
            victim,
            position: position.clone(),
            origin: origin.clone(),
            hit: ShotChoice {
                velocity,
                angle_degrees: angle,
                miss_distance,
                information_score: 0.0,
                covered_fraction: 0.0,
                contact_before_target: false,
                reason: ShotReason::Hit,
                predicted_hit: true,
                predicted_victim: Some(victim),
                flight_ticks: ticks,
                wait_ticks: 0,
                uncertainty_available: belief.is_some_and(|b| b.parameter_covariance.is_some()),
                victim_doom: None,
                doomed_hits_skipped: 0,
                victim_energy: None,
                victim_bounty: None,
            },
            path: Arc::new(path),
        })
    }

    /// The recorded explanation of a verified route: unobserved coverage cells and whether a
    /// possible planet contact precedes the target. Ranking does not use these.
    fn diagnose(
        &self,
        state: &BotState,
        roster: &[(u32, Vec2)],
        route: &PreparedRoute,
    ) -> Option<ShotChoice> {
        let own = state.own_id?;
        let belief = state.map_belief.as_ref();
        let points = route.path.tick_points(route.origin.clone());
        let (_, passage) = roster
            .iter()
            .filter(|&&(id, _)| id != own)
            .map(|(_, target)| closest_path_passage(target, &points, self.settings.target_radius))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let cells = path_cells(&points);
        let covered = cells.intersection(&state.covered_cells).count();
        Some(ShotChoice {
            information_score: (cells.len() - covered) as f64,
            covered_fraction: if cells.is_empty() {
                1.0
            } else {
                covered as f64 / cells.len() as f64
            },
            contact_before_target: belief.is_some_and(|b| {
                b.map
                    .planets
                    .iter()
                    .any(|planet| super::contact_before_target(planet, &points, passage))
                    || b.contacts.any_before(&points, passage)
            }),
            ..route.hit
        })
    }
}

fn forecast_horizon(rate: f64, longest: usize) -> usize {
    // Include the final socket check's age window and the own-threat horizon.
    let lookahead_ms = VERIFICATION_AGE.as_millis() as f64
        + THREAT_HORIZON_MS.max(FIRE_LATENCY_MS + longest as f64 * 1000.0 / rate);
    (lookahead_ms * rate / 1000.0).ceil() as usize + 2
}

#[derive(Clone, Copy)]
struct RouteState {
    position: Vec2,
    velocity: Vec2,
    position_tangent: [Vec2; 2],
    velocity_tangent: [Vec2; 2],
}

impl RouteState {
    fn advance(self, rate: Self, dt: f64) -> Self {
        let add = |value: Vec2, rate: Vec2| Vec2::new(value.x + dt * rate.x, value.y + dt * rate.y);
        Self {
            position: add(self.position, rate.position),
            velocity: add(self.velocity, rate.velocity),
            position_tangent: std::array::from_fn(|i| {
                add(self.position_tangent[i], rate.position_tangent[i])
            }),
            velocity_tangent: std::array::from_fn(|i| {
                add(self.velocity_tangent[i], rate.velocity_tangent[i])
            }),
        }
    }

    fn rk4(self, dt: f64, derivative: &impl Fn(Self) -> Option<Self>) -> Option<Self> {
        let k1 = derivative(self)?;
        let k2 = derivative(self.advance(k1, dt / 2.0))?;
        let k3 = derivative(self.advance(k2, dt / 2.0))?;
        let k4 = derivative(self.advance(k3, dt))?;
        let combine = |value: Vec2, a: Vec2, b: Vec2, c: Vec2, d: Vec2| {
            Vec2::new(
                value.x + dt * (a.x + 2.0 * b.x + 2.0 * c.x + d.x) / 6.0,
                value.y + dt * (a.y + 2.0 * b.y + 2.0 * c.y + d.y) / 6.0,
            )
        };
        Some(Self {
            position: combine(
                self.position,
                k1.position,
                k2.position,
                k3.position,
                k4.position,
            ),
            velocity: combine(
                self.velocity,
                k1.velocity,
                k2.velocity,
                k3.velocity,
                k4.velocity,
            ),
            position_tangent: std::array::from_fn(|i| {
                combine(
                    self.position_tangent[i],
                    k1.position_tangent[i],
                    k2.position_tangent[i],
                    k3.position_tangent[i],
                    k4.position_tangent[i],
                )
            }),
            velocity_tangent: std::array::from_fn(|i| {
                combine(
                    self.velocity_tangent[i],
                    k1.velocity_tangent[i],
                    k2.velocity_tangent[i],
                    k3.velocity_tangent[i],
                    k4.velocity_tangent[i],
                )
            }),
        })
    }

    fn near_planet(self, map: &PlanetMap) -> bool {
        let position = self.position;
        let velocity = self.velocity;
        let inverse_speed_squared = 1.0 / velocity.norm_squared().max(1e-12);
        map.planets.iter().any(|planet| {
            let dx = planet.x - position.x;
            let dy = planet.y - position.y;
            let along =
                ((dx * velocity.x + dy * velocity.y) * inverse_speed_squared).clamp(0.0, 1.0);
            let closest = Vec2::new(dx - along * velocity.x, dy - along * velocity.y);
            // Allow one extra unit for bending away from the straight chord.
            let radius = planet.radius + NEAR_PLANET_CLEARANCE + 1.0;
            closest.norm_squared() <= radius * radius
        })
    }
}

fn tangent_endpoint(
    map: &PlanetMap,
    correction: Option<&crate::estimator::ResidualCorrection>,
    position: Vec2,
    velocity: Vec2,
    time: usize,
) -> Option<(Vec2, [Vec2; 2])> {
    let mut state = RouteState {
        position,
        velocity,
        position_tangent: [Vec2::default(); 2],
        velocity_tangent: [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)],
    };
    // The tangent to the shot obeys the same stages as the trajectory:
    // d(position_tangent)/dt = velocity_tangent, d(velocity_tangent)/dt = J_a * position_tangent.
    let derivative = |state: RouteState| {
        let p = state.position;
        let mut acc = map.acceleration(p).ok()?;
        let mut jac = map.acceleration_jacobian(p).ok()?;
        if let Some(grid) = correction {
            let excess = grid.at(p);
            acc.x += excess.x;
            acc.y += excess.y;
            let h = 0.25;
            let left = grid.at(Vec2::new(p.x - h, p.y));
            let right = grid.at(Vec2::new(p.x + h, p.y));
            let down = grid.at(Vec2::new(p.x, p.y - h));
            let up = grid.at(Vec2::new(p.x, p.y + h));
            jac.xx += (right.x - left.x) / (2.0 * h);
            jac.yx += (right.y - left.y) / (2.0 * h);
            jac.xy += (up.x - down.x) / (2.0 * h);
            jac.yy += (up.y - down.y) / (2.0 * h);
        }
        Some(RouteState {
            position: state.velocity,
            velocity: acc,
            position_tangent: state.velocity_tangent,
            velocity_tangent: state
                .position_tangent
                .map(|v| Vec2::new(jac.xx * v.x + jac.xy * v.y, jac.yx * v.x + jac.yy * v.y)),
        })
    };
    for _ in 0..time {
        state = if state.near_planet(map) {
            state.rk4(0.5, &derivative)?.rk4(0.5, &derivative)?
        } else {
            state.rk4(1.0, &derivative)?
        };
        if !state.position.x.is_finite() || !state.position.y.is_finite() {
            return None;
        }
    }
    Some((state.position, state.position_tangent))
}

fn corrected_velocity(
    map: &PlanetMap,
    correction: Option<&crate::estimator::ResidualCorrection>,
    start: Vec2,
    target: Vec2,
    time: usize,
    max_speed: i32,
) -> Vec2 {
    let t = time as f64;
    let straight = Vec2::new((target.x - start.x) / t, (target.y - start.y) / t);
    let mut v = straight;
    for _ in 0..2 {
        let Some((p, j)) = tangent_endpoint(map, correction, start, v, time) else {
            return straight;
        };
        let error = Vec2::new(target.x - p.x, target.y - p.y);
        let determinant = j[0].x * j[1].y - j[1].x * j[0].y;
        let step = if determinant.abs() < 0.2 * t * t || j.iter().any(|v| v.x.hypot(v.y) > 3.0 * t)
        {
            Vec2::new(error.x / t, error.y / t)
        } else {
            Vec2::new(
                (error.x * j[1].y - error.y * j[1].x) / determinant,
                (error.y * j[0].x - error.x * j[0].y) / determinant,
            )
        };
        if !step.x.is_finite() || !step.y.is_finite() {
            return straight;
        }
        let damping = (f64::from(max_speed) * 0.35 / step.x.hypot(step.y)).min(1.0);
        let next = Vec2::new(v.x + damping * step.x, v.y + damping * step.y);
        if next.x.hypot(next.y) > f64::from(max_speed) * 1.6 {
            return straight;
        }
        v = next;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ServerEvent;

    #[test]
    fn longer_prepared_route_can_be_verified_after_the_belief_changes() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 400.0, y: 100.0 });
        let controls = [(2, 5, 0)];
        let ordinary = TargetingPolicy::default();
        assert!(ordinary.prepare_route_controls(&state, controls).is_empty());

        let longer = TargetingPolicy::default().with_prepared_route_samples(97);
        let routes = longer.prepare_route_controls(&state, controls);
        for same_belief in [true, false] {
            let (verified, _) = longer.verify_routes(&state, 5.0, &routes, same_belief, None);
            let hit = verified.unwrap().choose(&state, 5.0, 0).choice.unwrap();
            assert_eq!(hit.predicted_victim, Some(2));
            assert_eq!(hit.velocity, 5);
            assert!(hit.flight_ticks > 49 && hit.flight_ticks <= 97);
        }
    }

    #[test]
    fn launch_energy_weight_trades_flight_ticks_for_a_cheaper_verified_hit() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        let target = Point { x: 304.0, y: 100.0 };
        state.set_player_position(2, target.clone());
        let (policy, players) = (TargetingPolicy::default(), roster(&state));
        let routes =
            [12, 7].map(|velocity| policy.trace(&state, &players, velocity, 0.0, 2).unwrap());
        // The same routes are subject to the opening cap until we have a map.
        let blind = policy
            .verify_routes(&state, 12., &routes, true, None)
            .0
            .unwrap();
        assert_eq!(blind.choose(&state, 12., 0).choice.unwrap().velocity, 7);
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        for (settings, expected_velocity) in [
            ("{}", 12),
            (r#"{"velocity_cost_ticks":4.0}"#, 7),
            (r#"{"velocity_cost_ticks":4.0,"flight_cost_scale":4.0}"#, 12),
        ] {
            let policy = TargetingPolicy::new(serde_json::from_str(settings).unwrap());
            let ordinary = policy.choose(&state, 12.0).unwrap();
            let prepared = policy
                .verify_routes(&state, 12.0, &routes, true, None)
                .0
                .unwrap()
                .choose(&state, 12.0, 0)
                .choice
                .unwrap();
            for shot in [ordinary, prepared] {
                assert_eq!(
                    (shot.predicted_victim, shot.velocity),
                    (Some(2), expected_velocity)
                );
            }
        }
    }

    #[test]
    fn prepared_endpoint_agrees_with_server_steps_through_a_fast_near_pass() {
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 240.0,
                y: 100.0,
                radius: 30.0,
                mass: 2700.0,
            }],
        };
        let start = Vec2::new(0.0, 134.0);
        let velocity = Vec2::new(24.0, 0.0);
        let time = 16;
        let shot = ShotObservation {
            player_id: 0,
            angle_degrees: 0.0,
            velocity: velocity.x,
            points: vec![Point { x: 0.0, y: 134.0 }],
        };
        let reference = crate::simulation::simulate_sampled_positions(
            &map,
            &shot,
            WorldParameters::default(),
            time + 1,
        )
        .unwrap()[time];
        let (endpoint, tangent) = tangent_endpoint(&map, None, start, velocity, time).unwrap();
        let error = (endpoint.x - reference.x).hypot(endpoint.y - reference.y);
        assert!(error < 0.015, "endpoint error was {error}");

        // These perturbations stay on the same side of each step-size decision.
        let delta = 1e-4;
        for (column, offset) in tangent
            .into_iter()
            .zip([Vec2::new(delta, 0.0), Vec2::new(0.0, delta)])
        {
            let shifted_endpoint = |sign: f64| {
                let v = Vec2::new(velocity.x + sign * offset.x, velocity.y + sign * offset.y);
                tangent_endpoint(&map, None, start, v, time).unwrap().0
            };
            let (plus, minus) = (shifted_endpoint(1.0), shifted_endpoint(-1.0));
            let x = (plus.x - minus.x) / (2.0 * delta);
            let y = (plus.y - minus.y) / (2.0 * delta);
            assert!((x - column.x).hypot(y - column.y) < 1e-6);
        }
    }

    #[test]
    fn fractional_prepared_route_fills_a_gap_without_displacing_an_integer_hit() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        // These long routes require a known field, outside the blind opener.
        state.set_map_belief(Some(MapBelief::new(PlanetMap { planets: vec![] }, None)));
        let angle = 0.5f64.to_radians();
        for (distance, fractional) in [(300.0, false), (650.0, true)] {
            state.set_player_position(
                2,
                Point {
                    x: (100.0 + distance * angle.cos()) as f32,
                    y: (100.0 - distance * angle.sin()) as f32,
                },
            );
            let routes = policy.prepare_routes(&state);
            let (verified, timing) = policy.verify_routes(&state, 24.0, &routes, true, None);
            let choice = verified.unwrap().choose(&state, 24.0, 0).choice.unwrap();
            assert_eq!(choice.predicted_victim, Some(2));
            assert_eq!(
                choice.angle_degrees.fract() != 0.0,
                fractional,
                "{choice:?}"
            );
            // Integer routes on the current belief only re-test their stored paths; a
            // fractional control is always simulated again.
            assert_eq!(timing.path_checks > 0, !fractional, "{timing:?}");
            assert_eq!(timing.simulations > 0, fractional, "{timing:?}");
        }
    }

    fn bent_field_state() -> BotState {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 400.0, y: 120.0 });
        state.set_player_position(3, Point { x: 150.0, y: 420.0 });
        state.set_map_belief(Some(MapBelief::new(
            PlanetMap {
                planets: vec![crate::protocol::Planet {
                    x: 250.0,
                    y: 160.0,
                    radius: 25.0,
                    mass: 1500.0,
                }],
            },
            None,
        )));
        state
    }

    #[test]
    fn a_route_on_the_current_belief_is_rechecked_on_its_stored_path_with_the_same_result() {
        let state = bent_field_state();
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        let (stored, stored_timing) = policy.verify_routes(&state, 50.0, &routes, true, None);
        // A newer belief version: every route is simulated again.
        let (fresh, fresh_timing) = policy.verify_routes(&state, 50.0, &routes, false, None);
        let (stored, fresh) = (stored.unwrap(), fresh.unwrap());
        assert_eq!(stored_timing.simulations, 0, "{stored_timing:?}");
        assert!(stored_timing.path_checks > 0, "{stored_timing:?}");
        assert_eq!(fresh_timing.path_checks, 0, "{fresh_timing:?}");
        assert_eq!(fresh_timing.simulations, stored_timing.path_checks);
        assert_eq!(stored.hits, fresh.hits);
        let choice = stored.choose(&state, 50.0, 0);
        assert!(choice.choice.is_some());
        assert_eq!(choice, fresh.choose(&state, 50.0, 0));
        // Lazy verification stops at the first race-safe hit, which is the best ranked one.
        assert_eq!(stored.hits.len(), 1);
        assert!(stored_timing.eligible > stored.hits.len());
    }

    #[test]
    fn fire_time_check_ignores_other_shots_but_not_our_inputs_or_any_move() {
        let state = bent_field_state();
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        let verified = policy
            .verify_routes(&state, 50.0, &routes, true, None)
            .0
            .unwrap();
        let shot = verified.choose(&state, 50.0, 0).choice.unwrap();
        let victim = shot.predicted_victim.unwrap();
        let other = 5 - victim;
        let changed = |change: &dyn Fn(&mut BotState)| {
            let mut later = state.clone();
            change(&mut later);
            verified.fire_time_change(shot, &later)
        };
        assert_eq!(changed(&|_| {}), None);
        // Another player's shot is not an input of this shot.
        assert_eq!(
            changed(&|s| s.observe_at(
                &ServerEvent::ShotBegin {
                    player_id: other,
                    angle: 90.0,
                    velocity: 20.0,
                },
                0,
            )),
            None
        );
        // A respawn far from the path still discards it: the player may have been intercepting
        // one of our projectiles, which could now reach our victim first.
        assert_eq!(
            changed(&|s| s.set_player_position(other, Point { x: 700.0, y: 500.0 })),
            Some("prepared_roster_changed")
        );
        let victim_at = state.player_positions[&victim].clone();
        assert_eq!(
            changed(&|s| s.set_player_position(
                victim,
                Point {
                    x: victim_at.x + 5.0,
                    ..victim_at.clone()
                }
            )),
            Some("victim_changed")
        );
        assert_eq!(
            changed(&|s| s.set_player_position(4, Point { x: 600.0, y: 100.0 })),
            Some("prepared_roster_changed")
        );
        assert_eq!(
            changed(&|s| s.observe_at(
                &ServerEvent::ShotBegin {
                    player_id: 1,
                    angle: 180.0,
                    velocity: 5.0,
                },
                0,
            )),
            Some("prepared_projectiles_changed")
        );
        assert_eq!(
            changed(&|s| s.set_player_position(1, Point { x: 90.0, y: 100.0 })),
            Some("prepared_own_changed")
        );
    }

    #[test]
    fn routes_are_prepared_without_energy_and_checked_for_current_energy_and_blockers() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        assert!(
            routes
                .iter()
                .any(|route| route.hit.velocity <= 12 && route.victim == 2)
        );
        let cheap_velocities = routes
            .iter()
            .filter(|route| route.victim == 2 && route.hit.velocity <= 12)
            .map(|route| route.hit.velocity)
            .collect::<BTreeSet<_>>();
        assert!(cheap_velocities.len() >= 2, "{cheap_velocities:?}");
        assert!(
            policy
                .verify_routes(&state, 1.0, &routes, true, None)
                .0
                .is_none()
        );
        let verified = policy
            .verify_routes(&state, 12.0, &routes, true, None)
            .0
            .unwrap();
        let shot = verified.choose(&state, 12.0, 0).choice.unwrap();
        assert_eq!(shot.predicted_victim, Some(2));
        assert!(shot.velocity <= 12);
        assert!(verified.choose(&state, 1.0, 0).choice.is_none());

        state.set_player_position(3, Point { x: 200.0, y: 100.0 });
        assert!(
            policy
                .verify_routes(&state, 12.0, &routes, true, None)
                .0
                .is_none()
        );

        state.set_player_position(2, Point { x: 305.0, y: 100.0 });
        assert!(
            policy
                .verify_routes(&state, 12.0, &routes, true, None)
                .0
                .is_none()
        );
    }

    #[test]
    fn prepared_routes_hold_fire_for_an_own_hit_beyond_the_race_horizon() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 1,
                angle: 0.0,
                velocity: 2.0,
            },
            0,
        );
        let verified = policy
            .verify_routes(&state, 24.0, &routes, true, None)
            .0
            .unwrap();
        let held = verified.choose(&state, 24.0, 0);
        assert_eq!(held.choice, None);
        assert_eq!(held.wait_reason, Some(WaitReason::OwnHitPending));

        state.set_player_position(3, Point { x: 100.0, y: 350.0 });
        let routes = policy.prepare_routes(&state);
        let verified = policy
            .verify_routes(&state, 24.0, &routes, true, None)
            .0
            .unwrap();
        let other = verified.choose(&state, 24.0, 0).choice.unwrap();
        assert_eq!(other.predicted_victim, Some(3));
    }

    #[test]
    fn a_covered_target_with_only_blocked_routes_falls_back_to_ordinary_search() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        // Our earlier shot climbs from (300, 300) to the target at (300, 100).
        state.set_player_position(1, Point { x: 300.0, y: 300.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 1,
                angle: 90.0,
                velocity: 2.0,
            },
            0,
        );
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        assert!(!routes.is_empty());
        let covered = policy
            .verify_routes(&state, 24.0, &routes, true, None)
            .0
            .unwrap();
        assert_eq!(
            covered.choose(&state, 24.0, 0).wait_reason,
            Some(WaitReason::OwnHitPending)
        );
        // A newcomer blocks every route: no prepared result, so ordinary search decides.
        state.set_player_position(3, Point { x: 200.0, y: 100.0 });
        assert!(
            policy
                .verify_routes(&state, 24.0, &routes, true, None)
                .0
                .is_none()
        );
    }

    #[test]
    fn prepared_choice_is_unchanged_when_another_players_shot_would_arrive_first() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        state.set_player_position(3, Point { x: 500.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        let verified = policy
            .verify_routes(&state, 12.0, &routes, true, None)
            .0
            .unwrap();
        let shot = verified.choose(&state, 12.0, 0).choice.unwrap();
        assert_eq!(shot.predicted_victim, Some(2));
        state.observe_at(
            &ServerEvent::ShotBegin {
                player_id: 3,
                angle: 180.0,
                velocity: 30.0,
            },
            0,
        );
        let verified = policy
            .verify_routes(&state, 12.0, &routes, true, None)
            .0
            .unwrap();
        assert_eq!(verified.choose(&state, 12.0, 20).choice, Some(shot));
        assert!(verified.can_fire(shot, state.step_rate(), 20));
        assert!(verified.choose(&state, 12.0, 201).choice.is_none());
    }

    #[test]
    fn residual_agreement_only_prefers_close_affordable_hits() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        state.set_player_position(2, Point { x: 300.0, y: 100.0 });
        let policy = TargetingPolicy::default();
        let routes = policy.prepare_routes(&state);
        let mut verified = policy
            .verify_routes(&state, 24.0, &routes, true, None)
            .0
            .unwrap();
        let selected = verified.choose(&state, 24.0, 0).choice.unwrap();
        let agrees = ShotChoice {
            velocity: selected.velocity + 1,
            flight_ticks: selected.flight_ticks + 4,
            ..selected
        };
        verified.hits = vec![selected, agrees];
        verified.residual_agreement = vec![
            (selected.velocity, selected.angle_degrees, false),
            (agrees.velocity, agrees.angle_degrees, true),
        ];
        let choose = |verified: &VerifiedRoutes, energy| {
            verified.choose(&state, energy, 0).choice.unwrap().velocity
        };
        assert_eq!(
            choose(&verified, f64::from(agrees.velocity)),
            agrees.velocity
        );
        assert_eq!(
            choose(&verified, f64::from(selected.velocity)),
            selected.velocity
        );
        verified.hits[1].flight_ticks += 1;
        assert_eq!(
            choose(&verified, f64::from(agrees.velocity)),
            selected.velocity
        );
    }
}

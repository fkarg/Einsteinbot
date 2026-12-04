//! Newton route proposals are generated before energy is known. Only revalidated paths
//! reach firing control, which ranks them using the latest ledger and race clock.
use super::*;
use crate::in_flight::{FlightPaths, PredictedKill, predict_kills_with_paths};
use std::cell::Cell;
use std::time::{Duration, Instant};

const MAX_TICKS: usize = 48;
const ENERGY_CAPS: [i32; 3] = [12, 24, 50];
const RESIDUAL_AGREEMENT_QUALITY_WINDOW_TICKS: f64 = 4.0;
const RESIDUAL_AGREEMENT_CHECKS: usize = 3;
const NEAR_PLANET_CLEARANCE: f64 = 20.0;
pub(crate) const VERIFICATION_AGE: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub struct PreparedRoute {
    velocity: i32,
    angle: f64,
    victim: u32,
    position: Point,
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
    pub eligible: usize,
    /// Full trajectory simulations of prepared routes.
    pub simulations: usize,
    /// Simulations plus diagnostics.
    pub confirm_us: u64,
    pub diagnostics_us: u64,
    pub race_us: u64,
    /// The whole fractional pass, when it runs (its confirms and races are also counted above).
    pub fractional_us: u64,
    pub agreement_us: u64,
    pub total_us: u64,
}

fn micros(since: Instant) -> u64 {
    since.elapsed().as_micros() as u64
}

pub struct VerifiedRoutes {
    hits: Vec<ShotChoice>,
    residual_agreement: Vec<(i32, f64, bool)>,
    kills: Vec<PredictedKill>,
    own: u32,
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

    fn ranked_hits(&self, state: &BotState, energy: f64, now_ms: i64) -> Vec<ShotChoice> {
        let ms_per_tick = 1000.0 / state.step_rate();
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
            let victim = hit.predicted_victim.expect("verified hits have a victim");
            let deadline = race_deadline(*hit, now_ms, ms_per_tick);
            let impact = deadline - ms_per_tick;
            hit.victim_energy = state.player_energy(victim, impact as i64);
            hit.victim_bounty = state.player_bounty(victim);
            hit.victim_doom = Some(doom_probability(&self.kills, victim, deadline));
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
    now_ms as f64 + FIRE_LATENCY_MS + shot.flight_ticks as f64 * ms_per_tick
}

fn roster(state: &BotState) -> Vec<(u32, Vec2)> {
    state
        .player_positions
        .iter()
        .map(|(&id, p)| (id, Vec2::new(f64::from(p.x), f64::from(p.y))))
        .collect()
}

impl TargetingPolicy {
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
                            let route = PreparedRoute {
                                velocity,
                                angle,
                                victim,
                                position: state.player_positions[&victim].clone(),
                            };
                            let Some(hit) = self.confirm_route(state, &players, &route, None)
                            else {
                                continue;
                            };
                            candidates.push((hit, route));
                        }
                    }
                }
            }
            routes.extend(
                candidates
                    .iter()
                    .filter(|(hit, route)| {
                        !candidates.iter().any(|(other, alternate)| {
                            (route.angle.fract() != 0.0 || alternate.angle.fract() == 0.0)
                                && dominates(other, hit)
                        })
                    })
                    .map(|(_, route)| route.clone()),
            );
        }
        routes
    }

    pub fn verify_routes(
        &self,
        state: &BotState,
        energy: f64,
        routes: &[PreparedRoute],
        paths: Option<&FlightPaths>,
    ) -> (Option<VerifiedRoutes>, VerificationTiming) {
        let started = Instant::now();
        let timing = Cell::new(VerificationTiming {
            routes: routes.len(),
            ..VerificationTiming::default()
        });
        let add = |update: &dyn Fn(&mut VerificationTiming)| {
            let mut t = timing.get();
            update(&mut t);
            timing.set(t);
        };
        let verified = self.verify_routes_timed(state, energy, routes, paths, &add);
        add(&|t| t.total_us = micros(started));
        (verified, timing.get())
    }

    fn verify_routes_timed(
        &self,
        state: &BotState,
        energy: f64,
        routes: &[PreparedRoute],
        paths: Option<&FlightPaths>,
        add: &dyn Fn(&dyn Fn(&mut VerificationTiming)),
    ) -> Option<VerifiedRoutes> {
        let own = state.own_id?;
        let origin = state.player_positions.get(&own)?;
        let now = state.clock_ms.unwrap_or_default();
        let players = roster(state);
        let eligible = |route: &&PreparedRoute| {
            energy >= f64::from(route.velocity)
                && state.player_positions.get(&route.victim) == Some(&route.position)
                && !state.is_known_shot(route.velocity, route.angle)
        };
        let empty = PlanetMap {
            planets: Vec::new(),
        };
        let map = state.map_belief.as_ref().map_or(&empty, |b| &b.map);
        let correction = self.route_correction(state.map_belief.as_ref());
        let rate = state.step_rate();
        let own_projectiles = state.own_projectiles().cloned().collect::<Vec<_>>();
        let verify = |fractional: bool| {
            let hits = routes
                .iter()
                .filter(|route| (route.angle.fract() != 0.0) == fractional)
                .filter(eligible)
                .filter_map(|route| {
                    let started = Instant::now();
                    let diagnostics = Cell::new(0);
                    let hit = self.confirm_route(state, &players, route, Some(&diagnostics));
                    add(&|t| {
                        t.eligible += 1;
                        t.simulations += 1;
                        t.confirm_us += micros(started);
                        t.diagnostics_us += diagnostics.get();
                    });
                    hit
                })
                .collect::<Vec<_>>();
            if hits.is_empty() {
                return None;
            }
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
            add(&|t| t.race_us += micros(race_started));
            Some(VerifiedRoutes {
                hits,
                residual_agreement: Vec::new(),
                kills,
                own,
                settings: self.settings,
                verified_at_ms: now,
            })
        };
        // Prefer exact and race-safe integer routes over the fractional set.
        let safe = |routes: &VerifiedRoutes| {
            routes
                .hits
                .iter()
                .any(|&hit| routes.can_fire(hit, rate, now))
        };
        let integer = verify(false);
        let mut verified = if integer.as_ref().is_some_and(safe) {
            integer
        } else {
            let started = Instant::now();
            let fractional = verify(true);
            add(&|t| t.fractional_us = micros(started));
            fractional.filter(safe).or(integer)
        }?;
        if verified.hits.len() > 1
            && let Some(field) = correction
            && let Some(short) = field.short_range()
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
                    (MAX_TICKS + 1).min(self.settings.max_simulation_ticks),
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
            add(&|t| t.agreement_us = micros(started));
        }
        Some(verified)
    }

    fn confirm_route(
        &self,
        state: &BotState,
        roster: &[(u32, Vec2)],
        route: &PreparedRoute,
        diagnostics: Option<&Cell<u64>>,
    ) -> Option<ShotChoice> {
        let own = state.own_id?;
        let origin = state.player_positions.get(&own)?;
        let empty = PlanetMap {
            planets: Vec::new(),
        };
        let belief = state.map_belief.as_ref();
        let map = belief.map_or(&empty, |b| &b.map);
        let correction = self.route_correction(belief);
        let path = simulate_corrected_targeting_shot(
            map,
            correction,
            &ShotObservation {
                player_id: own,
                angle_degrees: route.angle,
                velocity: f64::from(route.velocity),
                points: vec![origin.clone()],
            },
            self.world,
            (MAX_TICKS + 1).min(self.settings.max_simulation_ticks),
            roster,
            self.settings.target_radius,
        )
        .ok()?;
        if path.termination != Termination::PlayerCollision(route.victim) {
            return None;
        }
        let ticks = path.points.len();
        let end = &path.points[ticks - 1];
        let before = &path.points[ticks - 2];
        let dx = f64::from(end.x - before.x);
        let dy = f64::from(end.y - before.y);
        let length = dx.hypot(dy);
        let tx = f64::from(route.position.x - end.x);
        let ty = f64::from(route.position.y - end.y);
        let miss_distance = if length > 0.0 {
            (tx * dy - ty * dx).abs() / length
        } else {
            tx.hypot(ty)
        };
        let mut information_score = 0.0;
        let mut covered_fraction = 0.0;
        let mut contact_before_target = false;
        if let Some(diagnostics_us) = diagnostics {
            let started = Instant::now();
            let (_, passage) = roster
                .iter()
                .filter(|&&(id, _)| id != own)
                .map(|(_, target)| {
                    closest_path_passage(target, &path.points, self.settings.target_radius)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))?;
            let cells = path_cells(&path.points);
            let covered = cells.intersection(&state.covered_cells).count();
            information_score = (cells.len() - covered) as f64;
            covered_fraction = if cells.is_empty() {
                1.0
            } else {
                covered as f64 / cells.len() as f64
            };
            contact_before_target = map
                .planets
                .iter()
                .any(|planet| super::contact_before_target(planet, &path.points, passage))
                || belief.is_some_and(|b| b.contacts.any_before(&path.points, passage));
            diagnostics_us.set(micros(started));
        }
        Some(ShotChoice {
            velocity: route.velocity,
            angle_degrees: route.angle,
            miss_distance,
            information_score,
            covered_fraction,
            contact_before_target,
            reason: ShotReason::Hit,
            predicted_hit: true,
            predicted_victim: Some(route.victim),
            flight_ticks: ticks,
            uncertainty_available: belief.is_some_and(|b| b.parameter_covariance.is_some()),
            victim_doom: None,
            doomed_hits_skipped: 0,
            victim_energy: None,
            victim_bounty: None,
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
    fn launch_energy_weight_trades_flight_ticks_for_a_cheaper_verified_hit() {
        let mut state = BotState::default();
        state.observe(&ServerEvent::OwnId { player_id: 1 });
        state.set_player_position(1, Point { x: 100.0, y: 100.0 });
        let target = Point { x: 304.0, y: 100.0 };
        state.set_player_position(2, target.clone());
        let routes = [12, 7].map(|velocity| PreparedRoute {
            velocity,
            angle: 0.0,
            victim: 2,
            position: target.clone(),
        });
        for (settings, expected_velocity) in [
            ("{}", 12),
            (r#"{"velocity_cost_ticks":4.0}"#, 7),
            (r#"{"velocity_cost_ticks":4.0,"flight_cost_scale":4.0}"#, 12),
        ] {
            let policy = TargetingPolicy::new(serde_json::from_str(settings).unwrap());
            let ordinary = policy.choose(&state, 12.0).unwrap();
            let prepared = policy
                .verify_routes(&state, 12.0, &routes, None)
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
            let choice = policy
                .verify_routes(&state, 24.0, &routes, None)
                .0
                .unwrap()
                .choose(&state, 24.0, 0)
                .choice
                .unwrap();
            assert_eq!(choice.predicted_victim, Some(2));
            assert_eq!(
                choice.angle_degrees.fract() != 0.0,
                fractional,
                "{choice:?}"
            );
        }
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
                .any(|route| route.velocity <= 12 && route.victim == 2)
        );
        let cheap_velocities = routes
            .iter()
            .filter(|route| route.victim == 2 && route.velocity <= 12)
            .map(|route| route.velocity)
            .collect::<BTreeSet<_>>();
        assert!(cheap_velocities.len() >= 2, "{cheap_velocities:?}");
        assert!(policy.verify_routes(&state, 1.0, &routes, None).0.is_none());
        let verified = policy.verify_routes(&state, 12.0, &routes, None).0.unwrap();
        let shot = verified.choose(&state, 12.0, 0).choice.unwrap();
        assert_eq!(shot.predicted_victim, Some(2));
        assert!(shot.velocity <= 12);
        assert!(verified.choose(&state, 1.0, 0).choice.is_none());

        state.set_player_position(3, Point { x: 200.0, y: 100.0 });
        assert!(
            policy
                .verify_routes(&state, 12.0, &routes, None)
                .0
                .is_none()
        );

        state.set_player_position(2, Point { x: 305.0, y: 100.0 });
        assert!(
            policy
                .verify_routes(&state, 12.0, &routes, None)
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
        let verified = policy.verify_routes(&state, 24.0, &routes, None).0.unwrap();
        let held = verified.choose(&state, 24.0, 0);
        assert_eq!(held.choice, None);
        assert_eq!(held.wait_reason, Some(WaitReason::OwnHitPending));

        state.set_player_position(3, Point { x: 100.0, y: 350.0 });
        let routes = policy.prepare_routes(&state);
        let verified = policy.verify_routes(&state, 24.0, &routes, None).0.unwrap();
        let other = verified.choose(&state, 24.0, 0).choice.unwrap();
        assert_eq!(other.predicted_victim, Some(3));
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
        let verified = policy.verify_routes(&state, 12.0, &routes, None).0.unwrap();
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
        let verified = policy.verify_routes(&state, 12.0, &routes, None).0.unwrap();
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
        let mut verified = policy.verify_routes(&state, 24.0, &routes, None).0.unwrap();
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

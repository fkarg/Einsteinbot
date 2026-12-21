mod gravity;
use crate::estimator::{ResidualCorrection, ResidualCursor};
use crate::map::{GravitySoa, PlanetMap, SOA_MIN_PLANETS, Vec2};
use crate::protocol::{Point, ServerEvent};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldParameters {
    pub battlefield_width: f64,
    pub battlefield_height: f64,
    pub margin: f64,
    pub substeps_per_tick: usize,
}

impl Default for WorldParameters {
    fn default() -> Self {
        const AREA: f64 = 2_000_000.0;
        Self {
            battlefield_width: (AREA * 16.0 / 9.0).sqrt(),
            battlefield_height: (AREA * 9.0 / 16.0).sqrt(),
            margin: 500.0,
            substeps_per_tick: 25,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShotObservation {
    pub player_id: u32,
    pub angle_degrees: f64,
    pub velocity: f64,
    pub points: Vec<Point>,
}

impl TryFrom<&ServerEvent> for ShotObservation {
    type Error = &'static str;

    fn try_from(event: &ServerEvent) -> Result<Self, Self::Error> {
        match event {
            ServerEvent::ShotFin {
                player_id,
                angle,
                velocity,
                points,
            } => Ok(Self {
                player_id: *player_id,
                angle_degrees: *angle,
                velocity: *velocity,
                points: points.clone(),
            }),
            _ => Err("event is not a completed shot with launch parameters"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Termination {
    PlanetCollision(usize),
    PlayerCollision(u32),
    BattlefieldMargin,
    SampleLimit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PredictedTrajectory {
    pub points: Vec<Point>,
    pub termination: Termination,
}

/// Exact substep positions through the first planet or world exit, or through the first hit
/// on the players given to `integrate`. The flight cache passes no players, so respawns need no
/// new integration; prepared routes stop at their victim and are re-tested on later rosters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectilePath {
    positions: Vec<Vec2>,
    /// Per-tick `[min_x, max_x, min_y, max_y]` bounding box of `positions` chunks of `substeps_per_tick`.
    tick_bounds: Vec<[f64; 4]>,
    substeps_per_tick: usize,
    terminated: bool,
    /// First player hit encountered during `integrate` when `stop_at` was non-empty.
    initial_hit: Option<(u32, usize)>,
    /// Exact `(position, velocity, acceleration)` after the last substep when `!terminated`,
    /// enabling bit-exact incremental extension as forecast horizons advance.
    end_state: Option<(Vec2, Vec2, Vec2)>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static TARGETING_SUBSTEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionResidual {
    pub observed: Vec2,
    pub predicted: Vec2,
    pub dx: f64,
    pub dy: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrajectoryResiduals {
    pub samples: Vec<PositionResidual>,
    pub rmse: f64,
    pub unmatched_observed: usize,
    pub unmatched_predicted: usize,
}

pub fn simulate_shot(
    map: &PlanetMap,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
) -> Result<PredictedTrajectory, String> {
    simulate_shot_with_players(map, None, shot, world, max_samples, &[], 0.0)
}

/// Simulate collisions against the latest known player positions, in server slot order.
/// Positions are snapshots: the server may move players while the shot is in flight.
pub fn simulate_targeting_shot(
    map: &PlanetMap,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
) -> Result<PredictedTrajectory, String> {
    simulate_shot_with_players(map, None, shot, world, max_samples, players, player_radius)
}

/// `simulate_targeting_shot` with the residual correction added to the planets' field
/// (`ResidualCorrection::at`, zero inside planet disks).
pub fn simulate_corrected_targeting_shot(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
) -> Result<PredictedTrajectory, String> {
    simulate_shot_with_players(
        map,
        correction,
        shot,
        world,
        max_samples,
        players,
        player_radius,
    )
}

fn simulate_shot_with_players(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
) -> Result<PredictedTrajectory, String> {
    if map.planets.len() >= SOA_MIN_PLANETS
        && let Some(soa) = GravitySoa::from_planets(&map.planets)
    {
        let mut cursor = correction.map(ResidualCorrection::cursor);
        return simulate_with_field(
            shot,
            world,
            max_samples,
            players,
            player_radius,
            |position, check_collision| {
                let (mut a, collision) = if check_collision {
                    soa.acceleration_sample::<true>(position)
                } else {
                    soa.acceleration_sample::<false>(position)
                }
                .map_err(|error| error.to_string())?;
                if let Some(cursor) = cursor.as_mut() {
                    let c = cursor.at(position);
                    a.x += c.x;
                    a.y += c.y;
                }
                Ok((a, collision))
            },
        );
    }
    let single = || {
        exact_shot::<false>(
            map,
            correction,
            shot,
            world,
            max_samples,
            players,
            player_radius,
        )
    };
    // Calibrate on substantial fields when planet count exceeds inline SoA capacity.
    if map.planets.len() < 12 {
        return single();
    }
    gravity::select(single, || {
        exact_shot::<true>(
            map,
            correction,
            shot,
            world,
            max_samples,
            players,
            player_radius,
        )
    })
}

fn exact_shot<const PAIRED: bool>(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
) -> Result<PredictedTrajectory, String> {
    let mut cursor = correction.map(ResidualCorrection::cursor);
    simulate_with_field(
        shot,
        world,
        max_samples,
        players,
        player_radius,
        |position, check_collision| {
            if check_collision {
                field_with_cursor::<true, PAIRED>(map, cursor.as_mut(), position)
            } else {
                field_with_cursor::<false, false>(map, cursor.as_mut(), position)
            }
        },
    )
}

/// Fast 1-division SoA planet field for offline wave ray tracing.
pub(crate) struct FastPlanetField {
    x: Vec<f64>,
    y: Vec<f64>,
    mass: Vec<f64>,
    radius_sq: Vec<f64>,
}

impl FastPlanetField {
    pub(crate) fn new(map: &PlanetMap) -> Self {
        let n = map.planets.len();
        let mut x = Vec::with_capacity(n);
        let mut y = Vec::with_capacity(n);
        let mut mass = Vec::with_capacity(n);
        let mut radius_sq = Vec::with_capacity(n);
        for p in &map.planets {
            x.push(p.x);
            y.push(p.y);
            mass.push(p.mass);
            radius_sq.push(p.radius * p.radius);
        }
        Self {
            x,
            y,
            mass,
            radius_sq,
        }
    }

    #[inline]
    pub(crate) fn sample<const CHECK_COLLISION: bool>(
        &self,
        correction: Option<&ResidualCorrection>,
        position: Vec2,
    ) -> Result<(Vec2, Option<usize>), String> {
        let n = self.x.len();
        let mut ax = 0.0;
        let mut ay = 0.0;
        let mut collision = None;
        let mut i = 0;
        while i + 1 < n {
            let dx0 = self.x[i] - position.x;
            let dy0 = self.y[i] - position.y;
            let r2_0 = dx0 * dx0 + dy0 * dy0;
            let dx1 = self.x[i + 1] - position.x;
            let dy1 = self.y[i + 1] - position.y;
            let r2_1 = dx1 * dx1 + dy1 * dy1;
            let r0 = r2_0.sqrt();
            let r1 = r2_1.sqrt();
            if r0 == 0.0 {
                return Err(format!("field is singular at planet {} center", i));
            }
            if r1 == 0.0 {
                return Err(format!("field is singular at planet {} center", i + 1));
            }
            let inv_r3_0 = self.mass[i] / (r2_0 * r0);
            let inv_r3_1 = self.mass[i + 1] / (r2_1 * r1);
            ax += dx0 * inv_r3_0 + dx1 * inv_r3_1;
            ay += dy0 * inv_r3_0 + dy1 * inv_r3_1;
            if CHECK_COLLISION && collision.is_none() {
                if r2_0 <= self.radius_sq[i] {
                    collision = Some(i);
                } else if r2_1 <= self.radius_sq[i + 1] {
                    collision = Some(i + 1);
                }
            }
            i += 2;
        }
        if i < n {
            let dx = self.x[i] - position.x;
            let dy = self.y[i] - position.y;
            let r2 = dx * dx + dy * dy;
            let r = r2.sqrt();
            if r == 0.0 {
                return Err(format!("field is singular at planet {} center", i));
            }
            let inv_r3 = self.mass[i] / (r2 * r);
            ax += dx * inv_r3;
            ay += dy * inv_r3;
            if CHECK_COLLISION && collision.is_none() && r2 <= self.radius_sq[i] {
                collision = Some(i);
            }
        }
        if let Some(correction) = correction {
            let residual = correction.at(position);
            ax += residual.x;
            ay += residual.y;
        }
        Ok((Vec2::new(ax, ay), collision))
    }
}

/// Offline proposal simulation. An approximation may supply the planet gravity only
/// where the lookup guarantees the point is outside every planet disk. Returning
/// `None` uses the ordinary gravity and collision calculation. Residual correction
/// still runs on every sample.
pub fn simulate_wave_ray(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    mut approximate: impl FnMut(Vec2) -> Option<Vec2>,
) -> Result<PredictedTrajectory, String> {
    let fast = FastPlanetField::new(map);
    simulate_with_field(
        shot,
        world,
        max_samples,
        &[],
        0.0,
        |position, check_collision| {
            if let Some(mut gravity) = approximate(position) {
                if let Some(correction) = correction {
                    let residual = correction.at(position);
                    gravity.x += residual.x;
                    gravity.y += residual.y;
                }
                Ok((gravity, None))
            } else if check_collision {
                fast.sample::<true>(correction, position)
            } else {
                fast.sample::<false>(correction, position)
            }
        },
    )
}

/// Batch wave ray simulation reusing a pre-built SoA field, cached launch acceleration,
/// and caller-owned scratch point buffer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn simulate_wave_ray_batch(
    fast: &FastPlanetField,
    correction: Option<&ResidualCorrection>,
    origin: Vec2,
    origin_point: Point,
    origin_acceleration: Vec2,
    velocity_mag: f64,
    angle_degrees: f64,
    world: WorldParameters,
    max_samples: usize,
    scratch: &mut Vec<Point>,
    mut approximate: impl FnMut(Vec2) -> Option<Vec2>,
) -> Result<Termination, String> {
    if world.substeps_per_tick == 0 {
        return Err("substeps per tick must be nonzero".to_owned());
    }
    let angle = angle_degrees.to_radians();
    let mut position = origin;
    let mut velocity = Vec2::new(velocity_mag * angle.cos(), -velocity_mag * angle.sin());
    let mut acceleration = origin_acceleration;
    scratch.clear();
    scratch.push(origin_point);
    let max_samples = max_samples.max(1);
    let dt = 1.0 / world.substeps_per_tick as f64;
    let half_dt = 0.5 * dt;
    let half_dt2 = 0.5 * dt * dt;

    while scratch.len() < max_samples {
        for _ in 0..world.substeps_per_tick {
            let next_position = Vec2::new(
                position.x + velocity.x * dt + acceleration.x * half_dt2,
                position.y + velocity.y * dt + acceleration.y * half_dt2,
            );
            let (next_acceleration, collision) =
                if let Some(mut gravity) = approximate(next_position) {
                    if let Some(correction) = correction {
                        let residual = correction.at(next_position);
                        gravity.x += residual.x;
                        gravity.y += residual.y;
                    }
                    (gravity, None)
                } else {
                    fast.sample::<true>(correction, next_position)?
                };
            velocity.x += (acceleration.x + next_acceleration.x) * half_dt;
            velocity.y += (acceleration.y + next_acceleration.y) * half_dt;
            position = next_position;
            acceleration = next_acceleration;

            if let Some(planet_index) = collision {
                scratch.push(to_point(position));
                return Ok(Termination::PlanetCollision(planet_index));
            }
            if outside_world(position, world) {
                scratch.push(to_point(position));
                return Ok(Termination::BattlefieldMargin);
            }
        }
        scratch.push(to_point(position));
    }
    Ok(Termination::SampleLimit)
}

/// Zero-allocation, single-pass exact simulation for in-flight kill forecasting.
/// Matches `predict_kills_with_paths`'s 3-attempt past-hit ignoring semantics exactly.
#[allow(clippy::too_many_arguments)]
pub(crate) fn simulate_first_future_hit(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    source: u32,
    launch: &Point,
    velocity_mag: f64,
    angle_degrees: f64,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
    begun_ms: i64,
    now_ms: i64,
    ms_per_tick: f64,
) -> Option<(u32, usize)> {
    if map.planets.len() >= SOA_MIN_PLANETS
        && let Some(soa) = GravitySoa::from_planets(&map.planets)
    {
        let mut cursor = correction.map(ResidualCorrection::cursor);
        return simulate_first_future_hit_with_field(
            source,
            launch,
            velocity_mag,
            angle_degrees,
            world,
            max_samples,
            players,
            player_radius,
            begun_ms,
            now_ms,
            ms_per_tick,
            |position, check_collision| {
                let (mut a, collision) = if check_collision {
                    soa.acceleration_sample::<true>(position)
                } else {
                    soa.acceleration_sample::<false>(position)
                }
                .map_err(|error| error.to_string())?;
                if let Some(cursor) = cursor.as_mut() {
                    let c = cursor.at(position);
                    a.x += c.x;
                    a.y += c.y;
                }
                Ok((a, collision))
            },
        );
    }
    let single = || {
        let mut cursor = correction.map(ResidualCorrection::cursor);
        simulate_first_future_hit_with_field(
            source,
            launch,
            velocity_mag,
            angle_degrees,
            world,
            max_samples,
            players,
            player_radius,
            begun_ms,
            now_ms,
            ms_per_tick,
            |position, check_collision| {
                if check_collision {
                    field_with_cursor::<true, false>(map, cursor.as_mut(), position)
                } else {
                    field_with_cursor::<false, false>(map, cursor.as_mut(), position)
                }
            },
        )
    };
    if map.planets.len() < 12 {
        return single();
    }
    gravity::select(single, || {
        let mut cursor = correction.map(ResidualCorrection::cursor);
        simulate_first_future_hit_with_field(
            source,
            launch,
            velocity_mag,
            angle_degrees,
            world,
            max_samples,
            players,
            player_radius,
            begun_ms,
            now_ms,
            ms_per_tick,
            |position, check_collision| {
                if check_collision {
                    field_with_cursor::<true, true>(map, cursor.as_mut(), position)
                } else {
                    field_with_cursor::<false, false>(map, cursor.as_mut(), position)
                }
            },
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn simulate_first_future_hit_with_field(
    source: u32,
    launch: &Point,
    velocity_mag: f64,
    angle_degrees: f64,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
    begun_ms: i64,
    now_ms: i64,
    ms_per_tick: f64,
    mut sample: impl FnMut(Vec2, bool) -> Result<(Vec2, Option<usize>), String>,
) -> Option<(u32, usize)> {
    if world.substeps_per_tick == 0 || players.is_empty() {
        return None;
    }
    // Without the shooter in `players`, `left_source` can never become true.
    if !players.iter().any(|&(id, _)| id == source) {
        return None;
    }
    let mut position = Vec2::new(f64::from(launch.x), f64::from(launch.y));
    let angle = angle_degrees.to_radians();
    let mut velocity = Vec2::new(velocity_mag * angle.cos(), -velocity_mag * angle.sin());
    let (mut acceleration, _) = sample(position, false).ok()?;
    let max_ticks = max_samples.saturating_sub(1);
    let mut left_source = false;
    let radius_sq = player_radius * player_radius;
    let leave_radius_sq = (player_radius + 1.0) * (player_radius + 1.0);
    let now_f = now_ms as f64;
    let begun_f = begun_ms as f64;
    let mut ignored = [0_u32; 2];
    let mut ignored_count = 0_usize;

    for tick in 1..=max_ticks {
        let is_future = begun_f + tick as f64 * ms_per_tick > now_f;
        for _ in 0..world.substeps_per_tick {
            #[cfg(test)]
            TARGETING_SUBSTEPS.with(|count| count.set(count.get() + 1));
            let collision = step_with_field(
                &mut position,
                &mut velocity,
                &mut acceleration,
                world.substeps_per_tick,
                |p| sample(p, true),
            )
            .ok()?;
            if collision.is_some() {
                return None;
            }
            for &(player_id, player_pos) in players {
                if (ignored_count > 0 && player_id == ignored[0])
                    || (ignored_count > 1 && player_id == ignored[1])
                {
                    continue;
                }
                let dx = position.x - player_pos.x;
                let dy = position.y - player_pos.y;
                let d2 = dx * dx + dy * dy;
                if left_source && d2 <= radius_sq {
                    if is_future {
                        return Some((player_id, tick));
                    }
                    if player_id == source || ignored_count == 2 {
                        return None;
                    }
                    ignored[ignored_count] = player_id;
                    ignored_count += 1;
                    continue;
                }
                if player_id == source && d2 > leave_radius_sq {
                    left_source = true;
                }
            }
            if outside_world(position, world) {
                return None;
            }
        }
    }
    None
}

fn simulate_with_field(
    shot: &ShotObservation,
    world: WorldParameters,
    max_samples: usize,
    players: &[(u32, Vec2)],
    player_radius: f64,
    mut sample: impl FnMut(Vec2, bool) -> Result<(Vec2, Option<usize>), String>,
) -> Result<PredictedTrajectory, String> {
    if world.substeps_per_tick == 0 {
        return Err("substeps per tick must be nonzero".to_owned());
    }

    let (mut position, mut velocity) = launch_kinematics(shot)?;
    let (mut acceleration, _) = sample(position, false)?;
    let max_samples = max_samples.max(1);
    let mut points = Vec::with_capacity(max_samples.min(256));
    points.push(Point {
        x: position.x as f32,
        y: position.y as f32,
    });
    let mut left_source = false;

    while points.len() < max_samples {
        for _ in 0..world.substeps_per_tick {
            #[cfg(test)]
            TARGETING_SUBSTEPS.with(|count| count.set(count.get() + 1));
            let collision = step_with_field(
                &mut position,
                &mut velocity,
                &mut acceleration,
                world.substeps_per_tick,
                |position| sample(position, true),
            )?;

            if let Some(planet_index) = collision {
                points.push(to_point(position));
                return Ok(PredictedTrajectory {
                    points,
                    termination: Termination::PlanetCollision(planet_index),
                });
            }

            if let Some(player) = player_collision(
                position,
                players,
                shot.player_id,
                player_radius,
                &mut left_source,
            ) {
                points.push(to_point(position));
                return Ok(PredictedTrajectory {
                    points,
                    termination: Termination::PlayerCollision(player),
                });
            }

            if outside_world(position, world) {
                points.push(to_point(position));
                return Ok(PredictedTrajectory {
                    points,
                    termination: Termination::BattlefieldMargin,
                });
            }
        }

        points.push(to_point(position));
    }

    Ok(PredictedTrajectory {
        points,
        termination: Termination::SampleLimit,
    })
}

fn launch_kinematics(shot: &ShotObservation) -> Result<(Vec2, Vec2), String> {
    let start = shot
        .points
        .first()
        .ok_or("shot observation has no launch position")?;
    let position = Vec2::new(f64::from(start.x), f64::from(start.y));
    let angle = shot.angle_degrees.to_radians();
    let velocity = Vec2::new(shot.velocity * angle.cos(), -shot.velocity * angle.sin());
    Ok((position, velocity))
}

fn player_collision(
    position: Vec2,
    players: &[(u32, Vec2)],
    source: u32,
    radius: f64,
    left_source: &mut bool,
) -> Option<u32> {
    for (player_id, player_position) in players {
        let distance_squared =
            (position.x - player_position.x).powi(2) + (position.y - player_position.y).powi(2);
        if *left_source && distance_squared <= radius * radius {
            return Some(*player_id);
        }
        if *player_id == source && distance_squared > (radius + 1.0).powi(2) {
            *left_source = true;
        }
    }
    None
}

fn outside_world(position: Vec2, world: WorldParameters) -> bool {
    position.x < -world.margin
        || position.x > world.battlefield_width + world.margin
        || position.y < -world.margin
        || position.y > world.battlefield_height + world.margin
}

impl ProjectilePath {
    pub(crate) fn integrate(
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        shot: &ShotObservation,
        world: WorldParameters,
        samples: usize,
        stop_at: &[(u32, Vec2)],
        player_radius: f64,
    ) -> Option<Self> {
        if map.planets.len() >= SOA_MIN_PLANETS
            && let Some(soa) = GravitySoa::from_planets(&map.planets)
        {
            let mut cursor = correction.map(ResidualCorrection::cursor);
            return Self::integrate_with_field(
                shot,
                world,
                samples,
                stop_at,
                player_radius,
                |position, check_collision| {
                    let (mut a, collision) = if check_collision {
                        soa.acceleration_sample::<true>(position)
                    } else {
                        soa.acceleration_sample::<false>(position)
                    }
                    .map_err(|error| error.to_string())?;
                    if let Some(cursor) = cursor.as_mut() {
                        let c = cursor.at(position);
                        a.x += c.x;
                        a.y += c.y;
                    }
                    Ok((a, collision))
                },
            );
        }
        let single = || {
            let mut cursor = correction.map(ResidualCorrection::cursor);
            Self::integrate_with_field(
                shot,
                world,
                samples,
                stop_at,
                player_radius,
                |position, check_collision| {
                    if check_collision {
                        field_with_cursor::<true, false>(map, cursor.as_mut(), position)
                    } else {
                        field_with_cursor::<false, false>(map, cursor.as_mut(), position)
                    }
                },
            )
        };
        if map.planets.len() < 12 {
            return single();
        }
        gravity::select(single, || {
            let mut cursor = correction.map(ResidualCorrection::cursor);
            Self::integrate_with_field(
                shot,
                world,
                samples,
                stop_at,
                player_radius,
                |position, check_collision| {
                    if check_collision {
                        field_with_cursor::<true, true>(map, cursor.as_mut(), position)
                    } else {
                        field_with_cursor::<false, false>(map, cursor.as_mut(), position)
                    }
                },
            )
        })
    }

    fn integrate_with_field(
        shot: &ShotObservation,
        world: WorldParameters,
        samples: usize,
        stop_at: &[(u32, Vec2)],
        player_radius: f64,
        mut sample: impl FnMut(Vec2, bool) -> Result<(Vec2, Option<usize>), String>,
    ) -> Option<Self> {
        if world.substeps_per_tick == 0 {
            return None;
        }
        let (mut position, mut velocity) = launch_kinematics(shot).ok()?;
        let (mut acceleration, _) = sample(position, false).ok()?;
        let substeps_per_tick = world.substeps_per_tick;
        let max_ticks = samples.saturating_sub(1);
        let max_substeps = max_ticks * substeps_per_tick;
        let mut path = Self {
            positions: Vec::with_capacity(max_substeps.min(64 * 25)),
            tick_bounds: Vec::with_capacity(max_ticks.min(64)),
            substeps_per_tick,
            terminated: false,
            initial_hit: None,
            end_state: None,
        };
        let mut left_source = false;
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut sub_in_tick = 0_usize;

        for substep in 0..max_substeps {
            let planet = step_with_field(
                &mut position,
                &mut velocity,
                &mut acceleration,
                substeps_per_tick,
                |p| sample(p, true),
            )
            .ok()?;
            if planet.is_some() {
                // The reference simulator gives planet collision precedence.
                path.terminated = true;
                break;
            }
            path.positions.push(position);
            min_x = min_x.min(position.x);
            max_x = max_x.max(position.x);
            min_y = min_y.min(position.y);
            max_y = max_y.max(position.y);
            sub_in_tick += 1;
            if sub_in_tick == substeps_per_tick {
                path.tick_bounds.push([min_x, max_x, min_y, max_y]);
                min_x = f64::INFINITY;
                max_x = f64::NEG_INFINITY;
                min_y = f64::INFINITY;
                max_y = f64::NEG_INFINITY;
                sub_in_tick = 0;
            }
            let hit = player_collision(
                position,
                stop_at,
                shot.player_id,
                player_radius,
                &mut left_source,
            );
            if let Some(victim) = hit {
                path.initial_hit = Some((victim, substep));
                path.terminated = true;
                break;
            }
            // The exit point itself can still hit a player.
            if outside_world(position, world) {
                path.terminated = true;
                break;
            }
        }
        if sub_in_tick > 0 {
            path.tick_bounds.push([min_x, max_x, min_y, max_y]);
        }
        if !path.terminated && stop_at.is_empty() {
            path.end_state = Some((position, velocity, acceleration));
        }
        Some(path)
    }

    /// Incrementally extend an unterminated, player-agnostic path to cover `samples` ticks.
    /// Produces the bit-exact same substeps as integrating to `samples` from scratch.
    pub(crate) fn extend(
        &mut self,
        map: &PlanetMap,
        correction: Option<&ResidualCorrection>,
        world: WorldParameters,
        samples: usize,
    ) -> bool {
        if self.covers(samples) {
            return true;
        }
        if self.substeps_per_tick != world.substeps_per_tick {
            return false;
        }
        if map.planets.len() >= SOA_MIN_PLANETS
            && let Some(soa) = GravitySoa::from_planets(&map.planets)
        {
            let mut cursor = correction.map(ResidualCorrection::cursor);
            return self.extend_with_field(world, samples, |position, check_collision| {
                let (mut a, collision) = if check_collision {
                    soa.acceleration_sample::<true>(position)
                } else {
                    soa.acceleration_sample::<false>(position)
                }
                .map_err(|error| error.to_string())?;
                if let Some(cursor) = cursor.as_mut() {
                    let c = cursor.at(position);
                    a.x += c.x;
                    a.y += c.y;
                }
                Ok((a, collision))
            });
        }
        let mut cursor = correction.map(ResidualCorrection::cursor);
        self.extend_with_field(world, samples, |position, check_collision| {
            if check_collision {
                field_with_cursor::<true, false>(map, cursor.as_mut(), position)
            } else {
                field_with_cursor::<false, false>(map, cursor.as_mut(), position)
            }
        })
    }

    fn extend_with_field(
        &mut self,
        world: WorldParameters,
        samples: usize,
        mut sample: impl FnMut(Vec2, bool) -> Result<(Vec2, Option<usize>), String>,
    ) -> bool {
        let Some((mut position, mut velocity, mut acceleration)) = self.end_state.take() else {
            return false;
        };
        let substeps_per_tick = self.substeps_per_tick;
        let target_substeps = self.substeps(samples);
        let remaining = target_substeps.saturating_sub(self.positions.len());
        if remaining == 0 {
            self.end_state = Some((position, velocity, acceleration));
            return true;
        }
        let start_len = self.positions.len();
        let start_bounds = self.tick_bounds.len();
        self.positions.reserve(remaining);
        self.tick_bounds
            .reserve(remaining.div_ceil(substeps_per_tick));
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut sub_in_tick = 0_usize;

        for _ in 0..remaining {
            let Ok(planet) = step_with_field(
                &mut position,
                &mut velocity,
                &mut acceleration,
                substeps_per_tick,
                |p| sample(p, true),
            ) else {
                // Roll back partial extension on singularity so fallback stays exact.
                self.positions.truncate(start_len);
                self.tick_bounds.truncate(start_bounds);
                return false;
            };
            if planet.is_some() {
                self.terminated = true;
                break;
            }
            self.positions.push(position);
            min_x = min_x.min(position.x);
            max_x = max_x.max(position.x);
            min_y = min_y.min(position.y);
            max_y = max_y.max(position.y);
            sub_in_tick += 1;
            if sub_in_tick == substeps_per_tick {
                self.tick_bounds.push([min_x, max_x, min_y, max_y]);
                min_x = f64::INFINITY;
                max_x = f64::NEG_INFINITY;
                min_y = f64::INFINITY;
                max_y = f64::NEG_INFINITY;
                sub_in_tick = 0;
            }
            if outside_world(position, world) {
                self.terminated = true;
                break;
            }
        }
        if sub_in_tick > 0 {
            self.tick_bounds.push([min_x, max_x, min_y, max_y]);
        }
        if !self.terminated {
            self.end_state = Some((position, velocity, acceleration));
        }
        true
    }

    pub(crate) fn initial_hit(&self) -> Option<(u32, usize)> {
        let (victim, index) = self.initial_hit?;
        Some((victim, index / self.substeps_per_tick + 1))
    }

    /// The per-tick samples `simulate_corrected_targeting_shot` reports for this path: the
    /// launch, each completed tick, and the final position when the path ends inside a tick.
    pub(crate) fn tick_points(&self, launch: Point) -> Vec<Point> {
        let last = self.positions.len().checked_sub(1);
        let full_ticks = last.map_or(0, |last| {
            if self.terminated {
                last / self.substeps_per_tick
            } else {
                self.positions.len() / self.substeps_per_tick
            }
        });
        let mut points = Vec::with_capacity(1 + full_ticks + usize::from(self.terminated));
        points.push(launch);
        points.extend(
            (1..=full_ticks)
                .map(|tick| to_point(self.positions[tick * self.substeps_per_tick - 1])),
        );
        if self.terminated
            && let Some(last) = last
        {
            points.push(to_point(self.positions[last]));
        }
        points
    }

    fn substeps(&self, samples: usize) -> usize {
        samples.saturating_sub(1) * self.substeps_per_tick
    }

    pub(crate) fn covers(&self, samples: usize) -> bool {
        self.terminated || self.positions.len() >= self.substeps(samples)
    }

    pub(crate) fn first_hit(
        &self,
        source: u32,
        players: &[(u32, Vec2)],
        radius: f64,
        samples: usize,
    ) -> Option<(u32, usize)> {
        let (victim, index) = self.first_hit_substep(source, players, radius, samples)?;
        Some((victim, index / self.substeps_per_tick + 1))
    }

    /// Single-pass future hit query matching `predict_kills_with_paths` with per-tick AABB skip.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn first_future_hit(
        &self,
        source: u32,
        players: &[(u32, Vec2)],
        radius: f64,
        samples: usize,
        begun_ms: i64,
        now_ms: i64,
        ms_per_tick: f64,
    ) -> Option<(u32, usize)> {
        if players.is_empty() || !players.iter().any(|&(id, _)| id == source) {
            return None;
        }
        let max_substeps = self.substeps(samples).min(self.positions.len());
        let step = self.substeps_per_tick;
        let radius_sq = radius * radius;
        let leave_radius_sq = (radius + 1.0) * (radius + 1.0);
        let now_f = now_ms as f64;
        let begun_f = begun_ms as f64;
        let mut left_source = false;
        let mut ignored = [0_u32; 2];
        let mut ignored_count = 0_usize;

        let num_ticks = max_substeps.div_ceil(step);
        for tick_idx in 0..num_ticks {
            let start = tick_idx * step;
            let end = (start + step).min(max_substeps);
            if left_source {
                let [min_x, max_x, min_y, max_y] = self.tick_bounds[tick_idx];
                let any_near = players.iter().any(|&(id, pos)| {
                    !((ignored_count > 0 && id == ignored[0])
                        || (ignored_count > 1 && id == ignored[1]))
                        && pos.x >= min_x - radius
                        && pos.x <= max_x + radius
                        && pos.y >= min_y - radius
                        && pos.y <= max_y + radius
                });
                if !any_near {
                    continue;
                }
            }
            let flight_ticks = tick_idx + 1;
            let is_future = begun_f + flight_ticks as f64 * ms_per_tick > now_f;
            for &position in &self.positions[start..end] {
                for &(player_id, player_pos) in players {
                    if (ignored_count > 0 && player_id == ignored[0])
                        || (ignored_count > 1 && player_id == ignored[1])
                    {
                        continue;
                    }
                    let dx = position.x - player_pos.x;
                    let dy = position.y - player_pos.y;
                    let d2 = dx * dx + dy * dy;
                    if left_source && d2 <= radius_sq {
                        if is_future {
                            return Some((player_id, flight_ticks));
                        }
                        if player_id == source || ignored_count == 2 {
                            return None;
                        }
                        ignored[ignored_count] = player_id;
                        ignored_count += 1;
                        continue;
                    }
                    if player_id == source && d2 > leave_radius_sq {
                        left_source = true;
                    }
                }
            }
        }
        None
    }

    /// Reconstruct the ordinary trajectory through the first hit on this roster.
    /// No hit in a cached prefix leaves the rest of the trajectory unknown.
    pub(crate) fn hit_trajectory(
        &self,
        launch: Point,
        source: u32,
        players: &[(u32, Vec2)],
        radius: f64,
        samples: usize,
    ) -> Option<PredictedTrajectory> {
        let (victim, index) = self.first_hit_substep(source, players, radius, samples)?;
        let points = std::iter::once(launch)
            .chain(
                self.positions[..index]
                    .chunks_exact(self.substeps_per_tick)
                    .map(|tick| to_point(tick[self.substeps_per_tick - 1])),
            )
            .chain(std::iter::once(to_point(self.positions[index])))
            .collect();
        Some(PredictedTrajectory {
            points,
            termination: Termination::PlayerCollision(victim),
        })
    }

    fn first_hit_substep(
        &self,
        source: u32,
        players: &[(u32, Vec2)],
        radius: f64,
        samples: usize,
    ) -> Option<(u32, usize)> {
        if players.is_empty() || !players.iter().any(|&(id, _)| id == source) {
            return None;
        }
        let max_substeps = self.substeps(samples).min(self.positions.len());
        let step = self.substeps_per_tick;
        let mut left_source = false;
        let num_ticks = max_substeps.div_ceil(step);
        for tick_idx in 0..num_ticks {
            let start = tick_idx * step;
            let end = (start + step).min(max_substeps);
            if left_source {
                let [min_x, max_x, min_y, max_y] = self.tick_bounds[tick_idx];
                let any_near = players.iter().any(|&(_, pos)| {
                    pos.x >= min_x - radius
                        && pos.x <= max_x + radius
                        && pos.y >= min_y - radius
                        && pos.y <= max_y + radius
                });
                if !any_near {
                    continue;
                }
            }
            for (offset, &position) in self.positions[start..end].iter().enumerate() {
                if let Some(victim) =
                    player_collision(position, players, source, radius, &mut left_source)
                {
                    return Some((victim, start + offset));
                }
            }
        }
        None
    }
}

/// Simulate full-tick samples without collision stops, for a fixed-dimensional fit residual.
///
/// Planet endpoints have unknown substep time in protocol data, so the fitter compares only
/// regular tick samples before the final observed point.
pub fn simulate_sampled_path(
    map: &PlanetMap,
    shot: &ShotObservation,
    world: WorldParameters,
    sample_count: usize,
) -> Result<Vec<Point>, String> {
    Ok(simulate_sampled_positions(map, shot, world, sample_count)?
        .into_iter()
        .map(to_point)
        .collect())
}

/// Simulate regular tick positions in f64 for parameter fitting.
pub fn simulate_sampled_positions(
    map: &PlanetMap,
    shot: &ShotObservation,
    world: WorldParameters,
    sample_count: usize,
) -> Result<Vec<Vec2>, String> {
    simulate_sampled_positions_impl(map, shot, world, sample_count)
}

fn simulate_sampled_positions_impl(
    map: &PlanetMap,
    shot: &ShotObservation,
    world: WorldParameters,
    sample_count: usize,
) -> Result<Vec<Vec2>, String> {
    if shot.points.is_empty() {
        return Err("shot observation has no launch position".to_owned());
    }
    if world.substeps_per_tick == 0 {
        return Err("substeps per tick must be nonzero".to_owned());
    }

    let start = &shot.points[0];
    let mut position = Vec2::new(f64::from(start.x), f64::from(start.y));
    let angle = shot.angle_degrees.to_radians();
    let mut velocity = Vec2::new(shot.velocity * angle.cos(), -shot.velocity * angle.sin());
    let mut acceleration = map
        .acceleration(position)
        .map_err(|error| error.to_string())?;
    let mut points = vec![position];
    while points.len() < sample_count {
        for _ in 0..world.substeps_per_tick {
            integrate_substep::<false>(
                map,
                None,
                &mut position,
                &mut velocity,
                &mut acceleration,
                world.substeps_per_tick,
            )?;
        }
        points.push(position);
    }
    Ok(points)
}

pub fn compare_trajectories(observed: &[Point], predicted: &[Point]) -> TrajectoryResiduals {
    let compared = observed.len().min(predicted.len());
    let samples = observed
        .iter()
        .zip(predicted)
        .map(|(observed, predicted)| {
            let dx = f64::from(observed.x) - f64::from(predicted.x);
            let dy = f64::from(observed.y) - f64::from(predicted.y);
            PositionResidual {
                observed: Vec2::new(f64::from(observed.x), f64::from(observed.y)),
                predicted: Vec2::new(f64::from(predicted.x), f64::from(predicted.y)),
                dx,
                dy,
            }
        })
        .collect::<Vec<_>>();
    let squared_error = samples
        .iter()
        .map(|sample| sample.dx.powi(2) + sample.dy.powi(2))
        .sum::<f64>();
    let rmse = if compared == 0 {
        0.0
    } else {
        (squared_error / (2 * compared) as f64).sqrt()
    };
    TrajectoryResiduals {
        samples,
        rmse,
        unmatched_observed: observed.len().saturating_sub(compared),
        unmatched_predicted: predicted.len().saturating_sub(compared),
    }
}

/// Rough acceleration observations from full-tick samples.
///
/// The final point is omitted because NewtonWars may append it at the collision substep, rather
/// than at the end of a full tick. Its time interval is not present in the wire event.
pub fn reconstruct_acceleration(points: &[Point]) -> Vec<(Vec2, Vec2)> {
    points
        .get(..points.len().saturating_sub(1))
        .unwrap_or_default()
        .windows(3)
        .map(|window| {
            let before = Vec2::new(f64::from(window[0].x), f64::from(window[0].y));
            let current = Vec2::new(f64::from(window[1].x), f64::from(window[1].y));
            let after = Vec2::new(f64::from(window[2].x), f64::from(window[2].y));
            (
                current,
                Vec2::new(
                    after.x - 2.0 * current.x + before.x,
                    after.y - 2.0 * current.y + before.y,
                ),
            )
        })
        .collect()
}

fn to_point(point: Vec2) -> Point {
    Point {
        x: point.x as f32,
        y: point.y as f32,
    }
}

/// The planets' field at `position` plus the correction there.
fn field<const CHECK_COLLISION: bool, const PAIRED: bool>(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    position: Vec2,
) -> Result<(Vec2, Option<usize>), String> {
    let (mut a, collision) = if PAIRED {
        map.paired_acceleration_sample::<CHECK_COLLISION>(position)
    } else {
        map.acceleration_sample::<CHECK_COLLISION>(position)
    }
    .map_err(|error| error.to_string())?;
    if let Some(correction) = correction {
        let c = correction.at(position);
        a.x += c.x;
        a.y += c.y;
    }
    Ok((a, collision))
}

fn field_with_cursor<const CHECK_COLLISION: bool, const PAIRED: bool>(
    map: &PlanetMap,
    cursor: Option<&mut ResidualCursor<'_>>,
    position: Vec2,
) -> Result<(Vec2, Option<usize>), String> {
    let (mut a, collision) = if PAIRED {
        map.paired_acceleration_sample::<CHECK_COLLISION>(position)
    } else {
        map.acceleration_sample::<CHECK_COLLISION>(position)
    }
    .map_err(|error| error.to_string())?;
    if let Some(cursor) = cursor {
        let c = cursor.at(position);
        a.x += c.x;
        a.y += c.y;
    }
    Ok((a, collision))
}

fn integrate_substep<const CHECK_COLLISION: bool>(
    map: &PlanetMap,
    correction: Option<&ResidualCorrection>,
    position: &mut Vec2,
    velocity: &mut Vec2,
    acceleration: &mut Vec2,
    substeps_per_tick: usize,
) -> Result<Option<usize>, String> {
    step_with_field(position, velocity, acceleration, substeps_per_tick, |p| {
        field::<CHECK_COLLISION, false>(map, correction, p)
    })
}

fn step_with_field(
    position: &mut Vec2,
    velocity: &mut Vec2,
    acceleration: &mut Vec2,
    substeps_per_tick: usize,
    sample: impl FnOnce(Vec2) -> Result<(Vec2, Option<usize>), String>,
) -> Result<Option<usize>, String> {
    let dt = 1.0 / substeps_per_tick as f64;
    let next_position = Vec2::new(
        position.x + velocity.x * dt + acceleration.x * 0.5 * dt * dt,
        position.y + velocity.y * dt + acceleration.y * 0.5 * dt * dt,
    );
    let (next_acceleration, collision) = sample(next_position)?;
    velocity.x += (acceleration.x + next_acceleration.x) * 0.5 * dt;
    velocity.y += (acceleration.y + next_acceleration.y) * 0.5 * dt;
    *position = next_position;
    *acceleration = next_acceleration;
    Ok(collision)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_prefix_reports_the_first_current_hit_and_cannot_certify_a_miss() {
        let map = PlanetMap {
            planets: Vec::new(),
        };
        let world = WorldParameters::default();
        let launch = Point { x: 100.0, y: 100.0 };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![launch.clone()],
        };
        let old = [(1, Vec2::new(100.0, 100.0)), (2, Vec2::new(300.0, 100.0))];
        let cached = ProjectilePath::integrate(&map, None, &shot, world, 60, &old, 4.0).unwrap();
        let mut current = old.to_vec();
        current.push((3, Vec2::new(184.0, 100.0)));
        let direct =
            simulate_corrected_targeting_shot(&map, None, &shot, world, 60, &current, 4.0).unwrap();
        assert_eq!(direct.termination, Termination::PlayerCollision(3));
        assert_eq!(
            cached.hit_trajectory(launch.clone(), 1, &current, 4.0, 60),
            Some(direct)
        );
        assert_eq!(
            cached.hit_trajectory(launch.clone(), 1, &current, 4.0, 5),
            None
        );
        current[1].1 = Vec2::new(400.0, 100.0);
        current.pop();
        assert_eq!(cached.hit_trajectory(launch, 1, &current, 4.0, 60), None);
    }

    #[test]
    fn cached_substeps_keep_player_at_world_exit_but_hide_player_at_planet() {
        let world = WorldParameters {
            battlefield_width: 200.0,
            margin: 0.0,
            substeps_per_tick: 1,
            ..WorldParameters::default()
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![Point { x: 100.0, y: 100.0 }],
        };
        let flat = PlanetMap { planets: vec![] };
        let planet = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 150.25,
                y: 100.0,
                radius: 5.0,
                mass: 1.0,
            }],
        };
        for (map, target, expected) in [
            (&flat, Vec2::new(210.0, 100.0), Some((2, 11))),
            (&planet, Vec2::new(150.0, 100.0), None),
        ] {
            let players = [(1, Vec2::new(100.0, 100.0)), (2, target)];
            let path = ProjectilePath::integrate(map, None, &shot, world, 25, &[], 4.0).unwrap();
            assert!(path.covers(25));
            assert_eq!(path.first_hit(1, &players, 4.0, 25), expected);
            let fresh = simulate_targeting_shot(map, &shot, world, 25, &players, 4.0).unwrap();
            match expected {
                Some((victim, ticks)) => {
                    assert_eq!(fresh.termination, Termination::PlayerCollision(victim));
                    assert_eq!(fresh.points.len() - 1, ticks);
                    assert!(path.first_hit(1, &players, 4.0, ticks).is_none());
                }
                None => assert_eq!(fresh.termination, Termination::PlanetCollision(0)),
            }
        }
    }

    #[test]
    fn a_path_stopped_at_its_first_player_reports_the_simulator_samples() {
        let world = WorldParameters::default();
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 240.0,
                y: 160.0,
                radius: 30.0,
                mass: 2700.0,
            }],
        };
        let launch = Point { x: 100.0, y: 100.0 };
        let players = [
            (1, Vec2::new(100.0, 100.0)),
            (2, Vec2::new(300.0, 100.0)),
            (3, Vec2::new(180.0, 40.0)),
        ];
        let mut ends = std::collections::BTreeSet::new();
        for angle in (-60..=60).step_by(3) {
            let shot = ShotObservation {
                player_id: 1,
                angle_degrees: f64::from(angle),
                velocity: 9.0,
                points: vec![launch.clone()],
            };
            let fresh = simulate_targeting_shot(&map, &shot, world, 49, &players, 4.0).unwrap();
            let path =
                ProjectilePath::integrate(&map, None, &shot, world, 49, &players, 4.0).unwrap();
            let hit = path.first_hit(1, &players, 4.0, 49);
            ends.insert(format!("{:?}", fresh.termination));
            match fresh.termination {
                Termination::PlayerCollision(victim) => {
                    assert_eq!(hit, Some((victim, fresh.points.len() - 1)));
                    assert_eq!(path.tick_points(launch.clone()), fresh.points);
                }
                Termination::PlanetCollision(_) => assert_eq!(hit, None),
                _ => {
                    assert_eq!(hit, None);
                    assert_eq!(path.tick_points(launch.clone()), fresh.points);
                }
            }
        }
        // The sweep covers both victims, the planet and the open field.
        assert!(ends.len() >= 4, "{ends:?}");
    }

    #[test]
    fn targeting_stops_at_first_player_after_leaving_source() {
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![Point { x: 0.0, y: 0.0 }],
        };
        let players = [
            (1, Vec2::new(0.0, 0.0)),
            (2, Vec2::new(20.0, 0.0)),
            (3, Vec2::new(40.0, 0.0)),
        ];
        let path = simulate_targeting_shot(
            &PlanetMap { planets: vec![] },
            &shot,
            WorldParameters::default(),
            10,
            &players,
            4.0,
        )
        .unwrap();
        assert_eq!(path.termination, Termination::PlayerCollision(2));
        assert_eq!(path.points.last().unwrap().x, 16.0);
    }

    #[test]
    fn targeting_checks_discrete_substeps_not_swept_segments() {
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 20.0,
            points: vec![Point { x: 0.0, y: 0.0 }],
        };
        let players = [(1, Vec2::new(0.0, 0.0)), (2, Vec2::new(10.0, 0.0))];
        let world = WorldParameters {
            substeps_per_tick: 1,
            ..WorldParameters::default()
        };
        let path = simulate_targeting_shot(
            &PlanetMap { planets: vec![] },
            &shot,
            world,
            2,
            &players,
            4.0,
        )
        .unwrap();
        assert_eq!(path.termination, Termination::SampleLimit);
    }

    #[test]
    fn recorded_planet_error_turns_a_grazing_miss_into_a_predicted_hit() {
        // Capture 98 decision 21618, ShotBegin 21621 and ShotFin 21687. The launch
        // and intended victim stayed put. Substitute only one fitted planet to
        // isolate how the field error changes this shot.
        let disclosed = PlanetMap {
            planets: [
                (48.163219, 61.290894, 36.294409),
                (1759.871044, 464.745976, 23.756702),
                (1433.440613, 464.648946, 30.622680),
                (607.697663, 370.194727, 39.388724),
                (1286.762735, 193.022193, 28.891162),
                (514.954403, 986.281086, 32.686696),
                (296.671666, 798.999450, 39.154094),
                (1302.543500, 956.186518, 22.954359),
                (537.490806, 553.271705, 36.445858),
                (782.060524, 71.790101, 37.088607),
                (1818.622474, 784.410166, 39.450211),
                (110.325671, 726.290828, 23.257033),
                (58.710162, 1020.575751, 21.433950),
                (390.493915, 598.887331, 20.423872),
                (789.370494, 373.604491, 27.128478),
                (1811.453574, 423.946836, 23.444960),
                (1141.943306, 68.238801, 36.065461),
                (171.117373, 344.435746, 20.239283),
                (948.142406, 764.421196, 32.504912),
                (103.978807, 295.234341, 21.143625),
                (300.078533, 253.329789, 30.643360),
                (501.753280, 844.678603, 20.745238),
                (1337.380749, 513.697326, 32.125563),
                (443.204466, 705.125166, 38.915004),
            ]
            .into_iter()
            .map(|(x, y, radius): (f64, f64, f64)| crate::protocol::Planet {
                x,
                y,
                radius,
                mass: radius.powi(3) / 10.0,
            })
            .collect(),
        };
        let mut perturbed = disclosed.clone();
        perturbed.planets[19] = crate::protocol::Planet {
            x: 103.356198,
            y: 291.433229,
            radius: 20.950078,
            mass: 919.511021,
        };
        let launch = Point {
            x: 609.4312,
            y: 18.797123,
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: -164.0,
            velocity: 14.0,
            points: vec![launch.clone()],
        };
        let players = [
            (1, Vec2::new(f64::from(launch.x), f64::from(launch.y))),
            (3, Vec2::new(41.914276, 628.685669)),
        ];
        let simulate = |map, player_radius| {
            simulate_targeting_shot(
                map,
                &shot,
                WorldParameters::default(),
                180,
                &players,
                player_radius,
            )
            .unwrap()
        };

        let oracle = simulate(&disclosed, 4.0);
        assert_eq!(oracle.termination, Termination::PlanetCollision(12));
        assert_eq!(oracle.points.len(), 92);
        let near_pass = &oracle.points[61];
        assert!((near_pass.x - 37.75484).hypot(near_pass.y - 624.3382) < 0.005);
        assert_eq!(
            simulate(&disclosed, 5.0).termination,
            Termination::PlayerCollision(3),
        );
        let prediction = simulate(&perturbed, 4.0);
        assert_eq!(prediction.termination, Termination::PlayerCollision(3));
        assert_eq!(prediction.points.len(), 62);
    }

    #[test]
    fn targeting_stops_at_planet_before_reaching_player() {
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![Point { x: 0.0, y: 0.0 }],
        };
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 10.0,
                y: 0.0,
                radius: 1.0,
                mass: 0.0,
            }],
        };
        let players = [(1, Vec2::new(0.0, 0.0)), (2, Vec2::new(20.0, 0.0))];
        let path =
            simulate_targeting_shot(&map, &shot, WorldParameters::default(), 10, &players, 4.0)
                .unwrap();
        assert_eq!(path.termination, Termination::PlanetCollision(0));
    }

    #[test]
    fn empty_map_preserves_constant_velocity_and_exact_position_residuals() {
        let map = PlanetMap { planets: vec![] };
        let shot = ShotObservation {
            player_id: 2,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![Point { x: 100.0, y: 50.0 }],
        };
        let predicted = simulate_shot(&map, &shot, WorldParameters::default(), 3).unwrap();

        assert_eq!(predicted.termination, Termination::SampleLimit);
        assert_eq!(
            predicted.points,
            vec![
                Point { x: 100.0, y: 50.0 },
                Point { x: 110.0, y: 50.0 },
                Point { x: 120.0, y: 50.0 },
            ]
        );
        let residuals = compare_trajectories(&predicted.points, &predicted.points);
        assert_eq!(residuals.rmse, 0.0);
        assert_eq!(residuals.unmatched_observed, 0);
    }

    #[test]
    fn planet_collision_returns_the_substep_contact_as_terminal_sample() {
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 5.0,
                y: 0.0,
                radius: 1.0,
                mass: 0.0,
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 10.0,
            points: vec![Point { x: 0.0, y: 0.0 }],
        };

        let predicted = simulate_shot(&map, &shot, WorldParameters::default(), 10).unwrap();

        assert_eq!(predicted.termination, Termination::PlanetCollision(0));
        assert_eq!(predicted.points.len(), 2);
        assert_eq!(predicted.points[1], Point { x: 4.4, y: 0.0 });
    }

    #[test]
    fn tangent_planet_contact_stops_targeting_and_keeps_sampled_integration_running() {
        let map = PlanetMap {
            planets: vec![crate::protocol::Planet {
                x: 5.0,
                y: 1.0,
                radius: 1.0,
                mass: 0.0,
            }],
        };
        let shot = ShotObservation {
            player_id: 1,
            angle_degrees: 0.0,
            velocity: 5.0,
            points: vec![Point { x: 0.0, y: 0.0 }],
        };
        let world = WorldParameters {
            substeps_per_tick: 1,
            ..WorldParameters::default()
        };
        let targeting = simulate_shot(&map, &shot, world, 3).unwrap();
        assert_eq!(targeting.termination, Termination::PlanetCollision(0));
        assert_eq!(
            targeting.points,
            [Point { x: 0.0, y: 0.0 }, Point { x: 5.0, y: 0.0 }]
        );
        assert_eq!(
            simulate_sampled_positions(&map, &shot, world, 3).unwrap(),
            [
                Vec2::new(0.0, 0.0),
                Vec2::new(5.0, 0.0),
                Vec2::new(10.0, 0.0)
            ],
        );
    }

    #[test]
    fn acceleration_reconstruction_ignores_untimed_terminal_sample() {
        let points = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 1.0, y: 0.0 },
            Point { x: 4.0, y: 0.0 },
            Point { x: 100.0, y: 0.0 },
        ];

        assert_eq!(
            reconstruct_acceleration(&points),
            vec![(Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0))]
        );
    }
}

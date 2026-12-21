use crate::map::Vec2;
use crate::protocol::Point;
use crate::simulation::{FastPlanetField, Termination, WorldParameters, simulate_wave_ray_batch};
use crate::strategy::MapBelief;

pub const CELL: f64 = 48.0;
pub const ACROSS: f64 = CELL * 1.2;
const SPEEDS: &[i32] = &[4, 8, 12, 18, 24, 30, 40, 50];
const DENSE_SPEEDS: &[i32] = &[
    4, 5, 6, 7, 8, 10, 12, 15, 18, 21, 24, 27, 30, 35, 40, 45, 50,
];
pub const HORIZON: usize = 48;

#[derive(Clone, Copy)]
pub struct Density {
    pub label: &'static str,
    pub angles: usize,
    pub speeds: &'static [i32],
}

pub const BASELINE: Density = Density {
    label: "baseline",
    angles: 72,
    speeds: SPEEDS,
};
pub const DENSITIES: &[Density] = &[
    BASELINE,
    Density {
        label: "angles_2x",
        angles: 144,
        speeds: SPEEDS,
    },
    Density {
        label: "angles_4x",
        angles: 288,
        speeds: SPEEDS,
    },
    Density {
        label: "dense_speeds",
        angles: 72,
        speeds: DENSE_SPEEDS,
    },
    Density {
        label: "angles_2x_dense_speeds",
        angles: 144,
        speeds: DENSE_SPEEDS,
    },
];

pub struct Ray {
    pub speed: i32,
    pub angle: f64,
    pub points: Vec<Point>,
    pub termination: Option<Termination>,
}

pub struct Wave {
    angles: usize,
    origin: Point,
    pub rays: Vec<Ray>,
    min_x: i32,
    min_y: i32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<(u16, u16)>>,
    pub segments: usize,
    pub indexed: usize,
    pub unindexed_planet_rays: usize,
    pub dropped_planet_rays: usize,
}

#[derive(Clone, Copy)]
struct Candidate {
    ray: u16,
    tick: u16,
    fraction: f64,
    distance: f64,
    score: f64,
}

pub fn tile(x: f64) -> i32 {
    (x / CELL).floor() as i32
}

#[inline]
fn point(p: &Point) -> Vec2 {
    Vec2::new(p.x.into(), p.y.into())
}

#[inline]
fn between(a: &Point, b: &Point, f: f64) -> Vec2 {
    let a = point(a);
    let b = point(b);
    Vec2::new(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
}

pub fn launches(density: Density) -> impl Iterator<Item = (i32, f64)> {
    let step = 360.0 / density.angles as f64;
    density.speeds.iter().flat_map(move |&speed| {
        (0..density.angles).map(move |angle| {
            let signed = ((angle + density.angles / 2) % density.angles) as f64 * step - 180.0;
            (speed, signed)
        })
    })
}

impl Wave {
    pub fn build(
        own: u32,
        origin: Point,
        belief: &MapBelief,
        world: WorldParameters,
        density: Density,
        mut approximate: impl FnMut(Vec2) -> Option<Vec2>,
    ) -> Self {
        let rays = Self::trace(
            own,
            &origin,
            belief,
            world,
            density,
            HORIZON + 1,
            &mut approximate,
        );
        Self::index(origin, rays, density)
    }

    pub fn trace(
        _own: u32,
        origin: &Point,
        belief: &MapBelief,
        world: WorldParameters,
        density: Density,
        samples: usize,
        approximate: &mut impl FnMut(Vec2) -> Option<Vec2>,
    ) -> Vec<Ray> {
        let world = WorldParameters {
            substeps_per_tick: 2,
            ..world
        };
        let fast = FastPlanetField::new(&belief.map);
        let correction = belief.residual_correction.as_ref();
        let origin_vec = point(origin);
        let origin_accel = if let Some(mut gravity) = approximate(origin_vec) {
            if let Some(correction) = correction {
                let residual = correction.at(origin_vec);
                gravity.x += residual.x;
                gravity.y += residual.y;
            }
            Ok(gravity)
        } else {
            fast.sample::<false>(correction, origin_vec).map(|(a, _)| a)
        };
        let mut scratch = Vec::with_capacity(samples.max(1));
        launches(density)
            .map(|(speed, angle)| {
                let (points, termination) = match origin_accel {
                    Ok(accel) => match simulate_wave_ray_batch(
                        &fast,
                        correction,
                        origin_vec,
                        origin.clone(),
                        accel,
                        f64::from(speed),
                        angle,
                        world,
                        samples,
                        &mut scratch,
                        &mut *approximate,
                    ) {
                        Ok(termination) => (scratch.clone(), Some(termination)),
                        Err(_) => (Vec::new(), None),
                    },
                    Err(_) => (Vec::new(), None),
                };
                Ray {
                    speed,
                    angle,
                    points,
                    termination,
                }
            })
            .collect()
    }

    pub fn empty(origin: Point, angles: usize) -> Self {
        Self {
            angles,
            origin,
            rays: Vec::new(),
            min_x: 0,
            min_y: 0,
            cols: 0,
            rows: 0,
            cells: Vec::new(),
            segments: 0,
            indexed: 0,
            unindexed_planet_rays: 0,
            dropped_planet_rays: 0,
        }
    }

    pub fn index(origin: Point, rays: Vec<Ray>, density: Density) -> Self {
        let mut wave = Self::empty(origin, density.angles);
        wave.append(rays, None);
        wave
    }

    #[inline]
    fn cell_index(&self, x: i32, y: i32) -> Option<usize> {
        let cx = x.checked_sub(self.min_x)?;
        let cy = y.checked_sub(self.min_y)?;
        if cx < 0 || cy < 0 {
            return None;
        }
        let (cx, cy) = (cx as usize, cy as usize);
        (cx < self.cols && cy < self.rows).then(|| cy * self.cols + cx)
    }

    fn ensure_bounds(&mut self, min_x: i32, max_x: i32, min_y: i32, max_y: i32) {
        if self.cols == 0 {
            let cols = (max_x - min_x + 1) as usize;
            let rows = (max_y - min_y + 1) as usize;
            self.min_x = min_x;
            self.min_y = min_y;
            self.cols = cols;
            self.rows = rows;
            self.cells = vec![Vec::new(); cols * rows];
            return;
        }
        let cur_max_x = self.min_x + self.cols as i32 - 1;
        let cur_max_y = self.min_y + self.rows as i32 - 1;
        if min_x >= self.min_x && max_x <= cur_max_x && min_y >= self.min_y && max_y <= cur_max_y {
            return;
        }
        let new_min_x = self.min_x.min(min_x);
        let new_max_x = cur_max_x.max(max_x);
        let new_min_y = self.min_y.min(min_y);
        let new_max_y = cur_max_y.max(max_y);
        let new_cols = (new_max_x - new_min_x + 1) as usize;
        let new_rows = (new_max_y - new_min_y + 1) as usize;
        let mut new_cells = vec![Vec::new(); new_cols * new_rows];
        let dx = (self.min_x - new_min_x) as usize;
        let dy = (self.min_y - new_min_y) as usize;
        for row in 0..self.rows {
            let src_start = row * self.cols;
            let dst_start = (row + dy) * new_cols + dx;
            for col in 0..self.cols {
                new_cells[dst_start + col] = std::mem::take(&mut self.cells[src_start + col]);
            }
        }
        self.min_x = new_min_x;
        self.min_y = new_min_y;
        self.cols = new_cols;
        self.rows = new_rows;
        self.cells = new_cells;
    }

    /// Append complete speed rows so a published ray always has its neighbors.
    pub fn append(&mut self, mut rays: Vec<Ray>, filter: Option<&super::spawn::SpawnCells>) {
        debug_assert_eq!(rays.len() % self.angles, 0);
        debug_assert!(self.rays.len() + rays.len() <= u16::MAX as usize);
        let base_ray = self.rays.len();
        let mut needed = filter.map(|_| vec![0; rays.len()]);
        if self.cols == 0 {
            if filter.is_some() {
                // SpawnCells covers [-2..=40] x [-2..=23] on the default battlefield.
                self.ensure_bounds(-2, 41, -2, 24);
            } else {
                // Pre-size once to the default world + margin tile box.
                self.ensure_bounds(-12, 51, -12, 34);
            }
        }
        for (ray, path) in rays.iter().enumerate() {
            let ray_id = (base_ray + ray) as u16;
            for (tick, p) in path.points.windows(2).enumerate() {
                let (a, b) = (point(&p[0]), point(&p[1]));
                let (x0, x1) = (tile(a.x.min(b.x)), tile(a.x.max(b.x)));
                let (y0, y1) = (tile(a.y.min(b.y)), tile(a.y.max(b.y)));
                // Degenerate long segments near singularities have little value as seeds.
                if x1 - x0 > 4 || y1 - y0 > 4 {
                    continue;
                }
                let mut retained = false;
                let tick_u16 = tick as u16;
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        if filter.is_some_and(|filter| !filter.contains(x, y)) {
                            continue;
                        }
                        let idx = match self.cell_index(x, y) {
                            Some(idx) => idx,
                            None => {
                                self.ensure_bounds(x0, x1, y0, y1);
                                self.cell_index(x, y).expect("bounds just expanded")
                            }
                        };
                        self.cells[idx].push((ray_id, tick_u16));
                        self.indexed += 1;
                        retained = true;
                    }
                }
                if retained {
                    self.segments += 1;
                    if let Some(needed) = &mut needed {
                        needed[ray] = tick + 2;
                    }
                }
            }
        }
        if let Some(needed) = needed {
            for (i, path) in rays.iter_mut().enumerate() {
                let start = i / self.angles * self.angles;
                let angle = i % self.angles;
                let left = start + (angle + self.angles - 1) % self.angles;
                let right = start + (angle + 1) % self.angles;
                let keep = needed[i].max(needed[left]).max(needed[right]);
                if matches!(path.termination, Some(Termination::PlanetCollision(_))) {
                    self.unindexed_planet_rays += usize::from(needed[i] == 0);
                    self.dropped_planet_rays += usize::from(keep == 0);
                }
                if keep == 0 {
                    path.points = Vec::new();
                } else if keep < path.points.len() {
                    path.points.truncate(keep);
                    path.points.shrink_to_fit();
                }
            }
        }
        if self.rays.is_empty() {
            self.rays = rays;
        } else {
            self.rays.append(&mut rays);
        }
    }

    pub fn retained_bytes(&self) -> usize {
        use std::mem::size_of;
        self.rays.capacity() * size_of::<Ray>()
            + self
                .rays
                .iter()
                .map(|ray| ray.points.capacity() * size_of::<Point>())
                .sum::<usize>()
            + self.cells.capacity() * size_of::<Vec<(u16, u16)>>()
            + self
                .cells
                .iter()
                .map(|seeds| seeds.capacity() * size_of::<(u16, u16)>())
                .sum::<usize>()
    }

    /// Lazily compute interpolated wire angle for a shortlisted candidate.
    fn refined_angle(&self, cand: &Candidate, target: Vec2) -> Option<i32> {
        let ray_idx = cand.ray as usize;
        let tick = cand.tick as usize;
        let fraction = cand.fraction;
        let ray = &self.rays[ray_idx];
        let p = &ray.points;
        let (a, b) = (point(&p[tick]), point(&p[tick + 1]));
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = (dx * dx + dy * dy).sqrt();
        let nearest = Vec2::new(a.x + dx * fraction, a.y + dy * fraction);
        let project = |q: Vec2| (dx * (q.y - target.y) - dy * (q.x - target.x)) / len;
        let cross = project(nearest);
        let angles = self.angles;
        let speed_index = ray_idx / angles;
        let angle_index = ray_idx % angles;
        let other = |j: usize| {
            let points = &self.rays[speed_index * angles + j].points;
            Some(project(between(
                points.get(tick)?,
                points.get(tick + 1)?,
                fraction,
            )))
        };
        let (left, right) = (
            other((angle_index + angles - 1) % angles),
            other((angle_index + 1) % angles),
        );
        let step = 360.0 / angles as f64;
        let slope = match (left, right) {
            (Some(l), Some(r)) => (r - l) / (2.0 * step),
            (Some(l), None) => (cross - l) / step,
            (None, Some(r)) => (r - cross) / step,
            (None, None) => {
                let p = point(&self.origin);
                (dx * (p.x - nearest.x) - dy * (nearest.y - p.y)) / len * std::f64::consts::PI
                    / 180.0
            }
        };
        let correction = -cross / slope;
        let angle = if correction.is_finite() && correction.abs() <= 270.0 / self.angles as f64 {
            ray.angle + correction
        } else if cand.distance <= 6.0 {
            ray.angle
        } else {
            return None;
        };
        // The wire uses signed millidegrees.
        Some(((angle * 1000.0).round() as i32 + 180_000).rem_euclid(360_000) - 180_000)
    }

    /// Up to eight seeds per opponent, with at most two per speed. Rank
    /// nearest passes with a small time penalty, then interpolate angle from
    /// the adjacent rays. Keep the same shortlist budget in every arm.
    pub fn shortlist(
        &self,
        energy: f64,
        players: &[(u32, Vec2)],
        own: u32,
    ) -> Vec<(u32, i32, i32)> {
        self.shortlist_in(energy, players, own, |_, _| true)
    }

    pub fn shortlist_in(
        &self,
        energy: f64,
        players: &[(u32, Vec2)],
        own: u32,
        cell_allowed: impl Fn(i32, i32) -> bool,
    ) -> Vec<(u32, i32, i32)> {
        self.shortlist_tiers_in(&[energy], players, own, cell_allowed)
    }

    /// Scan the 5×5 neighborhood once for all energy tiers, returning the exact
    /// concatenation of `energies.iter().flat_map(|&e| self.shortlist(e, ...))`.
    pub fn shortlist_tiers(
        &self,
        energies: &[f64],
        players: &[(u32, Vec2)],
        own: u32,
    ) -> Vec<(u32, i32, i32)> {
        self.shortlist_tiers_in(energies, players, own, |_, _| true)
    }

    /// Like `shortlist_tiers`, also including any `priority` opponents (e.g. inferred round
    /// leaders) that are not among the 4 closest opponents.
    pub fn shortlist_tiers_with_priority(
        &self,
        energies: &[f64],
        players: &[(u32, Vec2)],
        own: u32,
        priority: &[u32],
    ) -> Vec<(u32, i32, i32)> {
        self.shortlist_tiers_in_with_priority(energies, players, own, priority, |_, _| true)
    }

    fn shortlist_tiers_in(
        &self,
        energies: &[f64],
        players: &[(u32, Vec2)],
        own: u32,
        cell_allowed: impl Fn(i32, i32) -> bool,
    ) -> Vec<(u32, i32, i32)> {
        self.shortlist_tiers_in_with_priority(energies, players, own, &[], cell_allowed)
    }

    fn shortlist_tiers_in_with_priority(
        &self,
        energies: &[f64],
        players: &[(u32, Vec2)],
        own: u32,
        priority: &[u32],
        cell_allowed: impl Fn(i32, i32) -> bool,
    ) -> Vec<(u32, i32, i32)> {
        let Some(&max_energy) = energies.iter().max_by(|a, b| a.total_cmp(b)) else {
            return Vec::new();
        };
        let mut targets: Vec<_> = players.iter().filter(|(id, _)| *id != own).collect();
        let origin = point(&self.origin);
        let dist_sq_origin = |p: Vec2| {
            let dx = p.x - origin.x;
            let dy = p.y - origin.y;
            dx * dx + dy * dy
        };
        targets.sort_by(|a, b| dist_sq_origin(a.1).total_cmp(&dist_sq_origin(b.1)));
        let mut selected: Vec<&(u32, Vec2)> = targets.iter().take(4).copied().collect();
        if !priority.is_empty() && targets.len() > 4 {
            for &target in &targets[4..] {
                if priority.contains(&target.0) {
                    selected.push(target);
                }
            }
        }

        let n_rays = self.rays.len();
        let mut best_dist_sq = vec![f64::INFINITY; n_rays];
        let mut best_tick = vec![0_u16; n_rays];
        let mut best_frac = vec![0.0_f64; n_rays];
        let mut touched: Vec<u16> = Vec::new();
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut per_tier: Vec<Vec<(u32, i32, i32)>> = vec![Vec::new(); energies.len()];
        let across_sq = ACROSS * ACROSS;
        let min_len_sq = 0.01 * 0.01;

        for &(victim, target) in selected {
            let tx = tile(target.x);
            let ty = tile(target.y);
            touched.clear();
            for x in tx - 2..=tx + 2 {
                for y in ty - 2..=ty + 2 {
                    if !cell_allowed(x, y) {
                        continue;
                    }
                    let Some(idx) = self.cell_index(x, y) else {
                        continue;
                    };
                    for &(ray_u16, tick_u16) in &self.cells[idx] {
                        let ray_idx = ray_u16 as usize;
                        let ray = &self.rays[ray_idx];
                        if f64::from(ray.speed) > max_energy {
                            continue;
                        }
                        let tick = tick_u16 as usize;
                        let p = &ray.points;
                        let a = point(&p[tick]);
                        let b = point(&p[tick + 1]);
                        let dx = b.x - a.x;
                        let dy = b.y - a.y;
                        let len_sq = dx * dx + dy * dy;
                        if len_sq <= min_len_sq {
                            continue;
                        }
                        let fraction = (((target.x - a.x) * dx + (target.y - a.y) * dy) / len_sq)
                            .clamp(0.0, 1.0);
                        let nx = a.x + dx * fraction;
                        let ny = a.y + dy * fraction;
                        let ddx = target.x - nx;
                        let ddy = target.y - ny;
                        let dist_sq = ddx * ddx + ddy * ddy;
                        if dist_sq > across_sq {
                            continue;
                        }
                        let cur = best_dist_sq[ray_idx];
                        if cur.is_infinite() {
                            touched.push(ray_u16);
                            best_dist_sq[ray_idx] = dist_sq;
                            best_tick[ray_idx] = tick_u16;
                            best_frac[ray_idx] = fraction;
                        } else if (dist_sq, tick_u16) < (cur, best_tick[ray_idx]) {
                            best_dist_sq[ray_idx] = dist_sq;
                            best_tick[ray_idx] = tick_u16;
                            best_frac[ray_idx] = fraction;
                        }
                    }
                }
            }
            candidates.clear();
            candidates.reserve(touched.len());
            for &ray_u16 in &touched {
                let ray_idx = ray_u16 as usize;
                let distance = best_dist_sq[ray_idx].sqrt();
                let tick = best_tick[ray_idx];
                let fraction = best_frac[ray_idx];
                best_dist_sq[ray_idx] = f64::INFINITY;
                candidates.push(Candidate {
                    ray: ray_u16,
                    tick,
                    fraction,
                    distance,
                    score: distance + 0.4 * (f64::from(tick) + fraction),
                });
            }
            candidates.sort_by(|a, b| a.score.total_cmp(&b.score));

            for (tier_idx, &energy) in energies.iter().enumerate() {
                let mut counts = [0_u8; 64];
                let mut seen = [(0_i32, 0_i32); 8];
                let mut seen_len = 0_usize;
                let out = &mut per_tier[tier_idx];
                for cand in &candidates {
                    let ray = &self.rays[cand.ray as usize];
                    if f64::from(ray.speed) > energy {
                        continue;
                    }
                    let speed_slot = ray.speed as usize;
                    if speed_slot < counts.len() && counts[speed_slot] >= 2 {
                        continue;
                    }
                    let Some(angle) = self.refined_angle(cand, target) else {
                        continue;
                    };
                    let pair = (ray.speed, angle);
                    if seen[..seen_len].contains(&pair) {
                        continue;
                    }
                    seen[seen_len] = pair;
                    seen_len += 1;
                    out.push((victim, ray.speed, angle));
                    if speed_slot < counts.len() {
                        counts[speed_slot] += 1;
                    }
                    if seen_len == 8 {
                        break;
                    }
                }
            }
        }
        if per_tier.len() == 1 {
            return per_tier.pop().unwrap();
        }
        per_tier.into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_density_retains_the_original_launch_grid_and_wire_angle_order() {
        let baseline = launches(BASELINE).collect::<Vec<_>>();
        assert_eq!(baseline.len(), 576);
        assert_eq!(baseline[0], (4, 0.0));
        assert_eq!(baseline[36], (4, -180.0));
        assert_eq!(baseline[71], (4, -5.0));
        for (density, count) in DENSITIES.iter().zip([576, 1152, 2304, 1224, 2448]) {
            let launches = launches(*density).collect::<Vec<_>>();
            assert_eq!(launches.len(), count);
            assert!(baseline.iter().all(|ray| launches.contains(ray)));
            assert_eq!(launches[density.angles / 2], (4, -180.0));
            assert_eq!(
                launches[density.angles - 1],
                (4, -360.0 / density.angles as f64)
            );
        }
    }
}

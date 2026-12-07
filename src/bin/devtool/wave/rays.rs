use einsteinbot::map::Vec2;
use einsteinbot::protocol::Point;
use einsteinbot::simulation::{ShotObservation, Termination, WorldParameters, simulate_wave_ray};
use einsteinbot::strategy::MapBelief;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) const CELL: f64 = 48.0;
pub(super) const ACROSS: f64 = CELL * 1.2;
const SPEEDS: &[i32] = &[4, 8, 12, 18, 24, 30, 40, 50];
const DENSE_SPEEDS: &[i32] = &[
    4, 5, 6, 7, 8, 10, 12, 15, 18, 21, 24, 27, 30, 35, 40, 45, 50,
];
pub(super) const HORIZON: usize = 48;

#[derive(Clone, Copy)]
pub(super) struct Density {
    pub label: &'static str,
    pub angles: usize,
    pub speeds: &'static [i32],
}

pub(super) const BASELINE: Density = Density {
    label: "baseline",
    angles: 72,
    speeds: SPEEDS,
};
pub(super) const DENSITIES: &[Density] = &[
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

pub(super) struct Ray {
    pub speed: i32,
    pub angle: f64,
    pub points: Vec<Point>,
    pub termination: Option<Termination>,
}

pub(super) struct Wave {
    angles: usize,
    origin: Point,
    pub rays: Vec<Ray>,
    cells: HashMap<(i32, i32), Vec<(usize, usize)>>,
    pub segments: usize,
    pub indexed: usize,
    pub unindexed_planet_rays: usize,
    pub dropped_planet_rays: usize,
}

#[derive(Clone, Copy)]
struct Seed {
    ray: usize,
    tick: usize,
    fraction: f64,
    distance: f64,
    cross: f64,
    slope: f64,
}

pub(super) fn tile(x: f64) -> i32 {
    (x / CELL).floor() as i32
}

fn point(p: &Point) -> Vec2 {
    Vec2::new(p.x.into(), p.y.into())
}

fn between(a: &Point, b: &Point, f: f64) -> Vec2 {
    let a = point(a);
    let b = point(b);
    Vec2::new(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
}

pub(super) fn launches(density: Density) -> impl Iterator<Item = (i32, f64)> {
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
        own: u32,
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
        launches(density)
            .map(|(speed, angle)| {
                let shot = ShotObservation {
                    player_id: own,
                    velocity: speed.into(),
                    angle_degrees: angle,
                    points: vec![origin.clone()],
                };
                let (points, termination) = match simulate_wave_ray(
                    &belief.map,
                    belief.residual_correction.as_ref(),
                    &shot,
                    world,
                    samples,
                    &mut *approximate,
                ) {
                    Ok(path) => (path.points, Some(path.termination)),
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
            cells: HashMap::new(),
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

    /// Append complete speed rows so a published ray always has its neighbors.
    pub fn append(&mut self, mut rays: Vec<Ray>, filter: Option<&super::spawn::SpawnCells>) {
        debug_assert_eq!(rays.len() % self.angles, 0);
        let mut needed = filter.map(|_| vec![0; rays.len()]);
        for (ray, path) in rays.iter().enumerate() {
            for (tick, p) in path.points.windows(2).enumerate() {
                let (a, b) = (point(&p[0]), point(&p[1]));
                let (x0, x1) = (tile(a.x.min(b.x)), tile(a.x.max(b.x)));
                let (y0, y1) = (tile(a.y.min(b.y)), tile(a.y.max(b.y)));
                // Degenerate long segments near singularities have little value as seeds.
                if x1 - x0 > 4 || y1 - y0 > 4 {
                    continue;
                }
                let mut retained = false;
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        if filter.is_some_and(|filter| !filter.contains(x, y)) {
                            continue;
                        }
                        self.cells
                            .entry((x, y))
                            .or_default()
                            .push((self.rays.len() + ray, tick));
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
            + self.cells.capacity() * size_of::<((i32, i32), Vec<(usize, usize)>)>()
            + self
                .cells
                .values()
                .map(|seeds| seeds.capacity() * size_of::<(usize, usize)>())
                .sum::<usize>()
    }

    fn seed(&self, ray: usize, tick: usize, target: Vec2) -> Option<Seed> {
        let p = &self.rays[ray].points;
        let (a, b) = (point(&p[tick]), point(&p[tick + 1]));
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy);
        if len <= 0.01 {
            return None;
        }
        let fraction =
            (((target.x - a.x) * dx + (target.y - a.y) * dy) / (len * len)).clamp(0.0, 1.0);
        let nearest = between(&p[tick], &p[tick + 1], fraction);
        let distance = (target.x - nearest.x).hypot(target.y - nearest.y);
        if distance > ACROSS {
            return None;
        }
        let project = |q: Vec2| (dx * (q.y - target.y) - dy * (q.x - target.x)) / len;
        let cross = project(nearest);
        let angles = self.angles;
        let speed_index = ray / angles;
        let angle_index = ray % angles;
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
        Some(Seed {
            ray,
            tick,
            fraction,
            distance,
            cross,
            slope,
        })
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
        let mut targets: Vec<_> = players.iter().filter(|(id, _)| *id != own).collect();
        let origin = point(&self.origin);
        let distance = |p: Vec2| (p.x - origin.x).hypot(p.y - origin.y);
        targets.sort_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
        let mut shortlist = Vec::new();
        for &(victim, target) in targets.into_iter().take(4) {
            let tx = tile(target.x);
            let ty = tile(target.y);
            let mut candidates = BTreeMap::<usize, Seed>::new();
            for x in tx - 2..=tx + 2 {
                for y in ty - 2..=ty + 2 {
                    if !cell_allowed(x, y) {
                        continue;
                    }
                    for &(ray, tick) in self.cells.get(&(x, y)).into_iter().flatten() {
                        if f64::from(self.rays[ray].speed) > energy {
                            continue;
                        }
                        let Some(seed) = self.seed(ray, tick, target) else {
                            continue;
                        };
                        let current = candidates.entry(ray).or_insert(seed);
                        if (seed.distance, seed.tick) < (current.distance, current.tick) {
                            *current = seed;
                        }
                    }
                }
            }
            let mut candidates: Vec<_> = candidates.into_values().collect();
            let score = |seed: &Seed| seed.distance + 0.4 * (seed.tick as f64 + seed.fraction);
            candidates.sort_by(|a, b| score(a).total_cmp(&score(b)));
            let mut counts = BTreeMap::new();
            let mut seen = BTreeSet::new();
            for seed in candidates {
                let ray = &self.rays[seed.ray];
                let count = counts.entry(ray.speed).or_insert(0);
                if *count >= 2 {
                    continue;
                }
                let correction = -seed.cross / seed.slope;
                let angle =
                    if correction.is_finite() && correction.abs() <= 270.0 / self.angles as f64 {
                        ray.angle + correction
                    } else if seed.distance <= 6.0 {
                        ray.angle
                    } else {
                        continue;
                    };
                // The wire uses signed millidegrees.
                let angle =
                    ((angle * 1000.0).round() as i32 + 180_000).rem_euclid(360_000) - 180_000;
                if !seen.insert((ray.speed, angle)) {
                    continue;
                }
                shortlist.push((victim, ray.speed, angle));
                *count += 1;
                if seen.len() == 8 {
                    break;
                }
            }
        }
        shortlist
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

use super::rays::{ACROSS, CELL, tile};
use crate::map::{PlanetMap, Vec2};
use crate::simulation::WorldParameters;

// NewtonWars simulation.c (potentialEvaluation and placement) and config.c defaults. The wider band allows some fitted-map error, and
// ACROSS keeps the approach rays needed for local heading refinement.
const PLAYER_SIZE: f64 = 4.0;
pub const SPAWN_SPACING: f64 = 200.0 + 2.0 * PLAYER_SIZE;
const POTENTIAL_PAD: f64 = 20.0;

pub struct SpawnCells {
    columns: usize,
    rows: usize,
    cells: Vec<u8>,
}

const FIRST: i32 = -2;
const SPAWN: u8 = 1;
const KNOWN_TARGET: u8 = 2;

#[derive(Clone, Copy)]
struct Rect {
    min: Vec2,
    max: Vec2,
}

impl Rect {
    #[inline]
    fn near_distance_sq(self, p: Vec2) -> f64 {
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        dx * dx + dy * dy
    }
}

impl SpawnCells {
    pub fn build(
        map: &PlanetMap,
        world: WorldParameters,
        origin: Vec2,
        opponents: impl Iterator<Item = Vec2>,
    ) -> Self {
        let n = map.planets.len();
        let mut px = Vec::with_capacity(n);
        let mut py = Vec::with_capacity(n);
        let mut r2 = Vec::with_capacity(n);
        let mut mass = Vec::with_capacity(n);
        let mut clearance = Vec::with_capacity(n);
        let mut clearance_sq = Vec::with_capacity(n);
        for p in &map.planets {
            px.push(p.x);
            py.push(p.y);
            r2.push(p.radius * p.radius);
            mass.push(p.mass);
            let c = p.radius + PLAYER_SIZE;
            clearance.push(c);
            clearance_sq.push(c * c);
        }

        let mut sum = 0.0;
        let mut count = 0_u32;
        if n > 0 {
            let x_scale = world.battlefield_width / 120.0;
            let y_scale = world.battlefield_height / 80.0;
            let ys: [f64; 120] = std::array::from_fn(|j| (j as f64 - 20.0) * y_scale);
            let mut dx2 = vec![0.0_f64; n];
            for i in 0..160 {
                let x = (i as f64 - 20.0) * x_scale;
                for k in 0..n {
                    let dx = x - px[k];
                    dx2[k] = dx * dx;
                }
                for &y in &ys {
                    let mut potential = 0.0;
                    let mut k = 0;
                    while k + 1 < n {
                        let dy0 = y - py[k];
                        let d2_0 = dx2[k] + dy0 * dy0;
                        let dy1 = y - py[k + 1];
                        let d2_1 = dx2[k + 1] + dy1 * dy1;
                        if d2_0 <= r2[k] || d2_1 <= r2[k + 1] {
                            potential = 0.0;
                            k = n;
                            break;
                        }
                        potential += mass[k] / d2_0.sqrt() + mass[k + 1] / d2_1.sqrt();
                        k += 2;
                    }
                    if k < n {
                        let dy = y - py[k];
                        let d2 = dx2[k] + dy * dy;
                        if d2 <= r2[k] {
                            potential = 0.0;
                        } else {
                            potential += mass[k] / d2.sqrt();
                        }
                    }
                    if potential > 0.1 {
                        sum += potential;
                        count += 1;
                    }
                }
            }
        }
        let min = if count == 0 {
            0.0
        } else {
            0.9 * sum / f64::from(count)
        };
        let last_x = tile(world.battlefield_width + ACROSS);
        let last_y = tile(world.battlefield_height + ACROSS);
        let columns = (last_x - FIRST + 1) as usize;
        let rows = (last_y - FIRST + 1) as usize;
        let mut mask = Self {
            columns,
            rows,
            cells: vec![0; columns * rows],
        };
        let spawn_spacing_sq = SPAWN_SPACING * SPAWN_SPACING;
        let upper_limit = min + 40.0 + POTENTIAL_PAD;
        let lower_limit = min - POTENTIAL_PAD;
        let mut near_x_sq = vec![0.0_f64; n];
        let mut far_x_sq = vec![0.0_f64; n];
        for x in FIRST..=last_x {
            let cell_min_x = f64::from(x) * CELL;
            let b_min_x = (cell_min_x - ACROSS).max(0.0);
            let b_max_x = (cell_min_x + CELL + ACROSS).min(world.battlefield_width);
            let origin_far_x = (b_min_x - origin.x).abs().max((b_max_x - origin.x).abs());
            let origin_far_x_sq = origin_far_x * origin_far_x;
            for k in 0..n {
                let p = px[k];
                let dx = (b_min_x - p).max(p - b_max_x).max(0.0);
                let fx = (b_min_x - p).abs().max((b_max_x - p).abs());
                near_x_sq[k] = dx * dx;
                far_x_sq[k] = fx * fx;
            }
            for y in FIRST..=last_y {
                let cell_min_y = f64::from(y) * CELL;
                let b_min_y = (cell_min_y - ACROSS).max(0.0);
                let b_max_y = (cell_min_y + CELL + ACROSS).min(world.battlefield_height);
                let origin_far_y = (b_min_y - origin.y).abs().max((b_max_y - origin.y).abs());
                if origin_far_x_sq + origin_far_y * origin_far_y <= spawn_spacing_sq {
                    continue;
                }
                let (mut lower, mut upper) = (0.0, 0.0);
                let mut blocked = false;
                for k in 0..n {
                    let p = py[k];
                    let fy = (b_min_y - p).abs().max((b_max_y - p).abs());
                    let far_sq = far_x_sq[k] + fy * fy;
                    let c_sq = clearance_sq[k];
                    if far_sq <= c_sq {
                        blocked = true;
                        break;
                    }
                    let dy = (b_min_y - p).max(p - b_max_y).max(0.0);
                    let near_sq = near_x_sq[k] + dy * dy;
                    let m = mass[k];
                    lower += m / far_sq.sqrt();
                    let near = if near_sq <= c_sq {
                        clearance[k]
                    } else {
                        near_sq.sqrt()
                    };
                    upper += m / near;
                }
                if !blocked && (count == 0 || (lower <= upper_limit && upper >= lower_limit)) {
                    mask.insert(x, y, SPAWN);
                }
            }
        }
        // A cell farther away than the refinement cutoff cannot contain
        // a usable seed for this opponent, regardless of the potential band.
        let across_sq = ACROSS * ACROSS;
        for target in opponents {
            let tx = tile(target.x);
            let ty = tile(target.y);
            for x in tx - 2..=tx + 2 {
                for y in ty - 2..=ty + 2 {
                    if cell_bounds(x, y).near_distance_sq(target) <= across_sq {
                        mask.insert(x, y, KNOWN_TARGET);
                    }
                }
            }
        }
        mask
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let x = (x - FIRST) as usize;
        let y = (y - FIRST) as usize;
        (x < self.columns && y < self.rows).then(|| y * self.columns + x)
    }

    fn insert(&mut self, x: i32, y: i32, reason: u8) {
        if let Some(i) = self.index(x, y) {
            self.cells[i] |= reason;
        }
    }

    pub fn plausible_for_spawn(&self, x: i32, y: i32) -> bool {
        self.index(x, y).is_some_and(|i| self.cells[i] & SPAWN != 0)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.index(x, y).is_some_and(|i| self.cells[i] != 0)
    }

    /// Whether every tile within `ACROSS` of each target is present in this mask.
    pub fn covers_targets(&self, targets: impl IntoIterator<Item = Vec2>) -> bool {
        let across_sq = ACROSS * ACROSS;
        for target in targets {
            let tx = tile(target.x);
            let ty = tile(target.y);
            for x in tx - 2..=tx + 2 {
                for y in ty - 2..=ty + 2 {
                    if cell_bounds(x, y).near_distance_sq(target) <= across_sq
                        && !self.contains(x, y)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }
}

fn cell_bounds(x: i32, y: i32) -> Rect {
    let (x, y) = (f64::from(x) * CELL, f64::from(y) * CELL);
    Rect {
        min: Vec2::new(x, y),
        max: Vec2::new(x + CELL, y + CELL),
    }
}

#[cfg(test)]
mod tests {
    use super::super::rays::{Ray, Wave};
    use super::*;
    use crate::protocol::{Planet, Point};
    use crate::simulation::Termination;

    #[test]
    fn planet_hit_near_launch_is_dropped_unless_its_path_can_seed_a_target() {
        let origin = Point { x: 500.0, y: 500.0 };
        let center = Vec2::new(500.0, 500.0);
        let mut wave = Wave::empty(origin.clone(), 4);
        let mask = SpawnCells::build(
            &PlanetMap { planets: vec![] },
            WorldParameters::default(),
            center,
            std::iter::empty(),
        );
        let ray = |angle, x| Ray {
            speed: 50,
            angle,
            points: [500.0, x].map(|x| Point { x, y: 500.0 }).to_vec(),
            termination: Some(Termination::PlanetCollision(0)),
        };
        wave.append(
            vec![
                ray(0.0, 505.0),
                ray(90.0, 505.0),
                ray(-180.0, 505.0),
                ray(-90.0, 505.0),
            ],
            Some(&mask),
        );
        assert_eq!(wave.indexed, 0);
        assert!(wave.rays.iter().all(|ray| ray.points.is_empty()));

        let target = Vec2::new(520.0, 500.0);
        let mask = SpawnCells::build(
            &PlanetMap { planets: vec![] },
            WorldParameters::default(),
            center,
            [target].into_iter(),
        );
        let mut wave = Wave::empty(origin, 4);
        wave.append(
            vec![
                ray(0.0, 530.0),
                ray(90.0, 505.0),
                ray(-180.0, 505.0),
                ray(-90.0, 505.0),
            ],
            Some(&mask),
        );
        assert!(!wave.shortlist(50.0, &[(2, target)], 1).is_empty());
    }

    #[test]
    fn unavailable_rays_are_kept_only_when_needed_for_heading_refinement() {
        let origin = Point { x: 500.0, y: 500.0 };
        let target = Vec2::new(602.0, 540.0);
        let mask = SpawnCells::build(
            &PlanetMap { planets: vec![] },
            WorldParameters::default(),
            Vec2::new(500.0, 500.0),
            std::iter::empty(),
        );
        let mut mask = mask;
        mask.insert(tile(target.x), tile(target.y), SPAWN);
        let paths = || {
            [
                (0.0, 640.0, 540.0),
                (90.0, 552.0, 500.0),
                (-180.0, 490.0, 510.0),
                (-90.0, 552.0, 460.0),
            ]
            .into_iter()
            .map(|(angle, x, y)| Ray {
                speed: 50,
                angle,
                points: vec![origin.clone(), Point { x, y }],
                termination: Some(Termination::PlanetCollision(0)),
            })
            .collect()
        };
        let mut unfiltered = Wave::empty(origin.clone(), 4);
        unfiltered.append(paths(), None);
        let mut filtered = Wave::empty(origin.clone(), 4);
        filtered.append(paths(), Some(&mask));
        let roster = [(2, target)];
        let controls = unfiltered.shortlist(50.0, &roster, 1);
        assert!(!controls.is_empty());
        assert_eq!(filtered.shortlist(50.0, &roster, 1), controls);
        assert_eq!(filtered.unindexed_planet_rays, 3);
        assert_eq!(filtered.dropped_planet_rays, 1);
        assert_eq!(filtered.rays[1].points, unfiltered.rays[1].points);
        assert!(filtered.rays[2].points.is_empty());
    }
    #[test]
    fn current_opponent_bypasses_the_potential_band() {
        let map = PlanetMap {
            planets: vec![Planet {
                x: 1000.0,
                y: 500.0,
                radius: 25.0,
                mass: 100_000.0,
            }],
        };
        let opponent = Vec2::new(1050.0, 500.0);
        let mask = SpawnCells::build(
            &map,
            WorldParameters::default(),
            Vec2::new(200.0, 500.0),
            [opponent].into_iter(),
        );
        let (x, y) = (tile(opponent.x), tile(opponent.y));
        assert!(mask.contains(x, y));
        assert!(!mask.plausible_for_spawn(x, y));
        assert!(mask.plausible_for_spawn(tile(1500.0), y));
    }
}

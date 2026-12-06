use super::rays::{ACROSS, CELL, tile};
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::simulation::WorldParameters;

// NewtonWars simulation.c (potentialEvaluation and placement) and config.c defaults. The wider band allows some fitted-map error, and
// ACROSS keeps the approach rays needed for local heading refinement.
const PLAYER_SIZE: f64 = 4.0;
pub(super) const SPAWN_SPACING: f64 = 200.0 + 2.0 * PLAYER_SIZE;
const POTENTIAL_PAD: f64 = 20.0;

pub(super) struct SpawnCells {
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
    fn distances(self, p: Vec2) -> (f64, f64) {
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        let far_x = (self.min.x - p.x).abs().max((self.max.x - p.x).abs());
        let far_y = (self.min.y - p.y).abs().max((self.max.y - p.y).abs());
        (dx.hypot(dy), far_x.hypot(far_y))
    }
}

impl SpawnCells {
    pub fn build(
        map: &PlanetMap,
        world: WorldParameters,
        origin: Vec2,
        opponents: impl Iterator<Item = Vec2>,
    ) -> Self {
        let planets: Vec<_> = map
            .planets
            .iter()
            .map(|p| (Vec2::new(p.x, p.y), p.radius, p.mass))
            .collect();
        let mut sum = 0.0;
        let mut count = 0;
        for i in 0..160 {
            for j in 0..120 {
                let x = (f64::from(i) - 20.0) * world.battlefield_width / 120.0;
                let y = (f64::from(j) - 20.0) * world.battlefield_height / 80.0;
                let mut potential = 0.0;
                for &(center, radius, mass) in &planets {
                    let distance = (x - center.x).hypot(y - center.y);
                    if distance <= radius {
                        potential = 0.0;
                        break;
                    }
                    potential += mass / distance;
                }
                if potential > 0.1 {
                    sum += potential;
                    count += 1;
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
        for x in FIRST..=last_x {
            for y in FIRST..=last_y {
                let cell = cell_bounds(x, y);
                let bounds = Rect {
                    min: Vec2::new(
                        (cell.min.x - ACROSS).max(0.0),
                        (cell.min.y - ACROSS).max(0.0),
                    ),
                    max: Vec2::new(
                        (cell.max.x + ACROSS).min(world.battlefield_width),
                        (cell.max.y + ACROSS).min(world.battlefield_height),
                    ),
                };
                if bounds.distances(origin).1 <= SPAWN_SPACING {
                    continue;
                }
                let (mut lower, mut upper) = (0.0, 0.0);
                let mut blocked = false;
                for &(center, radius, mass) in &planets {
                    let (near, far) = bounds.distances(center);
                    let clearance = radius + PLAYER_SIZE;
                    if far <= clearance {
                        blocked = true;
                        break;
                    }
                    lower += mass / far;
                    upper += mass / near.max(clearance);
                }
                if !blocked
                    && (count == 0
                        || (lower <= min + 40.0 + POTENTIAL_PAD && upper >= min - POTENTIAL_PAD))
                {
                    mask.insert(x, y, SPAWN);
                }
            }
        }
        // A cell farther away than the refinement cutoff cannot contain
        // a usable seed for this opponent, regardless of the potential band.
        for target in opponents {
            let tx = tile(target.x);
            let ty = tile(target.y);
            for x in tx - 2..=tx + 2 {
                for y in ty - 2..=ty + 2 {
                    if cell_bounds(x, y).distances(target).0 <= ACROSS {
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
    use einsteinbot::protocol::{Planet, Point};
    use einsteinbot::simulation::Termination;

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

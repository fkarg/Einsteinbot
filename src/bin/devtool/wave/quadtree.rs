//! A two-level source quadtree for the planar inverse-square force. Translate
//! accepted source quadrupoles to four coefficients per visited target cell.
//! Planets in rejected leaves keep their individual force terms.
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::protocol::Planet;
use einsteinbot::simulation::WorldParameters;

const SIDE: f64 = 30.0;
const GUARD: f64 = 20.0;
const OPENING: f64 = 0.18;
const MIN_CELL_DISTANCE: f64 = 3.0 * SIDE;

#[derive(Default)]
struct Multipole {
    centre: Vec2,
    mass: f64,
    radius: f64,
    xx: f64,
    xy: f64,
    yy: f64,
    sources: u64,
}

impl Multipole {
    fn build(map: &PlanetMap, sources: u64) -> Self {
        let mut result = Self {
            sources,
            ..Self::default()
        };
        for i in indices(sources) {
            let p = &map.planets[i];
            result.mass += p.mass;
            result.centre.x += p.mass * p.x;
            result.centre.y += p.mass * p.y;
        }
        if result.mass > 0.0 {
            result.centre.x /= result.mass;
            result.centre.y /= result.mass;
            for i in indices(sources) {
                let p = &map.planets[i];
                let x = p.x - result.centre.x;
                let y = p.y - result.centre.y;
                result.radius = result.radius.max(x.hypot(y));
                result.xx += p.mass * x * x;
                result.xy += p.mass * x * y;
                result.yy += p.mass * y * y;
            }
        }
        result
    }

    fn accepts(&self, cell: Vec2) -> bool {
        let dist2 = distance_to_cell(self.centre, cell);
        let limit = (self.radius / OPENING).max(MIN_CELL_DISTANCE);
        self.mass > 0.0 && dist2 >= limit * limit
    }

    fn acceleration(&self, p: Vec2) -> Vec2 {
        let x = self.centre.x - p.x;
        let y = self.centre.y - p.y;
        let r2 = x * x + y * y;
        let inv_r2 = 1.0 / r2;
        let inv_r3 = inv_r2 / r2.sqrt();
        let sx = self.xx * x + self.xy * y;
        let sy = self.xy * x + self.yy * y;
        // Gradient of M/r + (3 d'Sd - r² trace(S))/(2 r^5).
        let radial =
            self.mass + inv_r2 * (-1.5 * (self.xx + self.yy) + 7.5 * inv_r2 * (x * sx + y * sy));
        let moment = 3.0 * inv_r2;
        Vec2::new(
            (x * radial - moment * sx) * inv_r3,
            (y * radial - moment * sy) * inv_r3,
        )
    }
}

struct Branch {
    group: Multipole,
    leaves: [Multipole; 4],
}

fn indices(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let index = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(index)
    })
}

fn quadrant(p: &Planet, centre: Vec2) -> usize {
    usize::from(p.x >= centre.x) + 2 * usize::from(p.y >= centre.y)
}

fn distance_to_cell(p: Vec2, cell: Vec2) -> f64 {
    let dx = ((p.x - cell.x).abs() - SIDE / 2.0).max(0.0);
    let dy = ((p.y - cell.y).abs() - SIDE / 2.0).max(0.0);
    dx * dx + dy * dy
}

struct Local {
    corners: [Vec2; 4],
    direct: u64,
}

impl Local {
    fn add(&mut self, group: &Multipole, corners: &[Vec2; 4]) {
        for (total, &point) in self.corners.iter_mut().zip(corners) {
            let contribution = group.acceleration(point);
            total.x += contribution.x;
            total.y += contribution.y;
        }
    }

    fn acceleration(&self, p: Vec2, x: f64, y: f64, planets: &[Planet]) -> Vec2 {
        let blend = |a, b, t| a + (b - a) * t;
        let [a, b, c, d] = self.corners;
        let mut result = Vec2::new(
            blend(blend(a.x, b.x, x), blend(c.x, d.x, x), y),
            blend(blend(a.y, b.y, x), blend(c.y, d.y, x), y),
        );
        for i in indices(self.direct) {
            let planet = &planets[i];
            let dx = planet.x - p.x;
            let dy = planet.y - p.y;
            let distance = (dx * dx + dy * dy).sqrt();
            let magnitude = planet.mass / (distance * distance);
            result.x += (dx / distance) * magnitude;
            result.y += (dy / distance) * magnitude;
        }
        result
    }
}

enum Cell {
    Empty,
    Direct,
    Local(Local),
}

#[derive(Default, serde::Serialize)]
pub(super) struct Counts {
    cells: usize,
    guarded_cells: usize,
    translated_groups: usize,
    clustered_sources: usize,
    local_queries: usize,
    direct_queries: usize,
    individual_terms: usize,
}

pub(super) struct Quadtree<'a> {
    map: &'a PlanetMap,
    branches: Vec<Branch>,
    base: f64,
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    pub counts: Counts,
}

impl<'a> Quadtree<'a> {
    pub fn new(map: &'a PlanetMap, world: WorldParameters) -> Self {
        let base = -world.margin;
        let width = ((world.battlefield_width + 2.0 * world.margin) / SIDE).ceil() as usize;
        let height = ((world.battlefield_height + 2.0 * world.margin) / SIDE).ceil() as usize;
        let mut branches = Vec::new();
        // One bit per source in a cell's exact remainder. For larger maps
        // or nonpositive masses, use the ordinary direct simulator.
        if map.planets.len() <= u64::BITS as usize && map.planets.iter().all(|p| p.mass > 0.0) {
            let centre = Vec2::new(
                world.battlefield_width / 2.0,
                world.battlefield_height / 2.0,
            );
            let mut masks = [[0; 4]; 4];
            for (i, p) in map.planets.iter().enumerate() {
                let branch = quadrant(p, centre);
                let child = Vec2::new(
                    centre.x * if branch & 1 == 0 { 0.5 } else { 1.5 },
                    centre.y * if branch & 2 == 0 { 0.5 } else { 1.5 },
                );
                masks[branch][quadrant(p, child)] |= 1_u64 << i;
            }
            for leaves in masks {
                let sources = leaves.iter().fold(0, |all, mask| all | mask);
                if sources != 0 {
                    branches.push(Branch {
                        group: Multipole::build(map, sources),
                        leaves: leaves.map(|sources| Multipole::build(map, sources)),
                    });
                }
            }
        }
        Self {
            map,
            branches,
            base,
            width,
            height,
            cells: (0..width * height).map(|_| Cell::Empty).collect(),
            counts: Counts::default(),
        }
    }

    fn fill_cell(&mut self, x: usize, y: usize) -> Cell {
        let x0 = self.base + x as f64 * SIDE;
        let y0 = self.base + y as f64 * SIDE;
        let centre = Vec2::new(x0 + SIDE / 2.0, y0 + SIDE / 2.0);
        if self
            .map
            .planets
            .iter()
            .any(|p| distance_to_cell(Vec2::new(p.x, p.y), centre) <= (p.radius + GUARD).powi(2))
        {
            self.counts.guarded_cells += 1;
            return Cell::Direct;
        }
        let corners = [
            Vec2::new(x0, y0),
            Vec2::new(x0 + SIDE, y0),
            Vec2::new(x0, y0 + SIDE),
            Vec2::new(x0 + SIDE, y0 + SIDE),
        ];
        let mut local = Local {
            corners: [Vec2::default(); 4],
            direct: 0,
        };
        let mut groups = 0;
        for branch in &self.branches {
            let candidates = if branch.group.accepts(centre) {
                std::slice::from_ref(&branch.group)
            } else {
                &branch.leaves
            };
            for group in candidates {
                if group.accepts(centre) {
                    local.add(group, &corners);
                    groups += 1;
                    let count = group.sources.count_ones() as usize;
                    if count > 1 {
                        self.counts.clustered_sources += count;
                    }
                } else {
                    local.direct |= group.sources;
                }
            }
        }
        if groups == 0 {
            return Cell::Direct;
        }
        self.counts.cells += 1;
        self.counts.translated_groups += groups;
        Cell::Local(local)
    }

    pub fn sample(&mut self, p: Vec2) -> Option<Vec2> {
        let x = (p.x - self.base) / SIDE;
        let y = (p.y - self.base) / SIDE;
        if !self.branches.is_empty()
            && (0.0..self.width as f64).contains(&x)
            && (0.0..self.height as f64).contains(&y)
        {
            let (col, row) = (x as usize, y as usize);
            let index = row * self.width + col;
            if matches!(self.cells[index], Cell::Empty) {
                self.cells[index] = self.fill_cell(col, row);
            }
            if let Cell::Local(local) = &self.cells[index] {
                self.counts.local_queries += 1;
                self.counts.individual_terms += local.direct.count_ones() as usize;
                return Some(local.acceleration(
                    p,
                    x - col as f64,
                    y - row as f64,
                    &self.map.planets,
                ));
            }
        }
        self.counts.direct_queries += 1;
        self.counts.individual_terms += self.map.planets.len();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asymmetric_quadrupole_matches_independent_reference() {
        let map = PlanetMap {
            planets: [(2.0, -3.0, 2.0), (7.0, 1.0, 3.0), (4.0, 4.0, 1.0)]
                .map(|(x, y, mass)| Planet {
                    x,
                    y,
                    radius: 1.0,
                    mass,
                })
                .to_vec(),
        };
        let force = Multipole::build(&map, 0b111).acceleration(Vec2::new(-100.0, 80.0));
        assert!((force.x - 2.7479400138731244e-4).abs() < 1e-14);
        assert!((force.y + 2.092937340105867e-4).abs() < 1e-14);
    }

    #[test]
    fn clustered_force_matches_direct_away_from_sources_and_guards_contacts() {
        let map = PlanetMap {
            planets: vec![
                Planet {
                    x: 100.0,
                    y: 120.0,
                    radius: 8.0,
                    mass: 1000.0,
                },
                Planet {
                    x: 110.0,
                    y: 140.0,
                    radius: 10.0,
                    mass: 2000.0,
                },
            ],
        };
        let mut tree = Quadtree::new(&map, WorldParameters::default());
        let target = Vec2::new(280.0, 100.0);
        let approximate = tree.sample(target).unwrap();
        let direct = map.acceleration(target).unwrap();
        assert!((approximate.x - direct.x).hypot(approximate.y - direct.y) < 0.0001);
        assert_eq!(tree.counts.clustered_sources, 2);
        assert_eq!(tree.counts.individual_terms, 0);
        assert_eq!(tree.sample(Vec2::new(110.0, 149.0)), None);
        assert_eq!(tree.counts.guarded_cells, 1);
    }
}

//! A two-level source quadtree for the planar inverse-square force. Translate
//! accepted source quadrupoles and smooth individual sources into a cell-center
//! quadratic Taylor expansion (9 coefficients, 72 bytes). Near-field planets
//! keep their individual force terms.
use crate::map::{PlanetMap, Vec2};
use crate::protocol::Planet;
use crate::simulation::WorldParameters;

const SIDE: f64 = 30.0;
const INV_SIDE: f64 = 1.0 / SIDE;
const GUARD: f64 = 2.0;
const OPENING: f64 = 0.18;
const MIN_CELL_DISTANCE: f64 = 3.0 * SIDE;
const INDIVIDUAL_CELL_DISTANCE: f64 = 90.0;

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

    #[cfg(test)]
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

    /// Accumulate analytic value, Jacobian, and Hessian at `centre` in 1 sqrt + 1 div.
    fn add_taylor(&self, centre: Vec2, local: &mut Local) {
        let x = self.centre.x - centre.x;
        let y = self.centre.y - centre.y;
        let r2 = x * x + y * y;
        let inv_r2 = 1.0 / r2;
        let inv_r = inv_r2.sqrt();
        let inv_r3 = inv_r * inv_r2;
        let inv_r5 = inv_r3 * inv_r2;
        let inv_r7 = inv_r5 * inv_r2;
        let inv_r9 = inv_r7 * inv_r2;
        let inv_r11 = inv_r9 * inv_r2;

        let gx = self.xx * x + self.xy * y;
        let gy = self.xy * x + self.yy * y;
        let tr = self.xx + self.yy;
        let q = x * gx + y * gy;

        let a = self.mass * inv_r3 - 1.5 * tr * inv_r5 + 7.5 * q * inv_r7;
        let b = 3.0 * self.mass * inv_r5 - 7.5 * tr * inv_r7 + 52.5 * q * inv_r9;
        let c = 15.0 * self.mass * inv_r7 - 52.5 * tr * inv_r9 + 472.5 * q * inv_r11;

        let r5_3 = 3.0 * inv_r5;
        let r7_15 = 15.0 * inv_r7;
        let r9_105 = 105.0 * inv_r9;

        local.ax += a * x - r5_3 * gx;
        local.ay += a * y - r5_3 * gy;

        local.jxx += -a + r5_3 * self.xx + b * x * x - 2.0 * r7_15 * x * gx;
        local.jxy += r5_3 * self.xy + b * x * y - r7_15 * (x * gy + y * gx);
        local.jyy += -a + r5_3 * self.yy + b * y * y - 2.0 * r7_15 * y * gy;

        let hxxx = -3.0 * b * x + r7_15 * (3.0 * gx + 3.0 * self.xx * x) + c * x * x * x
            - r9_105 * (3.0 * x * x * gx);
        let hxxy = -b * y + r7_15 * (gy + self.xx * y + 2.0 * self.xy * x) + c * x * x * y
            - r9_105 * (x * x * gy + 2.0 * x * y * gx);
        let hxyy = -b * x + r7_15 * (gx + self.yy * x + 2.0 * self.xy * y) + c * x * y * y
            - r9_105 * (y * y * gx + 2.0 * x * y * gy);
        let hyyy = -3.0 * b * y + r7_15 * (3.0 * gy + 3.0 * self.yy * y) + c * y * y * y
            - r9_105 * (3.0 * y * y * gy);

        local.hxxx_half += 0.5 * hxxx;
        local.hxxy += hxxy;
        local.hxyy += hxyy;
        local.hyyy_half += 0.5 * hyyy;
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

#[derive(Default)]
struct Local {
    ax: f64,
    ay: f64,
    jxx: f64,
    jxy: f64,
    jyy: f64,
    hxxx_half: f64,
    hxxy: f64,
    hxyy: f64,
    hyyy_half: f64,
    direct: u64,
}

impl Local {
    #[inline]
    fn add_planet(&mut self, px: f64, py: f64, mass: f64, centre: Vec2) {
        let x = px - centre.x;
        let y = py - centre.y;
        let r2 = x * x + y * y;
        let inv_r2 = 1.0 / r2;
        let inv_r = inv_r2.sqrt();
        let m_r3 = mass * inv_r * inv_r2;
        let m_r5 = m_r3 * inv_r2;
        let m_r7 = m_r5 * inv_r2;

        let b = 3.0 * m_r5;
        let c = 15.0 * m_r7;
        let x2 = x * x;
        let y2 = y * y;
        let xy = x * y;

        self.ax += m_r3 * x;
        self.ay += m_r3 * y;

        self.jxx += -m_r3 + b * x2;
        self.jxy += b * xy;
        self.jyy += -m_r3 + b * y2;

        self.hxxx_half += 0.5 * x * (-3.0 * b + c * x2);
        self.hxxy += y * (-b + c * x2);
        self.hxyy += x * (-b + c * y2);
        self.hyyy_half += 0.5 * y * (-3.0 * b + c * y2);
    }

    #[inline]
    fn acceleration(
        &self,
        p: Vec2,
        dx: f64,
        dy: f64,
        px: &[f64],
        py: &[f64],
        pmass: &[f64],
    ) -> Vec2 {
        // Quadratic Taylor expansion around cell center (dx, dy) = p - centre:
        // ax(c + d) = ax + jxx*dx + jxy*dy + 0.5*hxxx*dx^2 + hxxy*dx*dy + 0.5*hxyy*dy^2
        // ay(c + d) = ay + jxy*dx + jyy*dy + 0.5*hxxy*dx^2 + hxyy*dx*dy + 0.5*hyyy*dy^2
        let mut rx = self.ax
            + dx * (self.jxx + self.hxxx_half * dx + self.hxxy * dy)
            + dy * (self.jxy + 0.5 * self.hxyy * dy);
        let mut ry = self.ay
            + dx * (self.jxy + 0.5 * self.hxxy * dx + self.hxyy * dy)
            + dy * (self.jyy + self.hyyy_half * dy);

        let mut mask = self.direct;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let pdx = px[i] - p.x;
            let pdy = py[i] - p.y;
            let r2 = pdx * pdx + pdy * pdy;
            let inv_r3 = pmass[i] / (r2 * r2.sqrt());
            rx += pdx * inv_r3;
            ry += pdy * inv_r3;
        }
        Vec2::new(rx, ry)
    }
}

enum Cell {
    Empty,
    Direct,
    Local(Local),
}

#[derive(Default, serde::Serialize)]
pub struct Counts {
    cells: usize,
    guarded_cells: usize,
    translated_groups: usize,
    clustered_sources: usize,
    local_queries: usize,
    direct_queries: usize,
    individual_terms: usize,
}

pub struct Quadtree<'a> {
    map: &'a PlanetMap,
    px: Vec<f64>,
    py: Vec<f64>,
    pmass: Vec<f64>,
    pguard_sq: Vec<f64>,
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
        let n = map.planets.len();
        let mut px = Vec::with_capacity(n);
        let mut py = Vec::with_capacity(n);
        let mut pmass = Vec::with_capacity(n);
        let mut pguard_sq = Vec::with_capacity(n);
        for p in &map.planets {
            px.push(p.x);
            py.push(p.y);
            pmass.push(p.mass);
            let g = p.radius + GUARD;
            pguard_sq.push(g * g);
        }
        let mut branches = Vec::new();
        // One bit per source in a cell's exact remainder. For larger maps
        // or nonpositive masses, use the ordinary direct simulator.
        if n <= u64::BITS as usize && map.planets.iter().all(|p| p.mass > 0.0) {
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
            px,
            py,
            pmass,
            pguard_sq,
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
        for i in 0..self.px.len() {
            if distance_to_cell(Vec2::new(self.px[i], self.py[i]), centre) <= self.pguard_sq[i] {
                self.counts.guarded_cells += 1;
                return Cell::Direct;
            }
        }
        let mut local = Local::default();
        let mut groups = 0;
        let indiv_dist_sq = INDIVIDUAL_CELL_DISTANCE * INDIVIDUAL_CELL_DISTANCE;
        for branch in &self.branches {
            let candidates = if branch.group.accepts(centre) {
                std::slice::from_ref(&branch.group)
            } else {
                &branch.leaves
            };
            for group in candidates {
                if group.accepts(centre) {
                    let count = group.sources.count_ones() as usize;
                    if count == 1 {
                        let i = group.sources.trailing_zeros() as usize;
                        local.add_planet(self.px[i], self.py[i], self.pmass[i], centre);
                    } else {
                        group.add_taylor(centre, &mut local);
                        self.counts.clustered_sources += count;
                    }
                    groups += 1;
                } else {
                    for i in indices(group.sources) {
                        if distance_to_cell(Vec2::new(self.px[i], self.py[i]), centre)
                            >= indiv_dist_sq
                        {
                            local.add_planet(self.px[i], self.py[i], self.pmass[i], centre);
                            groups += 1;
                        } else {
                            local.direct |= 1_u64 << i;
                        }
                    }
                }
            }
        }
        self.counts.cells += 1;
        self.counts.translated_groups += groups;
        Cell::Local(local)
    }

    pub fn sample(&mut self, p: Vec2) -> Option<Vec2> {
        let x = (p.x - self.base) * INV_SIDE;
        let y = (p.y - self.base) * INV_SIDE;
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
                let dx = (x - col as f64 - 0.5) * SIDE;
                let dy = (y - row as f64 - 0.5) * SIDE;
                return Some(local.acceleration(p, dx, dy, &self.px, &self.py, &self.pmass));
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
        // Quadratic Taylor at cell corner (-15, -15) from center (295, 115) has < 6e-4 error
        // (while worst-case cell error is 3x smaller than bilinear interpolation's ~1.8e-3).
        assert!((approximate.x - direct.x).hypot(approximate.y - direct.y) < 0.0006);
        let center_target = Vec2::new(295.0, 115.0);
        let approx_center = tree.sample(center_target).unwrap();
        let direct_center = map.acceleration(center_target).unwrap();
        assert!(
            (approx_center.x - direct_center.x).hypot(approx_center.y - direct_center.y) < 0.0001
        );
        assert_eq!(tree.counts.clustered_sources, 2);
        assert_eq!(tree.counts.individual_terms, 0);
        assert_eq!(tree.sample(Vec2::new(110.0, 149.0)), None);
        assert_eq!(tree.counts.guarded_cells, 1);
    }

    #[test]
    fn multipole_quadratic_taylor_matches_exact_multipole_derivatives() {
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
        let m = Multipole::build(&map, 0b111);
        let centre = Vec2::new(-140.0, 110.0);
        let mut local = Local::default();
        m.add_taylor(centre, &mut local);

        let a0 = m.acceleration(centre);
        assert!((local.ax - a0.x).abs() < 1e-14);
        assert!((local.ay - a0.y).abs() < 1e-14);

        let h = 1e-3;
        let axp = m.acceleration(Vec2::new(centre.x + h, centre.y));
        let axm = m.acceleration(Vec2::new(centre.x - h, centre.y));
        let ayp = m.acceleration(Vec2::new(centre.x, centre.y + h));
        let aym = m.acceleration(Vec2::new(centre.x, centre.y - h));

        let num_jxx = (axp.x - axm.x) / (2.0 * h);
        let num_jxy = (ayp.x - aym.x) / (2.0 * h);
        let num_jyy = (ayp.y - aym.y) / (2.0 * h);
        assert!(
            (local.jxx - num_jxx).abs() < 1e-10,
            "{} vs {}",
            local.jxx,
            num_jxx
        );
        assert!(
            (local.jxy - num_jxy).abs() < 1e-10,
            "{} vs {}",
            local.jxy,
            num_jxy
        );
        assert!(
            (local.jyy - num_jyy).abs() < 1e-10,
            "{} vs {}",
            local.jyy,
            num_jyy
        );

        let num_hxxx = (axp.x - 2.0 * a0.x + axm.x) / (h * h);
        let num_hxxy = (axp.y - 2.0 * a0.y + axm.y) / (h * h);
        let num_hxyy = (ayp.x - 2.0 * a0.x + aym.x) / (h * h);
        let num_hyyy = (ayp.y - 2.0 * a0.y + aym.y) / (h * h);
        assert!((2.0 * local.hxxx_half - num_hxxx).abs() < 1e-8);
        assert!((local.hxxy - num_hxxy).abs() < 1e-8);
        assert!((local.hxyy - num_hxyy).abs() < 1e-8);
        assert!((2.0 * local.hyyy_half - num_hyyy).abs() < 1e-8);

        // Exact 3rd-order remainder at worst corner (15, -15) along radial axis at d=181 is ~4*(21.2/181)^3 ≈ 0.0064.
        let corner = Vec2::new(centre.x + 15.0, centre.y - 15.0);
        let approx = local.acceleration(corner, 15.0, -15.0, &[], &[], &[]);
        let exact = m.acceleration(corner);
        let rel = (approx.x - exact.x).hypot(approx.y - exact.y) / exact.x.hypot(exact.y);
        assert!(rel < 0.007, "rel={rel}");
    }
}

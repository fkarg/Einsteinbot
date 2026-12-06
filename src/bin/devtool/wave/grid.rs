//! Eager shared field index. Only the build differs between the direct and
//! FMM variants; both waves use the same guarded bilinear lookup.
use super::fmm::Fmm;
use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::simulation::WorldParameters;

const SIDE: f64 = 20.0;
const GUARD: f64 = 20.0;

pub(super) struct Grid {
    base: f64,
    width: usize,
    height: usize,
    guarded: Vec<bool>,
    samples: Vec<[f64; 3]>,
}

impl Grid {
    pub fn build(
        map: &PlanetMap,
        world: WorldParameters,
        fmm: Option<&Fmm>,
    ) -> Result<Self, String> {
        let base = -world.margin;
        let width = ((world.battlefield_width + 2.0 * world.margin) / SIDE).ceil() as usize;
        let height = ((world.battlefield_height + 2.0 * world.margin) / SIDE).ceil() as usize;
        let coord = |index: usize| base + index as f64 * SIDE;
        let targets: Vec<_> = (0..=height)
            .flat_map(|y| (0..=width).map(move |x| [coord(x), coord(y), 0.0]))
            .collect();
        let samples = if let Some(fmm) = fmm {
            fmm.field(map).evaluate(&targets, true)?.to_vec()
        } else {
            // A singular node can only be used by a guarded cell.
            targets
                .iter()
                .map(|&[x, y, _]| {
                    let a = map.acceleration(Vec2::new(x, y)).unwrap_or_default();
                    [a.x, a.y, 0.0]
                })
                .collect()
        };
        let guarded = (0..height)
            .flat_map(|y| {
                (0..width).map(move |x| {
                    map.planets.iter().any(|planet| {
                        let dx = ((planet.x - (coord(x) + SIDE / 2.0)).abs() - SIDE / 2.0).max(0.0);
                        let dy = ((planet.y - (coord(y) + SIDE / 2.0)).abs() - SIDE / 2.0).max(0.0);
                        dx * dx + dy * dy <= (planet.radius + GUARD).powi(2)
                    })
                })
            })
            .collect();
        Ok(Self {
            base,
            width,
            height,
            guarded,
            samples,
        })
    }

    pub fn nodes(&self) -> usize {
        self.samples.len()
    }

    pub fn sample(&self, p: Vec2) -> Option<Vec2> {
        let x = (p.x - self.base) / SIDE;
        let y = (p.y - self.base) / SIDE;
        if !(0.0..self.width as f64).contains(&x) || !(0.0..self.height as f64).contains(&y) {
            return None;
        }
        let col = x as usize;
        let row = y as usize;
        if self.guarded[row * self.width + col] {
            return None;
        }
        let base = row * (self.width + 1) + col;
        let next = base + self.width + 1;
        let dx = x - col as f64;
        let dy = y - row as f64;
        let interpolate = |axis| {
            let blend = |a: f64, b: f64, t| a + (b - a) * t;
            let top = blend(self.samples[base][axis], self.samples[base + 1][axis], dx);
            let bottom = blend(self.samples[next][axis], self.samples[next + 1][axis], dx);
            blend(top, bottom, dy)
        };
        Some(Vec2::new(interpolate(0), interpolate(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Planet;

    #[test]
    fn direct_grid_uses_exact_node_values_and_guards_near_planets() {
        let map = PlanetMap {
            planets: vec![Planet {
                x: 100.0,
                y: 100.0,
                radius: 10.0,
                mass: 1000.0,
            }],
        };
        let grid = Grid::build(&map, WorldParameters::default(), None).unwrap();
        let node = Vec2::new(200.0, 100.0);
        assert_eq!(grid.sample(node), map.acceleration(node).ok());
        assert_eq!(grid.sample(Vec2::new(129.0, 100.0)), None);
        assert_eq!(grid.sample(Vec2::new(-501.0, 100.0)), None);
    }
}

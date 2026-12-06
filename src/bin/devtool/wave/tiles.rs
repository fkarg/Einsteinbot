use einsteinbot::map::{PlanetMap, Vec2};
use einsteinbot::simulation::WorldParameters;

const SIDE: f64 = 30.0;
const GUARD: f64 = 20.0;
const WARM_RADIUS: i32 = 4;

struct Expansion {
    centre: Vec2,
    value: Vec2,
    linear: [[f64; 2]; 2],
    quadratic: [[[f64; 2]; 2]; 2],
    warmed: bool,
}

impl Expansion {
    fn evaluate(&self, p: Vec2) -> Vec2 {
        let x = p.x - self.centre.x;
        let y = p.y - self.centre.y;
        let component = |value, axis: usize| {
            let [dx, dy] = self.linear[axis];
            let [[dxx, dxy], [_, dyy]] = self.quadratic[axis];
            value + x * dx + y * dy + 0.5 * (x * x * dxx + 2.0 * x * y * dxy + y * y * dyy)
        };
        Vec2::new(component(self.value.x, 0), component(self.value.y, 1))
    }
}

enum Cell {
    Empty,
    Direct,
    Approximate(Expansion),
}

#[derive(Default, serde::Serialize)]
pub(super) struct Counts {
    pub built: usize,
    pub warmed_used: usize,
    pub approx_queries: usize,
    pub direct_queries: usize,
}

pub(super) struct Tiles<'a> {
    map: &'a PlanetMap,
    base: Vec2,
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    pub counts: Counts,
}

impl<'a> Tiles<'a> {
    pub fn new(map: &'a PlanetMap, world: WorldParameters) -> Self {
        let base = Vec2::new(-world.margin, -world.margin);
        let width = ((world.battlefield_width + 2.0 * world.margin) / SIDE).ceil() as usize;
        let height = ((world.battlefield_height + 2.0 * world.margin) / SIDE).ceil() as usize;
        Self {
            map,
            base,
            width,
            height,
            cells: (0..width * height).map(|_| Cell::Empty).collect(),
            counts: Counts::default(),
        }
    }

    fn coordinates(&self, p: Vec2) -> (i32, i32) {
        (
            ((p.x - self.base.x) / SIDE).floor() as i32,
            ((p.y - self.base.y) / SIDE).floor() as i32,
        )
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height)
            .then(|| y as usize * self.width + x as usize)
    }

    fn fill(&mut self, index: usize, warmed: bool) {
        if !matches!(self.cells[index], Cell::Empty) {
            return;
        }
        let centre = Vec2::new(
            self.base.x + SIDE * (index % self.width) as f64 + SIDE / 2.0,
            self.base.y + SIDE * (index / self.width) as f64 + SIDE / 2.0,
        );
        // Guard the entire tile, including the corners. The ordinary simulator
        // handles gravity and collision whenever a guarded tile is queried.
        if self.map.planets.iter().any(|planet| {
            let dx = ((planet.x - centre.x).abs() - SIDE / 2.0).max(0.0);
            let dy = ((planet.y - centre.y).abs() - SIDE / 2.0).max(0.0);
            dx * dx + dy * dy <= (planet.radius + GUARD).powi(2)
        }) {
            self.cells[index] = Cell::Direct;
            return;
        }
        let value = self.map.acceleration(centre).expect("guarded centre");
        let j = self
            .map
            .acceleration_jacobian(centre)
            .expect("guarded centre");
        let h = self
            .map
            .acceleration_hessian(centre)
            .expect("guarded centre");
        self.cells[index] = Cell::Approximate(Expansion {
            centre,
            value,
            linear: [[j.xx, j.xy], [j.yx, j.yy]],
            quadratic: h.values,
            warmed,
        });
        self.counts.built += 1;
    }

    pub fn warm(&mut self, origin: Vec2) {
        let (x, y) = self.coordinates(origin);
        for row in y - WARM_RADIUS..=y + WARM_RADIUS {
            for col in x - WARM_RADIUS..=x + WARM_RADIUS {
                if let Some(index) = self.index(col, row) {
                    self.fill(index, true);
                }
            }
        }
    }

    pub fn sample(&mut self, position: Vec2) -> Option<Vec2> {
        let (x, y) = self.coordinates(position);
        if let Some(index) = self.index(x, y) {
            self.fill(index, false);
            if let Cell::Approximate(tile) = &mut self.cells[index] {
                self.counts.approx_queries += 1;
                self.counts.warmed_used += usize::from(tile.warmed);
                tile.warmed = false;
                return Some(tile.evaluate(position));
            }
        }
        self.counts.direct_queries += 1;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use einsteinbot::protocol::Planet;

    #[test]
    fn guarded_tile_defers_collision_and_warm_tiles_match_cold_tiles() {
        let map = PlanetMap {
            planets: vec![Planet {
                x: 100.0,
                y: 100.0,
                radius: 10.0,
                mass: 1000.0,
            }],
        };
        let mut cold = Tiles::new(&map, WorldParameters::default());
        let mut warm = Tiles::new(&map, WorldParameters::default());
        let origin = Vec2::new(175.0, 100.0);
        warm.warm(origin);
        assert_eq!(cold.sample(Vec2::new(109.0, 100.0)), None);
        assert_eq!(warm.sample(Vec2::new(109.0, 100.0)), None);
        let value = warm.sample(origin).unwrap();
        assert!(value.x < 0.0);
        assert_eq!(Some(value), cold.sample(origin));
        assert_eq!(warm.counts.warmed_used, 1);
    }
}

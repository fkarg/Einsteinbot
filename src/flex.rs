//! Geometry and controls for voluntary live targeting restrictions.
use crate::protocol::{Planet, Point};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub const MIN_FITTED_PATHS: usize = 96;
pub const HORIZON: usize = 600;
pub const FIXED_SPEED: i32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlexRules {
    pub orbit: bool,
    pub half_orbit: bool,
    pub single_projectile: bool,
    pub blocked_loop: bool,
    pub s_curve: bool,
    pub fixed_speed: bool,
    pub overtake: bool,
    pub long_goodbye: bool,
}

impl FlexRules {
    pub const ALL: Self = Self {
        orbit: true,
        half_orbit: true,
        single_projectile: true,
        blocked_loop: true,
        s_curve: true,
        fixed_speed: true,
        overtake: true,
        long_goodbye: true,
    };

    pub fn uses_geometry(self) -> bool {
        self.orbit || self.half_orbit || self.blocked_loop || self.s_curve || self.long_goodbye
    }

    pub fn uses_timing(self) -> bool {
        self.overtake || self.long_goodbye
    }

    pub fn needs_full_search(self) -> bool {
        self.uses_geometry() || self.uses_timing() || self.fixed_speed
    }

    pub fn accepts_path(self, path: &[Point], target: &Point, planets: &[Planet]) -> bool {
        let angles: Vec<_> = planets.iter().map(|planet| turns(path, planet)).collect();
        let max_turn = angles
            .iter()
            .fold(0.0_f64, |max, &(a, b)| max.max(a).max(b));
        let required = if self.orbit || self.blocked_loop || self.long_goodbye {
            TAU
        } else if self.half_orbit {
            PI
        } else {
            0.0
        };
        max_turn >= required
            && (!self.blocked_loop
                || path
                    .first()
                    .is_some_and(|start| blocked(start, target, planets)))
            && (!self.s_curve || s_curve(path, &angles))
    }
}

/// Largest signed angular excursions in both directions. Reversals unwind progress.
fn excursions(increments: impl Iterator<Item = f64>) -> (f64, f64) {
    let (mut current, mut min, mut max) = (0.0_f64, 0.0_f64, 0.0_f64);
    let (mut forward, mut backward) = (0.0_f64, 0.0_f64);
    for angle in increments {
        current += angle;
        forward = forward.max(current - min);
        backward = backward.max(max - current);
        min = min.min(current);
        max = max.max(current);
    }
    (forward, backward)
}

pub fn turns(points: &[Point], planet: &Planet) -> (f64, f64) {
    let relative = |p: &Point| (f64::from(p.x) - planet.x, f64::from(p.y) - planet.y);
    excursions(points.windows(2).map(|pair| {
        let ((ax, ay), (bx, by)) = (relative(&pair[0]), relative(&pair[1]));
        (ax * by - ay * bx).atan2(ax * bx + ay * by)
    }))
}

pub fn s_curve(points: &[Point], turns: &[(f64, f64)]) -> bool {
    let opposite_planets = turns.iter().enumerate().any(|(i, &(forward, _))| {
        forward >= FRAC_PI_2
            && turns
                .iter()
                .enumerate()
                .any(|(j, &(_, backward))| i != j && backward >= FRAC_PI_2)
    });
    if !opposite_planets {
        return false;
    }
    // A straight shot between two planets can sweep both bearings without bending.
    let segment = |a: &Point, b: &Point| {
        (
            f64::from(b.x) - f64::from(a.x),
            f64::from(b.y) - f64::from(a.y),
        )
    };
    let (left, right) = excursions(points.windows(3).map(|p| {
        let ((ax, ay), (bx, by)) = (segment(&p[0], &p[1]), segment(&p[1], &p[2]));
        (ax * by - ay * bx).atan2(ax * bx + ay * by)
    }));
    left >= PI / 6.0 && right >= PI / 6.0
}

pub fn blocked(start: &Point, target: &Point, planets: &[Planet]) -> bool {
    let (x, y) = (f64::from(start.x), f64::from(start.y));
    let (dx, dy) = (f64::from(target.x) - x, f64::from(target.y) - y);
    let length2 = dx * dx + dy * dy;
    length2 > 0.0
        && planets.iter().any(|p| {
            let t = (((p.x - x) * dx + (p.y - y) * dy) / length2).clamp(0.0, 1.0);
            (x + t * dx - p.x).hypot(y + t * dy - p.y) <= p.radius
        })
}

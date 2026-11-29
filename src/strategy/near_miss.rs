use super::{closest_segment_passage, fractional};
use crate::map::Vec2;
use crate::protocol::Point;
use crate::simulation::{PredictedTrajectory, Termination};
use std::collections::VecDeque;
use std::sync::Arc;

const MAX_PATHS: usize = 4;
const MAX_AGE_MS: i64 = 5_000;
const MAX_MISS_DISTANCE: f64 = 12.0;
const ANGLE_PROBE: f64 = 0.05;

#[derive(Clone, Debug, Default)]
pub(super) struct OwnPaths {
    paths: VecDeque<OwnPath>,
    pub(super) launch_floor: u64,
}

#[derive(Clone, Debug)]
struct OwnPath {
    velocity: i32,
    angle: f64,
    finished_ms: i64,
    points: Arc<[Point]>,
}

impl OwnPaths {
    pub(super) fn reset(&mut self, last_launch: u64) {
        self.paths.clear();
        self.launch_floor = last_launch;
    }

    pub(super) fn record(&mut self, velocity: f64, angle: f64, finished_ms: i64, points: &[Point]) {
        let speed = velocity as i32;
        if speed < fractional::MIN_SPEED
            || f64::from(speed) != velocity
            || !angle.is_finite()
            || points.len() < 4
        {
            return;
        }
        if self.paths.len() == MAX_PATHS {
            self.paths.pop_front();
        }
        self.paths.push_back(OwnPath {
            velocity: speed,
            angle,
            finished_ms,
            points: Arc::from(points),
        });
    }

    pub(super) fn recent_miss(
        &self,
        now_ms: i64,
        max_velocity: i32,
        own: u32,
        roster: &[(u32, Vec2)],
        radius: f64,
    ) -> Option<MeasuredMiss> {
        self.paths.iter().rev().find_map(|shot| {
            let age = now_ms.checked_sub(shot.finished_ms)?;
            if !(0..=MAX_AGE_MS).contains(&age) || shot.velocity > max_velocity {
                return None;
            }
            let (end, regular) = shot.points.split_last()?;
            // The endpoint of a real player hit is a partial-tick sample.
            if roster
                .iter()
                .any(|&(_, p)| distance_squared(p, point(end)) <= (radius + 0.001).powi(2))
            {
                return None;
            }
            let (victim, target, (_, index, fraction)) = roster
                .iter()
                .copied()
                .filter(|&(id, _)| id != own)
                .map(|(id, p)| (id, p, closest_segment_passage(&p, regular)))
                .filter(|&(_, _, (distance, index, fraction))| {
                    distance > radius
                        && distance <= MAX_MISS_DISTANCE
                        && index as f64 + fraction + 1.0 < regular.len() as f64 - 1.0
                })
                .min_by(|a, b| a.2.0.total_cmp(&b.2.0))?;
            let start = point(&regular[index]);
            let end = point(&regular[index + 1]);
            let tangent = Vec2::new(end.x - start.x, end.y - start.y);
            let length = tangent.x.hypot(tangent.y);
            if length == 0.0 {
                return None;
            }
            let normal = Vec2::new(-tangent.y / length, tangent.x / length);
            let pass = interpolate(start, end, fraction);
            let offset = (target.x - pass.x) * normal.x + (target.y - pass.y) * normal.y;
            // A clamped segment endpoint can be close while its transverse offset is tiny.
            if offset.abs() <= radius {
                return None;
            }
            Some(MeasuredMiss {
                victim,
                velocity: shot.velocity,
                angle: shot.angle,
                finished_ms: shot.finished_ms,
                tick: index as f64 + fraction,
                normal,
                offset,
            })
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MeasuredMiss {
    pub(super) victim: u32,
    pub(super) velocity: i32,
    pub(super) angle: f64,
    pub(super) finished_ms: i64,
    pub(super) tick: f64,
    normal: Vec2,
    offset: f64,
}

impl MeasuredMiss {
    /// Estimate the derivative on the current map, then correct the observed offset.
    pub(super) fn corrected_angle(
        self,
        simulate: impl Fn(f64, usize) -> Option<PredictedTrajectory>,
    ) -> Option<f64> {
        let index = self.tick.floor() as usize;
        let fraction = self.tick - index as f64;
        let at = |angle| {
            let path = simulate(angle, index + 2)?;
            if path.termination != Termination::SampleLimit {
                return None;
            }
            let p = interpolate(
                point(path.points.get(index)?),
                point(path.points.get(index + 1)?),
                fraction,
            );
            Some(p.x * self.normal.x + p.y * self.normal.y)
        };
        let (minus, center, plus) = (
            at(self.angle - ANGLE_PROBE)?,
            at(self.angle)?,
            at(self.angle + ANGLE_PROBE)?,
        );
        let left = (center - minus) / ANGLE_PROBE;
        let right = (plus - center) / ANGLE_PROBE;
        let slope = (left + right) / 2.0;
        let adjustment = self.offset / slope;
        (left * right > 0.0
            && (left - right).abs() <= 0.30 * slope.abs()
            && adjustment.abs() <= 1.0)
            .then(|| fractional::wire_angle(self.angle + adjustment))
    }
}

fn point(point: &Point) -> Vec2 {
    Vec2::new(f64::from(point.x), f64::from(point.y))
}

fn interpolate(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn distance_squared(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retry_requires_a_recent_affordable_measured_miss() {
        let mut paths = OwnPaths::default();
        let points = (0..=6)
            .map(|tick| Point {
                x: tick as f32 * 8.0,
                y: 0.0,
            })
            .collect::<Vec<_>>();
        paths.record(8.0, 0.0, 1_000, &points);
        let roster = [(0, Vec2::new(0.0, 0.0)), (1, Vec2::new(16.0, 6.0))];
        let miss = |now, energy| paths.recent_miss(now, energy, 0, &roster, 4.0);
        assert!(miss(999, 8).is_none());
        assert!(miss(6_000, 7).is_none());
        let boundary = miss(6_000, 8).unwrap();
        assert_eq!(
            (boundary.victim, boundary.velocity, boundary.tick),
            (1, 8, 2.0)
        );
        assert!(miss(6_001, 8).is_none());
    }
}

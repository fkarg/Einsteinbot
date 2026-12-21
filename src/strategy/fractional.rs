use super::closest_segment_passage;
use crate::map::Vec2;
use crate::protocol::Point;
use crate::simulation::PredictedTrajectory;

pub(super) const MAX_APPROACH_DISTANCE: f64 = 14.0;
// The replay screened these speeds and keeps away from the fractional speed-3
// convention used by the protocol for debris.
pub(super) const MIN_SPEED: i32 = 4;
const ANGLE_PROBE: f64 = 0.15;
const MAX_ANGLE_CHANGE: f64 = 0.55;
const MIN_ANGLE_CHANGE: f64 = 0.007;
const MAX_CENTER_OFFSET: f64 = 1.5;
const PASSAGE_TICKS: usize = 7;

/// Improve the centre crossing in one existing aiming basin. The callback
/// integrates the field without players so the path can reach the target plane.
/// The caller checks the actual rounded command with the complete roster.
pub(super) fn centered_angle(
    angle: f64,
    own: u32,
    roster: &[(u32, Vec2)],
    initial_samples: usize,
    simulate: impl Fn(f64, usize) -> Option<PredictedTrajectory>,
) -> Option<(f64, u32)> {
    let path = simulate(angle, initial_samples)?;
    let (victim, target, (distance, passage, _)) = roster
        .iter()
        .copied()
        .filter(|&(id, _)| id != own)
        .map(|(id, target)| (id, target, closest_segment_passage(&target, &path.points)))
        .min_by(|a, b| a.2.0.total_cmp(&b.2.0))?;
    if distance > MAX_APPROACH_DISTANCE {
        return None;
    }
    let start = point(path.points.get(passage)?);
    let delta = displacement(point(path.points.get(passage + 1)?), start);
    let length = delta.norm_squared().sqrt();
    if length == 0.0 {
        return None;
    }

    let direction = Vec2::new(delta.x / length, delta.y / length);
    let offset = |points: &[Point]| transverse_at_passage(points, target, direction, passage);
    let nominal = offset(&path.points)?;
    let probe_samples = passage + PASSAGE_TICKS + 2;
    let shifted = offset(&simulate(angle + ANGLE_PROBE, probe_samples)?.points)?;
    let correction = -nominal * ANGLE_PROBE / (shifted - nominal);
    if !(MIN_ANGLE_CHANGE..=MAX_ANGLE_CHANGE).contains(&correction.abs()) {
        return None;
    }
    // Round before verification so the bytes we send represent the checked trajectory.
    let angle = wire_angle(angle + correction);
    let refined = simulate(angle, probe_samples)?;
    (offset(&refined.points)?.abs() <= MAX_CENTER_OFFSET).then_some((angle, victim))
}

pub(super) fn wire_angle(angle: f64) -> f64 {
    let millidegrees = (angle * 1000.0).round() as i32;
    f64::from((millidegrees + 180_000).rem_euclid(360_000) - 180_000) / 1000.0
}

/// Try one interpolated angle when neighboring shots cross the same target plane
/// on opposite sides within a few ticks of one another.
pub(super) fn bracket_bearing(
    bearing: f64,
    target: Vec2,
    forward: Vec2,
    simulate: impl Fn(f64) -> Option<PredictedTrajectory>,
) -> Option<f64> {
    const HALF_BRACKET: f64 = 1.5;
    let crossing = |angle| {
        let path = simulate(angle)?;
        path.points.windows(2).enumerate().find_map(|(tick, pair)| {
            let a = displacement(point(&pair[0]), target);
            let b = displacement(point(&pair[1]), target);
            let from = a.x * forward.x + a.y * forward.y;
            let to = b.x * forward.x + b.y * forward.y;
            if from > 0.0 || to < 0.0 || to <= from {
                return None;
            }
            let fraction = -from / (to - from);
            let side_a = forward.x * a.y - forward.y * a.x;
            let side_b = forward.x * b.y - forward.y * b.x;
            Some((tick, side_a + fraction * (side_b - side_a)))
        })
    };
    let (left_tick, left) = crossing(bearing - HALF_BRACKET)?;
    let (right_tick, right) = crossing(bearing + HALF_BRACKET)?;
    if left_tick.abs_diff(right_tick) > 4 || !(left >= 0.0 && right <= 0.0) || left == right {
        return None;
    }
    Some(wire_angle(
        bearing - HALF_BRACKET + 2.0 * HALF_BRACKET * left / (left - right),
    ))
}

fn transverse_at_passage(
    points: &[Point],
    target: Vec2,
    direction: Vec2,
    passage: usize,
) -> Option<f64> {
    let along = |p: Vec2| p.x * direction.x + p.y * direction.y;
    let start = passage.saturating_sub(PASSAGE_TICKS);
    let end = (passage + PASSAGE_TICKS + 2).min(points.len());
    points
        .get(start..end)?
        .windows(2)
        .enumerate()
        .filter_map(|(i, pair)| {
            let a = displacement(point(&pair[0]), target);
            let b = displacement(point(&pair[1]), target);
            let from = along(a);
            let to = along(b);
            if from > 0.0 || to < 0.0 || to <= from {
                return None;
            }
            let fraction = -from / (to - from);
            let crossing = Vec2::new(a.x + fraction * (b.x - a.x), a.y + fraction * (b.y - a.y));
            Some((
                (start + i).abs_diff(passage),
                direction.x * crossing.y - direction.y * crossing.x,
            ))
        })
        .min_by_key(|&(distance, _)| distance)
        .map(|(_, offset)| offset)
}

fn point(point: &Point) -> Vec2 {
    Vec2::new(f64::from(point.x), f64::from(point.y))
}

fn displacement(to: Vec2, from: Vec2) -> Vec2 {
    Vec2::new(to.x - from.x, to.y - from.y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::Termination;

    #[test]
    fn bearing_bracket_requires_crossings_on_both_sides_of_the_target() {
        let target = Vec2::new(100.0, 100.0);
        let forward = Vec2::new(1.0, 0.0);
        let path = |y, end| PredictedTrajectory {
            points: vec![Point { x: 90.0, y }, Point { x: end, y }],
            termination: Termination::SampleLimit,
        };
        assert_eq!(
            bracket_bearing(0.0, target, forward, |angle| {
                Some(if angle < 0.0 {
                    path(106.0, 110.0)
                } else {
                    path(98.0, 110.0)
                })
            }),
            Some(0.75)
        );
        assert_eq!(
            bracket_bearing(0.0, target, forward, |angle| {
                Some(if angle < 0.0 {
                    path(106.0, 110.0)
                } else {
                    path(98.0, 99.0)
                })
            }),
            None
        );
    }
}

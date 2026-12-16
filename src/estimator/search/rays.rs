//! Experimental birth start. Two residual directions from distinct paths locate a
//! centre. The magnitudes each imply a mass. The ordinary fit decides adoption.
use super::{SearchTuning, Shot, WorldParameters, overlaps_any, planet_at};
use crate::estimator::{SPAWN_CLEARANCE, fit::Unexplained};

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub(super) fn proposal(
    windows: &[Unexplained],
    theta: &[[f64; 3]],
    paths: &[Shot],
    spawns: &[[f32; 2]],
    tuning: &SearchTuning,
) -> Option<[f64; 3]> {
    // Limit pair work and avoid spending it on adjacent samples of a single arc.
    let mut rays: Vec<&Unexplained> = Vec::new();
    for w in windows {
        if rays.len() >= tuning.max_seeds || w.significance < tuning.seed_significance {
            break;
        }
        if !rays.iter().any(|a| a.shot == w.shot) {
            rays.push(w);
        }
    }
    let world = WorldParameters::default();
    let distance =
        |p: &[f64; 3], q: &[f32; 2]| (p[0] - f64::from(q[0])).hypot(p[1] - f64::from(q[1]));
    let potential = |p: &[f64; 3], q: &[f32; 2]| planet_at(*p).mass / distance(p, q).max(1e-6);
    let base: Vec<f64> = if tuning.ray_potential {
        spawns
            .iter()
            .map(|q| theta.iter().map(|p| potential(p, q)).sum())
            .collect()
    } else {
        Vec::new()
    };
    let mut best = None;
    let mut best_score = 0.;
    for (i, a) in rays.iter().enumerate() {
        for b in &rays[..i] {
            let [u, v] = [a.acceleration, b.acceleration];
            let [m, n] = [u[0].hypot(u[1]), v[0].hypot(v[1])];
            let det = cross(u, v);
            // Reject nearly parallel or backward intersections.
            if det.abs() <= 0.1 * m * n {
                continue;
            }
            let delta = [b.position[0] - a.position[0], b.position[1] - a.position[1]];
            let t = cross(delta, v) / det;
            let s = cross(delta, u) / det;
            if t <= 0. || s <= 0. {
                continue;
            }
            let [x, y] = [a.position[0] + t * u[0], a.position[1] + t * u[1]];
            let ma = m * (t * m).powi(2);
            let mb = n * (s * n).powi(2);
            let r = (10. * (ma * mb).sqrt()).cbrt().clamp(20., 40.);
            let p = [x, y, r];
            if x < r
                || y < r
                || x + r > world.battlefield_width
                || y + r > world.battlefield_height
                || overlaps_any(&p, theta)
            {
                continue;
            }
            // Penalize disagreement with either implied mass, including
            // intersections that needed a large clamp to a generator bound.
            let mass = planet_at(p).mass;
            let mut score =
                a.significance.min(b.significance) * (ma.min(mb).min(mass) / ma.max(mb).max(mass));
            if tuning.ray_spawns && spawns.iter().any(|q| distance(&p, q) < r + SPAWN_CLEARANCE) {
                continue;
            }
            if !base.is_empty() {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for (q, u) in spawns.iter().zip(&base) {
                    let value = u + potential(&p, q);
                    lo = lo.min(value);
                    hi = hi.max(value);
                }
                // Partial maps can violate the band even for a correct seed.
                score *= 40. / (hi - lo).max(40.);
            }
            if score > best_score
                && !(tuning.ray_paths
                    && paths
                        .iter()
                        .rev()
                        .any(|shot| shot.survives_inside([x, y, r - 0.001])))
            {
                best = Some(p);
                best_score = score;
            }
        }
    }
    best
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Point;

    #[test]
    fn potential_demotes_a_wide_spread_without_vetoing_a_lone_start() {
        let ray = |shot, position, acceleration, significance| Unexplained {
            shot,
            position,
            acceleration,
            significance,
        };
        let windows = [
            ray(0, [400., 500.], [0.27, 0.], 9.),
            ray(1, [500., 400.], [0., 0.27], 8.),
            ray(2, [1000., 500.], [-0.27, 0.], 7.),
            ray(3, [900., 400.], [0., 0.27], 6.),
        ];
        let spawns = [[540., 500.], [1260., 500.]];
        let mut tuning = SearchTuning::default();
        assert_eq!(
            proposal(&windows, &[], &[], &spawns, &tuning).unwrap()[0],
            500.
        );
        tuning.ray_potential = true;
        assert_eq!(
            proposal(&windows, &[], &[], &spawns, &tuning).unwrap()[0],
            900.
        );
        assert_eq!(
            proposal(&windows[..2], &[], &[], &spawns, &tuning).unwrap()[0],
            500.
        );
    }

    #[test]
    fn intersect_two_different_paths_and_respect_observed_empty_space() {
        // At distance 100, a radius-30 planet pulls with magnitude 0.27.
        let mut windows = [
            Unexplained {
                shot: 0,
                position: [400., 500.],
                acceleration: [0.27, 0.],
                significance: 8.,
            },
            Unexplained {
                shot: 1,
                position: [500., 400.],
                acceleration: [0., 0.27],
                significance: 7.,
            },
        ];
        let tuning = SearchTuning {
            ray_paths: true,
            ray_spawns: true,
            ..Default::default()
        };
        let propose = |w: &[Unexplained], paths: &[Shot], spawns: &[[f32; 2]]| {
            proposal(w, &[], paths, spawns, &tuning)
        };
        let seed = propose(&windows, &[], &[]).unwrap();
        assert_eq!(&seed[..2], &[500., 500.]);
        assert!((seed[2] - 30.).abs() < 1e-8);
        assert!(propose(&windows, &[], &[[520., 500.]]).is_none());
        let shot = |points| {
            Shot::new(
                crate::simulation::ShotObservation {
                    player_id: 1,
                    angle_degrees: 0.,
                    velocity: 10.,
                    points,
                },
                None,
                WorldParameters::default(),
            )
        };
        let points = vec![Point { x: 490., y: 500. }, Point { x: 500., y: 500. }];
        assert!(propose(&windows, &[shot(points.clone())], &[]).is_some());
        let mut longer = points;
        longer.push(Point { x: 510., y: 500. });
        assert!(propose(&windows, &[shot(longer)], &[]).is_none());
        windows[1].shot = 0;
        assert!(propose(&windows, &[], &[]).is_none());
        windows[1].shot = 1;
        windows[1].acceleration = [0., -0.27];
        assert!(propose(&windows, &[], &[]).is_none());
    }
}

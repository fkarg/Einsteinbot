//! Sparse inversion of completed paths. The proposal grid seeds
//! continuous joint fits. No planet positions, counts or deadlines are inputs.
use crate::{
    protocol::Planet,
    simulation::{ShotObservation, WorldParameters},
};
use nalgebra::{DMatrix, DVector, Vector2};
type V = Vector2<f64>;

struct Row {
    nodes: [V; 3],
    acc: V,
    weight: f64,
}

fn rows(shots: &[ShotObservation], cap: usize) -> Vec<Row> {
    // Select windows before computing quadrature, including both endpoints.
    let windows = |shot: &ShotObservation| {
        let points = &shot.points[..shot.points.len().saturating_sub(1)];
        let skip = usize::from(points.len() > 1 && points[0] == points[1]);
        (skip, points.len().saturating_sub(skip + 2))
    };
    let total: usize = shots.iter().map(|shot| windows(shot).1).sum();
    let count = cap.min(total);
    let mut rows = Vec::with_capacity(count);
    let mut offset = 0;
    for shot in shots {
        let (skip, len) = windows(shot);
        while rows.len() < count {
            let index = rows.len() * (total - 1) / (count - 1).max(1);
            if index >= offset + len {
                break;
            }
            let start = skip + index - offset;
            let w = &shot.points[start..start + 3];
            let at = |i: usize| V::new(w[i].x as f64, w[i].y as f64);
            let mid = at(1);
            let acc = (at(0) - mid) + (at(2) - mid);
            let center = mid + acc * 0.2;
            let half = (at(2) - at(0)) * (0.5 * 0.4f64.sqrt());
            rows.push(Row {
                nodes: [mid, center - half, center + half],
                acc,
                weight: 1. / (1. + acc.norm_squared()),
            });
        }
        offset += len;
    }
    rows
}

struct Loss {
    error: DVector<f64>,
    jac: DMatrix<f64>,
    cost: f64,
}

fn loss(rows: &[Row], p: &[Planet]) -> Loss {
    let mut error = DVector::zeros(2 * rows.len());
    let mut jac = DMatrix::zeros(error.len(), 3 * p.len());
    for (i, row) in rows.iter().enumerate() {
        let mut e = row.acc * row.weight;
        for (k, s) in p.iter().enumerate() {
            let mut pull = V::zeros();
            let (mut xx, mut xy, mut yy) = (0., 0., 0.);
            // Quadrature on a parabolic arc approximates the Verlet acceleration integral.
            for (node, w) in row.nodes.iter().zip([0.584, 0.208, 0.208]) {
                let d = V::new(s.x, s.y) - node;
                let inv = 1. / d.norm_squared().max(1e-8);
                let f = s.mass * w * row.weight * inv * inv.sqrt();
                pull += d * f;
                xx += f * (1. - 3. * d.x * d.x * inv);
                xy -= 3. * f * d.x * d.y * inv;
                yy += f * (1. - 3. * d.y * d.y * inv);
            }
            e -= pull;
            for (j, a) in [V::new(xx, xy), V::new(xy, yy), pull * (3. / s.radius)]
                .iter()
                .enumerate()
            {
                jac[(2 * i, 3 * k + j)] = a.x;
                jac[(2 * i + 1, 3 * k + j)] = a.y;
            }
        }
        error[2 * i] = e.x;
        error[2 * i + 1] = e.y;
    }
    Loss {
        cost: error.norm_squared(),
        error,
        jac,
    }
}

fn planet(x: f64, y: f64, radius: f64) -> Planet {
    Planet {
        x,
        y,
        radius,
        mass: radius.powi(3) * 0.1,
    }
}

fn adjust(rows: &[Row], mut p: Vec<Planet>, steps: usize) -> (Vec<Planet>, Loss) {
    let world = WorldParameters::default();
    let mut cur = loss(rows, &p);
    let mut damp = 0.001f64;
    let mut remaining = steps;
    'outer: while remaining > 0 {
        let gram = cur.jac.transpose() * &cur.jac;
        let rhs = cur.jac.tr_mul(&cur.error);
        loop {
            if remaining == 0 {
                break 'outer;
            }
            remaining -= 1;
            let mut h = gram.clone();
            for i in 0..h.nrows() {
                h[(i, i)] += damp * (1e-7 + gram[(i, i)]);
            }
            let Some(chol) = h.cholesky() else {
                break 'outer;
            };
            let delta = chol.solve(&rhs);
            if delta.amax() < 1e-4 {
                break 'outer;
            }
            let q = p
                .iter()
                .zip(delta.as_slice().chunks_exact(3))
                .map(|(s, d)| {
                    let r = (s.radius + d[2]).clamp(20., 40.);
                    planet(
                        (s.x + d[0].clamp(-70., 70.)).clamp(r, world.battlefield_width - r),
                        (s.y + d[1].clamp(-70., 70.)).clamp(r, world.battlefield_height - r),
                        r,
                    )
                })
                .collect::<Vec<_>>();
            let candidate = loss(rows, &q);
            if candidate.cost < cur.cost {
                cur = candidate;
                p = q;
                damp = (damp * 0.3).max(1e-7);
                break;
            }
            damp *= 5.;
        }
    }
    (p, cur)
}

struct Dictionary {
    grid: Vec<V>,
    atoms: DMatrix<f64>,
    power: Vec<f64>,
    indices: Vec<usize>,
}

impl Dictionary {
    fn new(rows: &[Row], limit: usize) -> Self {
        let world = WorldParameters::default();
        let mut grid = vec![];
        let mut x = 25.;
        while x < world.battlefield_width {
            let mut y = 25.;
            while y < world.battlefield_height {
                let pos = V::new(x, y);
                if rows
                    .iter()
                    .all(|r| (pos - r.nodes[0]).norm_squared() > 18. * 18.)
                {
                    grid.push(pos);
                }
                y += 30.;
            }
            x += 30.;
        }
        let n = limit.min(rows.len());
        let indices = (0..n)
            .flat_map(|i| {
                let a = 2 * (i * (rows.len() - 1) / (n - 1).max(1));
                [a, a + 1]
            })
            .collect::<Vec<_>>();
        let mut atoms = DMatrix::zeros(2 * n, grid.len());
        let mut power = Vec::with_capacity(grid.len());
        for (mut col, pos) in atoms.column_iter_mut().zip(&grid) {
            for i in 0..n {
                let r = &rows[indices[2 * i] / 2];
                let d = pos - r.nodes[0];
                let inv = 1. / d.norm_squared();
                let a = d * (r.weight * inv * inv.sqrt());
                col[2 * i] = a.x;
                col[2 * i + 1] = a.y;
            }
            power.push(col.norm_squared());
        }
        Self {
            grid,
            atoms,
            power,
            indices,
        }
    }

    fn rank(&self, cur: &Loss, p: &[Planet], project: bool) -> Vec<(f64, V, f64)> {
        let mut e = cur.error.select_rows(&self.indices);
        let j = cur.jac.select_rows(&self.indices);
        // For H = J'J + D = LL', project the residual once. Each candidate
        // then needs only one triangular solve to remove ||L^-1 J'a||².
        let mut factor = None;
        if project && !p.is_empty() {
            let mut h = j.tr_mul(&j);
            for i in 0..h.nrows() {
                h[(i, i)] += 0.001 * h[(i, i)] + 1e-12;
            }
            if let Some(chol) = h.cholesky() {
                e -= &j * chol.solve(&j.tr_mul(&e));
                factor = Some(chol.unpack());
            }
        }
        let dots = self.atoms.tr_mul(&e);
        let ids: Vec<_> = (0..self.grid.len())
            .filter(|&i| {
                dots[i] > 0.
                    && p.iter()
                        .all(|s| (self.grid[i] - V::new(s.x, s.y)).norm_squared() >= 48. * 48.)
            })
            .collect();
        let mut norms: Vec<_> = ids.iter().map(|&i| self.power[i]).collect();
        if let Some(l) = factor {
            let mut u = j.transpose() * self.atoms.select_columns(&ids);
            l.solve_lower_triangular_mut(&mut u);
            for (v, col) in norms.iter_mut().zip(u.column_iter()) {
                *v -= col.norm_squared();
            }
        }
        ids.into_iter()
            .zip(norms)
            .map(|(i, norm)| {
                let norm = norm.max(1e-16);
                let mass = (dots[i] / norm).clamp(800., 6400.);
                ((2. * dots[i] - norm * mass) * mass, self.grid[i], mass)
            })
            .filter(|x| x.0 >= 0.)
            .collect()
    }
}

fn admissible(rows: &[Row], q: &[Planet]) -> bool {
    q.iter().enumerate().all(|(i, s)| {
        let x = V::new(s.x, s.y);
        q[..i]
            .iter()
            .all(|t| (x - V::new(t.x, t.y)).norm_squared() >= 36. * 36.)
            && rows
                .iter()
                .all(|r| (x - r.nodes[0]).norm_squared() > (s.radius - 5.).powi(2))
    })
}

/// Full reproduces the original discovery pass without final refinement.
#[derive(Clone, Copy)]
pub enum Mode {
    Refined,
    Full,
    Unprojected,
    Reduced,
    ReducedUnprojected,
    SingleStep,
}

pub fn fit(shots: &[ShotObservation], mode: Mode) -> Vec<Planet> {
    let (project, cap, steps) = match mode {
        Mode::Full | Mode::Refined => (true, 300, 24),
        Mode::Unprojected => (false, 300, 24),
        Mode::Reduced => (true, 160, 12),
        Mode::ReducedUnprojected => (false, 160, 12),
        Mode::SingleStep => (true, 300, 1),
    };
    let rows = rows(shots, cap);
    let mut p = Vec::new();
    if rows.is_empty() {
        return p;
    }
    let dict = Dictionary::new(&rows, 160.min(cap));
    let mut cur = loss(&rows, &p);
    'sources: while p.len() < 32 && cur.cost > rows.len() as f64 * 2e-7 {
        let mut ranked = dict.rank(&cur, &p, project);
        for _ in 0..3 {
            let Some(&(_, pos, mass)) = ranked.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
                break 'sources;
            };
            let mut trial = p.clone();
            trial.push(planet(pos.x, pos.y, (10. * mass).cbrt()));
            let (q, next) = adjust(&rows, trial, steps);
            if next.cost < cur.cost * 0.975 && admissible(&rows, &q) {
                p = q;
                cur = next;
                continue 'sources;
            }
            ranked.retain(|(_, x, _)| (x - pos).norm_squared() >= 75. * 75.);
        }
        break;
    }
    if matches!(mode, Mode::Refined) && !p.is_empty() {
        let dense = self::rows(shots, 1200);
        let refined = adjust(&dense, p.clone(), 24).0;
        if admissible(&dense, &refined) {
            return refined;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{map::PlanetMap, protocol::Point, simulation::simulate_shot};

    #[test]
    fn sample_spacing_counts_only_valid_windows_across_shots() {
        let shot = |xs: &[f32]| ShotObservation {
            player_id: 1,
            velocity: 8.,
            angle_degrees: 0.,
            points: xs.iter().map(|&x| Point { x, y: 0. }).collect(),
        };
        let shots = [
            shot(&[]),
            shot(&[1., 1., 2., 3., 4., 5., 6.]),
            shot(&[7., 8.]),
            shot(&[10., 11., 12., 13., 14.]),
        ];
        let centers = |cap| {
            rows(&shots, cap)
                .iter()
                .map(|r| r.nodes[0].x)
                .collect::<Vec<_>>()
        };
        assert_eq!(centers(10), [2., 3., 4., 11., 12.]);
        assert_eq!(centers(4), [2., 3., 4., 12.]);
        assert!(!admissible(&rows(&shots, 4), &[planet(12., 0., 20.)]));
        assert!(!admissible(
            &[],
            &[planet(50., 50., 20.), planet(60., 50., 20.)]
        ));
    }

    #[test]
    fn reconstructs_a_source_from_flight_alone() {
        let truth = PlanetMap {
            planets: vec![Planet {
                x: 500.,
                y: 250.,
                radius: 25.,
                mass: 1562.5,
            }],
        };
        let shots = [150., 350.].map(|y| {
            let mut shot = ShotObservation {
                player_id: 1,
                velocity: 8.,
                angle_degrees: 0.,
                points: vec![Point { x: 250., y }],
            };
            shot.points = simulate_shot(&truth, &shot, WorldParameters::default(), 65)
                .unwrap()
                .points;
            shot
        });
        let p = fit(&shots, Mode::Refined);
        assert_eq!(p.len(), 1);
        assert!((p[0].x - 500.).hypot(p[0].y - 250.) < 1.);
        assert!((p[0].radius - 25.).abs() < 0.1);
    }
}

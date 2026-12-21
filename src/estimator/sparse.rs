//! Sparse inversion of completed paths. A two-stage proposal grid seeds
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

fn valid_window_range(shot: &ShotObservation) -> (usize, usize) {
    let points = &shot.points[..shot.points.len().saturating_sub(1)];
    let skip = usize::from(points.len() > 1 && points[0] == points[1]);
    (skip, points.len().saturating_sub(skip + 2))
}

fn build_row(shot: &ShotObservation, start: usize) -> Row {
    let w = &shot.points[start..start + 3];
    let at = |i: usize| V::new(w[i].x as f64, w[i].y as f64);
    let mid = at(1);
    let acc = (at(0) - mid) + (at(2) - mid);
    let center = mid + acc * 0.2;
    let half = (at(2) - at(0)) * (0.5 * 0.4f64.sqrt());
    Row {
        nodes: [mid, center - half, center + half],
        acc,
        weight: 1. / (1. + acc.norm_squared()),
    }
}

fn rows_uniform(shots: &[ShotObservation], cap: usize) -> Vec<Row> {
    // Select windows before computing quadrature, including both endpoints.
    let total: usize = shots.iter().map(|shot| valid_window_range(shot).1).sum();
    let count = cap.min(total);
    let mut rows = Vec::with_capacity(count);
    let mut offset = 0;
    for shot in shots {
        let (skip, len) = valid_window_range(shot);
        while rows.len() < count {
            let index = rows.len() * (total - 1) / (count - 1).max(1);
            if index >= offset + len {
                break;
            }
            rows.push(build_row(shot, skip + index - offset));
        }
        offset += len;
    }
    rows
}

/// Spatially stratified discovery rows: reserves up to half of `cap` for the strongest bend
/// per 36-unit spatial cell so high-curvature near-planet passages survive dense-round striding,
/// and fills the remainder uniformly across all remaining windows.
fn rows_stratified(shots: &[ShotObservation], cap: usize) -> Vec<Row> {
    let total: usize = shots.iter().map(|shot| valid_window_range(shot).1).sum();
    if total == 0 {
        return Vec::new();
    }
    if total <= cap {
        return rows_uniform(shots, cap);
    }

    const CELL: f64 = 36.0;
    let world = WorldParameters::default();
    let nx = ((world.battlefield_width / CELL).ceil() as usize).max(1);
    let ny = ((world.battlefield_height / CELL).ceil() as usize).max(1);
    let mut grid = vec![(0.0_f64, u32::MAX); nx * ny];
    let mut win_refs: Vec<(u32, u32)> = Vec::with_capacity(total);
    let mut global_idx = 0usize;
    for (si, shot) in shots.iter().enumerate() {
        let (skip, len) = valid_window_range(shot);
        for local in 0..len {
            let start = skip + local;
            let w = &shot.points[start..start + 3];
            let mx = f64::from(w[1].x);
            let my = f64::from(w[1].y);
            let ax = (f64::from(w[0].x) - mx) + (f64::from(w[2].x) - mx);
            let ay = (f64::from(w[0].y) - my) + (f64::from(w[2].y) - my);
            let bend = ax * ax + ay * ay;
            if bend > 1e-12 && mx >= 0.0 && my >= 0.0 {
                let cx = ((mx / CELL) as usize).min(nx - 1);
                let cy = ((my / CELL) as usize).min(ny - 1);
                let slot = &mut grid[cx * ny + cy];
                if slot.1 == u32::MAX || bend > slot.0 {
                    *slot = (bend, global_idx as u32);
                }
            }
            win_refs.push((si as u32, start as u32));
            global_idx += 1;
        }
    }

    let mut cell_winners: Vec<(f64, usize)> = grid
        .into_iter()
        .filter(|&(_, idx)| idx != u32::MAX)
        .map(|(bend, idx)| (bend, idx as usize))
        .collect();
    let strat_budget = cap / 2;
    if cell_winners.len() > strat_budget {
        cell_winners.select_nth_unstable_by(strat_budget, |a, b| b.0.total_cmp(&a.0));
        cell_winners.truncate(strat_budget);
    }

    let mut chosen = vec![false; total];
    let mut chosen_count = 0usize;
    for &(_, idx) in &cell_winners {
        if !chosen[idx] {
            chosen[idx] = true;
            chosen_count += 1;
        }
    }

    let rem_budget = cap.saturating_sub(chosen_count);
    let rem_total = total - chosen_count;
    if rem_budget > 0 && rem_total > 0 {
        let mut unchosen_pos = 0usize;
        let mut picked = 0usize;
        let mut next_target = 0usize;
        for flag in &mut chosen {
            if *flag {
                continue;
            }
            if unchosen_pos == next_target {
                *flag = true;
                picked += 1;
                if picked == rem_budget {
                    break;
                }
                next_target = picked * (rem_total - 1) / (rem_budget - 1).max(1);
            }
            unchosen_pos += 1;
        }
    }

    let mut out = Vec::with_capacity(cap);
    for (idx, &flag) in chosen.iter().enumerate() {
        if flag {
            let (si, start) = win_refs[idx];
            out.push(build_row(&shots[si as usize], start as usize));
        }
    }
    out
}

fn planet(x: f64, y: f64, radius: f64) -> Planet {
    Planet {
        x,
        y,
        radius,
        mass: radius.powi(3) * 0.1,
    }
}

struct ShotTicks {
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    points: Vec<V>,
}

fn build_clearance(shots: &[ShotObservation]) -> Vec<ShotTicks> {
    let mut out = Vec::with_capacity(shots.len());
    for shot in shots {
        let pts = &shot.points[..shot.points.len().saturating_sub(1)];
        let skip = usize::from(pts.len() > 1 && pts[0] == pts[1]);
        let slice = &pts[skip..];
        if slice.is_empty() {
            continue;
        }
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut points = Vec::with_capacity(slice.len());
        for pt in slice {
            let x = f64::from(pt.x);
            let y = f64::from(pt.y);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            points.push(V::new(x, y));
        }
        out.push(ShotTicks {
            min_x,
            max_x,
            min_y,
            max_y,
            points,
        });
    }
    out
}

fn planet_clears_ticks(clearance: &[ShotTicks], s: &Planet, margin: f64) -> bool {
    let r_eff = (s.radius - margin).max(0.0);
    let r2 = r_eff * r_eff;
    for shot in clearance {
        if s.x + r_eff < shot.min_x
            || s.x - r_eff > shot.max_x
            || s.y + r_eff < shot.min_y
            || s.y - r_eff > shot.max_y
        {
            continue;
        }
        for &pt in &shot.points {
            let dx = s.x - pt.x;
            let dy = s.y - pt.y;
            if dx * dx + dy * dy <= r2 {
                return false;
            }
        }
    }
    true
}

fn no_overlap_exact(q: &[Planet]) -> bool {
    q.iter().enumerate().all(|(i, s)| {
        q[..i].iter().all(|t| {
            let dx = s.x - t.x;
            let dy = s.y - t.y;
            let min_d = s.radius + t.radius - 5.0;
            dx * dx + dy * dy > min_d * min_d
        })
    })
}

fn admissible_discovery(rows: &[Row], q: &[Planet]) -> bool {
    no_overlap_exact(q)
        && q.iter().all(|s| {
            let x = V::new(s.x, s.y);
            rows.iter()
                .all(|r| (x - r.nodes[0]).norm_squared() > (s.radius - 5.).powi(2))
        })
}

#[cfg(test)]
fn admissible_full(clearance: &[ShotTicks], q: &[Planet], margin: f64) -> bool {
    no_overlap_exact(q) && q.iter().all(|s| planet_clears_ticks(clearance, s, margin))
}

struct RowsSoA {
    len: usize,
    nx: [Vec<f64>; 3],
    ny: [Vec<f64>; 3],
    nw: [Vec<f64>; 3],
    acc_wx: Vec<f64>,
    acc_wy: Vec<f64>,
}

impl RowsSoA {
    fn from_rows(rows: &[Row]) -> Self {
        let len = rows.len();
        let mut nx = [
            Vec::with_capacity(len),
            Vec::with_capacity(len),
            Vec::with_capacity(len),
        ];
        let mut ny = [
            Vec::with_capacity(len),
            Vec::with_capacity(len),
            Vec::with_capacity(len),
        ];
        let mut nw = [
            Vec::with_capacity(len),
            Vec::with_capacity(len),
            Vec::with_capacity(len),
        ];
        let mut acc_wx = Vec::with_capacity(len);
        let mut acc_wy = Vec::with_capacity(len);
        let weights = [0.584, 0.208, 0.208];
        for row in rows {
            for j in 0..3 {
                nx[j].push(row.nodes[j].x);
                ny[j].push(row.nodes[j].y);
                nw[j].push(weights[j] * row.weight);
            }
            acc_wx.push(row.acc.x * row.weight);
            acc_wy.push(row.acc.y * row.weight);
        }
        Self {
            len,
            nx,
            ny,
            nw,
            acc_wx,
            acc_wy,
        }
    }
}

fn eval_error_soa(rows: &RowsSoA, p: &[Planet], error: &mut [f64]) -> f64 {
    let n = rows.len;
    for i in 0..n {
        error[2 * i] = rows.acc_wx[i];
        error[2 * i + 1] = rows.acc_wy[i];
    }
    let (nx0, ny0, nw0) = (&rows.nx[0], &rows.ny[0], &rows.nw[0]);
    let (nx1, ny1, nw1) = (&rows.nx[1], &rows.ny[1], &rows.nw[1]);
    let (nx2, ny2, nw2) = (&rows.nx[2], &rows.ny[2], &rows.nw[2]);
    for s in p {
        let sx = s.x;
        let sy = s.y;
        let smass = s.mass;
        for i in 0..n {
            let dx0 = sx - nx0[i];
            let dy0 = sy - ny0[i];
            let inv0 = 1.0 / (dx0 * dx0 + dy0 * dy0).max(1e-8);
            let f0 = smass * nw0[i] * inv0 * inv0.sqrt();

            let dx1 = sx - nx1[i];
            let dy1 = sy - ny1[i];
            let inv1 = 1.0 / (dx1 * dx1 + dy1 * dy1).max(1e-8);
            let f1 = smass * nw1[i] * inv1 * inv1.sqrt();

            let dx2 = sx - nx2[i];
            let dy2 = sy - ny2[i];
            let inv2 = 1.0 / (dx2 * dx2 + dy2 * dy2).max(1e-8);
            let f2 = smass * nw2[i] * inv2 * inv2.sqrt();

            error[2 * i] -= dx0 * f0 + dx1 * f1 + dx2 * f2;
            error[2 * i + 1] -= dy0 * f0 + dy1 * f1 + dy2 * f2;
        }
    }
    let mut cost = 0.0;
    for &v in error.iter() {
        cost += v * v;
    }
    cost
}

fn eval_jac_soa(rows: &RowsSoA, p: &[Planet], jac: &mut DMatrix<f64>) {
    let n = rows.len;
    let m = 2 * n;
    let data = jac.as_mut_slice();
    let (nx0, ny0, nw0) = (&rows.nx[0], &rows.ny[0], &rows.nw[0]);
    let (nx1, ny1, nw1) = (&rows.nx[1], &rows.ny[1], &rows.nw[1]);
    let (nx2, ny2, nw2) = (&rows.nx[2], &rows.ny[2], &rows.nw[2]);
    for (k, s) in p.iter().enumerate() {
        let (c0, rest) = data[3 * k * m..(3 * k + 3) * m].split_at_mut(m);
        let (c1, c2) = rest.split_at_mut(m);
        let sx = s.x;
        let sy = s.y;
        let smass = s.mass;
        let inv_r3 = 3.0 / s.radius;
        for i in 0..n {
            let dx0 = sx - nx0[i];
            let dy0 = sy - ny0[i];
            let inv0 = 1.0 / (dx0 * dx0 + dy0 * dy0).max(1e-8);
            let f0 = smass * nw0[i] * inv0 * inv0.sqrt();
            let px0 = dx0 * f0;
            let py0 = dy0 * f0;
            let xx0 = f0 * (1.0 - 3.0 * dx0 * dx0 * inv0);
            let xy0 = -3.0 * f0 * dx0 * dy0 * inv0;
            let yy0 = f0 * (1.0 - 3.0 * dy0 * dy0 * inv0);

            let dx1 = sx - nx1[i];
            let dy1 = sy - ny1[i];
            let inv1 = 1.0 / (dx1 * dx1 + dy1 * dy1).max(1e-8);
            let f1 = smass * nw1[i] * inv1 * inv1.sqrt();
            let px1 = dx1 * f1;
            let py1 = dy1 * f1;
            let xx1 = f1 * (1.0 - 3.0 * dx1 * dx1 * inv1);
            let xy1 = -3.0 * f1 * dx1 * dy1 * inv1;
            let yy1 = f1 * (1.0 - 3.0 * dy1 * dy1 * inv1);

            let dx2 = sx - nx2[i];
            let dy2 = sy - ny2[i];
            let inv2 = 1.0 / (dx2 * dx2 + dy2 * dy2).max(1e-8);
            let f2 = smass * nw2[i] * inv2 * inv2.sqrt();
            let px2 = dx2 * f2;
            let py2 = dy2 * f2;
            let xx2 = f2 * (1.0 - 3.0 * dx2 * dx2 * inv2);
            let xy2 = -3.0 * f2 * dx2 * dy2 * inv2;
            let yy2 = f2 * (1.0 - 3.0 * dy2 * dy2 * inv2);

            let r0 = 2 * i;
            let r1 = r0 + 1;
            let xy = xy0 + xy1 + xy2;
            c0[r0] = xx0 + xx1 + xx2;
            c0[r1] = xy;
            c1[r0] = xy;
            c1[r1] = yy0 + yy1 + yy2;
            c2[r0] = (px0 + px1 + px2) * inv_r3;
            c2[r1] = (py0 + py1 + py2) * inv_r3;
        }
    }
}

fn eval_jac_subset(rows: &[Row], row_ids: &[usize], p: &[Planet]) -> DMatrix<f64> {
    let m = 2 * row_ids.len();
    let mut jac = DMatrix::zeros(m, 3 * p.len());
    let data = jac.as_mut_slice();
    for (k, s) in p.iter().enumerate() {
        let (c0, rest) = data[3 * k * m..(3 * k + 3) * m].split_at_mut(m);
        let (c1, c2) = rest.split_at_mut(m);
        let sx = s.x;
        let sy = s.y;
        let smass = s.mass;
        let inv_r3 = 3.0 / s.radius;
        for (i, &ri) in row_ids.iter().enumerate() {
            let row = &rows[ri];
            let mut pull_x = 0.0;
            let mut pull_y = 0.0;
            let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
            for (node, w) in row.nodes.iter().zip([0.584, 0.208, 0.208]) {
                let dx = sx - node.x;
                let dy = sy - node.y;
                let inv = 1.0 / (dx * dx + dy * dy).max(1e-8);
                let f = smass * w * row.weight * inv * inv.sqrt();
                pull_x += dx * f;
                pull_y += dy * f;
                xx += f * (1.0 - 3.0 * dx * dx * inv);
                xy -= 3.0 * f * dx * dy * inv;
                yy += f * (1.0 - 3.0 * dy * dy * inv);
            }
            let r0 = 2 * i;
            let r1 = r0 + 1;
            c0[r0] = xx;
            c0[r1] = xy;
            c1[r0] = xy;
            c1[r1] = yy;
            c2[r0] = pull_x * inv_r3;
            c2[r1] = pull_y * inv_r3;
        }
    }
    jac
}

fn adjust_soa(soa: &RowsSoA, mut p: Vec<Planet>, steps: usize) -> (Vec<Planet>, DVector<f64>, f64) {
    let world = WorldParameters::default();
    let m = 2 * soa.len;
    let mut cur_error = DVector::zeros(m);
    let mut cur_cost = eval_error_soa(soa, &p, cur_error.as_mut_slice());
    if p.is_empty() || steps == 0 {
        return (p, cur_error, cur_cost);
    }
    let dim = 3 * p.len();
    let mut cand_error = DVector::zeros(m);
    let mut jac = DMatrix::zeros(m, dim);
    let mut jac_t = DMatrix::zeros(dim, m);
    let mut gram = DMatrix::zeros(dim, dim);
    let mut rhs = DVector::zeros(dim);
    let mut damp = 0.001_f64;
    let mut remaining = steps;
    'outer: while remaining > 0 {
        eval_jac_soa(soa, &p, &mut jac);
        jac.transpose_to(&mut jac_t);
        gram.gemm(1.0, &jac_t, &jac, 0.0);
        rhs.gemv(1.0, &jac_t, &cur_error, 0.0);
        loop {
            if remaining == 0 {
                break 'outer;
            }
            remaining -= 1;
            let mut h = gram.clone();
            for i in 0..dim {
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
            let cand_cost = eval_error_soa(soa, &q, cand_error.as_mut_slice());
            if cand_cost < cur_cost {
                std::mem::swap(&mut cur_error, &mut cand_error);
                cur_cost = cand_cost;
                p = q;
                damp = (damp * 0.3).max(1e-7);
                break;
            }
            damp *= 5.;
        }
    }
    (p, cur_error, cur_cost)
}

#[inline]
fn dot_slice(a: &[f64], b: &[f64]) -> f64 {
    let mut s = 0.0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        s += x * y;
    }
    s
}

const CELL_INVALID: u32 = u32::MAX;
const CELL_UNCOMPUTED: u32 = u32::MAX - 1;

struct Dictionary {
    nx: usize,
    ny: usize,
    row_ids: Vec<usize>,
    dim: usize,
    coarse_atoms: DMatrix<f64>,
    coarse_power: Vec<f64>,
    coarse_pos: Vec<V>,
    coarse_coords: Vec<(usize, usize)>,
    cell_state: Vec<u32>,
    fine_atoms: Vec<f64>,
    fine_power: Vec<f64>,
    fine_pos: Vec<V>,
    sub_nodes: Vec<(V, f64)>,
}

impl Dictionary {
    fn compute_atom(sub_nodes: &[(V, f64)], pos: V, out: &mut [f64]) -> f64 {
        let mut pwr = 0.0;
        for (i, &(node, weight)) in sub_nodes.iter().enumerate() {
            let dx = pos.x - node.x;
            let dy = pos.y - node.y;
            let inv = 1.0 / (dx * dx + dy * dy);
            let scale = weight * inv * inv.sqrt();
            let ax = dx * scale;
            let ay = dy * scale;
            out[2 * i] = ax;
            out[2 * i + 1] = ay;
            pwr += ax * ax + ay * ay;
        }
        pwr
    }

    fn new(rows: &[Row], limit: usize) -> Self {
        let world = WorldParameters::default();
        let n = limit.min(rows.len());
        let row_ids: Vec<usize> = (0..n)
            .map(|i| i * (rows.len() - 1) / (n - 1).max(1))
            .collect();
        let dim = 2 * n;
        let sub_nodes: Vec<(V, f64)> = row_ids
            .iter()
            .map(|&ri| (rows[ri].nodes[0], rows[ri].weight))
            .collect();

        let mut xs = Vec::new();
        let mut x = 25.0;
        while x < world.battlefield_width {
            xs.push(x);
            x += 30.0;
        }
        let mut ys = Vec::new();
        let mut y = 25.0;
        while y < world.battlefield_height {
            ys.push(y);
            y += 30.0;
        }
        let nx = xs.len();
        let ny = ys.len();
        let mut cell_state = vec![CELL_INVALID; nx * ny];
        for (ix, &gx) in xs.iter().enumerate() {
            for (iy, &gy) in ys.iter().enumerate() {
                let pos = V::new(gx, gy);
                if rows
                    .iter()
                    .all(|r| (pos - r.nodes[0]).norm_squared() > 18. * 18.)
                {
                    cell_state[ix * ny + iy] = CELL_UNCOMPUTED;
                }
            }
        }

        // Stage 1 coarse representatives (1 per 2x2 block of 30-unit cells = 60-unit spacing).
        let mut coarse_coords = Vec::new();
        let mut coarse_pos = Vec::new();
        for bx in (0..nx).step_by(2) {
            for by in (0..ny).step_by(2) {
                for (ix, iy) in [(bx, by), (bx + 1, by), (bx, by + 1), (bx + 1, by + 1)] {
                    if ix < nx && iy < ny && cell_state[ix * ny + iy] == CELL_UNCOMPUTED {
                        coarse_coords.push((ix, iy));
                        coarse_pos.push(V::new(xs[ix], ys[iy]));
                        break;
                    }
                }
            }
        }

        let n_coarse = coarse_pos.len();
        let mut coarse_atoms = DMatrix::zeros(dim, n_coarse);
        let mut coarse_power = Vec::with_capacity(n_coarse);
        let data = coarse_atoms.as_mut_slice();
        for (ci, &pos) in coarse_pos.iter().enumerate() {
            let pwr = Self::compute_atom(&sub_nodes, pos, &mut data[ci * dim..(ci + 1) * dim]);
            coarse_power.push(pwr);
        }

        Self {
            nx,
            ny,
            row_ids,
            dim,
            coarse_atoms,
            coarse_power,
            coarse_pos,
            coarse_coords,
            cell_state,
            fine_atoms: Vec::new(),
            fine_power: Vec::new(),
            fine_pos: Vec::new(),
            sub_nodes,
        }
    }

    fn ensure_fine(&mut self, ix: usize, iy: usize) -> usize {
        let slot = ix * self.ny + iy;
        let existing = self.cell_state[slot];
        if existing < CELL_UNCOMPUTED {
            return existing as usize;
        }
        let idx = self.fine_pos.len();
        let pos = V::new(25.0 + 30.0 * ix as f64, 25.0 + 30.0 * iy as f64);
        let start = self.fine_atoms.len();
        self.fine_atoms.resize(start + self.dim, 0.0);
        let pwr = Self::compute_atom(
            &self.sub_nodes,
            pos,
            &mut self.fine_atoms[start..start + self.dim],
        );
        self.fine_power.push(pwr);
        self.fine_pos.push(pos);
        self.cell_state[slot] = idx as u32;
        idx
    }

    fn rank(
        &mut self,
        rows: &[Row],
        cur_error: &DVector<f64>,
        p: &[Planet],
        project: bool,
    ) -> Vec<(f64, V, f64)> {
        let mut e = DVector::zeros(self.dim);
        for (i, &ri) in self.row_ids.iter().enumerate() {
            e[2 * i] = cur_error[2 * ri];
            e[2 * i + 1] = cur_error[2 * ri + 1];
        }
        // For H = J'J + D = LL', pre-solve Q' = L^-1 J' once so each candidate batch needs only
        // one DGEMM Q' A_sel to remove ||L^-1 J'a||^2.
        let mut qt: Option<DMatrix<f64>> = None;
        if project && !p.is_empty() {
            let j = eval_jac_subset(rows, &self.row_ids, p);
            let mut j_t = j.transpose();
            let mut h = &j_t * &j;
            for i in 0..h.nrows() {
                h[(i, i)] += 0.001 * h[(i, i)] + 1e-12;
            }
            if let Some(chol) = h.cholesky() {
                let l = chol.unpack();
                l.solve_lower_triangular_mut(&mut j_t);
                let qte = &j_t * &e;
                e -= j_t.tr_mul(&qte);
                qt = Some(j_t);
            }
        }
        let e_slice = e.as_slice();
        let coarse_data = self.coarse_atoms.as_slice();
        let n_coarse = self.coarse_pos.len();

        let mut surv: Vec<(usize, f64)> = Vec::with_capacity(n_coarse / 2);
        for ci in 0..n_coarse {
            let pos = self.coarse_pos[ci];
            if !p.iter().all(|s| {
                let dx = pos.x - s.x;
                let dy = pos.y - s.y;
                dx * dx + dy * dy >= 35.0 * 35.0
            }) {
                continue;
            }
            let a = &coarse_data[ci * self.dim..(ci + 1) * self.dim];
            let dot = dot_slice(a, e_slice);
            if dot > 0.0 {
                surv.push((ci, dot));
            }
        }
        if surv.is_empty() {
            return Vec::new();
        }

        let u_coarse = qt.as_ref().map(|qtm| {
            let mut sel = DMatrix::zeros(self.dim, surv.len());
            let dst = sel.as_mut_slice();
            for (k, &(ci, _)) in surv.iter().enumerate() {
                dst[k * self.dim..(k + 1) * self.dim]
                    .copy_from_slice(&coarse_data[ci * self.dim..(ci + 1) * self.dim]);
            }
            qtm * &sel
        });

        let mut coarse_scores: Vec<(f64, usize, usize, V)> = Vec::with_capacity(surv.len());
        for (k, &(ci, dot)) in surv.iter().enumerate() {
            let mut norm = self.coarse_power[ci];
            if let Some(ref u) = u_coarse {
                norm -= u.column(k).norm_squared();
            }
            let norm = norm.max(1e-16);
            let mass = (dot / norm).clamp(800.0, 6400.0);
            let score = (2.0 * dot - norm * mass) * mass;
            if score >= 0.0 {
                let (ix, iy) = self.coarse_coords[ci];
                coarse_scores.push((score, ix, iy, self.coarse_pos[ci]));
            }
        }
        if coarse_scores.is_empty() {
            return Vec::new();
        }

        // Stage 2: expand top 16 non-maximum-suppressed coarse peaks to their 3x3 fine 30-unit
        // neighborhoods and score them with exact Schur projection.
        coarse_scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut peaks: Vec<(usize, usize, V)> = Vec::with_capacity(16);
        for &(_, ix, iy, pos) in &coarse_scores {
            if peaks
                .iter()
                .all(|&(_, _, ppos)| (pos - ppos).norm_squared() >= 60.0 * 60.0)
            {
                peaks.push((ix, iy, pos));
                if peaks.len() >= 16 {
                    break;
                }
            }
        }

        let mut seen = Vec::with_capacity(peaks.len() * 9);
        let mut cand_indices: Vec<(usize, f64)> = Vec::with_capacity(peaks.len() * 9);
        for &(px, py, _) in &peaks {
            let x0 = px.saturating_sub(1);
            let x1 = (px + 1).min(self.nx - 1);
            let y0 = py.saturating_sub(1);
            let y1 = (py + 1).min(self.ny - 1);
            for ix in x0..=x1 {
                for iy in y0..=y1 {
                    let slot = ix * self.ny + iy;
                    if self.cell_state[slot] == CELL_INVALID || seen.contains(&slot) {
                        continue;
                    }
                    seen.push(slot);
                    let pos = V::new(25.0 + 30.0 * ix as f64, 25.0 + 30.0 * iy as f64);
                    if !p.iter().all(|s| {
                        let dx = pos.x - s.x;
                        let dy = pos.y - s.y;
                        dx * dx + dy * dy >= 35.0 * 35.0
                    }) {
                        continue;
                    }
                    let fidx = self.ensure_fine(ix, iy);
                    let a = &self.fine_atoms[fidx * self.dim..(fidx + 1) * self.dim];
                    let dot = dot_slice(a, e_slice);
                    if dot > 0.0 {
                        cand_indices.push((fidx, dot));
                    }
                }
            }
        }
        if cand_indices.is_empty() {
            return Vec::new();
        }

        let u_fine = qt.as_ref().map(|qtm| {
            let mut fine_mat = DMatrix::zeros(self.dim, cand_indices.len());
            let dst = fine_mat.as_mut_slice();
            for (k, &(fidx, _)) in cand_indices.iter().enumerate() {
                dst[k * self.dim..(k + 1) * self.dim]
                    .copy_from_slice(&self.fine_atoms[fidx * self.dim..(fidx + 1) * self.dim]);
            }
            qtm * &fine_mat
        });

        let mut out = Vec::with_capacity(cand_indices.len());
        for (k, &(fidx, dot)) in cand_indices.iter().enumerate() {
            let mut norm = self.fine_power[fidx];
            if let Some(ref u) = u_fine {
                norm -= u.column(k).norm_squared();
            }
            let norm = norm.max(1e-16);
            let mass = (dot / norm).clamp(800.0, 6400.0);
            let score = (2.0 * dot - norm * mass) * mass;
            if score >= 0.0 {
                out.push((score, self.fine_pos[fidx], mass));
            }
        }
        out
    }
}

fn eval_cost_without_planet(soa: &RowsSoA, cur_error: &[f64], s: &Planet) -> f64 {
    let sx = s.x;
    let sy = s.y;
    let smass = s.mass;
    let (nx0, ny0, nw0) = (&soa.nx[0], &soa.ny[0], &soa.nw[0]);
    let (nx1, ny1, nw1) = (&soa.nx[1], &soa.ny[1], &soa.nw[1]);
    let (nx2, ny2, nw2) = (&soa.nx[2], &soa.ny[2], &soa.nw[2]);
    let mut cost = 0.0;
    for i in 0..soa.len {
        let dx0 = sx - nx0[i];
        let dy0 = sy - ny0[i];
        let inv0 = 1.0 / (dx0 * dx0 + dy0 * dy0).max(1e-8);
        let f0 = smass * nw0[i] * inv0 * inv0.sqrt();

        let dx1 = sx - nx1[i];
        let dy1 = sy - ny1[i];
        let inv1 = 1.0 / (dx1 * dx1 + dy1 * dy1).max(1e-8);
        let f1 = smass * nw1[i] * inv1 * inv1.sqrt();

        let dx2 = sx - nx2[i];
        let dy2 = sy - ny2[i];
        let inv2 = 1.0 / (dx2 * dx2 + dy2 * dy2).max(1e-8);
        let f2 = smass * nw2[i] * inv2 * inv2.sqrt();

        let ex = cur_error[2 * i] + dx0 * f0 + dx1 * f1 + dx2 * f2;
        let ey = cur_error[2 * i + 1] + dy0 * f0 + dy1 * f1 + dy2 * f2;
        cost += ex * ex + ey * ey;
    }
    cost
}

fn resolve_overlaps(
    soa: &RowsSoA,
    mut p: Vec<Planet>,
    mut cur_error: DVector<f64>,
    steps: usize,
) -> (Vec<Planet>, DVector<f64>, f64) {
    let mut cur_cost = cur_error.norm_squared();
    loop {
        let mut bad_pair = None;
        'find: for i in 0..p.len() {
            for j in 0..i {
                let dx = p[i].x - p[j].x;
                let dy = p[i].y - p[j].y;
                let min_d = p[i].radius + p[j].radius - 5.0;
                if dx * dx + dy * dy <= min_d * min_d {
                    bad_pair = Some((i, j));
                    break 'find;
                }
            }
        }
        let Some((i, j)) = bad_pair else {
            break;
        };
        let ci = eval_cost_without_planet(soa, cur_error.as_slice(), &p[i]);
        let cj = eval_cost_without_planet(soa, cur_error.as_slice(), &p[j]);
        p.remove(if ci <= cj { i } else { j });
        if p.is_empty() {
            cur_cost = eval_error_soa(soa, &p, cur_error.as_mut_slice());
            break;
        }
        let (q, next_err, next_cost) = adjust_soa(soa, p, steps);
        p = q;
        cur_error = next_err;
        cur_cost = next_cost;
    }
    (p, cur_error, cur_cost)
}

/// Drop only planets deeply contradicted by surviving observed ticks (`margin = 10.0`),
/// avoiding deleting slightly displaced real planets near grazing shots or quiet remote planets.
fn prune_contradicted(
    soa: &RowsSoA,
    clearance: &[ShotTicks],
    mut p: Vec<Planet>,
    mut cur_error: DVector<f64>,
    steps: usize,
) -> Vec<Planet> {
    loop {
        let bad: Vec<usize> = p
            .iter()
            .enumerate()
            .filter(|(_, s)| !planet_clears_ticks(clearance, s, 10.0))
            .map(|(i, _)| i)
            .collect();
        if bad.is_empty() {
            break;
        }
        let idx = bad
            .into_iter()
            .min_by(|&a, &b| {
                let ca = eval_cost_without_planet(soa, cur_error.as_slice(), &p[a]);
                let cb = eval_cost_without_planet(soa, cur_error.as_slice(), &p[b]);
                ca.total_cmp(&cb)
            })
            .unwrap();
        p.remove(idx);
        if p.is_empty() {
            return p;
        }
        let (q, next_err, _) = adjust_soa(soa, p.clone(), steps);
        if no_overlap_exact(&q) {
            p = q;
            cur_error = next_err;
        } else {
            let _ = eval_error_soa(soa, &p, cur_error.as_mut_slice());
        }
    }
    p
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

fn discover_from(
    rows: &[Row],
    soa: &RowsSoA,
    dict: &mut Dictionary,
    mut p: Vec<Planet>,
    project: bool,
    steps: usize,
) -> (Vec<Planet>, DVector<f64>, f64) {
    let mut cur_error = DVector::zeros(2 * rows.len());
    let mut cur_cost = eval_error_soa(soa, &p, cur_error.as_mut_slice());
    'sources: while p.len() < 32 && cur_cost > rows.len() as f64 * 2e-7 {
        let mut ranked = dict.rank(rows, &cur_error, &p, project);
        for _ in 0..3 {
            let Some(&(_, pos, mass)) = ranked.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
                break 'sources;
            };
            let mut trial = p.clone();
            trial.push(planet(pos.x, pos.y, (10. * mass).cbrt()));
            let (q, next_err, next_cost) = adjust_soa(soa, trial, steps);
            if next_cost < cur_cost * 0.975 && admissible_discovery(rows, &q) {
                p = q;
                cur_error = next_err;
                cur_cost = next_cost;
                continue 'sources;
            }
            ranked.retain(|(_, x, _)| (x - pos).norm_squared() >= 75. * 75.);
        }
        break;
    }
    (p, cur_error, cur_cost)
}

fn finalize_candidate(
    dense: &[Row],
    dense_soa: &RowsSoA,
    clearance: &[ShotTicks],
    p: Vec<Planet>,
    ref_steps: usize,
) -> Option<(Vec<Planet>, f64)> {
    if p.is_empty() {
        return None;
    }
    let (refined, ref_err, _) = adjust_soa(dense_soa, p, ref_steps);
    let (refined, ref_err, _) = if no_overlap_exact(&refined) {
        (refined, ref_err, 0.0)
    } else {
        resolve_overlaps(dense_soa, refined, ref_err, 16)
    };
    if refined.is_empty() || !admissible_discovery(dense, &refined) {
        return None;
    }
    let pruned = prune_contradicted(dense_soa, clearance, refined, ref_err, 16);
    if pruned.is_empty() {
        return None;
    }
    let mut buf = vec![0.0; 2 * dense_soa.len];
    let cost = eval_error_soa(dense_soa, &pruned, &mut buf);
    Some((pruned, cost))
}

pub fn fit(shots: &[ShotObservation], mode: Mode) -> Vec<Planet> {
    fit_with_prev(shots, &[], mode)
}

/// Fit fresh from `shots`, optionally reusing `prev` from an earlier checkpoint.
/// When `prev` already explains the dense rows down to the noise floor, returns the
/// polished map immediately; otherwise runs fresh discovery and also tries continuing
/// from `prev` if `prev` outperforms a stalled fresh fit.
pub fn fit_with_prev(shots: &[ShotObservation], prev: &[Planet], mode: Mode) -> Vec<Planet> {
    let (project, cap, steps) = match mode {
        Mode::Full | Mode::Refined => (true, 300, 24),
        Mode::Unprojected => (false, 300, 24),
        Mode::Reduced => (true, 160, 12),
        Mode::ReducedUnprojected => (false, 160, 12),
        Mode::SingleStep => (true, 300, 1),
    };
    let rows = if shots.len() <= 64 {
        rows_stratified(shots, cap)
    } else {
        rows_uniform(shots, cap)
    };
    if rows.is_empty() {
        return Vec::new();
    }
    let clearance = build_clearance(shots);
    let soa = RowsSoA::from_rows(&rows);
    let dense_opt = matches!(mode, Mode::Refined).then(|| {
        let dense = rows_uniform(shots, 1200);
        let dense_soa = RowsSoA::from_rows(&dense);
        (dense, dense_soa)
    });
    let (eval_rows, eval_soa) = match &dense_opt {
        Some((d, ds)) => (d.as_slice(), ds),
        None => (rows.as_slice(), &soa),
    };

    // Fast path: polish `prev` first. If it already hits the noise floor on all evaluation rows,
    // no fresh discovery pass is needed.
    let warm = if !prev.is_empty() {
        finalize_candidate(eval_rows, eval_soa, &clearance, prev.to_vec(), 16)
    } else {
        None
    };
    let floor = eval_soa.len as f64 * 2e-7;
    let exact_floor = eval_soa.len as f64 * 2e-8;
    if let Some((ref warm_p, warm_cost)) = warm
        && warm_cost <= exact_floor
    {
        return warm_p.clone();
    }

    let mut dict = Dictionary::new(&rows, 160.min(cap));
    let (p, cur_error, _) = discover_from(&rows, &soa, &mut dict, Vec::new(), project, steps);

    let fresh = if let Some((dense, dense_soa)) = &dense_opt {
        finalize_candidate(dense, dense_soa, &clearance, p.clone(), 24).or_else(|| {
            if p.is_empty() {
                None
            } else {
                let fp = prune_contradicted(&soa, &clearance, p, cur_error, steps);
                if fp.is_empty() {
                    None
                } else {
                    let mut buf = vec![0.0; 2 * eval_soa.len];
                    let cost = eval_error_soa(eval_soa, &fp, &mut buf);
                    Some((fp, cost))
                }
            }
        })
    } else if p.is_empty() {
        None
    } else {
        let fp = prune_contradicted(&soa, &clearance, p, cur_error, steps);
        if fp.is_empty() {
            None
        } else {
            let mut buf = vec![0.0; 2 * eval_soa.len];
            let cost = eval_error_soa(eval_soa, &fp, &mut buf);
            Some((fp, cost))
        }
    };

    match (fresh, warm) {
        (Some((fp, fc)), Some((wp, wc))) => {
            if wc < fc * 0.95 {
                // Fresh stalled relative to warm: try continuing discovery from warm to pick up
                // any newly visible planets without losing warm's existing planets.
                if wp.len() < 32 && wc > floor * 5.0 {
                    let (cont, _, _) =
                        discover_from(&rows, &soa, &mut dict, wp.clone(), project, steps);
                    if let Some((cp, cc)) =
                        finalize_candidate(eval_rows, eval_soa, &clearance, cont, 16)
                        && cc < wc * 0.95
                    {
                        return cp;
                    }
                }
                wp
            } else {
                fp
            }
        }
        (Some((fp, _)), None) => fp,
        (None, Some((wp, _))) => wp,
        (None, None) => Vec::new(),
    }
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
            rows_uniform(&shots, cap)
                .iter()
                .map(|r| r.nodes[0].x)
                .collect::<Vec<_>>()
        };
        assert_eq!(centers(10), [2., 3., 4., 11., 12.]);
        assert_eq!(centers(4), [2., 3., 4., 12.]);
        assert!(!admissible_discovery(
            &rows_uniform(&shots, 4),
            &[planet(12., 0., 20.)]
        ));
        assert!(!admissible_discovery(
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

    #[test]
    fn exact_overlap_and_full_tick_clearance_reject_violations() {
        assert!(!no_overlap_exact(&[
            planet(100., 100., 35.),
            planet(150., 100., 35.),
        ]));
        assert!(no_overlap_exact(&[
            planet(100., 100., 35.),
            planet(166., 100., 35.),
        ]));
        let shot = ShotObservation {
            player_id: 1,
            velocity: 8.,
            angle_degrees: 0.,
            points: (0..20)
                .map(|i| Point {
                    x: 100. + i as f32 * 5.,
                    y: 200.,
                })
                .collect(),
        };
        let clearance = build_clearance(&[shot]);
        assert!(!admissible_full(
            &clearance,
            &[planet(150., 210., 25.)],
            5.0
        ));
        assert!(admissible_full(&clearance, &[planet(150., 230., 25.)], 5.0));
    }

    #[test]
    fn fit_with_prev_preserves_accurate_map_and_resolves_overlaps() {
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
        let p = fit_with_prev(&shots, &truth.planets, Mode::Refined);
        assert_eq!(p.len(), 1);
        assert!((p[0].x - 500.).hypot(p[0].y - 250.) < 0.5);
        assert!((p[0].radius - 25.).abs() < 0.1);

        let rows = rows_uniform(&shots, 300);
        let soa = RowsSoA::from_rows(&rows);
        let dup = vec![planet(500., 250., 25.), planet(515., 250., 22.)];
        let mut err = DVector::zeros(2 * rows.len());
        let _ = eval_error_soa(&soa, &dup, err.as_mut_slice());
        let (resolved, _, _) = resolve_overlaps(&soa, dup, err, 16);
        assert_eq!(resolved.len(), 1);
        assert!(no_overlap_exact(&resolved));
    }
}

//! Levenberg-Marquardt minimization on a QR factor reduced from a tall Jacobian.
//!
//! The trust-region loop and its subproblem are a port of the `levenberg-marquardt` crate 0.15
//! (MIT; itself a port of MINPACK's `lmder`/`lmpar`/`qrsolv`, Moré 1978) with the crate's default
//! tolerances. The difference is where the QR factor comes from: the crate takes the full
//! Jacobian and pivots a dense QR of it (single-threaded, and the cost of the fit on many rows).
//! Here the caller folds row blocks into small upper triangular factors (`fold`, unpivoted
//! Householder, in parallel and without keeping the full Jacobian) and `Reduced::new` runs the
//! pivoted QR on the stacked factors only. That gives the pivoted QR of the full Jacobian: if
//! `J = Q1 R1` then `J P = Q1 (R1 P)`, and greedy column pivoting sees the same column norms in
//! `R1 P` as in `J P`. No normal equations are formed (E8: they reach different minima).
use nalgebra::{DMatrix, DVector};

const TOLERANCE: f64 = 30.0 * f64::EPSILON;
const STEP_BOUND: f64 = 100.0;

/// The upper triangular factor `R` (`n x n`, column-major) and `Q^T b` of some rows `[A | b]`.
#[derive(Clone)]
pub(super) struct Triangle {
    pub r: Vec<f64>,
    pub qtb: Vec<f64>,
}

impl Triangle {
    fn zeros(n: usize) -> Self {
        Self {
            r: vec![0.0; n * n],
            qtb: vec![0.0; n],
        }
    }
}

/// `a . b` with eight partial sums: a single running sum is a chain of dependent additions that
/// the compiler may not reorder, and this dot product is most of the cost of a fit.
#[inline]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);

    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2 and FMA support were verified at runtime above.
        return unsafe { dot_avx2_fma(a, b) };
    }

    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vaddq_f64, vdupq_n_f64, vfmaq_f64, vgetq_lane_f64, vld1q_f64};
        let (ap, bp) = (a.as_ptr(), b.as_ptr());
        let mut i = 0;
        let mut sum = unsafe {
            let mut s0 = vdupq_n_f64(0.0);
            let mut s1 = vdupq_n_f64(0.0);
            let mut s2 = vdupq_n_f64(0.0);
            let mut s3 = vdupq_n_f64(0.0);
            while i + 8 <= n {
                s0 = vfmaq_f64(s0, vld1q_f64(ap.add(i)), vld1q_f64(bp.add(i)));
                s1 = vfmaq_f64(s1, vld1q_f64(ap.add(i + 2)), vld1q_f64(bp.add(i + 2)));
                s2 = vfmaq_f64(s2, vld1q_f64(ap.add(i + 4)), vld1q_f64(bp.add(i + 4)));
                s3 = vfmaq_f64(s3, vld1q_f64(ap.add(i + 6)), vld1q_f64(bp.add(i + 6)));
                i += 8;
            }
            while i + 2 <= n {
                s0 = vfmaq_f64(s0, vld1q_f64(ap.add(i)), vld1q_f64(bp.add(i)));
                i += 2;
            }
            let s = vaddq_f64(vaddq_f64(s0, s1), vaddq_f64(s2, s3));
            vgetq_lane_f64::<0>(s) + vgetq_lane_f64::<1>(s)
        };
        if i < n {
            sum += a[i] * b[i];
        }
        return sum;
    }

    #[cfg(not(target_arch = "aarch64"))]
    {
        let mut sums = [0.0; 8];
        let (chunks_a, chunks_b) = (a.chunks_exact(8), b.chunks_exact(8));
        let tail: f64 = chunks_a
            .remainder()
            .iter()
            .zip(chunks_b.remainder())
            .map(|(x, y)| x * y)
            .sum();
        for (x, y) in chunks_a.zip(chunks_b) {
            for i in 0..8 {
                sums[i] += x[i] * y[i];
            }
        }
        sums.iter().sum::<f64>() + tail
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dot_avx2_fma(a: &[f64], b: &[f64]) -> f64 {
    use std::arch::x86_64::{
        _mm_add_pd, _mm_cvtsd_f64, _mm_unpackhi_pd, _mm256_add_pd, _mm256_castpd256_pd128,
        _mm256_extractf128_pd, _mm256_fmadd_pd, _mm256_loadu_pd, _mm256_setzero_pd,
    };
    let n = a.len();
    let (ap, bp) = (a.as_ptr(), b.as_ptr());
    let mut i = 0;
    let mut sum = unsafe {
        let mut s0 = _mm256_setzero_pd();
        let mut s1 = _mm256_setzero_pd();
        while i + 8 <= n {
            s0 = _mm256_fmadd_pd(_mm256_loadu_pd(ap.add(i)), _mm256_loadu_pd(bp.add(i)), s0);
            s1 = _mm256_fmadd_pd(
                _mm256_loadu_pd(ap.add(i + 4)),
                _mm256_loadu_pd(bp.add(i + 4)),
                s1,
            );
            i += 8;
        }
        if i + 4 <= n {
            s0 = _mm256_fmadd_pd(_mm256_loadu_pd(ap.add(i)), _mm256_loadu_pd(bp.add(i)), s0);
            i += 4;
        }
        let s = _mm256_add_pd(s0, s1);
        let s2 = _mm_add_pd(_mm256_castpd256_pd128(s), _mm256_extractf128_pd::<1>(s));
        _mm_cvtsd_f64(s2) + _mm_cvtsd_f64(_mm_unpackhi_pd(s2, s2))
    };
    while i < n {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

#[inline]
fn axpy(dst: &mut [f64], src: &[f64], scale: f64) {
    let n = dst.len().min(src.len());
    let (dst, src) = (&mut dst[..n], &src[..n]);

    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2 and FMA support were verified at runtime above.
        unsafe { axpy_avx2_fma(dst, src, scale) };
        return;
    }

    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vdupq_n_f64, vfmaq_f64, vld1q_f64, vst1q_f64};
        let (dp, sp) = (dst.as_mut_ptr(), src.as_ptr());
        let mut i = 0;
        unsafe {
            let vk = vdupq_n_f64(scale);
            while i + 4 <= n {
                let d0 = vfmaq_f64(vld1q_f64(dp.add(i)), vld1q_f64(sp.add(i)), vk);
                let d1 = vfmaq_f64(vld1q_f64(dp.add(i + 2)), vld1q_f64(sp.add(i + 2)), vk);
                vst1q_f64(dp.add(i), d0);
                vst1q_f64(dp.add(i + 2), d1);
                i += 4;
            }
            if i + 2 <= n {
                let d0 = vfmaq_f64(vld1q_f64(dp.add(i)), vld1q_f64(sp.add(i)), vk);
                vst1q_f64(dp.add(i), d0);
                i += 2;
            }
        }
        if i < n {
            dst[i] += scale * src[i];
        }
        return;
    }

    #[cfg(not(target_arch = "aarch64"))]
    for (c, w) in dst.iter_mut().zip(src) {
        *c += scale * w;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn axpy_avx2_fma(dst: &mut [f64], src: &[f64], scale: f64) {
    use std::arch::x86_64::{_mm256_fmadd_pd, _mm256_loadu_pd, _mm256_set1_pd, _mm256_storeu_pd};
    let n = dst.len();
    let (dp, sp) = (dst.as_mut_ptr(), src.as_ptr());
    let mut i = 0;
    unsafe {
        let vk = _mm256_set1_pd(scale);
        while i + 8 <= n {
            let d0 = _mm256_fmadd_pd(vk, _mm256_loadu_pd(sp.add(i)), _mm256_loadu_pd(dp.add(i)));
            let d1 = _mm256_fmadd_pd(
                vk,
                _mm256_loadu_pd(sp.add(i + 4)),
                _mm256_loadu_pd(dp.add(i + 4)),
            );
            _mm256_storeu_pd(dp.add(i), d0);
            _mm256_storeu_pd(dp.add(i + 4), d1);
            i += 8;
        }
        if i + 4 <= n {
            let d0 = _mm256_fmadd_pd(vk, _mm256_loadu_pd(sp.add(i)), _mm256_loadu_pd(dp.add(i)));
            _mm256_storeu_pd(dp.add(i), d0);
            i += 4;
        }
    }
    while i < n {
        dst[i] += scale * src[i];
        i += 1;
    }
}

#[inline]
fn dot4(v: &[f64], c0: &[f64], c1: &[f64], c2: &[f64], c3: &[f64]) -> [f64; 4] {
    let n = v.len();
    let (c0, c1, c2, c3) = (&c0[..n], &c1[..n], &c2[..n], &c3[..n]);

    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2 and FMA support were verified at runtime above.
        return unsafe { dot4_avx2_fma(v, c0, c1, c2, c3) };
    }

    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vaddq_f64, vdupq_n_f64, vfmaq_f64, vgetq_lane_f64, vld1q_f64};
        let (vp, p0, p1, p2, p3) = (
            v.as_ptr(),
            c0.as_ptr(),
            c1.as_ptr(),
            c2.as_ptr(),
            c3.as_ptr(),
        );
        let mut i = 0;
        let mut out = unsafe {
            let mut a0 = vdupq_n_f64(0.0);
            let mut b0 = vdupq_n_f64(0.0);
            let mut a1 = vdupq_n_f64(0.0);
            let mut b1 = vdupq_n_f64(0.0);
            let mut a2 = vdupq_n_f64(0.0);
            let mut b2 = vdupq_n_f64(0.0);
            let mut a3 = vdupq_n_f64(0.0);
            let mut b3 = vdupq_n_f64(0.0);
            while i + 4 <= n {
                let v0 = vld1q_f64(vp.add(i));
                let v1 = vld1q_f64(vp.add(i + 2));
                a0 = vfmaq_f64(a0, vld1q_f64(p0.add(i)), v0);
                b0 = vfmaq_f64(b0, vld1q_f64(p0.add(i + 2)), v1);
                a1 = vfmaq_f64(a1, vld1q_f64(p1.add(i)), v0);
                b1 = vfmaq_f64(b1, vld1q_f64(p1.add(i + 2)), v1);
                a2 = vfmaq_f64(a2, vld1q_f64(p2.add(i)), v0);
                b2 = vfmaq_f64(b2, vld1q_f64(p2.add(i + 2)), v1);
                a3 = vfmaq_f64(a3, vld1q_f64(p3.add(i)), v0);
                b3 = vfmaq_f64(b3, vld1q_f64(p3.add(i + 2)), v1);
                i += 4;
            }
            if i + 2 <= n {
                let v0 = vld1q_f64(vp.add(i));
                a0 = vfmaq_f64(a0, vld1q_f64(p0.add(i)), v0);
                a1 = vfmaq_f64(a1, vld1q_f64(p1.add(i)), v0);
                a2 = vfmaq_f64(a2, vld1q_f64(p2.add(i)), v0);
                a3 = vfmaq_f64(a3, vld1q_f64(p3.add(i)), v0);
                i += 2;
            }
            let s0 = vaddq_f64(a0, b0);
            let s1 = vaddq_f64(a1, b1);
            let s2 = vaddq_f64(a2, b2);
            let s3 = vaddq_f64(a3, b3);
            [
                vgetq_lane_f64::<0>(s0) + vgetq_lane_f64::<1>(s0),
                vgetq_lane_f64::<0>(s1) + vgetq_lane_f64::<1>(s1),
                vgetq_lane_f64::<0>(s2) + vgetq_lane_f64::<1>(s2),
                vgetq_lane_f64::<0>(s3) + vgetq_lane_f64::<1>(s3),
            ]
        };
        if i < n {
            let vi = v[i];
            out[0] += c0[i] * vi;
            out[1] += c1[i] * vi;
            out[2] += c2[i] * vi;
            out[3] += c3[i] * vi;
        }
        return out;
    }

    #[cfg(not(target_arch = "aarch64"))]
    {
        let (mut a0, mut a1, mut a2, mut a3) = (0.0, 0.0, 0.0, 0.0);
        let (mut b0, mut b1, mut b2, mut b3) = (0.0, 0.0, 0.0, 0.0);
        let mut i = 0;
        let n2 = n & !1;
        while i < n2 {
            let v0 = v[i];
            let v1 = v[i + 1];
            a0 += c0[i] * v0;
            b0 += c0[i + 1] * v1;
            a1 += c1[i] * v0;
            b1 += c1[i + 1] * v1;
            a2 += c2[i] * v0;
            b2 += c2[i + 1] * v1;
            a3 += c3[i] * v0;
            b3 += c3[i + 1] * v1;
            i += 2;
        }
        if i < n {
            let vi = v[i];
            a0 += c0[i] * vi;
            a1 += c1[i] * vi;
            a2 += c2[i] * vi;
            a3 += c3[i] * vi;
        }
        [a0 + b0, a1 + b1, a2 + b2, a3 + b3]
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn dot4_avx2_fma(v: &[f64], c0: &[f64], c1: &[f64], c2: &[f64], c3: &[f64]) -> [f64; 4] {
    use std::arch::x86_64::{
        _mm_add_pd, _mm_cvtsd_f64, _mm_unpackhi_pd, _mm256_add_pd, _mm256_castpd256_pd128,
        _mm256_extractf128_pd, _mm256_fmadd_pd, _mm256_loadu_pd, _mm256_setzero_pd,
    };
    let n = v.len();
    let (vp, p0, p1, p2, p3) = (
        v.as_ptr(),
        c0.as_ptr(),
        c1.as_ptr(),
        c2.as_ptr(),
        c3.as_ptr(),
    );
    let mut i = 0;
    let mut out = unsafe {
        let mut a0 = _mm256_setzero_pd();
        let mut b0 = _mm256_setzero_pd();
        let mut a1 = _mm256_setzero_pd();
        let mut b1 = _mm256_setzero_pd();
        let mut a2 = _mm256_setzero_pd();
        let mut b2 = _mm256_setzero_pd();
        let mut a3 = _mm256_setzero_pd();
        let mut b3 = _mm256_setzero_pd();
        while i + 8 <= n {
            let v0 = _mm256_loadu_pd(vp.add(i));
            let v1 = _mm256_loadu_pd(vp.add(i + 4));
            a0 = _mm256_fmadd_pd(_mm256_loadu_pd(p0.add(i)), v0, a0);
            b0 = _mm256_fmadd_pd(_mm256_loadu_pd(p0.add(i + 4)), v1, b0);
            a1 = _mm256_fmadd_pd(_mm256_loadu_pd(p1.add(i)), v0, a1);
            b1 = _mm256_fmadd_pd(_mm256_loadu_pd(p1.add(i + 4)), v1, b1);
            a2 = _mm256_fmadd_pd(_mm256_loadu_pd(p2.add(i)), v0, a2);
            b2 = _mm256_fmadd_pd(_mm256_loadu_pd(p2.add(i + 4)), v1, b2);
            a3 = _mm256_fmadd_pd(_mm256_loadu_pd(p3.add(i)), v0, a3);
            b3 = _mm256_fmadd_pd(_mm256_loadu_pd(p3.add(i + 4)), v1, b3);
            i += 8;
        }
        if i + 4 <= n {
            let v0 = _mm256_loadu_pd(vp.add(i));
            a0 = _mm256_fmadd_pd(_mm256_loadu_pd(p0.add(i)), v0, a0);
            a1 = _mm256_fmadd_pd(_mm256_loadu_pd(p1.add(i)), v0, a1);
            a2 = _mm256_fmadd_pd(_mm256_loadu_pd(p2.add(i)), v0, a2);
            a3 = _mm256_fmadd_pd(_mm256_loadu_pd(p3.add(i)), v0, a3);
            i += 4;
        }
        macro_rules! hsum {
            ($a:expr, $b:expr) => {{
                let s = _mm256_add_pd($a, $b);
                let s2 = _mm_add_pd(_mm256_castpd256_pd128(s), _mm256_extractf128_pd::<1>(s));
                _mm_cvtsd_f64(s2) + _mm_cvtsd_f64(_mm_unpackhi_pd(s2, s2))
            }};
        }
        [hsum!(a0, b0), hsum!(a1, b1), hsum!(a2, b2), hsum!(a3, b3)]
    };
    while i < n {
        let vi = v[i];
        out[0] += c0[i] * vi;
        out[1] += c1[i] * vi;
        out[2] += c2[i] * vi;
        out[3] += c3[i] * vi;
        i += 1;
    }
    out
}

#[inline]
fn axpy4(v: &[f64], c0: &mut [f64], c1: &mut [f64], c2: &mut [f64], c3: &mut [f64], k: [f64; 4]) {
    let n = v.len();
    let (c0, c1, c2, c3) = (&mut c0[..n], &mut c1[..n], &mut c2[..n], &mut c3[..n]);

    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: AVX2 and FMA support were verified at runtime above.
        unsafe { axpy4_avx2_fma(v, c0, c1, c2, c3, k) };
        return;
    }

    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::{vdupq_n_f64, vfmaq_f64, vld1q_f64, vst1q_f64};
        let [k0, k1, k2, k3] = k;
        let (vp, p0, p1, p2, p3) = (
            v.as_ptr(),
            c0.as_mut_ptr(),
            c1.as_mut_ptr(),
            c2.as_mut_ptr(),
            c3.as_mut_ptr(),
        );
        let mut i = 0;
        unsafe {
            let vk0 = vdupq_n_f64(k0);
            let vk1 = vdupq_n_f64(k1);
            let vk2 = vdupq_n_f64(k2);
            let vk3 = vdupq_n_f64(k3);
            while i + 4 <= n {
                let v0 = vld1q_f64(vp.add(i));
                let v1 = vld1q_f64(vp.add(i + 2));
                vst1q_f64(p0.add(i), vfmaq_f64(vld1q_f64(p0.add(i)), v0, vk0));
                vst1q_f64(p0.add(i + 2), vfmaq_f64(vld1q_f64(p0.add(i + 2)), v1, vk0));
                vst1q_f64(p1.add(i), vfmaq_f64(vld1q_f64(p1.add(i)), v0, vk1));
                vst1q_f64(p1.add(i + 2), vfmaq_f64(vld1q_f64(p1.add(i + 2)), v1, vk1));
                vst1q_f64(p2.add(i), vfmaq_f64(vld1q_f64(p2.add(i)), v0, vk2));
                vst1q_f64(p2.add(i + 2), vfmaq_f64(vld1q_f64(p2.add(i + 2)), v1, vk2));
                vst1q_f64(p3.add(i), vfmaq_f64(vld1q_f64(p3.add(i)), v0, vk3));
                vst1q_f64(p3.add(i + 2), vfmaq_f64(vld1q_f64(p3.add(i + 2)), v1, vk3));
                i += 4;
            }
            if i + 2 <= n {
                let v0 = vld1q_f64(vp.add(i));
                vst1q_f64(p0.add(i), vfmaq_f64(vld1q_f64(p0.add(i)), v0, vk0));
                vst1q_f64(p1.add(i), vfmaq_f64(vld1q_f64(p1.add(i)), v0, vk1));
                vst1q_f64(p2.add(i), vfmaq_f64(vld1q_f64(p2.add(i)), v0, vk2));
                vst1q_f64(p3.add(i), vfmaq_f64(vld1q_f64(p3.add(i)), v0, vk3));
                i += 2;
            }
        }
        if i < n {
            let vi = v[i];
            c0[i] += k0 * vi;
            c1[i] += k1 * vi;
            c2[i] += k2 * vi;
            c3[i] += k3 * vi;
        }
        return;
    }

    #[cfg(not(target_arch = "aarch64"))]
    {
        let [k0, k1, k2, k3] = k;
        for i in 0..n {
            let vi = v[i];
            c0[i] += k0 * vi;
            c1[i] += k1 * vi;
            c2[i] += k2 * vi;
            c3[i] += k3 * vi;
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2", enable = "fma")]
unsafe fn axpy4_avx2_fma(
    v: &[f64],
    c0: &mut [f64],
    c1: &mut [f64],
    c2: &mut [f64],
    c3: &mut [f64],
    k: [f64; 4],
) {
    use std::arch::x86_64::{_mm256_fmadd_pd, _mm256_loadu_pd, _mm256_set1_pd, _mm256_storeu_pd};
    let n = v.len();
    let [k0, k1, k2, k3] = k;
    let (vp, p0, p1, p2, p3) = (
        v.as_ptr(),
        c0.as_mut_ptr(),
        c1.as_mut_ptr(),
        c2.as_mut_ptr(),
        c3.as_mut_ptr(),
    );
    let mut i = 0;
    unsafe {
        let vk0 = _mm256_set1_pd(k0);
        let vk1 = _mm256_set1_pd(k1);
        let vk2 = _mm256_set1_pd(k2);
        let vk3 = _mm256_set1_pd(k3);
        while i + 8 <= n {
            let v0 = _mm256_loadu_pd(vp.add(i));
            let v1 = _mm256_loadu_pd(vp.add(i + 4));
            _mm256_storeu_pd(
                p0.add(i),
                _mm256_fmadd_pd(vk0, v0, _mm256_loadu_pd(p0.add(i))),
            );
            _mm256_storeu_pd(
                p0.add(i + 4),
                _mm256_fmadd_pd(vk0, v1, _mm256_loadu_pd(p0.add(i + 4))),
            );
            _mm256_storeu_pd(
                p1.add(i),
                _mm256_fmadd_pd(vk1, v0, _mm256_loadu_pd(p1.add(i))),
            );
            _mm256_storeu_pd(
                p1.add(i + 4),
                _mm256_fmadd_pd(vk1, v1, _mm256_loadu_pd(p1.add(i + 4))),
            );
            _mm256_storeu_pd(
                p2.add(i),
                _mm256_fmadd_pd(vk2, v0, _mm256_loadu_pd(p2.add(i))),
            );
            _mm256_storeu_pd(
                p2.add(i + 4),
                _mm256_fmadd_pd(vk2, v1, _mm256_loadu_pd(p2.add(i + 4))),
            );
            _mm256_storeu_pd(
                p3.add(i),
                _mm256_fmadd_pd(vk3, v0, _mm256_loadu_pd(p3.add(i))),
            );
            _mm256_storeu_pd(
                p3.add(i + 4),
                _mm256_fmadd_pd(vk3, v1, _mm256_loadu_pd(p3.add(i + 4))),
            );
            i += 8;
        }
        if i + 4 <= n {
            let v0 = _mm256_loadu_pd(vp.add(i));
            _mm256_storeu_pd(
                p0.add(i),
                _mm256_fmadd_pd(vk0, v0, _mm256_loadu_pd(p0.add(i))),
            );
            _mm256_storeu_pd(
                p1.add(i),
                _mm256_fmadd_pd(vk1, v0, _mm256_loadu_pd(p1.add(i))),
            );
            _mm256_storeu_pd(
                p2.add(i),
                _mm256_fmadd_pd(vk2, v0, _mm256_loadu_pd(p2.add(i))),
            );
            _mm256_storeu_pd(
                p3.add(i),
                _mm256_fmadd_pd(vk3, v0, _mm256_loadu_pd(p3.add(i))),
            );
            i += 4;
        }
    }
    while i < n {
        let vi = v[i];
        c0[i] += k0 * vi;
        c1[i] += k1 * vi;
        c2[i] += k2 * vi;
        c3[i] += k3 * vi;
        i += 1;
    }
}

/// Householder reflection of column `j` of the column-major `a` (`rows` rows, `n` columns) applied
/// to the columns after it and to `b`; the column becomes its `R` diagonal. Returns the diagonal
/// (0 for a zero column, which is left as it is).
fn reflect(a: &mut [f64], b: &mut [f64], rows: usize, n: usize, j: usize) -> f64 {
    let (head, tail) = a.split_at_mut((j + 1) * rows);
    let axis = &mut head[j * rows + j..];
    let mut norm = dot(axis, axis).sqrt();
    if norm == 0.0 {
        return 0.0;
    }
    if axis[0] < 0.0 {
        norm = -norm;
    }
    let inv_norm = 1.0 / norm;
    for v in axis.iter_mut() {
        *v *= inv_norm;
    }
    axis[0] += 1.0;
    let axis = &*axis;
    let neg_inv_axis0 = -1.0 / axis[0];
    let apply = |column: &mut [f64]| {
        let scale = dot(column, axis) * neg_inv_axis0;
        axpy(column, axis, scale);
    };
    for k in 0..n - j - 1 {
        apply(&mut tail[k * rows + j..(k + 1) * rows]);
    }
    apply(&mut b[j..]);
    -norm
}

/// Rows folded into one triangle, a buffer of rows at a time (so the work stays in cache and the
/// overhead of refolding the triangle stays small). Rows whose Jacobian row is zero (most
/// interior-sample penalties) change neither `R` nor the leading `n` entries of `Q^T b` and are
/// left out.
pub(super) struct Folder {
    n: usize,
    triangle: Option<Triangle>,
    /// Buffered rows, column by column.
    columns: Vec<Vec<f64>>,
    rhs: Vec<f64>,
    /// Reused row-activity mask for `add`.
    #[cfg(test)]
    keep: Vec<bool>,
}

impl Folder {
    pub fn new(n: usize) -> Self {
        Self {
            n,
            triangle: None,
            columns: vec![Vec::new(); n],
            rhs: Vec::new(),
            #[cfg(test)]
            keep: Vec::new(),
        }
    }

    /// Adds the rows of the column-major `block` with right-hand side `rhs`, skipping all-zero
    /// Jacobian rows.
    #[cfg(test)]
    pub fn add(&mut self, block: &[f64], rhs: &[f64]) {
        let rows = rhs.len();
        if rows == 0 {
            return;
        }
        self.keep.clear();
        self.keep.resize(rows, false);
        for column in block.chunks_exact(rows) {
            for (keep, value) in self.keep.iter_mut().zip(column) {
                *keep |= *value != 0.0;
            }
        }
        for (c, column) in self.columns.iter_mut().enumerate() {
            let src = &block[c * rows..(c + 1) * rows];
            for (&value, &keep) in src.iter().zip(&self.keep) {
                if keep {
                    column.push(value);
                }
            }
        }
        for (&value, &keep) in rhs.iter().zip(&self.keep) {
            if keep {
                self.rhs.push(value);
            }
        }
        if self.rhs.len() >= (8 * self.n).max(256) {
            self.flush();
        }
    }

    /// Adds all rows of the column-major `block` with right-hand side `rhs` without scanning for
    /// zero rows (for callers that already emit only active rows).
    pub fn add_dense(&mut self, block: &[f64], rhs: &[f64]) {
        let rows = rhs.len();
        if rows == 0 {
            return;
        }
        for (c, column) in self.columns.iter_mut().enumerate() {
            column.extend_from_slice(&block[c * rows..(c + 1) * rows]);
        }
        self.rhs.extend_from_slice(rhs);
        if self.rhs.len() >= (8 * self.n).max(256) {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.rhs.is_empty() {
            return;
        }
        if let Some(acc) = self.triangle.as_mut() {
            fold_columns(acc, &mut self.columns, &mut self.rhs);
        } else {
            self.triangle = Some(qr_columns(&mut self.columns, &mut self.rhs, self.n));
        }
        self.columns.iter_mut().for_each(Vec::clear);
        self.rhs.clear();
    }

    /// The triangle of every row added, `None` without any.
    pub fn finish(mut self) -> Option<Triangle> {
        self.flush();
        self.triangle
    }
}

/// Unpivoted Householder QR of `rows x n` rows stored column-by-column in `columns` with
/// right-hand side `rhs` (first flush, no prior triangle: reflector length shrinks as `rows - j`).
fn qr_columns(columns: &mut [Vec<f64>], rhs: &mut [f64], n: usize) -> Triangle {
    let rows = rhs.len();
    let mut r = vec![0.0; n * n];
    let steps = rows.min(n);
    for j in 0..steps {
        let (head, tail) = columns.split_at_mut(j + 1);
        let col_j = &mut head[j][j..rows];
        let r_jj = col_j[0];
        let tail_sq = dot(&col_j[1..], &col_j[1..]);
        if tail_sq == 0.0 {
            r[j * n + j] = r_jj;
            continue;
        }
        let mut norm = (r_jj * r_jj + tail_sq).sqrt();
        if r_jj < 0.0 {
            norm = -norm;
        }
        let u0 = r_jj + norm;
        let inv_u0 = 1.0 / u0;
        let v_tail = &mut col_j[1..];
        for v in v_tail.iter_mut() {
            *v *= inv_u0;
        }
        let tau = u0 / norm;
        r[j * n + j] = -norm;
        let v_tail = &*v_tail;
        let mut chunks = tail.chunks_exact_mut(4);
        for chunk in &mut chunks {
            let [c0, c1, c2, c3] = chunk else {
                unreachable!()
            };
            let (h0, s0) = c0[j..rows].split_first_mut().expect("j < rows");
            let (h1, s1) = c1[j..rows].split_first_mut().expect("j < rows");
            let (h2, s2) = c2[j..rows].split_first_mut().expect("j < rows");
            let (h3, s3) = c3[j..rows].split_first_mut().expect("j < rows");
            let [d0, d1, d2, d3] = dot4(v_tail, s0, s1, s2, s3);
            let k0 = -tau * (*h0 + d0);
            *h0 += k0;
            let k1 = -tau * (*h1 + d1);
            *h1 += k1;
            let k2 = -tau * (*h2 + d2);
            *h2 += k2;
            let k3 = -tau * (*h3 + d3);
            *h3 += k3;
            axpy4(v_tail, s0, s1, s2, s3, [k0, k1, k2, k3]);
        }
        for c in chunks.into_remainder() {
            let (h, s) = c[j..rows].split_first_mut().expect("j < rows");
            let scale = -tau * (*h + dot(s, v_tail));
            *h += scale;
            axpy(s, v_tail, scale);
        }
        let (rh, rs) = rhs[j..rows].split_first_mut().expect("j < rows");
        let scale = -tau * (*rh + dot(rs, v_tail));
        *rh += scale;
        axpy(rs, v_tail, scale);
    }
    for (c, col) in columns.iter().enumerate() {
        let len = c.min(rows);
        r[c * n..c * n + len].copy_from_slice(&col[..len]);
    }
    let mut qtb = vec![0.0; n];
    qtb[..steps].copy_from_slice(&rhs[..steps]);
    Triangle { r, qtb }
}

/// Fold `rows x n` rows stored column-by-column in `columns` with right-hand side `rhs` into
/// upper-triangular `acc` in place (triangular-aware Householder QR: skips strict lower zeros of
/// `acc.r` and updates `acc` without reallocating). `columns` and `rhs` are overwritten as scratch.
fn fold_columns(acc: &mut Triangle, columns: &mut [Vec<f64>], rhs: &mut [f64]) {
    let n = acc.qtb.len();
    let rows = rhs.len();
    if rows == 0 || n == 0 {
        return;
    }
    for j in 0..n {
        let (head, tail) = columns.split_at_mut(j + 1);
        let col_j = &mut head[j][..rows];
        let tail_sq = dot(col_j, col_j);
        if tail_sq == 0.0 {
            continue;
        }
        let r_jj = acc.r[j * n + j];
        let mut norm = (r_jj * r_jj + tail_sq).sqrt();
        if r_jj < 0.0 {
            norm = -norm;
        }
        let u0 = r_jj + norm;
        let inv_u0 = 1.0 / u0;
        for v in col_j.iter_mut() {
            *v *= inv_u0;
        }
        let tau = u0 / norm;
        acc.r[j * n + j] = -norm;
        let v_tail = &*col_j;
        let mut chunks = tail.chunks_exact_mut(4);
        let mut col_idx = j + 1;
        for chunk in &mut chunks {
            let [c0, c1, c2, c3] = chunk else {
                unreachable!()
            };
            let (s0, s1, s2, s3) = (
                &mut c0[..rows],
                &mut c1[..rows],
                &mut c2[..rows],
                &mut c3[..rows],
            );
            let [d0, d1, d2, d3] = dot4(v_tail, s0, s1, s2, s3);
            let r0 = &mut acc.r[col_idx * n + j];
            let k0 = -tau * (*r0 + d0);
            *r0 += k0;
            let r1 = &mut acc.r[(col_idx + 1) * n + j];
            let k1 = -tau * (*r1 + d1);
            *r1 += k1;
            let r2 = &mut acc.r[(col_idx + 2) * n + j];
            let k2 = -tau * (*r2 + d2);
            *r2 += k2;
            let r3 = &mut acc.r[(col_idx + 3) * n + j];
            let k3 = -tau * (*r3 + d3);
            *r3 += k3;
            axpy4(v_tail, s0, s1, s2, s3, [k0, k1, k2, k3]);
            col_idx += 4;
        }
        for c in chunks.into_remainder() {
            let slice = &mut c[..rows];
            let r_jk = &mut acc.r[col_idx * n + j];
            let scale = -tau * (*r_jk + dot(slice, v_tail));
            *r_jk += scale;
            axpy(slice, v_tail, scale);
            col_idx += 1;
        }
        let scale = -tau * (acc.qtb[j] + dot(rhs, v_tail));
        acc.qtb[j] += scale;
        axpy(rhs, v_tail, scale);
    }
}

/// Fold flat column-major `rows x n` `block` with `rhs` into upper-triangular `acc` in place.
fn fold_flat(acc: &mut Triangle, block: &mut [f64], rhs: &mut [f64]) {
    let n = acc.qtb.len();
    let rows = rhs.len();
    if rows == 0 || n == 0 {
        return;
    }
    debug_assert_eq!(block.len(), rows * n);
    for j in 0..n {
        let (head, tail) = block.split_at_mut((j + 1) * rows);
        let col_j = &mut head[j * rows..];
        let tail_sq = dot(col_j, col_j);
        if tail_sq == 0.0 {
            continue;
        }
        let r_jj = acc.r[j * n + j];
        let mut norm = (r_jj * r_jj + tail_sq).sqrt();
        if r_jj < 0.0 {
            norm = -norm;
        }
        let u0 = r_jj + norm;
        let inv_u0 = 1.0 / u0;
        for v in col_j.iter_mut() {
            *v *= inv_u0;
        }
        let tau = u0 / norm;
        acc.r[j * n + j] = -norm;
        let v_tail = &*col_j;
        for offset in 0..n - j - 1 {
            let k = j + 1 + offset;
            let col_k = &mut tail[offset * rows..(offset + 1) * rows];
            let r_jk = &mut acc.r[k * n + j];
            let scale = -tau * (*r_jk + dot(col_k, v_tail));
            *r_jk += scale;
            axpy(col_k, v_tail, scale);
        }
        let scale = -tau * (acc.qtb[j] + dot(rhs, v_tail));
        acc.qtb[j] += scale;
        axpy(rhs, v_tail, scale);
    }
}

/// Fold upper-triangular `other` into upper-triangular `acc` in place (`(2/3) n^3` flops,
/// zero allocations). `other` is overwritten as scratch.
fn fold_triangle(acc: &mut Triangle, other: &mut Triangle, n: usize) {
    for j in 0..n {
        let len = j + 1;
        let (head, tail) = other.r.split_at_mut((j + 1) * n);
        let col_j = &mut head[j * n..j * n + len];
        let tail_sq = dot(col_j, col_j);
        if tail_sq == 0.0 {
            continue;
        }
        let r_jj = acc.r[j * n + j];
        let mut norm = (r_jj * r_jj + tail_sq).sqrt();
        if r_jj < 0.0 {
            norm = -norm;
        }
        let u0 = r_jj + norm;
        let inv_u0 = 1.0 / u0;
        for v in col_j.iter_mut() {
            *v *= inv_u0;
        }
        let tau = u0 / norm;
        acc.r[j * n + j] = -norm;
        let v_tail = &*col_j;
        let mut offset = 0;
        let rem_cols = n - j - 1;
        while offset + 4 <= rem_cols {
            let k = j + 1 + offset;
            let (c0, rest) = tail[offset * n..].split_at_mut(n);
            let (c1, rest) = rest.split_at_mut(n);
            let (c2, rest) = rest.split_at_mut(n);
            let c3 = &mut rest[..n];
            let (s0, s1, s2, s3) = (
                &mut c0[..len],
                &mut c1[..len],
                &mut c2[..len],
                &mut c3[..len],
            );
            let [d0, d1, d2, d3] = dot4(v_tail, s0, s1, s2, s3);
            let r0 = &mut acc.r[k * n + j];
            let k0 = -tau * (*r0 + d0);
            *r0 += k0;
            let r1 = &mut acc.r[(k + 1) * n + j];
            let k1 = -tau * (*r1 + d1);
            *r1 += k1;
            let r2 = &mut acc.r[(k + 2) * n + j];
            let k2 = -tau * (*r2 + d2);
            *r2 += k2;
            let r3 = &mut acc.r[(k + 3) * n + j];
            let k3 = -tau * (*r3 + d3);
            *r3 += k3;
            axpy4(v_tail, s0, s1, s2, s3, [k0, k1, k2, k3]);
            offset += 4;
        }
        while offset < rem_cols {
            let k = j + 1 + offset;
            let col_k = &mut tail[offset * n..offset * n + len];
            let r_jk = &mut acc.r[k * n + j];
            let scale = -tau * (*r_jk + dot(col_k, v_tail));
            *r_jk += scale;
            axpy(col_k, v_tail, scale);
            offset += 1;
        }
        let rhs = &mut other.qtb[..len];
        let scale = -tau * (acc.qtb[j] + dot(rhs, v_tail));
        acc.qtb[j] += scale;
        axpy(rhs, v_tail, scale);
    }
}

/// Deterministic fixed-order tree-fold of triangles into a single `n x n` triangle.
fn merge_triangles(mut triangles: Vec<Triangle>, n: usize) -> Option<Triangle> {
    if triangles.is_empty() {
        return None;
    }
    while triangles.len() > 1 {
        let mut next = Vec::with_capacity(triangles.len().div_ceil(2));
        let mut iter = triangles.into_iter();
        while let Some(mut left) = iter.next() {
            if let Some(mut right) = iter.next() {
                fold_triangle(&mut left, &mut right, n);
            }
            next.push(left);
        }
        triangles = next;
    }
    triangles.pop()
}

/// The pivoted QR of a Jacobian with `n` columns and `rows` rows, from triangles of its row blocks
/// (in any order) and extra rows, with the trust-region subproblem on it.
pub(super) struct Reduced {
    /// `R` in pivoted column order; its strict lower triangle is workspace.
    r: DMatrix<f64>,
    permutation: Vec<usize>,
    qtb: DVector<f64>,
    /// Column norms of the Jacobian (original order).
    column_norms: DVector<f64>,
    /// Rank bound `min(rows, n)`.
    max_rank: usize,
    l_diag: DVector<f64>,
    work: DVector<f64>,
}

impl Reduced {
    /// `extra` is `rows x n` column-major with right-hand side `extra_rhs`; `rows` counts the
    /// Jacobian rows all of them stand for.
    pub fn new(
        triangles: Vec<Triangle>,
        extra: &[f64],
        extra_rhs: &[f64],
        n: usize,
        rows: usize,
    ) -> Self {
        let max_rank = rows.min(n);
        if n == 0 || (triangles.is_empty() && extra_rhs.is_empty()) {
            return Self {
                r: DMatrix::zeros(n, n),
                permutation: (0..n).collect(),
                qtb: DVector::zeros(n),
                column_norms: DVector::zeros(n),
                max_rank,
                l_diag: DVector::zeros(n),
                work: DVector::zeros(n),
            };
        }
        let (mut a, mut b, m) = if triangles.is_empty() && extra_rhs.len() <= n {
            (extra.to_vec(), extra_rhs.to_vec(), extra_rhs.len())
        } else {
            let mut merged = merge_triangles(triangles, n).unwrap_or_else(|| Triangle::zeros(n));
            if !extra_rhs.is_empty() {
                let mut extra_buf = extra.to_vec();
                let mut rhs_buf = extra_rhs.to_vec();
                fold_flat(&mut merged, &mut extra_buf, &mut rhs_buf);
            }
            (merged.r, merged.qtb, n)
        };
        let norm = |column: &[f64]| column.iter().map(|v| v * v).sum::<f64>().sqrt();
        let column_norms = DVector::from_iterator(n, (0..n).map(|c| norm(&a[c * m..(c + 1) * m])));
        // Pivoted Householder QR (LAPACK xGEQPF with the norm downdate of LAWN 176, as the crate).
        let mut r_diag = column_norms.clone();
        let mut work = column_norms.clone();
        let mut permutation: Vec<usize> = (0..n).collect();
        for j in 0..m.min(n) {
            let kmax = (j..n)
                .max_by(|&x, &y| r_diag[x].total_cmp(&r_diag[y]).then(y.cmp(&x)))
                .expect("j < n");
            if kmax != j {
                for i in 0..m {
                    a.swap(j * m + i, kmax * m + i);
                }
                permutation.swap(j, kmax);
                r_diag[kmax] = r_diag[j];
                work[kmax] = work[j];
            }
            if r_diag[j] == 0.0 {
                // Every remaining column is zero.
                continue;
            }
            r_diag[j] = reflect(&mut a, &mut b, m, n, j);
            if r_diag[j] == 0.0 {
                continue;
            }
            for k in j + 1..n {
                if r_diag[k] == 0.0 {
                    continue;
                }
                let head = a[k * m + j];
                r_diag[k] *= (1.0 - (head / r_diag[k]).powi(2)).max(0.0).sqrt();
                if 0.05 * (r_diag[k] / work[k]).powi(2) <= f64::EPSILON {
                    r_diag[k] = norm(&a[k * m + j + 1..(k + 1) * m]);
                    work[k] = r_diag[k];
                }
            }
        }
        let mut r = DMatrix::zeros(n, n);
        for c in 0..n {
            for i in 0..c.min(max_rank).min(m) {
                r[(i, c)] = a[c * m + i];
            }
            if c < max_rank && c < m {
                r[(c, c)] = r_diag[c];
            }
        }
        let mut qtb = DVector::zeros(n);
        for i in 0..max_rank.min(m) {
            qtb[i] = b[i];
        }
        Self {
            r,
            permutation,
            qtb,
            column_norms,
            max_rank,
            l_diag: DVector::zeros(n),
            work: DVector::zeros(n),
        }
    }

    /// `R` and `Q^T b` with the columns in their original order (`R` is then not triangular).
    #[cfg(test)]
    pub fn unpivoted(&self) -> (DMatrix<f64>, DVector<f64>) {
        let n = self.n();
        let mut r = DMatrix::zeros(n, n);
        for (j, &index) in self.permutation.iter().enumerate() {
            for i in 0..=j {
                r[(i, index)] = self.r[(i, j)];
            }
        }
        (r, self.qtb.clone())
    }

    fn n(&self) -> usize {
        self.qtb.len()
    }

    /// Largest `|J_j^T b| / (|J_j| |b|)` (the scaled gradient), `None` if not a number.
    fn max_a_t_b_scaled(&self, b_norm: f64) -> Option<f64> {
        let mut max = 0.0_f64;
        for j in 0..self.n() {
            let scale = self.column_norms[self.permutation[j]];
            if scale == 0.0 {
                continue;
            }
            let sum: f64 = (0..=j).map(|i| self.r[(i, j)] * self.qtb[i] / b_norm).sum();
            let temp = (sum / scale).abs();
            if temp.is_nan() {
                return None;
            }
            max = max.max(temp);
        }
        Some(max)
    }

    /// `|J x|`.
    fn a_x_norm(&self, x: &DVector<f64>) -> f64 {
        let mut out = DVector::<f64>::zeros(self.n());
        for (i, &index) in self.permutation.iter().enumerate() {
            for k in 0..=i {
                out[k] += x[index] * self.r[(k, i)];
            }
        }
        out.norm()
    }

    fn is_non_singular(&self) -> bool {
        self.max_rank == self.n() && (0..self.n()).all(|j| self.r[(j, j)] != 0.0)
    }

    /// The Gauss-Newton step (minimum norm on the leading nonsingular block of `R`).
    fn solve_with_zero_diagonal(&mut self) -> DVector<f64> {
        let n = self.n();
        let rank = (0..self.max_rank)
            .position(|i| self.r[(i, i)] == 0.0)
            .unwrap_or(self.max_rank);
        let mut w = self.qtb.clone();
        for v in w.iter_mut().skip(rank) {
            *v = 0.0;
        }
        for j in (0..rank).rev() {
            let sum: f64 = (j + 1..rank).map(|k| self.r[(j, k)] * w[k]).sum();
            w[j] = (w[j] - sum) / self.r[(j, j)];
        }
        let mut x = DVector::zeros(n);
        for j in 0..n {
            x[self.permutation[j]] = w[j];
        }
        x
    }

    /// Solves `R^T y = P^T rhs` (`lower` false) or `L y = P^T rhs` (`lower` true, after
    /// `solve_with_diagonal`); `y` stays in pivoted order.
    fn solve_factor(&self, rhs: &DVector<f64>, lower: bool) -> DVector<f64> {
        let n = self.n();
        let mut w = DVector::from_iterator(n, (0..n).map(|i| rhs[self.permutation[i]]));
        if lower {
            for j in 0..n {
                w[j] /= self.l_diag[j];
                let x = w[j];
                for i in j + 1..n {
                    w[i] -= x * self.r[(i, j)];
                }
            }
        } else {
            for j in 0..n {
                let sum: f64 = (0..j).map(|i| w[i] * self.r[(i, j)]).sum();
                w[j] = (w[j] - sum) / self.r[(j, j)];
            }
        }
        w
    }

    /// `R^T Q^T b` (pivoted order).
    fn r_t_qtb(&self) -> DVector<f64> {
        let n = self.n();
        DVector::from_iterator(
            n,
            (0..n).map(|i| (0..=i).map(|k| self.qtb[k] * self.r[(k, i)]).sum()),
        )
    }

    /// Minimizes `|J x - b|^2 + |diag x|^2`: Givens rotations eliminate `diag` into `L` (the
    /// lower triangle of `r` and `l_diag`; `R` is kept in the upper triangle).
    fn solve_with_diagonal(&mut self, diag: &DVector<f64>) -> DVector<f64> {
        let n = self.n();
        let mut rhs = self.qtb.clone();
        for j in 0..n {
            for i in j + 1..n {
                self.r[(i, j)] = self.r[(j, i)];
            }
            self.work[j] = self.r[(j, j)];
        }
        for j in 0..n {
            let entry = diag[self.permutation[j]];
            if entry != 0.0 {
                self.l_diag[j] = entry;
                for v in self.l_diag.iter_mut().skip(j + 1) {
                    *v = 0.0;
                }
                let mut qtbpj = 0.0;
                for k in j..n {
                    if self.l_diag[k] == 0.0 {
                        continue;
                    }
                    let r_kk = self.r[(k, k)];
                    let (sin, cos) = if r_kk.abs() < self.l_diag[k].abs() {
                        let cot = r_kk / self.l_diag[k];
                        let sin = 0.5 / (0.25 + 0.25 * cot * cot).sqrt();
                        (sin, sin * cot)
                    } else {
                        let tan = self.l_diag[k] / r_kk;
                        let cos = 0.5 / (0.25 + 0.25 * tan * tan).sqrt();
                        (cos * tan, cos)
                    };
                    self.r[(k, k)] = cos * r_kk + sin * self.l_diag[k];
                    let temp = cos * rhs[k] + sin * qtbpj;
                    qtbpj = -sin * rhs[k] + cos * qtbpj;
                    rhs[k] = temp;
                    for i in k + 1..n {
                        let r_ik = self.r[(i, k)];
                        let temp = cos * r_ik + sin * self.l_diag[i];
                        self.l_diag[i] = -sin * r_ik + cos * self.l_diag[i];
                        self.r[(i, k)] = temp;
                    }
                }
            }
            self.l_diag[j] = self.r[(j, j)];
            self.r[(j, j)] = self.work[j];
        }
        let rank = self.l_diag.iter().position(|v| *v == 0.0).unwrap_or(n);
        for v in rhs.iter_mut().skip(rank) {
            *v = 0.0;
        }
        for j in (0..rank).rev() {
            let dot: f64 = (j + 1..rank).map(|i| self.r[(i, j)] * rhs[i]).sum();
            rhs[j] = (rhs[j] - dot) / self.l_diag[j];
        }
        let mut x = DVector::zeros(n);
        for j in 0..n {
            x[self.permutation[j]] = rhs[j];
        }
        x
    }

    /// The step `p` with `|D p|` about `delta` (or the Gauss-Newton step inside it), its damping
    /// and `|D p|` (Moré's `lmpar`).
    fn step(
        &mut self,
        diag: &DVector<f64>,
        delta: f64,
        initial_lambda: f64,
    ) -> (DVector<f64>, f64, f64) {
        let n = self.n();
        let non_singular = self.is_non_singular();
        let mut p = self.solve_with_zero_diagonal();
        let mut diag_p = p.component_mul(diag);
        let mut diag_p_norm = diag_p.norm();
        let mut fp = diag_p_norm - delta;
        if fp <= 0.1 * delta {
            return (p, 0.0, diag_p_norm);
        }
        let newton = |this: &Self, diag_p: &DVector<f64>, diag_p_norm: f64, fp: f64, lower| {
            let direction = (diag_p / diag_p_norm).component_mul(diag);
            let norm = this.solve_factor(&direction, lower).norm();
            ((fp / delta) / norm) / norm
        };
        let mut lambda_lower = if non_singular {
            newton(self, &diag_p, diag_p_norm, fp, false)
        } else {
            0.0
        };
        let mut gradient = self.r_t_qtb();
        for j in 0..n {
            gradient[j] /= diag[self.permutation[j]];
        }
        let gnorm = gradient.norm();
        let mut lambda_upper = gnorm / delta;
        if lambda_upper == 0.0 {
            lambda_upper = f64::MIN_POSITIVE / delta.min(0.1);
        }
        let mut lambda = initial_lambda.max(lambda_lower).min(lambda_upper);
        if lambda == 0.0 {
            lambda = gnorm / diag_p_norm;
        }
        for iteration in 1.. {
            if lambda == 0.0 {
                lambda = f64::MIN_POSITIVE.max(0.001 * lambda_upper);
            }
            p = self.solve_with_diagonal(&(diag * lambda.sqrt()));
            diag_p = p.component_mul(diag);
            diag_p_norm = diag_p.norm();
            if iteration == 10 {
                break;
            }
            let fp_old = fp;
            fp = diag_p_norm - delta;
            if fp.abs() <= 0.1 * delta || (lambda_lower == 0.0 && fp <= fp_old && fp_old < 0.0) {
                break;
            }
            let correction = newton(self, &diag_p, diag_p_norm, fp, true);
            if fp > 0.0 {
                lambda_lower = lambda_lower.max(lambda);
            } else {
                lambda_upper = lambda_upper.min(lambda);
            }
            lambda = lambda_lower.max(lambda + correction);
        }
        (p, lambda, diag_p_norm)
    }
}

/// What `resume` needs of a least-squares problem in parameters `u`; `None` stops it.
pub(super) trait Problem {
    /// `|f(u)|`.
    fn residual_norm(&mut self, u: &DVector<f64>) -> Option<f64>;
    /// The pivoted QR of the Jacobian at `u` with `Q^T f(u)` (one evaluation of both).
    fn reduced(&mut self, u: &DVector<f64>) -> Option<Reduced>;
    /// Whether the last `None` was an interruption (a later `resume` continues) rather than the
    /// end of the minimization.
    fn interrupted(&self) -> bool {
        false
    }
}

/// A trial step computed from the factor but not evaluated yet.
#[derive(Clone)]
struct Trial {
    step: DVector<f64>,
    pnorm: f64,
    predicted: f64,
    directional: f64,
}

/// Where a minimization stands, so that an interrupted one continues exactly where it stopped:
/// on the same problem, `resume` after any number of interruptions reaches the same point as one
/// uninterrupted run.
pub(super) struct State {
    /// The last accepted point.
    pub x: DVector<f64>,
    /// `|f(x)|`, `None` until evaluated on the current problem.
    fnorm: Option<f64>,
    /// The factor at `x` and its scaled gradient norm, `None` until computed.
    factor: Option<(Reduced, f64)>,
    trial: Option<Trial>,
    diag: DVector<f64>,
    /// Trust-region radius and damping; the radius is set from `x` at the next factor when
    /// `radius_unset`.
    delta: f64,
    lambda: f64,
    xnorm: f64,
    diag_unset: bool,
    radius_unset: bool,
    first_iteration: bool,
    /// Residual evaluations so far (at most `patience * (n + 1)`).
    evaluations: usize,
    finished: bool,
}

impl State {
    pub fn new(x: DVector<f64>) -> Self {
        let n = x.len();
        Self {
            x,
            fnorm: None,
            factor: None,
            trial: None,
            diag: DVector::from_element(n, 1.0),
            delta: 0.0,
            lambda: 0.0,
            xnorm: 0.0,
            diag_unset: true,
            radius_unset: true,
            first_iteration: true,
            evaluations: 0,
            finished: false,
        }
    }

    /// Whether the minimization has ended (converged, stuck, out of patience or failed).
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// The problem changed (other rows or noise) at the same parameters, reordered so that the
    /// new parameter block `j` (of `block` parameters) is the old block `order[j]`: everything
    /// evaluated is dropped and the minimization continues from `x` with its scaling and
    /// evaluation count. The trust region is set anew from `x`: the radius the old problem
    /// shrank to slowed the continuation (17 evaluations against 11 with a new one, and 13 for
    /// a fresh start, in `fit::tests::a_refinement_cut_before_new_rows_continues_on_them`).
    pub fn problem_changed(&mut self, order: &[usize], block: usize) {
        let permute = |v: &DVector<f64>| {
            DVector::from_iterator(
                order.len() * block,
                order
                    .iter()
                    .flat_map(|&i| v.rows(i * block, block).iter().copied().collect::<Vec<_>>()),
            )
        };
        self.x = permute(&self.x);
        self.diag = permute(&self.diag);
        self.fnorm = None;
        self.factor = None;
        self.trial = None;
        self.radius_unset = true;
        self.first_iteration = true;
        self.lambda = 0.0;
        self.finished = false;
    }
}

/// Minimizes `|f(u)|` from `state` (the crate's `LevenbergMarquardt::minimize` with its default
/// tolerances and `patience`: at most `patience * (n + 1)` residual evaluations) until the
/// minimization ends or the problem interrupts it (`Problem::interrupted`); `state.finished()`
/// tells which. `state.x` is the last accepted point; the caller may track a better one it
/// evaluated.
pub(super) fn resume(problem: &mut impl Problem, state: &mut State, patience: usize) {
    if state.finished {
        return;
    }
    let s = state;
    // Ends the minimization unless the problem only interrupted it.
    macro_rules! stop {
        () => {{
            s.finished = !problem.interrupted();
            return;
        }};
    }
    macro_rules! end {
        () => {{
            s.finished = true;
            return;
        }};
    }
    let n = s.x.len();
    let fnorm = match s.fnorm {
        Some(fnorm) => fnorm,
        None => {
            let Some(fnorm) = problem.residual_norm(&s.x) else {
                stop!()
            };
            s.evaluations += 1;
            s.fnorm = Some(fnorm);
            if n == 0 || !fnorm.is_finite() || fnorm <= f64::MIN_POSITIVE {
                end!()
            }
            fnorm
        }
    };
    let mut fnorm = fnorm;
    let max_evaluations = patience * (n + 1);
    loop {
        if s.factor.is_none() {
            let Some(lls) = problem.reduced(&s.x) else {
                stop!()
            };
            let Some(gnorm) = lls.max_a_t_b_scaled(fnorm) else {
                end!()
            };
            if gnorm <= TOLERANCE {
                end!()
            }
            if s.diag_unset {
                for (d, norm) in s.diag.iter_mut().zip(lls.column_norms.iter()) {
                    *d = if *norm == 0.0 { 1.0 } else { *norm };
                }
                s.diag_unset = false;
            } else {
                for (d, norm) in s.diag.iter_mut().zip(lls.column_norms.iter()) {
                    *d = norm.max(*d);
                }
            }
            if s.radius_unset {
                s.xnorm = s.diag.component_mul(&s.x).norm();
                if !s.xnorm.is_finite() {
                    end!()
                }
                s.delta = if s.xnorm == 0.0 {
                    STEP_BOUND
                } else {
                    STEP_BOUND * s.xnorm
                };
                s.radius_unset = false;
            }
            s.factor = Some((lls, gnorm));
        }
        loop {
            let (lls, gnorm) = s.factor.as_mut().expect("computed above");
            let gnorm = *gnorm;
            if s.trial.is_none() {
                let (step, new_lambda, pnorm) = lls.step(&s.diag, s.delta, s.lambda);
                s.lambda = new_lambda;
                if !pnorm.is_finite() {
                    end!()
                }
                let temp1 = (lls.a_x_norm(&step) / fnorm).powi(2);
                let temp2 = (s.lambda.sqrt() * pnorm / fnorm).powi(2);
                if !temp1.is_finite() || !temp2.is_finite() {
                    end!()
                }
                if s.first_iteration && pnorm < s.delta {
                    s.delta = pnorm;
                }
                s.first_iteration = false;
                s.trial = Some(Trial {
                    step,
                    pnorm,
                    predicted: temp1 + temp2 / 0.5,
                    directional: -(temp1 + temp2),
                });
            }
            let Trial {
                step,
                pnorm,
                predicted,
                directional,
            } = s.trial.clone().expect("set above");
            let trial = &s.x - &step;
            let Some(new_norm) = problem.residual_norm(&trial) else {
                stop!()
            };
            s.trial = None;
            s.evaluations += 1;
            let actual = if 0.1 * new_norm < fnorm {
                1.0 - (new_norm / fnorm).powi(2)
            } else {
                -1.0
            };
            let ratio = if predicted == 0.0 {
                0.0
            } else {
                actual / predicted
            };
            if ratio <= 0.25 {
                let mut temp = if actual >= 0.0 {
                    0.5
                } else {
                    0.5 * directional / (directional + 0.5 * actual)
                };
                if 0.1 * new_norm >= fnorm || temp < 0.1 {
                    temp = 0.1;
                }
                s.delta = temp * s.delta.min(pnorm * 10.0);
                s.lambda /= temp;
            } else if s.lambda == 0.0 || ratio >= 0.75 {
                s.delta = pnorm / 0.5;
                s.lambda *= 0.5;
            }
            let good = ratio >= 1e-4;
            if good {
                s.x = trial;
                s.xnorm = s.diag.component_mul(&s.x).norm();
                if !s.xnorm.is_finite() {
                    end!()
                }
                fnorm = new_norm;
                s.fnorm = Some(fnorm);
                s.factor = None;
            }
            let converged = fnorm <= f64::MIN_POSITIVE
                || (actual.abs() <= TOLERANCE && predicted <= TOLERANCE && ratio * 0.5 <= 1.0)
                || s.delta <= TOLERANCE * s.xnorm;
            let stuck =
                (actual.abs() <= f64::EPSILON && predicted <= f64::EPSILON && ratio * 0.5 <= 1.0)
                    || s.delta <= f64::EPSILON * s.xnorm
                    || gnorm <= f64::EPSILON;
            if converged || s.evaluations >= max_evaluations || stuck {
                end!()
            }
            if good {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rows added in pieces of any size (with zero rows and refolds of the triangle) give the QR of
    // the whole matrix: `R^T R = A^T A` and `R^T Q^T b = A^T b`.
    #[test]
    fn folding_row_blocks_gives_the_qr_of_the_stacked_rows() {
        let (rows, n) = (1500, 7);
        let mut state = 12345_u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let mut a = DMatrix::from_fn(rows, n, |_, _| next());
        for i in (0..rows).step_by(3) {
            a.row_mut(i).fill(0.0);
        }
        let b = DVector::from_fn(rows, |_, _| next());
        let mut folder = Folder::new(n);
        let mut start = 0;
        for size in [1, 2, 300, 7, 600, 590] {
            let block = a.rows(start, size).into_owned();
            folder.add(block.as_slice(), b.rows(start, size).as_slice());
            start += size;
        }
        assert_eq!(start, rows);
        let triangle = folder.finish().unwrap();
        let reduced = Reduced::new(vec![triangle], &[], &[], n, rows);
        let (r, qtb) = reduced.unpivoted();
        let information = a.tr_mul(&a);
        assert!((r.tr_mul(&r) - &information).amax() < 1e-11 * information.amax());
        let gradient = a.tr_mul(&b);
        assert!((r.tr_mul(&qtb) - &gradient).amax() < 1e-11 * gradient.amax());
    }

    // A Jacobian whose rows are all zero (every row left out) is a zero factor, not a panic.
    #[test]
    fn an_all_zero_jacobian_reduces_to_a_zero_factor() {
        let mut folder = Folder::new(3);
        folder.add(&[0.0; 12], &[1.0, 2.0, 3.0, 4.0]);
        assert!(folder.finish().is_none());
        let reduced = Reduced::new(vec![], &[], &[], 3, 4);
        assert_eq!(
            reduced.unpivoted(),
            (DMatrix::zeros(3, 3), DVector::zeros(3))
        );
        assert_eq!(reduced.max_a_t_b_scaled(1.0), Some(0.0));
    }

    #[test]
    fn simd_dot_and_axpy_kernels_match_scalar_across_lengths() {
        for n in 0..=35 {
            let v: Vec<f64> = (0..n).map(|i| (i as f64 * 0.37).sin()).collect();
            let orig: [Vec<f64>; 4] = std::array::from_fn(|col| {
                (0..n)
                    .map(|i| ((i + col * 13) as f64 * 0.53).cos())
                    .collect()
            });
            let expected_dots: [f64; 4] =
                std::array::from_fn(|col| v.iter().zip(&orig[col]).map(|(x, y)| x * y).sum());
            let got_dot = dot(&v, &orig[0]);
            assert!(
                (got_dot - expected_dots[0]).abs() < 1e-12,
                "dot mismatch at n={n}: got={got_dot} expected={}",
                expected_dots[0]
            );
            let got_dot4 = dot4(&v, &orig[0], &orig[1], &orig[2], &orig[3]);
            for col in 0..4 {
                assert!(
                    (got_dot4[col] - expected_dots[col]).abs() < 1e-12,
                    "dot4[{col}] mismatch at n={n}: got={} expected={}",
                    got_dot4[col],
                    expected_dots[col]
                );
            }

            let scales = [-1.25, 0.75, -0.5, 2.125];
            let mut single = orig[0].clone();
            axpy(&mut single, &v, scales[0]);
            for i in 0..n {
                let expected = orig[0][i] + scales[0] * v[i];
                assert!(
                    (single[i] - expected).abs() < 1e-13,
                    "axpy mismatch at n={n}, i={i}"
                );
            }

            let mut c0 = orig[0].clone();
            let mut c1 = orig[1].clone();
            let mut c2 = orig[2].clone();
            let mut c3 = orig[3].clone();
            axpy4(&v, &mut c0, &mut c1, &mut c2, &mut c3, scales);
            for (col, actual) in [&c0, &c1, &c2, &c3].into_iter().enumerate() {
                for i in 0..n {
                    let expected = orig[col][i] + scales[col] * v[i];
                    assert!(
                        (actual[i] - expected).abs() < 1e-13,
                        "axpy4[{col}] mismatch at n={n}, i={i}"
                    );
                }
            }
        }
    }
}

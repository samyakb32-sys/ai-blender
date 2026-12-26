//! The little linear algebra that is needed.

use glam::{DMat3, DVec3};

/// The inverse of a small symmetric positive matrix.
pub fn inverse<const N: usize>(mut m: [[f64; N]; N]) -> Option<[[f64; N]; N]> {
    let mut out = [[0.0; N]; N];
    for (k, row) in out.iter_mut().enumerate() {
        row[k] = 1.0;
    }
    for k in 0..N {
        let best = (k..N).max_by(|a, b| m[*a][k].abs().total_cmp(&m[*b][k].abs()))?;
        m.swap(k, best);
        out.swap(k, best);
        let p = m[k][k];
        if p.abs() < 1e-14 || !p.is_finite() {
            return None;
        }
        for v in m[k].iter_mut().chain(&mut out[k]) {
            *v /= p;
        }
        let (row, other) = (m[k], out[k]);
        for i in 0..N {
            let by = m[i][k];
            if i != k && by != 0.0 {
                for j in 0..N {
                    m[i][j] -= by * row[j];
                    out[i][j] -= by * other[j];
                }
            }
        }
    }
    Some(out)
}

/// Solves `m x = b` for a symmetric positive `m` of `n` rows, stored whole.
pub fn solve(m: &mut [f64], b: &mut [f64]) -> bool {
    let n = b.len();
    for j in 0..n {
        for i in j..n {
            let (a, c) = (&m[i * n..i * n + j], &m[j * n..j * n + j]);
            let s: f64 = a.iter().zip(c).map(|(a, b)| a * b).sum();
            m[i * n + j] -= s;
            if i == j {
                if m[i * n + i] <= 0.0 || !m[i * n + i].is_finite() {
                    return false;
                }
                m[i * n + i] = m[i * n + i].sqrt();
            } else {
                m[i * n + j] /= m[j * n + j];
            }
        }
    }
    for i in 0..n {
        let s: f64 = (0..i).map(|k| m[i * n + k] * b[k]).sum();
        b[i] = (b[i] - s) / m[i * n + i];
    }
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| m[k * n + i] * b[k]).sum();
        b[i] = (b[i] - s) / m[i * n + i];
    }
    b.iter().all(|v| v.is_finite())
}

/// The directions in which a cloud is thin, middling and wide, thin first, with how wide.
pub fn axes(m: DMat3) -> [(f64, DVec3); 3] {
    let mut a = m;
    let mut v = DMat3::IDENTITY;
    for _ in 0..40 {
        let mut off = 0.0;
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            let x = a.col(q)[p];
            off += x * x;
            if x.abs() < 1e-300 {
                continue;
            }
            let t = (a.col(q)[q] - a.col(p)[p]) / (2.0 * x);
            let t = t.signum() / (t.abs() + (t * t + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            let mut r = DMat3::IDENTITY;
            r.col_mut(p)[p] = c;
            r.col_mut(q)[q] = c;
            r.col_mut(q)[p] = s;
            r.col_mut(p)[q] = -s;
            a = r.transpose() * a * r;
            v *= r;
        }
        if off < 1e-30 {
            break;
        }
    }
    let mut out = [0, 1, 2].map(|k| (a.col(k)[k], v.col(k)));
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

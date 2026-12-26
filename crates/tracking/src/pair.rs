//! Two pictures: how the camera turned and which way it went between them. Tried from many
//! directions and improved, which also works when all that is seen is one flat wall or floor.

use crate::fit::Pose;
use crate::sums;
use glam::{DMat3, DQuat, DVec3};

/// Directions seen in both, each looking along its own camera's -Z.
pub type Ways = [(DVec3, DVec3)];

/// The turn that takes the first directions to the second ones best, and by how much (radians)
/// the usual one still misses.
pub fn turned(ways: &Ways) -> (DQuat, f64) {
    let mut q = DQuat::IDENTITY;
    let mut misses: Vec<f64> = Vec::with_capacity(ways.len());
    for round in 0..14 {
        let miss = |w: &(DVec3, DVec3)| (q * w.0 - w.1).length();
        misses.clear();
        misses.extend(ways.iter().map(miss));
        let mut sorted = misses.clone();
        sorted.sort_by(f64::total_cmp);
        let usual = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
        if round == 13 {
            return (q, usual);
        }
        // Small turns, one after another; what misses by far counts little.
        let loose = (usual * 1.5).max(1e-6);
        let (mut m, mut b) = ([[0.0; 3]; 3], [0.0; 3]);
        for ((a, to), miss) in ways.iter().zip(&misses) {
            let a = q * *a;
            let w = 1.0 / (1.0 + (miss / loose).powi(2));
            let e = a.cross(*to) * w;
            let n = a.to_array();
            for i in 0..3 {
                for j in 0..3 {
                    m[i][j] += w * (f64::from(u8::from(i == j)) - n[i] * n[j]);
                }
                b[i] += e[i];
            }
        }
        let Some(back) = sums::inverse(m) else {
            return (q, usual);
        };
        let d: [f64; 3] = std::array::from_fn(|k| (0..3).map(|j| back[k][j] * b[j]).sum());
        q = (DQuat::from_scaled_axis(DVec3::from_array(d)) * q).normalize();
    }
    (q, 0.0)
}

/// Where the second camera may be (one unit from the first, which looks along -Z), the likeliest
/// first: a flat thing leaves two answers. `loose`: how far off (radians) still counts.
pub fn apart(ways: &Ways, loose: f64) -> Vec<(Pose, f64)> {
    let (turn, _) = turned(ways);
    let cost = |turn: DQuat, way: DVec3| -> f64 {
        let r = DMat3::from_quat(turn);
        ways.iter()
            .map(|(a, b)| {
                // The plane through both eyes and what the first one sees.
                let n = way.cross(*a);
                let back = r.transpose() * *b;
                let e = back.dot(n);
                let far = n.length_squared() + way.cross(back).length_squared();
                let e = e * e / far.max(1e-12);
                (1.0 + e / (loose * loose)).ln()
            })
            .sum::<f64>()
            / ways.len().max(1) as f64
    };
    let mut all: Vec<(DQuat, DVec3, f64)> = Vec::new();
    const TRIES: usize = 36;
    for i in 0..TRIES {
        // Even over half a ball: which way round is decided later.
        let z = (i as f64 + 0.5) / TRIES as f64;
        let a = i as f64 * 2.399_963_229_728_653;
        let r = (1.0 - z * z).sqrt();
        let mut way = DVec3::new(r * a.cos(), r * a.sin(), z);
        let mut q = turn;
        let mut now = cost(q, way);
        let mut damp = 1e-3;
        for _ in 0..25 {
            let u = way.any_orthonormal_vector();
            let v = way.cross(u);
            let moved = |k: usize, by: f64| match k {
                0..3 => {
                    let w =
                        DVec3::from_array(std::array::from_fn(|j| if j == k { by } else { 0.0 }));
                    (DQuat::from_scaled_axis(w) * q, way)
                }
                3 => (q, (way + u * by).normalize()),
                _ => (q, (way + v * by).normalize()),
            };
            // Slopes of each error, by small steps.
            let errors = |q: DQuat, way: DVec3| -> Vec<f64> {
                let r = DMat3::from_quat(q);
                ways.iter()
                    .map(|(a, b)| {
                        let n = way.cross(*a);
                        let back = r.transpose() * *b;
                        let far = n.length_squared() + way.cross(back).length_squared();
                        back.dot(n) / far.max(1e-12).sqrt()
                    })
                    .collect()
            };
            let e = errors(q, way);
            const STEP: f64 = 1e-6;
            let change: [Vec<f64>; 5] = std::array::from_fn(|k| {
                let (q, way) = moved(k, STEP);
                errors(q, way)
            });
            let (mut m, mut b) = ([[0.0; 5]; 5], [0.0; 5]);
            for (i, e) in e.iter().enumerate() {
                let w = 1.0 / (loose * loose + e * e);
                let s: [f64; 5] = std::array::from_fn(|k| (change[k][i] - e) / STEP);
                for a in 0..5 {
                    for c in 0..5 {
                        m[a][c] += s[a] * s[c] * w;
                    }
                    b[a] -= s[a] * e * w;
                }
            }
            let mut better = false;
            for _ in 0..6 {
                let mut m = m;
                for (k, row) in m.iter_mut().enumerate() {
                    row[k] += damp * row[k] + 1e-9;
                }
                let Some(back) = sums::inverse(m) else {
                    break;
                };
                let d: [f64; 5] =
                    std::array::from_fn(|k| back[k].iter().zip(b).map(|(a, b)| a * b).sum());
                let nq = (DQuat::from_scaled_axis(DVec3::new(d[0], d[1], d[2])) * q).normalize();
                let nway = (way + u * d[3] + v * d[4]).normalize();
                let then = cost(nq, nway);
                if then < now {
                    better = now - then > 1e-7 * now;
                    (q, way, now) = (nq, nway, then);
                    damp = (damp * 0.2).max(1e-9);
                    break;
                }
                damp *= 10.0;
            }
            if !better {
                break;
            }
        }
        let known = all
            .iter_mut()
            .find(|(oq, oway, _)| oq.angle_between(q) < 0.01 && oway.dot(way).abs() > 0.999);
        match known {
            Some(k) if k.2 > now => *k = (q, way, now),
            Some(_) => {}
            None => all.push((q, way, now)),
        }
    }
    all.sort_by(|a, b| a.2.total_cmp(&b.2));
    all.truncate(4);
    // Things are in front of a camera, not behind it.
    all.into_iter()
        .map(|(turn, way, cost)| {
            let ahead = |way: DVec3| {
                ways.iter()
                    .filter(|(a, b)| {
                        let b = turn.inverse() * *b;
                        // Along both rays, where they come nearest.
                        let (ab, aw, bw) = (a.dot(b), a.dot(way), b.dot(way));
                        let det = 1.0 - ab * ab;
                        det > 1e-9 && aw - ab * bw > 0.0 && ab * aw - bw > 0.0
                    })
                    .count()
            };
            let way = if ahead(way) >= ahead(-way) { way } else { -way };
            (Pose { turn, eye: way }, cost)
        })
        .collect()
}

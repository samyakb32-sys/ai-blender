//! Pieces of a surface that a picture sticks to, thrown on from one side or wound round.

use glam::{DVec2, DVec3};
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Where a picture goes. All in one space, with the surface.
#[derive(Debug, Clone, Copy)]
pub struct Aim {
    /// Where its middle meets the surface.
    pub middle: DVec3,
    /// Towards the viewer, the viewer's right, and up: at right angles, of length 1.
    pub out: DVec3,
    pub right: DVec3,
    pub up: DVec3,
    pub size: DVec2,
    /// How far behind the middle it still sticks.
    pub reach: f64,
    /// Wound round the line through this point along `up`.
    pub round: Option<DVec3>,
}

/// A point of the decal: how much it has of each of three points of the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub of: [u32; 3],
    pub share: [f64; 3],
    pub uv: [f32; 2],
}

/// Sectors of a wound picture are at most this wide.
const SECTOR: f64 = TAU / 36.0;

/// What is left of a polygon where `side` is not below 0. Points are shares of a triangle.
fn cut(poly: &[DVec3], side: impl Fn(DVec3) -> f64) -> Vec<DVec3> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (s, t) = (side(*a), side(b));
        if s >= 0.0 {
            out.push(*a);
        }
        if (s > 0.0 && t < 0.0) || (s < 0.0 && t > 0.0) {
            // The same from both sides of an edge.
            let x = if (a.x, a.y, a.z) < (b.x, b.y, b.z) {
                *a + (b - *a) * (s / (s - t))
            } else {
                b + (*a - b) * (t / (t - s))
            };
            out.push(x);
        }
    }
    out
}

/// The pieces of the triangles that `aim` reaches and that face it. `hidden` tells whether
/// something stands between a point and the viewer in a direction.
pub fn stick(
    points: &[DVec3],
    triangles: &[[u32; 3]],
    aim: &Aim,
    hidden: impl Fn(DVec3, DVec3) -> bool,
) -> (Vec<Spot>, Vec<Vec<u32>>) {
    let half = aim.size / 2.0;
    let grain = aim.size.min_element() * 1e-6;
    let mut spots: Vec<Spot> = Vec::new();
    let mut faces: Vec<Vec<u32>> = Vec::new();
    let mut known: HashMap<[i64; 5], u32> = HashMap::new();
    // From, to and middle of each sector as angles from `out` to `right`.
    let sectors: Vec<(f64, f64)> = match aim.round {
        None => vec![(0.0, 0.0)],
        Some(line) => {
            let d = aim.middle - line;
            let r = DVec2::new(d.dot(aim.out), d.dot(aim.right)).length();
            let angle = (aim.size.x / r).min(TAU);
            let n = (angle / SECTOR).ceil().max(1.0);
            let step = angle / n;
            (0..n as usize)
                .map(|i| -angle / 2.0 + step * i as f64)
                .map(|a| (a, a + step))
                .collect()
        }
    };
    let whole = sectors[sectors.len() - 1].1 - sectors[0].0;
    for t in triangles {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let normal = (b - a).cross(c - a).normalize_or_zero();
        if normal == DVec3::ZERO {
            continue;
        }
        let at = |s: DVec3| a * s.x + b * s.y + c * s.z;
        let high = |s: DVec3| (at(s) - aim.middle).dot(aim.up);
        let start = [DVec3::X, DVec3::Y, DVec3::Z];
        if start.iter().all(|s| high(*s) > half.y) || start.iter().all(|s| high(*s) < -half.y) {
            continue;
        }
        let band = cut(&start, |s| high(s) + half.y);
        let band = cut(&band, |s| half.y - high(s));
        for &(from, to) in &sectors {
            if band.len() < 3 {
                break;
            }
            let mid = (from + to) / 2.0;
            // In a plane across `up`: along `out`, along `right`.
            let flat = |s: DVec3, o: DVec3| {
                let d = at(s) - o;
                DVec2::new(d.dot(aim.out), d.dot(aim.right))
            };
            let (piece, view) = match aim.round {
                None => {
                    let right = |s| flat(s, aim.middle).y;
                    let near = |s| flat(s, aim.middle).x + aim.reach;
                    let p = cut(&band, |s| right(s) + half.x);
                    let p = cut(&p, |s| half.x - right(s));
                    (cut(&p, near), aim.out)
                }
                Some(line) => {
                    let (u, v) = (DVec2::from_angle(from), DVec2::from_angle(to));
                    let p = cut(&band, |s| u.perp_dot(flat(s, line)));
                    let p = cut(&p, |s| flat(s, line).perp_dot(v));
                    (p, aim.out * mid.cos() + aim.right * mid.sin())
                }
            };
            if piece.len() < 3 || normal.dot(view) < 0.08 {
                continue;
            }
            let middle = piece.iter().map(|s| at(*s)).sum::<DVec3>() / piece.len() as f64;
            if hidden(middle, view) {
                continue;
            }
            let mut face: Vec<u32> = Vec::with_capacity(piece.len());
            for s in piece {
                let u = match aim.round {
                    None => flat(s, aim.middle).y / aim.size.x + 0.5,
                    Some(line) => {
                        let d = DVec2::from_angle(-mid).rotate(flat(s, line));
                        (mid + d.y.atan2(d.x) - sectors[0].0) / whole
                    }
                };
                let uv = DVec2::new(u, 0.5 - high(s) / aim.size.y).clamp(DVec2::ZERO, DVec2::ONE);
                let p = at(s) / grain;
                let key = [p.x, p.y, p.z, uv.x * 1e4, uv.y * 1e4].map(|v| v.round() as i64);
                let i = *known.entry(key).or_insert_with(|| {
                    spots.push(Spot {
                        of: *t,
                        share: s.to_array(),
                        uv: uv.as_vec2().to_array(),
                    });
                    spots.len() as u32 - 1
                });
                if !face.contains(&i) {
                    face.push(i);
                }
            }
            if face.len() >= 3 {
                faces.push(face);
            }
        }
    }
    (spots, faces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mesh;

    fn area(m: &Mesh, aim: &Aim, hidden: impl Fn(DVec3, DVec3) -> bool) -> (f64, Vec<Spot>) {
        let m = crate::modify::triangulated(m);
        let points: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from_array(*p)).collect();
        let triangles: Vec<[u32; 3]> = m
            .faces
            .iter()
            .map(|f| [f.indices[0], f.indices[1], f.indices[2]])
            .collect();
        let (spots, faces) = stick(&points, &triangles, aim, hidden);
        let at = |i: u32| {
            let s = &spots[i as usize];
            (0..3)
                .map(|k| points[s.of[k] as usize] * s.share[k])
                .sum::<DVec3>()
        };
        let sum = faces
            .iter()
            .flat_map(|f| {
                let fan = f[1..].windows(2);
                fan.map(|w| (at(w[0]) - at(f[0])).cross(at(w[1]) - at(f[0])).length() / 2.0)
            })
            .sum();
        (sum, spots)
    }

    #[test]
    fn a_picture_is_as_large_as_asked_and_only_on_what_is_seen() {
        let aim = Aim {
            middle: DVec3::new(0.1, 0.0, 0.5),
            out: DVec3::Z,
            right: DVec3::X,
            up: DVec3::Y,
            size: DVec2::new(0.4, 0.2),
            reach: 5.0,
            round: None,
        };
        let cube = Mesh::cuboid([1.0; 3]);
        let (a, spots) = area(&cube, &aim, |_, _| false);
        assert!((a - 0.08).abs() < 1e-9, "{a}");
        assert!(spots.iter().any(|s| s.uv[0] < 1e-6 && s.uv[1] > 1.0 - 1e-6));
        // Half of it hangs over the edge.
        let over = Aim {
            middle: DVec3::new(0.5, 0.0, 0.5),
            ..aim
        };
        assert!((area(&cube, &over, |_, _| false).0 - 0.04).abs() < 1e-9);
        assert_eq!(area(&cube, &aim, |_, _| true).0, 0.0);
    }

    #[test]
    fn a_label_goes_round() {
        let can = Mesh::cylinder(0.5, 2.0, 72);
        for (wide, want) in [(1.0, 1.0), (TAU * 0.5, TAU * 0.5), (9.0, TAU * 0.5)] {
            let aim = Aim {
                middle: DVec3::new(0.0, 0.0, 0.5),
                out: DVec3::Z,
                right: DVec3::X,
                up: DVec3::Y,
                size: DVec2::new(wide, 0.5),
                reach: 1.0,
                round: Some(DVec3::ZERO),
            };
            let (a, spots) = area(&can, &aim, |_, _| false);
            assert!((a / (want * 0.5) - 1.0).abs() < 0.003, "{wide}: {a}");
            let ends = spots.iter().map(|s| s.uv[0]);
            assert!(ends.clone().fold(1.0, f32::min) < 1e-3 && ends.fold(0.0, f32::max) > 0.999);
        }
    }
}

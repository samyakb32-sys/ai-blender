//! Simple solids that stand in for a mesh in a game: few, rounded out, with few corners.

use crate::shape::{closed, Form, Part};
use glam::{DVec2, DVec3};
use rapier3d_f64::parry::shape::ConvexPolyhedron;
use rapier3d_f64::parry::transformation::vhacd::{VHACDParameters, VHACD};
use rapier3d_f64::prelude as r;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Solid {
    Box,
    /// One, as if wrapped tightly.
    Hull,
    /// Several where one would fill too much.
    Pieces,
}

/// Points and triangles, seen from outside counter-clockwise.
pub type Shape = (Vec<DVec3>, Vec<[u32; 3]>);

/// Corners a solid has at most: engines want few.
const CORNERS: usize = 32;
/// Solids a mesh gets at most.
const MOST: usize = 16;

fn volume((points, triangles): &Shape) -> f64 {
    let at = |i: u32| points[i as usize];
    let one = |t: &[u32; 3]| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0;
    triangles.iter().map(one).sum::<f64>().abs()
}

pub fn solids(points: &[DVec3], triangles: &[[u32; 3]], how: Solid) -> Vec<Shape> {
    if points.is_empty() {
        return Vec::new();
    }
    if how == Solid::Box {
        return vec![block(points)];
    }
    let one = || hull(points).unwrap_or_else(|| block(points));
    let apart = parts(points, triangles);
    if how == Solid::Hull || apart.is_empty() {
        return vec![one()];
    }
    // A thing put together of many parts is taken as a whole; of few, each by itself.
    let mut out: Vec<Shape> = if apart.len() > SEVERAL {
        pieces(points, triangles)
    } else {
        apart.iter().flat_map(|(p, t)| pieces(p, t)).collect()
    };
    join_up(&mut out);
    if out.is_empty() {
        vec![one()]
    } else {
        out
    }
}

/// Most parts looked at one by one.
const SEVERAL: usize = 60;

/// What hangs together by edges, corners at the same place counting as one.
fn parts(points: &[DVec3], triangles: &[[u32; 3]]) -> Vec<Shape> {
    fn top(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    let mut first: HashMap<[u64; 3], u32> = HashMap::new();
    let same: Vec<u32> = (0u32..)
        .zip(points)
        .map(|(i, p)| {
            let key = p.to_array().map(|v| (v + 0.0).to_bits());
            *first.entry(key).or_insert(i)
        })
        .collect();
    let triangles: Vec<[u32; 3]> = triangles
        .iter()
        .map(|t| t.map(|i| same[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0])
        .collect();
    let mut group: Vec<usize> = (0..triangles.len()).collect();
    let mut edges: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let other = *edges.entry((a.min(b), a.max(b))).or_insert(i);
            let (a, b) = (top(&mut group, i), top(&mut group, other));
            group[a] = b;
        }
    }
    let mut out: Vec<Shape> = Vec::new();
    let mut place: HashMap<usize, usize> = HashMap::new();
    let mut new: HashMap<(usize, u32), u32> = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        let k = *place.entry(top(&mut group, i)).or_insert_with(|| {
            out.push((Vec::new(), Vec::new()));
            out.len() - 1
        });
        let (corners, faces) = &mut out[k];
        faces.push(t.map(|i| {
            *new.entry((k, i)).or_insert_with(|| {
                corners.push(points[i as usize]);
                corners.len() as u32 - 1
            })
        }));
    }
    out
}

/// Flat on two sides with straight edges between them, such as a wall with windows: its front in
/// as few pieces without inward corners as come easily, each as thick as the plate. None for
/// anything else, or if there are too many.
fn plate(points: &[DVec3], triangles: &[[u32; 3]]) -> Option<Vec<Shape>> {
    let (lo, hi) = span(points);
    let near = (hi - lo).max_element() * 1e-6;
    let axis = (0..3).find(|&k| {
        let mut all = points.iter().map(|p| p[k]);
        all.all(|v| v - lo[k] < near || hi[k] - v < near)
    })?;
    let front = |i: &u32| hi[axis] - points[*i as usize][axis] < near;
    let flat = |i: u32| {
        let p = points[i as usize];
        DVec2::new(p[(axis + 1) % 3], p[(axis + 2) % 3])
    };
    let mut parts: Vec<Vec<u32>> = triangles
        .iter()
        .filter(|t| t.iter().all(front))
        .map(|t| t.to_vec())
        .collect();
    if parts.len() > 2000 {
        return None;
    }
    // Two that share an edge become one, as long as that has no inward corner.
    let convex = |p: &[u32]| {
        let n = p.len();
        (0..n).all(|i| {
            let [a, b, c] = [0, 1, 2].map(|k| flat(p[(i + k) % n]));
            let (u, v) = (b - a, c - b);
            u.perp_dot(v) >= -1e-9 * u.length() * v.length()
        })
    };
    let mut edges: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, p) in parts.iter().enumerate() {
        edges.extend((0..p.len()).map(|k| ((p[k], p[(k + 1) % p.len()]), i)));
    }
    for i in 0..parts.len() {
        let mut k = 0;
        while k < parts[i].len() {
            let (p, n) = (&parts[i], parts[i].len());
            let (a, b) = (p[k], p[(k + 1) % n]);
            k += 1;
            let Some(&j) = edges.get(&(b, a)).filter(|j| **j != i) else {
                continue;
            };
            let other = &parts[j];
            let Some(at) = other.iter().position(|v| *v == a) else {
                continue;
            };
            // From b round this one to a, then on round the other one, short of b.
            let mut both: Vec<u32> = (0..n).map(|s| p[(k + s) % n]).collect();
            both.extend((1..other.len() - 1).map(|s| other[(at + s) % other.len()]));
            if convex(&both) {
                parts[j].clear();
                edges.extend((0..both.len()).map(|k| ((both[k], both[(k + 1) % both.len()]), i)));
                parts[i] = both;
                k = 0;
            }
        }
    }
    parts.retain(|p| !p.is_empty());
    if parts.is_empty() || parts.len() > SEVERAL {
        return None;
    }
    let solid = |p: &Vec<u32>| {
        let side = |z: f64| {
            p.iter().map(move |i| {
                let mut q = points[*i as usize];
                q[axis] = z;
                q
            })
        };
        hull(&side(lo[axis]).chain(side(hi[axis])).collect::<Vec<_>>())
    };
    parts.iter().map(solid).collect()
}

/// Whether a closed mesh in one piece has a hole right through it.
fn pierced(triangles: &[[u32; 3]]) -> bool {
    let (mut corners, mut edges) = (HashSet::new(), HashSet::new());
    for t in triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            corners.insert(a);
            edges.insert((a.min(b), a.max(b)));
        }
    }
    corners.len() + triangles.len() < edges.len() + 2
}

fn pieces(points: &[DVec3], triangles: &[[u32; 3]]) -> Vec<Shape> {
    let Some(one) = hull(points) else {
        return vec![block(points)];
    };
    let part = Part {
        points: Arc::new(points.to_vec()),
        triangles: Arc::new(triangles.to_vec()),
        form: Form::Auto,
    };
    let solid = (points.to_vec(), triangles.to_vec());
    // A closed mesh that fills its hull needs no pieces, unless one sees through it somewhere:
    // a window is a small part of a wall.
    let fills = if pierced(triangles) { 0.995 } else { 0.9 };
    if closed(&part) && volume(&solid) > volume(&one) * fills {
        return vec![one];
    }
    if let Some(all) = plate(points, triangles).filter(|_| closed(&part)) {
        return all;
    }
    let settings = VHACDParameters {
        max_convex_hulls: MOST as u32,
        ..Default::default()
    };
    let at: Vec<r::Vector> = points
        .iter()
        .map(|p| r::Vector::new(p.x, p.y, p.z))
        .collect();
    let out: Vec<Shape> = VHACD::decompose(&settings, &at, triangles, true)
        .compute_exact_convex_hulls(&at, triangles)
        .into_iter()
        .filter_map(|(corners, _)| {
            let corners: Vec<DVec3> = corners.iter().map(|p| DVec3::new(p.x, p.y, p.z)).collect();
            hull(&corners)
        })
        .collect();
    if out.is_empty() {
        vec![one]
    } else {
        out
    }
}

/// Joins what fills least when joined: until there are few enough, and where it costs nothing.
fn join_up(all: &mut Vec<Shape>) {
    let (lo, hi) = all
        .iter()
        .map(|s| span(&s.0))
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), (c, d)| {
            (a.min(c), b.max(d))
        });
    let size = hi - lo;
    let little = size
        .element_product()
        .max(size.max_element().powi(3) * 1e-3)
        * 1e-4;
    let both = |a: &Shape, b: &Shape| {
        let s = hull(&[a.0.as_slice(), &b.0].concat())?;
        let more = volume(&s) - volume(a) - volume(b);
        Some((more, s))
    };
    let mut costs: HashMap<(usize, usize), (f64, Shape)> = HashMap::new();
    // Names stay with a shape while others go.
    let mut live: Vec<(usize, Shape)> = std::mem::take(all).into_iter().enumerate().collect();
    let mut next = live.len();
    for i in 0..live.len() {
        for j in i + 1..live.len() {
            if let Some(c) = both(&live[i].1, &live[j].1) {
                costs.insert((i, j), c);
            }
        }
    }
    while live.len() > 1 {
        let best = costs
            .iter()
            .min_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(a.0.cmp(b.0)));
        let Some((&(a, b), (more, _))) = best else {
            break;
        };
        if *more > little && live.len() <= MOST {
            break;
        }
        let made = costs.remove(&(a, b)).map(|c| c.1);
        costs.retain(|k, _| ![k.0, k.1].iter().any(|i| *i == a || *i == b));
        live.retain(|l| l.0 != a && l.0 != b);
        let Some(made) = made else { break };
        for (i, other) in &live {
            if let Some(c) = both(other, &made) {
                costs.insert((*i, next), c);
            }
        }
        live.push((next, made));
        next += 1;
    }
    all.extend(live.into_iter().map(|l| l.1));
}

/// A hull around the points that are farthest in some directions, None if they lie flat.
fn hull(points: &[DVec3]) -> Option<Shape> {
    let (lo, hi) = span(points);
    let size = hi - lo;
    if size.min_element() <= size.max_element() * 1e-4 {
        return None;
    }
    let all = || points.iter().map(|p| r::Vector::new(p.x, p.y, p.z));
    let mut whole = ConvexPolyhedron::from_convex_hull(&all().collect::<Vec<_>>())?;
    if whole.points().len() > CORNERS {
        // The corners of the box it fills most, then spread evenly.
        let turn = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        let spread = CORNERS - 8;
        let even = (0..spread).map(|k| {
            let y = 1.0 - 2.0 * (k as f64 + 0.5) / spread as f64;
            let (s, c) = (turn * k as f64).sin_cos();
            r::Vector::new(c * (1.0 - y * y).sqrt(), y, s * (1.0 - y * y).sqrt())
        });
        let sign = |n: u32| if n & 1 == 0 { -1.0 } else { 1.0 };
        let corners = (0..8u32).map(|k| r::Vector::new(sign(k), sign(k >> 1), sign(k >> 2)));
        let most = whole.points();
        let mut picked: Vec<usize> = corners
            .chain(even)
            .filter_map(|d| {
                // As wide as it is long in every direction, so flat things keep their edges.
                let d = r::Vector::new(d.x / size.x, d.y / size.y, d.z / size.z);
                (0..most.len()).max_by(|a, b| most[*a].dot(d).total_cmp(&most[*b].dot(d)))
            })
            .collect();
        picked.sort_unstable();
        picked.dedup();
        let few: Vec<r::Vector> = picked.into_iter().map(|i| most[i]).collect();
        whole = ConvexPolyhedron::from_convex_hull(&few)?;
    }
    let (points, triangles) = whole.to_trimesh();
    let points = points.iter().map(|p| DVec3::new(p.x, p.y, p.z)).collect();
    Some((points, triangles))
}

fn span(points: &[DVec3]) -> (DVec3, DVec3) {
    let start = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    points
        .iter()
        .fold(start, |(a, b), p| (a.min(*p), b.max(*p)))
}

/// The box around it; flat things get a little body.
fn block(points: &[DVec3]) -> Shape {
    let (lo, hi) = span(points);
    let (mid, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
    let half = half.max(DVec3::splat((half.max_element() * 0.005).max(1e-6)));
    let at = |k: u32| {
        let one = |bit: u32| if k >> bit & 1 == 0 { -1.0 } else { 1.0 };
        mid + half * DVec3::new(one(0), one(1), one(2))
    };
    let sides = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let cut = |q: [u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]];
    (
        (0..8).map(at).collect(),
        sides.into_iter().flat_map(cut).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outward(s: &Shape) -> f64 {
        let at = |i: u32| s.0[i as usize];
        let one = |t: &[u32; 3]| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0;
        s.1.iter().map(one).sum()
    }

    #[test]
    fn a_box_is_one_box_and_a_corner_is_pieces() {
        let b = block(&[DVec3::ZERO, DVec3::new(1.0, 2.0, 3.0)]);
        assert!((outward(&b) - 6.0).abs() < 1e-9);
        let same = solids(&b.0, &b.1, Solid::Pieces);
        assert_eq!(same.len(), 1);
        assert!((outward(&same[0]) - 6.0).abs() < 1e-6);
        // Two boxes that stand in an L.
        let other = block(&[DVec3::new(1.0, 0.0, 0.0), DVec3::new(4.0, 0.3, 3.0)]);
        let n = b.0.len() as u32;
        let points = [b.0.clone(), other.0].concat();
        let more = other.1.iter().map(|t| t.map(|i| i + n));
        let triangles: Vec<[u32; 3]> = b.1.iter().copied().chain(more).collect();
        let pieces = solids(&points, &triangles, Solid::Pieces);
        assert!((2..=16).contains(&pieces.len()), "{}", pieces.len());
        let fills: f64 = pieces.iter().map(outward).sum();
        assert!((8.0..11.0).contains(&fills), "{fills}");
        assert!(outward(&solids(&points, &triangles, Solid::Hull)[0]) > 13.0);
    }

    #[test]
    fn parts_get_a_solid_each_and_many_are_joined() {
        // A top on four legs.
        let at =
            |lo: [f64; 3], hi: [f64; 3]| block(&[DVec3::from_array(lo), DVec3::from_array(hi)]);
        let mut all = vec![at([0.0, 0.7, 0.0], [1.6, 0.75, 0.9])];
        for (x, z) in [(0.0, 0.0), (1.5, 0.0), (0.0, 0.8), (1.5, 0.8)] {
            all.push(at([x, 0.0, z], [x + 0.1, 0.7, z + 0.1]));
        }
        let one = |all: &[Shape]| {
            let (mut points, mut triangles) = (Vec::new(), Vec::new());
            for (p, t) in all {
                let n = points.len() as u32;
                points.extend(p);
                triangles.extend(t.iter().map(|t| t.map(|i| i + n)));
            }
            solids(&points, &triangles, Solid::Pieces)
        };
        let table = one(&all);
        assert_eq!(table.len(), 5);
        let fills: f64 = table.iter().map(outward).sum();
        assert!((fills - 0.1).abs() < 1e-9, "{fills}");
        // A fence of 40 boards.
        let fence: Vec<Shape> = (0..40)
            .map(|k| {
                at(
                    [f64::from(k) * 0.12, 0.0, 0.0],
                    [f64::from(k) * 0.12 + 0.1, 1.0, 0.02],
                )
            })
            .collect();
        let fence = one(&fence);
        assert!(fence.len() <= MOST);
        assert!(fence.iter().map(outward).sum::<f64>() < 0.1);
    }

    #[test]
    fn a_window_stays_open() {
        // A wall 4 m wide and 2.5 m high with an opening of 1 x 0.8 m.
        let outer = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.5], [0.0, 2.5]];
        let inner = [[1.5, 1.0], [2.5, 1.0], [2.5, 1.8], [1.5, 1.8]];
        let mut points = Vec::new();
        for z in [0.0, 0.1] {
            points.extend(
                outer
                    .iter()
                    .chain(&inner)
                    .map(|p| DVec3::new(p[0], p[1], z)),
            );
        }
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        let mut quad = |a: u32, b: u32, c: u32, d: u32| {
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        };
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            quad(i + 8, j + 8, j + 12, i + 12);
            quad(j, i, i + 4, j + 4);
            quad(i, j, j + 8, i + 8);
            quad(j + 4, i + 4, i + 12, j + 12);
        }
        let all = solids(&points, &triangles, Solid::Pieces);
        assert!((3..=8).contains(&all.len()), "{}", all.len());
        let fills: f64 = all.iter().map(outward).sum();
        assert!((fills - 0.92).abs() < 1e-9, "{fills}");
        // Nothing in the way through the middle of it.
        let middle = DVec3::new(2.0, 1.4, 0.05);
        for (p, t) in &all {
            let inside = t.iter().all(|t| {
                let [a, b, c] = t.map(|i| p[i as usize]);
                (b - a).cross(c - a).dot(middle - a) < 0.0
            });
            assert!(!inside);
        }
    }

    #[test]
    fn round_things_get_few_corners_and_sheets_a_little_body() {
        let ball: Vec<DVec3> = (0..2000)
            .map(|k| {
                let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / 2000.0;
                let (s, c) = (2.4 * f64::from(k)).sin_cos();
                DVec3::new(c * (1.0 - y * y).sqrt(), y, s * (1.0 - y * y).sqrt())
            })
            .collect();
        let s = &solids(&ball, &[], Solid::Hull)[0];
        assert!(s.0.len() <= CORNERS && outward(s) > 3.3, "{}", outward(s));
        let flat = [DVec3::ZERO, DVec3::X, DVec3::Z, DVec3::new(1.0, 0.0, 1.0)];
        let s = &solids(&flat, &[[0, 1, 2], [1, 3, 2]], Solid::Pieces)[0];
        assert!(outward(s) > 0.0 && s.0.iter().all(|p| p.y.abs() < 0.01));
    }
}

//! Which simple solid stands in for a mesh when things collide.

use crate::hull::Hull;
use glam::DVec3;
use rapier3d_f64::parry::transformation::vhacd::{VHACDParameters, VHACD};
use rapier3d_f64::prelude as r;
use std::collections::HashMap;
use std::sync::Arc;

/// How a mesh is simplified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Form {
    /// Ball, box or hull where that is what it is, else several hulls together.
    Auto,
    Box,
    Sphere,
    /// The mesh as if wrapped tightly: hollows are filled.
    Hull,
}

/// A mesh fixed to a body, in the body's own space.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub points: Arc<Vec<DVec3>>,
    pub triangles: Arc<Vec<[u32; 3]>>,
    pub form: Form,
}

pub fn extent(points: &[DVec3]) -> f64 {
    let (lo, hi) = bounds(points);
    (hi - lo).max_element()
}

pub fn size(parts: &[Part]) -> f64 {
    let all = parts.iter().filter(|p| !p.points.is_empty());
    let (lo, hi) = all.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
        let (a, b) = bounds(&p.points);
        (lo.min(a), hi.max(b))
    });
    (hi - lo).max_element()
}

fn bounds(points: &[DVec3]) -> (DVec3, DVec3) {
    points
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        })
}

fn v(p: DVec3) -> r::Vector {
    r::Vector::new(p.x, p.y, p.z)
}

fn volume(p: &Part) -> f64 {
    let at = |i: u32| p.points[i as usize];
    p.triangles
        .iter()
        .map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0)
        .sum()
}

/// Whether every edge is used once each way: a solid.
pub fn closed(p: &Part) -> bool {
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    for t in p.triangles.iter() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    edges.values().all(|n| *n == 0)
}

/// Shapes already made: copies of one mesh share theirs.
#[derive(Default)]
pub struct Cache(HashMap<(usize, usize, Form, bool), Option<r::SharedShape>>);

impl Cache {
    /// The collider of a part. One that can fall is always solid.
    pub fn collider(&mut self, p: &Part, free: bool) -> Option<r::SharedShape> {
        let key = (
            Arc::as_ptr(&p.points) as usize,
            Arc::as_ptr(&p.triangles) as usize,
            p.form,
            free,
        );
        self.0.entry(key).or_insert_with(|| make(p, free)).clone()
    }
}

fn block(lo: DVec3, hi: DVec3) -> r::SharedShape {
    // Sheets get a little body, never more than a millimetre: what stands on a wide one would be
    // inside it.
    let half = (hi - lo) / 2.0;
    let least = (half.max_element() * 2e-3).clamp(1e-9, 5e-4);
    let half = half.max(DVec3::splat(least));
    let shape = r::SharedShape::cuboid(half.x, half.y, half.z);
    let mid = (lo + hi) / 2.0;
    if mid.length() <= half.max_element() * 1e-9 {
        return shape;
    }
    r::SharedShape::compound(vec![(r::Pose::from_translation(v(mid)), shape)])
}

/// A hull, through at most a few hundred of the points.
fn hull(points: &[DVec3]) -> Option<r::SharedShape> {
    const MOST: usize = 300;
    let mut picked: Vec<usize> = if points.len() <= MOST {
        (0..points.len()).collect()
    } else {
        // The farthest point in each of many directions spread evenly over a sphere.
        let turn = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        (0..MOST)
            .map(|k| {
                let y = 1.0 - 2.0 * (k as f64 + 0.5) / MOST as f64;
                let (s, c) = (turn * k as f64).sin_cos();
                let d = DVec3::new(c, 0.0, s) * (1.0 - y * y).sqrt() + DVec3::Y * y;
                let far = |i: &usize| points[*i].dot(d);
                (0..points.len())
                    .max_by(|a, b| far(a).total_cmp(&far(b)))
                    .unwrap_or(0)
            })
            .collect()
    };
    picked.sort_unstable();
    picked.dedup();
    let points: Vec<r::Vector> = picked.into_iter().map(|i| v(points[i])).collect();
    Some(r::SharedShape::new(Hull::new(&points)?))
}

fn make(p: &Part, free: bool) -> Option<r::SharedShape> {
    if p.points.len() < 3 || p.triangles.is_empty() {
        return None;
    }
    let (lo, hi) = bounds(&p.points);
    let (mid, span) = ((lo + hi) / 2.0, hi - lo);
    let radii = || p.points.iter().map(|q| (*q - mid).length());
    let ball = || {
        let shape = r::SharedShape::ball(radii().fold(0.0, f64::max));
        if mid.length() <= span.max_element() * 1e-9 {
            shape
        } else {
            r::SharedShape::compound(vec![(r::Pose::from_translation(v(mid)), shape)])
        }
    };
    match p.form {
        Form::Box => return Some(block(lo, hi)),
        Form::Sphere => return Some(ball()),
        Form::Hull => return Some(hull(&p.points).unwrap_or_else(|| block(lo, hi))),
        Form::Auto => {}
    }
    let flat = span.min_element() <= span.max_element() * 1e-6;
    let whole = !flat && closed(p);
    let solid = if whole { volume(p).abs() } else { 0.0 };
    if whole {
        let (least, most) = radii().fold((f64::MAX, 0.0f64), |(a, b), r| (a.min(r), b.max(r)));
        // A disc's points lie on a sphere too: it must also be as full as one.
        let round = most.powi(3) * std::f64::consts::PI * 4.0 / 3.0;
        if least > most * 0.995 && solid > round * 0.9 {
            return Some(ball());
        }
        if solid > span.element_product() * (1.0 - 1e-9) {
            return Some(block(lo, hi));
        }
    }
    if !flat {
        let wrapped = hull(&p.points);
        let room = wrapped.as_ref().map(|h| h.mass_properties(1.0).mass());
        if whole && room.is_some_and(|v| solid > v * 0.97) {
            return wrapped;
        }
    }
    let points: Vec<r::Vector> = p.points.iter().map(|q| v(*q)).collect();
    if !free {
        // As it is: things rest in its hollows and on its slopes.
        let flags = if whole {
            r::TriMeshFlags::ORIENTED | r::TriMeshFlags::FIX_INTERNAL_EDGES
        } else {
            r::TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED
        } | r::TriMeshFlags::DELETE_DEGENERATE_TRIANGLES;
        return r::SharedShape::trimesh_with_flags(points, p.triangles.to_vec(), flags).ok();
    }
    if flat {
        return Some(block(lo, hi));
    }
    if whole {
        let settings = VHACDParameters {
            max_convex_hulls: 32,
            ..Default::default()
        };
        let pieces = VHACD::decompose(&settings, &points, &p.triangles, true);
        let pieces: Vec<_> = pieces
            .compute_exact_convex_hulls(&points, &p.triangles)
            .into_iter()
            .filter_map(|(corners, _)| Hull::new(&corners))
            .map(|h| (r::Pose::IDENTITY, r::SharedShape::new(h)))
            .collect();
        if !pieces.is_empty() {
            return Some(r::SharedShape::compound(pieces));
        }
    }
    Some(hull(&p.points).unwrap_or_else(|| block(lo, hi)))
}

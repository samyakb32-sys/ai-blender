//! Solids as engineers' programs want them: few faces that are true planes, cylinders, cones,
//! balls and rings, with edges that are true lines, circles and ellipses.
//!
//! Meshes have only flat faces. But what was round shows: flat strips that lean by equal steps
//! all touch one cylinder or cone, and bands of those that lean by equal steps all touch one
//! ball or ring. That holds wherever the shape came from, also after holes are cut. What is not
//! round stays as its flat faces.

use crate::{modify, Mesh};
use glam::{DMat3, DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

const NONE: usize = usize::MAX;
/// No corner sharper than this is taken for the step of something round.
const STEP: f64 = 30.2 * std::f64::consts::PI / 180.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Surface {
    /// A point and the normal.
    Plane {
        at: DVec3,
        n: DVec3,
    },
    Cylinder {
        at: DVec3,
        axis: DVec3,
        r: f64,
    },
    /// The tip, where it opens to, and the angle between axis and side.
    Cone {
        tip: DVec3,
        axis: DVec3,
        half: f64,
    },
    Sphere {
        at: DVec3,
        axis: DVec3,
        r: f64,
    },
    /// `big` from the middle to that of the tube, `r` of the tube.
    Torus {
        at: DVec3,
        axis: DVec3,
        big: f64,
        r: f64,
    },
}

/// What lies along and across an axis.
fn split(p: DVec3, at: DVec3, axis: DVec3) -> (f64, DVec3, f64) {
    let q = p - at;
    let h = q.dot(axis);
    let out = q - axis * h;
    let r = out.length();
    (h, if r > 0.0 { out / r } else { DVec3::ZERO }, r)
}

impl Surface {
    /// How far outside a point is, and which way that grows.
    pub fn off(&self, p: DVec3) -> (f64, DVec3) {
        match *self {
            Surface::Plane { at, n } => (n.dot(p - at), n),
            Surface::Cylinder { at, axis, r } => {
                let (_, out, far) = split(p, at, axis);
                (far - r, out)
            }
            Surface::Cone { tip, axis, half } => {
                let (h, out, far) = split(p, tip, axis);
                let (s, c) = half.sin_cos();
                (far * c - h * s, out * c - axis * s)
            }
            Surface::Sphere { at, r, .. } => {
                let q = p - at;
                (q.length() - r, q.normalize_or_zero())
            }
            Surface::Torus { at, axis, big, r } => {
                let (h, out, far) = split(p, at, axis);
                let q = out * (far - big) + axis * h;
                (q.length() - r, q.normalize_or_zero())
            }
        }
    }

    pub fn is_flat(&self) -> bool {
        matches!(self, Surface::Plane { .. })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    Line,
    /// Runs around `axis` by the right hand.
    Circle {
        at: DVec3,
        axis: DVec3,
        r: f64,
    },
    /// The longer half axis as it points, and the shorter; runs from the one to the other.
    Ellipse {
        at: DVec3,
        long: DVec3,
        short: DVec3,
    },
    /// Cubic pieces: points, and where each goes, with the length between them as the measure.
    Spline {
        points: Vec<(DVec3, DVec3)>,
    },
}

#[derive(Debug, Clone)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub curve: Curve,
    /// Points along it, first and last included.
    pub points: Vec<DVec3>,
    /// The corners of the mesh it came from.
    pub rough: Vec<DVec3>,
    /// The faces on its two sides; the second is missing at the rim of an open sheet.
    pub faces: [Option<usize>; 2],
}

#[derive(Debug, Clone)]
pub struct Face {
    pub surface: Surface,
    /// Outside is where the surface has its inside: the wall of a hole.
    pub hollow: bool,
    /// Edges around it, and whether each runs as the loop does; outside to the left.
    pub loops: Vec<Vec<(usize, bool)>>,
    /// What the triangles of it had as their label.
    pub label: u32,
    /// The triangles it came from.
    pub triangles: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Shell {
    pub faces: Vec<usize>,
    pub closed: bool,
    /// Below zero for a hollow inside another body.
    pub volume: f64,
    pub bounds: [DVec3; 2],
}

#[derive(Debug, Clone, Default)]
pub struct Brep {
    pub vertices: Vec<DVec3>,
    pub edges: Vec<Edge>,
    pub faces: Vec<Face>,
    pub shells: Vec<Shell>,
    /// The mesh it came from, which the faces number, as they face.
    pub corners: Vec<DVec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// A flat piece of the mesh.
struct Flat {
    n: DVec3,
    /// `n` times a point on it.
    d: f64,
    near: Vec<usize>,
    points: Vec<u32>,
    area: f64,
}

/// Strips around one axis.
#[derive(Clone)]
struct Band {
    axis: DVec3,
    at: DVec3,
    /// Lean of the strips, and how far their planes are from `at`, as they face.
    lean: f64,
    far: f64,
    /// The angle from one to the next, seen along the axis.
    turn: f64,
    flats: Vec<usize>,
}

struct Net {
    points: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    /// The half edge on the other side of each, three to a triangle.
    twin: Vec<usize>,
    tol: f64,
}

fn next(h: usize) -> usize {
    if h % 3 == 2 {
        h - 2
    } else {
        h + 1
    }
}

impl Net {
    fn start(&self, h: usize) -> u32 {
        self.tris[h / 3][h % 3]
    }
    fn at(&self, i: u32) -> DVec3 {
        self.points[i as usize]
    }
    /// Twice the area, along the normal.
    fn up(&self, t: usize) -> DVec3 {
        let [a, b, c] = self.tris[t].map(|i| self.at(i));
        (b - a).cross(c - a)
    }
}

/// The mesh as a solid. `label` tells faces apart that must not become one, as by material:
/// one for each face of the mesh. None where more than two faces meet at an edge.
pub fn of(mesh: &Mesh, label: impl Fn(usize) -> u32) -> Option<Brep> {
    let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
    for p in &mesh.positions {
        let p = DVec3::from_array(*p);
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let size = (hi - lo).max_element();
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let mut mesh = modify::weld(mesh, size * 1e-9);
    if !mesh.topology().closed_manifold {
        let looser = modify::weld(&mesh, size * 1e-7);
        if looser.topology().closed_manifold {
            mesh = looser;
        }
    }
    let draw = mesh.to_draw_mesh();
    let mut tris = Vec::new();
    let mut labels = Vec::new();
    let mut wound = Vec::new();
    for (k, t) in draw.indices.chunks_exact(3).enumerate() {
        let t = [t[0], t[1], t[2]].map(|i| draw.source_vertex[i as usize]);
        if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
            tris.push(t);
            let face = draw.triangle_face[k] as usize;
            labels.push(label(face));
            wound.push(mesh.faces[face].tag.as_deref() == Some("thread"));
        }
    }
    let mut found: HashMap<(u32, u32), usize> = HashMap::with_capacity(tris.len() * 3);
    for (k, t) in tris.iter().enumerate() {
        for i in 0..3 {
            if found.insert((t[i], t[(i + 1) % 3]), k * 3 + i).is_some() {
                return None;
            }
        }
    }
    let twin = (0..tris.len() * 3)
        .map(|h| {
            let t = tris[h / 3];
            let back = (t[(h % 3 + 1) % 3], t[h % 3]);
            found.get(&back).copied().unwrap_or(NONE)
        })
        .collect();
    let net = Net {
        points: mesh
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect(),
        tris,
        twin,
        tol: size * 1e-7,
    };
    let (flats, flat_of) = flats(&net, &labels);
    let mut surfaces: Vec<Surface> = (flats.iter())
        .map(|f| Surface::Plane {
            at: f.n * f.d,
            n: f.n,
        })
        .collect();
    // The face each flat piece belongs to: its own, or that of something round.
    let mut owner: Vec<usize> = (0..flats.len()).collect();
    // Ridges of a screw look like short pieces of a cylinder, which they are not.
    let mut kept = vec![false; flats.len()];
    (flat_of.iter().zip(&wound)).for_each(|(k, w)| kept[*k] |= w);
    for (s, members) in round(&net, &flats) {
        if members.iter().any(|k| kept[*k]) {
            continue;
        }
        let (one, two): (Vec<usize>, Vec<usize>) = whole(&net, &flats, &flat_of, &s, members);
        for m in [one, two] {
            if !m.is_empty() {
                let k = surfaces.len();
                surfaces.push(s);
                m.iter().for_each(|f| owner[*f] = k);
            }
        }
    }
    let mut points = net.points.clone();
    // What does not meet its neighbours as it should goes back to its flat pieces.
    for _ in 0..8 {
        let of: Vec<usize> = flat_of.iter().map(|f| owner[*f]).collect();
        points.clone_from(&net.points);
        let bad = settle(&net, &of, &surfaces, &mut points);
        let bad = match bad.is_empty() {
            true => match build(&net, &of, &surfaces, &points, &labels) {
                Ok(b) => return Some(b),
                Err(bad) => bad,
            },
            false => bad,
        };
        for (k, o) in owner.iter_mut().enumerate() {
            if bad.contains(o) {
                *o = k;
            }
        }
    }
    let of: Vec<usize> = flat_of;
    build(&net, &of, &surfaces, &net.points, &labels).ok()
}

fn flats(net: &Net, labels: &[u32]) -> (Vec<Flat>, Vec<usize>) {
    let ups: Vec<DVec3> = (0..net.tris.len()).map(|t| net.up(t)).collect();
    let mut order: Vec<usize> = (0..net.tris.len()).collect();
    order.sort_by(|a, b| {
        ups[*b]
            .length_squared()
            .total_cmp(&ups[*a].length_squared())
            .then(a.cmp(b))
    });
    let thin = |t: usize| {
        let p = net.tris[t].map(|i| net.at(i));
        let long = (p[0] - p[1])
            .length()
            .max((p[1] - p[2]).length())
            .max((p[2] - p[0]).length());
        ups[t].length() <= long * net.tol * 2.0
    };
    let mut of = vec![NONE; net.tris.len()];
    let mut out: Vec<Flat> = Vec::new();
    for seed in order {
        if of[seed] != NONE {
            continue;
        }
        let k = out.len();
        let n = ups[seed].normalize_or_zero();
        let d = n.dot(net.at(net.tris[seed][0]));
        let (mut sum, mut stack) = (DVec3::ZERO, vec![seed]);
        of[seed] = k;
        while let Some(t) = stack.pop() {
            sum += ups[t];
            for h in t * 3..t * 3 + 3 {
                let w = net.twin[h];
                if w == NONE || of[w / 3] != NONE || labels[w / 3] != labels[seed] {
                    continue;
                }
                let o = w / 3;
                let far = net.tris[o]
                    .iter()
                    .any(|i| (n.dot(net.at(*i)) - d).abs() > net.tol);
                if !far && (thin(o) || ups[o].normalize_or_zero().dot(n) > 0.999_9) {
                    of[o] = k;
                    stack.push(o);
                }
            }
        }
        let n = if sum.length_squared() > 0.0 {
            sum.normalize()
        } else {
            n
        };
        out.push(Flat {
            n,
            d: 0.0,
            near: Vec::new(),
            points: Vec::new(),
            area: sum.length() / 2.0,
        });
    }
    let mut near: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); out.len()];
    let mut points: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); out.len()];
    for (t, k) in of.iter().enumerate() {
        points[*k].extend(net.tris[t]);
        for h in t * 3..t * 3 + 3 {
            let w = net.twin[h];
            if w != NONE && of[w / 3] != *k && labels[w / 3] == labels[t] {
                near[*k].insert(of[w / 3]);
            }
        }
    }
    for ((f, near), points) in out.iter_mut().zip(near).zip(points) {
        f.near = near.into_iter().collect();
        f.points = points.into_iter().collect();
        let sum: f64 = f.points.iter().map(|i| f.n.dot(net.at(*i))).sum();
        f.d = sum / f.points.len() as f64;
    }
    (out, of)
}

/// The angle between two directions, right also where it is tiny.
fn angle(a: DVec3, b: DVec3) -> f64 {
    a.cross(b).length().atan2(a.dot(b))
}

/// Strips that lean by equal steps and touch one cone, from the middle one of three.
fn band(net: &Net, flats: &[Flat], free: &[bool], a: usize, b: usize, c: usize) -> Option<Band> {
    let [fa, fb, fc] = [a, b, c].map(|k| &flats[k]);
    let (ab, bc) = (fa.n - fb.n, fb.n - fc.n);
    let axis = ab.cross(bc);
    let size = ab.length() * bc.length();
    if axis.length() < size * 1e-3 || size == 0.0 {
        return None;
    }
    let axis = axis.normalize();
    let mid = net.at(fb.points[0]);
    let m = DMat3::from_cols(ab, bc, axis).transpose();
    if m.determinant().abs() < 1e-14 {
        return None;
    }
    let at = m.inverse() * DVec3::new(fa.d - fb.d, fb.d - fc.d, axis.dot(mid));
    let lean = fb.n.dot(axis);
    let flat = (1.0 - lean * lean).max(0.0).sqrt();
    let far = fb.d - fb.n.dot(at);
    if flat < 0.02 || far.abs() < net.tol * 20.0 || !at.is_finite() {
        return None;
    }
    let side = |k: usize| (flats[k].n - axis * flats[k].n.dot(axis)).normalize_or_zero();
    let turn = angle(side(a), side(b));
    if !(0.001..=STEP).contains(&turn) || (angle(side(b), side(c)) - turn).abs() > 1e-5 {
        return None;
    }
    let band = Band {
        axis,
        at,
        lean,
        far,
        turn,
        flats: Vec::new(),
    };
    let slack = net.tol * 5.0;
    let fits = |k: usize| {
        let f = &flats[k];
        (f.n.dot(axis) - lean).abs() < 2e-6
            && (f.d - f.n.dot(at) - far).abs() < slack
            && f.points.iter().all(|i| {
                let (h, _, r) = split(net.at(*i), at, axis);
                r <= band.reach(h) + slack
            })
    };
    if ![a, b, c].into_iter().all(fits) {
        return None;
    }
    let mut seen = BTreeSet::from([b]);
    let mut stack = vec![b];
    while let Some(k) = stack.pop() {
        for o in &flats[k].near {
            let step = || angle(side(k), side(*o));
            // The same plane again beyond a cut is a step of nothing.
            if free[*o] && !seen.contains(o) && fits(*o) {
                let s = step();
                if (s - turn).abs() < 1e-5 || s < 1e-5 {
                    seen.insert(*o);
                    stack.push(*o);
                }
            }
        }
    }
    // A wide side with a narrow strip beyond each of its edges touches a circle as well, far too
    // big: what is round has strips of one width, all but those that a cut made narrower.
    let whole = |k: &&usize| {
        let (out, over) = (side(**k), axis.cross(side(**k)));
        let (lo, hi) = (flats[**k].points.iter())
            .map(|i| split(net.at(*i), at, axis))
            .filter(|(_, _, r)| *r > slack)
            .map(|(_, d, _)| {
                let d = d * far.signum();
                d.dot(over).atan2(d.dot(out))
            })
            .fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        hi - lo > turn * 0.98
    };
    if seen.iter().filter(whole).count() < 3 {
        return None;
    }
    let flats = seen.into_iter().collect();
    Some(Band { flats, ..band })
}

impl Band {
    fn flat(&self) -> f64 {
        (1.0 - self.lean * self.lean).sqrt()
    }
    /// How far the corners of the strips are from the axis at a height.
    fn reach(&self, h: f64) -> f64 {
        ((self.far - self.lean * h) / self.flat()).abs() / (self.turn / 2.0).cos()
    }
    fn hollow(&self) -> bool {
        self.far < 0.0
    }
    fn surface(&self) -> Surface {
        let turn = (self.turn / 2.0).cos();
        let side = if self.hollow() { -1.0 } else { 1.0 };
        // The distance from the axis is `r + k h`.
        let (r, k) = (
            side * self.far / self.flat() / turn,
            -side * self.lean / self.flat() / turn,
        );
        if k.abs() < 1e-6 {
            return Surface::Cylinder {
                at: self.at,
                axis: self.axis,
                r,
            };
        }
        Surface::Cone {
            tip: self.at - self.axis * (r / k),
            axis: self.axis * k.signum(),
            half: k.abs().atan(),
        }
    }
}

/// Everything round, with the flat pieces it is made of.
fn round(net: &Net, flats: &[Flat]) -> Vec<(Surface, Vec<usize>)> {
    let mut free = vec![true; flats.len()];
    let mut bands: Vec<Band> = Vec::new();
    for b in 0..flats.len() {
        if !free[b] || flats[b].near.len() > 400 {
            continue;
        }
        // Neighbours that lean by the same angle to two sides.
        let mut near: Vec<(f64, usize)> = (flats[b].near.iter())
            .filter(|k| free[**k])
            .map(|k| (angle(flats[*k].n, flats[b].n), *k))
            .filter(|(s, _)| (0.001..=STEP).contains(s))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut best: Option<Band> = None;
        let mut tried = 0;
        for (i, (s, a)) in near.iter().enumerate() {
            for (t, c) in &near[i + 1..] {
                if t - s > 1e-5 || tried > 40 {
                    break;
                }
                // Not the same strip on both sides, as beside a cut.
                if angle(flats[*a].n, flats[*c].n) < s * 0.5 {
                    continue;
                }
                let known = |g: &Band| g.flats.contains(a) && g.flats.contains(c);
                if best.as_ref().is_some_and(known) {
                    continue;
                }
                tried += 1;
                let Some(g) = band(net, flats, &free, *a, b, *c) else {
                    continue;
                };
                let area = |g: &Band| g.flats.iter().map(|k| flats[*k].area).sum::<f64>();
                let better = best.as_ref().is_none_or(|o| {
                    g.flats.len() > o.flats.len()
                        || (g.flats.len() == o.flats.len() && area(&g) > area(o) * 1.001)
                });
                if better {
                    best = Some(g);
                }
            }
        }
        if let Some(g) = best {
            if g.flats.len() as f64 * g.turn > 0.5 {
                g.flats.iter().for_each(|k| free[*k] = false);
                bands.push(g);
            }
        }
    }
    let mut out = stacks(net, flats, &mut free, &mut bands);
    out.extend(bands.into_iter().map(|b| (b.surface(), b.flats)));
    out.extend(balls(net, flats, &mut free));
    out
}

/// Bands around one axis that lean by equal steps: balls and rings.
fn stacks(
    net: &Net,
    flats: &[Flat],
    free: &mut [bool],
    bands: &mut Vec<Band>,
) -> Vec<(Surface, Vec<usize>)> {
    let mut of = vec![NONE; flats.len()];
    for (k, b) in bands.iter().enumerate() {
        b.flats.iter().for_each(|f| of[*f] = k);
    }
    // Flat rings at the top of a tube belong to it: numbered behind the bands.
    let count = bands.len();
    let near: Vec<Vec<usize>> = (bands.iter())
        .map(|b| {
            let all: BTreeSet<usize> = (b.flats.iter())
                .flat_map(|f| &flats[*f].near)
                .filter_map(|f| match (of[*f], free[*f]) {
                    (NONE, true) => Some(count + f),
                    (NONE, false) => None,
                    (k, _) => Some(k),
                })
                .collect();
            all.into_iter().collect()
        })
        .collect();
    let slack = net.tol * 20.0;
    // The line that a band is from the side: its normal and how far out, seen along `axis`.
    let line = |k: usize, axis: DVec3, at: DVec3| -> Option<(DVec2, f64)> {
        if k >= count {
            let f = &flats[k - count];
            let s = f.n.dot(axis);
            return (s.abs() > 1.0 - 1e-10).then(|| {
                (
                    DVec2::new(0.0, s.signum()),
                    (f.d - f.n.dot(at)) * s.signum() * s,
                )
            });
        }
        let b = &bands[k];
        if b.axis.cross(axis).length() > 1e-5 || split(b.at, at, axis).2 > slack {
            return None;
        }
        let s = b.axis.dot(axis).signum();
        let turn = (b.turn / 2.0).cos();
        let side = if b.hollow() { -1.0 } else { 1.0 };
        // Outside along the axis as is, away from it a little less, as corners stand out.
        let n = DVec2::new(side * b.flat() * turn, b.lean * s);
        let here = (b.at - at).dot(axis);
        let long = n.length();
        Some((n / long, (b.far + b.lean * s * here) / long))
    };
    let lean = |a: DVec2, b: DVec2| a.perp_dot(b).atan2(a.dot(b));
    let mut used = vec![false; count + flats.len()];
    let mut out = Vec::new();
    for b in 0..count {
        if used[b] {
            continue;
        }
        let (axis, at) = (bands[b].axis, bands[b].at);
        let Some((nb, db)) = line(b, axis, at) else {
            continue;
        };
        let lines: Vec<(usize, DVec2, f64)> = (near[b].iter())
            .filter(|k| !used[**k])
            .filter_map(|k| line(*k, axis, at).map(|l| (*k, l.0, l.1)))
            .collect();
        let mut best: Option<(Surface, Vec<usize>)> = None;
        for (i, (_, na, da)) in lines.iter().enumerate() {
            for (_, nc, dc) in &lines[i + 1..] {
                let step = lean(*na, nb);
                let differ = (lean(nb, *nc) - step).abs();
                if !(0.001..=STEP).contains(&step.abs()) || differ > step.abs() * 0.01 {
                    continue;
                }
                let (u, v) = (*na - nb, nb - *nc);
                let det = u.perp_dot(v);
                let (p, q) = (da - db, db - dc);
                let mid = DVec2::new(p * v.y - q * u.y, u.x * q - v.x * p) / det;
                let far = db - nb.dot(mid);
                let r = far.abs() / (step / 2.0).cos();
                if !r.is_finite() || r < slack || mid.x < -slack {
                    continue;
                }
                let shape = |mid: DVec2, r: f64| match mid.x < slack {
                    true => Surface::Sphere {
                        at: at + axis * mid.y,
                        axis,
                        r,
                    },
                    false => Surface::Torus {
                        at: at + axis * mid.y,
                        axis,
                        big: mid.x,
                        r,
                    },
                };
                let s = shape(mid, r);
                // Rounded rims of round things are a hair off, as their sides were flat strips.
                let loose = (r * 0.005).min(net.tol * 2e3).max(slack);
                let mut exact = differ < 1e-5;
                let fits = |k: usize| -> Option<DVec2> {
                    let (n, d) = line(k, axis, at)?;
                    let ours: &[usize] = match k < count {
                        true => &bands[k].flats,
                        false => &[k - count],
                    };
                    let inside = |f: &usize| {
                        let mut p = flats[*f].points.iter();
                        p.all(|i| s.off(net.at(*i)).0 <= loose)
                    };
                    ((d - n.dot(mid) - far).abs() < loose && ours.iter().all(inside)).then_some(n)
                };
                if fits(b).is_none() {
                    continue;
                }
                let mut seen = BTreeMap::from([(b, nb)]);
                let mut queue = VecDeque::from([b]);
                let mut ends: Vec<(DVec2, f64)> = Vec::new();
                while let Some(k) = queue.pop_front() {
                    let here = seen[&k];
                    let around: Vec<usize> = match k < count {
                        true => near[k].clone(),
                        false => (flats[k - count].near.iter())
                            .map(|f| of[*f])
                            .filter(|f| *f != NONE)
                            .collect(),
                    };
                    for o in around {
                        if used[o] || seen.contains_key(&o) {
                            continue;
                        }
                        let Some((n, d)) = line(o, axis, at) else {
                            continue;
                        };
                        let by = lean(here, n).abs();
                        if (by / step.abs() - 0.5).abs() < 0.1 {
                            ends.push((n, d));
                        } else if fits(o).is_some()
                            && ((by - step.abs()).abs() < step.abs() * 0.01 || by < 1e-5)
                        {
                            exact &= by < 1e-5 || (by - step.abs()).abs() < 1e-5;
                            exact &= (d - n.dot(mid) - far).abs() < slack;
                            seen.insert(o, n);
                            queue.push_back(o);
                        }
                    }
                }
                let s = match (exact, ends.as_slice()) {
                    (true, _) => s,
                    // Made to touch what it lies between.
                    (false, [(n, d), (m, e)]) if n.perp_dot(*m).abs() > 0.05 => {
                        let side = far.signum();
                        let deep = |(n, d): &(DVec2, f64)| {
                            let all = seen.keys().filter(|k| **k < count);
                            let points = all.flat_map(|k| &bands[*k].flats);
                            points
                                .flat_map(|f| &flats[*f].points)
                                .map(|i| {
                                    let (h, _, far) = split(net.at(*i), at, axis);
                                    (d - n.dot(DVec2::new(far, h))).abs()
                                })
                                .fold(0.0, f64::max)
                        };
                        let r = match n.dot(*m).abs() < 1e-6 {
                            true => deep(&ends[0]).min(deep(&ends[1])),
                            false => r,
                        };
                        let (p, q) = (d - side * r, e - side * r);
                        let det = n.perp_dot(*m);
                        let mid = DVec2::new(p * m.y - q * n.y, n.x * q - m.x * p) / det;
                        shape(mid, r)
                    }
                    _ => continue,
                };
                if seen.len() >= 3 && best.as_ref().is_none_or(|o| seen.len() > o.1.len()) {
                    best = Some((s, seen.into_keys().collect()));
                }
            }
        }
        if let Some((s, ks)) = best {
            let mut all = Vec::new();
            for k in ks {
                used[k] = true;
                match k < count {
                    true => all.extend(&bands[k].flats),
                    false => {
                        free[k - count] = false;
                        all.push(k - count);
                    }
                }
            }
            out.push((s, all));
        }
    }
    let mut k = 0;
    bands.retain(|_| {
        k += 1;
        !used[k - 1]
    });
    out
}

/// Balls that are not made of bands: all corners are equally far from one point.
fn balls(net: &Net, flats: &[Flat], free: &mut [bool]) -> Vec<(Surface, Vec<usize>)> {
    let mut out = Vec::new();
    for b in 0..flats.len() {
        if !free[b] {
            continue;
        }
        let soft =
            |k: usize, o: usize| free[o] && (0.001..0.7).contains(&angle(flats[k].n, flats[o].n));
        let around: Vec<usize> = (flats[b].near.iter().copied())
            .filter(|o| soft(b, *o))
            .collect();
        if around.len() < 3 || around.len() > 12 {
            continue;
        }
        let points: BTreeSet<u32> = (around.iter().chain([&b]))
            .flat_map(|k| flats[*k].points.iter().copied())
            .collect();
        let points: Vec<DVec3> = points.into_iter().map(|i| net.at(i)).collect();
        let mid = points.iter().sum::<DVec3>() / points.len() as f64;
        // |p|² = 2 c p + k, with the middle taken out.
        let (mut m, mut v, mut mean) = (DMat3::ZERO, DVec3::ZERO, 0.0);
        for p in &points {
            mean += (*p - mid).length_squared() / points.len() as f64;
        }
        for p in &points {
            let q = *p - mid;
            m += DMat3::from_cols(q * q.x, q * q.y, q * q.z) * 2.0;
            v += q * (q.length_squared() - mean);
        }
        let wide = mean.sqrt();
        if m.determinant().abs() < (wide.powi(2) * points.len() as f64).powi(3) * 1e-9 {
            continue;
        }
        let c = m.inverse() * v;
        let at = mid + c;
        let r = (mean + c.length_squared()).sqrt();
        let slack = net.tol * 20.0;
        let on = |k: usize| {
            let mut p = flats[k].points.iter();
            p.all(|i| ((net.at(*i) - at).length() - r).abs() < slack)
        };
        if !r.is_finite() || !on(b) || !around.iter().all(|k| on(*k)) {
            continue;
        }
        let out_there = |k: usize| (net.at(flats[k].points[0]) - at).dot(flats[k].n) > 0.0;
        let side = out_there(b);
        let mut seen = BTreeSet::from([b]);
        let mut stack = vec![b];
        while let Some(k) = stack.pop() {
            for o in &flats[k].near {
                if !seen.contains(o) && soft(k, *o) && on(*o) && out_there(*o) == side {
                    seen.insert(*o);
                    stack.push(*o);
                }
            }
        }
        if seen.len() >= 6 {
            seen.iter().for_each(|k| free[*k] = false);
            let axis = DVec3::Y;
            out.push((Surface::Sphere { at, axis, r }, seen.into_iter().collect()));
        }
    }
    out
}

/// A ball or ring without any rim in two halves: programs want an edge somewhere.
fn whole(
    net: &Net,
    flats: &[Flat],
    flat_of: &[usize],
    s: &Surface,
    members: Vec<usize>,
) -> (Vec<usize>, Vec<usize>) {
    let (at, axis) = match *s {
        Surface::Sphere { at, axis, .. } | Surface::Torus { at, axis, .. } => (at, axis),
        _ => return (members, Vec::new()),
    };
    let own: BTreeSet<usize> = members.iter().copied().collect();
    let rim = (flat_of.iter().enumerate())
        .filter(|(_, k)| own.contains(k))
        .any(|(t, _)| {
            (t * 3..t * 3 + 3)
                .any(|h| net.twin[h] == NONE || !own.contains(&flat_of[net.twin[h] / 3]))
        });
    if rim {
        return (members, Vec::new());
    }
    members.into_iter().partition(|k| {
        let p = &flats[*k].points;
        let mid = p.iter().map(|i| net.at(*i)).sum::<DVec3>() / p.len() as f64;
        (mid - at).dot(axis) > -net.tol
    })
}

/// Moves a point onto all of them at once, as near as it goes.
fn onto(p: DVec3, surfaces: &[Surface]) -> (DVec3, f64) {
    let worst = |p: DVec3| {
        surfaces
            .iter()
            .map(|s| s.off(p).0.abs())
            .fold(0.0, f64::max)
    };
    let (mut best, mut low) = (p, worst(p));
    let mut at = p;
    for _ in 0..30 {
        let (mut m, mut v) = (DMat3::IDENTITY * 1e-10, DVec3::ZERO);
        for s in surfaces {
            let (off, n) = s.off(at);
            m += DMat3::from_cols(n * n.x, n * n.y, n * n.z);
            v -= n * off;
        }
        let step = m.inverse() * v;
        if !step.is_finite() {
            break;
        }
        at += step;
        let now = worst(at);
        if now < low {
            (best, low) = (at, now);
        }
        if step.length_squared() < 1e-30 {
            break;
        }
    }
    (best, low)
}

/// Puts the corners where the true surfaces meet. The faces that cannot be had together.
fn settle(net: &Net, of: &[usize], surfaces: &[Surface], points: &mut [DVec3]) -> BTreeSet<usize> {
    let mut meets: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (t, k) in of.iter().enumerate() {
        for i in net.tris[t] {
            let m = &mut meets[i as usize];
            if !m.contains(k) {
                m.push(*k);
            }
        }
    }
    let mut bad = BTreeSet::new();
    for (p, m) in points.iter_mut().zip(&meets) {
        if m.len() < 2 || m.iter().all(|k| surfaces[*k].is_flat()) {
            continue;
        }
        let all: Vec<Surface> = m.iter().map(|k| surfaces[*k]).collect();
        let (q, off) = onto(*p, &all);
        if off > net.tol * 20.0 {
            bad.extend(m.iter().filter(|k| !surfaces[**k].is_flat()));
        }
        *p = q;
    }
    bad
}

fn build(
    net: &Net,
    of: &[usize],
    surfaces: &[Surface],
    points: &[DVec3],
    labels: &[u32],
) -> Result<Brep, BTreeSet<usize>> {
    let side = |h: usize| match net.twin[h] {
        NONE => NONE,
        w => of[w / 3],
    };
    let rim = |h: usize| side(h) != of[h / 3];
    let halves = net.tris.len() * 3;
    let mut ends = vec![0u32; points.len()];
    for h in (0..halves).filter(|h| rim(*h)) {
        // Both halves count for an edge inside, one for the rim of a sheet.
        let n = if net.twin[h] == NONE { 2 } else { 1 };
        ends[net.start(h) as usize] += n;
        ends[net.start(next(h)) as usize] += n;
    }
    let corner = |v: u32| ends[v as usize] != 4;
    let follow = |h: usize| {
        let mut n = next(h);
        while !rim(n) {
            n = next(net.twin[n]);
        }
        n
    };
    let mut out = Brep::default();
    let mut number: BTreeMap<u32, usize> = BTreeMap::new();
    let mut part_of = vec![(NONE, false); halves];
    let mut bad = BTreeSet::new();
    let mut add = |chain: &[usize], out: &mut Brep, part_of: &mut [(usize, bool)]| {
        let k = out.edges.len();
        for h in chain {
            part_of[*h] = (k, true);
            if net.twin[*h] != NONE {
                part_of[net.twin[*h]] = (k, false);
            }
        }
        let ids: Vec<u32> = (chain.iter().map(|h| net.start(*h)))
            .chain([net.start(next(chain[chain.len() - 1]))])
            .collect();
        let mut id = |v: u32| {
            *number.entry(v).or_insert_with(|| {
                out.vertices.push(points[v as usize]);
                out.vertices.len() - 1
            })
        };
        let (from, to) = (id(ids[0]), id(ids[ids.len() - 1]));
        let (one, two) = (of[chain[0] / 3], side(chain[0]));
        let mut two_sides = vec![surfaces[one]];
        if two != NONE {
            two_sides.push(surfaces[two]);
        }
        let at: Vec<DVec3> = ids.iter().map(|v| points[*v as usize]).collect();
        let rough: Vec<DVec3> = ids.iter().map(|v| net.at(*v)).collect();
        match curve(&at, &two_sides, net.tol) {
            Some((curve, points)) => out.edges.push(Edge {
                from,
                to,
                curve,
                points,
                rough,
                faces: [Some(one), (two != NONE).then_some(two)],
            }),
            None => {
                bad.extend([one, two].iter().filter(|k| **k != NONE));
                out.edges.push(Edge {
                    from,
                    to,
                    curve: Curve::Line,
                    points: at,
                    rough,
                    faces: [Some(one), None],
                });
            }
        }
    };
    for pass in 0..2 {
        for h in (0..halves).filter(|h| rim(*h)) {
            if part_of[h].0 != NONE || (pass == 0 && !corner(net.start(h))) {
                continue;
            }
            let mut chain = vec![h];
            loop {
                let n = follow(chain[chain.len() - 1]);
                if corner(net.start(n)) || n == h || part_of[n].0 != NONE {
                    break;
                }
                chain.push(n);
            }
            add(&chain, &mut out, &mut part_of);
        }
    }
    bad.retain(|k: &usize| !surfaces[*k].is_flat());
    if !bad.is_empty() {
        return Err(bad);
    }

    let mut seen = vec![false; halves];
    let mut number: BTreeMap<usize, usize> = BTreeMap::new();
    for (t, k) in of.iter().enumerate() {
        let f = *number.entry(*k).or_insert_with(|| {
            out.faces.push(Face {
                surface: surfaces[*k],
                hollow: false,
                loops: Vec::new(),
                label: labels[t],
                triangles: Vec::new(),
            });
            out.faces.len() - 1
        });
        out.faces[f].triangles.push(t);
    }
    for h in 0..halves {
        if seen[h] || !rim(h) {
            continue;
        }
        let mut around: Vec<(usize, bool)> = Vec::new();
        let mut at = h;
        while !seen[at] {
            seen[at] = true;
            let p = part_of[at];
            if around.last() != Some(&p) {
                around.push(p);
            }
            at = follow(at);
        }
        // It may have begun in the middle of an edge.
        if around.len() > 1 && around.first() == around.last() {
            around.pop();
        }
        out.faces[number[&of[h / 3]]].loops.push(around);
    }
    for e in &mut out.edges {
        e.faces = e.faces.map(|f| f.map(|k| number[&k]));
    }
    for f in &mut out.faces {
        let mut sum = 0.0;
        for t in &f.triangles {
            let mid = net.tris[*t].iter().map(|i| net.at(*i)).sum::<DVec3>() / 3.0;
            sum += f.surface.off(mid).1.dot(net.up(*t));
        }
        f.hollow = sum < 0.0;
    }
    shells(net, of, &number, &mut out);
    out.corners.clone_from(&net.points);
    out.triangles.clone_from(&net.tris);
    Ok(out)
}

fn shells(net: &Net, of: &[usize], number: &BTreeMap<usize, usize>, out: &mut Brep) {
    let mut seen = vec![false; net.tris.len()];
    for t in 0..net.tris.len() {
        if seen[t] {
            continue;
        }
        let (mut faces, mut closed, mut volume) = (BTreeSet::new(), true, 0.0);
        let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
        let origin = net.at(net.tris[t][0]);
        let mut stack = vec![t];
        seen[t] = true;
        while let Some(t) = stack.pop() {
            faces.insert(number[&of[t]]);
            let [a, b, c] = net.tris[t].map(|i| net.at(i));
            volume += (a - origin).dot((b - origin).cross(c - origin)) / 6.0;
            for p in [a, b, c] {
                (lo, hi) = (lo.min(p), hi.max(p));
            }
            for h in t * 3..t * 3 + 3 {
                match net.twin[h] {
                    NONE => closed = false,
                    w if !seen[w / 3] => {
                        seen[w / 3] = true;
                        stack.push(w / 3);
                    }
                    _ => {}
                }
            }
        }
        out.shells.push(Shell {
            faces: faces.into_iter().collect(),
            closed,
            volume,
            bounds: [lo, hi],
        });
    }
}

/// The curve through corners where surfaces meet, and points on it.
fn curve(at: &[DVec3], sides: &[Surface], tol: f64) -> Option<(Curve, Vec<DVec3>)> {
    let (first, last) = (at[0], at[at.len() - 1]);
    let slack = tol * 20.0;
    if sides.iter().all(Surface::is_flat) {
        // Two planes meet in a line; a rim may turn, but then each turn is a corner of its own.
        return Some((Curve::Line, at.to_vec()));
    }
    let mut points = vec![first];
    for w in at.windows(2) {
        let long = (w[1] - w[0]).length();
        for k in 1..4 {
            let p = w[0].lerp(w[1], f64::from(k) / 4.0);
            let (q, off) = onto(p, sides);
            if off > slack || (q - p).length() > long * 0.3 + slack {
                return None;
            }
            points.push(q);
        }
        points.push(w[1]);
    }
    let closed = (first - last).length() <= tol;
    if !closed {
        let d = (last - first).normalize_or_zero();
        let off = |p: &DVec3| {
            let q = *p - first;
            (q - d * q.dot(d)).length()
        };
        if points.iter().all(|p| off(p) < slack) {
            return Some((Curve::Line, points));
        }
    }
    if let Some(c) = circle(&points, slack) {
        return Some((c, points));
    }
    if let Some(c) = ellipse(&points, sides, slack) {
        return Some((c, points));
    }
    let n = points.len();
    let way = |k: usize| {
        let (a, b) = match closed {
            true => (
                points[(k + n - 2) % (n - 1)],
                points[if k + 1 >= n { 1 } else { k + 1 }],
            ),
            false => (points[k.saturating_sub(1)], points[(k + 1).min(n - 1)]),
        };
        let chord = (b - a).normalize_or_zero();
        let true_way = match sides {
            [a, b] => {
                let c = a.off(points[k]).1.cross(b.off(points[k]).1);
                if c.length() > 0.05 {
                    c.normalize()
                } else {
                    chord
                }
            }
            _ => chord,
        };
        true_way * if true_way.dot(chord) < 0.0 { -1.0 } else { 1.0 }
    };
    let pieces = (0..n).map(|k| (points[k], way(k))).collect();
    Some((Curve::Spline { points: pieces }, points))
}

fn circle(points: &[DVec3], slack: f64) -> Option<Curve> {
    let n = points.len();
    let (a, b, c) = (points[0], points[n / 3], points[2 * n / 3]);
    let (u, v) = (b - a, c - a);
    let up = u.cross(v);
    if up.length() < u.length() * v.length() * 1e-5 {
        return None;
    }
    let mid = a
        + (up.cross(u) * v.length_squared() + v.cross(up) * u.length_squared())
            / (2.0 * up.length_squared());
    let axis = up.normalize();
    let r = (a - mid).length();
    let on = |p: &DVec3| {
        let (h, _, far) = split(*p, mid, axis);
        h.abs() < slack && (far - r).abs() < slack
    };
    if !points.iter().all(on) {
        return None;
    }
    let turn: f64 = (points.windows(2))
        .map(|w| (w[0] - mid).cross(w[1] - mid).dot(axis))
        .sum();
    Some(Curve::Circle {
        at: mid,
        axis: axis * turn.signum(),
        r,
    })
}

fn ellipse(points: &[DVec3], sides: &[Surface], slack: f64) -> Option<Curve> {
    let (n, p, at, axis, r) = match *sides {
        [Surface::Plane { at: p, n }, Surface::Cylinder { at, axis, r }]
        | [Surface::Cylinder { at, axis, r }, Surface::Plane { at: p, n }] => (n, p, at, axis, r),
        _ => return None,
    };
    let steep = n.dot(axis);
    if steep.abs() < 1e-3 {
        return None;
    }
    let mid = at + axis * (n.dot(p - at) / steep);
    let short = axis.cross(n).normalize_or_zero() * r;
    let long = short.normalize_or_zero().cross(n) * (r / steep.abs());
    if short == DVec3::ZERO {
        return None;
    }
    let on = |p: &DVec3| {
        let q = *p - mid;
        let (x, y) = (
            q.dot(long) / long.length_squared(),
            q.dot(short) / short.length_squared(),
        );
        q.dot(n).abs() < slack && ((x * x + y * y).sqrt() - 1.0).abs() * r < slack * 2.0
    };
    if !points.iter().all(on) {
        return None;
    }
    let up = long.cross(short);
    let turn: f64 = (points.windows(2))
        .map(|w| (w[0] - mid).cross(w[1] - mid).dot(up))
        .sum();
    Some(Curve::Ellipse {
        at: mid,
        long,
        short: short * turn.signum(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(b: &Brep) -> [usize; 5] {
        let mut n = [0; 5];
        for f in &b.faces {
            n[match f.surface {
                Surface::Plane { .. } => 0,
                Surface::Cylinder { .. } => 1,
                Surface::Cone { .. } => 2,
                Surface::Sphere { .. } => 3,
                Surface::Torus { .. } => 4,
            }] += 1;
        }
        n
    }

    fn one(m: &Mesh) -> Brep {
        let b = of(m, |_| 0).unwrap();
        assert_eq!(b.shells.len(), 1);
        assert!(b.shells[0].closed);
        // Every edge lies on both of its faces, and is used once each way.
        for e in &b.edges {
            for f in e.faces.iter().flatten() {
                for p in &e.points {
                    let off = b.faces[*f].surface.off(*p).0.abs();
                    assert!(off < 1e-6, "{off} from {:?}", b.faces[*f].surface);
                }
            }
        }
        b
    }

    #[test]
    fn plain_bodies_become_their_surfaces() {
        assert_eq!(kinds(&one(&Mesh::cylinder(1.0, 2.0, 32))), [2, 1, 0, 0, 0]);
        assert_eq!(kinds(&one(&Mesh::uv_sphere(1.0, 48, 24))), [0, 0, 0, 2, 0]);
        let ring = kinds(&one(&Mesh::torus(1.0, 0.25, 48, 24)));
        assert_eq!(ring[..4], [0; 4], "{ring:?}");
        assert!(ring[4] >= 2);
    }

    #[test]
    fn eight_sides_stay_flat() {
        // Nobody means a stop sign to be round.
        assert_eq!(kinds(&one(&Mesh::cylinder(1.0, 2.0, 8))), [10, 0, 0, 0, 0]);
    }

    #[test]
    fn flat_sides_between_rounded_corners_stay_flat() {
        for (steps, round) in [(2, 0), (3, 4), (6, 4)] {
            let mut ring = Vec::new();
            for (k, (x, z)) in [(4.0, 2.0), (-4.0, 2.0), (-4.0, -2.0), (4.0, -2.0)]
                .into_iter()
                .enumerate()
            {
                for i in 0..=steps {
                    let a = (k as f64 + i as f64 / steps as f64) * std::f64::consts::FRAC_PI_2;
                    ring.push(DVec2::new(x + 0.5 * a.cos(), z + 0.5 * a.sin()));
                }
            }
            let region = crate::extrude::Region {
                outer: ring,
                holes: Vec::new(),
            };
            let m = crate::extrude::extrude(&[region], 1.0, None).unwrap();
            let b = one(&m);
            assert_eq!(kinds(&b)[1], round, "{steps} steps: {:?}", kinds(&b));
            for v in &b.vertices {
                assert!(v.x.abs() < 4.5 + 1e-6, "{v}");
            }
        }
    }

    #[test]
    fn what_has_no_simple_surface_stays_as_it_is() {
        let mut m = Mesh::uv_sphere(1.0, 24, 12);
        for p in &mut m.positions {
            p[0] += 0.3 * (p[1] * 3.0).sin();
            p[2] *= 1.0 + 0.2 * p[1];
        }
        let k = kinds(&one(&m));
        assert!(k[0] > 200, "{k:?}");
    }
}

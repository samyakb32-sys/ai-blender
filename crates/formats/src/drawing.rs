//! Measured drawings as workshops want them: views from the front, above and the side, and one
//! aslant, with dashed hidden lines, sizes in millimetres and every hole named. As SVG to look
//! at and print, and as DXF for laser cutters and engineers' programs.

use crate::step::Body;
use engine3d_geometry::brep::{Brep, Curve, Surface};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_protocol::{DrawingOptions, DrawingView, Hole, Paper};
use glam::{DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::{PI, TAU};
use std::fmt::Write;

/// Bores of one kind, and where each is.
struct Bore {
    r: f64,
    /// None where it goes through.
    deep: Option<f64>,
    /// Width of the sink, and its full angle in degrees.
    sink: Option<(f64, f64)>,
    /// Points out of it.
    axis: DVec3,
    at: Vec<DVec3>,
}

/// Everything in it, to ask what stands before what.
struct Scene<'a> {
    bodies: &'a [Body],
    solid: Bvh,
    size: f64,
    lo: DVec3,
    hi: DVec3,
}

impl<'a> Scene<'a> {
    fn new(bodies: &'a [Body]) -> Scene<'a> {
        let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
        let mut tris = Vec::new();
        for b in bodies {
            for p in b.brep.vertices.iter().chain(&b.brep.corners) {
                (lo, hi) = (lo.min(*p), hi.max(*p));
            }
            tris.extend(b.brep.triangles.iter().map(|t| {
                let [a, b, c] = t.map(|i| b.brep.corners[i as usize].as_vec3());
                Tri::new(a, b, c)
            }));
        }
        Scene {
            bodies,
            solid: Bvh::new(&tris),
            size: (hi - lo).max_element(),
            lo,
            hi,
        }
    }

    fn free(&self, from: DVec3, way: DVec3) -> bool {
        let far = (self.size * 4.0) as f32;
        (self.solid)
            .trace(from.as_vec3(), way.as_vec3(), far, true, |_| true)
            .is_none()
    }
}

fn along(p: DVec3, at: DVec3, axis: DVec3) -> (f64, f64) {
    let q = p - at;
    let h = q.dot(axis);
    (h, (q - axis * h).length())
}

/// Round walls around one axis: how far they go, and how much of the way round.
struct Wall {
    at: DVec3,
    axis: DVec3,
    r: f64,
    hollow: bool,
    span: [f64; 2],
    /// Which of 64 parts of the way round it has somewhere.
    round: u64,
}

fn walls(b: &Brep, size: f64) -> Vec<Wall> {
    let near = size * 1e-5;
    let mut out: Vec<Wall> = Vec::new();
    for f in &b.faces {
        let Surface::Cylinder { at, axis, r } = f.surface else {
            continue;
        };
        let (mut span, mut round) = ([f64::MAX, f64::MIN], 0u64);
        // The same zero for all around one axis.
        let side = match axis.x.abs() < 0.9 {
            true => axis.cross(DVec3::X).normalize(),
            false => axis.cross(DVec3::Y).normalize(),
        };
        let other = axis.cross(side);
        for t in &f.triangles {
            let p = b.triangles[*t].map(|i| b.corners[i as usize]);
            let turn = p.map(|p| (p - at).dot(other).atan2((p - at).dot(side)));
            let low = turn.map(|a| (a - turn[0] + PI).rem_euclid(TAU) - PI);
            let from = low.into_iter().fold(0.0, f64::min);
            let to = low.into_iter().fold(0.0, f64::max);
            for k in 0..=((to - from) / TAU * 128.0) as u32 {
                let a = (turn[0] + from + f64::from(k) * TAU / 128.0).rem_euclid(TAU);
                round |= 1 << ((a / TAU * 64.0) as u32).min(63);
            }
            for p in p {
                let h = along(p, at, axis).0;
                span = [span[0].min(h), span[1].max(h)];
            }
        }
        let same = out.iter_mut().find(|w| {
            w.hollow == f.hollow
                && (w.r - r).abs() < near
                && w.axis.cross(axis).length() < 1e-6
                && along(at, w.at, w.axis).1 < near
        });
        match same {
            Some(w) => {
                let (a, b) = (at + axis * span[0], at + axis * span[1]);
                for p in [a, b] {
                    let h = along(p, w.at, w.axis).0;
                    w.span = [w.span[0].min(h), w.span[1].max(h)];
                }
                // Seen from the other end it goes round the other way.
                w.round |= match w.axis.dot(axis) > 0.0 {
                    true => round,
                    false => round.reverse_bits(),
                };
            }
            None => out.push(Wall {
                at,
                axis,
                r,
                hollow: f.hollow,
                span,
                round,
            }),
        }
    }
    out
}

impl Wall {
    /// How much of the way round there is.
    fn part(&self) -> f64 {
        f64::from(self.round.count_ones()) / 64.0
    }
}

fn bores(s: &Scene) -> Vec<Bore> {
    let near = s.size * 1e-5;
    let mut out: Vec<Bore> = Vec::new();
    for b in s.bodies {
        let b = &b.brep;
        for w in walls(b, s.size) {
            if !w.hollow || w.part() < 0.9 {
                continue;
            }
            let mid = w.at + w.axis * (w.span[0] + w.span[1]) / 2.0;
            let side = w.axis.any_orthonormal_vector();
            let other = w.axis.cross(side);
            let open = |way: DVec3| {
                (0..6).all(|k| {
                    let (y, x) = (TAU * (f64::from(k) + 0.3) / 6.0).sin_cos();
                    s.free(mid + (side * x + other * y) * w.r * 0.9, way)
                })
            };
            let (up, down) = (open(w.axis), open(-w.axis));
            // Those that go through have two ways out: the one to a sink, else up, to the right
            // or to the back.
            let sunk = b.faces.iter().find_map(|f| match f.surface {
                Surface::Cone { tip, axis, .. }
                    if f.hollow
                        && axis.cross(w.axis).length() < 1e-6
                        && along(tip, w.at, w.axis).1 < near =>
                {
                    Some(axis.dot(w.axis) < 0.0)
                }
                _ => None,
            });
            let lead = [w.axis.z, w.axis.x, w.axis.y].into_iter();
            let back = lead.into_iter().find(|v| v.abs() > 1e-6);
            let turned = match (up, down) {
                (true, true) => sunk.unwrap_or(back.is_some_and(|v| v < 0.0)),
                _ => down,
            };
            let (axis, end) = match turned {
                true => (-w.axis, w.span[0]),
                false => (w.axis, w.span[1]),
            };
            let mut at = w.at + w.axis * end;
            let mut deep = w.span[1] - w.span[0];
            let mut sink = None;
            for f in &b.faces {
                let Surface::Cone { tip, axis: a, half } = f.surface else {
                    continue;
                };
                if !f.hollow || a.cross(w.axis).length() > 1e-6 || along(tip, w.at, w.axis).1 > near
                {
                    continue;
                }
                let all = f.triangles.iter().flat_map(|t| b.triangles[*t]);
                let (mut wide, mut narrow, mut top) = (0.0, f64::MAX, f64::MIN);
                for i in all {
                    let (h, r) = along(b.corners[i as usize], at, axis);
                    (wide, narrow, top) = (f64::max(wide, r), r.min(narrow), h.max(top));
                }
                if (narrow - w.r).abs() < w.r * 0.02 && a.dot(axis) > 0.0 {
                    sink = Some((wide * 2.0, half.to_degrees() * 2.0));
                    at += axis * top;
                    deep += top;
                }
            }
            let deep = (!(up && down)).then_some(deep);
            let same = out.iter_mut().find(|o| {
                let alike = |a: Option<f64>, b: Option<f64>| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => (a - b).abs() < near * 10.0,
                    _ => false,
                };
                let along = match deep {
                    None => o.axis.cross(axis).length() < 1e-6,
                    Some(_) => o.axis.dot(axis) > 1.0 - 1e-9,
                };
                along
                    && (o.r - w.r).abs() < near
                    && alike(o.deep, deep)
                    && alike(o.sink.map(|s| s.0), sink.map(|s| s.0))
            });
            match same {
                Some(o) => o.at.push(at),
                None => out.push(Bore {
                    r: w.r,
                    deep,
                    sink,
                    axis,
                    at: vec![at],
                }),
            }
        }
    }
    out
}

/// A length as people write it: no more digits than it has.
fn mm(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_owned()
}

impl Bore {
    fn words(&self) -> String {
        let mut s = match self.at.len() {
            1 => String::new(),
            n => format!("{n}× "),
        };
        let _ = write!(s, "Ø{}", mm(self.r * 2.0));
        match self.deep {
            None => s.push_str(" through"),
            Some(d) => {
                let _ = write!(s, " × {} deep", mm(d));
            }
        }
        if let Some((d, a)) = self.sink {
            let _ = write!(s, ", sink Ø{} × {}°", mm(d), mm(a));
        }
        s
    }
}

/// The holes for the answer, where they are in the scene (metres, Y up). `mm` is how many
/// millimetres of the file are one metre there.
pub fn holes(bodies: &[Body], mm: f64) -> Vec<Hole> {
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let back = |p: DVec3| {
        let p = DVec3::new(p.x, p.z, -p.y);
        p.to_array()
    };
    bores(&Scene::new(bodies))
        .into_iter()
        .map(|b| Hole {
            diameter_mm: round(b.r * 2.0),
            depth_mm: b.deep.map(round),
            sink_mm: b.sink.map(|s| round(s.0)),
            out: back(b.axis).map(|v| round(v) + 0.0),
            at: (b.at.iter())
                .map(|p| back(*p / mm).map(|v| (v * 1e6).round() / 1e6 + 0.0))
                .collect(),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Ink {
    Hidden,
    Visible,
    Thin,
    Size,
    Frame,
}

enum Mark {
    Line(Ink, Vec<DVec2>),
    /// Centre, radius and two angles, against the clock; the same twice for a full circle.
    Arc(Ink, DVec2, f64, f64, f64),
    /// Where, how high, where it is held (0 left, 0.5 middle, 1 right), turned a quarter.
    Text(DVec2, f64, f64, bool, String),
    Arrow(DVec2, DVec2),
}

/// How a view looks at things: what is right, up and towards the eye.
#[derive(Clone, Copy)]
struct Look {
    right: DVec3,
    up: DVec3,
    eye: DVec3,
}

impl Look {
    fn of(v: DrawingView) -> Look {
        let (right, up) = match v {
            DrawingView::Front => (DVec3::X, DVec3::Z),
            DrawingView::Top => (DVec3::X, DVec3::Y),
            DrawingView::Right => (DVec3::Y, DVec3::Z),
            DrawingView::Iso => {
                let eye = DVec3::new(1.0, -1.0, 1.0).normalize();
                let right = DVec3::new(1.0, 1.0, 0.0).normalize();
                (right, eye.cross(right))
            }
        };
        Look {
            right,
            up,
            eye: right.cross(up),
        }
    }
    fn flat(&self, p: DVec3) -> DVec2 {
        DVec2::new(p.dot(self.right), p.dot(self.up))
    }
}

/// A view in the sizes of the thing itself.
struct View {
    look: Look,
    marks: Vec<Mark>,
    lo: DVec2,
    hi: DVec2,
}

fn outward(b: &Brep, face: usize, p: DVec3) -> DVec3 {
    let f = &b.faces[face];
    f.surface.off(p).1 * if f.hollow { -1.0 } else { 1.0 }
}

/// Where the surface turns away from the eye, near a point.
fn turning(s: &Surface, p: DVec3, eye: DVec3, size: f64) -> DVec3 {
    let mut at = p;
    for _ in 0..12 {
        let (off, n) = s.off(at);
        let lean = n.dot(eye);
        // How that grows, by small steps.
        let d = size * 1e-6;
        let grow = DVec3::from_array(
            [DVec3::X, DVec3::Y, DVec3::Z].map(|e| (s.off(at + e * d).1.dot(eye) - lean) / d),
        );
        let cross = n.cross(grow);
        let q = cross.length_squared();
        if q < 1e-18 {
            return p;
        }
        // The shortest step that mends both.
        let step = (grow.cross(cross) * -off + cross.cross(n) * -lean) / q;
        at += step;
        if step.length() < size * 1e-9 {
            break;
        }
    }
    if at.is_finite() && (at - p).length() < size * 0.05 {
        at
    } else {
        p
    }
}

fn view(s: &Scene, v: DrawingView, hidden: bool) -> View {
    let look = Look::of(v);
    let tiny = s.size * 2e-4;
    let seen = |rough: DVec3, out: DVec3| {
        s.free(
            rough + out.normalize_or_zero() * tiny + look.eye * tiny,
            look.eye,
        )
    };
    // Short pieces, each seen or not, and circles that are whole in one of the two.
    let mut pieces: [Vec<[DVec2; 2]>; 2] = [Vec::new(), Vec::new()];
    let mut arcs: [Vec<(DVec2, f64, f64, f64)>; 2] = [Vec::new(), Vec::new()];
    let mut put = |ok: bool, a: DVec3, b: DVec3| {
        let (a, b) = (look.flat(a), look.flat(b));
        if (a - b).length() > s.size * 1e-6 {
            pieces[usize::from(ok)].push([a, b]);
        }
    };
    for body in s.bodies {
        let b = &body.brep;
        for e in &b.edges {
            let side = |p: DVec3| {
                let n: Vec<DVec3> = (e.faces.iter().flatten())
                    .map(|f| outward(b, *f, p))
                    .collect();
                let flush = n.len() == 2 && n[0].dot(n[1]) > 0.9998;
                (n.into_iter().sum::<DVec3>(), flush)
            };
            // Where one surface runs smoothly into another there is no line, unless both are seen
            // from the edge there.
            let n = e.points.len() - 1;
            let some = || (0..5).map(|k| e.points[n * k / 4]);
            if some().all(|p| side(p).1)
                && some().any(|p| side(p).0.normalize_or_zero().dot(look.eye).abs() > 1e-4)
            {
                continue;
            }
            if e.curve == Curve::Line {
                let (a, z) = (e.rough[0], e.rough[e.rough.len() - 1]);
                let (ta, tz) = (b.vertices[e.from], b.vertices[e.to]);
                let n = 40;
                let ok = |t: f64| {
                    let p = a.lerp(z, t);
                    seen(p, side(ta.lerp(tz, t)).0)
                };
                let all: Vec<bool> = (0..n)
                    .map(|k| ok((f64::from(k) + 0.5) / f64::from(n)))
                    .collect();
                let mut from = 0.0;
                for k in 1..=all.len() {
                    if k < all.len() && all[k] == all[k - 1] {
                        continue;
                    }
                    let mut to = 1.0;
                    if k < all.len() {
                        let (mut x, mut y) = (k as f64 - 0.5, k as f64 + 0.5);
                        for _ in 0..10 {
                            let m = (x + y) / 2.0;
                            if ok(m / f64::from(n)) == all[k - 1] {
                                x = m;
                            } else {
                                y = m;
                            }
                        }
                        to = x / f64::from(n);
                    }
                    put(all[k - 1], ta.lerp(tz, from), ta.lerp(tz, to));
                    from = to;
                }
                continue;
            }
            let per = (e.points.len() - 1) / (e.rough.len() - 1).max(1);
            let rough = |k: usize, t: f64| {
                let x = (k as f64 + t) / per as f64;
                let i = (x as usize).min(e.rough.len() - 2);
                e.rough[i].lerp(e.rough[i + 1], x - i as f64)
            };
            let all: Vec<bool> = (0..e.points.len() - 1)
                .map(|k| seen(rough(k, 0.5), side(e.points[k]).0))
                .collect();
            let even = all.iter().filter(|v| **v).count();
            if let Curve::Circle { at, axis, r } = e.curve {
                let facing = axis.dot(look.eye);
                // A few odd ones are where it only touches something.
                if facing.abs() > 1.0 - 1e-9 && (even * 10 < all.len() || even * 10 > all.len() * 9)
                {
                    let c = look.flat(at);
                    let turn = |p: DVec3| {
                        let q = look.flat(p) - c;
                        q.y.atan2(q.x)
                    };
                    let (mut a, mut z) = (turn(e.points[0]), turn(e.points[e.points.len() - 1]));
                    if facing < 0.0 {
                        std::mem::swap(&mut a, &mut z);
                    }
                    if e.from == e.to {
                        z = a;
                    }
                    arcs[usize::from(even * 2 > all.len())].push((c, r, a, z));
                    continue;
                }
            }
            for (k, ok) in all.iter().enumerate() {
                put(*ok, e.points[k], e.points[k + 1]);
            }
        }
        // Where round things turn away.
        let mut of = vec![usize::MAX; b.triangles.len()];
        for (k, f) in b.faces.iter().enumerate() {
            if !f.surface.is_flat() {
                f.triangles.iter().for_each(|t| of[*t] = k);
            }
        }
        let mut open: HashMap<(u32, u32), (usize, bool)> = HashMap::new();
        for (t, c) in b.triangles.iter().enumerate() {
            if of[t] == usize::MAX {
                continue;
            }
            let p = c.map(|i| b.corners[i as usize]);
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
            let front = n.dot(look.eye) > 1e-6;
            for i in 0..3 {
                let (x, y) = (c[i], c[(i + 1) % 3]);
                match open.remove(&(y, x)) {
                    Some((o, was)) if of[o] == of[t] && was != front => {
                        let f = &b.faces[of[t]];
                        let (x, y) = (b.corners[x as usize], b.corners[y as usize]);
                        for k in 0..4 {
                            let [u, v] = [k, k + 1].map(|k| x.lerp(y, f64::from(k) / 4.0));
                            let m = (u + v) / 2.0;
                            let ok = seen(m, outward(b, of[t], m));
                            let [u, v] = [u, v].map(|p| turning(&f.surface, p, look.eye, s.size));
                            put(ok, u, v);
                        }
                    }
                    Some(_) => {}
                    None => {
                        open.insert((x, y), (t, front));
                    }
                }
            }
        }
    }

    let mut marks = Vec::new();
    let near = s.size * 1e-3;
    // What is seen covers what is hidden behind it.
    let cell = s.size / 100.0;
    let at = |p: DVec2| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let mut over: HashMap<(i64, i64), Vec<[DVec2; 2]>> = HashMap::new();
    let mut lay = |a: DVec2, b: DVec2| {
        let n = ((b - a).length() / cell).ceil().max(1.0) as usize;
        let mut last = None;
        for k in 0..=n {
            let c = at(a.lerp(b, k as f64 / n as f64));
            if last != Some(c) {
                over.entry(c).or_default().push([a, b]);
                last = Some(c);
            }
        }
    };
    for [a, b] in &pieces[1] {
        lay(*a, *b);
    }
    for (c, r, a, z) in &arcs[1] {
        let turn = (z - a).rem_euclid(TAU);
        let turn = if turn < 1e-9 { TAU } else { turn };
        let p = |k: i32| c + DVec2::from_angle(a + turn * f64::from(k) / 48.0) * *r;
        (0..48).for_each(|k| lay(p(k), p(k + 1)));
    }
    let covered = |a: DVec2, b: DVec2| {
        let m = (a + b) / 2.0;
        let d = (b - a).normalize_or_zero();
        let (x, y) = at(m);
        (x - 1..=x + 1)
            .flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)))
            .filter_map(|c| over.get(&c))
            .flatten()
            .any(|[u, v]| {
                let w = (*v - *u).normalize_or_zero();
                let t = (m - *u).dot(w).clamp(0.0, (*v - *u).length());
                w.dot(d).abs() > 0.95 && (*u + w * t - m).length() < near
            })
    };
    if hidden {
        let mut kept = Vec::new();
        for [a, b] in &pieces[0] {
            let n = ((*b - *a).length() / (cell * 2.0)).ceil().clamp(1.0, 50.0) as usize;
            let p = |k: usize| a.lerp(*b, k as f64 / n as f64);
            kept.extend(
                (0..n)
                    .map(|k| [p(k), p(k + 1)])
                    .filter(|[a, b]| !covered(*a, *b)),
            );
        }
        marks.extend(
            strings(kept, near)
                .into_iter()
                .map(|l| Mark::Line(Ink::Hidden, l)),
        );
        for (c, r, a, z) in &arcs[0] {
            let known = (arcs[1].iter())
                .any(|(d, q, ..)| (*c - *d).length() < near && (r - q).abs() < near);
            if !known {
                marks.push(Mark::Arc(Ink::Hidden, *c, *r, *a, *z));
            }
        }
    }
    let [_, lines] = pieces;
    marks.extend(
        strings(lines, near)
            .into_iter()
            .map(|l| Mark::Line(Ink::Visible, l)),
    );
    let mut known: Vec<(DVec2, f64, f64, f64)> = Vec::new();
    for (c, r, a, z) in &arcs[1] {
        let same = |k: &(DVec2, f64, f64, f64)| {
            (k.0 - *c).length() < near
                && (k.1 - r).abs() < near
                && (k.2 - a).abs() < 1e-3
                && (k.3 - z).abs() < 1e-3
        };
        if !known.iter().any(same) {
            known.push((*c, *r, *a, *z));
            marks.push(Mark::Arc(Ink::Visible, *c, *r, *a, *z));
        }
    }
    let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
    for k in 0..8 {
        let pick = |i: usize| match k >> i & 1 {
            0 => s.lo[i],
            _ => s.hi[i],
        };
        let p = look.flat(DVec3::new(pick(0), pick(1), pick(2)));
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    View {
        look,
        marks,
        lo,
        hi,
    }
}

/// Pieces joined end to end, without doubles, straight ones as one.
fn strings(pieces: Vec<[DVec2; 2]>, near: f64) -> Vec<Vec<DVec2>> {
    let key = |p: DVec2| {
        (
            (p.x / near * 4.0).round() as i64,
            (p.y / near * 4.0).round() as i64,
        )
    };
    let mut known = BTreeSet::new();
    let mut ends: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut all: Vec<[DVec2; 2]> = Vec::new();
    for [a, b] in pieces {
        let (x, y) = (key(a), key(b));
        if x == y || !known.insert((x.min(y), x.max(y))) {
            continue;
        }
        ends.entry(x).or_default().push(all.len());
        ends.entry(y).or_default().push(all.len());
        all.push([a, b]);
    }
    let mut used = vec![false; all.len()];
    let mut out = Vec::new();
    for k in 0..all.len() {
        if used[k] {
            continue;
        }
        used[k] = true;
        let mut line = std::collections::VecDeque::from(all[k]);
        for back in [false, true] {
            loop {
                let end = if back { line[0] } else { line[line.len() - 1] };
                let here = key(end);
                let Some(n) = ends[&here].iter().copied().find(|n| !used[*n]) else {
                    break;
                };
                used[n] = true;
                let [a, b] = all[n];
                let to = if key(a) == here { b } else { a };
                if back {
                    line.push_front(to);
                } else {
                    line.push_back(to);
                }
            }
        }
        let mut thin: Vec<DVec2> = Vec::new();
        for p in line {
            if let [.., a, b] = thin.as_slice() {
                let (u, v) = ((*b - *a).normalize_or_zero(), p - *b);
                if u.perp_dot(v).abs() < near * 0.02 && u.dot(v) > 0.0 {
                    thin.pop();
                }
            }
            thin.push(p);
        }
        out.push(thin);
    }
    out
}

pub struct Sheet {
    marks: Vec<Mark>,
    size: DVec2,
    /// Millimetres on paper for one of the thing.
    scale: f64,
    /// Without sizes: a DXF has the lines of the thing only, for machines that cut all they find.
    bare: bool,
    /// As people write it: 1:2.
    pub scale_text: String,
}

const SCALES: [(f64, f64); 21] = [
    (50.0, 1.0),
    (20.0, 1.0),
    (10.0, 1.0),
    (5.0, 1.0),
    (2.0, 1.0),
    (1.0, 1.0),
    (1.0, 2.0),
    (1.0, 5.0),
    (1.0, 10.0),
    (1.0, 20.0),
    (1.0, 50.0),
    (1.0, 100.0),
    (1.0, 200.0),
    (1.0, 500.0),
    (1.0, 1e3),
    (1.0, 2e3),
    (1.0, 5e3),
    (1.0, 1e4),
    (1.0, 2e4),
    (1.0, 5e4),
    (1.0, 1e5),
];

/// Room for sizes around a view: left, right, below, above.
const LEFT: f64 = 16.0;
const RIGHT: f64 = 44.0;
const BELOW: f64 = 16.0;
const ABOVE: f64 = 9.0;
const EDGE: f64 = 8.0;
const TITLE: f64 = 20.0;

/// The sheet, for bodies in millimetres, Z up.
pub fn sheet(bodies: &[Body], o: &DrawingOptions, name: &str) -> Sheet {
    let s = Scene::new(bodies);
    let size = match o.paper.unwrap_or(Paper::A3) {
        Paper::A4 => DVec2::new(297.0, 210.0),
        Paper::A3 => DVec2::new(420.0, 297.0),
        Paper::A2 => DVec2::new(594.0, 420.0),
        Paper::A1 => DVec2::new(841.0, 594.0),
    };
    use DrawingView as V;
    let wanted: Vec<V> = match &o.views {
        Some(v) => v.clone(),
        None => vec![V::Front, V::Top, V::Right, V::Iso],
    };
    let hidden = o.hidden.unwrap_or(true);
    // As they belong: the top view above the front one, the right one beside it.
    let spot = |v: V| match v {
        V::Front => (0, 0),
        V::Top => (0, 1),
        V::Right => (1, 0),
        V::Iso => (1, 1),
    };
    let views: Vec<((usize, usize), V, View)> = ([V::Front, V::Top, V::Right, V::Iso].into_iter())
        .filter(|v| wanted.contains(v))
        .map(|v| (spot(v), v, view(&s, v, hidden && v != V::Iso)))
        .collect();
    let (mut wide, mut high) = ([0.0f64; 2], [0.0f64; 2]);
    for ((x, y), _, v) in &views {
        let d = v.hi - v.lo;
        wide[*x] = wide[*x].max(d.x);
        high[*y] = high[*y].max(d.y);
    }
    let some = |v: [f64; 2]| v.iter().filter(|v| **v > 0.0).count() as f64;
    let room = size
        - DVec2::new(2.0 * EDGE, 2.0 * EDGE + TITLE)
        - DVec2::new(some(wide) * (LEFT + RIGHT), some(high) * (ABOVE + BELOW));
    let whole = DVec2::new(wide[0] + wide[1], high[0] + high[1]);
    let (a, b) = (SCALES.iter().copied())
        .find(|(a, b)| whole.x * a / b <= room.x && whole.y * a / b <= room.y)
        .unwrap_or(SCALES[SCALES.len() - 1]);
    let scale = a / b;
    let mut out = Sheet {
        marks: Vec::new(),
        size,
        scale,
        bare: false,
        scale_text: format!("{a}:{b}"),
    };
    // What is left over goes between.
    let spare = (room - whole * scale).max(DVec2::ZERO) / DVec2::new(some(wide), some(high));
    let bores = bores(&s);
    for ((x, y), v, view) in &views {
        let before = if *x == 1 && wide[0] > 0.0 {
            wide[0] * scale + LEFT + RIGHT + spare.x
        } else {
            0.0
        };
        let under = if *y == 1 && high[0] > 0.0 {
            high[0] * scale + ABOVE + BELOW + spare.y
        } else {
            0.0
        };
        let corner = DVec2::new(
            EDGE + LEFT + before + spare.x / 2.0,
            EDGE + TITLE + BELOW + under + spare.y / 2.0,
        );
        out.view(view, *v, corner, &bores, o.sizes.unwrap_or(true), &s);
    }
    out.bare = !o.sizes.unwrap_or(true);
    let bores = if out.bare { Vec::new() } else { bores };
    out.frame(name, &s, &bores);
    out
}

impl Sheet {
    fn text(&mut self, at: DVec2, high: f64, hold: f64, s: &str) {
        self.marks
            .push(Mark::Text(at, high, hold, false, s.to_owned()));
    }

    fn view(
        &mut self,
        v: &View,
        kind: DrawingView,
        corner: DVec2,
        bores: &[Bore],
        sizes: bool,
        s: &Scene,
    ) {
        let k = self.scale;
        let to = |p: DVec2| corner + (p - v.lo) * k;
        for m in &v.marks {
            self.marks.push(match m {
                Mark::Line(i, l) => Mark::Line(*i, l.iter().map(|p| to(*p)).collect()),
                Mark::Arc(i, c, r, a, z) => Mark::Arc(*i, to(*c), r * k, *a, *z),
                _ => continue,
            });
        }
        let size = (v.hi - v.lo) * k;
        let name = match kind {
            DrawingView::Front => "FRONT",
            DrawingView::Top => "TOP",
            DrawingView::Right => "RIGHT",
            DrawingView::Iso => return,
        };
        self.text(corner + DVec2::new(0.0, size.y + 4.0), 2.6, 0.0, name);
        if !sizes {
            return;
        }
        let real = v.hi - v.lo;
        // Each size once: width and height at the front, depth at the side or from above.
        self.dimension(
            corner,
            DVec2::new(size.x, 0.0),
            DVec2::new(0.0, -9.0),
            &mm(real.x),
        );
        self.dimension(
            corner,
            DVec2::new(0.0, size.y),
            DVec2::new(-9.0, 0.0),
            &mm(real.y),
        );
        // Names of round things, to the right of the view, each with a line to one of them.
        let mut names: Vec<(DVec2, f64, String)> = Vec::new();
        for b in bores {
            let facing = b.axis.dot(v.look.eye);
            let front = match b.deep {
                None => facing.abs() > 0.999_99,
                Some(_) => facing > 0.999_99,
            };
            let all: Vec<DVec2> = b.at.iter().map(|p| to(v.look.flat(*p))).collect();
            if facing.abs() > 0.999_99 {
                for c in &all {
                    self.cross(*c, b.r * k);
                }
            }
            if front {
                let first = all.iter().copied().max_by(|a, b| {
                    (a.x + a.y * 0.5)
                        .total_cmp(&(b.x + b.y * 0.5))
                        .then(a.x.total_cmp(&b.x))
                });
                let r = b.sink.map_or(b.r, |s| s.0 / 2.0);
                names.extend(first.map(|c| (c, r * k, b.words())));
            }
        }
        let mut outer: BTreeMap<i64, (Vec<DVec2>, f64)> = BTreeMap::new();
        let mut round: BTreeMap<i64, (Vec<(DVec2, f64)>, f64)> = BTreeMap::new();
        for b in s.bodies {
            for w in walls(&b.brep, s.size) {
                if w.axis.dot(v.look.eye).abs() < 0.999_99 {
                    continue;
                }
                let c = to(v.look.flat(w.at));
                let id = (w.r * 1000.0).round() as i64;
                if w.part() > 0.9 && !w.hollow {
                    self.cross(c, w.r * k);
                    outer.entry(id).or_insert((Vec::new(), w.r)).0.push(c);
                }
            }
            for f in &b.brep.faces {
                let Surface::Cylinder { at, axis, r } = f.surface else {
                    continue;
                };
                if axis.dot(v.look.eye).abs() < 0.999_99 {
                    continue;
                }
                // A rounded corner: where its middle points.
                let (mut sum, mut area) = (DVec3::ZERO, 0.0);
                for t in &f.triangles {
                    let [a, c, d] = b.brep.triangles[*t].map(|i| b.brep.corners[i as usize]);
                    let big = (c - a).cross(d - a).length();
                    area += big;
                    sum += f.surface.off((a + c + d) / 3.0).1 * big;
                }
                let sum = sum / area.max(1e-300);
                if sum.length() > 0.6 {
                    let way = v.look.flat(sum);
                    let id = (r * 1000.0).round() as i64;
                    let e = round.entry(id).or_insert((Vec::new(), r));
                    e.0.push((to(v.look.flat(at)), way.y.atan2(way.x)));
                }
            }
        }
        let pick = |all: &[DVec2]| {
            let p = all.iter().copied();
            p.max_by(|a, b| (a.x + a.y * 0.5).total_cmp(&(b.x + b.y * 0.5)))
        };
        let many = |n: usize| match n {
            1 => String::new(),
            n => format!("{n}× "),
        };
        for (all, r) in outer.values() {
            let words = format!("{}Ø{}", many(all.len()), mm(r * 2.0));
            names.extend(pick(all).map(|c| (c, r * k, words)));
        }
        let mut arcs = Vec::new();
        for (all, r) in round.values().take(4) {
            let best = all
                .iter()
                .max_by(|a, b| (a.0.x + a.0.y * 0.5).total_cmp(&(b.0.x + b.0.y * 0.5)));
            if let Some((c, way)) = best {
                let words = format!("{}R{}", many(all.len()), mm(*r));
                arcs.push((*c + DVec2::from_angle(*way) * *r * k, words));
            }
        }
        names.sort_by(|a, b| b.0.y.total_cmp(&a.0.y));
        let mut rows: Vec<(DVec2, String)> = (names.into_iter())
            .map(|(c, r, w)| (c + DVec2::from_angle(0.6) * r, w))
            .chain(arcs)
            .collect();
        rows.sort_by(|a, b| b.0.y.total_cmp(&a.0.y));
        let most = (((size.y + 10.0) / 5.5) as usize).clamp(3, 14);
        let more = rows.len().saturating_sub(most);
        rows.truncate(most);
        let mut y = corner.y + size.y + 2.0;
        for (p, w) in rows {
            y = y.min(p.y + 3.0);
            let text = DVec2::new(corner.x + size.x + 9.0, y);
            let knee = text + DVec2::new(-1.0, 1.0);
            self.marks.push(Mark::Line(
                Ink::Size,
                vec![knee - DVec2::new(2.0, 0.0), knee - DVec2::new(2.0, 0.0), p],
            ));
            self.marks.push(Mark::Line(
                Ink::Size,
                vec![knee, knee - DVec2::new(2.0, 0.0)],
            ));
            let way = (p - knee + DVec2::new(2.0, 0.0)).normalize_or(-DVec2::X);
            self.marks.push(Mark::Arrow(p, way));
            self.text(text, 2.8, 0.0, &w);
            y -= 5.5;
        }
        if more > 0 {
            let at = DVec2::new(corner.x + size.x + 9.0, y);
            self.text(at, 2.4, 0.0, &format!("and {more} more sizes"));
        }
    }

    /// Lines through the middle of something round.
    fn cross(&mut self, c: DVec2, r: f64) {
        let l = r + 2.0;
        for d in [DVec2::X, DVec2::Y] {
            self.marks
                .push(Mark::Line(Ink::Thin, vec![c - d * l, c + d * l]));
        }
    }

    /// A size beside a view, `away` from what it measures.
    fn dimension(&mut self, from: DVec2, along: DVec2, away: DVec2, words: &str) {
        let (a, b) = (from + away, from + along + away);
        let out = away.normalize();
        for p in [from, from + along] {
            self.marks.push(Mark::Line(
                Ink::Size,
                vec![p + out * 1.5, p + away + out * 1.5],
            ));
        }
        self.marks.push(Mark::Line(Ink::Size, vec![a, b]));
        let way = along.normalize_or(DVec2::X);
        // Too small for both arrows: from outside.
        let inside = along.length() > 9.0;
        let turn = if inside { 1.0 } else { -1.0 };
        self.marks.push(Mark::Arrow(a, -way * turn));
        self.marks.push(Mark::Arrow(b, way * turn));
        let mid = (a + b) / 2.0;
        let upright = along.x.abs() < along.y.abs();
        let at = if upright {
            mid + DVec2::new(-1.2, 0.0)
        } else {
            mid + DVec2::new(0.0, 1.2)
        };
        self.marks
            .push(Mark::Text(at, 3.2, 0.5, upright, words.to_owned()));
    }

    fn frame(&mut self, name: &str, s: &Scene, bores: &[Bore]) {
        let (w, h) = (self.size.x, self.size.y);
        let ring = |a: DVec2, b: DVec2| vec![a, DVec2::new(b.x, a.y), b, DVec2::new(a.x, b.y), a];
        let e = DVec2::splat(EDGE / 2.0);
        let box_w = 130.0f64.min(w - EDGE);
        self.marks
            .push(Mark::Line(Ink::Frame, ring(e, self.size - e)));
        let (a, b) = (
            DVec2::new(w - e.x - box_w, e.y),
            DVec2::new(w - e.x, e.y + TITLE),
        );
        self.marks.push(Mark::Line(Ink::Frame, ring(a, b)));
        let size = s.hi - s.lo;
        let long: String = name.chars().take(36).collect();
        self.text(a + DVec2::new(3.0, 12.5), 4.2, 0.0, &long);
        let all = format!("{} × {} × {} mm", mm(size.x), mm(size.y), mm(size.z));
        self.text(a + DVec2::new(3.0, 7.0), 2.8, 0.0, &all);
        let how = format!("Scale {}, sizes in mm, third angle", self.scale_text);
        self.text(a + DVec2::new(3.0, 2.6), 2.4, 0.0, &how);
        // Holes as a list, as far as there is room beside the title.
        let _ = h;
        let mut at = DVec2::new(e.x + 3.0, e.y + TITLE - 4.0);
        let room = ((w - box_w - EDGE - 6.0) / 62.0) as usize;
        let most = room * 4;
        for (k, b) in bores.iter().take(most).enumerate() {
            let words = b.words();
            self.text(at, 2.6, 0.0, &words);
            at.y -= 4.4;
            if k % 4 == 3 {
                at = DVec2::new(at.x + 62.0, e.y + TITLE - 4.0);
            }
        }
    }

    pub fn svg(&self) -> String {
        let (w, h) = (self.size.x, self.size.y);
        let y = |p: DVec2| DVec2::new(p.x, h - p.y);
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"#fff\"/>\n"
        );
        let style = |i: Ink| {
            match i {
            Ink::Hidden => "stroke=\"#555\" stroke-width=\"0.25\" stroke-dasharray=\"2 1.2\"",
            Ink::Visible => "stroke=\"#000\" stroke-width=\"0.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"",
            Ink::Thin => "stroke=\"#a33\" stroke-width=\"0.15\" stroke-dasharray=\"4 1 1 1\"",
            Ink::Size => "stroke=\"#06c\" stroke-width=\"0.2\"",
            Ink::Frame => "stroke=\"#000\" stroke-width=\"0.35\"",
        }
        };
        for ink in [Ink::Thin, Ink::Hidden, Ink::Visible, Ink::Size, Ink::Frame] {
            let name = format!("{ink:?}").to_lowercase();
            let _ = writeln!(out, "<g id=\"{name}\" fill=\"none\" {}>", style(ink));
            let mut path = String::new();
            for m in &self.marks {
                match m {
                    Mark::Line(i, l) if *i == ink => {
                        let closed = l.len() > 3 && (l[0] - l[l.len() - 1]).length() < 1e-3;
                        let n = l.len() - usize::from(closed);
                        for (k, p) in l[..n].iter().enumerate() {
                            let p = y(*p);
                            let c = if k == 0 { 'M' } else { 'L' };
                            let _ = write!(path, "{c}{:.3} {:.3}", p.x, p.y);
                        }
                        if closed {
                            path.push('Z');
                        }
                    }
                    Mark::Arc(i, c, r, a, z) if *i == ink => {
                        let c2 = y(*c);
                        if a == z {
                            let _ = writeln!(
                                out,
                                "<circle cx=\"{:.3}\" cy=\"{:.3}\" r=\"{r:.3}\"/>",
                                c2.x, c2.y
                            );
                        } else {
                            let p = y(*c + DVec2::from_angle(*a) * *r);
                            let q = y(*c + DVec2::from_angle(*z) * *r);
                            let big = u8::from((z - a).rem_euclid(TAU) > PI);
                            let _ = write!(
                                path,
                                "M{:.3} {:.3}A{r:.3} {r:.3} 0 {big} 0 {:.3} {:.3}",
                                p.x, p.y, q.x, q.y
                            );
                        }
                    }
                    _ => {}
                }
            }
            if !path.is_empty() {
                let _ = writeln!(out, "<path d=\"{path}\"/>");
            }
            out.push_str("</g>\n");
        }
        out.push_str(
            "<g id=\"words\" font-family=\"Helvetica, Arial, sans-serif\" fill=\"#024\">\n",
        );
        for m in &self.marks {
            match m {
                Mark::Arrow(p, way) => {
                    let side = way.perp() * 0.5;
                    let [a, b, c] = [*p, *p - *way * 2.6 + side, *p - *way * 2.6 - side].map(y);
                    let _ = writeln!(
                        out,
                        "<path d=\"M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z\" fill=\"#06c\"/>",
                        a.x, a.y, b.x, b.y, c.x, c.y
                    );
                }
                Mark::Text(p, high, hold, upright, words) => {
                    let p = y(*p);
                    let hold = match hold {
                        h if *h < 0.25 => "start",
                        h if *h > 0.75 => "end",
                        _ => "middle",
                    };
                    let turn = match upright {
                        true => format!(" transform=\"rotate(-90 {:.2} {:.2})\"", p.x, p.y),
                        false => String::new(),
                    };
                    let _ = writeln!(
                        out,
                        "<text x=\"{:.2}\" y=\"{:.2}\" font-size=\"{:.2}\" text-anchor=\"{hold}\"{turn}>{}</text>",
                        p.x,
                        p.y,
                        high * 1.35,
                        crate::still::xml(words)
                    );
                }
                _ => {}
            }
        }
        out.push_str("</g>\n</svg>\n");
        out
    }

    /// DXF release 12, which everything reads, in the sizes of the thing itself.
    pub fn dxf(&self) -> String {
        let k = 1.0 / self.scale;
        let own = |m: &&Mark| {
            let ink = match m {
                Mark::Line(i, _) | Mark::Arc(i, ..) => *i,
                _ => Ink::Size,
            };
            !self.bare || matches!(ink, Ink::Visible | Ink::Hidden)
        };
        // Then it begins at zero.
        let mut from = DVec2::ZERO;
        if self.bare {
            let low = self.marks.iter().filter(own).flat_map(|m| match m {
                Mark::Line(_, l) => l.clone(),
                Mark::Arc(_, c, r, a, z) => {
                    let turn = (z - a).rem_euclid(TAU);
                    let turn = if turn < 1e-9 { TAU } else { turn };
                    let p = |k: i32| *c + DVec2::from_angle(a + turn * f64::from(k) / 64.0) * *r;
                    (0..=64).map(p).collect()
                }
                _ => Vec::new(),
            });
            from = low.fold(DVec2::MAX, DVec2::min);
        }
        let layer = |i: Ink| match i {
            Ink::Hidden => "HIDDEN",
            Ink::Visible => "VISIBLE",
            Ink::Thin => "CENTER",
            Ink::Size => "SIZES",
            Ink::Frame => "FRAME",
        };
        let mut o = String::new();
        let mut put = |code: i32, v: &str| {
            let _ = writeln!(o, "{code}\n{v}");
        };
        let num = |v: f64| format!("{:.6}", v + 0.0);
        for (c, v) in [
            (0, "SECTION"),
            (2, "HEADER"),
            (9, "$ACADVER"),
            (1, "AC1009"),
            (9, "$INSUNITS"),
            (70, "4"),
            (9, "$LTSCALE"),
        ] {
            put(c, v);
        }
        put(40, &num(k));
        for (c, v) in [
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "TABLES"),
            (0, "TABLE"),
            (2, "LTYPE"),
            (70, "3"),
        ] {
            put(c, v);
        }
        let kinds: [(&str, &[f64]); 3] = [
            ("CONTINUOUS", &[]),
            ("DASHED", &[2.0, -1.2]),
            ("CENTER", &[4.0, -1.0, 1.0, -1.0]),
        ];
        for (name, dashes) in kinds {
            put(0, "LTYPE");
            put(2, name);
            put(70, "0");
            put(3, "");
            put(72, "65");
            put(73, &dashes.len().to_string());
            put(40, &num(dashes.iter().map(|d| d.abs()).sum()));
            for d in dashes {
                put(49, &num(*d));
            }
        }
        for (c, v) in [(0, "ENDTAB"), (0, "TABLE"), (2, "LAYER"), (70, "6")] {
            put(c, v);
        }
        let layers = [
            ("0", "7", "CONTINUOUS"),
            ("VISIBLE", "7", "CONTINUOUS"),
            ("HIDDEN", "8", "DASHED"),
            ("CENTER", "1", "CENTER"),
            ("SIZES", "5", "CONTINUOUS"),
            ("FRAME", "7", "CONTINUOUS"),
        ];
        for (name, color, kind) in layers {
            for (c, v) in [(0, "LAYER"), (2, name), (70, "0"), (62, color), (6, kind)] {
                put(c, v);
            }
        }
        for (c, v) in [
            (0, "ENDTAB"),
            (0, "ENDSEC"),
            (0, "SECTION"),
            (2, "ENTITIES"),
        ] {
            put(c, v);
        }
        for m in self.marks.iter().filter(own) {
            match m {
                Mark::Line(i, l) if l.len() == 2 => {
                    put(0, "LINE");
                    put(8, layer(*i));
                    for (n, p) in l.iter().enumerate() {
                        put(10 + n as i32, &num((p.x - from.x) * k));
                        put(20 + n as i32, &num((p.y - from.y) * k));
                        put(30 + n as i32, "0.0");
                    }
                }
                Mark::Line(i, l) => {
                    put(0, "POLYLINE");
                    put(8, layer(*i));
                    put(66, "1");
                    put(70, "0");
                    for p in l {
                        put(0, "VERTEX");
                        put(8, layer(*i));
                        put(10, &num((p.x - from.x) * k));
                        put(20, &num((p.y - from.y) * k));
                        put(30, "0.0");
                    }
                    put(0, "SEQEND");
                }
                Mark::Arc(i, c, r, a, z) => {
                    put(0, if a == z { "CIRCLE" } else { "ARC" });
                    put(8, layer(*i));
                    put(10, &num((c.x - from.x) * k));
                    put(20, &num((c.y - from.y) * k));
                    put(30, "0.0");
                    put(40, &num(r * k));
                    if a != z {
                        put(50, &num(a.to_degrees().rem_euclid(360.0)));
                        put(51, &num(z.to_degrees().rem_euclid(360.0)));
                    }
                }
                Mark::Arrow(p, way) => {
                    let side = way.perp() * 0.5;
                    let all = [*p, *p - *way * 2.6 + side, *p - *way * 2.6 - side];
                    put(0, "SOLID");
                    put(8, "SIZES");
                    for (n, p) in all.iter().chain([&all[2]]).enumerate() {
                        put(10 + n as i32, &num((p.x - from.x) * k));
                        put(20 + n as i32, &num((p.y - from.y) * k));
                        put(30 + n as i32, "0.0");
                    }
                }
                Mark::Text(p, high, hold, upright, words) => {
                    // Release 12 knows signs by these codes only.
                    let words = words
                        .replace('%', "%%%")
                        .replace('Ø', "%%c")
                        .replace('°', "%%d")
                        .replace('×', "x");
                    put(0, "TEXT");
                    put(8, "SIZES");
                    put(10, &num((p.x - from.x) * k));
                    put(20, &num((p.y - from.y) * k));
                    put(30, "0.0");
                    put(40, &num(high * k));
                    put(1, &words);
                    if *upright {
                        put(50, "90.0");
                    }
                    if *hold > 0.25 {
                        put(72, if *hold > 0.75 { "2" } else { "1" });
                        put(11, &num((p.x - from.x) * k));
                        put(21, &num((p.y - from.y) * k));
                        put(31, "0.0");
                    }
                }
            }
        }
        put(0, "ENDSEC");
        put(0, "EOF");
        o
    }
}

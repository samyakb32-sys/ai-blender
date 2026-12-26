//! What gives an animal its face: ears, eyes under lids, whiskers, and the marks of its coat.

use super::{Build, Ears, From, Kind, Look, Model, Part, Solid};
use crate::look::{from_front, Pupil, Surface, SOLID};
use crate::sheet::Sheet;
use crate::{blend, step, Color, Weights};
use engine3d_geometry::noise::{noise, random};
use engine3d_geometry::sculpt::Form;
use engine3d_geometry::{Face, Mesh};
use glam::{DMat3, DQuat, DVec3, Vec3};
use std::f64::consts::{PI, TAU};

/// An eyeball: its middle, where it looks (+Z, with +Y up) and its size.
pub struct Gaze {
    pub c: DVec3,
    pub turn: DQuat,
    pub r: f64,
}

pub fn gazes(m: &Model, b: &Build, look: &Look, from: From) -> [Gaze; 2] {
    let (s, r) = (b.skull, b.eye);
    let o = from(0.0, 0.0, 0.0);
    [1.0, -1.0].map(|x| {
        // Hunters look ahead, grazers to the sides; how much the outer corner is raised.
        let (inside, place, way, slant) = match look.kind {
            Kind::Cat => (o, (0.92, 0.12, 0.39), DVec3::new(0.40, 0.08, 1.0), 14.0),
            Kind::Dog => (o, (0.90, 0.24, 0.47), DVec3::new(0.62, 0.10, 1.0), 6.0),
            Kind::Fox => (o, (0.92, 0.20, 0.46), DVec3::new(0.62, 0.10, 1.0), 13.0),
            _ => (
                from(0.75 * s, -0.05 * s, 0.0),
                (0.0, 0.30, 0.9),
                DVec3::new(1.0, 0.10, 0.40),
                -4.0,
            ),
        };
        let to = from(place.0, place.1, place.2 * x) - o;
        let at = m.surface(inside, to);
        let normal = m.out(at).0;
        let way = DVec3::new(way.x * x, way.y, way.z).normalize();
        let z = (way + normal * 0.7).normalize();
        let side = DVec3::Y.cross(z).normalize();
        let turn = DQuat::from_mat3(&DMat3::from_cols(side, z.cross(side), z));
        let turn = turn * DQuat::from_rotation_z((slant * x).to_radians());
        let deep = if look.kind == Kind::Cat { 0.70 } else { 0.58 };
        let c = at - normal * r * deep;
        Gaze { c, turn, r }
    })
}

/// How far from the middle the lids begin, in radians, by the angle round it.
fn opening(kind: Kind, a: f64) -> f64 {
    let (wide, up, down) = match kind {
        Kind::Cat => (1.06, 0.62, 0.70),
        Kind::Dog => (1.00, 0.66, 0.66),
        Kind::Fox => (1.02, 0.56, 0.56),
        _ => (1.05, 0.70, 0.62),
    };
    let (sin, cos) = a.sin_cos();
    let high = if sin > 0.0 { up } else { down };
    // Below 2 the corners come to a point.
    let p = 1.65;
    ((cos.abs() / wide).powf(p) + (sin.abs() / high).powf(p)).powf(-1.0 / p)
}

/// The eyeballs, painted by [`crate::look::beast_eye`].
pub fn eyeballs(eyes: &[Gaze; 2], kind: Kind, iris: Color, joint: usize) -> Part {
    const ROUND: usize = 28;
    const RINGS: usize = 14;
    let mut out = Sheet::default();
    for e in eyes {
        let first = out.points.len() as u32;
        let ring = |k: usize| 2.0 + 112.0 * (k as f64 / RINGS as f64).powf(1.3);
        for k in 0..=RINGS {
            let (sin, cos) = ring(k).to_radians().sin_cos();
            for i in 0..ROUND {
                let (s, c) = (i as f64 / ROUND as f64 * TAU).sin_cos();
                out.points
                    .push(e.c + e.turn * DVec3::new(sin * c, sin * s, cos) * e.r);
                out.weights.push(vec![(joint as u8, 1.0)]);
            }
        }
        let uv = |k: usize, i: usize| {
            let (s, c) = (i as f64 / ROUND as f64 * TAU).sin_cos();
            let r = from_front(ring(k));
            [(0.5 + r * c) as f32, (0.5 - r * s) as f32]
        };
        let id = |k: usize, i: usize| first + (k * ROUND + i % ROUND) as u32;
        out.faces.push((0..ROUND).map(|i| id(0, i)).collect());
        out.uvs.push((0..ROUND).map(|i| uv(0, i)).collect());
        out.paint.push([1.0; 3]);
        for k in 0..RINGS {
            for i in 0..ROUND {
                out.faces
                    .push(vec![id(k, i), id(k + 1, i), id(k + 1, i + 1), id(k, i + 1)]);
                out.uvs
                    .push(vec![uv(k, i), uv(k + 1, i), uv(k + 1, i + 1), uv(k, i + 1)]);
                out.paint.push([1.0; 3]);
            }
        }
    }
    let (mesh, weights) = out.mesh("eyes");
    Part {
        name: "eyes",
        mesh,
        weights,
        shapes: Vec::new(),
        color: [1.0; 3],
        roughness: 0.05,
        double_sided: false,
        surface: Surface::Beast {
            iris,
            pupil: match kind {
                Kind::Cat | Kind::Fox => Pupil::Slit,
                Kind::Dog => Pupil::Round,
                _ => Pupil::Bar,
            },
        },
    }
}

/// Skin that is added to the sculpted one.
#[derive(Default)]
pub struct Graft {
    pub points: Vec<DVec3>,
    pub colors: Vec<[f32; 3]>,
    pub weights: Vec<Weights>,
    pub faces: Vec<[u32; 4]>,
}

impl Graft {
    pub fn onto(self, mesh: &mut Mesh, weights: &mut Vec<Weights>, tag: &str) {
        let first = mesh.positions.len() as u32;
        mesh.positions
            .extend(self.points.iter().map(DVec3::to_array));
        mesh.colors.extend(self.colors);
        weights.extend(self.weights);
        mesh.faces.extend(self.faces.iter().map(|f| Face {
            indices: f.map(|i| i + first).to_vec(),
            uvs: Vec::new(),
            tag: Some(tag.to_owned()),
        }));
    }
}

/// Skin over the eyeballs, open in the shape of the eye, with a dark edge.
pub fn lids(eyes: &[Gaze; 2], kind: Kind, joint: usize, coat: impl Fn(DVec3) -> [f32; 3]) -> Graft {
    const ROUND: usize = 40;
    let mut out = Graft::default();
    let dark = Vec3::new(0.012, 0.009, 0.008);
    // How far behind the edge, how far from the middle in radii, how much of the coat it has.
    let edge = if kind == Kind::Fox { 0.35 } else { 0.0 };
    let rings = [
        (-0.03, 0.98, 0.0),
        (-0.01, 1.06, 0.0),
        (0.04, 1.11, 0.1),
        (0.12, 1.13, 0.75 - edge),
        (0.26, 1.13, 1.0 - edge * 0.6),
        (0.50, 1.10, 1.0),
        (0.80, 1.05, 1.0),
        (1.20, 1.00, 1.0),
    ];
    for e in eyes {
        let first = out.points.len() as u32;
        for (back, r, share) in rings {
            for i in 0..ROUND {
                let turn = i as f64 / ROUND as f64 * TAU;
                let a = (opening(kind, turn) + back).min(2.2);
                let (s, c) = turn.sin_cos();
                let p = e.c + e.turn * DVec3::new(a.sin() * c, a.sin() * s, a.cos()) * e.r * r;
                let own = Vec3::from_array(coat(p));
                out.points.push(p);
                out.colors.push(dark.lerp(own, share as f32).to_array());
                out.weights.push(vec![(joint as u8, 1.0)]);
            }
        }
        for k in 0..rings.len() as u32 - 1 {
            for i in 0..ROUND as u32 {
                let j = (i + 1) % ROUND as u32;
                let id = |k: u32, i: u32| first + k * ROUND as u32 + i;
                out.faces
                    .push([id(k, i), id(k + 1, i), id(k + 1, j), id(k, j)]);
            }
        }
    }
    out
}

/// A place on an ear where hair grows.
pub struct Tuft {
    pub at: DVec3,
    pub out: DVec3,
    pub way: DVec3,
    pub color: [f32; 3],
    /// Long and pale, at the inner edge.
    pub inner: bool,
    pub joint: usize,
}

/// An ear: a thin leaf, cupped to the front, with a joint of its own.
pub fn ears(
    m: &mut Model,
    b: &Build,
    look: &Look,
    from: From,
    head: usize,
    (outer, inner): (Color, Color),
) -> (Graft, Vec<Tuft>) {
    const ALONG: usize = 16;
    const ACROSS: usize = 12;
    let s = b.skull;
    let e = b.ear;
    let (mut out, mut tufts) = (Graft::default(), Vec::new());
    for (x, of) in [(1.0, "l"), (-1.0, "r")] {
        // Where it begins, which way it goes there and at its tip, where it opens to.
        let (root, way, end, open, wide) = match b.ears {
            Ears::Hanging => (
                from(0.0, 0.60 * s, 0.68 * s * x),
                DVec3::new(0.80 * x, 0.02, 0.0),
                DVec3::new(-0.10 * x, -1.0, 0.16),
                DVec3::new(-0.55 * x, -0.8, 0.12),
                0.37,
            ),
            Ears::Pointed => {
                let cat = look.kind == Kind::Cat;
                (
                    from(-0.10 * s, 0.58 * s, if cat { 0.56 } else { 0.50 } * s * x),
                    DVec3::new(if cat { 0.46 } else { 0.34 } * x, 1.0, 0.10),
                    DVec3::new(if cat { 0.30 } else { 0.16 } * x, 1.0, 0.0),
                    DVec3::new(0.42 * x, 0.0, 1.0),
                    if cat { 0.52 } else { 0.34 },
                )
            }
            Ears::Leaf => {
                let up = look.kind == Kind::Horse;
                (
                    from(
                        -0.30 * s,
                        if up { 0.66 } else { 0.30 } * s,
                        if up { 0.50 } else { 0.72 } * s * x,
                    ),
                    if up {
                        DVec3::new(0.30 * x, 1.0, 0.10)
                    } else {
                        DVec3::new(0.95 * x, 0.42, -0.10)
                    },
                    if up {
                        DVec3::new(0.02 * x, 1.0, 0.20)
                    } else {
                        DVec3::new(1.0 * x, 0.16, -0.05)
                    },
                    if up {
                        DVec3::new(0.45 * x, 0.0, 1.0)
                    } else {
                        DVec3::new(0.0, -0.25, 1.0)
                    },
                    if up { 0.24 } else { 0.27 },
                )
            }
        };
        let ear = m.joint(format!("ear_{of}"), Some(head), root);
        // The line of its middle, and across it at each step.
        let mut line = vec![(root - way.normalize() * e * 0.12, way.normalize())];
        for i in 0..ALONG {
            let t = (i as f64 + 0.5) / ALONG as f64;
            let share = match b.ears {
                Ears::Hanging => step(0.0, 0.45, t),
                _ => t,
            };
            let dir = way.normalize().lerp(end.normalize(), share).normalize();
            let p = line[i].0 + dir * e * 1.12 / ALONG as f64;
            line.push((p, dir));
        }
        let shape = |t: f64| {
            // Half the width, and how far round it is bent.
            match b.ears {
                Ears::Pointed => (
                    (1.0 - t.powf(1.9)).max(0.0) * (0.88 + 0.35 * t),
                    1.62 - 1.0 * t,
                ),
                Ears::Leaf => (
                    (PI * (0.10 + 0.90 * t).powf(0.85))
                        .sin()
                        .max(0.0)
                        .powf(0.75),
                    2.0 - 1.45 * step(0.0, 0.8, t),
                ),
                Ears::Hanging => (
                    (0.72 + 0.42 * (PI * t * 0.85).sin()) * (1.0 - t.powi(4)).max(0.0).sqrt(),
                    0.55,
                ),
            }
        };
        let thick = (e * 0.045).max(0.004);
        let first = out.points.len() as u32;
        for side in [1.0, -1.0] {
            for (i, (p, dir)) in line.iter().enumerate() {
                let t = i as f64 / ALONG as f64;
                let across = (*dir).cross(open).normalize() * -x;
                let front = across.cross(*dir).normalize();
                let front = if front.dot(open) < 0.0 { -front } else { front };
                let (half, bent) = shape(t);
                let half = (half * wide * e).max(0.0012);
                for j in 0..=ACROSS {
                    let u = j as f64 / ACROSS as f64 * 2.0 - 1.0;
                    let a = u * bent;
                    let k = half / bent.min(PI / 2.0).sin();
                    let q = *p + across * k * a.sin() + front * k * (1.0 - a.cos());
                    let normal = across * -a.sin() + front * a.cos();
                    // The outside is behind the opening.
                    let off = thick * (1.0 - 0.7 * t) * (1.0 - u.powi(4));
                    let at = q - normal * off * side;
                    let rim = step(0.72, 1.0, u.abs()).max(step(0.86, 1.0, t));
                    let c = if side > 0.0 {
                        outer
                    } else {
                        let deep = 1.0 - 0.45 * (1.0 - u.abs()) * (1.0 - t);
                        blend(inner.map(|v| v * deep), outer, rim)
                    };
                    let c = match look.kind {
                        // Hanging, only their edge shows of the inside.
                        Kind::Dog if side < 0.0 => blend(outer.map(|v| v * 0.95), c, 0.1),
                        // Black behind and at the tips.
                        Kind::Fox if side > 0.0 => {
                            blend(c, [0.02, 0.014, 0.012], step(0.25, 0.7, t))
                        }
                        Kind::Horse => blend(c, c.map(|v| v * 0.25), step(0.7, 1.0, t)),
                        _ => c,
                    };
                    let c = c.map(|v| v as f32);
                    out.points.push(at);
                    out.colors.push(c);
                    let own = step(0.0, 0.30, t);
                    out.weights
                        .push(vec![(ear as u8, own), (head as u8, 1.0 - own)]);
                    let edge = j == 0 || j == ACROSS;
                    let lined = b.ears != Ears::Hanging && u.abs() > 0.45;
                    if t > 0.12 && (side > 0.0 || lined) {
                        tufts.push(Tuft {
                            at,
                            out: -normal * side,
                            way: if side > 0.0 || edge {
                                *dir
                            } else {
                                (*dir + across * u * 0.7).normalize()
                            },
                            color: c,
                            inner: side < 0.0,
                            joint: ear,
                        });
                    }
                }
            }
        }
        let w = ACROSS as u32 + 1;
        let sheet = w * (ALONG as u32 + 1);
        // Which way round: from one face and where it is to look.
        let at = |i: u32| out.points[(first + i) as usize];
        let mid = 5 * w + ACROSS as u32 / 2;
        let n = (at(mid + 1) - at(mid)).cross(at(mid + w) - at(mid));
        let flip = n.dot(at(mid) - at(mid + sheet)) < 0.0;
        let mut put = |f: [u32; 4], flip: bool| {
            let f = f.map(|i| i + first);
            out.faces
                .push(if flip { [f[0], f[3], f[2], f[1]] } else { f });
        };
        for i in 0..ALONG as u32 {
            for j in 0..ACROSS as u32 {
                let a = i * w + j;
                put([a, a + 1, a + 1 + w, a + w], flip);
                let a = a + sheet;
                put([a, a + 1, a + 1 + w, a + w], !flip);
            }
        }
    }
    (out, tufts)
}

/// Long stiff hairs beside the nose.
pub fn whiskers(m: &Model, b: &Build, look: &Look, from: From, head: usize, out: &mut Sheet) {
    let (count, long, half) = match look.kind {
        Kind::Cat => (11, 0.27, 0.0011),
        Kind::Fox => (8, 0.13, 0.0008),
        Kind::Dog => (6, 0.06, 0.0006),
        _ => return,
    };
    let s = b.skull;
    let inside = from(b.muzzle * 0.55, -0.36 * s, 0.0);
    let o = from(0.0, 0.0, 0.0);
    let (ahead, up) = (from(1.0, 0.0, 0.0) - o, from(0.0, 1.0, 0.0) - o);
    let pale = if look.color.is_some_and(|c| c[0] + c[1] + c[2] > 1.2) {
        [0.45; 3]
    } else {
        [0.8; 3]
    };
    for x in [1.0, -1.0] {
        for k in 0..count {
            let r = |n: i64| random([k, n, if x > 0.0 { 41 } else { 43 }], look.seed);
            let (row, col) = ((k % 3) as f64 - 1.0, (k / 3) as f64);
            let to = ahead * (0.75 - 0.30 * col) + DVec3::X * x + up * (0.02 + 0.22 * row);
            let p = m.surface(inside, to);
            let first = DVec3::X * x + ahead * (0.35 - 0.2 * col) + up * (0.18 + 0.22 * row);
            let mut dir = (first + DVec3::splat(0.12) * (r(0) - 0.5)).normalize();
            let long = long * (0.65 + 0.45 * r(1));
            const STEPS: usize = 7;
            let mut path = vec![p - dir * 0.003];
            for _ in 0..STEPS {
                let last = path[path.len() - 1];
                path.push(last + dir * long / STEPS as f64);
                dir = (dir + (DVec3::NEG_Y * 0.55 - ahead * 0.5) / STEPS as f64).normalize();
            }
            let half: Vec<f64> = (0..=STEPS)
                .map(|i| half * (1.0 - 0.85 * i as f64 / STEPS as f64))
                .collect();
            crate::hair::ridge(
                out,
                &path,
                (&half, 0.45),
                [SOLID[0]; 2],
                |_| up,
                pale,
                |_, _| vec![(head as u8, 1.0)],
            );
        }
    }
}

/// How dark the marks of a coat are at a place, 0 to 1: the stripes of a tabby.
pub fn stripes(p: DVec3, b: &Build, from: From, seed: u64) -> f64 {
    let (fore, aft) = (b.back / 2.0, -b.back / 2.0);
    let wave = |n: f64, k| noise(p * n, seed.wrapping_add(k), None);
    let band = |x: f64, sharp: f64| step(sharp, sharp + 0.35, (x * TAU).sin());
    let o = from(0.0, 0.0, 0.0);
    let (ahead, up) = (from(1.0, 0.0, 0.0) - o, from(0.0, 1.0, 0.0) - o);
    let q = p - o;
    let (a, u) = (q.dot(ahead) / b.skull, q.dot(up) / b.skull);
    if q.length() < 1.75 * b.skull && a > -0.9 {
        // Lines up from the eyes over the head, and back over the cheeks.
        let brow = band(q.x.abs() / b.skull / 0.30 + 0.12, 0.25) * step(0.42, 0.62, u);
        let cheek = band(u / 0.36 + 0.25 * a + 0.1, 0.35)
            * step(0.42, 0.62, q.x.abs() / b.skull)
            * step(0.75, 0.45, a)
            * step(0.30, 0.10, u);
        return brow.max(cheek) * 0.9;
    }
    if p.z < aft - 0.12 {
        // Rings on the tail, and its dark tip.
        return band((p.z + 0.3 * p.y) / 0.13, 0.1);
    }
    let leg = step(b.waist.0[0] - b.waist.1[1] - 0.02, 0.42, p.y);
    if leg > 0.5 {
        let out = step(0.02, 0.07, p.x.abs());
        return band(p.y / 0.095 + 0.35 * wave(5.0, 3), 0.35) * step(0.12, 0.2, p.y) * out;
    }
    // Down the sides, broken up, and a line along the back.
    let z = (p.z - aft) / (fore - aft);
    let side = band(z * 6.5 + 0.45 * wave(4.5, 1) + 0.6 * (p.y - 0.75), 0.15);
    let whole = step(-0.55, -0.15, wave(9.0, 2)) * step(0.55, 0.68, p.y);
    let back = step(0.045, 0.018, p.x.abs()) * step(0.86, 0.92, p.y);
    (side * whole).max(back)
}

/// Colours the points of the skin by what only shows on some: stripes, dark round the eyes, a
/// little unevenness.
pub fn mark(mesh: &mut Mesh, b: &Build, look: &Look, from: From, eyes: &[Gaze; 2], second: Color) {
    let usual = if look.kind == Kind::Cat && look.color.is_none() {
        0.6
    } else {
        0.0
    };
    let striped = look.stripes.unwrap_or(usual);
    let nose = from(b.muzzle, -0.2 * b.skull, 0.0);
    let o = from(0.0, 0.0, 0.0);
    let (ahead, up) = (from(1.0, 0.0, 0.0) - o, from(0.0, 1.0, 0.0) - o);
    // Patches: where a slow noise is highest, so many that they cover the share asked for.
    let share = look.patches.unwrap_or(b.patches);
    let spot = |p: DVec3| {
        let q = p * DVec3::new(2.0, 1.0, 1.0);
        let n = |f: f64, k: u64| noise(q * f, look.seed.wrapping_add(k), None);
        let q2 = 0.30 * n(9.0, 72) + 0.12 * n(21.0, 73);
        // The head of a cow has marks of its own.
        let along = nose - o;
        let t = ((p - o).dot(along) / along.length_squared()).clamp(0.0, 1.0);
        let off = look.kind == Kind::Cow && p.distance(o + along * t) < 1.6 * b.skull;
        n(3.0, 71) + q2 - if off { 9.0 } else { 0.0 }
    };
    let least = if share > 0.0 {
        let on = mesh.positions.iter().map(|p| spot(DVec3::from_array(*p)));
        let mut all: Vec<f64> = on.collect();
        all.sort_by(f64::total_cmp);
        // Half as much looks like what the number says: the ground colour is to stay the first.
        let k = (1.0 - 0.6 * share) * all.len() as f64;
        all.get(k as usize).copied().unwrap_or(f64::INFINITY)
    } else {
        f64::INFINITY
    };
    for (p, c) in mesh.positions.iter().zip(&mut mesh.colors) {
        let p = DVec3::from_array(*p);
        let mut v = Vec3::from_array(*c);
        let to = Vec3::from_array(crate::paint(second));
        v = v.lerp(to, step(-0.03, 0.03, spot(p) - least) as f32);
        if look.kind == Kind::Fox {
            // White cheeks.
            let q = p - o;
            let (a, u) = (q.dot(ahead) / b.skull, q.dot(up) / b.skull);
            let low = step(-0.12, -0.42, u - 0.18 * a);
            let near = q.distance(
                (nose - o) * (q.dot(nose - o) / (nose - o).length_squared()).clamp(0.0, 1.0),
            );
            let front = step(-0.75, -0.35, a) * step(1.9, 1.4, near / b.skull);
            v = v.lerp(to, (low * front) as f32);
        }
        v *= 1.0 + 0.10 * noise(p * 5.0, look.seed, None) as f32;
        if striped > 0.0 {
            v *= 1.0 - (0.85 * striped * stripes(p, b, from, look.seed)) as f32;
        }
        let near = |g: &Gaze| g.c.distance(p) / g.r;
        let eye = near(&eyes[0]).min(near(&eyes[1]));
        if look.kind == Kind::Fox {
            // From the inner corner of the eye towards the nose.
            let on = |g: &Gaze| {
                let to = nose - g.c;
                let t = ((p - g.c).dot(to) / to.length_squared()).clamp(0.0, 0.55);
                (g.c + to * t).distance(p) / g.r
            };
            let line = on(&eyes[0]).min(on(&eyes[1]));
            v *= 1.0 - 0.6 * step(1.5, 0.9, line) as f32;
        } else if look.kind == Kind::Cat {
            // Pale round the eyes.
            v = v.lerp(to, 0.45 * step(2.0, 1.2, eye) as f32);
        }
        *c = v.clamp(Vec3::ZERO, Vec3::ONE).to_array();
    }
}

/// Lays the picture of short hair ([`crate::look::hide`]) over the skin, along the way it grows.
pub fn lay_hair(
    mesh: &mut Mesh,
    legs: impl Fn(u32) -> bool,
    head: impl Fn(u32) -> bool,
    ahead: DVec3,
) {
    const TILE: f64 = 0.075;
    let at = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    let uvs: Vec<Vec<[f32; 2]>> = (0..mesh.faces.len())
        .map(|k| {
            let f = &mesh.faces[k].indices;
            let n = mesh.face_normal(k).abs();
            let flow = if legs(f[0]) {
                DVec3::NEG_Y
            } else if head(f[0]) {
                -ahead
            } else if n.z > n.x.max(n.y) {
                DVec3::NEG_Y
            } else {
                DVec3::new(0.0, -0.3, -1.0).normalize()
            };
            // Across it, seen from the side it faces most.
            let across = if n.x >= n.y.max(n.z) {
                flow.cross(DVec3::X)
            } else if legs(f[0]) && n.y > n.z {
                DVec3::Z
            } else {
                DVec3::X
            };
            let flow = if legs(f[0]) && n.y > n.z.max(n.x) {
                DVec3::X
            } else {
                flow
            };
            f.iter()
                .map(|i| {
                    [
                        (at(*i).dot(across) / TILE) as f32,
                        (at(*i).dot(flow) / TILE) as f32,
                    ]
                })
                .collect()
        })
        .collect();
    for (f, uv) in mesh.faces.iter_mut().zip(uvs) {
        f.uvs = uv;
    }
}

/// Muscles and bones that show in a face.
pub fn bones(m: &mut Model, b: &Build, look: &Look, from: From, head: usize) {
    let s = b.skull;
    let flat = DQuat::from_rotation_x(b.nose_down.to_radians());
    let m1 = b.muzzle_r[1];
    for x in [1.0, -1.0] {
        let mut put = |a: f64, u: f64, out: f64, r: [f64; 3], soft: f64| {
            let form = Form::Ellipsoid(from(a, u, out * x), DVec3::from_array(r), flat);
            m.put(form, soft, head);
        };
        match look.kind {
            Kind::Cat => {
                // Whisker pads and cheekbones.
                let end = b.muzzle * 0.84;
                put(
                    end,
                    -0.40 * s,
                    0.17 * s,
                    [0.21 * s, 0.17 * s, 0.22 * s],
                    0.05 * s,
                );
                put(
                    0.35 * s,
                    -0.10 * s,
                    0.62 * s,
                    [0.28 * s, 0.30 * s, 0.42 * s],
                    0.35 * s,
                );
            }
            Kind::Dog | Kind::Fox => {
                let end = b.muzzle - m1 * 1.5;
                let r = [0.62 * m1, 0.72 * m1, 1.5 * m1];
                put(end, -0.42 * s, 0.42 * m1, r, 0.35 * m1);
                // The brow, above a step down to the muzzle.
                put(
                    0.62 * s,
                    0.46 * s,
                    0.36 * s,
                    [0.26 * s, 0.2 * s, 0.24 * s],
                    0.25 * s,
                );
                if look.kind == Kind::Fox {
                    put(
                        0.05 * s,
                        -0.25 * s,
                        0.70 * s,
                        [0.36 * s, 0.42 * s, 0.6 * s],
                        0.4 * s,
                    );
                }
            }
            Kind::Horse | Kind::Cow | Kind::Deer => {
                // The round plate of the jaw, the ridge over the eye, a wide nostril.
                let deep = if look.kind == Kind::Horse { 0.78 } else { 0.6 };
                put(
                    0.15 * s,
                    -0.55 * s,
                    0.34 * s,
                    [0.30 * s, deep * s, 0.85 * s],
                    0.2 * s,
                );
                put(
                    0.70 * s,
                    0.32 * s,
                    if look.kind == Kind::Deer { 0.45 } else { 0.62 } * s,
                    [0.24 * s, 0.17 * s, 0.34 * s],
                    0.25 * s,
                );
                let end = b.muzzle - m1 * 0.75;
                put(
                    end,
                    -0.22 * s,
                    0.55 * m1,
                    [0.42 * m1, 0.46 * m1, 0.62 * m1],
                    0.4 * m1,
                );
            }
        }
    }
}

/// The nose of a hunter: a leathery pad with two nostrils, and the line down to the lips.
pub fn nose(
    hard: &mut Solid,
    m1: f64,
    at: DVec3,
    (ahead, up): (DVec3, DVec3),
    nose: Color,
    joint: usize,
) {
    let turn = DQuat::from_mat3(&DMat3::from_cols(up.cross(ahead), up, ahead));
    let half = DVec3::new(0.50, 0.33, 0.30) * m1;
    let n = Solid::ROUND;
    // Wide above, narrow below: a rounded triangle.
    let rings = (0..=10).map(|i| {
        let a = PI * (1.0 - (f64::from(i) + 0.1) / 10.2);
        (
            at + ahead * half.z * a.cos(),
            [half.x * a.sin(), half.y * a.sin()],
            turn,
            nose,
        )
    });
    let first = hard.points.len();
    hard.rings(&rings.collect::<Vec<_>>(), joint);
    for p in &mut hard.points[first..] {
        let v = (*p - at).dot(up) / half.y;
        let x = (*p - at).x;
        p.x -= x * 0.42 * step(0.5, -1.0, v);
    }
    debug_assert!(n > 8);
    for x in [1.0, -1.0] {
        let c = at + ahead * half.z * 0.80 + DVec3::X * half.x * 0.45 * x - up * half.y * 0.05;
        let half = DVec3::new(0.125, 0.085, 0.10) * m1;
        let lean = turn * DQuat::from_rotation_z(-0.5 * x);
        hard.ball(c, half, lean, joint, |_| [0.0015; 3]);
    }
}

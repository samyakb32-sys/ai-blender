//! Feathers: a coat of small ones that overlap like tiles, and wings and tails of long ones.

use super::{lerp, on, sides, Plan, Spec};
use crate::animal::features::Gaze;
use crate::animal::{Model, Part};
use crate::look::Surface;
use crate::{blend, paint, step, Color, Weights};
use engine3d_geometry::noise::random;
use engine3d_geometry::{Face, Mesh};
use glam::{DMat3, DQuat, DVec3, Vec3};
use std::collections::HashMap;
use std::f64::consts::PI;

/// Feathers in the making: each is a strip of a picture.
#[derive(Default)]
pub struct Plumes {
    points: Vec<DVec3>,
    colors: Vec<[f32; 3]>,
    weights: Vec<Weights>,
    faces: Vec<[u32; 4]>,
    uvs: Vec<[[f32; 2]; 4]>,
}

/// Which feather of the picture.
#[derive(Clone, Copy, PartialEq)]
enum Vane {
    /// Round and soft.
    Round,
    /// Long and stiff, narrow on one side; the narrow one is the side given.
    Long(f64),
}

/// The places of one feather from its root to its tip.
struct Quill<'a> {
    line: &'a [DVec3],
    /// Out of its upper side.
    up: DVec3,
    half: f64,
    /// How far its edges bend down, in half widths.
    cup: f64,
    vane: Vane,
    /// What holds it, from its root to its tip; the last counts for the rest.
    held: &'a [Weights],
}

impl Plumes {
    fn put(&mut self, q: &Quill, color: impl Fn(f64) -> Color) {
        const ACROSS: usize = 3;
        let first = self.points.len() as u32;
        let last = q.line.len() - 1;
        let (from, to) = match q.vane {
            Vane::Round => (0.0, 0.5),
            Vane::Long(s) if s > 0.0 => (0.5, 1.0),
            Vane::Long(_) => (1.0, 0.5),
        };
        for (i, p) in q.line.iter().enumerate() {
            let t = i as f64 / last as f64;
            let way = q.line[(i + 1).min(last)] - q.line[i.saturating_sub(1)];
            let side = q.up.cross(way).normalize_or(DVec3::X);
            let up = way.cross(side).normalize_or(DVec3::Y);
            let c = paint(color(t));
            for k in 0..ACROSS {
                let x = k as f64 - 1.0;
                let down = x.abs() * q.cup * q.half;
                let p = *p + side * x * q.half - up * down;
                // Nothing goes into the ground.
                self.points.push(p.with_y(p.y.max(0.012)));
                self.colors.push(c);
                self.weights.push(q.held[i.min(q.held.len() - 1)].clone());
            }
        }
        for i in 0..last as u32 {
            for k in 0..ACROSS as u32 - 1 {
                let a = first + i * ACROSS as u32 + k;
                let b = a + ACROSS as u32;
                self.faces.push([a, a + 1, b + 1, b]);
                let u = |k: u32| (from + (to - from) * f64::from(k) / (ACROSS - 1) as f64) as f32;
                let v = |i: u32| i as f32 / last as f32;
                self.uvs.push([
                    [u(k), v(i)],
                    [u(k + 1), v(i)],
                    [u(k + 1), v(i + 1)],
                    [u(k), v(i + 1)],
                ]);
            }
        }
    }

    pub fn part(self, name: &'static str) -> Option<Part> {
        let faces = self.faces.iter().zip(&self.uvs).map(|(f, u)| Face {
            indices: f.to_vec(),
            uvs: u.to_vec(),
            tag: Some(name.to_owned()),
        });
        let mesh = Mesh {
            positions: self.points.iter().map(DVec3::to_array).collect(),
            faces: faces.collect(),
            colors: self.colors,
            smooth_deg: Some(180.0),
        };
        (!mesh.faces.is_empty()).then_some(Part {
            name,
            mesh,
            weights: self.weights,
            shapes: Vec::new(),
            color: [1.0; 3],
            roughness: 0.62,
            double_sided: true,
            surface: Surface::Feathers,
        })
    }
}

/// Where feathers grow on the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plumage {
    Whole,
    /// On head, neck and chest, as on a griffin.
    Front,
}

/// How long the feathers are at a joint, and which way they lie; none where they do not grow.
fn lies(name: &str, of: Plumage, s: &Spec, ahead: DVec3, dir: DVec3) -> Option<(DVec3, f64)> {
    let part = name.split('_').next().unwrap_or(name);
    let down = DVec3::NEG_Y;
    let whole = of == Plumage::Whole;
    Some(match part {
        "head" | "jaw" => (-ahead, 0.062 * s.head),
        "neck" => (-ahead * 0.35 - dir + down * 1.0, 0.105),
        "chest" => (-dir + down * 0.25, 0.125),
        "spine" | "hips" if whole => (-dir + down * 0.12, 0.135),
        "hip" | "thigh" if whole => (down + DVec3::NEG_Z * 0.35, 0.115),
        "arm" if whole => (down + DVec3::NEG_Z * 0.2, 0.10),
        "tail" if whole => (DVec3::NEG_Z + down * 0.15, 0.13),
        _ => return None,
    })
}

/// Whether the skin is hidden under feathers there.
pub fn covers(name: &str, of: Plumage) -> bool {
    lies(name, of, &Spec::of(super::Start::Bird), DVec3::Z, DVec3::Z).is_some()
}

/// Small feathers all over the skin, those in front over those behind.
pub fn coat(
    out: &mut Plumes,
    (m, s, of): (&Model, &Spec, Plumage),
    (mesh, weights): (&Mesh, &[Weights]),
    (ahead, dir): (DVec3, DVec3),
    (eyes, beak): (&[Gaze], (DVec3, f64)),
) {
    if s.fur <= 0.0 || mesh.faces.is_empty() {
        return;
    }
    let rnd = |k: usize, n: i64| random([k as i64, n, 41], s.seed);
    let flows: Vec<Option<(DVec3, f64)>> = m
        .joints
        .iter()
        .map(|j| lies(&j.name, of, s, ahead, dir).map(|(d, l)| (d.normalize(), l)))
        .collect();
    let at = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    let mut sum = 0.0;
    let sums: Vec<f64> = mesh
        .faces
        .iter()
        .map(|f| {
            let q = &f.indices;
            for k in 1..q.len() - 1 {
                let (a, b) = (at(q[k]) - at(q[0]), at(q[k + 1]) - at(q[0]));
                sum += a.cross(b).length() / 2.0;
            }
            sum
        })
        .collect();
    // The corners of the skin by where they are: a feather goes along with what it lies on.
    const SQUARE: f64 = 0.04;
    let square = |p: DVec3| (p / SQUARE).floor().as_ivec3();
    let mut corners: HashMap<glam::IVec3, Vec<u32>> = HashMap::new();
    for i in 0..mesh.positions.len() as u32 {
        corners.entry(square(at(i))).or_default().push(i);
    }
    let below = |p: DVec3| -> Option<u32> {
        let c = square(p);
        let near = (-1..=1).flat_map(|x| {
            (-1..=1).flat_map(move |y| (-1..=1).map(move |z| c + glam::IVec3::new(x, y, z)))
        });
        near.filter_map(|c| corners.get(&c))
            .flatten()
            .copied()
            .min_by(|a, b| at(*a).distance(p).total_cmp(&at(*b).distance(p)))
    };
    // Strewn so that none is too near to another.
    const CELL: f64 = 0.06;
    let cell = |p: DVec3| (p / CELL).floor().as_ivec3();
    let mut taken: HashMap<glam::IVec3, Vec<(DVec3, f64)>> = HashMap::new();
    let tries = (sum * 22_000.0 / s.fur.powi(2)).clamp(20_000.0, 160_000.0) as usize;
    for k in 0..tries {
        let r = (k as f64 + rnd(k, 0)) / tries as f64;
        // In no order, or those next to each other would be tried one after the other.
        let r = (r * 7919.0).fract() * sum;
        let f = &mesh.faces[sums.partition_point(|s| *s <= r).min(sums.len() - 1)];
        let share: Vec<f64> = (0..f.indices.len())
            .map(|i| rnd(k, 1 + i as i64) + 0.02)
            .collect();
        let whole: f64 = share.iter().sum();
        let mix = |v: &dyn Fn(u32) -> DVec3| {
            let each = f.indices.iter().zip(&share);
            each.map(|(i, s)| v(*i) * *s).sum::<DVec3>() / whole
        };
        let p = mix(&at);
        let held = &weights[f.indices[0] as usize];
        let (mut way, mut long, mut much) = (DVec3::ZERO, 0.0, 0.0);
        for (j, w) in held {
            if let Some((d, l)) = flows[usize::from(*j)] {
                way += d * *w;
                long += l * w;
                much += w;
            }
        }
        if much < 0.45 {
            continue;
        }
        let near = eyes.iter().map(|g| g.c.distance(p) / g.r);
        let near = near.fold(f64::INFINITY, f64::min);
        let front = beak.0.distance(p) / beak.1.max(1e-6);
        // Small round the eyes and the beak.
        let small = step(1.15, 2.6, near).min(step(0.85, 1.9, front));
        if near < 1.18 || front < 0.9 {
            continue;
        }
        let long = long / much * s.fur * lerp(0.35, 1.0, small);
        let apart = long * 0.30;
        let c = cell(p);
        let reach = (apart / CELL).ceil() as i32;
        let free = (-reach..=reach).all(|x| {
            (-reach..=reach).all(|y| {
                (-reach..=reach).all(|z| {
                    let there = taken.get(&(c + glam::IVec3::new(x, y, z)));
                    there.is_none_or(|t| t.iter().all(|(q, a)| q.distance(p) > apart.min(*a)))
                })
            })
        });
        if !free {
            continue;
        }
        taken.entry(c).or_default().push((p, apart));
        let long = long * (0.9 + 0.2 * rnd(k, 13));
        let (up, _) = m.out(p);
        let stray = DVec3::from_array([10, 11, 12].map(|n| rnd(k, n) - 0.5)) * 0.28;
        let along = way.normalize_or(DVec3::NEG_Z) + stray;
        let along = (along - up * along.dot(up)).normalize_or(along);
        let line: [DVec3; 4] = std::array::from_fn(|i| {
            let t = i as f64 / 3.0;
            let q = p + along * long * t;
            // So far above the skin, whichever way that bends.
            let (o, d) = m.out(q);
            q + o * (long * (0.17 * t - 0.03) - d)
        });
        let all = line.map(|q| below(q).map_or(held, |i| &weights[i as usize]).clone());
        let c = mix(&|i| DVec3::from_array(mesh.colors[i as usize].map(f64::from)));
        let tone = 0.86 + 0.26 * rnd(k, 14);
        let q = Quill {
            line: &line,
            up,
            half: long * 0.30,
            cup: 0.22,
            vane: Vane::Round,
            held: &all,
        };
        out.put(&q, |t| {
            (c * tone * lerp(0.72, 1.06, step(0.2, 0.95, t))).to_array()
        });
    }
}

/// The long feathers of a tail, like a fan.
pub fn fan(out: &mut Plumes, s: &Spec, (at, way, up, r): (DVec3, DVec3, DVec3, f64), joint: usize) {
    if s.fan <= 0.0 {
        return;
    }
    let held: Weights = vec![(joint as u8, 1.0)];
    let long = 0.85 * s.fan;
    let side = up.cross(way).normalize_or(DVec3::X);
    const N: usize = 12;
    let dark = blend(s.fan_color, s.second, 0.55);
    for (row, (long, half, lift)) in [
        (long, 0.060, 0.0),
        (long * 0.50, 0.060, 0.55),
        (long * 0.46, 0.060, -0.75),
        (long * 0.28, 0.055, 0.9),
    ]
    .into_iter()
    .enumerate()
    {
        for i in 0..N {
            let x = i as f64 / (N - 1) as f64 * 2.0 - 1.0;
            let a = x * 0.30;
            let d = way * a.cos() + side * a.sin();
            // The middle ones on top.
            let root = at + side * x * r * 0.7 + up * (r * lift + 0.012 * (1.0 - x.abs()));
            let long = long * (1.0 - 0.10 * x * x);
            let line: Vec<DVec3> = (0..=6)
                .map(|k| {
                    let t = f64::from(k) / 6.0;
                    let fall = (0.35 * lift * r + 0.04 * long * t) * t;
                    root + d * long * t - up * fall
                })
                .collect();
            let q = Quill {
                line: &line,
                up,
                half: half * s.fan.sqrt() * (0.75 + 0.25 * s.bulk),
                cup: 0.10,
                vane: Vane::Long(x),
                held: std::slice::from_ref(&held),
            };
            out.put(&q, |t| match row {
                0 => blend(s.fan_color, dark, step(0.78, 0.86, t)),
                2 => blend(s.fan_color, s.belly, 0.5),
                _ => s.fan_color.map(|v| v * 0.92),
            });
        }
    }
}

/// Long feathers of the hand, the forearm and the upper arm.
const PRIMARIES: usize = 10;
const SECONDARIES: usize = 11;
const TERTIALS: usize = 7;

/// Wings with long feathers on bones like a bird's. Each feather behind the hand has a joint of
/// its own: folded they all point backwards, whichever way the bones go.
pub fn wings(out: &mut Plumes, m: &mut Model, p: &Plan) {
    let s = p.s;
    if s.wings <= 0.0 {
        return;
    }
    let c = p.wide[0];
    let w = 1.30 * s.wings;
    let o = s.wings_open;
    // Backwards along the trunk, and out of its back, when folded.
    let lie = |x: f64, v: [f64; 3]| DVec3::X * v[0] * x + p.back * v[1] + p.dir * v[2];
    let way = |x: f64, a: [f64; 3], b: [f64; 3]| {
        let v = lie(x, a)
            .normalize()
            .lerp(on(b[0] * x, b[1], b[2]).normalize(), o);
        v.normalize_or(DVec3::Y)
    };
    let top = s.wing_color;
    let dark = s.second;
    let under = blend(s.belly, s.wing_color, 0.35);
    for (x, of) in sides() {
        let a = p.chest.0
            + lie(
                x,
                [0.76 * c, if s.legs > 2 { 0.66 } else { 0.40 } * c, 0.12 * c],
            );
        let e = a + way(x, [-0.10, 0.20, -0.95], [0.82, 0.24, -0.44]) * 0.40 * w;
        let h = e + way(x, [0.31, -0.42, 0.85], [0.86, 0.06, 0.38]) * 0.44 * w;
        let arm = m.joint(format!("wing_{of}"), Some(p.chest.1), a);
        let fore = m.joint(format!("wing_fore_{of}"), Some(arm), e);
        let hand = m.joint(format!("wing_fan_{of}"), Some(fore), h);
        // Out of the upper side of the wing.
        let back = way(x, [0.87, 0.50, 0.0], [0.0, 1.0, 0.0]);
        let r = 0.036 * s.wings.sqrt() * p.strong;
        // The bones lie under the feathers.
        let sunk = back * -(1.1 + 1.6 * (1.0 - o)) * r;
        let skin = |_: f64| top.map(|v| v * 0.55);
        let bone = |a: DVec3, ra: f64, b: DVec3, rb: f64| -> Vec<(DVec3, f64)> {
            (0..=8)
                .map(|i| {
                    let t = f64::from(i) / 8.0;
                    (a.lerp(b, t) + sunk, lerp(ra, rb, step(0.0, 1.0, t)))
                })
                .collect()
        };
        let mut upper = vec![(a - lie(x, [0.5 * c, 0.1 * c, 0.0]), r * 1.6)];
        upper.extend(bone(a, r * 1.4, e, r * 0.8));
        m.hard.horn(&upper, skin, arm);
        m.hard.horn(&bone(e, r * 0.8, h, r * 0.6), skin, fore);
        for (at, r, j) in [(e, r * 0.85, fore), (h, r * 0.68, hand)] {
            m.hard
                .ball(at + sunk, DVec3::splat(r), DQuat::IDENTITY, j, skin);
        }

        // All in one plane with the way out of the wing, or it would twist when it opens.
        const FOLDED: [[f64; 3]; 4] = [
            [-0.020, -0.030, -1.0],
            [-0.032, -0.010, -1.0],
            [-0.044, 0.010, -1.0],
            [-0.056, 0.032, -1.0],
        ];
        const SPREAD: [[f64; 3]; 4] = [
            [0.96, 0.05, -0.26],
            [0.82, 0.02, -0.57],
            [0.56, 0.0, -0.83],
            [0.24, -0.02, -0.97],
        ];
        let fingers: Vec<(DVec3, usize)> = (0..4)
            .map(|f| {
                let d = way(x, FOLDED[f], SPREAD[f]);
                let j = m.joint(format!("wing_{}_{of}", f + 1), Some(hand), h);
                m.joint(format!("wing_tip_{}_{of}", f + 1), Some(j), h + d * w * 0.9);
                (d, j)
            })
            .collect();
        let palm = 0.20 * w;
        m.hard.horn(
            &bone(h, r * 0.6, h + fingers[0].0 * palm, r * 0.3),
            skin,
            fingers[0].1,
        );

        // Root, way, length and what holds each, from the tip of the wing inwards.
        let mut quills: Vec<(DVec3, DVec3, f64, Weights)> = Vec::new();
        for i in 0..PRIMARIES {
            let u = i as f64 / (PRIMARIES - 1) as f64;
            let f = (u * 3.0).min(2.999);
            let (k, t) = (f as usize, f.fract());
            let (a, b) = (&fingers[k], &fingers[k + 1]);
            let d = a.0.lerp(b.0, t).normalize();
            let long = w * lerp(0.80, 0.70, u) * (1.0 + 0.22 * (PI * (u * 0.85 + 0.12)).sin());
            let weights = vec![(a.1 as u8, 1.0 - t), (b.1 as u8, t)];
            let weights = weights.into_iter().filter(|w| w.1 > 1e-3).collect();
            quills.push((h + d * palm * (1.0 - u), d, long, weights));
        }
        for i in 0..SECONDARIES + TERTIALS {
            let first = i < SECONDARIES;
            let (from, to, t, on) = if first {
                let t = (i as f64 + 0.6) / SECONDARIES as f64;
                (h, e, t, fore)
            } else {
                let t = (i - SECONDARIES) as f64 / TERTIALS as f64;
                (e, a, t + 0.08, arm)
            };
            let all = i as f64 / (SECONDARIES + TERTIALS - 1) as f64;
            let at = from.lerp(to, t);
            let j = m.joint(format!("wing_quill_{}_{of}", i + 1), Some(on), at);
            let d = way(
                x,
                [-0.056, 0.032, -1.0],
                [lerp(0.20, 0.0, all), -0.03, -0.98],
            );
            let long = w * lerp(0.64, 0.46, all.powf(1.5));
            quills.push((at, d, long, vec![(j as u8, 1.0)]));
        }

        let many = quills.len() as f64;
        for (i, (root, d, long, held)) in quills.iter().enumerate() {
            // Those nearer to the body lie over the others.
            let over = back * 0.030 * w * (i as f64 / many - 0.5);
            let side = back.cross(*d).normalize_or(DVec3::X);
            let hand = i < PRIMARIES;
            // The edge ahead is the narrow one.
            let ahead = if x > 0.0 { 1.0 } else { -1.0 };
            let mut lay = |from: DVec3,
                           long: f64,
                           half: f64,
                           drop: f64,
                           vane,
                           paint: &dyn Fn(f64) -> Color| {
                let n = if long > 0.3 * w { 8 } else { 4 };
                let line: Vec<DVec3> = (0..=n)
                    .map(|k| {
                        let t = f64::from(k) / f64::from(n);
                        // Bent a little backwards and down.
                        from + *d * long * t - back * (drop + 0.05 * long * (1.0 - o)) * t * t
                            + side * -ahead * 0.05 * long * t * t * f64::from(u8::from(hand))
                    })
                    .collect();
                let q = Quill {
                    line: &line,
                    up: back,
                    half,
                    cup: 0.10,
                    vane,
                    held: std::slice::from_ref(held),
                };
                out.put(&q, paint);
            };
            let tone = 0.92 + 0.16 * random([i as i64, 5, 43], s.seed);
            let bars = |t: f64| {
                let bar = step(0.25, 0.6, (t * 34.0).sin()) * s.stripes * 0.6;
                blend(
                    blend(top, dark, 0.35 + 0.65 * step(0.45, 0.85, t)),
                    dark,
                    bar,
                )
                .map(|v| v * tone)
            };
            let wide = w * if hand { 0.046 } else { 0.043 };
            lay(
                *root + over,
                *long,
                wide,
                0.05 * long,
                Vane::Long(ahead),
                &bars,
            );
            // Shorter ones over their roots, above and below.
            let lift = back * (r * 0.55 + 0.004 * w);
            let pale =
                |v: f64| move |t: f64| blend(top, dark, 0.25 * (1.0 - t)).map(|k| k * v * tone);
            for (k, (share, far, high)) in
                [(0.44, 0.0, 0.4), (0.27, -0.03, 0.75), (0.17, -0.06, 1.05)]
                    .into_iter()
                    .enumerate()
            {
                let long = w * share * lerp(0.8, 1.0, long / w);
                let from = *root + over * 0.6 + lift * high + *d * far * w;
                lay(
                    from,
                    long,
                    w * 0.040,
                    r * high * 0.8,
                    Vane::Round,
                    &pale(0.95 + 0.10 * k as f64),
                );
                if k == 2 {
                    // Over the bone itself, and half way to the next.
                    let next = quills.get(i + 1).map_or(*root, |q| q.0);
                    let from = root.lerp(next, 0.5) + lift * 1.4 - *d * 0.085 * w;
                    lay(
                        from,
                        long * 0.85,
                        w * 0.036,
                        r * 1.0,
                        Vane::Round,
                        &pale(1.12),
                    );
                }
            }
            for (share, high, far) in [(0.42, 0.55, 0.0), (0.2, 0.8, -0.04)] {
                let from = *root + over * 0.6 - lift * high + *d * far * w;
                lay(
                    from,
                    (w * share).min(long * 0.8 * share / 0.42),
                    w * 0.040,
                    r * high * 0.5,
                    Vane::Round,
                    &|t| under.map(|v| v * lerp(0.7, 1.0, t)),
                );
            }
        }
    }
}

/// An upper and a lower beak; long ones are straight, short ones hooked.
pub fn beak(
    m: &mut Model,
    s: &Spec,
    k: f64,
    from: crate::animal::From,
    (head, jaw): (usize, usize),
) {
    if s.beak <= 0.0 {
        return;
    }
    let long = 0.95 * k * s.beak;
    let hook = (1.5 - 0.6 * s.beak).clamp(0.04, 1.0);
    let thick = k * (0.72 + 0.28 * s.beak.min(1.5));
    for (upper, joint) in [(true, head), (false, jaw)] {
        const N: usize = 16;
        let long = if upper {
            long
        } else {
            long * lerp(0.97, 0.66, hook)
        };
        let middle = |t: f64| {
            let fall = if upper {
                0.10 * t + hook * 0.48 * t.powf(3.2)
            } else {
                0.0
            };
            from(
                0.66 * k
                    + (long + 0.1 * k) * (t - if upper { 0.16 * hook * t.powi(4) } else { 0.0 }),
                if upper { -0.20 } else { -0.43 } * k - fall * thick,
                0.0,
            )
        };
        let rings: Vec<_> = (0..=N)
            .map(|i| {
                let t = i as f64 / N as f64;
                let way = middle((t + 0.03).min(1.0)) - middle((t - 0.03).max(0.0));
                let way = way.normalize_or(DVec3::Z);
                let turn = DQuat::from_mat3(&DMat3::from_cols(DVec3::X, way.cross(DVec3::X), way));
                let thin = (1.0 - t.powf(1.5)).max(0.03);
                let size = if upper {
                    [
                        0.31 * thick * thin.powf(0.9),
                        0.27 * thick * thin.powf(0.75),
                    ]
                } else {
                    [0.27 * thick * thin.powf(0.8), 0.12 * thick * thin.powf(0.7)]
                };
                let tip = blend(
                    s.beak_color,
                    s.beak_color.map(|v| v * 0.35),
                    step(0.6, 1.0, t),
                );
                (middle(t), size, turn, tip)
            })
            .collect();
        m.hard.rings(&rings, joint);
    }
}

/// Colours the skin that these joints hold.
pub fn tint(
    mesh: &mut Mesh,
    m: &Model,
    weights: &[Weights],
    color: Color,
    of: impl Fn(&str) -> bool,
) {
    let of: Vec<bool> = m.joints.iter().map(|j| of(&j.name)).collect();
    let to = Vec3::from_array(paint(color));
    for (c, w) in mesh.colors.iter_mut().zip(weights) {
        let share: f64 = w.iter().filter(|w| of[usize::from(w.0)]).map(|w| w.1).sum();
        *c = Vec3::from_array(*c)
            .lerp(to, step(0.35, 0.65, share) as f32)
            .to_array();
    }
}

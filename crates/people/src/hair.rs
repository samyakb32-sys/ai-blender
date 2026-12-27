//! Hair as many thin locks that lie over the head and hang from it.

use crate::look::{window, Surface, SOLID};
use crate::near::Near;
use crate::sheet::{Sheet, Weights};
use crate::{head, paint, step, Beard, Body, Color, Look, Part};
use engine3d_geometry::noise::random;
use glam::{DQuat, DVec3};
use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HairStyle {
    Bald,
    Buzz,
    Short,
    Bob,
    Long,
    Ponytail,
    Bun,
    Curly,
}

/// The middle of the skull.
fn center(body: &Body) -> DVec3 {
    let (head, crown) = (body.at("head"), body.at("crown"));
    let eye = body.at("eye_l");
    DVec3::new(
        0.0,
        eye.y + 0.25 * (crown.y - eye.y),
        head.z.midpoint(crown.z) - 0.005 * body.size,
    )
}

/// How far above the hairline a point of the head is, metres.
pub(crate) fn hairline(body: &Body, p: DVec3) -> f64 {
    let c = center(body);
    let (crown, eye) = (body.at("crown"), body.at("eye_l"));
    let tall = crown.y - eye.y;
    let d = p - c;
    // 0 ahead, 1 behind; the line runs from the forehead over the ears to the neck.
    let turn = d.x.abs().atan2(d.z) / std::f64::consts::PI;
    let line = [
        (0.0, 0.62),
        (0.16, 0.60),
        (0.27, 0.42),
        (0.34, 0.05),
        (0.42, 0.0),
        (0.47, 0.05),
        (0.56, 0.05),
        (0.62, -0.35),
        (0.72, -0.62),
        (1.0, -0.72),
    ];
    let k = line
        .iter()
        .position(|l| turn <= l.0)
        .unwrap_or(line.len() - 1)
        .max(1);
    let (a, b) = (line[k - 1], line[k]);
    let y = a.1 + (b.1 - a.1) * step(a.0, b.0, turn);
    p.y - (eye.y + y * tall)
}

/// A flat strip along a path that [`crate::look::strands`] cuts into so many `hairs`. Twice as
/// many steps as the path has, on a smooth curve. `weights` gets each place and how far along it
/// is, 0 to 1.
pub(crate) fn lock(
    s: &mut Sheet,
    path: &[DVec3],
    half: &[f64],
    hairs: usize,
    out: impl Fn(usize) -> DVec3,
    color: [f32; 3],
    weights: impl Fn(DVec3, f64) -> Weights,
) {
    let first = s.points.len() as u32;
    let k = s.faces.len();
    let n = path.len() - 1;
    let at = |i: usize| path[i.min(n)];
    // Each lies a little differently, or they would look like one sheet.
    let tilt = (random([k as i64, 1, 77], 5) - 0.5) * 0.45;
    for j in 0..=2 * n {
        let (i, mid) = (j / 2, j % 2 == 1);
        let (p, along, up, wide) = if mid {
            let (a, b) = (at(i.saturating_sub(1)), at(i + 2));
            let p = (at(i) + at(i + 1)) * 0.5625 - (a + b) * 0.0625;
            let up = out(i) + out(i + 1);
            (p, at(i + 1) - at(i), up, (half[i] + half[i + 1]) / 2.0)
        } else {
            let along = at(i + 1) - at(i.saturating_sub(1));
            (at(i), along, out(i), half[i])
        };
        let along = along.normalize_or(DVec3::NEG_Y);
        let side = along.cross(up).normalize_or(DVec3::X);
        let side = DQuat::from_axis_angle(along, tilt) * side;
        let w = weights(p, j as f64 / (2 * n) as f64);
        s.points.extend([p - side * wide, p + side * wide]);
        s.weights.extend([w.clone(), w]);
    }
    let (u0, u1) = window(hairs, k);
    for j in 0..2 * n as u32 {
        let a = first + 2 * j;
        s.faces.push(vec![a, a + 1, a + 3, a + 2]);
        let v = |j: u32| j as f32 / (2 * n) as f32;
        let (v0, v1) = (v(j), v(j + 1));
        s.uvs.push(vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        s.paint.push(color);
    }
}

/// A roof-shaped strip along a path, for what is seen from close by the skin it lies on. `across`
/// is where its sides are in the picture. `weights` as in [`lock`].
pub(crate) fn ridge(
    s: &mut Sheet,
    path: &[DVec3],
    (half, arch): (&[f64], f64),
    across: [f32; 2],
    out: impl Fn(usize) -> DVec3,
    color: [f32; 3],
    weights: impl Fn(DVec3, f64) -> Weights,
) {
    let first = s.points.len() as u32;
    let n = path.len();
    for i in 0..n {
        let along = path[(i + 1).min(n - 1)] - path[i.saturating_sub(1)];
        let up = out(i);
        let side = along.cross(up).normalize_or(DVec3::X);
        let up = side.cross(along).normalize_or(up);
        let w = weights(path[i], i as f64 / (n - 1) as f64);
        for (a, b) in [(-1.0, 0.0), (0.0, arch), (1.0, 0.0)] {
            s.points
                .push(path[i] + side * half[i] * a + up * half[i] * b);
            s.weights.push(w.clone());
        }
    }
    for i in 0..n as u32 - 1 {
        for k in 0..2 {
            let a = first + 3 * i + k;
            s.faces.push(vec![a, a + 1, a + 4, a + 3]);
            let u = |k: u32| across[0] + (across[1] - across[0]) * k as f32 / 2.0;
            let (u0, u1) = (u(k), u(k + 1));
            let step = 1.0 / (n - 1) as f32;
            let (v0, v1) = (i as f32 * step, (i + 1) as f32 * step);
            s.uvs.push(vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
            s.paint.push(color);
        }
    }
}

struct Root {
    at: DVec3,
    out: DVec3,
}

/// Places spread over the skin where `keep` says how likely one is.
fn roots(body: &Body, count: usize, seed: u64, keep: impl Fn(DVec3, usize) -> f64) -> Vec<Root> {
    let (skin, from) = body.sheet("body", |k| {
        let i = body.data.faces[k][0] as usize;
        body.data.weights[i]
            .iter()
            .any(|w| body.data.bones[usize::from(w.0)] == "head")
    });
    let normals = skin.normals();
    let mut sums = Vec::with_capacity(skin.faces.len());
    let mut sum = 0.0;
    for f in &skin.faces {
        let p = |k: usize| skin.points[f[k] as usize];
        let mid = (p(0) + p(1) + p(2) + p(3)) / 4.0;
        let area = (p(2) - p(0)).cross(p(3) - p(1)).length() / 2.0;
        let most = f
            .iter()
            .map(|i| keep(skin.points[*i as usize], from[*i as usize] as usize));
        let most = most.fold(keep(mid, from[f[0] as usize] as usize), f64::max);
        sum += area * if most > 0.0 { 1.0 } else { 0.0 };
        sums.push(sum);
    }
    let mut out = Vec::with_capacity(count);
    for k in 0..count * 4 {
        if out.len() == count {
            break;
        }
        let r = |n: i64| random([k as i64, n, 11], seed);
        let at = (r(0) * sum).min(sum * (1.0 - 1e-12));
        let f = sums.partition_point(|s| *s <= at).min(sums.len() - 1);
        let face = &skin.faces[f];
        let (u, v) = (r(1), r(2));
        let mix = |of: &[DVec3]| {
            let q = |k: usize| of[face[k] as usize];
            q(0).lerp(q(1), u).lerp(q(3).lerp(q(2), u), v)
        };
        let p = mix(&skin.points);
        if keep(p, from[face[0] as usize] as usize) > r(3) {
            out.push(Root {
                at: p,
                out: mix(&normals).normalize_or(DVec3::Y),
            });
        }
    }
    out
}

struct Grower<'a> {
    /// Cut off below this height.
    cut: f64,
    body: &'a Body<'a>,
    solid: &'a Near,
    center: DVec3,
    color: Color,
    seed: u64,
}

impl Grower<'_> {
    fn weights(&self) -> impl Fn(DVec3, f64) -> Weights + '_ {
        let id = |n: &str| {
            self.body
                .data
                .bones
                .iter()
                .position(|b| b == n)
                .unwrap_or(0) as u8
        };
        let (head, neck, chest) = (id("head"), id("neck"), id("upper_chest"));
        let top = self.body.at("head").y;
        let size = self.body.size;
        move |p, _| {
            // What lies on the shoulders stays with them.
            let t = step(0.0, 0.2, (top - p.y) / size - 0.02);
            let all = [
                (head, 1.0 - t),
                (neck, t * (1.0 - t) * 0.5),
                (chest, t * (0.5 + 0.5 * t)),
            ];
            let sum: f64 = all.iter().map(|w| w.1).sum();
            all.iter()
                .filter(|w| w.1 > 1e-4)
                .map(|w| (w.0, w.1 / sum))
                .collect()
        }
    }

    fn shade(&self, k: usize) -> [f32; 3] {
        let r = random([k as i64, 5, 5], self.seed);
        let q = random([k as i64 / 7, 6, 5], self.seed);
        paint(self.color.map(|v| v * (0.76 + 0.3 * r + 0.18 * q) + 0.002))
    }

    /// One lock from a root: `flow` turns the direction at each step (place, direction, share of
    /// the length).
    #[allow(clippy::too_many_arguments)]
    fn grow(
        &self,
        s: &mut Sheet,
        k: usize,
        root: &Root,
        (long, steps, half, hairs): (f64, usize, f64, usize),
        gap: impl Fn(f64) -> f64,
        first: DVec3,
        flow: impl Fn(DVec3, DVec3, f64) -> DVec3,
    ) {
        let (mut p, mut dir) = (root.at, first.normalize_or(DVec3::NEG_Y));
        let (mut path, mut ups) = (vec![p], vec![root.out]);
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            // Shorter ones at first, round the head.
            let step = long / steps as f64 * (0.65 + 0.7 * (t - 0.5 / steps as f64));
            dir = flow(p, dir, t).normalize_or(dir);
            // It slides over what it lies on, forward or back off the shoulders.
            if let Some((q, n)) = self.solid.find(p).filter(|f| f.1.y > 0.25) {
                if (p - q).dot(n) < gap(t) + step && p.y < self.body.at("neck").y {
                    let off = DVec3::Z
                        * if p.z > self.center.z - 0.01 {
                            0.9
                        } else {
                            -0.9
                        };
                    let along = dir + off * n.y;
                    dir = (along - n * along.dot(n)).normalize_or(dir);
                }
            }
            let next = self.solid.clear(p + dir * step, gap(t));
            p += (next - p).normalize_or(dir) * step;
            path.push(p);
            let up = self.solid.find(p).map_or_else(
                || DVec3::new(p.x - self.center.x, 0.0, p.z - self.center.z).normalize_or(root.out),
                |f| f.1,
            );
            ups.push(up);
        }
        trim(
            &mut path,
            &mut ups,
            self.cut + (random([k as i64, 8, 5], self.seed) - 0.5) * CUT,
        );
        // Where it was pushed aside it has a kink.
        for _ in 0..2 {
            for i in 1..steps {
                let p = path[i] * 0.5 + (path[i - 1] + path[i + 1]) * 0.25;
                path[i] = self.solid.clear(p, gap(i as f64 / steps as f64));
            }
        }
        // A single lock across the bare throat looks like a crack.
        let (neck, low) = (
            self.body.at("neck"),
            self.body.at("head").y - 0.045 * self.body.size,
        );
        let astray = |p: &DVec3| p.y < low && p.z > neck.z && p.x.abs() < 0.05 * self.body.size;
        if steps > 7 && path.iter().any(astray) {
            return;
        }
        // Long locks stay wide nearly to the end, or the ends would look like wires.
        let (blunt, least) = if steps > 7 { (8, 0.6) } else { (3, 0.04) };
        let widths: Vec<f64> = (0..=steps)
            .map(|i| {
                let t = i as f64 / steps as f64;
                half * (0.6 + 0.4 * (t * 4.0).min(1.0)) * (1.0 - t.powi(blunt)).max(least)
            })
            .collect();
        let color = self.shade(k);
        lock(s, &path, &widths, hairs, |i| ups[i], color, self.weights());
    }
}

/// How evenly it is cut, metres.
const CUT: f64 = 0.014;

/// Ends a path where it first comes below a height, with as many points as before.
fn trim(path: &mut [DVec3], ups: &mut [DVec3], low: f64) {
    let Some(i) = path.windows(2).position(|w| w[1].y < low && w[0].y > low) else {
        return;
    };
    let part = (path[i].y - low) / (path[i].y - path[i + 1].y);
    let n = path.len() - 1;
    let (was, up) = (path.to_vec(), ups.to_vec());
    for k in 0..=n {
        let at = (i as f64 + part) * k as f64 / n as f64;
        let j = (at as usize).min(n - 1);
        let t = at - j as f64;
        path[k] = was[j].lerp(was[j + 1], t);
        ups[k] = up[j].lerp(up[j + 1], t).normalize_or(up[j]);
    }
}

/// A joint that carries hair: its name, what it hangs from and where it is.
pub(crate) struct Loose {
    pub name: String,
    pub parent: usize,
    pub at: DVec3,
}

/// Where a point is along a chain: at 0 the first joint, at 1 the second.
struct Along {
    chains: usize,
    long: usize,
    /// The chain a point goes with (between two: in part with both).
    side: Box<dyn Fn(DVec3) -> f64>,
    along: Box<dyn Fn(DVec3) -> f64>,
}

/// Joints for the hair whose locks begin at these points of the sheet, and the weights that go
/// with them.
fn chains(s: &mut Sheet, locks: &[usize], body: &Body, a: &Along) -> Vec<Loose> {
    let bones = body.data.bones.len();
    let head = body.data.bones.iter().position(|b| b == "head");
    let head = head.unwrap_or(0);
    let last = (a.chains - 1) as f64;
    let first = locks.first().copied().unwrap_or(s.points.len());
    // A lock goes with the same chains all the way, or it would be torn between them.
    let mut spots: Vec<(f64, f64)> = Vec::with_capacity(s.points.len() - first);
    for (k, from) in locks.iter().enumerate() {
        let to = locks.get(k + 1).copied().unwrap_or(s.points.len());
        let own = &s.points[*from..to];
        let (mut sum, mut all) = (0.0, 1e-9);
        for p in own {
            let w = (a.along)(*p).clamp(0.01, 1.5);
            sum += (a.side)(*p).clamp(0.0, last) * w;
            all += w;
        }
        spots.extend(own.iter().map(|p| (sum / all, (a.along)(*p))));
    }
    let mut out: Vec<Loose> = Vec::new();
    for c in 0..a.chains {
        for j in 0..a.long {
            let (mut sum, mut all) = (DVec3::ZERO, 0.0);
            for (p, (x, y)) in s.points[first..].iter().zip(&spots) {
                let w = (1.0 - (x - c as f64).abs()).max(0.0)
                    * (1.0 - (y - j as f64).abs() * 4.0).max(0.0);
                sum += *p * w;
                all += w;
            }
            // Where nothing hangs it goes on from the joint before.
            let before = out.last().filter(|_| j > 0).map(|l| l.at);
            let at = if all > 1e-3 {
                sum / all
            } else {
                before.map_or(body.at("head"), |b| b - DVec3::Y * 0.05 * body.size)
            };
            out.push(Loose {
                name: format!("hair_{}_{}", c + 1, j + 1),
                parent: if j == 0 { head } else { bones + out.len() - 1 },
                at,
            });
        }
    }
    let id = |c: usize, j: usize| (bones + c * a.long + j) as u8;
    for (k, (x, y)) in spots.into_iter().enumerate().map(|(k, q)| (k + first, q)) {
        if y <= -0.5 {
            s.weights[k] = vec![(head as u8, 1.0)];
            continue;
        }
        let (c, u) = (
            (x.floor() as usize).min(a.chains - 1),
            step(0.0, 1.0, x.fract()),
        );
        // Halfway between two joints it goes with the upper one alone.
        let y = (y - 0.5).clamp(-1.0, (a.long - 1) as f64);
        let (j, v) = (y.floor(), step(0.0, 1.0, y - y.floor()));
        let mut w: Weights = Vec::new();
        for (c, u) in [(c, 1.0 - u), (c + 1, u)] {
            for (j, v) in [(j, 1.0 - v), (j + 1.0, v)] {
                if u * v > 1e-4 {
                    let to = if j < 0.0 {
                        head as u8
                    } else {
                        id(c, j as usize)
                    };
                    match w.iter_mut().find(|w| w.0 == to) {
                        Some(w) => w.1 += u * v,
                        None => w.push((to, u * v)),
                    }
                }
            }
        }
        s.weights[k] = w;
    }
    out
}

pub(crate) fn parts(body: &Body, look: &Look, solid: &Near, out: &mut Vec<Part>) -> Vec<Loose> {
    let mut loose = Vec::new();
    let size = body.size;
    let c = center(body);
    let g = Grower {
        cut: match look.hair {
            HairStyle::Bob => body.at("neck").y + 0.035 * size,
            _ => f64::NEG_INFINITY,
        },
        body,
        solid,
        center: c,
        color: look.hair_color,
        seed: look.seed,
    };
    let mut s = Sheet::default();
    let scalp = |p: DVec3, i: usize| {
        step(-0.002 * size, 0.006 * size, hairline(body, p))
            * (1.0 - step(0.2, 0.5, body.data.mask("ears", i)))
    };
    let part = if random([1, 2, 3], look.seed) < 0.5 {
        -1.0
    } else {
        1.0
    } * 0.022
        * size;
    let (crown, eye) = (body.at("crown"), body.at("eye_l"));
    let rnd = |k: usize, n: i64| random([k as i64, n, 21], look.seed);
    // Hair keeps out of the face: how much it must go aside here, and where to.
    let aside = |p: DVec3, to: f64| {
        let d = (p - c) / size;
        let ahead = step(0.03, 0.06, d.z);
        let low = step(0.98, 0.8, (p.y - eye.y) / (crown.y - eye.y));
        let within = step(0.078, 0.06, d.x * to);
        (
            ahead * low * within,
            DVec3::new(to, -0.3, -0.35).normalize(),
        )
    };
    match look.hair {
        HairStyle::Bald | HairStyle::Buzz => {}
        HairStyle::Short => {
            for (k, r) in roots(body, 2700, look.seed, scalp).iter().enumerate() {
                let up = step(0.2, 0.9, r.out.y);
                // On top forward and to one side, else down.
                let to = part.signum();
                let ahead = step(-0.6, 0.6, r.out.z);
                let comb = DVec3::new(
                    -to * 0.75 * up,
                    0.1 - 0.9 * (1.0 - up),
                    (0.35 + 0.35 * ahead) * up - 0.45 * (1.0 - up),
                );
                let jitter = DVec3::new(rnd(k, 1) - 0.5, rnd(k, 2) - 0.5, rnd(k, 3) - 0.5) * 0.5;
                let long = (0.017 + 0.028 * up) * (0.8 + 0.4 * rnd(k, 4)) * size;
                let lift = (0.002 + (0.003 + 0.011 * up) * rnd(k, 5)) * size;
                let gap = move |t: f64| lift * (0.3 + 0.7 * t.min(0.5) * 2.0);
                let first = comb + jitter + r.out * (0.35 + 0.5 * up);
                g.grow(
                    &mut s,
                    k,
                    r,
                    (long, 4, 0.0032 * size, 17),
                    gap,
                    first,
                    |_, d, t| d + (comb + jitter - d) * 0.4 + DVec3::NEG_Y * 0.15 * t,
                );
            }
        }
        HairStyle::Bob | HairStyle::Long => {
            let end = if look.hair == HairStyle::Bob {
                body.at("neck").y + 0.035 * size
            } else {
                body.at("upper_chest").y + 0.1 * size
            };
            let mut locks = Vec::new();
            // More along the parting, or a bald line would show.
            let line = |p: DVec3, i: usize| {
                scalp(p, i) * (1.0 - (p.x - part).abs() / (0.012 * size)).max(0.0).powi(2)
            };
            let mut all = roots(body, 1850, look.seed, scalp);
            all.extend(roots(body, 700, look.seed + 7, line));
            for (k, r) in all.iter().enumerate() {
                let to = if r.at.x - part >= 0.0 { 1.0 } else { -1.0 };
                let up = step(0.1, 0.8, r.out.y);
                let long =
                    (r.at.y - end + 0.05 * size * up + 0.022 * size * (rnd(k, 1) - 0.5)) * 1.03;
                let lift = (0.002 + 0.011 * rnd(k, 2).sqrt()) * size;
                let first =
                    DVec3::new(to, 0.0, -0.35) * up + r.out * 0.6 + DVec3::NEG_Y * (1.0 - up);
                let wave = rnd(k / 9, 3) * TAU;
                let steps = if look.hair == HairStyle::Bob { 8 } else { 11 };
                let gap = move |t: f64| 0.0018 * size + lift * crate::step(0.0, 0.35, t);
                locks.push(s.points.len());
                g.grow(
                    &mut s,
                    k,
                    r,
                    (long.max(0.03 * size), steps, 0.0045 * size, 26),
                    gap,
                    first,
                    |p, d, t| {
                        let sway = DVec3::new((t * 7.0 + wave).sin(), 0.0, (t * 7.0 + wave).cos())
                            * 0.12
                            * t;
                        // Below the chin it comes in towards the neck.
                        let chin = step(
                            0.02 * size,
                            -0.05 * size,
                            p.y - body.at("head").y + 0.03 * size,
                        );
                        let sway = sway
                            - DVec3::X
                                * ((p.x.abs() - 0.075 * size) / (0.05 * size)).clamp(0.0, 1.0)
                                * to
                                * chin
                                * 0.5;
                        let back = DVec3::Z * -0.25 * step(0.0, 0.03 * size, p.z - c.z) * (1.0 - t);
                        let (much, way) = aside(p, to);
                        let free = d * 0.45 + DVec3::NEG_Y * (0.5 + 0.35 * t) + sway + back;
                        free.normalize_or(d).lerp(way, 0.92 * much)
                    },
                );
            }
            // Cut hair ends all at once, not hair by hair.
            let blunt = if look.hair == HairStyle::Bob {
                0.7
            } else {
                0.85
            };
            s.uvs.iter_mut().flatten().for_each(|uv| uv[1] *= blunt);
            let long = if look.hair == HairStyle::Bob { 2 } else { 3 };
            let top = eye.y - 0.005 * size;
            let each = (top - end) / (long as f64 + 0.3);
            let a = Along {
                chains: 7,
                long,
                // Around the back from one cheek to the other.
                side: Box::new(move |p| {
                    let turn = (p.x - c.x).atan2(c.z - p.z).to_degrees();
                    turn / 42.0 + 3.0
                }),
                along: Box::new(move |p| (top - p.y) / each),
            };
            loose = chains(&mut s, &locks, body, &a);
        }
        HairStyle::Ponytail | HairStyle::Bun => {
            let bun = look.hair == HairStyle::Bun;
            let dir = if bun {
                DVec3::new(0.0, 0.75, -1.0)
            } else {
                DVec3::new(0.0, 0.42, -1.0)
            };
            let dir = dir.normalize();
            // Where all the hair meets.
            let mut tie = c;
            for _ in 0..80 {
                tie += dir * 0.004 * size;
                if solid
                    .find(tie)
                    .is_some_and(|(q, n)| (tie - q).dot(n) > 0.006 * size)
                {
                    break;
                }
            }
            for (k, r) in roots(body, 1900, look.seed, scalp).iter().enumerate() {
                let far = tie - r.at;
                let long = far.length() * 1.12;
                let lift = (0.002 + 0.007 * rnd(k, 2)) * size;
                let gap = move |t: f64| lift * (t * 5.0).min(1.0);
                g.grow(
                    &mut s,
                    k,
                    r,
                    (long, 6, 0.0040 * size, 24),
                    gap,
                    far + r.out * 0.03,
                    |p, d, _| d * 0.2 + (tie - p).normalize_or(d),
                );
            }
            let away = solid.find(tie).map_or(dir, |f| f.1);
            if bun {
                let (r, mid) = (0.03 * size, tie + away * 0.02 * size);
                for k in 0..420 {
                    // Circles around a ball, each tilted a little.
                    let axis = (away
                        + DVec3::new(rnd(k, 1) - 0.5, rnd(k, 2) - 0.5, rnd(k, 3) - 0.5) * 0.7)
                        .normalize();
                    let side = axis.any_orthonormal_vector();
                    let h = (rnd(k, 4) * 2.0 - 1.0) * 0.96;
                    let start = rnd(k, 5) * TAU;
                    let at = |i: usize| {
                        let q = DQuat::from_axis_angle(axis, start + i as f64 * 0.32);
                        (axis * h * 0.8 + q * side * (1.0 - h * h).sqrt()).normalize_or(axis)
                    };
                    let path: Vec<DVec3> = (0..9)
                        .map(|i| mid + at(i) * r * (0.96 + 0.07 * rnd(k, 6)))
                        .collect();
                    let half: Vec<f64> = (0..9)
                        .map(|i| 0.0032 * size * (i as f64 * 0.35 + 0.1).sin().max(0.1))
                        .collect();
                    lock(&mut s, &path, &half, 20, at, g.shade(k), g.weights());
                }
            } else {
                let end = body.at("upper_chest").y + 0.17 * size;
                let long = tie.y - end + 0.05 * size;
                let mut locks = Vec::new();
                for k in 0..480 {
                    let turn = rnd(k, 1) * TAU;
                    let side = away.any_orthonormal_vector();
                    let around = DQuat::from_axis_angle(away, turn) * side;
                    let wide = rnd(k, 2).sqrt();
                    let root = Root {
                        at: tie + around * 0.008 * size * wide,
                        out: around,
                    };
                    let long = long * (0.82 + 0.25 * rnd(k, 3));
                    let first = away + around * 0.12 * wide + DVec3::Y * 0.1;
                    let gap = move |_| 0.004 * size;
                    let to = tie + away * 0.045 * size;
                    let wave = rnd(k / 12, 4) * TAU;
                    locks.push(s.points.len());
                    g.grow(
                        &mut s,
                        k,
                        &root,
                        (long, 11, 0.0045 * size, 26),
                        gap,
                        first,
                        |p, d, t| {
                            let mid = DVec3::new(to.x - p.x, 0.0, to.z - p.z) / (0.05 * size);
                            let fan = around * wide * (0.10 - 0.14 * t) + mid * 0.12;
                            let sway =
                                DVec3::new((t * 6.0 + wave).sin(), 0.0, (t * 6.0 + wave).cos())
                                    * 0.06;
                            d * 0.6 + DVec3::NEG_Y * (0.16 + 0.55 * t) + fan + sway
                        },
                    );
                }
                let each = long / 4.3;
                let a = Along {
                    chains: 1,
                    long: 4,
                    side: Box::new(|_| 0.0),
                    along: Box::new(move |p| (p - tie).length() / each),
                };
                loose = chains(&mut s, &locks, body, &a);
                band(&mut s, tie + away * 0.012 * size, away, 0.0115 * size, &g);
            }
        }
        HairStyle::Curly => {
            for (k, r) in roots(body, 2500, look.seed, scalp).iter().enumerate() {
                let long = (0.05 + 0.03 * rnd(k, 1)) * size;
                let (a, b) = (r.out.any_orthonormal_vector(), rnd(k, 2) * TAU);
                let c = r.out.cross(a);
                let turns = 1.6 + rnd(k, 3);
                let ahead = step(0.5, 0.9, r.out.z) * 0.5;
                let drift = DVec3::new(rnd(k, 4) - 0.5, rnd(k, 5) - 0.4, rnd(k, 6) - 0.5) * 0.5;
                let at = |i: usize| {
                    let t = i as f64 / 8.0;
                    let q = b + turns * TAU * t;
                    let curl = (a * q.cos() + c * q.sin()) * 0.0062 * size * (t * 5.0).min(1.0);
                    r.at + (r.out + DVec3::Y * 0.25 * ahead + drift * t) * long * t * 0.75 + curl
                };
                let path: Vec<DVec3> = (0..=8).map(at).collect();
                let half: Vec<f64> = (0..=8)
                    .map(|i| 0.0030 * size * (1.0 - (i as f64 / 8.0).powi(4)).max(0.1))
                    .collect();
                lock(&mut s, &path, &half, 9, |_| r.out, g.shade(k), g.weights());
            }
        }
    }
    if look.beard == Beard::Full {
        let mid = head::mouth(body);
        let far = body.at("eye_l").x - body.at("eye_r").x;
        let grows = |p: DVec3, i: usize| {
            let d = body.data;
            head::beard(body, p, mid, far, d.mask("lips", i), d.mask("ears", i))
                * (1.0 - d.mask("inside-mouth", i))
        };
        let color = look.hair_color.map(|v| v * 0.85);
        let cut = f64::NEG_INFINITY;
        let g = Grower { color, cut, ..g };
        for (k, r) in roots(body, 2200, look.seed + 1, grows).iter().enumerate() {
            let chin = step(0.0, -0.05 * size, r.at.y - mid.y);
            let long = (0.0095 + 0.016 * chin) * (0.7 + 0.6 * rnd(k, 1)) * size;
            let first = r.out * 0.5 + DVec3::NEG_Y + DVec3::X * (rnd(k, 2) - 0.5) * 0.6;
            let gap = move |t: f64| (0.001 + 0.006 * t * chin) * size;
            g.grow(
                &mut s,
                k,
                r,
                (long, 3, 0.0013 * size, 5),
                gap,
                first,
                |_, d, _| d + DVec3::NEG_Y * 0.3,
            );
        }
    }
    if s.faces.is_empty() {
        return loose;
    }
    let (mesh, weights) = s.mesh("hair");
    out.push(Part {
        name: "hair",
        mesh,
        weights,
        shapes: Vec::new(),
        color: [1.0; 3],
        roughness: 0.42,
        double_sided: true,
        surface: Surface::Strands,
    });
    loose
}

/// What holds a ponytail together.
fn band(s: &mut Sheet, at: DVec3, axis: DVec3, r: f64, g: &Grower) {
    let side = axis.any_orthonormal_vector();
    let first = s.points.len() as u32;
    let (n, m) = (20u32, 6u32);
    let w = g.weights()(at, 0.0);
    for i in 0..n {
        let out = DQuat::from_axis_angle(axis, f64::from(i) / f64::from(n) * TAU) * side;
        for k in 0..m {
            let (b, a) = (f64::from(k) / f64::from(m) * TAU).sin_cos();
            s.points
                .push(at + out * (r + 0.35 * r * a) + axis * 0.45 * r * b);
            s.weights.push(w.clone());
        }
    }
    for i in 0..n {
        for k in 0..m {
            let id = |i: u32, k: u32| first + (i % n) * m + k % m;
            s.faces
                .push(vec![id(i, k), id(i + 1, k), id(i + 1, k + 1), id(i, k + 1)]);
            s.uvs.push(vec![SOLID; 4]);
            s.paint.push([0.02, 0.02, 0.025]);
        }
    }
}

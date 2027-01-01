//! Pictures that look drawn: lines around and inside objects, and ink or pencil hatching.
//!
//! Like the ambient occlusion it runs on the CPU, on the read-back picture before
//! downsampling. A line goes between two pixels that show different objects, where the depth
//! jumps within one (an arm in front of a body), and along sharp edges. One over the depth of a
//! flat surface changes evenly across the picture, so jumps and the direction a surface faces
//! are read from that. The bands of `cartoon` are made in shader.wgsl.

use std::collections::HashMap;
use std::sync::Arc;

use engine3d_runtime::DrawnStyle;

use crate::output::Readback;
use crate::par;

#[derive(Debug, Clone)]
pub struct Params {
    pub style: DrawnStyle,
    /// Width of the lines in rendered pixels, 0 for none.
    pub width: f32,
    /// Colour of lines and hatching, as shown (0..255).
    pub color: [f32; 3],
    /// Rendered pixels between the strokes of the hatching.
    pub stroke: f32,
    /// tan(vertical fov / 2); without perspective half the height of the picture in metres.
    pub tan_v: f32,
    /// How far the middle of the picture is off what is straight ahead, in halves of it.
    pub lean: [f32; 2],
    /// No perspective.
    pub flat: bool,
    /// Per object: whether it is made of thin strands (hair and fur have no lines inside, nor
    /// towards what they grow on), and a number that parts of one body share.
    pub strands: Arc<Vec<(bool, usize)>>,
}

/// Cosine of the angle between two surfaces that makes their edge a line.
const SHARP: f32 = 0.8;
/// Depth within one object jumps when it goes this many pixels' width further than its slope.
const JUMP: f32 = 10.0;
/// Cosine between places of a surface that is even beside a sharp edge.
const EVEN: f32 = 0.985;
/// Objects no wider or taller than this many times a line get none.
const SMALL: f32 = 9.0;
/// White of the paper, 0..255.
const PAPER: [f32; 3] = [250.0, 249.0, 245.0];

/// Smooth noise in -1..1.
fn noise(x: f32, y: f32) -> f32 {
    let at = |i: i32, j: i32| {
        let h = (i.wrapping_mul(374_761_393)).wrapping_add(j.wrapping_mul(668_265_263));
        let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xffff) as f32 / 32767.5 - 1.0
    };
    let (i, j) = (x.floor(), y.floor());
    let (u, v) = (x - i, y - j);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let (i, j) = (i as i32, j as i32);
    let row = |j| at(i, j) * (1.0 - u) + at(i + 1, j) * u;
    row(j) * (1.0 - v) + row(j + 1) * v
}

struct Shape<'a> {
    r: &'a Readback,
    p: &'a Params,
    /// Objects too small in the picture for lines of their own (eyes, buttons).
    small: Vec<bool>,
}

/// What a line goes along.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The outline of an object.
    Around,
    Inside,
}

impl Shape<'_> {
    fn id(&self, x: i64, y: i64) -> Option<u32> {
        let inside = x >= 0 && y >= 0 && x < self.r.w as i64 && y < self.r.h as i64;
        inside.then(|| self.r.ids[(y * self.r.w as i64 + x) as usize])
    }

    /// What grows evenly over a flat surface, if the pixel shows this object: one over the
    /// depth, or without perspective the depth.
    fn near(&self, x: i64, y: i64, id: u32) -> Option<f32> {
        (self.id(x, y)? == id)
            .then(|| self.turned(self.r.depth[(y * self.r.w as i64 + x) as usize].max(1e-6)))
    }

    /// From a depth to what `near` gives, and back.
    fn turned(&self, v: f32) -> f32 {
        if self.p.flat {
            v
        } else {
            1.0 / v
        }
    }

    fn strands(&self, id: u32) -> bool {
        self.p.strands.get(id as usize).is_some_and(|s| s.0)
    }

    /// The way the surface faces around the pixels from (x, y) on in steps of (dx, dy).
    fn faces(&self, x: i64, y: i64, (dx, dy): (i64, i64), id: u32) -> Option<glam::Vec3> {
        // Over three pixels each way, so the steps of a smooth mesh even out.
        let at = |a: i64, b: i64| self.near(x + a * dx - b * dy, y + a * dy + b * dx, id);
        let (q, qa) = (at(0, 0)?, at(2, 0)?);
        let (b0, b1) = (at(0, -1)?, at(0, 1)?);
        let (h, w) = (self.r.h as f32, self.r.w as f32);
        let per = 2.0 * self.p.tan_v / h;
        let (along, across) = ((qa - q) / (2.0 * per), (b1 - b0) / (2.0 * per));
        let (dx, dy) = (dx as f32, dy as f32);
        let gx = along * dx - across * dy;
        let gy = along * dy + across * dx;
        if self.p.flat {
            return Some(glam::Vec3::new(gx, gy, -1.0).normalize());
        }
        let (px, py) = (
            (x as f32 + 0.5 - w * 0.5 * (1.0 - self.p.lean[0])) * per,
            (y as f32 + 0.5 - h * 0.5 * (1.0 + self.p.lean[1])) * per,
        );
        Some(glam::Vec3::new(gx, gy, q - gx * px - gy * py).normalize_or_zero())
    }

    fn small(&self, id: u32) -> bool {
        self.small.get(id as usize).is_some_and(|s| *s)
    }

    /// The line between a pixel and the next one in a direction.
    fn line(&self, x: i64, y: i64, (dx, dy): (i64, i64)) -> Option<Kind> {
        let (a, b) = (self.id(x, y)?, self.id(x + dx, y + dy)?);
        if a != b {
            let bare = a == 0 || b == 0;
            let body = |id: u32| self.p.strands.get(id as usize).map(|s| s.1);
            let none = (self.strands(a) || self.strands(b)) && body(a) == body(b);
            let none = none || !bare && (self.small(a) || self.small(b));
            return (!none).then_some(Kind::Around);
        }
        if a == 0 || self.strands(a) || self.small(a) {
            return None;
        }
        let q = |k: i64| self.near(x + k * dx, y + k * dy, a);
        let (q0, q1) = (q(0)?, q(1)?);
        let (z0, z1) = (self.turned(q0), self.turned(q1));
        // The size of a pixel there.
        let grown = if self.p.flat { 1.0 } else { z0.min(z1) };
        let size = grown * 2.0 * self.p.tan_v / self.r.h as f32;
        if (z0 - z1).abs() > size * JUMP {
            // As far off the slope on either side?
            let off = |a: Option<f32>, b: f32, c: f32| {
                a.is_none_or(|a| {
                    (self.turned((2.0 * b - a).max(1e-6)) - self.turned(c)).abs() > size * JUMP
                })
            };
            if off(q(-1), q0, q1) && off(q(2), q1, q0) {
                return Some(Kind::Inside);
            }
        }
        // Both sides, a pixel away from the edge.
        let side = |k: i64, s: i64| self.faces(x + k * dx, y + k * dy, (s * dx, s * dy), a);
        let (n0, n1) = (side(-1, -1)?, side(2, 1)?);
        if n0.dot(n1) >= SHARP {
            return None;
        }
        // A sharp edge has even sides; what is just round and small has not.
        let even = |n: glam::Vec3, k: i64, s: i64| side(k, s).is_some_and(|m| m.dot(n) > EVEN);
        (even(n0, -4, -1) && even(n1, 5, 1)).then_some(Kind::Inside)
    }
}

/// Leaves out the pieces of line inside objects that reach no further than `least`.
fn without_specks(points: Vec<(f32, f32, Kind)>, least: f32) -> Vec<(f32, f32, Kind)> {
    let key = |x: f32, y: f32| ((x * 2.0) as i32, (y * 2.0) as i32);
    let inside = points.iter().enumerate();
    let mut at: HashMap<(i32, i32), usize> = inside
        .filter(|(_, p)| p.2 == Kind::Inside)
        .map(|(i, p)| (key(p.0, p.1), i))
        .collect();
    let mut keep = vec![true; points.len()];
    for (i, p) in points.iter().enumerate() {
        let start = key(p.0, p.1);
        if p.2 != Kind::Inside || at.remove(&start).is_none() {
            continue;
        }
        let (mut piece, mut next) = (vec![i], vec![start]);
        let (mut low, mut high) = (start, start);
        while let Some((x, y)) = next.pop() {
            for (dx, dy) in (-4..=4).flat_map(|dx| (-4..=4).map(move |dy| (dx, dy))) {
                let k = (x + dx, y + dy);
                if let Some(j) = at.remove(&k) {
                    piece.push(j);
                    next.push(k);
                    low = (low.0.min(k.0), low.1.min(k.1));
                    high = (high.0.max(k.0), high.1.max(k.1));
                }
            }
        }
        if ((high.0 - low.0).max(high.1 - low.1) as f32) < least * 2.0 {
            for j in piece {
                keep[j] = false;
            }
        }
    }
    let kept = points.into_iter().zip(keep);
    kept.filter(|(_, k)| *k).map(|(p, _)| p).collect()
}

/// How much of every pixel lines cover, 0..1.
fn lines(r: &Readback, p: &Params) -> Vec<f32> {
    let (w, h) = (r.w as usize, r.h as usize);
    // How far each object reaches in the picture.
    let mut reach: Vec<[usize; 4]> = Vec::new();
    for (i, id) in r.ids.iter().enumerate() {
        let id = *id as usize;
        if reach.len() <= id {
            reach.resize(id + 1, [usize::MAX, usize::MAX, 0, 0]);
        }
        let (e, x, y) = (&mut reach[id], i % w, i / w);
        *e = [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)];
    }
    let most = p.width * SMALL;
    let small =
        |e: &[usize; 4]| e[2].saturating_sub(e[0]).max(e[3].saturating_sub(e[1])) as f32 <= most;
    let small = reach.iter().map(small).collect();
    let shape = Shape { r, p, small };
    let rows = par::map(h, |y| {
        let mut out = Vec::new();
        for x in 0..w {
            for (d, at) in [((1, 0), (1.0, 0.5)), ((0, 1), (0.5, 1.0))] {
                if let Some(kind) = shape.line(x as i64, y as i64, d) {
                    out.push((x as f32 + at.0, y as f32 + at.1, kind));
                }
            }
        }
        out
    });
    let pencil = p.style == DrawnStyle::Pencil;
    let mut cover = vec![0.0f32; w * h];
    let points = without_specks(rows.into_iter().flatten().collect(), p.width * 3.0 + 2.0);
    // Many lines close together inside an object (fingers far away) would fill it: there they
    // get thinner, and end.
    let cell = (p.width * 4.0).max(4.0);
    let across = (w as f32 / cell) as usize + 3;
    let place = |x: f32, y: f32| ((y / cell) as usize + 1) * across + (x / cell) as usize + 1;
    let mut count = vec![0u32; across * ((h as f32 / cell) as usize + 3)];
    for (x, y, kind) in &points {
        count[place(*x, *y)] += u32::from(*kind == Kind::Inside);
    }
    let crowd = |x: f32, y: f32| {
        let c = place(x, y);
        let rows = [c - across, c, c + across];
        let n: u32 = rows
            .iter()
            .map(|c| count[c - 1..=c + 1].iter().sum::<u32>())
            .sum();
        n as f32 / (3.0 * cell)
    };
    for (x, y, kind) in points {
        let (mut x, mut y, mut half) = (x, y, p.width * 0.5);
        if kind == Kind::Inside {
            // One line through here is 1.
            half *= (2.2 / crowd(x, y).max(1.0)).min(0.75);
            if half < p.width * 0.18 {
                continue;
            }
        }
        if pencil {
            // A hand shakes a little and presses unevenly.
            let s = 1.0 / (p.stroke * 5.0);
            x += noise(x * s, y * s) * p.width * 0.6;
            y += noise(x * s + 40.0, y * s) * p.width * 0.6;
            half *= 0.8 + 0.5 * noise(x * s * 0.7, y * s * 0.7 + 90.0);
        }
        let reach = half + 0.5;
        let range = |c: f32, most: usize| {
            let a = (c - reach - 0.5).ceil().max(0.0) as usize;
            a..((c + reach + 0.5).floor().max(0.0) as usize).min(most)
        };
        for v in range(y, h) {
            for u in range(x, w) {
                let d = ((u as f32 + 0.5 - x).powi(2) + (v as f32 + 0.5 - y).powi(2)).sqrt();
                let c = &mut cover[v * w + u];
                *c = c.max((reach - d).clamp(0.0, 1.0));
            }
        }
    }
    cover
}

/// How much ink strokes put on a pixel of brightness `t` (0..1, as shown).
fn hatched(x: f32, y: f32, t: f32, p: &Params) -> f32 {
    let pencil = p.style == DrawnStyle::Pencil;
    // Direction of the strokes, and the brightness below which they start.
    let sets: [(f32, f32, f32); 4] = [
        (0.707, 0.707, 0.66),
        (0.707, -0.707, 0.46),
        (0.966, 0.259, 0.28),
        (0.259, 0.966, 0.15),
    ];
    let mut ink = 0.0f32;
    for (k, (nx, ny, from)) in sets.into_iter().enumerate() {
        if t >= from {
            continue;
        }
        let s = 1.0 / (p.stroke * 9.0);
        let shake =
            noise(x * s, y * s + 17.0 * k as f32) * p.stroke * if pencil { 0.35 } else { 0.12 };
        let along = (x * nx + y * ny + shake) / p.stroke;
        let off = (along - along.round()).abs() * p.stroke;
        // Thicker the darker it gets, up to half of the paper.
        let half = p.stroke * 0.3 * ((from - t) / 0.2).clamp(0.12, 1.0);
        let mut c = (half + 0.5 - off).clamp(0.0, 1.0);
        if pencil {
            // Strokes of their own length and pressure.
            let own = along.round() * 7.3;
            let length = (x * ny - y * nx) / (p.stroke * 14.0);
            c *= (0.62 + 0.5 * noise(length, own)).clamp(0.0, 1.0);
        }
        ink = ink + c - ink * c;
    }
    ink
}

pub fn apply(r: &mut Readback, p: &Params) {
    let cover = if p.width > 0.0 {
        lines(r, p)
    } else {
        Vec::new()
    };
    let (w, r_) = (r.w as usize, &*r);
    let pencil = p.style == DrawnStyle::Pencil;
    let rows = par::map(r.h as usize, |y| {
        let mut row = r_.color[y * w * 4..(y + 1) * w * 4].to_vec();
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let i = y * w + x;
            let mut ink = cover.get(i).copied().unwrap_or(0.0);
            let mut under = [0, 1, 2].map(|k| f32::from(px[k]));
            if p.style != DrawnStyle::Cartoon {
                let bright = (under[0] * 0.3 + under[1] * 0.59 + under[2] * 0.11) / 255.0;
                under = PAPER;
                // The sky is blank paper.
                if r_.ids[i] != 0 || r_.depth[i] < 0.0 {
                    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let c = hatched(fx, fy, bright, p);
                    ink = ink + c - ink * c;
                }
                if pencil {
                    // The grain of the paper shows through.
                    let g = noise(x as f32 * 0.9, y as f32 * 0.9);
                    ink = (ink * (0.86 + 0.22 * g)).clamp(0.0, 1.0);
                    under = under.map(|v| v + g * 2.5);
                }
            }
            for k in 0..3 {
                px[k] = (under[k] + (p.color[k] - under[k]) * ink).round() as u8;
            }
            px[3] = px[3].max((ink * 255.0) as u8);
        }
        row
    });
    r.color = rows.concat();
}

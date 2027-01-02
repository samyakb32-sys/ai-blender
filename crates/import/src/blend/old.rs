//! The textures Blender had before its nodes. Modifiers still follow them. Pictures, blends,
//! magic and plain rings and bands come out the same; what has noise in it has a noise of our
//! own here, as high, as wide and as rough as theirs, but with its hills elsewhere.

use super::chaos::{hash, layers_by, wavy, Layers};
use super::file::At;
use super::material::ramp;
use super::pattern::{color_from, color_to, Pixels};
use glam::{DVec2, DVec3, Vec2Swizzles, Vec3Swizzles};
use std::f64::consts::TAU;
use std::sync::Arc;

pub struct Old<'a> {
    t: At<'a>,
    kind: i64,
    flag: i64,
    pixels: Option<Arc<Pixels>>,
}

/// A number from 0 to 1 by chance, for whole numbers.
fn lot(k: [i64; 3], more: u32) -> f64 {
    f64::from(hash(&[k[0] as u32, k[1] as u32, k[2] as u32, more])) / f64::from(u32::MAX)
}

fn whole(p: DVec3) -> [i64; 3] {
    p.floor().to_array().map(|v| v as i64)
}

/// The four nearest points, one in each cell of a grid, and the cell of the nearest.
fn nearest(p: DVec3, far: impl Fn(DVec3) -> f64) -> ([f64; 4], [i64; 3]) {
    let (mut best, mut own) = ([f64::MAX; 4], [0; 3]);
    let low = whole(p);
    for k in 0..27 {
        let c = [k % 3, k / 3 % 3, k / 9].map(|v| v - 1);
        let c = [0, 1, 2].map(|i| low[i] + c[i]);
        let at = DVec3::from([0, 1, 2].map(|i| c[i] as f64 + lot(c, i as u32)));
        let d = far(at - p);
        let Some(i) = best.iter().position(|b| d < *b) else {
            continue;
        };
        if i == 0 {
            own = c;
        }
        best[i..].rotate_right(1);
        best[i] = d;
    }
    (best, own)
}

/// One of the kinds of noise, 0 to 1.
fn noise(basis: i64, p: DVec3) -> f64 {
    let by_points = || nearest(p, DVec3::length).0;
    match basis {
        3..=6 => by_points()[basis as usize - 3],
        7 | 8 => {
            let b = by_points();
            match basis {
                7 => b[1] - b[0],
                _ => ((b[1] - b[0]) * 10.0).min(1.0),
            }
        }
        14 => lot(whole(p), 7),
        _ => {
            let loud = if basis == 0 { 0.67 } else { 0.5 };
            (0.5 + loud * wavy(&[p.x, p.y, p.z, 0.0], 3)).clamp(0.0, 1.0)
        }
    }
}

/// Up and down between 0 and 1: round, a saw or straight.
fn swing(how: i64, x: f64) -> f64 {
    let part = (x / TAU).rem_euclid(1.0);
    match how {
        1 => part,
        2 => 1.0 - 2.0 * (part - (part + 0.5).floor()).abs(),
        _ => 0.5 + 0.5 * x.sin(),
    }
}

impl<'a> Old<'a> {
    /// The texture, and what of it is not as in Blender.
    pub fn new(t: At<'a>, mut pixels: impl FnMut(&At) -> Option<Arc<Pixels>>) -> Self {
        let pixels = t
            .go("ima")
            .filter(|_| t.n("type") == 8)
            .and_then(|i| pixels(&i));
        Old {
            kind: t.n("type"),
            flag: t.n("flag"),
            t,
            pixels,
        }
    }

    /// What should be said of it.
    pub fn note(&self) -> Option<&'static str> {
        let wood = self.kind == 2 && self.t.n("stype") < 2;
        let calm = self.kind == 3 && self.t.f("turbul") < 1e-3;
        match self.kind {
            8 if self.pixels.is_none() => Some("the picture it follows is missing"),
            4 | 5 | 8 => None,
            _ if wood || calm => None,
            1..=3 | 6 | 7 | 11..=13 => Some(
                "the noise of its texture is this engine's own: as high and as rough, but with its hills elsewhere",
            ),
            _ => Some("its texture is empty"),
        }
    }

    fn n(&self, k: &str) -> i64 {
        self.t.n(k)
    }

    fn f(&self, k: &str) -> f64 {
        self.t.f(k)
    }

    fn on(&self, bit: i64) -> bool {
        self.flag & bit != 0
    }

    fn hard(&self, v: f64) -> f64 {
        match self.n("noisetype") {
            0 => v,
            _ => (2.0 * v - 1.0).abs(),
        }
    }

    fn rough(&self, p: DVec3) -> f64 {
        let (mut all, mut most, mut loud, mut fine) = (0.0, 0.0, 1.0, 1.0);
        for _ in 0..=self.n("noisedepth").clamp(0, 30) {
            all += loud * self.hard(noise(self.n("noisebasis"), p * fine));
            most += loud;
            (loud, fine) = (loud / 2.0, fine * 2.0);
        }
        all / most
    }

    /// How high it is there, and its colour.
    pub fn at(&self, p: DVec3) -> (f64, DVec3) {
        let size = self.f("noisesize");
        let q = if size > 0.0 { p / size } else { p };
        let how = self.n("stype");
        let (v, color) = match self.kind {
            1 if how == 1 => {
                let v = self.rough(q);
                let more = [q.yxz(), q.yzx()].map(|q| self.rough(q));
                (v, Some(DVec3::new(v, more[0], more[1])))
            }
            1 => (self.rough(q), None),
            2 => {
                let by = match how {
                    0 | 2 => p.element_sum() * 10.0,
                    _ => p.length() * 20.0,
                };
                let more = match how {
                    0 | 1 => 0.0,
                    _ => self.f("turbul") * self.hard(noise(self.n("noisebasis"), q)),
                };
                (swing(self.n("noisebasis2"), by + more), None)
            }
            3 => {
                let by = 5.0 * p.element_sum() + self.f("turbul") * self.rough(q);
                let v = swing(self.n("noisebasis2"), by);
                let v = match how {
                    0 => v,
                    1 => v.sqrt(),
                    _ => v.sqrt().sqrt(),
                };
                (v, None)
            }
            4 => {
                let c = self.magic(p);
                (c.element_sum() / 3.0, Some(c))
            }
            5 => (self.blend(how, p), None),
            6 => {
                let v = self.hard(noise(self.n("noisebasis"), q));
                (if how == 2 { 1.0 - v } else { v }, None)
            }
            7 => {
                let c = p
                    .to_array()
                    .map(|v| v.to_bits() as i64 ^ (v.to_bits() >> 32) as i64);
                let many = self.n("noisedepth").clamp(0, 30) as u32;
                let v = (0..=many).map(|k| (lot(c, k) * 4.0).floor().min(3.0) / 3.0);
                (v.product(), None)
            }
            8 => match self.picture(p) {
                Some((v, c)) => (v, Some(c)),
                None => return (0.0, DVec3::ZERO),
            },
            11 => (self.hills(how, q), None),
            12 => {
                let (b, c) = nearest(q, |d| self.length(d));
                let w = ["vn_w1", "vn_w2", "vn_w3", "vn_w4"].map(|k| self.f(k));
                let all: f64 = w.iter().map(|w| w.abs()).sum();
                let sum: f64 = b.iter().zip(w).map(|(b, w)| b * w).sum();
                let out = self.f("ns_outscale");
                let v = if all > 0.0 {
                    sum.abs() * out / all
                } else {
                    0.0
                };
                let color = (self.n("vn_coltype") > 0)
                    .then(|| DVec3::from([1, 2, 3].map(|k| lot(c, 10 + k))) * out.min(1.0));
                (v, color)
            }
            13 => {
                let of = |basis: &str, p: DVec3| 2.0 * noise(self.n(basis), p) - 1.0;
                let s = |by: f64| of("noisebasis", q + by) * self.f("dist_amount");
                let by = DVec3::new(s(13.5), s(0.0), s(-13.5));
                (of("noisebasis2", q + by), None)
            }
            _ => return (0.0, DVec3::ZERO),
        };
        let (more, up) = (self.f("contrast"), self.f("bright") - 0.5);
        let held = |v: f64, top: f64| match self.on(1024) {
            true => v,
            false => v.clamp(0.0, top),
        };
        // A single number is changed before the ramp, colours after it.
        let v = match color {
            None => held((v - 0.5) * more + up, 1.0),
            Some(_) => v,
        };
        let color = match self.t.go("coba").filter(|_| self.on(1)) {
            Some(band) => {
                // Pictures go by how solid they are.
                let v = if self.kind == 8 { 1.0 } else { v };
                let [r, g, b, _] = ramp(&band, v.clamp(0.0, 1.0));
                Some(DVec3::new(r, g, b))
            }
            None => color,
        };
        let ramped = self.on(1) && self.t.go("coba").is_some();
        let Some(c) = color else {
            return (v, DVec3::splat(v));
        };
        let by = ["rfac", "gfac", "bfac"].map(|k| self.f(k));
        let change = |k: usize| held(by[k] * ((c[k] - 0.5) * more + up), f64::MAX);
        let mut c = match ramped {
            true => c,
            false => DVec3::from([0, 1, 2].map(change)),
        };
        let full = self.f("saturation");
        if full != 1.0 {
            let mut h = color_to(1, c);
            h.y *= full;
            c = color_from(1, h);
        }
        (c.element_sum() / 3.0, c)
    }

    fn length(&self, d: DVec3) -> f64 {
        let d = d.abs();
        let by = |e: f64| {
            d.to_array()
                .map(|v| v.powf(e))
                .iter()
                .sum::<f64>()
                .powf(1.0 / e)
        };
        match self.n("vn_distm") {
            1 => d.length_squared(),
            2 => d.element_sum(),
            3 => d.max_element(),
            4 => by(0.5),
            5 => by(4.0),
            6 => by(self.f("vn_mexp").max(0.01)),
            _ => d.length(),
        }
    }

    fn blend(&self, how: i64, p: DVec3) -> f64 {
        let (x, y) = if self.on(2) { (p.y, p.x) } else { (p.x, p.y) };
        let along = (1.0 + x) / 2.0;
        let round = || (1.0 - p.length()).max(0.0);
        match how {
            0 => along,
            1 => along.max(0.0).powi(2),
            2 => {
                let t = along.clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
            3 => (2.0 + x + y) / 4.0,
            4 => round(),
            5 => round().powi(2),
            _ => y.atan2(x) / TAU + 0.5,
        }
    }

    fn magic(&self, p: DVec3) -> DVec3 {
        let (p, by) = (p * 5.0, self.f("turbul") / 5.0);
        let depth = self.n("noisedepth");
        let mut x = (p.x + p.y + p.z).sin();
        let mut y = (-p.x + p.y - p.z).cos();
        let mut z = -(-p.x - p.y + p.z).cos();
        if depth > 0 {
            (x, y, z) = (x * by, y * by, z * by);
        }
        for k in 0..depth.min(10) {
            match k {
                0 => y = -(x - y + z).cos() * by,
                1 => x = (x - y - z).cos() * by,
                2 => z = (-x - y - z).sin() * by,
                3 => x = -(-x + y - z).cos() * by,
                4 => y = -(-x + y + z).sin() * by,
                5 => y = -(-x + y + z).cos() * by,
                6 => x = (x + y + z).cos() * by,
                7 => z = (x + y - z).sin() * by,
                8 => x = -(-x - y + z).cos() * by,
                _ => y = -(x - y + z).sin() * by,
            }
        }
        let c = DVec3::new(x, y, z);
        0.5 - if by != 0.0 { c / (2.0 * by) } else { c }
    }

    fn hills(&self, how: i64, q: DVec3) -> f64 {
        let finer = self.f("mg_lacunarity");
        let l = Layers {
            kind: [0, 3, 2, 1, 4][how.clamp(0, 4) as usize],
            detail: (self.f("mg_octaves") - 1.0).clamp(0.0, 30.0),
            rough: finer.max(1e-9).powf(-self.f("mg_H")),
            finer,
            offset: self.f("mg_offset"),
            gain: self.f("mg_gain"),
            normal: false,
        };
        let basis = self.n("noisebasis");
        layers_by(&l, |k| 2.0 * noise(basis, q * k) - 1.0) * self.f("ns_outscale")
    }

    /// Their brightness as stored, and their colour.
    fn picture(&self, p: DVec3) -> Option<(f64, DVec3)> {
        let pixels = self.pixels.as_ref()?;
        let flags = self.n("imaflag");
        let mut uv = DVec2::new(p.x + 1.0, p.y + 1.0) / 2.0;
        let how = self.n("extend");
        if how == 3 {
            for (k, (times, turn)) in [("xrepeat", 128), ("yrepeat", 256)].iter().enumerate() {
                let n = self.n(times).max(1) as f64;
                if n > 1.0 {
                    uv[k] *= n;
                }
                if self.on(*turn) && uv[k].floor().rem_euclid(2.0) == 1.0 {
                    uv[k] = 1.0 - uv[k].rem_euclid(1.0);
                }
            }
        }
        if flags & 16 != 0 {
            uv = uv.yx();
        }
        if how == 5 {
            let c = uv.floor();
            let odd = (c.x + c.y).rem_euclid(2.0) == 1.0;
            if !self.on(if odd { 16 } else { 8 }) {
                return Some((0.0, DVec3::ZERO));
            }
            uv -= c;
        }
        let from = DVec2::new(self.f("cropxmin"), self.f("cropymin"));
        let to = DVec2::new(self.f("cropxmax"), self.f("cropymax"));
        let uv = from + uv * (to - from);
        if how == 4 && p.z.abs() > 1.0 {
            return Some((0.0, DVec3::ZERO));
        }
        let c = pixels.bare(uv, how, flags & 1 == 0);
        let solid = if flags & 2 != 0 { 1.0 } else { c[3] };
        let c = DVec3::new(c[0], c[1], c[2]) * solid;
        Some((c.element_sum() / 3.0, c))
    }
}

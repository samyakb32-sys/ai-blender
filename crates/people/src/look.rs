//! Pictures that give hair, skin and eyes the detail that points are too coarse for.

use crate::{blend, step, Color};
use engine3d_geometry::noise::{noise, random};
use glam::{DVec2, DVec3};
use std::f64::consts::{PI, TAU};

/// What a part looks like up close.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Surface {
    #[default]
    Plain,
    /// Locks cut into single hairs by [`strands`].
    Strands,
    /// [`pores`], repeated so many times across the part's picture; light goes in.
    Skin { repeat: f64 },
    /// Threads of a cloth, by [`threads`]; the part's picture is laid out in tiles of it.
    Cloth(Fabric),
    /// Painted by [`eye`].
    Eyes { iris: Color },
    /// Painted by [`beast_eye`].
    Beast { iris: Color, pupil: Pupil },
    /// Short hair, by [`hide`].
    Hide { shine: f64 },
    /// By [`scales`] or [`leather`].
    Covered(Cover),
    /// Cut out of [`feathers`].
    Feathers,
}

/// What the skin of a creature is like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    Scales,
    /// Thick skin with wrinkles.
    Leather,
    Fur,
}

/// The shape of the hole in an eye.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pupil {
    Round,
    /// Upright, of cats and foxes.
    Slit,
    /// Lying, of what grazes.
    Bar,
}

/// How a cloth is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fabric {
    /// Fine knit of T-shirts.
    Jersey,
    /// Thick wool in stitches one can count.
    Knit,
    /// Threads over and under each other.
    Weave,
    /// The slanting ribs of jeans.
    Twill,
    /// Close and smooth, for jackets.
    Shell,
}

impl Fabric {
    /// How wide one tile of its picture is, metres.
    pub(crate) fn tile(self) -> f64 {
        match self {
            Fabric::Jersey => 0.026,
            Fabric::Knit => 0.050,
            Fabric::Weave => 0.026,
            Fabric::Twill => 0.034,
            Fabric::Shell => 0.022,
        }
    }
}

/// Eight bits per channel, rows from the top.
pub struct Picture {
    pub wide: u32,
    /// 3, or 4 with how solid it is.
    pub channels: u8,
    pub bytes: Vec<u8>,
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn srgb(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    byte(if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    })
}

/// Columns of [`strands`]; the first is solid from root to tip.
pub(crate) const COLUMNS: usize = 64;

/// Where in the picture `count` hairs side by side are, for the lock with this number.
pub(crate) fn window(count: usize, k: usize) -> (f32, f32) {
    let count = count.clamp(1, COLUMNS - 1);
    let from = 1 + (random([k as i64, 3, 77], 5) * (COLUMNS - count) as f64) as usize;
    let of = COLUMNS as f32;
    (from as f32 / of, (from + count) as f32 / of)
}

/// A place in the picture that is solid and bright.
pub(crate) const SOLID: [f32; 2] = [0.5 / COLUMNS as f32, 0.2];

/// Hairs side by side from their roots (above) to their tips: colour with alpha, and bumps.
pub fn strands() -> [Picture; 2] {
    const W: usize = 512;
    const H: usize = 256;
    const EACH: f64 = (W / COLUMNS) as f64;
    let mut high = vec![0.0; W * H];
    let mut tone = vec![0.0; W * H];
    let mut solid = vec![0.0; W * H];
    for k in 1..COLUMNS {
        let r = |n: i64| random([k as i64, n, 13], 9);
        let mid = (k as f64 + 0.5 + 0.9 * (r(0) - 0.5)) * EACH;
        let wide = EACH * (0.22 + 0.26 * r(1));
        // Few reach all the way, and they do not begin in one line.
        let (start, end) = (0.02 * r(6), 1.0 - 0.3 * r(2).powi(2));
        let (bright, lies) = (0.72 + 0.40 * r(3), 0.5 + 0.5 * r(4));
        let bend = 1.1 * EACH * (r(7) - 0.5);
        for y in 0..H {
            let v = (y as f64 + 0.5) / H as f64;
            let sway = 0.35 * EACH * (v * 5.0 + r(5) * TAU).sin() * step(0.0, 0.3, v) + bend * v;
            let ends = ((end - v) / 0.25).min((v - start) / 0.01).clamp(0.0, 1.0);
            let half = wide * ends.sqrt();
            for x in 0..4 * EACH as usize {
                let x = (k as f64 * EACH - 1.5 * EACH).max(0.0) as usize + x;
                if x < EACH as usize || x >= W || half < 0.05 {
                    continue;
                }
                let d = (x as f64 + 0.5 - mid - sway).abs();
                let i = y * W + x;
                solid[i] = f64::max(solid[i], (half - d + 0.5).clamp(0.0, 1.0));
                let h = lies * (1.0 - (d / half).powi(2)).max(0.0).sqrt();
                if h > high[i] {
                    (high[i], tone[i]) = (h, bright);
                }
            }
        }
    }
    let mut color = Vec::with_capacity(W * H * 4);
    for i in 0..W * H {
        if i % W < EACH as usize {
            (high[i], tone[i], solid[i]) = (1.0, 1.0, 1.0);
        }
        // Between the hairs as bright as on them, or the edges would be dark.
        let t = if tone[i] > 0.0 { tone[i] } else { 0.9 };
        color.extend([srgb(t * (0.78 + 0.22 * high[i])); 3]);
        color.push(byte(solid[i]));
    }
    let bumps = bumps(&high, W, 0.8, 0.2);
    let of = |channels, bytes| Picture {
        wide: W as u32,
        channels,
        bytes,
    };
    [of(4, color), of(3, bumps)]
}

/// Two feathers from their roots (above) to their tips: on the left a round one, on the right a
/// long one whose left side is narrow. Colour with alpha, and bumps.
pub fn feathers() -> [Picture; 2] {
    const W: usize = 512;
    const H: usize = 512;
    let mut high = vec![0.0; W * H];
    let mut color = Vec::with_capacity(W * H * 4);
    for (i, height) in high.iter_mut().enumerate() {
        let long = i % W >= W / 2;
        let u = ((i % (W / 2)) as f64 + 0.5) / (W / 2) as f64;
        let v = ((i / W) as f64 + 0.5) / H as f64;
        // The shaft, and how far beside it one is, 1 at the edge.
        let (shaft, wide, narrow) = if long {
            (0.36, 0.62, 0.33)
        } else {
            (0.5, 0.48, 0.48)
        };
        let d = u - shaft;
        let (half, steep) = if d < 0.0 { (narrow, 1.0) } else { (wide, 0.8) };
        let (rise, fall) = if long { (0.10, 0.20) } else { (0.34, 0.42) };
        let root = (v / rise).clamp(0.0, 1.0);
        let end = ((1.0 - v) / fall).clamp(0.0, 1.0);
        let round = (root * (2.0 - root)).sqrt().max(0.12) * (end * (2.0 - end)).sqrt();
        let x = d.abs() / (half * round).max(1e-6);
        // Barbs run outwards and towards the tip; here and there they part.
        let along = v - d.abs() / half * 0.10 * steep;
        let side = i64::from(d < 0.0) + if long { 2 } else { 0 };
        let many = if long { 120.0 } else { 64.0 };
        let barb = (along * many).fract();
        let nth = (along * many).floor() as i64;
        let frayed = 0.06 * random([nth, side, 3], 17);
        let gap = {
            let n = (along * 9.0).floor() as i64;
            let at = random([n, side, 5], 17);
            let off = ((along * 9.0).fract() - at).abs();
            let deep = random([n, side, 7], 17);
            if deep > 0.55 && off < 0.05 * (x - 0.45).max(0.0) * 2.0 {
                0.0
            } else {
                1.0
            }
        };
        let quill = (1.0 - (d.abs() / (0.016 * (1.25 - v))).powi(2))
            .max(0.0)
            .sqrt();
        let solid = if x < 1.0 - frayed { gap } else { 0.0 };
        let line = 0.5 - 0.5 * (TAU * barb).cos();
        *height = f64::max(0.35 * line + 0.25 * (1.0 - x.min(1.0)), 1.6 * quill);
        let down = 1.0 - 0.16 * step(0.35, 0.0, v);
        let edge = 0.20 * step(0.62, 0.95, x);
        let tone = (0.66 + edge + 0.16 * line + 0.05 * random([nth, side, 9], 17)) * down;
        let tone = tone + (1.0 - tone) * 0.55 * quill;
        color.extend([srgb(tone); 3]);
        color.push(byte(f64::max(
            solid,
            f64::from(u8::from(quill > 0.3 && v < 0.97)),
        )));
    }
    let bumps = bumps(&high, W, 0.55, 0.55);
    let of = |channels, bytes| Picture {
        wide: W as u32,
        channels,
        bytes,
    };
    [of(4, color), of(3, bumps)]
}

/// Directions of a height field that repeats.
fn bumps(high: &[f64], n: usize, across: f64, along: f64) -> Vec<u8> {
    let rows = high.len() / n;
    let at = |x: usize, y: usize| high[(y % rows) * n + x % n];
    (0..high.len())
        .flat_map(|i| {
            let (x, y) = (i % n, i / n);
            let dx = (at(x + 1, y) - at(x + n - 1, y)) * across;
            let dy = (at(x, y + 1) - at(x, y + rows - 1)) * along;
            let v = DVec3::new(-dx, dy, 1.0).normalize();
            (v * 0.5 + 0.5).to_array().map(byte)
        })
        .collect()
}

/// Distances to the nearest and the next of points strewn over a square that repeats.
fn cells(p: DVec2, n: i64, seed: u64) -> (f64, f64) {
    let q = p * n as f64;
    let (mut a, mut b) = (9.0, 9.0);
    for i in -1..=1 {
        for j in -1..=1 {
            let c = [q.x.floor() as i64 + i, q.y.floor() as i64 + j];
            let r = |k| random([c[0].rem_euclid(n), c[1].rem_euclid(n), k], seed);
            let at = DVec2::new(c[0] as f64 + r(0), c[1] as f64 + r(1));
            let d = q.distance(at);
            (a, b) = if d < a { (d, a) } else { (a, f64::min(b, d)) };
        }
    }
    (a, b)
}

/// Skin with pores and the fine lines between them, about 4 cm wide; repeats. Bumps, and how
/// rough it is (green).
pub fn pores() -> [Picture; 2] {
    const N: usize = 512;
    let mut high = Vec::with_capacity(N * N);
    let mut rough = Vec::with_capacity(N * N * 3);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64;
        let (a, b) = cells(p, 34, 1);
        let (c, d) = cells(p, 73, 2);
        let line = ((b - a) / 0.3).min(1.0).powf(0.7);
        let fine = ((d - c) / 0.35).min(1.0);
        let pore = 1.0 - (-(a / 0.17).powi(2)).exp();
        let patch = noise((p * 9.0).extend(0.0), 3, Some([9, 9, 1]));
        high.push(0.40 * line + 0.22 * fine + 0.75 * pore);
        let r = 0.44 + 0.12 * (1.0 - line) + 0.12 * (1.0 - pore) + 0.05 * patch;
        rough.extend([255, byte(r), 0]);
    }
    let of = |bytes| Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    };
    [of(bumps(&high, N, 1.3, 1.3)), of(rough)]
}

/// One tile of a cloth: how bright, and bumps. Repeats.
pub fn threads(of: Fabric) -> [Picture; 2] {
    const N: usize = 256;
    let mut high = Vec::with_capacity(N * N);
    let mut color = Vec::with_capacity(N * N * 3);
    // A rounded thread: 1 along its middle, 0 at its edges.
    // Counts are powers of 2, or the picture made smaller would show stripes.
    let round = |x: f64| (PI * x.rem_euclid(1.0)).sin().max(0.0);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64;
        let odd = |k: f64| k.rem_euclid(2.0) < 1.0;
        let loose = noise((p * 24.0).extend(0.0), 5, Some([24, 24, 1]));
        // Stitches: two threads that lean towards each other, row over row.
        let stitch = |columns: f64, rows: f64| {
            let x = p.x * columns;
            let side = x.rem_euclid(1.0) - 0.5;
            let along = p.y * rows + 1.1 * side.abs();
            let a = along.rem_euclid(1.0) - 0.5;
            let b = (side.abs() - 0.25) / 0.25;
            let d = (a / 0.56).powi(2) + (b * 0.96 + 0.25 * a).powi(2);
            (1.0 - d).max(0.0).sqrt()
        };
        let h = match of {
            Fabric::Jersey => 0.8 * stitch(16.0, 32.0),
            Fabric::Knit => stitch(8.0, 8.0) + 0.10 * loose,
            Fabric::Weave => {
                let q = p * 32.0;
                let up = odd(q.x.floor() + q.y.floor());
                let (over, under) = (round(q.x), round(q.y));
                let (a, b) = if up { (over, q.y) } else { (under, q.x) };
                a.sqrt() * (0.45 + 0.55 * round(b))
            }
            Fabric::Twill => {
                let q = p * 32.0;
                let rib = round(q.x + q.y);
                rib.sqrt() * (0.75 + 0.25 * round(2.0 * q.y - q.x))
            }
            Fabric::Shell => {
                let q = p * 32.0;
                0.35 * (round(q.x) + round(q.y))
            }
        };
        let deep = match of {
            Fabric::Knit => 0.42,
            Fabric::Shell => 0.06,
            Fabric::Twill => 0.34,
            _ => 0.26,
        };
        // Jeans: white threads show between the blue ones.
        let thread = 0.05 * loose;
        high.push(h);
        color.extend([srgb(1.0 - deep * (1.0 - h.min(1.0)) + thread - 0.02); 3]);
    }
    let bump = match of {
        Fabric::Knit => 2.6,
        Fabric::Jersey => 0.9,
        Fabric::Shell => 0.35,
        _ => 0.8,
    };
    let of = |bytes| Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    };
    [of(color), of(bumps(&high, N, bump, bump))]
}

/// How far from the middle of [`eye`] a place so many degrees from the front lies.
pub(crate) fn from_front(deg: f64) -> f64 {
    0.5 * (deg / 114.0).sqrt()
}

/// Where the iris ends, degrees from the front.
const RIM: f64 = 25.5;

/// An eyeball seen from ahead, the back drawn together towards the edge of the picture.
pub fn eye(iris: Color) -> Picture {
    const N: usize = 256;
    let mut bytes = Vec::with_capacity(N * N * 3);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64 - 0.5;
        let (r, turn) = (p.length(), p.y.atan2(p.x));
        let a = 114.0 * (2.0 * r).powi(2);
        // Threads that run from the pupil outwards, finer and coarser.
        let ring = |n: f64, s: f64, seed| {
            let q = DVec3::new(turn.cos() * n, turn.sin() * n, a * s);
            noise(q, seed, None)
        };
        let threads = 0.55 * ring(9.0, 0.05, 1) + 0.6 * ring(22.0, 0.09, 2);
        let wave = 1.5 * ring(3.0, 0.0, 3);
        let pupil = step(10.2, 9.0, a + 0.15 * wave);
        let inner = step(16.5 + wave, 13.0 + wave, a);
        let light = 1.0 + 0.75 * threads + 0.35 * inner - 0.55 * step(20.0, RIM, a);
        // A little warmer round the pupil.
        let warm = blend(iris, [iris[0] * 1.35, iris[1] * 1.05, iris[2] * 0.7], inner);
        let mut c = warm.map(|v| v * light.max(0.12) * 1.15 + 0.002);
        c = blend(c, [0.003; 3], pupil);
        // White, redder and darker towards the corners, with a few veins.
        let out = step(38.0, 70.0, a);
        let side = turn.cos().abs().powi(2);
        let vein = 1.0 - (ring(5.0, 0.12, 4).abs() * 14.0).min(1.0);
        let red = 0.35 * out * side + 0.30 * vein * step(34.0, 60.0, a) * side;
        let white = blend([0.58, 0.545, 0.52], [0.50, 0.25, 0.21], red);
        // The lid above keeps light off.
        let shade = 1.0 - 0.36 * step(0.1, 1.0, -(turn.sin())) * step(5.0, 30.0, a);
        let white = white.map(|v| v * (1.0 - 0.35 * step(42.0, 80.0, a)));
        c = blend(c, white, step(RIM - 1.6, RIM + 1.4, a + 0.2 * wave));
        bytes.extend(c.map(|v| srgb(v * shade)));
    }
    debug_assert!(from_front(180.0 / PI) < 0.5);
    Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    }
}

/// An animal's eye, laid out as [`eye`]: mostly iris, with little white, and that dark.
pub fn beast_eye(iris: Color, pupil: Pupil) -> Picture {
    const N: usize = 256;
    let rim = match pupil {
        Pupil::Slit => 50.0,
        Pupil::Round => 41.0,
        Pupil::Bar => 56.0,
    };
    let mut bytes = Vec::with_capacity(N * N * 3);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64 - 0.5;
        let (r, turn) = (p.length(), p.y.atan2(p.x));
        let a = 114.0 * (2.0 * r).powi(2);
        let ring = |n: f64, s: f64, seed| {
            let q = DVec3::new(turn.cos() * n, turn.sin() * n, a * s);
            noise(q, seed, None)
        };
        let (x, y) = (a * turn.cos().abs(), a * turn.sin().abs());
        // 1 at the edge of the pupil.
        let hole = match pupil {
            Pupil::Round => a / 17.0,
            Pupil::Slit => (x / 7.5).powf(1.5) + (y / 33.0).powf(1.5),
            Pupil::Bar => ((x / 30.0).powi(2) + (y / 17.0).powi(2)).sqrt(),
        };
        let threads = 0.35 * ring(8.0, 0.04, 1) + 0.4 * ring(20.0, 0.07, 2);
        let near = step(2.4, 1.0, hole);
        let light = 1.05 + threads + 0.25 * near - 0.8 * step(rim * 0.72, rim, a);
        let warm = blend(iris, [iris[0] * 1.25, iris[1] * 0.95, iris[2] * 0.7], near);
        let mut c = warm.map(|v| v * light.max(0.08) + 0.0015);
        c = blend(c, [0.002; 3], step(1.12, 0.94, hole));
        let white = if iris.iter().sum::<f64>() < 0.05 {
            // Black all over.
            iris
        } else {
            blend([0.32, 0.24, 0.19], [0.10, 0.06, 0.05], step(rim, 95.0, a))
        };
        c = blend(c, white, step(rim - 1.0, rim + 5.0, a));
        // The lid above keeps light off.
        let shade = 1.0 - 0.40 * step(0.1, 1.0, -(turn.sin())) * step(8.0, 40.0, a);
        bytes.extend(c.map(|v| srgb(v * shade)));
    }
    Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    }
}

/// Short hair that lies one over the other, growing down the picture; repeats. How bright, and
/// bumps.
pub fn hide() -> [Picture; 2] {
    const N: usize = 256;
    let mut high = vec![0.0f64; N * N];
    let mut tone = vec![1.0f64; N * N];
    const HAIRS: usize = 5200;
    for k in 0..HAIRS {
        let r = |n: i64| random([k as i64, n, 51], 3);
        let (x, y) = (r(0) * N as f64, r(1) * N as f64);
        let long = 26.0 + 26.0 * r(2);
        let lean = 0.30 * (r(3) - 0.5);
        let half = 0.75 + 0.55 * r(4);
        // Later ones lie on top.
        let level = 0.25 + 0.75 * k as f64 / HAIRS as f64;
        let bright = 0.80 + 0.28 * r(5);
        for j in 0..long as usize {
            let t = j as f64 / long;
            let mid = x + lean * j as f64;
            let w = half * (1.0 - t.powi(3));
            for i in -2..=2 {
                let at = mid.floor() + f64::from(i);
                let d = (at + 0.5 - mid).abs();
                if d > w {
                    continue;
                }
                // Each rises from under the others and ends on top.
                let h = level * (0.45 + 0.55 * step(0.0, 0.5, t)) * (1.0 - 0.5 * (d / w).powi(2));
                let i = (y as usize + j) % N * N + (at as i64).rem_euclid(N as i64) as usize;
                if h > high[i] {
                    (high[i], tone[i]) = (h, bright);
                }
            }
        }
    }
    let color = high
        .iter()
        .zip(&tone)
        .flat_map(|(h, t)| [srgb(t * (0.62 + 0.40 * h)); 3])
        .collect();
    let of = |bytes| Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    };
    [of(color), of(bumps(&high, N, 0.55, 0.25))]
}

/// Rows of round scales, each over the root of the next, their tips down the picture; repeats.
/// How bright, and bumps.
pub fn scales() -> [Picture; 2] {
    const N: usize = 512;
    const ROWS: i64 = 16;
    let mut high = Vec::with_capacity(N * N);
    let mut color = Vec::with_capacity(N * N * 3);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64;
        let q = p * ROWS as f64;
        let row = q.y.floor() as i64;
        let (mut h, mut c) = (0.0, 0.45);
        // The one that begins furthest up lies on top.
        'all: for j in row - 2..=row {
            let shift = if j.rem_euclid(2) == 0 { 0.0 } else { 0.5 };
            let k = (q.x - shift).floor() as i64;
            for k in [k, k - 1, k + 1] {
                let mid = k as f64 + shift + 0.5;
                let (x, y) = ((q.x - mid) / 0.60, q.y - j as f64);
                let end = 1.55 * (1.0 - x.abs().powf(2.2)).max(0.0).sqrt();
                if y < 0.0 || y > end || x.abs() > 1.0 {
                    continue;
                }
                let edge = ((end - y) / 0.28).min(1.0).powf(0.6);
                let keel = 0.10 * (1.0 - (x / 0.22).powi(2)).max(0.0);
                h = edge * (0.45 + 0.40 * y / 1.55 + 0.15 * (1.0 - x * x) + keel);
                let own = random([k.rem_euclid(ROWS), j.rem_euclid(ROWS), 5], 7);
                c = (0.74 + 0.26 * own) * (0.55 + 0.45 * edge);
                break 'all;
            }
        }
        high.push(h);
        color.extend([srgb(c); 3]);
    }
    let of = |bytes| Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    };
    [of(color), of(bumps(&high, N, 2.6, 2.6))]
}

/// Thick skin: folds that meet in a net, finer ones between; repeats. How bright, and bumps.
pub fn leather() -> [Picture; 2] {
    const N: usize = 512;
    let mut high = Vec::with_capacity(N * N);
    let mut color = Vec::with_capacity(N * N * 3);
    for i in 0..N * N {
        let p = DVec2::new((i % N) as f64 + 0.5, (i / N) as f64 + 0.5) / N as f64;
        let warp = noise((p * 6.0).extend(0.0), 11, Some([6, 6, 1]));
        let (a, b) = cells(p + DVec2::splat(0.02 * warp), 14, 4);
        let (c, d) = cells(p, 41, 5);
        let fold = ((b - a) / 0.30).clamp(0.0, 1.0).sqrt();
        let fine = ((d - c) / 0.40).clamp(0.0, 1.0);
        let h = 0.72 * fold + 0.24 * fine * fold + 0.08 * warp;
        high.push(h);
        color.extend([srgb(0.66 + 0.30 * fold + 0.05 * warp); 3]);
    }
    let of = |bytes| Picture {
        wide: N as u32,
        channels: 3,
        bytes,
    };
    [of(color), of(bumps(&high, N, 1.9, 1.9))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hairs_stand_apart_and_the_first_column_is_solid() {
        let [color, bumps] = strands();
        let n = color.wide as usize;
        let rows = n / 2;
        assert_eq!(color.bytes.len(), n * rows * 4);
        assert_eq!(bumps.bytes.len(), n * rows * 3);
        let alpha = |x: usize, y: usize| color.bytes[(y * n + x) * 4 + 3];
        let share = |y: usize| {
            let on = (n / COLUMNS..n).filter(|x| alpha(*x, y) > 127).count();
            on as f64 / (n - n / COLUMNS) as f64
        };
        // Full at the root, thinner and thinner to the tip.
        assert!(share(60) > 0.5 && share(60) < 0.95, "{}", share(60));
        assert!(share(rows * 3 / 4) < share(60));
        assert!(share(rows - 1) < 0.1, "{}", share(rows - 1));
        assert!((0..rows).all(|y| alpha(3, y) == 255));
        for k in 0..500 {
            let (a, b) = window(1 + k % 63, k);
            assert!(a >= 1.0 / 64.0 && a < b && b <= 1.0, "{a} {b}");
        }
    }

    #[test]
    fn pores_repeat_without_a_seam() {
        let [bumps, _] = pores();
        let n = bumps.wide as usize;
        let at = |x: usize, y: usize| f64::from(bumps.bytes[(y * n + x) * 3]);
        let jump = |a: usize, b: usize| (0..n).map(|y| (at(a, y) - at(b, y)).abs()).sum::<f64>();
        assert!(jump(0, n - 1) < 1.5 * jump(200, 201).max(jump(100, 101)));
    }

    #[test]
    fn cloth_repeats_without_a_seam_and_keeps_its_colour() {
        use Fabric::*;
        for f in [Jersey, Knit, Weave, Twill, Shell] {
            let [color, bumps] = threads(f);
            let n = color.wide as usize;
            let mean = color.bytes.iter().map(|v| f64::from(*v)).sum::<f64>();
            let mean = mean / color.bytes.len() as f64;
            assert!(mean > 200.0, "{f:?} {mean}");
            for (dx, dy) in [(1, 0), (0, 1)] {
                let at = |x: usize, y: usize| {
                    let i = ((y % n) * n + x % n) * 3;
                    [0, 1, 2].map(|k| f64::from(bumps.bytes[i + k]))
                };
                let jump = |line: usize| {
                    let of = (0..n).map(|k| {
                        let (x, y) = if dx == 1 { (line, k) } else { (k, line) };
                        let (a, b) = (at(x, y), at(x + dx, y + dy));
                        (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f64>()
                    });
                    of.sum::<f64>()
                };
                let most = (0..n - 1).map(jump).fold(0.0, f64::max);
                assert!(jump(n - 1) <= 1.3 * most, "{f:?}");
            }
        }
    }

    #[test]
    fn an_eye_has_a_dark_middle_its_colour_and_white() {
        let e = eye([0.05, 0.2, 0.5]);
        let n = e.wide as usize;
        let at = |deg: f64| {
            let x = ((0.5 + from_front(deg)) * n as f64) as usize;
            let i = (n / 2 * n + x) * 3;
            [0, 1, 2].map(|k| e.bytes[i + k])
        };
        assert!(at(4.0).iter().all(|v| *v < 20), "{:?}", at(4.0));
        let iris = at(16.0);
        assert!(iris[2] > iris[0] + 40, "{iris:?}");
        assert!(at(40.0).iter().all(|v| *v > 170), "{:?}", at(40.0));
    }
}

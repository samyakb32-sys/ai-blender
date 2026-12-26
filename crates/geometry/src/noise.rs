//! Repeatable noise, and what it shapes: terrain and texture patterns that tile.

use crate::{par, Mesh};
use glam::DVec3;
use std::sync::{Arc, Mutex};

fn mix(mut h: u64) -> u64 {
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^ (h >> 33)
}

fn hash(p: [i64; 3], seed: u64) -> u64 {
    p.iter().fold(mix(seed ^ 0x9e37_79b9_7f4a_7c15), |h, v| {
        mix(h ^ (*v as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
    })
}

/// A number from 0 to 1 for a cell.
pub fn random(p: [i64; 3], seed: u64) -> f64 {
    (hash(p, seed) >> 11) as f64 / (1u64 << 53) as f64
}

/// The whole part and the number of the cell.
fn whole(v: f64) -> (f64, i64) {
    let i = v as i64;
    let i = if (i as f64) > v { i - 1 } else { i };
    (i as f64, i)
}

/// Smooth noise, about -1 to 1. With `period` it repeats every that many cells per axis.
pub fn noise(p: DVec3, seed: u64, period: Option<[i64; 3]>) -> f64 {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;
    // Which two axes a direction to one of a cube's twelve edges has.
    const EDGE: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
    // Per axis: the way from both corners, their share, and their number.
    let mut way = [[0.0; 2]; 3];
    let mut share = [[0.0; 2]; 3];
    let mut key = [[0; 2]; 3];
    for (a, v) in p.to_array().into_iter().enumerate() {
        let (low, i) = whole(v);
        let f = v - low;
        let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        way[a] = [f, f - 1.0];
        share[a] = [1.0 - s, s];
        key[a] = [i, i.wrapping_add(1)].map(|c| {
            let c = match period.map(|n| n[a].max(1)) {
                Some(n) if c < 0 || c >= n => c.rem_euclid(n),
                _ => c,
            };
            (c as u64).wrapping_mul(K)
        });
    }
    // Corners in the same row share the first steps of their hash (see `hash`).
    let start = mix(seed ^ K);
    let x = key[0].map(|k| mix(start ^ k));
    let xy = [0, 1, 2, 3].map(|c: usize| mix(x[c & 1] ^ key[1][c >> 1]));
    let mut sum = 0.0;
    for z in 0..2 {
        // In a flat picture the far side adds nothing.
        if share[2][z] == 0.0 {
            continue;
        }
        for (c, h) in xy.iter().enumerate() {
            let h = mix(h ^ key[2][z]);
            let (a, b) = (1.0 - (h & 1) as f64 * 2.0, 1.0 - (h >> 1 & 1) as f64 * 2.0);
            let (i, j) = EDGE[(h >> 8) as usize % 3];
            let d = [way[0][c & 1], way[1][c >> 1], way[2][z]];
            sum += (a * d[i] + b * d[j]) * share[0][c & 1] * share[1][c >> 1] * share[2][z];
        }
    }
    sum
}

/// Noise with finer and finer detail added, about -1 to 1. `ridged` has sharp crests.
pub fn layered(p: DVec3, seed: u64, octaves: u32, ridged: bool, period: Option<[i64; 3]>) -> f64 {
    let (mut sum, mut total, mut size, mut freq) = (0.0, 0.0, 1.0, 1i64);
    for o in 0..octaves {
        let n = noise(
            p * freq as f64,
            seed.wrapping_add(o as u64),
            period.map(|n| n.map(|v| v * freq)),
        );
        sum += size
            * if ridged {
                1.0 - 2.0 * n.abs().min(1.0)
            } else {
                n
            };
        total += size;
        size *= 0.5;
        freq *= 2;
    }
    // Noise seldom reaches its limits: spread it out, crests less.
    (sum / total * if ridged { 1.0 } else { 1.5 }).clamp(-1.0, 1.0)
}

/// Move a mesh's points by noise: along +Y by 0 to `height` (`up`), or in and out along the
/// surface by half of it. `scale` is the size of the biggest bumps in metres.
pub fn displace(
    mesh: &Mesh,
    height: f64,
    scale: f64,
    octaves: u32,
    ridged: bool,
    up: bool,
    seed: u64,
) -> Mesh {
    let mut out = mesh.clone();
    let mut normals = vec![DVec3::ZERO; mesh.positions.len()];
    if !up {
        for (i, f) in mesh.faces.iter().enumerate() {
            let n = mesh.face_normal(i);
            let k = f.indices.len();
            for c in 0..k {
                let at = |j: usize| DVec3::from_array(mesh.positions[f.indices[j % k] as usize]);
                let w = (at(c + k - 1) - at(c)).angle_between(at(c + 1) - at(c));
                if w.is_finite() {
                    normals[f.indices[c] as usize] += n * w;
                }
            }
        }
    }
    for (p, n) in out.positions.iter_mut().zip(normals) {
        let q = DVec3::from_array(*p);
        let v = layered(q / scale, seed, octaves, ridged, None);
        let by = if up {
            DVec3::Y * ((v + 1.0) / 2.0 * height)
        } else {
            n.normalize_or_zero() * (v / 2.0 * height)
        };
        *p = (q + by).to_array();
    }
    out
}

/// The mesh with texture coordinates laid on flat from six sides, one picture per `tile`
/// metres, upright on walls.
pub fn unwrap(mesh: &Mesh, tile: f64) -> Mesh {
    let mut out = mesh.clone();
    for (i, f) in out.faces.iter_mut().enumerate() {
        let n = mesh.face_normal(i);
        let a = n.abs();
        f.uvs = f
            .indices
            .iter()
            .map(|&v| {
                let p = DVec3::from_array(mesh.positions[v as usize]) / tile;
                let (u, v) = if a.y >= a.x.max(a.z) {
                    (p.x, p.z * n.y.signum())
                } else if a.x > a.z {
                    (-p.z * n.x.signum(), -p.y)
                } else {
                    (p.x * n.z.signum(), -p.y)
                };
                [u as f32, v as f32]
            })
            .collect();
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Checker,
    Stripes,
    Dots,
    Tiles,
    Bricks,
    Wood,
    Planks,
    Marble,
    Noise,
    Cells,
}

/// Where a pattern stands at a point of the picture (0 to 1 both ways, y down): place among
/// the main colours, share of the joint colour, and height, each 0 to 1.
pub(crate) fn look(p: Pattern, x: f64, y: f64, repeat: u32, seed: u64) -> [f64; 3] {
    let n = repeat as f64;
    let r = repeat as i64;
    let step = |a: f64, b: f64, v: f64| {
        let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let fbm = |fx: i64, fy: i64, z: f64, octaves: u32| {
        let q = DVec3::new(x * fx as f64, y * fy as f64, z + 0.5);
        layered(q, seed, octaves, false, Some([fx, fy, 1 << 20]))
    };
    // Boards along y: slow rings bent by noise, with fine fibres.
    let grain = |fx: i64, z: f64| {
        let bend = fbm(fx, 1, z, 3);
        let rings = 0.5 + 0.5 * ((bend * 5.0 + fbm(fx * 2, 1, z + 9.0, 2)) * 3.0).sin();
        let fibre = fbm(fx * 24, 3, z + 20.0, 2);
        (0.62 * rings + 0.19 + 0.3 * fibre).clamp(0.0, 1.0)
    };
    // Distance to the nearest edge of a cell, softened over a small part of it.
    let joint = |fx: f64, fy: f64, wide: f64, aspect: f64| {
        let d = (fx.min(1.0 - fx) * aspect).min(fy.min(1.0 - fy));
        1.0 - step(wide * 0.6, wide * 1.4, d)
    };
    match p {
        Pattern::Checker => {
            let odd = ((x * n) as i64 + (y * n) as i64) % 2;
            [odd as f64, 0.0, 0.5]
        }
        Pattern::Stripes => {
            let v = (x * n).fract();
            [f64::from(v >= 0.5), 0.0, 0.5]
        }
        Pattern::Dots => {
            let (u, v) = ((x * n).fract() - 0.5, (y * n).fract() - 0.5);
            let d = 1.0 - step(0.27, 0.29, u.hypot(v));
            [d, 0.0, d]
        }
        Pattern::Tiles | Pattern::Bricks => {
            let brick = p == Pattern::Bricks;
            let rows = if brick { 2 * r } else { r };
            let v = y * rows as f64;
            let row = v as i64;
            let shift = if brick && row % 2 == 1 { 0.5 } else { 0.0 };
            let u = x * n + shift;
            let col = (u as i64) % r;
            let wide = if brick { 0.05 } else { 0.025 };
            let j = joint(u.fract(), v.fract(), wide, if brick { 2.0 } else { 1.0 });
            let rough = fbm(16 * r, 16 * r, 0.0, 3);
            let tone = random([col, row, 7], seed);
            let (tone, h) = if brick {
                ((tone + 0.25 * rough).clamp(0.0, 1.0), 0.8 + 0.2 * rough)
            } else {
                (tone, 1.0)
            };
            [tone, j, h * (1.0 - j)]
        }
        Pattern::Wood => {
            let g = grain(2 * r, 0.0);
            [g, 0.0, 1.0 - 0.6 * g]
        }
        Pattern::Planks => {
            let u = x * n;
            let col = u as i64;
            // Two boards end to end in each column, not level with their neighbours.
            let v = 2.0 * (y + random([col, 1, 3], seed));
            let board = random([col, (v as i64) % 2, 5], seed);
            // Boards are longer than wide: their joints are as thin at the ends as along them.
            let long = 2.0 / n;
            let j = joint(u.fract(), v.fract(), 0.012 * long, long).max(0.0);
            let g = grain(2 * r, 40.0 * board);
            let tone = (0.6 * g + 0.4 * board).clamp(0.0, 1.0);
            [tone, j, (1.0 - 0.25 * g) * (1.0 - j)]
        }
        Pattern::Marble => {
            let bend = fbm(2 * r, 2 * r, 0.0, 6);
            let v = (std::f64::consts::PI * (n * (x + y) + 2.2 * bend))
                .sin()
                .abs();
            let vein = (1.0 - v).powi(5);
            let cloud = 0.5 + 0.5 * fbm(3 * r, 3 * r, 30.0, 4);
            [(vein + 0.3 * cloud).clamp(0.0, 1.0), 0.0, 0.5]
        }
        Pattern::Noise => {
            let v = 0.5 + 0.5 * fbm(4 * r, 4 * r, 0.0, 6);
            [v, 0.0, v]
        }
        Pattern::Cells => {
            let q = [x * 4.0 * n, y * 4.0 * n];
            let c = q.map(|v| v as i64);
            let (mut near, mut next, mut id) = (9.0, 9.0, 0.0);
            // From the middle outwards, so that most of the far ones need no look.
            const ORDER: [i64; 25] = [
                12, 7, 11, 13, 17, 6, 8, 16, 18, 2, 10, 14, 22, 1, 3, 5, 9, 15, 19, 21, 23, 0, 4,
                20, 24,
            ];
            for k in ORDER {
                let o = [c[0] + k % 5 - 2, c[1] + k / 5 - 2];
                let off = [0, 1].map(|a| {
                    let low = o[a] as f64 - q[a];
                    low.max(-1.0 - low).max(0.0)
                });
                if off[0].max(off[1]) >= next {
                    continue;
                }
                let w = [o[0].rem_euclid(4 * r), o[1].rem_euclid(4 * r)];
                let at = |a: i64| random([w[0], w[1], a], seed);
                let d = (o[0] as f64 + at(1) - q[0]).hypot(o[1] as f64 + at(2) - q[1]);
                if d < near {
                    (next, near, id) = (near, d, at(3));
                } else if d < next {
                    next = d;
                }
            }
            let j = 1.0 - step(0.03, 0.09, next - near);
            [id, j, 1.0 - j]
        }
    }
}

/// Colours a pattern has if none are given, linear; the last is the joints' where it has any.
pub fn default_colors(p: Pattern) -> Vec<[f64; 3]> {
    match p {
        Pattern::Checker => vec![[0.8; 3], [0.05; 3]],
        Pattern::Stripes | Pattern::Dots => vec![[0.8; 3], [0.35, 0.03, 0.03]],
        Pattern::Tiles => vec![[0.75, 0.76, 0.74], [0.62, 0.64, 0.62], [0.25; 3]],
        Pattern::Bricks => vec![
            [0.33, 0.085, 0.04],
            [0.19, 0.045, 0.025],
            [0.42, 0.39, 0.35],
        ],
        Pattern::Wood => vec![[0.42, 0.22, 0.09], [0.2, 0.085, 0.028]],
        Pattern::Planks => vec![[0.44, 0.25, 0.115], [0.2, 0.09, 0.034], [0.02, 0.01, 0.005]],
        Pattern::Marble => vec![[0.82, 0.81, 0.79], [0.16, 0.17, 0.19]],
        Pattern::Noise => vec![[0.05; 3], [0.8; 3]],
        Pattern::Cells => vec![[0.36, 0.34, 0.31], [0.16, 0.15, 0.14], [0.045, 0.042, 0.04]],
    }
}

/// Whether a pattern draws joints, whose colour is the last one given.
pub fn has_joints(p: Pattern) -> bool {
    matches!(
        p,
        Pattern::Tiles | Pattern::Bricks | Pattern::Planks | Pattern::Cells
    )
}

/// What a pattern's picture is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Map {
    /// sRGB colours.
    Color,
    /// Bumps, as a tangent-space normal map; 1 is a depth of 1% of the picture's width.
    Normal(f64),
    /// Smoothest on top, roughest in the joints, between these two.
    Roughness(f64, f64),
}

/// Pictures made before, and what the last pattern looked like: agents build the same room again
/// and again, and a colour picture is followed by the bumps of the same boards.
#[derive(Default)]
struct Known {
    files: std::collections::VecDeque<(String, Arc<Vec<u8>>)>,
    looks: Option<(String, Arc<Vec<[f64; 3]>>)>,
}

/// As many bytes of pictures are kept, at most.
const KEPT: usize = 64 << 20;

/// A square picture of a pattern that tiles without a seam, as a PNG file. `colors` holds at
/// least two, three for a pattern with joints.
pub fn picture(
    p: Pattern,
    map: Map,
    colors: &[[f64; 3]],
    repeat: u32,
    seed: u64,
    size: u32,
) -> Arc<Vec<u8>> {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let kind = format!("{p:?}/{repeat}/{seed}/{size}");
    let key = format!("{kind}/{map:?}/{colors:?}");
    let looks = {
        let mut k = known();
        let k = k.get_or_insert_with(Known::default);
        if let Some(f) = k.files.iter().find(|f| f.0 == key) {
            return f.1.clone();
        }
        let same = k.looks.as_ref().filter(|l| l.0 == kind);
        same.map(|l| l.1.clone())
    };
    let looks = looks.unwrap_or_else(|| Arc::new(looks_of(p, repeat, seed, size as usize)));
    let file = Arc::new(picture_png(&drawn(p, map, colors, &looks, size), size));
    let mut k = known();
    let k = k.get_or_insert_with(Known::default);
    k.looks = Some((kind, looks));
    k.files.push_back((key, file.clone()));
    let mut all: usize = k.files.iter().map(|f| f.1.len()).sum();
    while all > KEPT {
        let Some(old) = k.files.pop_front() else {
            break;
        };
        all -= old.1.len();
    }
    file
}

/// [`look`] at every point of a picture.
fn looks_of(p: Pattern, repeat: u32, seed: u64, n: usize) -> Vec<[f64; 3]> {
    let at = |i: usize| (i as f64 + 0.5) / n as f64;
    par::map(n * n, |i| look(p, at(i % n), at(i / n), repeat, seed))
}

/// The picture, 8-bit RGB.
fn drawn(p: Pattern, map: Map, colors: &[[f64; 3]], looks: &[[f64; 3]], size: u32) -> Vec<u8> {
    let n = size as usize;
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let srgb = |v: f64| {
        byte(if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
    };
    let main = &colors[..colors.len() - has_joints(p) as usize];
    let last = DVec3::from_array(colors[colors.len() - 1]);
    let texels = par::map(n * n, |i| {
        let [t, j, height] = looks[i];
        let (x, y) = (i % n, i / n);
        match map {
            Map::Color => {
                let f = t * (main.len() - 1) as f64;
                let k = (f as usize).min(main.len() - 1);
                let (a, b) = (main[k], main[(k + 1).min(main.len() - 1)]);
                let c = DVec3::from_array(a).lerp(DVec3::from_array(b), f - k as f64);
                c.lerp(last, if has_joints(p) { j } else { 0.0 })
                    .to_array()
                    .map(srgb)
            }
            Map::Normal(s) => {
                let h = |x: usize, y: usize| looks[(y % n) * n + x % n][2];
                let k = s * 0.01 * n as f64 / 2.0;
                let dx = (h(x + 1, y) - h(x + n - 1, y)) * k;
                let dy = (h(x, y + 1) - h(x, y + n - 1)) * k;
                let v = DVec3::new(-dx, dy, 1.0).normalize();
                (v * 0.5 + 0.5).to_array().map(byte)
            }
            Map::Roughness(a, b) => [byte(b + (a - b) * height); 3],
        }
    });
    texels.into_flattened()
}

/// A square picture as a PNG file.
pub fn picture_png(rgb: &[u8], size: u32) -> Vec<u8> {
    picture_file(rgb, size, size)
}

/// A picture so many points wide and high as a PNG file; with four bytes per point the last is
/// how solid it is.
pub fn picture_file(rgb: &[u8], wide: u32, high: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, wide, high);
    let points = wide as usize * high as usize;
    enc.set_color(if rgb.len() == points * 4 {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut w = enc.write_header().expect("a header into memory");
    w.write_image_data(rgb)
        .expect("as many bytes as the header says");
    w.finish().expect("an end into memory");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same, step by step as one would write it down.
    fn plainly(p: DVec3, seed: u64, period: Option<[i64; 3]>) -> f64 {
        let cell = p.floor();
        let f = p - cell;
        let i = [cell.x as i64, cell.y as i64, cell.z as i64];
        let s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
        let mut sum = 0.0;
        for k in 0..8 {
            let o = [k & 1, k >> 1 & 1, k >> 2 & 1];
            let mut c = [0, 1, 2].map(|a| i[a].wrapping_add(o[a]));
            if let Some(n) = period {
                c = [0, 1, 2].map(|a| c[a].rem_euclid(n[a].max(1)));
            }
            let h = hash(c, seed);
            // A direction to one of a cube's twelve edges.
            let (a, b) = (1.0 - (h & 1) as f64 * 2.0, 1.0 - (h >> 1 & 1) as f64 * 2.0);
            let g = [
                DVec3::new(a, b, 0.0),
                DVec3::new(a, 0.0, b),
                DVec3::new(0.0, a, b),
            ][(h >> 8) as usize % 3];
            let o = DVec3::new(o[0] as f64, o[1] as f64, o[2] as f64);
            let w = o * s + (1.0 - o) * (1.0 - s);
            sum += g.dot(f - o) * w.x * w.y * w.z;
        }
        sum
    }

    #[test]
    fn a_picture_known_already_is_the_one_asked_for() {
        let make = |map, seed, colors: &[[f64; 3]]| {
            let known = picture(Pattern::Planks, map, colors, 3, seed, 64);
            let looks = looks_of(Pattern::Planks, 3, seed, 64);
            let fresh = picture_png(&drawn(Pattern::Planks, map, colors, &looks, 64), 64);
            assert_eq!(*known, fresh, "{map:?} {seed}");
        };
        let own = default_colors(Pattern::Planks);
        let red = [[0.5, 0.0, 0.0], [0.2, 0.0, 0.0], [0.0; 3]];
        for _ in 0..2 {
            make(Map::Color, 1, &own);
            make(Map::Normal(1.0), 1, &own);
            make(Map::Normal(2.0), 1, &own);
            make(Map::Color, 1, &red);
            make(Map::Color, 2, &red);
            make(Map::Roughness(0.2, 0.7), 1, &own);
        }
    }

    #[test]
    fn noise_is_to_the_bit_what_it_was() {
        for k in 0..40_000 {
            let r = |a: i64| random([k, a, 7], 3) - 0.5;
            let wide = [4.0, 300.0, 1e8, 1e12][k as usize % 4];
            let mut p = DVec3::new(r(0), r(1), r(2)) * wide;
            // Often flat, or on the border of a cell.
            if k % 3 == 0 {
                p.z = p.z.round();
            }
            if k % 5 == 0 {
                p = p.round();
            }
            if k % 7 == 0 {
                p.y = -0.0;
            }
            let n = [0, 1, 2].map(|a| (random([k, a, 8], 3) * 40.0) as i64);
            for period in [None, Some(n)] {
                let (a, b) = (noise(p, k as u64, period), plainly(p, k as u64, period));
                assert_eq!(a, b, "{p} {period:?}");
            }
        }
    }

    const ALL: [Pattern; 10] = [
        Pattern::Checker,
        Pattern::Stripes,
        Pattern::Dots,
        Pattern::Tiles,
        Pattern::Bricks,
        Pattern::Wood,
        Pattern::Planks,
        Pattern::Marble,
        Pattern::Noise,
        Pattern::Cells,
    ];

    #[test]
    fn patterns_tile_and_stay_in_range() {
        for p in ALL {
            for i in 0..200 {
                let v = (i as f64 + 0.5) / 200.0;
                for (a, b) in [((1e-7, v), (1.0 - 1e-7, v)), ((v, 1e-7), (v, 1.0 - 1e-7))] {
                    let (a, b) = (look(p, a.0, a.1, 2, 3), look(p, b.0, b.1, 2, 3));
                    assert!(a.iter().all(|v| (-0.21..=1.21).contains(v)), "{p:?} {a:?}");
                    // Checks and stripes, and the two sides of a joint, differ at an edge.
                    if matches!(
                        p,
                        Pattern::Wood
                            | Pattern::Marble
                            | Pattern::Noise
                            | Pattern::Dots
                            | Pattern::Cells
                    ) {
                        assert!((a[0] - b[0]).abs() < 1e-3, "{p:?} at {v}: {a:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn terrain_stays_within_its_height() {
        let m = Mesh::plane([4.0, 4.0], 40);
        for ridged in [false, true] {
            let d = displace(&m, 0.5, 1.0, 5, ridged, true, 1);
            let b = d.local_bounds();
            assert!(
                b.min.y >= 0.0 && b.max.y <= 0.5 && b.max.y - b.min.y > 0.15,
                "{b:?}"
            );
            assert_ne!(d, displace(&m, 0.5, 1.0, 5, ridged, true, 2));
        }
    }

    #[test]
    fn unwrapped_walls_show_the_picture_upright_and_unmirrored() {
        let m = unwrap(&Mesh::cuboid([2.0, 1.0, 3.0]), 0.5);
        for (i, f) in m.faces.iter().enumerate() {
            let p = |k: usize| DVec3::from_array(m.positions[f.indices[k] as usize]);
            let (a, b) = (p(1) - p(0), p(2) - p(0));
            let uv = |k: usize| {
                glam::DVec2::new(
                    (f.uvs[k][0] - f.uvs[0][0]) as f64,
                    -(f.uvs[k][1] - f.uvs[0][1]) as f64,
                )
            };
            // Same area at the scale asked for, and the same way round seen from outside.
            let shown = uv(1).perp_dot(uv(2));
            let real = a.cross(b).dot(m.face_normal(i)) / 0.25;
            assert!((shown - real).abs() < 1e-5, "face {i}: {shown} {real}");
        }
    }
}

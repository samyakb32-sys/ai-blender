//! Quick pictures, `quality: "draft"`: made by the processor alone, in hundredths of a second,
//! so an agent can look at what it made after every step. Shapes, colours, textures and one soft
//! shadow are right; the light of the scene is not followed.

use engine3d_geometry::{par, Aabb, DrawMesh, Mesh};
use engine3d_protocol as p;
use engine3d_scene::model::{Camera, Light, Material, MeshAsset, UvPlace};
use engine3d_scene::{Pose, Scene};
use glam::{DMat3, DMat4, DVec3, DVec4, Vec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

/// Samples of a pixel along each side.
const FINE: usize = 2;
/// Rows of pixels done at once.
const BAND: usize = 16;
/// Side of the picture the light sees.
const SHADOW: usize = 1024;
const NONE: u32 = u32::MAX;

/// What is asked for.
struct Ask<'a> {
    pub camera: &'a Camera,
    pub time: f64,
    pub size: [u32; 2],
    /// Blue above, as under `preset: "sky"`.
    pub sky: bool,
    pub background: Option<[f64; 3]>,
    pub transparent: bool,
    pub ground: bool,
    pub ground_color: Option<[f64; 3]>,
}

/// RGB, or RGBA with `transparent`, and what is seen in it.
struct Seen {
    pub pixels: Vec<u8>,
    pub objects: Vec<p::VisibleObject>,
}

struct Picture {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    /// Of each byte, as light.
    light: [f32; 256],
}

impl Picture {
    fn read(png: &[u8]) -> Option<Picture> {
        let img = engine3d_import::image::read(png, "picture")
            .ok()?
            .to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        (w > 0 && h > 0).then(|| Picture {
            w,
            h,
            rgba: img.into_raw(),
            light: std::array::from_fn(|v| linear(v as u8)),
        })
    }

    /// The mean of a few points within `wide` (in parts of the picture), against flicker.
    fn at(&self, uv: [f32; 2], wide: f32) -> [f32; 4] {
        let one = |u: f32, v: f32| {
            let x = (u.rem_euclid(1.0) * self.w as f32) as usize;
            let y = (v.rem_euclid(1.0) * self.h as f32) as usize;
            let at = (y.min(self.h - 1) * self.w + x.min(self.w - 1)) * 4;
            let c = &self.rgba[at..at + 4];
            let l = |k: usize| self.light[usize::from(c[k])];
            [l(0), l(1), l(2), f32::from(c[3]) / 255.0]
        };
        if wide * (self.w.max(self.h) as f32) < 1.5 {
            return one(uv[0], uv[1]);
        }
        let mut sum = [0.0; 4];
        for (i, j) in (0..16).map(|k| (k % 4, k / 4)) {
            let off = |k: i32| (k as f32 - 1.5) * 0.25 * wide;
            let c = one(uv[0] + off(i), uv[1] + off(j));
            (0..4).for_each(|k| sum[k] += c[k] / 16.0);
        }
        sum
    }
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// What one picture leaves for the next, by hash.
#[derive(Default)]
struct Kept {
    pictures: HashMap<String, Option<Arc<Picture>>>,
    meshes: HashMap<String, Arc<DrawMesh>>,
}

impl Kept {
    /// The most bytes kept between requests.
    const MOST: usize = 256 << 20;

    fn bytes(&self) -> usize {
        let pictures = self.pictures.values().flatten().map(|p| p.rgba.len());
        let meshes = self.meshes.values();
        let meshes = meshes.map(|m| m.positions.len() * 36 + m.indices.len() * 6);
        pictures.chain(meshes).sum()
    }
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// A material made simple.
struct Look {
    base: Vec3,
    alpha: f32,
    metal: f32,
    shine: f32,
    glow: Vec3,
    picture: Option<Arc<Picture>>,
    place: Option<([f32; 2], [f32; 2], [f32; 2])>,
    cutoff: Option<f32>,
    /// Shows what is behind it.
    clear: bool,
    glass: bool,
    both: bool,
}

impl Look {
    fn of(m: &Material, picture: Option<Arc<Picture>>, left: f64) -> Look {
        let [r, g, b, a] = m.base_color.map(|v| v as f32);
        let glass = m.transmission > 0.4;
        let most = m.emissive.iter().fold(0.0f64, |a, b| a.max(*b));
        let glow = match most > 0.0 {
            // However bright it is, it is no brighter than white here.
            true => Vec3::from(m.emissive.map(|v| (v / most) as f32)) * (most.min(1.0) as f32),
            false => Vec3::ZERO,
        };
        let alpha = match m.alpha_cutoff {
            Some(_) => 1.0,
            None => a,
        } * left as f32;
        Look {
            base: Vec3::new(r, g, b),
            alpha,
            metal: m.metallic as f32,
            shine: (1.0 - m.roughness as f32).max(0.0),
            glow,
            clear: glass || alpha < 1.0 || (m.alpha_blend && picture.is_some()),
            picture,
            place: (!m.place.is_plain()).then(|| place(&m.place)),
            cutoff: m.alpha_cutoff.map(|c| c as f32),
            glass,
            both: m.double_sided,
        }
    }

    fn uv(&self, uv: [f32; 2]) -> [f32; 2] {
        let Some((offset, [s, c], scale)) = self.place else {
            return uv;
        };
        let (u, v) = (uv[0] * scale[0], uv[1] * scale[1]);
        [offset[0] + c * u + s * v, offset[1] - s * u + c * v]
    }
}

fn place(p: &UvPlace) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let (offset, turn, scale) = p.to_gltf();
    let (s, c) = turn.sin_cos();
    (
        offset.map(|v| v as f32),
        [s as f32, c as f32],
        scale.map(|v| v as f32),
    )
}

/// One node's mesh in the world.
struct Piece {
    draw: Arc<DrawMesh>,
    world: DMat4,
    normal: DMat3,
    turned: bool,
    bounds: Aabb,
    /// Index of its materials, and which each of its faces has (empty: the first).
    looks: Vec<usize>,
    faces: Vec<u16>,
    object: u32,
    in_view: bool,
    shades: bool,
}

/// A triangle in the picture.
#[derive(Clone, Copy)]
struct Tri {
    /// Where, in samples, and how near.
    at: [[f32; 3]; 3],
    /// 1 / depth at the corners.
    iw: [f32; 3],
    piece: u32,
    index: u32,
    look: u32,
    /// Where its corners are in the one it was cut from, if it was.
    cut: u32,
}

#[derive(Default)]
struct Flat {
    tris: Vec<Tri>,
    cuts: Vec<[Vec3; 3]>,
}

/// Where a mesh goes: the matrix, the size in samples, and whether far is small.
struct View {
    m: DMat4,
    w: f64,
    h: f64,
    flat: bool,
}

impl View {
    fn new(m: DMat4, w: usize, h: usize, flat: bool) -> View {
        let (w, h) = (w as f64, h as f64);
        View { m, w, h, flat }
    }

    fn sees(&self, b: &Aabb) -> bool {
        if b.is_empty() {
            return false;
        }
        let all: Vec<DVec4> = b.corners().iter().map(|c| self.m * c.extend(1.0)).collect();
        let out = |f: &dyn Fn(&DVec4) -> bool| all.iter().all(f);
        !(out(&|p| p.x < -p.w)
            || out(&|p| p.x > p.w)
            || out(&|p| p.y < -p.w)
            || out(&|p| p.y > p.w)
            || out(&|p| p.z < 0.0)
            || out(&|p| p.z > p.w))
    }

    /// Triangles of a piece as they lie in the picture.
    fn flatten(&self, n: usize, piece: &Piece, looks: &[Look], shadow: bool) -> Flat {
        let m = self.m * piece.world;
        let points = piece.draw.positions.iter();
        let points: Vec<DVec4> = points
            .map(|q| m * Vec3::from(*q).as_dvec3().extend(1.0))
            .collect();
        let mut out = Flat::default();
        for (i, t) in piece.draw.indices.chunks_exact(3).enumerate() {
            let p = [0, 1, 2].map(|k| points[t[k] as usize]);
            let face = piece.draw.triangle_face[i] as usize;
            let look = piece.looks[piece.faces.get(face).map_or(0, |l| usize::from(*l))];
            let l = &looks[look];
            if shadow && l.clear {
                continue;
            }
            let both = shadow || l.both || l.clear || l.cutoff.is_some();
            let whole = Tri {
                at: [[0.0; 3]; 3],
                iw: [0.0; 3],
                piece: n as u32,
                index: i as u32,
                look: look as u32,
                cut: NONE,
            };
            let hidden = |q: &DVec4| q.z < 0.0 || q.w <= 1e-9;
            if !p.iter().any(hidden) {
                out.tris.extend(self.place(whole, p, both, piece.turned));
                continue;
            }
            // What is nearer than the camera sees is cut off.
            let corner = [Vec3::X, Vec3::Y, Vec3::Z];
            let mut ring: Vec<(DVec4, Vec3)> = Vec::with_capacity(4);
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                if a.z >= 0.0 {
                    ring.push((a, corner[k]));
                }
                if (a.z >= 0.0) != (b.z >= 0.0) {
                    let u = a.z / (a.z - b.z);
                    let c = corner[k].lerp(corner[(k + 1) % 3], u as f32);
                    ring.push((a.lerp(b, u), c));
                }
            }
            if ring.iter().any(|q| q.0.w <= 1e-9) {
                continue;
            }
            for k in 2..ring.len() {
                let three = [ring[0], ring[k - 1], ring[k]];
                let cut = out.cuts.len() as u32;
                let part = Tri { cut, ..whole };
                if let Some(t) = self.place(part, three.map(|q| q.0), both, piece.turned) {
                    out.tris.push(t);
                    out.cuts.push(three.map(|q| q.1));
                }
            }
        }
        out
    }

    fn place(&self, mut t: Tri, p: [DVec4; 3], both: bool, turned: bool) -> Option<Tri> {
        let s = p.map(|q| {
            let x = (q.x / q.w * 0.5 + 0.5) * self.w;
            let y = (0.5 - q.y / q.w * 0.5) * self.h;
            [x, y, if self.flat { 1.0 - q.z } else { 1.0 / q.w }]
        });
        let area =
            (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[1][1] - s[0][1]) * (s[2][0] - s[0][0]);
        // Anticlockwise from the front is clockwise with y down.
        if area == 0.0 || !both && (area < 0.0) == turned {
            return None;
        }
        // Nowhere on a sample.
        for (a, most) in [(0, self.w), (1, self.h)] {
            let lo = s.iter().fold(f64::MAX, |l, q| l.min(q[a]));
            let hi = s.iter().fold(f64::MIN, |l, q| l.max(q[a]));
            if hi < 0.0 || lo > most || (lo - 0.5).ceil() > (hi - 0.5).floor() {
                return None;
            }
        }
        t.at = s.map(|q| q.map(|v| v as f32));
        t.iw = p.map(|q| (1.0 / q.w) as f32);
        Some(t)
    }
}

/// Every sample a triangle covers in rows `from..to`: where, how near, and the shares of the
/// corners in the picture.
fn fill(t: &Tri, w: usize, from: usize, to: usize, mut f: impl FnMut(usize, usize, f32, [f32; 3])) {
    let mut p = t.at.map(|q| q.map(f64::from));
    let area = |p: &[[f64; 3]; 3]| {
        (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0])
    };
    let mut a = area(&p);
    let swapped = a < 0.0;
    if swapped {
        p.swap(1, 2);
        a = -a;
    }
    if a <= 0.0 {
        return;
    }
    let span = |k: usize, lo: usize, hi: usize| {
        let least = p[0][k].min(p[1][k]).min(p[2][k]);
        let most = p[0][k].max(p[1][k]).max(p[2][k]);
        let first = (least - 0.5).ceil().max(lo as f64) as usize;
        let last = (most - 0.5).floor().min(hi as f64 - 1.0);
        (first, if last < 0.0 { 0 } else { last as usize + 1 })
    };
    let ((x0, x1), (y0, y1)) = (span(0, 0, w), span(1, from, to));
    // Opposite each corner: how fast its share grows to the right and down.
    let edge = |k: usize| {
        let (q, r) = (p[(k + 1) % 3], p[(k + 2) % 3]);
        let (dx, dy) = (-(r[1] - q[1]), r[0] - q[0]);
        // A sample on the edge of two belongs to one of them.
        let mine = dx > 0.0 || dx == 0.0 && dy > 0.0;
        (q, dx, dy, mine)
    };
    let edges = [edge(0), edge(1), edge(2)];
    let z = [p[0][2], p[1][2], p[2][2]];
    for y in y0..y1 {
        let py = y as f64 + 0.5;
        let start = edges.map(|(q, dx, dy, _)| (x0 as f64 + 0.5 - q[0]) * dx + (py - q[1]) * dy);
        let mut been = false;
        for x in x0..x1 {
            let on = (x - x0) as f64;
            let e = [0, 1, 2].map(|k| start[k] + on * edges[k].1);
            if (0..3).any(|k| e[k] < 0.0 || e[k] == 0.0 && !edges[k].3) {
                if been {
                    break;
                }
                continue;
            }
            been = true;
            let s = e.map(|v| v / a);
            let near = s[0] * z[0] + s[1] * z[1] + s[2] * z[2];
            let s = s.map(|v| v as f32);
            let s = if swapped { [s[0], s[2], s[1]] } else { s };
            f(x, y, near as f32, s);
        }
    }
}

/// The picture the light sees: how near to it.
struct Shade {
    m: DMat4,
    near: Vec<f32>,
    /// Metres between two samples.
    step: f64,
}

impl Shade {
    /// Share of the light that gets to a place.
    fn at(&self, p: DVec3, n: DVec3) -> f32 {
        let q = self.m.project_point3(p + n * self.step * 2.0);
        let x = (q.x * 0.5 + 0.5) * SHADOW as f64 - 0.5;
        let y = (0.5 - q.y * 0.5) * SHADOW as f64 - 0.5;
        let near = (1.0 - q.z) as f32 + 0.0005;
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let open = |i: i64, j: i64| {
            let (x, y) = (x.floor() as i64 + i, y.floor() as i64 + j);
            let inside = (0..SHADOW as i64).contains(&x) && (0..SHADOW as i64).contains(&y);
            let it = inside.then(|| self.near[y as usize * SHADOW + x as usize]);
            f64::from(u8::from(it.is_none_or(|v| v <= near)))
        };
        // Three by three with soft ends.
        let side = |f: f64| [1.0 - f, 1.0, 1.0, f];
        let (wx, wy) = (side(fx), side(fy));
        let mut sum = 0.0;
        for (i, j) in (0..16).map(|k| (k % 4, k / 4)) {
            sum += wx[i] * wy[j] * open(i as i64 - 1, j as i64 - 1);
        }
        (sum / 9.0) as f32
    }
}

struct Light1 {
    /// Towards it.
    to: DVec3,
    color: Vec3,
    shade: Option<Shade>,
}

/// The strongest sun of the scene, else one from behind the viewer's left shoulder.
fn key(scene: &Scene, cam: &Camera) -> (DVec3, Vec3) {
    let sun = scene.lights.values().filter_map(|l| match &**l {
        Light::Directional {
            direction,
            lux,
            color,
            ..
        } => Some((*lux, *direction, *color)),
        _ => None,
    });
    let best = sun.max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, way, color)) = best {
        let to = -DVec3::from_array(way).normalize_or(DVec3::NEG_Y);
        let most = color.iter().fold(1e-9f64, |a, b| a.max(*b));
        let tint = Vec3::from(color.map(|v| (v / most) as f32));
        return (to, Vec3::ONE.lerp(tint, 0.6));
    }
    let ahead = cam.ahead();
    let right = ahead.cross(DVec3::Y).normalize_or(DVec3::X);
    let back = right.cross(DVec3::Y).normalize_or(DVec3::Z);
    // `back` points ahead along the ground.
    let to = -right * 0.55 + DVec3::Y * 1.0 + back * 0.7;
    (to.normalize(), Vec3::ONE)
}

/// What is all around: the light that a smooth thing shows from a direction.
fn around(up: f32, sky: bool) -> Vec3 {
    let t = up.clamp(-1.0, 1.0);
    let (top, side, low) = if sky {
        (
            Vec3::new(0.18, 0.38, 0.78),
            Vec3::new(0.75, 0.86, 0.95),
            Vec3::new(0.30, 0.29, 0.27),
        )
    } else {
        (Vec3::splat(1.0), Vec3::splat(0.62), Vec3::splat(0.20))
    };
    if t >= 0.0 {
        side.lerp(top, t.sqrt())
    } else {
        side.lerp(low, (-t * 4.0).min(1.0))
    }
}

struct Stage<'a> {
    ask: &'a Ask<'a>,
    pieces: Vec<Piece>,
    looks: Vec<Look>,
    light: Light1,
    tris: Vec<Tri>,
    cuts: Vec<[Vec3; 3]>,
    eye: DVec3,
    ahead: DVec3,
    back: DMat4,
    floor: Option<(f64, DVec3, f64, Vec3)>,
}

impl Stage<'_> {
    fn flat(&self) -> bool {
        self.ask.camera.ortho_height.is_some()
    }

    /// Shares of the corners in the world.
    fn shares(&self, t: &Tri, s: [f32; 3]) -> Vec3 {
        let w = Vec3::new(s[0] * t.iw[0], s[1] * t.iw[1], s[2] * t.iw[2]);
        let w = w / (w.x + w.y + w.z).max(f32::MIN_POSITIVE);
        match self.cuts.get(t.cut as usize) {
            Some(c) if t.cut != NONE => c[0] * w.x + c[1] * w.y + c[2] * w.z,
            _ => w,
        }
    }

    fn corners(&self, t: &Tri) -> [usize; 3] {
        let i = t.index as usize * 3;
        let of = &self.pieces[t.piece as usize].draw.indices;
        [of[i], of[i + 1], of[i + 2]].map(|v| v as usize)
    }

    /// The colour of its picture, and how much of it a pixel spans.
    fn painted(&self, t: &Tri, w: Vec3) -> [f32; 4] {
        let look = &self.looks[t.look as usize];
        let Some(picture) = &look.picture else {
            return [1.0; 4];
        };
        let uvs = &self.pieces[t.piece as usize].draw.uvs;
        let uv = self
            .corners(t)
            .map(|c| uvs.get(c).copied().unwrap_or_default());
        let at = [0, 1].map(|k| uv[0][k] * w.x + uv[1][k] * w.y + uv[2][k] * w.z);
        // Area on the picture for area on the screen.
        let cross = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
        };
        let p = t.at.map(|q| [q[0], q[1]]);
        let scale = look.place.map_or(1.0, |p| (p.2[0] * p.2[1]).abs());
        let share = match t.cut == NONE {
            true => cross(uv[0], uv[1], uv[2]) * scale / cross(p[0], p[1], p[2]).max(1e-9),
            false => 0.0,
        };
        picture.at(look.uv(at), share.sqrt() * FINE as f32)
    }

    /// Light from a triangle, and how much it covers.
    fn shaded(&self, t: &Tri, s: [f32; 3]) -> (Vec3, f32) {
        let (look, piece) = (&self.looks[t.look as usize], &self.pieces[t.piece as usize]);
        let w = self.shares(t, s);
        let c = self.corners(t);
        let mix = |v: &[[f32; 3]]| {
            let at = |k: usize| Vec3::from(v[c[k]]);
            at(0) * w.x + at(1) * w.y + at(2) * w.z
        };
        let place = piece
            .world
            .transform_point3(mix(&piece.draw.positions).as_dvec3());
        let n = piece.normal * mix(&piece.draw.normals).as_dvec3();
        let mut n = n.normalize_or(DVec3::Y);
        let out = match self.flat() {
            true => -self.ahead,
            false => (self.eye - place).normalize_or(DVec3::Y),
        };
        if n.dot(out) < 0.0 {
            n = -n;
        }
        let paint = self.painted(t, w);
        let mut base = look.base * Vec3::new(paint[0], paint[1], paint[2]);
        if !piece.draw.colors.is_empty() {
            base *= mix(&piece.draw.colors);
        }
        let facing = n.dot(self.light.to) as f32;
        let open = match &self.light.shade {
            Some(s) if facing > 0.0 => s.at(place, n),
            _ => 1.0,
        };
        let sun = self.light.color * facing.max(0.0) * open;
        let even = 0.30 + 0.24 * (n.y as f32 * 0.5 + 0.5);
        let dull = base * (sun * 0.72 + Vec3::splat(even));
        // What a smooth surface mirrors: the surroundings, and the sun as a soft spot.
        let mirrored = n * (2.0 * n.dot(out)) - out;
        let edge = (1.0 - n.dot(out).clamp(0.0, 1.0) as f32).powi(5);
        let sharp = look.shine * look.shine;
        let spot = mirrored.dot(self.light.to).max(0.0) as f32;
        let spot = spot.powf(4.0 + 200.0 * sharp * sharp) * (0.1 + sharp) * open;
        let seen = around(mirrored.y as f32, self.ask.sky);
        let seen = Vec3::splat(even * 1.3).lerp(seen, look.shine);
        let f = 0.04 + (0.96 * edge * sharp);
        let plain = dull * (1.0 - f) + seen * f + self.light.color * spot * 0.5;
        let metal = base * (seen + self.light.color * spot * 1.2);
        let mut light = plain.lerp(metal, look.metal) + look.glow * Vec3::from_slice(&paint[..3]);
        let mut alpha = look.alpha * paint[3];
        if look.glass {
            // Its own colour lightly, and what it mirrors at the edge.
            let f = 0.06 + 0.9 * edge;
            light = base * 0.55 * (1.0 - f) + seen * f + self.light.color * spot;
            let deep = 1.0 - (base.x + base.y + base.z) / 3.0;
            alpha = (0.14 + 0.5 * deep + f).min(1.0) * look.alpha;
        }
        if look.cutoff.is_some() {
            alpha = look.alpha;
        }
        (light, alpha.clamp(0.0, 1.0))
    }

    /// What is behind everything at a pixel, and how much of it there is.
    fn behind(&self, x: usize, y: usize) -> (Vec3, f32) {
        let [w, h] = self.ask.size.map(f64::from);
        let (u, v) = (
            (x as f64 + 0.5) / w * 2.0 - 1.0,
            1.0 - (y as f64 + 0.5) / h * 2.0,
        );
        let far = self.back.project_point3(DVec3::new(u, v, 0.9));
        let (from, way) = match self.flat() {
            true => (self.back.project_point3(DVec3::new(u, v, 0.0)), self.ahead),
            false => (self.eye, (far - self.eye).normalize_or(self.ahead)),
        };
        let color = match self.ask.background {
            Some(c) => Vec3::from(c.map(|v| v as f32)),
            None if self.ask.sky => around(way.y as f32, true),
            None => Vec3::splat(0.30 + 0.08 * (v as f32)),
        };
        let none = (color, f32::from(u8::from(!self.ask.transparent)));
        let Some((level, middle, wide, own)) = self.floor else {
            return none;
        };
        let t = (level - from.y) / way.y;
        if !t.is_finite() || t <= 0.0 {
            return none;
        }
        let place = from + way * t;
        let far = place.distance(middle) / wide;
        let fade = ((6.0 - far) / 3.5).clamp(0.0, 1.0) as f32;
        let facing = self.light.to.y.max(0.0) as f32;
        let open = self.light.shade.as_ref();
        let open = open.map_or(1.0, |s| s.at(place, DVec3::Y));
        if self.ask.transparent {
            return (Vec3::ZERO, (1.0 - open) * 0.45 * fade);
        }
        let lit = own * (self.light.color * facing * open * 0.72 + Vec3::splat(0.54));
        (color.lerp(lit, fade), 1.0)
    }
}

/// Which triangles touch each band of `rows` rows.
fn bands(tris: &[Tri], h: usize, rows: usize) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); h.div_ceil(rows)];
    for (i, t) in tris.iter().enumerate() {
        let lo = t.at.iter().fold(f32::MAX, |l, q| l.min(q[1])).max(0.0);
        let hi = t.at.iter().fold(f32::MIN, |l, q| l.max(q[1]));
        let first = lo as usize / rows;
        let last = (hi.max(0.0) as usize / rows).min(out.len() - 1);
        (first..=last).for_each(|b| out[b].push(i as u32));
    }
    out
}

impl Stage<'_> {
    /// Whether a place on a picture with holes is none.
    fn there(&self, t: &Tri, s: [f32; 3]) -> bool {
        let look = &self.looks[t.look as usize];
        look.cutoff
            .filter(|_| look.picture.is_some())
            .is_none_or(|c| self.painted(t, self.shares(t, s))[3] >= c)
    }

    fn shade(&self, view: &View, step: f64) -> Shade {
        let which: Vec<usize> = (0..self.pieces.len())
            .filter(|i| self.pieces[*i].shades && view.sees(&self.pieces[*i].bounds))
            .collect();
        let flats = par::map(which.len(), |k| {
            let i = which[k];
            Arc::new(view.flatten(i, &self.pieces[i], &self.looks, true))
        });
        let tris: Vec<Tri> = flats.iter().flat_map(|f| f.tris.iter().copied()).collect();
        let lists = bands(&tris, SHADOW, 64);
        let mut near = vec![0.0f32; SHADOW * SHADOW];
        let mut parts: Vec<_> = near.chunks_mut(SHADOW * 64).enumerate().collect();
        par::for_each(&mut parts, |(b, part)| {
            let from = *b * 64;
            for i in &lists[*b] {
                let t = &tris[*i as usize];
                // Cut ones are left whole: nothing stands nearer than this light.
                let holes = self.looks[t.look as usize].cutoff.is_some() && t.cut == NONE;
                fill(t, SHADOW, from, from + 64, |x, y, z, s| {
                    let at = &mut part[(y - from) * SHADOW + x];
                    if z > *at && (!holes || self.there(t, s)) {
                        *at = z;
                    }
                });
            }
        });
        let m = view.m;
        Shade { m, near, step }
    }

    fn paint(&self) -> (Vec<u8>, Vec<u64>, Vec<u64>) {
        let [w, h] = self.ask.size.map(|v| v as usize);
        let wide = w * FINE;
        let each = if self.ask.transparent { 4 } else { 3 };
        let lists = bands(&self.tris, h * FINE, BAND * FINE);
        let mut pixels = vec![0u8; w * h * each];
        let n = self.pieces.iter().map(|p| p.object as usize).max();
        let n = n.map_or(0, |n| n + 1);
        type Band<'a> = (usize, &'a mut [u8], Vec<u64>, Vec<u64>);
        let parts = pixels.chunks_mut(w * BAND * each).enumerate();
        let mut parts: Vec<Band> = parts.map(|(b, p)| (b, p, vec![], vec![])).collect();
        par::for_each(&mut parts, |(b, part, seen, through)| {
            (*seen, *through) = (vec![0; n], vec![0; n]);
            let rows = part.len() / (w * each);
            let (top, from) = (*b * BAND, *b * BAND * FINE);
            let all = wide * rows * FINE;
            let mut near = vec![0.0f32; all];
            let mut whose = vec![NONE; all];
            let mut shares = vec![[0.0f32; 3]; all];
            let mut clear = Vec::new();
            for i in &lists[*b] {
                let t = &self.tris[*i as usize];
                let look = &self.looks[t.look as usize];
                if look.clear {
                    let z: f32 = t.at.iter().map(|q| q[2]).sum();
                    clear.push((z, *i));
                    continue;
                }
                let holes = look.cutoff.is_some();
                fill(t, wide, from, from + rows * FINE, |x, y, z, s| {
                    let k = (y - from) * wide + x;
                    if z > near[k] && (!holes || self.there(t, s)) {
                        (near[k], whose[k], shares[k]) = (z, *i, s);
                    }
                });
            }
            // Colour times share, and share.
            let mut color = vec![[0.0f32; 4]; all];
            for (y, x) in (0..rows).flat_map(|y| (0..w).map(move |x| (y, x))) {
                let mut last: Option<(u32, [f32; 4])> = None;
                for k in 0..FINE * FINE {
                    let at = (y * FINE + k / FINE) * wide + x * FINE + k % FINE;
                    let i = whose[at];
                    let c = match last {
                        Some((j, c)) if i == j => c,
                        _ => {
                            let (c, a) = match i {
                                NONE => self.behind(x, top + y),
                                i => (self.shaded(&self.tris[i as usize], shares[at]).0, 1.0),
                            };
                            (c * a).extend(a).to_array()
                        }
                    };
                    last = Some((i, c));
                    color[at] = c;
                }
            }
            // See-through things over it, the farthest first.
            clear.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut front = whose.clone();
            for (_, i) in &clear {
                let t = &self.tris[*i as usize];
                fill(t, wide, from, from + rows * FINE, |x, y, z, s| {
                    let k = (y - from) * wide + x;
                    if z > near[k] {
                        let (c, a) = self.shaded(t, s);
                        let new = (c * a).extend(a).to_array();
                        (0..4).for_each(|j| color[k][j] = new[j] + color[k][j] * (1.0 - a));
                        front[k] = *i;
                    }
                });
            }
            for (y, x) in (0..rows).flat_map(|y| (0..w).map(move |x| (y, x))) {
                let mut sum = [0.0f32; 4];
                for k in 0..FINE * FINE {
                    let at = (y * FINE + k / FINE) * wide + x * FINE + k % FINE;
                    let c = color[at];
                    let a = c[3].max(1e-6);
                    (0..3).for_each(|j| sum[j] += (c[j] / a).clamp(0.0, 1.0) * c[3]);
                    sum[3] += c[3];
                }
                let first = y * FINE * wide + x * FINE;
                let object = |i: u32| self.pieces[self.tris[i as usize].piece as usize].object;
                let (top, under) = (front[first], whose[first]);
                if top != NONE {
                    seen[object(top) as usize] += 1;
                    if under != NONE && object(under) != object(top) {
                        through[object(under) as usize] += 1;
                    }
                }
                let to = &mut part[(y * w + x) * each..][..each];
                let a = sum[3].max(1e-6);
                (0..3).for_each(|j| to[j] = screen(sum[j] / a));
                if each == 4 {
                    to[3] = (sum[3] / (FINE * FINE) as f32 * 255.0).round() as u8;
                }
            }
        });
        let (mut seen, mut through) = (vec![0; n], vec![0; n]);
        for (_, _, s, t) in &parts {
            seen.iter_mut().zip(s).for_each(|(a, b)| *a += b);
            through.iter_mut().zip(t).for_each(|(a, b)| *a += b);
        }
        drop(parts);
        (pixels, seen, through)
    }
}

/// Light as a byte on the screen.
fn screen(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = match v <= 0.003_130_8 {
        true => v * 12.92,
        false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    };
    (v * 255.0).round() as u8
}

/// Everything there is to see, in the world. `posed` is the scene as at that time.
fn gather(
    posed: &Scene,
    pose: &Pose,
    ids: &[String],
    view: &View,
    ask: &Ask,
    kept: &mut Kept,
) -> (Vec<Piece>, Vec<Look>) {
    let mut looks: Vec<Look> = Vec::new();
    // The pictures on them, those not known yet read side by side.
    let on = |n: &engine3d_scene::model::Node| {
        let all = n.material.iter().chain(n.materials.values());
        let all = all.filter_map(|m| posed.materials.get(m)?.textures.get("base_color"));
        let all = all.filter_map(|t| posed.textures.get_key_value(t));
        all.map(|(name, _)| name.as_str()).collect::<Vec<_>>()
    };
    let all: BTreeSet<&str> = ids.iter().flat_map(|id| on(&posed.nodes[id])).collect();
    let all: Vec<&str> = all.into_iter().collect();
    let read = par::map(all.len(), |k| {
        let t = &posed.textures[all[k]];
        let old = kept.pictures.get(&t.hash).cloned();
        old.unwrap_or_else(|| Picture::read(&t.bytes).map(Arc::new))
    });
    let pictures: BTreeMap<&str, Option<Arc<Picture>>> = all.iter().copied().zip(read).collect();
    let mut known: BTreeMap<(Option<&str>, u64), usize> = BTreeMap::new();
    let mut pieces: Vec<Piece> = Vec::new();
    let mut meshes: BTreeMap<&str, usize> = BTreeMap::new();
    // A bent mesh, or the hash of one to draw as it is.
    let mut jobs: Vec<(Option<Mesh>, &MeshAsset)> = Vec::new();
    let mut job_of: Vec<usize> = Vec::new();
    let plain = Material::default();
    for (object, id) in ids.iter().enumerate() {
        let asset = posed.nodes[id]
            .mesh
            .as_ref()
            .and_then(|m| posed.meshes.get(m));
        let (Some(asset), Some(world)) = (asset, pose.world.get(id)) else {
            continue;
        };
        if asset.mesh.faces.is_empty() {
            continue;
        }
        let hidden = posed.hidden_from(id);
        let ticks = Scene::frame_to_ticks(ask.time);
        let left = posed
            .faded(id, Some(ticks))
            .map_or(1.0, |f| f.whole * f.own);
        let bounds = pose.node_bounds(posed, id).unwrap_or(Aabb::EMPTY);
        let in_view = !hidden.contains(&p::HideFrom::Camera) && view.sees(&bounds);
        let shades = !hidden.contains(&p::HideFrom::Shadows) && left > 0.5;
        if left <= 0.0 || !in_view && !shades {
            continue;
        }
        let mut mine = Vec::new();
        let mut faces = Vec::new();
        for (k, (m, on)) in posed.material_parts(id).into_iter().enumerate() {
            let look = *known.entry((m, left.to_bits())).or_insert_with(|| {
                let m = m
                    .and_then(|m| posed.materials.get(m))
                    .map_or(&plain, |m| &**m);
                let t = m.textures.get("base_color");
                let picture = t.and_then(|t| pictures.get(t.as_str())?.clone());
                looks.push(Look::of(m, picture, left));
                looks.len() - 1
            });
            mine.push(look);
            if k > 0 {
                faces.resize(asset.mesh.faces.len(), 0u16);
                on.iter().for_each(|f| faces[*f] = k as u16);
            }
        }
        // Copies of a mesh that keeps its shape share one.
        let bent = pose.skinned_positions(posed, id);
        let (job, world) = match bent {
            Some(points) => {
                let mut mesh = Mesh::clone(&asset.mesh);
                mesh.positions = points.iter().map(DVec3::to_array).collect();
                jobs.push((Some(mesh), asset));
                (jobs.len() - 1, DMat4::IDENTITY)
            }
            None => {
                let job = *meshes.entry(&asset.hash).or_insert_with(|| {
                    jobs.push((None, asset));
                    jobs.len() - 1
                });
                (job, *world)
            }
        };
        job_of.push(job);
        pieces.push(Piece {
            draw: Arc::default(),
            normal: DMat3::from_mat4(world).inverse().transpose(),
            turned: world.determinant() < 0.0,
            world,
            bounds,
            looks: mine,
            faces,
            object: object as u32,
            in_view,
            shades,
        });
    }
    let drawn = par::map(jobs.len(), |k| match &jobs[k] {
        (Some(bent), _) => Arc::new(bent.to_draw_mesh()),
        (None, asset) => {
            let old = kept.meshes.get(&asset.hash).cloned();
            old.unwrap_or_else(|| Arc::new(asset.mesh.to_draw_mesh()))
        }
    });
    *kept = Kept {
        pictures: (pictures.into_iter())
            .map(|(name, p)| (posed.textures[name].hash.clone(), p))
            .collect(),
        meshes: (jobs.iter().zip(&drawn))
            .filter(|(j, _)| j.0.is_none())
            .map(|(j, d)| (j.1.hash.clone(), d.clone()))
            .collect(),
    };
    for (piece, job) in pieces.iter_mut().zip(&job_of) {
        piece.draw = drawn[*job].clone();
    }
    (pieces, looks)
}

/// All pictures a request asks for, camera by camera.
pub fn pictures(
    scene: &Scene,
    req: &p::RenderRequest,
    cameras: &[String],
    frames: &[i64],
    times: &[f64],
    views: &[engine3d_scene::constrain::Views],
    size: [u32; 2],
) -> Result<crate::RenderOutput, p::ErrorInfo> {
    let begun = std::time::Instant::now();
    let shelf = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut kept = shelf().take().unwrap_or_default();
    let mut out = crate::RenderOutput::default();
    out.stats.adapter = "processor".to_owned();
    out.stats.slots = 1;
    let sky = req.preset.as_deref() == Some("sky") || req.clouds.is_some();
    for name in cameras {
        for (j, frame) in frames.iter().enumerate() {
            let time = times.get(j).copied().unwrap_or(*frame as f64);
            let held = views.get(j).and_then(|v| v.cameras.get(name));
            let camera = held.unwrap_or(&scene.cameras[name]);
            let camera = camera.at(Some(Scene::frame_to_ticks(time)));
            let ask = Ask {
                camera: &camera,
                time,
                size,
                sky,
                background: req.background,
                transparent: req.transparent,
                ground: req.ground.unwrap_or(false),
                ground_color: req.ground_color,
            };
            let seen = picture(scene, &ask, &mut kept)?;
            out.stats.images += 1;
            out.stats.views += 1;
            out.stats.instances += seen.objects.len();
            out.images.push(crate::RenderedImage {
                camera: name.clone(),
                frame: *frame,
                pass: "color".to_owned(),
                png: crate::moving::hasty(&seen.pixels, size)
                    .map_err(|m| p::ErrorInfo::new(p::ErrorCode::Internal, m))?,
                objects: seen.objects,
            });
        }
    }
    if kept.bytes() <= Kept::MOST {
        *shelf() = Some(kept);
    }
    let left = [
        ("smoke and fire", !scene.volumes.is_empty()),
        (
            "the light of lamps",
            scene
                .lights
                .values()
                .any(|l| !matches!(&**l, Light::Directional { .. })),
        ),
        ("the photo around", req.hdri.is_some()),
        ("drawn looks", req.drawn.is_some()),
        ("grading", req.grade.is_some()),
        ("focus", req.focus.is_some()),
        ("motion blur", req.motion_blur.is_some_and(|m| m > 0.0)),
        (
            "haze and clouds",
            req.haze.is_some() || req.clouds.is_some(),
        ),
    ];
    let left: Vec<&str> = left.iter().filter(|l| l.1).map(|l| l.0).collect();
    if !left.is_empty() {
        out.warnings.push(format!(
            "a draft leaves out {}; leave `quality` out to see that",
            left.join(", ")
        ));
    }
    out.stats.ms = begun.elapsed().as_secs_f64() * 1000.0;
    Ok(out)
}

/// One picture.
fn picture(scene: &Scene, ask: &Ask, kept: &mut Kept) -> Result<Seen, p::ErrorInfo> {
    let posed = scene.posed(Some(ask.time));
    let pose = Pose::try_evaluate_nodes(&posed, Some(ask.time), &posed.nodes_in_order())?;
    let cam = ask.camera;
    let [w, h] = ask.size;
    let mut near = cam.clone();
    if cam.ortho_height.is_some() && cam.near == 0.0 {
        // It sees even what is behind it.
        let back = cam.ahead() * cam.far;
        near.eye = (DVec3::from_array(cam.eye) - back).to_array();
        near.target = (DVec3::from_array(cam.target) - back).to_array();
        near.far = cam.far * 2.0;
    }
    let m = near.projection(f64::from(w) / f64::from(h)) * near.view();
    let (fw, fh) = (w as usize * FINE, h as usize * FINE);
    let view = View::new(m, fw, fh, cam.ortho_height.is_some());
    // Those with a shape, in the order that gives them their number.
    let ids: Vec<String> = posed
        .nodes_in_order()
        .into_iter()
        .filter(|id| {
            let mesh = posed.nodes[*id].mesh.as_ref();
            mesh.is_some_and(|m| posed.meshes.contains_key(m)) && posed.effectively_visible(id)
        })
        .map(str::to_owned)
        .collect();
    let (pieces, looks) = gather(&posed, &pose, &ids, &view, ask, kept);

    let mut all = Aabb::EMPTY;
    let mut close = Aabb::EMPTY;
    for p in &pieces {
        all = all.union(&p.bounds);
        if p.in_view {
            close = close.union(&p.bounds);
        }
    }
    let level = if cam.filmed { 0.0 } else { all.min.y.min(0.0) };
    let floor = (ask.ground && !all.is_empty()).then(|| {
        let wide = ((all.max - all.min).length() * 0.5).max(0.5);
        let c = all.center();
        let own = ask.ground_color.unwrap_or([0.42, 0.42, 0.43]);
        let own = Vec3::from(own.map(|v| v as f32));
        (level, DVec3::new(c.x, level, c.z), wide, own)
    });
    let (to, color) = key(&posed, cam);
    let mut stage = Stage {
        ask,
        pieces,
        looks,
        light: Light1 {
            to,
            color,
            shade: None,
        },
        tris: Vec::new(),
        cuts: Vec::new(),
        eye: DVec3::from_array(near.eye),
        ahead: cam.ahead(),
        back: m.inverse(),
        floor,
    };
    if !close.is_empty() && to.y > 0.02 {
        // The light looks at what the camera sees, but not at all of a landscape.
        let about = DVec3::from_array(cam.target);
        let mut reach = (close.max - close.min).length() * 0.5;
        let mut middle = close.center();
        let far = (about.distance(stage.eye) * 4.0).max(0.01);
        if reach > far {
            (reach, middle) = (far, about);
        }
        let reach = reach.max(1e-4) * 1.02;
        let deep = reach + (all.max - all.min).length();
        let up = if to.y.abs() > 0.99 {
            DVec3::Z
        } else {
            DVec3::Y
        };
        let sight = DMat4::look_at_rh(middle + to * deep, middle, up);
        let m = DMat4::orthographic_rh(-reach, reach, -reach, reach, 0.0, deep * 2.0) * sight;
        let step = reach * 2.0 / SHADOW as f64;
        stage.light.shade = Some(stage.shade(&View::new(m, SHADOW, SHADOW, true), step));
    }
    let which: Vec<usize> = (0..stage.pieces.len())
        .filter(|i| stage.pieces[*i].in_view)
        .collect();
    let flats = par::map(which.len(), |k| {
        let i = which[k];
        Arc::new(view.flatten(i, &stage.pieces[i], &stage.looks, false))
    });
    for f in &flats {
        let first = stage.cuts.len() as u32;
        stage.cuts.extend(&f.cuts);
        stage.tris.extend(f.tris.iter().map(|t| Tri {
            cut: if t.cut == NONE { NONE } else { t.cut + first },
            ..*t
        }));
    }
    drop(flats);
    let (pixels, seen, through) = stage.paint();
    let objects = ids.into_iter().enumerate().map(|(i, node)| {
        let bounds = pose.node_bounds(&posed, &node).unwrap_or(Aabb::EMPTY);
        let (projected_bounds, clipped) = project_bounds(&bounds, m, w, h);
        p::VisibleObject {
            node,
            object_id: i as u32 + 1,
            visible_pixels: seen.get(i).copied().unwrap_or(0),
            pixels_through_glass: through.get(i).copied().unwrap_or(0),
            projected_bounds,
            clipped,
        }
    });
    let objects = objects.collect();
    Ok(Seen { pixels, objects })
}

/// Pixel-space bounds `[xmin, ymin, xmax, ymax]` (y down) of an AABB's corners. Corners
/// behind the near plane are skipped and mark the result clipped.
pub fn project_bounds(b: &Aabb, view_proj: DMat4, w: u32, h: u32) -> ([f64; 4], bool) {
    if b.is_empty() {
        return ([0.0; 4], true);
    }
    let (wf, hf) = (w as f64, h as f64);
    let mut out = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut clipped = false;
    let mut any = false;
    for c in b.corners() {
        let p: DVec4 = view_proj * c.extend(1.0);
        if p.w <= 1e-9 || p.z < 0.0 {
            clipped = true;
            continue;
        }
        any = true;
        let x = (p.x / p.w * 0.5 + 0.5) * wf;
        let y = (0.5 - p.y / p.w * 0.5) * hf;
        out[0] = out[0].min(x);
        out[1] = out[1].min(y);
        out[2] = out[2].max(x);
        out[3] = out[3].max(y);
    }
    if !any {
        return ([0.0; 4], true);
    }
    if out[0] < 0.0 || out[1] < 0.0 || out[2] > wf || out[3] > hf {
        clipped = true;
    }
    (out.map(|v| (v * 1000.0).round() / 1000.0), clipped)
}

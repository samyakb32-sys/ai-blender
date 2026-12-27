//! What a light mesh shows of the detailed one it stands for: colour, bumps, shine, glow and the
//! shade of nooks, worked out for every texel of its atlas.

use crate::bake::{fill, Texels};
use crate::bvh::{Bvh, Hit, Tri};
use crate::{par, Mesh};
use glam::{Vec2, Vec3, Vec4};
use std::f32::consts::TAU;
use std::sync::Arc;

/// Rays per place for the shade of nooks.
const RAYS: usize = 64;
/// Layers looked through, at the most.
const LAYERS: usize = 8;

/// A decoded picture and smaller and smaller ones of it, RGBA, 8 bits a channel.
pub struct Picture {
    levels: Vec<(usize, usize, Vec<[u8; 4]>)>,
}

fn linear(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

impl Picture {
    pub fn read(bytes: &[u8]) -> Result<Picture, String> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = dec.read_info().map_err(|e| e.to_string())?;
        let size = reader.output_buffer_size().ok_or("a picture too large")?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(info.buffer_size());
        let k = buf.len() / (info.width as usize * info.height as usize).max(1);
        let of = |p: &[u8]| match *p {
            [g] => [g, g, g, 255],
            [g, a] => [g, g, g, a],
            [r, g, b] => [r, g, b, 255],
            [r, g, b, a, ..] => [r, g, b, a],
            [] => [255; 4],
        };
        let texels: Vec<[u8; 4]> = buf.chunks_exact(k.max(1)).map(of).collect();
        let mut levels = vec![(info.width as usize, info.height as usize, texels)];
        while let Some((w, h, of)) = levels.last().filter(|l| l.0 > 1 || l.1 > 1) {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let half = (0..nw * nh).map(|i| {
                let (x, y) = (i % nw * 2, i / nw * 2);
                let at = |dx: usize, dy: usize| of[(y + dy).min(h - 1) * w + (x + dx).min(w - 1)];
                let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                [0, 1, 2, 3].map(|c| {
                    let sum: u32 = four.iter().map(|t| u32::from(t[c])).sum();
                    ((sum + 2) / 4) as u8
                })
            });
            let half = half.collect();
            levels.push((nw, nh, half));
        }
        Ok(Picture { levels })
    }

    /// As stored, 0 to 1, drawn anew with `n` texels a side.
    pub fn square(&self, n: usize) -> Vec<Vec3> {
        let fine = 1.0 / n as f32;
        let at = |i: usize| Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5) * fine;
        (0..n * n)
            .map(|i| self.at(at(i), fine).truncate())
            .collect()
    }

    /// Between texels, repeated, as stored: 0 to 1. `fine` is how much of the picture's side one
    /// sample stands for.
    fn at(&self, uv: Vec2, fine: f32) -> Vec4 {
        let long = self.levels[0].0.max(self.levels[0].1) as f32;
        let level = (fine * long).max(1.0).log2().round() as usize;
        let (w, h, of) = &self.levels[level.min(self.levels.len() - 1)];
        let p = uv * Vec2::new(*w as f32, *h as f32) - 0.5;
        let (base, part) = (p.floor(), p - p.floor());
        let at = |dx: i64, dy: i64| {
            let x = (base.x as i64 + dx).rem_euclid(*w as i64) as usize;
            let y = (base.y as i64 + dy).rem_euclid(*h as i64) as usize;
            Vec4::from_array(of[y * w + x].map(f32::from)) / 255.0
        };
        let top = at(0, 0).lerp(at(1, 0), part.x);
        top.lerp(at(0, 1).lerp(at(1, 1), part.x), part.y)
    }

    fn color(&self, uv: Vec2, fine: f32) -> Vec4 {
        let c = self.at(uv, fine);
        Vec4::new(linear(c.x), linear(c.y), linear(c.z), c.w)
    }
}

/// How a surface counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Solid,
    /// Lies on others and shows them where it is clear: pictures stuck on, fur.
    Over,
    /// Shows what is behind it.
    Glass,
}

/// The look of a surface.
#[derive(Clone)]
pub struct Paint {
    pub kind: Kind,
    pub color: Vec4,
    pub color_picture: Option<Arc<Picture>>,
    pub cutoff: Option<f32>,
    pub roughness: f32,
    pub metallic: f32,
    /// Green is roughness, blue metal.
    pub surface_picture: Option<Arc<Picture>>,
    pub roughness_picture: Option<Arc<Picture>>,
    pub normal_picture: Option<Arc<Picture>>,
    pub glow: Vec3,
    pub glow_picture: Option<Arc<Picture>>,
}

/// One part of the detailed thing: triangles with three corners each.
pub struct Piece {
    pub paint: Paint,
    /// Seen from both sides, and the outermost of it counts: hair.
    pub loose: bool,
    pub corners: Vec<Corner>,
}

#[derive(Debug, Clone, Copy)]
pub struct Corner {
    pub p: Vec3,
    pub n: Vec3,
    pub uv: Vec2,
    pub color: Vec3,
}

/// The light mesh's pictures, `size` texels a side.
pub struct Maps {
    pub color: Vec<Vec3>,
    /// `None`: solid everywhere.
    pub alpha: Option<Vec<Vec3>>,
    pub normal: Vec<Vec3>,
    /// Open to the sky, roughness, metal.
    pub surface: Vec<Vec3>,
    pub glow: Vec<Vec3>,
    /// Share of the used texels that met nothing and took on what is beside them.
    pub missed: f64,
}

/// How it looks there and which way it faces, if anything was met.
type Found = Option<(Look, Vec3)>;

#[derive(Clone, Copy, Default)]
struct Look {
    color: Vec3,
    alpha: f32,
    normal: Vec3,
    rough: f32,
    metal: f32,
    glow: Vec3,
}

struct Rays<'a> {
    pieces: &'a [Piece],
    /// Piece and first corner of each triangle.
    of: Vec<(u32, u32)>,
    bvh: Bvh,
}

impl<'a> Rays<'a> {
    fn new(pieces: &'a [Piece], take: impl Fn(&Piece) -> bool) -> Rays<'a> {
        let mut of = Vec::new();
        for (i, p) in pieces.iter().enumerate().filter(|p| take(p.1)) {
            of.extend((0..p.corners.len() as u32 / 3).map(|t| (i as u32, t * 3)));
        }
        let tri = |&(i, c): &(u32, u32)| {
            let q = &pieces[i as usize].corners[c as usize..];
            Tri {
                v0: q[0].p,
                e1: q[1].p - q[0].p,
                e2: q[2].p - q[0].p,
            }
        };
        let tris: Vec<Tri> = of.iter().map(tri).collect();
        Rays {
            pieces,
            bvh: Bvh::new(&tris),
            of,
        }
    }

    fn piece(&self, h: &Hit) -> usize {
        self.of[h.tri as usize].0 as usize
    }

    fn corners(&self, h: &Hit) -> &[Corner] {
        let (i, c) = self.of[h.tri as usize];
        &self.pieces[i as usize].corners[c as usize..c as usize + 3]
    }

    /// Out of the triangle's front.
    fn face(&self, h: &Hit) -> Vec3 {
        let q = self.corners(h);
        (q[1].p - q[0].p).cross(q[2].p - q[0].p)
    }

    fn uv(&self, h: &Hit) -> Vec2 {
        let q = self.corners(h);
        q[0].uv * (1.0 - h.u - h.v) + q[1].uv * h.u + q[2].uv * h.v
    }

    /// Width of the picture that `texel` metres on the surface show.
    fn fine(&self, h: &Hit, texel: f32) -> f32 {
        let q = self.corners(h);
        let flat = (q[1].uv - q[0].uv).perp_dot(q[2].uv - q[0].uv).abs();
        (flat / self.face(h).length().max(1e-30)).sqrt() * texel
    }

    fn alpha(&self, h: &Hit, texel: f32) -> f32 {
        let paint = &self.pieces[self.piece(h)].paint;
        let picture = paint.color_picture.as_ref();
        paint.color.w * picture.map_or(1.0, |p| p.at(self.uv(h), self.fine(h, texel)).w)
    }

    fn solid(&self, h: &Hit, texel: f32) -> bool {
        let cut = self.pieces[self.piece(h)].paint.cutoff;
        cut.is_none_or(|c| self.alpha(h, texel) >= c)
    }

    /// Seen against `out`.
    fn look(&self, h: &Hit, texel: f32, out: Vec3) -> Look {
        let (q, paint) = (self.corners(h), &self.pieces[self.piece(h)].paint);
        let w = [1.0 - h.u - h.v, h.u, h.v];
        let mix = |f: fn(&Corner) -> Vec3| f(&q[0]) * w[0] + f(&q[1]) * w[1] + f(&q[2]) * w[2];
        let (uv, fine) = (self.uv(h), self.fine(h, texel));
        let mut color = paint.color;
        if let Some(p) = &paint.color_picture {
            color *= p.color(uv, fine);
        }
        let color = color * mix(|c| c.color).extend(1.0);
        let mut n = mix(|c| c.n).normalize_or(self.face(h).normalize_or(out));
        if n.dot(out) < 0.0 && self.face(h).dot(out) < 0.0 {
            n = -n;
        }
        if let Some(p) = &paint.normal_picture {
            let t = p.at(uv, fine).truncate() * 2.0 - 1.0;
            let (a, b) = (q[1].uv - q[0].uv, q[2].uv - q[0].uv);
            let turn = a.perp_dot(b).signum();
            let right = ((q[1].p - q[0].p) * b.y - (q[2].p - q[0].p) * a.y) * turn;
            let right = (right - n * right.dot(n)).normalize_or_zero();
            // As the picture lies on the front of the triangle.
            let front = if self.face(h).dot(n) < 0.0 { 1.0 } else { -1.0 };
            let up = n.cross(right) * turn * front;
            if right != Vec3::ZERO {
                n = (right * t.x + up * t.y + n * t.z).normalize_or(n);
            }
        }
        let surface = paint.surface_picture.as_ref();
        let surface = surface.map_or(Vec4::ONE, |p| p.at(uv, fine));
        let rough = paint.roughness_picture.as_ref();
        let rough = rough.map_or(1.0, |p| p.at(uv, fine).x);
        let glow = paint.glow_picture.as_ref();
        let glow = glow.map_or(Vec3::ONE, |p| p.color(uv, fine).truncate());
        Look {
            color: color.truncate(),
            alpha: color.w,
            normal: n,
            rough: paint.roughness * surface.y * rough,
            metal: paint.metallic * surface.z,
            glow: paint.glow * glow,
        }
    }
}

/// What a surface looked like where the texels of its new atlas lie.
pub struct Under {
    pub color: Vec<Vec3>,
    /// Roughness, metal.
    pub surface: Vec<Vec3>,
    pub glow: Vec<Vec3>,
    /// As a normal map of the new atlas, -1 to 1.
    pub normal: Vec<Vec3>,
}

/// `corners` are those of the drawn triangles with their old UVs, `of` the paint of each.
pub fn under(on: &Texels, corners: &[Corner], paints: &[Paint], of: &[u32]) -> Under {
    let mut pieces: Vec<Piece> = (paints.iter())
        .map(|p| Piece {
            paint: p.clone(),
            loose: false,
            corners: Vec::new(),
        })
        .collect();
    let mut place = Vec::new();
    for (q, p) in corners.chunks_exact(3).zip(of) {
        let all = &mut pieces[*p as usize].corners;
        place.push((*p, all.len() as u32));
        all.extend_from_slice(q);
    }
    let rays = Rays {
        pieces: &pieces,
        of: place,
        bvh: Bvh::new(&[]),
    };
    let texel = on.texel();
    let all = par::map(on.size * on.size, |i| {
        let (tri, u, v) = on.on(i)?;
        let h = Hit { tri, u, v, t: 0.0 };
        let (_, _, [right, up, out]) = on.place(i)?;
        let look = rays.look(&h, texel, rays.face(&h).normalize_or(out));
        let n = Vec3::new(
            look.normal.dot(right),
            look.normal.dot(up),
            look.normal.dot(out),
        );
        Some((look, n))
    });
    let map = |f: fn(&(Look, Vec3)) -> Vec3| -> Vec<Vec3> {
        all.iter()
            .map(|a| a.as_ref().map_or(Vec3::ZERO, f))
            .collect()
    };
    Under {
        color: map(|a| a.0.color),
        surface: map(|a| Vec3::new(a.0.rough, a.0.metal, 0.0)),
        glow: map(|a| a.0.glow),
        normal: map(|a| a.1),
    }
}

/// The parts that no one can see: `keep` says for each triangle whether light gets to it from
/// further than `near`.
pub fn seen(pieces: &[Piece], near: f32) -> Vec<Vec<bool>> {
    let rays = Rays::new(pieces, |p| p.paint.kind == Kind::Solid && !p.loose);
    let ways: Vec<Vec3> = (0..48).map(|k| around(k, 48, 0.0)).collect();
    let one = |q: &[Corner]| {
        let mid = (q[0].p + q[1].p + q[2].p) / 3.0;
        // The middle, near the corners and near the middles of the sides.
        let pulled = |p: Vec3| mid + (p - mid) * 0.9;
        let side = |a: usize, b: usize| pulled((q[a].p + q[b].p) / 2.0);
        let places = [
            mid,
            pulled(q[0].p),
            pulled(q[1].p),
            pulled(q[2].p),
            side(0, 1),
            side(1, 2),
            side(2, 0),
        ];
        let out = (q[1].p - q[0].p)
            .cross(q[2].p - q[0].p)
            .normalize_or(Vec3::Y);
        let free = |h: &Hit| rays.pieces[rays.piece(h)].paint.cutoff.is_none();
        places.iter().any(|p| {
            ways.iter().any(|w| {
                let from = *p + out * w.dot(out).signum() * near * 1e-3;
                rays.bvh.trace(from, *w, near, true, free).is_none()
            })
        })
    };
    let all = pieces.iter().map(|p| {
        let q = &p.corners;
        par::map(q.len() / 3, |t| one(&q[t * 3..t * 3 + 3]))
    });
    all.collect()
}

/// One of `n` ways spread evenly over the whole sphere.
fn around(k: usize, n: usize, spin: f32) -> Vec3 {
    let y = 1.0 - 2.0 * (k as f32 + 0.5) / n as f32;
    let phi = TAU * (k as f32 * 0.618_034 + spin).fract();
    let r = (1.0 - y * y).sqrt();
    Vec3::new(phi.cos() * r, y, phi.sin() * r)
}

pub struct How {
    pub size: usize,
    /// How far the light mesh is from the detailed one, about.
    pub reach: f32,
    /// How far what lies over stands off.
    pub over: f32,
    /// How far a nook's walls count, 0 for no shade.
    pub shade: f32,
}

/// `low` has UVs of its own; `part` says which piece each of its faces stands for.
pub fn bake(low: &Mesh, part: &[u32], pieces: &[Piece], how: &How) -> Maps {
    let size = how.size;
    // Four samples a texel, unless there are many.
    let times = if size <= 1024 { 2 } else { 1 };
    let on = Texels::new(low, size * times);
    let texel = on.texel();
    let main = Rays::new(pieces, |p| p.paint.kind != Kind::Over);
    let over = Rays::new(pieces, |p| p.paint.kind == Kind::Over);
    let hard = Rays::new(pieces, |p| p.paint.kind == Kind::Solid);

    // The place on the detailed thing that stands behind one of the light mesh's.
    let meet = |p: Vec3, out: Vec3, own: usize| -> Option<(Hit, Vec3, bool)> {
        let step = how.reach * 1e-3;
        let loose = pieces[own].loose;
        for reach in [how.reach, how.reach * 4.0] {
            let fits = |h: &Hit| main.piece(h) == own && (loose || main.face(h).dot(out) > 0.0);
            let find = |ok: &dyn Fn(&Hit) -> bool| {
                let back = |from: Vec3, far: f32| {
                    let h = main.bvh.trace(from, -out, far, false, ok);
                    h.map(|h| (h, from - out * h.t))
                };
                if loose {
                    return back(p + out * reach, reach * 2.0);
                }
                let ahead = main.bvh.trace(p - out * step, out, reach, false, ok);
                let ahead = ahead.map(|h| (h, p + out * (h.t - step)));
                let behind = back(p + out * step, reach);
                match (ahead, behind) {
                    (Some(a), Some(b)) => Some(if a.0.t < b.0.t { a } else { b }),
                    (a, b) => a.or(b),
                }
            };
            if let Some((h, at)) = find(&|h| fits(h) && main.solid(h, texel)) {
                return Some((h, at, true));
            }
            // Only where it is cut out.
            if pieces[own].paint.cutoff.is_some() {
                if let Some((h, at)) = find(&fits) {
                    return Some((h, at, false));
                }
            }
        }
        None
    };
    let sample = |i: usize| -> Option<(Found, [Vec3; 3])> {
        let (t, p, frame) = on.place(i)?;
        let out = frame[2];
        let own = part[on.draw().triangle_face[t as usize] as usize] as usize;
        let Some((h, at, there)) = meet(p, out, own) else {
            return Some((None, frame));
        };
        let mut look = main.look(&h, texel, out);
        look.alpha = f32::from(u8::from(there));
        if pieces[own].paint.kind == Kind::Glass {
            let from = at - out * how.reach * 1e-3;
            let behind = hard.bvh.trace(from, -out, 1e9, false, |_| true);
            let behind = behind.map_or(Vec3::splat(0.6), |h| hard.look(&h, texel, out).color);
            look.color *= 0.03 + behind * 0.35;
        }
        // What lies on it, from the inside out.
        if !over.of.is_empty() && !pieces[own].loose {
            let mut layers = Vec::new();
            let (mut from, mut left) = (at + out * how.over, how.over * 1.05);
            while layers.len() < LAYERS {
                let Some(h) = over.bvh.trace(from, -out, left, false, |_| true) else {
                    break;
                };
                let l = over.look(&h, texel, out);
                let cut = over.pieces[over.piece(&h)].paint.cutoff;
                let a = cut.map_or(l.alpha, |c| f32::from(u8::from(l.alpha >= c)));
                layers.push(Look { alpha: a, ..l });
                let go = h.t + how.over * 1e-4;
                from -= out * go;
                left -= go;
                if a >= 0.999 || left <= 0.0 {
                    break;
                }
            }
            for l in layers.iter().rev() {
                let a = l.alpha;
                look = Look {
                    color: look.color.lerp(l.color, a),
                    alpha: look.alpha.max(a),
                    normal: look.normal.lerp(l.normal, a).normalize_or(look.normal),
                    rough: look.rough + (l.rough - look.rough) * a,
                    metal: look.metal + (l.metal - look.metal) * a,
                    glow: look.glow.lerp(l.glow, a),
                };
            }
        }
        Some((Some((look, at)), frame))
    };

    // One texel: its look, a place in it and the way out there, and whether it is used at all.
    #[derive(Clone, Copy, Default)]
    struct Texel {
        look: Look,
        at: Vec3,
        out: Vec3,
        used: bool,
        met: bool,
    }
    let texels: Vec<Texel> = par::map(size * size, |i| {
        let (x, y) = (i % size, i / size);
        let mut t = Texel::default();
        let (mut sum, mut some) = (0.0f32, 0.0f32);
        for k in 0..times * times {
            let j = (y * times + k / times) * size * times + x * times + k % times;
            let Some((found, frame)) = sample(j) else {
                continue;
            };
            t.used = true;
            some += 1.0;
            let Some((l, at)) = found else {
                continue;
            };
            let n = Vec3::from_array(frame.map(|f| l.normal.dot(f)));
            // Never from behind.
            let n = Vec3::new(n.x, n.y, n.z.max(0.05)).normalize();
            sum += 1.0;
            t.met = true;
            (t.at, t.out) = (at, l.normal);
            t.look.color += l.color;
            t.look.alpha += l.alpha;
            t.look.normal += n;
            t.look.rough += l.rough;
            t.look.metal += l.metal;
            t.look.glow += l.glow;
        }
        if t.met {
            t.look.color /= sum;
            t.look.alpha /= some.min(sum);
            t.look.normal = t.look.normal.normalize_or(Vec3::Z);
            t.look.rough /= sum;
            t.look.metal /= sum;
            t.look.glow /= sum;
        }
        t
    });

    // Shade, one place for two by two texels.
    let half = size.div_ceil(2);
    let inside = |x: usize, y: usize| {
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (x * 2 + a, y * 2 + b));
        let all = four.into_iter().filter(|(x, y)| *x < size && *y < size);
        all.map(|(x, y)| &texels[y * size + x]).find(|t| t.met)
    };
    let open: Vec<f32> = if how.shade <= 0.0 {
        Vec::new()
    } else {
        par::map(half * half, |i| {
            let Some(t) = inside(i % half, i / half) else {
                return -1.0;
            };
            let spin = ((i % half * 5 + i / half * 7) % 16) as f32 / 16.0;
            let from = t.at + t.out * how.shade * 2e-3;
            let mut lit = 0.0;
            for k in 0..RAYS {
                // More of them straight ahead, as light counts.
                let way = (around(k, RAYS, spin) + t.out).normalize_or(t.out);
                let h = hard
                    .bvh
                    .trace(from, way, how.shade, false, |h| hard.solid(h, texel));
                lit += h.map_or(1.0, |h| (h.t / how.shade).sqrt());
            }
            lit / RAYS as f32
        })
    };
    let shade = |i: usize| -> f32 {
        if open.is_empty() {
            return 1.0;
        }
        let (x, y) = ((i % size / 2) as i64, (i / size / 2) as i64);
        let (mut sum, mut all) = (0.0, 0.0);
        for (dx, dy) in (-1..=1).flat_map(|y| (-1..=1).map(move |x| (x, y))) {
            let (a, b) = (x + dx, y + dy);
            if a < 0 || b < 0 || a >= half as i64 || b >= half as i64 {
                continue;
            }
            let v = open[b as usize * half + a as usize];
            // Not from another part of the picture.
            let near = |t: &Texel| {
                t.at.distance(texels[i].at) < texel * times as f32 * 12.0
                    && t.out.dot(texels[i].out) > 0.5
            };
            if v >= 0.0 && inside(a as usize, b as usize).is_some_and(near) {
                sum += v;
                all += 1.0;
            }
        }
        if all > 0.0 {
            sum / all
        } else {
            1.0
        }
    };
    let shades: Vec<f32> = par::map(size * size, |i| if texels[i].met { shade(i) } else { 1.0 });

    let used = texels.iter().filter(|t| t.used).count().max(1);
    let missed = texels.iter().filter(|t| t.used && !t.met).count();
    let known: Vec<bool> = texels.iter().map(|t| t.met).collect();
    let map = |of: &dyn Fn(usize, &Texel) -> Vec3| {
        let mut m: Vec<Vec3> = texels.iter().enumerate().map(|(i, t)| of(i, t)).collect();
        fill(&mut m, known.clone(), size, 16);
        m
    };
    let holes = texels.iter().any(|t| t.met && t.look.alpha < 0.5);
    Maps {
        color: map(&|_, t| t.look.color),
        alpha: holes.then(|| map(&|_, t| Vec3::splat(t.look.alpha))),
        normal: map(&|_, t| t.look.normal),
        surface: map(&|i, t| Vec3::new(shades[i], t.look.rough, t.look.metal)),
        glow: map(&|_, t| t.look.glow),
        missed: missed as f64 / used as f64,
    }
}

/// How far a piece stands off all the solid ones: at the middle and at nearly all of its points.
pub fn stands_off(piece: usize, pieces: &[Piece]) -> Option<(f32, f32)> {
    let hard = |p: &Piece| p.paint.kind == Kind::Solid && !p.loose;
    let rays = Rays::new(pieces, hard);
    let of = &pieces[piece].corners;
    if rays.of.is_empty() || of.is_empty() {
        return None;
    }
    let n = of.len().min(600);
    let mut all: Vec<f32> = par::map(n, |i| {
        let c = &of[i * of.len() / n];
        let ways = (0..40).map(|k| around(k, 40, 0.0));
        let ways = ways.chain([c.n, -c.n]);
        let other = |h: &Hit| rays.piece(h) != piece;
        ways.filter_map(|w| Some(rays.bvh.trace(c.p, w, 1e9, false, other)?.t))
            .fold(f32::INFINITY, f32::min)
    });
    all.sort_by(f32::total_cmp);
    Some((all[n / 2], all[n * 95 / 100]))
}

/// Finds the nearest of many points.
pub struct Near {
    /// By their first coordinate.
    order: Vec<(f32, u32)>,
    points: Vec<Vec3>,
}

impl Near {
    pub fn new(points: Vec<Vec3>) -> Near {
        let mut order: Vec<(f32, u32)> = (0..points.len() as u32)
            .map(|i| (points[i as usize].x, i))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        Near { order, points }
    }

    /// Of those that `fits` takes.
    pub fn find(&self, p: Vec3, fits: impl Fn(u32) -> bool) -> Option<u32> {
        let start = self.order.partition_point(|o| o.0 < p.x);
        let mut best = (f32::INFINITY, None);
        let mut look = |o: &(f32, u32)| {
            if (o.0 - p.x).powi(2) > best.0 {
                return false;
            }
            let d = self.points[o.1 as usize].distance_squared(p);
            if d < best.0 && fits(o.1) {
                best = (d, Some(o.1));
            }
            true
        };
        for o in &self.order[start..] {
            if !look(o) {
                break;
            }
        }
        for o in self.order[..start].iter().rev() {
            if !look(o) {
                break;
            }
        }
        best.1
    }
}

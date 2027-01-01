//! What very bright things do in a lens: rays that stand out from them, and coloured spots in a
//! line through the middle of the picture. Added to the finished colour picture in linear light,
//! like the glow, at half its resolution. Object IDs and depth are untouched.

use engine3d_geometry::par;
use engine3d_runtime::Glare;
use glam::{DMat4, DVec4, Vec3};

use crate::blur::Shape;
use crate::glow::Source;
use crate::output::Readback;

/// The sun in the picture: where (shares of its width and height) and its light.
#[derive(Debug, Clone, Copy)]
pub struct Sun {
    pub at: [f32; 2],
    /// Its radius as a share of the height.
    pub radius: f32,
    pub color: Vec3,
}

/// As much light as a lamp that covers this share of the picture and shines sixteen times
/// brighter than white: how strong the sun's rays are.
const SUN: f32 = 1.6e-2;
/// Rays get stronger ever more slowly beyond this.
const ENOUGH: f32 = 6e-3;
/// Share of the light that goes into each ray, and into the spots.
const RAY: f32 = 0.7;
const SPOT: f32 = 14.0;
/// Rays are one part in so many of the picture's height wide.
const WIDTH: f32 = 160.0;
/// Bright things that make spots.
const LAMPS: usize = 6;

/// Spots of a lens: where on the line through the middle (1: at the light, -1: as far on the
/// other side), radius as a share of the height, colour, and how much brighter the rim is.
const SPOTS: [(f32, f32, [f32; 3], f32); 9] = [
    (0.55, 0.022, [0.5, 0.9, 0.4], 0.2),
    (0.3, 0.012, [1.0, 0.6, 0.3], 0.0),
    (0.18, 0.035, [0.3, 0.6, 0.9], 0.5),
    (-0.15, 0.018, [0.9, 0.4, 0.5], 0.0),
    (-0.32, 0.06, [0.25, 0.7, 0.55], 0.7),
    (-0.5, 0.03, [0.7, 0.5, 1.0], 0.3),
    (-0.72, 0.1, [0.9, 0.45, 0.2], 0.9),
    (-0.95, 0.045, [0.3, 0.5, 1.0], 0.3),
    (-1.3, 0.15, [0.25, 0.4, 0.8], 0.9),
];

impl Sun {
    /// If it is in front of the camera and in the picture. `disc`: its size, an angle.
    pub fn new(
        (view, projection): (DMat4, DMat4),
        (to, color): (Vec3, Vec3),
        disc: f32,
    ) -> Option<Sun> {
        let c = projection * view * to.as_dvec3().extend(0.0);
        // Without perspective nothing shows where it stands.
        if c.w <= 1e-6 || projection.row(3) == DVec4::W {
            return None;
        }
        let at = [c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5].map(|v| v as f32);
        let within = at.iter().all(|v| (-0.05..=1.05).contains(v));
        within.then_some(Sun {
            at,
            radius: disc * projection.y_axis.y as f32 * 0.5,
            color: color / color.max_element().max(1e-9),
        })
    }

    /// How much of it nothing hides.
    fn open(&self, r: &Readback) -> f32 {
        let (w, h) = (r.w as f32, r.h as f32);
        let radius = (self.radius * h).max(1.5);
        let mut seen = 0.0;
        let mut all = 0.0;
        for k in 0..64 {
            let a = (k as f32 + 0.5) / 64.0;
            let (s, c) = (k as f32 * 2.399_963).sin_cos();
            let x = self.at[0] * w + c * a.sqrt() * radius;
            let y = self.at[1] * h + s * a.sqrt() * radius;
            all += 1.0;
            // Just outside the picture it is taken to be as at its edge.
            let x = x.clamp(0.0, w - 1.0) as usize;
            let y = y.clamp(0.0, h - 1.0) as usize;
            let i = y * r.w as usize + x;
            if r.depth[i] == 0.0 && r.ids[i] == 0 {
                seen += 1.0;
            }
        }
        seen / all
    }
}

/// A bright place: where in the picture (cells), and its light as a share of the picture's.
struct Lamp {
    at: [f32; 2],
    light: Vec3,
}

/// Add rays and spots to an output-size picture. `dim` says how far out of focus a pixel is:
/// 1 is sharp, 0 far from it. Lamps like that have no rays.
pub fn apply(
    r: &mut Readback,
    source: Option<&Source>,
    sun: Option<&Sun>,
    look: &Glare,
    shape: Shape,
    dim: impl Fn(usize) -> f32,
) {
    let (w, h) = (r.w.div_ceil(2) as usize, r.h.div_ceil(2) as usize);
    let high = h as f32;
    let mut lamps: Vec<Lamp> = Vec::new();
    if let Some(s) = source {
        let cell = 1.0 / (high * high) / 16.0;
        for (i, c) in s.rgb.iter().enumerate() {
            let c = Vec3::from_array(*c);
            if c.max_element() <= 0.0 {
                continue;
            }
            let (x, y) = (i % s.w, i / s.w);
            let j = (y * 2).min(r.h as usize - 1) * r.w as usize + (x * 2).min(r.w as usize - 1);
            let light = c * cell * dim(j);
            if light.max_element() > 1e-9 {
                lamps.push(Lamp {
                    at: [x as f32 + 0.5, y as f32 + 0.5],
                    light,
                });
            }
        }
    }
    // One sign may be as large as a window: what it sends out grows ever more slowly.
    let total: f32 = lamps.iter().map(|l| l.light.max_element()).sum();
    let tamed = 1.0 / (1.0 + total / ENOUGH);
    lamps.iter_mut().for_each(|l| l.light *= tamed);
    if let Some(s) = sun {
        let open = s.open(r);
        if open > 0.0 {
            lamps.push(Lamp {
                at: [s.at[0] * w as f32, s.at[1] * h as f32],
                light: s.color * (SUN * open),
            });
        }
    }
    if lamps.is_empty() {
        return;
    }
    let tint = Vec3::from_array(look.color.map(|c| c as f32)) * look.strength as f32;
    let mut sum = rays(&lamps, look, [w, h]);
    if look.spots > 0.0 {
        spots(&mut sum, &lamps, look.spots as f32, shape, [w, h]);
    }
    for c in &mut sum {
        *c = (Vec3::from_array(*c) * tint).to_array();
    }
    crate::glow::add(r, &sum, w, h);
}

/// Every lamp's rays.
fn rays(lamps: &[Lamp], look: &Glare, [w, h]: [usize; 2]) -> Vec<[f32; 3]> {
    let high = h as f32;
    let long = look.length as f32 * high;
    let n = look.rays as usize;
    // Neighbours a cell apart are enough; long rays take longer steps where they are faint.
    let steps = (long.ceil() as usize).max(2);
    // How bright along the ray, by colour: red light is bent a little more than blue.
    let along: Vec<Vec3> = (0..steps)
        .map(|k| {
            let t = (k as f32 + 0.5) / steps as f32;
            let at = |reach: f32| {
                let t = t / reach;
                (1.0 - t).max(0.0).powi(2) / (1.0 + 30.0 * t)
            };
            Vec3::new(at(1.0), at(0.95), at(0.88))
        })
        .collect();
    let norm = along.iter().map(|c| c.y).sum::<f32>();
    // As wide in a large picture as in a small one: lines side by side, fainter outwards.
    let wide = (high / WIDTH).max(1.0);
    let most = wide.ceil() as i32 - 1;
    let lines: Vec<(f32, f32)> = (-most..=most)
        .map(|o| (o as f32, 1.0 - o.abs() as f32 / wide))
        .collect();
    let thick: f32 = lines.iter().map(|l| l.1).sum();
    // Light of a share of the picture, spread over them.
    let k = RAY * high * high / norm / thick;
    let reach = most as f32 + 1.0;
    let ways: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            let a = look.turn_deg.to_radians() as f32 + std::f32::consts::TAU * i as f32 / n as f32;
            [a.cos(), -a.sin()]
        })
        .collect();
    let mut out = vec![[0.0f32; 3]; w * h];
    if n == 0 {
        return out;
    }
    let band = h.div_ceil(16);
    let mut bands: Vec<_> = out.chunks_mut(w * band).enumerate().collect();
    par::for_each(&mut bands, |(b, out)| {
        let first = (*b * band) as f32;
        let last = first + (out.len() / w) as f32;
        for l in lamps {
            for d in &ways {
                // The part of the ray that crosses these rows.
                let (from, to) = if d[1].abs() < 1e-4 {
                    if l.at[1] < first - reach || l.at[1] > last + reach {
                        continue;
                    }
                    (0, steps)
                } else {
                    let (a, b) = (
                        (first - reach - l.at[1]) / d[1],
                        (last + reach - l.at[1]) / d[1],
                    );
                    let (a, b) = (a.min(b).max(0.0), a.max(b).max(0.0));
                    let scale = steps as f32 / long;
                    (
                        (a * scale) as usize,
                        ((b * scale).ceil() as usize).min(steps),
                    )
                };
                for (s, f) in along.iter().enumerate().take(to).skip(from) {
                    let t = (s as f32 + 0.5) / steps as f32 * long;
                    for (off, share) in &lines {
                        let c = l.light * *f * (k * share);
                        let x = l.at[0] + d[0] * t - d[1] * off - 0.5;
                        let y = l.at[1] + d[1] * t + d[0] * off - 0.5 - first;
                        let (fx, fy) = (x.floor(), y.floor());
                        let (ax, ay) = (x - fx, y - fy);
                        for (dx, dy, part) in [
                            (0.0, 0.0, (1.0 - ax) * (1.0 - ay)),
                            (1.0, 0.0, ax * (1.0 - ay)),
                            (0.0, 1.0, (1.0 - ax) * ay),
                            (1.0, 1.0, ax * ay),
                        ] {
                            let (x, y) = (fx + dx, fy + dy);
                            if x < 0.0 || y < 0.0 || x >= w as f32 || y >= last - first {
                                continue;
                            }
                            let o = &mut out[y as usize * w + x as usize];
                            o.iter_mut()
                                .zip(c.to_array())
                                .for_each(|(o, c)| *o += c * part);
                        }
                    }
                }
            }
        }
    });
    out
}

/// The brightest lamps' spots.
fn spots(out: &mut [[f32; 3]], lamps: &[Lamp], strength: f32, shape: Shape, [w, h]: [usize; 2]) {
    let high = h as f32;
    // Lamps close together count as one.
    let mut groups: Vec<(Vec3, [f32; 2], f32)> = Vec::new();
    let mut order: Vec<&Lamp> = lamps.iter().collect();
    order.sort_by(|a, b| b.light.max_element().total_cmp(&a.light.max_element()));
    for l in order {
        let m = l.light.max_element();
        let near = groups.iter().position(|g| {
            let at = g.1.map(|v| v / g.2);
            (at[0] - l.at[0]).hypot(at[1] - l.at[1]) < 0.08 * high
        });
        match near {
            Some(i) => {
                let g = &mut groups[i];
                g.0 += l.light;
                g.1 = [0, 1].map(|i| g.1[i] + l.at[i] * m);
                g.2 += m;
            }
            None if groups.len() < 64 => groups.push((l.light, l.at.map(|v| v * m), m)),
            None => {}
        }
    }
    groups.sort_by(|a, b| b.2.total_cmp(&a.2));
    groups.truncate(LAMPS);
    let middle = [w as f32 / 2.0, high / 2.0];
    let shape = Shape {
        blades: if shape.blades == 0 { 7 } else { shape.blades },
        ..shape
    };
    for (light, at, m) in groups {
        let at = at.map(|v| v / m);
        for (far, radius, color, rim) in SPOTS {
            let c = [0, 1].map(|i| middle[i] + (at[i] - middle[i]) * far);
            let r = radius * high;
            let color = light * Vec3::from_array(color) * (SPOT * strength);
            let reach = r * 1.8;
            let from = |c: f32| (c - reach).max(0.0) as usize;
            let to = |c: f32, n: usize| ((c + reach).max(0.0).ceil() as usize).min(n);
            for y in from(c[1])..to(c[1], h) {
                for x in from(c[0])..to(c[0], w) {
                    let p = [(x as f32 + 0.5 - c[0]) / r, (c[1] - y as f32 - 0.5) / r];
                    // Soft at the edge, by the share of places near it that are on it.
                    let soft = (1.2 / r).max(0.05);
                    let mut on = 0.0;
                    for k in 0..5 {
                        let q = [[0.0, 0.0], [1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]][k];
                        if shape.covers([p[0] + q[0] * soft, p[1] + q[1] * soft]) {
                            on += 0.2;
                        }
                    }
                    if on > 0.0 {
                        let d = p[0].hypot(p[1]).min(1.0);
                        let k = on * (1.0 - rim * 0.75 * (1.0 - d.powi(4)));
                        let o = &mut out[y * w + x];
                        o.iter_mut()
                            .zip((color * k).to_array())
                            .for_each(|(o, c)| *o += c);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dark(w: u32, h: u32) -> Readback {
        let n = (w * h) as usize;
        Readback {
            layers: Vec::new(),
            w,
            h,
            color: [0, 0, 0, 255].repeat(n),
            ids: vec![0; n],
            depth: vec![0.0; n],
        }
    }

    const STAR: Glare = Glare {
        rays: 4,
        length: 0.4,
        turn_deg: 0.0,
        spots: 0.0,
        color: [1.0; 3],
        strength: 1.0,
    };

    fn sun(x: f32, y: f32) -> Sun {
        Sun {
            at: [x, y],
            radius: 0.01,
            color: Vec3::ONE,
        }
    }

    #[test]
    fn rays_go_where_they_should_and_things_in_front_hide_them() {
        let mut r = dark(200, 200);
        apply(
            &mut r,
            None,
            Some(&sun(0.5, 0.5)),
            &STAR,
            Shape::default(),
            |_| 1.0,
        );
        let at = |r: &Readback, x: u32, y: u32| r.color[((y * r.w + x) * 4 + 1) as usize];
        assert!(at(&r, 130, 100) > 20, "{}", at(&r, 130, 100));
        assert!(at(&r, 100, 70) > 20);
        assert_eq!(at(&r, 130, 70), 0);
        assert_eq!(at(&r, 190, 100), 0);
        assert!(at(&r, 110, 100) > at(&r, 150, 100));
        let mut r = dark(200, 200);
        r.depth.fill(3.0);
        apply(
            &mut r,
            None,
            Some(&sun(0.5, 0.5)),
            &STAR,
            Shape::default(),
            |_| 1.0,
        );
        assert_eq!(at(&r, 130, 100), 0);
    }

    #[test]
    fn a_larger_picture_looks_the_same() {
        let level = |n: u32| {
            let mut r = dark(n, n);
            apply(
                &mut r,
                None,
                Some(&sun(0.5, 0.5)),
                &STAR,
                Shape::default(),
                |_| 1.0,
            );
            // All light in a column across the ray.
            let x = n * 6 / 10;
            let lut = crate::output::srgb_lut();
            let sum: f32 = (0..n)
                .map(|y| lut[r.color[((y * n + x) * 4 + 1) as usize] as usize])
                .sum();
            sum / n as f32
        };
        let (a, b) = (level(240), level(720));
        assert!((a / b - 1.0).abs() < 0.35, "{a} {b}");
    }

    #[test]
    fn spots_stand_on_the_other_side_of_the_middle() {
        let look = Glare {
            rays: 0,
            spots: 1.0,
            ..STAR
        };
        let mut r = dark(300, 200);
        apply(
            &mut r,
            None,
            Some(&sun(0.2, 0.3)),
            &look,
            Shape::default(),
            |_| 1.0,
        );
        let lit = |x0: u32, x1: u32| {
            (0..200)
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|(x, y)| r.color[((y * 300 + x) * 4) as usize] > 0)
                .count()
        };
        assert!(lit(150, 300) > 500, "{}", lit(150, 300));
    }
}

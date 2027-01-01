//! Smoke, fire, clouds and fog.
//!
//! For every view the light that the volumes send to the camera, and the share they let
//! through, is worked out on the CPU for a coarse grid of places in the picture and depths. The
//! shader looks up its own place and depth before it tone maps, so smoke goes behind, between
//! and in front of things. Light inside is worked out per cell first: every lamp dimmed by the
//! smoke and the objects on the way, light from around, and light scattered more than once
//! (the octaves of Wrenninge et al. 2013).

use crate::prep::{LightKind, RenderLight};
use crate::{gi, par};
use engine3d_scene::model::Volume;
use glam::{DMat4, DVec3, Vec3, Vec4};

/// Depths at which the light is kept.
const SLICES: usize = 64;
/// Most places inside a volume where arriving light is worked out.
const LIT: usize = 40_000;
/// The same in a volume that stands still: fog shows the edges of shafts of light.
const LIT_STILL: usize = 250_000;
/// Lamps that light smoke: the strongest.
const LAMPS: usize = 6;

/// A box of numbers. Values sit in the middle of the cells, and are 0 outside.
struct Field<T> {
    n: [usize; 3],
    v: Vec<T>,
}

impl<T> Field<T>
where
    T: Copy + Default + std::ops::Add<Output = T> + std::ops::Mul<f32, Output = T>,
{
    /// `x` in cells from the corner.
    fn at(&self, x: Vec3) -> T {
        let x = x - 0.5;
        let c = x.floor();
        let f = x - c;
        let c = [c.x as i32, c.y as i32, c.z as i32];
        let mut sum = T::default();
        for k in 0..8 {
            let o = [k & 1, k >> 1 & 1, k >> 2];
            let q = [0, 1, 2].map(|a| c[a] + o[a]);
            if (0..3).any(|a| q[a] < 0 || q[a] >= self.n[a] as i32) {
                continue;
            }
            let w = |a: usize| if o[a] == 1 { f[a] } else { 1.0 - f[a] };
            let i = q[0] as usize + self.n[0] * (q[1] as usize + self.n[1] * q[2] as usize);
            sum = sum + self.v[i] * (w(0) * w(1) * w(2));
        }
        sum
    }
}

struct Part {
    min: Vec3,
    max: Vec3,
    cell: f32,
    /// Share of the light a metre takes away, and that a metre sends out.
    dense: Field<f32>,
    fire: Field<Vec3>,
    /// `dense` with cells twice as wide.
    wide: Field<f32>,
    color: Vec3,
    /// Light arriving inside, on a grid with cells `lit_by` times as wide.
    lit: Field<Vec3>,
    lit_by: usize,
}

/// All volumes at one frame.
pub struct Medium {
    parts: Vec<Part>,
}

/// What the fire of one volume lights the scene with.
pub struct Fire {
    pub at: DVec3,
    /// Radius of the flames.
    pub radius: f64,
    pub color: [f64; 3],
    /// Radiant intensity with the exposure applied.
    pub power: f64,
}

/// Colour of a flame, 0 going out to 1 just lit, with a brightness of 1 at most.
fn flame(heat: f32) -> Vec3 {
    let c = engine3d_geometry::expr::blackbody(1150.0 + 750.0 * f64::from(heat.min(1.2)));
    (c / c.max_element().max(1e-9)).as_vec3()
}

/// The part of a line inside a box: from and to, in units of `dir`.
fn span(min: Vec3, max: Vec3, org: Vec3, dir: Vec3) -> (f32, f32) {
    let mut out = (f32::NEG_INFINITY, f32::INFINITY);
    for a in 0..3 {
        if dir[a].abs() < 1e-12 {
            if org[a] < min[a] || org[a] > max[a] {
                return (0.0, -1.0);
            }
            continue;
        }
        let (p, q) = ((min[a] - org[a]) / dir[a], (max[a] - org[a]) / dir[a]);
        out = (out.0.max(p.min(q)), out.1.min(p.max(q)));
    }
    out
}

/// Light that `depth` of smoke lets through, with what is scattered on the way in smoke that
/// takes away all but `white` of it each time.
fn passed(depth: f32, white: f32) -> f32 {
    (-depth).exp() + white * (-0.35 * depth).exp() + 0.8 * white * white * (-0.1 * depth).exp()
}

impl Medium {
    /// The volumes at a frame. `None` if there is nothing to see.
    pub fn new<'a>(volumes: impl Iterator<Item = &'a Volume>, frame: i64) -> Option<Medium> {
        let mut parts = Vec::new();
        for v in volumes {
            let Some(f) = v.at(frame) else { continue };
            let n = f.n.map(|n| n as usize);
            let cell = v.cell as f32;
            let min = (DVec3::from_array(v.min) + DVec3::from_array(f.lo.map(f64::from)) * v.cell)
                .as_vec3();
            let level = |u: u8, top: f32| (f32::from(u) / 255.0).powi(2) * top;
            let (thick, glow) = (v.density as f32, v.glow as f32);
            let tint = v.fire_color.map(|c| DVec3::from_array(c).as_vec3());
            let dense: Vec<f32> = f
                .smoke
                .iter()
                .map(|u| level(*u, f.top[0]) * thick)
                .collect();
            let table: Vec<Vec3> = (0..=255u8)
                .map(|u| {
                    let heat = level(u, f.top[1]);
                    let edge = (heat / 0.25).clamp(0.0, 1.0);
                    let bright = glow * edge * edge * (0.35 + heat);
                    tint.unwrap_or_else(|| flame(heat)) * bright
                })
                .collect();
            let fire: Vec<Vec3> = f.fire.iter().map(|u| table[*u as usize]).collect();
            let half = n.map(|n| n.div_ceil(2));
            let mut wide = vec![0.0f32; half[0] * half[1] * half[2]];
            for (i, d) in dense.iter().enumerate() {
                let c = [i % n[0] / 2, i / n[0] % n[1] / 2, i / (n[0] * n[1]) / 2];
                wide[c[0] + half[0] * (c[1] + half[1] * c[2])] += d / 8.0;
            }
            let mut lit_by = 2;
            let most = if v.frames.len() > 1 { LIT } else { LIT_STILL };
            while n.iter().map(|n| n.div_ceil(lit_by)).product::<usize>() > most {
                lit_by += 1;
            }
            parts.push(Part {
                min,
                max: min + Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32) * cell,
                cell,
                dense: Field { n, v: dense },
                fire: Field {
                    n: if fire.is_empty() { [0; 3] } else { n },
                    v: fire,
                },
                wide: Field { n: half, v: wide },
                color: DVec3::from_array(v.color).as_vec3(),
                lit: Field {
                    n: [0; 3],
                    v: Vec::new(),
                },
                lit_by,
            });
        }
        (!parts.is_empty()).then_some(Medium { parts })
    }

    /// How deep the smoke is on the way from `org`: the light that comes through is e to minus
    /// that.
    pub fn depth(&self, org: Vec3, dir: Vec3, max: f32) -> f32 {
        let mut sum = 0.0;
        for p in &self.parts {
            let (from, to) = span(p.min, p.max, org, dir);
            let (from, to) = (from.max(0.0), to.min(max));
            if from >= to {
                continue;
            }
            let wide = p.cell * 2.0;
            let steps = (((to - from) / wide).ceil() as usize).clamp(1, 256);
            let step = (to - from) / steps as f32;
            for k in 0..steps {
                let x = org + dir * (from + (k as f32 + 0.5) * step);
                sum += p.wide.at((x - p.min) / wide) * step;
                if sum > 12.0 {
                    return sum;
                }
            }
        }
        sum
    }

    /// The light smoke and fire send along a ray that goes `max` metres, and the share of the
    /// light from its end that they let through. `coarse`: with half the steps, and without the flames, whose light
    /// comes from a lamp in them.
    pub fn along(&self, org: Vec3, dir: Vec3, max: f32, coarse: bool) -> (Vec3, f32) {
        let spans: Vec<(&Part, f32, f32)> = self
            .parts
            .iter()
            .filter_map(|p| {
                let (from, to) = span(p.min, p.max, org, dir);
                let (from, to) = (from.max(0.0), to.min(max));
                (from < to).then_some((p, from, to))
            })
            .collect();
        let (mut light, mut left) = (Vec3::ZERO, 1.0f32);
        let Some(mut t) = spans.iter().map(|s| s.1).reduce(f32::min) else {
            return (light, left);
        };
        let end = spans.iter().map(|s| s.2).fold(0.0, f32::max);
        let most = (end - t) / 400.0;
        while t < end && left > 1e-3 {
            let inside = |s: &&(&Part, f32, f32)| t >= s.1 && t < s.2;
            let Some(cell) = spans
                .iter()
                .filter(inside)
                .map(|s| s.0.cell)
                .reduce(f32::min)
            else {
                // Between two of them.
                let next = spans.iter().map(|s| s.1).filter(|from| *from > t);
                match next.reduce(f32::min) {
                    Some(from) => t = from,
                    None => break,
                }
                continue;
            };
            let step = (cell * if coarse { 2.0 } else { 1.0 })
                .max(most)
                .min(end - t)
                .max(1e-5);
            let x = org + dir * (t + 0.5 * step);
            let (mut dense, mut sent) = (0.0, Vec3::ZERO);
            for (p, ..) in spans.iter().filter(inside) {
                let q = (x - p.min) / p.cell;
                let d = if coarse {
                    p.wide.at(q / 2.0)
                } else {
                    p.dense.at(q)
                };
                if d > 0.0 {
                    dense += d;
                    sent += p.lit.at(q / p.lit_by as f32) * d;
                }
                if !(p.fire.v.is_empty() || coarse) {
                    sent += p.fire.at(q);
                }
            }
            let through = (-dense * step).exp();
            let sum = if dense * step > 1e-4 {
                (1.0 - through) / dense
            } else {
                step
            };
            light += sent * (left * sum);
            left *= through;
            t += step;
        }
        (light, left)
    }

    /// The fires as lamps, one per burning volume.
    pub fn fire(volume: &Volume, frame: i64) -> Option<Fire> {
        let m = Medium::new(std::iter::once(volume), frame)?;
        let p = &m.parts[0];
        let (mut sum, mut at, mut far) = (Vec3::ZERO, DVec3::ZERO, 0.0);
        let place = |i: usize| {
            let n = p.fire.n;
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            Vec3::new(c[0] as f32 + 0.5, c[1] as f32 + 0.5, c[2] as f32 + 0.5).as_dvec3()
        };
        let mut total = 0.0;
        for (i, f) in p
            .fire
            .v
            .iter()
            .enumerate()
            .filter(|(_, f)| **f != Vec3::ZERO)
        {
            let w = f64::from(f.element_sum());
            sum += *f;
            total += w;
            at += place(i) * w;
            far += place(i).length_squared() * w;
        }
        if total <= 0.0 {
            return None;
        }
        let mid = at / total;
        let cell = f64::from(p.cell);
        let most = sum.max_element();
        Some(Fire {
            at: p.min.as_dvec3() + mid * cell,
            radius: (far / total - mid.length_squared()).max(0.0).sqrt() * cell,
            color: (sum / most).as_dvec3().to_array(),
            power: f64::from(most) * cell.powi(3),
        })
    }

    /// Works out the light that arrives inside.
    pub fn light(&mut self, l: &gi::Lighting, world: Option<&gi::Scene>) {
        let mut lamps: Vec<usize> = (0..l.lights.len()).collect();
        lamps.retain(|i| !l.lights[*i].link.only);
        lamps.sort_by(|a, b| l.lights[*b].key_lux.total_cmp(&l.lights[*a].key_lux));
        lamps.truncate(LAMPS);
        let sides = [Vec3::X, Vec3::Y, Vec3::Z];
        let around: Vec<(Vec3, Vec3)> = sides
            .iter()
            .flat_map(|d| [*d, -*d])
            .map(|d| {
                // Not straight along the axes, which often run along walls.
                let d = (d + Vec3::new(0.11, 0.07, -0.05)).normalize();
                (d, l.around.light(d, 1.0) * (l.env / 6.0))
            })
            .filter(|(_, c)| *c != Vec3::ZERO)
            .collect();
        let open = |x: Vec3, d: Vec3, max: f32| {
            world.is_none_or(|w| w.trace(x, d, max, true, false).is_none())
        };
        for i in 0..self.parts.len() {
            let p = &self.parts[i];
            let by = p.lit_by;
            let white = p.color.max_element();
            let n = p.dense.n.map(|n| n.div_ceil(by));
            let c = |i: usize| [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            // Only where there is smoke, and there in its middle, which is not inside a wall.
            let v = par::map(n[0] * n[1] * n[2], |i| {
                let c = c(i);
                let (mut x, mut all) = (Vec3::ZERO, 0.0f32);
                let to = |a: usize| ((c[a] + 1) * by).min(p.dense.n[a]);
                for z in c[2] * by..to(2) {
                    for y in c[1] * by..to(1) {
                        for k in c[0] * by..to(0) {
                            let d = p.dense.v[k + p.dense.n[0] * (y + p.dense.n[1] * z)];
                            x += Vec3::new(k as f32, y as f32, z as f32) * d;
                            all += d;
                        }
                    }
                }
                if all <= 0.0 {
                    return None;
                }
                let x = p.min + (x / all + 0.5) * p.cell;
                let mut sum = Vec3::ZERO;
                for &k in &lamps {
                    let (dir, light, max) = arriving(l, &l.lights[k], k, x);
                    if light.max_element() < 1e-5 || !open(x, dir, max) {
                        continue;
                    }
                    let through = passed(self.depth(x, dir, max), white);
                    sum += light * (through * std::f32::consts::FRAC_1_PI * 0.25);
                }
                for (dir, light) in &around {
                    if open(x, *dir, f32::INFINITY) {
                        sum += *light * passed(self.depth(x, *dir, f32::INFINITY), white).min(1.5);
                    }
                }
                Some(sum * p.color)
            });
            // Beside the smoke, as next to it.
            let v = par::map(v.len(), |i| {
                v[i].unwrap_or_else(|| {
                    let c = c(i);
                    let (mut sum, mut count) = (Vec3::ZERO, 0.0f32);
                    for k in 0..27 {
                        let q = [0, 1, 2].map(|a| c[a] + [k % 3, k / 3 % 3, k / 9][a]);
                        if (0..3).all(|a| (1..=n[a]).contains(&q[a])) {
                            let j = q[0] - 1 + n[0] * (q[1] - 1 + n[1] * (q[2] - 1));
                            if let Some(v) = v[j] {
                                sum += v;
                                count += 1.0;
                            }
                        }
                    }
                    sum / count.max(1.0)
                })
            });
            self.parts[i].lit = Field { n, v };
        }
    }

    /// Share of the lamps' light that smoke lets through to a surface.
    fn shade(&self, l: &gi::Lighting, x: Vec3, fires: &[usize]) -> f32 {
        let (mut all, mut left) = (0.0, 0.0);
        for (k, light) in l.lights.iter().enumerate() {
            let (dir, c, max) = arriving(l, light, k, x);
            let c = c.element_sum();
            all += c;
            // Flames are not in their own smoke.
            left += if fires.contains(&k) {
                c
            } else {
                c * (-self.depth(x, dir, max)).exp()
            };
        }
        if all > 0.0 {
            left / all
        } else {
            1.0
        }
    }

    /// For places a quarter as fine as the picture: the share of the lamps' light that
    /// smoke lets through to what is seen there.
    pub fn shades(
        &self,
        (view, projection): (DMat4, DMat4),
        [w, h]: [u32; 2],
        l: &gi::Lighting,
        world: &gi::Scene,
        fires: &[usize],
    ) -> Shade {
        let size = [w.div_ceil(4), h.div_ceil(4)];
        let sight = Sight::new(view, projection);
        let data = par::map((size[0] * size[1]) as usize, |i| {
            let i = i as u32;
            let at = |k: u32, n: u32| (f64::from(k) + 0.5) / f64::from(n) * 2.0 - 1.0;
            let at = DVec3::new(at(i % size[0], size[0]), -at(i / size[0], size[1]), 0.5);
            let (org, dir) = sight.ray(at);
            let (org, dir) = (org.as_vec3(), dir.normalize().as_vec3());
            let hit = world.trace_seen(org, dir);

            hit.map_or(1.0, |hit| {
                self.shade(l, org + dir * (hit.t * 0.9999), fires)
            })
        });
        Shade {
            size: size.map(|n| n as usize),
            data,
        }
    }

    /// What a camera sees, for a picture of this size.
    pub fn view(&self, view: DMat4, projection: DMat4, [w, h]: [u32; 2]) -> Option<Seen> {
        let (w, h) = (w.div_ceil(2) as usize, h.div_ceil(2) as usize);
        let depth = |p: Vec3| -view.transform_point3(p.as_dvec3()).z;
        let (mut near, mut far) = (f64::INFINITY, 0.0f64);
        for p in &self.parts {
            for k in 0..8 {
                let c = [0, 1, 2].map(|a| if k >> a & 1 == 1 { p.max[a] } else { p.min[a] });
                let d = depth(Vec3::from_array(c));
                (near, far) = (near.min(d), far.max(d));
            }
        }
        if far <= 1e-4 {
            return None;
        }
        let near = near.max(0.0);
        let sight = Sight::new(view, projection);
        let gap = ((far - near) / SLICES as f64) as f32;
        let near = near as f32;
        let columns = par::map(w * h, |i| {
            let at = DVec3::new(
                (i % w) as f64 / w as f64 * 2.0 - 1.0 + 1.0 / w as f64,
                1.0 - (i / w) as f64 / h as f64 * 2.0 - 1.0 / h as f64,
                0.5,
            );
            let (org, dir) = sight.ray(at);
            let (org, dir) = (org.as_vec3(), dir.as_vec3());
            let long = dir.length();
            let spans: Vec<(f32, f32)> = self
                .parts
                .iter()
                .map(|p| span(p.min, p.max, org, dir))
                .collect();
            let mut out = vec![Vec4::W; SLICES + 1];
            let mut light = Vec3::ZERO;
            let mut left = 1.0f32;
            for k in 0..SLICES {
                let from = near + gap * k as f32;
                let inside = |s: &(f32, f32)| s.0 < from + gap && s.1 > from;
                if left > 1e-3 && spans.iter().any(inside) {
                    let cell = (self.parts.iter().zip(&spans).filter(|(_, s)| inside(s)))
                        .map(|(p, _)| p.cell)
                        .fold(f32::MAX, f32::min);
                    let steps = ((gap * long / cell).ceil() as usize).clamp(1, 12);
                    let step = gap / steps as f32;
                    for j in 0..steps {
                        let t = from + (j as f32 + 0.5) * step;
                        let x = org + dir * t;
                        let (mut dense, mut sent) = (0.0, Vec3::ZERO);
                        for (p, s) in self.parts.iter().zip(&spans) {
                            if t < s.0 || t > s.1 {
                                continue;
                            }
                            let q = (x - p.min) / p.cell;
                            let d = p.dense.at(q);
                            if d > 0.0 {
                                dense += d;
                                sent += p.lit.at(q / p.lit_by as f32) * d;
                            }
                            if !p.fire.v.is_empty() {
                                sent += p.fire.at(q);
                            }
                        }
                        let far = step * long;
                        let through = (-dense * far).exp();
                        // The light sent out along the step, dimmed by the rest of it.
                        let sum = if dense * far > 1e-4 {
                            (1.0 - through) / dense
                        } else {
                            far
                        };
                        light += sent * (left * sum);
                        left *= through;
                    }
                }
                out[k + 1] = light.extend(left);
            }
            out
        });
        let mut data = vec![[0.0f32; 4]; w * h * (SLICES + 1)];
        for (i, c) in columns.iter().enumerate() {
            for (k, v) in c.iter().enumerate() {
                data[k * w * h + i] = v.to_array();
            }
        }
        Some(Seen {
            size: [w, h],
            near,
            far: near + gap * SLICES as f32,
            data,
        })
    }
}

/// Lines of sight of a camera.
struct Sight {
    back: DMat4,
    eye: DVec3,
    ahead: DVec3,
    /// No perspective.
    flat: bool,
}

impl Sight {
    fn new(view: DMat4, projection: DMat4) -> Sight {
        let out = view.inverse();
        Sight {
            back: (projection * view).inverse(),
            eye: out.transform_point3(DVec3::ZERO),
            ahead: out.transform_vector3(DVec3::NEG_Z),
            flat: projection.w_axis.w == 1.0,
        }
    }

    /// From where, and which way for one metre of depth, through a place in the picture.
    fn ray(&self, at: DVec3) -> (DVec3, DVec3) {
        let to = self.back.project_point3(at) - self.eye;
        let deep = to.dot(self.ahead);
        if self.flat {
            return (self.eye + to - self.ahead * deep, self.ahead);
        }
        (self.eye, to / deep)
    }
}

/// Direction to a lamp, its light on what faces it, and how far away it is.
fn arriving(l: &gi::Lighting, light: &RenderLight, k: usize, x: Vec3) -> (Vec3, Vec3, f32) {
    if let LightKind::Area {
        pos,
        x: right,
        y: up,
        ..
    } = light.kind
    {
        let to = pos.as_vec3() - x;
        let far = to.length().max(1e-3);
        let dir = to / far;
        let (right, up) = (right.as_vec3(), up.as_vec3());
        let face = up.cross(right);
        let area = 4.0 * face.length();
        let k = dir.dot(-face.normalize_or_zero()).max(0.0) * area / (far * far + area);
        let color = DVec3::from_array(light.color).as_vec3();
        let light = color * (k * (light.intensity * l.exposure) as f32);
        return (dir, light, far * 0.999);
    }
    let a = l.arriving(k, x, (0.0, 0.0));
    let mut c = a.light;
    if light.point_pos().is_some() {
        // Within the lamp the light no longer grows.
        let d2 = (a.max * a.max).max(1e-6);
        c *= d2 / (d2 + (light.radius * light.radius) as f32);
    }
    (a.dir, c, a.max)
}

/// Share of the lamps' light that arrives, for places in the picture.
pub struct Shade {
    size: [usize; 2],
    data: Vec<f32>,
}

impl Shade {
    fn at(&self, u: f32, v: f32) -> f32 {
        let [w, h] = self.size;
        let near = |u: f32, n: usize| {
            let x = (u * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (x as usize, (x as usize + 1).min(n - 1), x.fract())
        };
        let ((x0, x1, tx), (y0, y1, ty)) = (near(u, w), near(v, h));
        let row = |y: usize| {
            let (a, b) = (self.data[y * w + x0], self.data[y * w + x1]);
            a + (b - a) * tx
        };
        row(y0) + (row(y1) - row(y0)) * ty
    }
}

/// Light from volumes towards a camera and the share they let through, for places in the
/// picture, one image for each depth.
#[derive(Debug)]
pub struct Seen {
    pub size: [usize; 2],
    pub near: f32,
    pub far: f32,
    pub data: Vec<[f32; 4]>,
}

impl Seen {
    /// Adds the shade as a last layer.
    pub fn with_shade(&self, shade: Option<&Shade>) -> Vec<[f32; 4]> {
        let [w, h] = self.size;
        let mut out = self.data.clone();
        out.extend((0..w * h).map(|i| {
            let part = |k: usize, n: usize| (k as f32 + 0.5) / n as f32;
            let v = shade.map_or(1.0, |s| s.at(part(i % w, w), part(i / w, h)));
            [v; 4]
        }));
        out
    }

    /// At a place in the picture (0 to 1) up to a depth in metres; 0 is all the way.
    pub fn at(&self, u: f32, v: f32, depth: f32) -> [f32; 4] {
        let [w, h] = self.size;
        // Between the middles of the cells, as the graphics card blends them.
        let axis = |v: f32, n: usize| {
            let p = (v * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            let i = (p as usize).min(n.saturating_sub(2));
            (i, (i + 1).min(n - 1), p - i as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (axis(u, w), axis(v, h));
        let d = if depth > 0.0 { depth } else { f32::MAX };
        let k = ((d - self.near) / (self.far - self.near)).clamp(0.0, 1.0) * SLICES as f32;
        let a = (k as usize).min(SLICES - 1);
        let f = k - a as f32;
        let mut out = [0.0; 4];
        for (x, y, k) in [
            (x0, y0, (1.0 - fx) * (1.0 - fy)),
            (x1, y0, fx * (1.0 - fy)),
            (x0, y1, (1.0 - fx) * fy),
            (x1, y1, fx * fy),
        ] {
            let i = a * w * h + y * w + x;
            let (p, q) = (self.data[i], self.data[i + w * h]);
            for (c, o) in out.iter_mut().enumerate() {
                *o += (p[c] + (q[c] - p[c]) * f) * k;
            }
        }
        out
    }
}

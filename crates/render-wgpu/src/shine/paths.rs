//! `quality: "final"`: the picture made of whole light paths, traced on the CPU.
//!
//! Many rays leave the camera through every pixel, each through another place of the lens. At
//! every surface one lamp is asked for its light, chosen by how much it would give, and the ray
//! goes on in a direction the surface sends light from, until it leaves the scene. Light from
//! glowing surfaces and bright surroundings is found both ways, each counted by how likely it
//! was to find it. A second matt surface ends a path: the bounced light known for its patch
//! ([`Around`]) stands for the rest, unless it is too near for that.
//!
//! What is left of the noise is taken out by `denoise.rs`.

use engine3d_runtime::progress::Teller;
use glam::{DMat4, DVec3, Vec3};

use super::caustics::Caustics;
use super::{
    env_brdf, sheen_light, sheen_share, Crossed, Facing, Inside, Path, Surface, Tracer, BRIGHTEST,
    ROUGH,
};
use crate::gi::{Around, Scene};
use crate::par;
use crate::volume::Medium;

/// Surfaces a path meets at most, and layers of leaves or see-through sheets.
const LONGEST: usize = 48;
const SHEETS: usize = 160;
/// Brightest light one path brings back from beyond a matt surface: rare bright ones would
/// leave dots.
const MOST: f32 = 2.0;
/// What is above goes to the surface around ([`Known::over`]), up to this.
const OVER: f32 = 2000.0;
/// Smoother than this a surface is a mirror.
const MIRROR: f32 = 0.04;
/// Cells around and from top to bottom in the table of bright directions.
const TABLE: [usize; 2] = [64, 32];
/// Samples of a pixel in the first round, as a share of what is asked for, and most in the
/// second, which goes where the noise is.
const FIRST: f32 = 0.5;
const SECOND: f32 = 5.0;

/// The picture before tone mapping, and what the denoiser wants to know.
pub struct Picture {
    pub size: [usize; 2],
    pub pixels: Vec<Pixel>,
    /// Samples taken, for the report.
    pub samples: u64,
    /// Seen through a lens that blurs.
    pub soft: bool,
    /// Where the camera is, and which way it looks.
    pub eye: DVec3,
    pub ahead: DVec3,
}

/// Samples of a pixel, summed up; light in two halves that know nothing of each other.
#[derive(Clone, Default)]
pub struct Pixel {
    half: [Half; 2],
    albedo: Vec3,
    albedo2: Vec3,
    normal: Vec3,
    normal2: Vec3,
    /// Light too bright for one pixel, and where its surface is.
    over: Vec3,
    at: Vec3,
    /// How many met nothing at all.
    missed: f32,
    /// How many met each object first, by its number, if that is wanted ([`Extra::count`]).
    seen: Vec<Seen>,
}

/// An object in a pixel: its number, how many paths met it first, and the sum of where.
#[derive(Clone, Copy)]
pub struct Seen {
    pub object: u32,
    pub count: u32,
    pub at: Vec3,
}

#[derive(Clone, Default)]
struct Half {
    count: f32,
    light: Vec3,
    square: Vec3,
    /// Light from below surfaces, and the weights it counts with.
    under: Vec3,
    under_weight: Vec3,
    under_count: f32,
}

impl Half {
    fn add(&mut self, w: &Walk) {
        self.count += 1.0;
        self.light += w.light;
        let whole = w.light + w.under;
        self.square += whole * whole;
        self.under += w.under;
        if w.under_weight != Vec3::ZERO {
            self.under_weight += w.under_weight;
            self.under_count += 1.0;
        }
    }

    fn mean(&self) -> Vec3 {
        let n = self.count.max(1.0);
        let mut c = self.light / n;
        if self.under_count > 0.0 {
            // The weights would be 1 on average if the body were wide and flat.
            c += self.under / n / (self.under_weight / self.under_count).max(Vec3::splat(0.05));
        }
        c
    }
}

/// What the denoiser works on.
#[derive(Clone, Copy, Default)]
pub struct Known {
    /// Means of the two halves, and how far off each is, squared.
    pub light: [Vec3; 2],
    pub off: Vec3,
    pub albedo: Vec3,
    pub albedo_off: Vec3,
    pub normal: Vec3,
    pub normal_off: Vec3,
    /// Light that single paths brought too much of: for the surface around, not the pixel.
    pub over: Vec3,
    /// Where the surface is.
    pub at: Vec3,
    /// Nothing was met here.
    pub empty: bool,
}

impl Pixel {
    fn add(&mut self, i: u32, w: &Walk) {
        self.half[(i & 1) as usize].add(w);
        self.albedo += w.albedo;
        self.albedo2 += w.albedo * w.albedo;
        self.normal += w.normal;
        self.normal2 += w.normal * w.normal;
        self.over += w.over;
        self.at += w.at;
        self.missed += f32::from(w.missed);
        if let Some((object, at)) = w.object {
            match self.seen.iter_mut().find(|s| s.object == object) {
                Some(s) => {
                    s.count += 1;
                    s.at += at;
                }
                None => self.seen.push(Seen {
                    object,
                    count: 1,
                    at,
                }),
            }
        }
    }

    /// The objects met first, and how many paths there were.
    pub fn seen(&self) -> (&[Seen], u32) {
        (&self.seen, self.count() as u32)
    }

    /// Share of the pixel that is not empty.
    pub fn cover(&self) -> f32 {
        1.0 - self.missed / self.count().max(1.0)
    }

    fn count(&self) -> f32 {
        self.half[0].count + self.half[1].count
    }

    pub fn known(&self) -> Known {
        let n = self.count().max(1.0);
        let of = |sum: Vec3, square: Vec3| {
            let mean = sum / n;
            (mean, (square / n - mean * mean).max(Vec3::ZERO) / n)
        };
        let (albedo, albedo_off) = of(self.albedo, self.albedo2);
        let (normal, normal_off) = of(self.normal, self.normal2);
        let [a, b] = &self.half;
        let mean = (a.light + a.under + b.light + b.under) / n;
        let spread = ((a.square + b.square) / n - mean * mean).max(Vec3::ZERO);
        let light = if b.count == 0.0 {
            [a.mean(); 2]
        } else {
            [a.mean(), b.mean()]
        };
        Known {
            light,
            off: spread / (n * 0.5).max(1.0),
            albedo,
            albedo_off,
            normal,
            normal_off,
            over: self.over / n,
            at: self.at / (n - self.missed).max(1.0),
            empty: self.missed >= n,
        }
    }

    /// How far off it is likely to be, next to how bright it is, as an eye would see it.
    fn noise(&self) -> f32 {
        let k = self.known();
        let bright = (k.light[0] + k.light[1]).element_sum() / 6.0;
        (k.off.element_sum() / 6.0).sqrt() / (bright + 0.08) / (1.0 + bright)
    }
}

/// What one path found.
#[derive(Default)]
struct Walk {
    light: Vec3,
    /// What was too bright to be added to one pixel, and where its first surface is.
    over: Vec3,
    at: Vec3,
    under: Vec3,
    under_weight: Vec3,
    albedo: Vec3,
    normal: Vec3,
    missed: bool,
    /// Number of the first object met and where, if they are counted.
    object: Option<(u32, Vec3)>,
}

/// Points that fill the square evenly however many there are: Sobol's, scrambled anew for every
/// pixel and choice (Burley 2020).
pub struct Dice {
    i: u32,
    seed: u32,
}

fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ x >> 16
}

/// Turns the digits of a number written backwards, each by those before it.
fn scramble(x: u32, seed: u32) -> u32 {
    let mut x = x.reverse_bits().wrapping_add(seed);
    for k in [0x6c50_b47c, 0xb82f_1e52, 0xc7af_e638, 0x8d22_f6e6] {
        x ^= x.wrapping_mul(k);
    }
    x.reverse_bits()
}

/// As a number from 0 up to 1.
fn part(v: u32) -> f32 {
    (v >> 8) as f32 / (1u32 << 24) as f32
}

/// The second row of Sobol's matrices: column `k` for each set digit `k` of `i`, all of them
/// taken together by halves (Ahmed 2024).
fn second(i: u32) -> u32 {
    let mut v = i ^ i >> 16;
    v ^= (v & 0xff00_ff00) >> 8;
    v ^= (v & 0xf0f0_f0f0) >> 4;
    v ^= (v & 0xcccc_cccc) >> 2;
    v ^= (v & 0xaaaa_aaaa) >> 1;
    v.reverse_bits()
}

impl Dice {
    pub fn new(pixel: u32, i: u32) -> Dice {
        Dice {
            i,
            seed: mix(pixel.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995),
        }
    }

    /// For sample `i` of a pixel: every other one makes a set that is spread evenly by itself, as
    /// each of the two judges how alike the pixels of the other are.
    pub fn half(pixel: u32, i: u32) -> Dice {
        Dice::new(pixel, i >> 1 | (i & 1) << 24)
    }

    /// Which of the two it belongs to.
    fn side(&self) -> usize {
        (self.i >> 24) as usize & 1
    }

    pub fn two(&mut self) -> (f32, f32) {
        let i = self.next();
        (self.first(i), {
            let y = scramble(second(i), mix(self.seed ^ 0x63d8_3595));
            part(y)
        })
    }

    pub fn one(&mut self) -> f32 {
        let i = self.next();
        self.first(i)
    }

    fn next(&mut self) -> u32 {
        self.seed = mix(self.seed.wrapping_add(0x9e37_79b9));
        scramble(self.i, self.seed)
    }

    fn first(&self, i: u32) -> f32 {
        part(scramble(i.reverse_bits(), mix(self.seed ^ 0xa511_e9b3)))
    }
}

/// Glowing triangles, each as likely as the light it sends.
pub struct Glowing {
    tris: Vec<u32>,
    /// Sums of their shares.
    up_to: Vec<f32>,
    /// Where those of an object start, by its first triangle.
    objects: Vec<(u32, u32, usize)>,
}

impl Glowing {
    fn new(scene: &Scene) -> Option<Glowing> {
        let (mut tris, mut up_to, mut objects) = (Vec::new(), Vec::new(), Vec::new());
        let mut sum = 0.0f64;
        for (first, end, shines) in scene.shining() {
            objects.push((first, end, tris.len()));
            for t in first..end {
                let k = &scene.tris[t as usize];
                let area = k.e1.cross(k.e2).length() * 0.5;
                let texture = scene.object(t).source.emissive_texture.as_ref();
                let c = texture.map_or(Vec3::ONE, |m| {
                    let c = Vec3::from_slice(&m.at(scene.uv(t, 0.333, 0.333)));
                    c * 0.9 + 0.1
                });
                sum += f64::from(area * (shines * c).element_sum());
                tris.push(t);
                up_to.push(sum as f32);
            }
        }
        if sum <= 0.0 || !sum.is_finite() {
            return None;
        }
        for v in &mut up_to {
            *v /= sum as f32;
        }
        Some(Glowing {
            tris,
            up_to,
            objects,
        })
    }

    fn share(&self, k: usize) -> f32 {
        self.up_to[k] - k.checked_sub(1).map_or(0.0, |j| self.up_to[j])
    }

    /// How likely a triangle is.
    fn of(&self, tri: u32) -> f32 {
        let i = self.objects.partition_point(|o| o.1 <= tri);
        match self.objects.get(i) {
            Some(&(first, _, at)) if tri >= first => self.share(at + (tri - first) as usize),
            _ => 0.0,
        }
    }

    pub fn pick(&self, u: f32) -> (u32, f32) {
        let k = self.up_to.partition_point(|v| *v <= u);
        let k = k.min(self.tris.len() - 1);
        (self.tris[k], self.share(k))
    }
}

/// Bright directions of the surroundings, in cells of equal size.
struct Bright {
    up_to: Vec<f32>,
}

impl Bright {
    fn new(around: &crate::sky::Around) -> Option<Bright> {
        // A plain sky is even enough.
        let even = match around {
            crate::sky::Around::Studio => false,
            _ => around.photo().is_none(),
        };
        if even {
            return None;
        }
        let [w, h] = TABLE;
        let mut sum = 0.0;
        let mut up_to: Vec<f32> = (0..w * h)
            .map(|i| {
                let part = |k: usize| (k as f32 + 0.5) / 4.0;
                let light = (0..16).map(|k| {
                    around
                        .sample(Bright::way(i, (part(k % 4), part(k / 4))))
                        .element_sum()
                });
                sum += light.sum::<f32>();
                sum
            })
            .collect();
        if sum <= 0.0 {
            return None;
        }
        for (i, v) in up_to.iter_mut().enumerate() {
            *v = *v / sum * 0.95 + (i + 1) as f32 / (w * h) as f32 * 0.05;
        }
        Some(Bright { up_to })
    }

    fn way(i: usize, (u, v): (f32, f32)) -> Vec3 {
        let [w, h] = TABLE;
        let y = 1.0 - 2.0 * ((i / w) as f32 + v) / h as f32;
        let (s, c) = (((i % w) as f32 + u) / w as f32 * std::f32::consts::TAU).sin_cos();
        let r = (1.0 - y * y).max(0.0).sqrt();
        Vec3::new(r * c, y, r * s)
    }

    fn chance(&self, i: usize) -> f32 {
        let own = self.up_to[i] - i.checked_sub(1).map_or(0.0, |j| self.up_to[j]);
        own * self.up_to.len() as f32 / (4.0 * std::f32::consts::PI)
    }

    fn of(&self, d: Vec3) -> f32 {
        let [w, h] = TABLE;
        let y = ((1.0 - d.y) * 0.5 * h as f32) as usize;
        let x = (crate::sky::angle(d.z, d.x) / std::f32::consts::TAU).rem_euclid(1.0) * w as f32;
        self.chance(y.min(h - 1) * w + (x as usize).min(w - 1))
    }

    fn pick(&self, (u, v): (f32, f32)) -> (Vec3, f32) {
        let i = self.up_to.partition_point(|x| *x <= u);
        let i = i.min(self.up_to.len() - 1);
        let from = i.checked_sub(1).map_or(0.0, |j| self.up_to[j]);
        let u = ((u - from) / (self.up_to[i] - from).max(1e-9)).clamp(0.0, 0.9999);
        (Bright::way(i, (u, v)), self.chance(i))
    }
}

/// The ways a surface sends light on, and how likely a path is to take each.
struct Lobes {
    v: Vec3,
    /// Matt light, with how much of it there is.
    matt: Vec3,
    matt_chance: f32,
    sheen: Vec3,
    sheen_rough: f32,
    /// Colour of the mirror image from straight ahead, how rough, and how much of it.
    f0: Facing,
    rough: f32,
    gloss: f32,
    gloss_chance: f32,
    lacquer: f32,
    lacquer_rough: f32,
    lacquer_chance: f32,
    /// The mirror image of everything around, all in all.
    mirror: Vec3,
    /// Glass, and how much of it lies under other layers.
    glass: f32,
}

/// How likely a visible facet leans this way, and how many are hidden from one side and both
/// (GGX, Smith).
fn facets(a: f32, n_dot_h: f32, n_dot_v: f32, n_dot_l: f32, v_dot_h: f32) -> (f32, f32, f32) {
    let a2 = a * a;
    let dd = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    let d = a2 / (std::f32::consts::PI * dd * dd);
    let side = |c: f32| (1.0 + a2 * (1.0 / (c * c) - 1.0)).sqrt();
    let (lv, ll) = (side(n_dot_v), side(n_dot_l));
    let one = 2.0 / (1.0 + lv);
    let both = 2.0 / (lv + ll);
    // Chance of the mirrored direction.
    let chance = d * one * v_dot_h / n_dot_v / (4.0 * v_dot_h).max(1e-9);
    (chance, one, both)
}

pub(super) fn schlick((f0, edge): Facing, c: f32) -> Vec3 {
    f0 + (Vec3::splat(edge).max(f0) - f0) * (1.0 - c).clamp(0.0, 1.0).powi(5)
}

/// Light one way of `gloss` sends from `l` to `v`, times the cosine, and how likely it is to be
/// chosen.
fn glossy(n: Vec3, v: Vec3, l: Vec3, rough: f32, f0: Facing) -> (Vec3, f32) {
    let (nv, nl) = (n.dot(v).max(1e-4), n.dot(l));
    if nl <= 1e-5 {
        return (Vec3::ZERO, 0.0);
    }
    let h = (l + v).normalize_or(n);
    let (chance, one, both) = facets(rough * rough, n.dot(h), nv, nl, v.dot(h).max(1e-4));
    (schlick(f0, v.dot(h)) * (chance * both / one), chance)
}

/// A direction a rough mirror sends light from to `v` (Heitz 2018), its weight and chance.
fn gloss(
    n: Vec3,
    v: Vec3,
    rough: f32,
    f0: Facing,
    (x, y): (f32, f32),
) -> Option<(Vec3, Vec3, f32)> {
    let a = rough * rough;
    let (t, b) = n.any_orthonormal_pair();
    let own = Vec3::new(v.dot(t), v.dot(b), v.dot(n).max(1e-4));
    let wide = Vec3::new(own.x * a, own.y * a, own.z).normalize();
    let side = Vec3::new(-wide.y, wide.x, 0.0).normalize_or(Vec3::X);
    let up = wide.cross(side);
    let r = x.sqrt();
    let (s, c) = (y * std::f32::consts::TAU).sin_cos();
    let p = r * c;
    let k = 0.5 * (1.0 + wide.z);
    let q = (1.0 - k) * (1.0 - p * p).max(0.0).sqrt() + k * r * s;
    let m = side * p + up * q + wide * (1.0 - p * p - q * q).max(0.0).sqrt();
    let h = Vec3::new(m.x * a, m.y * a, m.z.max(1e-6)).normalize();
    let h = t * h.x + b * h.y + n * h.z;
    let l = h * (2.0 * v.dot(h)) - v;
    let nl = n.dot(l);
    if nl <= 1e-4 {
        return None;
    }
    let l = l.normalize();
    let vh = v.dot(h).max(1e-4);
    let (chance, one, both) = facets(a, n.dot(h), own.z, nl, vh);
    Some((l, schlick(f0, vh) * (both / one), chance))
}

impl Path {
    /// As it leaves the camera.
    fn new() -> Path {
        Path {
            weight: 1.0,
            depth: 0,
            straight: true,
            inside: Inside::default(),
            turn: (0.0, 0.0),
            rough: 0.0,
            split: false,
            crossed: Crossed::default(),
            whole: 0,
            gone: 0,
            panels: false,
            wave: 0.0,
        }
    }
}

fn level(c: Vec3) -> f32 {
    c.element_sum() / 3.0
}

/// The lens: how wide it is open, and how far away things are sharp.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    pub radius: f32,
    pub focus: f32,
    pub shape: crate::blur::Shape,
}

/// What only this way of drawing needs.
pub struct Extra<'a> {
    glowing: Option<Glowing>,
    bright: Option<Bright>,
    /// Smoke, and the lamps that are its own flames.
    smoke: Option<(&'a Medium, &'a [usize])>,
    caustics: Option<Caustics>,
    /// Which objects a pixel shows is counted, for masks.
    pub count: bool,
    /// Who is told how far it is.
    pub tell: Option<fn(&str)>,
}

impl<'a> Extra<'a> {
    /// `paths`: how many there will be; light gathered by glass gets a share of them.
    pub fn new(t: &Tracer, smoke: Option<(&'a Medium, &'a [usize])>, paths: u64) -> Extra<'a> {
        let glowing = Glowing::new(t.scene);
        Extra {
            caustics: t.caustics(glowing.as_ref(), paths),
            glowing,
            bright: Bright::new(&t.light.around),
            smoke,
            count: false,
            tell: None,
        }
    }

    /// Objects that shut off the straight way to a lamp.
    fn shut(&self) -> &[bool] {
        self.caustics.as_ref().map_or(&[], |c| &c.things)
    }
}

impl Tracer<'_> {
    /// Draws the picture with about `samples` paths for each pixel.
    pub fn picture(
        &self,
        extra: &Extra,
        (view, projection): (DMat4, DMat4),
        [w, h]: [u32; 2],
        lens: Option<Lens>,
        samples: u32,
    ) -> Picture {
        let inv = (projection * view).inverse();
        let ahead = -view.row(2).truncate();
        let ray = |x: u32, y: u32, dice: &mut Dice| {
            let (u, v) = dice.two();
            // A little wider than the pixel, so that edges are smooth.
            let tent = |u: f32| {
                let t = 2.0 * u - 1.0;
                0.5 + 0.8 * t.signum() * (1.0 - (1.0 - t.abs()).sqrt())
            };
            let at = |p: u32, d: f32, n: u32| (f64::from(p) + f64::from(d)) * 2.0 / f64::from(n);
            let (across, up) = (at(x, tent(u), w) - 1.0, 1.0 - at(y, tent(v), h));
            let near = inv.x_axis * across + inv.y_axis * up + inv.w_axis;
            let far = near + inv.z_axis * 0.999;
            let [near, far] = [near, far].map(|p| p.truncate() / p.w);
            let dir = (far - near).normalize();
            let Some(lens) = lens else {
                return (near.as_vec3(), dir.as_vec3());
            };
            // Through another place of the lens to where it is sharp.
            let eye = self.eye.truncate().as_dvec3();
            let far = if self.eye.w == 1.0 {
                f64::from(lens.focus) / dir.dot(ahead)
            } else {
                f64::from(lens.focus) - (near - eye).dot(ahead)
            };
            let from = if self.eye.w == 1.0 { eye } else { near };
            let sharp = from + dir * far;
            let [c, s] = lens.shape.place(dice.two()).map(f64::from);
            let (right, up) = (view.row(0).truncate(), view.row(1).truncate());
            let org = near + (right * c + up * s) * f64::from(lens.radius);
            (org.as_vec3(), (sharp - org).normalize().as_vec3())
        };
        let first = ((samples as f32 * FIRST) as u32).max(2).next_multiple_of(2);
        let work = (samples.max(first) * h) as usize;
        let teller = extra.tell.map(|t| Teller::of_work(t, "path tracing", work));
        let round = |pixels: &mut [Pixel], steps: u32, many: &(dyn Fn(usize) -> u32 + Sync)| {
            let mut rows: Vec<_> = pixels.chunks_mut(w as usize).enumerate().collect();
            par::for_each(&mut rows, |(y, row)| {
                for (x, p) in row.iter_mut().enumerate() {
                    let i = *y * w as usize + x;
                    let from = p.count() as u32;
                    for k in from..from + many(i) {
                        let mut dice = Dice::half(i as u32, k);
                        let (org, dir) = ray(x as u32, *y as u32, &mut dice);
                        p.add(k, &self.walk(extra, (org, dir), None, &mut dice));
                    }
                }
                if let Some(t) = &teller {
                    t.made(steps as usize, "");
                }
            });
        };
        let mut pixels = vec![Pixel::default(); (w * h) as usize];
        round(&mut pixels, first, &|_| first);
        // The rest where it is needed most.
        let (w, h) = (w as usize, h as usize);
        let noise: Vec<f32> = pixels.iter().map(Pixel::noise).collect();
        let noise = blurred(&noise, w, h, 3);
        let left = samples.saturating_sub(first) as f32;
        let mean = noise.iter().sum::<f32>() / noise.len() as f32;
        let many = |i: usize| {
            let n = left * (noise[i] / mean.max(1e-9)).min(SECOND);
            ((n * 0.5).round() as u32) * 2
        };
        if left > 0.0 && mean > 0.0 {
            round(&mut pixels, samples - first, &many);
        }
        let samples = pixels.iter().map(|p| p.count() as u64).sum();
        Picture {
            size: [w, h],
            pixels,
            samples,
            soft: lens.is_some(),
            eye: view.inverse().w_axis.truncate(),
            ahead,
        }
    }

    fn lobes(&self, s: &Surface, v: Vec3, p: &Path) -> Lobes {
        let nv = s.n.dot(v).clamp(1e-4, 1.0);
        let coat = if s.coat > 0.0 {
            s.coat * schlick((Vec3::splat(0.04), 1.0), s.even.dot(v)).x
        } else {
            0.0
        };
        let mut left = 1.0 - coat;
        let mut sheen_all = 0.0;
        if s.sheen != Vec3::ZERO {
            let e = sheen_share(s.sheen_rough, nv);
            sheen_all = s.sheen.max_element() * e * left;
            left *= 1.0 - s.sheen.max_element() * e;
        }
        let f0 = s.facing();
        let mirror = env_brdf(f0, s.rough, nv);
        let matt =
            s.base * ((1.0 - s.metallic) * (1.0 - s.glass)) * (Vec3::ONE - mirror).max(Vec3::ZERO);
        let (g, gloss) = if s.glass > 0.0 {
            (left, 0.0)
        } else {
            (0.0, mirror.max_element() * left)
        };
        let matt_all = matt.max_element() * left + sheen_all;
        let sum = (coat + g + gloss + matt_all).max(1e-6);
        Lobes {
            v,
            matt: matt * left,
            matt_chance: matt_all / sum,
            sheen: s.sheen * (1.0 - coat),
            sheen_rough: s.sheen_rough,
            f0,
            rough: s.rough.max(p.rough * 0.5),
            gloss: left,
            gloss_chance: gloss / sum,
            lacquer: s.coat,
            lacquer_rough: s.coat_rough,
            lacquer_chance: coat / sum,
            mirror: mirror * left,
            glass: g / sum,
        }
    }

    /// Light from direction `l` that goes on to the viewer, over the sum of `chance` and how
    /// likely a path would have gone there itself, each way by itself. Mirrors are left out:
    /// paths find what is in them.
    fn aimed(&self, s: &Surface, b: &Lobes, l: Vec3, chance: f32, matt: Vec3) -> Vec3 {
        let nl = s.n.dot(l);
        if nl <= 0.0 || s.geo.dot(l) <= 0.0 {
            return Vec3::ZERO;
        }
        let own = nl * std::f32::consts::FRAC_1_PI;
        let mut f = matt * own;
        if b.sheen != Vec3::ZERO {
            let h = (l + b.v).normalize_or(s.n);
            let nv = s.n.dot(b.v).max(1e-4);
            let k = sheen_light(b.sheen_rough, s.n.dot(h).clamp(0.0, 1.0), nl, nv);
            f += b.sheen * (k * nl);
        }
        let mut sum = f / (chance + b.matt_chance * own);
        if b.gloss_chance > 0.0 && b.rough >= MIRROR {
            let (f, c) = glossy(s.n, b.v, l, b.rough, b.f0);
            sum += f * b.gloss / (chance + b.gloss_chance * c);
        }
        if b.lacquer_chance > 0.0 && b.lacquer_rough >= MIRROR {
            let (f, c) = glossy(s.even, b.v, l, b.lacquer_rough, (Vec3::splat(0.04), 1.0));
            sum += f * b.lacquer / (chance + b.lacquer_chance * c);
        }
        sum
    }

    /// Light of the lamps, one of them asked whether it gets here.
    fn lamps(&self, extra: &Extra, s: &Surface, b: &Lobes, matt: Vec3, dice: &mut Dice) -> Vec3 {
        let (u, turn) = (dice.one(), dice.two());
        // Chosen while going through them: each takes the place by its share so far.
        let (mut sum, mut chosen) = (0.0f32, None);
        let mut u = u;
        let sets = self.sets(s.at.0);
        for i in 0..self.light.lights.len() {
            if !self.light.lights[i].link.on(sets) {
                continue;
            }
            let c = if let Some(l) = self.light.panel(i) {
                if !l.reaches(s.pos, s.n) && !l.reaches(s.pos, s.even) {
                    continue;
                }
                let e = l.diffuse(s.pos, s.n);
                let mut c = matt * e;
                if b.sheen != Vec3::ZERO {
                    c += b.sheen * sheen_share(b.sheen_rough, s.n.dot(b.v).max(1e-4)) * e;
                }
                if b.rough >= ROUGH {
                    c += l.mirrored(s.pos, s.n, b.v, b.rough, b.f0.0).0 * b.gloss;
                }
                if b.lacquer > 0.0 && b.lacquer_rough >= ROUGH {
                    let f0 = (Vec3::splat(0.04), 1.0);
                    let (shine, _) = l.mirrored(s.pos, s.even, b.v, b.lacquer_rough, f0.0);
                    c += shine * b.lacquer;
                }
                c
            } else {
                let l = self.light.arriving(i, s.pos, (0.0, 0.0));
                let nl = s.n.dot(l.dir);
                if nl <= 0.0 || l.light == Vec3::ZERO {
                    continue;
                }
                let mut c = matt * (nl * std::f32::consts::FRAC_1_PI);
                if b.sheen != Vec3::ZERO {
                    let h = (l.dir + b.v).normalize_or(s.n);
                    let nv = s.n.dot(b.v).max(1e-4);
                    let k = sheen_light(b.sheen_rough, s.n.dot(h).clamp(0.0, 1.0), nl, nv);
                    c += b.sheen * (k * nl);
                }
                if !(self.beyond.shows(i, b.f0.0) && b.rough < ROUGH) {
                    c += glossy(s.n, b.v, l.dir, b.rough, b.f0).0 * b.gloss;
                }
                if b.lacquer > 0.0
                    && !(self.beyond.shows(i, Vec3::splat(0.04)) && b.lacquer_rough < ROUGH)
                {
                    let f0 = (Vec3::splat(0.04), 1.0);
                    c += glossy(s.even, b.v, l.dir, b.lacquer_rough, f0).0 * b.lacquer;
                }
                c * l.light
            };
            let w = level(c);
            if w <= 0.0 || !w.is_finite() {
                continue;
            }
            sum += w;
            let share = w / sum;
            if u < share {
                chosen = Some((i, c / w));
                u /= share;
            } else {
                u = (u - share) / (1.0 - share);
            }
        }
        let Some((i, color)) = chosen else {
            return Vec3::ZERO;
        };
        let light = color * sum;
        if !self.light.lights[i].shadows {
            return light;
        }
        let org = s.pos + s.geo * self.scene.skin(s.pos);
        let (dir, max) = if let Some(l) = self.light.panel(i) {
            // Of a few places on it, one by how much it gives.
            let (mut all, mut to, mut u) = (0.0, None, u);
            for k in 0..4 {
                let at = l.at(crate::gi::spread(k, 4, turn)) - org;
                let d2 = at.length_squared().max(1e-12);
                let dir = at / d2.sqrt();
                let w = dir.dot(s.n).max(0.0) * (-dir.dot(l.front)).max(0.0) / d2;
                if w <= 0.0 {
                    continue;
                }
                all += w;
                let share = w / all;
                if u < share {
                    to = Some((dir, d2.sqrt()));
                    u /= share;
                } else {
                    u = (u - share) / (1.0 - share);
                }
            }
            let Some((dir, far)) = to else {
                return Vec3::ZERO;
            };
            (dir, far * 0.999 - self.scene.skin(s.pos))
        } else {
            let l = self.light.arriving(i, s.pos, turn);
            (l.dir, l.max)
        };
        if s.geo.dot(dir) <= 0.0 {
            return Vec3::ZERO;
        }
        if max <= 0.0 {
            return light;
        }
        let Some(tint) = self.scene.passes_but(org, dir, max, extra.shut()) else {
            return Vec3::ZERO;
        };
        light * tint * self.smoke(extra, org, dir, max, i)
    }

    /// What smoke lets through on the way to a lamp.
    fn smoke(&self, extra: &Extra, org: Vec3, dir: Vec3, max: f32, lamp: usize) -> f32 {
        match &extra.smoke {
            Some((m, own)) if !own.contains(&lamp) => (-m.depth(org, dir, max)).exp(),
            _ => 1.0,
        }
    }

    /// Light of glowing surfaces and of bright places around, aimed at.
    fn seen_light(&self, x: &Extra, s: &Surface, b: &Lobes, matt: Vec3, dice: &mut Dice) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let org = s.pos + s.geo * self.scene.skin(s.pos);
        if let Some(g) = &x.glowing {
            let (u, (a, c)) = (dice.one(), dice.two());
            let (tri, share) = g.pick(u);
            let t = &self.scene.tris[tri as usize];
            let r = a.sqrt();
            let (u, v) = (r * (1.0 - c), r * c);
            let to = t.v0 + t.e1 * u + t.e2 * v - org;
            let d2 = to.length_squared().max(1e-12);
            let dir = to / d2.sqrt();
            let across = t.e1.cross(t.e2);
            let facing = across.normalize_or_zero().dot(dir).abs();
            let area = across.length() * 0.5;
            if facing > 1e-4 && s.geo.dot(dir) > 0.0 && s.n.dot(dir) > 0.0 {
                let chance = share / area * d2 / facing;
                let k = self.aimed(s, b, dir, chance, matt);
                if level(k) > 1e-7 {
                    let max = d2.sqrt() * 0.999 - self.scene.skin(s.pos);
                    if let Some(tint) = self.scene.passes_but(org, dir, max, x.shut()) {
                        sum += k * tint * self.glow_at(tri, u, v);
                    }
                }
            }
        }
        if let Some(e) = &x.bright {
            let (dir, chance) = e.pick(dice.two());
            if s.geo.dot(dir) > 0.0 && s.n.dot(dir) > 0.0 {
                let k = self.aimed(s, b, dir, chance, matt);
                if level(k) > 1e-7 {
                    if let Some(tint) = self.scene.passes_but(org, dir, f32::INFINITY, x.shut()) {
                        sum += k * tint * self.light.around.sample(dir) * self.light.env;
                    }
                }
            }
        }
        sum
    }

    pub fn glow_at(&self, tri: u32, u: f32, v: f32) -> Vec3 {
        let o = self.scene.object(tri);
        let c = Vec3::from_slice(&o.source.instance.shines());
        match &o.source.maps.emissive {
            Some(t) => c * Vec3::from_slice(&t.at(self.scene.uv(tri, u, v), true, 1.0)),
            None => c,
        }
    }

    /// The light a white matt surface would send on at places of the scene, and how far off that
    /// may be, squared: less than nothing for places inside of things. First what comes straight
    /// from lamps, then the rest.
    pub fn sent(
        &self,
        extra: &Extra,
        spots: &[engine3d_scene::lit::Spot],
        samples: u32,
    ) -> Vec<[([f32; 3], f32); 2]> {
        const ROW: usize = 1024;
        let level = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        let one = |i: usize| {
            let s = &spots[i];
            let [at, n, geo] = [s.at, s.normal, s.face].map(Vec3::from_array);
            let skin = self.scene.skin(at);
            let p = Path::new();
            // What is known of the surface, but for its look.
            let Ok((_, mut s)) = self.meet(at + geo * (skin * 4.0), -geo, &p) else {
                return [([0.0; 3], 0.0); 2];
            };
            (s.pos, s.n, s.even, s.geo) = (at, n, n, geo);
            let (side, other) = n.any_orthonormal_pair();
            let over = |(u, v): (f32, f32)| {
                let (sin, cos) = (v * std::f32::consts::TAU).sin_cos();
                let out = (1.0 - u).max(1e-6).sqrt();
                (side * (cos * u.sqrt()) + other * (sin * u.sqrt()) + n * out).normalize()
            };
            // What is inside of something, as a wall behind its skirting board, has no light to
            // tell of: it would only darken what is beside it.
            let inside = (0..8).filter(|k| {
                let d = over(crate::gi::spread(*k, 8, (0.5, 0.3)));
                match self.meet(at + geo * skin, d, &p) {
                    Ok((h, s)) => !s.front || h.t < 0.002,
                    Err(_) => false,
                }
            });
            if inside.count() > 5 {
                return [([0.0; 3], -1.0); 2];
            }
            let b = Lobes {
                v: geo,
                matt: Vec3::ONE,
                matt_chance: 1.0,
                sheen: Vec3::ZERO,
                sheen_rough: 1.0,
                f0: (Vec3::ZERO, 0.0),
                rough: 1.0,
                gloss: 0.0,
                gloss_chance: 0.0,
                lacquer: 0.0,
                lacquer_rough: 1.0,
                lacquer_chance: 0.0,
                mirror: Vec3::ZERO,
                glass: 0.0,
            };
            let (mut sum, mut square) = ([Vec3::ZERO; 2], [0.0f32; 2]);
            for k in 0..samples {
                let mut dice = Dice::half(i as u32, k);
                let dice = &mut dice;
                let mut c = self.lamps(extra, &s, &b, b.matt, dice);
                let mut rest = self.seen_light(extra, &s, &b, b.matt, dice);
                if let Some(known) = &extra.caustics {
                    c += known.at(at, n, dice.side()) * std::f32::consts::FRAC_1_PI;
                }
                let d = over(dice.two());
                if d.dot(geo) > 0.0 {
                    let chance = d.dot(n).max(1e-3) * std::f32::consts::FRAC_1_PI;
                    let from = (at + geo * skin, d);
                    rest += self.walk(extra, from, Some(chance), dice).light;
                }
                for (k, c) in [c, rest].into_iter().enumerate() {
                    if c.is_finite() {
                        sum[k] += c;
                        square[k] += level(c).powi(2);
                    }
                }
            }
            let n = samples as f32;
            [0, 1].map(|k| {
                let mean = sum[k] / n;
                let off = (square[k] / n - level(mean).powi(2)).max(0.0) / (n - 1.0).max(1.0);
                (mean.to_array(), off)
            })
        };
        let teller = extra
            .tell
            .map(|t| Teller::of_work(t, "baking light", spots.len()));
        let rows = par::map(spots.len().div_ceil(ROW), |r| {
            let all = r * ROW..((r + 1) * ROW).min(spots.len());
            let n = all.len();
            let found = all.map(one).collect::<Vec<_>>();
            if let Some(t) = &teller {
                t.made(n, "");
            }
            found
        });
        rows.into_iter().flatten().collect()
    }

    /// What one sees from a few places in the free space before the surfaces, far from each other:
    /// the light from everywhere, and how far away it comes from.
    pub fn views(
        &self,
        extra: &Extra,
        spots: &[engine3d_scene::lit::Spot],
        most: usize,
    ) -> Vec<engine3d_scene::lit::View> {
        use engine3d_scene::lit::{View, VIEW};
        let way = |s: f32, t: f32| {
            let (around, down) = (s * std::f32::consts::TAU, t * std::f32::consts::PI);
            let (sin, cos) = around.sin_cos();
            Vec3::new(cos * down.sin(), down.cos(), sin * down.sin())
        };
        let free = |at: Vec3, d: Vec3| match self.meet(at, d, &Path::new()) {
            Ok((h, s)) => (h.t, s.front),
            Err(_) => (1e4, true),
        };
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for s in spots {
            (lo, hi) = (lo.min(s.at.into()), hi.max(s.at.into()));
        }
        let long = (hi - lo).length();
        // Half the way to what is opposite, but not far out into the open; not inside of things.
        let count = spots.len().min(600);
        let some: Vec<(Vec3, Vec3)> = (0..count)
            .map(|i| &spots[i * spots.len() / count])
            .map(|s| (s.at.into(), s.face.into()))
            .collect();
        let sees = |a: Vec3, b: Vec3| {
            let far = a.distance(b);
            free(a, (b - a) / far.max(1e-6)).0 > far * 0.98
        };
        let eye = self.eye.truncate();
        let places: Vec<Option<(Vec3, Vec<f32>)>> = par::map(count, |i| {
            let (at, n) = some[i];
            let from = at + n * self.scene.skin(at) * 2.0;
            let (far, _) = free(from, n);
            let at = from + n * (far * 0.5).min(long * 0.15);
            let all = (0..14).map(|k| {
                let d = crate::gi::spread(k, 14, (0.3, 0.6));
                free(
                    at,
                    way(d.0, (1.0 - 2.0 * d.1).acos() / std::f32::consts::PI),
                )
            });
            let all: Vec<(f32, bool)> = all.collect();
            let tight = all.iter().filter(|a| a.0 < long * 0.02).count();
            if tight > 3 || all.iter().any(|a| !a.1) {
                return None;
            }
            // How well it knows what is around each of the others.
            let knows = |(p, out): &(Vec3, Vec3)| {
                if (at - p).dot(*out) <= 0.0 || !sees(at, p + out * self.scene.skin(*p) * 2.0) {
                    return 0.0;
                }
                1.0 / (1.0 + (at.distance(*p) / (long * 0.2)).powi(2))
            };
            Some((at, some.iter().map(knows).collect()))
        });
        // What the camera sees matters most.
        let weights: Vec<f32> = par::map(count, |i| {
            let (p, out) = some[i];
            let seen = self.eye.w > 0.5
                && (eye - p).dot(out) > 0.0
                && sees(eye, p + out * self.scene.skin(p) * 2.0);
            if seen {
                6.0
            } else {
                1.0
            }
        });
        // Always the one that adds the most to those so far.
        let all: f32 = weights.iter().sum();
        let mut known = vec![0.0f32; count];
        let mut chosen: Vec<Vec3> = Vec::new();
        while chosen.len() < most {
            let adds = |knows: &[f32]| -> f32 {
                let each = knows.iter().zip(&known).zip(&weights);
                each.map(|((k, old), w)| (k - old).max(0.0) * w).sum()
            };
            let each = places.iter().flatten().map(|p| (adds(&p.1), p));
            let Some((gain, best)) = each.max_by(|a, b| a.0.total_cmp(&b.0)) else {
                break;
            };
            if gain < all * 0.004 {
                break;
            }
            chosen.push(best.0);
            known = known.iter().zip(&best.1).map(|(a, b)| a.max(*b)).collect();
        }
        let [w, h] = VIEW;
        let view = |(k, at): (usize, Vec3)| {
            let light = par::map(w * h, |i| {
                let (mut sum, mut far) = (Vec3::ZERO, 0.0);
                const TIMES: u32 = 48;
                for j in 0..TIMES {
                    let mut dice = Dice::new((k * w * h + i) as u32, j);
                    let (u, v) = dice.two();
                    let d = way(
                        ((i % w) as f32 + u) / w as f32,
                        ((i / w) as f32 + v) / h as f32,
                    );
                    // As a mirror there would see it: the sky itself, not what a camera is shown.
                    sum += self.walk(extra, (at, d), Some(1e9), &mut dice).light;
                    if j < 8 {
                        far += free(at, d).0.min(1e4) / 8.0;
                    }
                }
                let c = sum / TIMES as f32;
                [c.x, c.y, c.z, far]
            });
            View {
                at: at.to_array(),
                light,
            }
        };
        chosen.into_iter().enumerate().map(view).collect()
    }

    /// One path from the camera, or from a matt surface that was so likely to send it this way.
    fn walk(
        &self,
        x: &Extra,
        (org, dir): (Vec3, Vec3),
        from: Option<f32>,
        dice: &mut Dice,
    ) -> Walk {
        let mut w = Walk::default();
        let (mut org, mut dir) = (org, dir);
        let mut t = Vec3::ONE;
        let mut p = Path::new();
        if from.is_some() {
            (p.straight, p.rough) = (false, 1.0);
        }
        // How likely the last surface was to send the ray this way; none after a mirror.
        let mut last: Option<f32> = from;
        // Beyond a matt surface and something that gathers light: lamps seen there have sent
        // photons instead.
        let mut barred = false;
        let started = from.is_some();
        let (mut matt_so_far, mut noted, mut first) = (usize::from(started), started, !started);
        let (mut met, mut sheets) = (0, 0);
        while met < LONGEST && sheets < SHEETS {
            let add = |w: &mut Walk, c: Vec3| {
                let most = c.max_element();
                if !most.is_finite() {
                    return;
                }
                let limit = if matt_so_far > 0 { MOST } else { BRIGHTEST };
                let c = c.max(Vec3::ZERO);
                let kept = c * (limit / most.max(limit));
                w.light += kept;
                if matt_so_far > 0 {
                    w.over += (c - kept) * (OVER / most.max(OVER));
                }
            };
            let found = self.meet(org, dir, &p);
            // What is before the first surface is put over the picture later.
            if let Some(m) = self.beyond.smoke.filter(|_| !first) {
                let far = match &found {
                    Ok((h, _)) => h.t,
                    Err(lamp) => lamp.map_or(f32::INFINITY, |l| l.1),
                };
                let (light, left) = m.along(org, dir, far, matt_so_far > 0);
                add(&mut w, t * light);
                t *= left;
                if left < 1e-3 {
                    break;
                }
            }
            let (h, mut s) = match found {
                Ok(m) => m,
                Err(Some((c, _))) => {
                    add(&mut w, t * c);
                    break;
                }
                Err(None) => {
                    if first {
                        w.missed = true;
                    }
                    if !noted {
                        w.albedo = t;
                    }
                    if p.straight || last.is_none() {
                        add(&mut w, t * self.nothing(org, dir, &p));
                        break;
                    }
                    let own = last.unwrap_or(0.0);
                    let aimed = x.bright.as_ref().map_or(0.0, |b| b.of(dir));
                    let mut c = self.light.around.sample(dir) * self.light.env;
                    c *= own / (own + aimed).max(1e-9);
                    let through = self.light.air.through(org, dir, f32::INFINITY);
                    if through < 1.0 {
                        c = self.air_light(dir).lerp(c, through);
                    }
                    add(&mut w, t * c);
                    break;
                }
            };
            let ground = self.scene.object(h.tri).ground;
            if ground && self.bare_floor && p.straight && p.inside.object().is_none() {
                w.missed = first;
                if !noted {
                    w.albedo = t;
                }
                add(&mut w, t * self.nothing(org, dir, &p));
                break;
            }
            match p.inside.object() {
                Some(o) => {
                    if let Some(k) = self.scene.objects[o as usize].source.absorbs {
                        t *= (-k * h.t).exp();
                    }
                }
                None if self.light.air.is_there() => {
                    let through = self.light.air.through(org, dir, h.t);
                    add(&mut w, t * self.air_light(dir) * (1.0 - through));
                    t *= through;
                }
                None => {}
            }
            p.crossed = p.crossed.and((s.object, s.front), h.t);
            // Leaves with holes in between, and things that fade.
            let (with, left) = s.fade;
            let mut here = s.solid;
            if with > 0 && with != p.whole {
                if dice.one() < left {
                    p.whole = with;
                } else {
                    p.gone = with;
                    here = 0.0;
                }
            }
            if here < 1.0 && (here <= 0.0 || dice.one() >= here) {
                (org, p) = self.across(&s, dir, p);
                sheets += 1;
                continue;
            }
            s.solid = 1.0;
            match self.light.around.photo() {
                Some(photo) if ground && self.background.is_none() => {
                    // The land in the photo with the shadows of the scene on it.
                    let way = (s.pos * self.eye.w - self.eye.truncate()).normalize();
                    let land = self.light.around.light(way, 0.0);
                    add(&mut w, t * land * self.light.env * (1.0 - s.cover));
                    t *= land * s.cover / photo.open.max(Vec3::splat(1e-6));
                }
                _ if s.cover < 1.0 => {
                    add(&mut w, t * self.nothing(org, dir, &p) * (1.0 - s.cover));
                    t *= s.cover;
                }
                _ => {}
            }
            if first {
                w.normal = s.n;
                w.at = s.pos;
                if x.count {
                    let id = self.scene.object(h.tri).source.instance.object_id & 0xffff;
                    w.object = Some((id, s.pos));
                }
                first = false;
            }
            let mirror = s.rough < 0.15 && (s.glass > 0.5 || s.metallic > 0.5);
            if !noted && !(mirror && met < 6) {
                noted = true;
                // Light of its own is not coloured by what it is painted with.
                let own = s.emission.max_element();
                let own = own / (own + 0.2);
                w.albedo = t * s.base.max(Vec3::splat(0.04)).lerp(Vec3::ONE, own);
            }
            if s.emission != Vec3::ZERO && !barred {
                let k = match (&x.glowing, last) {
                    (Some(g), Some(own)) => {
                        let e = &self.scene.tris[h.tri as usize];
                        let across = e.e1.cross(e.e2);
                        let facing = across.normalize_or_zero().dot(dir).abs();
                        let aimed =
                            g.of(h.tri) / (across.length() * 0.5) * h.t * h.t / facing.max(1e-4);
                        own / (own + aimed).max(1e-9)
                    }
                    _ => 1.0,
                };
                add(&mut w, t * s.emission * k);
            }
            met += 1;
            // From afar what a matt surface sends out is known well enough.
            let plain = s.glass == 0.0 && s.sheen == Vec3::ZERO && s.emission == Vec3::ZERO;
            let dull = s.metallic < 0.5 && s.rough > 0.3 && s.coat == 0.0;
            if matt_so_far > 0 && plain && dull && !barred && x.caustics.is_none() {
                let far = h.t > 2.5 * Around::patch_size(self.scene, h.tri);
                if let Some(c) = self.around.sent(s.patch, h.t).filter(|_| far) {
                    add(&mut w, t * c);
                    break;
                }
            }
            let b = self.lobes(&s, -dir, &p);
            // Light travels below the skin, which matters only where it is looked at.
            let below = s.under != Vec3::ZERO && matt_so_far == 0;
            let matt = if below { Vec3::ZERO } else { b.matt };
            barred |= matt_so_far > 0 && x.shut().get(s.object as usize) == Some(&true);
            if !barred {
                add(&mut w, t * self.lamps(x, &s, &b, matt, dice));
            }
            if let Some(c) = x.caustics.as_ref().filter(|_| b.matt != Vec3::ZERO) {
                let c = c.at(s.pos, s.n, dice.side()) * std::f32::consts::FRAC_1_PI;
                add(&mut w, t * b.matt * c);
            }
            // Far enough from the last matt surface what is known of the bounced light will do.
            let far = h.t > 2.5 * Around::patch_size(self.scene, h.tri);
            if matt_so_far > 0 && far && s.glass == 0.0 && (s.metallic < 0.5 || s.rough > 0.4) {
                let (bounced, sky) = self.around.any(self.scene, s.patch, s.pos, s.n, dice.one());
                let around = |d: Vec3, rough: f32| {
                    self.light.around.light(d, rough) * (self.light.env * sky) + bounced
                };
                let back = dir - s.n * (2.0 * dir.dot(s.n));
                let sheen = b.sheen * sheen_share(b.sheen_rough, s.n.dot(b.v).max(1e-4));
                let c = (b.matt + sheen) * around(s.n, 1.0) + b.mirror * around(back, s.rough);
                add(&mut w, t * c);
                break;
            }
            if !barred {
                add(&mut w, t * self.seen_light(x, &s, &b, matt, dice));
            }
            // Where to go on.
            let (mut u, turn) = (dice.one(), dice.two());
            let take = |u: &mut f32, chance: f32| {
                if *u < chance {
                    *u /= chance;
                    return true;
                }
                *u -= chance;
                false
            };
            if take(&mut u, b.glass) {
                p.turn = turn;
                let mut g = self.bend(&s, dir, &p);
                let mut through = g.tint * (Vec3::ONE - g.shine) * s.glass;
                let chance = g.f / (g.f + through.max_element()).max(1e-9);
                t *= b.gloss / b.glass.max(1e-9);
                p.panels = s.rough < ROUGH && matt_so_far == 0;
                last = None;
                if u < chance {
                    t *= g.shine / chance;
                    dir = s.mirror(dir, s.facet(turn));
                    org = s.pos + s.geo * self.scene.skin(s.pos);
                    p.crossed = Crossed::default();
                    p.straight = false;
                } else {
                    // Only what goes in is of one colour from there on.
                    if s.dispersion > 0.0 && p.wave == 0.0 && s.front {
                        let (c, wave) = crate::film::hue(dice.one());
                        t *= c;
                        p.wave = wave;
                        g = self.bend(&s, dir, &p);
                        through = g.tint * (Vec3::ONE - g.shine) * s.glass;
                    }
                    t *= through / (1.0 - chance).max(1e-9);
                    p.inside = g.inside;
                    dir = g.through;
                    (org, p) = self.across(&s, dir, p);
                }
                p.rough = p.rough.max(s.rough);
            } else {
                p.straight = false;
                let lacquer = take(&mut u, b.lacquer_chance);
                let shiny = lacquer || take(&mut u, b.gloss_chance);
                if shiny {
                    let (n, rough, f0, much, chance) = if lacquer {
                        let f0 = (Vec3::splat(0.04), 1.0);
                        (s.even, b.lacquer_rough, f0, b.lacquer, b.lacquer_chance)
                    } else {
                        (s.n, b.rough, b.f0, b.gloss, b.gloss_chance)
                    };
                    if rough < MIRROR {
                        t *= schlick(f0, n.dot(b.v)) * much / chance;
                        dir = dir - n * (2.0 * dir.dot(n));
                        last = None;
                    } else {
                        let Some((d, k, c)) = gloss(n, b.v, rough, f0, turn) else {
                            break;
                        };
                        t *= k * much / chance;
                        dir = d;
                        last = Some(chance * c);
                    }
                    if dir.dot(s.geo) <= 1e-4 {
                        // Bumps can lead into the surface: along it instead.
                        dir = (dir + s.geo * (2e-3 - dir.dot(s.geo))).normalize();
                    }
                    p.panels = rough < ROUGH && matt_so_far == 0;
                    p.rough = p.rough.max(rough);
                    matt_so_far += usize::from(rough > 0.3);
                } else {
                    if b.matt_chance <= 0.0 {
                        break;
                    }
                    if below {
                        let k = (dice.i % 12) as usize;
                        let (l, weight) = self.seeping(&s, k, turn);
                        let c = t * b.matt / b.matt_chance;
                        if weight.min_element() > 0.0 && (c * l).is_finite() {
                            w.under = c * l;
                            w.under_weight = weight;
                        } else {
                            let at = (s.at, s.front);
                            add(&mut w, c * self.falling(s.pos, (s.n, s.geo), at, turn.0));
                        }
                        break;
                    }
                    let (a, c) = s.n.any_orthonormal_pair();
                    let (sin, cos) = (turn.1 * std::f32::consts::TAU).sin_cos();
                    let r = turn.0.sqrt();
                    let up = (1.0 - turn.0).max(1e-6).sqrt();
                    let d = (a * (cos * r) + c * (sin * r) + s.n * up).normalize();
                    if d.dot(s.geo) <= 0.0 {
                        break;
                    }
                    let mut f = b.matt;
                    if b.sheen != Vec3::ZERO {
                        let h = (d + b.v).normalize_or(s.n);
                        let nv = s.n.dot(b.v).max(1e-4);
                        let k = sheen_light(b.sheen_rough, s.n.dot(h).clamp(0.0, 1.0), up, nv);
                        f += b.sheen * (k * std::f32::consts::PI);
                    }
                    t *= f / b.matt_chance;
                    last = Some(b.matt_chance * up * std::f32::consts::FRAC_1_PI);
                    dir = d;
                    p.panels = false;
                    p.rough = 1.0;
                    matt_so_far += 1;
                    barred = false;
                }
                org = s.pos + s.geo * self.scene.skin(s.pos);
                p.crossed = Crossed::default();
            }
            p.gone = 0;
            if barred {
                last = None;
            }
            // Paths that carry little end by chance, and the others stand for them.
            if met > 3 {
                let on = t.max_element().min(0.95);
                if dice.one() >= on || on <= 0.0 {
                    break;
                }
                t /= on;
            }
        }
        w
    }
}

/// Mean of the values within `r` of each.
pub fn blurred(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut across = vec![0.0f32; w * h];
    let mut rows: Vec<_> = across.chunks_mut(w).zip(v.chunks(w)).collect();
    par::for_each(&mut rows, |(out, row)| {
        let mut sum: f32 = row[..r.min(w)].iter().sum();
        for x in 0..w {
            if x + r < w {
                sum += row[x + r];
            }
            if x > r {
                sum -= row[x - r - 1];
            }
            let n = (x + r).min(w - 1) + 1 - x.saturating_sub(r);
            out[x] = sum / n as f32;
        }
    });
    let mut out = vec![0.0f32; w * h];
    let mut rows: Vec<_> = out.chunks_mut(w).enumerate().collect();
    par::for_each(&mut rows, |(y, out)| {
        let near = y.saturating_sub(r)..(*y + r + 1).min(h);
        let n = near.len() as f32;
        for row in near.map(|b| &across[b * w..(b + 1) * w]) {
            out.iter_mut().zip(row).for_each(|(o, v)| *o += v / n);
        }
    });
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn the_second_numbers_are_sobols() {
        for i in (0..2000u32).chain((0..2000).map(mix)) {
            // Each column from the one before.
            let (mut y, mut column) = (0u32, 1u32 << 31);
            for k in 0..32 {
                if i >> k & 1 == 1 {
                    y ^= column;
                }
                column ^= column >> 1;
            }
            assert_eq!(second(i), y);
        }
    }

    /// A level floor seen from above, where every path brings `light` and one of them in all
    /// brings `much` too much for a pixel.
    pub fn flash(size: [usize; 2], light: f32, much: f32) -> Picture {
        let mut p = noisy(size, 0, |_, _| (1.0, 0.0));
        p.eye = DVec3::Y * 20.0;
        for (i, pixel) in p.pixels.iter_mut().enumerate() {
            for k in 0..4 {
                let flash = k == 0 && i == size[0] * size[1] / 2;
                let w = Walk {
                    light: Vec3::splat(light),
                    over: Vec3::splat(if flash { much } else { 0.0 }),
                    at: Vec3::new((i % size[0]) as f32, 0.0, (i / size[0]) as f32) * 0.1,
                    albedo: Vec3::ONE,
                    normal: Vec3::Y,
                    ..Walk::default()
                };
                pixel.add(k, &w);
            }
        }
        p
    }

    /// A picture of matt surfaces of these colours in this light, by paths that each bring
    /// ten times the light one time in ten.
    pub fn noisy(
        size: [usize; 2],
        samples: u32,
        truth: impl Fn(usize, usize) -> (f32, f32),
    ) -> Picture {
        let pixels = (0..size[0] * size[1])
            .map(|i| {
                let (paint, light) = truth(i % size[0], i / size[0]);
                let mut p = Pixel::default();
                for k in 0..samples {
                    let u = Dice::half(i as u32, k).one();
                    let far = if u < 0.1 { 10.0 } else { 0.0 };
                    let w = Walk {
                        light: Vec3::splat(paint * light * far),
                        albedo: Vec3::splat(paint),
                        normal: Vec3::Y,
                        ..Walk::default()
                    };
                    p.add(k, &w);
                }
                p
            })
            .collect();
        Picture {
            size,
            pixels,
            samples: 0,
            soft: false,
            eye: DVec3::ZERO,
            ahead: DVec3::NEG_Z,
        }
    }
}

//! Reflections and glass, traced on the CPU for every rendered pixel that shows them.
//!
//! A ray per pixel (four, spread over it, when the image is not supersampled) finds the shiny
//! or glass surface, and is followed from there: mirrored off metal and gloss, split at glass
//! into a mirrored and a bent part. Each surface it meets is shaded like the GPU shades what
//! the camera sees, with the lamps' shadows traced and the bounced light looked up in
//! [`Around`]. Rough surfaces take several rays, which neighbouring pixels then share.
//!
//! The result holds, per pixel, the light arriving from the mirrored direction, or for glass
//! everything seen in and through it. The shader adds the rest, such as the lamps' highlights.

use engine3d_geometry::Aabb;
use engine3d_runtime::Tonemap;
use glam::{DMat4, DVec3, Vec3};

use crate::gi::{lattice, spread, Around, Lighting, Scene};
use crate::par;
use crate::{glow, prep};

mod caustics;
pub mod paths;

/// Colours white light is parted into by glass that spreads them.
const HUES: usize = 5;
/// Surfaces a ray is followed over at most. Light caught in the wall of a glass meets many.
const DEPTH: u8 = 32;
/// Neighbouring samples of a smooth surface that differ by less than this, as shown on screen
/// (0..1), need no more between them.
const CALM: f32 = 0.02;
/// Most samples in an output pixel, and how close to the true average they should get, in
/// standard and in high quality. A pixel gets more until its samples agree that well.
const MOST: [usize; 2] = [32, 64];
const SETTLED: [f32; 2] = [0.015, 0.008];
/// Rays for the light below a surface at the corner of a patch.
const SEEPING: usize = 256;
/// Rays that carry less than this share of what the pixel shows are not followed.
const FAINT: f32 = 0.01;
/// Brightest light a ray brings back, so a rare bright hit leaves no speckle.
const BRIGHTEST: f32 = 24.0;
/// Rays per pixel, over all its samples, for rough surfaces.
const ROUGH_RAYS: usize = 24;
/// Rays from a rough surface that is seen in or through another one.
const SPLIT_RAYS: f32 = 12.0;
/// Roughness that stands for light from under a surface, which takes as many rays.
const UNDER: f32 = 0.5;
/// Rays per rendered pixel for that light.
const UNDER_RAYS: usize = 16;
/// Surfaces smoother than this take one ray.
const ROUGH: f32 = 0.08;
/// First surfaces smoother than this mirror area lights by rays: the bright picture of a lamp in
/// a rougher one has soft edges, which few rays show as grain.
const SHARP: f32 = 0.04;
/// Rays to an area light from a surface seen in a mirror or through glass, along each side.
const PANEL_RAYS: f32 = 4.0;
/// The same for a surface that sends little light.
const PANEL_RAYS_DARK: f32 = 3.0;

/// Part of a view, at rendered (supersampled) resolution.
pub struct Image {
    /// Corner and size in pixels.
    pub at: [u32; 2],
    pub size: [u32; 2],
    /// Light, and the ID of the object it belongs to (0: none).
    pub data: Vec<[f32; 4]>,
}

/// Unpolarised reflectance of glass for light at `cos` to its normal; `eta` is the refractive
/// index on this side over that on the other.
pub fn fresnel(cos: f32, eta: f32) -> f32 {
    let s2 = eta * eta * (1.0 - cos * cos);
    if s2 >= 1.0 {
        return 1.0;
    }
    let t = (1.0 - s2).sqrt();
    let s = (eta * cos - t) / (eta * cos + t);
    let p = (cos - eta * t) / (cos + eta * t);
    ((s * s + p * p) * 0.5).clamp(0.0, 1.0)
}

/// What a surface mirrors looked at straight, and of white light at its very edge.
type Facing = (Vec3, f32);

/// `env_brdf` in shader.wgsl.
fn env_brdf((f0, edge): Facing, rough: f32, n_dot_v: f32) -> Vec3 {
    let r = [
        1.0 - rough,
        0.0425 - 0.0275 * rough,
        1.04 - 0.572 * rough,
        0.022 * rough - 0.04,
    ];
    let a = (r[0] * r[0]).min((-9.28 * n_dot_v).exp2()) * r[0] + r[1];
    f0 * (-1.04 * a + r[2]) + edge * (1.04 * a + r[3])
}

/// How much of the light falling on a surface leaves it `r` metres on, per square metre, if it
/// travels `mean` metres on average (Burley's normalised diffusion).
fn seeps(r: f32, mean: f32) -> f32 {
    let d = (mean / 2.5).max(1e-6);
    let r = r.max(d * 1e-3);
    ((-r / d).exp() + (-r / (3.0 * d)).exp()) / (8.0 * std::f32::consts::PI * d * r)
}

/// `sheen_light` in shader.wgsl.
fn sheen_light(rough: f32, n_dot_h: f32, n_dot_l: f32, n_dot_v: f32) -> f32 {
    let inv = 1.0 / (rough * rough).max(0.0064);
    let d = (2.0 + inv) * (1.0 - n_dot_h * n_dot_h).max(0.0).powf(inv * 0.5);
    d / std::f32::consts::TAU / (4.0 * (n_dot_l + n_dot_v - n_dot_l * n_dot_v))
}

/// `sheen_share` in shader.wgsl.
fn sheen_share(rough: f32, x: f32) -> f32 {
    let r = [1.0, rough, rough * rough, rough * rough * rough];
    let k = [
        [2.025, -8.677, 11.173, -5.074],
        [-23.083, 96.64, -148.991, 74.239],
        [32.86, -170.503, 289.603, -152.37],
        [-24.268, 116.304, -190.822, 99.049],
    ]
    .map(|k: [f32; 4]| (0..4).map(|i| k[i] * r[i]).sum::<f32>());
    (k[0] + x * (k[1] + x * (k[2] + x * k[3])))
        .exp()
        .clamp(0.0, 1.0)
}

/// The glass a ray is inside of, outermost first: object and refractive index.
#[derive(Clone, Copy, Default)]
struct Inside {
    stack: [(u32, f32); 4],
    len: usize,
}

impl Inside {
    fn ior(&self) -> f32 {
        self.len.checked_sub(1).map_or(1.0, |i| self.stack[i].1)
    }

    /// The innermost.
    fn object(&self) -> Option<u32> {
        Some(self.stack[self.len.checked_sub(1)?].0)
    }

    fn enter(mut self, object: u32, ior: f32) -> Inside {
        if self.len < self.stack.len() {
            self.stack[self.len] = (object, ior);
            self.len += 1;
        }
        self
    }

    fn leave(mut self, object: u32) -> Inside {
        if let Some(i) = (0..self.len).rev().find(|&i| self.stack[i].0 == object) {
            self.stack.copy_within(i + 1..self.len, i);
            self.len -= 1;
        }
        self
    }
}

#[derive(Clone, Copy)]
struct Path {
    /// Share of the pixel's light this ray stands for.
    weight: f32,
    depth: u8,
    /// Has only passed through glass since the camera: what is behind everything is the
    /// picture's background, not the environment.
    straight: bool,
    inside: Inside,
    /// Two numbers in 0..1 for choosing directions.
    turn: (f32, f32),
    /// Roughest surface on the way. A highlight seen in it is spread at least as wide, or
    /// the few rays that find it would leave specks.
    rough: f32,
    /// One of several rays from a rough surface.
    split: bool,
    crossed: Crossed,
    /// Of things that fade together: those this ray sees as if they had not, and those it does
    /// not see. 0: none.
    whole: u32,
    gone: u32,
    /// Sees area lights: comes from a surface too smooth to have their highlights added.
    panels: bool,
    /// The one wavelength it stands for since it went into glass that spreads them. 0: all.
    wave: f32,
}

/// Samples of one pixel, added up.
#[derive(Clone)]
struct Pixel {
    sum: Vec3,
    weight: f32,
    /// Light from under the surface, and the weights it counts with.
    under: Vec3,
    under_weight: Vec3,
    /// How many, and the sum of their brightness on screen and of its square.
    count: f32,
    light: f32,
    square: f32,
    /// Darkest and brightest, as shown on screen.
    least: Vec3,
    most: Vec3,
    /// What the first sample met.
    object: u32,
    /// Its place in the scene, if it blends.
    soft: Option<u32>,
    n: Vec3,
    rough: f32,
}

impl Default for Pixel {
    fn default() -> Pixel {
        Pixel {
            sum: Vec3::ZERO,
            weight: 0.0,
            under: Vec3::ZERO,
            under_weight: Vec3::ZERO,
            count: 0.0,
            light: 0.0,
            square: 0.0,
            least: Vec3::INFINITY,
            most: Vec3::NEG_INFINITY,
            object: 0,
            soft: None,
            n: Vec3::ZERO,
            rough: 0.0,
        }
    }
}

impl Pixel {
    /// Bright samples count for less: a lamp caught by one of a few would leave a speck.
    fn add(&mut self, c: Vec3, tonemap: Tonemap) {
        let k = if self.rough < ROUGH {
            1.0 / (1.0 + c.max_element())
        } else {
            1.0
        };
        self.sum += c * k;
        self.weight += k;
        let shown = Vec3::from_array(c.to_array().map(|v| glow::shown(tonemap, v)));
        let light = shown.element_sum() / 3.0;
        self.count += 1.0;
        self.light += light;
        self.square += light * light;
        self.least = self.least.min(shown);
        self.most = self.most.max(shown);
    }

    fn join(&mut self, b: &Pixel) {
        self.sum += b.sum;
        self.weight += b.weight;
        self.count += b.count;
        self.light += b.light;
        self.square += b.square;
        self.least = self.least.min(b.least);
        self.most = self.most.max(b.most);
    }

    /// How far the average is likely to be off.
    fn error(&self) -> f32 {
        let n = self.count.max(1.0);
        let spread = self.square / n - (self.light / n).powi(2);
        (spread.max(0.0) / n).sqrt()
    }

    fn range(&self) -> f32 {
        (self.most - self.least).max_element()
    }
}

/// Surfaces a ray went through just now, latest first. It goes on from just before the latest,
/// so that it also meets what touches that from behind, like the table a glass stands on, and
/// must not meet again what it has passed, like the wall of a glass around its water.
#[derive(Clone, Copy, Default)]
struct Crossed {
    surfaces: [Option<(u32, bool)>; 4],
    /// They are no further than this from where the ray goes on.
    reach: f32,
}

impl Crossed {
    fn has(&self, surface: (u32, bool)) -> bool {
        self.surfaces.contains(&Some(surface))
    }

    /// With one more, which the ray met `far` from where it went on. The others stay if
    /// that was close to them.
    fn and(self, surface: (u32, bool), far: f32) -> Crossed {
        let [a, b, c, _] = if far < self.reach {
            self.surfaces
        } else {
            [None; 4]
        };
        Crossed {
            surfaces: [Some(surface), a, b, c],
            ..self
        }
    }
}

impl Path {
    fn next(self, weight: f32) -> Path {
        Path {
            weight: self.weight * weight,
            depth: self.depth + 1,
            turn: (
                (self.turn.0 + 0.618_034).fract(),
                (self.turn.1 + 0.414_213_6).fract(),
            ),
            ..self
        }
    }
}

/// A surface a ray met.
#[derive(Clone)]
struct Surface {
    object: u32,
    /// See [`Scene::patch_side`].
    patch: u32,
    pos: Vec3,
    /// Both on the side the ray came from.
    n: Vec3,
    geo: Vec3,
    base: Vec3,
    metallic: f32,
    rough: f32,
    emission: Vec3,
    /// Less than 1 where the floor fades out.
    cover: f32,
    /// Less than 1 where what is behind shows through.
    solid: f32,
    /// Such a thing, though it may be solid here.
    blends: bool,
    /// See [`crate::gi::Source::fade`].
    fade: (u32, f32),
    glass: f32,
    ior: f32,
    dispersion: f32,
    /// What a thin film mirrors from here, and how much of the surface has one.
    film: Option<(Vec3, Vec3, f32)>,
    /// Share of white light mirrored at the very edge: little by hair, which is round.
    edge: f32,
    /// The ray came from outside.
    front: bool,
    thin: bool,
    /// The normal without the bumps of a picture, which lacquer fills.
    even: Vec3,
    coat: f32,
    coat_rough: f32,
    sheen: Vec3,
    sheen_rough: f32,
    /// How far each colour travels below, in metres.
    under: Vec3,
    /// The triangle and where on it.
    at: (u32, f32, f32),
    /// Seen well enough that the light in just this place is worth finding.
    fine: bool,
}

impl Surface {
    /// The lacquer on it by itself.
    fn lacquer(&self) -> Surface {
        Surface {
            n: self.even,
            base: Vec3::ZERO,
            metallic: 0.0,
            edge: 1.0,
            rough: self.coat_rough,
            emission: Vec3::ZERO,
            glass: 0.0,
            film: None,
            coat: 0.0,
            sheen: Vec3::ZERO,
            ..self.clone()
        }
    }

    fn facing(&self) -> Facing {
        (self.f0(), self.edge)
    }

    fn f0(&self) -> Vec3 {
        let bare = bare_f0(self.ior, self.glass, self.base, self.metallic);
        self.film.map_or(bare, |(_, c, share)| bare.lerp(c, share))
    }

    /// Refractive index for the light of a path.
    fn bends(&self, wave: f32) -> f32 {
        if wave == 0.0 || self.dispersion == 0.0 {
            return self.ior;
        }
        crate::film::bends(self.ior, self.dispersion, wave)
    }

    /// Normal of one of the tiny facets a rough surface is made of (GGX).
    fn facet(&self, (x, y): (f32, f32)) -> Vec3 {
        if self.rough < 0.04 {
            return self.n;
        }
        let a = self.rough * self.rough;
        // Without the few facets that lean furthest: too rare to average out, they would
        // leave dots.
        let x = x * 0.98;
        let cos2 = (1.0 - x) / (1.0 + (a * a - 1.0) * x);
        let (t, b) = self.n.any_orthonormal_pair();
        let (s, c) = (y * std::f32::consts::TAU).sin_cos();
        ((t * c + b * s) * (1.0 - cos2).max(0.0).sqrt() + self.n * cos2.sqrt()).normalize()
    }

    /// Mirror `dir` off a facet, or off the smooth surface if that would lead into it.
    fn mirror(&self, dir: Vec3, facet: Vec3) -> Vec3 {
        for n in [facet, self.n] {
            let r = dir - n * (2.0 * dir.dot(n));
            if r.dot(self.geo) > 1e-3 {
                return r.normalize();
            }
        }
        let r = dir - self.n * (2.0 * dir.dot(self.n));
        (r + self.geo * (2e-3 - r.dot(self.geo))).normalize()
    }
}

/// What is mirrored face on, without a film.
fn bare_f0(ior: f32, glass: f32, base: Vec3, metallic: f32) -> Vec3 {
    let r = (ior - 1.0) / (ior + 1.0);
    let dielectric = if glass > 0.0 { r * r } else { 0.04 };
    Vec3::splat(dielectric).lerp(base, metallic)
}

/// What a glass surface does with light.
struct Bend {
    /// The same, in colour.
    shine: Vec3,
    /// Share that is mirrored, off a facet that faces this way.
    f: f32,
    m: Vec3,
    /// Colour and direction of the rest, and what it is inside of then.
    tint: Vec3,
    through: Vec3,
    inside: Inside,
}

/// What a ray meets: a surface, or the light of a lamp and how far away it is, or nothing.
type Met = Result<(crate::bvh::Hit, Surface), Option<(Vec3, f32)>>;

/// What stands before and behind the things in the scene.
#[derive(Clone, Copy, Default)]
pub struct Beyond<'a> {
    pub smoke: Option<&'a crate::volume::Medium>,
    pub heavens: crate::heavens::Heavens,
    /// Lights that stand for flames: in a mirror the flames themselves are seen.
    pub burning: &'a [usize],
}

impl Beyond<'_> {
    /// Whether a lamp is itself seen in what is smooth, so that it needs no highlight. Water
    /// and glass glitter in the moon's light, which is brighter than it looks.
    fn shows(&self, lamp: usize, f0: Vec3) -> bool {
        self.burning.contains(&lamp) || self.heavens.moon == Some(lamp) && f0.max_element() > 0.5
    }
}

/// Everything a ray needs to know.
pub struct Tracer<'a> {
    scene: &'a Scene,
    light: &'a Lighting<'a>,
    around: &'a Around,
    tonemap: Tonemap,
    /// Light that shows as the background, unless that is the sky.
    background: Option<Vec3>,
    /// The floor is not there for eyes that look straight at it.
    bare_floor: bool,
    /// Where the picture is taken from, and 1; the way to the viewer and 0 without perspective.
    eye: glam::Vec4,
    /// Width of a pixel a metre away, and what it is wider everywhere.
    pixel: (f32, f32),
    beyond: Beyond<'a>,
}

impl<'a> Tracer<'a> {
    pub fn scene(&self) -> &'a Scene {
        self.scene
    }

    pub fn new(
        scene: &'a Scene,
        light: &'a Lighting<'a>,
        around: &'a Around,
        tonemap: Tonemap,
        (background, bare_floor): (Option<[f64; 3]>, bool),
        (eye, pixel): (glam::Vec4, (f32, f32)),
        beyond: Beyond<'a>,
    ) -> Tracer<'a> {
        Tracer {
            scene,
            light,
            around,
            tonemap,
            bare_floor,
            eye,
            pixel,
            beyond,
            background: background.map(|b| {
                Vec3::from_array(b.map(|c| {
                    // Just short of white, which stands for any amount of light: tinted glass
                    // in front would be white too.
                    glow::exposed(tonemap, (c as f32).min(0.95))
                }))
            }),
        }
    }

    /// For each of `objects` objects in the picture, in how many pixels of `size` it shows
    /// through glass that is in front of it. A ray per pixel goes straight on through every
    /// glass surface, bent as the picture shows it, to the first one that is solid.
    pub fn behind_glass(
        &self,
        view_proj: DMat4,
        size: [u32; 2],
        shiny: &[(u32, Aabb)],
        objects: usize,
    ) -> Vec<u64> {
        let boxes: Vec<[u32; 4]> = shiny
            .iter()
            .filter_map(|(_, b)| on_screen(&view_proj, size, b))
            .collect();
        let inv = view_proj.inverse();
        let rows = par::map(size[1] as usize, |y| {
            let mut seen = vec![0u64; objects];
            for x in 0..size[0] {
                let inside =
                    |b: &[u32; 4]| x >= b[0] && y as u32 >= b[1] && x < b[2] && (y as u32) < b[3];
                if !boxes.iter().any(inside) {
                    continue;
                }
                let c = DVec3::new(
                    (x as f64 + 0.5) * 2.0 / size[0] as f64 - 1.0,
                    1.0 - (y as f64 + 0.5) * 2.0 / size[1] as f64,
                    0.0,
                );
                let near = inv.project_point3(c);
                let dir = (inv.project_point3(c.with_z(0.999)) - near).normalize();
                for id in self.met(near.as_vec3(), dir.as_vec3()) {
                    if let Some(n) = seen.get_mut((id as usize).wrapping_sub(1)) {
                        *n += 1;
                    }
                }
            }
            seen
        });
        let mut total = vec![0; objects];
        for row in rows {
            for (t, n) in total.iter_mut().zip(row) {
                *t += n;
            }
        }
        total
    }

    /// IDs of the objects a ray meets behind the glass it meets first, each once.
    fn met(&self, mut org: Vec3, mut dir: Vec3) -> Vec<u32> {
        let mut ids: Vec<u32> = Vec::new();
        let mut within = Inside::default();
        for _ in 0..DEPTH {
            let Some(h) = self.scene.trace_seen(org, dir) else {
                break;
            };
            let s = self.surface(&h, org, dir);
            let object = &self.scene.objects[s.object as usize].source.instance;
            let id = object.object_id & 0xffff;
            if !ids.contains(&id) {
                ids.push(id);
            }
            if s.glass <= 0.0 && !s.blends {
                break;
            }
            if s.glass > 0.0 && !s.thin {
                let next = if s.front {
                    within.enter(s.object, s.ior)
                } else {
                    within.leave(s.object)
                };
                let before = if !s.front && within.len == 0 {
                    s.ior
                } else {
                    within.ior()
                };
                let eta = before / next.ior();
                let cos = -s.n.dot(dir);
                let t2 = 1.0 - eta * eta * (1.0 - cos * cos);
                if t2 <= 0.0 {
                    // Mirrored inside; what shows there is not behind the glass.
                    break;
                }
                dir = (dir * eta + s.n * (eta * cos - t2.sqrt())).normalize();
                within = next;
            }
            org = s.pos - s.geo * self.scene.skin(s.pos);
        }
        if ids.is_empty() {
            return ids;
        }
        ids.split_off(1)
    }

    /// Trace a view of `size` pixels. `shiny` lists the objects to do, with their bounds;
    /// `samples` rays spread over each pixel find the surface. `None` if none is in view.
    pub fn image(
        &self,
        view_proj: DMat4,
        size: [u32; 2],
        shiny: &[(u32, Aabb)],
        samples: usize,
    ) -> Option<Image> {
        let boxes: Vec<[u32; 4]> = shiny
            .iter()
            .filter_map(|(_, b)| on_screen(&view_proj, size, b))
            .collect();
        let [x0, y0, x1, y1] = boxes.iter().copied().reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })?;
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let inv = view_proj.inverse();
        // The surface at sample `k` of a pixel: also its object, and the way there.
        // With `soft`, places of that object count where nothing of it is to be seen: they
        // make the soft edge of a picture.
        let first = |i: usize, k: usize, soft: Option<u32>| {
            let (x, y) = (x0 + (i % w) as u32, y0 + (i / w) as u32);
            let (dx, dy) = if k >= samples {
                let (a, b) = lattice(x as usize, y as usize);
                let (c, d) = lattice(k, 0);
                ((a + c).fract(), (b + d).fract())
            } else if samples == 1 {
                (0.5, 0.5)
            } else {
                // A turned square: no two samples share a row or column.
                [
                    (0.375, 0.125),
                    (0.625, 0.875),
                    (0.875, 0.375),
                    (0.125, 0.625),
                ][k % 4]
            };
            let c = DVec3::new(
                (x as f64 + dx as f64) * 2.0 / size[0] as f64 - 1.0,
                1.0 - (y as f64 + dy as f64) * 2.0 / size[1] as f64,
                0.0,
            );
            let near = inv.project_point3(c);
            let dir = (inv.project_point3(c.with_z(0.999)) - near)
                .normalize()
                .as_vec3();
            let near = near.as_vec3();
            let seen = self.scene.trace_seen(near, dir);
            let blank = soft
                .filter(|o| seen.is_none_or(|h| self.scene.index(h.tri) != *o))
                .and_then(|o| {
                    let max = seen.map_or(f32::INFINITY, |h| h.t);
                    self.scene.trace_blank(near, dir, max, o)
                });
            let h = blank.or(seen)?;
            let mut s = self.surface(&h, near, dir);
            let id = self.scene.objects[s.object as usize]
                .source
                .instance
                .object_id;
            if s.glass > 0.0 || s.blends {
                s.under = Vec3::ZERO;
            } else if s.under != Vec3::ZERO {
                // What seeps out changes slowly: like the mirror image in a rough surface.
                (s.n, s.rough) = (s.even, UNDER);
            } else if s.coat > 0.0 {
                s = s.lacquer();
            }
            (id > 0xffff).then_some((s, dir, id & 0xffff))
        };
        // Add samples to a pixel. Those that meet another object than the first did not count.
        let add = |i: usize, at: &mut Pixel, ks: std::ops::Range<usize>, look_only: bool| {
            let turn = lattice(x0 as usize + i % w, y0 as usize + i / w);
            for k in ks {
                let (a, b) = lattice(k, 0);
                let own = ((turn.0 + a).fract(), (turn.1 + b).fract());
                let Some((s, dir, id)) = first(i, k, at.soft) else {
                    continue;
                };
                // What shows through is sharp, however rough the surface.
                let rough = if s.blends { 0.0 } else { s.rough };
                if at.object == 0 {
                    (at.object, at.n, at.rough) = (id, s.n, rough);
                    at.soft = s.blends.then_some(s.object);
                } else if at.object != id {
                    continue;
                }
                if look_only && rough < ROUGH {
                    continue;
                }
                let rays = if rough < ROUGH {
                    1
                } else if s.under != Vec3::ZERO {
                    UNDER_RAYS / if samples == 1 { 4 } else { samples }
                } else {
                    (ROUGH_RAYS / samples / if samples == 1 { 4 } else { 1 }).max(1)
                };
                let mut sum = Vec3::ZERO;
                for r in 0..rays {
                    let path = Path {
                        weight: 1.0,
                        depth: 0,
                        straight: true,
                        inside: Inside::default(),
                        rough,
                        split: rough >= ROUGH,
                        crossed: Crossed::default(),
                        panels: false,
                        wave: 0.0,
                        whole: 0,
                        gone: 0,
                        turn: if rough < ROUGH {
                            own
                        } else {
                            spread(r * samples + k, rays * samples, turn)
                        },
                    };
                    let c = if s.under != Vec3::ZERO {
                        let k = r * samples + k + (i % w) * 5 + (i / w) * 3;
                        let (light, weight) = self.seeping(&s, k, path.turn);
                        at.under += light;
                        at.under_weight += weight;
                        continue;
                    } else if s.blends {
                        self.shade(&s, dir, path)
                    } else if s.glass > 0.0 {
                        self.glass(&s, dir, path)
                    } else {
                        let k = env_brdf(s.facing(), s.rough, s.n.dot(-dir).max(1e-4));
                        self.mirrored(&s, dir, path.next(k.max_element()))
                    };
                    sum += c.min(Vec3::splat(BRIGHTEST)) / rays as f32;
                }
                if s.under == Vec3::ZERO {
                    at.add(sum, self.tonemap);
                }
            }
        };
        // First half of the samples, or every other pixel; then, of what is smooth, only
        // places where the picture changes get the rest, and more where it changes a lot.
        let half = par::map(w * h, |i| {
            let (u, v) = (i % w, i / w);
            let (x, y) = (x0 + u as u32, y0 + v as u32);
            let mut at = Pixel::default();
            if boxes
                .iter()
                .any(|b| x >= b[0] && y >= b[1] && x < b[2] && y < b[3])
            {
                add(
                    i,
                    &mut at,
                    0..samples.div_ceil(2),
                    samples == 1 && (u + v) % 2 == 1,
                );
                if at.rough >= ROUGH {
                    add(i, &mut at, samples.div_ceil(2)..samples, false);
                }
            }
            at
        });
        // Per pixel: light and object, normal, roughness and the weights in that light.
        let mut out = par::map(w * h, |i| {
            let mut at = half[i].clone();
            if at.object == 0 && samples > 1 {
                add(i, &mut at, samples / 2..samples, false);
            }
            if at.object == 0 {
                // The drawn picture is a little wider than its ink. There, too, what shows is
                // the average over the pixel, not what is beside it.
                let (u, v) = (i % w, i / w);
                let rows = v.saturating_sub(2)..(v + 3).min(h);
                let mut near = rows.flat_map(|y| {
                    let row = u.saturating_sub(2)..(u + 3).min(w);
                    row.map(move |x| y * w + x)
                });
                at.soft = near.find_map(|k| half[k].soft);
                if at.soft.is_some() {
                    add(i, &mut at, 0..samples.div_ceil(2), false);
                }
            }
            if at.object == 0 {
                return ([0.0; 4], Vec3::ZERO, 0.0, Vec3::ONE);
            }
            if at.rough < ROUGH {
                let (u, v) = (i % w, i / w);
                let mut near = at.clone();
                let mut alike = 0;
                for (du, dv) in [(0, 1), (2, 1), (1, 0), (1, 2)] {
                    let (u, v) = (u + du, v + dv);
                    if u > 0 && v > 0 && u <= w && v <= h {
                        let b = &half[(v - 1) * w + u - 1];
                        if b.object == at.object && b.n.dot(at.n) > 0.9 {
                            near.join(b);
                            alike += 1;
                        }
                    }
                }
                if alike == 4 && near.range() < CALM {
                    at = near;
                } else {
                    let had = if at.count == 0.0 {
                        0
                    } else {
                        samples.div_ceil(2)
                    };
                    add(i, &mut at, had..samples, false);
                    // High quality has four pixels with one sample each for one in the output.
                    let high = usize::from(samples == 1);
                    let (most, settled) = (MOST[high] * samples / 4, SETTLED[high]);
                    // Of a pixel with one sample, its neighbours tell more than that one.
                    let mut open = if samples > 1 {
                        at.error()
                    } else {
                        near.error()
                    } > settled;
                    let step = samples.max(2);
                    let mut k = samples;
                    while k < most && open {
                        add(i, &mut at, k..k + step, false);
                        k += step;
                        open = at.error() > settled;
                    }
                }
            }
            if at.count == 0.0 && at.under_weight == Vec3::ZERO {
                // No ray found the surface again: its neighbours will do.
                return ([0.0; 4], Vec3::ZERO, 0.0, Vec3::ONE);
            }
            if at.under_weight != Vec3::ZERO {
                let light = at.under.extend(at.object as f32).to_array();
                return (light, at.n, at.rough, at.under_weight);
            }
            (
                (at.sum / at.weight.max(1e-6))
                    .extend(at.object as f32)
                    .to_array(),
                at.n,
                at.rough,
                Vec3::ONE,
            )
        });
        if out.iter().any(|(_, _, rough, _)| *rough >= ROUGH) {
            let blurred = par::map(out.len(), |i| {
                let (c, n, rough, _) = out[i];
                if rough < ROUGH {
                    return c;
                }
                // Neighbours on the same surface: the rougher, the wider they may be apart.
                let reach = match rough {
                    r if r < 0.2 => 1,
                    r if r < 0.3 => 2,
                    // Of one sample each there are four in what is one pixel later.
                    r if r == UNDER && samples == 1 => 8,
                    r if r == UNDER => 5,
                    _ => 3,
                };
                let (x, y) = (i % w, i / w);
                let mut sum = Vec3::ZERO;
                let mut total = Vec3::ZERO;
                for v in y.saturating_sub(reach)..(y + reach + 1).min(h) {
                    for u in x.saturating_sub(reach)..(x + reach + 1).min(w) {
                        let (d, m, _, weight) = &out[v * w + u];
                        if d[3] == c[3] && m.dot(n) > 0.95 {
                            let apart = u.abs_diff(x).max(v.abs_diff(y));
                            let k = 1.0 - apart as f32 / (reach.max(4) + 1) as f32;
                            sum += Vec3::from_slice(d) * k;
                            total += *weight * k;
                        }
                    }
                }
                (sum / total.max(Vec3::splat(1e-12)))
                    .extend(c[3])
                    .to_array()
            });
            for (o, b) in out.iter_mut().zip(blurred) {
                o.0 = b;
            }
        }
        Some(Image {
            at: [x0, y0],
            size: [w as u32, h as u32],
            data: out.into_iter().map(|o| o.0).collect(),
        })
    }

    /// Light that falls on the surface near a point and comes out there, and the weights it
    /// counts with, for one ray through the body that looks for places near.
    fn seeping(&self, s: &Surface, k: usize, (x, y): (f32, f32)) -> (Vec3, Vec3) {
        let (t, b) = s.even.any_orthonormal_pair();
        // Mostly straight down; along the surface for what is round a corner.
        let axes = [(s.even, 0.5), (t, 0.25), (b, 0.25)];
        let [d, u, v] = [[s.even, t, b], [t, b, s.even], [b, s.even, t]][[0, 1, 0, 2][k % 4]];
        let mean = s.under[(k / 4 + k) % 3].max(1e-6) / 2.5;
        let far = s.under.max_element() / 2.5 * 12.0;
        let (long, x) = if x < 0.25 {
            (mean, x * 4.0)
        } else {
            (mean * 3.0, (x - 0.25) / 0.75)
        };
        let r = (-(1.0 - x * 0.98).ln() * long).min(far * 0.99);
        let (sin, cos) = (y * std::f32::consts::TAU).sin_cos();
        let half = (far * far - r * r).sqrt();
        let org = s.pos + (u * cos + v * sin) * r + d * half;
        let (mut light, mut weight) = (Vec3::ZERO, Vec3::ZERO);
        let side = if s.front { 1.0 } else { -1.0 };
        let mut after = 0.0;
        for _ in 0..4 {
            let Some(h) = self.scene.trace_own(org, -d, (after, half * 2.0), s.object) else {
                break;
            };
            after = h.t + self.scene.skin(s.pos);
            let pos = org - d * h.t;
            let geo = self.scene.geometric(h.tri) * side;
            let n = self.scene.smooth(h.tri, h.u, h.v) * side;
            let way = pos - s.pos;
            let seep = |r: f32| Vec3::from_array([0, 1, 2].map(|c| seeps(r, s.under[c])));
            // How likely any of the rays was to come by here.
            let chance: f32 = axes
                .iter()
                .map(|(a, p)| {
                    let r = (way - *a * way.dot(*a)).length();
                    p * geo.dot(*a).abs() * seep(r).element_sum() / 3.0
                })
                .sum();
            let w = seep(way.length()) / chance.max(1e-12);
            weight += w;
            let at = (h.tri, h.u, h.v);
            light += w * self.falling(pos, (n, geo), (at, s.front), y);
        }
        (light, weight)
    }

    /// Light coming out of the surface that went in nearby, divided by pi.
    fn below(&self, s: &Surface, p: Path) -> Vec3 {
        let many = |s: &Surface, n: usize, start: usize, (x, y): (f32, f32)| {
            let (mut light, mut weight) = (Vec3::ZERO, Vec3::ZERO);
            for k in 0..n {
                let f = k as f32;
                let turn = ((x + f * 0.618_034).fract(), (y + f * 0.754_877_7).fract());
                let (l, w) = self.seeping(s, start + k, turn);
                light += l;
                weight += w;
            }
            if weight.min_element() > 0.0 {
                return light / weight;
            }
            // Too thin for any ray to find the surface again: as if it were solid.
            self.falling(s.pos, (s.n, s.geo), (s.at, s.front), x)
        };
        // Blended between close corners it is smooth.
        let far = s.under.max_element();
        if self.scene.object(s.at.0).source.fine && Around::patch_size(self.scene, s.at.0) < far {
            let c = self
                .around
                .between(self.scene, s.at, s.front, s.object + 1, |pos, n| {
                    let here = Surface {
                        pos,
                        n,
                        even: n,
                        geo: n,
                        ..s.clone()
                    };
                    let c = many(&here, SEEPING, 0, (0.5, 0.5));
                    Some(c.extend(0.0).to_array())
                });
            if let Some(c) = c {
                return Vec3::from_slice(&c);
            }
        }
        // Many paths add up in a pixel, but one that matters should not be left to chance.
        let n = if p.split { 2 } else { 8 };
        many(s, n, (p.turn.0 * 12.0) as usize, p.turn)
    }

    /// Light falling on a place, divided by pi. Asked for so often that walls are not looked for.
    fn falling(
        &self,
        pos: Vec3,
        (n, geo): (Vec3, Vec3),
        (at, front): ((u32, f32, f32), bool),
        turn: f32,
    ) -> Vec3 {
        let turn = (turn, (turn * 7.0).fract());
        let mut sum = Vec3::ZERO;
        let sets = self.sets(at.0);
        for i in 0..self.light.lights.len() {
            if !self.light.lights[i].link.on(sets) {
                continue;
            }
            if let Some(l) = self.light.panel(i) {
                if l.reaches(pos, n) {
                    let mut k = l.diffuse(pos, n);
                    if self.light.lights[i].shadows {
                        k *= self.scene.panel_share(l, pos, geo, turn, 1, 1);
                    }
                    sum += k;
                }
                continue;
            }
            let l = self.light.arriving(i, pos, turn);
            let k = n.dot(l.dir);
            if k > 0.0 && geo.dot(l.dir) > 0.0 && l.light != Vec3::ZERO {
                let k = l.light * (k * std::f32::consts::FRAC_1_PI);
                sum += k * self.scene.lit(pos, geo, i, &l, self.light);
            }
        }
        let near = self.around.near(self.scene, self.light, at, front);
        let (bounced, sky) = near.unwrap_or_else(|| self.around.at(None, pos, n));
        sum + self.light.around.light(n, 1.0) * (self.light.env * sky) + bounced
    }

    /// The groups of lights that shine on a triangle's object.
    fn sets(&self, tri: u32) -> u32 {
        self.scene.object(tri).source.instance.sets
    }

    /// The surface a ray meets first, or the light of a lamp it runs into, or nothing.
    fn meet(&self, org: Vec3, dir: Vec3, p: &Path) -> Met {
        // Through clear glass the camera sees no more than without it.
        let hidden = if p.straight {
            crate::gpu::UNSEEN
        } else {
            crate::gpu::UNMIRRORED
        };
        let plain = p.crossed.reach <= 0.0;
        let hit = self.scene.trace_past(org, dir, plain, |h| {
            if self.scene.object(h.tri).hides(hidden) {
                return true;
            }
            if p.gone > 0 && self.scene.object(h.tri).source.fade.0 == p.gone {
                return true;
            }
            h.t < p.crossed.reach
                && p.crossed.has((
                    self.scene.index(h.tri),
                    self.scene.geometric(h.tri).dot(dir) < 0.0,
                ))
        });
        if p.panels && !p.straight {
            let far = hit.as_ref().map_or(f32::INFINITY, |h| h.t);
            let lights = self.light.panels.iter().flatten();
            let met = lights.filter_map(|l| l.hit(org, dir).map(|t| (t, l.light)));
            if let Some((t, c)) = met
                .filter(|(t, _)| *t < far)
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                // Few of the rays from a rough surface would find it.
                let most = if p.rough < ROUGH { BRIGHTEST } else { 2.0 };
                return Err(Some((c.min(Vec3::splat(most)), t)));
            }
        }
        let mut h = hit.ok_or(None)?;
        // A glass on a table: both are at the same place, and rounding would say which is met
        // first. It is always the glass that ends.
        if let Some(own) = p.inside.object().filter(|o| *o != self.scene.index(h.tri)) {
            let skin = self.scene.skin(org + dir * h.t);
            let near = 2.0 * skin / self.scene.geometric(h.tri).dot(dir).abs().max(1e-3);
            let end = self
                .scene
                .trace_own(org, dir, (h.t - near, h.t + near), own);
            let leaves = |e: &crate::bvh::Hit| {
                let out = self.scene.geometric(e.tri).dot(dir) >= 0.0;
                out && !(e.t < p.crossed.reach && p.crossed.has((own, false)))
            };
            h = end.filter(leaves).unwrap_or(h);
        }
        let s = Surface {
            fine: p.weight > 0.1,
            ..self.surface(&h, org, dir)
        };
        Ok((h, s))
    }

    /// Light a ray brings back.
    fn follow(&self, org: Vec3, dir: Vec3, p: Path) -> Vec3 {
        let met = self.meet(org, dir, &p);
        let Some(m) = self.beyond.smoke else {
            return self.brought(org, dir, p, met);
        };
        let far = match &met {
            Ok((h, _)) => h.t,
            Err(lamp) => lamp.map_or(f32::INFINITY, |l| l.1),
        };
        let (light, left) = m.along(org, dir, far, p.rough >= ROUGH);
        if left < 1e-3 {
            return light;
        }
        self.brought(org, dir, p, met) * left + light
    }

    /// The same without smoke on the way.
    fn brought(&self, org: Vec3, dir: Vec3, p: Path, met: Met) -> Vec3 {
        let (h, s) = match met {
            Ok(met) => met,
            Err(Some((light, _))) => return light,
            Err(None) => return self.nothing(org, dir, &p),
        };
        let p = Path {
            crossed: p.crossed.and((s.object, s.front), h.t),
            ..p
        };
        // Out of the bottom of a glass that stands on it the floor is still seen.
        let bare = self.bare_floor && p.straight && p.inside.object().is_none();
        if bare && self.scene.object(h.tri).ground {
            return self.nothing(org, dir, &p);
        }
        let mut c = self.shade(&s, dir, p);
        if let Some(k) = p.inside.object().and_then(|o| {
            let o = &self.scene.objects[o as usize];
            o.source.absorbs
        }) {
            c *= (-k * h.t).exp();
        }
        if self.light.air.is_there() && p.inside.object().is_none() {
            let through = self.light.air.through(org, dir, h.t);
            c = self.air_light(dir).lerp(c, through);
        }
        if let Some(photo) = self.light.around.photo() {
            if self.scene.object(h.tri).ground && self.background.is_none() {
                // The land in the photo with the shadows of the scene on it: `fs_main`.
                let share = c / (photo.open * self.light.env).max(Vec3::splat(1e-6));
                let land = self
                    .light
                    .around
                    .light((s.pos * self.eye.w - self.eye.truncate()).normalize(), 0.0);
                return land * self.light.env * Vec3::ONE.lerp(share, s.cover);
            }
        }
        if s.cover >= 1.0 {
            return c;
        }
        let behind = self.nothing(org, dir, &p);
        if !p.straight {
            return behind.lerp(c, s.cover);
        }
        // The picture fades the floor out after tone mapping: do the same.
        let mix = |a: f32, b: f32| {
            let [a, b] = [a, b].map(|v| glow::shown(self.tonemap, v));
            glow::exposed(self.tonemap, b + (a - b) * s.cover)
        };
        Vec3::from_array([0, 1, 2].map(|k| mix(c[k], behind[k])))
    }

    /// What is seen where there is no surface.
    fn nothing(&self, org: Vec3, dir: Vec3, p: &Path) -> Vec3 {
        if let Some(b) = self.background.filter(|_| p.straight) {
            b
        } else {
            let mut c = self.light.around.light(dir, 0.0) * self.light.env;
            // Rough things show no more than their glow, which the lamps' own light makes.
            if p.rough < 0.1 {
                let px = (0.7 * self.pixel.0).max(2e-4) + p.rough * p.rough;
                let open = self.light.around.open(dir);
                c = self.beyond.heavens.seen(c, dir, px, open, p.straight);
            }
            let through = self.light.air.through(org, dir, f32::INFINITY);
            if through < 1.0 {
                return self.air_light(dir).lerp(c, through);
            }
            c
        }
    }

    fn air_light(&self, dir: Vec3) -> Vec3 {
        self.light.air.light(&self.light.around, dir) * self.light.env
    }

    /// Light from about direction `d` at a surface, without following a ray.
    fn about(&self, s: &Surface, d: Vec3, rough: f32) -> Vec3 {
        let (bounced, sky) = (s.fine && s.glass == 0.0)
            .then(|| self.around.near(self.scene, self.light, s.at, s.front))
            .flatten()
            .unwrap_or_else(|| self.around.at(Some((self.scene, s.patch)), s.pos, s.n));
        self.light.around.light(d, rough) * (self.light.env * sky) + bounced
    }

    fn surface(&self, h: &crate::bvh::Hit, org: Vec3, dir: Vec3) -> Surface {
        let o = self.scene.object(h.tri);
        let i = &o.source.instance;
        let maps = &o.source.maps;
        let uv = self.scene.uv(h.tri, h.u, h.v);
        let geo = self.scene.geometric(h.tri);
        let front = geo.dot(dir) < 0.0;
        let side = if front { 1.0 } else { -1.0 };
        let geo = geo * side;
        let even = self.scene.smooth(h.tri, h.u, h.v) * side;
        let mut n = even;
        // How much of a picture a pixel covers here: of smaller things it sees the mean.
        let share = if !o.pictures {
            0.0
        } else {
            let wide = self.pixel.0 * h.t + self.pixel.1;
            let t = &self.scene.tris[h.tri as usize];
            let [a, b, c] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
                .map(|(u, v)| glam::Vec2::from_array(self.scene.uv(h.tri, u, v)));
            let dense = (b - a).perp_dot(c - a).abs() / t.e1.cross(t.e2).length().max(1e-20);
            // Longer than wide where it is seen from the side.
            let long = 1.0 / geo.dot(dir).abs().max(0.06);
            wide * (dense * long).sqrt()
        };
        let mut bumps = 0.0;
        if let Some(map) = &maps.normal {
            // The frame of `surface` in shader.wgsl, from the triangle's edges.
            let t = &self.scene.tris[h.tri as usize];
            let [a, b, c] = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
                .map(|(u, v)| glam::Vec2::from_array(self.scene.uv(h.tri, u, v)));
            let (d1, d2) = (b - a, c - a);
            let (e1, e2) = (t.e2.cross(n), n.cross(t.e1));
            let turn = t.e1.cross(t.e2).dot(n).signum();
            let (tu, tv) = (
                (e1 * d1.x + e2 * d2.x) * turn,
                (e1 * d1.y + e2 * d2.y) * -turn,
            );
            let long = tu.length_squared().max(tv.length_squared());
            if long > 1e-20 {
                let level = map.level(share);
                let m = map.at(uv, false, level).map(|v| v * 2.0 - 1.0);
                // Ways up that differ within the pixel mirror like a rougher surface (Toksvig).
                let mean = Vec3::new(m[0], m[1], m[2]).length().clamp(0.3, 1.0);
                bumps = 2.0 * (1.0 - mean) / mean * level.min(1.0);
                n = ((tu * m[0] + tv * m[1]) / long.sqrt() + n * m[2]).normalize_or(n);
            }
        }
        // A smoothed normal can face away at an outline.
        let toward = |n: Vec3| {
            let facing = -n.dot(dir);
            if facing < 1e-3 {
                (n - dir * (1e-3 - facing)).normalize()
            } else {
                n
            }
        };
        let (n, even) = (toward(n), toward(even));
        let [coat, coat_rough, sheen_rough] = i.coat();
        let read = |t: &Option<std::sync::Arc<crate::textures::FullTexture>>, srgb| {
            t.as_ref()
                .map_or([1.0; 4], |t| t.at(uv, srgb, t.level(share)))
        };
        let mr = read(&maps.metallic_roughness, false);
        let base = Vec3::from_slice(&i.base_color)
            * self.scene.tint(h.tri, h.u, h.v)
            * Vec3::from_slice(&read(&maps.base, true));
        let metallic = (i.params[0] * mr[2]).clamp(0.0, 1.0);
        let glass = i.transmission();
        let film = i.film().map(|f| {
            // The angle it has in the air; from inside, light may not get out at all.
            let mut cos = -n.dot(dir);
            let mut whole = false;
            if glass > 0.0 && !front && !o.thin {
                let s2 = i.ior * i.ior * (1.0 - cos * cos);
                whole = s2 >= 1.0;
                cos = (1.0 - s2).max(0.0).sqrt();
            }
            let f0 = bare_f0(i.ior, glass, base, metallic);
            let c = if whole {
                Vec3::ONE
            } else {
                f.seen(even * side, f0, cos)
            };
            (c, crate::film::facing(c, cos), f.share)
        });
        Surface {
            object: self.scene.index(h.tri),
            patch: self.scene.patch_side(h, front),
            pos: org + dir * h.t,
            n,
            geo,
            base,
            metallic,
            edge: i.edge(),
            rough: {
                let r = i.params[1] * mr[1] * read(&maps.roughness, false)[0];
                (r.powi(4) + bumps).sqrt().sqrt().clamp(0.03, 1.0)
            },
            emission: Vec3::from_slice(&i.shines()) * Vec3::from_slice(&read(&maps.emissive, true)),
            cover: self.scene.cover(h.tri, h.u, h.v),
            solid: if o.blends {
                (i.base_color[3] * read(&maps.base, true)[3]).clamp(0.0, 1.0)
            } else {
                1.0
            },
            blends: o.blends,
            fade: o.source.fade,
            glass,
            ior: i.ior,
            dispersion: if o.thin { 0.0 } else { i.dispersion() },
            film,
            front,
            thin: o.thin,
            even,
            coat,
            coat_rough: coat_rough.max(0.03),
            sheen: Vec3::from_array(i.sheen()),
            sheen_rough,
            under: Vec3::from_array(i.under()),
            at: (h.tri, h.u, h.v),
            fine: false,
        }
    }

    /// Average over several rays where a rough surface is seen in or through another one.
    fn spread(&self, s: &Surface, p: Path, f: impl Fn(Path) -> Vec3) -> Vec3 {
        let p = Path {
            rough: p.rough.max(s.rough),
            ..p
        };
        if s.rough < ROUGH || p.split {
            return f(p);
        }
        let n = (p.weight * SPLIT_RAYS).ceil().max(1.0);
        let ray = |k: usize| {
            f(Path {
                weight: p.weight / n,
                split: true,
                turn: spread(k, n as usize, p.turn),
                ..p
            })
        };
        (0..n as usize).map(ray).sum::<Vec3>() / n
    }

    /// Light from the mirrored direction.
    fn mirrored(&self, s: &Surface, dir: Vec3, p: Path) -> Vec3 {
        let r = s.mirror(dir, s.facet(p.turn));
        let org = s.pos + s.geo * self.scene.skin(s.pos);
        let p = Path {
            straight: false,
            panels: s.rough < if p.depth == 1 { SHARP } else { ROUGH },
            crossed: Crossed::default(),
            ..p
        };
        self.follow(org, r, p)
    }

    /// Where light goes at a glass surface.
    fn bend(&self, s: &Surface, dir: Vec3, p: &Path) -> Bend {
        let ior = s.bends(p.wave);
        let (before, after, inside) = if s.thin {
            (1.0, ior, p.inside)
        } else if s.front {
            let inside = p.inside.enter(s.object, ior);
            (p.inside.ior(), ior, inside)
        } else {
            let inside = p.inside.leave(s.object);
            // The camera may be inside the glass, which no surface told us.
            let before = if p.inside.len == 0 {
                ior
            } else {
                p.inside.ior()
            };
            (before, inside.ior(), inside)
        };
        let m = s.facet(p.turn);
        let m = if m.dot(dir) < 0.0 { m } else { s.n };
        let cos = -m.dot(dir);
        let eta = before / after;
        let mut shine = Vec3::splat(fresnel(cos, eta));
        if let Some((c, _, share)) = s.film {
            shine = shine.lerp(c, share);
        }
        let mut tint = s.base;
        let through = if s.thin {
            // Both faces of the sheet, and all the reflections between them.
            shine = 2.0 * shine / (Vec3::ONE + shine);
            if s.rough < 0.04 {
                dir
            } else {
                // Spread as wide as a mirrored ray.
                let r = s.mirror(dir, m);
                r - s.n * (2.0 * r.dot(s.n))
            }
        } else {
            tint = tint.powf(0.5);
            let t2 = (1.0 - eta * eta * (1.0 - cos * cos)).max(0.0);
            dir * eta + m * (eta * cos - t2.sqrt())
        };
        let over = (through.dot(s.geo) + 2e-3).max(0.0);
        let through = if through.dot(s.geo) > -1e-3 {
            through - s.geo * over
        } else {
            through
        };
        Bend {
            f: shine.max_element(),
            shine,
            m,
            tint,
            through: through.normalize(),
            inside,
        }
    }

    /// From where a ray that goes through a surface in direction `t` goes on, and as what.
    fn across(&self, s: &Surface, t: Vec3, mut p: Path) -> (Vec3, Path) {
        let skin = self.scene.skin(s.pos);
        if p.crossed.surfaces[0].is_none() {
            p.crossed.surfaces[0] = Some((s.object, s.front));
        }
        p.crossed.reach = 4.0 * skin / (-t.dot(s.geo)).max(1e-3);
        (s.pos + s.geo * skin, p)
    }

    /// Everything seen in and through glass, except the lamps' highlights and what its own
    /// solid part scatters.
    fn glass(&self, s: &Surface, dir: Vec3, p: Path) -> Vec3 {
        if s.dispersion > 0.0 && p.wave == 0.0 && s.front {
            // A few colours, others in every sample of a pixel.
            let n = if p.weight > 0.1 { HUES } else { 1 };
            let ray = |k: usize| {
                let x = (k as f32 + p.turn.0) / n as f32;
                let (c, wave) = crate::film::hue(x);
                let q = Path {
                    wave,
                    weight: p.weight / n as f32,
                    turn: ((p.turn.0 + k as f32 * 0.618_034).fract(), p.turn.1),
                    ..p
                };
                c * self.glass(s, dir, q)
            };
            return (0..n).map(ray).sum::<Vec3>() / n as f32;
        }
        let Bend {
            f,
            shine,
            m,
            tint,
            through,
            inside,
        } = self.bend(s, dir, &p);
        let mut sum = Vec3::ZERO;
        let q = p.next(f);
        if q.weight > FAINT && q.depth < DEPTH {
            sum += shine * self.mirrored(s, dir, q);
        } else {
            sum += shine * self.about(s, dir - m * (2.0 * dir.dot(m)), s.rough);
        }
        let k = tint * (Vec3::ONE - shine) * s.glass;
        let q = Path {
            inside,
            ..p.next(k.max_element())
        };
        if q.weight > FAINT && q.depth < DEPTH {
            let (org, q) = self.across(s, through, q);
            sum += k * self.follow(org, through, q);
        }
        sum
    }

    /// A surface with a sheen.
    fn cloth(&self, s: &Surface, dir: Vec3, p: Path) -> Vec3 {
        let (n, v) = (s.n, -dir);
        let n_dot_v = n.dot(v).clamp(1e-4, 1.0);
        let e = sheen_share(s.sheen_rough, n_dot_v);
        let mut light = self.about(s, n, 1.0) * e;
        let sets = self.sets(s.at.0);
        for i in 0..self.light.lights.len() {
            if !self.light.lights[i].link.on(sets) {
                continue;
            }
            if let Some(l) = self.light.panel(i) {
                if l.reaches(s.pos, n) {
                    let share = if self.light.lights[i].shadows {
                        self.scene.panel_share(l, s.pos, s.geo, p.turn, 1, 1)
                    } else {
                        Vec3::ONE
                    };
                    light += l.diffuse(s.pos, n) * share * e;
                }
                continue;
            }
            let l = self.light.arriving(i, s.pos, p.turn);
            let n_dot_l = n.dot(l.dir);
            if n_dot_l > 0.0 && s.geo.dot(l.dir) > 0.0 && l.light != Vec3::ZERO {
                let h = (l.dir + v).normalize();
                let k = sheen_light(s.sheen_rough, n.dot(h).clamp(0.0, 1.0), n_dot_l, n_dot_v);
                let lit = self.scene.lit(s.pos, s.geo, i, &l, self.light);
                light += l.light * lit * (n_dot_l * k);
            }
        }
        let bare = Surface {
            sheen: Vec3::ZERO,
            ..s.clone()
        };
        s.sheen * light + self.shade(&bare, dir, p) * (1.0 - s.sheen.max_element() * e)
    }

    /// What shows straight through a surface.
    fn beyond(&self, s: &Surface, dir: Vec3, p: Path) -> Vec3 {
        if p.weight <= FAINT || p.depth >= DEPTH {
            return Vec3::ZERO;
        }
        let (org, p) = self.across(s, dir, p);
        self.follow(org, dir, p)
    }

    /// Light a surface sends back along `dir`: `shade` in shader.wgsl.
    fn shade(&self, s: &Surface, dir: Vec3, p: Path) -> Vec3 {
        let (with, left) = s.fade;
        if with > 0 && with != p.whole {
            let here = Path {
                weight: p.weight * left,
                whole: with,
                ..p
            };
            let on = Path {
                turn: p.turn,
                gone: with,
                ..p.next(1.0 - left)
            };
            return self.shade(s, dir, here) * left + self.beyond(s, dir, on) * (1.0 - left);
        }
        if s.solid < 1.0 {
            let whole = Surface {
                solid: 1.0,
                ..s.clone()
            };
            let here = Path {
                weight: p.weight * s.solid,
                ..p
            };
            let on = Path {
                turn: p.turn,
                ..p.next(1.0 - s.solid)
            };
            return self.shade(&whole, dir, here) * s.solid
                + self.beyond(s, dir, on) * (1.0 - s.solid);
        }
        if s.coat > 0.0 {
            let f = s.coat * (0.04 + 0.96 * (1.0 + s.even.dot(dir)).clamp(0.0, 1.0).powi(5));
            let bare = Surface {
                coat: 0.0,
                ..s.clone()
            };
            let top = self.shade(&s.lacquer(), dir, p.next(f));
            return self.shade(&bare, dir, p) * (1.0 - f) + top * s.coat;
        }
        let (n, v) = (s.n, -dir);
        let n_dot_v = n.dot(v).max(1e-4);
        if s.sheen != Vec3::ZERO {
            return self.cloth(s, dir, p);
        }
        let f0 = s.f0();
        let mut diffuse = s.base * ((1.0 - s.metallic) * (1.0 - s.glass));
        let mut c = s.emission;
        if s.fine && s.under != Vec3::ZERO {
            c += diffuse * (Vec3::ONE - f0) * self.below(s, p);
            diffuse = Vec3::ZERO;
        }
        if s.glass > 0.0 {
            c += self.spread(s, p, |p| self.glass(s, dir, p));
            if s.glass > 0.99 {
                return c;
            }
        }
        let mirror = env_brdf(s.facing(), s.rough, n_dot_v);
        let next = p.next(mirror.max_element());
        let followed = s.glass == 0.0
            && prep::is_shiny(s.metallic, s.rough)
            && next.weight > 0.03
            && next.depth < DEPTH;
        // The few rays from a rough surface hit or miss another one's highlight.
        let most = if p.rough < ROUGH { BRIGHTEST } else { 2.0 };
        let a2 = s.rough.max(p.rough).powi(4);
        let sets = self.sets(s.at.0);
        for i in 0..self.light.lights.len() {
            if !self.light.lights[i].link.on(sets) {
                continue;
            }
            if let Some(l) = self.light.panel(i) {
                if !l.reaches(s.pos, n) {
                    continue;
                }
                let rough = s.rough.max(p.rough);
                let (shine, f) = l.mirrored(s.pos, n, v, rough, f0);
                let mut k = (Vec3::ONE - f) * diffuse * l.diffuse(s.pos, n);
                if s.rough >= ROUGH || !(followed || s.glass > 0.0) {
                    k += shine.min(Vec3::splat(most));
                }
                if self.light.lights[i].shadows {
                    // As many rays as this light's part in the pixel is worth. Not too few for
                    // dark places seen in a mirror: noise shows there as well.
                    let part = (k.max_element() * p.weight).min(1.0).sqrt();
                    let (least, most) = match p.split {
                        true => (1.0, 1.0),
                        // Seen in glass, many paths add up.
                        false if p.weight < 0.2 || p.depth > 1 => (1.0, PANEL_RAYS),
                        false => (PANEL_RAYS_DARK, PANEL_RAYS),
                    };
                    let rays = (most * part).ceil().max(least) as usize;
                    let many = if rays > 1 { rays * 2 } else { 1 };
                    k *= self.scene.panel_share(l, s.pos, s.geo, p.turn, rays, many);
                }
                c += k;
                continue;
            }
            let l = self.light.arriving(i, s.pos, p.turn);
            let n_dot_l = n.dot(l.dir);
            if n_dot_l <= 0.0 || l.light == Vec3::ZERO || s.geo.dot(l.dir) <= 0.0 {
                continue;
            }
            // In what is smooth, a bulb shows as one light, not as the place asked for its shadow.
            let smooth = s.rough.max(p.rough) < ROUGH;
            let to = if smooth {
                self.light.arriving(i, s.pos, (0.0, 0.0)).dir
            } else {
                l.dir
            };
            let h = (to + v).normalize_or(n);
            let dd = n.dot(h).max(0.0).powi(2) * (a2 - 1.0) + 1.0;
            let d = a2 / (std::f32::consts::PI * dd * dd);
            let vis = 0.5
                / (n_dot_l * (n_dot_v * n_dot_v * (1.0 - a2) + a2).sqrt()
                    + n_dot_v * (n_dot_l * n_dot_l * (1.0 - a2) + a2).sqrt());
            let f = paths::schlick(s.facing(), v.dot(h));
            let k = l.light * n_dot_l;
            let mut shine = (f * (d * vis) * k).min(Vec3::splat(most));
            if smooth && self.beyond.shows(i, f0) {
                shine = Vec3::ZERO;
            }
            let k = (Vec3::ONE - f) * diffuse * std::f32::consts::FRAC_1_PI * k + shine;
            c += k * self.scene.lit(s.pos, s.geo, i, &l, self.light);
        }
        c += diffuse * self.about(s, n, 1.0);
        if s.glass > 0.0 {
            return c;
        }
        let around = if followed {
            self.spread(s, next, |q| self.mirrored(s, dir, q))
        } else {
            self.about(s, dir - n * (2.0 * dir.dot(n)), s.rough)
        };
        c + mirror * around
    }
}

/// The rectangle of pixels (left, top, right, bottom) that can show a box. `None` if none can.
fn on_screen(view_proj: &DMat4, [w, h]: [u32; 2], b: &Aabb) -> Option<[u32; 4]> {
    let (mut lo, mut hi) = (glam::DVec2::INFINITY, glam::DVec2::NEG_INFINITY);
    let mut behind = 0;
    for k in 0..8 {
        let pick = |bit: usize| if k >> bit & 1 == 0 { b.min } else { b.max };
        let c = *view_proj * DVec3::new(pick(0).x, pick(1).y, pick(2).z).extend(1.0);
        if c.w <= 1e-9 || c.z < 0.0 {
            behind += 1;
            continue;
        }
        let p = glam::DVec2::new(
            (c.x / c.w + 1.0) * 0.5 * w as f64,
            (1.0 - c.y / c.w) * 0.5 * h as f64,
        );
        lo = lo.min(p);
        hi = hi.max(p);
    }
    if behind == 8 {
        return None;
    }
    if behind > 0 {
        return Some([0, 0, w, h]);
    }
    let edge = |v: f64, n: u32| v.clamp(0.0, n as f64) as u32;
    let r = [
        edge(lo.x - 2.0, w),
        edge(lo.y - 2.0, h),
        edge(hi.x + 3.0, w),
        edge(hi.y + 3.0, h),
    ];
    (r[0] < r[2] && r[1] < r[3]).then_some(r)
}

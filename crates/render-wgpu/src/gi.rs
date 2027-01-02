//! Bounced light, traced on the CPU through the whole scene.
//!
//! The rasteriser knows only what each lamp hits directly. This module finds the light that
//! arrives after bouncing off other surfaces, on screen or not, with shadows, and how much of
//! the surrounding environment each point can see. It works in four steps:
//!
//! 1. **Scene.** Every drawn triangle goes into a [`Bvh`] and is divided into patches.
//! 2. **Gather points.** For each view, one ray per 2x2 output pixels finds the visible
//!    surface. Indirect light changes slowly, so hemispheres of rays are cast only from a
//!    sparse subset of those points: close together near corners and contacts, far apart on
//!    open surfaces (irradiance caching, Ward 1988). A ray remembers which patch it hit.
//! 3. **Solve.** Patches that were hit get their direct light, with one shadow ray per lamp.
//!    Light between patches is then found by iterating over coarse cells of nearby patches
//!    that face the same way and see each other, which gives all further bounces. Small, very bright patches
//!    (bulbs, flames, the inside of a lamp shade) would be hit by a few rays only and show as
//!    blotches, so what they send beyond an ordinary level is taken out and sampled
//!    directly, like lamps.
//! 4. **Interpolate.** Each view gets a small image of bounced radiance and sky visibility,
//!    with the position and normal it belongs to. The shader reads it with weights that
//!    respect edges, and uses it in place of the unshadowed ambient light.
//!
//! Clear glass is left out of all this: light passes straight through it, only the lamps'
//! light takes on its colour. What is seen in it is the work of `shine.rs`, which shares the
//! scene and the solved light.
//!
//! Everything is deterministic: the same scene gives the same image.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use engine3d_geometry::DrawMesh;
use glam::{DMat4, DVec3, Mat3, Mat4, Vec3};

use crate::area::Panel;
use crate::bvh::{Bvh, Grove, Tri};
use crate::gpu::Instance;
use crate::par;
use crate::prep::{LightKind, RenderLight};
use crate::sky;
use crate::textures::{FullTexture, SmallTexture};

/// Output pixels per texel of a view's image, along each side.
pub const TEXEL: u32 = 1;
/// Rays per gather point (a square number: they are stratified).
const RAYS: usize = 196;
/// The same where paths carry the light to what is seen: only to know which places matter.
const PATH_RAYS: usize = 25;
/// More of them for each part of the hemisphere beside one where the sky is seen, if it is seen
/// in less than this share of all: a window is found by a few rays only.
const WINDOW_RAYS: usize = 12;
const WINDOW: f32 = 0.3;
/// Metres across from which on glass is taken for a window, which keeps some light from a room.
const PANE: f32 = 0.4;
/// Rays per coarse cell, for the second and later bounces.
const CELL_RAYS: usize = 64;
/// The same where paths carry the light most of the way.
const PATH_CELL_RAYS: usize = 16;
/// Patches a coarse cell casts its rays from.
const CELL_POINTS: usize = 8;
/// Bounces between coarse cells.
const BOUNCES: usize = 8;
/// Patches the scene is divided into, besides one for each triangle.
const PATCHES: f32 = 40_000.0;
/// Points standing in for the brightest patches, and shadow rays a gather point sends to
/// those that matter most to it.
const BRIGHT_POINTS: usize = 256;
const BRIGHT_RAYS: usize = 36;
/// Places looked at to tell which of the bright patches matter.
const WATCHING: usize = 256;
/// ... and where most bright points are hidden, as in a lantern seen through its holes.
const BRIGHT_RAYS_HIDDEN: usize = 400;
const PATH_BRIGHT_RAYS_HIDDEN: usize = 48;
/// Coarse cells there can be in one place, with walls between them.
const ROOMS: usize = 32;
/// The same where paths carry the light most of the way.
const PATH_ROOMS: usize = 8;
/// Rays from a corner of a patch for the light in just that place.
const CORNER_RAYS: usize = 144;
/// Locks the corners known so far are shared among.
const SHELVES: usize = 256;
/// Triangles beyond this are too many to trace for reflections alone.
pub const MAX_TRIANGLES: usize = 3_000_000;
/// ... and for bounced light, which is asked for and takes its time.
pub const MAX_BOUNCED: usize = 8_000_000;
/// The same for pictures traced as a whole, which take their time.
pub const MOST_TRIANGLES: usize = 12_000_000;

/// A ray that left the scene, or one that started below the surface.
const MISS: u32 = u32::MAX;

/// What one drawn instance adds to the scene.
pub struct Source {
    pub mesh: Arc<DrawMesh>,
    pub instance: Instance,
    /// Joint palette in mesh space and, per draw vertex, joints and weights.
    pub skin: Option<(Vec<Mat4>, Vec<crate::gpu::SkinVertex>)>,
    /// Where its pictures lie, if not as the mesh says (`Place::matrix`).
    pub place: Option<[f32; 6]>,
    pub base_texture: Option<Arc<SmallTexture>>,
    pub emissive_texture: Option<Arc<SmallTexture>>,
    pub maps: Maps,
    /// Glass: what it takes from each colour per metre, as the exponent of e.
    pub absorbs: Option<Vec3>,
    /// What it fades together with (0: nothing), and how solid all of that still is.
    pub fade: (u32, f32),
    /// Seen in a mirror or through glass, it is worth finding the light at its very corners:
    /// not for the thousand leaves of a tree.
    pub fine: bool,
}

impl Source {
    fn normal_matrix(&self) -> Mat3 {
        Mat3::from_cols_array_2d(&self.instance.normal.map(|n| [n[0], n[1], n[2]]))
    }

    /// Corners in the world, and the normals there if joints bend it.
    fn placed(&self) -> (Vec<Vec3>, Option<Vec<Vec3>>) {
        let model = Mat4::from_cols_array_2d(&self.instance.model);
        let mesh = &self.mesh;
        let Some((palette, verts)) = &self.skin else {
            let at = |p: &[f32; 3]| model.transform_point3(Vec3::from_array(*p));
            return (mesh.positions.iter().map(at).collect(), None);
        };
        let normal_matrix = self.normal_matrix();
        let blend: Vec<Mat4> = verts
            .iter()
            .map(|v| {
                (0..4).fold(Mat4::ZERO, |m, k| {
                    m + palette[v.joints[k] as usize] * v.weights[k]
                })
            })
            .collect();
        let normals = blend.iter().zip(&mesh.normals).map(|(m, n)| {
            (normal_matrix * m.transform_vector3(Vec3::from_array(*n))).normalize_or_zero()
        });
        let points = blend
            .iter()
            .zip(&mesh.positions)
            .map(|(m, p)| model.transform_point3(m.transform_point3(Vec3::from_array(*p))));
        (points.collect(), Some(normals.collect()))
    }
}

/// Triangles and the trees that find them, kept from one picture to the next: most often
/// nothing or little has moved.
#[derive(Clone)]
pub struct Tree {
    tris: Arc<Vec<Tri>>,
    grove: Arc<Grove>,
    /// Which triangles are not in a mesh that has a tree of its own, as runs.
    loose: Vec<(u32, u32)>,
    /// Meshes with trees of their own, by where they lie.
    meshes: HashMap<usize, (Arc<DrawMesh>, Arc<Bvh>)>,
}

/// A mesh in a place: the number of its first triangle, and the box around it.
struct Stand {
    mesh: Arc<DrawMesh>,
    first: u32,
    model: Mat4,
    bounds: (Vec3, Vec3),
    /// Bent by joints, or its place cannot be undone: no tree but its own fits it.
    own: bool,
}

/// A mesh gets a tree of its own when it stands in so many places at least, and this many
/// triangles at least are saved.
const COPIES: usize = 4;
const SAVED: usize = 50_000;

impl Tree {
    fn new(tris: Vec<Tri>, stands: &[Stand], old: Option<Tree>) -> Tree {
        if let Some(old) = &old {
            if *old.tris == tris {
                return old.clone();
            }
        }
        let mut places: HashMap<usize, usize> = HashMap::new();
        for s in stands.iter().filter(|s| !s.own) {
            *places.entry(Arc::as_ptr(&s.mesh) as usize).or_default() += 1;
        }
        let shared = |s: &Stand| {
            let n = places
                .get(&(Arc::as_ptr(&s.mesh) as usize))
                .copied()
                .unwrap_or(0);
            !s.own && n >= COPIES && (n - 1) * (s.mesh.indices.len() / 3) >= SAVED
        };
        let mut loose: Vec<(u32, u32)> = Vec::new();
        let mut meshes = HashMap::new();
        let mut copies = Vec::new();
        for (i, s) in stands.iter().enumerate() {
            let end = stands.get(i + 1).map_or(tris.len() as u32, |n| n.first);
            if !shared(s) {
                match loose.last_mut().filter(|l| l.1 == s.first) {
                    Some(l) => l.1 = end,
                    None => loose.push((s.first, end)),
                }
                continue;
            }
            let which = Arc::as_ptr(&s.mesh) as usize;
            let known = || old.as_ref()?.meshes.get(&which).cloned();
            let (_, tree) = meshes.entry(which).or_insert_with(|| {
                known().unwrap_or_else(|| {
                    let at = |i: u32| Vec3::from_array(s.mesh.positions[i as usize]);
                    let own: Vec<Tri> = (s.mesh.indices.chunks_exact(3))
                        .map(|t| Tri::new(at(t[0]), at(t[1]), at(t[2])))
                        .collect();
                    (s.mesh.clone(), Arc::new(Bvh::new(&own)))
                })
            });
            copies.push(crate::bvh::Copy {
                tree: tree.clone(),
                into: glam::Affine3A::from_mat4(s.model).inverse(),
                first: s.first,
                what: i as u32,
                min: s.bounds.0,
                max: s.bounds.1,
            });
        }
        let all = || loose.iter().flat_map(|l| l.0..l.1);
        let same = old.filter(|o| o.loose == loose && o.tris.len() == tris.len());
        let kept = same.and_then(|old| {
            let moved = all().filter(|&i| old.tris[i as usize] != tris[i as usize]);
            let moved = moved.count();
            if moved == 0 {
                return Some(old.grove.loose.clone());
            }
            if moved > all().count() / 8 {
                return None;
            }
            // Nobody else has it any more: changed where it is.
            let grove = Arc::try_unwrap(old.grove).ok()?;
            let tree = Arc::try_unwrap(grove.loose).ok()?;
            tree.moved(&tris).map(Arc::new)
        });
        let own = kept.unwrap_or_else(|| Arc::new(Bvh::of(&tris, all())));
        Tree {
            grove: Arc::new(Grove::new(own, copies)),
            tris: Arc::new(tris),
            loose,
            meshes,
        }
    }
}

/// The textures of a material, for surfaces seen in reflections and glass.
#[derive(Default)]
pub struct Maps {
    pub base: Option<Arc<FullTexture>>,
    pub normal: Option<Arc<FullTexture>>,
    pub roughness: Option<Arc<FullTexture>>,
    pub metallic_roughness: Option<Arc<FullTexture>>,
    pub emissive: Option<Arc<FullTexture>>,
}

impl Maps {
    fn any(&self) -> bool {
        self.base.is_some()
            || self.normal.is_some()
            || self.roughness.is_some()
            || self.metallic_roughness.is_some()
            || self.emissive.is_some()
    }
}

pub struct Object {
    pub source: Source,
    /// World normals of a skinned object's vertices.
    normals: Option<Vec<Vec3>>,
    normal_matrix: Mat3,
    first_tri: u32,
    /// Fades out towards its edge (the floor).
    pub ground: bool,
    /// Has holes: alpha below this lets light through.
    cutoff: Option<f32>,
    /// Glass, or blends: lets light through.
    pub clear: bool,
    /// Its alpha says how solid it is.
    pub blends: bool,
    /// Not closed: glass of this shape is a thin sheet without an inside.
    pub thin: bool,
    /// Hair, grass or leaves: light finds its way between them, so they are no wall.
    loose: bool,
    /// Has pictures, which are looked at where a ray meets it.
    pub pictures: bool,
    bounds: (Vec3, Vec3),
}

/// Whether a mesh is a crowd of small open pieces: narrow ones, or with holes in them (`cut`).
/// Going by its first triangles.
fn is_loose(mesh: &DrawMesh, cut: bool) -> bool {
    const LOOK: usize = 3000;
    let tris = || mesh.indices.chunks_exact(3).take(LOOK);
    let count = tris().len();
    if count < 256 {
        return false;
    }
    let mut ids: HashMap<[u32; 3], usize> = HashMap::new();
    let mut up: Vec<usize> = Vec::new();
    let mut edges: HashMap<(usize, usize), u32> = HashMap::new();
    fn top(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut narrow = 0;
    for t in tris() {
        let p = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
        let of = p.map(|p| {
            let next = up.len();
            let id = *ids.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(next);
            if id == next {
                up.push(next);
            }
            id
        });
        for (a, b) in [(of[0], of[1]), (of[1], of[2]), (of[2], of[0])] {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            let (a, b) = (top(&mut up, a), top(&mut up, b));
            up[a] = b;
        }
        let [a, b, c] = p.map(Vec3::from_array);
        let long = [b - a, c - b, a - c].map(|e| e.length_squared());
        let long = long.into_iter().fold(0.0, f32::max);
        narrow += usize::from((b - a).cross(c - a).length() < 0.2 * long);
    }
    let pieces = (0..up.len()).filter(|&i| up[i] == i).count();
    let open = edges.values().filter(|n| **n == 1).count();
    pieces * 64 > count && open * 4 > count && (cut || narrow * 4 > count * 3)
}

/// Whether every edge of a mesh joins two triangles, going by where the corners are.
fn is_closed(mesh: &DrawMesh) -> bool {
    let mut ids: HashMap<[u32; 3], u32> = HashMap::new();
    let corner: Vec<u32> = mesh
        .positions
        .iter()
        .map(|p| {
            let next = ids.len() as u32;
            // Adding zero turns -0 into 0.
            *ids.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(next)
        })
        .collect();
    // Each edge once in both directions.
    let mut open: HashMap<(u32, u32), i32> = HashMap::new();
    for t in mesh.indices.chunks_exact(3) {
        let t = [0, 1, 2].map(|k| corner[t[k] as usize]);
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if a != b {
                *open.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
    }
    open.values().all(|&n| n == 0)
}

/// Lights and environment, as the shader sees them.
pub struct Lighting<'a> {
    pub lights: &'a [RenderLight],
    pub exposure: f64,
    /// Factor for the light from around, and what is there.
    pub env: f32,
    pub around: sky::Around<'a>,
    /// What far things pale into, for what is seen by mirrors and through glass.
    pub air: crate::haze::Air,
    /// Per light: shadow rays stop this far from a point light, like its shadow map's near plane.
    pub near: &'a [f32],
    /// Per light: the rectangle of an area light.
    pub panels: &'a [Option<Panel>],
    /// The ways in which lamps send their light out.
    pub shapes: &'a [std::sync::Arc<engine3d_scene::lamp::Shape>],
    /// Shadows of clouds.
    pub clouds: Option<&'a crate::clouds::Shade>,
}

/// Rays to each lamp for the shadows of glass, per texel.
const GLASS_RAYS: usize = 6;
/// Rays to each area light per texel along each side, and more where some are blocked.
const PANEL_RAYS: usize = 2;
const PANEL_RAYS_EDGE: usize = 5;
/// The same from a patch that only passes light on.
const PATCH_RAYS: usize = 2;

/// A lamp's light at a point.
pub struct Arriving {
    /// Towards the lamp.
    pub dir: Vec3,
    /// Irradiance of a surface facing the lamp, exposure applied.
    pub light: Vec3,
    /// How far shadow rays go.
    pub max: f32,
}

impl Object {
    /// Whether it is hidden from these ([`crate::gpu::UNSEEN`] and so on).
    pub fn hides(&self, from: u32) -> bool {
        self.source.instance.sets & from != 0
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.bounds
    }
}

impl Lighting<'_> {
    pub fn panel(&self, i: usize) -> Option<&Panel> {
        self.panels.get(i)?.as_ref()
    }

    /// Area lights whose shadows are traced, in the order of [`Image::panels`].
    fn shadowing(&self) -> impl Iterator<Item = &Panel> {
        (0..self.lights.len())
            .filter(|&i| self.lights[i].shadows)
            .filter_map(|i| self.panel(i))
    }

    /// Light from lamp `i`, other than an area light. `at` picks a place on the lamp: (0, 0) is its middle.
    pub fn arriving(&self, i: usize, pos: Vec3, at: (f32, f32)) -> Arriving {
        let light = &self.lights[i];
        // A disc about the direction `d`, for lamps with a size.
        let spread = |d: Vec3, radius: f32| {
            if at.0 * radius == 0.0 {
                return Vec3::ZERO;
            }
            let (t, b) = d.any_orthonormal_pair();
            let (s, c) = (at.1 * std::f32::consts::TAU).sin_cos();
            (t * c + b * s) * (at.0.sqrt() * radius)
        };
        let (dir, max, mut k) = match light.kind {
            LightKind::Directional(d) => {
                let d = -d.as_vec3();
                let k = self
                    .clouds
                    .filter(|c| c.light == i)
                    .map_or(1.0, |c| c.at(pos));
                (
                    (d + spread(d, self.around.sun_width())).normalize(),
                    f32::INFINITY,
                    k,
                )
            }
            LightKind::Point(p) | LightKind::Spot { pos: p, .. } => {
                let near = self.near.get(i).copied().unwrap_or(1e-3);
                let to = p.as_vec3() - pos;
                let d2 = to.length_squared().max(1e-6);
                let mut k = 1.0 / d2;
                if let Some(r) = light.range.filter(|r| *r > 0.0) {
                    let q = d2 / (r * r) as f32;
                    k *= (1.0 - q * q).clamp(0.0, 1.0).powi(2);
                }
                if let Some(s) = light.shape {
                    let way = s.turn * (-to / d2.sqrt());
                    k *= (self.shapes.get(s.which as usize)).map_or(1.0, |p| p.at(way));
                }
                let to = to + spread(to / d2.sqrt(), light.radius as f32);
                let d = to.length().max(1e-3);
                (to / d, d - near, k)
            }
            LightKind::Area { .. } => (Vec3::Y, 0.0, 0.0),
        };
        if let LightKind::Spot {
            dir: axis,
            cos_outer,
            cos_inner,
            ..
        } = light.kind
        {
            let c = -dir.dot(axis.as_vec3()) as f64;
            let t = ((c - cos_outer) / (cos_inner - cos_outer).max(1e-4)).clamp(0.0, 1.0);
            k *= (t * t) as f32;
        }
        Arriving {
            dir,
            light: DVec3::from_array(light.color).as_vec3()
                * (k * (light.intensity * self.exposure) as f32),
            max,
        }
    }
}

pub struct Scene {
    grove: Arc<Grove>,
    pub tris: Arc<Vec<Tri>>,
    /// Per triangle: its object, first patch and divisions per side.
    info: Vec<(u32, u32, u32)>,
    pub objects: Vec<Object>,
    /// Which of them are solid all over, of one piece and hidden from nobody: a ray that meets
    /// one need not ask more.
    plain: Vec<bool>,
    patch_tri: Vec<u32>,
    /// Bounding radius of the objects.
    pub radius: f32,
    /// Boxes around glass large enough to be a window.
    panes: Vec<(Vec3, Vec3)>,
}

/// Part of the light that small, very bright surfaces send out.
#[derive(Clone, Copy, Default)]
struct Bright {
    pos: Vec3,
    normal: Vec3,
    /// Radiance beyond the ordinary level x area, and its luminance.
    flux: Vec3,
    power: f32,
    /// Area it stands for.
    area: f32,
}

/// A point where a hemisphere of rays is cast.
#[derive(Clone, Copy, Default)]
struct Sample {
    pos: Vec3,
    normal: Vec3,
    /// How far the light at it hardly changes, in metres.
    calm: f32,
    /// How far this sample's result holds, in metres.
    reach: f32,
    /// Texel it was made for.
    at: [u16; 2],
    /// Picks its rays to the bright points.
    turn: f32,
    /// Share of the environment's light that reaches it.
    sky: f32,
    /// Rays that count.
    rays: f32,
}

/// The surface seen by one texel; `normal` is zero where there is none.
#[derive(Clone, Copy, Default)]
struct Texel {
    pos: Vec3,
    normal: Vec3,
    /// Size of the texel on the surface, seen face on, in metres.
    size: f32,
    geo: Vec3,
}

/// One view's gather points and where their rays went.
pub struct View {
    pub width: u32,
    pub height: u32,
    texels: Vec<Texel>,
    samples: Vec<Sample>,
    /// `RAYS` entries for each sample: patch x 2 + side, or `MISS`.
    hits: Vec<u32>,
    /// Sample indices by tile of the image.
    tiles: Vec<Vec<u32>>,
}

/// A view's result: bounced radiance and sky visibility, and world position and packed
/// normal, per texel.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub light: Vec<[f32; 4]>,
    pub surface: Vec<[f32; 4]>,
    /// Colour the lamps' light takes on in glass on its way. Empty without glass.
    pub through: Vec<[f32; 4]>,
    /// For each area light with shadows, one image after the other: the share of its light
    /// that arrives, with the colour it took on in glass. Empty if not traced.
    pub panels: Vec<[f32; 4]>,
}

/// What a view found, kept for the next picture of a clip: with the same camera moved a little,
/// the same places are seen again, and the mean of many pictures' rays has no noise that jumps.
pub struct Held {
    view: View,
    clip: DMat4,
    light: Vec<[f32; 4]>,
    /// How many pictures' light is in it.
    count: Vec<f32>,
    exposure: f32,
    pub time: f64,
}

/// Pictures whose light is averaged at most, so that what changes is followed soon.
const PICTURES: f32 = 12.0;

impl Held {
    pub fn new(mut view: View, clip: DMat4, light: Found, exposure: f32, time: f64) -> Held {
        view.texels = Vec::new();
        view.hits = Vec::new();
        let (light, count) = light;
        Held {
            view,
            clip,
            light,
            count,
            exposure,
            time,
        }
    }

    /// The light known at a place, and how many pictures it is from.
    fn at(&self, t: &Texel, exposure: f32) -> Option<([f32; 4], f32)> {
        let c = self.clip * t.pos.as_dvec3().extend(1.0);
        if c.w <= 0.0 {
            return None;
        }
        let x = (c.x / c.w * 0.5 + 0.5) * f64::from(self.view.width);
        let y = (0.5 - c.y / c.w * 0.5) * f64::from(self.view.height);
        if !(x >= 0.0 && x < f64::from(self.view.width) && y >= 0.0)
            || y >= f64::from(self.view.height)
        {
            return None;
        }
        let (mut v, mut n, mut sum) = ([0.0f32; 4], 0.0, 0.0);
        let near = self.view.blend(t, x as usize, y as usize, |i, w| {
            // The nearest count most, or the light would spread from picture to picture.
            let w = w * w;
            v.iter_mut()
                .zip(self.light[i])
                .for_each(|(a, b)| *a += b * w);
            n += self.count[i] * w;
            sum += w;
        });
        (sum > 1e-6).then(|| {
            let k = exposure / self.exposure.max(1e-20) / sum;
            let light = [v[0] * k, v[1] * k, v[2] * k, v[3] / sum];
            (light, n / sum * (near * 8.0).min(1.0))
        })
    }
}

/// Light at a view's gather points, and how many pictures it is from.
pub type Found = (Vec<[f32; 4]>, Vec<f32>);

/// Surface point, its normal and the room above it.
type Head = (Vec3, Vec3, f32);

/// Bounced light everywhere, for points no camera sees directly: like [`Image::light`] per
/// (place on a grid, side of the surface).
#[derive(Default)]
pub struct Around {
    /// In one place there may be several, with walls between them.
    cells: Quick<([i32; 3], u8), Vec<Spot>>,
    size: f32,
    mean: [f32; 4],
    /// Number of the coarse cell of each side of a patch, or [`NOWHERE`].
    rooms: Vec<AtomicU32>,
    /// A point of each coarse cell.
    heads: Vec<Head>,
    /// Whether there is no wall between two cells, for some already asked about: both numbers
    /// and the answer in one, at a place that follows from them.
    open: Vec<AtomicU64>,
    /// Light each side of a patch sends out, and the brightest points besides.
    radiance: Vec<Vec3>,
    /// The same with what is too bright for that, which `bright` has: all a place far off sends
    /// here. Below zero where nobody looked.
    whole: Vec<Vec3>,
    bright: Vec<Bright>,
    excess: Excess,
    /// Light arriving in each coarse cell.
    lights: Vec<[f32; 4]>,
    /// Light at corners of patches, found when first asked for.
    corners: Vec<Mutex<Quick<Corner, Option<[f32; 4]>>>>,
}

/// A place, which way the surface faces there, both in small steps, and what is asked. What is
/// found follows from this alone, whoever asks first.
type Corner = ([i32; 3], [i16; 3], u32);

/// Pairs of cells remembered: a power of two.
const OPEN: usize = 1 << 18;
/// No coarse cell.
const NOWHERE: u32 = u32::MAX;

/// Light at a coarse cell, and a point of it.
#[derive(Clone)]
struct Spot {
    head: Head,
    light: [f32; 4],
    cell: u32,
    /// It stands for several that are much alike: no need to look for walls.
    alike: bool,
}

impl Around {
    /// What is known of a place none of the cells around shares a room with: the light of its
    /// own, or else that of the scene on average.
    fn at_least(&self, room: u32) -> [f32; 4] {
        self.lights.get(room as usize).copied().unwrap_or(self.mean)
    }

    /// Bounced radiance and the share of the environment's light arriving at a surface. With a
    /// scene and the side of a patch ([`Scene::patch_side`]) the place is on, only what is on
    /// this side of its walls counts.
    pub fn at(&self, scene: Option<(&Scene, u32)>, pos: Vec3, n: Vec3) -> (Vec3, f32) {
        if self.cells.is_empty() {
            return (Vec3::ZERO, 1.0);
        }
        let g = pos / self.size - 0.5;
        let (base, f) = (g.floor(), g - g.floor());
        let mut acc = [0.0f32; 4];
        let mut sum = 0.0;
        let mut own = None;
        let room = scene.map_or(NOWHERE, |(scene, side)| self.room(scene, side));
        for axis in 0..3 {
            let side = n[axis] * n[axis];
            if side < 0.02 {
                continue;
            }
            let face = axis as u8 * 2 + (n[axis] < 0.0) as u8;
            for k in 0..8 {
                let o = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
                let w = side * (Vec3::ONE - (f - o).abs()).element_product();
                let key = ((base + o).as_ivec3().to_array(), face);
                let Some(spots) = self.cells.get(&key).filter(|_| w > 0.0) else {
                    continue;
                };
                let mut add = |s: &Spot, w: f32| {
                    acc.iter_mut().zip(s.light).for_each(|(a, c)| *a += c * w);
                    sum += w;
                };
                if let Some(one) = spots.first().filter(|s| s.alike) {
                    add(one, w);
                    continue;
                }
                let mut seen = |s: &&Spot| {
                    scene.is_none_or(|(scene, _)| {
                        if room != NOWHERE {
                            return self.open(scene, s, room);
                        }
                        let own = own.get_or_insert_with(|| scene.head(pos, n, self.size));
                        scene.together(s.head, *own)
                    })
                };
                let near = |s: &Spot| 1.0 / (s.head.0.distance_squared(pos) + self.size * 1e-3);
                let total: f32 = spots.iter().map(near).sum();
                for s in spots.iter().filter(|s| seen(s)) {
                    add(s, w * near(s) / total);
                }
            }
        }
        let c = if sum > 1e-4 {
            acc.map(|c| c / sum)
        } else {
            self.at_least(room)
        };
        (Vec3::from_slice(&c), c[3])
    }

    /// All light the side of a patch sends out, its own included, for places farther off than
    /// the steps the light is known in. `None` where it is not known.
    pub fn sent(&self, side: u32, far: f32) -> Option<Vec3> {
        let c = self.whole.get(side as usize).filter(|_| far > self.size)?;
        (c.x >= 0.0).then_some(*c)
    }

    /// What one of those around has, picked by `u` as often as it counts in [`Around::at`]:
    /// the same on average for a fraction of the work.
    pub fn any(&self, scene: &Scene, side: u32, pos: Vec3, n: Vec3, mut u: f32) -> (Vec3, f32) {
        let g = pos / self.size - 0.5;
        let (base, f) = (g.floor(), g - g.floor());
        let face_of = |axis: usize| axis as u8 * 2 + (n[axis] < 0.0) as u8;
        // One drawn way by way, which mostly settles it.
        let share = |u: &mut f32, chance: f32| {
            let met = *u < chance;
            *u = if met {
                *u / chance
            } else {
                (*u - chance) / (1.0 - chance).max(1e-9)
            };
            met
        };
        let mut left = 1.0;
        let axis = (0..2).find(|&k| {
            let part = n[k] * n[k];
            let met = share(&mut u, (part / left).clamp(0.0, 1.0));
            left = (left - part).max(1e-9);
            met
        });
        let axis = axis.unwrap_or(2);
        let o = [0, 1, 2].map(|k| f32::from(u8::from(share(&mut u, f[k]))));
        let drawn = (
            (base + Vec3::from_array(o)).as_ivec3().to_array(),
            face_of(axis),
        );
        // Places with walls through them stay drawn, and are gone into below.
        let mut drawn = match self.cells.get(&drawn).map_or(&[][..], |s| s) {
            _ if n[axis] * n[axis] < 0.02 => None,
            [] => None,
            [one] if one.alike => return (Vec3::from_slice(&one.light), one.light[3]),
            _ => Some(drawn),
        };
        u = u.clamp(0.0, 0.999_999);
        // Places on the grid nobody looked at yet, and how much each counts.
        let mut places = [(0.0f32, [0i32; 3], 0u8); 24];
        let mut count = 0;
        for axis in 0..3 {
            let part = n[axis] * n[axis];
            if part < 0.02 {
                continue;
            }
            let face = axis as u8 * 2 + (n[axis] < 0.0) as u8;
            for k in 0..8 {
                let o = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
                let w = part * (Vec3::ONE - (f - o).abs()).element_product();
                if w > 0.0 {
                    places[count] = (w, (base + o).as_ivec3().to_array(), face);
                    count += 1;
                }
            }
        }
        let places = &mut places[..count];
        // Light found at those with several, with walls between them.
        let mut lights: Vec<(f32, &Spot)> = Vec::new();
        let mut own = None;
        let mut tries = 0;
        // Most places are never drawn, and need not be looked up.
        while tries < 4 {
            let known: f32 = lights.iter().map(|l| l.0).sum();
            let total = known + places.iter().map(|p| p.0).sum::<f32>();
            if total < 1e-4 {
                break;
            }
            let mut left = u * total;
            if left >= known || lights.is_empty() {
                left = (left - known).max(0.0);
                let first = drawn.take();
                let first = first.and_then(|d| places.iter().position(|p| (p.1, p.2) == d));
                let first = first.map(|at| (at, u * places[at].0));
                let Some((at, within)) = first.or_else(|| pick(places.iter().map(|p| p.0), left))
                else {
                    break;
                };
                let (w, place, face) = places[at];
                places[at].0 = 0.0;
                match self.cells.get(&(place, face)).map_or(&[][..], |s| s) {
                    [] => {
                        u = (within / w).clamp(0.0, 0.999_999);
                        continue;
                    }
                    [one] if one.alike => {
                        return (Vec3::from_slice(&one.light), one.light[3]);
                    }
                    spots => {
                        let near =
                            |s: &Spot| 1.0 / (s.head.0.distance_squared(pos) + self.size * 1e-3);
                        let total: f32 = spots.iter().map(near).sum();
                        // In front of the others, where `within` finds them.
                        lights.splice(0..0, spots.iter().map(|s| (w * near(s) / total, s)));
                        left = within;
                    }
                }
            }
            let Some((at, within)) = pick(lights.iter().map(|l| l.0), left) else {
                break;
            };
            let (w, s) = lights[at];
            tries += 1;
            let room = self.room(scene, side);
            let seen = if room != NOWHERE {
                self.open(scene, s, room)
            } else {
                let own = own.get_or_insert_with(|| scene.head(pos, n, self.size));
                scene.together(s.head, *own)
            };
            if seen {
                return (Vec3::from_slice(&s.light), s.light[3]);
            }
            u = (within / w).clamp(0.0, 0.999_999);
            lights[at].0 = 0.0;
        }
        if self.cells.is_empty() {
            return (Vec3::ZERO, 1.0);
        }
        let c = self.at_least(self.room(scene, side));
        (Vec3::from_slice(&c), c[3])
    }

    /// The same as [`Around::at`] in just this place, for things smaller than a coarse cell:
    /// between the corners of the patch. `None` where that is not worth it or cannot be told.
    pub fn near(
        &self,
        scene: &Scene,
        l: &Lighting,
        at: (u32, f32, f32),
        front: bool,
    ) -> Option<(Vec3, f32)> {
        if !scene.object(at.0).source.fine {
            return None;
        }
        let c = self.between(scene, at, front, 0, |pos, n| self.gather(scene, l, pos, n))?;
        Some((Vec3::from_slice(&c), c[3]))
    }

    /// How long the sides of the patches of a triangle are.
    pub fn patch_size(scene: &Scene, tri: u32) -> f32 {
        let t = &scene.tris[tri as usize];
        t.e1.length().max(t.e2.length()) / scene.info[tri as usize].2 as f32
    }

    /// What `find` gives for the corners of a patch, asked once for each, blended for a place
    /// in it. `kind` keeps apart what is not the same everywhere.
    pub fn between(
        &self,
        scene: &Scene,
        (tri, u, v): (u32, f32, f32),
        front: bool,
        kind: u32,
        find: impl Fn(Vec3, Vec3) -> Option<[f32; 4]>,
    ) -> Option<[f32; 4]> {
        if self.corners.is_empty() {
            return None;
        }
        let n = scene.info[tri as usize].2 as f32;
        let (a, b) = (u * n, v * n);
        let i = a.floor().min(n - 1.0);
        let j = b.floor().min(n - 1.0 - i).max(0.0);
        let (a, b) = (a - i, b - j);
        let corners = if a + b > 1.0 && i + j + 1.0 < n {
            [
                (1.0, 1.0, a + b - 1.0),
                (1.0, 0.0, 1.0 - b),
                (0.0, 1.0, 1.0 - a),
            ]
        } else {
            [(0.0, 0.0, 1.0 - a - b), (1.0, 0.0, a), (0.0, 1.0, b)]
        };
        let side = if front { 1.0 } else { -1.0 };
        let t = &scene.tris[tri as usize];
        let (mut sum, mut total) = ([0.0f32; 4], 0.0);
        for (di, dj, w) in corners {
            if w <= 0.0 {
                continue;
            }
            let (u, v) = ((i + di) / n, (j + dj) / n);
            let pos = t.v0 + t.e1 * u + t.e2 * v;
            let n = scene.smooth(tri, u, v) * side;
            if let Some(c) = self.corner(scene, kind, pos, n, &find) {
                sum.iter_mut().zip(c).for_each(|(s, c)| *s += c * w);
                total += w;
            }
        }
        (total > 0.05).then(|| sum.map(|c| c / total))
    }

    fn corner(
        &self,
        scene: &Scene,
        kind: u32,
        pos: Vec3,
        n: Vec3,
        find: impl Fn(Vec3, Vec3) -> Option<[f32; 4]>,
    ) -> Option<[f32; 4]> {
        let step = scene.radius * 1e-5;
        let at = (pos / step).round().as_ivec3().to_array();
        let to = (n * 500.0).round().to_array().map(|v| v as i16);
        let mix = |h: u32, v: i32| (h ^ v as u32).wrapping_mul(0x9e37_79b1).rotate_left(13);
        let shelf = at.iter().copied().chain(to.map(i32::from)).fold(7, mix);
        let shelf = &self.corners[shelf as usize % self.corners.len()];
        let key = (at, to, kind);
        if let Some(c) = shelf.lock().expect("whole").get(&key) {
            return *c;
        }
        let pos = Vec3::from_array(at.map(|v| v as f32)) * step;
        let c = find(pos, Vec3::from_array(to.map(f32::from)).normalize_or(n));
        shelf.lock().expect("whole").insert(key, c);
        c
    }

    /// Light from other surfaces and share of the environment's at one place; `None` if that is
    /// inside something.
    fn gather(&self, scene: &Scene, l: &Lighting, pos: Vec3, n: Vec3) -> Option<[f32; 4]> {
        let mut hits = [MISS; CORNER_RAYS];
        // The same rays everywhere: what they miss changes slowly from one corner to the next.
        let f = scene.fan(pos, n, n, (0.5, 0.5), l.around, &mut hits);
        let met = || hits.iter().filter(|h| **h != MISS);
        let within = met().filter(|h| **h % 2 == 1).count();
        (within * 2 < CORNER_RAYS && f.rays > 0.0).then(|| {
            let rays = CORNER_RAYS as f32;
            let (glow, .., step) = scene.bright_light(&self.bright, pos, n, 0.5, BRIGHT_RAYS, rays);
            let over = |h| self.excess.along(h, pos, n, step, rays);
            let sum: Vec3 = met().map(|h| self.radiance[*h as usize] + over(*h)).sum();
            let sky = luminance(f.sky) / luminance(f.open).max(1e-6);
            (sum / f.rays + glow).extend(sky).to_array()
        })
    }

    /// The coarse cell of a side of a patch. Patches no ray hit find theirs when first asked for.
    fn room(&self, scene: &Scene, side: u32) -> u32 {
        let Some(place) = self.rooms.get(side as usize) else {
            return NOWHERE;
        };
        let known = place.load(Ordering::Relaxed);
        if known != NOWHERE {
            return known;
        }
        let (tri, u, v) = scene.patch_center(side / 2);
        let t = &scene.tris[tri as usize];
        let pos = t.v0 + t.e1 * u + t.e2 * v;
        let n = scene.geometric(tri) * if side.is_multiple_of(2) { 1.0 } else { -1.0 };
        let room = match self.cells.get(&cell_of(pos, n, self.size)).map(|s| &s[..]) {
            None | Some([]) => return NOWHERE,
            Some([one]) => one.cell,
            Some(spots) => {
                let own = scene.head(pos, n, self.size);
                let far = |s: &&Spot| s.head.0.distance_squared(pos);
                let near = || spots.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
                let found = spots.iter().find(|s| scene.together(s.head, own));
                found.or_else(near).map_or(NOWHERE, |s| s.cell)
            }
        };
        place.store(room, Ordering::Relaxed);
        room
    }

    /// Whether no wall stands between a spot and the cell `room`. Asked again and again of the
    /// same few.
    fn open(&self, scene: &Scene, s: &Spot, room: u32) -> bool {
        if s.cell == room {
            return true;
        }
        let key = u64::from(s.cell) << 33 | u64::from(room) << 1;
        let at = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32;
        let place = &self.open[at as usize % self.open.len()];
        let known = place.load(Ordering::Relaxed);
        if known & !1 == key {
            return known & 1 == 1;
        }
        let open = scene.together(s.head, self.heads[room as usize]);
        place.store(key | u64::from(open), Ordering::Relaxed);
        open
    }
}

/// Tiles each way whose gather points are averaged where light changes slowly.
const WIDE: usize = 6;
/// Tile side in texels, which is also the spacing of the first gather points.
const TILE: usize = 16;

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Two numbers in 0..1 from an index, for turning a point's ray pattern.
fn hash2(i: u32) -> (f32, f32) {
    let mut h = i.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    ((h & 0xffff) as f32 / 65536.0, (h >> 16) as f32 / 65536.0)
}

/// Like [`hash2`] for a place on a grid, but neighbours get values that spread evenly over
/// 0..1, so that averaging a few of them is like casting more rays.
pub fn lattice(x: usize, y: usize) -> (f32, f32) {
    let (x, y) = (x as f64, y as f64);
    (
        (x * 0.754_877_67 + y * 0.569_840_29).fract() as f32,
        (x * 0.324_717_96 + y * 0.819_172_51 + 0.5).fract() as f32,
    )
}

/// Point `k` of `n` spread evenly over the unit square, moved by `turn`. No two share a
/// row or a column, so an edge along either axis passes them one by one: a grid would
/// jump by a whole row.
pub fn spread(k: usize, n: usize, turn: (f32, f32)) -> (f32, f32) {
    (
        (k as f32 + turn.0) / n as f32,
        (k as f32 * 0.618_034 + turn.1).fract(),
    )
}

/// The way of a ray through part `k` of a hemisphere of `side` times `side` parts.
fn toward(k: usize, side: usize, turn: (f32, f32), [t, b, n]: [Vec3; 3]) -> Vec3 {
    let x = ((k % side) as f32 + turn.0) / side as f32;
    let y = ((k / side) as f32 + turn.1) / side as f32;
    let (r, a) = (x.sqrt(), y * std::f32::consts::TAU);
    t * (r * a.cos()) + b * (r * a.sin()) + n * (1.0 - x).sqrt()
}

/// Whether a part next to part `k` is among those `seen`. Not whether it is itself: if that
/// decided over more rays, small windows would count for less than they are.
fn beside(seen: &[bool], side: usize, k: usize) -> bool {
    let (x, y) = (k % side, k / side);
    (0..9).filter(|i| *i != 4).any(|i| {
        let u = (x + i % 3).wrapping_sub(1);
        u < side && seen[(y + side + i / 3 - 1) % side * side + u]
    })
}

/// Which part of the light from a bright place of this `area` is left to rays cast at random,
/// `rays` of them, where points for it are picked with `w * pick`. Large ones, such as the sunny
/// ground outside a window, are found by rays, of which no point may be in sight; bulbs by points.
fn share(w: f32, area: f32, pick: f32, rays: f32) -> f32 {
    let (point, ray) = ((w * pick).min(1.0), rays * w * area);
    if ray > 0.0 {
        ray / (point + ray)
    } else {
        0.0
    }
}

/// What patches send beyond an ordinary level.
#[derive(Default)]
struct Excess {
    /// Per patch and side its place in `all`, or [`NOWHERE`].
    of: Vec<u32>,
    all: Vec<Over>,
}

/// One of them: where it is, the way it faces, how much it is, and its area.
#[derive(Clone, Copy, Default)]
struct Over {
    pos: Vec3,
    normal: Vec3,
    over: Vec3,
    area: f32,
    /// How often points are picked from it, against others of the same power.
    worth: f32,
    /// Area a point picked from it stands for.
    stands: f32,
    /// From its middle two of its sides, for points all over it.
    sides: [Vec3; 2],
}

impl Excess {
    /// The part of it that a ray brings to `pos`, for one of `rays`. `step`: as from
    /// [`Scene::bright_light`].
    fn along(&self, hit: u32, pos: Vec3, n: Vec3, step: f32, rays: f32) -> Vec3 {
        let Some(&i) = self.of.get(hit as usize).filter(|i| **i != NOWHERE) else {
            return Vec3::ZERO;
        };
        let o = &self.all[i as usize];
        let (over, area) = (o.over, o.stands);
        let to = o.pos - pos;
        let d2 = to.length_squared();
        let k = to.dot(n).max(0.0) * (-to.dot(o.normal)).max(0.0) / (d2 * (d2 + area)).max(1e-20);
        let w = k * std::f32::consts::FRAC_1_PI;
        if step <= 0.0 || w <= 0.0 {
            return over;
        }
        over * share(w, area, luminance(over) * area / step, rays)
    }
}

/// More rays of a gather point: the parts of its hemisphere they went to, and what
/// [`WINDOW_RAYS`] for each of them hit.
type More = (Vec<u8>, Vec<u32>);

/// Result of a hemisphere of rays.
struct Fan {
    /// Environment light that arrived, and what would arrive with nothing in the way.
    sky: Vec3,
    open: Vec3,
    /// Harmonic mean of the distances to what was hit.
    distance: f32,
    rays: f32,
}

impl Scene {
    /// `None` when there are more triangles than `most`.
    /// `kept`: the tree of the last scene, used again as far as it fits, and this one's after.
    pub fn new(
        mut sources: Vec<Source>,
        radius: f32,
        most: usize,
        kept: &mut Option<Tree>,
    ) -> Option<Scene> {
        // Glass first: a ray inside one that stands on a table leaves the glass before it
        // meets the table, though both are at the same distance.
        sources.sort_by_key(|s| !s.instance.is_clear());
        let total: usize = sources.iter().map(|s| s.mesh.indices.len() / 3).sum();
        if total > most {
            return None;
        }
        let mut tris = Vec::with_capacity(total);
        let mut objects: Vec<Object> = Vec::with_capacity(sources.len());
        let mut stands: Vec<Stand> = Vec::with_capacity(sources.len());
        // Where all corners are, on several threads.
        let placed = par::map(sources.len(), |i| sources[i].placed());
        // The same mesh in many places is looked at once.
        let mut loose_ones: HashMap<(*const DrawMesh, bool), bool> = HashMap::new();
        let mut closed_ones: HashMap<*const DrawMesh, bool> = HashMap::new();
        for (source, (points, normals)) in sources.into_iter().zip(placed) {
            let inst = &source.instance;
            let ground = inst.emissive[3] > 0.5;
            let cutoff = (inst.params[3] >= 0.0).then_some(inst.params[3]);
            if source.base_texture.is_none() && cutoff.is_some_and(|c| inst.base_color[3] < c) {
                continue;
            }
            let model = Mat4::from_cols_array_2d(&inst.model);
            let normal_matrix = source.normal_matrix();
            let clear = inst.is_clear();
            let mesh = &source.mesh;
            let first_tri = tris.len() as u32;
            tris.extend(mesh.indices.chunks_exact(3).map(|t| {
                let v0 = points[t[0] as usize];
                Tri {
                    v0,
                    e1: points[t[1] as usize] - v0,
                    e2: points[t[2] as usize] - v0,
                }
            }));
            let which = Arc::as_ptr(mesh);
            let thin = inst.transmission() > 0.0
                && !*closed_ones.entry(which).or_insert_with(|| is_closed(mesh));
            let loose = *loose_ones
                .entry((which, cutoff.is_some()))
                .or_insert_with(|| is_loose(mesh, cutoff.is_some()));
            let bounds = points.iter().fold(
                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
                |(lo, hi), p| (lo.min(*p), hi.max(*p)),
            );
            stands.push(Stand {
                mesh: mesh.clone(),
                first: first_tri,
                model,
                bounds,
                own: source.skin.is_some() || model.determinant().abs() < 1e-12,
            });
            objects.push(Object {
                clear,
                blends: inst.blends(),
                thin,
                loose,
                pictures: source.maps.any(),
                bounds,
                source,
                normals,
                normal_matrix,
                first_tri,
                ground,
                cutoff,
            });
        }
        // Patches: equal areas, coarser on the floor, which reaches far past the objects.
        let object_of = |o: usize| {
            let end = objects
                .get(o + 1)
                .map_or(tris.len(), |n| n.first_tri as usize);
            objects[o].first_tri as usize..end
        };
        let coarse = |o: usize| if objects[o].ground { 16.0 } else { 1.0 };
        let area = |t: &Tri| t.e1.cross(t.e2).length() * 0.5;
        let sum: f32 = (0..objects.len())
            .map(|o| tris[object_of(o)].iter().map(area).sum::<f32>() / coarse(o))
            .sum();
        let size2 = (sum / PATCHES).max(1e-12);
        let mut info = Vec::with_capacity(tris.len());
        let mut patch_tri = Vec::new();
        for o in 0..objects.len() {
            for t in object_of(o) {
                let n = (area(&tris[t]) / (size2 * coarse(o))).sqrt().round();
                let n = if n.is_finite() {
                    (n as u32).clamp(1, 200)
                } else {
                    1
                };
                info.push((o as u32, patch_tri.len() as u32, n));
                patch_tri.extend(std::iter::repeat_n(t as u32, (n * n) as usize));
            }
        }
        let hidden = crate::gpu::UNSEEN | crate::gpu::UNMIRRORED | crate::gpu::SHADOWLESS;
        let plain = |o: &Object| {
            !(o.hides(hidden) || o.clear || o.blends || o.cutoff.is_some() || o.source.fade.0 > 0)
        };
        let plain = objects.iter().map(plain).collect();
        let tree = Tree::new(tris, &stands, kept.take());
        *kept = (tree.tris.len() <= MAX_TRIANGLES).then(|| tree.clone());
        let panes = objects
            .iter()
            .filter(|o| o.clear && (o.bounds.1 - o.bounds.0).max_element() > PANE)
            .map(|o| o.bounds)
            .collect();
        Some(Scene {
            panes,
            grove: tree.grove,
            tris: tree.tris,
            plain,
            info,
            objects,
            patch_tri,
            radius: radius.max(1e-3),
        })
    }

    /// Distance rays start off a surface, so they do not hit it.
    pub fn skin(&self, at: Vec3) -> f32 {
        self.radius * 2e-5 + at.abs().max_element() * 1e-6
    }

    /// Whether a ray meets a surface here rather than a hole in it.
    fn solid(&self, o: &Object, h: &crate::bvh::Hit) -> bool {
        if o.blends {
            return self.alpha(o, h.tri, h.u, h.v) >= 0.01;
        }
        let holes = o.source.maps.base.is_some() || o.source.base_texture.is_some();
        match o.cutoff.filter(|_| holes) {
            Some(c) => self.alpha(o, h.tri, h.u, h.v) >= c,
            None => true,
        }
    }

    /// How solid a surface that blends is at a point.
    fn alpha(&self, o: &Object, tri: u32, u: f32, v: f32) -> f32 {
        let own = o.source.instance.base_color[3];
        match (&o.source.maps.base, &o.source.base_texture) {
            (Some(t), _) => own * t.at(self.uv(tri, u, v), true, 0.0)[3],
            (None, Some(t)) => own * t.at(self.uv(tri, u, v))[3],
            _ => own,
        }
    }

    /// Object of a triangle, as an index into `objects`.
    pub fn index(&self, tri: u32) -> u32 {
        self.info[tri as usize].0
    }

    pub fn object(&self, tri: u32) -> &Object {
        &self.objects[self.index(tri) as usize]
    }

    /// Things that glow: their first triangle, the one after their last, and their colour.
    pub fn shining(&self) -> impl Iterator<Item = (u32, u32, Vec3)> + '_ {
        self.objects.iter().enumerate().filter_map(|(i, o)| {
            let end = self.objects.get(i + 1).map(|n| n.first_tri);
            let c = Vec3::from_slice(&o.source.instance.shines());
            let own = c.max_element() > 0.0 && !o.ground;
            own.then(|| (o.first_tri, end.unwrap_or(self.tris.len() as u32), c))
        })
    }

    /// What a ray meets first, straight through clear glass unless `glass` is set. With `any`,
    /// anything on the way will do.
    pub fn trace(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        glass: bool,
    ) -> Option<crate::bvh::Hit> {
        let hidden = if any {
            crate::gpu::SHADOWLESS
        } else {
            crate::gpu::UNMIRRORED
        };
        let fine = |h: &crate::bvh::Hit| {
            let o = self.object(h.tri);
            (glass || !o.clear) && !o.hides(hidden) && self.solid(o, h)
        };
        self.grove.trace_but(org, dir, max, any, fine, &self.plain)
    }

    /// What a ray meets first, glass included, passing over the hits that `skip` names. With
    /// `plain` it names none of things that are solid and hidden from nobody.
    pub fn trace_past(
        &self,
        org: Vec3,
        dir: Vec3,
        plain: bool,
        skip: impl Fn(&crate::bvh::Hit) -> bool,
    ) -> Option<crate::bvh::Hit> {
        let fine = |h: &crate::bvh::Hit| !skip(h) && self.solid(self.object(h.tri), h);
        let plain = if plain { &self.plain[..] } else { &[] };
        self.grove
            .trace_but(org, dir, f32::INFINITY, false, fine, plain)
    }

    /// What the camera sees along a ray, glass included.
    pub fn trace_seen(&self, org: Vec3, dir: Vec3) -> Option<crate::bvh::Hit> {
        let unseen = |h: &crate::bvh::Hit| self.object(h.tri).hides(crate::gpu::UNSEEN);
        self.trace_past(org, dir, true, unseen)
    }

    /// Where a ray meets one object, be it where nothing of it is to be seen.
    pub fn trace_blank(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        object: u32,
    ) -> Option<crate::bvh::Hit> {
        let own = |h: &crate::bvh::Hit| self.index(h.tri) == object;
        self.grove.trace(org, dir, max, false, own)
    }

    /// Where a ray meets one object within `max`, farther than `after`.
    pub fn trace_own(
        &self,
        org: Vec3,
        dir: Vec3,
        (after, max): (f32, f32),
        object: u32,
    ) -> Option<crate::bvh::Hit> {
        self.grove.trace(org, dir, max, false, |h| {
            h.t > after && self.index(h.tri) == object && self.solid(self.object(h.tri), h)
        })
    }

    /// Whether an object is made of flat thin plates, such as the glass of windows: light goes
    /// straight on behind them.
    pub fn plates(&self, object: usize) -> bool {
        // Ways the plates face; walls of a house and the frames' edges need few.
        const WAYS: usize = 6;
        let first = self.objects[object].first_tri as usize;
        let end = self
            .objects
            .get(object + 1)
            .map_or(self.tris.len(), |o| o.first_tri as usize);
        let tris = &self.tris[first..end];
        let Some(from) = tris.first().map(|t| t.v0) else {
            return false;
        };
        let mut ways: Vec<(Vec3, f32)> = Vec::new();
        let (mut area, mut volume) = (0.0, 0.0);
        for t in tris {
            let across = t.e1.cross(t.e2) * 0.5;
            let a = across.length();
            area += a;
            volume += (t.v0 - from).dot(across) / 3.0;
            let n = across / a.max(1e-20);
            if let Some(w) = ways.iter_mut().find(|w| w.0.dot(n).abs() > 0.9999) {
                w.1 += a;
            } else if ways.len() < 64 {
                ways.push((n, a));
            }
        }
        ways.sort_by(|a, b| b.1.total_cmp(&a.1));
        let flat: f32 = ways.iter().take(WAYS).map(|w| w.1).sum();
        let thick = 2.0 * volume.abs() / area.max(1e-20);
        flat > area * 0.9 && thick < 0.04 && thick < (area * 0.5).sqrt() * 0.08
    }

    /// Colour of white light after the glass between two points; `None` if something solid is
    /// in the way.
    pub fn passes(&self, org: Vec3, dir: Vec3, max: f32) -> Option<Vec3> {
        self.passes_but(org, dir, max, &[])
    }

    /// The same where some objects let nothing through, though they are of glass.
    pub fn passes_but(&self, org: Vec3, dir: Vec3, max: f32, shut: &[bool]) -> Option<Vec3> {
        let tint = std::cell::Cell::new(Vec3::ONE);
        // Metres in glass times what it takes: from where it is entered to where it is left.
        let taken = std::cell::Cell::new(Vec3::ZERO);
        let met = [const { std::cell::Cell::new(0) }; 4];
        let stops = |h: &crate::bvh::Hit| {
            let o = self.object(h.tri);
            if o.hides(crate::gpu::SHADOWLESS) {
                return false;
            }
            if !o.clear {
                return self.solid(o, h);
            }
            if !shut.is_empty() && shut[self.index(h.tri) as usize] {
                return true;
            }
            let inst = &o.source.instance;
            let solid = if o.blends {
                self.alpha(o, h.tri, h.u, h.v)
            } else {
                1.0
            };
            // What fades together takes its share of the light once.
            let (with, left) = o.source.fade;
            if with > 0 {
                if met.iter().any(|m| m.get() == with) {
                    return false;
                }
                if let Some(free) = met.iter().find(|m| m.get() == 0) {
                    free.set(with);
                }
            }
            let solid = solid * left;
            if inst.transmission() <= 0.0 {
                tint.set(tint.get() * (1.0 - solid));
                return false;
            }
            if let Some(k) = o.source.absorbs.filter(|_| !o.thin) {
                let out = self.geometric(h.tri).dot(dir).signum();
                taken.set(taken.get() + k * (h.t * out));
            }
            let mut c = Vec3::from_slice(&inst.base_color) * self.tint(h.tri, h.u, h.v);
            if let Some(t) = &o.source.base_texture {
                c *= Vec3::from_slice(&t.at(self.uv(h.tri, h.u, h.v)));
            }
            let f =
                crate::shine::fresnel(self.smooth(h.tri, h.u, h.v).dot(dir).abs(), 1.0 / inst.ior);
            // A closed shape is crossed twice: half of the colour each time.
            let c = if o.thin {
                c * ((1.0 - f) / (1.0 + f))
            } else {
                c.powf(0.5) * (1.0 - f)
            };
            tint.set(tint.get() * Vec3::ONE.lerp(c * inst.transmission(), solid));
            false
        };
        let blocked = self
            .grove
            .trace_but(org, dir, max, true, stops, &self.plain);
        let taken = taken.get().max(Vec3::ZERO);
        blocked.is_none().then(|| tint.get() * (-taken).exp())
    }

    /// Whether the way from `org` could lead through glass, for light spread `wide` about it.
    fn near_glass(&self, org: Vec3, dir: Vec3, max: f32, wide: f32) -> bool {
        self.objects.iter().filter(|o| o.clear).any(|o| {
            let a = (o.bounds.0 - wide - org) / dir;
            let b = (o.bounds.1 + wide - org) / dir;
            let near = a.min(b).max_element().max(0.0);
            near <= a.max(b).min_element() && near < max
        })
    }

    /// What windows leave of the light that a ray finds `max` away.
    fn past_panes(&self, org: Vec3, dir: Vec3, max: f32) -> Vec3 {
        let near = self.panes.iter().any(|(lo, hi)| {
            let (a, b) = ((*lo - org) / dir, (*hi - org) / dir);
            let near = a.min(b).max_element().max(0.0);
            near <= a.max(b).min_element() && near < max
        });
        if !near {
            return Vec3::ONE;
        }
        // What was found cannot be in its own way.
        self.passes(org, dir, max * 0.9999).unwrap_or(Vec3::ONE)
    }

    pub fn uv(&self, tri: u32, u: f32, v: f32) -> [f32; 2] {
        let o = &self.objects[self.info[tri as usize].0 as usize];
        let mesh = &o.source.mesh;
        let i = (tri - o.first_tri) as usize * 3;
        let c = [0, 1, 2].map(|k| mesh.uvs[mesh.indices[i + k] as usize]);
        let uv = [0, 1].map(|a| c[0][a] * (1.0 - u - v) + c[1][a] * u + c[2][a] * v);
        match o.source.place {
            None => uv,
            Some([a, b, c, d, x, y]) => [a * uv[0] + c * uv[1] + x, b * uv[0] + d * uv[1] + y],
        }
    }

    /// Colour of the mesh itself, which the material's is multiplied with.
    pub fn tint(&self, tri: u32, u: f32, v: f32) -> Vec3 {
        let o = &self.objects[self.info[tri as usize].0 as usize];
        let mesh = &o.source.mesh;
        if mesh.colors.is_empty() {
            return Vec3::ONE;
        }
        let i = (tri - o.first_tri) as usize * 3;
        let c = [0, 1, 2].map(|k| Vec3::from_array(mesh.colors[mesh.indices[i + k] as usize]));
        c[0] * (1.0 - u - v) + c[1] * u + c[2] * v
    }

    /// Outward geometric normal.
    pub fn geometric(&self, tri: u32) -> Vec3 {
        let t = &self.tris[tri as usize];
        let o = &self.objects[self.info[tri as usize].0 as usize];
        t.e1.cross(t.e2).normalize_or_zero() * o.source.instance.params[2]
    }

    /// Outward shading normal.
    pub fn smooth(&self, tri: u32, u: f32, v: f32) -> Vec3 {
        let o = &self.objects[self.info[tri as usize].0 as usize];
        let mesh = &o.source.mesh;
        let i = (tri - o.first_tri) as usize * 3;
        let c = [0, 1, 2].map(|k| {
            let at = mesh.indices[i + k] as usize;
            match &o.normals {
                Some(n) => n[at],
                None => (o.normal_matrix * Vec3::from_array(mesh.normals[at])).normalize_or_zero(),
            }
        });
        (c[0] * (1.0 - u - v) + c[1] * u + c[2] * v).normalize_or(self.geometric(tri))
    }

    /// Patch of a triangle at barycentric (u, v). Row `i` of a triangle cut `n` ways has
    /// `2 (n - i) - 1` patches.
    fn patch(&self, tri: u32, u: f32, v: f32) -> u32 {
        let (_, first, n) = self.info[tri as usize];
        let (a, b) = (u * n as f32, v * n as f32);
        let i = (a as u32).min(n - 1);
        let j = (b as u32).min(n - 1 - i);
        let upper = (a - i as f32) + (b - j as f32) > 1.0 && i + j + 1 < n;
        first + i * (2 * n - i) + 2 * j + upper as u32
    }

    /// Number of the side of a patch that a ray hits, coming from outside or not.
    pub fn patch_side(&self, h: &crate::bvh::Hit, front: bool) -> u32 {
        self.patch(h.tri, h.u, h.v) * 2 + !front as u32
    }

    /// Barycentric centre of a patch.
    fn patch_center(&self, patch: u32) -> (u32, f32, f32) {
        let tri = self.patch_tri[patch as usize];
        let (_, first, n) = self.info[tri as usize];
        let k = patch - first;
        let mut i = 0;
        while (i + 1) * (2 * n - i - 1) <= k {
            i += 1;
        }
        let r = k - i * (2 * n - i);
        let c = if r.is_multiple_of(2) {
            1.0 / 3.0
        } else {
            2.0 / 3.0
        };
        (
            tri,
            (i as f32 + c) / n as f32,
            ((r / 2) as f32 + c) / n as f32,
        )
    }

    /// Two sides of a patch, as seen from the third corner.
    fn patch_sides(&self, patch: u32) -> [Vec3; 2] {
        let tri = self.patch_tri[patch as usize] as usize;
        let (_, first, n) = self.info[tri];
        let (k, mut i) = (patch - first, 0);
        while (i + 1) * (2 * n - i - 1) <= k {
            i += 1;
        }
        // Every other one in a row stands on its head.
        let turned = !(k - i * (2 * n - i)).is_multiple_of(2);
        let part = if turned { -1.0 } else { 1.0 } / n as f32;
        [self.tris[tri].e1 * part, self.tris[tri].e2 * part]
    }

    /// Cast `out.len()` cosine-weighted rays from `pos` about `normal`, and note what each
    /// hits. `geo` is the true surface normal on the same side.
    fn fan(
        &self,
        pos: Vec3,
        normal: Vec3,
        geo: Vec3,
        turn: (f32, f32),
        around: sky::Around,
        out: &mut [u32],
    ) -> Fan {
        let side = (out.len() as f32).sqrt() as usize;
        let (t, b) = normal.any_orthonormal_pair();
        let org = pos + geo * self.skin(pos);
        let mut f = Fan {
            sky: Vec3::ZERO,
            open: Vec3::ZERO,
            distance: 0.0,
            rays: 0.0,
        };
        let mut inverse = 0.0;
        let toward = |k: usize, turn: (f32, f32)| toward(k, side, turn, [t, b, normal]);
        let mut skies = vec![Vec3::ZERO; out.len()];
        let mut seen = vec![false; out.len()];
        for (k, hit) in out.iter_mut().enumerate() {
            *hit = MISS;
            let dir = toward(k, turn);
            if dir.dot(geo) < 1e-3 {
                continue;
            }
            f.rays += 1.0;
            let env = around.sample(dir);
            f.open += env;
            match self.trace(org, dir, f32::INFINITY, false, false) {
                Some(h) => {
                    let outside = self.geometric(h.tri).dot(dir) < 0.0;
                    let patch = self.patch(h.tri, h.u, h.v);
                    // As many rays end at a window as it takes light from them all.
                    let left = luminance(self.past_panes(org, dir, h.t));
                    if (k as f32 * 0.618_034 + turn.0 + turn.1).fract() < left {
                        *hit = patch * 2 + !outside as u32;
                    }
                    skies[k] = env * (1.0 - self.cover(h.tri, h.u, h.v));
                    inverse += 1.0 / h.t.max(1e-6);
                }
                None => skies[k] = env * self.past_panes(org, dir, f32::INFINITY),
            }
            seen[k] = skies[k] != Vec3::ZERO;
        }
        let found = seen.iter().filter(|s| **s).count();
        if found > 0 && (found as f32) < WINDOW * f.rays {
            for (k, sky) in skies.iter_mut().enumerate() {
                if !beside(&seen, side, k) || toward(k, turn).dot(geo) < 1e-3 {
                    continue;
                }
                for i in 0..WINDOW_RAYS {
                    let at = spread(i, WINDOW_RAYS, (turn.1, turn.0));
                    let dir = toward(k, at);
                    if dir.dot(geo) < 1e-3 {
                        continue;
                    }
                    let open = match self.trace(org, dir, f32::INFINITY, false, false) {
                        Some(h) => 1.0 - self.cover(h.tri, h.u, h.v),
                        None => 1.0,
                    };
                    if open > 0.0 {
                        let left = self.past_panes(org, dir, f32::INFINITY);
                        *sky += around.sample(dir) * open * left;
                    }
                }
                *sky /= (WINDOW_RAYS + 1) as f32;
            }
        }
        f.sky = skies.iter().sum();
        f.distance = if inverse > 0.0 {
            f.rays / inverse
        } else {
            f32::INFINITY
        };
        f
    }

    /// How solid the surface is: 1, less where the floor fades into the background.
    pub fn cover(&self, tri: u32, u: f32, v: f32) -> f32 {
        if !self.objects[self.info[tri as usize].0 as usize].ground {
            return 1.0;
        }
        let uv = self.uv(tri, u, v);
        let d = ((uv[0] - 0.5).hypot(uv[1] - 0.5) * 2.0 - 0.2) / 0.75;
        let t = d.clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// Find what a camera sees and cast the rays its image needs. `view_proj` maps the world
    /// to clip space with y up in the image. Without `gather` only the surfaces are found; it
    /// says which rays to cast, for others than in the picture before. With `paths` it is for
    /// [`Scene::around`].
    pub fn view(
        &self,
        view_proj: DMat4,
        [w, h]: [u32; 2],
        around: sky::Around,
        gather: Option<u32>,
        paths: bool,
    ) -> View {
        let rays = if paths { PATH_RAYS } else { RAYS };
        let other = gather
            .filter(|g| *g > 0)
            .map_or((0.0, 0.0), |g| spread(g as usize % 64, 64, (0.0, 0.0)));
        let (width, height) = (w.div_ceil(TEXEL), h.div_ceil(TEXEL));
        let (tw, th) = (width as usize, height as usize);
        let inv = view_proj.inverse();
        let ray = |x: f64, y: f64| {
            let c = DVec3::new(
                x * 2.0 * TEXEL as f64 / w as f64 - 1.0,
                1.0 - y * 2.0 * TEXEL as f64 / h as f64,
                0.0,
            );
            let near = inv.project_point3(c);
            let far = inv.project_point3(c.with_z(0.999));
            (near, (far - near).normalize())
        };
        let texels: Vec<Texel> = par::map(tw * th, |i| {
            let (x, y) = ((i % tw) as f64 + 0.5, (i / tw) as f64 + 0.5);
            let (near, dir) = ray(x, y);
            let (org, d) = (near.as_vec3(), dir.as_vec3());
            let hidden = |h: &crate::bvh::Hit| {
                let o = self.object(h.tri);
                o.clear || o.hides(crate::gpu::UNSEEN)
            };
            let Some(h) = self.trace_past(org, d, true, hidden) else {
                return Texel::default();
            };
            let geo = self.geometric(h.tri);
            let flip = if geo.dot(d) > 0.0 { -1.0 } else { 1.0 };
            let pos = org + d * h.t;
            Texel {
                pos,
                normal: self.smooth(h.tri, h.u, h.v) * flip,
                size: (h.t as f64 * dir.distance(ray(x + 1.0, y).1)).max(1e-6) as f32,
                geo: geo * flip,
            }
        });
        let mut view = View {
            width,
            height,
            texels,
            samples: Vec::new(),
            hits: Vec::new(),
            tiles: vec![Vec::new(); tw.div_ceil(TILE) * th.div_ceil(TILE)],
        };
        // Coarse to fine: a new gather point only where the ones so far do not reach.
        let mut step = if gather.is_some() { TILE } else { 0 };
        while step > 0 {
            let want: Vec<bool> = {
                let v = &view;
                let need = if step == 1 { 1e-3 } else { 0.2 };
                let cols = tw.div_ceil(step);
                par::map(cols * th.div_ceil(step), |i| {
                    let (x, y) = grid_point(i, cols, step, tw, th);
                    let t = &v.texels[y * tw + x];
                    t.normal != Vec3::ZERO && (step == TILE || v.blend(t, x, y, |_, _| {}) < need)
                })
            };
            let cols = tw.div_ceil(step);
            let places: Vec<(usize, usize)> = want
                .iter()
                .enumerate()
                .filter(|(_, &w)| w)
                .map(|(i, _)| grid_point(i, cols, step, tw, th))
                .collect();
            let made = par::map(places.len(), |i| {
                let (x, y) = places[i];
                let t = &view.texels[y * tw + x];
                let mut hits = vec![MISS; rays];
                let turn = lattice(x / step, y / step);
                let turn = ((turn.0 + other.0).fract(), (turn.1 + other.1).fract());
                let f = self.fan(t.pos, t.normal, t.geo, turn, around, &mut hits);
                let sample = Sample {
                    pos: t.pos,
                    normal: t.normal,
                    calm: f.distance * 0.25,
                    reach: (f.distance * 0.5).clamp(t.size * 2.5, t.size * TILE as f32 * 2.0),
                    at: [x as u16, y as u16],
                    turn: (turn.0 + turn.1).fract(),
                    sky: luminance(f.sky) / luminance(f.open).max(1e-6),
                    rays: f.rays,
                };
                (sample, hits)
            });
            for (s, hits) in made {
                let tile = s.at[1] as usize / TILE * tw.div_ceil(TILE) + s.at[0] as usize / TILE;
                view.tiles[tile].push(view.samples.len() as u32);
                view.samples.push(s);
                view.hits.extend(hits);
            }
            step /= 2;
        }
        view
    }

    /// Rays beside those few that hit something bright, `own` being the light a patch has by
    /// itself: the sunny ground outside a window, say.
    fn more(&self, v: &View, own: &[Vec3]) -> Vec<More> {
        let side = RAYS.isqrt();
        par::map(v.samples.len(), |i| {
            let s = &v.samples[i];
            let hits = &v.hits[i * RAYS..(i + 1) * RAYS];
            let level = |h: &u32| match *h {
                MISS => 0.0,
                h => luminance(own[h as usize]),
            };
            let most = hits.iter().map(level).fold(0.0, f32::max);
            let seen: Vec<bool> = hits.iter().map(|h| level(h) > 0.25 * most).collect();
            let found = seen.iter().filter(|s| **s).count();
            let mut out = More::default();
            if found == 0 || found as f32 >= WINDOW * s.rays {
                return out;
            }
            let (t, b) = s.normal.any_orthonormal_pair();
            let geo = v.texels[s.at[1] as usize * v.width as usize + s.at[0] as usize].geo;
            let org = s.pos + geo * self.skin(s.pos);
            for k in (0..RAYS).filter(|k| beside(&seen, side, *k)) {
                out.0.push(k as u8);
                for n in 0..WINDOW_RAYS {
                    let at = spread(n, WINDOW_RAYS, (s.turn, (s.turn * 7.0).fract()));
                    let dir = toward(k, side, at, [t, b, s.normal]);
                    let dice = ((k * WINDOW_RAYS + n) as f32 * 0.618_034 + s.turn).fract();
                    let hit = (dir.dot(geo) >= 1e-3)
                        .then(|| self.trace(org, dir, f32::INFINITY, false, false))
                        .flatten()
                        .filter(|h| dice < luminance(self.past_panes(org, dir, h.t)));
                    out.1.push(hit.map_or(MISS, |h| {
                        let outside = self.geometric(h.tri).dot(dir) < 0.0;
                        self.patch(h.tri, h.u, h.v) * 2 + !outside as u32
                    }));
                }
            }
            out
        })
    }

    /// Light every view: solve the light between patches, then fill the views' images. With
    /// `everywhere`, also find the light in places no view shows. `old`: what was found for the
    /// picture before, for each view.
    pub fn solve(
        &self,
        views: &[View],
        l: &Lighting,
        everywhere: bool,
        old: &[Option<&Held>],
    ) -> (Vec<Image>, Around, Vec<Found>) {
        self.solved(views, l, everywhere, Some(old))
    }

    /// Only what is known everywhere, for pictures traced as a whole.
    pub fn around(&self, views: &[View], l: &Lighting) -> Around {
        self.solved(views, l, true, None).1
    }

    fn solved(
        &self,
        views: &[View],
        l: &Lighting,
        everywhere: bool,
        old: Option<&[Option<&Held>]>,
    ) -> (Vec<Image>, Around, Vec<Found>) {
        let (radiance, bright, mut around, more, excess) =
            self.radiance(views, l, everywhere, old.is_none());
        let old = |i: usize| old.and_then(|o| o.get(i).copied().flatten());
        let (images, found) = views
            .iter()
            .zip(&more)
            .enumerate()
            .map(|(i, (v, more))| v.image(self, &radiance, more, (&bright, &excess), l, old(i)))
            .unzip();
        if everywhere {
            around.radiance = radiance;
            around.bright = bright;
            around.excess = excess;
            around.corners = (0..SHELVES).map(|_| Mutex::default()).collect();
        }
        (images, around, found)
    }

    /// Images for views that gathered no light: only the shadows of glass.
    pub fn glass_shadows(&self, views: &[View], l: &Lighting) -> Vec<Image> {
        views
            .iter()
            .map(|v| v.finish(self, Vec::new(), l))
            .collect()
    }

    /// Light from the bright points arriving at a surface point, divided by pi. `u` (0 to 1)
    /// picks which of them get a shadow ray.
    /// `beside`: how many rays look for the same light at random, which leaves less to the points.
    fn bright_light(
        &self,
        bright: &[Bright],
        pos: Vec3,
        n: Vec3,
        u: f32,
        rays: usize,
        beside: f32,
    ) -> Glow {
        let mut weights = [0.0f32; BRIGHT_POINTS];
        let mut total = 0.0;
        for (w, b) in weights.iter_mut().zip(bright) {
            let to = b.pos - pos;
            let d2 = to.length_squared();
            // Both cosines over the squared distance, with the point's own size keeping it
            // finite up close.
            let k = to.dot(n).max(0.0) * -to.dot(b.normal) / (d2 * (d2 + b.area)).max(1e-20);
            *w = k.max(0.0) * std::f32::consts::FRAC_1_PI;
            total += *w * b.power;
        }
        if total <= 0.0 {
            return (Vec3::ZERO, 0, 0, 0.0);
        }
        let org = pos + n * self.skin(pos);
        let step = total / rays as f32;
        let mut next = u * step;
        let mut acc = 0.0;
        let mut sum = Vec3::ZERO;
        let (mut seen, mut cast) = (0, 0);
        for (w, b) in weights.iter().zip(bright) {
            let own = *w * b.power;
            acc += own;
            let mut picks = 0;
            while next < acc && picks < rays {
                next += step;
                picks += 1;
            }
            let left = 1.0 - share(*w, b.area, b.power / step, beside);
            if picks == 0 || left < 0.02 {
                continue;
            }
            let to = b.pos + b.normal * self.skin(b.pos) - org;
            let d = to.length();
            cast += 1;
            if self.trace(org, to / d, d, true, false).is_none() {
                seen += 1;
                sum += b.flux * *w * (left * picks as f32 * step / own);
            }
        }
        (sum, seen, cast, step)
    }

    /// Light the lamps send to a surface facing `n`, divided by pi, exposure applied.
    fn direct(&self, pos: Vec3, n: Vec3, sets: u32, l: &Lighting) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let mut panels = Vec3::ZERO;
        for i in 0..l.lights.len() {
            if !l.lights[i].link.on(sets) {
                continue;
            }
            if let Some(p) = l.panel(i) {
                if p.reaches(pos, n) {
                    let turn = hash2((pos.x * 977.0 + pos.y * 431.0 + pos.z * 199.0).to_bits());
                    let share = if l.lights[i].shadows {
                        self.panel_share(p, pos, n, turn, PATCH_RAYS, PATCH_RAYS)
                    } else {
                        Vec3::ONE
                    };
                    panels += p.diffuse(pos, n) * share;
                }
                continue;
            }
            let a = l.arriving(i, pos, (0.0, 0.0));
            let k = a.light * n.dot(a.dir).max(0.0);
            if k != Vec3::ZERO {
                sum += k * self.lit(pos, n, i, &a, l);
            }
        }
        sum * std::f32::consts::FRAC_1_PI + panels
    }

    /// Share of an area light's light that gets to a point facing `n`, with its colour after
    /// glass. Casts `few` x `few` rays, and `many` x `many` if they disagree.
    pub fn panel_share(
        &self,
        p: &Panel,
        pos: Vec3,
        n: Vec3,
        turn: (f32, f32),
        few: usize,
        many: usize,
    ) -> Vec3 {
        let org = pos + n * self.skin(pos);
        let mut share = Vec3::ONE;
        for side in [few, many] {
            let (mut open, mut left) = (0.0, Vec3::ZERO);
            for k in 0..side * side {
                let to = p.at(spread(k, side * side, turn)) - org;
                let d2 = to.length_squared().max(1e-12);
                let d = d2.sqrt();
                let dir = to / d;
                let w = dir.dot(n).max(0.0) * -dir.dot(p.front) / d2;
                if w <= 0.0 {
                    continue;
                }
                open += w;
                // Stops just short of the light, which may lie on a surface.
                if let Some(c) = self.passes(org, dir, d * 0.999 - self.skin(pos)) {
                    left += c * w;
                }
            }
            if open > 0.0 {
                share = left / open;
            }
            if many <= few || share == Vec3::ZERO || share == Vec3::ONE {
                break;
            }
        }
        share
    }

    /// Share of a lamp's light that gets to a point facing `n`.
    pub fn lit(&self, pos: Vec3, n: Vec3, light: usize, a: &Arriving, l: &Lighting) -> Vec3 {
        if !l.lights[light].shadows || a.max <= 0.0 {
            return Vec3::ONE;
        }
        self.passes(pos + n * self.skin(pos), a.dir, a.max)
            .unwrap_or(Vec3::ZERO)
    }

    /// Colour the lamps' light takes on in glass on its way to a surface; that of area lights
    /// only with `panels`.
    fn through(&self, pos: Vec3, n: Vec3, turn: (f32, f32), l: &Lighting, panels: bool) -> Vec3 {
        let (mut open, mut left) = (0.0, Vec3::ZERO);
        let org = pos + n * self.skin(pos);
        let mut tinted = false;
        for (i, light) in l.lights.iter().enumerate() {
            if let Some(p) = l.panel(i) {
                if !panels || !p.reaches(pos, n) {
                    continue;
                }
                let e = luminance(p.diffuse(pos, n)) * std::f32::consts::PI;
                let to = p.center - org;
                let d = to.length();
                let wide = light.radius as f32 * 1.5;
                if !light.shadows || !self.near_glass(org, to / d, d, wide) {
                    open += e;
                    left += e;
                    continue;
                }
                tinted = true;
                for k in 0..GLASS_RAYS {
                    let to = p.at(spread(k, GLASS_RAYS, turn)) - org;
                    let d = to.length();
                    if let Some(c) = self.passes(org, to / d, d * 0.999) {
                        open += e / GLASS_RAYS as f32;
                        left += c * (e / GLASS_RAYS as f32);
                    }
                }
                continue;
            }
            let a = l.arriving(i, pos, (0.0, 0.0));
            let e = luminance(a.light) * n.dot(a.dir).max(0.0);
            if e <= 0.0 {
                continue;
            }
            let wide = if a.max.is_finite() {
                light.radius as f32
            } else {
                self.radius * 4.0 * l.around.sun_width()
            };
            if !light.shadows || !self.near_glass(org, a.dir, a.max, wide) {
                open += e;
                left += e;
                continue;
            }
            tinted = true;
            for k in 0..GLASS_RAYS {
                let a = l.arriving(i, pos, spread(k, GLASS_RAYS, turn));
                if let Some(c) = self.passes(org, a.dir, a.max) {
                    open += e / GLASS_RAYS as f32;
                    left += c * (e / GLASS_RAYS as f32);
                }
            }
        }
        if tinted && open > 0.0 {
            left / open
        } else {
            Vec3::ONE
        }
    }

    /// Radiance leaving each side of every patch some ray hit (0 for the others), without
    /// what the bright points send.
    /// With `paths` it is for the ends of paths only.
    fn radiance(
        &self,
        views: &[View],
        l: &Lighting,
        everywhere: bool,
        paths: bool,
    ) -> (Vec<Vec3>, Vec<Bright>, Around, Vec<Vec<More>>, Excess) {
        #[derive(Default)]
        struct Cell {
            points: Vec<(Vec3, Vec3)>,
            hits: Vec<u32>,
            sky: Vec3,
            /// What `sky` would be with nothing in the way.
            open: Vec3,
            rays: f32,
            bright: Vec3,
        }
        let mut out = vec![Vec3::ZERO; self.patch_tri.len() * 2];
        let mut seen = vec![false; out.len()];
        let mut lit: Vec<Lit> = Vec::new();
        let mut cells: Vec<Cell> = Vec::new();
        // Places on the grid may hold several cells: points on both sides of a wall, such as
        // in a lantern and beside it, have nothing to do with each other.
        let mut index: Quick<([i32; 3], u8), Vec<u32>> = Quick::default();
        let size = self.radius / 14.0;
        let mut fresh: Vec<u32> = Vec::new();
        let mark = |hits: &[u32], seen: &mut Vec<bool>, fresh: &mut Vec<u32>| {
            for &h in hits {
                if h != MISS && !std::mem::replace(&mut seen[h as usize], true) {
                    fresh.push(h);
                }
            }
        };
        for v in views {
            mark(&v.hits, &mut seen, &mut fresh);
        }
        // Light sources count even if no ray found them.
        for (t, &(o, first, n)) in self.info.iter().enumerate() {
            let e = self.objects[o as usize].source.instance.shines();
            if e[0].max(e[1]).max(e[2]) > 0.0 && self.tris[t].e1 != self.tris[t].e2 {
                let ids: Vec<u32> = (first * 2..(first + n * n) * 2).collect();
                mark(&ids, &mut seen, &mut fresh);
            }
        }
        // A few patches in every cell, seen or not.
        if everywhere {
            let mut count: Quick<([i32; 3], u8), u32> = Quick::default();
            // Fine meshes have more patches than it takes.
            let step = self.patch_tri.len().div_ceil(400_000);
            for patch in (0..self.patch_tri.len()).step_by(step) {
                let (tri, u, v) = self.patch_center(patch as u32);
                let t = &self.tris[tri as usize];
                let pos = t.v0 + t.e1 * u + t.e2 * v;
                let n = self.geometric(tri);
                for side in 0..2 {
                    let key = cell_of(pos, if side == 0 { n } else { -n }, size);
                    let c = count.entry(key).or_default();
                    *c += 1;
                    // Now and then a later one, so they do not all lie in one corner.
                    if *c <= 4 || c.is_power_of_two() {
                        mark(&[patch as u32 * 2 + side], &mut seen, &mut fresh);
                    }
                }
            }
        }
        let mut more: Vec<Vec<More>> = Vec::new();
        // Cells cast rays that hit patches nothing hit before, which may need new cells.
        while !fresh.is_empty() {
            let mut new: Vec<Lit> = par::map(fresh.len(), |i| {
                let id = fresh[i];
                let (tri, u, v) = self.patch_center(id / 2);
                let t = &self.tris[tri as usize];
                let pos = t.v0 + t.e1 * u + t.e2 * v;
                let normal = self.geometric(tri) * if id.is_multiple_of(2) { 1.0 } else { -1.0 };
                let (albedo, emission) = self.material(tri, u, v);
                let sets = self.object(tri).source.instance.sets;
                Lit {
                    id,
                    albedo,
                    own: albedo * self.direct(pos, normal, sets, l) + emission,
                    cell: 0,
                    pos,
                    normal,
                }
            });
            // Which patches are found, and when, changes as the camera moves. In this order those
            // that speak for a cell mostly stay the same ones, and so does the light in it.
            new.sort_by_key(|p| {
                p.id.wrapping_mul(0x9e37_79b1)
                    .rotate_left(16)
                    .wrapping_mul(0x85eb_ca6b)
            });
            let first = cells.len();
            let mut order: Vec<([i32; 3], u8)> = Vec::new();
            let mut groups: Quick<([i32; 3], u8), Vec<usize>> = Quick::default();
            for (i, p) in new.iter().enumerate() {
                let key = cell_of(p.pos, p.normal, size);
                let g = groups.entry(key).or_default();
                if g.is_empty() {
                    order.push(key);
                }
                g.push(i);
            }
            let rooms = if paths { PATH_ROOMS } else { ROOMS };
            // Per group: which of its cells each patch goes to, those there already first.
            let split = par::map(order.len(), |g| {
                let old = index.get(&order[g]).map_or(&[][..], |v| v);
                let head = |p: (Vec3, Vec3)| self.head(p.0, p.1, size);
                let mut heads: Vec<Head> = old
                    .iter()
                    .map(|&c| head(cells[c as usize].points[0]))
                    .collect();
                let of: Vec<usize> = groups[&order[g]]
                    .iter()
                    .map(|&i| {
                        let p = head((new[i].pos, new[i].normal));
                        let found = heads.iter().position(|h| self.together(*h, p));
                        found.unwrap_or_else(|| {
                            if heads.len() < rooms {
                                heads.push(p);
                                return heads.len() - 1;
                            }
                            let far = |i: &usize| heads[*i].0.distance_squared(p.0);
                            let near = |a: &usize, b: &usize| far(a).total_cmp(&far(b));
                            (0..heads.len()).min_by(near).unwrap_or(0)
                        })
                    })
                    .collect();
                (heads.len(), of)
            });
            for (key, (n, of)) in order.iter().zip(split) {
                let own = index.entry(*key).or_default();
                while own.len() < n {
                    own.push(cells.len() as u32);
                    cells.push(Cell::default());
                }
                for (&i, k) in groups[key].iter().zip(of) {
                    new[i].cell = own[k];
                }
            }
            for p in &new {
                let c = &mut cells[p.cell as usize];
                if p.cell as usize >= first && c.points.len() < CELL_POINTS * 8 {
                    c.points.push((p.pos, p.normal));
                }
            }
            if first == 0 && !paths {
                for p in &new {
                    out[p.id as usize] = p.own;
                }
                more = views.iter().map(|v| self.more(v, &out)).collect();
            }
            lit.extend(new);
            let rays = if paths { PATH_CELL_RAYS } else { CELL_RAYS };
            par::for_each(&mut cells[first..], |c| {
                c.hits = vec![MISS; rays];
                // Points spread over the cell, each casting a share of the rays.
                let n = c.points.len().min(CELL_POINTS);
                let share = if n >= 4 { rays / 4 } else { rays };
                for (k, hits) in c.hits.chunks_mut(share).enumerate() {
                    let (p, normal) = c.points[k];
                    let turn = hash2((p.x * 977.0 + p.y * 431.0 + p.z * 199.0).to_bits());
                    let f = self.fan(p, normal, normal, turn, l.around, hits);
                    c.sky += f.sky * l.env;
                    c.open += f.open * l.env;
                    c.rays += f.rays;
                }
            });
            fresh.clear();
            if first == 0 {
                for m in more.iter().flatten() {
                    mark(&m.1, &mut seen, &mut fresh);
                }
            }
            for c in &cells[first..] {
                mark(&c.hits, &mut seen, &mut fresh);
            }
        }
        // How often each patch is hit.
        let mut often = vec![0u32; out.len()];
        for h in views.iter().flat_map(|v| &v.hits).filter(|&&h| h != MISS) {
            often[*h as usize] += 1;
        }
        let watch = watching(
            views,
            &cells.iter().map(|c| c.points[0].0).collect::<Vec<_>>(),
        );
        let mut own: Vec<Vec3> = lit.iter().map(|p| p.own).collect();
        let (bright, over, excess) = self.split(&lit, &mut own, &often, &watch);
        for (p, own) in lit.iter_mut().zip(&own) {
            p.own = *own;
            out[p.id as usize] = p.own;
        }
        let glow = |cells: &[Cell], rays: usize| {
            par::map(cells.len(), |i| {
                let (points, hits) = (&cells[i].points, &cells[i].hits);
                let n = points.len().min(CELL_POINTS);
                let all = (0..n).map(|k| {
                    let (p, normal) = points[k];
                    self.bright_light(&bright, p, normal, 0.5, rays, hits.len() as f32)
                });
                let sum = all.fold(Glow::default(), |a, g| {
                    (a.0 + g.0, a.1 + g.1, a.2 + g.2, a.3 + g.3)
                });
                let step = sum.3 / n as f32;
                let part = if n >= 4 { hits.len() / 4 } else { hits.len() };
                let found: Vec3 = hits
                    .chunks(part)
                    .enumerate()
                    .flat_map(|(k, some)| {
                        let (p, normal) = points[k];
                        let rays = hits.len() as f32;
                        let excess = &excess;
                        let some = some.iter().filter(|h| **h != MISS);
                        some.map(move |h| excess.along(*h, p, normal, step, rays))
                    })
                    .sum();
                let found = found / cells[i].rays.max(1.0);
                (sum.0 / n as f32 + found, sum.1, sum.2, step)
            })
        };
        let mut glows = glow(&cells, BRIGHT_RAYS / 4);
        if mostly_hidden(&glows) {
            let most = if paths {
                PATH_BRIGHT_RAYS_HIDDEN
            } else {
                BRIGHT_RAYS_HIDDEN
            };
            glows = glow(&cells, most / 4);
        }
        cells
            .iter_mut()
            .zip(glows)
            .for_each(|(c, g)| c.bright = g.0);
        // Light arriving in each cell from other surfaces.
        let gather = |out: &[Vec3]| {
            par::map(cells.len(), |i| {
                let c = &cells[i];
                let sum: Vec3 = c
                    .hits
                    .iter()
                    .filter(|&&h| h != MISS)
                    .map(|&h| out[h as usize])
                    .sum();
                sum / c.rays.max(1.0) + c.bright
            })
        };
        for _ in 0..BOUNCES {
            let mut arriving = gather(&out);
            for (a, c) in arriving.iter_mut().zip(&cells) {
                *a += c.sky / c.rays.max(1.0);
            }
            for p in &lit {
                out[p.id as usize] = p.own + p.albedo * arriving[p.cell as usize];
            }
        }
        let mut around = Around::default();
        let mut light: Vec<[f32; 4]> = Vec::new();
        if everywhere && !cells.is_empty() {
            let bounced = gather(&out);
            light = bounced
                .iter()
                .zip(&cells)
                .map(|(b, c)| {
                    let open = luminance(c.open);
                    let sky = if open > 0.0 {
                        luminance(c.sky) / open
                    } else {
                        0.0
                    };
                    b.extend(sky).to_array()
                })
                .collect();
            for c in &light {
                for (m, v) in around.mean.iter_mut().zip(c) {
                    *m += v / light.len() as f32;
                }
            }
            around.size = size;
            let mut rooms = vec![NOWHERE; out.len()];
            for p in &lit {
                rooms[p.id as usize] = p.cell;
            }
            around.rooms = rooms.into_iter().map(AtomicU32::new).collect();
            let usual = luminance(Vec3::from_slice(&around.mean));
            let heads = par::map(cells.len(), |i| {
                let (p, n) = cells[i].points[0];
                self.head(p, n, size)
            });
            let places: Vec<_> = index.iter().collect();
            let made = par::map(places.len(), |i| {
                let (k, own) = places[i];
                let spot = |&i: &u32| Spot {
                    head: heads[i as usize],
                    light: light[i as usize],
                    cell: i,
                    alike: false,
                };
                let mut spots: Vec<Spot> = own.iter().map(spot).collect();
                // No need to look for walls where it makes no difference.
                let level = |s: &Spot| luminance(Vec3::from_slice(&s.light));
                let (lo, hi) = spots.iter().fold((f32::MAX, 0.0f32), |(lo, hi), s| {
                    (lo.min(level(s)), hi.max(level(s)))
                });
                if spots.len() > 1 && hi - lo < (0.2 * hi).max(0.05 * usual) {
                    let n = spots.len() as f32;
                    let mut mean = [0.0; 4];
                    for s in &spots {
                        mean.iter_mut().zip(s.light).for_each(|(m, v)| *m += v / n);
                    }
                    spots.truncate(1);
                    spots[0].light = mean;
                    spots[0].alike = true;
                }
                (*k, spots)
            });
            around.cells = made.into_iter().collect();
            around.heads = heads;
            around.lights = light.clone();
            around.open = (0..OPEN).map(|_| AtomicU64::new(u64::MAX)).collect();
        }
        // With all light in place, more may be bright: a lantern glows inside.
        let mut all: Vec<Vec3> = lit.iter().map(|p| out[p.id as usize]).collect();
        all.iter_mut().zip(over).for_each(|(a, o)| *a += o);
        if everywhere {
            around.whole = vec![Vec3::NEG_ONE; out.len()];
            // In things smaller than a cell the light may be far stronger than around them, and
            // is known too roughly to be the last word on what comes out.
            let level = |light: &[f32; 4]| luminance(Vec3::from_slice(light));
            let usual = level(&around.mean);
            let rough: Vec<bool> = light.iter().map(|c| level(c) > 5.0 * usual).collect();
            for (p, v) in lit
                .iter()
                .zip(&all)
                .filter(|(p, _)| !rough[p.cell as usize])
            {
                around.whole[p.id as usize] = *v;
            }
        }
        let (bright, _, excess) = self.split(&lit, &mut all, &often, &watch);
        for (p, v) in lit.iter().zip(all) {
            out[p.id as usize] = v;
        }
        more.resize_with(if paths { 0 } else { views.len() }, Vec::new);
        (out, bright, around, more, excess)
    }

    /// Split off what exceeds an ordinary level, a few times the average, from the light
    /// `values` leaving the patches: as points that carry it, and how much it is per patch.
    fn split(
        &self,
        lit: &[Lit],
        values: &mut [Vec3],
        often: &[u32],
        watch: &[Vec3],
    ) -> (Vec<Bright>, Vec<Vec3>, Excess) {
        let mut level = (0.0f64, 1e-9f64);
        for (p, v) in lit.iter().zip(&*values) {
            let k = f64::from(often[p.id as usize]);
            level.0 += k * f64::from(luminance(*v).min(1.0));
            level.1 += k;
        }
        let size = self.radius * 0.02;
        let limit = (4.0 * level.0 / level.1).max(0.05) as f32;
        let mut excess = Vec::new();
        let over = lit.iter().zip(values).map(|(p, v)| {
            let lum = luminance(*v);
            if lum <= limit {
                return Vec3::ZERO;
            }
            let kept = *v * (limit / lum);
            let tri = self.patch_tri[p.id as usize / 2] as usize;
            let (_, _, n) = self.info[tri];
            let t = &self.tris[tri];
            let area = t.e1.cross(t.e2).length() * 0.5 / (n * n) as f32;
            let over = *v - kept;
            let one = Over {
                pos: p.pos,
                normal: p.normal,
                over,
                area,
                sides: self.patch_sides(p.id / 2),
                ..Over::default()
            };
            excess.push((p.id, one));
            *v = kept;
            over
        });
        let over = over.collect();
        // Points are picked at even steps through this list. Patches are found in the order rays
        // hit them, and the two sides of one are neighbours, so without sorting the share each
        // side gets would vary with the view.
        excess.sort_unstable_by_key(|(id, _)| (id % 2, *id));
        let mut out = Excess {
            of: vec![NOWHERE; self.patch_tri.len() * 2],
            ..Excess::default()
        };
        for (i, (id, _)) in excess.iter().enumerate() {
            out.of[*id as usize] = i as u32;
        }
        out.all = excess.into_iter().map(|(_, o)| o).collect();
        let near = par::map(out.all.len(), |i| {
            let o = &out.all[i];
            // How much of its light gets to where it is looked for, walls aside.
            let one = |at: &Vec3| {
                let to = *at - o.pos;
                let d2 = to.length_squared();
                (to.dot(o.normal).max(0.0) / d2.sqrt().max(1e-9) + 0.05) / (d2 + size * size)
            };
            watch.iter().map(one).sum::<f32>()
        });
        let power = |o: &Over| luminance(o.over) * o.area;
        let all: f32 = out.all.iter().map(power).sum();
        let mean = out
            .all
            .iter()
            .zip(&near)
            .map(|(o, k)| power(o) * k)
            .sum::<f32>()
            / all;
        for (o, near) in out.all.iter_mut().zip(near) {
            // Some for what lights places the camera sees only by way of others.
            o.worth = if mean > 0.0 {
                0.2 + 0.8 * near / mean
            } else {
                1.0
            };
        }
        let points = bright_points(&mut out.all);
        (points, over, out)
    }

    /// A surface point with the room above it, up to `most`.
    fn head(&self, pos: Vec3, normal: Vec3, most: f32) -> Head {
        let org = pos + normal * self.skin(pos);
        let hit = self.trace(org, normal, most, false, false);
        (pos, normal, hit.map_or(most, |h| h.t))
    }

    /// Whether two points that face much the same way get
    /// much the same light: nothing stands between them. Looked at from a little above, so that
    /// a bend of the surface is no wall.
    fn together(&self, a: Head, b: Head) -> bool {
        // Little gets into a narrow gap, such as the one round a door, whatever lies before it.
        let (less, room) = (a.2.min(b.2), a.2.max(b.2));
        if less < self.radius * 3e-3 && room > 4.0 * less {
            return false;
        }
        let up = a.0.distance(b.0) * 0.5;
        let [from, to] = [a, b].map(|(p, n, room)| p + n * (up.min(room * 0.5) + self.skin(p)));
        let way = to - from;
        let d = way.length();
        // A wall with holes is one too.
        let wall = |h: &crate::bvh::Hit| {
            let o = self.object(h.tri);
            !o.clear && !o.blends && !o.loose
        };
        d < self.radius * 1e-5 || self.grove.trace(from, way / d, d, true, wall).is_none()
    }

    /// Reflected share of light and emitted light at a point, both scaled by how solid the
    /// surface is. Metal counts as reflecting its colour in every direction.
    fn material(&self, tri: u32, u: f32, v: f32) -> (Vec3, Vec3) {
        let s = &self.objects[self.info[tri as usize].0 as usize].source;
        let uv = self.uv(tri, u, v);
        let texel = |t: &Option<Arc<SmallTexture>>| {
            t.as_ref()
                .map_or(Vec3::ONE, |t| Vec3::from_slice(&t.at(uv)))
        };
        let cover = self.cover(tri, u, v);
        let base = Vec3::from_slice(&s.instance.base_color) * self.tint(tri, u, v);
        let base = base.min(Vec3::splat(0.95));
        let emission = Vec3::from_slice(&s.instance.shines()) * texel(&s.emissive_texture);
        (base * texel(&s.base_texture) * cover, emission * cover)
    }
}

/// The one of these shares that `left` falls into, and how far.
fn pick(shares: impl Iterator<Item = f32>, mut left: f32) -> Option<(usize, f32)> {
    let mut last = None;
    for (i, w) in shares.enumerate().filter(|(_, w)| *w > 0.0) {
        last = Some((i, left.min(w)));
        if left < w {
            break;
        }
        left -= w;
    }
    last
}

/// A map whose keys are places in the scene: nobody chooses them to be slow, so a quick mix of
/// their bits will do.
type Quick<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Mix>>;

#[derive(Default)]
struct Mix(u64);

impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        // The map uses the lowest and the highest bits.
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.write_u64(v.into());
    }

    fn write_u32(&mut self, v: u32) {
        self.write_u64(v.into());
    }

    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }

    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(23) ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// Grid cell of side `size` holding a surface point, and the axis side the surface faces most.
fn cell_of(pos: Vec3, normal: Vec3, size: f32) -> ([i32; 3], u8) {
    let a = normal.abs();
    let axis = if a.x >= a.y && a.x >= a.z {
        0
    } else if a.y >= a.z {
        1
    } else {
        2
    };
    let face = axis as u8 * 2 + (normal[axis] < 0.0) as u8;
    ((pos / size).floor().as_ivec3().to_array(), face)
}

/// Light from the bright points at a place, and how many of the shadow rays to them arrived.
type Glow = (Vec3, u32, u32, f32);

/// Whether few of the rays to the bright points arrive. Each then carries a lot: blotches,
/// unless there are more of them.
fn mostly_hidden(glows: &[Glow]) -> bool {
    let (seen, cast) = glows.iter().fold((0, 0), |a, g| (a.0 + g.1, a.1 + g.2));
    seen > 0 && seen * 3 < cast
}

#[derive(Clone, Copy, Default)]
struct Lit {
    /// Patch x 2 + side.
    id: u32,
    albedo: Vec3,
    /// Direct light x albedo + emission.
    own: Vec3,
    cell: u32,
    pos: Vec3,
    normal: Vec3,
}

/// Some of the places light is looked for, evenly picked: what the views see, or all there is
/// where no view asks.
fn watching(views: &[View], cells: &[Vec3]) -> Vec<Vec3> {
    let some = |n: usize| (0..n).step_by(n.div_ceil(WATCHING).max(1));
    let samples: Vec<Vec3> = (views.iter())
        .flat_map(|v| v.samples.iter().map(|s| s.pos))
        .collect();
    let seen = some(samples.len()).map(|i| samples[i]);
    let rest = some(if samples.is_empty() { cells.len() } else { 0 }).map(|i| cells[i]);
    seen.chain(rest).collect()
}

/// `BRIGHT_POINTS` points for bright patches, more of them where they are worth more. Notes for
/// each patch what a point picked from it stands for.
fn bright_points(patches: &mut [Over]) -> Vec<Bright> {
    let count = |p: &Over| luminance(p.over) * p.area * p.worth;
    let step = patches.iter().map(count).sum::<f32>() / BRIGHT_POINTS as f32;
    let mut out = Vec::with_capacity(BRIGHT_POINTS);
    if step <= 0.0 {
        return out;
    }
    let (mut acc, mut next) = (0.0, step * 0.5);
    for p in patches {
        acc += count(p);
        p.stands = step / (luminance(p.over) * p.worth);
        while next < acc && out.len() < BRIGHT_POINTS {
            next += step;
            // Not all in the middle: the middles of a lantern's walls may all lie behind its holes.
            let (u, v) = spread(out.len(), BRIGHT_POINTS, (0.5, 0.5));
            let (u, v) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
            let [a, b] = p.sides;
            out.push(Bright {
                pos: p.pos + a * (u - 1.0 / 3.0) + b * (v - 1.0 / 3.0),
                normal: p.normal,
                flux: p.over * p.stands,
                power: luminance(p.over) * p.stands,
                area: p.stands,
            });
        }
    }
    out
}

/// Texel that grid cell `i` stands for: its middle, kept inside the image.
fn grid_point(i: usize, cols: usize, step: usize, w: usize, h: usize) -> (usize, usize) {
    (
        (i % cols * step + step / 2).min(w - 1),
        (i / cols * step + step / 2).min(h - 1),
    )
}

impl View {
    /// Call `f` with each gather point that reaches a texel and its weight; returns the sum
    /// of the weights.
    fn blend(&self, t: &Texel, x: usize, y: usize, mut f: impl FnMut(usize, f32)) -> f32 {
        let cols = (self.width as usize).div_ceil(TILE);
        let rows = (self.height as usize).div_ceil(TILE);
        let (cx, cy) = (x / TILE, y / TILE);
        let mut sum = 0.0;
        for ty in cy.saturating_sub(1)..(cy + 2).min(rows) {
            for tx in cx.saturating_sub(1)..(cx + 2).min(cols) {
                for &i in &self.tiles[ty * cols + tx] {
                    let s = &self.samples[i as usize];
                    let d = t.pos - s.pos;
                    let facing = 1.0 - t.normal.dot(s.normal);
                    // Off the sample's plane, light changes sooner.
                    let off = d.dot(s.normal).abs() * 3.0;
                    let far = (d.length() + off) / s.reach;
                    let w = 1.0 - far.max((facing.max(0.0) * 6.0).sqrt());
                    if w > 0.0 {
                        let w = w * w;
                        f(i as usize, w);
                        sum += w;
                    }
                }
            }
        }
        sum
    }

    /// Weighted mean of the values of the gather points that reach a texel.
    fn average(&self, t: &Texel, x: usize, y: usize, values: &[[f32; 4]]) -> [f32; 4] {
        let mut v = [0.0f32; 4];
        let sum = self.blend(t, x, y, |s, k| {
            for (a, b) in v.iter_mut().zip(values[s]) {
                *a += b * k;
            }
        });
        v.map(|c| c / sum.max(1e-9))
    }

    /// Value at a texel of the plane that fits those of the gather points that reach it best. Their
    /// mean would stay the same round every point and change between them: steps in what is an
    /// even slope.
    fn slope(&self, t: &Texel, x: usize, y: usize, values: &[[f32; 4]]) -> [f32; 4] {
        let (across, along) = t.normal.any_orthonormal_pair();
        let unit = 1.0 / (t.size * TILE as f32);
        // Sums of weights times 1, u and v, by 1, u and v and by the values.
        let (mut by, mut of) = (Mat3::ZERO, [Vec3::ZERO; 4]);
        let (mut low, mut high) = ([f32::INFINITY; 4], [f32::NEG_INFINITY; 4]);
        self.blend(t, x, y, |s, w| {
            let d = (self.samples[s].pos - t.pos) * unit;
            let at = Vec3::new(1.0, d.dot(across), d.dot(along));
            let k = at * w;
            by += Mat3::from_cols(k, k * at.y, k * at.z);
            for (c, v) in values[s].into_iter().enumerate() {
                of[c] += k * v;
                low[c] = low[c].min(v);
                high[c] = high[c].max(v);
            }
        });
        // Points in one line or a single one say nothing of the slope.
        let flat = (by.y_axis.y + by.z_axis.z) * slope_ridge() + by.x_axis.x * 1e-4 + 1e-12;
        by.y_axis.y += flat;
        by.z_axis.z += flat;
        let first = by.inverse().x_axis;
        std::array::from_fn(|c| match low[c] <= high[c] {
            true => first.dot(of[c]).clamp(low[c], high[c]),
            false => 0.0,
        })
    }

    fn image(
        &self,
        scene: &Scene,
        radiance: &[Vec3],
        more: &[More],
        (bright, excess): (&[Bright], &Excess),
        l: &Lighting,
        old: Option<&Held>,
    ) -> (Image, Found) {
        let (w, h) = (self.width as usize, self.height as usize);
        let glow = |rays: usize| {
            par::map(self.samples.len(), |i| {
                let s = &self.samples[i];
                scene.bright_light(bright, s.pos, s.normal, s.turn, rays, RAYS as f32)
            })
        };
        let mut glows = glow(BRIGHT_RAYS);
        if mostly_hidden(&glows) {
            glows = glow(BRIGHT_RAYS_HIDDEN);
        }
        let mut values: Vec<[f32; 4]> = par::map(self.samples.len(), |i| {
            let s = &self.samples[i];
            let sent = |hits: &[u32]| -> Vec3 {
                let hits = hits.iter().filter(|&&h| h != MISS);
                let over = |h| excess.along(h, s.pos, s.normal, glows[i].3, RAYS as f32);
                hits.map(|&h| radiance[h as usize] + over(h)).sum()
            };
            let hits = &self.hits[i * RAYS..(i + 1) * RAYS];
            let mut sum = sent(hits);
            if let Some((parts, rays)) = more.get(i) {
                for (k, rays) in parts.iter().zip(rays.chunks_exact(WINDOW_RAYS)) {
                    // The mean of all rays through this part in place of the one.
                    let one = sent(&[hits[*k as usize]]);
                    sum += (one + sent(rays)) / (WINDOW_RAYS + 1) as f32 - one;
                }
            }
            (sum / s.rays.max(1.0) + glows[i].0)
                .extend(s.sky)
                .to_array()
        });
        // Average neighbouring points: their rays complement each other. Close to a wall points lie
        // far closer together than the light on it changes.
        values = par::map(self.samples.len(), |i| self.level_out(i, &values));
        for _ in 0..2 {
            values = par::map(self.samples.len(), |i| {
                let s = &self.samples[i];
                let (x, y) = (s.at[0] as usize, s.at[1] as usize);
                if slope_mode() > 1 {
                    return self.slope(&self.texels[y * w + x], x, y, &values);
                }
                self.average(&self.texels[y * w + x], x, y, &values)
            });
        }
        let mut count = vec![1.0f32; values.len()];
        if let Some(old) = old {
            let both = par::map(self.samples.len(), |i| {
                let s = &self.samples[i];
                let t = &self.texels[s.at[1] as usize * w + s.at[0] as usize];
                let new = values[i];
                let Some((was, n)) = old.at(t, l.exposure as f32) else {
                    return (new, 1.0);
                };
                // Far from what it was: a lamp went on, a door opened.
                let level = |c: &[f32; 4]| luminance(Vec3::from_slice(c)) + c[3] * l.env;
                let (a, b) = (level(&new), level(&was));
                let off = (a - b).abs() / a.max(b).max(1e-6);
                let sure = 1.0 - ((off - 0.35) / 0.3).clamp(0.0, 1.0);
                let n = (n * sure).min(PICTURES - 1.0);
                let part = 1.0 / (n + 1.0);
                let mut v = was;
                v.iter_mut()
                    .zip(new)
                    .for_each(|(v, new)| *v += (new - *v) * part);
                (v, n + 1.0)
            });
            (values, count) = both.into_iter().unzip();
        }
        let light = par::map(w * h, |i| {
            let t = &self.texels[i];
            if t.normal == Vec3::ZERO {
                return [0.0; 4];
            }
            if slope_mode() > 0 {
                return self.slope(t, i % w, i / w, &values);
            }
            self.average(t, i % w, i / w, &values)
        });
        (self.finish(scene, light, l), (values, count))
    }

    /// Mean of the values of the gather points around point `i`, as far as light changes slowly.
    fn level_out(&self, i: usize, values: &[[f32; 4]]) -> [f32; 4] {
        let s = &self.samples[i];
        let own = &self.texels[s.at[1] as usize * self.width as usize + s.at[0] as usize];
        let wide = s.calm.min(own.size * (TILE * WIDE) as f32);
        if wide <= s.reach {
            return values[i];
        }
        let cols = (self.width as usize).div_ceil(TILE);
        let rows = (self.height as usize).div_ceil(TILE);
        let (cx, cy) = (s.at[0] as usize / TILE, s.at[1] as usize / TILE);
        let (mut v, mut sum) = ([0.0f32; 4], 0.0);
        for ty in cy.saturating_sub(WIDE)..(cy + WIDE + 1).min(rows) {
            for tx in cx.saturating_sub(WIDE)..(cx + WIDE + 1).min(cols) {
                for &k in &self.tiles[ty * cols + tx] {
                    let o = &self.samples[k as usize];
                    let d = o.pos - s.pos;
                    let off = d.dot(s.normal).abs() * 8.0;
                    let facing = (1.0 - o.normal.dot(s.normal)).max(0.0);
                    // One in a corner knows nothing of the open wall.
                    let far = (d.length() + off) / wide.min(o.calm.max(o.reach));
                    let w = 1.0 - far.max((facing * 20.0).sqrt());
                    if w > 0.0 {
                        let w = w * w;
                        v.iter_mut()
                            .zip(values[k as usize])
                            .for_each(|(a, b)| *a += b * w);
                        sum += w;
                    }
                }
            }
        }
        if sum > 0.0 {
            v.map(|c| c / sum)
        } else {
            values[i]
        }
    }

    /// Texels within `reach` of texel `i`, itself included.
    fn nearby(&self, i: usize, reach: usize) -> impl Iterator<Item = usize> {
        let (w, h) = (self.width as usize, self.height as usize);
        let (x, y) = (i % w, i / w);
        (y.saturating_sub(reach)..(y + reach + 1).min(h)).flat_map(move |v| {
            (x.saturating_sub(reach)..(x + reach + 1).min(w)).map(move |u| v * w + u)
        })
    }

    /// Average of the values around texel `i` on the same surface. Values further off than
    /// the `noise` their rays leave lie across an edge and count less.
    fn even_out(&self, i: usize, value: impl Fn(usize) -> Option<Vec3>, noise: f32) -> Vec3 {
        let t = &self.texels[i];
        let Some(c) = value(i) else { return Vec3::ONE };
        let (mut sum, mut total) = (Vec3::ZERO, 0.0);
        for k in self.nearby(i, 2) {
            let (Some(d), u) = (value(k), &self.texels[k]) else {
                continue;
            };
            let off = (u.pos - t.pos).dot(t.normal).abs();
            if u.normal.dot(t.normal) < 0.95 || off > t.size {
                continue;
            }
            let step = (d - c).abs().max_element() / noise;
            let k = (-step * step).exp();
            sum += d * k;
            total += k;
        }
        sum / total
    }

    /// Share of an area light's light that arrives at each texel: a few rays each, more where
    /// those of nearby texels disagree, then an average over the surface that keeps edges.
    fn panel_shadow(&self, scene: &Scene, p: &Panel) -> Vec<[f32; 4]> {
        let w = self.width as usize;
        let cast = |i: usize, rays: usize| {
            let t = &self.texels[i];
            if t.normal == Vec3::ZERO || !p.reaches(t.pos, t.normal) {
                return None;
            }
            let turn = lattice(i % w, i / w);
            Some(scene.panel_share(p, t.pos, t.normal, turn, rays, rays))
        };
        let first = par::map(self.texels.len(), |i| cast(i, PANEL_RAYS));
        let edge = par::map(self.texels.len(), |i| {
            first[i].is_some_and(|c| {
                self.nearby(i, 2).any(|k| {
                    first[k].is_some_and(|d| d != c || (d != Vec3::ONE && d != Vec3::ZERO))
                })
            })
        });
        let share = par::map(self.texels.len(), |i| {
            if edge[i] {
                cast(i, PANEL_RAYS_EDGE)
            } else {
                first[i]
            }
        });
        par::map(self.texels.len(), |i| {
            let Some(c) = share[i] else {
                return [1.0; 4];
            };
            if !edge[i] {
                return c.extend(1.0).to_array();
            }
            self.even_out(i, |k| share[k], 0.12).extend(1.0).to_array()
        })
    }

    /// The image with this light (none given: nothing bounced, all of the environment).
    fn finish(&self, scene: &Scene, mut light: Vec<[f32; 4]>, l: &Lighting) -> Image {
        let gathered = !light.is_empty();
        if !gathered {
            light = vec![[0.0, 0.0, 0.0, 1.0]; self.texels.len()];
        }
        let w = self.width as usize;
        let through = if scene.objects.iter().any(|o| o.clear) {
            let one = par::map(self.texels.len(), |i| {
                let t = &self.texels[i];
                let turn = lattice(i % w, i / w);
                (t.normal != Vec3::ZERO).then(|| scene.through(t.pos, t.normal, turn, l, !gathered))
            });
            par::map(self.texels.len(), |i| {
                let c = match one[i] {
                    Some(c) if self.nearby(i, 2).any(|k| one[k].is_some_and(|d| d != c)) => {
                        self.even_out(i, |k| one[k], 0.4)
                    }
                    c => c.unwrap_or(Vec3::ONE),
                };
                c.extend(1.0).to_array()
            })
        } else {
            Vec::new()
        };
        let mut panels = Vec::new();
        for p in l.shadowing().filter(|_| gathered) {
            panels.extend(self.panel_shadow(scene, p));
        }
        let surface = self
            .texels
            .iter()
            .map(|t| t.pos.extend(pack_normal(t.normal)).to_array())
            .collect();
        Image {
            width: self.width,
            height: self.height,
            light,
            surface,
            through,
            panels,
        }
    }
}

/// A unit normal as one number: octahedral, 11 bits a side, plus 1. 0 for no surface.
fn pack_normal(n: Vec3) -> f32 {
    if n == Vec3::ZERO {
        return 0.0;
    }
    let p = n / (n.x.abs() + n.y.abs() + n.z.abs());
    let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
    let (x, y) = if p.z >= 0.0 {
        (p.x, p.y)
    } else {
        ((1.0 - p.y.abs()) * sign(p.x), (1.0 - p.x.abs()) * sign(p.y))
    };
    let q = |v: f32| ((v * 0.5 + 0.5) * 2047.0).round();
    q(x) * 2048.0 + q(y) + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytemuck::Zeroable;

    fn source(positions: Vec<Vec3>, color: [f32; 3], emissive: [f32; 3]) -> Source {
        let n = positions.len();
        let mut instance = Instance::zeroed();
        instance.model = Mat4::IDENTITY.to_cols_array_2d();
        instance.normal = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        instance.base_color = [color[0], color[1], color[2], 1.0];
        instance.params = [0.0, 0.5, 1.0, -1.0];
        instance.emissive = [emissive[0], emissive[1], emissive[2], 0.0];
        instance.tint = !0;
        instance.object_id = 1;
        let normals = positions
            .chunks(3)
            .flat_map(|t| [(t[1] - t[0]).cross(t[2] - t[0]).normalize().to_array(); 3])
            .collect();
        Source {
            mesh: Arc::new(DrawMesh {
                positions: positions.iter().map(|p| p.to_array()).collect(),
                normals,
                uvs: vec![[0.0; 2]; n],
                colors: Vec::new(),
                indices: (0..n as u32).collect(),
                triangle_face: vec![0; n / 3],
                source_vertex: (0..n as u32).collect(),
            }),
            instance,
            skin: None,
            place: None,
            base_texture: None,
            emissive_texture: None,
            maps: Maps::default(),
            absorbs: None,
            fade: (0, 1.0),
            fine: true,
        }
    }

    /// Triangles of a unit sphere.
    fn sphere() -> Vec<[Vec3; 3]> {
        let (rows, cols) = (24, 48);
        let at = |i: usize, j: usize| {
            let a = std::f32::consts::PI * i as f32 / rows as f32;
            let b = std::f32::consts::TAU * j as f32 / cols as f32;
            Vec3::new(a.sin() * b.cos(), a.cos(), a.sin() * b.sin())
        };
        let mut out = Vec::new();
        for i in 0..rows {
            for j in 0..cols {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                if i + 1 < rows {
                    out.push([a, b, c]);
                }
                if i > 0 {
                    out.push([a, c, d]);
                }
            }
        }
        out
    }

    fn look(eye: DVec3, to: DVec3) -> DMat4 {
        DMat4::perspective_rh(1.2, 1.0, 0.01, 100.0) * DMat4::look_at_rh(eye, to, DVec3::Y)
    }

    const DARK: Lighting = Lighting {
        lights: &[],
        exposure: 1.0,
        env: 1.0,
        around: sky::Around::None,
        air: crate::haze::Air {
            takes: 0.0,
            thins: 0.0,
            tint: glam::Vec4::ZERO,
        },
        near: &[],
        panels: &[],
        shapes: &[],
        clouds: None,
    };

    #[test]
    fn hair_is_no_wall_but_bricks_and_pierced_shades_are() {
        let quads = |list: Vec<[Vec3; 4]>| {
            let corners = list
                .iter()
                .flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]]);
            source(corners.collect(), [0.5; 3], [0.0; 3]).mesh
        };
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        // Strands of four pieces each, 3 mm wide and 20 cm long.
        let strand = |i: usize, wide: f32| {
            let at = x * (i % 20) as f32 * 0.01 + z * (i / 20) as f32 * 0.01;
            (0..4).map(move |k| {
                let (a, b) = (y * k as f32 * 0.05, y * (k + 1) as f32 * 0.05);
                [at + a, at + x * wide + a, at + x * wide + b, at + b]
            })
        };
        let tuft = |wide: f32| quads((0..200).flat_map(|i| strand(i, wide)).collect());
        assert!(is_loose(&tuft(0.003), false));
        // Wide ones only if a picture cuts holes into them.
        assert!(!is_loose(&tuft(0.04), false) && is_loose(&tuft(0.04), true));
        let brick = |i: usize| {
            let o = x * (i % 20) as f32 * 0.3 + y * (i / 20) as f32 * 0.1;
            let (a, b, c) = (x * 0.28, y * 0.09, z * 0.1);
            [
                [o, o + b, o + a + b, o + a],
                [o + c, o + a + c, o + a + b + c, o + b + c],
                [o, o + a, o + a + c, o + c],
                [o + b, o + b + c, o + a + b + c, o + a + b],
                [o, o + c, o + b + c, o + b],
                [o + a, o + a + b, o + a + b + c, o + a + c],
            ]
        };
        assert!(!is_loose(&quads((0..200).flat_map(brick).collect()), true));
        let round = |i: usize| {
            let p = |k: usize| {
                let a = k as f32 / 64.0 * std::f32::consts::TAU;
                x * a.cos() * 0.15 + z * a.sin() * 0.15
            };
            let (h, up) = (y * (i / 64) as f32 * 0.02, y * 0.02);
            let (a, b) = (p(i % 64) + h, p((i + 1) % 64) + h);
            [a, b, b + up, a + up]
        };
        assert!(!is_loose(&quads((0..640).map(round).collect()), true));
    }

    /// Inside a sphere every patch lights every point equally, so the exact answer is
    /// known: emission x its share of the area / (1 - albedo).
    #[test]
    fn a_small_source_in_a_closed_sphere_gives_the_exact_light() {
        let (albedo, emission) = (0.6f32, 40.0f32);
        let (mut bright, mut rest) = (Vec::new(), Vec::new());
        let (mut bright_area, mut area) = (0.0, 0.0);
        for t in sphere() {
            let a = (t[1] - t[0]).cross(t[2] - t[0]).length();
            area += a;
            let c = (t[0] + t[1] + t[2]).normalize();
            if c.dot(Vec3::new(0.6, 0.64, 0.48)) > 0.985 {
                bright_area += a;
                bright.extend(t);
            } else {
                rest.extend(t);
            }
        }
        let share = bright_area / area;
        assert!(share > 0.002 && share < 0.02, "{share}");
        let scene = Scene::new(
            vec![
                source(rest, [albedo; 3], [0.0; 3]),
                source(bright, [albedo; 3], [emission; 3]),
            ],
            1.0,
            MAX_TRIANGLES,
            &mut None,
        )
        .unwrap();
        let exact = emission * share / (1.0 - albedo);
        // The direction decides which patches are found first; it must not change the light.
        for to in [
            [-1.0, -0.2, 0.3],
            [0.4, 0.6, -0.7],
            [0.1, -0.9, 0.4],
            [0.7, 0.1, 0.7],
        ] {
            let view = scene.view(
                look(DVec3::ZERO, DVec3::from_array(to)),
                [64, 64],
                sky::Around::None,
                Some(0),
                false,
            );
            let image = &scene.solve(&[view], &DARK, false, &[]).0[0];
            let mean = image.light.iter().map(|l| l[0]).sum::<f32>() / image.light.len() as f32;
            assert!(
                (mean / exact - 1.0).abs() < 0.03,
                "{to:?}: {mean} vs {exact}"
            );
        }
        // What a patch sends to places far off is that light, dimmed.
        let around = scene.solve(&[], &DARK, true, &[]).1;
        let sides = 0..scene.patch_tri.len() as u32 * 2;
        let dull: Vec<f32> = sides
            .filter_map(|side| Some(around.sent(side, 10.0)?.x))
            .filter(|l| *l > 0.0 && *l < emission * 0.5)
            .collect();
        let mean = dull.iter().sum::<f32>() / dull.len() as f32;
        assert!(dull.len() > 100, "{}", dull.len());
        let should = exact * albedo;
        assert!((mean / should - 1.0).abs() < 0.05, "{mean} vs {should}");
        assert!(around.sent(0, 0.01).is_none());
    }

    /// One place drawn at random gives on average what all around give together, also where
    /// a wall stands between them.
    #[test]
    fn one_place_at_a_time_is_right_on_average() {
        let floor = quad(Vec3::new(-2.0, 0.0, 2.0), Vec3::X * 4.0, Vec3::Z * -4.0);
        let wall = quad(Vec3::new(-2.0, 0.0, 2.0), Vec3::Z * -4.0, Vec3::Y * 3.0);
        let screen = quad(Vec3::new(-1.5, 0.0, 2.0), Vec3::Z * -4.0, Vec3::Y * 1.0);
        let scene = Scene::new(
            vec![
                source(floor, [0.5; 3], [0.0; 3]),
                source(wall, [0.0; 3], [1.0, 0.0, 0.0]),
                source(screen, [0.3; 3], [0.0; 3]),
            ],
            3.0,
            MAX_TRIANGLES,
            &mut None,
        )
        .unwrap();
        let lit = Lighting {
            around: sky::Around::Flat,
            ..DARK
        };
        let around = scene.solve(&[], &lit, true, &[]).1;
        for x in [-1.8f32, -1.55, -1.45, -1.2, 0.3, 1.4] {
            let (down, up) = (Vec3::NEG_Y, Vec3::Y);
            let place = Vec3::new(x, 0.0, 0.17);
            let hit = scene
                .trace(place + up * 0.5, down, 1.0, false, true)
                .expect("floor");
            let side = scene.patch_side(&hit, scene.geometric(hit.tri).dot(up) > 0.0);
            let (all, open) = around.at(Some((&scene, side)), place, up);
            let mut sum = Vec3::ZERO;
            let mut sky = 0.0;
            for i in 0..4000 {
                let u = (i as f32 + 0.5) / 4000.0;
                let (c, s) = around.any(&scene, side, place, up, u);
                sum += c / 4000.0;
                sky += s / 4000.0;
            }
            assert!(
                (sum - all).abs().max_element() < 0.01,
                "{x}: {sum} vs {all}"
            );
            assert!((sky - open).abs() < 0.01, "{x}: {sky} vs {open}");
        }
    }

    /// Quad from corner `a` along `u` and `v`; its normal is `u x v`.
    fn quad(a: Vec3, u: Vec3, v: Vec3) -> Vec<Vec3> {
        vec![a, a + u, a + u + v, a, a + u + v, a + v]
    }

    /// A wall lit from behind the camera's view still colours the floor, and a screen
    /// between them stops it. The open sky is seen in full only away from the wall.
    #[test]
    fn light_comes_from_off_screen_and_is_blocked_on_the_way() {
        let floor = quad(Vec3::new(-2.0, 0.0, 2.0), Vec3::X * 4.0, Vec3::Z * -4.0);
        let wall = quad(Vec3::new(-2.0, 0.0, 2.0), Vec3::Z * -4.0, Vec3::Y * 3.0);
        let screen = quad(Vec3::new(-1.5, 0.0, 2.0), Vec3::Z * -4.0, Vec3::Y * 3.0);
        let run = |blocked: bool| {
            let mut sources = vec![
                source(floor.clone(), [0.5; 3], [0.0; 3]),
                source(wall.clone(), [0.0; 3], [1.0, 0.0, 0.0]),
            ];
            if blocked {
                sources.push(source(screen.clone(), [0.0; 3], [0.0; 3]));
            }
            let scene = Scene::new(sources, 3.0, MAX_TRIANGLES, &mut None).unwrap();
            // Straight down on a spot half a metre from the screen: no wall in view.
            let eye = DVec3::new(-1.0, 0.4, 0.0);
            let view = scene.view(
                look(eye, DVec3::new(-1.0, 0.0, 0.001)),
                [32, 32],
                sky::Around::Flat,
                Some(0),
                false,
            );
            let lit = Lighting {
                around: sky::Around::Flat,
                ..DARK
            };
            scene.solve(&[view], &lit, false, &[]).0[0].light[8 * 16 + 8]
        };
        let (open, blocked) = (run(false), run(true));
        assert!(open[0] > 0.15 && open[1] < 0.02, "{open:?}");
        assert!(blocked[0] < 0.01, "{blocked:?}");
        assert!(open[3] > 0.6 && open[3] < 0.9, "{open:?}");
        assert!(blocked[3] < open[3], "{blocked:?}");
    }

    /// A closed tin with a bright bulb in it, on a floor: none of its light gets out, though
    /// it is smaller than a coarse cell.
    #[test]
    fn light_in_a_closed_box_stays_there() {
        let up = |y: f32| Vec3::Y * y;
        let (x, z) = (Vec3::X * 0.3, Vec3::Z * 0.3);
        let corner = Vec3::new(-0.15, 0.0, -0.15);
        let tin = [
            quad(corner + up(0.02), z, x),
            quad(corner + up(0.3), z, x),
            quad(corner, x, up(0.3)),
            quad(corner + z, x, up(0.3)),
            quad(corner, z, up(0.3)),
            quad(corner + x, z, up(0.3)),
        ];
        let bulb = quad(
            Vec3::new(-0.02, 0.15, -0.02),
            Vec3::Z * 0.04,
            Vec3::X * 0.04,
        );
        let floor = quad(Vec3::new(-4.0, 0.0, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0);
        let scene = Scene::new(
            vec![
                source(tin.concat(), [0.8; 3], [0.0; 3]),
                source(bulb, [0.0; 3], [500.0; 3]),
                source(floor, [0.8; 3], [0.0; 3]),
            ],
            5.6,
            MAX_TRIANGLES,
            &mut None,
        )
        .unwrap();
        let view = scene.view(
            look(DVec3::new(0.0, 0.8, 1.6), DVec3::new(0.0, 0.1, 0.0)),
            [48, 48],
            sky::Around::None,
            Some(0),
            false,
        );
        let image = &scene.solve(&[view], &DARK, false, &[]).0[0];
        let most = image.light.iter().map(|c| c[0]).fold(0.0, f32::max);
        assert!(most < 0.05, "{most}");
    }

    /// A skinned triangle is traced where its joints put it, not where it was modelled.
    #[test]
    fn skinned_meshes_are_traced_in_their_pose() {
        let mut s = source(quad(Vec3::ZERO, Vec3::X, Vec3::Y), [1.0; 3], [0.0; 3]);
        // One joint, a quarter turn about Y then two metres up.
        let joint = Mat4::from_translation(Vec3::Y * 2.0)
            * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let vertex = crate::gpu::SkinVertex {
            joints: [0; 4],
            weights: [0.75, 0.25, 0.0, 0.0],
        };
        s.skin = Some((vec![joint], vec![vertex; 6]));
        let scene = Scene::new(vec![s], 1.0, MAX_TRIANGLES, &mut None).unwrap();
        let hit = |org, dir| scene.trace(org, dir, 10.0, false, false);
        assert!(hit(Vec3::new(0.5, 0.5, 3.0), Vec3::NEG_Z).is_none());
        let h = hit(Vec3::new(3.0, 2.5, -0.5), Vec3::NEG_X).unwrap();
        assert!((h.t - 3.0).abs() < 1e-4);
        assert!(scene.smooth(h.tri, h.u, h.v).distance(Vec3::X) < 1e-4);
    }

    #[test]
    fn every_patch_has_its_centre_inside_it() {
        let t = quad(Vec3::ZERO, Vec3::X * 3.0, Vec3::Y * 2.0);
        let scene = Scene::new(
            vec![source(t, [1.0; 3], [0.0; 3])],
            1.0,
            MAX_TRIANGLES,
            &mut None,
        )
        .unwrap();
        assert!(scene.patch_tri.len() > 10_000);
        for p in 0..scene.patch_tri.len() as u32 {
            let (tri, u, v) = scene.patch_center(p);
            assert!(u > 0.0 && v > 0.0 && u + v < 1.0, "{p}: {u} {v}");
            assert_eq!(scene.patch(tri, u, v), p);
        }
    }
}

fn slope_mode() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| std::env::var("SL").map_or(0, |s| s.parse().unwrap()))
}
fn slope_ridge() -> f32 {
    static M: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *M.get_or_init(|| std::env::var("SR").map_or(0.05, |s| s.parse().unwrap()))
}

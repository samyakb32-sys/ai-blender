//! Scene data model: resources (meshes, materials), the transform hierarchy (nodes),
//! lights, cameras and keyframe tracks. All maps are ordered so iteration, hashing and
//! export are deterministic. Values are `Arc`-shared so cloning a scene for a new
//! revision copies no geometry.

use engine3d_geometry::gear::Gear;
use engine3d_geometry::{Aabb, Mesh, TopologyInfo};
use engine3d_protocol::{Axis, BoundsMode, Face, Interpolation, TrackPath};
use glam::{DMat3, DMat4, DQuat, DVec3};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Ticks per frame for track keys. Integer frames map to multiples of this; inserted
/// keys (e.g. when splitting Euler spans) may fall between frames.
pub const TICKS_PER_FRAME: i64 = 960;

/// An immutable mesh resource plus cached derived facts.
#[derive(Debug, Clone)]
pub struct MeshAsset {
    pub mesh: Arc<Mesh>,
    /// BLAKE3 of the canonical mesh encoding; used in the scene hash and caches.
    pub hash: String,
    pub local_bounds: Aabb,
    pub topology: TopologyInfo,
    /// Enclosed volume, for closed meshes.
    pub volume: Option<f64>,
    /// Distinct face tags, sorted.
    pub tags: Vec<String>,
    /// Shapes it takes over time (cloth in motion). `mesh` is its shape at rest.
    pub moves: Option<Arc<Moves>>,
    /// How far each named shape moves every point.
    pub shapes: Option<Arc<Shapes>>,
    /// Its teeth, if it is a gear.
    pub gear: Option<Gear>,
}

/// Offsets from the mesh at rest, by shape name.
pub type Shapes = BTreeMap<String, Vec<[f32; 3]>>;

/// Positions of a mesh at some times, in ticks, rising. Straight lines between them.
#[derive(Debug, Clone, PartialEq)]
pub struct Moves {
    pub keys: Vec<(i64, Vec<[f32; 3]>)>,
    /// A liquid is another mesh at every time, with these faces; it stays as it is until the
    /// next. Empty for what only bends.
    pub skins: Vec<Vec<[u32; 4]>>,
}

/// A liquid's mesh.
pub fn liquid_mesh(points: &[[f32; 3]], quads: &[[u32; 4]]) -> Mesh {
    let face = |q: &[u32; 4]| engine3d_geometry::Face {
        indices: q.to_vec(),
        uvs: Vec::new(),
        tag: Some("liquid".to_owned()),
    };
    Mesh {
        positions: points.iter().map(|p| p.map(f64::from)).collect(),
        faces: quads.iter().map(face).collect(),
        colors: Vec::new(),
        smooth_deg: None,
    }
}

impl Moves {
    /// The keys around a time, and how far it is from the first to the second.
    fn around(&self, ticks: f64) -> (usize, usize, f64) {
        let i = self.keys.partition_point(|k| k.0 as f64 <= ticks);
        if i == 0 || i == self.keys.len() {
            let k = i.saturating_sub(1);
            return (k, k, 0.0);
        }
        if !self.skins.is_empty() {
            return (i - 1, i - 1, 0.0);
        }
        let (a, b) = (self.keys[i - 1].0, self.keys[i].0);
        (i - 1, i, (ticks - a as f64) / (b - a) as f64)
    }

    /// How many points move from each key to the next, if what moves mostly stays where it then
    /// is (tracks in snow): files are small with only those steps in them.
    pub fn stays(&self) -> Option<usize> {
        if !self.skins.is_empty() {
            return None;
        }
        let first = &self.keys.first()?.1;
        let count =
            |a: &[[f32; 3]], b: &[[f32; 3]]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        let steps: usize = (self.keys.windows(2))
            .map(|w| count(&w[0].1, &w[1].1))
            .sum();
        let whole: usize = self.keys.iter().map(|k| count(first, &k.1)).sum();
        (steps * 3 < whole).then_some(steps)
    }

    pub fn at(&self, ticks: f64) -> Vec<[f64; 3]> {
        let (a, b, t) = self.around(ticks);
        let (a, b) = (&self.keys[a].1, &self.keys[b].1);
        let mix = |a: f32, b: f32| f64::from(a) + (f64::from(b) - f64::from(a)) * t;
        a.iter()
            .zip(b)
            .map(|(a, b)| [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])])
            .collect()
    }
}

impl MeshAsset {
    /// A mesh that changes shape. Every key has a position for each of the mesh's.
    pub fn moving(mesh: Mesh, moves: Moves) -> Self {
        let same = |k: &(i64, Vec<[f32; 3]>)| k.1.len() == mesh.positions.len();
        debug_assert!(!moves.skins.is_empty() || moves.keys.iter().all(same));
        let mut asset = Self::new(mesh);
        let mut h = blake3::Hasher::new();
        h.update(asset.hash.as_bytes());
        for v in moves.skins.iter().flatten().flatten() {
            h.update(&v.to_le_bytes());
        }
        for (t, points) in &moves.keys {
            h.update(&t.to_le_bytes());
            for v in points.iter().flatten() {
                h.update(&v.to_le_bytes());
            }
        }
        asset.hash = h.finalize().to_hex()[..32].to_owned();
        asset.moves = Some(Arc::new(moves));
        asset
    }

    /// A mesh with named shapes, each with an offset for every position.
    pub fn shaped(mesh: Mesh, shapes: Shapes) -> Self {
        debug_assert!(shapes.values().all(|s| s.len() == mesh.positions.len()));
        let mut asset = Self::new(mesh);
        let mut h = blake3::Hasher::new();
        h.update(asset.hash.as_bytes());
        for (name, by) in &shapes {
            h.update(&(name.len() as u64).to_le_bytes());
            h.update(name.as_bytes());
            for v in by.iter().flatten() {
                h.update(&v.to_le_bytes());
            }
        }
        asset.hash = h.finalize().to_hex()[..32].to_owned();
        asset.shapes = Some(Arc::new(shapes));
        asset
    }

    /// Positions with shapes on by these weights.
    fn with_shapes(&self, weights: &BTreeMap<&str, f64>) -> Vec<[f64; 3]> {
        let mut points = self.mesh.positions.clone();
        for (name, w) in weights {
            let by = self.shapes.as_ref().and_then(|s| s.get(*name));
            for (p, d) in points.iter_mut().zip(by.into_iter().flatten()) {
                for k in 0..3 {
                    p[k] += w * f64::from(d[k]);
                }
            }
        }
        points
    }

    /// The mesh with shapes on by these weights.
    pub fn in_shape(&self, weights: &BTreeMap<&str, f64>) -> MeshAsset {
        let mut mesh = Mesh::clone(&self.mesh);
        mesh.positions = self.with_shapes(weights);
        let mut h = blake3::Hasher::new();
        h.update(self.hash.as_bytes());
        for (name, w) in weights {
            h.update(name.as_bytes());
            h.update(&w.to_le_bytes());
        }
        MeshAsset {
            hash: h.finalize().to_hex()[..32].to_owned(),
            local_bounds: mesh.local_bounds(),
            topology: self.topology,
            volume: self.topology.closed_manifold.then(|| mesh.volume()),
            tags: self.tags.clone(),
            mesh: Arc::new(mesh),
            moves: None,
            shapes: None,
            gear: None,
        }
    }

    /// Only these faces, shaded as they are among all of them.
    pub fn only(&self, faces: &[usize]) -> MeshAsset {
        let mut mesh = Mesh::clone(&self.mesh);
        let mut h = blake3::Hasher::new();
        h.update(self.hash.as_bytes());
        let mut kept = vec![false; mesh.faces.len()];
        for i in faces {
            h.update(&(*i as u64).to_le_bytes());
            kept[*i] = true;
        }
        for f in mesh.faces.iter_mut().zip(kept).filter(|f| !f.1) {
            let tag = f.0.tag.take().unwrap_or_default();
            f.0.tag = Some(format!("{}{tag}", engine3d_geometry::APART));
        }
        MeshAsset {
            mesh: Arc::new(mesh),
            hash: h.finalize().to_hex()[..32].to_owned(),
            ..self.clone()
        }
    }

    /// The mesh as it is at a time; None if it is always the same.
    pub fn at(&self, ticks: f64) -> Option<MeshAsset> {
        let moves = self.moves.as_ref()?;
        let (a, b, t) = moves.around(ticks);
        let mesh = match moves.skins.get(a) {
            Some(skin) => liquid_mesh(&moves.keys[a].1, skin),
            None => {
                let mut mesh = Mesh::clone(&self.mesh);
                mesh.positions = moves.at(ticks);
                mesh
            }
        };
        let topology = if moves.skins.is_empty() {
            self.topology
        } else {
            mesh.topology()
        };
        let mut h = blake3::Hasher::new();
        h.update(self.hash.as_bytes());
        h.update(&(a as u64).to_le_bytes());
        h.update(&(b as u64).to_le_bytes());
        h.update(&t.to_le_bytes());
        Some(MeshAsset {
            hash: h.finalize().to_hex()[..32].to_owned(),
            local_bounds: mesh.local_bounds(),
            topology,
            volume: topology.closed_manifold.then(|| mesh.volume()),
            tags: self.tags.clone(),
            mesh: Arc::new(mesh),
            moves: None,
            shapes: None,
            gear: None,
        })
    }

    pub fn new(mesh: Mesh) -> Self {
        let bytes = serde_json::to_vec(&mesh).unwrap_or_default();
        let hash = blake3::hash(&bytes).to_hex()[..32].to_owned();
        let local_bounds = mesh.local_bounds();
        let topology = mesh.topology();
        let volume = topology.closed_manifold.then(|| mesh.volume());
        let tags = mesh.tags();
        Self {
            mesh: Arc::new(mesh),
            hash,
            local_bounds,
            topology,
            volume,
            tags,
            moves: None,
            shapes: None,
            gear: None,
        }
    }
}

impl Serialize for MeshAsset {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hash)
    }
}

/// Refractive index of ordinary glass.
pub const DEFAULT_IOR: f64 = 1.5;

// Fields added later are left out at their defaults, so older scenes keep their hash.
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_default_ior(v: &f64) -> bool {
    *v == DEFAULT_IOR
}

/// What a surface has besides colour and gloss: see `Finish` in the import crate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finish {
    pub coat: f64,
    pub coat_roughness: f64,
    pub sheen: [f64; 3],
    pub sheen_roughness: f64,
    /// Metres.
    pub subsurface: f64,
    pub subsurface_color: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "is_zero")]
    pub iridescence: f64,
    #[serde(skip_serializing_if = "is_soap")]
    pub film_nm: [f64; 2],
    #[serde(skip_serializing_if = "is_soapy")]
    pub film_ior: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub dispersion: f64,
}

fn is_soap(v: &[f64; 2]) -> bool {
    *v == engine3d_import::document::FILM_NM
}

fn is_soapy(v: &f64) -> bool {
    *v == engine3d_import::document::FILM_IOR
}

impl Default for Finish {
    fn default() -> Self {
        engine3d_import::document::Finish::default().into()
    }
}

impl From<engine3d_import::document::Finish> for Finish {
    fn from(f: engine3d_import::document::Finish) -> Self {
        Finish {
            coat: f.coat,
            coat_roughness: f.coat_roughness,
            sheen: f.sheen,
            sheen_roughness: f.sheen_roughness,
            subsurface: f.subsurface,
            subsurface_color: f.subsurface_color,
            iridescence: f.iridescence,
            film_nm: f.film_nm,
            film_ior: f.film_ior,
            dispersion: f.dispersion,
        }
    }
}

impl Finish {
    fn is_plain(&self) -> bool {
        *self == Finish::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Material {
    pub base_color: [f64; 4],
    pub metallic: f64,
    pub roughness: f64,
    pub emissive: [f64; 3],
    pub textures: BTreeMap<String, String>,
    pub alpha_cutoff: Option<f64>,
    /// The alpha of the colour's picture blends rather than cuts.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alpha_blend: bool,
    /// Colour that white light has after so many metres inside glass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attenuation: Option<([f64; 3], f64)>,
    /// Share of light let through (glass), 0..1.
    #[serde(skip_serializing_if = "is_zero")]
    pub transmission: f64,
    /// Refractive index of glass.
    #[serde(skip_serializing_if = "is_default_ior")]
    pub ior: f64,
    #[serde(skip_serializing_if = "Finish::is_plain")]
    pub finish: Finish,
    pub double_sided: bool,
    /// Where its pictures lie.
    #[serde(skip_serializing_if = "UvPlace::is_plain", serialize_with = "place")]
    pub place: UvPlace,
}

pub use engine3d_import::document::UvPlace;

fn place<S: Serializer>(p: &UvPlace, s: S) -> Result<S::Ok, S::Error> {
    (p.scale, p.offset, p.turn_deg).serialize(s)
}

impl Default for Material {
    /// Neutral rough dielectric, also used for nodes without a material.
    fn default() -> Self {
        Self {
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            roughness: 0.5,
            emissive: [0.0; 3],
            textures: BTreeMap::new(),
            alpha_cutoff: None,
            alpha_blend: false,
            attenuation: None,
            transmission: 0.0,
            ior: DEFAULT_IOR,
            finish: Finish::default(),
            double_sided: false,
            place: UvPlace::default(),
        }
    }
}

/// A node that has faded, 0 (gone) to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Faded<'a> {
    /// The topmost node that fades: all below it fades as one, without showing its insides.
    pub with: &'a str,
    pub whole: f64,
    /// What the fades between that one and the node leave.
    pub own: f64,
}

impl Material {
    /// Shows what is behind it, unbent.
    pub fn blends(&self) -> bool {
        self.alpha_cutoff.is_none() && (self.alpha_blend || self.base_color[3] < 1.0)
    }
}

/// An encoded image (PNG) with its content hash and size. Decoding happens where it is
/// used (the renderer, GLB export embeds the bytes as they are).
#[derive(Debug, Clone)]
pub struct TextureAsset {
    pub bytes: Arc<Vec<u8>>,
    /// BLAKE3 of the bytes (128-bit hex).
    pub hash: String,
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
    /// Set for a moving picture; the rest is as its first one.
    pub film: Option<Arc<Film>>,
}

/// Pictures that follow one another.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Film {
    /// Each with its hash and the second at which it goes.
    #[serde(serialize_with = "stills")]
    pub stills: Vec<(Arc<Vec<u8>>, String, f64)>,
    /// The scene's frame at which it starts.
    pub from: i64,
    /// Whether it stays at its last picture.
    pub once: bool,
}

fn stills<S: Serializer>(all: &[(Arc<Vec<u8>>, String, f64)], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(all.iter().map(|(_, hash, end)| (hash, end)))
}

impl Serialize for TextureAsset {
    /// Only the hash and size enter the scene hash and canonical form.
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.film {
            None => (&self.hash, self.width, self.height).serialize(s),
            Some(f) => (&self.hash, self.width, self.height, f).serialize(s),
        }
    }
}

/// Largest texture side accepted.
pub const MAX_TEXTURE_SIZE: u32 = 8192;

impl TextureAsset {
    /// A moving picture of PNGs, each with the seconds it stays.
    pub fn from_stills(all: Vec<(Vec<u8>, f64)>, from: i64, once: bool) -> Result<Self, String> {
        let mut out: Option<Self> = None;
        let mut end = 0.0;
        let mut stills = Vec::with_capacity(all.len());
        for (png, seconds) in all {
            let one = Self::from_png(png)?;
            end += seconds;
            stills.push((Arc::clone(&one.bytes), one.hash.clone(), end));
            out.get_or_insert(one);
        }
        let mut out = out.ok_or("no pictures")?;
        if stills.len() > 1 {
            out.film = Some(Arc::new(Film { stills, from, once }));
        }
        Ok(out)
    }

    /// What a moving picture shows so many seconds after its start; `None` if that is what
    /// the asset has already.
    fn shown(&self, seconds: f64) -> Option<Self> {
        let film = self.film.as_ref()?;
        let whole = film.stills.last()?.2;
        let t = if film.once {
            seconds
        } else {
            seconds.max(0.0) % whole
        };
        // A picture that begins at this very time is the one.
        let i = film.stills.partition_point(|s| s.2 <= t + 1e-6);
        let (bytes, hash, _) = &film.stills[i.min(film.stills.len() - 1)];
        (*hash != self.hash).then(|| Self {
            bytes: Arc::clone(bytes),
            hash: hash.clone(),
            film: None,
            ..self.clone()
        })
    }

    /// Validate a PNG by its signature and header. Returns a message on failure.
    pub fn from_png(bytes: Vec<u8>) -> Result<Self, String> {
        const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
        if bytes.len() < 33 || &bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
            return Err("not a PNG file (only PNG textures are supported so far)".into());
        }
        let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if width == 0 || height == 0 || width > MAX_TEXTURE_SIZE || height > MAX_TEXTURE_SIZE {
            return Err(format!(
                "PNG is {width}x{height}; textures must be 1..{MAX_TEXTURE_SIZE} per side"
            ));
        }
        let hash = blake3::hash(&bytes).to_hex()[..32].to_owned();
        Ok(Self {
            film: None,
            bytes: Arc::new(bytes),
            hash,
            width,
            height,
            mime: "image/png",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Trs {
    pub translation: [f64; 3],
    /// XYZW, unit length.
    pub rotation: [f64; 4],
    pub scale: [f64; 3],
}

impl Default for Trs {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}

impl Trs {
    pub fn matrix(&self) -> DMat4 {
        DMat4::from_scale_rotation_translation(
            DVec3::from_array(self.scale),
            DQuat::from_array(self.rotation),
            DVec3::from_array(self.translation),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    pub parent: Option<String>,
    /// Child IDs in insertion order.
    pub children: Vec<String>,
    pub mesh: Option<String>,
    pub material: Option<String>,
    /// Those of faces with these tags, in place of `material`. Left out of the canonical form
    /// when empty, so scenes without them hash as before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub materials: BTreeMap<String, String>,
    pub local: Trs,
    pub visible: bool,
    /// Skin deforming the mesh. Left out of the canonical form when unset, so scenes
    /// without skins hash as before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,
    /// Weights of the mesh's shapes. Left out when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shapes: BTreeMap<String, f64>,
    /// What it was before it broke into the nodes below it. Left out when unset, as above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whole: Option<Whole>,
    /// All below it was made as one thing (`model.create`, a person, an
    /// animal), whose parts may share space. With a mesh of its own: a picture stuck to its parent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub one: bool,
}

/// The mesh a broken node had.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Whole {
    pub mesh: String,
    pub scale: [f64; 3],
}

/// What a moon has besides its light.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Moon {
    /// Share of the disc that is lit, negative with the lit side to the left.
    pub lit: f64,
    /// Width beside the real one.
    pub size: f64,
    /// Lux high in the sky.
    pub lux: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Light {
    Directional {
        /// Unit direction the light travels.
        direction: [f64; 3],
        lux: f64,
        color: [f64; 3],
        shadows: bool,
        /// Set for the moon.
        #[serde(skip_serializing_if = "Option::is_none")]
        moon: Option<Moon>,
    },
    Point {
        position: [f64; 3],
        /// Luminous power; intensity in candela is lumens / (4 pi).
        lumens: f64,
        color: [f64; 3],
        /// Cut-off distance in metres; `None` is unlimited.
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<f64>,
        /// Bulb radius in metres; `None` is the renderer's default. Left out of the
        /// canonical form when unset, so older scenes hash as before.
        #[serde(skip_serializing_if = "Option::is_none")]
        radius: Option<f64>,
        /// Which way how much light goes; `None` is a bare bulb, every way alike.
        #[serde(skip_serializing_if = "Option::is_none")]
        profile: Option<Arc<crate::lamp::Shape>>,
        /// How one with a profile stands: from its own frame, where -Y is ahead, to the world.
        #[serde(skip_serializing_if = "Option::is_none")]
        turn: Option<[f64; 4]>,
        shadows: bool,
    },
    Spot {
        position: [f64; 3],
        /// Unit direction the cone points.
        direction: [f64; 3],
        lumens: f64,
        color: [f64; 3],
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<f64>,
        /// Bulb radius in metres; `None` is the renderer's default. Left out of the
        /// canonical form when unset, so older scenes hash as before.
        #[serde(skip_serializing_if = "Option::is_none")]
        radius: Option<f64>,
        /// Full cone angle in degrees.
        angle_deg: f64,
        /// Edge softness 0..1: the inner cone's half-angle is (1 - blend) of the outer.
        blend: f64,
        shadows: bool,
    },
    /// A rectangle shining from its front.
    Area {
        position: [f64; 3],
        /// Unit direction the front faces.
        direction: [f64; 3],
        /// Width and height in metres.
        size: [f64; 2],
        /// Turn about `direction` in degrees.
        #[serde(skip_serializing_if = "is_zero")]
        roll_deg: f64,
        lumens: f64,
        color: [f64; 3],
        shadows: bool,
        /// Shiny things do not show it.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        unseen: bool,
    },
}

impl Light {
    /// `(position, direction)` of a light that can be aimed: a spot or area light.
    pub fn aim(&self) -> Option<([f64; 3], [f64; 3])> {
        match self {
            Light::Spot {
                position,
                direction,
                ..
            }
            | Light::Area {
                position,
                direction,
                ..
            } => Some((*position, *direction)),
            _ => None,
        }
    }

    /// Where it is, if it is somewhere.
    pub fn place(&self) -> Option<[f64; 3]> {
        match self {
            Light::Directional { .. } => None,
            Light::Point { position, .. }
            | Light::Spot { position, .. }
            | Light::Area { position, .. } => Some(*position),
        }
    }

    /// Rotation of a light that shines along its own -Z. An area light's width runs along
    /// its X and its height along its Y.
    pub fn rotation(&self) -> DQuat {
        match self {
            Light::Point { .. } => DQuat::IDENTITY,
            Light::Directional { direction, .. } | Light::Spot { direction, .. } => {
                DQuat::from_rotation_arc(DVec3::NEG_Z, DVec3::from_array(*direction))
            }
            Light::Area {
                direction,
                roll_deg,
                ..
            } => {
                let back = -DVec3::from_array(*direction);
                let right = DVec3::Y.cross(back);
                let right = if right.length() < 1e-6 {
                    DVec3::X
                } else {
                    right.normalize()
                };
                let turn = DQuat::from_mat3(&DMat3::from_cols(right, back.cross(right), back));
                (turn * DQuat::from_rotation_z(roll_deg.to_radians())).normalize()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Camera {
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub up: [f64; 3],
    pub vertical_fov_deg: f64,
    /// Without perspective: metres from the bottom of the picture to its top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f64>,
    /// Nothing nearer is seen. 0 (without perspective only): everything is, even what is behind
    /// the eye.
    pub near: f64,
    pub far: f64,
    /// The way it takes, in order of time. Empty: it stands still.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<CameraKey>,
    /// Straight from key to key.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub even: bool,
    /// Starts and ends slowly.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gentle: bool,
    /// Found from a film or photo, whose floor is at y = 0 whatever is put there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub filmed: bool,
    /// The picture is this much further to the right and up, in heights of the picture, while
    /// the camera looks the same way (lens shift).
    #[serde(skip_serializing_if = "unmoved")]
    pub shift: [f64; 2],
    /// It stays level, and what it looks at is in the middle by a shift.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upright: bool,
}

fn unmoved(shift: &[f64; 2]) -> bool {
    *shift == [0.0; 2]
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CameraKey {
    pub ticks: i64,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub vertical_fov_deg: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ortho_height: Option<f64>,
    /// What is up in its picture then, if not as for the camera.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<[f64; 3]>,
}

impl Camera {
    /// The camera where it is at a time.
    pub fn at(&self, ticks: Option<f64>) -> Camera {
        let mut cam = self.clone();
        let (Some(t), false) = (ticks, self.moves.is_empty()) else {
            return cam;
        };
        let keys = &self.moves;
        let next = keys.partition_point(|k| k.ticks as f64 <= t);
        let all = |k: &CameraKey| {
            let (e, a) = (k.eye, k.target);
            let high = k.ortho_height.or(self.ortho_height).unwrap_or(0.0);
            let (fov, u) = (k.vertical_fov_deg, k.up.unwrap_or(self.up));
            [
                e[0], e[1], e[2], a[0], a[1], a[2], fov, high, u[0], u[1], u[2],
            ]
        };
        let now = if next == 0 || next == keys.len() {
            all(&keys[next.saturating_sub(1)])
        } else {
            let i = next - 1;
            let (a, b) = (&keys[i], &keys[i + 1]);
            let long = (b.ticks - a.ticks) as f64;
            let u = (t - a.ticks as f64) / long;
            let (va, vb) = (all(a), all(b));
            // Change per tick at a key: over both sides of it.
            let slope = |k: usize| {
                let (lo, hi) = (k.saturating_sub(1), (k + 1).min(keys.len() - 1));
                let end = k == 0 || k == keys.len() - 1;
                if end && self.gentle {
                    return [0.0; 11];
                }
                let time = (keys[hi].ticks - keys[lo].ticks) as f64;
                let (p, q) = (all(&keys[lo]), all(&keys[hi]));
                std::array::from_fn(|c| (q[c] - p[c]) / time)
            };
            let (sa, sb) = (slope(i), slope(i + 1));
            std::array::from_fn(|c| {
                if self.even {
                    return va[c] + (vb[c] - va[c]) * u;
                }
                let (u2, u3) = (u * u, u * u * u);
                va[c] * (2.0 * u3 - 3.0 * u2 + 1.0)
                    + sa[c] * long * (u3 - 2.0 * u2 + u)
                    + vb[c] * (3.0 * u2 - 2.0 * u3)
                    + sb[c] * long * (u3 - u2)
            })
        };
        cam.eye = [now[0], now[1], now[2]];
        cam.target = [now[3], now[4], now[5]];
        if keys.iter().any(|k| k.up.is_some()) {
            cam.up = [now[8], now[9], now[10]];
        }
        // A curve may swing a little beyond its keys.
        cam.vertical_fov_deg = now[6].clamp(1.0, 170.0);
        if cam.ortho_height.is_some() {
            let least = keys
                .iter()
                .filter_map(|k| k.ortho_height)
                .fold(f64::MAX, f64::min);
            cam.ortho_height = Some(now[7].max(least * 0.5));
        }
        // Not where it cannot look anywhere.
        if DVec3::from_array(cam.eye).distance(DVec3::from_array(cam.target)) < 1e-9 {
            cam.target = self.target;
        }
        cam
    }

    /// World-to-view matrix (right-handed, camera looks down -Z).
    pub fn view(&self) -> DMat4 {
        let up = DVec3::from_array(self.up);
        let eye = DVec3::from_array(self.eye);
        match self.level() {
            Some((flat, _)) => DMat4::look_to_rh(eye, flat.normalize(), up),
            None => DMat4::look_at_rh(eye, DVec3::from_array(self.target), up),
        }
    }

    /// For one that stays level: the way to what it looks at along the ground, and how far
    /// that is above it.
    fn level(&self) -> Option<(DVec3, f64)> {
        if !self.upright {
            return None;
        }
        let up = DVec3::from_array(self.up).try_normalize()?;
        let way = DVec3::from_array(self.target) - DVec3::from_array(self.eye);
        let rise = way.dot(up);
        let flat = way - up * rise;
        // Too steep: as any other.
        (flat.length() * Self::STEEPEST >= rise.abs() && flat.length() > 1e-9)
            .then_some((flat, rise))
    }

    /// How far above it what an upright camera looks at may be, for a metre along the ground.
    pub const STEEPEST: f64 = 3.0;

    /// Shift of its picture to the right and up, in heights of the picture.
    pub fn shifted(&self) -> [f64; 2] {
        let [x, y] = self.shift;
        let rise = self
            .level()
            .map_or(0.0, |(flat, rise)| match self.ortho_height {
                Some(high) => rise / high,
                None => {
                    let half = (self.vertical_fov_deg.to_radians() * 0.5).tan();
                    rise / flat.length() / (2.0 * half)
                }
            });
        [x, y + rise]
    }

    /// A plain one in the same place that shows the same: no longer upright, but shifted.
    pub fn settled(&self) -> Camera {
        let (shift, ahead) = (self.shifted(), self.ahead());
        let eye = DVec3::from_array(self.eye);
        let far = (DVec3::from_array(self.target) - eye).dot(ahead);
        Camera {
            target: match self.upright {
                true => (eye + ahead * far).to_array(),
                false => self.target,
            },
            shift,
            upright: false,
            ..self.clone()
        }
    }

    /// Which way it looks.
    pub fn ahead(&self) -> DVec3 {
        if let Some((flat, _)) = self.level() {
            return flat.normalize();
        }
        (DVec3::from_array(self.target) - DVec3::from_array(self.eye)).normalize_or(DVec3::NEG_Z)
    }

    /// View-to-clip matrix with depth in 0..1 (wgpu convention).
    pub fn projection(&self, aspect: f64) -> DMat4 {
        let [right, up] = self.shifted();
        if let Some(high) = self.ortho_height {
            let (x, y) = (high * 0.5 * aspect, high * 0.5);
            let mut m = DMat4::orthographic_rh(-x, x, -y, y, self.near, self.far);
            m.w_axis.x -= right * 2.0 / aspect;
            m.w_axis.y -= up * 2.0;
            return m;
        }
        let mut m = DMat4::perspective_rh(
            self.vertical_fov_deg.to_radians(),
            aspect,
            self.near,
            self.far,
        );
        // What is ahead goes the other way.
        m.z_axis.x += right * 2.0 / aspect;
        m.z_axis.y += up * 2.0;
        m
    }
}

/// Limits of a camera's sight that nobody asked for.
pub const DEFAULT_NEAR: f64 = 0.05;
pub const DEFAULT_FAR: f64 = 1000.0;

/// Most joints in one skin.
pub const MAX_JOINTS: usize = 256;

/// A skin: a mesh bound to joint nodes. Per mesh vertex, up to four joint influences
/// (unused slots have weight 0, weights sum to 1). The world position of a vertex `v` at
/// a pose is `sum_k w_k * joint_world[j_k] * inverse_bind[j_k] * v`.
#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    /// Hash of the mesh the weights belong to (a node using the skin must have it).
    pub mesh_hash: String,
    pub vertex_count: usize,
    pub joints: Vec<String>,
    /// Column-major 4x4 per joint.
    pub inverse_bind: Vec<[f64; 16]>,
    pub joint_indices: Arc<Vec<[u16; 4]>>,
    pub weights: Arc<Vec<[f32; 4]>>,
    /// BLAKE3 of the influences (for the scene hash and GPU caches).
    pub weights_hash: String,
}

impl Skin {
    pub fn new(
        mesh_hash: String,
        joints: Vec<String>,
        inverse_bind: Vec<[f64; 16]>,
        joint_indices: Vec<[u16; 4]>,
        weights: Vec<[f32; 4]>,
    ) -> Self {
        let mut h = blake3::Hasher::new();
        for (j, w) in joint_indices.iter().zip(&weights) {
            for k in 0..4 {
                h.update(&j[k].to_le_bytes());
                h.update(&w[k].to_le_bytes());
            }
        }
        Self {
            mesh_hash,
            vertex_count: weights.len(),
            joints,
            inverse_bind,
            joint_indices: Arc::new(joint_indices),
            weights: Arc::new(weights),
            weights_hash: h.finalize().to_hex()[..32].to_owned(),
        }
    }

    pub fn inverse_bind(&self, j: usize) -> DMat4 {
        DMat4::from_cols_array(&self.inverse_bind[j])
    }
}

impl Serialize for Skin {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        (
            &self.mesh_hash,
            &self.joints,
            &self.inverse_bind,
            &self.weights_hash,
        )
            .serialize(s)
    }
}

/// A persistent one-way constraint: `rule` reads `target` and drives some world axes of
/// `node`'s translation. Stored with every default explicit, so a definition hashes the
/// same however it was written.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Constraint {
    /// The follower's ID: a node, camera or light, as `on` says.
    pub node: String,
    /// Left out of the canonical form for nodes, so node constraints hash as before.
    #[serde(skip_serializing_if = "Follower::is_node")]
    pub on: Follower,
    pub target: String,
    #[serde(flatten)]
    pub rule: Rule,
}

/// What kind of object a constraint drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Follower {
    #[default]
    Node,
    Camera,
    Light,
}

impl Follower {
    pub fn is_node(&self) -> bool {
        *self == Follower::Node
    }

    /// The op field that names this follower.
    pub fn field(&self) -> &'static str {
        match self {
            Follower::Node => "node",
            Follower::Camera => "camera",
            Follower::Light => "light",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Rule {
    Rest {
        /// `[x, z]` offset of the node's centre from the target's centre.
        offset: [f64; 2],
        gap: f64,
        slide: bool,
        bounds: BoundsMode,
    },
    Align {
        axis: Axis,
        face: Face,
        to: Face,
        offset: f64,
        bounds: BoundsMode,
    },
    Offset {
        offset: [f64; 3],
    },
    Attach {
        point: [f64; 3],
    },
    Inside {
        margin: f64,
        bounds: BoundsMode,
    },
    Mirror {
        axis: Axis,
        plane: f64,
    },
    /// Members side by side along `axis`; `node` is the first member.
    Line {
        nodes: Vec<String>,
        axis: Axis,
        gap: f64,
        bounds: BoundsMode,
    },
    /// Member origins evenly on a horizontal circle; `node` is the first member.
    Circle {
        nodes: Vec<String>,
        radius: f64,
        start_deg: f64,
    },
    LookAt {
        up: [f64; 3],
    },
    Upright {
        normal: [f64; 3],
    },
    Yaw,
    /// `chain` (top first) are the joints turned; `node` is the chain's end.
    Reach {
        chain: Vec<String>,
        bend: Option<[f64; 3]>,
        turn: bool,
    },
    Frame {
        direction: [f64; 3],
        up: [f64; 3],
        margin: f64,
        aspect: f64,
        bounds: BoundsMode,
    },
}

impl Constraint {
    /// The node whose translation the constraint drives (the first member of a `line` or
    /// `circle`; see [`Constraint::followers`]).
    pub fn follower(&self) -> &str {
        &self.node
    }

    /// Every follower: the members of a `line` or `circle`, the joints of a `reach`, else
    /// just `node`.
    pub fn followers(&self) -> Vec<&str> {
        match &self.rule {
            Rule::Reach { chain, turn, .. } => {
                let end = turn.then_some(&self.node);
                chain.iter().chain(end).map(String::as_str).collect()
            }
            Rule::Line { nodes, .. } | Rule::Circle { nodes, .. } => {
                nodes.iter().map(String::as_str).collect()
            }
            _ => vec![self.node.as_str()],
        }
    }

    /// The op field naming follower `id`: `node`, `nodes/<i>`, `camera` or `light`.
    pub fn follower_field(&self, id: &str) -> String {
        match &self.rule {
            Rule::Line { nodes, .. } | Rule::Circle { nodes, .. } => {
                let i = nodes.iter().position(|n| n == id).unwrap_or(0);
                format!("nodes/{i}")
            }
            _ => self.on.field().to_owned(),
        }
    }

    /// The node it reads.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The op name, e.g. `"constraint.rest"`.
    pub fn op_name(&self) -> &'static str {
        match self.rule {
            Rule::Rest { .. } => "constraint.rest",
            Rule::Align { .. } => "constraint.align",
            Rule::Offset { .. } => "constraint.offset",
            Rule::Attach { .. } => "constraint.attach",
            Rule::Inside { .. } => "constraint.inside",
            Rule::Mirror { .. } => "constraint.mirror",
            Rule::Line { .. } => "constraint.line",
            Rule::Circle { .. } => "constraint.circle",
            Rule::LookAt { .. } => "constraint.look_at",
            Rule::Upright { .. } => "constraint.upright",
            Rule::Yaw => "constraint.yaw",
            Rule::Reach { .. } => "constraint.reach",
            Rule::Frame { .. } => "constraint.frame",
        }
    }

    /// True when the follower is a node (not a camera or light).
    pub fn on_node(&self) -> bool {
        self.on.is_node()
    }

    /// Box mode for rules that measure bounding boxes; `None` for rules that use origins.
    pub fn bounds(&self) -> Option<BoundsMode> {
        match self.rule {
            Rule::Rest { bounds, .. }
            | Rule::Align { bounds, .. }
            | Rule::Inside { bounds, .. }
            | Rule::Line { bounds, .. } => Some(bounds),
            _ => None,
        }
    }

    /// World axes driven, as `[x, y, z]`.
    pub fn writes(&self) -> [bool; 3] {
        match &self.rule {
            Rule::Rest { slide, .. } => [!slide, true, !slide],
            Rule::Circle { .. } => [true, false, true],
            Rule::Align { axis, .. } | Rule::Line { axis, .. } => {
                let mut w = [false; 3];
                w[axis.index()] = true;
                w
            }
            _ if !self.on.is_node() => [false; 3],
            Rule::LookAt { .. }
            | Rule::Upright { .. }
            | Rule::Yaw
            | Rule::Reach { .. }
            | Rule::Frame { .. } => [false; 3],
            _ => [true; 3],
        }
    }

    /// Rotation parts driven, as `[tilt, yaw]` (`look_at` drives both).
    pub fn turns(&self) -> [bool; 2] {
        if !self.on.is_node() {
            return [false, false];
        }
        match &self.rule {
            Rule::LookAt { .. } | Rule::Reach { .. } => [true, true],
            Rule::Upright { .. } => [true, false],
            Rule::Yaw => [false, true],
            _ => [false, false],
        }
    }

    /// True for rotation rules that read the follower's own origin (so they must run
    /// before anything that moves it from its rotated box).
    pub fn reads_origin(&self) -> bool {
        matches!(
            self.rule,
            Rule::LookAt { .. } | Rule::Yaw | Rule::Reach { .. }
        )
    }

    /// What it drives, for reports: `"xyz"`, `"y"`, `"rotation"`, `"tilt"` or `"yaw"`.
    pub fn writes_str(&self) -> String {
        match (self.on, &self.rule) {
            (Follower::Camera, Rule::Frame { .. }) => return "eye+aim".into(),
            (Follower::Camera, _) => return "aim".into(),
            (Follower::Light, _) => return "direction".into(),
            _ => {}
        }
        let t = self.turns();
        match t {
            [true, true] => "rotation".into(),
            [true, false] => "tilt".into(),
            [false, true] => "yaw".into(),
            _ => axes_str(self.writes()),
        }
    }

    /// True if `id` is a follower, the target or the end of a chain.
    pub fn names(&self, id: &str) -> bool {
        self.target == id || self.node == id || self.followers().contains(&id)
    }
}

/// `"xyz"`-style string for a set of axes.
pub fn axes_str(a: [bool; 3]) -> String {
    a.iter()
        .zip(['x', 'y', 'z'])
        .filter(|(on, _)| **on)
        .map(|(_, c)| c)
        .collect()
}

/// A keyframe track. Rotation tracks store XYZW quaternions with signs made continuous
/// (consecutive keys have a non-negative dot product).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Track {
    pub interpolation: Interpolation,
    /// `(tick, value)` sorted by tick, unique ticks.
    pub keys: Vec<(i64, Vec<f64>)>,
}

/// What a volume holds at one frame, on the grid of its volume. Only the part that is not
/// empty is kept.
#[derive(Debug, Clone, PartialEq)]
pub struct VolumeFrame {
    pub frame: i64,
    /// First cell and number of cells kept along each axis.
    pub lo: [u32; 3],
    pub n: [u32; 3],
    /// The square root of the thickness over `top[0]`, x fastest.
    pub smoke: Vec<u8>,
    /// The same of the flames, over `top[1]`. Empty without any.
    pub fire: Vec<u8>,
    pub top: [f32; 2],
}

/// Smoke, fire, a cloud or fog, in world coordinates.
#[derive(Debug, Clone)]
pub struct Volume {
    /// Corner of the grid, the edge of a cell and the number of cells.
    pub min: [f64; 3],
    pub cell: f64,
    pub n: [u32; 3],
    /// Share of the light that a metre of smoke of thickness 1 takes away.
    pub density: f64,
    /// Brightness of a metre of flames.
    pub glow: f64,
    pub color: [f64; 3],
    pub fire_color: Option<[f64; 3]>,
    /// Flames light the scene.
    pub light: bool,
    /// In order. The first also stands for the time before, the last for the time after.
    pub frames: Vec<VolumeFrame>,
    /// BLAKE3 of all of it (128-bit hex).
    pub hash: String,
}

impl Volume {
    /// Works out the hash.
    pub fn sealed(mut self) -> Self {
        let mut h = blake3::Hasher::new();
        let mut put = |b: &[u8]| {
            h.update(&(b.len() as u64).to_le_bytes());
            h.update(b);
        };
        let mut numbers = vec![self.cell, self.density, self.glow, f64::from(self.light)];
        numbers.extend(self.min);
        numbers.extend(self.color);
        numbers.extend(self.fire_color.iter().flatten());
        numbers.iter().for_each(|v| put(&v.to_le_bytes()));
        self.n.iter().for_each(|v| put(&v.to_le_bytes()));
        for f in &self.frames {
            put(&f.frame.to_le_bytes());
            f.lo.iter().chain(&f.n).for_each(|v| put(&v.to_le_bytes()));
            f.top.iter().for_each(|v| put(&v.to_le_bytes()));
            put(&f.smoke);
            put(&f.fire);
        }
        self.hash = h.finalize().to_hex()[..32].to_owned();
        self
    }

    /// What there is at a frame.
    pub fn at(&self, frame: i64) -> Option<&VolumeFrame> {
        let next = self.frames.partition_point(|f| f.frame <= frame);
        self.frames.get(next.saturating_sub(1))
    }

    /// Box around what there is at a frame, or over all of them.
    pub fn bounds(&self, frame: Option<i64>) -> Option<([f64; 3], [f64; 3])> {
        let mut out: Option<([f64; 3], [f64; 3])> = None;
        let frames: Vec<&VolumeFrame> = match frame {
            Some(f) => self.at(f).into_iter().collect(),
            None => self.frames.iter().collect(),
        };
        for f in frames.iter().filter(|f| f.n[0] > 0) {
            let at = |c: u32, a: usize| self.min[a] + f64::from(c) * self.cell;
            let lo = [0, 1, 2].map(|a| at(f.lo[a], a));
            let hi = [0, 1, 2].map(|a| at(f.lo[a] + f.n[a], a));
            out = Some(match out {
                None => (lo, hi),
                Some((l, h)) => (
                    [0, 1, 2].map(|a| l[a].min(lo[a])),
                    [0, 1, 2].map(|a| h[a].max(hi[a])),
                ),
            });
        }
        out
    }

    pub fn burns(&self) -> bool {
        self.glow > 0.0 && self.frames.iter().any(|f| !f.fire.is_empty())
    }
}

impl Serialize for Volume {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.hash)
    }
}

/// The full authoring state of one scene at one revision.
#[derive(Debug, Clone, Serialize)]
pub struct Scene {
    /// Frame rate as numerator/denominator, default 30/1.
    pub fps: (u32, u32),
    pub meshes: BTreeMap<String, MeshAsset>,
    pub textures: BTreeMap<String, TextureAsset>,
    pub materials: BTreeMap<String, Arc<Material>>,
    pub nodes: BTreeMap<String, Arc<Node>>,
    /// Root node IDs in insertion order.
    pub roots: Vec<String>,
    pub lights: BTreeMap<String, Arc<Light>>,
    pub cameras: BTreeMap<String, Arc<Camera>>,
    /// Left out of the canonical form when empty, so scenes without skins hash as before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub skins: BTreeMap<String, Arc<Skin>>,
    /// Keyed by `(node, path)`; path is never `RotationEulerDeg` or `RotationAxisAngleDeg` (converted on input).
    #[serde(serialize_with = "ser_tracks")]
    pub tracks: BTreeMap<(String, TrackPath), Arc<Track>>,
    /// Shape weights over time, keyed by `(node, shape)`; left out when empty, as above.
    #[serde(
        serialize_with = "ser_shape_tracks",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub shape_tracks: BTreeMap<(String, String), Arc<Track>>,
    /// How solid nodes and all below them are over time; left out when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fades: BTreeMap<String, Arc<Track>>,
    /// Which nodes lights are for, by light; left out when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, Arc<Links>>,
    /// The node a light goes along with, by light; left out when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub carried: BTreeMap<String, String>,
    /// Who does not see nodes and all below them; left out when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hides: BTreeMap<String, BTreeSet<engine3d_protocol::HideFrom>>,
    /// Lights and materials over time, keyed by `(id, field)`; left out when empty, as above.
    #[serde(
        serialize_with = "ser_shape_tracks",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub values: BTreeMap<(String, String), Arc<Track>>,
    /// Left out of the canonical form when empty, so scenes without constraints hash as before.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub constraints: BTreeMap<String, Arc<Constraint>>,
    /// Left out of the canonical form when empty, as above.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub volumes: BTreeMap<String, Arc<Volume>>,
    /// Defaults for renders. Left out of the canonical form when none, as above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render: Option<Arc<engine3d_protocol::RenderSettings>>,
}

fn ser_tracks<S: Serializer>(
    tracks: &BTreeMap<(String, TrackPath), Arc<Track>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;
    let mut seq = s.serialize_seq(Some(tracks.len()))?;
    for ((node, path), t) in tracks {
        seq.serialize_element(&(node, path, t))?;
    }
    seq.end()
}

fn ser_shape_tracks<S: Serializer>(
    tracks: &BTreeMap<(String, String), Arc<Track>>,
    s: S,
) -> Result<S::Ok, S::Error> {
    s.collect_seq(tracks.iter().map(|((node, shape), t)| (node, shape, t)))
}

/// The nodes a light is for, with all below them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Links {
    /// If set, these and no others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub only: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub except: BTreeSet<String>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            fps: (30, 1),
            meshes: BTreeMap::new(),
            textures: BTreeMap::new(),
            materials: BTreeMap::new(),
            nodes: BTreeMap::new(),
            roots: Vec::new(),
            lights: BTreeMap::new(),
            cameras: BTreeMap::new(),
            skins: BTreeMap::new(),
            tracks: BTreeMap::new(),
            shape_tracks: BTreeMap::new(),
            fades: BTreeMap::new(),
            links: BTreeMap::new(),
            carried: BTreeMap::new(),
            hides: BTreeMap::new(),
            values: BTreeMap::new(),
            constraints: BTreeMap::new(),
            volumes: BTreeMap::new(),
            render: None,
        }
    }
}

/// What kind of object an ID names. IDs share one namespace across kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mesh,
    Texture,
    Material,
    Node,
    Light,
    Camera,
    Skin,
    Constraint,
    Volume,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Mesh => "mesh",
            Kind::Texture => "texture",
            Kind::Material => "material",
            Kind::Node => "node",
            Kind::Light => "light",
            Kind::Camera => "camera",
            Kind::Skin => "skin",
            Kind::Constraint => "constraint",
            Kind::Volume => "volume",
        }
    }
}

impl Scene {
    pub fn kind_of(&self, id: &str) -> Option<Kind> {
        if self.nodes.contains_key(id) {
            Some(Kind::Node)
        } else if self.meshes.contains_key(id) {
            Some(Kind::Mesh)
        } else if self.materials.contains_key(id) {
            Some(Kind::Material)
        } else if self.textures.contains_key(id) {
            Some(Kind::Texture)
        } else if self.lights.contains_key(id) {
            Some(Kind::Light)
        } else if self.cameras.contains_key(id) {
            Some(Kind::Camera)
        } else if self.skins.contains_key(id) {
            Some(Kind::Skin)
        } else if self.constraints.contains_key(id) {
            Some(Kind::Constraint)
        } else if self.volumes.contains_key(id) {
            Some(Kind::Volume)
        } else {
            None
        }
    }

    pub fn ids_of(&self, kind: Kind) -> Vec<&str> {
        match kind {
            Kind::Mesh => self.meshes.keys().map(String::as_str).collect(),
            Kind::Texture => self.textures.keys().map(String::as_str).collect(),
            Kind::Material => self.materials.keys().map(String::as_str).collect(),
            Kind::Node => self.nodes.keys().map(String::as_str).collect(),
            Kind::Light => self.lights.keys().map(String::as_str).collect(),
            Kind::Camera => self.cameras.keys().map(String::as_str).collect(),
            Kind::Skin => self.skins.keys().map(String::as_str).collect(),
            Kind::Constraint => self.constraints.keys().map(String::as_str).collect(),
            Kind::Volume => self.volumes.keys().map(String::as_str).collect(),
        }
    }

    /// Who does not see a node, because of itself or something above it.
    pub fn hidden_from(&self, node: &str) -> BTreeSet<engine3d_protocol::HideFrom> {
        let mut out = BTreeSet::new();
        let mut at = (!self.hides.is_empty()).then_some(node);
        while let Some(id) = at {
            out.extend(self.hides.get(id).into_iter().flatten().copied());
            at = self.nodes.get(id).and_then(|n| n.parent.as_deref());
        }
        out
    }

    /// Whether these lists have a light shine on a node (`None`: something that is none, as the
    /// floor).
    pub fn linked(&self, links: &Links, node: Option<&str>) -> bool {
        let among = |list: &BTreeSet<String>| {
            let mut at = node.filter(|_| !list.is_empty());
            while let Some(id) = at {
                if list.contains(id) {
                    return true;
                }
                at = self.nodes.get(id).and_then(|n| n.parent.as_deref());
            }
            false
        };
        links.only.as_ref().is_none_or(among) && !among(&links.except)
    }

    /// Lights that go along with this very node.
    pub fn carries<'a>(&'a self, node: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        let on = self.carried.iter().filter(move |(_, n)| *n == node);
        on.map(|(l, _)| l)
    }

    /// Without what lists say of a node that is gone, and the lights on it.
    pub(crate) fn forget(&mut self, node: &str) {
        self.fades.remove(node);
        self.hides.remove(node);
        let on: Vec<String> = self.carries(node).cloned().collect();
        for light in on {
            self.lights.remove(&light);
            self.links.remove(&light);
            self.carried.remove(&light);
            self.values.retain(|k, _| k.0 != light);
        }
        for l in self.links.values_mut() {
            let names = |s: &BTreeSet<String>| s.contains(node);
            if l.only.as_ref().is_some_and(names) || names(&l.except) {
                let l = Arc::make_mut(l);
                l.except.remove(node);
                if let Some(o) = &mut l.only {
                    o.remove(node);
                }
            }
        }
    }

    /// How far a node has faded at a time. `None` if it has not.
    pub fn faded(&self, node: &str, ticks: Option<f64>) -> Option<Faded<'_>> {
        let mut out: Option<Faded> = None;
        let mut at = (!self.fades.is_empty()).then_some(node);
        while let Some(id) = at {
            let n = self.nodes.get(id);
            if let Some((id, t)) = self.fades.get_key_value(id) {
                let left = crate::eval::sample(t, ticks.unwrap_or(0.0))[0].clamp(0.0, 1.0);
                if left < 1.0 {
                    let own = out.map_or(1.0, |o| o.own * o.whole);
                    out = Some(Faded {
                        with: id,
                        whole: left,
                        own,
                    });
                }
            }
            at = n.and_then(|n| n.parent.as_deref());
        }
        out
    }

    /// Weights of a node's shapes at a time: those of its mesh that are not 0.
    pub fn shape_weights(&self, node: &str, ticks: Option<f64>) -> BTreeMap<&str, f64> {
        let n = self.nodes.get(node);
        let mesh = n.and_then(|n| self.meshes.get(n.mesh.as_ref()?));
        let (Some(n), Some(shapes)) = (n, mesh.and_then(|m| m.shapes.as_ref())) else {
            return BTreeMap::new();
        };
        let weight = |name: &String| {
            let track = ticks.and_then(|t| {
                let track = self.shape_tracks.get(&(node.to_owned(), name.clone()))?;
                crate::eval::sample(track, t).first().copied()
            });
            track.or_else(|| n.shapes.get(name).copied()).unwrap_or(0.0)
        };
        let all = shapes.keys().map(|s| (s.as_str(), weight(s)));
        all.filter(|(_, w)| *w != 0.0).collect()
    }

    /// Positions of a node's mesh with its shapes, if any is on.
    pub fn shaped_points(&self, node: &str, ticks: Option<f64>) -> Option<Vec<[f64; 3]>> {
        let weights = self.shape_weights(node, ticks);
        let mesh = self.nodes.get(node)?.mesh.as_ref()?;
        (!weights.is_empty()).then(|| self.meshes[mesh].with_shapes(&weights))
    }

    /// The scene with only these nodes and what is below them. Joints that bend them and nodes
    /// that rules place them by stay, without meshes; lights, cameras and smoke go.
    pub fn only(&self, ids: &[String]) -> Scene {
        let mut kept: BTreeSet<&str> = BTreeSet::new();
        let mut open: Vec<&str> = ids.iter().map(String::as_str).collect();
        while let Some(id) = open.pop() {
            if let Some((id, n)) = self.nodes.get_key_value(id) {
                if kept.insert(id) {
                    open.extend(n.children.iter().map(String::as_str));
                }
            }
        }
        let skins = |id: &&str| self.nodes[*id].skin.as_deref();
        let skins: BTreeSet<&str> = kept.iter().filter_map(skins).collect();
        let mut needed: BTreeSet<&str> = BTreeSet::new();
        let mut open: Vec<&str> = kept.iter().copied().collect();
        for s in skins.iter().filter_map(|s| self.skins.get(*s)) {
            open.extend(s.joints.iter().map(String::as_str));
        }
        let rules = || self.constraints.values().filter(|c| c.on_node());
        while let Some(id) = open.pop() {
            let Some((id, n)) = self.nodes.get_key_value(id) else {
                continue;
            };
            if !needed.insert(id) {
                continue;
            }
            open.extend(n.parent.as_deref());
            for c in rules().filter(|c| c.followers().contains(&id.as_str())) {
                open.push(c.target());
                open.extend(c.followers());
                // The end of a chain, though the rule does not turn it.
                open.push(&c.node);
            }
        }
        let mut out = self.clone();
        out.nodes.retain(|id, _| needed.contains(id.as_str()));
        out.roots.retain(|id| needed.contains(id.as_str()));
        for (id, n) in &mut out.nodes {
            let n = Arc::make_mut(n);
            n.children.retain(|c| needed.contains(c.as_str()));
            if !kept.contains(id.as_str()) {
                (n.mesh, n.skin) = (None, None);
            }
        }
        out.lights.clear();
        out.cameras.clear();
        out.volumes.clear();
        out.render = None;
        out.skins.retain(|id, _| skins.contains(id.as_str()));
        out.constraints.retain(|_, c| {
            c.on_node()
                && needed.contains(c.target())
                && c.followers().iter().all(|f| needed.contains(f))
        });
        out.tracks.retain(|k, _| needed.contains(k.0.as_str()));
        out.shape_tracks.retain(|k, _| kept.contains(k.0.as_str()));
        out.fades.retain(|id, _| needed.contains(id.as_str()));
        out.links.clear();
        out.carried.clear();
        out.hides.retain(|id, _| needed.contains(id.as_str()));
        let worn: BTreeSet<&str> = kept
            .iter()
            .flat_map(|id| self.material_parts(id))
            .filter_map(|p| p.0)
            .collect();
        out.materials.retain(|id, _| worn.contains(id.as_str()));
        out.values.retain(|k, _| worn.contains(k.0.as_str()));
        out
    }

    /// The materials of a node and the faces each is on. The node's own comes first, if it is
    /// on any. A liquid, whose faces come and go, has one.
    pub fn material_parts(&self, node: &str) -> Vec<(Option<&str>, Vec<usize>)> {
        let Some(n) = self.nodes.get(node) else {
            return Vec::new();
        };
        let Some(asset) = n.mesh.as_ref().and_then(|m| self.meshes.get(m)) else {
            return Vec::new();
        };
        let faces = &asset.mesh.faces;
        let own = n.material.as_deref();
        let of = |f: &engine3d_geometry::Face| {
            let named = f.tag.as_ref().and_then(|t| n.materials.get(t));
            named.map_or(own, |m| Some(m.as_str()))
        };
        if n.materials.is_empty() {
            return vec![(own, (0..faces.len()).collect())];
        }
        if asset.moves.as_ref().is_some_and(|m| !m.skins.is_empty()) {
            let liquid = n.materials.get("liquid").map(String::as_str);
            return vec![(liquid.or(own), (0..faces.len()).collect())];
        }
        let mut out: Vec<(Option<&str>, Vec<usize>)> = vec![(own, Vec::new())];
        for (i, f) in faces.iter().enumerate() {
            let m = of(f);
            match out.iter_mut().find(|p| p.0 == m) {
                Some(p) => p.1.push(i),
                None => out.push((m, vec![i])),
            }
        }
        if out.len() > 1 && out[0].1.is_empty() {
            out.remove(0);
        }
        out
    }

    /// The scene with one node for each material: the others of a node hang below it, under
    /// names no scene has: its own, a line break and a number.
    pub fn parted(&self) -> std::borrow::Cow<'_, Scene> {
        use std::borrow::Cow;
        if self.nodes.values().all(|n| n.materials.is_empty()) {
            return Cow::Borrowed(self);
        }
        let mut scene = self.clone();
        for (id, was) in self.nodes.iter().filter(|n| !n.1.materials.is_empty()) {
            let parts = self.material_parts(id);
            let mut node = Node::clone(was);
            node.materials.clear();
            if let [(m, _)] = parts.as_slice() {
                node.material = m.map(str::to_owned);
            }
            if parts.len() < 2 {
                scene.nodes.insert(id.clone(), Arc::new(node));
                continue;
            }
            let asset = &self.meshes[node.mesh.as_ref().expect("a node with faces has a mesh")];
            let skin = node.skin.as_ref().and_then(|s| self.skins.get(s));
            let skin = skin.filter(|s| s.mesh_hash == asset.hash);
            for (k, (material, faces)) in parts.iter().enumerate() {
                let own = format!("{id}\n{k}");
                let part = asset.only(faces);
                let mut one = Node {
                    parent: Some(id.clone()),
                    children: Vec::new(),
                    local: Trs::default(),
                    visible: true,
                    whole: None,
                    ..node.clone()
                };
                if let Some(skin) = skin {
                    let mut skin = Skin::clone(skin);
                    skin.mesh_hash.clone_from(&part.hash);
                    scene.skins.insert(own.clone(), Arc::new(skin));
                    one.skin = Some(own.clone());
                }
                scene.meshes.insert(own.clone(), part);
                one.mesh = Some(own.clone());
                one.material = material.map(str::to_owned);
                if k == 0 {
                    node.mesh = one.mesh;
                    node.material = one.material;
                    node.skin = one.skin;
                    continue;
                }
                let turns: Vec<_> = (self.shape_tracks.iter())
                    .filter(|((n, _), _)| n == id)
                    .map(|((_, shape), t)| ((own.clone(), shape.clone()), t.clone()))
                    .collect();
                scene.shape_tracks.extend(turns);
                node.children.push(own.clone());
                scene.nodes.insert(own, Arc::new(one));
            }
            scene.nodes.insert(id.clone(), Arc::new(node));
        }
        Cow::Owned(scene)
    }

    /// The scene with every moving mesh, every changing material, and every node with shapes
    /// on, as at `frame`. Such a node gets a mesh (and skin) of its own.
    pub fn posed(&self, frame: Option<f64>) -> std::borrow::Cow<'_, Scene> {
        use std::borrow::Cow;
        let ticks = frame.map(Self::frame_to_ticks);
        let has_shapes = self.meshes.values().any(|m| m.shapes.is_some());
        let shaped: Vec<(&String, BTreeMap<&str, f64>)> = self
            .nodes
            .keys()
            .filter(|_| has_shapes)
            .map(|id| (id, self.shape_weights(id, ticks)))
            .filter(|(_, w)| !w.is_empty())
            .collect();
        let frame = frame.filter(|_| self.meshes.values().any(|m| m.moves.is_some()));
        let changing = match ticks {
            Some(_) if !self.values.is_empty() => self.changers(Kind::Material),
            _ => Vec::new(),
        };
        let shown: Vec<(&String, TextureAsset)> = match ticks {
            Some(t) => (self.textures.iter())
                .filter_map(|(id, a)| {
                    let from = a.film.as_ref()?.from * TICKS_PER_FRAME;
                    let since = self.ticks_to_seconds(1) * (t - from as f64);
                    Some((id, a.shown(since)?))
                })
                .collect(),
            None => Vec::new(),
        };
        if frame.is_none() && shaped.is_empty() && changing.is_empty() && shown.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut scene = self.clone();
        for (id, now) in shown {
            scene.textures.insert(id.clone(), now);
        }
        for id in changing {
            if let Some(now) = self.material_at(id, ticks.unwrap_or(0.0)) {
                scene.materials.insert(id.to_owned(), Arc::new(now));
            }
        }
        for (id, weights) in shaped {
            let mut node = Node::clone(&self.nodes[id]);
            let asset = &self.meshes[node.mesh.as_ref().expect("shaped nodes have a mesh")];
            let now = asset.in_shape(&weights);
            // No scene ID holds a newline.
            let own = format!("{id}\nshape");
            let skin = node.skin.as_ref().and_then(|s| self.skins.get(s));
            if let Some(skin) = skin.filter(|s| s.mesh_hash == asset.hash) {
                let mut skin = Skin::clone(skin);
                skin.mesh_hash.clone_from(&now.hash);
                scene.skins.insert(own.clone(), Arc::new(skin));
                node.skin = Some(own.clone());
            }
            scene.meshes.insert(own.clone(), now);
            node.mesh = Some(own);
            scene.nodes.insert(id.clone(), Arc::new(node));
        }
        let Some(frame) = frame else {
            return Cow::Owned(scene);
        };
        for m in scene.meshes.values_mut() {
            if let Some(now) = m.at(Self::frame_to_ticks(frame)) {
                *m = now;
            }
        }
        Cow::Owned(scene)
    }

    /// World box of a node's mesh drawn with `world` at a time.
    pub fn mesh_bounds(&self, node: &str, world: &DMat4, ticks: Option<f64>) -> Option<Aabb> {
        let asset = self.meshes.get(self.nodes.get(node)?.mesh.as_ref()?)?;
        let points = match (&asset.moves, ticks) {
            (Some(moves), Some(t)) => Some(moves.at(t)),
            _ => self.shaped_points(node, ticks),
        };
        let Some(points) = points else {
            return Some(asset.mesh.transformed_bounds(world));
        };
        let mut b = Aabb::EMPTY;
        for p in points {
            b.include(world.transform_point3(DVec3::from_array(p)));
        }
        Some(b)
    }

    /// BLAKE3 hash (128-bit hex) of the canonical JSON of the authoring state.
    /// Independent of the revision number and of how the state was reached.
    pub fn state_hash(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        blake3::hash(&bytes).to_hex()[..32].to_owned()
    }

    /// Node IDs in depth-first hierarchy order (parents before children).
    pub fn nodes_in_order(&self) -> Vec<&str> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack: Vec<&str> = self.roots.iter().rev().map(String::as_str).collect();
        while let Some(id) = stack.pop() {
            out.push(id);
            if let Some(n) = self.nodes.get(id) {
                stack.extend(n.children.iter().rev().map(String::as_str));
            }
        }
        out
    }

    /// Skins that use `node` as a joint.
    pub fn skins_using_joint(&self, node: &str) -> Vec<&str> {
        self.skins
            .iter()
            .filter(|(_, s)| s.joints.iter().any(|j| j == node))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// IDs of constraints naming `node` as follower or target.
    pub fn constraints_naming(&self, node: &str) -> Vec<&str> {
        self.constraints
            .iter()
            .filter(|(_, c)| c.names(node))
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// True if the node and all its ancestors are visible.
    pub fn effectively_visible(&self, id: &str) -> bool {
        let mut cur = Some(id);
        while let Some(c) = cur {
            match self.nodes.get(c) {
                Some(n) if n.visible => cur = n.parent.as_deref(),
                _ => return false,
            }
        }
        true
    }

    pub fn frame_to_ticks(frame: f64) -> f64 {
        frame * TICKS_PER_FRAME as f64
    }

    /// Seconds for a tick value at the scene frame rate.
    pub fn ticks_to_seconds(&self, ticks: i64) -> f64 {
        let (num, den) = self.fps;
        ticks as f64 / TICKS_PER_FRAME as f64 * den as f64 / num as f64
    }
}

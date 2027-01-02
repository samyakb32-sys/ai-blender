//! Readers for interchange formats.
//!
//! [`obj`], [`stl`], [`ply`] and [`threemf`] give one [`Mesh`]; [`gltf`], `fbx` and `usd` give a neutral
//! [`document::Document`] (meshes, materials, images, node tree, cameras, lights,
//! animation) that the scene turns into resources. Every
//! reader welds corners with bit-identical positions so closed models come out closed,
//! and returns warnings for data it drops instead of failing. None of them do file
//! I/O: external files (glTF buffers and images) come through a loader callback.

use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DVec3};
use std::collections::HashMap;

pub mod blend;
pub mod bvh;
pub mod document;
pub mod dxf;
#[cfg(feature = "fbx")]
pub mod fbx;
pub mod gltf;
pub mod image;
mod join;
pub mod obj;
pub mod ply;
pub mod shade;
pub mod step;
pub mod stl;
pub mod svg;
pub mod threemf;
#[cfg(feature = "usd")]
pub mod usd;

/// A mesh plus warnings about anything the reader dropped.
#[derive(Debug, Clone)]
pub struct Imported {
    pub mesh: Mesh,
    pub warnings: Vec<String>,
}

/// Format names accepted by [`Format::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Obj,
    Stl,
    Gltf,
    Glb,
    Fbx,
    Usd,
    Bvh,
    Ply,
    ThreeMf,
    Blend,
    Step,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s.trim().to_ascii_lowercase().as_str() {
            "obj" => Some(Format::Obj),
            "stl" => Some(Format::Stl),
            "gltf" => Some(Format::Gltf),
            "glb" => Some(Format::Glb),
            "fbx" => Some(Format::Fbx),
            "usd" | "usda" | "usdc" | "usdz" => Some(Format::Usd),
            "bvh" => Some(Format::Bvh),
            "ply" => Some(Format::Ply),
            "3mf" => Some(Format::ThreeMf),
            "blend" => Some(Format::Blend),
            "step" | "stp" | "p21" => Some(Format::Step),
            _ => None,
        }
    }

    /// From a path's extension.
    pub fn from_path(path: &str) -> Option<Format> {
        path.rsplit_once('.')
            .and_then(|(_, ext)| Format::parse(ext))
    }

    /// Holds one mesh, not a scene.
    pub fn one_mesh(self) -> bool {
        use Format::*;
        matches!(self, Obj | Stl | Ply | ThreeMf)
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Obj => "obj",
            Format::Stl => "stl",
            Format::Gltf => "gltf",
            Format::Glb => "glb",
            Format::Fbx => "fbx",
            Format::Usd => "usd",
            Format::Bvh => "bvh",
            Format::Ply => "ply",
            Format::ThreeMf => "3mf",
            Format::Blend => "blend",
            Format::Step => "step",
        }
    }
}

/// How files begin that this engine wrote to name their maker.
pub const WRITTEN_BY: &str = "engine3d";
/// Properties of FBX materials that only this engine writes and reads: how much light
/// passes through, and how strongly it is bent.
pub const GLASS: &str = "engine3d|Transmission";
pub const IOR: &str = "engine3d|IOR";
/// Glass in an FBX of ours is at most this see-through, or its highlights would go as well.
pub const MOST_CLEAR: f64 = 0.85;
/// And whether both sides are drawn.
pub const TWO_SIDED: &str = "engine3d|TwoSided";
/// The numbers of [`document::Finish`], in the order of [`document::Finish::numbers`].
pub const FINISH: [&str; 16] = [
    "engine3d|Coat",
    "engine3d|CoatRoughness",
    "engine3d|SheenR",
    "engine3d|SheenG",
    "engine3d|SheenB",
    "engine3d|SheenRoughness",
    "engine3d|Subsurface",
    "engine3d|SubsurfaceOwnColor",
    "engine3d|SubsurfaceR",
    "engine3d|SubsurfaceG",
    "engine3d|SubsurfaceB",
    "engine3d|Iridescence",
    "engine3d|FilmLeast",
    "engine3d|FilmMost",
    "engine3d|FilmIOR",
    "engine3d|Dispersion",
];

/// Reads a file of a format that holds a whole scene. `name` is the file's own name, for
/// what it refers to.
pub fn read_scene(
    format: Format,
    bytes: &[u8],
    name: &str,
    load: gltf::Loader,
) -> Result<document::Document, String> {
    let _ = name;
    let mut doc = match format {
        Format::Gltf | Format::Glb => gltf::parse(bytes, format == Format::Glb, load)?,
        Format::Bvh => bvh::parse(bytes)?,
        Format::Blend => blend::parse(bytes, load)?,
        Format::Step => step::parse(bytes)?,
        #[cfg(feature = "fbx")]
        Format::Fbx => fbx::parse(bytes, load)?,
        #[cfg(feature = "usd")]
        Format::Usd => usd::parse(bytes, name, load)?,
        f if f.one_mesh() => return Err("holds one mesh, not a scene".into()),
        #[allow(unreachable_patterns)]
        other => return Err(format!("this build was made without {}", other.name())),
    };
    doc.check()?;
    doc.clean()?;
    doc.merge_animations();
    if !matches!(format, Format::Gltf | Format::Glb) {
        doc.fold_geometry();
        doc.name_meshes();
    }
    doc.join_pieces();
    doc.shade();
    Ok(doc)
}

/// Reads a file of a format without a scene of its own as one: OBJ with its objects and
/// materials, the others as one object. `scale` is metres per unit; `z_up` if the file or its
/// format has not said so.
pub fn read_things(
    format: Format,
    bytes: &[u8],
    name: &str,
    load: gltf::Loader,
    scale: Option<f64>,
    z_up: Option<bool>,
) -> Result<document::Document, String> {
    let m = unit_matrix(scale.unwrap_or(1.0), z_up.unwrap_or(false));
    let one = match format {
        Format::Obj => {
            let mut doc = obj::scene(bytes, &m, name, load)?;
            doc.clean()?;
            doc.name_meshes();
            doc.join_pieces();
            doc.shade();
            let mut turned = 0;
            for p in doc.meshes.iter_mut().flat_map(|m| &mut m.primitives) {
                turned += usize::from(turn_out(&mut p.mesh));
            }
            if turned > 0 {
                let s = format!("{turned} object(s) of the file were inside out and were turned");
                doc.warnings.push(s);
            }
            return Ok(doc);
        }
        Format::Stl => stl::parse(bytes, &m)?,
        Format::Ply => ply::parse(bytes, &m)?,
        Format::ThreeMf => threemf::parse(bytes, scale, z_up.unwrap_or(true))?,
        f => return Err(format!("{} holds a scene of its own", f.name())),
    };
    let file = name.rsplit('/').next().unwrap_or("");
    let stem = file.rsplit_once('.').map_or(file, |s| s.0);
    let stem = if stem.is_empty() { "object" } else { stem };
    let mut doc = document::Document {
        meshes: vec![document::GMesh {
            name: Some(stem.to_owned()),
            shapes: Vec::new(),
            primitives: vec![document::GPrim {
                mesh: one.mesh,
                material: None,
                by_tag: Vec::new(),
                skin_weights: None,
                normals: Vec::new(),
                shapes: Vec::new(),
                moves: Vec::new(),
            }],
        }],
        nodes: vec![document::GNode {
            name: Some(stem.to_owned()),
            mesh: Some(0),
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            ..Default::default()
        }],
        roots: vec![0],
        warnings: one.warnings,
        ..Default::default()
    };
    doc.name_meshes();
    Ok(doc)
}

/// Builds a mesh from corner positions, merging bit-identical positions.
#[derive(Default)]
pub(crate) struct Welder {
    pub positions: Vec<[f64; 3]>,
    index: HashMap<[u64; 3], u32>,
}

impl Welder {
    pub fn index(&mut self, p: [f64; 3]) -> u32 {
        let key = p.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        let next = self.positions.len() as u32;
        *self.index.entry(key).or_insert_with(|| {
            self.positions.push(p);
            next
        })
    }

    pub fn find(&self, p: [f64; 3]) -> Option<u32> {
        let key = p.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        self.index.get(&key).copied()
    }

    /// Append a face, dropping repeated corners; faces with fewer than 3 corners are skipped.
    pub fn face(
        &mut self,
        faces: &mut Vec<Face>,
        corners: &[([f64; 3], [f32; 2])],
        tag: Option<&str>,
    ) -> bool {
        let mut idx: Vec<u32> = Vec::with_capacity(corners.len());
        let mut uvs = Vec::with_capacity(corners.len());
        for (p, uv) in corners {
            let i = self.index(*p);
            if idx.last() != Some(&i) {
                idx.push(i);
                uvs.push(*uv);
            }
        }
        while idx.len() > 1 && idx.first() == idx.last() {
            idx.pop();
            uvs.pop();
        }
        if idx.len() < 3 {
            return false;
        }
        faces.push(Face {
            indices: idx,
            uvs,
            tag: tag.map(str::to_owned),
        });
        true
    }
}

/// A stored colour value as light.
pub(crate) fn from_srgb(v: u8) -> f32 {
    let v = f64::from(v) / 255.0;
    if v <= 0.04045 {
        (v / 12.92) as f32
    } else {
        ((v + 0.055) / 1.055).powf(2.4) as f32
    }
}

/// Matrix converting a file's frame to engine units: `scale` metres per unit, and a
/// Z-up source rotated to Y-up (x, y, z) -> (x, z, -y).
pub fn unit_matrix(scale: f64, z_up: bool) -> DMat4 {
    let s = DMat4::from_scale(DVec3::splat(scale));
    if z_up {
        DMat4::from_rotation_x(-std::f64::consts::FRAC_PI_2) * s
    } else {
        s
    }
}

/// Warn about common problems that make an imported mesh unusable for booleans, and turn a
/// closed one that is inside out.
fn turn_out(mesh: &mut Mesh) -> bool {
    let inside_out = mesh.volume() < 0.0 && mesh.topology().closed_manifold;
    if inside_out {
        for f in &mut mesh.faces {
            f.indices.reverse();
            f.uvs.reverse();
        }
    }
    inside_out
}

pub fn check_solid(mesh: &mut Mesh, warnings: &mut Vec<String>) {
    let t = mesh.topology();
    if mesh.faces.is_empty() {
        warnings.push("the file has no faces".into());
    } else if !t.closed_manifold {
        warnings.push(format!(
            "the mesh is not closed ({} open edges); it renders and exports, but booleans \
             and bevels will refuse it",
            t.boundary_edges
        ));
    } else if turn_out(mesh) {
        warnings.push("the file was inside out: its faces looked inwards and were turned".into());
    }
}

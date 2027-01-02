//! Interchange formats. Currently: glTF 2.0 binary (GLB) export with hierarchy, shared
//! meshes, metallic-roughness materials, a perspective camera per scene camera,
//! directional lights (`KHR_lights_punctual`) and keyframe animation.
//!
//! Units and axes need no conversion: glTF is metres, right-handed, Y-up, cameras look
//! down -Z, exactly like the engine.

use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::{Light, Pose, Scene};
use glam::DMat4;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub mod blend;
mod change;
mod clips;
pub mod drawing;
pub mod fbx;
mod gather;
pub mod glb;
pub mod layout;
pub mod print;
pub mod step;
pub mod still;
pub mod usd;
pub mod web;

pub use clips::Clip;

/// A file with what lies beside it.
#[derive(Debug, Clone)]
pub struct Files {
    pub bytes: Vec<u8>,
    /// Pictures, by their path from the file's folder.
    pub beside: Vec<(String, Vec<u8>)>,
    pub warnings: Vec<String>,
}

/// Export options.
#[derive(Debug, Clone)]
pub struct GlbOptions {
    pub animation: bool,
    /// In place of one animation with everything.
    pub clips: Vec<Clip>,
}

impl Default for GlbOptions {
    fn default() -> Self {
        Self {
            animation: true,
            clips: Vec::new(),
        }
    }
}

/// Result of an export: bytes plus warnings for anything not carried over.
#[derive(Debug, Clone)]
pub struct Exported {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
    /// The bridge sidecar: what the GLB cannot say for itself (engine IDs per glTF
    /// index, the original hierarchy, frame rate and range, units, dropped data). See
    /// `bridge/blender/README.md`.
    pub sidecar: Value,
}

/// Binary buffer under construction, with accessor/bufferView bookkeeping.
struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;
const UNSIGNED_SHORT: u32 = 5123;

impl Builder {
    fn push_view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(v);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        view: usize,
        component: u32,
        count: usize,
        ty: &str,
        minmax: Option<(Vec<f32>, Vec<f32>)>,
    ) -> usize {
        let mut a =
            json!({"bufferView": view, "componentType": component, "count": count, "type": ty});
        if let Some((min, max)) = minmax {
            a["min"] = json!(min);
            a["max"] = json!(max);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    fn floats(
        &mut self,
        data: &[f32],
        ty: &str,
        width: usize,
        target: Option<u32>,
        with_minmax: bool,
    ) -> usize {
        let bytes: Vec<u8> = data.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.push_view(&bytes, target);
        let minmax = with_minmax.then(|| {
            let mut min = vec![f32::INFINITY; width];
            let mut max = vec![f32::NEG_INFINITY; width];
            for chunk in data.chunks(width) {
                for k in 0..width {
                    min[k] = min[k].min(chunk[k]);
                    max[k] = max[k].max(chunk[k]);
                }
            }
            (min, max)
        });
        self.accessor(view, FLOAT, data.len() / width, ty, minmax)
    }

    /// VEC3 offsets of a morph target. Most shapes move few points: where it is smaller, only
    /// those are written, as a sparse accessor over zeros.
    fn offsets(&mut self, data: &[f32], with_minmax: bool) -> usize {
        let count = data.len() / 3;
        let some = |i: &u32| {
            let i = *i as usize * 3;
            data[i..i + 3].iter().any(|v| *v != 0.0)
        };
        let moved: Vec<u32> = (0..count as u32).filter(some).collect();
        if moved.is_empty() || moved.len() * 4 >= count * 3 {
            return self.floats(data, "VEC3", 3, None, with_minmax);
        }
        let values: Vec<f32> = moved
            .iter()
            .flat_map(|i| data[*i as usize * 3..][..3].iter().copied())
            .collect();
        let at: Vec<u8> = moved.iter().flat_map(|i| i.to_le_bytes()).collect();
        let to: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let (at, to) = (self.push_view(&at, None), self.push_view(&to, None));
        let mut a = json!({"componentType": FLOAT, "count": count, "type": "VEC3", "sparse": {
            "count": moved.len(),
            "indices": {"bufferView": at, "componentType": UNSIGNED_INT},
            "values": {"bufferView": to},
        }});
        if with_minmax {
            // The points left out are at zero.
            let mut ends = [[0.0f32; 3]; 2];
            for v in values.chunks_exact(3) {
                for k in 0..3 {
                    ends[0][k] = ends[0][k].min(v[k]);
                    ends[1][k] = ends[1][k].max(v[k]);
                }
            }
            a["min"] = json!(ends[0]);
            a["max"] = json!(ends[1]);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
}

/// Most frames baked per constrained export.
pub const MAX_BAKE_FRAMES: i64 = 10_000;
/// Most baked channel samples (channels x frames) one export may hold.
pub const MAX_BAKE_SAMPLES: u64 = 1_000_000;

/// The scene with pictures of roughness alone made into ones of roughness and metal, which is
/// what files hold. None if it has none.
fn packed(scene: &Scene) -> Option<Scene> {
    let mut out: Option<Scene> = None;
    for (id, m) in &scene.materials {
        let (Some(rough), None) = (
            m.textures.get("roughness"),
            m.textures.get("metallic_roughness"),
        ) else {
            continue;
        };
        let Some(picture) = scene.textures.get(rough).filter(|t| t.film.is_none()) else {
            continue;
        };
        let channel = engine3d_import::image::Channel {
            png: &picture.bytes,
            channel: 0,
            inverted: false,
        };
        let name = format!("{rough}_packed");
        let out = out.get_or_insert_with(|| scene.clone());
        if !out.textures.contains_key(&name) {
            let both = engine3d_import::image::pack(Some(channel), None);
            let Some(both) = both
                .ok()
                .and_then(|b| engine3d_scene::model::TextureAsset::from_png(b).ok())
            else {
                continue;
            };
            out.textures.insert(name.clone(), both);
        }
        let mut m = engine3d_scene::model::Material::clone(m);
        m.textures.remove("roughness");
        m.textures.insert("metallic_roughness".into(), name);
        out.materials.insert(id.clone(), m.into());
    }
    out
}

/// Export the scene at its rest pose (plus tracks as animations if requested) to GLB.
/// Constraints are exported as their result: driven nodes get their solved translation or
/// rotation, and, when animating, a channel for each sampled at every frame.
pub fn export_glb(scene: &Scene, opts: GlbOptions) -> Result<Exported, ErrorInfo> {
    let packed = packed(scene);
    let scene = packed.as_ref().unwrap_or(scene);
    let mut warnings = Vec::new();
    if !scene.volumes.is_empty() {
        let names: Vec<&str> = scene.volumes.keys().map(String::as_str).collect();
        warnings.push(format!(
            "smoke and fire are not in the file, glTF has none: {}",
            names.join(", ")
        ));
    }
    let travelling = scene.cameras.iter().filter(|(_, c)| !c.moves.is_empty());
    let travelling: Vec<&str> = travelling.map(|(id, _)| id.as_str()).collect();
    let solved = if !scene.constraints.is_empty() {
        warnings.push(format!(
            "CONSTRAINT_BAKED: {} constraint{} exported as the poses they produce; glTF keeps no editable constraints",
            scene.constraints.len(),
            if scene.constraints.len() == 1 { "" } else { "s" }
        ));
        Some(Pose::try_evaluate_nodes(scene, None, &[])?)
    } else if !travelling.is_empty() {
        Some(Pose::try_evaluate_nodes(scene, None, &[])?)
    } else {
        None
    };
    // Constrained cameras and spot lights, exported where the constraints put them.
    let aimed: std::collections::BTreeSet<&str> = scene
        .constraints
        .values()
        .filter(|c| !c.on_node())
        .map(|c| c.follower())
        .chain(travelling.iter().copied())
        .collect();
    let views = match &solved {
        Some(pose) if !aimed.is_empty() => {
            engine3d_scene::constrain::solve_views(scene, pose).map_err(|e| e.info)?
        }
        _ => Default::default(),
    };
    let viewed = views.apply(scene);
    let driven: std::collections::BTreeSet<&str> = scene
        .constraints
        .values()
        .filter(|c| c.on_node() && c.writes() != [false; 3])
        .flat_map(|c| c.followers())
        .collect();
    let turned: std::collections::BTreeSet<&str> = scene
        .constraints
        .values()
        .filter(|c| c.on_node() && c.turns() != [false, false])
        .flat_map(|c| c.followers())
        .collect();
    let moving = scene
        .meshes
        .values()
        .any(|m| m.moves.as_ref().is_some_and(|m| m.skins.is_empty()));
    let animated = opts.animation
        && (moving
            || !travelling.is_empty()
            || !scene.tracks.is_empty()
            || !scene.values.is_empty()
            || !scene.shape_tracks.is_empty());
    let baked = match (&solved, animated) {
        (Some(_), true) => Some(bake(scene, &driven, &turned, &aimed, &mut warnings)?),
        _ => None,
    };
    if !scene.fades.is_empty() {
        let who: Vec<&str> = scene.fades.keys().map(String::as_str).collect();
        warnings.push(format!(
            "files cannot hold a fade: {} {} solid in this one",
            who.join(", "),
            if who.len() == 1 { "is" } else { "are" }
        ));
    }
    let shaped = scene.lights.iter().filter(|(_, l)| {
        matches!(
            &***l,
            Light::Point {
                profile: Some(_),
                ..
            }
        )
    });
    let shaped: Vec<&str> = shaped.map(|(id, _)| id.as_str()).collect();
    if !shaped.is_empty() {
        warnings.push(format!(
            "files cannot hold a lamp's profile: {} shine every way alike in this one",
            shaped.join(", ")
        ));
    }
    if !scene.links.is_empty() || !scene.hides.is_empty() {
        let who = scene.links.keys().chain(scene.hides.keys());
        let who: Vec<&str> = who.map(String::as_str).collect();
        warnings.push(format!(
            "files cannot hold what a light is for, nor what is hidden from the camera, \
             reflections or shadows: {}",
            who.join(", ")
        ));
    }
    let mut b = Builder {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };

    // Textures used by any material, embedded as PNG images with one shared sampler
    // (linear, mipmapped, repeat), in texture ID order. Those that are alike are one image.
    let mut images: Vec<Value> = Vec::new();
    let mut texture_index: BTreeMap<&str, usize> = BTreeMap::new();
    let mut stored: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, tex) in &scene.textures {
        if !scene
            .materials
            .values()
            .any(|m| m.textures.values().any(|t| t == id))
        {
            continue;
        }
        if tex.film.is_some() {
            warnings.push(format!(
                "texture '{id}' is a moving picture; the file has only its first one"
            ));
        }
        if let Some(same) = stored.get(tex.hash.as_str()) {
            texture_index.insert(id, *same);
            continue;
        }
        let view = b.push_view(&tex.bytes, None);
        texture_index.insert(id, images.len());
        stored.insert(&tex.hash, images.len());
        images.push(json!({"name": id, "bufferView": view, "mimeType": tex.mime}));
    }

    // Materials: index 0.. for scene materials in ID order, plus a default if needed.
    let mut materials: Vec<Value> = Vec::new();
    let mut placed = false;
    let mut material_index: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, m) in &scene.materials {
        let mut mat = json!({
            "name": id,
            "pbrMetallicRoughness": {
                "baseColorFactor": m.base_color,
                "metallicFactor": m.metallic,
                "roughnessFactor": m.roughness,
            },
        });
        // What a changing one has at other times needs its place in the file as well.
        let wide = change::widest(scene, id).filter(|_| animated);
        let wide = wide.as_ref().unwrap_or(m);
        let max_e = wide.emissive.iter().copied().fold(0.0, f64::max);
        if max_e > 0.0 {
            if max_e > 1.0 {
                mat["emissiveFactor"] = json!(m.emissive.map(|e| e / max_e));
                mat["extensions"]["KHR_materials_emissive_strength"] =
                    json!({"emissiveStrength": max_e});
            } else {
                mat["emissiveFactor"] = json!(m.emissive);
            }
        }
        if wide.transmission > 0.0 {
            mat["extensions"]["KHR_materials_transmission"] =
                json!({"transmissionFactor": m.transmission});
            if m.ior != 1.5 {
                mat["extensions"]["KHR_materials_ior"] = json!({"ior": m.ior});
            }
        }
        if let Some((color, distance)) = m.attenuation.filter(|_| m.transmission > 0.0) {
            // Pictures without rays go by one thickness for the whole shape.
            mat["extensions"]["KHR_materials_volume"] = json!({
                "thicknessFactor": thickness(scene, id).unwrap_or(distance),
                "attenuationColor": color, "attenuationDistance": distance});
        }
        let f = &m.finish;
        if f.coat > 0.0 {
            mat["extensions"]["KHR_materials_clearcoat"] = json!({
                "clearcoatFactor": f.coat, "clearcoatRoughnessFactor": f.coat_roughness});
        }
        if f.sheen != [0.0; 3] {
            mat["extensions"]["KHR_materials_sheen"] = json!({
                "sheenColorFactor": f.sheen, "sheenRoughnessFactor": f.sheen_roughness});
        }
        if f.iridescence > 0.0 {
            mat["extensions"]["KHR_materials_iridescence"] = json!({
                "iridescenceFactor": f.iridescence, "iridescenceIor": f.film_ior,
                "iridescenceThicknessMinimum": f.film_nm[0].min(f.film_nm[1]),
                "iridescenceThicknessMaximum": f.film_nm[1]});
            if f.film_nm[0] != f.film_nm[1] {
                mat["extras"][engine3d_import::gltf::FILM_EXTRA] = json!(f.film_nm[0]);
            }
        }
        if f.dispersion > 0.0 && m.transmission > 0.0 {
            // Only things with an inside bend light, which this says.
            let volume = &mut mat["extensions"]["KHR_materials_volume"];
            if volume.is_null() {
                *volume = json!({"thicknessFactor": thickness(scene, id).unwrap_or(0.01)});
            }
            mat["extensions"]["KHR_materials_ior"] = json!({"ior": m.ior});
            mat["extensions"]["KHR_materials_dispersion"] = json!({"dispersion": f.dispersion});
        }
        if f.subsurface > 0.0 {
            // glTF has no such field; other programs show the plain colour.
            mat["extras"][engine3d_import::gltf::SUBSURFACE_EXTRA] =
                json!({"distance": f.subsurface, "color": f.subsurface_color});
        }
        if let Some(c) = m.alpha_cutoff {
            mat["alphaMode"] = json!("MASK");
            mat["alphaCutoff"] = json!(c);
        } else if wide.blends() {
            mat["alphaMode"] = json!("BLEND");
        }
        if m.double_sided {
            mat["doubleSided"] = json!(true);
        }
        for (slot, tex) in &m.textures {
            let Some(&index) = texture_index.get(tex.as_str()) else {
                continue;
            };
            let mut info = json!({"index": index});
            if !m.place.is_plain() || change::pictures_move(scene, id) {
                let (offset, turn, scale) = m.place.to_gltf();
                placed = true;
                info["extensions"]["KHR_texture_transform"] =
                    json!({"offset": offset, "rotation": turn, "scale": scale});
            }
            match slot.as_str() {
                "base_color" => mat["pbrMetallicRoughness"]["baseColorTexture"] = info,
                "metallic_roughness" => {
                    mat["pbrMetallicRoughness"]["metallicRoughnessTexture"] = info
                }
                "normal" => mat["normalTexture"] = info,
                "occlusion" => mat["occlusionTexture"] = info,
                "emissive" => mat["emissiveTexture"] = info,
                other => warnings.push(format!(
                    "material '{id}': the single-channel `{other}` texture is not in the file: \
                     it cannot be read, or the material has a `metallic_roughness` one too"
                )),
            }
        }
        material_index.insert(id, materials.len());
        materials.push(mat);
    }
    let mut default_material: Option<usize> = None;

    // Geometry: one set of vertex accessors per mesh resource, shared by all users.
    let mut mesh_attrs: BTreeMap<&str, (usize, usize, usize, usize, Option<usize>)> =
        BTreeMap::new();
    let mut mesh_tags: BTreeMap<&str, Value> = BTreeMap::new();
    // Triangles of meshes that somewhere have several materials: corners and faces.
    let mut mesh_triangles: BTreeMap<&str, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
    let several: std::collections::BTreeSet<&str> = (scene.nodes.values())
        .filter(|n| !n.materials.is_empty())
        .filter_map(|n| n.mesh.as_deref())
        .collect();
    let mut draw_maps: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    // Moving meshes: one morph target per key, full on at its time, so blending the two
    // around a time is the straight line between them.
    // Where most stays as it then is, each has only what changed since the last and stays on.
    let mut morphs: BTreeMap<&str, (Vec<i64>, Vec<Value>, bool)> = BTreeMap::new();
    let mut shaped: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let shown: std::collections::BTreeSet<&str> = (scene.nodes.iter())
        .filter(|(id, _)| scene.effectively_visible(id))
        .filter_map(|(_, n)| n.mesh.as_deref())
        .collect();
    let mut big: Vec<(usize, &String)> = Vec::new();
    for (id, asset) in &scene.meshes {
        if !shown.contains(id.as_str()) {
            continue;
        }
        big.push((b.bin.len(), id));
        let mut d = asset.mesh.to_draw_mesh();
        let kept = d.weld();
        draw_maps.insert(id, d.source_vertex.clone());
        let pos: Vec<f32> = d.positions.iter().flatten().copied().collect();
        let nrm: Vec<f32> = d.normals.iter().flatten().copied().collect();
        let uv: Vec<f32> = d.uvs.iter().flatten().copied().collect();
        let p = b.floats(&pos, "VEC3", 3, Some(ARRAY_BUFFER), true);
        let n = b.floats(&nrm, "VEC3", 3, Some(ARRAY_BUFFER), false);
        let t = b.floats(&uv, "VEC2", 2, Some(ARRAY_BUFFER), false);
        let ibytes: Vec<u8> = d.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let iv = b.push_view(&ibytes, Some(ELEMENT_ARRAY_BUFFER));
        let i = b.accessor(iv, UNSIGNED_INT, d.indices.len(), "SCALAR", None);
        let c = (!d.colors.is_empty()).then(|| {
            let c: Vec<f32> = d.colors.iter().flatten().copied().collect();
            b.floats(&c, "VEC3", 3, Some(ARRAY_BUFFER), false)
        });
        mesh_attrs.insert(id, (p, n, t, i, c));
        let bends = asset.moves.as_ref().filter(|m| m.skins.is_empty());
        if asset.moves.is_some() && bends.is_none() {
            warnings.push(format!(
                "mesh '{id}' is a liquid, which glTF cannot animate: only its last shape is in the file"
            ));
        }
        let bends = bends.filter(|_| animated);
        if let Some(moves) = bends {
            let mut times: Vec<i64> = moves.keys.iter().map(|k| k.0).filter(|t| *t > 0).collect();
            if times.len() < moves.keys.len() {
                times.insert(0, 0); // glTF time starts at 0
            }
            let less = |a: &[[f32; 3]], b: &[[f32; 3]]| -> Vec<f32> {
                let pairs = a.iter().flatten().zip(b.iter().flatten());
                pairs.map(|(a, b)| a - b).collect()
            };
            let mut targets = Vec::with_capacity(times.len());
            let stays = moves.stays().is_some();
            let before = b.bin.len();
            let mut last = (d.positions.clone(), d.normals.clone());
            for t in &times {
                let shape = asset.at(*t as f64).map(|a| a.mesh.to_draw_mesh());
                let mut shape = shape.unwrap_or_default();
                shape.pick(&kept);
                let p = less(&shape.positions, &last.0);
                let n = less(&shape.normals, &last.1);
                let (p, n) = if stays {
                    last = (shape.positions, shape.normals);
                    (b.offsets(&p, true), b.offsets(&n, false))
                } else {
                    let p = b.floats(&p, "VEC3", 3, None, true);
                    (p, b.floats(&n, "VEC3", 3, None, false))
                };
                targets.push(json!({"POSITION": p, "NORMAL": n}));
            }
            let size = b.bin.len() - before;
            if size > 100_000_000 {
                warnings.push(format!(
                    "mesh '{id}' moves through {} shapes of {} points, {} MB of the file; make it with less detail or fewer frames for a smaller one",
                    targets.len(),
                    d.positions.len(),
                    size / 1_000_000
                ));
            }
            morphs.insert(id, (times, targets, stays));
        }
        if let Some(named) = &asset.shapes {
            let less = |a: &[[f32; 3]], b: &[[f32; 3]]| -> Vec<f32> {
                let pairs = a.iter().flatten().zip(b.iter().flatten());
                pairs.map(|(a, b)| a - b).collect()
            };
            let mut targets = Vec::with_capacity(named.len());
            for (name, by) in named.iter() {
                let on = asset.in_shape(&BTreeMap::from([(name.as_str(), 1.0)]));
                let mut on = on.mesh.to_draw_mesh();
                on.pick(&kept);
                let moved: Vec<f32> = on
                    .source_vertex
                    .iter()
                    .flat_map(|v| by[*v as usize])
                    .collect();
                let p = b.offsets(&moved, true);
                let n = b.offsets(&less(&on.normals, &d.normals), false);
                targets.push(json!({"POSITION": p, "NORMAL": n}));
            }
            shaped.insert(id, targets);
        }
        if let Some(tags) = face_tag_runs(&asset.mesh, &d.triangle_face) {
            mesh_tags.insert(id, tags);
        }
        if several.contains(id.as_str()) {
            mesh_triangles.insert(id, (d.indices, d.triangle_face));
        }
    }

    let ends = big.iter().skip(1).map(|m| m.0).chain([b.bin.len()]);
    let mut big: Vec<(usize, &String)> = ends.zip(&big).map(|(e, m)| (e - m.0, m.1)).collect();
    big.sort_by(|a, b| b.cmp(a));

    // glTF meshes: one per (mesh, material, skin) actually used. A skin adds
    // JOINTS_0/WEIGHTS_0, expanded from mesh vertices to draw vertices.
    let mut gltf_meshes: Vec<Value> = Vec::new();
    type Key<'a> = (
        String,
        Option<String>,
        &'a BTreeMap<String, String>,
        Option<String>,
    );
    let mut gltf_mesh_index: BTreeMap<Key, usize> = BTreeMap::new();
    let mut skin_index: BTreeMap<&str, usize> = BTreeMap::new();
    let mut nodes: Vec<Value> = Vec::new();
    let mut node_index: BTreeMap<&str, usize> = BTreeMap::new();
    let order = scene.nodes_in_order();
    for id in &order {
        node_index.insert(id, node_index.len());
    }
    for id in &order {
        let node = &scene.nodes[*id];
        let mut t = node.local;
        if let Some(pose) = solved.as_ref() {
            if driven.contains(id) {
                t.translation = pose.local[*id].translation;
            }
            if turned.contains(id) {
                t.rotation = pose.local[*id].rotation;
            }
        }
        let mut n = json!({"name": id});
        if t.translation != [0.0; 3] {
            n["translation"] = json!(t.translation);
        }
        if t.rotation != [0.0, 0.0, 0.0, 1.0] {
            n["rotation"] = json!(t.rotation);
        }
        if t.scale != [1.0; 3] {
            n["scale"] = json!(t.scale);
        }
        if !node.children.is_empty() {
            n["children"] = json!(node
                .children
                .iter()
                .map(|c| node_index[c.as_str()])
                .collect::<Vec<_>>());
        }
        if let Some(mesh_id) = &node.mesh {
            if !scene.effectively_visible(id) {
                warnings.push(format!("node '{id}' is hidden; its mesh is not exported"));
            } else {
                let skin = node.skin.as_ref().filter(|s| {
                    scene
                        .skins
                        .get(s.as_str())
                        .is_some_and(|sk| sk.mesh_hash == scene.meshes[mesh_id.as_str()].hash)
                });
                let key = (
                    mesh_id.clone(),
                    node.material.clone(),
                    &node.materials,
                    skin.cloned(),
                );
                let next = gltf_meshes.len();
                let idx = *gltf_mesh_index.entry(key).or_insert(next);
                if idx == next {
                    let (p, nr, tc, ind, color) = mesh_attrs[mesh_id.as_str()];
                    let parts = scene.material_parts(id);
                    let mut mat = |m: Option<&str>| {
                        match m {
                        Some(m) => material_index[m],
                        None => *default_material.get_or_insert_with(|| {
                            materials.push(json!({"name": "default", "pbrMetallicRoughness": {"baseColorFactor": [0.8,0.8,0.8,1.0], "metallicFactor": 0.0, "roughnessFactor": 0.5}}));
                            materials.len() - 1
                        }),
                    }
                    };
                    let first = parts.first().and_then(|p| p.0);
                    let mut prim = json!({"attributes": {"POSITION": p, "NORMAL": nr, "TEXCOORD_0": tc}, "indices": ind, "material": mat(first)});
                    if let Some(c) = color {
                        prim["attributes"]["COLOR_0"] = json!(c);
                    }
                    if let Some(tags) = mesh_tags.get(mesh_id.as_str()) {
                        prim["extras"] = json!({ engine3d_import::gltf::TAGS_EXTRA: tags });
                    }
                    if let Some(sid) = skin {
                        let sk = &scene.skins[sid.as_str()];
                        let map = &draw_maps[mesh_id.as_str()];
                        let joints: Vec<u8> = map
                            .iter()
                            .flat_map(|&v| sk.joint_indices[v as usize])
                            .flat_map(u16::to_le_bytes)
                            .collect();
                        let weights: Vec<f32> =
                            map.iter().flat_map(|&v| sk.weights[v as usize]).collect();
                        let jv = b.push_view(&joints, Some(ARRAY_BUFFER));
                        let ja = b.accessor(jv, UNSIGNED_SHORT, map.len(), "VEC4", None);
                        let wa = b.floats(&weights, "VEC4", 4, Some(ARRAY_BUFFER), false);
                        prim["attributes"]["JOINTS_0"] = json!(ja);
                        prim["attributes"]["WEIGHTS_0"] = json!(wa);
                    }
                    let mut made = json!({"name": mesh_id});
                    if let Some((times, targets, _)) = morphs.get(mesh_id.as_str()) {
                        prim["targets"] = json!(targets);
                        made["weights"] = json!(vec![0.0; times.len()]);
                        let name =
                            |t: &i64| format!("frame {}", *t / engine3d_scene::TICKS_PER_FRAME);
                        made["extras"] =
                            json!({"targetNames": times.iter().map(name).collect::<Vec<_>>()});
                    }
                    if let Some(targets) = shaped.get(mesh_id.as_str()) {
                        prim["targets"] = json!(targets);
                        made["weights"] = json!(vec![0.0; targets.len()]);
                        let named = scene.meshes[mesh_id.as_str()].shapes.as_ref();
                        let names: Vec<&String> = named.iter().flat_map(|s| s.keys()).collect();
                        made["extras"] = json!({ "targetNames": names });
                    }
                    made["primitives"] = json!([prim]);
                    if parts.len() > 1 {
                        // The same corners, and the triangles of each material.
                        let mesh = &scene.meshes[mesh_id.as_str()].mesh;
                        let (corners, faces) = &mesh_triangles[mesh_id.as_str()];
                        let mut prims = Vec::with_capacity(parts.len());
                        for (material, own) in &parts {
                            let mut is_own = vec![false; mesh.faces.len()];
                            own.iter().for_each(|i| is_own[*i] = true);
                            let kept = |t: &(&[u32], &u32)| is_own[*t.1 as usize];
                            let kept = corners.chunks_exact(3).zip(faces).filter(kept);
                            let (c, f): (Vec<&[u32]>, Vec<u32>) = kept.unzip();
                            let c = c.concat();
                            if c.is_empty() {
                                continue;
                            }
                            let bytes: Vec<u8> = c.iter().flat_map(|i| i.to_le_bytes()).collect();
                            let v = b.push_view(&bytes, Some(ELEMENT_ARRAY_BUFFER));
                            let mut one = prim.clone();
                            one["indices"] =
                                json!(b.accessor(v, UNSIGNED_INT, c.len(), "SCALAR", None));
                            one["material"] = json!(mat(*material));
                            if let Some(tags) = face_tag_runs(mesh, &f) {
                                one["extras"] = json!({ engine3d_import::gltf::TAGS_EXTRA: tags });
                            }
                            prims.push(one);
                        }
                        made["primitives"] = json!(prims);
                    }
                    gltf_meshes.push(made);
                }
                n["mesh"] = json!(idx);
                let on = scene.shape_weights(id, None);
                if let Some(named) = scene.meshes[mesh_id]
                    .shapes
                    .as_ref()
                    .filter(|_| !on.is_empty())
                {
                    let all = named
                        .keys()
                        .map(|s| on.get(s.as_str()).copied().unwrap_or(0.0));
                    n["weights"] = json!(all.collect::<Vec<f64>>());
                }
                if let Some(sid) = skin {
                    let next = skin_index.len();
                    n["skin"] = json!(*skin_index.entry(sid.as_str()).or_insert(next));
                }
            }
        }
        nodes.push(n);
    }
    let mut scene_roots: Vec<usize> = scene.roots.iter().map(|r| node_index[r.as_str()]).collect();

    // Skins, in first-use order. Inverse bind matrices are already glTF's (mesh-local
    // space to joint space), column-major.
    let mut skin_list: Vec<(&str, usize)> = skin_index.iter().map(|(k, v)| (*k, *v)).collect();
    skin_list.sort_by_key(|(_, v)| *v);
    let mut skins: Vec<Value> = Vec::new();
    for (sid, _) in skin_list {
        let sk = &scene.skins[sid];
        let ibm: Vec<f32> = sk
            .inverse_bind
            .iter()
            .flatten()
            .map(|x| *x as f32)
            .collect();
        let a = b.floats(&ibm, "MAT4", 16, None, false);
        skins.push(json!({
            "name": sid,
            "joints": sk.joints.iter().map(|j| node_index[j.as_str()]).collect::<Vec<_>>(),
            "inverseBindMatrices": a,
        }));
    }

    // Do the joints stand as they did when their mesh was bound? Then all move it alike.
    let still = rest_world(scene);
    let bound = skin_index.keys().all(|sid| {
        let sk = &scene.skins[*sid];
        let mut by = (0..sk.joints.len()).map(|j| still[&sk.joints[j]] * sk.inverse_bind(j));
        let first = by.next();
        by.all(|m| first.is_some_and(|f| m.abs_diff_eq(f, 1e-6)))
    });

    // Sidecar node table: every scene node, with its engine parent and whether it is a joint.
    let joints: std::collections::BTreeSet<&str> = scene
        .skins
        .values()
        .flat_map(|s| s.joints.iter().map(String::as_str))
        .collect();
    let mut side_nodes: Vec<Value> = order
        .iter()
        .map(|id| {
            let mut n = json!({"gltf_node": node_index[*id], "id": id,
                               "parent": scene.nodes[*id].parent, "kind": "node"});
            if joints.contains(*id) {
                n["joint"] = json!(true);
            }
            n
        })
        .collect();

    // Cameras as extra root nodes.
    let mut view_index: BTreeMap<&str, usize> = BTreeMap::new();
    let mut cameras: Vec<Value> = Vec::new();
    for (id, cam) in &viewed.cameras {
        let zooms = scene.cameras.get(id).is_some_and(|c| {
            let wide = |k: &engine3d_scene::model::CameraKey| (k.vertical_fov_deg, k.ortho_height);
            c.moves.windows(2).any(|k| wide(&k[0]) != wide(&k[1]))
        });
        if zooms {
            warnings.push(format!(
                "camera '{id}' zooms; the file has its way, but only one angle"
            ));
        }
        cameras.push(match cam.ortho_height {
            Some(high) => json!({
                "name": id,
                "type": "orthographic",
                "orthographic": {"xmag": high * 8.0 / 9.0, "ymag": high / 2.0, "znear": cam.near, "zfar": cam.far},
            }),
            None => json!({
                "name": id,
                "type": "perspective",
                "perspective": {"yfov": cam.vertical_fov_deg.to_radians(), "znear": cam.near, "zfar": cam.far},
            }),
        });
        let shift = cam.shifted();
        let swings = scene.cameras.get(id).is_some_and(|c| {
            let at = |k: &engine3d_scene::model::CameraKey| c.at(Some(k.ticks as f64)).shifted();
            let all = || c.moves.iter().map(at);
            let off = |a: f64, b: f64| (a - b).abs() > 1e-4;
            all().any(|s| off(s[0], shift[0]) || off(s[1], shift[1]))
        });
        if swings {
            warnings.push(format!(
                "camera '{id}' is upright and moves, so its lens shifts; the file has one shift"
            ));
        }
        if shift != [0.0; 2] {
            let last = cameras.len() - 1;
            cameras[last]["extras"] = json!({ engine3d_import::gltf::SHIFT_EXTRA: shift });
        }
        let world = cam.view().inverse();
        let (_, r, t) = world.to_scale_rotation_translation();
        nodes.push(json!({"name": id, "camera": cameras.len() - 1, "translation": t.to_array(), "rotation": r.normalize().to_array()}));
        view_index.insert(id, nodes.len() - 1);
        scene_roots.push(nodes.len() - 1);
        side_nodes.push(json!({"gltf_node": nodes.len() - 1, "id": id, "kind": "camera"}));
    }

    // Lights: directional ones shine along local -Z (intensity in lux); point lights sit at
    // the node's translation (intensity in candela = lumens / 4 pi).
    let mut lights: Vec<Value> = Vec::new();
    for (id, light) in &viewed.lights {
        // One that goes along with a node hangs on it, unless a constraint has a say.
        let on = scene
            .carried
            .get(id)
            .filter(|_| !aimed.contains(id.as_str()));
        let on = on.and_then(|n| node_index.get(n.as_str()).copied());
        let light = if on.is_some() {
            &scene.lights[id]
        } else {
            light
        };
        let mut area = None;
        let node = match light.as_ref() {
            Light::Directional {
                direction: _,
                lux,
                color,
                ..
            } => {
                lights.push(
                    json!({"name": id, "type": "directional", "color": color, "intensity": lux}),
                );
                json!({"name": id, "rotation": light.rotation().to_array()})
            }
            Light::Point {
                position,
                lumens,
                color,
                range,
                radius: _,
                profile: _,
                turn: _,
                shadows: _,
            } => {
                let mut l = json!({"name": id, "type": "point", "color": color,
                    "intensity": lumens / (4.0 * std::f64::consts::PI)});
                if let Some(r) = range {
                    l["range"] = json!(r);
                }
                lights.push(l);
                json!({"name": id, "translation": position})
            }
            Light::Spot {
                position,
                direction: _,
                lumens,
                color,
                range,
                radius: _,
                angle_deg,
                blend,
                shadows: _,
            } => {
                let outer = (angle_deg * 0.5).to_radians();
                let mut l = json!({"name": id, "type": "spot", "color": color,
                    "intensity": lumens / (4.0 * std::f64::consts::PI),
                    "spot": {"innerConeAngle": outer * (1.0 - blend), "outerConeAngle": outer}});
                if let Some(r) = range {
                    l["range"] = json!(r);
                }
                lights.push(l);
                // Spots shine along local -Z, like directional lights.
                json!({"name": id, "translation": position, "rotation": light.rotation().to_array()})
            }
            // glTF has no area lights: the nearest is the widest spot there is, as bright
            // straight ahead. The sidecar keeps what it was.
            Light::Area {
                position,
                direction: _,
                size,
                roll_deg: _,
                lumens,
                color,
                shadows: _,
                unseen,
            } => {
                lights.push(json!({"name": id, "type": "spot", "color": color,
                    "intensity": lumens / std::f64::consts::PI,
                    "spot": {"innerConeAngle": 0.0, "outerConeAngle": std::f64::consts::FRAC_PI_2}}));
                let mut a = json!({"size": size, "lumens": lumens});
                if *unseen {
                    a["reflections"] = json!(false);
                }
                area = Some(a);
                json!({"name": id, "translation": position, "rotation": light.rotation().to_array()})
            }
        };
        let over = change::over(light);
        if let Some(l) = lights.last_mut().filter(|_| over > 1.0) {
            l["color"] = json!(light.color().map(|c| c / over));
            l["intensity"] = json!(l["intensity"].as_f64().unwrap_or(0.0) * over);
        }
        let mut node = node;
        node["extensions"] = json!({"KHR_lights_punctual": {"light": lights.len() - 1}});
        nodes.push(node);
        view_index.insert(id, nodes.len() - 1);
        scene_roots.push(nodes.len() - 1);
        if let Some(on) = on {
            scene_roots.pop();
            let child = json!(nodes.len() - 1);
            match nodes[on].get_mut("children").and_then(Value::as_array_mut) {
                Some(all) => all.push(child),
                None => nodes[on]["children"] = json!([child]),
            }
        }
        let mut entry = json!({"gltf_node": nodes.len() - 1, "id": id, "kind": "light"});
        if let Some(a) = area {
            entry["area"] = a;
        }
        side_nodes.push(entry);
    }

    // Animation.
    let mut animations: Vec<Value> = Vec::new();
    let mut points = false;
    if animated {
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        let mut track_notes: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for ((node, path), track) in &scene.tracks {
            let replaced = match path {
                engine3d_protocol::TrackPath::Translation => driven.contains(node.as_str()),
                engine3d_protocol::TrackPath::Rotation => turned.contains(node.as_str()),
                _ => false,
            };
            if replaced {
                continue; // replaced by a baked channel below
            }
            let (keys, note) = gltf_keys(scene, track);
            if let Some(note) = note {
                let of = &mut track_notes.entry(note).or_default();
                of.push(format!("'{node}'/{path:?}"));
            }
            let times: Vec<f32> = keys.iter().map(|(t, _)| *t).collect();
            let values: Vec<f32> = keys
                .iter()
                .flat_map(|(_, v)| v.iter().map(|x| *x as f32))
                .collect();
            let input = b.floats(&times, "SCALAR", 1, None, true);
            let (ty, width, target) = match path {
                engine3d_protocol::TrackPath::Translation => ("VEC3", 3, "translation"),
                engine3d_protocol::TrackPath::Scale => ("VEC3", 3, "scale"),
                _ => ("VEC4", 4, "rotation"),
            };
            let _ = width;
            let output = b.floats(&values, ty, width, None, false);
            let interp = match track.interpolation {
                engine3d_protocol::Interpolation::Step => "STEP",
                _ => "LINEAR",
            };
            samplers.push(json!({"input": input, "output": output, "interpolation": interp}));
            channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": node_index[node.as_str()], "path": target}}));
        }
        for (note, of) in track_notes {
            // Whoever walks in from before frame 0 has twenty joints.
            let more = match of.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            warnings.push(format!("track {}{more}: {note}", of[0]));
        }
        if let Some((times, per_node)) = &baked {
            let input = b.floats(times, "SCALAR", 1, None, true);
            for (node, path, values) in per_node {
                let (ty, width) = if *path == "rotation" {
                    ("VEC4", 4)
                } else {
                    ("VEC3", 3)
                };
                let output = b.floats(values, ty, width, None, false);
                samplers.push(json!({"input": input, "output": output, "interpolation": "LINEAR"}));
                let target = node_index
                    .get(node.as_str())
                    .or_else(|| view_index.get(node.as_str()))
                    .copied()
                    .expect("baked channels name exported nodes, cameras or lights");
                channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": target, "path": path}}));
            }
        }
        let light_index = viewed.lights.keys().enumerate();
        let light_index = light_index.map(|(i, id)| (id.as_str(), i)).collect();
        let changing = change::channels(
            scene,
            &aimed,
            &light_index,
            &view_index,
            &material_index,
            &mut warnings,
        );
        for c in changing {
            points |= c.target["path"] == "pointer";
            let input = b.floats(&c.times, "SCALAR", 1, None, true);
            let output = b.floats(&c.values, c.kind, c.width, None, false);
            let how = if c.step { "STEP" } else { "LINEAR" };
            samplers.push(json!({"input": input, "output": output, "interpolation": how}));
            channels.push(json!({"sampler": samplers.len() - 1, "target": c.target}));
        }
        let mut weights: BTreeMap<&str, usize> = BTreeMap::new();
        for id in &order {
            let mesh = scene.nodes[*id].mesh.as_deref();
            let Some((mesh, (times, _, stays))) = mesh.and_then(|m| Some((m, morphs.get(m)?)))
            else {
                continue;
            };
            if nodes[node_index[id]].get("mesh").is_none() {
                continue;
            }
            let sampler = *weights.entry(mesh).or_insert_with(|| {
                let at: Vec<f32> = times
                    .iter()
                    .map(|t| scene.ticks_to_seconds(*t) as f32)
                    .collect();
                let n = times.len();
                let on: Vec<f32> = (0..n * n)
                    .map(|i| (i / n, i % n))
                    .map(|(at, k)| at == k || (*stays && k < at))
                    .map(|on| f32::from(u8::from(on)))
                    .collect();
                let input = b.floats(&at, "SCALAR", 1, None, true);
                let output = b.floats(&on, "SCALAR", 1, None, false);
                samplers.push(json!({"input": input, "output": output, "interpolation": "LINEAR"}));
                samplers.len() - 1
            });
            channels.push(
                json!({"sampler": sampler, "target": {"node": node_index[id], "path": "weights"}}),
            );
        }
        // Shape weights, all of a node's together at every time any of them has a key.
        for id in &order {
            let tracks: Vec<_> = scene
                .shape_tracks
                .range((id.to_string(), String::new())..)
                .take_while(|((node, _), _)| node == id)
                .map(|(_, t)| t.as_ref())
                .collect();
            let mesh = scene.nodes[*id].mesh.as_deref();
            let named = mesh.and_then(|m| scene.meshes[m].shapes.as_ref());
            let Some(named) = named.filter(|_| !tracks.is_empty()) else {
                continue;
            };
            if nodes[node_index[id]].get("mesh").is_none() {
                continue;
            }
            let steps = |t: &&engine3d_scene::model::Track| {
                t.interpolation == engine3d_protocol::Interpolation::Step
            };
            let mut ticks: std::collections::BTreeSet<i64> = tracks
                .iter()
                .flat_map(|t| t.keys.iter().map(|k| k.0.max(0)))
                .collect();
            let all_step = tracks.iter().all(&steps);
            if !all_step {
                // A jump among straight lines: the value just before it, one tick earlier.
                let jumps = tracks.iter().filter(|t| steps(t));
                let before: Vec<i64> = jumps
                    .flat_map(|t| t.keys.iter().map(|k| k.0 - 1))
                    .filter(|t| *t >= 0)
                    .collect();
                ticks.extend(before);
            }
            let mut at: Vec<f32> = Vec::with_capacity(ticks.len());
            let mut on: Vec<f32> = Vec::with_capacity(ticks.len() * named.len());
            for t in ticks {
                let s = scene.ticks_to_seconds(t) as f32;
                if at.last().is_some_and(|l| *l >= s) {
                    on.truncate(on.len() - named.len());
                } else {
                    at.push(s);
                }
                let w = scene.shape_weights(id, Some(t as f64));
                on.extend(
                    named
                        .keys()
                        .map(|n| w.get(n.as_str()).copied().unwrap_or(0.0) as f32),
                );
            }
            let input = b.floats(&at, "SCALAR", 1, None, true);
            let output = b.floats(&on, "SCALAR", 1, None, false);
            let how = if all_step { "STEP" } else { "LINEAR" };
            samplers.push(json!({"input": input, "output": output, "interpolation": how}));
            channels.push(json!({"sampler": samplers.len() - 1, "target": {"node": node_index[id], "path": "weights"}}));
        }
        if !channels.is_empty() {
            animations.push(json!({"name": "default", "samplers": samplers, "channels": channels}));
        }
    }
    if !opts.clips.is_empty() {
        let whole = animations.pop().unwrap_or_default();
        let below = |id: &str| {
            if !scene.nodes.contains_key(id) {
                let m = format!("no node named '{id}'");
                return Err(ErrorInfo::new(ErrorCode::UnknownNode, m).with_path("/clips"));
            }
            let mut all = std::collections::BTreeSet::new();
            let mut open = vec![id];
            while let Some(id) = open.pop() {
                all.insert(node_index[id]);
                open.extend(scene.nodes[id].children.iter().map(String::as_str));
            }
            Ok(all)
        };
        animations = clips::cut(&mut b, &whole, &opts.clips, &nodes, below)?;
    }

    let frame_range = animated.then(|| {
        let ticks = scene
            .tracks
            .values()
            .flat_map(|t| t.keys.iter().map(|k| k.0))
            .chain(move_ticks(scene));
        let (lo, hi) = ticks.fold((i64::MAX, i64::MIN), |(a, b), t| (a.min(t), b.max(t)));
        let f = |t: i64| t.div_euclid(engine3d_scene::TICKS_PER_FRAME);
        // glTF time starts at 0: see `gltf_keys`.
        [f(lo).max(0), ceil_frame(hi).max(0)]
    });
    if b.bin.len() > 10_000_000 {
        let mb = |n: usize| (n as f64 / 1e5).round() / 10.0;
        let top: Vec<String> = (big.iter().take(3))
            .map(|(n, id)| format!("{id} {} MB", mb(*n)))
            .collect();
        warnings.push(format!(
            "{} MB; the largest meshes: {}. mesh.modify decimate or node.bake make them lighter",
            mb(b.bin.len()),
            top.join(", ")
        ));
    }
    let sidecar = json!({
        "engine3d_sidecar": 1,
        "generator": concat!("engine3d ", env!("CARGO_PKG_VERSION")),
        "units": {"length": "meter", "up": "+Y"},
        "unit_scale": 1.0,
        "fps": [scene.fps.0, scene.fps.1],
        "frame_range": frame_range,
        "nodes": side_nodes,
        "skins": skin_index.iter().map(|(id, i)| json!({"gltf_skin": i, "id": id})).collect::<Vec<_>>(),
        "materials": material_index.iter().map(|(id, i)| json!({"gltf_material": i, "id": id})).collect::<Vec<_>>(),
        "rest_is_bind_pose": bound,
        "dropped": warnings.clone(),
    });

    let mut root = Map::new();
    root.insert(
        "asset".into(),
        json!({"version": "2.0", "generator": concat!("engine3d ", env!("CARGO_PKG_VERSION"))}),
    );
    root.insert("scene".into(), json!(0));
    root.insert("scenes".into(), json!([{"nodes": scene_roots}]));
    root.insert("nodes".into(), Value::Array(nodes));
    if !gltf_meshes.is_empty() {
        root.insert("meshes".into(), Value::Array(gltf_meshes));
    }
    if !skins.is_empty() {
        root.insert("skins".into(), Value::Array(skins));
    }
    let material_extensions: Vec<&str> = [
        "KHR_materials_emissive_strength",
        "KHR_materials_transmission",
        "KHR_materials_volume",
        "KHR_materials_ior",
        "KHR_materials_clearcoat",
        "KHR_materials_sheen",
        "KHR_materials_iridescence",
        "KHR_materials_dispersion",
    ]
    .into_iter()
    .filter(|name| materials.iter().any(|m| !m["extensions"][name].is_null()))
    .chain(placed.then_some("KHR_texture_transform"))
    .collect();
    if !materials.is_empty() {
        root.insert("materials".into(), Value::Array(materials));
    }
    if !images.is_empty() {
        let textures: Vec<Value> = (0..images.len())
            .map(|i| json!({"source": i, "sampler": 0}))
            .collect();
        root.insert("images".into(), Value::Array(images));
        root.insert("textures".into(), Value::Array(textures));
        root.insert(
            "samplers".into(),
            json!([{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]),
        );
    }
    if !cameras.is_empty() {
        root.insert("cameras".into(), Value::Array(cameras));
    }
    if !lights.is_empty() {
        root.insert("extensionsUsed".into(), json!(["KHR_lights_punctual"]));
        root.insert(
            "extensions".into(),
            json!({"KHR_lights_punctual": {"lights": lights}}),
        );
    }
    if !material_extensions.is_empty() {
        let used = root.entry("extensionsUsed").or_insert_with(|| json!([]));
        if let Value::Array(a) = used {
            a.extend(material_extensions.into_iter().map(Value::from));
        }
    }
    if points {
        let used = root.entry("extensionsUsed").or_insert_with(|| json!([]));
        if let Value::Array(a) = used {
            a.push(json!("KHR_animation_pointer"));
        }
    }
    if !animations.is_empty() {
        root.insert("animations".into(), Value::Array(animations));
    }
    if !b.bin.is_empty() {
        root.insert("buffers".into(), json!([{"byteLength": b.bin.len()}]));
        root.insert("bufferViews".into(), Value::Array(b.views));
        root.insert("accessors".into(), Value::Array(b.accessors));
    }
    let json_bytes = serde_json::to_vec(&Value::Object(root)).unwrap_or_default();
    Ok(Exported {
        bytes: glb::write(&json_bytes, &b.bin),
        warnings,
        sidecar,
    })
}

/// A track's keys as glTF seconds, with a note when they had to change. glTF times may not
/// be negative and must increase as f32: keys before frame 0 are replaced by the value at
/// frame 0, and keys that round to one time keep the last.
#[allow(clippy::type_complexity)]
fn gltf_keys(
    scene: &Scene,
    track: &engine3d_scene::model::Track,
) -> (Vec<(f32, Vec<f64>)>, Option<String>) {
    let mut keys: Vec<(i64, Vec<f64>)> = track.keys.clone();
    let mut notes = Vec::new();
    if keys.first().is_some_and(|k| k.0 < 0) {
        let at_zero = engine3d_scene::eval::sample(track, 0.0);
        keys.retain(|k| k.0 > 0);
        keys.insert(0, (0, at_zero));
        notes.push("keys before frame 0 left out (glTF time starts at 0)".to_owned());
    }
    let mut out: Vec<(f32, Vec<f64>)> = Vec::with_capacity(keys.len());
    let mut merged = 0;
    for (t, v) in keys {
        let s = scene.ticks_to_seconds(t) as f32;
        match out.last_mut() {
            Some(last) if last.0 >= s => {
                last.1 = v;
                merged += 1;
            }
            _ => out.push((s, v)),
        }
    }
    if merged > 0 {
        notes.push(format!(
            "{merged} key(s) too close together for glTF's 32-bit times merged"
        ));
    }
    (out, (!notes.is_empty()).then(|| notes.join("; ")))
}

/// Whether an aimed camera or light changes its place as well.
fn goes(scene: &Scene, id: &str) -> bool {
    scene.cameras.contains_key(id)
        || scene.carried.contains_key(id)
        || scene.changing(id).any(|(n, _)| n == "position")
}

/// Times at which moving meshes have a shape, and shapes of nodes a key.
fn move_ticks(scene: &Scene) -> impl Iterator<Item = i64> + '_ {
    let moves = scene.meshes.values().filter_map(|m| m.moves.as_ref());
    let moves = moves.filter(|m| m.skins.is_empty());
    let shapes = scene.shape_tracks.values();
    let shapes = shapes.flat_map(|t| t.keys.iter().map(|k| k.0));
    let cameras = scene.cameras.values();
    let cameras = cameras.flat_map(|c| c.moves.iter().map(|k| k.ticks));
    let values = scene.values.values();
    let values = values.flat_map(|t| t.keys.iter().map(|k| k.0));
    let shapes = shapes.chain(cameras).chain(values);
    moves.flat_map(|m| m.keys.iter().map(|k| k.0)).chain(shapes)
}

/// The first whole frame at or after `ticks`, without overflowing near `i64::MAX`.
fn ceil_frame(ticks: i64) -> i64 {
    let tpf = engine3d_scene::TICKS_PER_FRAME;
    ticks.div_euclid(tpf) + i64::from(ticks.rem_euclid(tpf) != 0)
}

/// Baked translation of every moved node and rotation of every turned node at each whole
/// frame across the tracks' keys: `(times in seconds, [(node, path, values per frame)])`.
/// Quaternion signs are kept continuous so linear blending takes the short way.
#[allow(clippy::type_complexity)]
fn bake(
    scene: &Scene,
    driven: &std::collections::BTreeSet<&str>,
    turned: &std::collections::BTreeSet<&str>,
    aimed: &std::collections::BTreeSet<&str>,
    warnings: &mut Vec<String>,
) -> Result<(Vec<f32>, Vec<(String, &'static str, Vec<f32>)>), ErrorInfo> {
    let tpf = engine3d_scene::TICKS_PER_FRAME;
    let ticks = scene
        .tracks
        .values()
        .flat_map(|t| t.keys.iter().map(|k| k.0))
        .chain(move_ticks(scene));
    let (lo, hi) = ticks.fold((i64::MAX, i64::MIN), |(a, b), t| (a.min(t), b.max(t)));
    // glTF time starts at 0: see `gltf_keys`.
    let (f0, f1) = (lo.div_euclid(tpf).max(0), ceil_frame(hi).max(0));
    // In i128: keys near the i64 limits must not wrap into a small or negative count.
    let count = (f1 as i128 - f0 as i128 + 1).min(i64::MAX as i128) as i64;
    if count > MAX_BAKE_FRAMES {
        let mut e = ErrorInfo::new(
            ErrorCode::ConstraintBakeLimit,
            format!("baking constraints needs {count} frames ({f0}..{f1}); the limit is {MAX_BAKE_FRAMES}"),
        )
        .with_path("/animation")
        .with_hint("Shorten the animation's key range, or export with \"animation\": false.");
        e.constraints = scene.constraints.keys().cloned().collect();
        return Err(e);
    }
    // One channel per moved or turned node, two per camera (translation and rotation).
    let channels = driven.len()
        + turned.len()
        + aimed
            .iter()
            .map(|n| if goes(scene, n) { 2 } else { 1 })
            .sum::<usize>();
    let samples = (channels as u128) * (count as u128);
    if samples > MAX_BAKE_SAMPLES as u128 {
        let mut e = ErrorInfo::new(
            ErrorCode::ConstraintBakeLimit,
            format!(
                "baking constraints needs {samples} channel samples ({channels} channels x {count} frames); the limit is {MAX_BAKE_SAMPLES}"
            ),
        )
        .with_path("/animation")
        .with_hint("Shorten the animation's key range, constrain fewer nodes, or export with \"animation\": false.");
        e.constraints = scene.constraints.keys().cloned().collect();
        return Err(e);
    }
    let mut times = Vec::with_capacity(count as usize);
    let mut per_node: Vec<(String, &'static str, Vec<f32>)> = driven
        .iter()
        .map(|n| {
            (
                (*n).to_owned(),
                "translation",
                Vec::with_capacity(3 * count as usize),
            )
        })
        .chain(turned.iter().map(|n| {
            (
                (*n).to_owned(),
                "rotation",
                Vec::with_capacity(4 * count as usize),
            )
        }))
        .chain(aimed.iter().flat_map(|n| {
            let t = goes(scene, n).then(|| ((*n).to_owned(), "translation", Vec::new()));
            t.into_iter()
                .chain(std::iter::once(((*n).to_owned(), "rotation", Vec::new())))
        }))
        .collect();
    for f in f0..=f1 {
        let pose = Pose::try_evaluate_nodes(scene, Some(f as f64), &[]).map_err(|mut e| {
            e.path = Some("/animation".into());
            e
        })?;
        times.push(scene.ticks_to_seconds(f * tpf) as f32);
        let views = if aimed.is_empty() {
            Default::default()
        } else {
            engine3d_scene::constrain::solve_views(scene, &pose).map_err(|e| {
                let mut info = e.info;
                info.frame = Some(f as f64);
                info.path = Some("/animation".into());
                info
            })?
        };
        for (n, path, v) in &mut per_node {
            // A camera's or light's transform, or a node's local one.
            let (translation, rotation) = if let Some(cam) = views.cameras.get(n.as_str()) {
                let (_, r, t) = cam.view().inverse().to_scale_rotation_translation();
                (t.to_array(), r.normalize().to_array())
            } else if let Some(l) = views.lights.get(n.as_str()) {
                let p = l.place().expect("the sun is not aimed");
                (p, l.rotation().to_array())
            } else {
                let local = &pose.local[n.as_str()];
                (local.translation, local.rotation)
            };
            if *path == "rotation" {
                let mut q = rotation;
                if let [.., a, b, c, d] = v.as_slice() {
                    let dot =
                        q[0] * *a as f64 + q[1] * *b as f64 + q[2] * *c as f64 + q[3] * *d as f64;
                    if dot < 0.0 {
                        q = q.map(|x| -x);
                    }
                }
                v.extend(q.map(|x| x as f32));
            } else {
                v.extend(translation.map(|x| x as f32));
            }
        }
    }
    if scene.constraints.is_empty() {
        return Ok((times, per_node));
    }
    warnings.push(format!(
        "CONSTRAINT_SAMPLED: constrained motion of {} baked at whole frames {f0}..{f1}; motion between frames is linear",
        per_node
            .iter()
            .map(|(n, path, _)| format!("'{n}' ({path})"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    Ok((times, per_node))
}

/// World matrix of every node at the rest pose (helper for tests and callers).
/// Face tags per triangle as run-length `{"tags": [...], "runs": [[tag or -1, count]]}`,
/// so engine3d can restore them on import (other readers ignore `extras`).
fn face_tag_runs(mesh: &engine3d_geometry::Mesh, triangle_face: &[u32]) -> Option<Value> {
    let tags = mesh.tags();
    if tags.is_empty() {
        return None;
    }
    let mut runs: Vec<[i64; 2]> = Vec::new();
    for &f in triangle_face {
        let t = mesh.faces[f as usize]
            .tag
            .as_ref()
            .and_then(|t| tags.binary_search(t).ok())
            .map_or(-1, |i| i as i64);
        match runs.last_mut() {
            Some(r) if r[0] == t => r[1] += 1,
            _ => runs.push([t, 1]),
        }
    }
    Some(json!({"tags": tags, "runs": runs}))
}

pub fn rest_world(scene: &Scene) -> BTreeMap<String, DMat4> {
    Pose::evaluate(scene, None).world
}

/// How thick the things of a material are, for programs that do not follow light through them.
fn thickness(scene: &Scene, material: &str) -> Option<f64> {
    let users = scene.nodes.values();
    let users = users.filter(|n| n.material.as_deref() == Some(material));
    let thick = users
        .filter_map(|n| {
            let b = scene.meshes.get(n.mesh.as_ref()?)?.mesh.local_bounds();
            Some((b.max - b.min).min_element())
        })
        .fold(0.0, f64::max);
    (thick > 0.0 && thick.is_finite()).then_some(thick)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_protocol::Op;
    use engine3d_scene::{apply_op, Changes};
    use glam::{DQuat, DVec3};

    fn build(ops: &[&str]) -> Scene {
        let mut s = Scene::default();
        let mut ch = Changes::default();
        for (i, o) in ops.iter().enumerate() {
            let op: Op = serde_json::from_str(o).unwrap();
            apply_op(&mut s, &op, i, &mut ch).unwrap();
        }
        s
    }

    #[test]
    fn exports_valid_glb_with_shared_mesh_and_animation() {
        let s = build(&[
            r#"{"op":"mesh.box","id":"wheel","size":[1,1,1]}"#,
            r#"{"op":"material.create","id":"rubber","roughness":0.9}"#,
            r#"{"op":"node.create","id":"car"}"#,
            r#"{"op":"node.create","id":"w1","mesh":"wheel","material":"rubber","parent":"car","translation":[1,0,0]}"#,
            r#"{"op":"node.create","id":"w2","mesh":"wheel","material":"rubber","parent":"car","translation":[-1,0,0]}"#,
            r#"{"op":"camera.look_at","id":"cam","eye":[3,2,4],"target":[0,0,0]}"#,
            r#"{"op":"light.directional","id":"sun"}"#,
            r#"{"op":"light.point","id":"bulb","position":[0,2,0],"lumens":1600,"range":5}"#,
            r#"{"op":"light.spot","id":"spot","position":[1,2,0],"target":[1,0,0],"angle_deg":60,"blend":0.5}"#,
            r#"{"op":"light.area","id":"panel","position":[0,1,0],"direction":[1,0,0],"size":[2,0.5],"lumens":1000}"#,
            r#"{"op":"track.set","node":"car","path":"translation","keys":[[0,[0,0,0]],[30,[1,0,0]]]}"#,
        ]);
        let out = export_glb(&s, GlbOptions::default()).unwrap();
        let (json, bin) = glb::read(&out.bytes).unwrap();
        let doc: Value = serde_json::from_slice(json).unwrap();
        assert_eq!(
            doc["meshes"].as_array().unwrap().len(),
            1,
            "both wheels share one glTF mesh"
        );
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 8);
        // The point light: candela = lumens / 4 pi, at the node's translation.
        let lights = doc["extensions"]["KHR_lights_punctual"]["lights"]
            .as_array()
            .unwrap();
        let bulb = lights.iter().find(|l| l["name"] == "bulb").unwrap();
        assert_eq!(bulb["type"], "point");
        assert_eq!(bulb["range"], 5.0);
        let cd = bulb["intensity"].as_f64().unwrap();
        assert!((cd - 1600.0 / (4.0 * std::f64::consts::PI)).abs() < 1e-9);
        let node = doc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["name"] == "bulb")
            .unwrap();
        assert_eq!(node["translation"], json!([0.0, 2.0, 0.0]));
        // The spot: half-angles in radians, inner = (1 - blend) * outer, aimed along -Z.
        let spot = lights.iter().find(|l| l["name"] == "spot").unwrap();
        let outer = spot["spot"]["outerConeAngle"].as_f64().unwrap();
        let inner = spot["spot"]["innerConeAngle"].as_f64().unwrap();
        assert!((outer - 30f64.to_radians()).abs() < 1e-9);
        assert!((inner - outer * 0.5).abs() < 1e-9);
        let node = doc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["name"] == "spot")
            .unwrap();
        let q: Vec<f64> = serde_json::from_value(node["rotation"].clone()).unwrap();
        let aim = DQuat::from_xyzw(q[0], q[1], q[2], q[3]) * DVec3::NEG_Z;
        assert!((aim - DVec3::NEG_Y).length() < 1e-9, "{aim}");
        // The area light: the widest spot, as bright straight ahead; its width stays level.
        let panel = lights.iter().find(|l| l["name"] == "panel").unwrap();
        assert_eq!(panel["type"], "spot");
        let cd = panel["intensity"].as_f64().unwrap();
        assert!((cd - 1000.0 / std::f64::consts::PI).abs() < 1e-9);
        let nodes = doc["nodes"].as_array().unwrap();
        let node = nodes.iter().find(|n| n["name"] == "panel").unwrap();
        let q: Vec<f64> = serde_json::from_value(node["rotation"].clone()).unwrap();
        let turn = DQuat::from_xyzw(q[0], q[1], q[2], q[3]);
        assert!((turn * DVec3::NEG_Z - DVec3::X).length() < 1e-9);
        assert!((turn * DVec3::X - DVec3::Z).length() < 1e-9);
        assert_eq!(doc["nodes"][0]["children"], json!([1, 2]));
        assert_eq!(
            doc["animations"][0]["channels"][0]["target"]["path"],
            "translation"
        );
        let input = &doc["accessors"][doc["animations"][0]["samplers"][0]["input"]
            .as_u64()
            .unwrap() as usize];
        assert_eq!(input["max"], json!([1.0]), "30 frames at 30 fps = 1 s");
        assert_eq!(
            bin.len(),
            doc["buffers"][0]["byteLength"].as_u64().unwrap() as usize
        );
        assert!(out.warnings.is_empty());
    }

    #[test]
    fn embeds_textures_used_by_materials() {
        // Smallest valid header-checked PNG bytes are enough: the exporter copies bytes.
        let png: Vec<u8> = [
            &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..],
            &[0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0, 0, 0, 0, 0, 0, 0],
        ]
        .concat();
        let b64 = base64_encode(&png);
        let s = build(&[
            &format!(r#"{{"op":"texture.create","id":"wood","data_base64":"{b64}"}}"#),
            &format!(r#"{{"op":"texture.create","id":"twin","data_base64":"{b64}"}}"#),
            &format!(r#"{{"op":"texture.create","id":"unused","data_base64":"{b64}"}}"#),
            r#"{"op":"material.create","id":"m","base_color_texture":"wood","normal_texture":"twin","roughness_texture":"wood"}"#,
            r#"{"op":"mesh.box","id":"cube"}"#,
            r#"{"op":"node.create","id":"n","mesh":"cube","material":"m"}"#,
        ]);
        let out = export_glb(&s, GlbOptions::default()).unwrap();
        let (json, bin) = glb::read(&out.bytes).unwrap();
        let doc: Value = serde_json::from_slice(json).unwrap();
        assert_eq!(
            doc["images"].as_array().unwrap().len(),
            1,
            "unused texture skipped, two alike stored once"
        );
        assert_eq!(doc["images"][0]["mimeType"], "image/png");
        let view = &doc["bufferViews"][doc["images"][0]["bufferView"].as_u64().unwrap() as usize];
        let off = view["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(
            &bin[off..off + png.len()],
            &png[..],
            "image bytes embedded as given"
        );
        let mat = &doc["materials"][0];
        assert_eq!(mat["pbrMetallicRoughness"]["baseColorTexture"]["index"], 0);
        assert_eq!(mat["normalTexture"]["index"], 0);
        assert_eq!(doc["textures"][0], json!({"source": 0, "sampler": 0}));
        assert_eq!(
            out.warnings.len(),
            1,
            "a roughness picture that cannot be read is left out"
        );
        // A real one goes in with metal, which the file keeps together.
        let s = build(&[
            r#"{"op":"texture.create","id":"rough","pattern":{"kind":"wood","map":"roughness","size":64}}"#,
            r#"{"op":"material.create","id":"m","roughness_texture":"rough"}"#,
            r#"{"op":"mesh.box","id":"cube"}"#,
            r#"{"op":"node.create","id":"n","mesh":"cube","material":"m"}"#,
        ]);
        let out = export_glb(&s, GlbOptions::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let doc: Value = serde_json::from_slice(glb::read(&out.bytes).unwrap().0).unwrap();
        let mat = &doc["materials"][0]["pbrMetallicRoughness"];
        assert_eq!(mat["metallicRoughnessTexture"]["index"], 0);
    }

    #[test]
    fn skinned_animated_glb_round_trips() {
        let s = build(&[
            r#"{"op":"mesh.cylinder","id":"tube","radius":0.1,"height":2,"segments":12,"rings":16}"#,
            r#"{"op":"node.create","id":"shoulder"}"#,
            r#"{"op":"node.create","id":"elbow","parent":"shoulder","translation":[0,1,0]}"#,
            r#"{"op":"node.create","id":"arm","mesh":"tube","translation":[0,1,0]}"#,
            r#"{"op":"skin.create","id":"arm_skin","node":"arm","joints":["shoulder","elbow"]}"#,
            r#"{"op":"track.set","node":"elbow","path":"rotation_euler_deg","keys":[[0,[0,0,0]],[30,[0,0,90]]]}"#,
            r#"{"op":"track.set","node":"shoulder","path":"translation","keys":[[0,[0,0,0]],[10,[0,0.5,0]]],"interpolation":"step"}"#,
        ]);
        let out = export_glb(&s, GlbOptions::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let (json, _) = glb::read(&out.bytes).unwrap();
        let doc: Value = serde_json::from_slice(json).unwrap();
        assert_eq!(doc["skins"][0]["joints"], json!([0, 1]));
        assert_eq!(doc["nodes"][2]["skin"], 0);
        let prim = &doc["meshes"][0]["primitives"][0]["attributes"];
        assert_eq!(
            doc["accessors"][prim["JOINTS_0"].as_u64().unwrap() as usize]["componentType"],
            5123
        );

        let b64 = base64_encode(&out.bytes);
        let back = build(&[&format!(
            r#"{{"op":"scene.import","format":"glb","data_base64":"{b64}"}}"#
        )]);
        assert_eq!(back.skins.len(), 1);
        let skin = back.skins.values().next().unwrap();
        assert_eq!(skin.joints, ["shoulder", "elbow"]);
        for (a, b) in skin
            .inverse_bind
            .iter()
            .zip(&s.skins["arm_skin"].inverse_bind)
        {
            for k in 0..16 {
                assert!((a[k] - b[k]).abs() < 1e-6);
            }
        }
        assert_eq!(back.tracks.len(), 2);
        assert_eq!(
            back.tracks[&(
                "shoulder".to_string(),
                engine3d_protocol::TrackPath::Translation
            )]
                .interpolation,
            engine3d_protocol::Interpolation::Step
        );
        // Deformed vertices agree at the rest, halfway and end poses (and around the step).
        let rest = &s.meshes["tube"].mesh.positions;
        let rest_back = &back.meshes[back.nodes["arm"].mesh.as_deref().unwrap()]
            .mesh
            .positions;
        let near = |p: &[f64; 3]| {
            (0..rest.len())
                .min_by(|&i, &j| {
                    let d = |k: usize| (0..3).map(|c| (rest[k][c] - p[c]).powi(2)).sum::<f64>();
                    d(i).total_cmp(&d(j))
                })
                .unwrap()
        };
        let map: Vec<usize> = rest_back.iter().map(near).collect();
        for frame in [0.0, 9.0, 10.0, 15.0, 30.0] {
            let a = Pose::evaluate(&s, Some(frame))
                .skinned_positions(&s, "arm")
                .unwrap();
            let b = Pose::evaluate(&back, Some(frame))
                .skinned_positions(&back, "arm")
                .unwrap();
            for (i, p) in b.iter().enumerate() {
                assert!(
                    (*p - a[map[i]]).length() < 1e-5,
                    "frame {frame}: {p} vs {}",
                    a[map[i]]
                );
            }
        }
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in bytes.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..4 {
                if k <= c.len() {
                    out.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }
}

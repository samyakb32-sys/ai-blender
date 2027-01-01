//! glTF 2.0 (JSON + buffers) and GLB reader into a neutral [`Document`].
//!
//! Read: triangle primitives (POSITION, TEXCOORD_0, COLOR_0 without its alpha, indices, JOINTS_0/WEIGHTS_0),
//! metal/roughness materials with their five texture slots, PNG images, the node tree
//! with TRS or matrix transforms, skins, morph targets, animations, cameras and punctual
//! lights. Dropped with a warning: non-triangle primitives, non-PNG images, second UV sets, a second set of joint influences.
//! Cubic-spline animation keys are read as linear (their in/out tangents are dropped).
//! Face tags written by engine3d's own exporter (primitive `extras`) are restored.

use crate::shade::Corners;
use crate::{image, Welder};
use base64::Engine as _;
use engine3d_geometry::Mesh;
use glam::{DMat4, DQuat};
use serde_json::Value;

/// Key in a material's `extras` for light under the surface: glTF has no field for it.
pub const SUBSURFACE_EXTRA: &str = "engine3d_subsurface";

/// Shift of a camera's lens, which glTF has no word for.
pub const SHIFT_EXTRA: &str = "lens_shift";
/// Key there for how thin the film gets on top, in nanometres.
pub const FILM_EXTRA: &str = "engine3d_film_least_nm";

fn finish(m: &Value, i: usize, warnings: &mut Vec<String>) -> Finish {
    let mut f = Finish::default();
    let three = |v: &Value| -> Option<[f64; 3]> {
        let v = v.as_array().filter(|v| v.len() == 3)?;
        Some([0, 1, 2].map(|k| v[k].as_f64().unwrap_or(0.0)))
    };
    let coat = &m["extensions"]["KHR_materials_clearcoat"];
    let sheen = &m["extensions"]["KHR_materials_sheen"];
    if coat.is_object() {
        f.coat = coat["clearcoatFactor"].as_f64().unwrap_or(0.0);
        f.coat_roughness = coat["clearcoatRoughnessFactor"].as_f64().unwrap_or(0.0);
    }
    if sheen.is_object() {
        f.sheen = three(&sheen["sheenColorFactor"]).unwrap_or([0.0; 3]);
        f.sheen_roughness = sheen["sheenRoughnessFactor"].as_f64().unwrap_or(0.0);
    }
    let film = &m["extensions"]["KHR_materials_iridescence"];
    if film.is_object() {
        f.iridescence = film["iridescenceFactor"].as_f64().unwrap_or(0.0);
        f.film_ior = film["iridescenceIor"].as_f64().unwrap_or(1.3);
        let most = film["iridescenceThicknessMaximum"]
            .as_f64()
            .unwrap_or(400.0);
        // Without a picture of it, the film is as thick as it gets everywhere.
        f.film_nm = m["extras"][FILM_EXTRA]
            .as_f64()
            .map_or([most; 2], |least| [least, most]);
    }
    f.dispersion = m["extensions"]["KHR_materials_dispersion"]["dispersion"]
        .as_f64()
        .unwrap_or(0.0);
    let pictures = [
        &film["iridescenceTexture"],
        &film["iridescenceThicknessTexture"],
        &coat["clearcoatTexture"],
        &coat["clearcoatRoughnessTexture"],
        &coat["clearcoatNormalTexture"],
        &sheen["sheenColorTexture"],
        &sheen["sheenRoughnessTexture"],
    ];
    if pictures.iter().any(|t| !t.is_null()) {
        warnings.push(format!(
            "material {i}: textures of its coat, sheen or film are not imported; all are even"
        ));
    }
    let under = &m["extras"][SUBSURFACE_EXTRA];
    if let Some(d) = under["distance"].as_f64() {
        f.subsurface = d;
        f.subsurface_color = three(&under["color"]);
    }
    f
}

/// Key in a primitive's `extras` holding engine3d face tags (see `engine3d-formats`).
pub const TAGS_EXTRA: &str = "engine3d_face_tags";

pub use crate::document::*;

/// Split GLB bytes into its JSON chunk and BIN chunk (empty if absent).
pub fn split_glb(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    const MAGIC: u32 = 0x4654_6C67;
    const CHUNK_JSON: u32 = 0x4E4F_534A;
    const CHUNK_BIN: u32 = 0x004E_4942;
    let u32_at = |o: usize| -> Result<u32, String> {
        bytes
            .get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
            .ok_or_else(|| "truncated GLB".to_owned())
    };
    if u32_at(0)? != MAGIC || u32_at(4)? != 2 {
        return Err("not a glTF 2.0 binary".into());
    }
    if u32_at(8)? as usize != bytes.len() {
        return Err("GLB length field does not match file size".into());
    }
    let json_len = u32_at(12)? as usize;
    if u32_at(16)? != CHUNK_JSON {
        return Err("first chunk is not JSON".into());
    }
    let json = bytes.get(20..20 + json_len).ok_or("truncated JSON chunk")?;
    let mut bin: &[u8] = &[];
    let next = 20 + json_len;
    if next + 8 <= bytes.len() {
        let bin_len = u32_at(next)? as usize;
        if u32_at(next + 4)? == CHUNK_BIN {
            bin = bytes
                .get(next + 8..next + 8 + bin_len)
                .ok_or("truncated BIN chunk")?;
        }
    }
    Ok((json, bin))
}

/// Loader for files referenced by a `.gltf` (relative URI) -> bytes.
pub type Loader<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

/// Parse a `.gltf` (JSON) or `.glb` document.
pub fn parse(bytes: &[u8], glb: bool, load: Loader) -> Result<Document, String> {
    let (json, bin) = if glb {
        split_glb(bytes)?
    } else {
        (bytes, &[][..])
    };
    let doc: Value = serde_json::from_slice(json).map_err(|e| format!("bad glTF JSON: {e}"))?;
    let version = doc["asset"]["version"].as_str().unwrap_or("");
    if !version.starts_with('2') {
        return Err(format!("unsupported glTF version {version:?} (need 2.x)"));
    }
    let mut warnings = Vec::new();
    if let Some(req) = doc["extensionsRequired"].as_array() {
        let names: Vec<&str> = req.iter().filter_map(Value::as_str).collect();
        if !names.is_empty() {
            return Err(format!(
                "required glTF extensions are not supported: {}",
                names.join(", ")
            ));
        }
    }

    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for (i, b) in arr(&doc, "buffers").iter().enumerate() {
        let data = match b["uri"].as_str() {
            None if i == 0 && glb => bin.to_vec(),
            None => return Err(format!("buffer {i} has no data")),
            Some(uri) => uri_bytes(uri, load).map_err(|e| format!("buffer {i}: {e}"))?,
        };
        let len = b["byteLength"].as_u64().unwrap_or(data.len() as u64) as usize;
        if data.len() < len {
            return Err(format!("buffer {i} is shorter than its byteLength"));
        }
        buffers.push(data);
    }
    let r = Reader {
        doc: &doc,
        buffers: &buffers,
    };

    let mut images = Vec::new();
    for (i, im) in arr(&doc, "images").iter().enumerate() {
        let name = im["name"].as_str().map(str::to_owned);
        let bytes = if let Some(v) = im["bufferView"].as_u64() {
            r.view(v as usize).map(<[u8]>::to_vec)
        } else if let Some(uri) = im["uri"].as_str() {
            uri_bytes(uri, load)
        } else {
            Err("no data".into())
        };
        let png = match bytes {
            Ok(b) => image::to_png(b, im["uri"].as_str().unwrap_or("")),
            Err(e) => Err(e),
        };
        let png = match png {
            Ok(b) => Some(b),
            Err(e) => {
                warnings.push(format!("image {i}: {e}; skipped"));
                None
            }
        };
        images.push(GImage { name, png });
    }
    let texture_image = |t: &Value| -> Option<usize> {
        let ti = t["index"].as_u64()? as usize;
        doc["textures"][ti]["source"].as_u64().map(|s| s as usize)
    };

    let mut materials = Vec::new();
    for (i, m) in arr(&doc, "materials").iter().enumerate() {
        let pbr = &m["pbrMetallicRoughness"];
        let mut base_color = [1.0; 4];
        if let Some(c) = pbr["baseColorFactor"].as_array() {
            for (k, v) in c.iter().take(4).enumerate() {
                base_color[k] = v.as_f64().unwrap_or(1.0);
            }
        }
        let mut emissive = [0.0; 3];
        if let Some(c) = m["emissiveFactor"].as_array() {
            for (k, v) in c.iter().take(3).enumerate() {
                emissive[k] = v.as_f64().unwrap_or(0.0);
            }
        }
        if let Some(s) =
            m["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"].as_f64()
        {
            emissive = emissive.map(|e| e * s);
        }
        let glass = &m["extensions"]["KHR_materials_transmission"];
        if !glass["transmissionTexture"].is_null() {
            warnings.push(format!(
                "material {i}: the transmission texture is not imported; the whole material is \
                 glass"
            ));
        }
        if m["extensions"]["KHR_materials_volume"]["attenuationDistance"].is_number() {
            warnings.push(format!(
                "material {i}: glass that colours light with depth is not supported; tint it \
                 with base_color"
            ));
        }
        let mut textures = Vec::new();
        let mut lies: Option<UvPlace> = None;
        for (key, slot) in [
            (&pbr["baseColorTexture"], "base_color"),
            (&pbr["metallicRoughnessTexture"], "metallic_roughness"),
            (&m["normalTexture"], "normal"),
            (&m["occlusionTexture"], "occlusion"),
            (&m["emissiveTexture"], "emissive"),
        ] {
            if key.is_null() {
                continue;
            }
            if key["texCoord"].as_u64().unwrap_or(0) != 0 {
                warnings.push(format!(
                    "material {i}: {slot} uses a second UV set; not imported"
                ));
                continue;
            }
            if let Some(img) = texture_image(key) {
                textures.push((slot.to_owned(), img));
                let own = place(&key["extensions"]["KHR_texture_transform"]);
                if *lies.get_or_insert(own) != own {
                    warnings.push(format!(
                        "material {i}: its pictures lie differently on the surface; all of them \
                         lie as the first one here"
                    ));
                }
            }
        }
        let alpha_cutoff = (m["alphaMode"].as_str() == Some("MASK"))
            .then(|| m["alphaCutoff"].as_f64().unwrap_or(0.5));
        let blend = m["alphaMode"].as_str() == Some("BLEND");
        if !blend && alpha_cutoff.is_none() {
            // glTF: the alpha of a solid material means nothing.
            base_color[3] = 1.0;
        }
        let volume = &m["extensions"]["KHR_materials_volume"];
        let attenuation = volume["attenuationDistance"].as_f64().map(|d| {
            let c = &volume["attenuationColor"];
            ([0, 1, 2].map(|k| c[k].as_f64().unwrap_or(1.0)), d)
        });
        materials.push(GMaterial {
            name: m["name"].as_str().map(str::to_owned),
            base_color,
            metallic: pbr["metallicFactor"].as_f64().unwrap_or(1.0),
            roughness: pbr["roughnessFactor"].as_f64().unwrap_or(1.0),
            emissive,
            alpha_cutoff,
            alpha_blend: blend && textures.iter().any(|t| t.0 == "base_color"),
            attenuation,
            transmission: glass["transmissionFactor"].as_f64().unwrap_or(0.0),
            ior: m["extensions"]["KHR_materials_ior"]["ior"]
                .as_f64()
                .unwrap_or(1.5),
            finish: finish(m, i, &mut warnings),
            double_sided: m["doubleSided"].as_bool().unwrap_or(false),
            textures,
            place: lies.unwrap_or_default(),
        });
    }

    let mut meshes = Vec::new();
    let mut skipped_modes = 0;
    for (mi, m) in arr(&doc, "meshes").iter().enumerate() {
        let mut out = GMesh {
            name: m["name"].as_str().map(str::to_owned),
            shapes: Vec::new(),
            primitives: Vec::new(),
        };
        let mut all = (m["primitives"].as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .peekable();
        while let Some(p) = all.next() {
            if p["mode"].as_u64().unwrap_or(4) != 4 {
                skipped_modes += 1;
                continue;
            }
            // Our own files: one mesh whose faces have materials by tag.
            let mut one = vec![p];
            let mut by_tag: Vec<(String, usize)> = Vec::new();
            let mut taken = tags_of(p);
            while let Some(q) = all.next_if(|q| {
                let tags = tags_of(q);
                q["attributes"] == p["attributes"]
                    && q["targets"] == p["targets"]
                    && q["mode"].as_u64().unwrap_or(4) == 4
                    && q["indices"].is_u64()
                    && p["indices"].is_u64()
                    && q["material"].is_u64()
                    && !tags.is_empty()
                    && tags.is_disjoint(&taken)
            }) {
                let m = q["material"].as_u64().unwrap_or(0) as usize;
                let tags = tags_of(q);
                by_tag.extend(tags.iter().map(|t| ((*t).to_owned(), m)));
                taken.extend(tags);
                one.push(q);
            }
            let mesh = r.primitive(&one).map_err(|e| format!("mesh {mi}: {e}"))?;
            if !p["attributes"]["JOINTS_1"].is_null() {
                warnings.push(format!(
                    "mesh {mi}: more than 4 joint influences per vertex; only JOINTS_0/WEIGHTS_0 imported"
                ));
            }
            let (mesh, skin_weights, shapes, normals) = mesh;
            out.primitives.push(GPrim {
                mesh,
                material: p["material"].as_u64().map(|v| v as usize),
                by_tag,
                skin_weights,
                normals,
                shapes,
                moves: Vec::new(),
            });
        }
        let count = out.primitives.first().map_or(0, |p| p.shapes.len());
        if out.primitives.iter().any(|p| p.shapes.len() != count) {
            return Err(format!("mesh {mi}: its primitives differ in morph targets"));
        }
        let names = (0..count).map(|i| m["extras"]["targetNames"][i].as_str().unwrap_or(""));
        for (i, name) in shape_names(names).into_iter().enumerate() {
            out.shapes
                .push((name, m["weights"][i].as_f64().unwrap_or(0.0)));
        }
        meshes.push(out);
    }
    if skipped_modes > 0 {
        warnings.push(format!(
            "{skipped_modes} non-triangle primitives (points/lines/strips) skipped"
        ));
    }

    let mut nodes = Vec::new();
    let (cameras, camera_of) = read_cameras(&doc, &mut warnings);
    let (lights, light_of) = read_lights(&doc);
    for n in arr(&doc, "nodes") {
        let mut g = GNode {
            name: n["name"].as_str().map(str::to_owned),
            mesh: n["mesh"].as_u64().map(|v| v as usize),
            skin: n["skin"].as_u64().map(|v| v as usize),
            children: n["children"]
                .as_array()
                .map(|c| {
                    c.iter()
                        .filter_map(Value::as_u64)
                        .map(|v| v as usize)
                        .collect()
                })
                .unwrap_or_default(),
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            weights: n["weights"]
                .as_array()
                .map(|w| w.iter().filter_map(Value::as_f64).collect()),
            camera: n["camera"]
                .as_u64()
                .and_then(|v| *camera_of.get(v as usize)?),
            light: n["extensions"]["KHR_lights_punctual"]["light"]
                .as_u64()
                .and_then(|v| *light_of.get(v as usize)?),
        };
        if let Some(m) = n["matrix"].as_array() {
            let v: Vec<f64> = m.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            if v.len() == 16 {
                let (s, r, t) = DMat4::from_cols_slice(&v).to_scale_rotation_translation();
                g.translation = t.to_array();
                g.rotation = unit(r).to_array();
                g.scale = s.to_array();
            }
        } else {
            g.translation = vec3(&n["translation"]).unwrap_or([0.0; 3]);
            if let Some(q) = n["rotation"].as_array() {
                let q: Vec<f64> = q.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
                if q.len() == 4 {
                    g.rotation = unit(DQuat::from_xyzw(q[0], q[1], q[2], q[3])).to_array();
                }
            }
            g.scale = vec3(&n["scale"]).unwrap_or([1.0; 3]);
        }
        nodes.push(g);
    }
    let mut skins = Vec::new();
    for (si, sk) in arr(&doc, "skins").iter().enumerate() {
        let joints: Vec<usize> = sk["joints"]
            .as_array()
            .map(|j| {
                j.iter()
                    .filter_map(Value::as_u64)
                    .map(|v| v as usize)
                    .collect()
            })
            .unwrap_or_default();
        if joints.is_empty() || joints.iter().any(|&j| j >= nodes.len()) {
            return Err(format!("skin {si} has no joints or a missing joint node"));
        }
        let inverse_bind = match sk["inverseBindMatrices"].as_u64() {
            Some(a) => {
                let (v, c) = r.accessor(a as usize)?;
                if c != 16 || v.len() != 16 * joints.len() {
                    return Err(format!(
                        "skin {si}: inverseBindMatrices must be one MAT4 per joint"
                    ));
                }
                v.chunks_exact(16)
                    .map(|m| std::array::from_fn(|k| m[k]))
                    .collect()
            }
            None => vec![DMat4::IDENTITY.to_cols_array(); joints.len()],
        };
        skins.push(GSkin {
            name: sk["name"].as_str().map(str::to_owned),
            joints,
            inverse_bind,
        });
    }
    for (i, node) in nodes.iter().enumerate() {
        if node.skin.is_some_and(|s| s >= skins.len()) {
            return Err(format!("node {i} references a missing skin"));
        }
    }

    let mut animations = Vec::new();
    let (mut other_channels, mut cubic) = (0, 0);
    for (ai, an) in arr(&doc, "animations").iter().enumerate() {
        let samplers = arr(an, "samplers");
        let mut out = GAnimation {
            name: an["name"].as_str().map(str::to_owned),
            ..GAnimation::default()
        };
        for ch in arr(an, "channels") {
            let changed = pointed(&ch["target"]).filter(|(on, _)| match on {
                GTarget::Light(i) => *i < lights.len(),
                GTarget::Material(i) => *i < materials.len(),
            });
            let path = match ch["target"]["path"].as_str() {
                Some("translation") => GPath::Translation,
                Some("rotation") => GPath::Rotation,
                Some("scale") => GPath::Scale,
                Some("weights") => GPath::Weights,
                Some("pointer") if changed.is_some() => GPath::Translation,
                _ => {
                    other_channels += 1;
                    continue;
                }
            };
            let node = ch["target"]["node"].as_u64().map(|v| v as usize);
            let Some(node) = node.or(changed.map(|_| 0)) else {
                continue;
            };
            if node >= nodes.len() && changed.is_none() {
                return Err(format!("animation {ai} targets a missing node"));
            }
            let smp = ch["sampler"]
                .as_u64()
                .and_then(|i| samplers.get(i as usize))
                .ok_or(format!("animation {ai}: channel without a sampler"))?;
            let interp = smp["interpolation"].as_str().unwrap_or("LINEAR");
            let (times, _) = r.accessor(
                smp["input"]
                    .as_u64()
                    .ok_or(format!("animation {ai}: sampler without input"))?
                    as usize,
            )?;
            let (vals, comps) = r.accessor(
                smp["output"]
                    .as_u64()
                    .ok_or(format!("animation {ai}: sampler without output"))?
                    as usize,
            )?;
            let want = match path {
                _ if changed.is_some_and(|(_, what)| what == "base_color") => 4,
                _ if changed
                    .is_some_and(|(_, w)| w.ends_with(" offset") || w.ends_with(" scale")) =>
                {
                    2
                }
                _ if changed.is_some_and(|(_, what)| !matches!(what, "color" | "emissive")) => 1,
                GPath::Rotation => 4,
                GPath::Weights => {
                    let mesh = nodes[node].mesh.and_then(|m| meshes.get(m));
                    mesh.map_or(0, |m| m.shapes.len())
                }
                _ => 3,
            };
            if want == 0 {
                other_channels += 1;
                continue;
            }
            let per_key = if interp == "CUBICSPLINE" { 3 } else { 1 };
            let width = if path == GPath::Weights { 1 } else { want };
            if comps != width || vals.len() != times.len() * want * per_key || times.is_empty() {
                return Err(format!(
                    "animation {ai}: sampler output does not match its input"
                ));
            }
            if times.windows(2).any(|w| w[1] <= w[0]) {
                return Err(format!("animation {ai}: key times must increase"));
            }
            cubic += (per_key == 3) as usize;
            let mut values: Vec<Vec<f64>> = (0..times.len())
                .map(|k| {
                    // Cubic spline keys are (in-tangent, value, out-tangent).
                    let o = (k * per_key + per_key / 2) * want;
                    vals[o..o + want].to_vec()
                })
                .collect();
            if let Some((on, what)) = changed {
                // Into the units of the document.
                let by = match (on, what) {
                    (GTarget::Light(i), "brightness")
                        if !matches!(lights[i].kind, GLightKind::Directional { .. }) =>
                    {
                        4.0 * std::f64::consts::PI
                    }
                    (GTarget::Material(i), "emissive") => arr(&doc, "materials")[i]["extensions"]
                        ["KHR_materials_emissive_strength"]["emissiveStrength"]
                        .as_f64()
                        .unwrap_or(1.0),
                    _ => 1.0,
                };
                values.iter_mut().flatten().for_each(|v| *v *= by);
            }
            let channel = GChannel {
                node,
                path,
                step: interp == "STEP",
                times,
                values,
            };
            match changed {
                Some((on, what)) => out.changes.push(GChange {
                    on,
                    what,
                    by: channel,
                }),
                None => out.channels.push(channel),
            }
        }
        gather_places(&mut out.changes, &materials);
        animations.push(out);
    }
    if other_channels > 0 {
        warnings.push(format!(
            "{other_channels} animation channel(s) that move nothing here not imported"
        ));
    }
    if cubic > 0 {
        warnings.push(format!(
            "{cubic} cubic-spline animation channel(s) read as linear (tangents dropped)"
        ));
    }

    // Validate references and find the roots.
    let n = nodes.len();
    for (i, node) in nodes.iter().enumerate() {
        if node.mesh.is_some_and(|m| m >= meshes.len()) || node.children.iter().any(|&c| c >= n) {
            return Err(format!("node {i} references a missing mesh or node"));
        }
    }
    for m in &meshes {
        for p in &m.primitives {
            let mut all = p.material.iter().chain(p.by_tag.iter().map(|t| &t.1));
            if all.any(|i| *i >= materials.len()) {
                return Err("a primitive references a missing material".into());
            }
        }
    }
    for m in &mut materials {
        m.textures.retain(|(_, img)| *img < images.len());
    }
    let scene = doc["scene"].as_u64().unwrap_or(0) as usize;
    let mut roots: Vec<usize> = match doc["scenes"][scene]["nodes"].as_array() {
        Some(list) => list
            .iter()
            .filter_map(Value::as_u64)
            .map(|v| v as usize)
            .filter(|&i| i < n)
            .collect(),
        None => {
            let mut child = vec![false; n];
            for node in &nodes {
                for &c in &node.children {
                    child[c] = true;
                }
            }
            (0..n).filter(|&i| !child[i]).collect()
        }
    };
    // Every node reachable once (glTF forbids shared children and cycles; enforce it).
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = roots.clone();
    while let Some(i) = stack.pop() {
        if seen[i] {
            return Err(format!("node {i} appears twice in the hierarchy"));
        }
        seen[i] = true;
        stack.extend(nodes[i].children.iter().copied());
    }
    roots.dedup();
    Ok(Document {
        cameras,
        lights,
        skins,
        animations,
        meshes,
        materials,
        images,
        nodes,
        roots,
        warnings,
        notes: Vec::new(),
    })
}

/// The cameras, and which of them each camera of the file is.
fn read_cameras(doc: &Value, warnings: &mut Vec<String>) -> (Vec<GCamera>, Vec<Option<usize>>) {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (i, c) in arr(doc, "cameras").iter().enumerate() {
        let flat = c["orthographic"]["ymag"].as_f64();
        let lens = &c[if flat.is_some() {
            "orthographic"
        } else {
            "perspective"
        }];
        let Some(fov) = lens["yfov"].as_f64().or(flat.map(|_| 0.7)) else {
            warnings.push(format!("camera {i} has no lens; left out"));
            index.push(None);
            continue;
        };
        let near = lens["znear"].as_f64().unwrap_or(0.1);
        index.push(Some(out.len()));
        out.push(GCamera {
            name: c["name"].as_str().map(str::to_owned),
            fov_y_deg: fov.to_degrees(),
            ortho_height: flat.map(|m| m.abs() * 2.0),
            shift: [0, 1].map(|i| c["extras"][SHIFT_EXTRA][i].as_f64().unwrap_or(0.0)),
            near,
            far: lens["zfar"].as_f64().unwrap_or(near.max(0.1) * 1e4),
        });
    }
    (out, index)
}

/// What a channel of `KHR_animation_pointer` changes, if it is anything a document has.
fn pointed(target: &Value) -> Option<(GTarget, &'static str)> {
    let p = target["extensions"]["KHR_animation_pointer"]["pointer"].as_str()?;
    let (light, rest) = match p.strip_prefix("/extensions/KHR_lights_punctual/lights/") {
        Some(rest) => (true, rest),
        None => (false, p.strip_prefix("/materials/")?),
    };
    let (i, field) = rest.split_once('/')?;
    let i = i.parse().ok()?;
    if light {
        let what = match field {
            "intensity" => "brightness",
            "color" => "color",
            _ => return None,
        };
        return Some((GTarget::Light(i), what));
    }
    let what = match field {
        "pbrMetallicRoughness/baseColorFactor" => "base_color",
        "pbrMetallicRoughness/metallicFactor" => "metallic",
        "pbrMetallicRoughness/roughnessFactor" => "roughness",
        "emissiveFactor" => "emissive",
        "extensions/KHR_materials_transmission/transmissionFactor" => "transmission",
        _ => picture_part(field)?,
    };
    Some((GTarget::Material(i), what))
}

fn place(t: &Value) -> UvPlace {
    let two = |v: &Value, or: f64| [0, 1].map(|k| v[k].as_f64().unwrap_or(or));
    if t.is_null() {
        return UvPlace::default();
    }
    let turn = t["rotation"].as_f64().unwrap_or(0.0);
    UvPlace::from_gltf(two(&t["offset"], 0.0), turn, two(&t["scale"], 1.0))
}

/// The slot of a picture and which part of its place a pointer means.
fn picture_part(field: &str) -> Option<&'static str> {
    let (slot, part) = field.split_once("/extensions/KHR_texture_transform/")?;
    let k = PLACED.iter().position(|s| *s == slot)?;
    let part = ["offset", "rotation", "scale"]
        .iter()
        .position(|p| *p == part)?;
    Some(PLACE_PARTS[k][part])
}

const PLACED: [&str; 5] = [
    "pbrMetallicRoughness/baseColorTexture",
    "pbrMetallicRoughness/metallicRoughnessTexture",
    "normalTexture",
    "occlusionTexture",
    "emissiveTexture",
];
const PLACE_PARTS: [[&str; 3]; 5] = [
    ["0 offset", "0 rotation", "0 scale"],
    ["1 offset", "1 rotation", "1 scale"],
    ["2 offset", "2 rotation", "2 scale"],
    ["3 offset", "3 rotation", "3 scale"],
    ["4 offset", "4 rotation", "4 scale"],
];

/// Turns what changes about the pictures of glTF into the numbers of a [`UvPlace`].
fn gather_places(changes: &mut Vec<GChange>, materials: &[GMaterial]) {
    let raw = |c: &GChange| c.what.as_bytes()[0].is_ascii_digit();
    let (parts, kept): (Vec<_>, Vec<_>) = std::mem::take(changes).into_iter().partition(raw);
    *changes = kept;
    let mut done: Vec<GTarget> = Vec::new();
    for first in &parts {
        let GTarget::Material(i) = first.on else {
            continue;
        };
        if done.contains(&first.on) || i >= materials.len() {
            continue;
        }
        done.push(first.on);
        // The first of its pictures that moves stands for all.
        let slot = first.what.as_bytes()[0];
        let part = |name: &str| {
            let same = |c: &&GChange| {
                c.on == first.on && c.what.as_bytes()[0] == slot && c.what.ends_with(name)
            };
            let found = parts.iter().find(same).map(|c| &c.by);
            found.filter(|c| !c.times.is_empty())
        };
        let (offset, turn, scale) = (part("offset"), part("rotation"), part("scale"));
        let used = || [offset, turn, scale].into_iter().flatten();
        let mut times: Vec<f64> = used().flat_map(|c| c.times.iter().copied()).collect();
        times.retain(|t| t.is_finite());
        times.sort_by(f64::total_cmp);
        times.dedup();
        let own = materials[i].place.to_gltf();
        let places: Vec<UvPlace> = times
            .iter()
            .map(|t| {
                let two = |c: Option<&GChannel>, or: [f64; 2]| {
                    c.map_or(or, |c| {
                        let v = c.at(*t);
                        [v[0], v[1]]
                    })
                };
                UvPlace::from_gltf(
                    two(offset, own.0),
                    turn.map_or(own.1, |c| c.at(*t)[0]),
                    two(scale, own.2),
                )
            })
            .collect();
        let step = used().all(|c| c.step);
        type Part<'a> = (&'static str, &'a dyn Fn(&UvPlace) -> Vec<f64>);
        let all: [Part; 3] = [
            ("texture_offset", &|p| p.offset.to_vec()),
            ("texture_scale", &|p| p.scale.to_vec()),
            ("texture_turn_deg", &|p| vec![p.turn_deg]),
        ];
        for (what, of) in all {
            let values: Vec<Vec<f64>> = places.iter().map(of).collect();
            let near = |v: &Vec<f64>| v.iter().zip(&values[0]).all(|(a, b)| (a - b).abs() < 1e-6);
            if values.iter().all(near) {
                continue;
            }
            changes.push(GChange {
                on: first.on,
                what,
                by: GChannel {
                    times: times.clone(),
                    values,
                    step,
                    ..first.by.clone()
                },
            });
        }
    }
}

/// The lights of `KHR_lights_punctual`: lux, and candela, which are lumens / 4 pi.
fn read_lights(doc: &Value) -> (Vec<GLight>, Vec<Option<usize>>) {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for l in arr(&doc["extensions"]["KHR_lights_punctual"], "lights") {
        let intensity = l["intensity"].as_f64().unwrap_or(1.0);
        let lumens = intensity * 4.0 * std::f64::consts::PI;
        let kind = match l["type"].as_str() {
            Some("directional") => GLightKind::Directional { lux: intensity },
            Some("point") => GLightKind::Point { lumens },
            Some("spot") => {
                let outer = l["spot"]["outerConeAngle"]
                    .as_f64()
                    .unwrap_or(std::f64::consts::FRAC_PI_4);
                let inner = l["spot"]["innerConeAngle"].as_f64().unwrap_or(0.0);
                GLightKind::Spot {
                    lumens,
                    angle_deg: outer.to_degrees() * 2.0,
                    blend: 1.0 - inner / outer.max(1e-6),
                }
            }
            _ => {
                index.push(None);
                continue;
            }
        };
        index.push(Some(out.len()));
        out.push(GLight {
            name: l["name"].as_str().map(str::to_owned),
            color: vec3(&l["color"]).unwrap_or([1.0; 3]),
            range: l["range"].as_f64(),
            radius: None,
            shadows: true,
            kind,
        });
    }
    (out, index)
}

fn arr<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
    doc[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `q` normalised, or no rotation when it has no direction (all zeros, a flat matrix).
fn unit(q: DQuat) -> DQuat {
    let n = q.normalize();
    if n.is_finite() && n.length_squared() > 0.5 {
        n
    } else {
        DQuat::IDENTITY
    }
}

fn vec3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    (a.len() == 3).then(|| [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(0.0)))
}

fn uri_bytes(uri: &str, load: Loader) -> Result<Vec<u8>, String> {
    if let Some(rest) = uri.strip_prefix("data:") {
        let (_, data) = rest
            .split_once(";base64,")
            .ok_or("data URI is not base64")?;
        return base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| format!("bad base64 data URI: {e}"));
    }
    load(&uri.replace("%20", " "))
}

/// Most elements of an accessor without a bufferView (all zeros).
const MAX_ZERO_ELEMENTS: usize = 1 << 20;

struct Reader<'a> {
    doc: &'a Value,
    buffers: &'a [Vec<u8>],
}

impl Reader<'_> {
    fn view(&self, i: usize) -> Result<&[u8], String> {
        let v = &self.doc["bufferViews"][i];
        let b = v["buffer"]
            .as_u64()
            .ok_or(format!("bufferView {i} missing"))? as usize;
        let off = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64().unwrap_or(0) as usize;
        self.buffers
            .get(b)
            .and_then(|buf| buf.get(off..off.checked_add(len)?))
            .ok_or_else(|| format!("bufferView {i} is out of range"))
    }

    /// Accessor values as f64, `comps` per element.
    fn accessor(&self, i: usize) -> Result<(Vec<f64>, usize), String> {
        let a = &self.doc["accessors"][i];
        if a.is_null() {
            return Err(format!("accessor {i} missing"));
        }
        let count = a["count"].as_u64().unwrap_or(0) as usize;
        let comps = match a["type"].as_str().unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            t => return Err(format!("accessor {i}: unsupported type {t:?}")),
        };
        let ct = a["componentType"].as_u64().unwrap_or(0);
        let size = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("accessor {i}: unsupported componentType {ct}")),
        };
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let mut all = match a["bufferView"].as_u64() {
            Some(_) => self.numbers(i, a, count, comps, (ct, size, norm))?,
            // Zeros by definition, with no bytes in the file to bound the count.
            None if count > MAX_ZERO_ELEMENTS => {
                return Err(format!(
                    "accessor {i} has no bufferView and {count} elements"
                ));
            }
            None => vec![0.0; count * comps],
        };
        // A sparse accessor lists the elements that differ.
        let sparse = &a["sparse"];
        if !sparse.is_null() {
            let n = sparse["count"].as_u64().unwrap_or(0) as usize;
            let kind = sparse["indices"]["componentType"].as_u64().unwrap_or(0);
            let bytes = match kind {
                5121 => 1,
                5123 => 2,
                5125 => 4,
                _ => return Err(format!("accessor {i}: bad sparse indices")),
            };
            let at = self.numbers(i, &sparse["indices"], n, 1, (kind, bytes, false))?;
            let to = self.numbers(i, &sparse["values"], n, comps, (ct, size, norm))?;
            for (e, v) in at.iter().zip(to.chunks_exact(comps)) {
                let o = *e as usize * comps;
                all.get_mut(o..o + comps)
                    .ok_or(format!("accessor {i}: a sparse index is out of range"))?
                    .copy_from_slice(v);
            }
        }
        Ok((all, comps))
    }

    /// `count` elements of `comps` numbers from the bufferView that `a` names; `ct` is
    /// their type, of `size` bytes.
    fn numbers(
        &self,
        i: usize,
        a: &Value,
        count: usize,
        comps: usize,
        (ct, size, norm): (u64, usize, bool),
    ) -> Result<Vec<f64>, String> {
        let vi = a["bufferView"]
            .as_u64()
            .ok_or(format!("accessor {i} missing its bufferView"))?;
        let view = self.view(vi as usize)?;
        let stride = self.doc["bufferViews"][vi as usize]["byteStride"]
            .as_u64()
            .map(|s| s as usize)
            .unwrap_or(size * comps);
        let base = a["byteOffset"].as_u64().unwrap_or(0) as usize;
        if stride < size * comps {
            return Err(format!(
                "accessor {i}: byteStride {stride} is smaller than one element"
            ));
        }
        // Checked arithmetic: these numbers come from the file.
        let end = (count.max(1) - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(base))
            .and_then(|v| v.checked_add(comps * size));
        if count > 0 && end.is_none_or(|e| e > view.len()) {
            return Err(format!("accessor {i} reads past its bufferView"));
        }
        let mut out = Vec::with_capacity(count * comps);
        for e in 0..count {
            for c in 0..comps {
                let o = base + e * stride + c * size;
                let b = &view[o..o + size];
                let v = match ct {
                    5126 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                    5123 => {
                        let x = u16::from_le_bytes([b[0], b[1]]) as f64;
                        if norm {
                            x / 65535.0
                        } else {
                            x
                        }
                    }
                    5122 => {
                        let x = i16::from_le_bytes([b[0], b[1]]) as f64;
                        if norm {
                            (x / 32767.0).max(-1.0)
                        } else {
                            x
                        }
                    }
                    5121 => {
                        let x = b[0] as f64;
                        if norm {
                            x / 255.0
                        } else {
                            x
                        }
                    }
                    _ => {
                        let x = b[0] as i8 as f64;
                        if norm {
                            (x / 127.0).max(-1.0)
                        } else {
                            x
                        }
                    }
                };
                if !v.is_finite() {
                    return Err(format!("accessor {i} has a non-finite value"));
                }
                out.push(v);
            }
        }
        Ok(out)
    }

    #[allow(clippy::type_complexity)]
    fn primitive(
        &self,
        all: &[&Value],
    ) -> Result<
        (
            Mesh,
            Option<Vec<Vec<(u32, f64)>>>,
            Vec<Vec<[f32; 3]>>,
            Vec<Corners>,
        ),
        String,
    > {
        let p = all[0];
        let pos_i = p["attributes"]["POSITION"]
            .as_u64()
            .ok_or("primitive without POSITION")? as usize;
        let (pos, pc) = self.accessor(pos_i)?;
        if pc != 3 {
            return Err("POSITION must be VEC3".into());
        }
        let nv = pos.len() / 3;
        let uv = match p["attributes"]["TEXCOORD_0"].as_u64() {
            Some(t) => {
                let (uv, c) = self.accessor(t as usize)?;
                (c == 2 && uv.len() / 2 == nv).then_some(uv)
            }
            None => None,
        };
        let normal = match p["attributes"]["NORMAL"].as_u64() {
            Some(a) => {
                let (n, c) = self.accessor(a as usize)?;
                (c == 3 && n.len() == 3 * nv).then_some(n)
            }
            None => None,
        };
        let mut normals: Vec<Corners> = Vec::new();
        let color = match p["attributes"]["COLOR_0"].as_u64() {
            Some(a) => {
                let (c, n) = self.accessor(a as usize)?;
                (n >= 3 && c.len() == n * nv).then_some((c, n))
            }
            None => None,
        };
        let mut idx: Vec<usize> = match p["indices"].as_u64() {
            Some(a) => self
                .accessor(a as usize)?
                .0
                .into_iter()
                .map(|v| v as usize)
                .collect(),
            None => (0..nv).collect(),
        };
        if idx.iter().any(|&i| i >= nv) {
            return Err("an index is out of range".into());
        }
        let influences = match (
            p["attributes"]["JOINTS_0"].as_u64(),
            p["attributes"]["WEIGHTS_0"].as_u64(),
        ) {
            (Some(j), Some(w)) => {
                let (j, jc) = self.accessor(j as usize)?;
                let (w, wc) = self.accessor(w as usize)?;
                if jc != 4 || wc != 4 || j.len() != 4 * nv || w.len() != 4 * nv {
                    return Err("JOINTS_0 and WEIGHTS_0 must be VEC4 per vertex".into());
                }
                Some((j, w))
            }
            _ => None,
        };
        let mut tags = tag_runs(&p["extras"][TAGS_EXTRA], idx.len() / 3);
        for q in &all[1..] {
            let a = q["indices"].as_u64().ok_or("primitive without indices")?;
            let more: Vec<usize> = (self.accessor(a as usize)?.0)
                .into_iter()
                .map(|v| v as usize)
                .collect();
            if more.iter().any(|&i| i >= nv) {
                return Err("an index is out of range".into());
            }
            let n = more.len() / 3;
            let named = tag_runs(&q["extras"][TAGS_EXTRA], n);
            let tags = tags.get_or_insert_with(|| vec![None; idx.len() / 3]);
            tags.extend(named.unwrap_or_else(|| vec![None; n]));
            idx.truncate(idx.len() / 3 * 3);
            idx.extend(&more[..n * 3]);
        }
        let mut weld = Welder::default();
        let mut faces = Vec::with_capacity(idx.len() / 3);
        for (ti, t) in idx.chunks_exact(3).enumerate() {
            let corners: Vec<([f64; 3], [f32; 2])> = t
                .iter()
                .map(|&v| {
                    let p = [pos[3 * v], pos[3 * v + 1], pos[3 * v + 2]];
                    let uv = uv
                        .as_ref()
                        .map(|u| [u[2 * v] as f32, u[2 * v + 1] as f32])
                        .unwrap_or([0.0, 0.0]);
                    (p, uv)
                })
                .collect();
            let tag = tags.as_ref().and_then(|t| t.get(ti).cloned().flatten());
            if !weld.face(&mut faces, &corners, tag.as_deref()) {
                continue;
            }
            if let Some(n) = &normal {
                let of = |(&v, c): (&usize, &([f64; 3], [f32; 2]))| {
                    (weld.index(c.0), [0, 1, 2].map(|k| n[3 * v + k] as f32))
                };
                normals.push(t.iter().zip(&corners).map(of).collect());
            }
        }
        // As the influences below: that of the first source vertex at each position.
        let mut colors = Vec::new();
        if let Some((c, n)) = &color {
            let mut of = vec![None; weld.positions.len()];
            for &v in idx.chunks_exact(3).flatten() {
                let at = weld.index([pos[3 * v], pos[3 * v + 1], pos[3 * v + 2]]) as usize;
                of[at].get_or_insert([0, 1, 2].map(|k| c[n * v + k].clamp(0.0, 1.0) as f32));
            }
            if of.iter().flatten().any(|c| *c != [1.0; 3]) {
                colors = of.into_iter().map(|c| c.unwrap_or([1.0; 3])).collect();
            }
        }
        // Influences follow the welded vertex: the first source vertex at each position.
        let skin_weights = influences.map(|(j, w)| {
            let mut out: Vec<Option<Vec<(u32, f64)>>> = vec![None; weld.positions.len()];
            // Whole triangles only, as above: stray trailing indices were never welded.
            for &v in idx.chunks_exact(3).flatten() {
                let wi = weld.index([pos[3 * v], pos[3 * v + 1], pos[3 * v + 2]]) as usize;
                if out[wi].is_none() {
                    out[wi] = Some(
                        (0..4)
                            .filter(|&k| w[4 * v + k] > 0.0)
                            .map(|k| (j[4 * v + k] as u32, w[4 * v + k]))
                            .collect(),
                    );
                }
            }
            out.into_iter().map(Option::unwrap_or_default).collect()
        });
        let mut shapes = Vec::new();
        for target in p["targets"].as_array().into_iter().flatten() {
            let mut by = vec![[0.0f32; 3]; weld.positions.len()];
            if let Some(a) = target["POSITION"].as_u64() {
                let (d, c) = self.accessor(a as usize)?;
                if c != 3 || d.len() != pos.len() {
                    return Err("a morph target does not match its mesh".into());
                }
                for &v in idx.chunks_exact(3).flatten() {
                    let at = weld.index([pos[3 * v], pos[3 * v + 1], pos[3 * v + 2]]) as usize;
                    by[at] = [0, 1, 2].map(|k| d[3 * v + k] as f32);
                }
            }
            shapes.push(by);
        }
        Ok((
            Mesh {
                positions: weld.positions,
                faces,
                colors,
                smooth_deg: None,
            },
            skin_weights,
            shapes,
            normals,
        ))
    }
}

/// Expand `{"tags": [...], "runs": [[tag index or -1, triangle count], ...]}`.
/// At most one tag per triangle is read, whatever the runs claim.
/// The tags of a primitive's faces, if every face has one; else none.
fn tags_of(p: &Value) -> std::collections::BTreeSet<&str> {
    let v = &p["extras"][TAGS_EXTRA];
    let (Some(names), Some(runs)) = (v["tags"].as_array(), v["runs"].as_array()) else {
        return Default::default();
    };
    let named = |r: &Value| names.get(usize::try_from(r[0].as_i64()?).ok()?)?.as_str();
    runs.iter().filter_map(named).collect()
}

fn tag_runs(v: &Value, triangles: usize) -> Option<Vec<Option<String>>> {
    let tags: Vec<&str> = v["tags"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut out = Vec::new();
    for run in v["runs"].as_array()? {
        let t = run[0].as_i64()?;
        let n = (run[1].as_u64()? as usize).min(triangles - out.len());
        let tag = usize::try_from(t)
            .ok()
            .and_then(|i| tags.get(i))
            .map(|s| (*s).to_owned());
        out.extend(std::iter::repeat_n(tag, n));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_files(_: &str) -> Result<Vec<u8>, String> {
        Err("no files".into())
    }

    /// A unit triangle in a data URI, two nodes (parent scaled 2x, child moved +X).
    #[test]
    fn data_uri_gltf_with_hierarchy() {
        let mut bin = Vec::new();
        for v in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bin);
        let doc = serde_json::json!({
            "asset": {"version": "2.0"},
            "buffers": [{"uri": format!("data:application/octet-stream;base64,{b64}"), "byteLength": 36}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}],
            "meshes": [{"name": "tri", "primitives": [{"attributes": {"POSITION": 0}, "extras": {TAGS_EXTRA: {"tags": ["lid"], "runs": [[0, 1]]}}}]}],
            "nodes": [{"name": "root", "scale": [2, 2, 2], "children": [1]}, {"name": "kid", "mesh": 0, "translation": [1, 0, 0]}],
            "scenes": [{"nodes": [0]}],
            "animations": [{}],
        });
        let d = parse(doc.to_string().as_bytes(), false, &no_files).unwrap();
        assert_eq!(d.roots, vec![0]);
        assert_eq!(d.meshes[0].primitives[0].mesh.tags(), vec!["lid"]);
        assert_eq!(d.animations.len(), 1);
        assert!(d.animations[0].channels.is_empty());
        let flat = flatten(&d, &DMat4::IDENTITY);
        let b = flat.mesh.local_bounds();
        assert_eq!(b.min.to_array(), [2.0, 0.0, 0.0]);
        assert_eq!(b.max.to_array(), [4.0, 2.0, 0.0]);
        assert!(flat.warnings.iter().any(|w| w.contains("not closed")));
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(b"{}", false, &no_files)
            .unwrap_err()
            .contains("version"));
        let ext =
            r#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#;
        assert!(parse(ext.as_bytes(), false, &no_files)
            .unwrap_err()
            .contains("draco"));
        let cyc = r#"{"asset":{"version":"2.0"},"nodes":[{"children":[1]},{"children":[0]}],"scenes":[{"nodes":[0]}]}"#;
        assert!(parse(cyc.as_bytes(), false, &no_files).is_err());
        assert!(parse(b"glTF", true, &no_files).is_err());
    }
}

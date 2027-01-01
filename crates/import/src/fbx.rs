//! FBX reader, over [ufbx](https://github.com/ufbx/ufbx): every version, binary and text.
//!
//! Read: polygons with their first UV set and colours, materials as metal and roughness,
//! embedded and loose textures, the node tree with every kind of pivot, skins, blend shapes,
//! cameras, lights and the first animation, sampled. Units and axes are turned to ours in
//! the points themselves, so no node is left with a scale of 0.01.
//!
//! FBX has no unit of light: 100 is read as one watt, as Blender does.

use crate::document::*;
use crate::gltf::Loader;
use crate::image;
use crate::shade::Corners;
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DQuat, DVec3};
use std::collections::HashMap;

/// Most memory the parser may take.
const MOST_MEMORY: usize = 4 << 30;
/// Lumens of a watt of light, as in the Blender bridge.
pub const LUMENS_PER_WATT: f64 = 683.0;

fn v3(v: ufbx::Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn matrix(m: &ufbx::Matrix) -> DMat4 {
    DMat4::from_cols(
        DVec3::new(m.m00, m.m10, m.m20).extend(0.0),
        DVec3::new(m.m01, m.m11, m.m21).extend(0.0),
        DVec3::new(m.m02, m.m12, m.m22).extend(0.0),
        DVec3::new(m.m03, m.m13, m.m23).extend(1.0),
    )
}

fn name(e: &ufbx::Element) -> Option<String> {
    (!e.name.is_empty()).then(|| e.name.to_string())
}

fn why(e: ufbx::Error) -> String {
    let info = e.info();
    if info.is_empty() {
        e.description.to_string()
    } else {
        format!("{}: {info}", &*e.description)
    }
}

pub fn parse(bytes: &[u8], load: Loader) -> Result<Document, String> {
    let limited = || ufbx::AllocatorOpts {
        memory_limit: MOST_MEMORY,
        ..Default::default()
    };
    let axes = ufbx::CoordinateAxes::right_handed_y_up();
    let opts = ufbx::LoadOpts {
        temp_allocator: limited(),
        result_allocator: limited(),
        load_external_files: false,
        use_blender_pbr_material: true,
        clean_skin_weights: true,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        space_conversion: ufbx::SpaceConversion::ModifyGeometry,
        target_axes: axes,
        target_unit_meters: 1.0,
        target_camera_axes: axes,
        target_light_axes: axes,
        file_format: ufbx::FileFormat::Fbx,
        // Deep trees would run this library's own recursion out of stack.
        node_depth_limit: 1000,
        ..Default::default()
    };
    let root = ufbx::load_memory(bytes, opts).map_err(why)?;
    let scene: &ufbx::Scene = &root;
    let mut doc = Document::default();

    // The nodes, by their number; the first is the root, which is not one of ours.
    let of = |n: &ufbx::Node| n.element.typed_id as usize;
    let mut reader = Meshes::default();
    for node in &scene.nodes {
        let t = &node.local_transform;
        let q = DQuat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w);
        let mesh = node.mesh.as_ref().map(|m| reader.take(&mut doc, m, node));
        if node.attrib_type != ufbx::ElementType::Mesh && node.mesh.is_none() {
            let curved = matches!(
                node.attrib_type,
                ufbx::ElementType::NurbsCurve
                    | ufbx::ElementType::NurbsSurface
                    | ufbx::ElementType::LineCurve
            );
            if curved {
                let n = &*node.element.name;
                doc.warnings
                    .push(format!("'{n}' is a curve or a curved patch; left out"));
            }
        }
        let camera = node.camera.as_ref().and_then(|c| camera(&mut doc, c));
        let light = node.light.as_ref().map(|l| light(&mut doc, l));
        doc.nodes.push(GNode {
            name: name(&node.element),
            mesh: mesh.map(|m| m.0),
            skin: mesh.and_then(|m| m.1),
            children: node.children.iter().map(|c| of(c)).collect(),
            translation: v3(t.translation),
            rotation: if q.length_squared() > 1e-12 && q.is_finite() {
                q.normalize().to_array()
            } else {
                [0.0, 0.0, 0.0, 1.0]
            },
            scale: v3(t.scale),
            weights: None,
            camera,
            light,
        });
    }
    doc.roots = scene.root_node.children.iter().map(|c| of(c)).collect();
    materials(&mut doc, scene, load);
    animation(&mut doc, scene)?;
    unscale(&mut doc);
    Ok(doc)
}

/// `FilmOffsetX` and `FilmOffsetY` are in inches.
fn shift(c: &ufbx::Camera) -> [f64; 2] {
    let high = c.film_size_inch.y;
    ["FilmOffsetX", "FilmOffsetY"].map(|name| {
        let by = c.element.props.find_prop(name);
        by.filter(|_| high > 0.0)
            .map_or(0.0, |p| p.value_vec4.x / high)
    })
}

fn camera(doc: &mut Document, c: &ufbx::Camera) -> Option<usize> {
    // As Blender writes and reads it: the width of the picture in metres.
    let flat = (c.projection_mode != ufbx::ProjectionMode::Perspective).then(|| {
        let zoom = c.element.props.find_prop("OrthoZoom");
        let wide = zoom.map_or(1.0, |p| p.value_vec4.x);
        let film = c.film_size_inch;
        let aspect = if film.x > 0.0 && film.y > 0.0 {
            (film.x / film.y).max(1.0)
        } else {
            16.0 / 9.0
        };
        wide / aspect
    });
    let near = if c.near_plane > 0.0 {
        c.near_plane
    } else {
        0.1
    };
    doc.cameras.push(GCamera {
        name: name(&c.element),
        fov_y_deg: c.field_of_view_deg.y,
        ortho_height: flat,
        shift: shift(c),
        near,
        far: if c.far_plane > near {
            c.far_plane
        } else {
            near * 1e4
        },
    });
    Some(doc.cameras.len() - 1)
}

fn light(doc: &mut Document, l: &ufbx::Light) -> usize {
    let lumens = l.intensity * LUMENS_PER_WATT;
    let kind = match l.type_ {
        ufbx::LightType::Directional => GLightKind::Directional {
            lux: l.intensity * LUMENS_PER_WATT,
        },
        ufbx::LightType::Spot => GLightKind::Spot {
            lumens,
            angle_deg: l.outer_angle,
            blend: 1.0 - l.inner_angle / l.outer_angle.max(1e-6),
        },
        ufbx::LightType::Area => {
            // As large as the scale of its node; set once that is known.
            GLightKind::Area {
                lumens,
                size: [1.0; 2],
            }
        }
        _ => GLightKind::Point { lumens },
    };
    doc.lights.push(GLight {
        name: name(&l.element),
        color: v3(l.color),
        range: None,
        radius: None,
        shadows: l.cast_shadows,
        kind,
    });
    doc.lights.len() - 1
}

/// The meshes read so far, by the mesh and the materials its node gives it.
#[derive(Default)]
struct Meshes {
    seen: HashMap<(u32, Vec<u32>), (usize, Option<usize>)>,
    skins: HashMap<u32, usize>,
}

impl Meshes {
    fn take(
        &mut self,
        doc: &mut Document,
        mesh: &ufbx::Mesh,
        node: &ufbx::Node,
    ) -> (usize, Option<usize>) {
        let coats: Vec<u32> = node.materials.iter().map(|m| m.element.typed_id).collect();
        let key = (mesh.element.typed_id, coats.clone());
        if let Some(found) = self.seen.get(&key) {
            return *found;
        }
        let skin = mesh.skin_deformers.first();
        if mesh.skin_deformers.len() > 1 {
            let n = &*node.element.name;
            doc.warnings
                .push(format!("'{n}' has several skins; only the first is read"));
        }
        let channels: Vec<_> = mesh
            .blend_deformers
            .iter()
            .flat_map(|b| b.channels.iter())
            .collect();
        let names = shape_names(channels.iter().map(|c| &*c.element.name));
        let mut out = GMesh {
            name: name(&mesh.element).or_else(|| name(&node.element)),
            shapes: names
                .into_iter()
                .zip(channels.iter().map(|c| c.weight))
                .collect(),
            primitives: Vec::new(),
        };
        if channels.iter().any(|c| c.keyframes.len() > 1) {
            let n = &*node.element.name;
            doc.warnings.push(format!(
                "'{n}': shapes that pass through others on their way go there straight"
            ));
        }
        let whole: Vec<Option<HashMap<u32, usize>>> = channels
            .iter()
            .map(|c| {
                let s = c.target_shape.as_ref()?;
                Some(s.offset_vertices.iter().copied().zip(0..).collect())
            })
            .collect();
        let all: Vec<u32> = (0..mesh.num_faces as u32).collect();
        let parts: Vec<(Option<usize>, &[u32])> = if mesh.material_parts.len() > 1 {
            let part = |(i, p)| {
                let p: &ufbx::MeshPart = p;
                (coats.get(i).map(|c| *c as usize), &*p.face_indices)
            };
            mesh.material_parts.iter().enumerate().map(part).collect()
        } else {
            vec![(coats.first().map(|c| *c as usize), &all[..])]
        };
        for (material, faces) in parts {
            let weld = skin.is_none() && channels.is_empty();
            let (points, made, normals) = polygons(mesh, faces, weld);
            if made.faces.is_empty() {
                continue;
            }
            let shapes = channels.iter().zip(&whole).map(|(c, at)| {
                let offset = |v: &u32| {
                    let (Some(s), Some(at)) = (&c.target_shape, at) else {
                        return [0.0; 3];
                    };
                    let k = at.get(v).and_then(|k| s.position_offsets.get(*k));
                    k.map_or([0.0; 3], |o| v3(*o).map(|x| x as f32))
                };
                points.iter().map(offset).collect()
            });
            let weights = skin.map(|s| {
                let of = |v: &u32| {
                    let Some(at) = s.vertices.get(*v as usize) else {
                        return Vec::new();
                    };
                    let all = s.weights.iter().skip(at.weight_begin as usize);
                    all.take(at.num_weights as usize)
                        .map(|w| (w.cluster_index, w.weight))
                        .collect()
                };
                points.iter().map(of).collect()
            });
            out.primitives.push(GPrim {
                mesh: made,
                material,
                by_tag: Vec::new(),
                skin_weights: weights,
                normals,
                shapes: shapes.collect(),
                moves: Vec::new(),
            });
        }
        doc.meshes.push(out);
        let skin = skin.map(|s| {
            *self.skins.entry(s.element.typed_id).or_insert_with(|| {
                let mut bones = GSkin {
                    name: name(&s.element),
                    ..Default::default()
                };
                for c in &s.clusters {
                    // A bone that is gone: the mesh itself holds those points.
                    let bone = c.bone_node.as_ref();
                    let id = bone.map_or(node.element.typed_id, |b| b.element.typed_id);
                    bones.joints.push(id as usize);
                    let to = bone.map_or(DMat4::IDENTITY, |_| matrix(&c.geometry_to_bone));
                    bones.inverse_bind.push(to.to_cols_array());
                }
                doc.skins.push(bones);
                doc.skins.len() - 1
            })
        });
        let made = (doc.meshes.len() - 1, skin);
        self.seen.insert(key, made);
        made
    }
}

/// Some faces of a mesh with the points they use, and which points of the file those are.
/// Points at one place become one, if asked.
fn polygons(mesh: &ufbx::Mesh, faces: &[u32], weld: bool) -> (Vec<u32>, Mesh, Vec<Corners>) {
    let mut normals: Vec<Corners> = Vec::new();
    let mut out = Mesh {
        positions: Vec::new(),
        faces: Vec::new(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    let mut points: Vec<u32> = Vec::new();
    let mut index: HashMap<u32, u32> = HashMap::new();
    let mut places: HashMap<[u64; 3], u32> = HashMap::new();
    let mut color: Vec<([f64; 3], f64)> = Vec::new();
    for f in faces {
        let Some(face) = mesh.faces.get(*f as usize) else {
            continue;
        };
        let (mut indices, mut uvs) = (Vec::new(), Vec::new());
        let mut ways: Corners = Vec::new();
        for i in face.index_begin..face.index_begin + face.num_indices {
            let i = i as usize;
            let v = mesh.vertex_indices[i];
            let k = *index.entry(v).or_insert_with(|| {
                let p = v3(mesh.vertices[v as usize]).map(|x| if x == 0.0 { 0.0 } else { x });
                let mut new = || {
                    out.positions.push(p);
                    points.push(v);
                    points.len() as u32 - 1
                };
                if weld {
                    *places.entry(p.map(f64::to_bits)).or_insert_with(new)
                } else {
                    new()
                }
            });
            if mesh.vertex_color.exists {
                let at = mesh.vertex_color.indices[i] as usize;
                let c = mesh.vertex_color.values[at];
                color.resize(color.len().max(k as usize + 1), ([0.0; 3], 0.0));
                let sum = &mut color[k as usize];
                for (s, v) in sum.0.iter_mut().zip([c.x, c.y, c.z]) {
                    *s += image::from_srgb(v.clamp(0.0, 1.0));
                }
                sum.1 += 1.0;
            }
            if indices.last() == Some(&k) {
                continue;
            }
            indices.push(k);
            if mesh.vertex_normal.exists {
                let n = mesh.vertex_normal.values[mesh.vertex_normal.indices[i] as usize];
                ways.push((k, v3(n).map(|x| x as f32)));
            }
            if mesh.vertex_uv.exists {
                let uv = mesh.vertex_uv.values[mesh.vertex_uv.indices[i] as usize];
                uvs.push([uv.x as f32, 1.0 - uv.y as f32]);
            }
        }
        while indices.len() > 1 && indices.first() == indices.last() {
            indices.pop();
            uvs.pop();
        }
        if indices.len() >= 3 {
            out.faces.push(Face {
                indices,
                uvs,
                tag: None,
            });
            normals.push(ways);
        }
    }
    if !color.is_empty() {
        color.resize(points.len(), ([1.0; 3], 1.0));
        let mean = |(c, n): &([f64; 3], f64)| c.map(|c| (c / n.max(1.0)) as f32);
        out.colors = color.iter().map(mean).collect();
        if out.colors.iter().all(|c| c.iter().all(|v| *v > 0.999)) {
            out.colors.clear();
        }
    }
    (points, out, normals)
}

/// Where a picture lies, as Blender and most other programs take it: first moved back, then
/// turned, then repeated `Scaling` times. FBX counts from the bottom up.
fn lies(t: &ufbx::Texture) -> UvPlace {
    let get = |name: &str, or: f64| {
        let found = t.element.props.find_prop(name).map(|p| p.value_vec4);
        found.map_or([or; 3], |v| [v.x, v.y, v.z])
    };
    let (shift, turn, by) = (
        get("Translation", 0.0),
        get("Rotation", 0.0),
        get("Scaling", 1.0),
    );
    let by = by.map(|v| if v == 0.0 { 1.0 } else { v });
    let (s, c) = turn[2].to_radians().sin_cos();
    let m = [[by[0] * c, -by[0] * s], [by[1] * s, by[1] * c]];
    let move_ = [0, 1].map(|r| -(m[r][0] * shift[0] + m[r][1] * shift[1]));
    if !m.iter().chain([&move_]).flatten().all(|v| v.is_finite()) {
        return UvPlace::default();
    }
    let mirrored = (m[0][0] * m[1][1] - m[0][1] * m[1][0]).signum();
    let scale = [m[0][0].hypot(m[1][0]), m[0][1].hypot(m[1][1]) * mirrored];
    UvPlace::from_bottom(move_, m[1][0].atan2(m[0][0]), scale)
}

fn materials(doc: &mut Document, scene: &ufbx::Scene, load: Loader) {
    let ours = scene.metadata.creator.starts_with(crate::WRITTEN_BY);
    let mut pictures: HashMap<u32, Option<usize>> = HashMap::new();
    for m in &scene.materials {
        let p = &m.pbr;
        // Where this engine writes them, as Blender does; the rest never means metal.
        let (rough_at, metal_at) = if ours {
            (&m.fbx.specular_exponent, &m.fbx.reflection_factor)
        } else {
            (&p.roughness, &p.metalness)
        };
        let real = |map: &ufbx::MaterialMap, default: f64| {
            if map.has_value && map.value_vec4.x.is_finite() {
                map.value_vec4.x
            } else {
                default
            }
        };
        let color = |map: &ufbx::MaterialMap, default: [f64; 3]| {
            let v = map.value_vec4;
            match (map.has_value, map.value_components) {
                (true, 1) => [v.x; 3],
                (true, _) => [v.x, v.y, v.z],
                _ => default,
            }
        };
        let mut textures: Vec<(String, usize)> = Vec::new();
        let picture = |doc: &mut Document, seen: &mut HashMap<_, _>, map: &ufbx::MaterialMap| {
            let t = map.texture.as_ref().filter(|_| map.texture_enabled)?;
            let t = t.file_textures.first().unwrap_or(t);
            *seen
                .entry(t.element.typed_id)
                .or_insert_with(|| texture(doc, t, load))
        };
        let mut base = color(&p.base_color, [0.8; 3]);
        let by = real(&p.base_factor, 1.0);
        base = base.map(|c| c * by);
        if let Some(i) = picture(doc, &mut pictures, &p.base_color) {
            textures.push(("base_color".to_owned(), i));
            // The picture stands in place of the colour.
            base = [1.0; 3];
        }
        let (mut rough, mut metal) = (real(&p.roughness, 0.5), real(metal_at, 0.0));
        let rough_map = picture(doc, &mut pictures, rough_at);
        let gloss_map = match rough_map {
            None => picture(doc, &mut pictures, &p.glossiness),
            _ => None,
        };
        let metal_map = picture(doc, &mut pictures, metal_at);
        if rough_map.or(gloss_map).or(metal_map).is_some() {
            let channel = |doc: &Document, i: Option<usize>, inverted| {
                let png = doc.images[i?].png.clone()?;
                Some((png, inverted))
            };
            let r = channel(doc, rough_map.or(gloss_map), gloss_map.is_some());
            let t = channel(doc, metal_map, false);
            let view = |c: &Option<(Vec<u8>, bool)>| c.is_some();
            if view(&r) {
                rough = 1.0;
            }
            if view(&t) {
                metal = 1.0;
            }
            fn as_channel(c: &Option<(Vec<u8>, bool)>) -> Option<image::Channel<'_>> {
                c.as_ref().map(|(png, inverted)| image::Channel {
                    png,
                    channel: 0,
                    inverted: *inverted,
                })
            }
            match image::pack(as_channel(&r), as_channel(&t)) {
                Ok(png) => {
                    let n = m.element.name.to_string();
                    doc.images.push(GImage {
                        name: Some(format!("{n}_surface")),
                        png: Some(png),
                    });
                    textures.push(("metallic_roughness".to_owned(), doc.images.len() - 1));
                }
                Err(e) => doc.warnings.push(format!("'{}': {e}", &*m.element.name)),
            }
        }
        let glow = real(&p.emission_factor, 1.0);
        let mut emissive = color(&p.emission_color, [0.0; 3]).map(|e| e * glow);
        for (slot, map) in [
            ("normal", &p.normal_map),
            ("occlusion", &p.ambient_occlusion),
            ("emissive", &p.emission_color),
        ] {
            if let Some(i) = picture(doc, &mut pictures, map) {
                textures.push((slot.to_owned(), i));
                if slot == "emissive" {
                    emissive = [glow.max(1e-3); 3];
                }
            }
        }
        let opacity = real(&p.opacity, 1.0).clamp(0.0, 1.0);
        let through = real(&p.transmission_factor, 0.0).clamp(0.0, 1.0);
        let own = |name: &str| {
            let p = ufbx::find_prop(&m.element.props, name)?;
            Some(p.value_vec4.x).filter(|v| v.is_finite())
        };
        let mut finish = Finish {
            coat: real(&p.coat_factor, 0.0),
            coat_roughness: real(&p.coat_roughness, 0.03),
            ..Finish::default()
        };
        finish.set(|k| own(crate::FINISH[k]));
        // The plain materials of FBX know no glass, only things that are not quite there. A file
        // of ours has both in that number, and says how much of it is glass.
        let plain = matches!(
            m.shader_type,
            ufbx::ShaderType::FbxLambert
                | ufbx::ShaderType::FbxPhong
                | ufbx::ShaderType::BlenderPhong
        );
        let (glass, solid) = match own(crate::GLASS) {
            Some(g) => (g, (1.0 - through) / (1.0 - g.min(crate::MOST_CLEAR))),
            None if plain => (0.0, 1.0 - through),
            None => (through, 1.0),
        };
        let solid = (solid * opacity).clamp(0.0, 1.0);
        let through = glass;
        let cut = p.opacity.texture.is_some() && p.opacity.texture_enabled;
        let place = [&p.base_color, &p.normal_map, &p.emission_color]
            .iter()
            .filter_map(|map| map.texture.as_ref())
            .map(|t| t.file_textures.first().unwrap_or(t))
            .map(|t| lies(t))
            .find(|p| !p.is_plain())
            .unwrap_or_default();
        doc.materials.push(GMaterial {
            place,
            name: name(&m.element),
            base_color: [base[0], base[1], base[2], if cut { 1.0 } else { solid }],
            metallic: metal,
            roughness: rough,
            emissive,
            // A picture says where it is there: holes, not glass.
            alpha_cutoff: cut.then_some(0.5),
            alpha_blend: false,
            attenuation: None,
            transmission: if cut { 0.0 } else { through.clamp(0.0, 1.0) },
            ior: own(crate::IOR).unwrap_or(real(&p.specular_ior, 1.5)),
            finish,
            double_sided: own(crate::TWO_SIDED).is_none_or(|v| v != 0.0),
            textures,
        });
    }
}

/// The picture of a texture: out of the file, or from beside it.
fn texture(doc: &mut Document, t: &ufbx::Texture, load: Loader) -> Option<usize> {
    let own = |s: &ufbx::String| s.replace('\\', "/");
    let (relative, absolute) = (own(&t.relative_filename), own(&t.absolute_filename));
    let filename = own(&t.filename);
    let last = |p: &str| p.rsplit('/').next().unwrap_or("").to_owned();
    let short = [&relative, &filename, &absolute]
        .map(|p| last(p))
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_default();
    let inside = t.video.as_ref().map(|v| &v.content[..]);
    let inside = inside.filter(|c| !c.is_empty()).unwrap_or(&t.content);
    let bytes = if inside.is_empty() {
        // Where the file says, then beside it, then where most programs put them.
        let tries = [
            relative.clone(),
            short.clone(),
            format!("textures/{short}"),
            format!("Textures/{short}"),
        ];
        let mut first = Err("no file name".to_owned());
        for path in tries.iter().filter(|p| !p.is_empty()) {
            let got = load(path);
            let done = got.is_ok();
            if done || first.is_err() && path == &tries[0] {
                first = got;
            }
            if done {
                break;
            }
        }
        first
    } else {
        Ok(inside.to_vec())
    };
    let png = match bytes.and_then(|b| image::to_png(b, &short)) {
        Ok(png) => png,
        Err(e) => {
            doc.warnings
                .push(format!("texture '{short}': {e}; left out"));
            return None;
        }
    };
    let stem = short.rsplit_once('.').map_or(&*short, |s| s.0).to_owned();
    doc.images.push(GImage {
        name: Some(stem).filter(|s| !s.is_empty()),
        png: Some(png),
    });
    Some(doc.images.len() - 1)
}

/// Most takes read. They are put together where they move different things.
const MOST_TAKES: usize = 64;

fn animation(doc: &mut Document, scene: &ufbx::Scene) -> Result<(), String> {
    // Blender names a take "object|action" and also writes one for each action put on every
    // object it would fit; "boxAction" is meant for "box".
    let parts = |s: &ufbx::Ref<ufbx::AnimStack>| {
        let (o, a) = s.element.name.split_once('|')?;
        Some((o.to_owned(), a.to_owned()))
    };
    let named: Vec<_> = scene.anim_stacks.iter().map(parts).collect();
    let stray = |i: usize| {
        let Some((o, a)) = &named[i] else {
            return false;
        };
        let better = |n: &Option<(String, String)>| {
            n.as_ref()
                .is_some_and(|(p, b)| a == b && a.starts_with(&**p) && !a.starts_with(&**o))
        };
        named.iter().any(better)
    };
    let kept = (0..scene.anim_stacks.len()).filter(|i| !stray(*i));
    for (i, k) in kept.take(MOST_TAKES).enumerate() {
        let stack = &scene.anim_stacks[k];
        let channels = take(doc, scene, stack, i == 0)?;
        if !channels.is_empty() {
            doc.animations.push(GAnimation {
                name: name(&stack.element),
                channels,
                ..GAnimation::default()
            });
        }
    }
    Ok(())
}

/// One take. What it holds still goes to the nodes, if it is the first or moves them too.
fn take(
    doc: &mut Document,
    scene: &ufbx::Scene,
    stack: &ufbx::AnimStack,
    first: bool,
) -> Result<Vec<GChannel>, String> {
    let opts = ufbx::BakeOpts {
        temp_allocator: ufbx::AllocatorOpts {
            memory_limit: MOST_MEMORY,
            ..Default::default()
        },
        result_allocator: ufbx::AllocatorOpts {
            memory_limit: MOST_MEMORY,
            ..Default::default()
        },
        // Constant keys as two at one time; the later one counts from then on.
        step_handling: ufbx::BakeStepHandling::AdjacentDouble,
        key_reduction_enabled: true,
        key_reduction_rotation: true,
        ..Default::default()
    };
    let baked = ufbx::bake_anim(scene, &stack.anim, opts).map_err(why)?;
    let mut channels = Vec::new();
    let mut add = |node: u32, path: GPath, keys: Vec<(f64, Vec<f64>)>| {
        let mut keys: Vec<(f64, Vec<f64>)> = keys;
        let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-7);
        if keys.iter().all(|k| near(&k.1, &keys[0].1)) {
            return;
        }
        // A constant key is held until just before the next: say so with a moment's gap.
        for i in 1..keys.len() {
            if keys[i].0 - keys[i - 1].0 < 1e-4 {
                keys[i - 1].0 = keys[i].0 - 1e-4;
            }
        }
        channels.push(GChannel {
            node: node as usize,
            path,
            step: false,
            times: keys.iter().map(|k| k.0).collect(),
            values: keys.into_iter().map(|k| k.1).collect(),
        });
    };
    let vec = |list: &[ufbx::BakedVec3]| -> Vec<(f64, Vec<f64>)> {
        list.iter()
            .map(|k| (k.time, v3(k.value).to_vec()))
            .collect()
    };
    for n in &baked.nodes {
        let still = n.constant_translation && n.constant_rotation && n.constant_scale;
        if first || !still {
            let node = &mut doc.nodes[n.typed_id as usize];
            if let (true, Some(k)) = (n.constant_translation, n.translation_keys.first()) {
                node.translation = v3(k.value);
            }
            if let (true, Some(k)) = (n.constant_scale, n.scale_keys.first()) {
                node.scale = v3(k.value);
            }
            if let (true, Some(k)) = (n.constant_rotation, n.rotation_keys.first()) {
                let q = DQuat::from_xyzw(k.value.x, k.value.y, k.value.z, k.value.w);
                if q.is_finite() && q.length_squared() > 1e-12 {
                    node.rotation = q.normalize().to_array();
                }
            }
        }
        if !n.constant_translation {
            add(n.typed_id, GPath::Translation, vec(&n.translation_keys));
        }
        if !n.constant_rotation {
            let keys = n.rotation_keys.iter().map(|k| {
                let q = k.value;
                (k.time, vec![q.x, q.y, q.z, q.w])
            });
            add(n.typed_id, GPath::Rotation, keys.collect());
        }
        if !n.constant_scale {
            add(n.typed_id, GPath::Scale, vec(&n.scale_keys));
        }
    }
    // How much each shape is on, for every node with such a mesh.
    let moved: HashMap<u32, &[ufbx::BakedVec3]> = baked
        .elements
        .iter()
        .filter_map(|e| {
            let p = e.props.iter().find(|p| &*p.name == "DeformPercent")?;
            Some((e.element_id, &*p.keys))
        })
        .collect();
    for node in &scene.nodes {
        let Some(mesh) = &node.mesh else { continue };
        let own: Vec<_> = mesh
            .blend_deformers
            .iter()
            .flat_map(|b| b.channels.iter())
            .collect();
        let keys: Vec<Option<&[ufbx::BakedVec3]>> = own
            .iter()
            .map(|c| moved.get(&c.element.element_id).copied())
            .collect();
        let mut times: Vec<f64> = keys
            .iter()
            .flatten()
            .flat_map(|k| k.iter().map(|k| k.time))
            .collect();
        if times.is_empty() {
            continue;
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        let at = |t: f64| {
            let each = own.iter().zip(&keys).map(|(c, k)| match k {
                Some(k) => ufbx::evaluate_baked_vec3(k, t).x / 100.0,
                None => c.weight,
            });
            each.collect::<Vec<f64>>()
        };
        let keys = times.iter().map(|t| (*t, at(*t))).collect();
        add(node.element.typed_id, GPath::Weights, keys);
    }
    Ok(channels)
}

/// Blender writes points in metres and scales every object that stands by itself by 100,
/// since the file's unit is the centimetre.
fn unscale(doc: &mut Document) {
    // The scale of a light can be its size.
    let nodes = || doc.roots.iter().map(|r| &doc.nodes[*r]);
    let plain = |n: &&GNode| n.camera.is_none() && n.light.is_none();
    let any = nodes().any(|n| plain(&n));
    let logs: Vec<f64> = nodes()
        .filter(|n| !any || plain(n))
        .map(|n| n.scale)
        .map(|s| s.iter().product::<f64>().abs().cbrt().ln())
        .filter(|l| l.is_finite())
        .collect();
    let mean = (logs.iter().sum::<f64>() / logs.len().max(1) as f64).exp();
    if !logs.is_empty() && (20.0..500.0).contains(&mean) {
        doc.bake_scale(100.0);
    }
    for n in &doc.nodes {
        let light = n.light.and_then(|l| doc.lights.get_mut(l));
        if let Some(GLightKind::Area { size, .. }) = light.map(|l| &mut l.kind) {
            *size = [n.scale[0], n.scale[2]].map(|s| s.abs().max(1e-3));
        }
    }
}

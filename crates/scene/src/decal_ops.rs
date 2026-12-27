//! `node.decal`: a picture stuck onto a thing. Also pictures from SVG.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::decal::{stick, Aim, Spot};
use engine3d_geometry::modify::{normals, triangulated, Mix};
use engine3d_geometry::{Aabb, Face, Mesh};
use engine3d_import::svg;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, SeenFrom, SideName};
use glam::{DMat4, DVec2, DVec3, Vec3};

use super::super::{attach, finite, finite3, new_id, new_id_at, AssetLoader, Changes, Ctx};
use super::person_ops::within;
use super::positive;
use crate::eval::Pose;
use crate::model::{Finish, Material, MeshAsset, Moves, Node, Scene, Skin, TextureAsset, Trs};

pub(in crate::ops) fn is_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with('<') && (text.contains("<svg") || text.contains(":svg"))
}

pub(in crate::ops) fn svg_png(
    cx: &Ctx,
    field: &str,
    bytes: &[u8],
    pixels: Option<u32>,
) -> Result<Vec<u8>, ErrorInfo> {
    let pixels = pixels.unwrap_or(1024);
    if !(8..=4096).contains(&pixels) {
        let m = format!("pixels must be 8 to 4096, got {pixels}");
        return Err(cx.err(ErrorCode::InvalidValue, "pixels", m));
    }
    svg::picture(bytes, pixels).map_err(|e| {
        let m = format!("cannot read the SVG: {e}");
        cx.err(ErrorCode::InvalidValue, field, m)
    })
}

/// A node with a mesh as it stands, in the world.
struct Part {
    id: String,
    /// Of `mesh`, one for each of its points.
    points: Vec<DVec3>,
    /// Triangles only, with the points of the scene's mesh.
    mesh: Mesh,
}

fn parts(scene: &Scene, id: &str, frame: Option<f64>) -> Vec<Part> {
    let posed = scene.posed(frame);
    let pose = Pose::evaluate(&posed, frame);
    let mut out = Vec::new();
    for (own, node) in &posed.nodes {
        let mut up = Some(own.as_str());
        while up.is_some_and(|u| u != id) {
            up = up.and_then(|u| posed.nodes.get(u)?.parent.as_deref());
        }
        let Some(asset) = node.mesh.as_ref().and_then(|m| posed.meshes.get(m)) else {
            continue;
        };
        if up.is_none() || !posed.effectively_visible(own) || asset.mesh.faces.is_empty() {
            continue;
        }
        let mesh = triangulated(&asset.mesh);
        let points = pose.skinned_positions(&posed, own).unwrap_or_else(|| {
            let world = pose.world[own];
            mesh.positions
                .iter()
                .map(|p| world.transform_point3(DVec3::from_array(*p)))
                .collect()
        });
        out.push(Part {
            id: own.clone(),
            points,
            mesh,
        });
    }
    out
}

fn mixed(of: &Spot, at: impl Fn(usize) -> DVec3) -> DVec3 {
    (0..3).map(|k| at(of.of[k] as usize) * of.share[k]).sum()
}

/// The decal's points on the surface as it is with `positions`, a hair above it.
fn on(faces: &[Face], positions: Vec<[f64; 3]>, spots: &[Spot], lift: f64) -> Vec<DVec3> {
    let m = Mesh {
        positions,
        faces: faces.to_vec(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    let up = normals(&m);
    spots
        .iter()
        .map(|s| {
            let at = mixed(s, |i| DVec3::from_array(m.positions[i]));
            at + mixed(s, |i| up[i]).normalize_or_zero() * lift
        })
        .collect()
}

/// Weights of up to four joints for each of the decal's points.
fn bent(skin: &Skin, spots: &[Spot], mesh_hash: String) -> Skin {
    let mixes: Vec<_> = spots.iter().map(|s| Some((s.of, s.share))).collect();
    spread(skin, &mixes, mesh_hash)
}

/// Weights of up to four joints for points that are mixes of a skin's.
pub(super) fn spread(skin: &Skin, mixes: &[Option<Mix>], mesh_hash: String) -> Skin {
    let mut slots = Vec::with_capacity(mixes.len());
    let mut shares = Vec::with_capacity(mixes.len());
    for m in mixes {
        let (of, share) = m.unwrap_or(([0; 3], [1.0, 0.0, 0.0]));
        let mut sum: BTreeMap<u16, f64> = BTreeMap::new();
        for k in 0..3 {
            let v = of[k] as usize;
            for (j, w) in skin.joint_indices[v].iter().zip(skin.weights[v]) {
                *sum.entry(*j).or_default() += f64::from(w) * share[k];
            }
        }
        let mut all: Vec<(u16, f64)> = sum.into_iter().filter(|w| w.1 > 0.0).collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        all.truncate(4);
        let whole: f64 = all.iter().map(|w| w.1).sum();
        let (mut j, mut w) = ([0u16; 4], [0f32; 4]);
        for (k, (joint, share)) in all.into_iter().enumerate() {
            (j[k], w[k]) = (joint, (share / whole) as f32);
        }
        slots.push(j);
        shares.push(w);
    }
    let (joints, binds) = (skin.joints.clone(), skin.inverse_bind.clone());
    Skin::new(mesh_hash, joints, binds, slots, shares)
}

pub(in crate::ops) fn node_decal(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeDecal,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    let own = |end: &str| format!("{}_{end}", o.id);
    if !scene.nodes.contains_key(&o.node) {
        let m = format!("there is no node '{}'", o.node);
        return Err(cx.err(ErrorCode::UnknownNode, "node", m).with_id(&o.node));
    }
    for (field, v) in [("width", o.width), ("height", o.height), ("reach", o.reach)] {
        if let Some(v) = v {
            positive(cx, field, v, &o.id)?;
        }
    }

    // The picture.
    let given = [&o.path, &o.svg, &o.texture, &o.material];
    if given.iter().filter(|g| g.is_some()).count() != 1 {
        let m = "give exactly one of `path`, `svg`, `texture` or `material`";
        return Err(bad("", m.into()));
    }
    let mut made: Option<TextureAsset> = None;
    if let Some(path) = &o.path {
        let bytes = assets.load(path).map_err(|mut e| {
            e.path = Some(format!("/ops/{}/path", cx.index));
            e.op_index = Some(cx.index);
            e
        })?;
        let bytes = if is_svg(&bytes) {
            svg_png(cx, "path", &bytes, None)?
        } else {
            bytes
        };
        made = Some(TextureAsset::from_png(bytes).map_err(|m| bad("path", m))?);
    } else if let Some(s) = &o.svg {
        let png = svg_png(cx, "svg", s.as_bytes(), None).map_err(|e| e.with_id(&o.id))?;
        made = Some(TextureAsset::from_png(png).map_err(|m| bad("svg", m))?);
    }
    let missing = |field: &str, id: &str| {
        let m = format!("there is no {field} '{id}'");
        let code = if field == "texture" {
            ErrorCode::UnknownTexture
        } else {
            ErrorCode::UnknownMaterial
        };
        cx.err(code, field, m).with_id(id)
    };
    let picture = match (&made, &o.texture, &o.material) {
        (Some(t), _, _) => Some((t.width, t.height)),
        (_, Some(t), _) => {
            let t = scene.textures.get(t).ok_or_else(|| missing("texture", t))?;
            Some((t.width, t.height))
        }
        (_, _, Some(m)) => {
            let m = scene
                .materials
                .get(m)
                .ok_or_else(|| missing("material", m))?;
            let t = m.textures.get("base_color");
            t.and_then(|t| scene.textures.get(t))
                .map(|t| (t.width, t.height))
        }
        _ => None,
    };
    // Height for a width of 1.
    let tall = picture.map_or(1.0, |(w, h)| f64::from(h) / f64::from(w));

    // The thing, and the line of sight.
    let frame = o.frame.map(f64::from);
    let parts = parts(scene, &o.node, frame);
    let mut bounds = Aabb::EMPTY;
    for p in parts.iter().flat_map(|p| &p.points) {
        bounds.include(*p);
    }
    if bounds.is_empty() {
        let m = format!("'{}' has no visible mesh to stick to", o.node);
        return Err(cx.err(ErrorCode::InvalidValue, "node", m).with_id(&o.node));
    }
    let posed = Pose::evaluate_nodes(scene, frame, &[&o.node]);
    let world = posed.world[&o.node];
    let axis = |v: DVec3| world.transform_vector3(v).normalize_or_zero();
    let way = match &o.from {
        None => DVec3::Z,
        Some(SeenFrom::Side(s)) => match s {
            SideName::Front => DVec3::Z,
            SideName::Back => DVec3::NEG_Z,
            SideName::Left => DVec3::NEG_X,
            SideName::Right => DVec3::X,
            SideName::Top => DVec3::Y,
            SideName::Bottom => DVec3::NEG_Y,
        },
        Some(SeenFrom::Way(v)) => DVec3::from_array(finite3(cx, "from", *v)?),
    };
    let upright = axis(DVec3::Y);
    let wrap = o.wrap.unwrap_or(false);
    let mut out = axis(way);
    if wrap {
        out = (out - upright * out.dot(upright)).normalize_or_zero();
    }
    if out == DVec3::ZERO || upright == DVec3::ZERO {
        let m = "from must point sideways, with a length".to_owned();
        return Err(bad("from", m));
    }
    // Seen from above, up in the picture is away from the front.
    let side = if out.dot(upright).abs() > 0.999 {
        axis(DVec3::X)
    } else {
        upright.cross(out).normalize()
    };
    let (mut right, mut up) = (side, out.cross(side));
    let turn = within(cx, "turn_deg", o.turn_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    if wrap && turn != 0.0 {
        let m = "a picture that is wound round cannot be turned".to_owned();
        return Err(bad("turn_deg", m).with_hint("Turn the picture itself, or leave out `wrap`."));
    }
    let shift = o.shift.unwrap_or_default();
    for (i, v) in shift.iter().enumerate() {
        finite(cx, &format!("shift/{i}"), *v)?;
    }
    let middle = (bounds.min + bounds.max) / 2.0;
    let mut goal = match o.at {
        Some(at) => DVec3::from_array(finite3(cx, "at", at)?),
        None => middle,
    };
    goal += up * shift[1];
    let far = (bounds.max - bounds.min).length();
    if wrap {
        // To the side means round the thing.
        let d = goal - middle;
        let r = d.dot(right);
        goal -= right * r;
        let around = bounds_across(&parts, middle, upright);
        let angle = (r + shift[0]) / around.max(1e-9);
        let (s, c) = angle.sin_cos();
        (out, right) = (out * c + right * s, right * c - out * s);
    } else {
        goal += right * shift[0];
        let (s, c) = turn.to_radians().sin_cos();
        (right, up) = (right * c + up * s, up * c - right * s);
    }

    // Rays go with numbers near 1, whatever the size.
    let small = |p: DVec3| ((p - middle) / far).as_vec3();
    let mut tris = Vec::new();
    let mut owner = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        for f in &part.mesh.faces {
            let [a, b, c] = [0, 1, 2].map(|k| small(part.points[f.indices[k] as usize]));
            tris.push(Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            });
            owner.push(i);
        }
    }
    let bvh = Bvh::new(&tris);
    let line = out * (goal - middle).dot(out);
    let start = small(goal - line + out * far * 1.5);
    let hit = bvh.trace(start, -out.as_vec3(), 4.0, false, |h| {
        let t = &tris[h.tri as usize];
        t.e1.cross(t.e2).dot(out.as_vec3()) > 0.0
    });
    let Some(hit) = hit else {
        return Err(bad("at", format!("the line of sight misses '{}'", o.node))
            .with_hint("Aim at a place on it with `at`, or see it `from` another side."));
    };
    let part = &parts[owner[hit.tri as usize]];
    let met = middle + (start - out.as_vec3() * hit.t).as_dvec3() * far;

    let wide = {
        let along = part.points.iter().map(|p| p.dot(right));
        let (lo, hi) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
        ((hi - lo) / 2.0).max(far * 1e-3)
    };
    let size = match (o.width, o.height) {
        (Some(w), Some(h)) => DVec2::new(w, h),
        (Some(w), None) => DVec2::new(w, w * tall),
        (None, Some(h)) => DVec2::new(h / tall, h),
        (None, None) => DVec2::new(wide, wide * tall),
    };
    let around = wrap.then_some(middle);
    let reach = o.reach.unwrap_or(size.max_element() / 2.0);
    let aim = Aim {
        middle: met,
        out,
        right,
        up,
        size,
        reach,
        round: around,
    };
    let triangles: Vec<[u32; 3]> = part
        .mesh
        .faces
        .iter()
        .map(|f| [f.indices[0], f.indices[1], f.indices[2]])
        .collect();
    let hidden = |p: DVec3, way: DVec3| {
        let way: Vec3 = way.as_vec3();
        bvh.trace(small(p) + way * 2e-3, way, 4.0, true, |_| true)
            .is_some()
    };
    let (spots, faces) = stick(&part.points, &triangles, &aim, hidden);
    if faces.is_empty() {
        let m = format!("nothing of '{}' faces that way there", part.id);
        return Err(cx
            .err(ErrorCode::EmptyResult, "at", m)
            .with_id(&o.id)
            .with_hint("Aim at a place on it with `at`, or see it `from` another side."));
    }

    // The same pieces on the mesh at rest.
    let target = scene.nodes[&part.id].clone();
    let asset = &scene.meshes[target.mesh.as_ref().expect("a part has a mesh")];
    if asset.moves.as_ref().is_some_and(|m| !m.skins.is_empty()) {
        let m = format!("'{}' is a liquid; nothing sticks to it", part.id);
        return Err(cx.err(ErrorCode::InvalidValue, "node", m).with_id(&o.node));
    }
    let skin = target
        .skin
        .as_ref()
        .and_then(|s| scene.skins.get(s))
        .filter(|s| s.mesh_hash == asset.hash);
    // How much larger the world is than the mesh's own space.
    let grow = if skin.is_some() {
        1.0
    } else {
        let own = Pose::evaluate_nodes(scene, frame, &[&part.id]).world[&part.id];
        scale_of(&own).max(1e-9)
    };
    let lift = (size.min_element() * 5e-4).clamp(far * 2e-5, far * 5e-4) / grow;
    let rest: Vec<[f64; 3]> = if asset.moves.is_some() {
        asset.mesh.positions.clone()
    } else {
        part.mesh.positions.clone()
    };
    let faces: Vec<Face> = faces
        .into_iter()
        .map(|f| Face {
            uvs: f.iter().map(|&i| spots[i as usize].uv).collect(),
            indices: f,
            tag: None,
        })
        .collect();
    let positions = on(&part.mesh.faces, rest, &spots, lift);
    let mesh = Mesh {
        positions: positions.iter().map(|p| p.to_array()).collect(),
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    };
    let sheet = match &asset.moves {
        None => MeshAsset::new(mesh),
        Some(m) => {
            let keys = m.keys.iter().map(|(t, at)| {
                let at: Vec<[f64; 3]> = at.iter().map(|p| p.map(f64::from)).collect();
                let now = on(&part.mesh.faces, at, &spots, lift);
                (*t, now.iter().map(|p| p.as_vec3().to_array()).collect())
            });
            let moves = Moves {
                keys: keys.collect(),
                skins: Vec::new(),
            };
            MeshAsset::moving(mesh, moves)
        }
    };
    let skin = skin.map(|s| bent(s, &spots, sheet.hash.clone()));

    // A print shines as what it is on.
    let below = target
        .material
        .as_ref()
        .and_then(|m| scene.materials.get(m));
    let below = below.map(|m| Material::clone(m)).unwrap_or_default();
    let mut names = BTreeSet::from([own("mesh")]);
    if skin.is_some() {
        names.insert(own("skin"));
    }
    if o.material.is_none() {
        names.insert(own("mat"));
    }
    if made.is_some() {
        names.insert(own("picture"));
    }
    for n in &names {
        new_id_at(scene, cx, "id", n)?;
        ch.create_quietly(n);
    }
    let texture = match made {
        Some(t) => {
            scene.textures.insert(own("picture"), t);
            Some(own("picture"))
        }
        None => o.texture.clone(),
    };
    let material = o.material.clone().unwrap_or_else(|| own("mat"));
    if let Some(t) = texture {
        let look = Material {
            roughness: below.roughness,
            alpha_blend: true,
            finish: Finish {
                coat: below.finish.coat,
                sheen: below.finish.sheen,
                ..Finish::default()
            },
            textures: BTreeMap::from([("base_color".to_owned(), t)]),
            ..Material::default()
        };
        scene.materials.insert(material.clone(), Arc::new(look));
    }
    scene.meshes.insert(own("mesh"), sheet);
    let node = Node {
        parent: Some(part.id.clone()),
        children: Vec::new(),
        mesh: Some(own("mesh")),
        material: Some(material),
        local: Trs::default(),
        visible: true,
        skin: skin.is_some().then(|| own("skin")),
        shapes: Default::default(),
        materials: Default::default(),
        whole: None,
        one: true,
    };
    if let Some(s) = skin {
        scene.skins.insert(own("skin"), Arc::new(s));
    }
    scene.nodes.insert(o.id.clone(), Arc::new(node));
    attach(scene, &o.id, Some(&part.id));
    ch.create(&o.id);
    ch.notes.push(format!(
        "{}: {:.4} m wide, {:.4} high, on `{}` around [{:.3},{:.3},{:.3}]",
        o.id, size.x, size.y, part.id, met.x, met.y, met.z
    ));
    Ok(())
}

fn scale_of(m: &DMat4) -> f64 {
    m.determinant().abs().cbrt()
}

/// How far the surface is from a line through `middle` along `up`, at the most.
fn bounds_across(parts: &[Part], middle: DVec3, up: DVec3) -> f64 {
    let far = |p: &DVec3| {
        let d = *p - middle;
        (d - up * d.dot(up)).length()
    };
    parts
        .iter()
        .flat_map(|p| p.points.iter().map(far))
        .fold(0.0, f64::max)
}

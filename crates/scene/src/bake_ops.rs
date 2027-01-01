//! `node.bake`: many parts become one light mesh with one set of pictures.

use super::super::{attach, detach, new_id_at, require, Changes, Ctx};
use crate::eval::Pose;
use crate::model::{
    Finish, Kind, Material, MeshAsset, Node, Scene, Skin, TextureAsset, Trs, UvPlace, MAX_JOINTS,
};
use engine3d_geometry::bake::{self, Kept};
use engine3d_geometry::modify::{decimate, envelope, nearest, normals, smooth, triangulated, weld};
use engine3d_geometry::onto::{self, Corner, How, Near, Paint, Picture, Piece};
use engine3d_geometry::{par, Face, Mesh};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DMat4, DVec2, DVec3, Vec2, Vec3, Vec4};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Triangles on the way in.
const MAX_IN: usize = 3_000_000;
/// How much wider faces that move by themselves lie in the pictures than the rest.
const FACE: f64 = 1.6;

/// One of the parts, in the axes of the node that is baked.
struct Part {
    id: String,
    /// Triangles only, with the points of the scene's mesh.
    mesh: Mesh,
    material: Material,
    /// For each point, joints that move it and how much.
    joints: Vec<Vec<(usize, f64)>>,
    /// Offsets of each shape, in the same axes.
    shapes: BTreeMap<String, Vec<DVec3>>,
}

struct Of<'a> {
    scene: &'a Scene,
    pose: &'a Pose,
    root: &'a str,
    /// Into the axes of the root.
    into: DMat4,
    joints: Vec<String>,
}

impl Of<'_> {
    fn joint(&mut self, id: &str) -> usize {
        let at = self.joints.iter().position(|j| j == id);
        at.unwrap_or_else(|| {
            self.joints.push(id.to_owned());
            self.joints.len() - 1
        })
    }

    /// The nearest node from `id` up to the root that moves by itself, or the root.
    fn mover<'b>(&'b self, id: &'b str, used: &BTreeSet<&str>) -> &'b str {
        let mut at = id;
        while at != self.root {
            let moves = |t: &&(String, p::TrackPath)| t.0 == at;
            if used.contains(at)
                || self.scene.tracks.keys().any(|t| moves(&t))
                || !self.scene.constraints_naming(at).is_empty()
            {
                return at;
            }
            match self.scene.nodes[at].parent.as_deref() {
                Some(up) => at = up,
                None => break,
            }
        }
        self.root
    }

    /// `free`: the scene in the pose of the baking, with every shape off.
    fn part(&mut self, free: &Scene, id: &str, used: &BTreeSet<&str>) -> Part {
        let node = &free.nodes[id];
        let asset = &free.meshes[node.mesh.as_deref().unwrap_or_default()];
        let world = self.pose.world[id];
        let points = self.pose.skinned_positions(free, id).unwrap_or_else(|| {
            let all = asset.mesh.positions.iter();
            all.map(|p| world.transform_point3(DVec3::from_array(*p)))
                .collect()
        });
        let mut mesh = triangulated(&asset.mesh);
        mesh.positions = points
            .iter()
            .map(|p| self.into.transform_point3(*p).to_array())
            .collect();
        let skin = Pose::skin_of(free, id);
        if skin.is_none() && (self.into * world).determinant() < 0.0 {
            for f in &mut mesh.faces {
                f.indices.reverse();
                f.uvs.reverse();
            }
        }
        let n = mesh.positions.len();
        let mats = skin.map(|s| self.pose.skin_matrices(s));
        // The way a point's surroundings are turned.
        let turned = |v: usize| -> DMat4 {
            match (skin, &mats) {
                (Some(s), Some(m)) => (0..4)
                    .map(|k| m[s.joint_indices[v][k] as usize] * f64::from(s.weights[v][k]))
                    .fold(DMat4::ZERO, |a, b| a + b),
                _ => world,
            }
        };
        let own = self.scene.nodes[id].mesh.as_deref();
        let shapes = own.and_then(|m| self.scene.meshes[m].shapes.as_ref());
        let shapes = shapes.into_iter().flat_map(|s| s.iter()).map(|(name, by)| {
            let by = by.iter().enumerate().map(|(v, d)| {
                let d = Vec3::from_array(*d).as_dvec3();
                if d == DVec3::ZERO {
                    return d;
                }
                (self.into * turned(v)).transform_vector3(d)
            });
            (name.clone(), by.collect())
        });
        let shapes = shapes.collect();
        let joints = match skin {
            Some(s) => {
                let to: Vec<usize> = s.joints.iter().map(|j| self.joint(j)).collect();
                let one = |v: usize| {
                    let all = (0..4).filter(|k| s.weights[v][*k] > 0.0);
                    all.map(|k| {
                        let j = s.joint_indices[v][k] as usize;
                        (to[j], f64::from(s.weights[v][k]))
                    })
                    .collect()
                };
                (0..n).map(one).collect()
            }
            None => {
                let j = self.mover(id, used).to_owned();
                vec![vec![(self.joint(&j), 1.0)]; n]
            }
        };
        let material = node.material.as_ref().and_then(|m| free.materials.get(m));
        Part {
            id: id.to_owned(),
            mesh,
            material: material.map(|m| Material::clone(m)).unwrap_or_default(),
            joints,
            shapes,
        }
    }
}

/// One part for each material of a node.
fn by_material(free: &Scene, id: &str, part: Part) -> Vec<Part> {
    let node = &free.nodes[id];
    let mut kinds: BTreeMap<Option<&String>, Vec<engine3d_geometry::Face>> = BTreeMap::new();
    if node.materials.is_empty() {
        return vec![part];
    }
    for f in &part.mesh.faces {
        let named = f.tag.as_ref().and_then(|t| node.materials.get(t));
        kinds
            .entry(named.or(node.material.as_ref()))
            .or_default()
            .push(f.clone());
    }
    let one = |(material, faces): (Option<&String>, _)| {
        let material = material.and_then(|m| free.materials.get(m));
        Part {
            id: part.id.clone(),
            mesh: Mesh {
                positions: part.mesh.positions.clone(),
                faces,
                colors: part.mesh.colors.clone(),
                smooth_deg: part.mesh.smooth_deg,
            },
            material: material.map(|m| Material::clone(m)).unwrap_or_default(),
            joints: part.joints.clone(),
            shapes: part.shapes.clone(),
        }
    };
    kinds.into_iter().map(one).collect()
}

/// A place on a part: three of its points and the share of each.
type Spot = ([usize; 3], [f64; 3]);

/// For each point and the way out there, the nearest place on the part that looks the same way:
/// a sleeve's does not lie on the side it hangs beside.
pub(crate) fn spots(part: &Mesh, points: &[(DVec3, DVec3)]) -> Vec<Spot> {
    let out = normals(part);
    let at = |i: u32| DVec3::from_array(part.positions[i as usize]);
    let mut faces: Vec<Vec<u32>> = vec![Vec::new(); part.positions.len()];
    for (i, f) in part.faces.iter().enumerate() {
        for v in &f.indices {
            faces[*v as usize].push(i as u32);
        }
    }
    // Points no face uses do not count.
    let used: Vec<u32> = (0..faces.len() as u32)
        .filter(|v| !faces[*v as usize].is_empty())
        .collect();
    let near = Near::new(used.iter().map(|v| at(*v).as_vec3()).collect());
    par::map(points.len(), |i| {
        let (p, way) = points[i];
        let same = |v: u32| out[used[v as usize] as usize].dot(way) > 0.2;
        let found = near.find(p.as_vec3(), same);
        let Some(v) = found.or_else(|| near.find(p.as_vec3(), |_| true)) else {
            return ([0; 3], [1.0, 0.0, 0.0]);
        };
        let v = used[v as usize];
        let mut best = (f64::INFINITY, [v; 3], [1.0, 0.0, 0.0]);
        for f in &faces[v as usize] {
            let f = &part.faces[*f as usize].indices;
            let t = [f[0], f[1], f[2]];
            let q = t.map(at);
            let on = nearest(p, q);
            let far = on.distance_squared(p);
            if far < best.0 {
                let whole = (q[1] - q[0]).cross(q[2] - q[0]);
                let part = |a: DVec3, b: DVec3| {
                    ((a - on).cross(b - on).dot(whole) / whole.length_squared()).max(0.0)
                };
                let w = [part(q[1], q[2]), part(q[2], q[0]), part(q[0], q[1])];
                let sum = w[0] + w[1] + w[2];
                if sum.is_finite() && sum > 0.0 {
                    best = (far, t, w.map(|w| w / sum));
                }
            }
        }
        (best.1.map(|v| v as usize), best.2)
    })
}

/// Pictures decoded once each.
pub(crate) struct Pictures<'a> {
    scene: &'a Scene,
    read: BTreeMap<String, Option<Arc<Picture>>>,
}

impl<'a> Pictures<'a> {
    pub(crate) fn new(scene: &'a Scene) -> Self {
        Pictures {
            scene,
            read: BTreeMap::new(),
        }
    }

    fn get(&mut self, m: &Material, slot: &str) -> Option<Arc<Picture>> {
        let id = m.textures.get(slot)?;
        let scene = self.scene;
        let read = self.read.entry(id.clone()).or_insert_with(|| {
            let bytes = &scene.textures.get(id)?.bytes;
            Picture::read(bytes).ok().map(Arc::new)
        });
        read.clone()
    }

    pub(crate) fn paint(&mut self, m: &Material) -> Paint {
        let picture = self.get(m, "base_color");
        let kind = if m.transmission > 0.5 || m.blends() && picture.is_none() {
            onto::Kind::Glass
        } else if m.blends() {
            onto::Kind::Over
        } else {
            onto::Kind::Solid
        };
        let [r, g, b, a] = m.base_color.map(|v| v as f32);
        Paint {
            kind,
            color: Vec4::new(r, g, b, a),
            color_picture: picture,
            cutoff: m.alpha_cutoff.map(|c| c as f32),
            roughness: m.roughness as f32,
            metallic: m.metallic as f32,
            surface_picture: self.get(m, "metallic_roughness"),
            roughness_picture: self.get(m, "roughness"),
            normal_picture: self.get(m, "normal"),
            glow: DVec3::from_array(m.emissive).as_vec3(),
            glow_picture: self.get(m, "emissive"),
        }
    }
}

/// The corners of a part's triangles as they are drawn, in the order of its faces.
pub(crate) fn corners(mesh: &Mesh) -> Vec<Corner> {
    let d = mesh.to_draw_mesh();
    let corner = |&i: &u32| {
        let i = i as usize;
        Corner {
            p: Vec3::from_array(d.positions[i]),
            n: Vec3::from_array(d.normals[i]),
            uv: Vec2::from_array(d.uvs[i]),
            color: d.colors.get(i).map_or(Vec3::ONE, |c| Vec3::from_array(*c)),
        }
    };
    d.indices.iter().map(corner).collect()
}

/// With the coordinates in the pictures.
pub(crate) fn placed(mut all: Vec<Corner>, place: &UvPlace) -> Vec<Corner> {
    if !place.is_plain() {
        for c in &mut all {
            c.uv = DVec2::from_array(place.at(c.uv.as_dvec2().to_array())).as_vec2();
        }
    }
    all
}

pub(crate) fn is_hair(mesh: &Mesh) -> bool {
    let tag = mesh.faces.first().and_then(|f| f.tag.as_deref());
    matches!(tag, Some("hair" | "fur"))
}

fn area(c: &[Corner]) -> f64 {
    let one = |q: &[Corner]| f64::from((q[1].p - q[0].p).cross(q[2].p - q[0].p).length()) / 2.0;
    c.chunks_exact(3).map(one).sum()
}

/// Only the faces that show, without colours, pictures or tags but the part's number.
fn plain(mesh: &Mesh, show: &[bool], number: usize) -> Mesh {
    let faces = mesh.faces.iter().zip(show).filter(|f| *f.1);
    Mesh {
        positions: mesh.positions.clone(),
        faces: faces
            .map(|(f, _)| Face {
                indices: f.indices.clone(),
                uvs: Vec::new(),
                tag: Some(number.to_string()),
            })
            .collect(),
        colors: Vec::new(),
        smooth_deg: None,
    }
}

/// These faces and all that touch them.
fn grown(mesh: &Mesh, show: &[bool]) -> Vec<bool> {
    let mut near = vec![false; mesh.positions.len()];
    for f in mesh.faces.iter().zip(show).filter(|f| *f.1) {
        f.0.indices.iter().for_each(|v| near[*v as usize] = true);
    }
    let touches = |f: &Face| f.indices.iter().any(|v| near[*v as usize]);
    mesh.faces.iter().map(touches).collect()
}

fn join(all: impl Iterator<Item = Mesh>) -> Mesh {
    let mut out = Mesh::default();
    for m in all {
        let first = out.positions.len() as u32;
        out.positions.extend(m.positions);
        out.faces.extend(m.faces.into_iter().map(|mut f| {
            f.indices.iter_mut().for_each(|i| *i += first);
            f
        }));
    }
    out
}

pub(in crate::ops) fn node_bake(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeBake,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id_at(scene, cx, "id", &o.id)?;
    require(scene, cx, "node", &o.node, Kind::Node)?;
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    let size = o.size.unwrap_or(1024);
    if !(64..=2048).contains(&size) {
        return Err(bad("size", format!("size must be 64 to 2048, got {size}")));
    }
    if o.triangles.is_some_and(|t| !(12..=500_000).contains(&t)) {
        return Err(bad(
            "triangles",
            "triangles must be 12 to 500000".to_owned(),
        ));
    }
    let keep = o.keep.unwrap_or(false);
    let frame = o.frame.map(f64::from);

    // What goes in.
    let mut below = vec![o.node.clone()];
    let mut k = 0;
    while k < below.len() {
        below.extend(scene.nodes[&below[k]].children.iter().cloned());
        k += 1;
    }
    let has_mesh = |id: &&String| {
        let mesh = scene.nodes[*id].mesh.as_ref();
        let mesh = mesh.and_then(|m| scene.meshes.get(m));
        mesh.is_some_and(|m| !m.mesh.faces.is_empty() || m.moves.is_some())
            && scene.effectively_visible(id)
    };
    let from: Vec<String> = below.iter().filter(has_mesh).cloned().collect();
    let count = |id: &String| {
        let mesh = &scene.meshes[scene.nodes[id].mesh.as_deref().unwrap_or_default()].mesh;
        let all = mesh.faces.iter();
        all.map(|f| f.indices.len().saturating_sub(2))
            .sum::<usize>()
    };
    let before: usize = from.iter().map(count).sum();
    if from.is_empty() {
        let m = format!("'{}' has no visible mesh to bake", o.node);
        return Err(bad("node", m).with_id(&o.node));
    }
    if before > MAX_IN {
        let m = format!("{before} triangles are more than {MAX_IN}");
        let hint = "Bake its parts one by one, or make the thickest lighter with mesh.modify.";
        return Err(bad("node", m).with_hint(hint));
    }

    // Everything as it stands, in the axes of `node`, with no shape on.
    let mut free = scene.clone();
    for id in &from {
        if let Some(n) = free.nodes.get_mut(id).filter(|n| !n.shapes.is_empty()) {
            Arc::make_mut(n).shapes.clear();
        }
    }
    free.shape_tracks.retain(|(n, _), _| !from.contains(n));
    let free = free.posed(frame).into_owned();
    let pose = Pose::evaluate(&free, frame);
    let root = pose.world[&o.node];
    if root.determinant().abs() < 1e-18 {
        let m = format!("'{}' is scaled to nothing", o.node);
        return Err(bad("node", m).with_id(&o.node));
    }
    let mut of = Of {
        scene,
        pose: &pose,
        root: &o.node,
        into: root.inverse(),
        joints: Vec::new(),
    };
    let skins = from.iter().filter_map(|id| Pose::skin_of(&free, id));
    let used: BTreeSet<&str> = skins
        .flat_map(|s| s.joints.iter().map(|j| j.as_str()))
        .collect();
    let mut parts: Vec<Part> = (from.iter())
        .flat_map(|id| by_material(&free, id, of.part(&free, id, &used)))
        .collect();
    parts.retain(|p| !p.mesh.faces.is_empty());
    if parts.is_empty() {
        let m = format!("'{}' has no surface at this frame", o.node);
        return Err(bad("frame", m).with_hint("A liquid or particles may have one later."));
    }
    let joints = of.joints;
    if joints.len() > MAX_JOINTS {
        let m = format!(
            "its parts move with {} joints, over {MAX_JOINTS}",
            joints.len()
        );
        return Err(bad("node", m).with_hint("Bake it in two halves."));
    }
    let still = joints.iter().all(|j| *j == o.node);

    let mut pictures = Pictures::new(scene);
    let mut pieces: Vec<Piece> = parts
        .iter()
        .map(|p| {
            let mut paint = pictures.paint(&p.material);
            if is_hair(&p.mesh) {
                paint.kind = onto::Kind::Over;
            }
            Piece {
                paint,
                loose: false,
                corners: placed(corners(&p.mesh), &p.material.place),
            }
        })
        .collect();
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for c in pieces.iter().flat_map(|p| &p.corners) {
        (lo, hi) = (lo.min(c.p), hi.max(c.p));
    }
    let long = (hi - lo).max_element();
    if long.is_nan() || long <= 0.0 {
        return Err(bad("node", format!("'{}' has no size", o.node)));
    }
    // Prints and fur lie on something. Long hair and lone sheets stand for themselves.
    let mut over = 0.0f32;
    for i in 0..pieces.len() {
        if pieces[i].paint.kind != onto::Kind::Over {
            continue;
        }
        // A head of hair is part of the outline sooner than fur all over.
        let first = parts[i].mesh.faces[0].tag.as_deref();
        let thin = if first == Some("hair") { 0.004 } else { 0.02 };
        match onto::stands_off(i, &pieces) {
            Some((middle, most)) if middle < long * thin && most < long * thin * 1.5 => {
                over = over.max(most * 1.3);
            }
            _ => {
                pieces[i].paint.kind = onto::Kind::Solid;
                pieces[i].loose = is_hair(&parts[i].mesh);
                if !pieces[i].loose {
                    pieces[i].paint.cutoff.get_or_insert(0.5);
                }
            }
        }
    }
    let over = (over + long * 1e-4).min(long * 0.05);

    // The light mesh. Faces that talk and hair get their own share of the triangles.
    let target = o.triangles.map_or_else(
        || (before / 8).clamp(1000.min(before), 15_000),
        |t| t as usize,
    );
    // What a raised arm lays open counts as seen; what lies right under clothes does not.
    let shows = onto::seen(&pieces, long * if still { 0.06 } else { 0.012 });
    let near = f64::from(long) * 1e-6;
    let (mut talks, mut hair, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (part, piece)) in parts.iter().zip(&pieces).enumerate() {
        if piece.paint.kind == onto::Kind::Over {
            continue;
        }
        let all = vec![true; part.mesh.faces.len()];
        if piece.loose {
            let of = plain(&part.mesh, &all, i);
            let mut round = envelope(&of, 72).map_or(of, |m| smooth(&m, 4));
            for f in &mut round.faces {
                f.tag = Some(i.to_string());
            }
            hair.push(round);
        } else if part.shapes.is_empty() {
            // Drawn triangles come in the order of the faces, one for each.
            let show = if shows[i].len() == all.len() {
                &grown(&part.mesh, &shows[i])
            } else {
                &all
            };
            rest.push(weld(&plain(&part.mesh, show, i), near));
        } else {
            talks.push(weld(&plain(&part.mesh, &all, i), near));
        }
    }
    let mut left = target;
    let mut low = Vec::new();
    for (group, share) in [(talks, 0.3), (hair, 0.25), (rest, 1.0)] {
        let m = join(group.into_iter());
        if m.faces.is_empty() {
            continue;
        }
        let only = low.is_empty() && share < 1.0 && parts.len() == 1;
        let part = if only { 1.0 } else { share };
        let m = decimate(&m, ((left as f64 * part) as usize).max(4));
        left = left.saturating_sub(m.faces.len());
        low.push(m);
    }
    let low = join(low.into_iter());
    if low.faces.is_empty() {
        return Err(bad(
            "node",
            format!("nothing of '{}' shows from outside", o.node),
        ));
    }
    let number = |f: &Face| {
        f.tag
            .as_ref()
            .and_then(|t| t.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let number: Vec<u32> = low.faces.iter().map(number).collect();
    let mut low = bake::atlas_with(&low, |f| {
        if parts[number[f] as usize].shapes.is_empty() {
            1.0
        } else {
            FACE
        }
    });
    let how = How {
        size: size as usize,
        reach: long * 0.02,
        over,
        shade: if o.occlusion.unwrap_or(true) {
            long * 0.15
        } else {
            0.0
        },
    };
    let maps = onto::bake(&low, &number, &pieces, &how);
    for f in &mut low.faces {
        f.tag = None;
    }

    // What moves it.
    let mut by_part: Vec<Vec<usize>> = vec![Vec::new(); parts.len()];
    let mut seen = vec![false; low.positions.len()];
    for (f, n) in low.faces.iter().zip(&number) {
        for v in &f.indices {
            if !std::mem::replace(&mut seen[*v as usize], true) {
                by_part[*n as usize].push(*v as usize);
            }
        }
    }
    let (mut slots, mut shares) = (
        vec![[0u16; 4]; seen.len()],
        vec![[1f32, 0., 0., 0.]; seen.len()],
    );
    let mut shapes: BTreeMap<String, Vec<[f32; 3]>> = BTreeMap::new();
    let out = normals(&low);
    for (part, points) in parts.iter().zip(&by_part) {
        if points.is_empty() || still && part.shapes.is_empty() {
            continue;
        }
        let places: Vec<(DVec3, DVec3)> = points
            .iter()
            .map(|v| (DVec3::from_array(low.positions[*v]), out[*v]))
            .collect();
        for (v, (of, share)) in points.iter().zip(spots(&part.mesh, &places)) {
            let mut sum: BTreeMap<usize, f64> = BTreeMap::new();
            for k in 0..3 {
                for (j, w) in &part.joints[of[k]] {
                    *sum.entry(*j).or_default() += w * share[k];
                }
            }
            let mut all: Vec<(usize, f64)> = sum.into_iter().filter(|w| w.1 > 0.0).collect();
            all.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            all.truncate(4);
            let whole: f64 = all.iter().map(|w| w.1).sum();
            for (k, (j, w)) in all.into_iter().enumerate() {
                (slots[*v][k], shares[*v][k]) = (j as u16, (w / whole) as f32);
            }
            for (name, by) in &part.shapes {
                let d: DVec3 = (0..3).map(|k| by[of[k]] * share[k]).sum();
                let all = shapes
                    .entry(name.clone())
                    .or_insert_with(|| vec![[0.0; 3]; seen.len()]);
                all[*v] = d.as_vec3().to_array();
            }
        }
    }
    let after = low.faces.len();
    let asset = if shapes.is_empty() {
        MeshAsset::new(low)
    } else {
        MeshAsset::shaped(low, shapes)
    };
    let skin = (!still).then(|| {
        let binds = joints.iter().map(|j| pose.world[j]);
        let binds: Vec<DMat4> = binds.map(|w| w.inverse() * root).collect();
        let binds = binds.iter().map(|b| b.to_cols_array()).collect();
        Skin::new(asset.hash.clone(), joints.clone(), binds, slots, shares)
    });
    if let Some(j) = skin.as_ref().and_then(|s| {
        let odd = |b: &[f64; 16]| b.iter().any(|v| !v.is_finite());
        s.inverse_bind.iter().position(odd)
    }) {
        let m = format!(
            "'{}' is scaled to nothing, so it cannot carry a part",
            joints[j]
        );
        return Err(bad("node", m).with_id(&joints[j]));
    }

    // The one material: finish of whatever covers the most.
    let areas: Vec<f64> = pieces.iter().map(|p| area(&p.corners)).collect();
    let most = (0..parts.len())
        .filter(|i| pieces[*i].paint.kind == onto::Kind::Solid)
        .max_by(|a, b| areas[*a].total_cmp(&areas[*b]).then(b.cmp(a)));
    let finish = most.map_or(Finish::default(), |i| parts[i].material.finish.clone());
    let bright = maps.glow.iter().fold(0.0f32, |a, v| a.max(v.max_element()));
    let mut made = Material {
        base_color: [1.0; 4],
        roughness: 1.0,
        metallic: 1.0,
        emissive: [f64::from(bright); 3],
        alpha_cutoff: maps.alpha.is_some().then_some(0.5),
        double_sided: maps.alpha.is_some() || parts.iter().any(|p| p.material.double_sided),
        finish,
        ..Material::default()
    };
    let n = size as usize;
    let mut files = vec![
        (
            "base_color",
            "color",
            bake::png(&maps.color, maps.alpha.as_deref(), n, Kept::Color),
        ),
        (
            "normal",
            "normal",
            bake::png(&maps.normal, None, n, Kept::Signed),
        ),
        (
            "metallic_roughness",
            "surface",
            bake::png(&maps.surface, None, n, Kept::Plain),
        ),
    ];
    if bright > 0.0 {
        let part: Vec<Vec3> = maps.glow.iter().map(|v| *v / bright).collect();
        files.push(("emissive", "glow", bake::png(&part, None, n, Kept::Color)));
    }
    let own = |s: &str| format!("{}_{s}", o.id);
    let mut names = vec![own("mesh"), own("mat")];
    names.extend(files.iter().map(|f| own(f.1)));
    if skin.is_some() {
        names.push(own("skin"));
    }
    for n in &names {
        new_id_at(scene, cx, "id", n)?;
        ch.create_quietly(n);
    }
    for (slot, end, png) in files {
        let t = TextureAsset::from_png(png).map_err(|m| bad("size", m))?;
        scene.textures.insert(own(end), t);
        made.textures.insert(slot.to_owned(), own(end));
    }
    if o.occlusion.unwrap_or(true) {
        made.textures.insert("occlusion".to_owned(), own("surface"));
    }

    // Smiles and blinks go on.
    let mut weights: BTreeMap<String, f64> = BTreeMap::new();
    let mut tracks = BTreeMap::new();
    for part in parts.iter().filter(|p| !p.shapes.is_empty()) {
        for name in part.shapes.keys() {
            if let Some(w) = scene.nodes[&part.id].shapes.get(name) {
                weights.entry(name.clone()).or_insert(*w);
            }
            let track = scene.shape_tracks.get(&(part.id.clone(), name.clone()));
            if let Some(t) = track {
                tracks
                    .entry((o.id.clone(), name.clone()))
                    .or_insert(t.clone());
            }
        }
    }
    scene.meshes.insert(own("mesh"), asset);
    scene.materials.insert(own("mat"), Arc::new(made));
    let has_skin = skin.is_some();
    if let Some(s) = skin {
        scene.skins.insert(own("skin"), Arc::new(s));
    }
    // Beside the parts if they stay, so that one can be hidden without the other.
    let old = scene.nodes[&o.node].clone();
    let parent = if keep {
        old.parent.clone()
    } else {
        Some(o.node.clone())
    };
    let node = Node {
        parent: parent.clone(),
        children: Vec::new(),
        mesh: Some(own("mesh")),
        material: Some(own("mat")),
        local: if keep { old.local } else { Trs::default() },
        visible: true,
        skin: has_skin.then(|| own("skin")),
        shapes: weights,
        materials: Default::default(),
        whole: None,
        one: false,
    };
    scene.nodes.insert(o.id.clone(), Arc::new(node));
    attach(scene, &o.id, parent.as_deref());
    ch.create(&o.id);
    let glass: Vec<&str> = (parts.iter().zip(&pieces))
        .filter(|p| p.1.paint.kind == onto::Kind::Glass)
        .map(|p| p.0.id.as_str())
        .collect();
    if !glass.is_empty() {
        ch.warnings.push(format!(
            "{}: one can no longer see through {}: glass is painted with what is behind it",
            o.id,
            glass.join(", ")
        ));
    }
    let moves = |id: &&String| {
        let m = scene.nodes[*id]
            .mesh
            .as_ref()
            .and_then(|m| scene.meshes.get(m));
        m.is_some_and(|m| m.moves.is_some())
    };
    let stiff: Vec<&str> = from.iter().filter(moves).map(|s| s.as_str()).collect();
    if !stiff.is_empty() {
        ch.warnings.push(format!(
            "{}: {} stay as they are at the frame of the baking: cloth, liquids and strands in the wind do not move in a baked mesh",
            o.id,
            stiff.join(", ")
        ));
    }
    if !keep {
        drop_parts(scene, ch, &from, &o.node);
    }
    scene.shape_tracks.extend(tracks);
    if maps.missed > 0.05 {
        ch.warnings.push(format!(
            "{}: {:.0} % of the pictures found nothing to show and took on what is beside: use more triangles",
            o.id,
            maps.missed * 100.0
        ));
    }
    if after > target + target / 4 + 50 {
        ch.warnings.push(format!(
            "{}: {after} triangles, not {target}: with fewer its many small parts would fall apart",
            o.id
        ));
    }
    ch.notes.push(format!(
        "{}: {} parts of {before} triangles are one mesh of {after}, with pictures of {size} x {size}{}",
        o.id,
        from.len(),
        if has_skin {
            format!(", moved by {} joints", joints.len())
        } else {
            String::new()
        }
    ));
    Ok(())
}

/// Takes the parts away, and what only they used. Nodes that something needs stay, empty.
fn drop_parts(scene: &mut Scene, ch: &mut Changes, from: &[String], root: &str) {
    let mut unused: Vec<(Kind, String)> = Vec::new();
    for id in from {
        scene.shape_tracks.retain(|(n, _), _| n != id);
        let n = Arc::make_mut(scene.nodes.get_mut(id).expect("a part is a node"));
        let gone = [
            (Kind::Mesh, n.mesh.take()),
            (Kind::Material, n.material.take()),
            (Kind::Skin, n.skin.take()),
        ];
        n.shapes.clear();
        let named = std::mem::take(&mut n.materials).into_values();
        unused.extend(named.map(|m| (Kind::Material, m)));
        unused.extend(gone.into_iter().filter_map(|(k, id)| Some((k, id?))));
        ch.update(id);
    }
    // Each once: what several parts shared is gone after the first.
    unused.sort_by(|a, b| (a.0.name(), &a.1).cmp(&(b.0.name(), &b.1)));
    unused.dedup();
    for (kind, id) in &unused {
        let by = |n: &Arc<Node>| match kind {
            Kind::Mesh => {
                n.mesh.as_ref() == Some(id) || n.whole.as_ref().is_some_and(|w| w.mesh == *id)
            }
            Kind::Skin => n.skin.as_ref() == Some(id),
            _ => n.material.as_ref() == Some(id) || n.materials.values().any(|m| m == id),
        };
        if scene.nodes.values().any(by) {
            continue;
        }
        match kind {
            Kind::Mesh => drop(scene.meshes.remove(id)),
            Kind::Skin => drop(scene.skins.remove(id)),
            _ => {
                let gone = scene.materials.remove(id);
                scene.values.retain(|k, _| k.0 != *id);
                for t in gone.iter().flat_map(|m| m.textures.values()) {
                    let mut others = scene.materials.values();
                    if !others.any(|m| m.textures.values().any(|u| u == t))
                        && scene.textures.remove(t).is_some()
                    {
                        ch.delete(t);
                    }
                }
            }
        }
        ch.delete(id);
    }
    for id in from.iter().rev().filter(|id| *id != root) {
        let node = scene.nodes[id].clone();
        let needed = !node.children.is_empty()
            || node.whole.is_some()
            || !scene.skins_using_joint(id).is_empty()
            || !scene.constraints_naming(id).is_empty();
        if needed {
            continue;
        }
        detach(scene, id, node.parent.as_deref());
        scene.nodes.remove(id);
        scene.tracks.retain(|(n, _), _| n != id);
        for light in scene.carries(id) {
            ch.delete(light);
        }
        scene.forget(id);
        ch.delete(id);
    }
}

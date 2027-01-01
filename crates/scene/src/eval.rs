//! Evaluation: sample tracks at a time and compute world transforms and bounds without
//! mutating the authoring scene.

use crate::model::{Follower, Scene, Skin, Track, Trs};
use engine3d_geometry::Aabb;
use engine3d_protocol::{self as p, Interpolation, TrackPath};
use glam::{DMat4, DQuat, DVec3};
use std::collections::BTreeMap;

/// Largest entry of a node's world matrix that outputs accept.
const MAX_WORLD: f64 = 1e18;

/// Sample a track at `ticks` (may be fractional). Holds the first/last value outside the keys.
pub fn sample(track: &Track, ticks: f64) -> Vec<f64> {
    let keys = &track.keys;
    let i = keys.partition_point(|(t, _)| (*t as f64) <= ticks);
    if i == 0 {
        return keys[0].1.clone();
    }
    if i == keys.len() {
        return keys[keys.len() - 1].1.clone();
    }
    let (t0, v0) = &keys[i - 1];
    let (t1, v1) = &keys[i];
    let u = (ticks - *t0 as f64) / (*t1 - *t0) as f64;
    match track.interpolation {
        Interpolation::Step => v0.clone(),
        Interpolation::Linear => v0.iter().zip(v1).map(|(a, b)| a + (b - a) * u).collect(),
        Interpolation::Slerp => {
            let a = DQuat::from_slice(v0);
            let b = DQuat::from_slice(v1);
            a.slerp(b, u).normalize().to_array().to_vec()
        }
    }
}

/// Local transform of a node at `ticks`, with its tracks applied.
pub(crate) fn local_at(scene: &Scene, id: &str, rest: Trs, ticks: Option<f64>) -> Trs {
    let mut trs = rest;
    let Some(t) = ticks else { return trs };
    if scene.tracks.is_empty() {
        return trs;
    }
    for path in [
        TrackPath::Translation,
        TrackPath::Rotation,
        TrackPath::Scale,
    ] {
        if let Some(track) = scene.tracks.get(&(id.to_owned(), path)) {
            let v = sample(track, t);
            match path {
                TrackPath::Translation => trs.translation = [v[0], v[1], v[2]],
                TrackPath::Rotation => trs.rotation = [v[0], v[1], v[2], v[3]],
                _ => trs.scale = [v[0], v[1], v[2]],
            }
        }
    }
    trs
}

/// Evaluated pose of the scene at one time (or the rest pose).
#[derive(Debug, Clone)]
pub struct Pose {
    pub local: BTreeMap<String, Trs>,
    pub world: BTreeMap<String, DMat4>,
    /// The time it is for; None is the rest pose.
    pub ticks: Option<f64>,
}

impl Pose {
    /// Evaluate every node at `frame` (fractional frames allowed), or the rest pose if `None`.
    pub fn evaluate(scene: &Scene, frame: Option<f64>) -> Pose {
        let ids = scene.nodes_in_order();
        Self::evaluate_nodes(scene, frame, &ids)
    }

    /// Like [`Pose::try_evaluate_nodes`], but if the constraints cannot be met the
    /// constraints are left out (the authored pose). For tests and previews; outputs use
    /// the fallible form so a failed constraint is reported, not hidden.
    pub fn evaluate_nodes(scene: &Scene, frame: Option<f64>, ids: &[&str]) -> Pose {
        Self::try_evaluate_nodes(scene, frame, ids)
            .unwrap_or_else(|_| Self::evaluate_unconstrained(scene, frame, ids))
    }

    /// Evaluate `ids` (and what they depend on) at `frame`, applying constraints. With no
    /// constraints the cost is proportional to the nodes asked for and their depth; with
    /// constraints the whole scene is solved once (the result then has every node).
    pub fn try_evaluate_nodes(
        scene: &Scene,
        frame: Option<f64>,
        ids: &[&str],
    ) -> Result<Pose, p::ErrorInfo> {
        let pose = if scene.constraints.is_empty() {
            Self::evaluate_unconstrained(scene, frame, ids)
        } else {
            crate::constrain::solve(scene, frame.map(Scene::frame_to_ticks)).map_err(|e| {
                let mut info = e.info;
                info.frame = frame;
                info
            })?
        };
        // Nested scales can multiply past any limit on single values.
        let too_big = |m: &DMat4| {
            m.to_cols_array()
                .iter()
                .any(|v| v.is_nan() || v.abs() > MAX_WORLD)
        };
        if let Some((id, _)) = pose.world.iter().find(|(_, m)| too_big(m)) {
            let mut e = p::ErrorInfo::new(
                p::ErrorCode::InvalidValue,
                format!("node '{id}' is placed or scaled beyond {MAX_WORLD:e} m by its parents"),
            )
            .with_id(id)
            .with_hint("Check the scales of the node and its ancestors: they multiply.");
            e.frame = frame;
            return Err(e);
        }
        Ok(pose)
    }

    /// World rotation of an evaluated node. A scale track may pass through zero, where the
    /// matrix no longer holds a rotation; the rotations down the hierarchy still do.
    pub fn world_rotation(&self, scene: &Scene, id: &str) -> DQuat {
        let (_, r, _) = self.world[id].to_scale_rotation_translation();
        if r.is_finite() {
            return r;
        }
        let mut q = DQuat::IDENTITY;
        let mut cur = Some(id);
        while let Some(c) = cur {
            if let Some(l) = self.local.get(c) {
                q = DQuat::from_array(l.rotation) * q;
            }
            cur = scene.nodes.get(c).and_then(|n| n.parent.as_deref());
        }
        q.normalize()
    }

    /// The authored pose, ignoring constraints.
    pub fn evaluate_unconstrained(scene: &Scene, frame: Option<f64>, ids: &[&str]) -> Pose {
        // Skinned nodes need their joints too, and lamps what they go along with.
        let mut with_joints: Vec<&str> = ids.to_vec();
        with_joints.extend(scene.carried.values().map(String::as_str));
        for &id in ids {
            if let Some(skin) = scene.nodes.get(id).and_then(|n| n.skin.as_ref()) {
                if let Some(s) = scene.skins.get(skin) {
                    with_joints.extend(s.joints.iter().map(String::as_str));
                }
            }
        }
        let ids = &with_joints[..];
        let ticks = frame.map(Scene::frame_to_ticks);
        let mut pose = Pose {
            local: BTreeMap::new(),
            world: BTreeMap::new(),
            ticks,
        };
        let mut chain: Vec<&str> = Vec::new();
        for &id in ids {
            // Walk up to the first ancestor already evaluated, then compute downwards.
            chain.clear();
            let mut cur = Some(id);
            while let Some(c) = cur {
                if pose.world.contains_key(c) || !scene.nodes.contains_key(c) {
                    break;
                }
                chain.push(c);
                cur = scene.nodes[c].parent.as_deref();
            }
            for &c in chain.iter().rev() {
                let node = &scene.nodes[c];
                let trs = local_at(scene, c, node.local, ticks);
                let parent_world = node
                    .parent
                    .as_ref()
                    .and_then(|p| pose.world.get(p).copied())
                    .unwrap_or(DMat4::IDENTITY);
                pose.world.insert(c.to_owned(), parent_world * trs.matrix());
                pose.local.insert(c.to_owned(), trs);
            }
        }
        pose
    }

    /// Exact world bounds of one node's own mesh (deformed, if it is skinned).
    pub fn node_bounds(&self, scene: &Scene, id: &str) -> Option<Aabb> {
        if let Some(points) = self.skinned_positions(scene, id) {
            let mut b = Aabb::EMPTY;
            for p in points {
                b = b.union(&Aabb { min: p, max: p });
            }
            return Some(b);
        }
        scene.mesh_bounds(id, self.world.get(id)?, self.ticks)
    }

    /// The skin a node draws with, if it has one that matches its mesh.
    pub fn skin_of<'a>(scene: &'a Scene, id: &str) -> Option<&'a Skin> {
        let node = scene.nodes.get(id)?;
        let skin = scene.skins.get(node.skin.as_ref()?)?;
        let mesh = scene.meshes.get(node.mesh.as_ref()?)?;
        (mesh.hash == skin.mesh_hash).then_some(&**skin)
    }

    /// World-space joint matrices `joint_world * inverse_bind` of a skin at this pose.
    /// Joints that were not evaluated count as the bind pose.
    pub fn skin_matrices(&self, skin: &Skin) -> Vec<DMat4> {
        skin.joints
            .iter()
            .enumerate()
            .map(|(j, id)| match self.world.get(id) {
                Some(w) => *w * skin.inverse_bind(j),
                None => DMat4::IDENTITY,
            })
            .collect()
    }

    /// World positions of a skinned node's mesh vertices at this pose (linear blend
    /// skinning), or `None` if the node is not skinned.
    pub fn skinned_positions(&self, scene: &Scene, id: &str) -> Option<Vec<DVec3>> {
        let skin = Self::skin_of(scene, id)?;
        let mesh = &scene.meshes[scene.nodes[id].mesh.as_deref()?].mesh;
        let mats = self.skin_matrices(skin);
        let shaped = scene.shaped_points(id, self.ticks);
        Some(
            shaped
                .as_ref()
                .unwrap_or(&mesh.positions)
                .iter()
                .enumerate()
                .map(|(v, p)| {
                    let p = DVec3::from_array(*p);
                    let (j, w) = (skin.joint_indices[v], skin.weights[v]);
                    (0..4)
                        .filter(|&k| w[k] > 0.0)
                        .map(|k| mats[j[k] as usize].transform_point3(p) * w[k] as f64)
                        .sum()
                })
                .collect(),
        )
    }

    /// Union of world bounds of all effectively visible mesh nodes.
    pub fn scene_bounds(&self, scene: &Scene) -> Aabb {
        let mut b = Aabb::EMPTY;
        for id in scene.nodes.keys() {
            if scene.effectively_visible(id) {
                if let Some(nb) = self.node_bounds(scene, id) {
                    b = b.union(&nb);
                }
            }
        }
        b
    }
}

pub fn to_bounds(b: &Aabb) -> Option<p::Bounds> {
    (!b.is_empty()).then(|| p::Bounds {
        min: b.min.to_array(),
        max: b.max.to_array(),
    })
}

/// Build the `inspect` output. Unknown node IDs are reported as an error by the caller.
pub fn inspect(
    scene: &Scene,
    revision: u64,
    hash: &str,
    req: &p::InspectRequest,
) -> Result<p::InspectReport, p::ErrorInfo> {
    let mut spelled: Vec<String> = Vec::new();
    // Cameras and lights may be named too.
    let named = |id: &str| {
        let is = |name: &String| match name.strip_suffix('*') {
            Some(start) => id.starts_with(start),
            None => id == name,
        };
        req.nodes.iter().flatten().any(is)
    };
    if let Some(ids) = &req.nodes {
        let others = || scene.cameras.keys().chain(scene.lights.keys());
        let other = |name: &str| match name.strip_suffix('*') {
            Some(start) => others().any(|k| k.starts_with(start)),
            None => others().any(|k| k == name),
        };
        for name in ids {
            let some = crate::ops::meant(scene, name);
            let some = if some.is_empty() {
                vec![name.clone()]
            } else {
                some
            };
            let some = some.into_iter();
            spelled.extend(some.filter(|n| scene.nodes.contains_key(n) || !other(name)));
        }
        let mut seen = std::collections::BTreeSet::new();
        spelled.retain(|id| seen.insert(id.clone()));
        for (i, id) in ids.iter().enumerate() {
            let some = crate::ops::meant(scene, id);
            if !some.iter().any(|n| scene.nodes.contains_key(n)) && !other(id) {
                let mut e =
                    p::ErrorInfo::new(p::ErrorCode::UnknownNode, format!("no node named '{id}'"))
                        .with_path(format!("/nodes/{i}"))
                        .with_id(id);
                e.candidates = crate::ops::suggest(id, scene.ids_of(crate::model::Kind::Node));
                return Err(e);
            }
        }
    }
    let heights = match &req.heights {
        Some(h) => crate::ops::heights(scene, req.frame, h)?,
        None => Vec::new(),
    };
    let only = req.heights.as_ref().map(|_| Vec::new());
    let wanted = req.nodes.as_ref().map(|_| &spelled).or(only.as_ref());
    let ids: Vec<&str> = match wanted {
        Some(ids) => ids.iter().map(String::as_str).collect(),
        None => scene.nodes_in_order(),
    };
    let pose =
        Pose::try_evaluate_nodes(scene, req.frame.map(|f| f as f64), &ids).map_err(|mut e| {
            if req.frame.is_some() {
                e.path = Some("/frame".into());
            }
            e
        })?;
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
    let views = if crate::constrain::has_views(scene) {
        crate::constrain::solve_views(scene, &pose).map_err(|e| {
            let mut info = e.info;
            info.frame = req.frame.map(|f| f as f64);
            if req.frame.is_some() {
                info.path = Some("/frame".into());
            }
            info
        })?
    } else {
        crate::constrain::Views::default()
    };
    let solved = views.apply(scene);
    let mut total = Aabb::EMPTY;
    let mut nodes = Vec::with_capacity(ids.len());
    for id in ids {
        let node = &scene.nodes[id];
        let world = pose.world[id];
        let (s, _, t) = world.to_scale_rotation_translation();
        let r = pose.world_rotation(scene, id);
        let bounds = pose.node_bounds(scene, id);
        let visible = scene.effectively_visible(id);
        if let (Some(b), true) = (bounds, visible) {
            total = total.union(&b);
        }
        let topology = node
            .mesh
            .as_ref()
            .and_then(|m| scene.meshes.get(m))
            .map(|m| p::Topology {
                vertices: m.topology.vertices,
                faces: m.topology.faces,
                triangles: m.topology.triangles,
                closed_manifold: m.topology.closed_manifold,
                boundary_edges: m.topology.boundary_edges,
                genus: m.topology.genus,
                volume: m.volume,
                tags: m.tags.clone(),
                moves: m.moves.as_ref().and_then(|v| {
                    let frame = |k: &(i64, _)| k.0 / crate::model::TICKS_PER_FRAME;
                    Some([frame(v.keys.first()?), frame(v.keys.last()?)])
                }),
                shapes: m.shapes.iter().flat_map(|s| s.keys().cloned()).collect(),
            });
        nodes.push(p::NodeReport {
            id: id.to_owned(),
            parent: node.parent.clone(),
            children: node.children.clone(),
            mesh: node.mesh.clone(),
            material: node.material.clone(),
            materials: node.materials.clone(),
            skin: node.skin.clone(),
            visible,
            shapes: scene
                .shape_weights(id, pose.ticks)
                .into_iter()
                .map(|(name, w)| (name.to_owned(), clean(w)))
                .collect(),
            world_translation: clean3(t),
            // One sign per rotation (W >= 0), so equal rotations read equally.
            world_rotation: clean4((if r.w < 0.0 { -r } else { r }).to_array()),
            world_scale: clean3(s),
            world_bounds: bounds.as_ref().and_then(to_bounds),
            topology,
            base_translation: driven
                .contains(id)
                .then(|| node.local.translation.map(clean)),
            local_translation: driven
                .contains(id)
                .then(|| pose.local[id].translation.map(clean)),
            base_rotation: turned.contains(id).then(|| node.local.rotation.map(clean)),
            local_rotation: turned
                .contains(id)
                .then(|| pose.local[id].rotation.map(clean)),
        });
    }
    let mut values: BTreeMap<String, BTreeMap<String, Vec<f64>>> = BTreeMap::new();
    let ticks = req
        .frame
        .map(|f| f as f64 * crate::model::TICKS_PER_FRAME as f64);
    if let Some(ticks) = ticks.filter(|_| wanted.is_none()) {
        for ((id, name), track) in &scene.values {
            let now = sample(track, ticks).into_iter().map(clean).collect();
            let own = values.entry(id.clone()).or_default();
            own.insert(name.clone(), now);
        }
    }
    Ok(p::InspectReport {
        heights,
        values,
        revision,
        scene_hash: hash.to_owned(),
        frame: req.frame,
        counts: p::SceneCounts {
            nodes: scene.nodes.len(),
            meshes: scene.meshes.len(),
            materials: scene.materials.len(),
            lights: scene.lights.len(),
            cameras: scene.cameras.len(),
            tracks: scene.tracks.len() + scene.shape_tracks.len(),
            skins: scene.skins.len(),
            volumes: scene.volumes.len(),
            triangles: (scene.nodes.iter())
                .filter(|(id, _)| scene.effectively_visible(id))
                .filter_map(|(_, n)| scene.meshes.get(n.mesh.as_ref()?))
                .map(|m| m.topology.triangles)
                .sum(),
        },
        nodes,
        world_bounds: to_bounds(&total),
        cameras: {
            solved
                .cameras
                .iter()
                .filter(|(id, _)| wanted.is_none() || named(id))
                .map(|(id, c)| {
                    let driven = scene
                        .constraints
                        .values()
                        .any(|k| k.on == Follower::Camera && k.node == *id);
                    let base = scene
                        .cameras
                        .get(id)
                        .filter(|_| driven)
                        .map(|b| p::CameraBase {
                            eye: clean3(DVec3::from_array(b.eye)),
                            target: clean3(DVec3::from_array(b.target)),
                            up: clean3(DVec3::from_array(b.up)),
                        });
                    p::CameraReport {
                        id: id.clone(),
                        eye: clean3(DVec3::from_array(c.eye)),
                        target: clean3(DVec3::from_array(c.target)),
                        up: clean3(solved_up(c)),
                        vertical_fov_deg: c.vertical_fov_deg,
                        ortho_height: c.ortho_height,
                        shift: (c.shifted() != [0.0; 2]).then(|| c.shifted()),
                        base,
                    }
                })
                .collect()
        },
        lights: {
            let some = solved.lights.iter();
            some.filter(|(id, _)| wanted.is_none() || named(id))
                .map(|(id, l)| light_report(id, l, scene.carried.get(id)))
                .collect()
        },
        volumes: scene
            .volumes
            .iter()
            .filter(|_| wanted.is_none())
            .map(|(id, v)| p::VolumeReport {
                id: id.clone(),
                bounds: v.bounds(req.frame).map(|(min, max)| p::Bounds {
                    min: clean3(DVec3::from_array(min)),
                    max: clean3(DVec3::from_array(max)),
                }),
                frames: match v.frames[..] {
                    [ref a, .., ref b] => Some([a.frame, b.frame]),
                    _ => None,
                },
                fire: v.burns(),
            })
            .collect(),
        render: scene
            .render
            .as_deref()
            .filter(|_| wanted.is_none())
            .cloned(),
        constraints: scene
            .constraints
            .iter()
            .filter(|(_, c)| match wanted {
                None => true,
                Some(ids) => ids.iter().any(|n| c.names(n)),
            })
            .map(|(id, c)| {
                let (err, gap, rad) = if c.on_node() {
                    crate::constrain::measure(scene, &pose, c)
                } else {
                    let (e, r) = crate::constrain::measure_view(scene, &pose, &views, c);
                    (e, None, r)
                };
                p::ConstraintReport {
                    op: crate::constrain::to_op(id, c),
                    writes: c.writes_str(),
                    satisfied: err <= crate::constrain::EPS
                        && rad.is_none_or(|r| r <= crate::constrain::EPS_RAD),
                    error_m: clean(err),
                    gap_m: gap.map(clean),
                    error_rad: rad.map(clean),
                }
            })
            .collect(),
    })
}

fn light_report(id: &str, l: &crate::model::Light, parent: Option<&String>) -> p::LightReport {
    use crate::model::Light;
    let (kind, position, direction) = match l {
        Light::Directional { direction, .. } => ("directional", None, Some(*direction)),
        Light::Area {
            position,
            direction,
            ..
        } => ("area", Some(*position), Some(*direction)),
        Light::Point { position, turn, .. } => (
            "point",
            Some(*position),
            turn.map(|q| (glam::DQuat::from_array(q) * glam::DVec3::NEG_Y).to_array()),
        ),
        Light::Spot {
            position,
            direction,
            ..
        } => ("spot", Some(*position), Some(*direction)),
    };
    p::LightReport {
        id: id.to_owned(),
        kind: kind.to_owned(),
        position: position.map(|v| v.map(clean)),
        direction: direction.map(|v| v.map(clean)),
        size: match l {
            Light::Area { size, .. } => Some(*size),
            _ => None,
        },
        parent: parent.cloned(),
    }
}

/// Round away float noise below 1e-12 so reports stay readable (`0` instead of `1e-17`).
fn clean(v: f64) -> f64 {
    if v.abs() < 1e-12 {
        0.0
    } else {
        v
    }
}

/// The camera's true up: `up` made perpendicular to the view direction.
fn solved_up(c: &crate::model::Camera) -> DVec3 {
    let back = (DVec3::from_array(c.eye) - DVec3::from_array(c.target)).normalize_or_zero();
    let right = DVec3::from_array(c.up).cross(back).normalize_or_zero();
    let up = back.cross(right);
    if up.length_squared() > 0.5 {
        up
    } else {
        DVec3::from_array(c.up)
    }
}

fn clean3(v: DVec3) -> [f64; 3] {
    v.to_array().map(clean)
}

fn clean4(v: [f64; 4]) -> [f64; 4] {
    v.map(clean)
}

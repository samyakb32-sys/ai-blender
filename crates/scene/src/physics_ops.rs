//! Falling and colliding bodies and cloth, on `engine3d-physics`.

use super::super::{finite, finite3, new_id, require, Changes, Ctx};
use super::{in_range, positive, soft_ops, OUT_OF_RANGE};
use crate::eval::Pose;
use crate::model::{Kind, MeshAsset, Moves, Node, Scene, Track, TICKS_PER_FRAME};
use engine3d_geometry::{triangulate_polygon, Face, Mesh};
use engine3d_physics::{
    run, Body, Cloth, Drive, Form, Give, Joint, JointKind, Motion, Outcome, Part, Place, Torn,
    World,
};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, Interpolation, TrackPath};
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

#[path = "glue_ops.rs"]
mod glue_ops;
#[path = "limp_ops.rs"]
mod limp_ops;

const MAX_BODIES: usize = 1000;
const MAX_FRAMES: i64 = 3000;
/// Falling bodies times frames.
const MAX_WORK: i64 = 200_000;
/// Most points times frames kept of a cloth in motion.
const MAX_CLOTH_FRAMES: i64 = 5_000_000;
const MAX_CLOTH: usize = 5000;
/// Most triangles all obstacles have together.
const MAX_OBSTACLE_TRIANGLES: usize = 2_000_000;

pub(super) fn invalid(cx: &Ctx, field: &str, id: &str, message: impl Into<String>) -> ErrorInfo {
    cx.err(ErrorCode::InvalidValue, field, message).with_id(id)
}

pub(super) fn ranged(cx: &Ctx, field: &str, v: f64, most: f64, id: &str) -> Result<f64, ErrorInfo> {
    if (0.0..=most).contains(&finite(cx, field, v)?) {
        return Ok(v);
    }
    let m = format!("must be 0 to {most}, got {v}");
    Err(invalid(cx, field, id, m))
}

pub(super) fn vector(cx: &Ctx, field: &str, v: [f64; 3], most: f64) -> Result<DVec3, ErrorInfo> {
    let v = DVec3::from_array(finite3(cx, field, v)?);
    if v.length() > most {
        let m = format!("is longer than {most}");
        return Err(cx.err(ErrorCode::InvalidValue, field, m));
    }
    Ok(v)
}

/// The node and all below it.
pub(in crate::ops) fn subtree(scene: &Scene, id: &str) -> Vec<String> {
    let mut all = vec![id.to_owned()];
    let mut k = 0;
    while k < all.len() {
        if let Some(n) = scene.nodes.get(&all[k]) {
            all.extend(n.children.iter().cloned());
        }
        k += 1;
    }
    all
}

pub(super) fn triangles(mesh: &Mesh) -> Vec<[u32; 3]> {
    let mut out = Vec::with_capacity(mesh.triangle_count());
    for i in 0..mesh.faces.len() {
        out.extend(cut_up(mesh, i));
    }
    out
}

/// The triangles of a face.
fn cut_up(mesh: &Mesh, face: usize) -> Vec<[u32; 3]> {
    let f = &mesh.faces[face];
    if let [a, b, c] = f.indices[..] {
        return vec![[a, b, c]];
    }
    let at = |i: &u32| DVec3::from_array(mesh.positions[*i as usize]);
    let points: Vec<DVec3> = f.indices.iter().map(at).collect();
    let cut = triangulate_polygon(&points, mesh.face_normal(face));
    let of = |t: &[u32; 3]| t.map(|k| f.indices[k as usize]);
    cut.iter().map(of).collect()
}

/// Position, turn and stretch of a matrix; None if it is skewed or mirrored by more than one
/// axis can say.
pub(super) fn taken_apart(m: &DMat4) -> Option<(Place, DVec3)> {
    let (scale, turn, at) = m.to_scale_rotation_translation();
    if !turn.is_finite() || scale.min_element().abs().min(scale.max_element().abs()) == 0.0 {
        return None;
    }
    let turn = turn.normalize();
    let back = DMat3::from_quat(turn) * DMat3::from_diagonal(scale);
    let off = (back - DMat3::from_mat4(*m)).to_cols_array();
    let near = 1e-6 * scale.abs().max_element();
    let ok = off.iter().all(|v| v.abs() <= near);
    ok.then_some((Place { at, turn }, scale))
}

fn rigid(p: &Place) -> DMat4 {
    DMat4::from_rotation_translation(p.turn, p.at)
}

/// Meshes as parts of bodies, each shape made once.
#[derive(Default)]
pub(super) struct Parts {
    cut: HashMap<String, Arc<Vec<[u32; 3]>>>,
    placed: HashMap<(String, [i64; 12]), Arc<Vec<DVec3>>>,
}

impl Parts {
    fn part(&mut self, scene: &Scene, mesh: &str, local: DMat4, form: Form) -> Part {
        let m = &scene.meshes[mesh].mesh;
        let cut = self.cut.entry(mesh.to_owned());
        let triangles = cut.or_insert_with(|| Arc::new(triangles(m))).clone();
        // Copies that differ by rounding only share their shape.
        let c = local.to_cols_array();
        let unit = c[..12].iter().fold(1e-30f64, |a, v| a.max(v.abs())) * 1e-10;
        let key = [0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14].map(|i| (c[i] / unit).round() as i64);
        let points = self
            .placed
            .entry((mesh.to_owned(), key))
            .or_insert_with(|| {
                let at = |p: &[f64; 3]| local.transform_point3(DVec3::from_array(*p));
                Arc::new(m.positions.iter().map(at).collect())
            })
            .clone();
        // A mirrored mesh is inside out.
        let triangles = if local.determinant() < 0.0 {
            Arc::new(triangles.iter().map(|t| [t[0], t[2], t[1]]).collect())
        } else {
            triangles
        };
        Part {
            points,
            triangles,
            form,
        }
    }
}

/// Poses at every frame, or one for all where nothing moves.
pub(super) struct Poses(pub(super) Vec<Pose>);

impl Poses {
    pub(super) fn at(&self, i: usize) -> &Pose {
        &self.0[i.min(self.0.len() - 1)]
    }
    pub(super) fn places(&self, id: &str) -> Option<(Vec<Place>, DVec3)> {
        let mut out = Vec::with_capacity(self.0.len());
        let (_, scale) = taken_apart(&self.0[0].world[id])?;
        for p in &self.0 {
            // A size that changes is left out: the shape is the one at the start.
            out.push(taken_apart(&p.world[id])?.0);
        }
        Some((out, scale))
    }
}

pub(super) fn poses(
    scene: &Scene,
    cx: &Ctx,
    frames: Option<(i64, i64)>,
    ids: &[&str],
) -> Result<Poses, ErrorInfo> {
    // What bends is where its joints are.
    let mut ids = ids.to_vec();
    let skins: BTreeSet<&str> = ids
        .iter()
        .filter_map(|id| scene.nodes.get(*id)?.skin.as_deref())
        .collect();
    for s in skins {
        ids.extend(scene.skins[s].joints.iter().map(String::as_str));
    }
    let ids = &ids[..];
    let at = |f: Option<f64>| {
        Pose::try_evaluate_nodes(scene, f, ids).map_err(|mut e| {
            e.path = Some(format!("/ops/{}", cx.index));
            e.op_index = Some(cx.index);
            e
        })
    };
    let Some((from, to)) = frames else {
        return Ok(Poses(vec![at(None)?]));
    };
    let to = if scene.tracks.is_empty() && scene.shape_tracks.is_empty() {
        from
    } else {
        to
    };
    let all: Result<Vec<Pose>, _> = (from..=to).map(|f| at(Some(f as f64))).collect();
    Ok(Poses(all?))
}

/// Nodes whose place follows from that of `moved` through constraints.
fn followers(scene: &Scene, moved: &BTreeSet<String>) -> BTreeSet<String> {
    let mut all = moved.clone();
    loop {
        let before = all.len();
        for c in scene.constraints.values().filter(|c| c.on_node()) {
            if all.contains(c.target()) {
                for f in c.followers() {
                    all.extend(subtree(scene, f));
                }
            }
        }
        if all.len() == before {
            return all.difference(moved).cloned().collect();
        }
    }
}

pub(super) struct Obstacles {
    pub(super) bodies: Vec<Body>,
    /// The body each node belongs to.
    of: HashMap<String, usize>,
    lowest: f64,
}

pub(super) struct Around<'a> {
    pub(super) field: &'static str,
    pub(super) only: Option<&'a [String]>,
    /// Nodes that are not in the way of themselves.
    pub(super) moved: &'a BTreeSet<String>,
    pub(super) friction: f64,
    pub(super) bounce: f64,
}

/// Nodes that may be in the way, checked.
pub(super) fn in_the_way(
    scene: &Scene,
    cx: &Ctx,
    a: &Around,
    ch: &mut Changes,
) -> Result<Vec<String>, ErrorInfo> {
    let follow = followers(scene, a.moved);
    let mut picked = Vec::new();
    match a.only {
        Some(list) => {
            let mut seen = BTreeSet::new();
            for (i, id) in list.iter().enumerate() {
                let field = format!("{}/{i}", a.field);
                require(scene, cx, &field, id, Kind::Node)?;
                if a.moved.contains(id) {
                    let m = format!("node '{id}' is itself simulated here");
                    return Err(invalid(cx, &field, id, m));
                }
                for n in subtree(scene, id) {
                    if seen.insert(n.clone()) && !a.moved.contains(&n) {
                        picked.push(n);
                    }
                }
            }
        }
        None => {
            let all = scene.nodes_in_order().into_iter();
            let all = all.filter(|id| !a.moved.contains(*id) && scene.effectively_visible(id));
            picked.extend(all.map(str::to_owned));
        }
    }
    picked.retain(|id| {
        let n = &scene.nodes[id];
        if n.mesh.is_none() {
            return false;
        }
        let why = if n
            .mesh
            .as_ref()
            .is_some_and(|m| scene.meshes[m].moves.is_some())
        {
            "changes its shape"
        } else if follow.contains(id) {
            "is placed by a constraint on something simulated here"
        } else {
            return true;
        };
        ch.warnings
            .push(format!("node '{id}' {why}, so it is not in the way"));
        false
    });
    let total: usize = picked
        .iter()
        .filter(|id| !strands(scene, id))
        .map(|id| {
            scene.meshes[scene.nodes[id].mesh.as_deref().unwrap_or_default()]
                .mesh
                .triangle_count()
        })
        .sum();
    if total > MAX_OBSTACLE_TRIANGLES {
        let m = format!("the obstacles have {total} triangles, at most {MAX_OBSTACLE_TRIANGLES}");
        return Err(cx
            .err(ErrorCode::InvalidValue, a.field, m)
            .with_hint("Name only the nodes that matter."));
    }
    Ok(picked)
}

/// The part of a skinned mesh that goes with one joint: its points in the joint's own space.
type Limb = (String, Vec<DVec3>);

/// Whether a skinned node is strands of hair: no solid, though one may lie on them.
pub(super) fn strands(scene: &Scene, id: &str) -> bool {
    let node = &scene.nodes[id];
    let first = node.mesh.as_ref();
    let first = first.and_then(|m| scene.meshes[m].mesh.faces.first());
    node.skin.is_some() && first.is_some_and(|f| f.tag.as_deref() == Some("hair"))
}

/// A skinned node as a few solid pieces, one for each joint. Points that two joints share go
/// with both, so that the pieces overlap where the body bends.
fn limbs(scene: &Scene, id: &str) -> Vec<Limb> {
    /// From this share on a point goes with a joint.
    const SHARE: f32 = 0.3;
    let node = &scene.nodes[id];
    let (Some(mesh), Some(skin)) = (&node.mesh, &node.skin) else {
        return Vec::new();
    };
    let (mesh, skin) = (&scene.meshes[mesh].mesh, &scene.skins[skin]);
    let mut of: Vec<Vec<DVec3>> = vec![Vec::new(); skin.joints.len()];
    let binds = skin.inverse_bind.iter().map(DMat4::from_cols_array);
    let binds: Vec<DMat4> = binds.collect();
    let spots = mesh.positions.iter();
    for ((at, slots), shares) in spots.zip(&*skin.joint_indices).zip(&*skin.weights) {
        for k in (0..4).filter(|k| shares[*k] >= SHARE) {
            let j = usize::from(slots[k]);
            of[j].push(binds[j].transform_point3(DVec3::from_array(*at)));
        }
    }
    let of = skin.joints.iter().cloned().zip(of);
    of.filter(|(_, points)| points.len() >= 4).collect()
}

/// The points of a skinned mesh in the world, as its joints stand.
pub(super) fn skinned(scene: &Scene, id: &str, pose: &Pose) -> Vec<DVec3> {
    let node = &scene.nodes[id];
    let (Some(mesh), Some(skin)) = (&node.mesh, &node.skin) else {
        return Vec::new();
    };
    let (mesh, skin) = (&scene.meshes[mesh].mesh, &scene.skins[skin]);
    let binds = skin.joints.iter().zip(&skin.inverse_bind);
    let ways: Vec<DMat4> = binds
        .map(|(j, b)| pose.world[j] * DMat4::from_cols_array(b))
        .collect();
    let spots = mesh.positions.iter();
    spots
        .zip(&*skin.joint_indices)
        .zip(&*skin.weights)
        .map(|((at, slots), shares)| {
            let at = DVec3::from_array(*at);
            (0..4)
                .filter(|k| shares[*k] > 0.0)
                .map(|k| ways[usize::from(slots[k])].transform_point3(at) * f64::from(shares[k]))
                .sum()
        })
        .collect()
}

impl Obstacles {
    fn add_limb(&mut self, a: &Around, id: &str, (joint, points): Limb, poses: &Poses) {
        // Skewed joints are left out.
        let Some((places, scale)) = poses.places(&joint) else {
            return;
        };
        let points: Vec<DVec3> = points.into_iter().map(|p| p * scale).collect();
        for p in &points {
            self.lowest = self.lowest.min((places[0].at + places[0].turn * *p).y);
        }
        self.of.entry(id.to_owned()).or_insert(self.bodies.len());
        let still = places.windows(2).all(|p| p[0] == p[1]);
        self.bodies.push(Body {
            parts: vec![Part {
                points: Arc::new(points),
                triangles: Arc::new(vec![[0, 1, 2]]),
                form: Form::Hull,
            }],
            motion: if still {
                Motion::Still(places[0])
            } else {
                Motion::Led(places)
            },
            friction: a.friction,
            bounce: a.bounce,
            density: 0.0,
            mass: None,
        });
    }
}

pub(super) fn obstacles(
    scene: &Scene,
    a: &Around,
    ids: &[String],
    poses: &Poses,
    parts: &mut Parts,
) -> Obstacles {
    let mut out = Obstacles {
        bodies: Vec::new(),
        of: HashMap::new(),
        lowest: f64::INFINITY,
    };
    for id in ids {
        if scene.nodes[id].skin.is_some() {
            for limb in limbs(scene, id) {
                out.add_limb(a, id, limb, poses);
            }
            continue;
        }
        let mesh = scene.nodes[id].mesh.as_deref().unwrap_or_default();
        let world = poses.at(0).world[id];
        let (places, local) = match poses.places(id) {
            Some((places, scale)) => (places, DMat4::from_scale(scale)),
            // Skewed: as it stands at the start.
            None => (
                vec![Place {
                    at: DVec3::ZERO,
                    turn: DQuat::IDENTITY,
                }],
                world,
            ),
        };
        let b = scene.meshes[mesh].mesh.transformed_bounds(&world);
        if b.is_empty() {
            continue;
        }
        out.lowest = out.lowest.min(b.min.y);
        let still = places.windows(2).all(|p| p[0] == p[1]);
        out.of.insert(id.clone(), out.bodies.len());
        out.bodies.push(Body {
            parts: vec![parts.part(scene, mesh, local, Form::Auto)],
            motion: if still {
                Motion::Still(places[0])
            } else {
                Motion::Led(places)
            },
            friction: a.friction,
            bounce: a.bounce,
            density: 0.0,
            mass: None,
        });
    }
    out
}

pub(super) fn floor(
    cx: &Ctx,
    asked: Option<p::PhysicsFloor>,
    lowest: f64,
) -> Result<Option<f64>, ErrorInfo> {
    Ok(match asked {
        Some(p::PhysicsFloor::On(false)) => None,
        Some(p::PhysicsFloor::On(true)) => Some(0.0),
        Some(p::PhysicsFloor::At(y)) => Some(finite(cx, "floor", y)?),
        None => Some(if lowest.is_finite() {
            lowest.min(0.0)
        } else {
            0.0
        }),
    })
}

pub(super) fn gravity(cx: &Ctx, asked: Option<[f64; 3]>) -> Result<DVec3, ErrorInfo> {
    vector(cx, "gravity", asked.unwrap_or([0.0, -9.81, 0.0]), 1000.0)
}

pub(super) fn frames_per_second(scene: &Scene) -> f64 {
    f64::from(scene.fps.0) / f64::from(scene.fps.1.max(1))
}

/// Settings of each falling node, with `brick*` spelled out.
pub(super) fn falling(
    scene: &Scene,
    cx: &Ctx,
    list: &[p::FallingNode],
    named: &str,
) -> Result<Vec<(String, String, p::BodySettings)>, ErrorInfo> {
    let mut out: BTreeMap<String, (bool, usize, String, p::BodySettings)> = BTreeMap::new();
    for (i, n) in list.iter().enumerate() {
        let (field, s) = match n {
            p::FallingNode::Id(id) => (
                format!("{named}/{i}"),
                p::BodySettings {
                    node: id.clone(),
                    mass: None,
                    density: None,
                    friction: None,
                    bounce: None,
                    velocity: None,
                    spin_deg: None,
                    shape: None,
                    release: None,
                    strength: None,
                    anchored: None,
                    soft: None,
                    firmness: None,
                    pin_side: None,
                    detail: None,
                },
            ),
            p::FallingNode::Settings(s) => (format!("{named}/{i}/node"), s.clone()),
        };
        let start = s.node.strip_suffix('*');
        let start = start.filter(|_| !scene.nodes.contains_key(&s.node));
        let Some(start) = start else {
            require(scene, cx, &field, &s.node, Kind::Node)?;
            // What is held together until it breaks is what lies below the node.
            let pieces = pieces_of(scene, &s.node);
            if s.strength.is_some() && !pieces.is_empty() {
                for id in pieces {
                    out.insert(id, (true, i, field.clone(), s.clone()));
                }
                continue;
            }
            let was = out.insert(s.node.clone(), (true, i, field.clone(), s.clone()));
            if was.is_some_and(|w| w.0) {
                let m = format!("node '{}' is listed twice", s.node);
                return Err(invalid(cx, &field, &s.node, m));
            }
            continue;
        };
        let mut any = false;
        for id in scene.nodes.keys().filter(|id| id.starts_with(start)) {
            // Groups are not things: what is in them is matched by its own name.
            if !subtree(scene, id)
                .iter()
                .any(|n| scene.nodes[n].mesh.is_some())
            {
                continue;
            }
            any = true;
            // Parts of another that matches go with it.
            let mut up = scene.nodes[id].parent.as_ref();
            while let Some(p) = up.filter(|p| !p.starts_with(start)) {
                up = scene.nodes[p].parent.as_ref();
            }
            if up.is_some() {
                continue;
            }
            // One named by itself keeps its own settings.
            if !out.get(id).is_some_and(|w| w.0) {
                out.insert(id.clone(), (false, i, field.clone(), s.clone()));
            }
        }
        if !any {
            let m = format!("no node with a mesh has an ID that starts with '{start}'");
            return Err(cx.err(ErrorCode::UnknownNode, &field, m).with_id(&s.node));
        }
    }
    Ok(out
        .into_iter()
        .map(|(id, (_, _, field, s))| (id, field, s))
        .collect())
}

/// Nodes below one that has no mesh of its own.
fn pieces_of(scene: &Scene, id: &str) -> Vec<String> {
    let n = &scene.nodes[id];
    if n.mesh.is_some() {
        return Vec::new();
    }
    let solid = |id: &&String| {
        let below = subtree(scene, id);
        below.iter().any(|n| scene.nodes[n].mesh.is_some())
    };
    n.children.iter().filter(solid).cloned().collect()
}

/// A falling node: its ID, where it is named, and its settings.
pub(super) type Named = (String, String, p::BodySettings);

/// None of them soft or limp: those do not float yet.
pub(super) fn soft_free(scene: &Scene, cx: &Ctx, list: &[Named]) -> Result<(), ErrorInfo> {
    for (id, field, s) in list {
        if limp_ops::bends(scene, id) {
            let m = format!("'{id}' bends with its joints; what floats is of one piece");
            return Err(invalid(cx, field, id, m));
        }
        let base = field.trim_end_matches("/node");
        let at = |f: &str| format!("{base}/{f}");
        for (field, given) in [
            ("soft", s.soft.is_some()),
            ("strength", s.strength.is_some()),
            ("anchored", s.anchored.is_some()),
        ] {
            if given {
                let m = format!("things that float are hard and whole: leave {field} out");
                return Err(invalid(cx, &at(field), id, m));
            }
        }
        soft_ops::check(cx, &at, s, false)?;
    }
    Ok(())
}

/// Not too many.
pub(super) fn count(cx: &Ctx, field: &str, n: usize, least: usize) -> Result<(), ErrorInfo> {
    if (least..=MAX_BODIES).contains(&n) {
        return Ok(());
    }
    let m = format!("{least} to {MAX_BODIES} nodes can fall at once, got {n}");
    Err(cx.err(ErrorCode::InvalidValue, field, m))
}

/// Checks that each can fall. Gives the number of the falling node each node belongs to.
pub(super) fn can_fall(
    scene: &Scene,
    cx: &Ctx,
    bodies: &[Named],
    settle: bool,
) -> Result<HashMap<String, usize>, ErrorInfo> {
    // Whom each falling node carries along.
    let mut carried: HashMap<String, usize> = HashMap::new();
    for (i, (id, field, _)) in bodies.iter().enumerate() {
        for n in subtree(scene, id) {
            if let Some(j) = carried.insert(n.clone(), i) {
                let (a, b) = (&bodies[j].0, id);
                let m = format!("'{a}' and '{b}' both fall, but one belongs to the other");
                return Err(invalid(cx, field, id, m)
                    .with_hint("List only the parent: its children move with it."));
            }
            if scene.nodes[&n].skin.is_some() && !limp_ops::bends(scene, id) {
                let m = format!("node '{n}' bends with its joints; it cannot fall as one piece");
                return Err(invalid(cx, field, &n, m));
            }
        }
    }
    let moved: BTreeSet<String> = carried.keys().cloned().collect();
    let follow = followers(scene, &moved);
    for (id, field, _) in bodies {
        let driven = scene
            .constraints
            .iter()
            .find(|(_, c)| c.on_node() && c.followers().iter().any(|f| f == id));
        if let Some((cid, _)) = driven {
            let m = format!("node '{id}' is placed by the constraint '{cid}', so it cannot fall");
            return Err(invalid(cx, field, id, m)
                .with_hint("Delete the constraint, and place the node where it should start."));
        }
        let parent = scene.nodes[id].parent.as_ref();
        if parent.is_some_and(|p| follow.contains(p)) {
            let m =
                format!("the parent of '{id}' is placed by a constraint on something that falls");
            return Err(invalid(cx, field, id, m));
        }
        let keyed = |path| scene.tracks.contains_key(&(id.clone(), path));
        if settle && (keyed(TrackPath::Translation) || keyed(TrackPath::Rotation)) {
            let m = format!("node '{id}' has keyframes, which would hide the place it settles in");
            return Err(invalid(cx, field, id, m)
                .with_hint("Delete them with track.delete, or use result \"animate\"."));
        }
    }
    Ok(carried)
}

/// Parts of a body as a single one: the skin of a piece and its broken faces.
fn as_one(parts: &[Part]) -> Part {
    let (mut points, mut triangles) = (Vec::new(), Vec::new());
    for p in parts {
        let first = points.len() as u32;
        points.extend_from_slice(&p.points);
        triangles.extend(p.triangles.iter().map(|t| t.map(|i| i + first)));
    }
    Part {
        points: Arc::new(points),
        triangles: Arc::new(triangles),
        form: parts[0].form,
    }
}

/// Falling nodes as rigid bodies, how each is scaled, and the lowest point of all.
pub(super) fn rigid_bodies(
    scene: &Scene,
    cx: &Ctx,
    bodies: &[Named],
    poses: &Poses,
    parts: &mut Parts,
    (from, to): (i64, i64),
    (friction, bounce): (f64, f64),
) -> Result<(Vec<Body>, Vec<DVec3>, f64), ErrorInfo> {
    let mut all: Vec<Body> = Vec::with_capacity(bodies.len());
    let mut scales = Vec::with_capacity(bodies.len());
    let mut lowest = f64::INFINITY;
    for (id, field, s) in bodies {
        let base = field.trim_end_matches("/node");
        let at = |f: &str| format!("{base}/{f}");
        let Some((places, scale)) = poses.places(id) else {
            let m = format!("node '{id}' is skewed or flattened by its scale and its parents'");
            return Err(invalid(cx, field, id, m)
                .with_hint("Give its parents the same scale along all axes."));
        };
        if let Some(parent) = &scene.nodes[id].parent {
            let even = |p: &Pose| {
                let (s, ..) = p.world[parent].to_scale_rotation_translation();
                s.min_element() > 0.0 && s.max_element() - s.min_element() < 1e-6 * s.max_element()
            };
            if !poses.0.iter().all(even) {
                let m = format!("'{parent}', the parent of '{id}', is stretched or mirrored");
                return Err(invalid(cx, field, id, m)
                    .with_hint("Give its parents the same positive scale along all axes."));
            }
        }
        // Pieces lie on their own side of each crack, and so do their hulls.
        let of = scene.nodes[id].parent.as_ref();
        let piece = of.is_some_and(|p| scene.nodes[p].whole.is_some());
        let form = match s.shape.unwrap_or(p::CollisionShape::Auto) {
            p::CollisionShape::Auto if piece => Form::Hull,
            p::CollisionShape::Auto => Form::Auto,
            p::CollisionShape::Box => Form::Box,
            p::CollisionShape::Sphere => Form::Sphere,
            p::CollisionShape::Hull => Form::Hull,
        };
        let back = rigid(&places[0]).inverse();
        let mut own = Vec::new();
        for n in subtree(scene, id) {
            let Some(mesh) = scene.nodes[&n].mesh.as_deref() else {
                continue;
            };
            // Its own node's shape is free of rounding, so that copies share it.
            let local = if n == *id {
                DMat4::from_scale(scale)
            } else {
                back * poses.at(0).world[&n]
            };
            let world = poses.at(0).world[&n];
            let b = scene.meshes[mesh].mesh.transformed_bounds(&world);
            if !b.is_empty() {
                lowest = lowest.min(b.min.y);
                own.push(parts.part(scene, mesh, local, form));
            }
        }
        if (piece || s.strength.is_some()) && own.len() > 1 {
            own = vec![as_one(&own)];
        }
        if own.is_empty() {
            let m = format!("node '{id}' has no mesh, so nothing to fall");
            return Err(invalid(cx, field, id, m));
        }
        let release = s.release.unwrap_or(from);
        if !(from..=to).contains(&release) {
            let m = format!("release must be a frame from {from} to {to}, got {release}");
            return Err(invalid(cx, &at("release"), id, m));
        }
        let held = (0..=(release - from) as usize)
            .map(|k| places[k.min(places.len() - 1)])
            .collect();
        let zero = [0.0; 3];
        let spin = vector(cx, &at("spin_deg"), s.spin_deg.unwrap_or(zero), 36_000.0)?;
        let mass = s.mass.map(|m| positive(cx, &at("mass"), m, id));
        all.push(Body {
            parts: own,
            motion: Motion::Free {
                held,
                velocity: vector(cx, &at("velocity"), s.velocity.unwrap_or(zero), 1000.0)?,
                spin: spin * std::f64::consts::PI / 180.0,
            },
            friction: ranged(
                cx,
                &at("friction"),
                s.friction.unwrap_or(friction),
                10.0,
                id,
            )?,
            bounce: ranged(cx, &at("bounce"), s.bounce.unwrap_or(bounce), 1.0, id)?,
            density: positive(cx, &at("density"), s.density.unwrap_or(500.0), id)?,
            mass: mass.transpose()?,
        });
        scales.push(scale);
    }
    Ok((all, scales, lowest))
}

/// Gives the nodes the places their bodies came to: keyframes, or the last one.
pub(super) fn store_bodies(
    scene: &mut Scene,
    cx: &Ctx,
    (bodies, scales, field): (&[Named], &[DVec3], &str),
    poses: &Poses,
    done: &[Vec<Place>],
    (from, settle): (i64, bool),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let lost: Vec<&str> = (0..bodies.len())
        .filter(|i| {
            let end = done[*i].last();
            end.is_none_or(|p| !p.at.is_finite() || p.at.length() > 1e5)
        })
        .map(|i| bodies[i].0.as_str())
        .collect();
    if let Some(id) = lost.first() {
        let m = format!("node '{id}' flies off without end");
        return Err(invalid(cx, field, id, m).with_hint(
            "Check that it does not start deep inside something, and that there is a floor.",
        ));
    }
    for (i, (id, ..)) in bodies.iter().enumerate() {
        let parent = scene.nodes[id].parent.clone();
        let local = |k: usize, at: &Place| -> Place {
            let Some(p) = &parent else { return *at };
            let up = poses.at(k).world[p];
            let (_, turn, _) = up.to_scale_rotation_translation();
            Place {
                at: up.inverse().transform_point3(at.at),
                turn: (turn.inverse() * at.turn).normalize(),
            }
        };
        // Mirrored nodes keep the turn they were written with: only the change is added.
        let start = rigid(&done[i][0]);
        let written = poses.at(0).local[id];
        let first = local(0, &place_of(&start));
        let fix = first.turn.inverse() * DQuat::from_array(written.rotation).normalize();
        let places: Vec<Place> = done[i]
            .iter()
            .enumerate()
            .map(|(k, at)| {
                let l = local(k, at);
                Place {
                    at: l.at,
                    turn: (l.turn * fix).normalize(),
                }
            })
            .collect();
        if settle {
            let node: &mut Node = Arc::make_mut(scene.nodes.get_mut(id).expect("checked above"));
            let end = places.last().expect("at least the start");
            node.local.translation = finite3(cx, field, end.at.to_array())?;
            node.local.rotation = end.turn.to_array();
        } else {
            let size = scales[i].abs().max_element() * extent(scene, id);
            write_tracks(scene, id, from, &places, size);
        }
        ch.update(id);
    }
    Ok(())
}

pub fn simulate(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::PhysicsSimulate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let settle = o.result == Some(p::PhysicsResult::Settle);
    glue_ops::mend(scene, &o.nodes, ch);
    let mut all = falling(scene, cx, &o.nodes, "nodes")?;
    count(cx, "nodes", all.len(), 1)?;
    let limp: BTreeSet<String> = (all.iter().map(|n| n.0.clone()))
        .filter(|id| limp_ops::bends(scene, id))
        .collect();
    for (id, field, s) in &all {
        let base = field.trim_end_matches("/node");
        soft_ops::check(cx, &|f| format!("{base}/{f}"), s, limp.contains(id))?;
    }
    // Rigid ones first: their place in this list is that of their body. Then soft ones, then
    // those that bend with their joints.
    let sort = |n: &Named| (limp.contains(&n.0), n.2.soft.is_some());
    all.sort_by_key(sort);
    let hard = all.partition_point(|n| sort(n) < (false, true));
    let limp = all.partition_point(|n| sort(n) < (true, false));
    let from = o.from.unwrap_or(0);
    let to =
        o.to.unwrap_or(from.saturating_add(match (settle, hard == limp) {
            (true, true) => 600,
            (true, false) => 240,
            _ => 120,
        }));
    let glued = glue_ops::glued(scene, cx, &all)?;
    let frames = to
        .checked_sub(from)
        .filter(|n| (1..=MAX_FRAMES).contains(n));
    let Some(frames) = frames.filter(|_| from.unsigned_abs() <= 1_000_000) else {
        let m = format!("to must be 1 to {MAX_FRAMES} frames after from, got {from} to {to}");
        return Err(cx.err(ErrorCode::InvalidValue, "to", m));
    };
    if frames * all.len() as i64 > MAX_WORK {
        let m = format!(
            "{} nodes over {frames} frames is too much at once: at most {MAX_WORK} together",
            all.len()
        );
        return Err(cx.err(ErrorCode::InvalidValue, "to", m));
    }
    let friction = ranged(cx, "friction", o.friction.unwrap_or(0.5), 10.0, "")?;
    let bounce = ranged(cx, "bounce", o.bounce.unwrap_or(0.2), 1.0, "")?;
    let pull = gravity(cx, o.gravity)?;

    let carried = can_fall(scene, cx, &all, settle)?;
    let moved: BTreeSet<String> = carried.keys().cloned().collect();
    let (bodies, soft) = all[..limp].split_at(hard);
    let limp = &all[limp..];

    let around = Around {
        field: "obstacles",
        only: o.obstacles.as_deref(),
        moved: &moved,
        friction,
        bounce,
    };
    let blocks = in_the_way(scene, cx, &around, ch)?;
    let mut ids: Vec<&str> = blocks.iter().map(String::as_str).collect();
    ids.extend(moved.iter().map(String::as_str));
    let poses = poses(scene, cx, (!settle).then_some((from, to)), &ids)?;
    let mut parts = Parts::default();
    let around = obstacles(scene, &around, &blocks, &poses, &mut parts);

    let (mut world, scales, lowest) = rigid_bodies(
        scene,
        cx,
        bodies,
        &poses,
        &mut parts,
        (from, to),
        (friction, bounce),
    )?;
    let mut lowest = lowest.min(around.lowest);
    let mut softs = Vec::with_capacity(soft.len());
    let mut made = Vec::with_capacity(soft.len());
    for one in soft {
        let (s, m) = soft_ops::make(scene, cx, one, &poses, (from, to, settle), friction)?;
        lowest = s.points.iter().fold(lowest, |l, p| l.min(p.y));
        softs.push(s);
        made.push(m);
    }
    let mut limps = Vec::with_capacity(limp.len());
    let mut joints = Vec::new();
    let mut pieces: HashMap<String, usize> = HashMap::new();
    for one in limp {
        let made = limp_ops::make(
            scene,
            cx,
            one,
            (&poses, &mut parts),
            (from, to, settle),
            (friction, bounce),
            world.len(),
        )?;
        lowest = lowest.min(made.lowest);
        world.extend(made.bodies);
        joints.extend(made.joints);
        pieces.extend(made.of);
        limps.push(made.limp);
    }
    let own_joints = joints.len();
    if frames * world.len() as i64 > MAX_WORK {
        let m = format!(
            "{} things and bones over {frames} frames is too much at once: at most {MAX_WORK} together",
            world.len()
        );
        return Err(cx.err(ErrorCode::InvalidValue, "to", m));
    }
    let first_block = world.len();
    world.extend(around.bodies);
    glue_ops::share_mass(scene, &all, &glued, &mut world);
    let bursts = glue_ops::bursts(cx, o, (from, to))?;

    // The body a node that falls belongs to.
    let falls = |id: &str| (pieces.get(id).or_else(|| carried.get(id))).copied();
    let soft_one = |id: &str| {
        let k = carried.get(id).filter(|_| !pieces.contains_key(id));
        k.is_some_and(|k| (hard..hard + soft.len()).contains(k))
    };
    for (i, j) in o.joints.iter().flatten().enumerate() {
        let at = |f: &str| format!("joints/{i}/{f}");
        require(scene, cx, &at("a"), &j.a, Kind::Node)?;
        let Some(a) = falls(&j.a) else {
            let m = format!("node '{}' does not fall here", j.a);
            return Err(invalid(cx, &at("a"), &j.a, m).with_hint("List it in nodes."));
        };
        let no_joint = |f: &str, id: &str| {
            let m = format!("node '{id}' is soft: joints hold rigid things only");
            invalid(cx, &at(f), id, m).with_hint("pin_side holds a side of a soft thing.")
        };
        if soft_one(&j.a) {
            return Err(no_joint("a", &j.a));
        }
        let stuck = |k: usize| glued.iter().any(|g| g.bodies.contains(&k));
        let ends = [("a", Some(&j.a)), ("b", j.b.as_ref())];
        for (f, id) in ends.into_iter().filter_map(|(f, id)| Some((f, id?))) {
            if falls(id).is_some_and(&stuck) {
                let m = format!("node '{id}' has a strength: joints hold what cannot break");
                return Err(invalid(cx, &at(f), id, m));
            }
        }
        let b = match &j.b {
            None => None,
            Some(b) => {
                require(scene, cx, &at("b"), b, Kind::Node)?;
                if soft_one(b) {
                    return Err(no_joint("b", b));
                }
                let of = around.of.get(b).map(|k| first_block + k);
                let Some(k) = falls(b).or(of) else {
                    let m = format!("node '{b}' neither falls nor is in the way");
                    return Err(invalid(cx, &at("b"), b, m)
                        .with_hint("Leave b out to hold it to the world."));
                };
                if k == a {
                    let m = format!("'{}' and '{b}' already move as one", j.a);
                    return Err(invalid(cx, &at("b"), b, m));
                }
                Some(k)
            }
        };
        joints.push(joint(cx, &at, j, (a, b), from)?);
    }

    let floor = floor(cx, o.floor, lowest)?;
    let world = World {
        bodies: world,
        joints,
        glued,
        bursts,
        cloths: Vec::new(),
        softs,
        gravity: pull,
        floor,
        frames_per_second: frames_per_second(scene),
        frames: frames as usize,
        // A heap for a picture should lie still; in an animation things may roll on a while.
        turn_drag: if settle { 3.0 } else { 0.3 },
        until_rest: settle,
    };
    let mut done = run(&world);
    // Its own arm against its side is no fault of a limp body.
    done.overlaps.retain(|(a, b, _)| {
        !limps
            .iter()
            .any(|l| l.owns(*a) && b.is_some_and(|b| l.owns(b)))
    });
    let parted = &done.parted[own_joints..];
    for (i, (j, parted)) in o.joints.iter().flatten().zip(parted).enumerate() {
        let (a, b) = (&j.a, j.b.as_deref().unwrap_or("the world"));
        match (j.breaks, parted) {
            (Some(_), Some(k)) => ch.warnings.push(format!(
                "physics.simulate: joints/{i} between '{a}' and '{b}' came apart at frame {}",
                from + *k as i64
            )),
            (Some(n), None) => ch.warnings.push(format!(
                "physics.simulate: joints/{i} between '{a}' and '{b}' held; less than {n} N in breaks or a harder pull would part it"
            )),
            _ => {}
        }
    }
    let name = |i: usize| -> String {
        if let Some(n) = limps.iter().find_map(|l| l.name(i)) {
            return format!("'{n}'");
        }
        if i < first_block {
            return format!("'{}'", bodies[i].0);
        }
        format!("'{}'", blocks_name(&around.of, i - first_block))
    };
    report_overlaps(&done, first_block, &name, ch);
    if settle && !done.at_rest {
        ch.warnings.push(format!(
            "physics.simulate: not everything had come to rest after {frames} frames; the places are those at that time"
        ));
    }
    store_bodies(
        scene,
        cx,
        (bodies, &scales, "nodes"),
        &poses,
        &done.bodies,
        (from, settle),
        ch,
    )?;
    glue_ops::store(
        scene,
        bodies,
        &world.glued,
        &poses,
        &done,
        (from, settle),
        ch,
    );
    for l in &limps {
        limp_ops::store(
            scene,
            cx,
            l,
            &poses,
            &done.bodies,
            (from, settle, "nodes"),
            ch,
        )?;
    }
    for (m, shapes) in made.into_iter().zip(&done.softs) {
        soft_ops::store(scene, cx, m, shapes, (from, settle), ch)?;
    }
    Ok(())
}

/// One joint, with what its kind takes and nothing else.
fn joint(
    cx: &Ctx,
    at: &dyn Fn(&str) -> String,
    j: &p::PhysicsJoint,
    (a, b): (usize, Option<usize>),
    from: i64,
) -> Result<Joint, ErrorInfo> {
    use p::JointType as T;
    let bad = |f: &str, m: String| Err(invalid(cx, &at(f), &j.a, m));
    let (name, moves, line) = match j.kind {
        T::Fixed => ("fixed", false, false),
        T::Ball => ("ball", false, false),
        T::Hinge => ("hinge", true, false),
        T::Slide => ("slide", true, false),
        T::Rope => ("rope", false, true),
        T::Spring => ("spring", false, true),
    };
    let fits = [
        ("to", j.to.is_some(), line, "a rope or spring"),
        ("length", j.length.is_some(), line, "a rope or spring"),
        ("axis", j.axis.is_some(), moves, "a hinge or slide"),
        (
            "limits_deg",
            j.limits_deg.is_some(),
            j.kind == T::Hinge,
            "a hinge; a ball takes swing_deg and a slide limits",
        ),
        (
            "limits",
            j.limits.is_some(),
            j.kind == T::Slide,
            "a slide; a hinge takes limits_deg",
        ),
        (
            "swing_deg",
            j.swing_deg.is_some(),
            j.kind == T::Ball,
            "a ball; a hinge takes limits_deg",
        ),
        (
            "spring",
            j.spring.is_some(),
            moves || j.kind == T::Spring,
            "a hinge, slide or spring",
        ),
        ("motor", j.motor.is_some(), moves, "a hinge or slide"),
    ];
    for (f, given, fit, whose) in fits {
        if given && !fit {
            return bad(
                f,
                format!("a joint of kind {name} has no {f}: it is for {whose}"),
            );
        }
    }
    let number = |f: &str, v: f64, (lo, hi): (f64, f64)| {
        if v >= lo && v <= hi {
            Ok(v)
        } else {
            Err(invalid(
                cx,
                &at(f),
                &j.a,
                format!("must be from {lo} to {hi}"),
            ))
        }
    };
    let here = vector(cx, &at("at"), j.at, 1e6)?;
    let axis = |usual: [f64; 3]| {
        let axis = vector(cx, &at("axis"), j.axis.unwrap_or(usual), 1e9)?;
        if axis.length() < 1e-9 {
            return Err(invalid(cx, &at("axis"), &j.a, "has no direction"));
        }
        Ok(axis)
    };
    let given = j.spring.unwrap_or_default();
    let give = Give {
        hertz: number("spring/hertz", given.hertz.unwrap_or(2.0), (0.01, 30.0))?,
        damping: number("spring/damping", given.damping.unwrap_or(0.3), (0.0, 10.0))?,
    };
    let line = || {
        let Some(to) = j.to else {
            let m = format!("a {name} needs its other end");
            return Err(invalid(cx, &at("to"), &j.a, m)
                .with_hint("A world position, on b or where it hangs from."));
        };
        let to = vector(cx, &at("to"), to, 1e6)?;
        let far = (to - here).length();
        let length = number("length", j.length.unwrap_or(far), (1e-3, 1e6))?;
        if j.kind == T::Rope && far > length * 1.001 {
            let m = format!("at and to are {far:.3} m apart at the start: the rope is too short");
            return Err(invalid(cx, &at("length"), &j.a, m));
        }
        Ok((to, length))
    };
    let kind = match j.kind {
        T::Fixed => JointKind::Fixed,
        T::Ball => {
            let swing = j.swing_deg.map(|s| number("swing_deg", s, (1.0, 170.0)));
            JointKind::Ball {
                swing: swing.transpose()?.map(f64::to_radians),
            }
        }
        T::Hinge => {
            let limits = match j.limits_deg {
                Some([lo, hi]) => {
                    if !(-180.0..=0.0).contains(&lo) || !(0.0..=180.0).contains(&hi) {
                        let m = "limits_deg must be [-180..0, 0..180]: it starts at 0";
                        return bad("limits_deg", m.into());
                    }
                    Some([lo.to_radians(), hi.to_radians()])
                }
                None => None,
            };
            JointKind::Hinge {
                axis: axis([0.0, 0.0, 1.0])?,
                limits,
            }
        }
        T::Slide => {
            if let Some([lo, hi]) = j.limits {
                if !(-1e6..=0.0).contains(&lo) || !(0.0..=1e6).contains(&hi) {
                    let m = "limits must be [0 or less, 0 or more]: it starts at 0";
                    return bad("limits", m.into());
                }
            }
            JointKind::Slide {
                axis: axis([0.0, 1.0, 0.0])?,
                limits: j.limits,
            }
        }
        T::Rope => {
            let (to, length) = line()?;
            JointKind::Rope { to, length }
        }
        T::Spring => {
            let (to, length) = line()?;
            JointKind::Spring { to, length, give }
        }
    };
    let drive = match (j.motor, j.spring) {
        (Some(_), Some(_)) => {
            let m = "a joint has a motor or a spring, not both";
            return bad("motor", m.into());
        }
        (Some(m), None) => {
            let speed = number("motor/speed", m.speed, (-1e5, 1e5))?;
            let force = m.force.map(|f| number("motor/force", f, (0.0, 1e12)));
            let on = m.from.unwrap_or(from).max(from);
            if m.to.is_some_and(|to| to <= on) {
                return bad(
                    "motor/to",
                    format!("must be after frame {on}, where it starts"),
                );
            }
            Some(Drive::Motor {
                speed: match j.kind {
                    T::Hinge => speed.to_radians(),
                    _ => speed,
                },
                force: force.transpose()?,
                from: (on - from) as usize,
                until: m.to.map_or(usize::MAX, |to| (to - from) as usize),
            })
        }
        (None, Some(_)) if j.kind != T::Spring => Some(Drive::Back(give)),
        _ => None,
    };
    let breaks = j.breaks.map(|n| number("breaks", n, (1e-6, 1e12)));
    Ok(Joint {
        a,
        b,
        at: here,
        kind,
        drive,
        breaks: breaks.transpose()?,
    })
}

fn blocks_name(of: &HashMap<String, usize>, k: usize) -> &str {
    // What bends has several bodies one after the other.
    let first = of.iter().filter(|(_, v)| **v <= k);
    first.max_by_key(|(_, v)| **v).map_or("?", |(n, _)| n)
}

pub(super) fn extent(scene: &Scene, id: &str) -> f64 {
    let mesh = scene.nodes[id].mesh.as_ref();
    let b = mesh.map(|m| scene.meshes[m].local_bounds);
    b.filter(|b| !b.is_empty())
        .map_or(1.0, |b| (b.max - b.min).max_element())
}

fn place_of(m: &DMat4) -> Place {
    let (_, turn, at) = m.to_scale_rotation_translation();
    Place { at, turn }
}

/// One warning for all that start inside each other.
fn report_overlaps(
    done: &Outcome,
    falling: usize,
    name: &dyn Fn(usize) -> String,
    ch: &mut Changes,
) {
    let deep: Vec<_> = done
        .overlaps
        .iter()
        .filter(|(a, b, d)| *d > 2e-3 && (*a < falling || b.is_some_and(|b| b < falling)))
        .collect();
    let Some((a, b, d)) = deep.iter().max_by(|x, y| x.2.total_cmp(&y.2)) else {
        return;
    };
    let other = b.map_or("the floor".to_owned(), name);
    let more = match deep.len() {
        1 => String::new(),
        n => format!(" (and {} more pairs)", n - 1),
    };
    ch.warnings.push(format!(
        "physics.simulate: {} starts {d:.3} m inside {other}{more}; it is pushed out with a jolt. Leave a gap at the start",
        name(*a)
    ));
}

/// Replace what a node does from a frame on.
pub(super) fn write_tracks(scene: &mut Scene, id: &str, from: i64, places: &[Place], size: f64) {
    let mut last = DQuat::from_array([0.0; 4]);
    let turns: Vec<Vec<f64>> = places
        .iter()
        .map(|p| {
            // The same side of the sphere as before, so it never turns the long way round.
            last = if last.dot(p.turn) < 0.0 {
                -p.turn
            } else {
                p.turn
            };
            last.to_array().to_vec()
        })
        .collect();
    let spots: Vec<Vec<f64>> = places.iter().map(|p| p.at.to_array().to_vec()).collect();
    let near = (size * 1e-5).clamp(1e-9, 1e-4);
    write_track(scene, id, TrackPath::Translation, from, &spots, near);
    write_track(scene, id, TrackPath::Rotation, from, &turns, 1e-5);
}

/// One value per frame from a frame on; keys before that stay.
pub(super) fn write_track(
    scene: &mut Scene,
    id: &str,
    path: TrackPath,
    from: i64,
    values: &[Vec<f64>],
    near: f64,
) {
    write_steps(scene, id, path, (from, 1), values, near);
}

/// The same with so many values to a frame.
pub(super) fn write_steps(
    scene: &mut Scene,
    id: &str,
    path: TrackPath,
    (from, steps): (i64, usize),
    values: &[Vec<f64>],
    near: f64,
) {
    let interpolation = match path {
        TrackPath::Rotation => Interpolation::Slerp,
        _ => Interpolation::Linear,
    };
    {
        let key = (id.to_owned(), path);
        let mut keys: Vec<(i64, Vec<f64>)> = Vec::new();
        let start = from * TICKS_PER_FRAME;
        if let Some(old) = scene.tracks.get(&key) {
            if old.interpolation == interpolation {
                keys.extend(old.keys.iter().filter(|k| k.0 < start).cloned());
            } else if let Some((first, _)) = old.keys.first().filter(|k| k.0 < start) {
                let first = first.div_euclid(TICKS_PER_FRAME).max(from - MAX_FRAMES);
                keys.extend((first..from).map(|f| {
                    let t = f * TICKS_PER_FRAME;
                    (t, crate::eval::sample(old, t as f64))
                }));
            }
        }
        // What does not move needs no keys: only where it stops and starts again.
        let off = |a: &[f64], b: &[f64]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > near);
        let mut kept = 0;
        for (k, v) in values.iter().enumerate() {
            let t = |k: usize| start + k as i64 * (TICKS_PER_FRAME / steps as i64);
            if k > 0 && !off(&values[kept], v) {
                continue;
            }
            if k > kept + 1 {
                keys.push((t(k - 1), values[kept].clone()));
            }
            keys.push((t(k), v.clone()));
            kept = k;
        }
        scene.tracks.insert(
            key,
            Arc::new(Track {
                interpolation,
                keys,
            }),
        );
    }
}

pub(super) fn way(side: p::Side) -> DVec3 {
    match side {
        p::Side::PlusX => DVec3::X,
        p::Side::MinusX => DVec3::NEG_X,
        p::Side::PlusY => DVec3::Y,
        p::Side::MinusY => DVec3::NEG_Y,
        p::Side::PlusZ => DVec3::Z,
        p::Side::MinusZ => DVec3::NEG_Z,
    }
}

pub fn drape(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshDrape,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "node", &o.node, Kind::Node)?;
    let node = scene.nodes[&o.node].clone();
    let Some(mesh_id) = node.mesh.clone() else {
        let m = format!("node '{}' has no mesh to drape", o.node);
        return Err(invalid(cx, "node", &o.node, m));
    };
    if node.skin.is_some() {
        let m = format!("node '{}' bends with its joints", o.node);
        return Err(invalid(cx, "node", &o.node, m));
    }
    let fps = frames_per_second(scene);
    let play = match o.result {
        Some(r) => r == p::PhysicsResult::Animate,
        None => o.to.is_some() || o.from.is_some() || o.lead_in.is_some() || o.release.is_some(),
    };
    let only_animate = [
        ("from", o.from.is_some()),
        ("to", o.to.is_some()),
        ("lead_in", o.lead_in.is_some()),
        ("release", o.release.is_some()),
    ];
    if let Some((field, _)) = only_animate.iter().find(|f| f.1 && !play) {
        let m = format!("{field} is for a motion, but result is \"settle\"");
        return Err(invalid(cx, field, &o.id, m).with_hint("Set \"result\":\"animate\"."));
    }
    let seconds = positive(cx, "seconds", o.seconds.unwrap_or(5.0), &o.id)?;
    if seconds > 20.0 {
        return Err(invalid(cx, "seconds", &o.id, "must be at most 20")
            .with_hint("For a longer motion give from and to."));
    }
    let from = o.from.unwrap_or(0);
    // As for physics.simulate; `seconds` also says how long, if there is no `to`.
    let long = o.seconds.map_or(120, |s| (s * fps).ceil() as i64);
    let to = o.to.unwrap_or(from.saturating_add(long));
    let shown = to
        .checked_sub(from)
        .filter(|f| (1..=MAX_FRAMES).contains(f) && from.unsigned_abs() <= 1_000_000);
    let Some(shown) = shown else {
        let m = format!("to must be 1 to {MAX_FRAMES} frames after from ({from}), got {to}");
        return Err(invalid(cx, "to", &o.id, m));
    };
    let lead_in = ranged(cx, "lead_in", o.lead_in.unwrap_or(0.0), 10.0, &o.id)?;
    let before = (lead_in * fps).ceil() as usize;
    if let Some(r) = o.release.filter(|r| !(from..to).contains(r)) {
        let m = format!("release must be a frame from {from} to before {to}, got {r}");
        return Err(invalid(cx, "release", &o.id, m));
    }
    let gusts = o.gusts.unwrap_or(if play { 0.5 } else { 0.0 });
    let gusts = ranged(cx, "gusts", gusts, 1.0, &o.id)?;
    let stiffness = ranged(cx, "stiffness", o.stiffness.unwrap_or(0.3), 1.0, &o.id)?;
    let weight = positive(cx, "weight", o.weight.unwrap_or(0.2), &o.id)?;
    if let Some(t) = o.tear.filter(|t| !(0.01..=2.0).contains(t)) {
        let m = format!("tear must be 0.01 to 2, the share its threads stretch, got {t}");
        return Err(invalid(cx, "tear", &o.id, m));
    }
    let friction = ranged(cx, "friction", o.friction.unwrap_or(0.5), 10.0, &o.id)?;
    let wind = vector(cx, "wind", o.wind.unwrap_or([0.0; 3]), 60.0)?;
    let pull = gravity(cx, o.gravity)?;
    let mesh = &scene.meshes[&mesh_id].mesh;
    let uneven = o.tear.and_then(|_| unevenly_woven(mesh));
    let mesh = uneven.as_ref().unwrap_or(mesh);
    if mesh.positions.len() > MAX_CLOTH {
        let m = format!(
            "the cloth has {} points, at most {MAX_CLOTH} can be simulated",
            mesh.positions.len()
        );
        return Err(invalid(cx, "node", &o.node, m)
            .with_hint("Use fewer divisions (mesh.plane divisions 40 is 1681 points); smooth the result with mesh.subdivide."));
    }
    let kept = mesh.positions.len() as i64 * shown;
    if play && kept > MAX_CLOTH_FRAMES {
        let m = format!(
            "{} points over {shown} frames are more than {MAX_CLOTH_FRAMES} together",
            mesh.positions.len()
        );
        return Err(invalid(cx, "to", &o.id, m).with_hint("Use fewer divisions or frames."));
    }
    if scene.meshes[&mesh_id].moves.is_some() {
        let m = format!("mesh '{mesh_id}' already moves");
        return Err(invalid(cx, "node", &o.node, m)
            .with_hint("Set the node's mesh back to the still sheet first."));
    }
    if mesh.positions.len() < 100 {
        ch.warnings.push(format!(
            "mesh '{mesh_id}' has only {} points to bend at, so it hangs like cardboard: use mesh.plane with divisions 30..60",
            mesh.positions.len()
        ));
    }
    let moved: BTreeSet<String> = [o.node.clone()].into();
    let around = Around {
        field: "over",
        only: o.over.as_deref(),
        moved: &moved,
        friction: 0.6,
        bounce: 0.0,
    };
    let blocks = in_the_way(scene, cx, &around, ch)?;
    let mut ids: Vec<&str> = blocks.iter().map(String::as_str).collect();
    ids.push(&o.node);
    let mut poses = poses(scene, cx, play.then_some((from, to)), &ids)?;
    if before > 0 {
        let first = std::iter::repeat_n(poses.0[0].clone(), before);
        poses.0.splice(0..0, first);
    }
    let mut parts = Parts::default();
    let around = obstacles(scene, &around, &blocks, &poses, &mut parts);
    let to_world = poses.at(0).world[&o.node];
    let back = to_world.inverse();
    if !back.is_finite() {
        let m = format!("node '{}' is scaled to nothing along an axis", o.node);
        return Err(invalid(cx, "node", &o.node, m));
    }
    let points: Vec<DVec3> = mesh
        .positions
        .iter()
        .map(|p| to_world.transform_point3(DVec3::from_array(*p)))
        .collect();
    // Points no face uses would fall by themselves.
    let cut = triangles(mesh);
    let used: BTreeSet<u32> = cut.iter().flatten().copied().collect();
    let area: f64 = cut
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            (b - a).cross(c - a).length() / 2.0
        })
        .sum();
    if !(area > 0.0 && area.is_finite()) || used.len() != points.len() {
        let m = format!("mesh '{mesh_id}' is not a surface that can hang");
        return Err(invalid(cx, "node", &o.node, m));
    }
    let (lo, hi) = points
        .iter()
        .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
    let size = (hi - lo).max_element();
    // Thicker than the way between its points, each would push at hundreds of others.
    let most = (2.0 * area / cut.len() as f64).sqrt();
    let thickness = o.thickness.unwrap_or(most.min(size / 200.0));
    let thickness = positive(cx, "thickness", thickness, &o.id)?;
    if thickness > most {
        let m = format!(
            "thickness must be at most {most:.3} m, the way between the cloth's points, got {thickness}"
        );
        return Err(invalid(cx, "thickness", &o.id, m));
    }
    let mut pins: BTreeSet<u32> = BTreeSet::new();
    for (i, at) in o.pins.iter().flatten().enumerate() {
        let at = DVec3::from_array(finite3(cx, &format!("pins/{i}"), *at)?);
        let far = |k: &u32| (points[*k as usize] - at).length();
        let near = (0..points.len() as u32).min_by(|a, b| far(a).total_cmp(&far(b)));
        pins.extend(near);
    }
    if let Some(side) = o.pin_side {
        let way = way(side);
        let most = points.iter().map(|p| p.dot(way)).fold(f64::MIN, f64::max);
        let edge =
            (0..points.len() as u32).filter(|k| points[*k as usize].dot(way) > most - size * 1e-4);
        pins.extend(edge);
        if pins.len() == points.len() {
            let m = "the whole cloth lies on that side, so all of it is held";
            return Err(invalid(cx, "pin_side", &o.id, m));
        }
    }
    let held = !pins.is_empty();
    let floor = floor(cx, o.floor, around.lowest.min(lo.y))?;
    let pins: Vec<u32> = pins.into_iter().collect();
    if o.release.is_some() && !held {
        let m = "nothing holds the cloth: name pins or pin_side";
        return Err(invalid(cx, "release", &o.id, m));
    }
    // The way from the node to the world, frame by frame, if it moves.
    let ways: Vec<DMat4> = poses.0.iter().map(|p| p.world[&o.node]).collect();
    let carried = ways.windows(2).any(|w| w[0] != w[1]);
    let rest = |i: &u32| DVec3::from_array(mesh.positions[*i as usize]);
    let led = if carried {
        let at = |w: &DMat4| pins.iter().map(|i| w.transform_point3(rest(i))).collect();
        ways.iter().map(at).collect()
    } else {
        Vec::new()
    };
    let frames = if play {
        before + shown as usize
    } else {
        (seconds * fps).ceil() as usize
    };
    let world = World {
        bodies: around.bodies,
        joints: Vec::new(),
        glued: Vec::new(),
        bursts: Vec::new(),
        cloths: vec![Cloth {
            points,
            triangles: cut,
            pins,
            led,
            release: o.release.map(|r| before + (r - from) as usize),
            weight,
            stiffness,
            friction,
            thickness,
            // To come to rest it needs more than the air gives.
            drag: if play { 0.3 } else { 2.0 },
            wind,
            gusts,
            air: play,
            tears: o.tear,
        }],
        softs: Vec::new(),
        gravity: pull,
        floor,
        frames_per_second: fps,
        frames,
        turn_drag: 0.0,
        until_rest: !play,
    };
    let mut done = run(&world);
    let sheet = match &done.torn[0] {
        Some(torn) => {
            let when = match play {
                true => format!(" from frame {}", from + torn.first as i64 - before as i64),
                false => String::new(),
            };
            ch.warnings.push(format!(
                "mesh.drape '{}': the cloth tore{when}; it ends in {} piece{}",
                o.id,
                torn.pieces,
                if torn.pieces == 1 { "" } else { "s" }
            ));
            torn_mesh(mesh, torn)
        }
        None => Mesh::clone(mesh),
    };
    let mesh = &sheet;
    let end = done.cloths[0]
        .last()
        .filter(|e| e.len() == mesh.positions.len());
    let past = |e: &[DVec3]| {
        let under = around.lowest.min(lo.y) - size;
        floor.is_none() && !held && e.iter().all(|p| p.y < under)
    };
    let Some(end) =
        end.filter(|e| !past(e) && e.iter().all(|p| p.is_finite() && (*p - lo).length() < 1e4))
    else {
        let m = "the cloth misses everything below it, or is torn apart";
        return Err(invalid(cx, "node", &o.node, m).with_hint(
            "Put it clear of the things below, with a floor or something to land on, or pin it.",
        ));
    };
    if !play && !done.at_rest && !(held && wind != DVec3::ZERO) {
        ch.warnings.push(format!(
            "mesh.drape '{}': the cloth still moved a little after {seconds} s; its shape is the one at that time",
            o.id
        ));
    }
    if play {
        let mut mesh = Mesh::clone(mesh);
        let shapes = done.cloths.swap_remove(0);
        let mut keys = Vec::with_capacity(shapes.len() - before);
        for (i, points) in shapes.iter().enumerate().skip(before) {
            let back = ways[i.min(ways.len() - 1)].inverse();
            let at = |p: &DVec3| back.transform_point3(*p).as_vec3().to_array();
            let points: Vec<[f32; 3]> = points.iter().map(at).collect();
            if !points.iter().flatten().all(|v| v.abs() < 1e12) {
                return Err(invalid(cx, "", &o.id, OUT_OF_RANGE));
            }
            keys.push(((from + (i - before) as i64) * TICKS_PER_FRAME, points));
        }
        cloth_tags(&mut mesh);
        let b = mesh.local_bounds();
        // Less than can be seen: a tenth of the gap to what it lies on, or so.
        let near = (b.max - b.min).max_element() / 2000.0;
        let keys = thinned(keys, near as f32);
        scene.meshes.insert(
            o.id.clone(),
            MeshAsset::moving(
                mesh,
                Moves {
                    keys,
                    skins: Vec::new(),
                },
            ),
        );
        return put_on(scene, o, &node, ch);
    }
    let mut mesh = Mesh::clone(mesh);
    for (p, q) in mesh.positions.iter_mut().zip(end) {
        *p = back.transform_point3(*q).to_array();
    }
    cloth_tags(&mut mesh);
    if !in_range(&mesh) {
        return Err(invalid(cx, "", &o.id, OUT_OF_RANGE));
    }
    scene.meshes.insert(o.id.clone(), MeshAsset::new(mesh));
    put_on(scene, o, &node, ch)
}

/// Faces are `cloth`, but those at a tear, which [`torn_mesh`] has marked.
fn cloth_tags(mesh: &mut Mesh) {
    for f in &mut mesh.faces {
        if f.tag.as_deref() != Some("torn") {
            f.tag = Some("cloth".to_owned());
        }
    }
}

/// A flat sheet with its inner points a little out of line, pictures on it staying where they
/// are: it tears along its edges, which in an even grid makes stairs. None if it is not flat.
fn unevenly_woven(mesh: &Mesh) -> Option<Mesh> {
    let at = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    let first = mesh.faces.first()?;
    let [a, b, c] = first.indices.get(..3)?.try_into().ok()?;
    let (o, x, y) = (at(a), at(b) - at(a), at(c) - at(a));
    let up = x.cross(y).try_normalize()?;
    let low = mesh
        .positions
        .iter()
        .fold(DVec3::INFINITY, |m, p| m.min(DVec3::from_array(*p)));
    let top = mesh
        .positions
        .iter()
        .fold(DVec3::NEG_INFINITY, |m, p| m.max(DVec3::from_array(*p)));
    let near = 1e-6 * (top - low).length();
    let off = |p: &[f64; 3]| (DVec3::from_array(*p) - o).dot(up).abs() > near;
    if mesh.positions.iter().any(off) {
        return None;
    }
    // Where a place of the plane is in the picture, as the first face has it.
    let (xx, xy, yy) = (x.dot(x), x.dot(y), y.dot(y));
    let uv = |p: DVec3| -> Option<[f64; 2]> {
        let [ua, ub, uc] = first.uvs.get(..3)?.try_into().ok()?;
        let (px, py) = ((p - o).dot(x), (p - o).dot(y));
        let whole = xx * yy - xy * xy;
        let (s, t) = ((px * yy - py * xy) / whole, (py * xx - px * xy) / whole);
        let one = |k: usize| {
            let [a, b, c]: [f64; 3] = [ua, ub, uc].map(|w: [f32; 2]| w[k].into());
            a + s * (b - a) + t * (c - a)
        };
        Some([one(0), one(1)])
    };
    // How many faces have each edge, and the shortest edge at each point.
    let mut edges: HashMap<[u32; 2], usize> = HashMap::new();
    let mut short = vec![f64::INFINITY; mesh.positions.len()];
    for f in &mesh.faces {
        for (k, &a) in f.indices.iter().enumerate() {
            let b = f.indices[(k + 1) % f.indices.len()];
            *edges.entry([a.min(b), a.max(b)]).or_default() += 1;
            let long = (at(a) - at(b)).length();
            for i in [a, b] {
                short[i as usize] = short[i as usize].min(long);
            }
        }
        for (i, w) in f.indices.iter().zip(&f.uvs) {
            let is = uv(at(*i))?;
            if (is[0] - f64::from(w[0]))
                .abs()
                .max((is[1] - f64::from(w[1])).abs())
                > 1e-4
            {
                return None;
            }
        }
    }
    for (e, n) in edges {
        if n != 2 {
            for i in e {
                short[i as usize] = 0.0;
            }
        }
    }
    let mut out = mesh.clone();
    let side = x.normalize();
    for (i, (p, short)) in out.positions.iter_mut().zip(&short).enumerate() {
        // Two well mixed numbers from the count, from -1 to 1.
        let mut h = (i as u32).wrapping_mul(0x9e37_79b9) ^ 0x2545_f491;
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        let [s, t] = [h & 0xffff, h >> 16].map(|n| f64::from(n) / 32767.5 - 1.0);
        let by = (side * s + up.cross(side) * t) * (0.24 * short);
        *p = (DVec3::from_array(*p) + by).to_array();
    }
    for f in &mut out.faces {
        for (i, w) in f.indices.iter().zip(&mut f.uvs) {
            if let Some(is) = uv(DVec3::from_array(out.positions[*i as usize])) {
                *w = is.map(|v| v as f32);
            }
        }
    }
    Some(out)
}

/// The sheet with its points parted where it has torn. Faces with more corners than three stay
/// whole unless the tear goes through them.
fn torn_mesh(mesh: &Mesh, torn: &Torn) -> Mesh {
    let own = |i: &u32| torn.from[*i as usize];
    let mut parted = vec![false; mesh.positions.len()];
    for i in torn.from.iter().skip(mesh.positions.len()) {
        parted[*i as usize] = true;
    }
    let mut out = Mesh {
        positions: torn
            .from
            .iter()
            .map(|i| mesh.positions[*i as usize])
            .collect(),
        colors: match mesh.colors.is_empty() {
            true => Vec::new(),
            false => torn.from.iter().map(|i| mesh.colors[*i as usize]).collect(),
        },
        faces: Vec::with_capacity(mesh.faces.len()),
        ..mesh.clone()
    };
    let mut next = torn.triangles.iter();
    for (k, f) in mesh.faces.iter().enumerate() {
        let parts: Vec<&[u32; 3]> = next.by_ref().take(cut_up(mesh, k).len()).collect();
        let tag = match f.indices.iter().any(|i| parted[*i as usize]) {
            true => Some("torn".to_owned()),
            false => None,
        };
        // Every corner as the first triangle has it that has it.
        let corner = |k: u32| parts.iter().copied().flatten().find(|i| own(i) == k);
        let whole: Option<Vec<u32>> = f.indices.iter().map(|k| corner(*k).copied()).collect();
        let whole = whole.filter(|w| parts.iter().copied().flatten().all(|i| w.contains(i)));
        if let Some(indices) = whole {
            out.faces.push(Face {
                indices,
                uvs: f.uvs.clone(),
                tag,
            });
            continue;
        }
        for t in parts {
            let uv = |i: &u32| {
                let k = f.indices.iter().position(|k| *k == own(i))?;
                f.uvs.get(k).copied()
            };
            out.faces.push(Face {
                indices: t.to_vec(),
                uvs: t.iter().filter_map(uv).collect(),
                tag: tag.clone(),
            });
        }
    }
    out
}

/// Leaves out the shapes that lie on the straight way between others.
pub(super) fn thinned(keys: Vec<(i64, Vec<[f32; 3]>)>, near: f32) -> Vec<(i64, Vec<[f32; 3]>)> {
    /// Longest stretch tried: beyond it the search would take longer than it saves.
    const STRETCH: usize = 30;
    let fits = |a: usize, b: usize| {
        (a + 1..b).all(|m| {
            let t = (keys[m].0 - keys[a].0) as f32 / (keys[b].0 - keys[a].0) as f32;
            let ends = keys[a].1.iter().zip(&keys[b].1);
            ends.zip(&keys[m].1).all(|((a, b), p)| {
                let off = |k: usize| a[k] + (b[k] - a[k]) * t - p[k];
                off(0).powi(2) + off(1).powi(2) + off(2).powi(2) <= near * near
            })
        })
    };
    let mut keep = vec![0];
    let mut a = 0;
    while a + 1 < keys.len() {
        let mut b = a + 1;
        while b + 1 < keys.len() && b + 1 - a <= STRETCH && fits(a, b + 1) {
            b += 1;
        }
        keep.push(b);
        a = b;
    }
    let keep: BTreeSet<usize> = keep.into_iter().collect();
    let all = keys.into_iter().enumerate();
    all.filter(|(i, _)| keep.contains(i))
        .map(|(_, k)| k)
        .collect()
}

/// Most numbers a moving mesh may hold after an op on it.
const MAX_MOVING: usize = 60_000_000;

/// Stores what an op made of `source`, moving as that does. `redo` is the op itself.
pub fn carry_on(
    scene: &mut Scene,
    cx: &Ctx,
    (id, source): (&str, &str),
    redo: impl Fn(&Mesh) -> Option<Mesh>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let Some(moves) = scene.meshes[source].moves.clone() else {
        warn_still(scene, id, source, ch);
        return Ok(());
    };
    if !moves.skins.is_empty() {
        ch.warnings.push(stands_still(source, id));
        return Ok(());
    }
    let made = Mesh::clone(&scene.meshes[id].mesh);
    if made.positions.len() * 3 * moves.keys.len() > MAX_MOVING {
        let m = format!(
            "'{source}' moves through {} shapes: with {} points each that is too much",
            moves.keys.len(),
            made.positions.len()
        );
        return Err(
            invalid(cx, "source", id, m).with_hint("Use fewer levels, divisions or frames.")
        );
    }
    let mut mesh = Mesh::clone(&scene.meshes[source].mesh);
    let mut keys = Vec::with_capacity(moves.keys.len());
    for (t, points) in &moves.keys {
        for (p, q) in mesh.positions.iter_mut().zip(points) {
            *p = q.map(f64::from);
        }
        let now = redo(&mesh).filter(|m| m.positions.len() == made.positions.len());
        let Some(now) = now else {
            ch.warnings.push(stands_still(source, id));
            return Ok(());
        };
        let small = |p: &[f64; 3]| p.map(|v| v as f32);
        keys.push((*t, now.positions.iter().map(small).collect()));
    }
    let asset = MeshAsset::moving(
        made,
        Moves {
            keys,
            skins: Vec::new(),
        },
    );
    scene.meshes.insert(id.to_owned(), asset);
    Ok(())
}

fn stands_still(source: &str, id: &str) -> String {
    format!("mesh '{source}' moves, but '{id}' is made of its shape at rest and stands still")
}

/// Says so if an op took a moving mesh only as it is at rest.
pub fn warn_still(scene: &Scene, id: &str, source: &str, ch: &mut Changes) {
    let moves = scene.meshes.get(source).is_some_and(|m| m.moves.is_some());
    if moves {
        ch.warnings.push(stands_still(source, id));
    }
    if scene.meshes.get(source).is_some_and(|m| m.shapes.is_some()) {
        ch.warnings.push(format!(
            "mesh '{source}' has shapes, but '{id}' is made of it at rest and has none: do this first and mesh.shapes last"
        ));
    }
}

/// Gives the node its new mesh.
fn put_on(
    scene: &mut Scene,
    o: &p::MeshDrape,
    node: &Node,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    ch.create(&o.id);
    let mut node = node.clone();
    node.mesh = Some(o.id.clone());
    scene.nodes.insert(o.node.clone(), Arc::new(node));
    ch.update(&o.node);
    Ok(())
}

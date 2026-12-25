//! `mesh.shapes` and `shape.set`: named shapes of a mesh, and how much each is on.

use super::ease;
use super::{finite3, new_id, require, suggest, Changes, Ctx};
use crate::model::{Kind, MeshAsset, Node, Scene, Shapes, Track, TICKS_PER_FRAME};
use engine3d_geometry::Mesh;
use engine3d_protocol::{self as p, Ease, ErrorCode, ErrorInfo, PartRadius, ShapeDef};
use glam::{DQuat, DVec3};
use std::sync::Arc;

const MAX_SHAPES: usize = 256;
/// Most numbers the shapes of one mesh may hold.
const MAX_OFFSETS: usize = 60_000_000;

pub(super) fn mesh_shapes(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshShapes,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "source", &o.source, Kind::Mesh)?;
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    let source = scene.meshes[&o.source].clone();
    if source.moves.is_some() {
        let m = format!("mesh '{}' already moves by itself", o.source);
        return Err(bad("source", m));
    }
    if o.shapes.is_empty() || o.shapes.len() > MAX_SHAPES {
        let m = format!("give 1..{MAX_SHAPES} shapes, got {}", o.shapes.len());
        return Err(bad("shapes", m));
    }
    let rest = &source.mesh.positions;
    // Shapes the source has already are kept, unless named again.
    let mut shapes: Shapes = source.shapes.as_deref().cloned().unwrap_or_default();
    if (shapes.len() + o.shapes.len()) * rest.len() * 3 > MAX_OFFSETS {
        let m = format!("too many shapes for a mesh of {} points", rest.len());
        return Err(bad("shapes", m));
    }
    for (name, def) in &o.shapes {
        let field = format!("shapes/{name}");
        if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err(bad("shapes", format!("bad shape name {name:?}")));
        }
        let by = match def {
            ShapeDef::Mesh(id) => {
                require(scene, cx, &field, id, Kind::Mesh)?;
                let other = &scene.meshes[id].mesh;
                if other.positions.len() != rest.len() {
                    let m = format!(
                        "'{id}' has {} points and '{}' has {}: a shape is the same mesh with its points moved",
                        other.positions.len(), o.source, rest.len()
                    );
                    return Err(bad(&field, m).with_hint("Make both from one mesh with mesh.displace, or describe the shape with pulls."));
                }
                let pairs = rest.iter().zip(&other.positions);
                pairs
                    .map(|(a, b)| [0, 1, 2].map(|k| (b[k] - a[k]) as f32))
                    .collect()
            }
            ShapeDef::Pulls(pulls) => {
                let mut by = vec![DVec3::ZERO; rest.len()];
                for (i, pull) in pulls.iter().enumerate() {
                    let field = format!("{field}/{i}");
                    if apply(cx, &field, pull, rest, &mut by)? == 0 {
                        let near = rest.iter().map(|q| DVec3::from_array(*q));
                        let at = DVec3::from_array(pull.at);
                        let near = near.min_by(|a, b| {
                            a.distance_squared(at).total_cmp(&b.distance_squared(at))
                        });
                        let near = near.unwrap_or_default();
                        ch.warnings.push(format!(
                            "SHAPE_MISSED: pull {i} of shape '{name}' reaches no point of '{}'; the nearest is [{:.4}, {:.4}, {:.4}], {:.4} m from at. Move at, or raise radius.",
                            o.source, near.x, near.y, near.z, near.distance(at)
                        ));
                    }
                }
                by.iter().map(|d| d.as_vec3().to_array()).collect()
            }
        };
        shapes.insert(name.clone(), by);
    }
    let asset = MeshAsset::shaped(Mesh::clone(&source.mesh), shapes);
    scene.meshes.insert(o.id.clone(), asset);
    ch.create(&o.id);
    Ok(())
}

/// Adds one pull to the offsets; how many points it moved.
fn apply(
    cx: &Ctx,
    field: &str,
    pull: &p::ShapePull,
    rest: &[[f64; 3]],
    by: &mut [DVec3],
) -> Result<usize, ErrorInfo> {
    let vec =
        |name: &str, v: p::Vec3| finite3(cx, &format!("{field}/{name}"), v).map(DVec3::from_array);
    let at = vec("at", pull.at)?;
    let radius = match pull.radius {
        PartRadius::One(r) => vec("radius", [r; 3])?,
        PartRadius::Axes(r) => vec("radius", r)?,
    };
    if radius.min_element() <= 0.0 {
        let m = "radius must be positive";
        return Err(cx.err(ErrorCode::InvalidValue, &format!("{field}/radius"), m));
    }
    let shift = vec("move", pull.r#move.unwrap_or_default())?;
    let scale = vec("scale", pull.scale.unwrap_or([1.0; 3]))?;
    let turn = vec(
        "rotation_euler_deg",
        pull.rotation_euler_deg.unwrap_or_default(),
    )?;
    let turn = super::quat_from_euler_deg(turn.to_array());
    if shift == DVec3::ZERO && scale == DVec3::ONE && turn == DQuat::IDENTITY {
        return Err(cx
            .err(ErrorCode::InvalidValue, field, "this pull does nothing")
            .with_hint("Give it move, scale or rotation_euler_deg."));
    }
    let flips = match pull.mirror {
        None => vec![DVec3::ONE],
        Some(axis) => {
            let mut f = DVec3::ONE;
            f[axis.index()] = -1.0;
            vec![DVec3::ONE, f]
        }
    };
    let mut moved = 0;
    for flip in flips {
        for (q, d) in rest.iter().zip(by.iter_mut()) {
            // On the mirrored side, the point is pulled as its mirror image would be.
            let from = DVec3::from_array(*q) * flip - at;
            let far = (from / radius).length();
            if far < 1.0 {
                let t = 1.0 - far;
                let w = t * t * (3.0 - 2.0 * t);
                *d += (turn * (from * scale) - from + shift) * flip * w;
                moved += 1;
            }
        }
    }
    Ok(moved)
}

pub(super) fn shape_set(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ShapeSet,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    require(scene, cx, "node", &o.node, Kind::Node)?;
    if scene.nodes[&o.node].mesh.is_some() {
        return set_on(scene, cx, o, ch);
    }
    // A group: every mesh below it that has some of these shapes.
    let names = |id: &String| {
        let mesh = scene.nodes[id].mesh.as_ref();
        mesh.and_then(|m| scene.meshes[m].shapes.clone())
    };
    let below = super::geo::physics_ops::subtree(scene, &o.node);
    let found: Vec<_> = below
        .iter()
        .filter_map(|id| Some((id, names(id)?)))
        .collect();
    let asked = |name: &String| found.iter().any(|(_, s)| s.contains_key(name));
    let known = |id: &str, name: &String| {
        let own = found.iter().find(|f| f.0 == id);
        own.is_some_and(|f| f.1.contains_key(name))
    };
    let Some(first) = found.first() else {
        return set_on(scene, cx, o, ch);
    };
    let mut each = Vec::new();
    for (id, _) in &found {
        // A name that none has is an error; the first one says so.
        let keep = |name: &String| known(id, name) || !asked(name) && *id == first.0;
        let part = |id: &str| p::ShapeSet {
            node: id.to_owned(),
            weights: o.weights.as_ref().map(|w| {
                let w = w.iter().filter(|w| keep(w.0));
                w.map(|(n, w)| (n.clone(), *w)).collect()
            }),
            keys: o.keys.as_ref().map(|k| {
                let k = k.iter().filter(|k| keep(k.0));
                k.map(|(n, k)| (n.clone(), k.clone())).collect()
            }),
            interpolation: o.interpolation,
            repeat: o.repeat,
        };
        each.push(part(id));
    }
    each.iter().try_for_each(|o| set_on(scene, cx, o, ch))
}

fn between(cx: &Ctx, asked: Option<Ease>) -> Result<Ease, ErrorInfo> {
    match asked {
        Some(Ease::Slerp) => {
            let m = "slerp applies to rotation tracks only";
            Err(cx.err(ErrorCode::InvalidValue, "interpolation", m))
        }
        way => Ok(way.unwrap_or(Ease::Linear)),
    }
}

/// A track of single numbers, each checked by `value` and held within `range`.
fn track(
    cx: &Ctx,
    field: &str,
    list: &[(i64, f64)],
    (way, repeat): (Ease, Option<u32>),
    range: [f64; 2],
    value: impl Fn(&str, f64) -> Result<f64, ErrorInfo>,
) -> Result<Track, ErrorInfo> {
    if list.len() > super::MAX_TRACK_KEYS {
        let m = format!("at most {} keys", super::MAX_TRACK_KEYS);
        return Err(cx.err(ErrorCode::InvalidValue, field, m));
    }
    let mut keys: Vec<(i64, Vec<f64>)> = Vec::with_capacity(list.len());
    for (i, (frame, v)) in list.iter().enumerate() {
        let v = value(&format!("{field}/{i}/1"), *v)?;
        let tick = frame.checked_mul(TICKS_PER_FRAME);
        let Some(tick) = tick.filter(|t| keys.last().is_none_or(|k| k.0 < *t)) else {
            let m = "key frames must rise";
            return Err(cx.err(ErrorCode::InvalidValue, &format!("{field}/{i}/0"), m));
        };
        keys.push((tick, vec![v]));
    }
    let mut keys = ease::eased(cx, field, keys, way, |_| 1)?;
    for v in keys.iter_mut().flat_map(|k| &mut k.1) {
        *v = v.clamp(range[0], range[1]);
    }
    let interpolation = ease::stored(way, false);
    let keys = ease::repeated(cx, keys, repeat, interpolation)?;
    Ok(Track {
        interpolation,
        keys,
    })
}

pub(super) fn node_fade(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeFade,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if !scene.nodes.contains_key(&o.node) {
        return Err(super::unknown(
            scene,
            cx,
            "node",
            &o.node,
            super::Kind::Node,
        ));
    }
    let way = (between(cx, o.interpolation)?, o.repeat);
    let (field, keys) = match (o.opacity, &o.keys) {
        (Some(v), None) => ("opacity", vec![(0, v)]),
        (None, Some(k)) => ("keys", k.clone()),
        _ => {
            let m = "give either opacity or keys";
            return Err(cx.err(ErrorCode::InvalidValue, "keys", m));
        }
    };
    let track = track(cx, field, &keys, way, [0.0, 1.0], |at, v| {
        if (0.0..=1.0).contains(&v) {
            return Ok(v + 0.0);
        }
        let at = if field == "opacity" { field } else { at };
        let m = "opacity goes from 0 (gone) to 1 (solid)";
        Err(cx.err(ErrorCode::InvalidValue, at, m))
    })?;
    if track.keys.iter().all(|k| k.1[0] == 1.0) {
        scene.fades.remove(&o.node);
    } else {
        scene.fades.insert(o.node.clone(), Arc::new(track));
    }
    ch.update(&o.node);
    Ok(())
}

fn set_on(scene: &mut Scene, cx: &Ctx, o: &p::ShapeSet, ch: &mut Changes) -> Result<(), ErrorInfo> {
    let mut node = Node::clone(&scene.nodes[&o.node]);
    let shapes = node
        .mesh
        .as_ref()
        .and_then(|m| scene.meshes[m].shapes.clone());
    let Some(shapes) = shapes else {
        let m = format!("the mesh of node '{}' has no shapes", o.node);
        return Err(cx
            .err(ErrorCode::InvalidValue, "node", m)
            .with_id(&o.node)
            .with_hint("Make them with mesh.shapes and give the node that mesh."));
    };
    if o.weights.is_none() && o.keys.is_none() {
        return Err(cx.err(ErrorCode::InvalidValue, "weights", "give weights or keys"));
    }
    let known = |field: &str, name: &str| {
        if shapes.contains_key(name) {
            return Ok(());
        }
        let m = format!("'{}' has no shape named '{name}'", o.node);
        let mut e = cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.node);
        e.candidates = suggest(name, shapes.keys().map(String::as_str));
        Err(e)
    };
    let weight = |field: &str, w: f64| {
        if (-2.0..=2.0).contains(&w) {
            return Ok(w + 0.0);
        }
        let m = "a weight must be within -2..2: 0 is off, 1 fully on";
        Err(cx.err(ErrorCode::InvalidValue, field, m))
    };
    for (name, w) in o.weights.iter().flatten() {
        let field = format!("weights/{name}");
        known(&field, name)?;
        match weight(&field, *w)? {
            0.0 => node.shapes.remove(name),
            w => node.shapes.insert(name.clone(), w),
        };
    }
    let way = (between(cx, o.interpolation)?, o.repeat);
    for (name, list) in o.keys.iter().flatten() {
        let field = format!("keys/{name}");
        known(&field, name)?;
        let slot = (o.node.clone(), name.clone());
        if list.is_empty() {
            scene.shape_tracks.remove(&slot);
            continue;
        }
        let track = track(cx, &field, list, way, [-2.0, 2.0], weight)?;
        scene.shape_tracks.insert(slot, Arc::new(track));
    }
    scene.nodes.insert(o.node.clone(), Arc::new(node));
    ch.update(&o.node);
    Ok(())
}

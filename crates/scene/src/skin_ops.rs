//! `skin.create` and `skin.delete`: bind a node's mesh to joint nodes.

use super::{new_id, require, unknown, Changes, Ctx};
use crate::eval::Pose;
use crate::model::{Kind, Scene, Skin, MAX_JOINTS};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, SkinWeights};
use glam::DVec3;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Inverse-distance power of the automatic envelope weights.
const ENVELOPE_POWER: i32 = 4;

pub(super) fn skin_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::SkinCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    require(scene, cx, "node", &o.node, Kind::Node)?;
    let node = scene.nodes[&o.node].clone();
    let Some(mesh_id) = node.mesh.clone() else {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "node",
                format!("node '{}' has no mesh to skin", o.node),
            )
            .with_id(&o.node));
    };
    if o.joints.is_empty() || o.joints.len() > MAX_JOINTS {
        return Err(cx
            .err(
                ErrorCode::InvalidValue,
                "joints",
                format!(
                    "a skin needs 1..={MAX_JOINTS} joints, got {}",
                    o.joints.len()
                ),
            )
            .with_id(&o.id));
    }
    let mut seen = BTreeSet::new();
    for (i, j) in o.joints.iter().enumerate() {
        require(scene, cx, &format!("joints/{i}"), j, Kind::Node)?;
        if !seen.insert(j.as_str()) {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    &format!("joints/{i}"),
                    format!("joint '{j}' is listed twice"),
                )
                .with_id(j));
        }
    }
    // The rest pose is the bind pose.
    let mut ids: Vec<&str> = o.joints.iter().map(String::as_str).collect();
    ids.push(&o.node);
    let pose =
        Pose::try_evaluate_nodes(scene, None, &ids).map_err(|e| super::constrained_read(cx, e))?;
    let mesh_world = pose.world[o.node.as_str()];
    let mut inverse_bind = Vec::with_capacity(o.joints.len());
    let mut heads = Vec::with_capacity(o.joints.len());
    for (i, j) in o.joints.iter().enumerate() {
        let jw = pose.world[j.as_str()];
        if jw.determinant().abs() < 1e-18 {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    &format!("joints/{i}"),
                    format!("joint '{j}' has a degenerate (zero-scale) rest transform"),
                )
                .with_id(j));
        }
        inverse_bind.push((jw.inverse() * mesh_world).to_cols_array());
        heads.push(jw.w_axis.truncate());
    }
    let asset = &scene.meshes[&mesh_id];
    if asset.moves.is_some() {
        let m = format!("mesh '{mesh_id}' already moves by itself, so it cannot follow joints");
        return Err(cx.err(ErrorCode::InvalidValue, "node", m).with_id(&o.node));
    }
    let bind_positions: Vec<DVec3> = asset
        .mesh
        .positions
        .iter()
        .map(|v| mesh_world.transform_point3(DVec3::from_array(*v)))
        .collect();
    let raw: Vec<Vec<(u32, f64)>> = match &o.weights {
        None => envelope(scene, &o.joints, &heads, &bind_positions),
        Some(SkinWeights::Mode(m)) if m == "envelope" => {
            envelope(scene, &o.joints, &heads, &bind_positions)
        }
        Some(SkinWeights::Mode(m)) => {
            return Err(cx
                .err(
                    ErrorCode::InvalidValue,
                    "weights",
                    format!("unknown weights mode '{m}'"),
                )
                .with_id(&o.id)
                .with_hint(
                    "Use \"envelope\", or one list of [joint_index, weight] pairs per vertex.",
                ))
        }
        Some(SkinWeights::Explicit(list)) => {
            if list.len() != bind_positions.len() {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        "weights",
                        format!(
                            "{} weight entries for a mesh with {} vertices",
                            list.len(),
                            bind_positions.len()
                        ),
                    )
                    .with_id(&o.id));
            }
            for (v, entry) in list.iter().enumerate() {
                for (k, &(j, w)) in entry.iter().enumerate() {
                    if j as usize >= o.joints.len() || !(0.0..=super::MAX_VALUE).contains(&w) {
                        return Err(cx
                            .err(
                                ErrorCode::InvalidValue,
                                &format!("weights/{v}/{k}"),
                                format!(
                                    "[{j}, {w}]: joint index must be < {} and weight 0..=1e12",
                                    o.joints.len()
                                ),
                            )
                            .with_id(&o.id));
                    }
                }
            }
            list.clone()
        }
    };
    let mut joint_indices = Vec::with_capacity(raw.len());
    let mut weights = Vec::with_capacity(raw.len());
    let mut dropped = 0usize;
    for (v, entry) in raw.iter().enumerate() {
        match normalise(entry) {
            Some((j, w, d)) => {
                joint_indices.push(j);
                weights.push(w);
                dropped += d as usize;
            }
            None => {
                return Err(cx
                    .err(
                        ErrorCode::InvalidValue,
                        &format!("weights/{v}"),
                        format!("vertex {v} has no positive weight"),
                    )
                    .with_id(&o.id))
            }
        }
    }
    if dropped > 0 {
        ch.warnings.push(format!(
            "skin.create '{}': {dropped} vertices had more than 4 influences; the 4 largest were kept",
            o.id
        ));
    }
    let skin = Skin::new(
        asset.hash.clone(),
        o.joints.clone(),
        inverse_bind,
        joint_indices,
        weights,
    );
    scene.skins.insert(o.id.clone(), Arc::new(skin));
    Arc::make_mut(scene.nodes.get_mut(&o.node).unwrap()).skin = Some(o.id.clone());
    ch.create(&o.id);
    ch.update(&o.node);
    Ok(())
}

pub(super) fn skin_delete(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::SkinDelete,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if scene.skins.remove(&o.id).is_none() {
        return Err(unknown(scene, cx, "id", &o.id, Kind::Skin));
    }
    let users: Vec<String> = scene
        .nodes
        .iter()
        .filter(|(_, n)| n.skin.as_deref() == Some(o.id.as_str()))
        .map(|(id, _)| id.clone())
        .collect();
    for id in users {
        Arc::make_mut(scene.nodes.get_mut(&id).unwrap()).skin = None;
        ch.update(&id);
    }
    ch.delete(&o.id);
    Ok(())
}

/// Largest four influences, normalised to sum 1, sorted by weight (ties by joint index).
/// Returns `None` if no weight is positive; the flag says influences were dropped.
pub(super) fn normalise(entry: &[(u32, f64)]) -> Option<([u16; 4], [f32; 4], bool)> {
    // Merge repeated joints first.
    let mut merged: Vec<(u32, f64)> = Vec::with_capacity(entry.len());
    for &(j, w) in entry {
        match merged.iter_mut().find(|(k, _)| *k == j) {
            Some(e) => e.1 += w,
            None => merged.push((j, w)),
        }
    }
    merged.retain(|(_, w)| *w > 0.0);
    merged.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let dropped = merged.len() > 4;
    merged.truncate(4);
    let sum: f64 = merged.iter().map(|e| e.1).sum();
    if sum <= 0.0 {
        return None;
    }
    let mut j = [0u16; 4];
    let mut w = [0f32; 4];
    for (k, (jj, ww)) in merged.iter().enumerate() {
        j[k] = *jj as u16;
        w[k] = (ww / sum) as f32;
    }
    Some((j, w, dropped))
}

/// Automatic weights: inverse distance (power 4) to each joint's bones, in bind space. A
/// joint has a bone to each joint that hangs from it (a pelvis to both hips and the spine);
/// the last of a chain has one that goes on as long again.
fn envelope(
    scene: &Scene,
    joints: &[String],
    heads: &[DVec3],
    positions: &[DVec3],
) -> Vec<Vec<(u32, f64)>> {
    let index = |id: &str| joints.iter().position(|j| j == id);
    // Nearest ancestor that is also a joint.
    let joint_parent: Vec<Option<usize>> = joints
        .iter()
        .map(|j| {
            let mut cur = scene.nodes[j].parent.as_deref();
            while let Some(c) = cur {
                if let Some(i) = index(c) {
                    return Some(i);
                }
                cur = scene.nodes.get(c).and_then(|n| n.parent.as_deref());
            }
            None
        })
        .collect();
    let tails: Vec<Vec<DVec3>> = (0..joints.len())
        .map(|i| {
            let children = (0..joints.len()).filter(|c| joint_parent[*c] == Some(i));
            let mut to: Vec<DVec3> = children.map(|c| heads[c]).collect();
            if to.is_empty() {
                let on = joint_parent[i].map_or(DVec3::ZERO, |p| heads[i] - heads[p]);
                to.push(heads[i] + on);
            }
            to
        })
        .collect();
    positions
        .iter()
        .map(|v| {
            let mut e: Vec<(u32, f64)> = (0..joints.len())
                .map(|i| {
                    let to = tails[i].iter();
                    let d = to.map(|t| segment_distance(*v, heads[i], *t));
                    let d = d.fold(f64::INFINITY, f64::min);
                    (i as u32, 1.0 / (d + 1e-9).powi(ENVELOPE_POWER))
                })
                .collect();
            e.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            // Four influences are kept. Measured from the fifth, the last of them has faded
            // to nothing where another takes its place, so no step shows in the mesh.
            let fifth = e.get(4).map_or(0.0, |f| f.1);
            e.truncate(4);
            if e[0].1 > fifth {
                e.iter_mut().for_each(|w| w.1 -= fifth);
            }
            e
        })
        .collect()
}

fn segment_distance(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + ab * t)).length()
}

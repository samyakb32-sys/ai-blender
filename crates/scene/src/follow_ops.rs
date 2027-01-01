//! `camera.move` with `follow`: a camera that goes along with a node.

use super::super::{require, Changes, Ctx};
use super::physics_ops::{frames_per_second, invalid, ranged, subtree};
use crate::eval::Pose;
use crate::model::{Camera, CameraKey, Kind, Scene, TICKS_PER_FRAME};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::{DQuat, DVec3};
use std::collections::BTreeSet;

/// As many frames as `character.move` makes at most.
const MAX_FRAMES: i64 = super::move_ops::MAX_FRAMES as i64;

/// What carries a node about: for a person, who walks inside a group that stands still, the
/// topmost joint.
pub(super) fn carrier(scene: &Scene, id: &str) -> String {
    let below = subtree(scene, id);
    let skins = below.iter().filter_map(|n| scene.nodes[n].skin.as_ref());
    let joints: BTreeSet<&String> = skins.flat_map(|s| &scene.skins[s].joints).collect();
    if joints.contains(&id.to_owned()) {
        return id.to_owned();
    }
    let depth = |j: &str| {
        let mut n = 0;
        let mut up = scene.nodes[j].parent.as_deref();
        while let Some(p) = up {
            n += 1;
            up = scene.nodes[p].parent.as_deref();
        }
        n
    };
    let top = joints.into_iter().min_by_key(|j| depth(j));
    top.cloned().unwrap_or_else(|| id.to_owned())
}

/// The average of what lies around `i`, near things most: it neither lags nor runs ahead.
fn smooth<T>(all: &[T], i: usize, sigma: f64) -> T
where
    T: Copy + std::iter::Sum<T> + std::ops::Mul<f64, Output = T>,
{
    if sigma <= 0.0 {
        return all[i];
    }
    let reach = (sigma * 3.0).ceil() as usize;
    let span = i.saturating_sub(reach)..(i + reach + 1).min(all.len());
    let share = |k: usize| (-0.5 * ((k as f64 - i as f64) / sigma).powi(2)).exp();
    let whole: f64 = span.clone().map(share).sum();
    span.map(|k| all[k] * (share(k) / whole)).sum()
}

pub fn keys(
    scene: &Scene,
    cx: &Ctx,
    cam: &Camera,
    o: &p::CameraMove,
    f: &p::CameraFollow,
    ch: &mut Changes,
) -> Result<Vec<CameraKey>, ErrorInfo> {
    require(scene, cx, "follow/node", &f.node, Kind::Node)?;
    let from = f.from.unwrap_or(0);
    let to = f.to.unwrap_or_else(|| {
        let tracks = scene.tracks.values().chain(scene.shape_tracks.values());
        let last = tracks.filter_map(|t| t.keys.last().map(|k| k.0)).max();
        let last = last.unwrap_or(0).div_euclid(TICKS_PER_FRAME);
        last.clamp(from.saturating_add(1), from.saturating_add(MAX_FRAMES))
    });
    let long = to
        .checked_sub(from)
        .filter(|n| (1..=MAX_FRAMES).contains(n) && from.unsigned_abs() <= 1_000_000);
    let Some(long) = long else {
        let m = format!("to must be 1 to {MAX_FRAMES} frames after from ({from}), got {to}");
        return Err(invalid(cx, "follow/to", &o.camera, m));
    };
    let calm = ranged(cx, "follow/smooth", f.smooth.unwrap_or(0.5), 5.0, &o.camera)?;
    let sigma = calm * frames_per_second(scene) / 2.0;
    let more = (sigma * 3.0).ceil() as i64;

    let who = carrier(scene, &f.node);
    let mut at = Vec::new();
    let mut turned: Vec<f64> = Vec::new();
    let mut first = DQuat::IDENTITY;
    for k in -more..=long + more {
        let frame = Some((from + k) as f64);
        let pose = Pose::try_evaluate_nodes(scene, frame, &[&who]).map_err(|mut e| {
            e.path = Some(format!("/ops/{}", cx.index));
            e.op_index = Some(cx.index);
            e
        })?;
        at.push(pose.world[&who].w_axis.truncate());
        if f.turn != Some(true) {
            continue;
        }
        let turn = pose.world_rotation(scene, &who);
        let last = turned.last().copied();
        if last.is_none() {
            first = turn.inverse();
        }
        // Which way it looks from above; upside down or lying it keeps what it had.
        let ahead = turn * first * DVec3::Z;
        let last = last.unwrap_or(0.0);
        let flat = ahead.x.hypot(ahead.z) > 0.2;
        let now = if flat { ahead.x.atan2(ahead.z) } else { last };
        let off = (now - last + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
        turned.push(last + off - std::f64::consts::PI);
    }
    if at.windows(2).all(|w| w[0] == w[1]) && turned.windows(2).all(|w| w[0] == w[1]) {
        ch.warnings.push(format!(
            "camera.move: '{}' stands still from frame {from} to {to}, so the camera does too; give it its motion first",
            f.node
        ));
    }
    let start = more as usize;
    let (eye, target) = (DVec3::from_array(cam.eye), DVec3::from_array(cam.target));
    let step = ((sigma / 3.0) as i64).clamp(1, 5);
    let mut frames: Vec<i64> = (0..long).step_by(step as usize).collect();
    frames.push(long);
    let origin = at[start];
    let key = |k: i64| {
        let i = start + k as usize;
        let here = smooth(&at, i, sigma);
        let turn = if turned.is_empty() {
            0.0
        } else {
            smooth(&turned, i, sigma) - turned[start]
        };
        let turn = DQuat::from_rotation_y(turn);
        CameraKey {
            ticks: (from + k) * TICKS_PER_FRAME,
            eye: (here + turn * (eye - origin)).to_array(),
            target: (here + turn * (target - origin)).to_array(),
            vertical_fov_deg: cam.vertical_fov_deg,
            ortho_height: cam.ortho_height,
            up: None,
        }
    };
    Ok(frames.into_iter().map(key).collect())
}

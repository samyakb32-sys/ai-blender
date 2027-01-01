//! Landing on things and staying there: `perch` in the steps of `character.move`. A bird finds
//! out how thick what it lands on is, sits across it and closes its toes round it.

use super::super::{require, Changes, Ctx};
use super::move_ops::{record, Moves};
use super::physics_ops::{
    frames_per_second, invalid, poses, ranged, skinned, subtree, triangles, vector, write_track,
};
use super::roam_ops::{reach, roam, smooth, Built};
use crate::eval::Pose;
use crate::model::{Kind, Scene};
use crate::stride::{turned, wrap};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_protocol::{self as p, ErrorInfo, MoveKind, MoveStep, Places, Spot, TrackPath};
use glam::{DMat4, DQuat, DVec3, Vec3};
use std::collections::{BTreeMap, BTreeSet};

const SIDES: [&str; 2] = ["l", "r"];
/// What points ahead, and the one toe that points back.
const GRIPS: [f64; 4] = [1.0, 1.0, 1.0, -1.0];

/// Where it sits.
#[derive(Clone, Copy)]
struct Roost {
    /// The middle between its feet, on top of what it sits on.
    at: DVec3,
    yaw: f64,
    /// How far it leans back on a slope.
    pitch: f64,
    /// The top below each foot, and how thick it is there: half its width.
    feet: [(DVec3, f64); 2],
}

/// The corners of a node's mesh in a pose.
fn corners(scene: &Scene, n: &str, pose: &Pose) -> Vec<DVec3> {
    let node = &scene.nodes[n];
    let Some(mesh) = node.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
        return Vec::new();
    };
    if node.skin.is_some() {
        return skinned(scene, n, pose);
    }
    let w = pose.world[n];
    let all = mesh.mesh.positions.iter();
    all.map(|q| w.transform_point3(DVec3::from_array(*q)))
        .collect()
}

/// The meshes near a point in a pose, as what rays hit.
fn near(scene: &Scene, pose: &Pose, nodes: &[String], q: DVec3, far: f64) -> Option<Bvh> {
    let (lo, hi) = (q - DVec3::splat(far), q + DVec3::splat(far));
    let mut tris = Vec::new();
    for n in nodes {
        let node = &scene.nodes[n];
        let Some(mesh) = node.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
            continue;
        };
        if !pose.world.contains_key(n) {
            continue;
        }
        let points = corners(scene, n, pose);
        for t in triangles(&mesh.mesh) {
            let [a, b, c] = t.map(|i| points[i as usize]);
            if a.max(b).max(c).cmplt(lo).any() || a.min(b).min(c).cmpgt(hi).any() {
                continue;
            }
            let [a, b, c] = [a, b, c].map(|v| (v - q).as_vec3());
            tris.push(Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            });
        }
    }
    (!tris.is_empty()).then(|| Bvh::new(&tris))
}

/// The top of it below a place, from `up` above it on.
fn top(tree: &Bvh, from: DVec3, q: DVec3, up: f64, deep: f64) -> Option<DVec3> {
    let org = (q - from + DVec3::Y * up).as_vec3();
    let hit = tree.trace(org, Vec3::NEG_Y, (up + deep) as f32, false, |_| true)?;
    Some(q + DVec3::Y * (up - f64::from(hit.t)))
}

/// What a bird with feet this long finds there: the way across it if it is thin, and half its
/// width; the middle of it.
fn feel(tree: &Bvh, from: DVec3, at: DVec3, toe: f64) -> Option<(DVec3, Option<(DVec3, f64)>)> {
    let q = top(tree, from, at, 2.0 * toe, 4.0 * toe)?;
    let ends = |way: DVec3| -> [f64; 2] {
        [1.0, -1.0].map(|s| {
            let step = 0.06 * toe;
            let held = |k: &i32| {
                let w = q + way * s * f64::from(*k) * step;
                top(tree, from, w, 1.0 * toe, 1.9 * toe).is_some_and(|t| t.y > q.y - 0.9 * toe)
            };
            f64::from((1..=40).take_while(held).last().unwrap_or(0)) * step
        })
    };
    let all = (0..16).map(|k| {
        let way = turned(f64::from(k) * std::f64::consts::PI / 16.0) * DVec3::Z;
        (way, ends(way))
    });
    let (way, [a, b]) = all.min_by(|a, b| (a.1[0] + a.1[1]).total_cmp(&(b.1[0] + b.1[1])))?;
    let half = (a + b) / 2.0 + 0.03 * toe;
    if half > 1.6 * toe {
        return Some((q, None));
    }
    let mid = q + way * (a - b) / 2.0;
    let mid = top(tree, from, mid, toe, 2.0 * toe).unwrap_or(mid);
    Some((mid, Some((way, half))))
}

struct Asked<'a> {
    /// The node it sits on, with what is below it.
    seat: Option<&'a str>,
    nodes: Vec<String>,
    /// The seat has no shape of its own: a joint of a body.
    joint: bool,
    /// The place asked for, as it is at `from`.
    to: Option<DVec3>,
}

/// The place on the seat in a pose; `to` in the pose of then.
fn spot(
    scene: &Scene,
    asked: &Asked,
    b: &Built,
    pose: &Pose,
    (to, come, face): (Option<DVec3>, f64, Option<DVec3>),
) -> Option<Roost> {
    let toe = toes(b);
    let aim = match (to, asked.seat) {
        (Some(q), _) => q,
        (None, Some(s)) => {
            let mut lo = DVec3::INFINITY;
            let mut hi = DVec3::NEG_INFINITY;
            for n in subtree(scene, s)
                .iter()
                .filter(|n| pose.world.contains_key(*n))
            {
                if scene.nodes[n].mesh.is_some() {
                    for q in corners(scene, n, pose) {
                        (lo, hi) = (lo.min(q), hi.max(q));
                    }
                }
            }
            if lo.x > hi.x {
                // A joint, or a mark: what is there. A bone is sat on towards its end: on top of
                // the shoulder, above the wrist.
                let q = pose.world[s].w_axis.truncate();
                match &scene.nodes[s].children[..] {
                    [next] if asked.joint => q.lerp(pose.world[next].w_axis.truncate(), 0.7),
                    _ => q,
                }
            } else {
                lo.midpoint(hi).with_y(hi.y)
            }
        }
        (None, None) => return None,
    };
    // The top of the whole thing may be elsewhere: from above down to it.
    let far = if to.is_some() { 4.0 * toe } else { 1e4 };
    let bare = to.is_none() && asked.joint;
    let first = near(scene, pose, &asked.nodes, aim, far).and_then(|tree| {
        if bare {
            // Out of the body from the joint within it, through what is worn over it.
            let mut q = aim;
            let step = 0.01 * toe;
            let gap = 2.5 * toe;
            let ahead = |q: DVec3, far: f64| {
                let org = (q - aim + DVec3::Y * step).as_vec3();
                let hit = tree.trace(org, Vec3::Y, far as f32, false, |_| true)?;
                Some(q + DVec3::Y * (step + f64::from(hit.t)))
            };
            q = ahead(q, 30.0 * toe)?;
            for _ in 0..20 {
                let Some(next) = ahead(q, gap) else { break };
                q = next;
            }
            return Some(q);
        }
        let up = if to.is_some() { 1.5 * toe } else { 3.0 * toe };
        top(
            &tree,
            aim,
            aim,
            up,
            if to.is_some() { 3.0 * toe } else { 1e4 },
        )
        .or_else(|| {
            // A ring, a basket, a heap with a gap: high up on it, as near to the middle as can be.
            if to.is_some() {
                return None;
            }
            let meshes = asked
                .nodes
                .iter()
                .filter(|n| scene.nodes[*n].mesh.is_some() && pose.world.contains_key(*n));
            let mut all: Vec<(f64, DVec3)> = meshes
                .flat_map(|n| corners(scene, n, pose))
                .map(|q| (aim.y - q.y + 0.3 * (q.x - aim.x).hypot(q.z - aim.z), q))
                .collect();
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            let beside = |k: i32| turned(f64::from(k) * 0.9) * DVec3::Z * (0.05 * toe);
            let tries = all
                .iter()
                .take(200)
                .flat_map(|(_, q)| (0..7).map(move |k| (q, k)));
            tries
                .filter_map(|(q, k)| top(&tree, aim, q.with_y(aim.y) + beside(k), up, 1e4))
                .next()
        })
    });
    let Some(first) = first else {
        // Nothing there to hold on to: the point itself.
        let at = to?;
        let yaw = face.map_or(come, |f| (f.x - at.x).atan2(f.z - at.z));
        return Some(Roost {
            at,
            yaw,
            pitch: 0.0,
            feet: set_down(b, at, yaw, &|_| None),
        });
    };
    let tree = near(scene, pose, &asked.nodes, first, 12.0 * toe)?;
    let (at, thin) = if grips(b) {
        feel(&tree, first, first, toe)?
    } else {
        (first, None)
    };
    let want = face.map_or(come, |f| (f.x - at.x).atan2(f.z - at.z));
    let yaw = match thin {
        Some((way, _)) => {
            let a = way.x.atan2(way.z);
            if wrap(a - want).abs() > std::f64::consts::FRAC_PI_2 {
                wrap(a + std::f64::consts::PI)
            } else {
                a
            }
        }
        None => want,
    };
    if !b.at.contains_key("toe_l") {
        return Some(astride(b, &tree, first, at, yaw));
    }
    let feet = set_down(b, at, yaw, &|q| {
        let (mid, thin) = match thin {
            Some(_) => feel(&tree, first, q, toe)?,
            None => (top(&tree, first, q, 2.0 * toe, 3.0 * toe)?, None),
        };
        Some((mid, thin.map_or(f64::INFINITY, |t| t.1)))
    });
    Some(Roost {
        at,
        yaw,
        pitch: 0.0,
        feet,
    })
}

/// On four legs or more: its middle over the top, leaning so that the feet in front and behind
/// come down on what is there.
fn astride(b: &Built, tree: &Bvh, from: DVec3, at: DVec3, yaw: f64) -> Roost {
    let low = b.at.values().filter(|q| q.y < 0.12 * b.tall);
    let (back, front) = low.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, c), q| {
        (a.min(q.z), c.max(q.z))
    });
    let (back, front) = if front > back {
        (back, front)
    } else {
        (0.0, 0.0)
    };
    let ahead = turned(yaw) * DVec3::Z;
    let half = (front - back) / 2.0;
    let high = |z: f64| {
        let q = top(tree, from, at + ahead * z, 0.8 * b.tall, 1.6 * b.tall);
        q.map_or(at.y - 0.5 * b.tall, |q| q.y)
    };
    let (f, h) = (high(half), high(-half));
    let pitch = if half > 1e-6 {
        ((f - h) / (2.0 * half)).atan().clamp(-0.6, 0.6)
    } else {
        0.0
    };
    // Its belly stays clear of the top.
    let level = ((f + h) / 2.0).clamp(at.y - 0.45 * b.tall, at.y + 0.1 * b.tall);
    let lean = turned(yaw) * DQuat::from_rotation_x(-pitch);
    let under = at.with_y(level) - lean * DVec3::Z * (front + back) / 2.0;
    Roost {
        at: under,
        yaw,
        pitch,
        feet: [(under, f64::INFINITY); 2],
    }
}

/// Each foot where it is as built, moved to what it finds there.
fn set_down(
    b: &Built,
    at: DVec3,
    yaw: f64,
    find: &dyn Fn(DVec3) -> Option<(DVec3, f64)>,
) -> [(DVec3, f64); 2] {
    SIDES.map(|s| {
        let out = b.at.get(&format!("toe_{s}")).map_or(0.0, |t| t.x);
        let q = at + turned(yaw) * DVec3::X * out;
        find(q).unwrap_or((q, f64::INFINITY))
    })
}

fn grips(b: &Built) -> bool {
    b.at.contains_key("grip_1_l")
}

/// How long its toes are, without the claw.
fn toes(b: &Built) -> f64 {
    match (b.at.get("grip_1_l"), b.at.get("toe_l")) {
        (Some(g), Some(t)) => (g.z - t.z).abs() / 0.45,
        _ => 0.2 * b.tall,
    }
}

/// How far the front of a toe bends down to lie against a round thing of this half width, its
/// back lying on top.
fn curl(half: f64, toe: f64) -> f64 {
    if !half.is_finite() {
        return 0.0;
    }
    let first = 0.45 * toe;
    let r = half + 0.1 * toe;
    (std::f64::consts::PI - 2.0 * (r / first).atan()).clamp(0.0, 2.0)
}

/// Another way to look every now and then, as birds do: -1 to 1.
fn glance(t: f64, seed: f64) -> f64 {
    let at = |k: f64| ((k * 12.9898 + seed).sin() * 43_758.545).rem_euclid(1.0) * 2.0 - 1.0;
    let k = (t / 1.1).floor();
    let x = smooth((t - k * 1.1) / 0.16);
    let before = if k < 1.0 { 0.0 } else { at(k - 1.0) };
    before + (at(k) - before) * x
}

/// One step of kind perch: there, and on it. The last frame of it.
pub(super) fn perch(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    from: i64,
    pre: &str,
    ch: &mut Changes,
) -> Result<i64, ErrorInfo> {
    let id = &o.character;
    let s = &o.steps[0];
    let b = Built::new(scene, cx, id, pre.to_owned())?;
    for (f, given) in [("arms", s.arms.is_some()), ("height", s.height.is_some())] {
        if given {
            let m = format!("a step of kind perch has no {f}");
            return Err(invalid(cx, &format!("steps/0/{f}"), id, m));
        }
    }
    let name = match (&s.seat, &s.to) {
        (Some(Spot::Of(n)), _) => Some(("steps/0/seat", n)),
        (None, Some(Places::Of(n))) => Some(("steps/0/to", n)),
        _ => None,
    };
    let point = match (&s.to, &s.seat) {
        (Some(Places::One(q)), _) => Some(vector(cx, "steps/0/to", *q, 1e5)?),
        (Some(Places::Many(_)), _) => {
            let m = "perch takes one point; fly to the others first";
            return Err(invalid(cx, "steps/0/to", id, m));
        }
        (_, Some(Spot::At(q))) => Some(vector(cx, "steps/0/seat", *q, 1e5)?),
        _ => None,
    };
    if name.is_none() && point.is_none() {
        let m = "perch needs a seat: the name of a node, or a point `to`";
        return Err(invalid(cx, "steps/0/seat", id, m));
    }
    let own: BTreeSet<String> = subtree(scene, id).into_iter().collect();
    let mine = |n: &String| own.contains(n) || b.joints.contains(n);
    let mut asked = Asked {
        seat: None,
        nodes: Vec::new(),
        joint: false,
        to: point,
    };
    if let Some((field, n)) = name {
        require(scene, cx, field, n, Kind::Node)?;
        let below = subtree(scene, n);
        if below.iter().any(mine) {
            let m = format!("'{n}' is itself or carries it");
            return Err(invalid(cx, field, id, m));
        }
        asked.seat = Some(n);
        asked.nodes = below;
    }
    if !asked.nodes.iter().any(|n| scene.nodes[n].mesh.is_some()) {
        // A joint, a mark or only a point: whatever there is to see.
        asked.joint = true;
        asked.nodes = scene.nodes.keys().filter(|n| !mine(n)).cloned().collect();
    }
    let seconds = ranged(cx, "steps/0/seconds", s.seconds.unwrap_or(2.0), 600.0, id)?;
    let fps = frames_per_second(scene);
    let (at, facing, _) = b.now(scene, cx, from)?;
    let (face, look) = {
        let mid = |s: &Option<Spot>, f: &str| -> Result<Option<DVec3>, ErrorInfo> {
            Ok(match s {
                None => None,
                Some(Spot::At(q)) => Some(vector(cx, &format!("steps/0/{f}"), *q, 1e5)?),
                Some(Spot::Of(n)) => {
                    require(scene, cx, &format!("steps/0/{f}"), n, Kind::Node)?;
                    let pose = poses(scene, cx, Some((from, from)), &[n.as_str()])?;
                    Some(pose.at(0).world[n].w_axis.truncate())
                }
            })
        };
        (mid(&s.face, "face")?, mid(&s.look, "look")?)
    };
    let all: Vec<String> = scene
        .nodes_in_order()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let nothing = || invalid(cx, "steps/0/seat", id, "there is nothing of it to sit on");
    // What it sits on may move: the point goes along with the node.
    let anchor = asked.seat.map(str::to_owned);
    let carried = |then: &Pose, now: &Pose| -> DMat4 {
        anchor
            .as_ref()
            .map_or(DMat4::IDENTITY, |n| now.world[n] * then.world[n].inverse())
    };
    let then = poses(scene, cx, Some((from, from)), &ids)?.at(0).clone();
    let come = |to: DVec3| {
        let d = to - at;
        if d.x.hypot(d.z) > 0.3 * b.tall {
            d.x.atan2(d.z)
        } else {
            facing
        }
    };
    let rough = point.unwrap_or_else(|| {
        anchor
            .as_ref()
            .map_or(at, |n| then.world[n].w_axis.truncate())
    });
    let mut roost =
        spot(scene, &asked, &b, &then, (asked.to, come(rough), face)).ok_or_else(nothing)?;
    let mut land = from;
    let there = roost.at.distance(at) < 0.2 * b.tall;
    if s.speed != Some(0.0) && !there {
        // From a little above and behind, so that it comes in the way it will sit.
        let long = (1.8 * b.tall).min(0.45 * roost.at.distance(at));
        let before = roost.at - turned(roost.yaw) * DVec3::Z * long + DVec3::Y * 0.22 * long;
        let mut way = vec![before, roost.at];
        let blocked = |a: DVec3, c: DVec3| -> Option<f64> {
            let mid = a.midpoint(c);
            let long = a.distance(c);
            let tree = near(scene, &then, &asked.nodes, mid, long)?;
            let up = DVec3::Y * 0.5 * b.tall;
            let hit = tree.trace(
                (a + up - mid).as_vec3(),
                ((c - a) / long.max(1e-9)).as_vec3(),
                (long * 0.98) as f32,
                false,
                |_| true,
            )?;
            Some(f64::from(hit.t) / long)
        };
        if let Some(x) = blocked(at, before).filter(|_| anchor.is_some()) {
            // A house: up in front of it, then over its edge.
            let high = before.y.max(at.y) + 0.5 * b.tall;
            let up = at.lerp(before, 0.5 * x).with_y(high);
            way.insert(0, up);
            if blocked(up, before).is_some() {
                ch.warnings.push(format!(
                    "character.move '{id}': '{}' is in its way; let it `fly` round it `to` some points first",
                    anchor.as_deref().unwrap_or_default()
                ));
            }
        }
        let own = p::CharacterMove {
            steps: vec![MoveStep {
                kind: MoveKind::Fly,
                to: Some(Places::Many(way.iter().map(DVec3::to_array).collect())),
                seconds: None,
                seat: None,
                face: None,
                look: None,
                ..s.clone()
            }],
            on: None,
            ..o.clone()
        };
        land = roam(scene, cx, &own, from, (pre.to_owned(), None), true, ch)?;
    }
    let count = ((seconds * fps).round() as i64).max(1);
    let film = poses(scene, cx, Some((land, land + count)), &ids)?;
    let first = film.at(0);
    let came = carried(&then, first);
    if anchor.is_some() && land > from {
        let now = came.transform_point3(roost.at);
        if now.distance(roost.at) > 0.1 * b.tall {
            ch.warnings.push(format!(
                "character.move '{id}': what it lands on moves {:.2} m while it flies there; it must hold still from frame {from} to {land}, or the bird sits on it from the start: speed 0",
                now.distance(roost.at)
            ));
        }
    }
    if land > from {
        let to = asked.to.map(|q| came.transform_point3(q));
        let yaw = roost.yaw;
        roost = spot(scene, &asked, &b, first, (to, yaw, face)).unwrap_or(roost);
    }

    // Everything as built, the feet on what they found, the toes round it.
    let toe = toes(&b);
    let hips = b.at["hips"];
    let two = ["hip_l", "knee_l", "foot_l", "toe_l"]
        .iter()
        .all(|n| b.at.contains_key(*n));
    let sole = b.at.get("toe_l").map_or(0.0, |t| t.y);
    let mut driven: Vec<String> = ["hips", "spine", "chest", "neck", "neck_2", "head"]
        .map(str::to_owned)
        .to_vec();
    driven.extend((1..=b.tail).map(|k| format!("tail_{k}")));
    let plain = driven.len();
    for s in SIDES {
        if two {
            driven.extend(["hip", "knee", "foot", "toe"].map(|n| format!("{n}_{s}")));
        }
        if grips(&b) {
            driven.extend((1..=4).map(|k| format!("grip_{k}_{s}")));
        }
    }
    let seed = id.bytes().fold(1.0, |s, c| (s * 7.3 + f64::from(c)) % 91.0);
    let bends = roost.feet.map(|(_, half)| curl(half, toe));
    // Thin things are held deep in the foot; then it squats a little.
    let squat = 0.07 * b.tall;
    let mut turns: Vec<Vec<DQuat>> = Vec::new();
    let mut path = Vec::new();
    for k in 0..=count {
        let pose = film.at(k as usize);
        let t = k as f64 / fps;
        let go = carried(first, pose);
        let front = go.transform_vector3(turned(roost.yaw) * DVec3::Z);
        let yaw = front.x.atan2(front.z);
        let body = turned(yaw) * DQuat::from_rotation_x(-roost.pitch);
        let end = (count as f64 / fps - t) / 0.25;
        let breath = 0.006 * b.tall * (t * 2.1).sin() * smooth(end);
        let feet = roost.feet.map(|f| go.transform_point3(f.0));
        let mid = go.transform_point3(roost.at);
        let low = if two { feet[0].y.min(feet[1].y) } else { mid.y };
        let up = body * (DVec3::Y * hips.y) - DVec3::Y * if two { squat } else { 0.0 };
        let hip = mid.with_y(low) + up + DVec3::Y * breath;
        let head = match look {
            Some(q) => {
                let d = q - (hip + body * (b.at["head"] - hips));
                let side = wrap(d.x.atan2(d.z) - yaw).clamp(-1.3, 1.3);
                let up = d.y.atan2(d.x.hypot(d.z)).clamp(-0.6, 0.6);
                let all = smooth(t / 0.4) * smooth(end);
                turned(yaw + side * all) * DQuat::from_rotation_x(-up * all)
            }
            None => {
                let g = glance(t, seed) * smooth(end);
                body * turned(0.8 * g) * DQuat::from_rotation_x(0.12 * glance(t, seed + 5.0))
            }
        };
        let mut row = vec![body; plain];
        row[3] = body.slerp(head, 0.25);
        row[4] = body.slerp(head, 0.6);
        row[5] = head;
        for (i, s) in SIDES.into_iter().enumerate() {
            if two {
                let leg = ["hip", "knee", "foot"].map(|n| b.at[&format!("{n}_{s}")]);
                let to = b.at[&format!("toe_{s}")];
                let ankle = feet[i] + body * (leg[2] - to) + DVec3::Y * sole;
                let back = body.inverse();
                let top = hip + body * (leg[0] - hips);
                let [u, l] = reach(leg, DVec3::ZERO, back * (ankle - top), DVec3::Z);
                row.extend([body * u, body * l, body, body]);
            }
            if grips(&b) {
                for (g, way) in GRIPS.iter().enumerate() {
                    let j = b.at[&format!("grip_{}_{s}", g + 1)] - b.at[&format!("toe_{s}")];
                    let across = DVec3::Y.cross(j.with_y(0.0)).normalize_or(DVec3::X * *way);
                    row.push(body * DQuat::from_axis_angle(across, bends[i]));
                }
            }
        }
        turns.push(row);
        path.push(hip);
    }
    let names: Vec<String> = driven.iter().map(|n| b.name(n)).collect();
    let order: BTreeMap<&str, usize> = names.iter().map(String::as_str).zip(0..).collect();
    let moves = Moves {
        rest: &b.rest,
        built: b.yaw,
        leg: b.tall,
        driven: names.clone(),
        // From how it came down; one that sits there from the start does so at once.
        before: (land > from || there).then_some(first),
        count: turns.len(),
        turn: &|j, f| turns[f][order[j.as_str()]],
        place: &|f| path[f],
        shift: None,
    };
    record(scene, cx, id, &moves, land, ch)?;
    ch.notes.push(format!(
        "character.move '{id}': perch: lands at frame {land}, sits until {} at [{:.2}, {:.2}, {:.2}]{}",
        land + count,
        roost.at.x,
        roost.at.y,
        roost.at.z,
        match roost.feet[0].1 {
            half if half.is_finite() && grips(&b) =>
                format!(", toes round {:.3} m", 2.0 * half),
            _ => String::new(),
        }
    ));
    Ok(land + count)
}

/// Opens the toes before it walks on.
pub(super) fn let_go(
    scene: &mut Scene,
    cx: &Ctx,
    pre: &str,
    from: i64,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let all: Vec<String> = SIDES
        .iter()
        .flat_map(|s| (1..=4).map(move |k| format!("{pre}_grip_{k}_{s}")))
        .filter(|j| scene.tracks.contains_key(&(j.clone(), TrackPath::Rotation)))
        .collect();
    if all.is_empty() {
        return Ok(());
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let now = poses(scene, cx, Some((from, from)), &ids)?.at(0).clone();
    for j in &all {
        let (a, b) = (
            DQuat::from_array(now.local[j].rotation),
            DQuat::from_array(scene.nodes[j].local.rotation),
        );
        let list: Vec<Vec<f64>> = (0..=6)
            .map(|k| a.slerp(b, smooth(f64::from(k) / 6.0)).to_array().to_vec())
            .collect();
        write_track(scene, j, TrackPath::Rotation, from, &list, 1e-5);
        ch.update(j);
    }
    Ok(())
}

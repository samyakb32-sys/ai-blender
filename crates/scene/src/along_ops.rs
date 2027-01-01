//! Along a path: outlines swept along it, copies spaced along it, and things that travel it.

use super::super::{finite, finite3, new_id, require, Changes, Ctx, MAX_FRAME};
use super::move_ops::{surface, MAX_FRAMES};
use super::physics_ops::{
    frames_per_second, invalid, poses, ranged, subtree, vector, way, write_track, write_tracks,
};
use super::{in_range, insert_along, positive, MAX_PATTERN, OUT_OF_RANGE};
use crate::model::{Kind, Scene};
use engine3d_geometry::bvh::Bvh;
use engine3d_geometry::path::{sweep, Course, Sweep};
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorInfo, PathTurn, TrackPath};
use glam::{DMat3, DMat4, DQuat, DVec2, DVec3, Vec3};
use std::collections::BTreeSet;

const MAX_POINTS: usize = 1000;
const MAX_FACES: usize = 2_000_000;
/// Metres a second for every second, setting off and braking.
const PICK_UP: f64 = 2.5;

fn course(
    cx: &Ctx,
    field: &str,
    path: &[[f64; 3]],
    smooth: Option<bool>,
    steps: u32,
) -> Result<Course, ErrorInfo> {
    let bad = |m: String| cx.err(p::ErrorCode::InvalidValue, field, m);
    if !(2..=MAX_POINTS).contains(&path.len()) {
        let m = format!("needs 2 to {MAX_POINTS} points, got {}", path.len());
        return Err(bad(m));
    }
    for (i, q) in path.iter().enumerate() {
        finite3(cx, &format!("{field}/{i}"), *q)?;
    }
    Course::new(path, smooth.unwrap_or(true), steps)
        .filter(|c| c.length() > 1e-9)
        .ok_or_else(|| bad("give at least two different points".into()))
}

pub fn mesh_sweep(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::MeshSweep,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    if !(3..=MAX_POINTS).contains(&o.outline.len()) {
        let m = format!("needs 3 to {MAX_POINTS} points, got {}", o.outline.len());
        return Err(invalid(cx, "outline", &o.id, m));
    }
    for (i, q) in o.outline.iter().enumerate() {
        for v in q {
            finite(cx, &format!("outline/{i}"), *v)?;
        }
    }
    let steps = o.steps.unwrap_or(24);
    if !(1..=64).contains(&steps) {
        let m = format!("steps must be 1..=64, got {steps}");
        return Err(invalid(cx, "steps", &o.id, m));
    }
    let way = course(cx, "path", &o.path, o.smooth, steps).map_err(|e| e.with_id(&o.id))?;
    let up = vector(cx, "up", o.up.unwrap_or([0.0, 1.0, 0.0]), 1e6)?;
    if up.length() < 1e-6 {
        return Err(invalid(cx, "up", &o.id, "give a direction"));
    }
    let twist = finite(cx, "twist_deg", o.twist_deg.unwrap_or(0.0))?;
    if way.closed() && o.dash.is_none() && twist % 360.0 != 0.0 {
        let m = "a closed path needs whole turns, so that the ends meet: 360, 720 ...";
        return Err(invalid(cx, "twist_deg", &o.id, m));
    }
    let sizes = o.sizes.clone().unwrap_or_default();
    if !sizes.is_empty() && sizes.len() != o.path.len() {
        let m = format!(
            "sizes has {} values for {} path points; give one each",
            sizes.len(),
            o.path.len()
        );
        return Err(invalid(cx, "sizes", &o.id, m));
    }
    for (i, v) in sizes.iter().enumerate() {
        positive(cx, &format!("sizes/{i}"), *v, &o.id)?;
    }
    let mut pieces = 1.0;
    if let Some([on, off]) = o.dash {
        positive(cx, "dash", on, &o.id)?;
        positive(cx, "dash", off, &o.id)?;
        pieces = (way.length() / (on + off)).ceil();
    }
    let around = o.outline.len() * if o.smooth_outline == Some(true) { 6 } else { 1 };
    let rows = o.path.len()
        * if o.smooth == Some(false) {
            1
        } else {
            steps as usize
        };
    let faces = (rows as f64 + pieces * 2.0) * around as f64;
    if faces > MAX_FACES as f64 {
        let m = format!("this would make about {faces:.0} faces; the limit is {MAX_FACES}");
        return Err(invalid(cx, "path", &o.id, m).with_hint("Use fewer steps or longer dashes."));
    }
    let shape = Sweep {
        outline: &o.outline,
        smooth_outline: o.smooth_outline.unwrap_or(false),
        up: up.normalize(),
        twist_deg: twist,
        sizes: &sizes,
        dash: o.dash,
    };
    let (mesh, folds) = sweep(&way, &shape).map_err(|e| {
        let out = invalid(cx, e.field, &o.id, e.message);
        match e.field {
            "up" => out.with_hint("For a path in an upright plane give the direction it faces, e.g. \"up\":[0,0,1]. For round things use mesh.tube."),
            _ => out,
        }
    })?;
    if let Some(i) = folds {
        ch.warnings.push(format!(
            "'{}' folds into itself near path point {i}: the bend there is tighter than the \
             outline is wide. Spread the points out, or use a narrower outline",
            o.id
        ));
    }
    if !in_range(&mesh) {
        return Err(invalid(cx, "", &o.id, OUT_OF_RANGE));
    }
    insert_along(scene, &o.id, mesh, None, ch);
    Ok(())
}

/// The way ahead as something that turns like this sees it.
fn ahead(turn: PathTurn, t: DVec3, before: DVec3) -> DVec3 {
    match turn {
        PathTurn::None => DVec3::Z,
        PathTurn::Full => t,
        PathTurn::Level => {
            let flat = DVec3::new(t.x, 0.0, t.z);
            if flat.length() > 0.02 {
                flat.normalize()
            } else {
                before
            }
        }
    }
}

/// Turn that takes +Z to `t` with +Y as far up as that allows.
fn facing(t: DVec3, up: DVec3) -> DQuat {
    let side = up.cross(t);
    let side = if side.length() > 1e-4 {
        side.normalize()
    } else {
        t.any_orthonormal_vector()
    };
    DQuat::from_mat3(&DMat3::from_cols(side, t.cross(side), t)).normalize()
}

/// Where the copies of a pattern along a path stand.
pub(super) fn spots(
    cx: &Ctx,
    field: &str,
    path: &[[f64; 3]],
    smooth: Option<bool>,
    count: Option<u32>,
    spacing: Option<f64>,
    turn: Option<PathTurn>,
) -> Result<Vec<DMat4>, ErrorInfo> {
    let c = course(cx, &format!("{field}/path"), path, smooth, 32)?;
    let bad = |f: &str, m: String| cx.err(p::ErrorCode::InvalidValue, &format!("{field}/{f}"), m);
    let (n, step) = match (count, spacing) {
        (Some(n), None) => {
            let gaps = if c.closed() { n } else { n.max(2) - 1 };
            (f64::from(n), c.length() / f64::from(gaps.max(1)))
        }
        (None, Some(s)) => {
            let s = finite(cx, &format!("{field}/spacing"), s)?;
            if s <= 0.0 {
                return Err(bad("spacing", format!("must be more than 0, got {s}")));
            }
            let fit = (c.length() / s + 1e-6).floor();
            // On a loop the last one keeps its distance from the first.
            (if c.closed() { fit.max(1.0) } else { fit + 1.0 }, s)
        }
        _ => return Err(bad("count", "give either `count` or `spacing`".into())),
    };
    if !(1.0..=MAX_PATTERN as f64).contains(&n) {
        return Err(bad(
            "count",
            format!("pattern has {n} instances; it must have 1 to {MAX_PATTERN}"),
        ));
    }
    let mut last = DVec3::Z;
    Ok((0..n as usize)
        .map(|i| {
            let s = step * i as f64;
            last = ahead(
                turn.unwrap_or(PathTurn::Level),
                c.way(s, (step * 0.1).min(c.length() * 0.01)),
                last,
            );
            DMat4::from_rotation_translation(facing(last, DVec3::Y), c.at(s))
        })
        .collect())
}

/// Metres travelled at every frame, and the most metres a second.
fn timing(length: f64, time: f64, ramp: f64, frames: i64, fps: f64) -> (Vec<f64>, f64) {
    let v = length / (time - ramp).max(1e-9);
    let gone = (0..=frames).map(|k| {
        let t = (k as f64 / fps).min(time);
        // Speed rises over `ramp`, stays, and falls again.
        if ramp <= 0.0 {
            v * t
        } else if t < ramp {
            v * t * t / (2.0 * ramp)
        } else if t <= time - ramp {
            v * (t - ramp / 2.0)
        } else {
            length - v * (time - t) * (time - t) / (2.0 * ramp)
        }
    });
    let mut gone: Vec<f64> = gone.collect();
    gone[frames as usize] = length;
    (gone, v)
}

/// A wheel as it stands in what it carries.
struct Wheel {
    id: String,
    radius: f64,
    /// Metres ahead of the origin of what it carries; it turns by this if it steers.
    ahead: Option<f64>,
    /// From the frame of what it carries to that of the wheel's parent.
    into: DQuat,
    local: DQuat,
    /// The fork that steers in its stead, with the same two turns.
    fork: Option<(String, DQuat, DQuat)>,
}

/// Which way the node's own front, up and left are.
fn own_axes(forward: DVec3) -> DMat3 {
    let up = if forward.y.abs() > 0.5 {
        DVec3::Z
    } else {
        DVec3::Y
    };
    DMat3::from_cols(up.cross(forward), up, forward)
}

/// The size of a node with everything below it, in its own axes: from and to.
fn extent(scene: &Scene, world: &DMat4, pose: &crate::eval::Pose, id: &str) -> [DVec3; 2] {
    let back = world.inverse();
    let mut b = [DVec3::INFINITY, DVec3::NEG_INFINITY];
    for n in subtree(scene, id) {
        let Some(m) = scene.nodes[&n].mesh.as_ref() else {
            continue;
        };
        let to = back * pose.world[&n];
        for q in &scene.meshes[m].mesh.positions {
            let q = to.transform_point3(DVec3::from_array(*q));
            b = [b[0].min(q), b[1].max(q)];
        }
    }
    b
}

fn wheels(
    scene: &Scene,
    cx: &Ctx,
    o: &p::NodeMove,
    axes: &DMat3,
    pose: &crate::eval::Pose,
    ch: &mut Changes,
) -> Result<Vec<Wheel>, ErrorInfo> {
    let below = subtree(scene, &o.id);
    // `car_wheel_*` is every node below it whose name starts so.
    let spelled = |list: Option<&[String]>| -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (i, n) in list.unwrap_or_default().iter().enumerate() {
            let some: Vec<String> = match n.strip_suffix('*') {
                Some(s) => below
                    .iter()
                    .filter(|b| b.starts_with(s) && **b != o.id)
                    .cloned()
                    .collect(),
                None => Vec::new(),
            };
            let some = if some.is_empty() {
                vec![n.clone()]
            } else {
                some
            };
            out.extend(some.into_iter().map(|s| (i, s)));
        }
        out
    };
    let list = spelled(o.wheels.as_deref());
    let steers = spelled(o.steers.as_deref());
    if let Some((i, s)) = steers.iter().find(|s| !list.iter().any(|w| w.1 == s.1)) {
        let m = format!("'{s}' is not one of the `wheels`");
        return Err(invalid(cx, &format!("steers/{i}"), &o.id, m));
    }
    let turn = |m: &DMat4| m.to_scale_rotation_translation().1;
    let carrier = &pose.world[&o.id];
    let mut out = Vec::new();
    for (i, id) in &list {
        let field = format!("wheels/{i}");
        require(scene, cx, &field, id, Kind::Node)?;
        if *id == o.id || !below.contains(id) {
            let m = format!("'{id}' is not below '{}'", o.id);
            let hint = "A wheel is a child node: give it \"parent\", with its origin at the hub.";
            return Err(invalid(cx, &field, id, m).with_hint(hint));
        }
        let hub = pose.world[id].w_axis.truncate();
        let left = turn(carrier) * axes.x_axis;
        // How far its mesh reaches from the axle.
        let (mut reach, mut middle, mut n) = (0.0f64, DVec3::ZERO, 0.0);
        for part in subtree(scene, id) {
            let Some(m) = scene.nodes[&part].mesh.as_ref() else {
                continue;
            };
            for q in &scene.meshes[m].mesh.positions {
                let d = pose.world[&part].transform_point3(DVec3::from_array(*q)) - hub;
                let d = d - left * d.dot(left);
                reach = reach.max(d.length());
                (middle, n) = (middle + d, n + 1.0);
            }
        }
        if reach < 1e-6 {
            let m = format!("'{id}' has no mesh to tell its size");
            return Err(invalid(cx, &field, id, m));
        }
        if (middle / n).length() > reach * 0.15 {
            ch.warnings.push(format!(
                "the origin of the wheel '{id}' is {:.2} m off the middle of its mesh, so it \
                 wobbles. Build the mesh around the origin and place the node at the hub",
                (middle / n).length()
            ));
        }
        let parent = scene.nodes[id].parent.as_ref().expect("below the node");
        let at = carrier.inverse().transform_point3(hub).dot(axes.z_axis);
        let into = |n: &str| (turn(&pose.world[n]).inverse() * turn(carrier)).normalize();
        // The front wheel of a bicycle turns with fork and handlebar.
        let fork = parent.ends_with("_steering") && below.contains(parent);
        let fork = fork.then(|| scene.nodes[parent].parent.as_ref()).flatten();
        let fork = fork.map(|up| {
            let own = DQuat::from_array(pose.local[parent].rotation);
            (parent.clone(), into(up), own)
        });
        out.push(Wheel {
            id: id.clone(),
            radius: reach,
            ahead: (fork.is_some() || steers.iter().any(|s| s.1 == *id)).then_some(at),
            fork,
            into: into(parent),
            local: DQuat::from_array(pose.local[id].rotation),
        });
    }
    Ok(out)
}

/// The ground below a point, looking down from this height (or from the sky).
pub(super) fn ground(on: &Bvh, x: f64, z: f64, from: Option<f64>) -> Option<f64> {
    let down = |x: f64, from: f64, z: f64| {
        let org = DVec3::new(x, from, z).as_vec3();
        on.trace(org, Vec3::NEG_Y, f32::MAX, false, |_| true)
            .map(|h| f64::from(org.y) - f64::from(h.t))
    };
    // Exactly along the side of a triangle it may slip through between two of them.
    let look = |from: f64| {
        let by = 2e-5 * x.abs().max(z.abs()).max(1.0);
        down(x, from, z).or_else(|| down(x + by, from, z + 0.7 * by))
    };
    match from {
        Some(y) => look(y),
        // Again from close by: from so far up it is only good to a few centimetres.
        None => look(1e6).and_then(|y| look(y + 1.0)),
    }
}

/// How much it turns to the left with every metre, `reach` from its middle to an axle.
fn bends(c: &Course, gone: &[f64], reach: f64) -> Vec<f64> {
    let flat = |v: DVec3| DVec2::new(v.z, v.x);
    let h = reach.max(c.length() * 0.004);
    let bend = |s: &f64| {
        let (a, b) = (flat(c.way(s - h, reach)), flat(c.way(s + h, reach)));
        a.perp_dot(b).atan2(a.dot(b)) / (2.0 * h)
    };
    gone.iter().map(bend).collect()
}

/// Turns the wheels as far as it goes and into its bends.
fn roll(
    scene: &mut Scene,
    wheels: &[Wheel],
    axes: &DMat3,
    from: i64,
    gone: &[f64],
    bends: &[f64],
    ch: &mut Changes,
) {
    for w in wheels {
        let steer = |bend: &f64| w.ahead.map_or(0.0, |a| (a * bend).atan());
        if let Some((fork, into, own)) = &w.fork {
            let turn = |bend: &f64| {
                let q = DQuat::from_axis_angle(axes.y_axis, steer(bend));
                (*into * q * into.inverse() * *own).to_array().to_vec()
            };
            let turns: Vec<Vec<f64>> = bends.iter().map(turn).collect();
            write_track(scene, fork, TrackPath::Rotation, from, &turns, 1e-5);
            ch.update(fork);
        }
        let mut last = DQuat::from_array([0.0; 4]);
        let turns: Vec<Vec<f64>> = gone
            .iter()
            .zip(bends)
            .map(|(s, bend)| {
                let roll = DQuat::from_axis_angle(axes.x_axis, s / w.radius);
                let steer = if w.fork.is_some() { 0.0 } else { steer(bend) };
                let q = DQuat::from_axis_angle(axes.y_axis, steer) * roll;
                let q = w.into * q * w.into.inverse() * w.local;
                last = if last.dot(q) < 0.0 { -q } else { q }.normalize();
                last.to_array().to_vec()
            })
            .collect();
        write_track(scene, &w.id, TrackPath::Rotation, from, &turns, 1e-5);
        ch.update(&w.id);
    }
}

/// What a car of a ready-made kind needs to drive.
pub(super) struct Drive {
    wheels: Vec<Wheel>,
}

impl Drive {
    /// Of a model that stands somewhere, its wheels named as `model.create` does.
    pub fn of(scene: &Scene, cx: &Ctx, id: &str, ch: &mut Changes) -> Result<Drive, ErrorInfo> {
        let ask = serde_json::json!({
            "id": id, "path": [[0, 0, 0], [0, 0, 1]],
            "wheels": [format!("{id}_wheel_*")], "steers": [format!("{id}_wheel_f*")],
        });
        let ask: p::NodeMove = serde_json::from_value(ask).expect("a valid op");
        let names = subtree(scene, id);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let pose = poses(scene, cx, None, &names)?;
        let wheels = wheels(scene, cx, &ask, &DMat3::IDENTITY, pose.at(0), ch)?;
        Ok(Drive { wheels })
    }

    /// The same for a copy of it.
    pub fn named(&self, old: &str, new: &str) -> Drive {
        let wheel = |w: &Wheel| Wheel {
            id: format!("{new}{}", &w.id[old.len()..]),
            fork: None,
            ..*w
        };
        Drive {
            wheels: self.wheels.iter().map(wheel).collect(),
        }
    }

    /// Lets it go along a path on the level, in the axes of its parent, as far as `gone` says for
    /// every frame from 0 on.
    pub fn go(
        &self,
        scene: &mut Scene,
        id: &str,
        path: &[[f64; 3]],
        gone: &[f64],
        reach: f64,
        ch: &mut Changes,
    ) {
        let Some(c) = Course::new(path, false, 1) else {
            return;
        };
        let place = |s: &f64| Place {
            at: c.at(*s),
            turn: facing(ahead(PathTurn::Level, c.way(*s, reach), DVec3::Z), DVec3::Y),
        };
        let places: Vec<Place> = gone.iter().map(place).collect();
        write_tracks(scene, id, 0, &places, 5.0);
        let bends = bends(&c, gone, reach);
        roll(scene, &self.wheels, &DMat3::IDENTITY, 0, gone, &bends, ch);
    }
}

pub fn node_move(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodeMove,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    require(scene, cx, "id", &o.id, Kind::Node)?;
    let id = o.id.as_str();
    let c = course(cx, "path", &o.path, o.smooth, 32).map_err(|e| e.with_id(id))?;
    let from = o.from.unwrap_or(0);
    if from.abs() > MAX_FRAME {
        return Err(invalid(cx, "from", id, "is too far away"));
    }
    let laps = positive(cx, "laps", o.laps.unwrap_or(1.0), id)?;
    if laps != 1.0 && !c.closed() {
        let m = "only a closed path has laps";
        let hint = "Make the last point of `path` equal to the first.";
        return Err(invalid(cx, "laps", id, m).with_hint(hint));
    }
    let fps = frames_per_second(scene);
    let length = c.length() * laps;
    let gentle = o.gentle.unwrap_or(!c.closed());
    let (time, ramp) = match (o.to, o.speed) {
        (Some(to), None) => {
            if to <= from || to > MAX_FRAME {
                let m = format!("must be later than `from` ({from}), got {to}");
                return Err(invalid(cx, "to", id, m));
            }
            let time = (to - from) as f64 / fps;
            // As long as it takes to reach the speed, but at most a third of the way.
            let v = length / time;
            (
                time,
                if gentle {
                    (v / PICK_UP).min(time / 3.0)
                } else {
                    0.0
                },
            )
        }
        (None, Some(v)) => {
            let v = positive(cx, "speed", v, id)?;
            let ramp = if gentle {
                (v / PICK_UP).min(length / v)
            } else {
                0.0
            };
            (length / v + ramp, ramp)
        }
        _ => {
            return Err(invalid(cx, "speed", id, "give either `speed` or `to`"));
        }
    };
    let frames = (time * fps).round().max(1.0);
    if frames > MAX_FRAMES as f64 {
        let m = format!("this takes {frames:.0} frames; the limit is {MAX_FRAMES}");
        return Err(invalid(cx, "path", id, m).with_hint("Raise the speed, or go a shorter way."));
    }
    let frames = frames as i64;
    let time = frames as f64 / fps;
    let offset = finite(cx, "offset", o.offset.unwrap_or(0.0))?;
    let lean = ranged(cx, "lean", o.lean.unwrap_or(0.0), 3.0, id)?;
    let turn = o.turn.unwrap_or(PathTurn::Full);

    let driven = scene
        .constraints
        .iter()
        .find(|(_, k)| k.on_node() && k.followers().contains(&id));
    if let Some((k, _)) = driven {
        let m = format!("node '{id}' is placed by the constraint '{k}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{k}\"}}.");
        return Err(invalid(cx, "id", id, m).with_hint(hint));
    }
    let below: BTreeSet<String> = subtree(scene, id).into_iter().collect();
    let names: Vec<&str> = below.iter().map(String::as_str).collect();
    let begin = poses(scene, cx, Some((from, from)), &names)?;
    let begin = begin.at(0);
    let axes = own_axes(way(o.forward.unwrap_or(p::Side::PlusZ)));
    let wheels = wheels(scene, cx, o, &axes, begin, ch)?;
    let [lo, hi] = extent(scene, &begin.world[id], begin, id);
    let (scale, still, _) = begin.world[id].to_scale_rotation_translation();
    let size = if lo.x <= hi.x {
        axes.transpose() * ((hi - lo) * scale)
    } else {
        DVec3::ZERO
    }
    .abs();
    let on = match &o.on {
        Some(on) => Some(surface(scene, cx, on, from, id, &below)?),
        None => None,
    };

    let (mut gone, most) = timing(length, time, ramp.min(time / 2.0), frames, fps);
    gone.iter_mut().for_each(|s| *s += offset);
    // It looks from its rear axle to the front one.
    let reach = (size.z * 0.3).max(c.length() * 1e-4).max(0.02);
    let speed = |k: usize| {
        let (a, b) = (k.saturating_sub(1), (k + 1).min(gone.len() - 1));
        (gone[b] - gone[a]) * fps / (b - a) as f64
    };
    let bends = bends(&c, &gone, reach);
    let mut leans: Vec<f64> = (0..gone.len())
        .map(|k| (speed(k).powi(2) * bends[k] / 9.81).atan() * lean)
        .collect();
    if lean > 0.0 {
        let w = (fps * 0.2).ceil() as usize;
        let sharp = leans.clone();
        for (k, v) in leans.iter_mut().enumerate() {
            let near = &sharp[k.saturating_sub(w)..(k + w + 1).min(sharp.len())];
            *v = near.iter().sum::<f64>() / near.len() as f64;
        }
    }

    let mut places = Vec::with_capacity(gone.len());
    let mut last = DVec3::Z;
    let mut top: Option<f64> = None;
    let mut off = 0usize;
    for (k, s) in gone.iter().enumerate() {
        let mut at = c.at(*s);
        let mut t = c.way(*s, reach);
        let mut up = DVec3::Y;
        if let Some(on) = &on {
            // Four points below it, like wheels.
            let flat = ahead(PathTurn::Level, t, last);
            let left = DVec3::Y.cross(flat);
            let (l, w) = ((size.z * 0.3).max(0.01), (size.x * 0.35).max(0.01));
            let high = top.map(|y| y + size.y.max(0.5) + l);
            let y = [(l, w), (l, -w), (-l, w), (-l, -w)].map(|(a, b)| {
                let q = at + flat * a + left * b;
                ground(on, q.x, q.z, high)
            });
            let found: Vec<f64> = y.iter().flatten().copied().collect();
            if found.is_empty() {
                off += 1;
                at.y += top.unwrap_or(0.0);
            } else {
                let mean = found.iter().sum::<f64>() / found.len() as f64;
                let y = y.map(|v| v.unwrap_or(mean));
                if turn == PathTurn::Full {
                    let rise = (y[0] + y[1] - y[2] - y[3]) / (4.0 * l);
                    let side = (y[0] + y[2] - y[1] - y[3]) / (4.0 * w);
                    t = (flat + DVec3::Y * rise).normalize();
                    up = t.cross((left + DVec3::Y * side).normalize());
                }
                at.y += mean;
                top = Some(mean);
            }
        }
        last = ahead(turn, t, last);
        let mut q = match turn {
            PathTurn::None => still,
            _ => facing(last, up) * DQuat::from_mat3(&axes.transpose()),
        };
        if lean > 0.0 {
            // Into the curve: over to the left when it turns left.
            q = DQuat::from_axis_angle(last, -leans[k]) * q;
        }
        places.push(Place { at, turn: q });
    }
    if off > 0 {
        ch.warnings.push(format!(
            "'{id}' is beside what it drives on in {off} of {} frames; it keeps its height there",
            gone.len()
        ));
    }

    if let Some(parent) = scene.nodes[id].parent.clone() {
        let to = from + frames;
        let pose = poses(scene, cx, Some((from, to)), &[parent.as_str()])?;
        for (k, place) in places.iter_mut().enumerate() {
            let w = pose.at(k).world[&parent];
            let (_, turn, _) = w.to_scale_rotation_translation();
            *place = Place {
                at: w.inverse().transform_point3(place.at),
                turn: (turn.inverse() * place.turn).normalize(),
            };
        }
    }
    write_tracks(scene, id, from, &places, size.max_element().max(0.1));
    ch.update(id);
    roll(scene, &wheels, &axes, from, &gone, &bends, ch);
    ch.notes.push(format!(
        "'{id}' goes {length:.2} m in frames {from}-{}, at {most:.2} m/s{}",
        from + frames,
        if ramp > 0.0 {
            " once it is under way"
        } else {
            ""
        }
    ));
    Ok(())
}

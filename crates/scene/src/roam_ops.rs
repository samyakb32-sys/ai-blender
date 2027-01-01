//! `character.move` for the creatures that neither people nor animals show the way: those on
//! six or eight legs, those without legs, and all that fly.

use super::super::{Changes, Ctx};
use super::move_ops::{floor, record, too_long, turn_of, Moves, MAX_FRAMES, MAX_POINTS};
use super::physics_ops::{frames_per_second, invalid, poses, ranged, subtree, vector, write_track};
use crate::eval::Pose;
use crate::model::Scene;
use crate::stride::{self, carried, turned, wrap, Ground, Posture};
use engine3d_protocol::{self as p, ErrorInfo, MoveKind, TrackPath};
use glam::{DQuat, DVec2, DVec3, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

const SIDES: [(&str, f64); 2] = [("l", 1.0), ("r", -1.0)];
const FINGERS: usize = 4;

/// How a creature gets about on the ground, where `people` and `animals` do not know it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    /// On six or eight legs.
    Many,
    /// Without legs.
    Snake,
}

pub(super) fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Nose down by an angle.
fn pitched(a: f64) -> DQuat {
    DQuat::from_rotation_x(a)
}

/// Everything below a node, joints that hold no skin as well.
fn below(scene: &Scene, id: &str) -> BTreeSet<String> {
    let mut all: BTreeSet<String> = subtree(scene, id).into_iter().collect();
    // Given one of its skins: the joints of that.
    let skins = all.iter().filter_map(|n| scene.nodes[n].skin.as_ref());
    let joints = skins
        .filter_map(|s| scene.skins.get(s))
        .flat_map(|s| s.joints.iter().cloned());
    let more: Vec<String> = joints.flat_map(|j| subtree(scene, &j)).collect();
    all.extend(more);
    all
}

/// The names of its joints begin with this, if one of them ends with `end`.
fn prefix(joints: &BTreeSet<String>, end: &str) -> Option<String> {
    let mut found = joints.iter().filter_map(|j| j.strip_suffix(end));
    let line = ["hips", "spine", "chest", "neck", "neck_2", "head"];
    let is = |p: &&str| line.iter().all(|n| joints.contains(&format!("{p}_{n}")));
    found.find(is).map(str::to_owned)
}

pub(super) fn sort(scene: &Scene, id: &str) -> Option<(String, Sort)> {
    let joints = below(scene, id);
    if let Some(pre) = prefix(&joints, "_leg_1_l") {
        return Some((pre, Sort::Many));
    }
    let pre = prefix(&joints, "_tail_1")?;
    let legs = ["hip_l", "thigh_l", "knee_l", "foot_l"];
    let any = legs.iter().any(|n| joints.contains(&format!("{pre}_{n}")));
    (!any).then_some((pre, Sort::Snake))
}

pub(super) fn wings(scene: &Scene, id: &str) -> Option<String> {
    prefix(&below(scene, id), "_wing_tip_1_l")
}

/// A creature as built, in its own directions: looking along +Z, its feet on the ground.
pub(super) struct Built {
    pre: String,
    pub(super) joints: BTreeSet<String>,
    pub(super) rest: Pose,
    /// The way it looks.
    pub(super) yaw: f64,
    pub(super) at: BTreeMap<String, DVec3>,
    pub(super) tail: usize,
    pub(super) tall: f64,
}

impl Built {
    pub(super) fn new(scene: &Scene, cx: &Ctx, id: &str, pre: String) -> Result<Self, ErrorInfo> {
        let joints = below(scene, id);
        let rest = Pose::evaluate_unconstrained(scene, None, &scene.nodes_in_order());
        let name = |n: &str| format!("{pre}_{n}");
        let w = |n: &str| rest.world[&name(n)].w_axis.truncate();
        let hips = rest.world[&name("hips")];
        let sizes = [hips.x_axis, hips.y_axis, hips.z_axis].map(|c| c.truncate().length());
        let small = sizes.iter().copied().fold(f64::INFINITY, f64::min);
        let large = sizes.iter().copied().fold(0.0, f64::max);
        let upright = hips.y_axis.truncate().normalize_or(DVec3::Y).y > 0.999;
        if large > small * 1.001 || !upright || small <= 1e-6 {
            let m = format!("'{id}' must stand upright and have one scale for all three axes");
            return Err(invalid(cx, "character", id, m)
                .with_hint("Take the turn and the scale off the nodes above its hips."));
        }
        // Built looking along +Z: what its hips are turned by is the way it looks.
        let z = hips.z_axis.truncate();
        let yaw = z.x.atan2(z.z);
        let tail = (1..)
            .take_while(|k| joints.contains(&name(&format!("tail_{k}"))))
            .count();
        // It was built on the ground of the node above its hips.
        let ground = scene.nodes[&name("hips")]
            .parent
            .as_ref()
            .map_or(0.0, |q| rest.world[q].w_axis.y);
        let from = w("hips").with_y(ground);
        let back = turned(-yaw);
        let at: BTreeMap<String, DVec3> = joints
            .iter()
            .filter_map(|j| {
                let n = j.strip_prefix(&pre)?.strip_prefix('_')?;
                Some((n.to_owned(), back * (w(n) - from)))
            })
            .collect();
        let end = at.get(&format!("tail_{tail}")).copied();
        let long = end.map_or(0.0, |e| at["chest"].distance(e));
        // One that lies on the ground is as quick as it is long.
        let tall = at["hips"].y.max(0.07 * long);
        Ok(Self {
            pre,
            joints,
            rest,
            yaw,
            at,
            tail,
            tall,
        })
    }

    pub(super) fn name(&self, n: &str) -> String {
        format!("{}_{n}", self.pre)
    }

    /// Where it is at a frame: the ground below its hips, the way it looks, how it stands.
    /// How a joint is turned in a pose, from the one it was built in looking along +Z.
    pub(super) fn turn(&self, pose: &Pose, n: &str) -> DQuat {
        let j = self.name(n);
        turn_of(&pose.world[&j]) * turn_of(&self.rest.world[&j]).inverse() * turned(self.yaw)
    }

    pub(super) fn now(
        &self,
        scene: &Scene,
        cx: &Ctx,
        from: i64,
    ) -> Result<(DVec3, f64, Pose), ErrorInfo> {
        let names: Vec<&str> = scene.nodes_in_order();
        let now = poses(scene, cx, Some((from, from)), &names)?.at(0).clone();
        let hips = self.name("hips");
        let turn = turn_of(&now.world[&hips]) * turn_of(&self.rest.world[&hips]).inverse();
        let d = turn * turned(self.yaw) * DVec3::Z;
        let yaw = if d.x.hypot(d.z) > 0.1 {
            d.x.atan2(d.z)
        } else {
            self.yaw
        };
        let at = now.world[&hips].w_axis.truncate() - DVec3::Y * self.at["hips"].y;
        Ok((at, yaw, now))
    }
}

/// One thing it does.
enum Act {
    /// Stays for a time.
    Stay(f64),
    Go {
        way: Vec<DVec3>,
        speed: f64,
        /// How high above the straight way.
        arc: f64,
    },
}

struct Step {
    act: Act,
    face: Option<f64>,
    look: Option<DVec3>,
}

/// How it is at a frame.
#[derive(Clone, Copy)]
struct Moment {
    /// On the ground, or where its feet would be in the air.
    at: DVec3,
    yaw: f64,
    /// Along its way, metres per second.
    speed: f64,
    climb: f64,
    /// How far it has come, turns included.
    gone: f64,
    look: Option<DVec3>,
}

struct Trip {
    all: Vec<Moment>,
    /// First and last frame of each step.
    spans: Vec<(usize, usize)>,
    /// The way it takes on the level, point by point, and how far each is.
    way: Vec<(DVec3, f64)>,
}

/// What is asked for, checked, with what was left out filled in.
fn plan(
    cx: &Ctx,
    o: &p::CharacterMove,
    tall: f64,
    (mut at, mut yaw): (DVec3, f64),
    fps: f64,
    (flies, starts): (bool, bool),
    ground: &dyn Fn(DVec3) -> Option<f64>,
) -> Result<Vec<Step>, ErrorInfo> {
    let id = &o.character;
    let flat = |a: DVec3| DVec2::new(a.x, a.z);
    let mut out = Vec::with_capacity(o.steps.len());
    let mut time = 0.0;
    for (i, s) in o.steps.iter().enumerate() {
        let field = |f: &str| format!("steps/{i}/{f}");
        let kind = format!("{:?}", s.kind).to_lowercase();
        let goes = match s.kind {
            MoveKind::Walk | MoveKind::Run => !flies,
            MoveKind::Fly => flies,
            MoveKind::Stand => false,
            _ => {
                let m = format!("this creature does not {kind}");
                return Err(invalid(cx, &field("kind"), id, m)
                    .with_hint("It has walk, run and stand, and fly with wings."));
            }
        };
        for (f, given, fits) in [
            ("to", s.to.is_some(), goes),
            ("speed", s.speed.is_some(), goes),
            ("height", s.height.is_some(), flies),
            ("face", s.face.is_some(), !goes),
            ("arms", s.arms.is_some(), false),
            ("seat", s.seat.is_some(), false),
        ] {
            if given && !fits {
                let m = format!("a step of kind {kind} of this creature has no {f}");
                return Err(invalid(cx, &field(f), id, m));
            }
        }
        let mut to = Vec::new();
        match &s.to {
            // Names have become points by now.
            None | Some(p::Places::Of(_)) => {}
            Some(p::Places::One(q)) => to.push(vector(cx, &field("to"), *q, 1e5)?),
            Some(p::Places::Many(all)) => {
                if all.is_empty() || all.len() > MAX_POINTS {
                    let m = format!("to needs 1 to {MAX_POINTS} points, got {}", all.len());
                    return Err(invalid(cx, &field("to"), id, m));
                }
                for (k, q) in all.iter().enumerate() {
                    to.push(vector(cx, &field(&format!("to/{k}")), *q, 1e5)?);
                }
            }
        }
        if flies {
            // On land heights count from the ground.
            for q in &mut to {
                q.y += ground(*q).unwrap_or(0.0);
            }
        }
        let face = match s.face.as_ref().and_then(p::Spot::point) {
            None => None,
            Some(f) => {
                let d = flat(vector(cx, &field("face"), f, 1e5)? - at);
                (d.length() > 1e-6).then(|| d.x.atan2(d.y))
            }
        };
        yaw = face.unwrap_or(yaw);
        let seconds =
            |usual: f64| ranged(cx, &field("seconds"), s.seconds.unwrap_or(usual), 600.0, id);
        let act = if goes {
            // Shares of the speed of a thing falling from its height.
            let [least, usual, most] = match s.kind {
                MoveKind::Walk => [0.02, 0.3, 1.0],
                MoveKind::Run => [0.3, 0.9, 5.0],
                _ => [0.0, 1.5, 15.0],
            }
            .map(|x| x * (2.0 * 9.81 * tall).sqrt());
            let speed = s.speed.unwrap_or(usual);
            if !speed.is_finite() || !(least * 0.999..=most * 1.001).contains(&speed) {
                let m = format!(
                    "this creature has {least:.2} to {most:.2} m/s for {kind}, got {speed}"
                );
                return Err(invalid(cx, &field("speed"), id, m));
            }
            let high = s.height.unwrap_or(0.0);
            if !high.is_finite() || high.abs() > 1e4 {
                return Err(invalid(cx, &field("height"), id, "must be within 10000 m"));
            }
            if to.is_empty() {
                let time = seconds(3.0)?;
                let up = match s.height {
                    Some(h) => h,
                    None if flies && starts && i == 0 => 1.6 * tall,
                    None => 0.0,
                };
                let end = at + turned(yaw) * DVec3::Z * speed * time + DVec3::Y * up;
                if flies && end.distance(at) < 0.05 * tall {
                    // Hovers.
                    Act::Stay(time)
                } else {
                    at = end;
                    Act::Go {
                        way: vec![end],
                        speed: if flies {
                            speed.max(up.abs() / time.max(0.1)).max(0.1 * tall)
                        } else {
                            speed
                        },
                        arc: 0.0,
                    }
                }
            } else {
                if s.seconds.is_some() {
                    let m = "give to or seconds, not both: the way and the speed tell the time";
                    return Err(invalid(cx, &field("seconds"), id, m));
                }
                if speed <= 0.0 {
                    return Err(invalid(cx, &field("speed"), id, "must be more than 0"));
                }
                let from = at;
                let mut long = 0.0;
                for q in &to {
                    let d = flat(*q - at);
                    long += if flies { q.distance(at) } else { d.length() };
                    if d.length() > 1e-3 * tall {
                        yaw = d.x.atan2(d.y);
                    }
                    at = *q;
                }
                if long < 0.1 * tall {
                    let m = format!("it is there already: step {i} goes nowhere");
                    return Err(invalid(cx, &field("to"), id, m));
                }
                let level = to.iter().all(|q| (q.y - from.y).abs() < 0.3 * tall);
                let arc = match s.height {
                    Some(h) => h,
                    None if flies && starts && i == 0 && level => {
                        (0.3 * long).clamp(0.5 * tall, 4.0 * tall)
                    }
                    None => 0.0,
                };
                time += (long + 2.0 * arc.abs()) / speed;
                Act::Go {
                    way: to,
                    speed,
                    arc,
                }
            }
        } else {
            Act::Stay(seconds(1.0)?)
        };
        time += s.seconds.unwrap_or(0.0);
        if time * fps > MAX_FRAMES as f64 {
            return Err(too_long(cx, id));
        }
        let look = s.look.as_ref().and_then(p::Spot::point);
        let look = look.map(|q| vector(cx, &field("look"), q, 1e5));
        out.push(Step {
            act,
            face,
            look: look.transpose()?,
        });
    }
    Ok(out)
}

/// What tells one creature's way from another's.
struct Manner {
    tall: f64,
    /// It cannot turn on the spot: it needs this much room ahead.
    room: f64,
    /// Radians per second.
    turns: f64,
    /// Seconds to its full speed.
    starts: f64,
}

/// Where it is, frame by frame. `None`: too long.
fn travel(steps: &[Step], from: (DVec3, f64), m: &Manner, fps: f64) -> Option<Trip> {
    let dt = 1.0 / fps;
    let flat = |a: DVec3| DVec2::new(a.x, a.z);
    let mut now = Moment {
        at: from.0,
        yaw: from.1,
        speed: 0.0,
        climb: 0.0,
        gone: 0.0,
        look: None,
    };
    let mut trip = Trip {
        all: vec![now],
        spans: Vec::new(),
        way: vec![(now.at, 0.0)],
    };
    let mut far = 0.0;
    for (i, s) in steps.iter().enumerate() {
        let first = trip.all.len() - 1;
        now.look = s.look;
        match &s.act {
            Act::Stay(seconds) => {
                let turn = s.face.map_or(0.0, |f| wrap(f - now.yaw));
                let time = seconds.max(1.6 * turn.abs() / m.turns);
                let n = ((time * fps).round() as usize).max(1);
                let (yaw, gone) = (now.yaw, now.gone);
                for k in 1..=n {
                    let x = smooth(k as f64 * dt / (1.5 * turn.abs() / m.turns).max(1e-9));
                    now.yaw = yaw + turn * x;
                    now.gone = gone + turn.abs() * x * 0.8 * m.tall;
                    now.speed = 0.0;
                    now.climb = 0.0;
                    trip.all.push(now);
                    if trip.all.len() > MAX_FRAMES {
                        return None;
                    }
                }
            }
            Act::Go { way, speed, arc } => {
                let mut points = vec![now.at];
                let ahead = turned(now.yaw) * DVec3::Z;
                let first_way = flat(way[0] - now.at).normalize_or_zero();
                if m.room > 0.0 && first_way.dot(flat(ahead)) < 0.8 && first_way != DVec2::ZERO {
                    let mut q = now.at + ahead * m.room;
                    q.y = mix(now.at.y, way[0].y, 0.2);
                    points.push(q);
                }
                points.extend(way);
                // In the air there are no stairs to keep to: it sweeps round its points.
                let level: Vec<DVec3> = if m.room > 0.0 {
                    points.iter().map(|p| p.with_y(0.0)).collect()
                } else {
                    points.clone()
                };
                let (line, at) = stride::curve(&level, m.tall.max(0.5 * m.room), 1.0);
                // Heights: at rest at each point, and the arc on top.
                let mut line = line;
                let count = (line.len() - 1).max(1) as f64;
                for (k, q) in line.iter_mut().enumerate() {
                    let k = k as f64;
                    let j = at.partition_point(|a| *a <= k).clamp(1, at.len() - 1);
                    let x = (k - at[j - 1]) / (at[j] - at[j - 1]).max(1e-9);
                    let x = if *arc == 0.0 && points[j - 1].y == points[j].y {
                        0.0
                    } else {
                        smooth(x)
                    };
                    let up = smooth(k / count / 0.4) * smooth((1.0 - k / count) / 0.4);
                    q.y = mix(points[j - 1].y, points[j].y, x) + arc * up;
                }
                let mut long = vec![0.0];
                for w in line.windows(2) {
                    long.push(long[long.len() - 1] + w[0].distance(w[1]));
                }
                let total = long[long.len() - 1].max(1e-9);
                for (q, l) in line.iter().zip(&long).skip(1) {
                    trip.way.push((*q, far + l));
                }
                let on = |s: f64| -> (DVec3, DVec3) {
                    let j = long.partition_point(|l| *l <= s).clamp(1, long.len() - 1);
                    let x = (s - long[j - 1]) / (long[j] - long[j - 1]).max(1e-12);
                    let (a, b) = (line[j - 1], line[j]);
                    (a.lerp(b, x.clamp(0.0, 1.0)), b - a)
                };
                let end = match steps.get(i + 1).map(|n| &n.act) {
                    Some(Act::Go { speed: next, .. }) => speed.min(*next),
                    _ => 0.0,
                };
                let push = speed / m.starts;
                let (mut s, mut v) = (0.0, now.speed.min(*speed));
                while s < total - 1e-9 {
                    let (_, d) = on((s + 0.15 * m.tall).min(total));
                    let turn = if flat(d).length() > 1e-9 {
                        wrap(d.x.atan2(d.z) - now.yaw)
                    } else {
                        0.0
                    };
                    let most = m.turns * dt;
                    let turn = (turn * (1.0 - (-8.0 * dt).exp())).clamp(-most, most);
                    now.yaw += turn;
                    let brake = (end * end + 2.0 * push * (total - s)).sqrt();
                    v = (v + push * dt).min(*speed).min(brake).max(0.04 * speed);
                    let was = now.at;
                    s = (s + v * dt).min(total);
                    now.at = on(s).0;
                    now.speed = v;
                    now.climb = (now.at.y - was.y) / dt;
                    now.gone += flat(now.at - was).length() + turn.abs() * 0.3 * m.tall;
                    trip.all.push(now);
                    if trip.all.len() > MAX_FRAMES {
                        return None;
                    }
                }
                far += total;
                if end == 0.0 {
                    now.speed = 0.0;
                }
            }
        }
        trip.spans.push((first, trip.all.len() - 1));
    }
    Some(trip)
}

/// Takes the corners off a way through the air; where it begins and ends stays.
fn rounded(trip: &mut Trip, fps: f64) {
    let reach = (0.13 * fps).round() as usize;
    for _ in 0..2 {
        let was: Vec<DVec3> = trip.all.iter().map(|m| m.at).collect();
        for (k, m) in trip.all.iter_mut().enumerate() {
            let r = reach.min(k).min(was.len() - 1 - k);
            let near = &was[k - r..=k + r];
            m.at = near.iter().sum::<DVec3>() / near.len() as f64;
        }
    }
    for k in 1..trip.all.len() {
        trip.all[k].climb = (trip.all[k].at.y - trip.all[k - 1].at.y) * fps;
    }
}

/// The turns of all joints and the place of the hips, frame by frame.
struct Frames {
    driven: Vec<String>,
    turns: Vec<Vec<DQuat>>,
    place: Vec<DVec3>,
}

/// How the head turns to what it looks at.
fn gaze(m: &Moment, eyes: DVec3, most: f64) -> DQuat {
    let Some(q) = m.look else {
        return turned(m.yaw);
    };
    let d = q - eyes;
    let side = wrap(d.x.atan2(d.z) - m.yaw).clamp(-most, most);
    let up = d.y.atan2(d.x.hypot(d.z)).clamp(-0.7, 0.7);
    turned(m.yaw + side) * pitched(-up)
}

/// Rounds off a row of turns.
fn soft(all: &mut [DQuat], reach: usize) {
    if all.len() < 2 || reach == 0 {
        return;
    }
    for _ in 0..2 {
        let was = all.to_vec();
        for (k, q) in all.iter_mut().enumerate() {
            let near = &was[k.saturating_sub(reach)..(k + reach + 1).min(was.len())];
            let sum = near.iter().fold(glam::DVec4::ZERO, |s, n| {
                let v = glam::DVec4::from(*n);
                s + if n.dot(was[k]) < 0.0 { -v } else { v }
            });
            *q = DQuat::from_vec4(sum.normalize_or(glam::DVec4::W));
        }
    }
}

/// Bends a leg of two bones so that it ends at a point, its knee upwards.
pub(super) fn reach(leg: [DVec3; 3], top: DVec3, end: DVec3, up: DVec3) -> [DQuat; 2] {
    let (u, l) = (leg[1] - leg[0], leg[2] - leg[1]);
    let (a, b) = (u.length(), l.length());
    let far = (end - top)
        .length()
        .clamp((a - b).abs() * 1.001 + 1e-9, (a + b) * 0.9999);
    let to = (end - top).normalize_or(DVec3::NEG_Y);
    let out = (up - to * up.dot(to)).normalize_or(to.any_orthonormal_vector());
    let c = ((a * a + far * far - b * b) / (2.0 * a * far)).clamp(-1.0, 1.0);
    let upper = to * c + out * (1.0 - c * c).max(0.0).sqrt();
    let lower = to * far - upper * a;
    let (was, is) = (u.cross(l), upper.cross(lower));
    [
        carried((u, was), (upper, is)),
        carried((l, was), (lower, is)),
    ]
}

const HELD: f64 = 0.64;

/// On six or eight legs: one half of them carries while the other goes ahead.
fn crawl(b: &Built, trip: &Trip, floor: &dyn Fn(DVec3) -> f64, fps: f64) -> Frames {
    let all = &trip.all;
    let n = all.len();
    let pairs = (1..)
        .take_while(|k| b.at.contains_key(&format!("leg_{k}_l")))
        .count();
    let hips = b.at["hips"];
    let mut driven: Vec<String> = ["hips", "spine", "chest", "neck", "neck_2", "head"]
        .map(str::to_owned)
        .to_vec();
    driven.extend((1..=b.tail).map(|k| format!("tail_{k}")));
    let mut legs = Vec::new();
    for k in 1..=pairs {
        for (s, (side, _)) in SIDES.iter().enumerate() {
            let names = ["", "knee_", "tip_"].map(|w| format!("leg_{k}_{w}{side}"));
            let at = [&names[0], &names[1], &names[2]].map(|j| b.at[j]);
            driven.extend([names[0].clone(), names[1].clone()]);
            // Neighbours take turns, from the back to the front.
            let begin = ((k + s) % 2) as f64 * 0.5 + 0.06 * (k - 1) as f64;
            legs.push((at, begin.fract()));
        }
    }
    let long = legs
        .iter()
        .map(|(l, _)| l[0].distance(l[1]) + l[1].distance(l[2]))
        .sum::<f64>()
        / legs.len() as f64;
    // Quicker: longer steps.
    let mut phase = vec![0.0];
    for w in all.windows(2) {
        let v = w[1].speed / (9.81 * long).sqrt();
        let step = long * (0.36 + 0.5 * v.sqrt()).min(0.95);
        phase.push(phase[phase.len() - 1] + (w[1].gone - w[0].gone) / step);
    }
    let end = phase[n - 1];
    // How it is when it has come so far in its steps.
    let when = |x: f64| -> Moment {
        let j = phase.partition_point(|q| *q <= x).clamp(1, n.max(2) - 1);
        if n < 2 {
            return all[0];
        }
        let t = ((x - phase[j - 1]) / (phase[j] - phase[j - 1]).max(1e-12)).clamp(0.0, 1.0);
        let (p, q) = (&all[j - 1], &all[j]);
        Moment {
            at: p.at.lerp(q.at, t),
            yaw: mix(p.yaw, q.yaw, t),
            ..*q
        }
    };
    let print = |home: DVec3, x: f64| -> DVec3 {
        let m = when(x.clamp(0.0, end));
        let at = m.at + turned(m.yaw) * (home - hips).with_y(0.0);
        at.with_y(floor(at))
    };
    let mut feet: Vec<Vec<DVec3>> = Vec::with_capacity(n);
    for (f, m) in all.iter().enumerate() {
        let pace = smooth(m.speed / (0.12 * (9.81 * long).sqrt()));
        let turning = f > 0 && m.gone > all[f - 1].gone + 1e-9;
        let lift = 0.16 * long * pace.max(if turning { 0.5 } else { 0.0 });
        let put = legs.iter().map(|(l, begin)| {
            let x = phase[f] + begin;
            let round = x.floor();
            let mid = |c: f64| c + HELD / 2.0 - begin;
            let here = print(l[2], mid(round));
            let ground = l[2].y;
            if x - round <= HELD {
                return here + DVec3::Y * ground;
            }
            let next = print(l[2], mid(round + 1.0));
            // From when it leaves the ground, or from the start, up to the end.
            let (a, b) = ((round + HELD).max(*begin), (round + 1.0).min(end + begin));
            let t = ((x - a) / (b - a).max(1e-9)).clamp(0.0, 1.0);
            let s = smooth(t);
            let up = here.lerp(next, s) + DVec3::Y * ((PI * t).sin() * lift + ground);
            up.with_y(up.y.max(ground + floor(up)))
        });
        feet.push(put.collect());
    }
    // It stands on its feet: as high and as slanting as they are.
    let mut body: Vec<(f64, DQuat)> = all
        .iter()
        .enumerate()
        .map(|(f, m)| {
            let back = turned(-m.yaw);
            let mut sums = [0.0; 5];
            for foot in &feet[f] {
                let own = back * (*foot - m.at);
                let high = floor(*foot) - m.at.y;
                for (s, v) in sums.iter_mut().zip([
                    high,
                    own.x * high,
                    own.x * own.x,
                    own.z * high,
                    own.z * own.z,
                ]) {
                    *s += v;
                }
            }
            let high = sums[0] / legs.len() as f64;
            let mid = |a: f64, b: f64| (a / b.max(1e-9)).atan().clamp(-0.8, 0.8);
            let (roll, nose) = (mid(sums[1], sums[2]), mid(sums[3], sums[4]));
            let tilt = pitched(-nose) * DQuat::from_rotation_z(roll);
            (m.at.y + high, turned(m.yaw) * tilt)
        })
        .collect();
    let reach_of = (0.12 * fps).round() as usize;
    let mut turns: Vec<DQuat> = body.iter().map(|b| b.1).collect();
    soft(&mut turns, reach_of);
    for (b, q) in body.iter_mut().zip(turns) {
        b.1 = q;
    }
    let mut out = Frames {
        driven,
        turns: Vec::with_capacity(n),
        place: Vec::with_capacity(n),
    };
    for (f, m) in all.iter().enumerate() {
        let (high, q) = body[f];
        let pace = smooth(m.speed / (0.12 * (9.81 * long).sqrt()));
        let time = f as f64 / fps;
        let bob = (phase[f] * 2.0 * TAU).sin() * 0.012 * pace + (time * 1.7).sin() * 0.004;
        let at = m.at.with_y(high) + q * DVec3::Y * (hips.y + bob * long);
        let mut row = vec![q; 5];
        row.push(q * turned(-m.yaw) * gaze(m, at, 0.35));
        for k in 1..=b.tail {
            let a = (phase[f] * TAU - 0.5 * k as f64).sin() * 0.05 * pace;
            row.push(q * turned(a));
        }
        for (k, (l, _)) in legs.iter().enumerate() {
            let top = at + q * (l[0] - hips);
            row.extend(reach(*l, top, feet[f][k], q * DVec3::Y));
        }
        out.turns.push(row);
        out.place.push(at);
    }
    out
}

/// So many waves behind the neck they are as wide as they get.
const WAVY: f64 = 0.5;

/// The waves its body was laid in: how wide and how long.
fn waves(line: &[DVec3]) -> (f64, f64) {
    let wide = line.iter().map(|q| q.x.abs()).fold(0.0, f64::max);
    let reach = line[0].z - line[line.len() - 1].z;
    let fit = |long: f64| -> f64 {
        line.iter()
            .map(|q| {
                let back = (line[0].z - q.z) / long;
                (q.x - wide * smooth(back / WAVY) * (TAU * back).sin()).powi(2)
            })
            .sum()
    };
    let all = (8..160).map(|k| reach * f64::from(k) / 80.0);
    let best = all.min_by(|a, b| fit(*a).total_cmp(&fit(*b)));
    (wide, best.unwrap_or(reach).max(1e-6))
}

/// Without legs: every part of the body goes where the part before it went.
fn slither(b: &Built, now: &Pose, trip: &Trip, floor: &dyn Fn(DVec3) -> f64, fps: f64) -> Frames {
    let mut line: Vec<String> = ["chest", "spine", "hips"].map(str::to_owned).to_vec();
    line.extend((1..=b.tail).map(|k| format!("tail_{k}")));
    let built: Vec<DVec3> = line.iter().map(|j| b.at[j]).collect();
    let axis: Vec<DVec3> = built.iter().map(|q| *q - DVec3::X * built[0].x).collect();
    let (wide, long) = waves(&axis);
    let flat = |a: DVec3| DVec2::new(a.x, a.z);
    // Where its body lies now, from the chest back.
    let behind: Vec<DVec2> = line
        .iter()
        .map(|j| flat(now.world[&b.name(j)].w_axis.truncate()))
        .collect();
    // The same as a line without corners.
    let bent: Vec<DVec2> = (0..behind.len() - 1)
        .flat_map(|i| {
            let q = |k: usize| behind[k.min(behind.len() - 1)];
            let [a, b, c, d] = [q(i.saturating_sub(1)), q(i), q(i + 1), q(i + 2)];
            (0..6).map(move |k| {
                let t = f64::from(k) / 6.0;
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
                    + (3.0 * b - a - 3.0 * c + d) * t.powi(3))
            })
        })
        .chain(behind.last().copied())
        .collect();
    let full = |back: f64| smooth(back / long / WAVY);
    let start = turned(trip.all[0].yaw) * DVec3::X;
    let start = DVec2::new(start.x, start.z);
    // Where in its waves the neck is now.
    let miss = |p: f64| -> f64 {
        let of = behind.iter().zip(&axis).filter_map(|(q, a)| {
            let back = axis[0].z - a.z;
            let is = (*q - behind[0]).dot(start);
            let want = wide * full(back) * (p + TAU * back / long).sin();
            (back < 1.3 * long).then_some((is - want).powi(2))
        });
        of.sum()
    };
    let phases = (0..64).map(|k| TAU * f64::from(k) / 64.0);
    let phase = phases
        .min_by(|a, b| miss(*a).total_cmp(&miss(*b)))
        .unwrap_or(0.0);
    let wave = |s: f64| wide * (phase - TAU * s / long).sin();
    let way = &trip.way;
    let total = way[way.len() - 1].1;
    // How far along its way it is at each frame: `at` of the trip goes with the chest.
    let mut done = vec![0.0];
    for w in trip.all.windows(2) {
        done.push((done[done.len() - 1] + w[0].at.distance(w[1].at)).min(total));
    }
    let on = |s: f64| -> (DVec2, DVec2) {
        let j = way.partition_point(|w| w.1 <= s).clamp(1, way.len() - 1);
        let (p, q) = (&way[j - 1], &way[j]);
        let t = ((s - p.1) / (q.1 - p.1).max(1e-12)).clamp(0.0, 1.0);
        (
            flat(p.0).lerp(flat(q.0), t),
            flat(q.0 - p.0).normalize_or_zero(),
        )
    };
    let place = |s: f64, d: f64| -> DVec2 {
        if s <= 0.0 || way.len() < 2 {
            let mut left = -s;
            for w in bent.windows(2) {
                let l = w[0].distance(w[1]);
                if left <= l {
                    // The waves grow as they get further from the neck.
                    let more = start * wave(s) * (full(d - s) - full(-s));
                    return w[0].lerp(w[1], left / l.max(1e-12)) + more;
                }
                left -= l;
            }
            let (a, b) = (bent[bent.len() - 2], bent[bent.len() - 1]);
            return b + (b - a).normalize_or_zero() * left;
        }
        // The same ways for a while, so that the wave does not jump where the way bends.
        let (at, _) = on(s);
        let h = 0.12 * long;
        let ahead = (on((s + h).min(total)).0 - on((s - h).max(0.0)).0).normalize_or_zero();
        let side = DVec2::new(ahead.y, -ahead.x);
        at + side * wave(s) * full(d - s)
    };
    let mut driven: Vec<String> = ["hips", "spine", "chest", "neck", "neck_2", "head"]
        .map(str::to_owned)
        .to_vec();
    driven.extend((1..=b.tail).map(|k| format!("tail_{k}")));
    let gaps: Vec<f64> = built
        .windows(2)
        .map(|w| flat(w[0] - w[1]).length())
        .collect();
    let mut out = Frames {
        driven,
        turns: Vec::new(),
        place: Vec::new(),
    };
    for (f, m) in trip.all.iter().enumerate() {
        let d = done[f];
        let mut s = d;
        let mut spots = vec![place(s, d)];
        for gap in &gaps {
            let last = spots[spots.len() - 1];
            // Back along the curve until it is as far as the bone is long.
            let far = |s: f64| place(s, d).distance(last);
            let (mut a, mut step) = (s, gap * 0.25);
            for _ in 0..60 {
                if far(a - step) >= *gap {
                    break;
                }
                a -= step;
            }
            for _ in 0..12 {
                step /= 2.0;
                if far(a - step) < *gap {
                    a -= step;
                }
            }
            s = a - step;
            let way = (place(s, d) - last).normalize_or_zero();
            spots.push(last + way * *gap);
        }
        let points: Vec<DVec3> = spots
            .iter()
            .zip(&built)
            .map(|(q, b)| {
                let q = DVec3::new(q.x, m.at.y, q.y);
                q.with_y(floor(q) + b.y)
            })
            .collect();
        let bone = |k: usize| {
            carried(
                (built[k - 1] - built[k], DVec3::Y),
                (points[k - 1] - points[k], DVec3::Y),
            )
        };
        let ahead = m.yaw;
        let time = f as f64 / fps;
        let sway = 0.05 * (time * 1.3).sin();
        let seen = Moment {
            yaw: ahead + sway,
            ..*m
        };
        let eyes = points[0] + turned(ahead) * (b.at["head"] - b.at["chest"]);
        let head = gaze(&seen, eyes, 1.2);
        let neck = turned(ahead + 0.5 * sway);
        let chest = bone(1);
        // The hips hold both the spine and the tail. They follow the tail, which is long, and the
        // spine makes up for it.
        let hips = bone(3.min(points.len() - 1));
        let back = points[2] + hips * (built[1] - built[2]);
        let spine = carried(
            (built[0] - built[1], DVec3::Y),
            (points[0] - back, DVec3::Y),
        );
        let mut row = vec![
            hips,
            spine,
            chest,
            neck.slerp(head, 0.15),
            neck.slerp(head, 0.45),
            head,
        ];
        for k in 3..points.len() {
            // Each tail joint turns what comes after it.
            row.push(bone((k + 1).min(points.len() - 1)));
        }
        out.turns.push(row);
        out.place.push(points[2]);
    }
    out
}

/// The parts of a wing when it is spread flat, for the left one.
const SPREAD: [[f64; 3]; 2 + FINGERS] = [
    [0.86, 0.12, -0.34],
    [0.86, 0.08, 0.36],
    [0.96, 0.0, -0.24],
    [0.80, 0.0, -0.58],
    [0.52, 0.0, -0.84],
    [0.20, 0.0, -0.97],
];

/// How legs and arms are held in the air: degrees backwards from how they stand.
const TUCKED: [(&str, f64); 18] = [
    ("arm", 24.0),
    ("elbow", -48.0),
    ("wrist", 25.0),
    ("paw", 55.0),
    ("thigh", 58.0),
    ("knee", 52.0),
    ("hock", 70.0),
    ("foot", 88.0),
    ("hip", 62.0),
    ("toe", 95.0),
    ("grip_1", 130.0),
    ("grip_2", 130.0),
    ("grip_3", 130.0),
    ("grip_4", 60.0),
    ("shoulder", 0.0),
    ("hand", -20.0),
    ("upper_2", 20.0),
    ("fore_2", -30.0),
];

/// Through the air. `up`: whether it is in the air as it begins and as it ends.
fn fly(b: &Built, now: &Pose, trip: &Trip, fps: f64, up: (bool, bool)) -> Frames {
    let all = &trip.all;
    let n = all.len();
    let hips = b.at["hips"];
    let mut driven: Vec<String> = ["hips", "spine", "chest", "neck", "neck_2", "head"]
        .map(str::to_owned)
        .to_vec();
    driven.extend((1..=b.tail).map(|k| format!("tail_{k}")));
    let first_limb = driven.len();
    let mut limbs = Vec::new();
    let four = b.at.contains_key("hock_l");
    for (part, back) in TUCKED {
        for (side, _) in SIDES {
            let name = format!("{part}_{side}");
            // The arms of those on two legs hang loosely.
            let share = match part {
                "arm" | "elbow" if !four => 0.5,
                _ => 1.0,
            };
            if b.at.contains_key(&name) {
                let was = b.turn(now, &name);
                // As it lands the feet reach forwards, its hands stay.
                let ahead = match part {
                    "hip" => -38.0,
                    "knee" => -18.0,
                    "foot" => -12.0,
                    "toe" => -30.0,
                    _ if part.starts_with("grip") => -30.0,
                    _ => back * share,
                };
                driven.push(name);
                limbs.push(((back * share).to_radians(), f64::to_radians(ahead), was));
            }
        }
    }
    // The bones of the wings as built: the way each points, and the back of its skin.
    let mut bones = Vec::new();
    for (side, x) in SIDES {
        let at = |n: String| b.at[&format!("{n}_{side}")];
        let (root, elbow, fan) = (
            at("wing".into()),
            at("wing_fore".into()),
            at("wing_fan".into()),
        );
        let tips: Vec<DVec3> = (1..=FINGERS)
            .map(|k| at(format!("wing_tip_{k}")) - fan)
            .collect();
        let quills = b.at.contains_key(&format!("wing_quill_1_{side}"));
        // Skin hangs with its lower side out when folded, feathers lie with the upper one out.
        let side_out = if quills { x } else { -x };
        let back = (tips[0].cross(tips[FINGERS - 1]) * side_out).normalize_or(DVec3::Y);
        let names = ["wing", "wing_fore"].map(str::to_owned);
        let mut ways = vec![elbow - root, fan - elbow];
        ways.extend(tips.iter().copied());
        let names = names
            .into_iter()
            .chain((1..=FINGERS).map(|k| format!("wing_{k}")));
        for (k, (name, way)) in names.zip(ways).enumerate() {
            driven.push(format!("{name}_{side}"));
            bones.push((k, x, way, SPREAD[k], back));
        }
        // The long feathers of its arms point backwards, whichever way the bones go.
        for k in (1..).take_while(|k| b.at.contains_key(&format!("wing_quill_{k}_{side}"))) {
            driven.push(format!("wing_quill_{k}_{side}"));
            let to = [0.20 - 0.012 * f64::from(k), 0.0, -0.98];
            bones.push((6, x, tips[FINGERS - 1], to, back));
        }
    }
    let lean = {
        let d = b.at["chest"] - hips;
        d.y.atan2(d.z)
    };
    let usual = 1.5 * (2.0 * 9.81 * b.tall).sqrt();
    let last = (n - 1) as f64 / fps;
    let begin = (0.45 * b.tall.sqrt()).clamp(0.2, 0.8);
    // Beats per second: small ones are quick.
    let beat = (1.7 / b.tall.sqrt()).clamp(0.45, 9.0);
    let ease = 1.0 - (-3.0 / fps).exp();
    let (mut phase, mut power, mut nose, mut bank) = (0.0f64, 0.8f64, 0.0f64, 0.0f64);
    let mut out = Frames {
        driven,
        turns: Vec::with_capacity(n),
        place: Vec::with_capacity(n),
    };
    let mut past: Vec<(f64, f64)> = Vec::with_capacity(n);
    for (f, m) in all.iter().enumerate() {
        let t = f as f64 / fps;
        let mut air = 1.0;
        if !up.0 {
            air *= smooth(t / begin);
        }
        if !up.1 {
            air *= smooth((last - t) / begin);
        }
        // Over the last of its way it rears up, beats its wings hard and puts its feet ahead.
        let left = (last - t) / begin;
        let flare = if up.1 {
            0.0
        } else {
            smooth((3.0 - left) / 1.6)
        };
        let quick = smooth(m.speed / (0.6 * usual));
        let rises = m.climb / usual;
        // Harder upwards, slowly and when it sets off; down it glides.
        let want = (0.42 + 1.6 * rises + 0.55 * (1.0 - quick) + 0.5 * flare).clamp(0.08, 1.0);
        power += (want - power) * ease;
        phase += TAU * beat * (0.72 + 0.35 * power) / fps;
        let slope = m.climb.atan2(m.speed.max(0.3 * usual));
        nose += (slope.clamp(-0.6, 0.6) * 0.8 - nose) * ease * 1.5;
        let next = &all[(f + 1).min(n - 1)];
        let turn = wrap(next.yaw - m.yaw) * fps;
        let tilt = (turn * m.speed / 9.81).atan().clamp(-0.9, 0.9);
        bank += (tilt - bank) * ease * 1.5;
        // An upright one lies down on the air.
        let down = (lean - 0.2).max(0.0) * quick * air;
        let pitch = down - nose * air - 0.55 * flare * air;
        let q = turned(m.yaw) * DQuat::from_rotation_z(-bank * air) * pitched(pitch);
        past.push((m.yaw, pitch - down * 0.6));
        let bob = -0.07 * b.tall * power * phase.cos() * air;
        let at = m.at + DVec3::Y * (hips.y + bob);
        out.place.push(at);

        let level = turned(m.yaw) * DQuat::from_rotation_z(-0.4 * bank * air);
        let head = if m.look.is_some() {
            gaze(m, at, 1.2)
        } else {
            level * pitched(-0.5 * nose * air)
        };
        // A long neck is stretched forwards.
        let neck = level * pitched((0.55 * quick * (1.0 - lean / PI) - 0.5 * nose) * air);
        let mut row = vec![q, q, q, neck, neck.slerp(head, 0.5), head];
        for k in 1..=b.tail {
            let lag = f.saturating_sub((k as f64 * 0.05 * fps * b.tall.sqrt().min(2.0)) as usize);
            let (yaw, pitch) = past[lag];
            let wave = 0.10 * power * (phase - 0.55 * k as f64).sin() * air;
            row.push(turned(yaw) * pitched(pitch + wave));
        }
        debug_assert_eq!(row.len(), first_limb);
        let level = turned(m.yaw) * DQuat::from_rotation_z(-bank * air);
        for (back, ahead, was) in &limbs {
            let gone = q * pitched(back * air * mix(0.45, 1.0, quick));
            let lands = level * pitched(ahead * smooth(air * 1.4));
            let limb = gone.slerp(lands, flare);
            row.push(if up.0 {
                limb
            } else {
                // From how it stood or held on.
                was.slerp(limb, smooth(t / (0.6 * begin)))
            });
        }
        for (k, x, way, to, skin) in &bones {
            // The tips follow the shoulder.
            let lag = [0.0, 0.45, 0.8, 0.9, 1.0, 0.8, 0.5][*k];
            let a = 0.16 + 0.78 * power * (phase - lag).cos();
            let a = a * [0.85, 1.0, 1.1, 1.1, 1.05, 0.7, 0.8][*k];
            // Drawn in on its way up.
            let fold = 0.42 * power * (-(phase - 0.3).sin()).max(0.0);
            let fold = fold * [0.6, -0.5, 1.0, 0.9, 0.6, 0.2, 0.0][*k];
            let flap = DQuat::from_rotation_z(a * x) * DQuat::from_rotation_y(fold * x);
            let [sx, sy, sz] = *to;
            let to = (flap * DVec3::new(sx * x, sy, sz), flap * DVec3::Y);
            let open = carried((*way, *skin), to);
            row.push(q * DQuat::IDENTITY.slerp(open, air));
        }
        out.turns.push(row);
    }
    out
}

/// Whether its wings are spread now, as they are in the air.
fn aloft(b: &Built, now: &Pose) -> bool {
    let j = b.name("wing_l");
    let q = |p: &Pose| DQuat::from_array(p.local[&j].rotation);
    q(now).angle_between(q(&b.rest)) > 0.03
}

/// Does steps of one sort, from a frame on. `down`: it lands at the end, whatever is there. The
/// last frame of it.
pub(super) fn roam(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    from: i64,
    (pre, sort): (String, Option<Sort>),
    down: bool,
    ch: &mut Changes,
) -> Result<i64, ErrorInfo> {
    let id = &o.character;
    if o.joints.is_some() {
        let m = "the joints of this creature are known";
        return Err(invalid(cx, "joints", id, m).with_hint("Leave out joints."));
    }
    let b = Built::new(scene, cx, id, pre)?;
    if let Some((c, j)) = scene.constraints.iter().find_map(|(c, k)| {
        let k = k.on_node().then(|| k.followers())?;
        let j = k.iter().find(|f| b.joints.contains(**f))?;
        Some((c.clone(), (**j).to_owned()))
    }) {
        let m = format!("the joint '{j}' is already moved by the constraint '{c}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}.");
        return Err(invalid(cx, "character", &j, m).with_hint(hint));
    }
    let (mut at, mut facing, now) = b.now(scene, cx, from)?;
    if sort == Some(Sort::Many) {
        // Its body may sway: its feet tell where it stands.
        let all: Vec<&String> = b.at.keys().filter(|n| n.contains("_tip_")).collect();
        let sum = |f: &dyn Fn(&String) -> DVec3| {
            all.iter().map(|n| f(n)).sum::<DVec3>() / all.len().max(1) as f64
        };
        let is = sum(&|n| now.world[&b.name(n)].w_axis.truncate());
        at = is - turned(facing) * (sum(&|n| b.at[n]) - b.at["hips"].with_y(0.0));
    } else if sort == Some(Sort::Snake) {
        let spot = |n: &str| now.world[&b.name(n)].w_axis.truncate();
        at = spot("chest") - DVec3::Y * b.at["chest"].y;
        // The body winds; the neck looks along the way.
        let neck = b.name("neck");
        let turn = turn_of(&now.world[&neck]) * turn_of(&b.rest.world[&neck]).inverse();
        let d = turn * turned(b.yaw) * DVec3::Z;
        facing = d.x.atan2(d.z);
    }
    let up = sort.is_none() && aloft(&b, &now);
    let fps = frames_per_second(scene);
    let named = super::spot_ops::placed(scene, cx, o, from, (at, facing), b.tall)?;
    let (o, of) = match &named {
        None => (o, None),
        Some((o, of)) => (o, Some(of)),
    };
    let tree = floor(scene, cx, o, &b.joints)?;
    // From high above.
    let land = |q: DVec3| -> Option<f64> {
        let top = q.y.max(at.y) + 1000.0;
        let ray = Vec3::new(q.x as f32, top as f32, q.z as f32);
        let hit = tree.as_ref()?;
        let hit = hit.trace(ray, Vec3::NEG_Y, 4000.0, false, |_| true)?;
        Some(top - f64::from(hit.t))
    };
    let kinds = (sort.is_none(), !up);
    let steps = plan(cx, o, b.tall, (at, facing), fps, kinds, &land).map_err(|e| match of {
        Some(of) => super::spot_ops::as_asked(e, of),
        None => e,
    })?;
    let long = {
        let tail = b.at.get("tail_1").copied().unwrap_or_default();
        (b.at["chest"].z - tail.z).abs().max(b.tall)
    };
    let manner = match sort {
        Some(Sort::Many) => Manner {
            tall: b.tall,
            room: 0.0,
            turns: 2.6,
            starts: 0.35,
        },
        Some(Sort::Snake) => Manner {
            tall: b.tall,
            room: 3.0 * b.tall,
            turns: 4.0,
            starts: 0.5,
        },
        None => Manner {
            tall: b.tall,
            room: 2.5 * long,
            turns: 2.2,
            starts: 0.9,
        },
    };
    let Some(mut trip) = travel(&steps, (at, facing), &manner, fps) else {
        return Err(too_long(cx, id));
    };
    if sort.is_none() {
        rounded(&mut trip, fps);
    }
    let missed = std::cell::Cell::new(false);
    let below = |q: DVec2, near: f64| -> Option<f64> {
        let top = near + 0.9 * long;
        let ray = Vec3::new(q.x as f32, top as f32, q.y as f32);
        let hit = tree
            .as_ref()?
            .trace(ray, Vec3::NEG_Y, (long * 6.0) as f32, false, |_| true)?;
        Some(top - f64::from(hit.t))
    };
    let ground: &Ground = &below;
    // How high the ground is about its way, from its start on: what it goes up or down it is on
    // still, and not under a bridge or on the floor above.
    let square = |q: DVec3| {
        let k = |v: f64| (2.0 * v / long).floor() as i64;
        (k(q.x), k(q.z))
    };
    let mut heights: BTreeMap<(i64, i64), f64> = BTreeMap::new();
    if tree.is_some() && sort.is_some() {
        let mut level = at.y;
        for m in &trip.all {
            level = ground(DVec2::new(m.at.x, m.at.z), level).unwrap_or(level);
            let (x, z) = square(m.at);
            for k in 0..49 {
                heights
                    .entry((x + k % 7 - 3, z + k / 7 - 3))
                    .or_insert(level);
            }
        }
    }
    let high = |q: DVec3| -> f64 {
        if tree.is_none() {
            return q.y;
        }
        let level = heights.get(&square(q)).copied().unwrap_or(at.y);
        let hit = ground(DVec2::new(q.x, q.z), level).or_else(|| land(q));
        hit.unwrap_or_else(|| {
            missed.set(true);
            level
        })
    };
    let end = trip.all[trip.all.len() - 1];
    let frames = match sort {
        Some(Sort::Many) => crawl(&b, &trip, &high, fps),
        Some(Sort::Snake) => slither(&b, &now, &trip, &high, fps),
        None => {
            // It lands where its way ends on the ground, or as low as it set off.
            let base = if tree.is_some() {
                land(end.at).unwrap_or(at.y)
            } else if up {
                0.0
            } else {
                at.y
            };
            let lands = down || (end.at.y - base).abs() < 0.12 * b.tall;
            let deep = |m: &Moment| land(m.at).is_some_and(|g| m.at.y < g - 0.1 * b.tall);
            if let Some(f) = trip.all.iter().position(deep) {
                ch.warnings.push(format!(
                    "character.move '{id}': it flies through the ground from frame {}; give `to` a point above it",
                    from + f as i64
                ));
            }
            fly(&b, &now, &trip, fps, (up, !lands))
        }
    };
    if missed.get() && sort.is_some() {
        ch.warnings.push(format!(
            "character.move '{id}': there is nothing of `on` under some of the way; it keeps its height there"
        ));
    }
    let shift = (o.in_place == Some(true)).then(|| {
        let way = trip.all.iter().map(|m| m.at - at);
        way.map(|d| DVec2::new(d.x, d.z)).collect::<Vec<_>>()
    });
    let driven: Vec<String> = frames.driven.iter().map(|n| b.name(n)).collect();
    let order: BTreeMap<&str, usize> = driven
        .iter()
        .enumerate()
        .map(|(k, j)| (j.as_str(), k))
        .collect();
    let goes_on = driven.iter().any(|j| {
        [TrackPath::Rotation, TrackPath::Translation]
            .iter()
            .any(|t| scene.tracks.contains_key(&(j.clone(), *t)))
    });
    let moves = Moves {
        rest: &b.rest,
        built: b.yaw,
        leg: b.tall,
        driven: driven.clone(),
        before: goes_on.then_some(&now),
        count: frames.turns.len(),
        turn: &|j, f| frames.turns[f][order[j.as_str()]],
        place: &|f| frames.place[f],
        shift: shift.as_deref(),
    };
    record(scene, cx, id, &moves, from, ch)?;
    let list: Vec<String> = o
        .steps
        .iter()
        .zip(&trip.spans)
        .map(|(s, (a, b))| {
            let kind = format!("{:?}", s.kind).to_lowercase();
            format!("{kind} {}-{}", from + *a as i64, from + *b as i64)
        })
        .collect();
    ch.notes.push(format!(
        "character.move '{id}': frames {}; ends at [{:.2}, {:.2}, {:.2}], looking along [{:.2}, 0, {:.2}]",
        list.join(", "),
        end.at.x,
        end.at.y,
        end.at.z,
        end.yaw.sin(),
        end.yaw.cos()
    ));
    Ok(from + frames.turns.len() as i64 - 1)
}

/// The tail of one on two legs swings with its steps and follows its turns.
pub(super) fn tail(
    scene: &mut Scene,
    cx: &Ctx,
    joints: &BTreeSet<String>,
    from: i64,
    frames: &[Posture],
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let Some(pre) = prefix(joints, "_tail_1") else {
        return Ok(());
    };
    let line: Vec<String> = (1..)
        .map(|k| format!("{pre}_tail_{k}"))
        .take_while(|j| joints.contains(j))
        .collect();
    let fps = frames_per_second(scene);
    let way = |f: usize| {
        let d = frames[f].hips * DVec3::Z;
        d.x.atan2(d.z)
    };
    let names: Vec<&str> = line.iter().map(String::as_str).collect();
    let was = poses(scene, cx, Some((from, from)), &names)?.at(0).clone();
    let rest = Pose::evaluate_unconstrained(scene, None, &scene.nodes_in_order());
    for (k, j) in line.iter().enumerate() {
        let built = DQuat::from_array(rest.local[j].rotation);
        let before = DQuat::from_array(was.local[j].rotation);
        let late = ((k + 1) as f64 * 0.045 * fps).round() as usize;
        let keys: Vec<Vec<f64>> = (0..frames.len())
            .map(|f| {
                let then = f.saturating_sub(late);
                let legs = &frames[then].legs;
                let back = turned(-way(then));
                let ahead = |k: usize| (back * legs[k][0] * DVec3::NEG_Y).z;
                let behind = wrap(way(then) - way(f)) / line.len() as f64 * 1.6;
                let a = (0.09 * (ahead(0) - ahead(1)) + behind).clamp(-0.3, 0.3);
                let q = turned(a) * built;
                let share = smooth(f as f64 / (0.3 * fps));
                before.slerp(q, share).to_array().to_vec()
            })
            .collect();
        write_track(scene, j, TrackPath::Rotation, from, &keys, 1e-5);
        ch.update(j);
    }
    Ok(())
}

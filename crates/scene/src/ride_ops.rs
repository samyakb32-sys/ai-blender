//! `character.ride`: somebody sits on an animal, a creature, a bicycle or any other thing and
//! goes along with it.
//!
//! The seat is a place on the mount that moves as the joint or node below it does. Everything
//! about the rider is worked out at rest in the mount's own directions (its left at +X, looking
//! along +Z, metres), then carried along frame by frame.

use super::super::super::{apply_op, Changes, Ctx};
use super::super::move_ops::{find, turn_of, Found};
use super::super::physics_ops::{
    frames_per_second, invalid, poses, subtree, taken_apart, triangles, write_track, Poses,
};
use super::{arm_to, close, grasp, hand_of, undone, within, Doll, Hand, Palm, Thing};
use crate::eval::Pose;
use crate::model::{Kind, MeshAsset, Moves, Scene, Skin, TICKS_PER_FRAME};
use crate::ops::{finite3, new_id, require};
use crate::stride::{bend, turned};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::{Face, Mesh};
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, Op, TrackPath};
use engine3d_things::kit;
use glam::{DMat4, DQuat, DVec3};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Most frames of one ride.
const MOST: i64 = super::MAX_FRAMES as i64;
/// Hip joints are above what one sits on by this share of a leg.
const OVER: f64 = 0.1;
/// Turns of the wheel for one of the pedals.
const GEAR: f64 = 2.5;
/// Seconds that getting on or off takes with a leg of 0.9 m.
const CLIMB: f64 = 2.4;
/// The part of it in which the hands go from the saddle to the reins.
const REINS: (f64, f64) = (0.62, 0.86);

/// Where hips, back, head, feet and hands of a rider are, in the world.
#[derive(Clone)]
struct Stance {
    hips: DVec3,
    pelvis: DQuat,
    chest: DQuat,
    head: DQuat,
    /// Ankle, which way the knee points, and how the foot is turned.
    legs: [(DVec3, DVec3, DQuat); 2],
    hands: Vec<Place>,
    /// From an open hand to one that holds.
    fist: f64,
}

/// From the ground beside a mount into its seat; points are in the directions of its seat.
struct Way {
    /// 1 from its left, -1 from its right.
    side: f64,
    /// Up by a stirrup; else the near foot stays on the ground until the end.
    tall: bool,
    leg: f64,
    /// The hips beside it, just above the seat, and the ankle of the far leg on its way over.
    beside: DVec3,
    above: DVec3,
    over: DVec3,
    /// Where the wrists are while climbing up by the saddle, before they take the reins.
    pommel: Option<[DVec3; 2]>,
}

impl Way {
    /// How one is posed between standing there (0) and sitting (1).
    fn at(&self, u: f64, ground: &Stance, up: &Stance, seat: &Place) -> Stance {
        let part = |a: f64, b: f64| smooth((u - a) / (b - a));
        let bump = |a: f64, b: f64| {
            let x = ((u - a) / (b - a)).clamp(0.0, 1.0);
            (std::f64::consts::PI * x).sin().powi(2)
        };
        let set = |q: DVec3| seat.at + seat.turn * q;
        let leg = self.leg;
        let s = self.side;
        let (near, far) = if s > 0.0 { (0, 1) } else { (1, 0) };
        let [rise, pass, sink] = if self.tall {
            [(0.28, 0.54), (0.5, 0.8), (0.78, 1.0)]
        } else {
            [(0.06, 0.34), (0.36, 0.68), (0.66, 0.88)]
        };
        let hips = ground
            .hips
            .lerp(set(self.beside), part(rise.0, rise.1))
            .lerp(set(self.above), part(pass.0, pass.1))
            .lerp(up.hips, part(sink.0, sink.1));
        let turn = part(0.06, rise.1);
        let bow = 0.5 * bump(rise.0, sink.1);
        let mut out = Stance {
            hips,
            pelvis: ground.pelvis.slerp(up.pelvis, turn) * pitched(0.5 * bow),
            chest: ground.chest.slerp(up.chest, turn) * pitched(bow),
            head: ground.head.slerp(up.head, turn) * pitched(0.3 * bow),
            legs: ground.legs,
            hands: Vec::new(),
            fist: part(0.14, 0.28),
        };

        // The near foot into the stirrup, or a step closer and at last onto the pedal.
        let (a, b) = (&ground.legs[near], &up.legs[near]);
        let side = seat.turn * DVec3::X * s;
        if self.tall {
            let w = part(0.1, 0.32);
            let lift = bump(0.1, 0.32) * 0.12 * leg;
            let at = a.0.lerp(b.0, w) + (side + DVec3::Y) * lift;
            out.legs[near] = (at, a.1.lerp(b.1, w), a.2.slerp(b.2, w));
        } else {
            let close = set(self.beside - DVec3::X * s * 0.14 * leg).with_y(a.0.y);
            let (w, v) = (part(0.12, 0.3), part(0.76, 0.98));
            let flat = turned(yaw_of(seat.turn));
            let lift = DVec3::Y * 0.07 * leg * bump(0.12, 0.3)
                + (side + DVec3::Y) * 0.08 * leg * bump(0.76, 0.98);
            let at = a.0.lerp(close, w).lerp(b.0, v) + lift;
            let foot = a.2.slerp(flat, w).slerp(b.2, v);
            out.legs[near] = (at, a.1.lerp(b.1, w), foot);
        }

        // The far one leaves the ground, swings up behind and over, and comes down there.
        let (a, b) = (&ground.legs[far], &up.legs[far]);
        let trail = self.beside + DVec3::new(0.05 * s, -0.86, -0.3) * leg;
        let past = DVec3::new(
            -s * (self.beside.x.abs() + 0.12 * leg),
            self.over.y,
            self.over.z,
        ) + DVec3::new(0.0, -0.22, 0.2) * leg;
        let times = if self.tall {
            [0.3, 0.5, 0.64, 0.76, 0.94]
        } else {
            [0.3, 0.38, 0.51, 0.63, 0.8]
        };
        let knots = [a.0, set(trail), set(self.over), set(past), b.0];
        let w = part(times[0], times[4]);
        let toes = pitched(0.8 * bump(times[0], times[4]));
        let knee = a.1.lerp(b.1, w) + seat.turn * DVec3::X * -s * 0.5 * bump(times[1], times[4]);
        out.legs[far] = (run(&times, &knots, u), knee, a.2.slerp(b.2, w) * toes);

        let w = part(0.05, 0.26);
        let v = part(REINS.0, REINS.1);
        out.hands = ground
            .hands
            .iter()
            .zip(&up.hands)
            .enumerate()
            .map(|(i, (a, b))| {
                let first = self.pommel.map_or(b.at, |p| set(p[i.min(1)]).lerp(b.at, v));
                Place {
                    at: a.at.lerp(first, w),
                    turn: a.turn.slerp(b.turn, w),
                }
            })
            .collect();
        out
    }
}

/// A smooth way through points at these times, at rest at both ends.
fn run(times: &[f64; 5], knots: &[DVec3; 5], u: f64) -> DVec3 {
    if u <= times[0] {
        return knots[0];
    }
    let Some(i) = (0..4).find(|i| u < times[i + 1]) else {
        return knots[4];
    };
    let speed = |i: usize| {
        if i == 0 || i == 4 {
            return DVec3::ZERO;
        }
        (knots[i + 1] - knots[i - 1]) / (times[i + 1] - times[i - 1])
    };
    let long = times[i + 1] - times[i];
    let t = (u - times[i]) / long;
    let (t2, t3) = (t * t, t * t * t);
    knots[i] * (2.0 * t3 - 3.0 * t2 + 1.0)
        + speed(i) * long * (t3 - 2.0 * t2 + t)
        + knots[i + 1] * (3.0 * t2 - 2.0 * t3)
        + speed(i + 1) * long * (t3 - t2)
}

fn smooth(x: f64) -> f64 {
    super::smooth(x)
}

/// Nose down for positive ones.
fn pitched(a: f64) -> DQuat {
    DQuat::from_rotation_x(a)
}

/// Triangles to shoot at, in the mount's own directions.
struct Hull(Bvh);

impl Hull {
    fn new(tris: impl Iterator<Item = [DVec3; 3]>) -> Hull {
        let tri = |t: [DVec3; 3]| {
            let [a, b, c] = t.map(|v| v.as_vec3());
            Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            }
        };
        Hull(Bvh::new(&tris.map(tri).collect::<Vec<_>>()))
    }

    /// The first point a ray meets.
    fn hit(&self, from: DVec3, way: DVec3, far: f64) -> Option<DVec3> {
        let (o, d) = (from.as_vec3(), way.as_vec3());
        let hit = self.0.trace(o, d, far as f32, false, |_| true)?;
        Some(from + way * f64::from(hit.t))
    }

    /// The point of the skin seen from outside, looking at `c` from there.
    fn skin(&self, c: DVec3, out: DVec3, far: f64) -> Option<DVec3> {
        self.hit(c + out * far, -out, far)
    }
}

/// The corners of a node's mesh in a pose, skinned or not.
fn corners(scene: &Scene, pose: &Pose, node: &str) -> Vec<DVec3> {
    let n = &scene.nodes[node];
    let Some(mesh) = n.mesh.as_ref().and_then(|m| scene.meshes.get(m)) else {
        return Vec::new();
    };
    let points = mesh.mesh.positions.iter().map(|q| DVec3::from_array(*q));
    let Some(skin) = n.skin.as_ref().and_then(|s| scene.skins.get(s)) else {
        let w = pose.world[node];
        return points.map(|q| w.transform_point3(q)).collect();
    };
    let back = skin.inverse_bind.iter().map(DMat4::from_cols_array);
    let bones = skin.joints.iter().zip(back);
    let bones: Vec<DMat4> = bones.map(|(j, b)| pose.world[j] * b).collect();
    let weights = skin.joint_indices.iter().zip(skin.weights.iter());
    points
        .zip(weights)
        .map(|(q, (i, w))| {
            let (mut sum, mut all) = (DVec3::ZERO, 0.0);
            for (i, w) in i.iter().zip(w).filter(|(_, w)| **w > 0.0) {
                sum += bones[usize::from(*i)].transform_point3(q) * f64::from(*w);
                all += f64::from(*w);
            }
            sum / all.max(1e-9)
        })
        .collect()
}

/// What is ridden.
struct Mount<'a> {
    scene: &'a Scene,
    id: &'a str,
    /// Its place at rest: from its own directions to the world.
    home: Place,
    /// Of an animal or creature: what the names of its joints start with.
    pre: Option<String>,
    /// The node whose mesh is the body, and its corners at rest in its own directions.
    bodies: Vec<(String, Vec<DVec3>)>,
    hull: Hull,
    low: DVec3,
    high: DVec3,
    rest: &'a Pose,
    /// How far its feathers stand off the skin.
    plush: f64,
}

impl<'a> Mount<'a> {
    fn new(scene: &'a Scene, cx: &Ctx, id: &'a str, rest: &'a Pose) -> Result<Self, ErrorInfo> {
        let below = subtree(scene, id);
        let mut pre = None;
        for n in &below {
            let Some(q) = n.strip_suffix("_hips") else {
                continue;
            };
            let has = |e: &str| scene.nodes.contains_key(&format!("{q}_{e}"));
            if ["spine", "chest", "head"].iter().all(|e| has(e)) {
                pre = Some(q.to_owned());
                break;
            }
        }
        let front = pre.as_ref().map_or(id.to_owned(), |q| format!("{q}_hips"));
        let w = rest.world[&front];
        let z = w.z_axis.truncate();
        let at = match &pre {
            Some(_) => {
                // The ground of the node above its hips.
                let up = scene.nodes[&front].parent.as_ref();
                let level = up.map_or(0.0, |u| rest.world[u].w_axis.y);
                w.w_axis.truncate().with_y(level)
            }
            None => w.w_axis.truncate(),
        };
        let home = Place {
            at,
            turn: turned(z.x.atan2(z.z)),
        };
        let skinned = |n: &&String| {
            scene.nodes[*n].mesh.is_some() && (pre.is_none() || scene.nodes[*n].skin.is_some())
        };
        let mut names: Vec<&String> = below.iter().filter(skinned).collect();
        if let Some(q) = &pre {
            // The body without fur, wings, eyes and horns.
            let body = format!("{q}_body");
            if names.contains(&&body) {
                names.retain(|n| **n == body);
            }
        }
        let back = undone(&home);
        let own = |q: DVec3| back.at + back.turn * q;
        let bodies: Vec<(String, Vec<DVec3>)> = names
            .into_iter()
            .map(|n| {
                let c = corners(scene, rest, n).into_iter().map(own).collect();
                (n.clone(), c)
            })
            .collect();
        let all = bodies.iter().flat_map(|b| &b.1);
        let (low, high) = all.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| {
            (a.min(*q), b.max(*q))
        });
        if !(low.is_finite() && high.is_finite()) {
            let m = format!("'{id}' has no mesh to sit on");
            return Err(invalid(cx, "on", id, m));
        }
        let hull = Hull::new(faces(scene, &bodies, |_, _| true));
        let has = |e: &str| {
            pre.as_ref()
                .is_some_and(|q| below.contains(&format!("{q}_{e}")))
        };
        let plush = if has("feathers") {
            0.012 * (high.y - low.y)
        } else {
            0.0
        };
        Ok(Mount {
            plush,
            scene,
            id,
            home,
            pre,
            bodies,
            hull,
            low,
            high,
            rest,
        })
    }

    fn far(&self) -> f64 {
        (self.high - self.low).length() + 1.0
    }

    /// A joint or node at rest, in its own directions.
    fn spot(&self, n: &str) -> DVec3 {
        let b = undone(&self.home);
        b.at + b.turn * self.rest.world[n].w_axis.truncate()
    }

    fn joint(&self, n: &str) -> Option<DVec3> {
        let name = format!("{}_{n}", self.pre.as_ref()?);
        self.scene
            .nodes
            .contains_key(&name)
            .then(|| self.spot(&name))
    }

    /// Height of its top there.
    fn top(&self, x: f64, z: f64) -> Option<f64> {
        let far = self.far();
        let from = DVec3::new(x, self.low.y, z);
        self.hull.skin(from, DVec3::Y, far).map(|q| q.y)
    }

    /// How far it reaches to one side there; 0 where there is nothing.
    fn wide(&self, y: f64, z: f64, side: f64) -> f64 {
        wide(&self.hull, y, z, side, self.far())
    }

    /// Takes its own directions, as they were at rest, along with a joint or node.
    fn carried(&self, pose: &Pose, n: &str) -> Option<Place> {
        let m = pose.world[n] * self.rest.world[n].inverse();
        let home = DMat4::from_rotation_translation(self.home.turn, self.home.at);
        taken_apart(&(m * home)).map(|q| q.0)
    }
}

fn wide(hull: &Hull, y: f64, z: f64, side: f64, far: f64) -> f64 {
    let hit = hull.skin(DVec3::new(0.0, y, z), DVec3::X * side, far);
    hit.map_or(0.0, |q| (q.x * side).max(0.0))
}

/// The triangles of these bodies whose first corner is wanted.
fn faces<'a>(
    scene: &'a Scene,
    bodies: &'a [(String, Vec<DVec3>)],
    want: impl Fn(&str, usize) -> bool + 'a,
) -> impl Iterator<Item = [DVec3; 3]> + 'a {
    let mut out = Vec::new();
    for (n, points) in bodies {
        let Some(mesh) = scene.nodes[n]
            .mesh
            .as_ref()
            .and_then(|m| scene.meshes.get(m))
        else {
            continue;
        };
        for t in triangles(&mesh.mesh) {
            if want(n, t[0] as usize) {
                out.push(t.map(|i| points[i as usize]));
            }
        }
    }
    out.into_iter()
}

/// A rod for the fingers to close around.
fn rod(a: DVec3, b: DVec3, r: f64) -> Thing {
    let way = (b - a).normalize_or(DVec3::Y);
    let u = way.any_orthonormal_vector();
    let v = way.cross(u);
    let at = |k: usize, e: DVec3| {
        let t = k as f64 * std::f64::consts::TAU / 8.0;
        e + (u * t.cos() + v * t.sin()) * r
    };
    let grip = a.midpoint(b);
    let tris = (0..8).flat_map(|k| {
        let [p, q, s, t] = [at(k, a), at(k + 1, a), at(k + 1, b), at(k, b)];
        [[p, q, s], [p, s, t]].map(|t| t.map(|c| c - grip))
    });
    let half = (b - a).abs() / 2.0 + DVec3::splat(r);
    Thing {
        place: Place {
            at: grip,
            turn: DQuat::IDENTITY,
        },
        tree: Hull::new(tris).0,
        grip,
        axes: vec![way],
        foot: grip,
        half,
        top: grip,
        rim: Vec::new(),
        size: half * 2.0,
        middle: grip,
        thick: 2.0 * r,
    }
}

/// Where a hand or foot goes: fixed to a node, in that node's own rigid place.
struct Fixed {
    node: String,
    at: Place,
}

/// One leg, astride: the ankle, the way the knee points, and how the foot is turned.
#[derive(Clone, Copy)]
struct Astride {
    ankle: DVec3,
    knee: DVec3,
    foot: DQuat,
    /// The sole below the ball of the foot.
    sole: DVec3,
}

/// The sizes of a rider that matter here.
struct Size {
    leg: f64,
    /// Ankle above the sole, and from there to the ball.
    heel: f64,
    ball: f64,
    /// Half the distance between the hip joints.
    hip: f64,
}

/// A leg round the flank of a mount, as close as it gets without going into it.
fn astride(m: &Mount, found: &Found, size: &Size, hips: DVec3, left: bool) -> Astride {
    let side = if left { 1.0 } else { -1.0 };
    let leg = size.leg;
    let limb = &found.body.legs[usize::from(!left)];
    let (a, b) = (
        limb.top.distance(limb.middle),
        limb.middle.distance(limb.end),
    );
    let top = hips + DVec3::X * side * size.hip;
    let seat = hips.y - OVER * leg;
    // Not down to the ground beside a small one.
    let down = (0.84 * leg).min(top.y - m.low.y - 0.12 * leg - size.heel);
    let y = top.y - down.max(0.3 * leg);
    let z = hips.z + 0.1 * leg;
    let near = |y: f64, z: f64| m.wide(y, z, side);
    // Shins hang along the belly, even where the ankle is below it.
    let round = [0.0, 0.12, 0.25].map(|d| near(y + d * leg, z));
    let most = round.iter().fold(0.0f64, |a, b| a.max(*b)) + 0.075 * leg;
    let mut best = (f64::INFINITY, DVec3::ZERO, DVec3::Z);
    'search: for out in 0..12 {
        let x = most.max(size.hip) + f64::from(out) * 0.03 * leg;
        let mut end = DVec3::new(side * x, y, z);
        let far = (end - top).length();
        let whole = (a + b) * 0.985;
        if far > whole {
            end = top + (end - top) * (whole / far);
        }
        for turn in 0..16 {
            let t = 0.15 + f64::from(turn) * 0.09;
            let pole = DVec3::new(side * t.sin(), 0.25, t.cos());
            let knee = knee_at(top, end, pole, a, b);
            let mut deep = 0.0;
            for k in 0..=8 {
                let t = f64::from(k) / 8.0;
                // The seat of the trousers presses on the saddle.
                let parts = [
                    (top.lerp(knee, 0.3 + 0.7 * t), 0.085),
                    (knee.lerp(end, t), 0.065),
                ];
                for (q, r) in parts {
                    if q.y > seat + 0.3 * leg {
                        continue;
                    }
                    let free = q.x * side - near(q.y, q.z) - r * leg;
                    deep += (-free).max(0.0);
                }
            }
            let cost = deep + 0.004 * f64::from(turn) * leg + 0.02 * f64::from(out) * leg;
            if cost < best.0 {
                best = (cost, end, pole);
            }
            if deep < 1e-3 * leg {
                break 'search;
            }
        }
    }
    let (_, ankle, knee) = best;
    // Toes ahead and a little out, heels down.
    let foot = DQuat::from_rotation_y(side * 0.28) * pitched(-0.14);
    let sole = ankle + foot * DVec3::new(0.0, -size.heel, size.ball);
    Astride {
        ankle,
        knee,
        foot,
        sole,
    }
}

fn knee_at(top: DVec3, end: DVec3, pole: DVec3, a: f64, b: f64) -> DVec3 {
    let to = end - top;
    let far = to.length().clamp((a - b).abs() + 1e-6, a + b);
    let to = to.normalize_or(DVec3::NEG_Y);
    let out = (pole - to * to.dot(pole)).normalize_or(to.any_orthonormal_vector());
    let c = ((a * a + far * far - b * b) / (2.0 * a * far)).clamp(-1.0, 1.0);
    top + (to * c + out * (1.0 - c * c).max(0.0).sqrt()) * a
}

/// A closed sheet from a grid of outer points and the same grid nearer to the skin.
fn sheet(m: &mut Mesh, outer: &[Vec<DVec3>], inner: &[Vec<DVec3>], tag: &str) {
    let (rows, n) = (outer.len(), outer[0].len());
    let base = m.positions.len() as u32;
    for q in outer.iter().chain(inner).flatten() {
        m.positions.push(q.to_array());
    }
    let id = |lower: bool, r: usize, c: usize| {
        base + ((if lower { rows } else { 0 } + r) * n + c) as u32
    };
    let mut face = |q: [u32; 4]| {
        m.faces.push(Face {
            indices: q.to_vec(),
            uvs: Vec::new(),
            tag: Some(tag.to_owned()),
        });
    };
    for r in 0..rows - 1 {
        for c in 0..n - 1 {
            let q = |l| {
                [
                    id(l, r, c),
                    id(l, r + 1, c),
                    id(l, r + 1, c + 1),
                    id(l, r, c + 1),
                ]
            };
            face(q(false));
            let [a, b, c, d] = q(true);
            face([d, c, b, a]);
        }
    }
    for c in 0..n - 1 {
        for (r, flip) in [(0, false), (rows - 1, true)] {
            let q = [
                id(false, r, c),
                id(false, r, c + 1),
                id(true, r, c + 1),
                id(true, r, c),
            ];
            face(if flip { [q[3], q[2], q[1], q[0]] } else { q });
        }
    }
    for r in 0..rows - 1 {
        for (c, flip) in [(0, true), (n - 1, false)] {
            let q = [
                id(false, r, c),
                id(false, r + 1, c),
                id(true, r + 1, c),
                id(true, r, c),
            ];
            face(if flip { [q[3], q[2], q[1], q[0]] } else { q });
        }
    }
}

/// A flat strap along a line; `broad` says which way it is broad at a point of it.
fn strap(
    line: &[DVec3],
    width: f64,
    thick: f64,
    broad: &dyn Fn(usize) -> DVec3,
) -> [Vec<Vec<DVec3>>; 2] {
    let n = line.len();
    let mut rows = [Vec::new(), Vec::new()];
    for i in 0..n {
        let along = (line[(i + 1).min(n - 1)] - line[i.saturating_sub(1)]).normalize_or(DVec3::Z);
        let w = broad(i);
        let w = (w - along * along.dot(w)).normalize_or(along.any_orthonormal_vector());
        let out = w.cross(along);
        for (row, s) in rows.iter_mut().zip([0.5, -0.5]) {
            let c = line[i] + out * thick * s;
            row.push(vec![c - w * width / 2.0, c + w * width / 2.0]);
        }
    }
    rows
}

fn add(m: &mut Mesh, part: &Mesh, tag: &str, place: &Place) {
    let base = m.positions.len() as u32;
    let to = |q: &[f64; 3]| (place.at + place.turn * DVec3::from_array(*q)).to_array();
    m.positions.extend(part.positions.iter().map(to));
    m.faces.extend(part.faces.iter().map(|f| Face {
        indices: f.indices.iter().map(|i| i + base).collect(),
        uvs: Vec::new(),
        tag: Some(tag.to_owned()),
    }));
}

/// A strap once round a body, in the plane through `c` across `axis`.
fn girdle(m: &mut Mesh, hull: &Hull, c: DVec3, axis: DVec3, size: [f64; 3], far: f64, tag: &str) {
    let [width, off, thick] = size;
    let u = (DVec3::Y - axis * axis.y).normalize_or(DVec3::X);
    let v = axis.cross(u);
    let n = 40;
    let radius = |a: f64, s: f64| {
        let c = c + axis * s * width / 2.0;
        let out = u * a.cos() + v * a.sin();
        hull.hit(c, out, far).map_or(0.0, |q| q.distance(c))
    };
    let angle = |k: usize| k as f64 / n as f64 * std::f64::consts::TAU;
    // Ears and the like stick out: a strap goes past them.
    let raw: Vec<f64> = (0..n)
        .map(|k| radius(angle(k), -1.0).max(radius(angle(k), 1.0)))
        .collect();
    let calm: Vec<f64> = (0..n)
        .map(|k| {
            let mut near: Vec<f64> = (0..5).map(|d| raw[(k + n + d - 2) % n]).collect();
            near.sort_by(f64::total_cmp);
            near[2]
        })
        .collect();
    let row = |lift: f64| -> Vec<Vec<DVec3>> {
        (0..=n)
            .map(|k| {
                let k = k % n;
                let out = u * angle(k).cos() + v * angle(k).sin();
                [1.0, -1.0]
                    .map(|s| c + axis * s * width / 2.0 + out * (calm[k] + off + lift))
                    .to_vec()
            })
            .collect()
    };
    sheet(m, &row(thick), &row(0.0), tag);
}

/// Saddle, pad, girth and stirrups, in the mount's own directions.
fn saddle(mount: &Mount, seat: DVec3, size: &Size, legs: &[Astride; 2]) -> Mesh {
    let k = size.leg / 0.9;
    let far = mount.far();
    let belly = mount
        .hull
        .hit(seat - DVec3::Y * 0.02 * k, DVec3::NEG_Y, far);
    let deep = belly.map_or(0.5 * k, |q| seat.y - q.y);
    let c = seat - DVec3::Y * (0.5 * deep).clamp(0.12 * k, 0.5 * k);
    let skin = |z: f64, a: f64| {
        let c = c.with_z(z);
        let out = DVec3::new(a.sin(), a.cos(), 0.0);
        let q = mount.hull.skin(c, out, far);
        (q.unwrap_or(c + out * 0.2 * k), out)
    };
    let sheet_of =
        |m: &mut Mesh, tag: &str, widest: f64, shape: &dyn Fn(f64, f64) -> (f64, f64), low: f64| {
            // shape: where along the back for -1..1, and how thick.
            let (rows, cols) = (22, 48);
            let mut grid = [Vec::new(), Vec::new()];
            for r in 0..=rows {
                let u = r as f64 / rows as f64 * 2.0 - 1.0;
                let mut row = [Vec::new(), Vec::new()];
                for i in 0..=cols {
                    let a = (i as f64 / cols as f64 * 2.0 - 1.0) * widest;
                    let (z, h) = shape(u, a);
                    let (q, out) = skin(seat.z + z, a);
                    row[0].push(q + out * (low + mount.plush + h));
                    row[1].push(q + out * low * 0.5);
                }
                let [a, b] = row;
                grid[0].push(a);
                grid[1].push(b);
            }
            // What the rays jump over is smoothed away.
            for g in &mut grid {
                for _ in 0..2 {
                    let was = g.clone();
                    for r in 1..rows {
                        for i in 1..cols {
                            let near =
                                was[r - 1][i] + was[r + 1][i] + was[r][i - 1] + was[r][i + 1];
                            g[r][i] = was[r][i] * 0.5 + near * 0.125;
                        }
                    }
                }
            }
            let [outer, inner] = grid;
            sheet(m, &outer, &inner, tag);
        };
    let mut m = Mesh::default();
    sheet_of(
        &mut m,
        "pad",
        1.25,
        &|u, _| (u * 0.31 * k, 0.006 * k),
        0.006 * k,
    );
    let edge = |u: f64| 1.0 - smooth((u.abs() - 0.8) / 0.2);
    sheet_of(
        &mut m,
        "leather",
        1.55,
        &|u, a| {
            let flap = smooth((a.abs() - 0.45) / 0.35);
            let (half, shift) = (0.25 - 0.09 * flap, 0.055 * flap);
            let bump = |at: f64, w: f64| (-((u - at) / w).powi(2)).exp();
            let over = (1.0 - (a / 0.62).powi(2)).max(0.0);
            let rim = bump(0.86, 0.16) * 0.075 + bump(-0.88, 0.24) * 0.1;
            let seat = (0.022 * edge(u) + rim) * over;
            ((u * half + shift) * k, (0.005 + seat) * k)
        },
        0.014 * k,
    );
    // Behind the forelegs, where the belly is slimmest.
    let round = |z: f64| {
        let c = DVec3::new(0.0, c.y, z);
        let out = |a: f64| DVec3::new(a.sin(), a.cos(), 0.0);
        let far = |a: f64| {
            mount
                .hull
                .hit(c, out(a), far)
                .map_or(far, |q| q.distance(c))
        };
        (0..24).map(|i| far(f64::from(i) * 0.2618)).sum::<f64>()
    };
    let places = (-4..=6).map(|i| seat.z + f64::from(i) * 0.03 * k);
    let z = places.min_by(|a, b| round(*a).total_cmp(&round(*b)));
    let girth = DVec3::new(0.0, c.y, z.unwrap_or(seat.z));
    girdle(
        &mut m,
        &mount.hull,
        girth,
        DVec3::Z,
        [0.075 * k, 0.004 * k + mount.plush, 0.008 * k],
        far,
        "leather",
    );
    for (leg, side) in legs.iter().zip([1.0, -1.0]) {
        let foot = Place {
            at: leg.sole,
            turn: leg.foot,
        };
        let w = 0.062 * k;
        let bow = [
            [-w, -0.006 * k, 0.0],
            [-w * 0.97, 0.05 * k, 0.0],
            [-w * 0.6, 0.105 * k, 0.0],
            [0.0, 0.13 * k, 0.0],
            [w * 0.6, 0.105 * k, 0.0],
            [w * 0.97, 0.05 * k, 0.0],
            [w, -0.006 * k, 0.0],
        ];
        add(&mut m, &kit::pipe(&bow, 0.005 * k, true, 8), "metal", &foot);
        let tread = Place {
            at: foot.at - foot.turn * DVec3::Y * 0.007 * k,
            ..foot
        };
        let plate = kit::block([2.0 * w, 0.011 * k, 0.045 * k], 0.004 * k);
        add(&mut m, &plate, "metal", &tread);
        let (high, _) = skin(seat.z + 0.05 * k, side * 0.75);
        let high = high + DVec3::X * side * 0.03 * k;
        let end = foot.at + foot.turn * DVec3::Y * 0.13 * k;
        let line: Vec<DVec3> = (0..=14)
            .map(|i| {
                let mut q = high.lerp(end, f64::from(i) / 14.0);
                let clear = mount.wide(q.y, q.z, side) + 0.022 * k;
                q.x = side * (q.x * side).max(clear);
                q
            })
            .collect();
        let [a, b] = strap(&line, 0.028 * k, 0.005 * k, &|_| DVec3::Z);
        if side > 0.0 {
            sheet(&mut m, &a, &b, "leather");
        } else {
            sheet(&mut m, &b, &a, "leather");
        }
    }
    m
}

/// The head of a mount: where a bit sits, and the straps that hold it.
struct Bridle {
    mesh: Mesh,
    head: String,
    /// Corners of the mouth, left and right, in the mount's own directions.
    bit: [DVec3; 2],
}

/// Which joint moves each corner most.
fn leading(scene: &Scene, node: &str) -> Vec<String> {
    let n = &scene.nodes[node];
    let Some(skin) = n.skin.as_ref().and_then(|s| scene.skins.get(s)) else {
        return Vec::new();
    };
    let most = |(i, w): (&[u16; 4], &[f32; 4])| {
        let k = (0..4).fold(0, |b, k| if w[k] > w[b] { k } else { b });
        skin.joints[usize::from(i[k])].clone()
    };
    skin.joint_indices
        .iter()
        .zip(skin.weights.iter())
        .map(most)
        .collect()
}

fn bridle(mount: &Mount, size: &Size) -> Option<Bridle> {
    let pre = mount.pre.as_ref()?;
    let (head, jaw) = (format!("{pre}_head"), format!("{pre}_jaw"));
    let at = mount.joint("head")?;
    let (node, points) = mount.bodies.first()?;
    let lead = leading(mount.scene, node);
    let own = points
        .iter()
        .zip(&lead)
        .filter(|(_, j)| **j == head || **j == jaw);
    let ahead = DVec3::new(0.0, -0.35, 1.0).normalize();
    let tip = own
        .map(|(q, _)| *q)
        .max_by(|a, b| (*a - at).dot(ahead).total_cmp(&(*b - at).dot(ahead)))?;
    let long = (tip - at).with_x(0.0);
    let (way, long) = (long.normalize_or(ahead), long.length());
    let far = mount.far();
    let k = (long / 0.5).clamp(0.3, 1.4).min(1.5 * size.leg / 0.9);
    let mut mesh = Mesh::default();
    let strap_size = [0.024 * k, 0.003 * k + 0.5 * mount.plush, 0.005 * k];
    let down = DVec3::new(0.0, -way.z, way.y).normalize_or(DVec3::NEG_Y);
    let down = if down.y > 0.0 { -down } else { down };
    // The middle of the muzzle there: between what is above and below.
    let middle = |t: f64, down: DVec3| {
        let c = (at + way * long * t).with_x(0.0);
        let (a, b) = (mount.hull.hit(c, -down, far), mount.hull.hit(c, down, far));
        match (a, b) {
            (Some(a), Some(b)) => a.midpoint(b),
            _ => c,
        }
    };
    let nose = middle(0.6, down);
    girdle(
        &mut mesh,
        &mount.hull,
        nose,
        way,
        strap_size,
        far,
        "leather",
    );
    // Behind the ears and down to the throat.
    let over = DVec3::new(0.0, 0.3, 1.0).normalize();
    let poll = middle(-0.1, over.cross(DVec3::X));
    girdle(
        &mut mesh,
        &mount.hull,
        poll,
        over,
        strap_size,
        far,
        "leather",
    );
    let low = middle(0.76, down);
    let under = mount
        .hull
        .hit(low, down, far)
        .map_or(0.0, |q| q.distance(low));
    let corner = low + down * under * 0.25;
    let bit = [1.0, -1.0].map(|side| {
        let x = mount.wide(corner.y, corner.z, side) + 0.008 * k;
        let q = corner.with_x(side * x);
        let ring = kit::pipe(
            &(0..=16)
                .map(|i| {
                    let a = f64::from(i) / 16.0 * std::f64::consts::TAU;
                    [0.0, 0.026 * k * a.cos(), 0.026 * k * a.sin()]
                })
                .collect::<Vec<_>>(),
            0.0035 * k,
            false,
            8,
        );
        let here = Place {
            at: q,
            turn: DQuat::IDENTITY,
        };
        add(&mut mesh, &ring, "metal", &here);
        let line: Vec<DVec3> = (0..=12)
            .map(|i| {
                let c = poll.lerp(q.with_x(0.0), f64::from(i) / 12.0 * 0.95);
                c.with_x(side * (mount.wide(c.y, c.z, side) + 0.006 * k + 0.5 * mount.plush))
            })
            .collect();
        let [a, b] = strap(&line, 0.02 * k, 0.005 * k, &|_| down.cross(DVec3::X));
        if side > 0.0 {
            sheet(&mut mesh, &a, &b, "leather");
        } else {
            sheet(&mut mesh, &b, &a, "leather");
        }
        q
    });
    Some(Bridle { mesh, head, bit })
}

/// A mesh given in the mount's own directions, as the joint that carries it sees it.
fn into(mount: &Mount, joint: &str, mut m: Mesh) -> Mesh {
    let home = DMat4::from_rotation_translation(mount.home.turn, mount.home.at);
    let to = mount.rest.world[joint].inverse() * home;
    for q in &mut m.positions {
        *q = to.transform_point3(DVec3::from_array(*q)).to_array();
    }
    m
}

/// What holds still on a mount: the seat of an animal, or that of a bicycle.
struct Seat {
    at: DVec3,
    /// The joint or node it goes along with.
    on: String,
}

fn seat(m: &Mount, cx: &Ctx, o: &p::CharacterRide, size: &Size) -> Result<Seat, ErrorInfo> {
    let given = o.seat.map(|q| finite3(cx, "seat", q)).transpose()?;
    let given = given.map(|q| {
        let w = m.rest.world[m.id].transform_point3(DVec3::from_array(q));
        let b = undone(&m.home);
        b.at + b.turn * w
    });
    let Some(pre) = &m.pre else {
        let below = subtree(m.scene, m.id);
        let saddles = below.iter().filter(|n| n.ends_with("_saddle"));
        let saddle = saddles.min_by_key(|n| n.len());
        let on = saddle.map_or(m.id, |s| s).to_owned();
        if let Some(at) = given {
            return Ok(Seat { at, on });
        }
        let (low, high) = match saddle.and_then(|s| m.bodies.iter().find(|b| b.0 == *s)) {
            Some((_, q)) => q
                .iter()
                .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| {
                    (a.min(*q), b.max(*q))
                }),
            None => (m.low, m.high),
        };
        let at = low.midpoint(high) - DVec3::Z * if saddle.is_some() { 0.03 } else { 0.0 };
        let y = m.top(at.x, at.z).unwrap_or(high.y);
        return Ok(Seat {
            at: at.with_y(y),
            on,
        });
    };
    let at = |n: &str| m.joint(n).unwrap_or_default();
    let (hips, chest) = (at("hips"), at("chest"));
    let at = match given {
        Some(q) => q,
        None => {
            if (chest - hips).normalize_or(DVec3::Z).y > 0.8 {
                let text = format!("'{}' stands upright: there is no back to sit on", m.id);
                return Err(invalid(cx, "on", m.id, text).with_hint(
                    "Give the place to sit as seat:[x,y,z], in its own coordinates: on its shoulders, say.",
                ));
            }
            let four = m.joint("wrist_l").is_some() && m.joint("hock_l").is_some();
            let z = match m.joint("wing_l") {
                // Before the wings, so that these do not beat against the legs.
                Some(w) => w.z + 0.1 * size.leg,
                None => hips.z + (chest.z - hips.z) * if four { 0.87 } else { 0.6 },
            };
            let y = m.top(0.0, z).unwrap_or(chest.y);
            DVec3::new(0.0, y, z)
        }
    };
    // The joint that moves the skin there.
    let (node, points) = &m.bodies[0];
    let lead = leading(m.scene, node);
    let line = ["hips", "spine", "chest", "neck", "neck_2", "head"].map(|n| format!("{pre}_{n}"));
    let near = points.iter().zip(&lead).filter(|(_, j)| line.contains(j));
    let near = near.min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)));
    let on = near.map_or(line[2].clone(), |n| n.1.clone());
    Ok(Seat { at, on })
}

/// The two ends of what is held or trodden on: the corners farthest to each side.
fn ends(m: &Mount, root: &str, share: f64) -> Option<[Vec<DVec3>; 2]> {
    let below: BTreeSet<String> = subtree(m.scene, root).into_iter().collect();
    let all = m.bodies.iter().filter(|b| below.contains(&b.0));
    let all: Vec<DVec3> = all.flat_map(|b| b.1.iter().copied()).collect();
    let most = all.iter().map(|q| q.x.abs()).fold(0.0, f64::max);
    let of = |s: f64| -> Vec<DVec3> {
        all.iter()
            .filter(|q| q.x * s > most * share)
            .copied()
            .collect()
    };
    let out = [of(1.0), of(-1.0)];
    (most > 1e-3 && out.iter().all(|e| !e.is_empty())).then_some(out)
}

fn mean(all: &[DVec3]) -> DVec3 {
    all.iter().sum::<DVec3>() / all.len().max(1) as f64
}

fn named_end(scene: &Scene, id: &str, end: &str) -> Option<String> {
    subtree(scene, id).into_iter().find(|n| n.ends_with(end))
}

/// Rounds off a row of turns.
fn calm(all: &[DQuat], reach: usize) -> Vec<DQuat> {
    let mut out = all.to_vec();
    for _ in 0..2 {
        let was = out.clone();
        for (k, q) in out.iter_mut().enumerate() {
            let near = &was[k.saturating_sub(reach)..(k + reach + 1).min(was.len())];
            let sum = near.iter().fold(glam::DVec4::ZERO, |s, n| {
                let v = glam::DVec4::from(*n);
                s + if n.dot(was[k]) < 0.0 { -v } else { v }
            });
            *q = DQuat::from_vec4(sum.normalize_or(glam::DVec4::W));
        }
    }
    out
}

fn yaw_of(q: DQuat) -> f64 {
    let z = q * DVec3::Z;
    z.x.atan2(z.z)
}

/// Where it is while the mount is at rest, in the mount's own directions.
fn place_at_rest(m: &Mount, f: &Fixed) -> Option<DVec3> {
    let w = within(&m.carried(m.rest, &f.node)?, &f.at);
    let b = undone(&m.home);
    Some(b.at + b.turn * w.at)
}

/// What the hands do all the way.
struct Hold {
    hand: Hand,
    /// Turns of the fingers in their parents; none for a hand that lies flat.
    fist: Vec<(String, DQuat)>,
    to: Fixed,
}

pub fn character_ride(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterRide,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let (id, on) = (&o.character, &o.on);
    require(scene, cx, "character", id, Kind::Node)?;
    require(scene, cx, "on", on, Kind::Node)?;
    let from = o.from.unwrap_or(0);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(cx, "from", id, "must be within a million frames"));
    }
    let lean = o.lean_deg.map(|l| {
        if (-60.0..=80.0).contains(&l) {
            Ok(l.to_radians())
        } else {
            let m = format!("must be from -60 to 80, got {l}");
            Err(invalid(cx, "lean_deg", id, m))
        }
    });
    let lean = lean.transpose()?;
    let found = find(scene, cx, id, o.joints.as_ref())?;
    let below = subtree(scene, on);
    let mine = subtree(scene, id);
    if mine.contains(on) || below.contains(id) {
        let m =
            format!("'{id}' and '{on}' are parts of each other; they must be nodes of their own");
        return Err(invalid(cx, "on", on, m));
    }

    // As long as the mount moves, or what it stands on.
    let mut moving: BTreeSet<String> = below.iter().cloned().collect();
    let mut up = scene.nodes[on].parent.clone();
    while let Some(u) = up {
        up = scene.nodes[&u].parent.clone();
        moving.insert(u);
    }
    let tied = scene
        .constraints
        .values()
        .any(|c| c.on_node() && c.followers().iter().any(|f| moving.contains(*f)));
    let last = scene
        .tracks
        .iter()
        .filter(|((n, _), _)| tied || moving.contains(n));
    let last = last.filter_map(|(_, t)| t.keys.last()).map(|k| k.0).max();
    let last = last.map_or(from, |k| k.div_euclid(TICKS_PER_FRAME).max(from));
    let end = o.to.unwrap_or(last);
    if end < from || end - from > MOST {
        let m = format!("the ride must end at or after from, and last at most {MOST} frames; it goes from {from} to {end}");
        return Err(invalid(cx, "to", id, m).with_hint("Give from and to."));
    }

    let rest = Pose::evaluate_unconstrained(scene, None, &scene.nodes_in_order());
    let mount = Mount::new(scene, cx, on, &rest)?;
    let feet = [0, 1].map(|k| found.body.legs[k].end);
    let size = Size {
        leg: found.body.leg(),
        heel: feet[0].y.midpoint(feet[1].y),
        ball: found.body.ball,
        hip: (found.body.legs[0].top.x - found.body.legs[1].top.x).abs() / 2.0,
    };
    let leg = size.leg;
    let mut seat = seat(&mount, cx, o, &size)?;
    let beast = mount.pre.is_some();
    let tack_name = |n: &str| format!("{on}_{n}");
    let worn = scene.nodes.contains_key(&tack_name("saddle"));
    let tack = o.tack.unwrap_or(beast && o.seat.is_none() && !worn);
    let skin = seat.at;
    if beast && (tack || (worn && o.seat.is_none())) {
        seat.at.y += 0.036 * leg / 0.9 + mount.plush;
    }
    let hips = seat.at + DVec3::Y * OVER * leg;
    if beast && seat.at.y < 0.42 * leg {
        ch.warnings.push(format!(
            "character.ride '{id}': the back of '{on}' is only {:.2} m high, low for a rider with legs of {leg:.2} m; make the mount taller or the rider smaller",
            seat.at.y
        ));
    }

    // Feet: on pedals that turn, where told, or down the flanks.
    let fixed = |node: &str, at: Place| {
        let b = undone(&mount.carried(&rest, node).unwrap_or(mount.home));
        // Given in the mount's directions; kept as the node has it.
        Fixed {
            node: node.to_owned(),
            at: within(&within(&b, &mount.home), &at),
        }
    };
    let in_own = |q: [f64; 3]| {
        let w = mount.rest.world[on].transform_point3(DVec3::from_array(q));
        let b = undone(&mount.home);
        b.at + b.turn * w
    };
    let pair = |name: &str, v: &Option<[[f64; 3]; 2]>| -> Result<Option<[DVec3; 2]>, ErrorInfo> {
        let Some([a, b]) = v else { return Ok(None) };
        Ok(Some([
            in_own(finite3(cx, name, *a)?),
            in_own(finite3(cx, name, *b)?),
        ]))
    };
    let pedals = named_end(scene, on, "_pedals").filter(|_| !beast);
    let trodden: Option<[Fixed; 2]> = match pair("feet", &o.feet)? {
        Some(two) => Some(two.map(|q| {
            fixed(
                &seat.on,
                Place {
                    at: q,
                    turn: DQuat::IDENTITY,
                },
            )
        })),
        None => pedals.as_ref().and_then(|n| {
            let two = ends(&mount, n, 0.5)?;
            Some(two.map(|e| {
                let top = e.iter().map(|q| q.y).fold(f64::MIN, f64::max);
                fixed(
                    n,
                    Place {
                        at: mean(&e).with_y(top),
                        turn: DQuat::IDENTITY,
                    },
                )
            }))
        }),
    };
    let legs = [true, false].map(|left| astride(&mount, &found, &size, hips, left));

    // Hands.
    let which = o.hands.unwrap_or(p::RideHands::Both);
    let held = [
        matches!(which, p::RideHands::Both | p::RideHands::Left),
        matches!(which, p::RideHands::Both | p::RideHands::Right),
    ];
    let bars = named_end(scene, on, "_steering").filter(|_| !beast);
    let grips = pair("grips", &o.grips)?;
    let arm = found.body.arms[0].map_or(0.6 * leg, |l| {
        l.top.distance(l.middle) + l.middle.distance(l.end)
    });
    let bars_held = grips.is_some() || bars.is_some();
    let mut holds: Vec<Hold> = Vec::new();
    for k in 0..2 {
        let Some(hand) = hand_of(scene, &found, k) else {
            continue;
        };
        let left = k == 0;
        let side = if left { 1.0 } else { -1.0 };
        let stick = if !held[k] {
            None
        } else if let Some(two) = &grips {
            let q = two[k];
            let d = DVec3::X * 0.06 * leg;
            Some((rod(q - d, q + d, 0.016 * leg / 0.9), seat.on.clone()))
        } else if let Some(n) = &bars {
            ends(&mount, n, 0.78).map(|e| {
                // From the inner to the outer half of the grip.
                let most = e[k].iter().map(|q| q.x * side).fold(0.0, f64::max);
                let least = e[k].iter().map(|q| q.x * side).fold(f64::MAX, f64::min);
                let mid = most.midpoint(least);
                let part = |outer: bool| -> Vec<DVec3> {
                    let of = e[k].iter().filter(|q| (q.x * side > mid) == outer);
                    of.copied().collect()
                };
                let (a, b) = (mean(&part(false)), mean(&part(true)));
                (rod(a, b, 0.0165), n.clone())
            })
        } else {
            // Reins, or the neck: fists before the belly, over what is there.
            let z = seat.at.z + 0.62 * arm;
            let y = mount.top(0.0, z).unwrap_or(0.0) + 0.1 * leg;
            let y = y.max(seat.at.y + 0.2 * leg).min(seat.at.y + 0.55 * leg);
            let q = DVec3::new(side * 0.075 * leg, y, z);
            let d = DVec3::new(0.0, 0.06, 0.02) * leg;
            Some((rod(q - d, q + d, 0.011 * leg / 0.9), seat.on.clone()))
        };
        let (fist, to) = match stick {
            Some((thing, node)) => {
                let shoulder = hips + DVec3::new(side * 0.2 * leg, 0.6 * leg, 0.1 * leg);
                let way = if bars_held {
                    (thing.grip - shoulder) * DVec3::new(0.3, 1.0, 1.0)
                } else {
                    DVec3::new(-side * 0.25, -0.1, 1.0)
                };
                let (palm, place) = grasp(&hand, &thing, way, None);
                let fist = close(scene, &found, &hand, (palm, place), &thing);
                (fist, fixed(&node, place))
            }
            None => {
                // Flat on the thigh.
                let l = &legs[k];
                let top = hips + DVec3::X * side * size.hip;
                let limb = &found.body.legs[k];
                let (a, b) = (
                    limb.top.distance(limb.middle),
                    limb.middle.distance(limb.end),
                );
                let knee = knee_at(top, l.ankle, l.knee, a, b);
                let along = (knee - top).normalize_or(DVec3::Z);
                let palm = Palm::new(left, along, DVec3::NEG_X * side);
                let at = top.lerp(knee, 0.5) - palm.out * 0.11 * leg;
                let turn = DQuat::from_mat3(&(palm.frame() * hand.palm.frame().transpose()));
                let place = Place {
                    at,
                    turn: turn.normalize(),
                };
                (Vec::new(), fixed(&seat.on, place))
            }
        };
        holds.push(Hold { hand, fist, to });
    }

    // Where everything is, frame by frame.
    let mut ids: Vec<&str> = found.joints.iter().map(String::as_str).collect();
    ids.extend(mine.iter().chain(&below).map(String::as_str));
    let fps = frames_per_second(scene);
    // Getting on takes its time before, getting off after.
    let climb = (CLIMB * (leg / 0.9).sqrt() * fps).round() as i64;
    let (on_it, off_it) = (o.get_on == Some(true), o.get_off == Some(true));
    let begin = from - if on_it { climb } else { 0 };
    let close = end + if off_it { climb } else { 0 };
    if begin < from.min(0) {
        let m = format!(
            "getting on takes {climb} frames, so from must be {climb} or later; got {from}"
        );
        return Err(invalid(cx, "from", id, m).with_hint(
            "The mount starts to move at `from`: give its move the same frame as from.",
        ));
    }
    let film: Poses = poses(scene, cx, Some((begin, close)), &ids)?;
    let count = (close - begin + 1) as usize;
    let (first, past) = ((from - begin) as usize, (end - begin) as usize);
    let lost = || {
        let m = format!("'{on}' is skewed or flattened, nobody can sit on it");
        invalid(cx, "on", on, m)
    };
    let places = |n: &str| -> Result<Vec<Place>, ErrorInfo> {
        (0..count)
            .map(|k| mount.carried(film.at(k), n).ok_or_else(lost))
            .collect()
    };
    let seats = places(&seat.on)?;

    // So far that the arms reach the handlebar.
    let mut need = 0.0f64;
    for h in holds.iter().filter(|h| bars_held && !h.fist.is_empty()) {
        let Some(l) = found.body.arms[usize::from(!h.hand.left)] else {
            continue;
        };
        let wrist = place_at_rest(&mount, &h.to).ok_or_else(lost)?;
        let up = l.top - found.body.hips;
        let reach = |a: f64| (hips + pitched(a * 0.75) * up).distance(wrist);
        let steps = (0..70).map(|k| f64::from(k) * 0.02);
        let first = steps.clone().find(|a| reach(*a) < 0.93 * arm);
        let best = || steps.min_by(|a, b| reach(*a).total_cmp(&reach(*b)));
        need = need.max(first.or_else(best).unwrap_or(0.0));
    }

    // The pedals turn as fast as the way goes by.
    let mut spun: Option<(String, Vec<f64>)> = None;
    if let Some(n) =
        pedals.filter(|n| !scene.tracks.contains_key(&(n.clone(), TrackPath::Rotation)))
    {
        let wheel =
            named_end(scene, on, "_wheel_back").map_or(0.34, |w| mount.spot(&w).y - mount.low.y);
        let (mut turn, mut list) = (0.0, vec![0.0]);
        for w in seats.windows(2) {
            let d = w[1].at - w[0].at;
            turn += d.dot(w[0].turn * DVec3::Z) / (wheel.max(0.05) * GEAR);
            list.push(turn);
        }
        if turn.abs() > 1e-3 {
            spun = Some((n, list));
        }
    }

    // The back is steadier than the mount, and leans with the speed.
    let speed: Vec<f64> = (0..count)
        .map(|k| {
            let w = (0.3 * fps) as usize;
            let (a, b) = (k.saturating_sub(w), (k + w).min(count - 1));
            let d = seats[b].at - seats[a].at;
            d.length() / ((b - a).max(1) as f64 / fps)
        })
        .collect();
    let usual = |k: usize| {
        let fast = smooth((speed[k] / (leg / 0.9).sqrt() - 2.5) / 4.5);
        if beast {
            0.04 + 0.3 * fast
        } else if bars_held {
            need.max(0.2) + 0.12 * fast
        } else {
            0.03
        }
    };
    let even = |q: DQuat, share: f64| q.slerp(turned(yaw_of(q)), share);
    let reach = (0.16 * fps).round() as usize;
    let chests: Vec<DQuat> = (0..count)
        .map(|k| even(seats[k].turn, 0.6) * pitched(lean.unwrap_or_else(|| usual(k))))
        .collect();
    let chests = calm(&chests, reach);
    let heads: Vec<DQuat> = seats.iter().map(|s| even(s.turn, 0.8)).collect();
    let heads = calm(&heads, reach);

    let (sk, built) = (&found.sk, turned(-found.built));
    let given = |j: &str| built * turn_of(&found.rest.world[j]);
    let mut driven: Vec<&String> = vec![&sk.hips];
    driven.extend(sk.spine.iter().chain(&sk.neck));
    driven.extend(sk.legs.iter().flatten().chain(sk.toes.iter().flatten()));
    for h in &holds {
        driven.extend(&h.hand.arm);
        driven.extend(h.hand.fingers.iter().flat_map(|f| &f.joints));
    }
    let blades: Vec<String> = holds
        .iter()
        .filter_map(|h| scene.nodes[&h.hand.arm[0]].parent.clone())
        .filter(|b| found.joints.contains(b) && !driven.contains(&b))
        .collect();
    driven.extend(&blades);

    let mut turns: BTreeMap<String, Vec<Vec<f64>>> = BTreeMap::new();
    let mut spots: Vec<Vec<f64>> = Vec::with_capacity(count);
    let mut short = 0.0f64;
    let gear = |n: &str, k: usize| -> DQuat {
        match &spun {
            Some((s, list)) if s == n => pitched(list[k]),
            _ => DQuat::IDENTITY,
        }
    };
    let place_of = |f: &Fixed, k: usize| -> Option<Place> {
        let q = mount.carried(film.at(k), &f.node)?;
        let gear = gear(&f.node, k);
        if gear == DQuat::IDENTITY {
            return Some(within(&q, &f.at));
        }
        // Turned about its own axle.
        let axle = mount.spot(&f.node);
        let at = axle + gear * (f.at.at - axle);
        Some(within(&q, &Place { at, ..f.at }))
    };
    let chest = sk.spine.last().unwrap_or(&sk.hips);
    let head = sk.neck.last().unwrap_or(chest);
    // How somebody stands or sits whose joints are there.
    let stance = |world: &dyn Fn(&str) -> DMat4| -> Stance {
        let spot = |j: &str| world(j).w_axis.truncate();
        let turn = |j: &str| (turn_of(&world(j)) * given(j).inverse()).normalize();
        let pelvis = turn(&sk.hips);
        Stance {
            hips: spot(&sk.hips),
            pelvis,
            chest: turn(chest),
            head: turn(head),
            legs: [0, 1].map(|s| {
                let [a, b, c] = [0, 1, 2].map(|i| spot(&sk.legs[s][i]));
                let knee = (b - a.midpoint(c)) / leg + pelvis * DVec3::Z * 0.1;
                (c, knee, turn(&sk.legs[s][2]))
            }),
            hands: holds
                .iter()
                .map(|h| {
                    let w = world(&h.hand.arm[2]);
                    let rest = turn_of(&found.rest.world[&h.hand.arm[2]]);
                    Place {
                        at: w.w_axis.truncate(),
                        turn: turn_of(&w) * rest.inverse(),
                    }
                })
                .collect(),
            fist: 0.0,
        }
    };
    let seated = |k: usize| -> Option<Stance> {
        let s = &seats[k];
        let bow = if bars_held { 0.35 } else { 0.12 };
        let mut stand = Stance {
            hips: s.at + s.turn * hips,
            pelvis: s.turn.slerp(chests[k], bow),
            chest: chests[k],
            head: heads[k],
            legs: [0, 1].map(|i| {
                let l = &legs[i];
                (s.at + s.turn * l.ankle, s.turn * l.knee, s.turn * l.foot)
            }),
            hands: Vec::new(),
            fist: 1.0,
        };
        if let Some(two) = &trodden {
            for (i, out) in [1.0, -1.0].into_iter().enumerate() {
                let at = place_of(&two[i], k)?.at;
                // The toes dip as the pedal comes up behind.
                let low = (s.turn.inverse() * (at - s.at)).y;
                let dip = ((low - hips.y) / leg + 0.95) * 0.5;
                let foot = s.turn * pitched(dip.clamp(-0.1, 0.35));
                let ankle = at + foot * DVec3::new(0.0, size.heel, -size.ball);
                stand.legs[i] = (ankle, s.turn * DVec3::new(out * 0.12, 0.3, 1.0), foot);
            }
        }
        for h in &holds {
            stand.hands.push(place_of(&h.to, k)?);
        }
        Some(stand)
    };

    // From the ground beside it, and back to there.
    let bank = |side: f64| {
        mount
            .wide(seat.at.y - 0.25 * leg, hips.z, side)
            .max(size.hip)
    };
    let before_it = on_it.then(|| stance(&|j| film.at(0).world[j]));
    let mut side = 1.0;
    if let Some(s) = &before_it {
        let q = undone(&seats[0]);
        let q = q.at + q.turn * s.hips;
        side = if q.x < 0.0 { -1.0 } else { 1.0 };
        let off = q.x.abs() - bank(side);
        if !(0.1 * leg..1.3 * leg).contains(&off) || (q.z - hips.z).abs() > 1.2 * leg {
            let w = seats[0];
            let to = DVec3::new(bank(1.0) + 0.5 * leg, 0.0, hips.z + 0.15 * leg);
            let to = w.at + w.turn * to;
            let m = format!("'{id}' must stand beside '{on}' at frame {begin} to get on");
            return Err(invalid(cx, "get_on", id, m).with_hint(format!(
                "First have them walk there, arriving by frame {begin}: character.move with {{\"kind\":\"walk\",\"to\":[{:.2},y,{:.2}]}}.",
                to.x, to.z
            )));
        }
        let gone = seats[0].at.distance(seats[first].at);
        if gone > 0.3 * leg {
            ch.warnings.push(format!(
                "character.ride '{id}': '{on}' moves {gone:.2} m while they get on (frames {begin} to {from}); have it wait until frame {from}"
            ));
        }
    }
    let after_it = off_it.then(|| {
        let s = &seats[past];
        let low = film.at(past);
        let low = mount.bodies.iter().flat_map(|b| corners(scene, low, &b.0));
        let low = low.map(|q| q.y).fold(f64::INFINITY, f64::min);
        let yaw = turned(yaw_of(s.turn));
        let at = s.at + s.turn * DVec3::new(side * (bank(side) + 0.5 * leg), 0.0, hips.z);
        let hip = found.rest.world[&sk.hips].w_axis.truncate();
        // As it was built, at ease, set down there.
        let own = DMat4::from_rotation_translation(yaw, at.with_y(low))
            * DMat4::from_translation(found.body.hips)
            * DMat4::from_quat(built)
            * DMat4::from_translation(-hip);
        stance(&|j| own * found.rest.world[j])
    });
    let tall = seat.at.y > 1.15 * leg;
    let pommel = (beast && tall && !bars_held).then(|| {
        [0.36, 0.2].map(|ahead| {
            let (x, z) = (side * 0.1 * leg, seat.at.z + ahead * leg);
            let y = mount.top(x, z).unwrap_or(seat.at.y).max(seat.at.y);
            DVec3::new(x, y + 0.1 * leg, z)
        })
    });
    let way = Way {
        pommel,
        side,
        tall,
        leg,
        beside: DVec3::new(
            side * (bank(side) + 0.3 * leg),
            if tall {
                hips.y + 0.1 * leg
            } else {
                found.body.hips.y.max(hips.y)
            },
            hips.z,
        ),
        above: hips + DVec3::new(0.0, if tall { 0.14 } else { 0.04 } * leg, -0.03 * leg),
        over: {
            let z = hips.z - 0.55 * leg;
            let y = mount.top(0.0, z).unwrap_or(seat.at.y);
            DVec3::new(side * 0.05 * leg, y.max(seat.at.y) + 0.2 * leg, z)
        },
    };

    for (k, place) in seats.iter().enumerate() {
        let pose = film.at(k);
        let mut now = seated(k).ok_or_else(lost)?;
        // How much of the pose on the ground is left, joint by joint.
        let mut old: Option<(&Pose, f64)> = None;
        if let Some(a) = before_it.as_ref().filter(|_| k < first) {
            let u = k as f64 / first as f64;
            now = way.at(u, a, &now, place);
            old = Some((pose, 1.0 - smooth(u / 0.14)));
        } else if let Some(a) = after_it.as_ref().filter(|_| k > past) {
            let u = (count - 1 - k) as f64 / (count - 1 - past) as f64;
            now = way.at(u, a, &now, place);
            old = Some((&found.rest, 1.0 - smooth(u / 0.14)));
        } else {
            for (i, l) in found.body.legs.iter().enumerate() {
                let out = if i == 0 { 1.0 } else { -1.0 };
                let top = now.hips + now.pelvis * DVec3::X * out * size.hip;
                let long = l.top.distance(l.middle) + l.middle.distance(l.end);
                short = short.max(top.distance(now.legs[i].0) - long);
            }
        }
        let mut doll = Doll {
            scene,
            pose,
            local: BTreeMap::new(),
        };
        // From the pose it was built at ease in, whatever it did before.
        for j in &driven {
            doll.local
                .insert((*j).clone(), found.rest.local[*j].matrix());
        }
        let up = doll.above(&sk.hips);
        let spot = up.inverse().transform_point3(now.hips);
        let turn = |doll: &mut Doll, j: &str, q: DQuat| doll.turn(j, q * given(j));
        let q = (turn_of(&up).inverse() * now.pelvis * given(&sk.hips)).normalize();
        doll.set(&sk.hips, q, Some(spot));
        let n = sk.spine.len().max(1) as f64;
        for (i, j) in sk.spine.iter().enumerate() {
            turn(
                &mut doll,
                j,
                now.pelvis.slerp(now.chest, (i + 1) as f64 / n),
            );
        }
        let n = sk.neck.len().max(1) as f64;
        for (i, j) in sk.neck.iter().enumerate() {
            turn(&mut doll, j, now.chest.slerp(now.head, (i + 1) as f64 / n));
        }
        for (i, (ankle, knee, foot)) in now.legs.iter().enumerate() {
            let top = doll.spot(&sk.legs[i][0]);
            let [a, b] = bend(&found.body.legs[i], top, *ankle, *knee);
            for (j, q) in sk.legs[i].iter().zip([a, b, *foot]) {
                turn(&mut doll, j, q);
            }
        }
        let face = yaw_of(now.chest);
        for (h, to) in holds.iter().zip(&now.hands) {
            arm_to(&mut doll, &found, &h.hand, to, 1.0, (face, 0.0));
            for (j, q) in &h.fist {
                let open = DQuat::from_array(found.rest.local[j].rotation);
                doll.set(j, open.slerp(*q, now.fist), None);
            }
        }
        for j in &driven {
            let mut q = turn_of(&doll.local[*j]);
            if let Some((was, share)) = old.filter(|o| o.1 > 0.0 && **j != sk.hips) {
                q = q.slerp(DQuat::from_array(was.local[*j].rotation), share);
            }
            let list = turns.entry((*j).clone()).or_default();
            let q = match list.last() {
                Some(l) if DQuat::from_slice(l).dot(q) < 0.0 => -q,
                _ => q,
            };
            list.push(q.to_array().to_vec());
        }
        spots.push(doll.local[&sk.hips].w_axis.truncate().to_array().to_vec());
    }

    // Before one holds them and after, the reins lie on the neck.
    let loose: Vec<f64> = (0..count)
        .map(|k| {
            let u = if k < first {
                k as f64 / first as f64
            } else if k > past {
                (count - 1 - k) as f64 / (count - 1 - past) as f64
            } else {
                1.0
            };
            1.0 - smooth((u - REINS.0) / (REINS.1 - REINS.0))
        })
        .collect();

    // Saddle, bridle and reins.
    let mut wear: Vec<(String, Option<String>, MeshAsset)> = Vec::new();
    if tack && beast {
        let m = saddle(&mount, skin, &size, &legs);
        let m = MeshAsset::new(into(&mount, &seat.on, m));
        wear.push((tack_name("saddle"), Some(seat.on.clone()), m));
        if let Some(b) = bridle(&mount, &size) {
            let heads: Vec<Place> = places(&b.head)?;
            let m = MeshAsset::new(into(&mount, &b.head, b.mesh.clone()));
            wear.push((tack_name("bridle"), Some(b.head.clone()), m));
            if held.iter().any(|h| *h) && !holds.is_empty() {
                let m = reins(
                    &mount,
                    &film,
                    (&b, &heads),
                    (&seats, &holds),
                    (held, begin, &loose),
                    leg,
                )
                .ok_or_else(lost)?;
                wear.push((tack_name("reins"), None, m));
            }
        }
    }
    let wheels = spun.as_ref().map(|(n, list)| {
        let own = DQuat::from_array(rest.local[n].rotation);
        let list: Vec<Vec<f64>> = list
            .iter()
            .map(|a| (own * pitched(*a)).to_array().to_vec())
            .collect();
        (n.clone(), list)
    });
    let last_of = |j: &str| {
        scene
            .tracks
            .contains_key(&(j.to_owned(), TrackPath::Rotation))
    };
    // What it did before stays until the frame before.
    let before = (begin > 0 && driven.iter().any(|j| last_of(j)))
        .then(|| poses(scene, cx, Some((begin - 1, begin - 1)), &ids))
        .transpose()?;
    let hips_joint = sk.hips.clone();
    let told = {
        let w = mount.home.at + mount.home.turn * skin;
        rest.world[on].inverse().transform_point3(w)
    };
    // Spines under a saddle would go through it and the rider.
    let bare = (beast && o.seat.is_none())
        .then(|| bald(&mount, skin, leg))
        .flatten();
    drop(mount);
    if let Some((node, asset, skin)) = bare {
        let n = &scene.nodes[&node];
        let (mesh, bind) = (n.mesh.clone(), n.skin.clone());
        if let (Some(m), Some(s)) = (mesh, bind) {
            scene.meshes.insert(m.clone(), asset);
            scene.skins.insert(s, std::sync::Arc::new(skin));
            ch.update(&m);
            ch.notes.push(format!(
                "character.ride '{id}': took the spines of `{node}` off where the saddle sits"
            ));
        }
    }

    for (j, list) in &turns {
        if let Some(b) = &before {
            let was = vec![b.at(0).local[j].rotation.to_vec()];
            write_track(scene, j, TrackPath::Rotation, begin - 1, &was, 0.0);
        }
        write_track(scene, j, TrackPath::Rotation, begin, list, 1e-5);
        ch.update(j);
    }
    if let Some(b) = &before {
        let was = vec![b.at(0).local[&hips_joint].translation.to_vec()];
        write_track(
            scene,
            &hips_joint,
            TrackPath::Translation,
            begin - 1,
            &was,
            0.0,
        );
    }
    let near = (leg * 1e-5).clamp(1e-9, 1e-4);
    write_track(
        scene,
        &hips_joint,
        TrackPath::Translation,
        begin,
        &spots,
        near,
    );
    if let Some((n, list)) = wheels {
        write_track(scene, &n, TrackPath::Rotation, begin, &list, 1e-5);
        ch.update(&n);
    }
    let made: Vec<String> = wear.iter().map(|w| format!("`{}`", w.0)).collect();
    dress(scene, cx, o, wear, ch)?;

    if short > 0.03 * leg {
        ch.warnings.push(format!(
            "character.ride '{id}': the feet are {short:.2} m short of where they should be; lower the seat or take a taller rider"
        ));
    }
    let with = if made.is_empty() {
        String::new()
    } else {
        format!("; made {}", made.join(", "))
    };
    ch.notes.push(format!(
        "character.ride '{id}': on '{on}' from frame {from} to {end}, seat at [{:.2}, {:.2}, {:.2}] in its coordinates, on `{}`{with}",
        told.x, told.y, told.z, seat.on
    ));
    Ok(())
}

/// The horns and spines of a mount without those that stand where one sits.
fn bald(m: &Mount, seat: DVec3, leg: f64) -> Option<(String, MeshAsset, Skin)> {
    let node = format!("{}_horn", m.pre.as_ref()?);
    let n = m.scene.nodes.get(&node)?;
    let (mesh, skin) = (n.mesh.as_ref()?, n.skin.as_ref()?);
    let asset = m
        .scene
        .meshes
        .get(mesh)
        .filter(|a| a.shapes.is_none() && a.moves.is_none())?;
    let b = undone(&m.home);
    let points: Vec<DVec3> = corners(m.scene, m.rest, &node)
        .into_iter()
        .map(|q| b.at + b.turn * q)
        .collect();
    let under = |q: &DVec3| {
        let d = (*q - seat) / leg;
        d.x.abs() < 0.2 && (-0.38..0.38).contains(&d.z) && (-0.25..0.9).contains(&d.y)
    };
    // Whole spines: the pieces that hang together.
    let mut root: Vec<usize> = (0..points.len()).collect();
    fn top(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for f in &asset.mesh.faces {
        let a = top(&mut root, f.indices[0] as usize);
        for i in &f.indices[1..] {
            let b = top(&mut root, *i as usize);
            root[b] = a;
        }
    }
    // Not the bones of wings, which start there but reach out.
    let side = |q: &DVec3| q.x.abs() > 0.2 * leg;
    let reach: BTreeSet<usize> = (0..points.len())
        .filter(|i| side(&points[*i]))
        .map(|i| top(&mut root, i))
        .collect();
    let gone: BTreeSet<usize> = (0..points.len())
        .filter(|i| under(&points[*i]))
        .map(|i| top(&mut root, i))
        .filter(|r| !reach.contains(r))
        .collect();
    if gone.is_empty() {
        return None;
    }
    let mut left = (*asset.mesh).clone();
    left.faces
        .retain(|f| !gone.contains(&top(&mut root, f.indices[0] as usize)));
    if left.faces.is_empty() {
        return None;
    }
    let asset = MeshAsset::new(left);
    let skin = Skin {
        mesh_hash: asset.hash.clone(),
        ..(*m.scene.skins[skin]).clone()
    };
    Some((node, asset, skin))
}

/// One strap from the bit through both fists and back to the bit, frame by frame.
fn reins(
    mount: &Mount,
    film: &Poses,
    (bridle, heads): (&Bridle, &[Place]),
    (seats, holds): (&[Place], &[Hold]),
    (held, from, loose): ([bool; 2], i64, &[f64]),
    leg: f64,
) -> Option<MeshAsset> {
    let pre = mount.pre.as_ref()?;
    let bodies = mount.bodies.get(..1)?;
    let node = &bodies[0].0;
    let lead = leading(mount.scene, node);
    let neck = ["neck", "neck_2", "head", "chest"].map(|n| format!("{pre}_{n}"));
    let want: Vec<bool> = lead.iter().map(|j| neck.contains(j)).collect();
    let far = mount.far();
    let k = leg / 0.9;
    let parts = 16;
    // Where the strap runs through each hand.
    let fist = |h: &Hold, k: usize| -> Option<DVec3> {
        let q = mount.carried(film.at(k), &h.to.node)?;
        let w = within(&q, &h.to.at);
        let palm = h.hand.palm;
        let in_hand = palm.fingers * 0.85 * h.hand.long + palm.out * 0.3 * h.hand.long;
        Some(w.at + w.turn * in_hand)
    };
    let of = |left: bool| {
        let own = holds
            .iter()
            .find(|h| h.hand.left == left && held[usize::from(!left)]);
        own.or_else(|| holds.iter().find(|h| held[usize::from(!h.hand.left)]))
    };
    let two = [of(true)?, of(false)?];
    let one = two[0].hand.left == two[1].hand.left;
    let (mut mesh, mut keys) = (Mesh::default(), Vec::new());
    for f in 0..heads.len() {
        let s = &seats[f];
        let back = undone(s);
        let pose = film.at(f);
        let skin: Vec<DVec3> = corners(mount.scene, pose, node)
            .into_iter()
            .map(|q| back.at + back.turn * q)
            .collect();
        let hull = Hull::new(faces(mount.scene, &[(node.clone(), skin)], |_, i| want[i]));
        let mut lines: Vec<Vec<DVec3>> = Vec::new();
        for (i, side) in [1.0, -1.0].into_iter().enumerate() {
            let a = within(&back, &heads[f]);
            let a = a.at + a.turn * bridle.bit[i];
            let b = fist(two[i], f)?;
            let b = back.at + back.turn * b;
            let down = DVec3::new(side * 0.1 * leg, 0.0, b.z);
            let down = mount
                .top(down.x, down.z)
                .map_or(b, |y| down.with_y(y + 0.03 * k));
            let b = b.lerp(down, loose[f]);
            let sag = 0.05 * a.distance(b);
            let mut line: Vec<DVec3> = (0..=parts)
                .map(|t| {
                    let t = f64::from(t) / f64::from(parts);
                    a.lerp(b, t) - DVec3::Y * sag * 4.0 * t * (1.0 - t)
                })
                .collect();
            // Past the neck, not through it.
            let need: Vec<f64> = line
                .iter()
                .map(|q| wide(&hull, q.y, q.z, side, far) + 0.014 * k + mount.plush)
                .collect();
            let n = line.len();
            for j in 1..n - 1 {
                let near = (0..n).map(|m| {
                    let d = (m as f64 - j as f64).abs() / 5.0;
                    let base = line[m].x * side;
                    (need[m] - base).max(0.0) * (1.0 - smooth(d))
                });
                let push = near.fold(0.0, f64::max);
                line[j].x += side * push;
            }
            lines.push(line);
        }
        let right = lines.pop()?;
        let mut line = lines.pop()?;
        let (a, b) = (line[line.len() - 1], right[right.len() - 1]);
        if !one {
            // The rest of it hangs between the fists.
            line.extend((1..8).map(|t| {
                let t = f64::from(t) / 8.0;
                a.lerp(b, t) - DVec3::Y * (0.09 - 0.1 * loose[f]) * leg * 4.0 * t * (1.0 - t)
            }));
        }
        line.extend(right.iter().rev().skip(usize::from(one)));
        let line: Vec<DVec3> = line.iter().map(|q| s.at + s.turn * *q).collect();
        let [a, b] = strap(&line, 0.018 * k, 0.004 * k, &|_| DVec3::Y);
        let mut m = Mesh::default();
        sheet(&mut m, &a, &b, "leather");
        let points = m
            .positions
            .iter()
            .map(|q| DVec3::from_array(*q).as_vec3().to_array());
        keys.push(((from + f as i64) * TICKS_PER_FRAME, points.collect()));
        if f == 0 {
            mesh = m;
        }
    }
    Some(if keys.len() > 1 {
        let skins = Vec::new();
        MeshAsset::moving(mesh, Moves { keys, skins })
    } else {
        MeshAsset::new(mesh)
    })
}

/// Puts the tack into the scene, with its materials.
fn dress(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterRide,
    wear: Vec<(String, Option<String>, MeshAsset)>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    if wear.is_empty() {
        return Ok(());
    }
    let color = |name: &str, c: Option<[f64; 3]>, usual: [f64; 3]| -> Result<[f64; 3], ErrorInfo> {
        let c = finite3(cx, name, c.unwrap_or(usual))?;
        if c.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err(cx.err(ErrorCode::InvalidValue, name, "colours go from 0 to 1"));
        }
        Ok(c)
    };
    let leather = color("tack_color", o.tack_color, [0.13, 0.05, 0.02])?;
    let pad = color("pad_color", o.pad_color, [0.22, 0.03, 0.035])?;
    let mat = |n: &str| format!("{}_tack_{n}", o.on);
    let mut ops = Vec::new();
    for (n, c, metal, rough) in [
        ("leather", leather, 0.0, 0.5),
        ("metal", [0.62, 0.61, 0.58], 1.0, 0.25),
        ("pad", pad, 0.0, 0.95),
    ] {
        if !scene.materials.contains_key(&mat(n)) {
            ops.push(json!({"op": "material.create", "id": mat(n),
                "base_color": [c[0], c[1], c[2], 1.0], "metallic": metal, "roughness": rough}));
        }
    }
    for (id, parent, asset) in wear {
        let mesh = format!("{id}_mesh");
        new_id(scene, cx, &mesh)?;
        new_id(scene, cx, &id)?;
        scene.meshes.insert(mesh.clone(), asset);
        ch.create_quietly(&mesh);
        let mut node = json!({"op": "node.create", "id": id, "mesh": mesh, "material": mat("leather"),
            "materials": {"metal": mat("metal"), "pad": mat("pad")}});
        if id.ends_with("_reins") {
            node["materials"] = json!({});
        } else if id.ends_with("_bridle") {
            node["materials"] = json!({"metal": mat("metal")});
        }
        if let Some(u) = parent {
            node["parent"] = json!(u);
        }
        ops.push(node);
    }
    for op in ops {
        let op: Op = serde_json::from_value(op)
            .map_err(|e| ErrorInfo::new(ErrorCode::Internal, e.to_string()))?;
        apply_op(scene, &op, cx.index, ch)?;
    }
    Ok(())
}

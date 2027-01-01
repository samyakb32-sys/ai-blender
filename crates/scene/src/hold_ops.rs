//! `character.hold`: a hand (or both) reaches for a thing, closes around it, carries it and puts
//! it down.
//!
//! The thing leads and the hands follow: first where it is at every frame, then where the hands
//! that hold it are, then the arms, and the body bends as far as the arms need it to.

use super::super::{finite3, require, Changes, Ctx};
use super::move_ops::{find, now, turn_of, Found, Skeleton, MAX_FRAMES};
use super::physics_ops::{
    frames_per_second, invalid, poses, subtree, taken_apart, triangles, write_track, write_tracks,
    Poses,
};
use crate::eval::Pose;
use crate::model::{Kind, Scene, TICKS_PER_FRAME};
use crate::stride::{bend, bend_arm, turned, wrap};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_physics::Place;
use engine3d_protocol::{self as p, ErrorInfo, TrackPath};
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet};

#[path = "ride_ops.rs"]
pub mod ride_ops;

/// Seconds to reach out, to lift, to put down, and to let go.
const REACH: f64 = 0.8;
const LIFT: f64 = 0.7;
const AWAY: f64 = 0.6;
/// Seconds to the mouth and back again.
const TRAVEL: f64 = 0.7;

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn within(outer: &Place, inner: &Place) -> Place {
    Place {
        at: outer.at + outer.turn * inner.at,
        turn: (outer.turn * inner.turn).normalize(),
    }
}

fn undone(q: &Place) -> Place {
    let turn = q.turn.inverse();
    Place {
        at: turn * -q.at,
        turn,
    }
}

fn between(a: &Place, b: &Place, t: f64) -> Place {
    Place {
        at: a.at.lerp(b.at, t),
        turn: a.turn.slerp(b.turn, t),
    }
}

/// Along the fingers, from the little finger to the first, and out of the palm.
#[derive(Clone, Copy)]
struct Palm {
    fingers: DVec3,
    across: DVec3,
    out: DVec3,
}

impl Palm {
    /// `fingers` is made square to `across`.
    fn new(left: bool, fingers: DVec3, across: DVec3) -> Palm {
        let across = across.normalize_or(DVec3::Z);
        let f = fingers - across * across.dot(fingers);
        let fingers = f.normalize_or(across.any_orthonormal_vector());
        let out = fingers.cross(across) * if left { 1.0 } else { -1.0 };
        Palm {
            fingers,
            across,
            out,
        }
    }

    fn frame(&self) -> DMat3 {
        DMat3::from_cols(self.fingers, self.across, self.out)
    }
}

struct Finger {
    joints: Vec<String>,
    thumb: bool,
}

/// A hand as built, in the world of the rest pose.
struct Hand {
    left: bool,
    /// Upper arm, elbow, hand.
    arm: [String; 3],
    palm: Palm,
    wrist: DVec3,
    /// From the wrist to the knuckles.
    long: f64,
    /// How far the middle of the knuckles is off the line through the wrist, `across`.
    askew: f64,
    fingers: Vec<Finger>,
}

fn hand_of(scene: &Scene, found: &Found, k: usize) -> Option<Hand> {
    let arm = found.sk.arms[k].clone()?;
    found.body.arms[k].as_ref()?;
    let at = |j: &str| found.rest.world[j].w_axis.truncate();
    let wrist = at(&arm[2]);
    let mut fingers: Vec<Finger> = Vec::new();
    for c in &scene.nodes[&arm[2]].children {
        let mut joints = vec![c.clone()];
        while let Some(n) = scene.nodes[&joints[joints.len() - 1]].children.first() {
            joints.push(n.clone());
        }
        let apart = joints
            .windows(2)
            .all(|w| at(&w[0]).distance(at(&w[1])) > 1e-9);
        if joints.iter().all(|j| found.joints.contains(j)) && joints.len() >= 2 && apart {
            let thumb = c.to_lowercase().contains("thumb");
            fingers.push(Finger { joints, thumb });
        }
    }
    let fore = wrist - at(&arm[1]);
    let base = |f: &Finger| at(&f.joints[0]);
    let flat: Vec<DVec3> = fingers.iter().filter(|f| !f.thumb).map(base).collect();
    let thumb = fingers.iter().find(|f| f.thumb).map(base);
    let mut long = 0.35 * fore.length();
    let mut across = found.ahead;
    let mut along = fore;
    if flat.len() >= 2 {
        let middle = flat.iter().sum::<DVec3>() / flat.len() as f64;
        (along, long) = (middle - wrist, middle.distance(wrist));
        // The first finger is the one beside the thumb.
        let by = |a: &&DVec3, b: &&DVec3| {
            let to = thumb.unwrap_or(wrist + across * long);
            a.distance(to).total_cmp(&b.distance(to))
        };
        let (first, last) = (flat.iter().min_by(by)?, flat.iter().max_by(by)?);
        across = *first - *last;
    }
    let palm = Palm::new(k == 0, along, across);
    (long > 1e-9).then(|| Hand {
        left: k == 0,
        askew: palm.across.dot(along) * if flat.len() >= 2 { 1.0 } else { 0.0 },
        palm,
        arm,
        wrist,
        long,
        fingers,
    })
}

/// The thing to hold, in the world at the frame it is taken.
struct Thing {
    place: Place,
    tree: Bvh,
    /// Where it is held.
    grip: DVec3,
    /// What the fingers can go around.
    axes: Vec<DVec3>,
    /// Its lowest point, below the middle.
    foot: DVec3,
    /// Half its size.
    half: DVec3,
    /// The middle of its top, and the points round it.
    top: DVec3,
    rim: Vec<DVec3>,
    /// Its size along its own axes, and its middle.
    size: DVec3,
    middle: DVec3,
    /// How wide it is at the grip, the thinnest way.
    thick: f64,
}

fn thing_of(
    scene: &Scene,
    pose: &Pose,
    ids: &[String],
    grip: Option<DVec3>,
    near: f64,
) -> Option<Thing> {
    let (place, _) = taken_apart(&pose.world[&ids[0]])?;
    let mut tris: Vec<[DVec3; 3]> = Vec::new();
    for id in ids {
        let mesh = scene.nodes[id].mesh.as_ref();
        let Some(mesh) = mesh.and_then(|m| scene.meshes.get(m)) else {
            continue;
        };
        let world = pose.world[id];
        let points = mesh.mesh.positions.iter();
        let points = points.map(|q| world.transform_point3(DVec3::from_array(*q)));
        let points: Vec<DVec3> = points.collect();
        let cut = triangles(&mesh.mesh);
        tris.extend(cut.iter().map(|t| t.map(|i| points[i as usize])));
    }
    if tris.is_empty() {
        return None;
    }
    let bounds = |q: DQuat, clip: Option<DVec3>| {
        let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        for t in &tris {
            let t = t.map(|v| q * v);
            let (a, b) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            if let Some(c) = clip.map(|c| q * c) {
                // Only what is near the grip, as much of it as is near.
                if (a - c).max_element() > near || (c - b).max_element() > near {
                    continue;
                }
                lo = lo.min(a.max(c - near));
                hi = hi.max(b.min(c + near));
            } else {
                (lo, hi) = (lo.min(a), hi.max(b));
            }
        }
        (lo, hi)
    };
    let (lo, hi) = bounds(DQuat::IDENTITY, None);
    let own = place.turn.inverse();
    let at = grip.map(|g| pose.world[&ids[0]].transform_point3(g));
    let (a, b) = bounds(own, at);
    let size = if a.is_finite() && b.is_finite() {
        b - a
    } else {
        DVec3::splat(2.0 * near)
    };
    let grip = at.unwrap_or_else(|| place.turn * a.midpoint(b));
    // Fingers go around the way that is thinnest; nearly equal ones are all kept.
    let round = |k: usize| size[(k + 1) % 3].max(size[(k + 2) % 3]);
    let least = round(0).min(round(1)).min(round(2));
    let axes = [DVec3::X, DVec3::Y, DVec3::Z].map(|v| place.turn * v);
    let mut sides = size.to_array();
    sides.sort_by(f64::total_cmp);
    let fits = (0..3).filter(|k| round(*k) <= 1.3 * least);
    let tri = |t: &[DVec3; 3]| {
        let [a, b, c] = t.map(|v| (v - grip).as_vec3());
        Tri {
            v0: a,
            e1: b - a,
            e2: c - a,
        }
    };
    let middle = lo.midpoint(hi);
    let high = hi.y - 0.12 * (hi.y - lo.y);
    let rim = tris.iter().flatten().filter(|v| v.y >= high);
    let rim: Vec<DVec3> = rim.copied().collect();
    let (a, b) = bounds(own, None);
    Some(Thing {
        top: DVec3::new(middle.x, hi.y, middle.z),
        rim,
        size: b - a,
        middle: place.turn * a.midpoint(b),
        place,
        tree: Bvh::new(&tris.iter().map(tri).collect::<Vec<_>>()),
        grip,
        axes: fits.map(|k| axes[k]).collect(),
        foot: DVec3::new(middle.x, lo.y, middle.z),
        half: (hi - lo) / 2.0,
        thick: sides[0],
    })
}

impl Thing {
    /// How far a ray gets; from and along in the world.
    fn hit(&self, from: DVec3, way: DVec3, far: f64) -> Option<f64> {
        let from = (from - self.grip).as_vec3();
        let hit = self
            .tree
            .trace(from, way.as_vec3(), far as f32, false, |_| true);
        hit.map(|h| f64::from(h.t))
    }

    fn touches(&self, q: DVec3, near: f64) -> bool {
        let s = [-1.0, 0.0, 1.0];
        let mut ways = s
            .iter()
            .flat_map(|x| s.iter().flat_map(move |y| s.map(|z| (*x, *y, z))));
        ways.any(|(x, y, z)| {
            let d = DVec3::new(x, y, z);
            d != DVec3::ZERO && self.hit(q, d.normalize(), near).is_some()
        })
    }
}

/// Where a hand goes that is to hold it, coming from `way`.
fn grasp(hand: &Hand, thing: &Thing, way: DVec3, both: Option<DVec3>) -> (Palm, Place) {
    let palm = if let Some(ahead) = both {
        Palm::new(hand.left, ahead, DVec3::Y)
    } else {
        // Upright things from the side, unless the hand comes from straight above.
        let to = way.normalize_or(DVec3::Z);
        let good = |a: &DVec3| 0.6 * a.y.abs() + 1.0 - a.dot(to).abs();
        let best = thing.axes.iter().max_by(|a, b| good(a).total_cmp(&good(b)));
        let mut axis = best.copied().unwrap_or(DVec3::Y);
        let mut to = to;
        if axis.y.abs() > 0.35 {
            axis *= axis.y.signum();
        } else {
            // Lying things are taken from above: fingers forward, palm down.
            let level = DVec3::new(to.x, 0.0, to.z).normalize_or(DVec3::Z);
            to = level - DVec3::Y * 0.5;
            if Palm::new(hand.left, to, axis).out.y > 0.0 {
                axis = -axis;
            }
        }
        Palm::new(hand.left, to, axis)
    };
    let (long, n) = (hand.long, palm.out);
    let far = 4.0 * (thing.half.length() + long);
    let mut wide = f64::INFINITY;
    for a in [-0.35, 0.0, 0.35] {
        for f in [-0.6, -0.3, 0.0] {
            let q = thing.grip + (palm.across * a + palm.fingers * f) * long - n * far;
            if let Some(t) = thing.hit(q, n, far) {
                wide = wide.min(t);
            }
        }
    }
    let gap = if wide.is_finite() { far - wide } else { 0.0 };
    // The palm is not the bones: there is flesh between.
    let wrist = thing.grip
        - n * (gap + 0.17 * long)
        - palm.fingers * 0.85 * long
        - palm.across * hand.askew;
    let q = DQuat::from_mat3(&(palm.frame() * hand.palm.frame().transpose())).normalize();
    (palm, Place { at: wrist, turn: q })
}

/// How each joint of the fingers turns in its parent, closed around the thing.
fn close(
    scene: &Scene,
    found: &Found,
    hand: &Hand,
    (palm, held): (Palm, Place),
    thing: &Thing,
) -> Vec<(String, DQuat)> {
    let mut out = Vec::new();
    let place = |j: &str| {
        let at = found.rest.world[j].w_axis.truncate();
        held.at + held.turn * (at - hand.wrist)
    };
    let thick = 0.085 * hand.long;
    for f in &hand.fingers {
        let mut at: Vec<DVec3> = f.joints.iter().map(|j| place(j)).collect();
        let n = at.len();
        at.push(at[n - 1] + (at[n - 1] - at[n - 2]) * 0.85);
        let bones: Vec<DVec3> = at.windows(2).map(|w| w[1] - w[0]).collect();
        let reach = |turns: &[DQuat]| -> Option<usize> {
            let mut q = at[0];
            let mut hit = None;
            for (i, (b, t)) in bones.iter().zip(turns).enumerate() {
                let b = *t * *b;
                // The root of the thumb lies in the palm.
                let from = if i == 0 { 2 } else { 1 };
                if (from..=3).any(|s| thing.touches(q + b * (f64::from(s) / 3.0), thick)) {
                    hit = Some(i);
                }
                q += b;
            }
            hit
        };
        let mut turns = vec![DQuat::IDENTITY; n];
        let mut free = 0;
        let axis = if f.thumb {
            // Opposite the fingers, or as near to that as the thing leaves room for; it closes
            // from there. Beside the palm where there is no room at all.
            let bone = bones[0].normalize_or(palm.out);
            let to = palm.out * 0.9 + palm.fingers * 0.3 - palm.across * 0.5;
            let opened = (0..=8).map(|s| {
                let back =
                    DQuat::from_axis_angle(palm.fingers.cross(palm.out), f64::from(s) * 0.15);
                back * to.normalize()
            });
            let flat = (palm.across + palm.fingers * 0.8 - palm.out * 0.1).normalize();
            let ways = opened.chain([flat]);
            let turned = ways.map(|w| vec![DQuat::from_rotation_arc(bone, w); n]);
            let mut turned = turned.enumerate().filter(|(_, t)| reach(t).is_none());
            if let Some((k, t)) = turned.next() {
                turns = t;
                if k == 9 {
                    free = n;
                }
            } else {
                free = n;
            }
            palm.out.cross(palm.fingers)
        } else {
            palm.fingers.cross(palm.out)
        };
        let most = if f.thumb {
            [0.9, 0.8, 0.9]
        } else {
            [1.35, 1.6, 1.1]
        };
        let start = turns.clone();
        let mut angles = vec![0.0f64; n];
        for _ in 0..60 {
            if free >= n {
                break;
            }
            let mut next = angles.clone();
            for (i, a) in next.iter_mut().enumerate().skip(free) {
                *a = (*a + most[i.min(2)] / 45.0).min(most[i.min(2)]);
            }
            let mut sum = 0.0;
            let t: Vec<DQuat> = next
                .iter()
                .zip(&start)
                .map(|(a, s)| {
                    sum += a;
                    DQuat::from_axis_angle(axis, sum) * *s
                })
                .collect();
            if let Some(i) = reach(&t) {
                // That bone lies on the thing; those after it go on.
                free = free.max(i + 1);
                continue;
            }
            (angles, turns) = (next, t);
        }
        let mut up = held.turn * turn_of(&found.rest.world[&hand.arm[2]]);
        for (j, t) in f.joints.iter().zip(&turns) {
            let own = *t * held.turn * turn_of(&found.rest.world[j]);
            debug_assert!(scene.nodes.contains_key(j));
            out.push((j.clone(), (up.inverse() * own).normalize()));
            up = own;
        }
    }
    out
}

/// The body at one frame, some joints of which are turned.
struct Doll<'a> {
    scene: &'a Scene,
    pose: &'a Pose,
    /// Joints whose places differ from the pose.
    local: BTreeMap<String, DMat4>,
}

impl Doll<'_> {
    fn world(&self, j: &str) -> DMat4 {
        let mut m = DMat4::IDENTITY;
        let mut at = Some(j);
        // Above the topmost change all is as it was.
        let mut top = j;
        while let Some(u) = at {
            if self.local.contains_key(u) {
                top = u;
            }
            at = self.scene.nodes[u].parent.as_deref();
        }
        let mut at = Some(j);
        while let Some(u) = at {
            if u == top && !self.local.contains_key(u) {
                return self.pose.world[u] * m;
            }
            let own = self.local.get(u);
            m = own.copied().unwrap_or_else(|| self.pose.local[u].matrix()) * m;
            at = self.scene.nodes[u].parent.as_deref();
            if u == top {
                return at.map_or(m, |q| self.pose.world[q] * m);
            }
        }
        m
    }

    fn spot(&self, j: &str) -> DVec3 {
        self.world(j).w_axis.truncate()
    }

    fn above(&self, j: &str) -> DMat4 {
        let up = self.scene.nodes[j].parent.as_deref();
        up.map_or(DMat4::IDENTITY, |u| self.world(u))
    }

    fn set(&mut self, j: &str, turn: DQuat, at: Option<DVec3>) {
        let l = self.pose.local[j];
        let at = at.unwrap_or(DVec3::from_array(l.translation));
        let m = DMat4::from_scale_rotation_translation(DVec3::from_array(l.scale), turn, at);
        self.local.insert(j.to_owned(), m);
    }

    /// Turned like this in the world.
    fn turn(&mut self, j: &str, world: DQuat) {
        let up = turn_of(&self.above(j));
        self.set(j, (up.inverse() * world).normalize(), None);
    }
}

/// Bending down: how far the back leans, how far the knees let the hips sink.
#[derive(Clone, Copy, Default, Debug)]
struct Stoop {
    lean: f64,
    sink: f64,
    toward: DVec3,
}

fn stoop(doll: &mut Doll, found: &Found, s: &Stoop, share: f64) {
    let (lean, sink) = (s.lean * share, s.sink * share);
    if lean < 1e-6 && sink < 1e-6 {
        return;
    }
    let sk: &Skeleton = &found.sk;
    let was = |j: &str| doll.pose.world[j];
    let leg = found.body.leg();
    let axis = DVec3::Y.cross(s.toward).normalize_or(DVec3::X);
    let over = |t: f64| DQuat::from_axis_angle(axis, lean * t);
    let arms = sk.arms.iter().flatten().flat_map(|a| &a[..2]);
    let hang: Vec<(&String, DQuat)> = arms.map(|j| (j, turn_of(&was(j)))).collect();
    let ankles = [0, 1].map(|k| was(&sk.legs[k][2]));

    // The hips go back as the chest goes forward.
    let hips = was(&sk.hips);
    let back = if stands(found, doll.pose) {
        0.15 * leg * lean.sin() + 0.12 * sink
    } else {
        0.0
    };
    let down = DVec3::NEG_Y * sink - s.toward * back;
    let at = doll
        .above(&sk.hips)
        .inverse()
        .transform_point3(hips.w_axis.truncate() + down);
    let up = turn_of(&doll.above(&sk.hips));
    let turn = up.inverse() * over(0.35) * turn_of(&hips);
    let spine: Vec<(String, DQuat)> = {
        let n = sk.spine.len().max(1) as f64;
        let bent = |(i, j): (usize, &String)| {
            let t = 0.35 + 0.65 * (i + 1) as f64 / n;
            (j.clone(), over(t) * turn_of(&was(j)))
        };
        let neck = |j: &String| (j.clone(), over(0.7) * turn_of(&was(j)));
        let spine = sk.spine.iter().enumerate().map(bent);
        spine.chain(sk.neck.iter().map(neck)).collect()
    };
    let knees = [0, 1].map(|k| {
        let [a, b, c] = [0, 1, 2].map(|i| was(&sk.legs[k][i]).w_axis.truncate());
        (b - a.midpoint(c)) + s.toward * 0.1 * leg
    });
    let old = [0, 1].map(|k| [0, 1].map(|i| turn_of(&was(&sk.legs[k][i]))));
    doll.set(&sk.hips, turn.normalize(), Some(at));
    for (j, q) in spine {
        doll.turn(&j, q);
    }
    let back = turned(-found.built);
    let sure = smooth(share * 4.0);
    for k in 0..2 {
        let top = doll.spot(&sk.legs[k][0]);
        let end = ankles[k].w_axis.truncate();
        let new = bend(&found.body.legs[k], top, end, knees[k]);
        for i in 0..2 {
            let j = &sk.legs[k][i];
            let q = new[i] * back * turn_of(&found.rest.world[j]);
            // The bone points where it must at once; only its roll goes over bit by bit.
            let next = &found.rest.world[&sk.legs[k][i + 1]];
            let bone = next.w_axis.truncate() - found.rest.world[j].w_axis.truncate();
            let bone = turn_of(&found.rest.world[j]).inverse() * bone.normalize_or(DVec3::Y);
            let arc =
                DQuat::from_rotation_arc((old[k][i] * bone).normalize(), (q * bone).normalize());
            doll.turn(j, (arc * old[k][i]).slerp(q, sure));
        }
        doll.turn(&sk.legs[k][2], turn_of(&ankles[k]));
    }
    // Arms hang as they did.
    for (j, q) in hang {
        doll.turn(j, q);
    }
}

fn facing(found: &Found, pose: &Pose, j: &str) -> f64 {
    let q = turn_of(&pose.world[j]) * turn_of(&found.rest.world[j]).inverse();
    let d = q * found.ahead;
    if d.x.hypot(d.z) > 0.1 {
        d.x.atan2(d.z)
    } else {
        found.built
    }
}

/// On the feet, not on a chair or the floor.
fn stands(found: &Found, pose: &Pose) -> bool {
    let sk = &found.sk;
    let ankle = |k: usize| pose.world[&sk.legs[k][2]].w_axis.y;
    let hip = pose.world[&sk.legs[0][0]].w_axis.y - ankle(0).min(ankle(1));
    hip > 0.8 * found.body.leg()
}

/// The least stoop with which these wrists are within reach of these arms.
fn least(
    scene: &Scene,
    found: &Found,
    pose: &Pose,
    hands: &[&Hand],
    toward: DVec3,
    wrist: &dyn Fn(usize, DVec3) -> DVec3,
) -> Option<Stoop> {
    let leg = found.body.leg();
    // Somebody who sits only leans.
    let sinks = if stands(found, pose) { 13 } else { 0 };
    let mut all: Vec<(f64, Stoop)> = Vec::new();
    for a in 0..=30 {
        for b in 0..=sinks {
            let (lean, sink) = (f64::from(a) * 0.05, f64::from(b) * 0.05 * leg);
            let cost = lean + 2.2 * sink / leg;
            all.push((cost, Stoop { lean, sink, toward }));
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.into_iter().map(|s| s.1).find(|s| {
        let mut doll = Doll {
            scene,
            pose,
            local: BTreeMap::new(),
        };
        stoop(&mut doll, found, s, 1.0);
        hands.iter().enumerate().all(|(i, h)| {
            let top = doll.spot(&h.arm[0]);
            top.distance(wrist(i, top)) <= 0.99 * arm_long(found, h)
        })
    })
}

fn arm_long(found: &Found, h: &Hand) -> f64 {
    let l = found.body.arms[usize::from(!h.left)].as_ref();
    l.map_or(0.0, |l| l.top.distance(l.middle) + l.middle.distance(l.end))
}

/// Which way the elbow points: down, out and back, and by `swing` further out and up.
fn elbow_way(top: DVec3, end: DVec3, left: bool, face: f64, swing: f64) -> DVec3 {
    let side = turned(face) * DVec3::X * if left { 1.0 } else { -1.0 };
    let way = DVec3::NEG_Y + side * 0.45 - turned(face) * DVec3::Z * 0.35;
    if swing == 0.0 {
        return way;
    }
    let along = (end - top).normalize_or(DVec3::NEG_Y);
    let more = along.cross(way).dot(side + DVec3::Y * 0.5) > 0.0;
    DQuat::from_axis_angle(along, if more { swing } else { -swing }) * way
}

/// Where the elbow is then.
fn elbow_at(found: &Found, h: &Hand, top: DVec3, end: DVec3, way: DVec3) -> DVec3 {
    let Some(l) = found.body.arms[usize::from(!h.left)].as_ref() else {
        return top;
    };
    let (a, b) = (l.top.distance(l.middle), l.middle.distance(l.end));
    let far = top.distance(end).clamp((a - b).abs() + 1e-6, a + b);
    let to = (end - top).normalize_or(DVec3::NEG_Y);
    let out = (way - to * to.dot(way)).normalize_or(to.any_orthonormal_vector());
    let c = ((a * a + far * far - b * b) / (2.0 * a * far)).clamp(-1.0, 1.0);
    top + (to * c + out * (1.0 - c * c).max(0.0).sqrt()) * a
}

/// Furniture and walls within reach, which arms and things keep clear of.
struct Around {
    tree: Bvh,
    origin: DVec3,
}

impl Around {
    /// What stands near `at`, as it is at frame `from`. `not` are the nodes that hold and are held.
    fn new(scene: &Scene, from: i64, at: DVec3, far: f64, not: &BTreeSet<String>) -> Option<Self> {
        const MOST: usize = 400_000;
        let ids: Vec<&str> = (scene.nodes.iter())
            .filter(|(id, n)| {
                n.mesh.is_some()
                    && n.skin.is_none()
                    && !not.contains(*id)
                    && scene.effectively_visible(id)
            })
            .map(|(id, _)| id.as_str())
            .collect();
        let pose = Pose::try_evaluate_nodes(scene, Some(from as f64), &ids).ok()?;
        let mut tris = Vec::new();
        for id in ids {
            let mesh = scene.nodes[id]
                .mesh
                .as_ref()
                .and_then(|m| scene.meshes.get(m));
            let Some(mesh) = mesh.filter(|m| m.moves.is_none()) else {
                continue;
            };
            let near = pose.node_bounds(scene, id).is_some_and(|b| {
                let q = at.clamp(b.min, b.max);
                q.distance(at) < far
            });
            if !near || tris.len() > MOST || mesh.mesh.faces.len() > MOST {
                continue;
            }
            let world = pose.world.get(id)?;
            let points: Vec<DVec3> = (mesh.mesh.positions.iter())
                .map(|q| world.transform_point3(DVec3::from_array(*q)) - at)
                .collect();
            for t in triangles(&mesh.mesh) {
                let [a, b, c] = t.map(|i| points[i as usize]);
                let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                if DVec3::ZERO.clamp(lo, hi).length() < far {
                    let [a, b, c] = [a, b, c].map(|v| v.as_vec3());
                    tris.push(Tri {
                        v0: a,
                        e1: b - a,
                        e2: c - a,
                    });
                }
            }
        }
        (!tris.is_empty()).then(|| Around {
            tree: Bvh::new(&tris),
            origin: at,
        })
    }

    fn hit(&self, a: DVec3, b: DVec3) -> Option<f64> {
        let far = a.distance(b);
        if far < 1e-9 {
            return None;
        }
        let from = (a - self.origin).as_vec3();
        let hit = (self.tree).trace(from, ((b - a) / far).as_vec3(), far as f32, false, |_| true);
        hit.map(|h| f64::from(h.t))
    }

    /// How much of a round bar from a to b is in the way: 0 none, 5 all.
    fn meets(&self, a: DVec3, b: DVec3, thick: f64) -> usize {
        let along = (b - a).normalize_or(DVec3::Y);
        let (u, v) = along.any_orthonormal_pair();
        let ways = [DVec3::ZERO, u, -u, v, -v];
        let off = ways.iter().map(|w| *w * thick);
        off.filter(|o| self.hit(a + *o, b + *o).is_some()).count()
    }

    /// How far something with this point lowest has to go up to stand on what is there.
    fn sunk(&self, q: DVec3, most: f64) -> f64 {
        let from = q + DVec3::Y * most;
        self.hit(from, q).map_or(0.0, |t| (most - t).max(0.0))
    }
}

/// Raised early and lowered late, in soft curves: nowhere less than was asked for.
fn eased(list: &[f64], by: usize) -> Vec<f64> {
    if list.iter().all(|v| *v == 0.0) {
        return list.to_vec();
    }
    let n = list.len();
    let span = |i: usize, r: usize| i.saturating_sub(r)..(i + r + 1).min(n);
    let most = |i: usize| {
        list[span(i, 2 * by)]
            .iter()
            .fold(0.0, |a: f64, b| a.max(*b))
    };
    let mut out: Vec<f64> = (0..n).map(most).collect();
    for _ in 0..2 {
        let old = out.clone();
        let mean = |i: usize| {
            let s = &old[span(i, by)];
            s.iter().sum::<f64>() / s.len() as f64
        };
        out = (0..n).map(mean).collect();
    }
    out
}

/// Lips and ears, in the frame of the joint of the head.
struct Head {
    joint: String,
    lips: DVec3,
    ears: [DVec3; 2],
    /// From chin to crown.
    high: f64,
}

fn head_of(scene: &Scene, found: &Found) -> Option<Head> {
    let joint = found.sk.neck.last()?.clone();
    let (side, ahead) = (DVec3::Y.cross(found.ahead), found.ahead);
    let own = |q: DVec3| DVec3::new(q.dot(side), q.y, q.dot(ahead));
    // Points that go along with the head, of each mesh.
    let mut face: Vec<DVec3> = Vec::new();
    let mut mouth: Option<DVec3> = None;
    for (id, n) in &scene.nodes {
        let skin = n.skin.as_ref().and_then(|s| scene.skins.get(s));
        let mesh = n.mesh.as_ref().and_then(|m| scene.meshes.get(m));
        let Some((skin, mesh)) = skin.zip(mesh) else {
            continue;
        };
        let Some(k) = skin.joints.iter().position(|j| *j == joint) else {
            continue;
        };
        let to = found.rest.world[&joint] * skin.inverse_bind(k);
        let heavy = |i: usize| {
            let pairs = skin.joint_indices[i].iter().zip(&skin.weights[i]);
            pairs
                .filter(|(j, _)| usize::from(**j) == k)
                .map(|p| *p.1)
                .sum::<f32>()
                > 0.6
        };
        let points = mesh.mesh.positions.iter().enumerate();
        let points: Vec<DVec3> = (points.filter(|(i, _)| heavy(*i)))
            .map(|(_, q)| own(to.transform_point3(DVec3::from_array(*q))))
            .collect();
        let name = super::move_ops::words(id);
        let called = |w: &str| name.iter().any(|n| n == w);
        if called("mouth") && !points.is_empty() {
            mouth = Some(points.iter().sum::<DVec3>() / points.len() as f64);
            continue;
        }
        let worn = [
            "hair", "hat", "cap", "beard", "brows", "eyes", "glasses", "lashes", "helmet",
        ];
        if !worn.iter().any(|w| called(w)) && points.len() > face.len() {
            face = points;
        }
    }
    let lo = face.iter().fold(DVec3::INFINITY, |m, q| m.min(*q));
    let hi = face.iter().fold(DVec3::NEG_INFINITY, |m, q| m.max(*q));
    let high = hi.y - lo.y;
    if face.len() < 20 || high < 1e-6 {
        return None;
    }
    let middle = 0.5 * (lo.x + hi.x);
    let front = |y: f64| {
        let near = |q: &&DVec3| (q.y - y).abs() < 0.03 * high && (q.x - middle).abs() < 0.06 * high;
        face.iter()
            .filter(near)
            .map(|q| q.z)
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let y = mouth.map_or(lo.y + 0.24 * high, |m| m.y);
    let z = front(y);
    let z = if z.is_finite() { z } else { hi.z };
    let ear = |s: f64| {
        let level = lo.y + 0.47 * high;
        let near = face.iter().filter(|q| (q.y - level).abs() < 0.12 * high);
        near.copied().max_by(|a, b| (a.x * s).total_cmp(&(b.x * s)))
    };
    let back = found.rest.world[&joint].inverse();
    let world = |q: DVec3| back.transform_point3(side * q.x + DVec3::Y * q.y + ahead * q.z);
    Some(Head {
        lips: world(DVec3::new(middle, y, z)),
        ears: [world(ear(1.0)?), world(ear(-1.0)?)],
        joint,
        high,
    })
}

/// A thing at the mouth or ear, while the head is where it is in `doll`.
struct Raised<'a> {
    found: &'a Found,
    head: &'a Head,
    thing: &'a Thing,
    left: bool,
    both: bool,
    /// From where it is held to the wrist, as it was taken.
    wrist: DVec3,
    /// Where the palm looked then.
    palm: Palm,
}

impl Raised<'_> {
    /// Where the head looks, and its left side.
    fn axes(&self, doll: &Doll) -> (DMat4, DVec3, DVec3) {
        let m = doll.world(&self.head.joint);
        let q = turn_of(&m) * turn_of(&self.found.rest.world[&self.head.joint]).inverse();
        let f = q * self.found.ahead;
        let f = DVec3::new(f.x, 0.0, f.z).normalize_or(self.found.ahead);
        (m, f, DVec3::Y.cross(f))
    }

    fn mouth(&self, doll: &Doll, look: f64, tilt: f64) -> Place {
        let (m, f, left) = self.axes(doll);
        let lips = m.transform_point3(self.head.lips);
        let side = left * if self.left { 1.0 } else { -1.0 };
        // Turned so that the hand is on its own side.
        let azimuth = |v: DVec3| v.x.atan2(v.z);
        let flat = DVec3::new(self.wrist.x, 0.0, self.wrist.z);
        let yaw = if self.both || flat.length() < 0.25 * self.wrist.length() {
            azimuth(f) - look
        } else {
            azimuth(side * 0.9 - f * 0.45) - azimuth(flat)
        };
        // Food taken from above is pushed to the mouth from behind.
        let s = self.thing.size;
        let slab = s.max_element() > 1.7 * s.min_element();
        let level = if tilt == 0.0 && !self.both && self.palm.out.y < -0.5 {
            // What is flat keeps its top up; an apple does not mind.
            let up = if slab { -1.6 } else { 0.3 };
            let out = (DVec3::Y * up - f * 0.8).normalize();
            let fingers = DVec3::Y * 0.6 - side;
            let fingers = (fingers - out * out.dot(fingers)).normalize_or(-side);
            let across = if self.left {
                out.cross(fingers)
            } else {
                fingers.cross(out)
            };
            let palm = Palm::new(self.left, fingers, across);
            DQuat::from_mat3(&(palm.frame() * self.palm.frame().transpose())).normalize()
        } else {
            turned(yaw)
        };
        let own = |q: DVec3| level * (q - self.thing.place.at);
        let near = |list: &[DVec3], middle: DVec3| {
            let far = |q: &DVec3| (own(*q) - own(middle)).dot(-f);
            list.iter().map(far).fold(0.0, f64::max)
        };
        let (rim, tip) = if tilt > 0.0 {
            let t = self.thing.top;
            let tip = DQuat::from_axis_angle(DVec3::Y.cross(-f), tilt);
            (own(t) - f * near(&self.thing.rim, t), tip)
        } else {
            let c = self.thing.middle;
            // The edge that is nearest to the face.
            let h = level * self.thing.place.turn;
            let edge = |k: usize| {
                let a = h * DVec3::AXES[k];
                let near = a.dot(-f);
                let much = if slab {
                    (near * 4.0).clamp(-1.0, 1.0) * a
                } else {
                    near.abs() * -f
                };
                much * 0.5 * s[k]
            };
            let edge = edge(0) + edge(1) + edge(2);
            (own(c) + edge * 0.92, DQuat::IDENTITY)
        };
        let low = if tilt > 0.0 { 0.02 } else { 0.0 };
        let to = lips - DVec3::Y * low * self.head.high;
        Place {
            at: to - tip * rim,
            turn: (tip * level * self.thing.place.turn).normalize(),
        }
    }

    /// The thinnest and the longest way through it, as it was taken: towards the head, and up.
    fn flat(&self, palm: &Palm) -> (DVec3, DVec3, f64, f64) {
        let s = self.thing.size;
        let mut order = [0, 1, 2];
        order.sort_by(|a, b| s[*a].total_cmp(&s[*b]));
        let axis = |k: usize| self.thing.place.turn * DVec3::AXES[k];
        let (mut t, mut l) = (axis(order[0]), axis(order[2]));
        if t.dot(palm.out) < 0.0 {
            t = -t;
        }
        if l.dot(palm.fingers) < -0.1 {
            l = -l;
        }
        (t, l, s[order[0]], s[order[2]])
    }

    fn ear(&self, doll: &Doll, palm: &Palm) -> Place {
        let (m, f, left) = self.axes(doll);
        let ear = m.transform_point3(self.head.ears[usize::from(!self.left)]);
        let out = left * if self.left { 1.0 } else { -1.0 };
        let (t, l, thick, long) = self.flat(palm);
        let up = (DVec3::Y * 0.85 - f * 0.45).normalize();
        let now = DMat3::from_cols(-out, up, (-out).cross(up));
        let was = DMat3::from_cols(t, l, t.cross(l));
        let turn = DQuat::from_mat3(&(now * was.transpose())).normalize();
        let middle = ear + out * (0.5 * thick + 0.02 * self.head.high) - up * 0.25 * long;
        Place {
            at: middle - turn * (self.thing.middle - self.thing.place.at),
            turn: (turn * self.thing.place.turn).normalize(),
        }
    }

    /// How a hand lies on the back of it there, as it was taken: fingers up, palm to the head.
    fn flat_hand(&self, hand: &Hand, palm: &Palm) -> (Palm, Place) {
        let (t, l, thick, long) = self.flat(palm);
        let across = if hand.left { t.cross(l) } else { l.cross(t) };
        let palm = Palm::new(hand.left, l, across);
        let back = self.thing.middle - t * 0.5 * thick - l * 0.12 * long;
        let at = back
            - palm.out * 0.17 * hand.long
            - palm.fingers * 0.85 * hand.long
            - palm.across * hand.askew;
        let turn = DQuat::from_mat3(&(palm.frame() * hand.palm.frame().transpose())).normalize();
        (palm, Place { at, turn })
    }
}

/// Puts the hand there: arm, and half its twist on the forearm.
fn arm_to(
    doll: &mut Doll,
    found: &Found,
    h: &Hand,
    to: &Place,
    share: f64,
    (face, swing): (f64, f64),
) {
    let Some(limb) = found.body.arms[usize::from(!h.left)].as_ref() else {
        return;
    };
    let (home, back) = (turned(found.built), turned(-found.built));
    let top = doll.spot(&h.arm[0]);
    let elbow = elbow_way(top, to.at, h.left, face, swing);
    let [upper, lower] = bend_arm(limb, top, to.at, elbow);
    let hand = to.turn * home;
    let bone = (limb.end - limb.middle).normalize_or(DVec3::NEG_Y);
    let q = lower.inverse() * hand;
    let twist = wrap(2.0 * bone.dot(DVec3::new(q.x, q.y, q.z)).atan2(q.w));
    let lower = lower * DQuat::from_axis_angle(bone, 0.6 * twist);
    let old = h.arm.each_ref().map(|j| turn_of(&doll.world(j)));
    for ((j, q), old) in h.arm.iter().zip([upper, lower, hand]).zip(old) {
        let q = q * back * turn_of(&found.rest.world[j]);
        doll.turn(j, old.slerp(q, share));
    }
}

/// Somebody who sits at a table has the hands on it, not in it. Frames `from` to `to` have just
/// been written; what a hand does that nothing is in the way of stays.
pub(super) fn hands_on_tables(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    found: &Found,
    (from, to): (i64, i64),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let hands: Vec<Hand> = (0..2).filter_map(|k| hand_of(scene, found, k)).collect();
    let hips = &found.sk.hips;
    if hands.is_empty() {
        return Ok(());
    }
    let mut ids: Vec<String> = found.joints.iter().cloned().collect();
    ids.extend(scene.nodes[hips].parent.clone());
    let names: Vec<&str> = ids.iter().map(String::as_str).collect();
    let film = poses(scene, cx, Some((from, to)), &names)?;
    let count = (to - from) as usize + 1;
    let leg = found.body.leg();
    // How far it has sat down.
    let low = |k: usize| {
        let p = film.at(k);
        let ankle = |i: usize| p.world[&found.sk.legs[i][2]].w_axis.y;
        let hip = p.world[&found.sk.legs[0][0]].w_axis.y - ankle(0).min(ankle(1));
        0.93 - hip / leg
    };
    let low: Vec<f64> = (0..count).map(low).collect();
    // The hands are up before the lap is under the table.
    let up = |k: usize| smooth(low[k] / 0.15);
    let mut not: BTreeSet<String> = subtree(scene, id).into_iter().collect();
    not.extend(found.joints.iter().flat_map(|j| subtree(scene, j)));
    let mut first = 0;
    while first < count {
        if low[first] <= 0.0 {
            first += 1;
            continue;
        }
        let last = (first..count).find(|k| low[*k] <= 0.0).unwrap_or(count) - 1;
        let start = first;
        let sits: Vec<usize> = (first..=last).filter(|k| low[*k] > 0.27).collect();
        first = last + 1;
        // How it sits once it is still.
        let Some(sat) = sits.get(sits.len() / 2).copied() else {
            continue;
        };
        let pose = film.at(sat);
        let reach = arm_long(found, &hands[0]);
        let stand = pose.world[hips].w_axis.truncate();
        let Some(around) = Around::new(scene, from + sat as i64, stand, 2.5 * reach, &not) else {
            continue;
        };
        let face = facing(found, pose, hips);
        let ahead = turned(face) * DVec3::Z;
        let mut rests: Vec<(&Hand, Place, f64)> = Vec::new();
        for h in &hands {
            let [top, elbow, wrist] = [0, 1, 2].map(|i| pose.world[&h.arm[i]].w_axis.truncate());
            let tip = wrist + (wrist - elbow).normalize_or(ahead) * 0.7 * h.long;
            if around.meets(elbow, tip, 0.03 * reach) == 0 {
                continue;
            }
            let inward = turned(face) * DVec3::X * if h.left { -1.0 } else { 1.0 };
            let fingers = (ahead + inward * 0.55).normalize();
            let across = DVec3::NEG_Y.cross(fingers) * if h.left { 1.0 } else { -1.0 };
            let palm = Palm::new(h.left, fingers, across);
            let turn = DQuat::from_mat3(&(palm.frame() * h.palm.frame().transpose())).normalize();
            // Near the body with the elbow in, if it can be; else further off or elbow out.
            let ways = (0..8).flat_map(|w| (0..12).map(move |k| (w, k)));
            let place = ways.into_iter().find_map(|(w, k)| {
                let swing = 0.16 * f64::from(w);
                let far = (0.42 + 0.045 * f64::from(k)) * reach;
                let q = DVec3::new(top.x, stand.y, top.z) + ahead * far + inward * 0.12 * reach;
                let level = |q: DVec3| {
                    let up = top.y - q.y - 0.2 * reach;
                    let t = around.hit(q + DVec3::Y * up, q)?;
                    Some(q.y + up - t)
                };
                let (a, b) = (level(q)?, level(q + fingers * 0.9 * h.long)?);
                let at = DVec3::new(q.x, a.max(b) + 0.075 * reach, q.z);
                let elbow = elbow_at(found, h, top, at, elbow_way(top, at, h.left, face, swing));
                let clear = around.meets(elbow, at, 0.05 * reach) == 0
                    && top.distance(at) < 0.97 * arm_long(found, h);
                let good = (a - b).abs() < 0.02 * reach && clear;
                good.then_some((Place { at, turn }, swing))
            });
            rests.extend(place.map(|(p, swing)| (h, p, swing)));
        }
        if rests.is_empty() {
            continue;
        }
        // What the person rides on carries the place along.
        let under = |k: usize| {
            let q = scene.nodes[hips].parent.as_ref();
            q.map_or(DMat4::IDENTITY, |q| film.at(k).world[q])
        };
        let mut turns: BTreeMap<String, Vec<Vec<f64>>> = BTreeMap::new();
        for k in start..=last {
            let pose = film.at(k);
            let moved = under(k) * under(sat).inverse();
            let mut doll = Doll {
                scene,
                pose,
                local: BTreeMap::new(),
            };
            for (h, rest, swing) in &rests {
                let to = Place {
                    at: moved.transform_point3(rest.at),
                    turn: (turn_of(&moved) * rest.turn).normalize(),
                };
                let face = facing(found, pose, hips);
                arm_to(&mut doll, found, h, &to, up(k), (face, *swing));
            }
            for (h, ..) in &rests {
                for j in &h.arm {
                    let m = doll.local.get(j).map(turn_of);
                    let q = m.unwrap_or(DQuat::from_array(pose.local[j].rotation));
                    let list = turns.entry(j.clone()).or_default();
                    let last = list.last().map(|l| DQuat::from_slice(l));
                    let q = if last.is_some_and(|l| l.dot(q) < 0.0) {
                        -q
                    } else {
                        q
                    };
                    list.push(q.to_array().to_vec());
                }
            }
        }
        for (j, list) in &turns {
            write_track(
                scene,
                j,
                TrackPath::Rotation,
                from + start as i64,
                list,
                1e-5,
            );
            ch.update(j);
        }
    }
    Ok(())
}

pub fn character_hold(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterHold,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let (id, node) = (&o.character, &o.node);
    require(scene, cx, "character", id, Kind::Node)?;
    require(scene, cx, "node", node, Kind::Node)?;
    let from = o.from.unwrap_or(0);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(cx, "from", id, "must be within a million frames"));
    }
    if o.put.is_some() != o.to.is_some() {
        let m = "`to` and `put` go together: the frame and the place it is put down";
        return Err(invalid(
            cx,
            if o.to.is_some() { "to" } else { "put" },
            id,
            m,
        ));
    }
    let fps = frames_per_second(scene);
    let frames = |s: f64| (s * fps).round().max(1.0) as i64;
    if let Some(to) = o.to {
        let least = from + frames(LIFT + REACH);
        if to < least || to - from > MAX_FRAMES as i64 {
            let m = format!("to must be {least} or later (lifting and putting down take time), and at most {MAX_FRAMES} frames after from; got {to}");
            return Err(invalid(cx, "to", id, m));
        }
    }
    let found = find(scene, cx, id, o.joints.as_ref())?;
    let below = subtree(scene, node);
    let own = |n: &String| found.joints.contains(n) || n == id;
    let part = subtree(scene, id).contains(node) || below.iter().any(own);
    if part {
        let m = format!("'{node}' is part of the character itself");
        return Err(invalid(cx, "node", node, m));
    }
    let which: &[usize] = match o.hand.unwrap_or(p::HoldHand::Right) {
        p::HoldHand::Left => &[0],
        p::HoldHand::Right => &[1],
        p::HoldHand::Both => &[0, 1],
    };
    let hands: Option<Vec<Hand>> = which.iter().map(|k| hand_of(scene, &found, *k)).collect();
    let Some(hands) = hands else {
        let m = format!("no arm that ends in a hand found in the skeleton of '{id}'");
        return Err(invalid(cx, "hand", id, m).with_hint(
            "Say which joints they are: \"joints\":{\"left_hand\":\"..\",\"right_hand\":\"..\"}.",
        ));
    };
    let both = hands.len() == 2;
    if let Some(n) = below.iter().find(|n| scene.nodes[*n].skin.is_some()) {
        let m = format!("'{n}' bends with joints of its own; only stiff things can be held");
        return Err(invalid(cx, "node", node, m));
    }
    let tied = scene.constraints.iter();
    let mut tied = tied.filter(|(_, c)| c.on_node() && c.followers().iter().any(|f| f == node));
    if let Some((c, _)) = tied.next() {
        let m = format!("'{node}' is already placed by the constraint '{c}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}.");
        return Err(invalid(cx, "node", node, m).with_hint(hint));
    }

    // As long as anything of it moves.
    let begin = (from - frames(REACH)).max(from.min(0));
    let mut end = o.to.map_or(from + frames(LIFT), |t| t + frames(AWAY));
    let mut moving = found.joints.clone();
    moving.extend(below.iter().cloned());
    let last = scene.tracks.iter().filter(|((n, _), _)| moving.contains(n));
    let last = last.filter_map(|(_, t)| t.keys.last()).map(|k| k.0).max();
    if let Some(k) = last.filter(|_| o.to.is_none()) {
        end = end.max(k.div_euclid(TICKS_PER_FRAME));
    }
    // And until it is back from the mouth or ear.
    if o.to.is_none() {
        let back = o.bring.iter().flatten().map(|b| b.to.min(20_000_000));
        end = back.fold(end, |e, b| e.max(b + frames(TRAVEL)));
    }
    if end - begin > MAX_FRAMES as i64 {
        let m = format!(
            "the character moves for {} more frames; at most {MAX_FRAMES}",
            end - begin
        );
        return Err(invalid(cx, "from", id, m));
    }
    now(scene, cx, id, &found, begin)?;
    let mut ids: Vec<&str> = found.joints.iter().map(String::as_str).collect();
    ids.extend(below.iter().map(String::as_str));
    ids.extend(scene.nodes[node].parent.as_deref());
    let film: Poses = poses(scene, cx, Some((begin, end)), &ids)?;
    let index = |f: i64| (f - begin) as usize;

    let grip = o
        .grip
        .map(|g| finite3(cx, "grip", g))
        .transpose()?
        .map(DVec3::from_array);
    let taken = film.at(index(from));
    let long = hands[0].long;
    let Some(thing) = thing_of(scene, taken, &below, grip, 1.2 * long) else {
        let m = format!("'{node}' has no mesh to hold, or is skewed");
        return Err(invalid(cx, "node", node, m));
    };

    let chest = found.sk.spine.last().unwrap_or(&found.sk.hips).clone();
    let face = |pose: &Pose| facing(&found, pose, &chest);
    let look = face(taken);
    let ahead = turned(look) * DVec3::Z;
    let flat = |v: DVec3| DVec3::new(v.x, 0.0, v.z);
    let stand = taken.world[&found.sk.hips].w_axis.truncate();
    let toward = |pose: &Pose, to: DVec3| {
        let d = flat(to - pose.world[&found.sk.hips].w_axis.truncate());
        d.normalize_or(turned(face(pose)) * DVec3::Z)
    };

    // Can it be reached? If not, it is there from the first moment.
    let hold_from = |i: usize, top: DVec3| {
        let way = if both { None } else { Some(thing.grip - top) };
        let ahead = both.then_some(ahead);
        grasp(&hands[i], &thing, way.unwrap_or(DVec3::Z), ahead)
            .1
            .at
    };
    let list: Vec<&Hand> = hands.iter().collect();
    let to_it = toward(taken, thing.grip);
    // Nobody reaches behind the back, nor for what is inside the body.
    let apart = flat(thing.grip - stand).length() > 0.15 * found.body.leg();
    let before = apart && to_it.dot(ahead) > 0.2;
    let bow = before
        .then(|| least(scene, &found, taken, &list, to_it, &hold_from))
        .flatten();
    let snap = bow.is_none();
    let bow = bow.unwrap_or_default();
    let grips: Vec<(Palm, Place)> = {
        let mut doll = Doll {
            scene,
            pose: taken,
            local: BTreeMap::new(),
        };
        stoop(&mut doll, &found, &bow, 1.0);
        let hold = |h: &Hand| {
            let way = if snap {
                ahead + DVec3::NEG_Y * 0.2
            } else {
                thing.grip - doll.spot(&h.arm[0])
            };
            grasp(h, &thing, way, both.then_some(ahead))
        };
        hands.iter().map(hold).collect()
    };
    // Where each hand is, seen from the thing.
    let rel: Vec<Place> = grips
        .iter()
        .map(|g| within(&undone(&thing.place), &g.1))
        .collect();
    let fists: Vec<Vec<(String, DQuat)>> = hands
        .iter()
        .zip(&grips)
        .map(|(h, g)| close(scene, &found, h, *g, &thing))
        .collect();

    // Where it is carried, and where it goes on the way.
    let asked = o.carry.unwrap_or(p::HoldCarry::Front);
    let always = match asked {
        p::HoldCarry::Mouth => Some(p::HoldAt::Mouth),
        p::HoldCarry::Ear => Some(p::HoldAt::Ear),
        _ => None,
    };
    let how = if always.is_some() {
        p::HoldCarry::Front
    } else {
        asked
    };
    let first = if snap { from } else { from + frames(LIFT) };
    let latest = o.to.map_or(i64::MAX, |t| t - frames(REACH));
    let mut brings: Vec<p::HoldBring> = o.bring.clone().unwrap_or_default();
    let mut free = first;
    for (i, b) in brings.iter().enumerate() {
        let path = |k: &str| format!("bring/{i}/{k}");
        if b.from < free || b.from > 10_000_000 {
            let m = format!("from must be {free} or later: the thing is lifted, or comes back from the time before, until then; got {}", b.from);
            return Err(invalid(cx, &path("from"), id, m));
        }
        if b.to < b.from || b.to > latest {
            let m = format!(
                "to must be from {} to {}, before it is put down; got {}",
                b.from,
                latest.min(b.from + MAX_FRAMES as i64),
                b.to
            );
            return Err(invalid(cx, &path("to"), id, m));
        }
        if b.tilt_deg.is_some_and(|t| !(0.0..=120.0).contains(&t)) {
            return Err(invalid(
                cx,
                &path("tilt_deg"),
                id,
                "tilt_deg must be 0 to 120",
            ));
        }
        free = b.to + frames(TRAVEL);
    }
    if always.is_some() && !brings.is_empty() {
        let m = "`carry` keeps it at the mouth or ear all the time: leave out `carry` or `bring`";
        return Err(invalid(cx, "bring", id, m));
    }
    if let Some(at) = always {
        let (from, to) = (first, latest.max(first));
        brings.push(p::HoldBring {
            at,
            from,
            to,
            tilt_deg: Some(0.0),
        });
    }
    if both && brings.iter().any(|b| b.at == p::HoldAt::Ear) {
        return Err(invalid(cx, "hand", id, "at the ear it is held in one hand"));
    }
    let head = if brings.is_empty() {
        None
    } else {
        let Some(head) = head_of(scene, &found) else {
            let m = format!("no head with a face found on '{id}'");
            return Err(invalid(cx, "bring", id, m));
        };
        Some(head)
    };
    let raised = head.as_ref().map(|head| Raised {
        found: &found,
        head,
        thing: &thing,
        left: hands[0].left,
        both,
        wrist: grips[0].1.at - thing.grip,
        palm: grips[0].0,
    });
    // At the ear the hand lies flat on the back of it.
    let at_ear = (raised.as_ref())
        .filter(|_| brings.iter().any(|b| b.at == p::HoldAt::Ear))
        .map(|r| {
            let g = r.flat_hand(&hands[0], &grips[0].0);
            let fist = close(scene, &found, &hands[0], g, &thing);
            (within(&undone(&thing.place), &g.1), fist)
        });
    let reach = arm_long(&found, &hands[0]);
    let carried = |pose: &Pose| -> Place {
        let yaw = face(pose);
        let (f, s) = (turned(yaw) * DVec3::Z, turned(yaw) * DVec3::X);
        let turn = turned(yaw - look) * thing.place.turn;
        let tops = hands
            .iter()
            .map(|h| pose.world[&h.arm[0]].w_axis.truncate());
        let top = tops.sum::<DVec3>() / hands.len() as f64;
        if both {
            let deep = (turned(-look) * thing.half)
                .z
                .abs()
                .max(thing.half.min_element());
            let at = if how == p::HoldCarry::Up {
                top + DVec3::Y * 0.85 * reach + f * 0.1 * reach
            } else {
                top + f * (0.3 * reach + deep) - DVec3::Y * 0.55 * reach
            };
            let off = turned(yaw - look) * (thing.place.at - thing.grip);
            return Place { at: at + off, turn };
        }
        let h = &hands[0];
        let inward = s * if h.left { -1.0 } else { 1.0 };
        if how == p::HoldCarry::Side {
            // The hand hangs as it did, and the thing goes along.
            let q =
                turn_of(&pose.world[&h.arm[2]]) * turn_of(&found.rest.world[&h.arm[2]]).inverse();
            let at = pose.world[&h.arm[2]].w_axis.truncate();
            return within(&Place { at, turn: q }, &undone(&rel[0]));
        }
        let wrist = match how {
            p::HoldCarry::Up => top + (DVec3::Y * 0.93 + f * 0.12) * reach,
            _ => top + (f * 0.52 + inward * 0.12 - DVec3::Y * 0.52) * reach,
        };
        let at = wrist - turn * rel[0].at;
        Place { at, turn }
    };

    // Where it is put.
    let put = match (o.put, o.to) {
        (Some(q), Some(to)) => {
            let q = DVec3::from_array(finite3(cx, "put", q)?);
            let pose = film.at(index(to));
            let turn = turned(face(pose) - look);
            let place = Place {
                at: q + turn * (thing.place.at - thing.foot),
                turn: turn * thing.place.turn,
            };
            let wrist = |i: usize, _: DVec3| within(&place, &rel[i]).at;
            let way = toward(pose, place.at);
            let Some(bow) = least(scene, &found, pose, &list, way, &wrist) else {
                let hips = pose.world[&found.sk.hips].w_axis.truncate();
                let m = format!(
                    "out of reach at frame {to}: {:.2} m from where the character stands [{:.2}, {:.2}], and {:.2} m below its shoulders",
                    flat(q - hips).length(), hips.x, hips.z,
                    pose.world[&hands[0].arm[0]].w_axis.y - q.y
                );
                let near = q - way * 0.45 * found.body.leg();
                if !stands(&found, pose) {
                    // The nearest place that somebody who sits there gets to.
                    let before = hips + way * 0.4 * found.body.leg();
                    let before = DVec3::new(before.x, q.y, before.z);
                    let mut some = (1..=20).map(|k| q.lerp(before, f64::from(k) / 20.0));
                    let some = some.find(|s| {
                        let place = Place {
                            at: place.at + (*s - q),
                            turn: place.turn,
                        };
                        let wrist = |i: usize, _: DVec3| within(&place, &rel[i]).at;
                        let way = toward(pose, place.at);
                        least(scene, &found, pose, &list, way, &wrist).is_some()
                    });
                    let hint = match some {
                        Some(s) => format!(
                            "Sitting there it gets as far as about [{:.2}, {:.2}, {:.2}].",
                            s.x, s.y, s.z
                        ),
                        None => {
                            "It sits: put the thing right before it, not below the seat.".into()
                        }
                    };
                    return Err(invalid(cx, "put", id, m).with_hint(hint));
                }
                return Err(invalid(cx, "put", id, m).with_hint(format!(
                    "Have it walk to about [{:.2}, y, {:.2}] first, looking at the place.",
                    near.x, near.z
                )));
            };
            Some((to, place, bow))
        }
        _ => None,
    };

    let time = |f: i64, a: i64, long: f64| smooth((f - a) as f64 / (long * fps).max(1.0));
    let mut path: Vec<Place> = Vec::with_capacity(index(end) + 1);
    let mut turns: BTreeMap<String, Vec<Vec<f64>>> = BTreeMap::new();
    let mut hips: Vec<Vec<f64>> = Vec::new();
    let start = taken_apart(&taken.world[node]).map_or(thing.place, |q| q.0);
    let gone = |f: i64| put.as_ref().filter(|(to, ..)| f >= *to);
    let around = {
        let mut not: BTreeSet<String> = below.iter().cloned().collect();
        not.extend(subtree(scene, id));
        not.extend(found.joints.iter().flat_map(|j| subtree(scene, j)));
        let far = 1.3 * (reach + found.body.leg());
        Around::new(scene, from, stand, far, &not)
    };
    let other = (!both && !stands(&found, taken))
        .then(|| hand_of(scene, &found, usize::from(hands[0].left)))
        .flatten();
    /// A frame before the arms are put in.
    struct Step<'a> {
        doll: Doll<'a>,
        at: Place,
        rel: Vec<Place>,
        /// How much it is at the ear, and how much the hands belong to the thing.
        ear: f64,
        share: f64,
        bent: f64,
    }
    let mut steps: Vec<Step> = Vec::with_capacity(index(end) + 1);
    for f in begin..=end {
        let pose = film.at(index(f));
        let up = |s: f64| DVec3::Y * 0.07 * reach * (std::f64::consts::PI * s).sin();
        let at = if f < from {
            taken_apart(&pose.world[node]).map_or(start, |q| q.0)
        } else if let Some((_, place, _)) = gone(f) {
            *place
        } else {
            let mut at = carried(pose);
            if !snap {
                let s = time(f, from, LIFT);
                at = between(&start, &at, s);
                at.at += up(s);
            }
            if let Some((to, place, _)) = &put {
                let s = time(f, to - frames(REACH), REACH);
                at = between(&at, place, s);
                at.at += up(s);
            }
            at
        };
        let mut doll = Doll {
            scene,
            pose,
            local: BTreeMap::new(),
        };
        // One stoop at a time, but both may be about to begin or end.
        let ease = |at: i64, before: f64, after: f64| {
            if f < at {
                smooth(1.0 - (at - f) as f64 / (before * fps))
            } else {
                1.0 - time(f, at, after)
            }
        };
        let near = if snap { 0.0 } else { ease(from, REACH, LIFT) };
        let late = put.as_ref().map_or(0.0, |(to, ..)| ease(*to, REACH, AWAY));
        let mut now = bow;
        now.toward = turned(face(pose) - look) * bow.toward;
        match &put {
            Some((_, _, b)) if late > near => stoop(&mut doll, &found, b, late),
            _ => stoop(&mut doll, &found, &now, near),
        }
        let (mut at, mut rel, mut ear) = (at, rel.clone(), 0.0);
        for b in &brings {
            let Some(r) = raised.as_ref() else { break };
            let w = if snap && f < from {
                0.0
            } else if snap && always.is_some() || f >= b.from {
                1.0 - time(f, b.to, TRAVEL)
            } else {
                ease(b.from, TRAVEL, TRAVEL)
            };
            if w <= 0.0 {
                continue;
            }
            let tilt = b.tilt_deg.unwrap_or(30.0).to_radians();
            let neck = &r.head.joint;
            let (_, ahead, left) = r.axes(&doll);
            let nod = match b.at {
                p::HoldAt::Mouth => DQuat::from_axis_angle(left, -(0.3 * tilt).min(0.25) * w),
                p::HoldAt::Ear => {
                    let s = if r.left { -1.0 } else { 1.0 };
                    DQuat::from_axis_angle(ahead, 0.1 * s * w)
                }
            };
            let was = turn_of(&doll.world(neck));
            doll.turn(neck, (nod * was).normalize());
            let there = match b.at {
                p::HoldAt::Mouth => r.mouth(&doll, look, tilt),
                p::HoldAt::Ear => r.ear(&doll, &grips[0].0),
            };
            at = between(&at, &there, w);
            if let (p::HoldAt::Ear, Some((there, _))) = (b.at, &at_ear) {
                rel[0] = between(&rel[0], there, w);
                ear = w;
            }
        }
        // How much the hands belong to the thing.
        let share = if f < from {
            if snap {
                0.0
            } else {
                smooth(1.0 - (from - f) as f64 / (REACH * fps))
            }
        } else {
            gone(f).map_or(1.0, |(to, ..)| 1.0 - time(f, *to, AWAY))
        };
        steps.push(Step {
            doll,
            at,
            rel,
            ear,
            share,
            bent: near.max(late),
        });
    }

    // Over the edge of the table, not through it.
    let small = 0.35 * reach;
    if let Some(around) = &around {
        let held = |f: i64| f > from && gone(f).is_none();
        let sunk = |(k, s): (usize, &Step)| {
            let f = begin + k as i64;
            if !held(f) || how == p::HoldCarry::Side {
                return 0.0;
            }
            let own = s.at.turn * thing.place.turn.inverse();
            let corners = [
                (0.0, 0.0),
                (1.0, 1.0),
                (1.0, -1.0),
                (-1.0, 1.0),
                (-1.0, -1.0),
            ];
            let base = corners.map(|(x, z)| {
                let q = thing.foot + DVec3::new(x * thing.half.x, 0.0, z * thing.half.z) * 0.8;
                s.at.at + own * (q - thing.place.at)
            });
            let wrists = s.rel.iter().map(|r| {
                let palm = hands[0].long;
                within(&s.at, r).at - DVec3::Y * 0.3 * palm
            });
            let all = base.into_iter().chain(wrists);
            all.map(|q| around.sunk(q, small)).fold(0.0, f64::max)
        };
        let lift: Vec<f64> = steps.iter().enumerate().map(sunk).collect();
        let lift: Vec<f64> = (lift.iter())
            .map(|l| if *l > 1e-3 { l + 0.02 * reach } else { 0.0 })
            .collect();
        for (k, up) in eased(&lift, frames(0.12) as usize).into_iter().enumerate() {
            let f = begin + k as i64;
            if held(f) {
                let since = smooth((f - from) as f64 / (0.25 * fps));
                let until = put
                    .as_ref()
                    .map_or(1.0, |(to, ..)| smooth((to - f) as f64 / (0.25 * fps)));
                steps[k].at.at.y += up * since.min(until);
            }
        }
    }

    let side = how == p::HoldCarry::Side && !both;
    // Where each hand goes, frame by frame, and how far its elbow has to swing out.
    let goals: Vec<Vec<Place>> = (steps.iter())
        .map(|s| {
            let goal = |(h, r): (&Hand, &Place)| {
                let mut to = within(&s.at, r);
                // Coming and going it keeps clear of the thing.
                let off = (1.0 - s.share) * h.long;
                let frame = DMat3::from_quat(to.turn) * h.palm.frame();
                to.at -= (frame.z_axis * 0.9 + frame.x_axis * 0.5) * off;
                to
            };
            hands.iter().zip(&s.rel).map(goal).collect()
        })
        .collect();
    let swings: Vec<Vec<f64>> = (hands.iter().enumerate())
        .map(|(i, h)| {
            let thick = 0.05 * reach;
            let need = |(s, goal): (&Step, &Vec<Place>)| {
                let Some(around) = around.as_ref().filter(|_| s.share > 0.2 && !side) else {
                    return 0.0;
                };
                let (top, end) = (s.doll.spot(&h.arm[0]), goal[i].at);
                let face = face(s.doll.pose);
                let blocked = |swing: f64| {
                    let elbow = elbow_at(
                        &found,
                        h,
                        top,
                        end,
                        elbow_way(top, end, h.left, face, swing),
                    );
                    let near = elbow.lerp(end, 0.85);
                    around.meets(top.lerp(elbow, 0.3), elbow, thick)
                        + around.meets(elbow, near, thick)
                };
                let mut best = (usize::MAX, 0.0);
                for k in 0..=11 {
                    let swing = f64::from(k) * 0.16;
                    let n = blocked(swing);
                    if n < best.0 {
                        best = (n, swing);
                    }
                    if n == 0 {
                        break;
                    }
                }
                best.1
            };
            let list: Vec<f64> = steps.iter().zip(&goals).map(need).collect();
            eased(&list, frames(0.15) as usize)
        })
        .collect();

    for (k, step) in steps.into_iter().enumerate() {
        let Step {
            mut doll,
            at,
            ear,
            share,
            bent,
            ..
        } = step;
        let pose = doll.pose;
        path.push(at);
        // Somebody who sits leaves the other hand where it lies.
        if let Some(h) = other.as_ref().filter(|_| bent > 0.0) {
            let was = pose.world[&h.arm[2]];
            let to = Place {
                at: was.w_axis.truncate(),
                turn: turn_of(&was) * turn_of(&found.rest.world[&h.arm[2]]).inverse(),
            };
            if doll.spot(&h.arm[0]).distance(to.at) < 0.99 * arm_long(&found, h) {
                arm_to(
                    &mut doll,
                    &found,
                    h,
                    &to,
                    smooth(4.0 * bent),
                    (face(pose), 0.0),
                );
            }
        }
        for (i, h) in hands.iter().enumerate() {
            let to = goals[k][i];
            // Hanging it is where it was: nothing to solve.
            let quiet = side && share == 1.0 && {
                let was = pose.world[&h.arm[2]].w_axis.truncate();
                was.distance(to.at) < 1e-6 && doll.local.is_empty()
            };
            if share > 0.0 && !quiet {
                let how = (face(pose), swings[i][k]);
                arm_to(&mut doll, &found, h, &to, share, how);
            }
            let fist = smooth((share - 0.55) / 0.45);
            for (n, (j, q)) in fists[i].iter().enumerate() {
                let was = DQuat::from_array(pose.local[j].rotation);
                let flat = at_ear.as_ref().filter(|_| ear > 0.0);
                let q = flat.map_or(*q, |(_, f)| q.slerp(f[n].1, ear));
                doll.set(j, was.slerp(q, fist), None);
            }
        }
        // What was not touched stays as it was.
        for j in doll.local.keys() {
            turns.entry(j.clone()).or_insert_with(|| {
                let was = |k: usize| film.at(k).local[j].rotation.to_vec();
                (0..k).map(was).collect()
            });
        }
        for (j, list) in &mut turns {
            let m = doll.local.get(j).map(turn_of);
            let q = m.unwrap_or(DQuat::from_array(pose.local[j].rotation));
            let last = list.last().map(|l| DQuat::from_slice(l));
            let q = if last.is_some_and(|l| l.dot(q) < 0.0) {
                -q
            } else {
                q
            };
            list.push(q.to_array().to_vec());
        }
        let own = pose.local[&found.sk.hips].translation;
        let own = doll
            .local
            .get(&found.sk.hips)
            .map_or(own, |m| m.w_axis.truncate().to_array());
        hips.push(own.to_vec());
    }
    // Mirrored nodes keep the turn they were written with: only the change is added.
    let parent = scene.nodes[node].parent.clone();
    let above = |k: usize| {
        parent
            .as_ref()
            .map_or(DMat4::IDENTITY, |q| film.at(k).world[q])
    };
    let level = |k: usize| above(k).to_scale_rotation_translation().1;
    let written = DQuat::from_array(taken.local[node].rotation);
    let fix = thing.place.turn.inverse() * level(index(from)) * written;
    let places: Vec<Place> = path
        .iter()
        .enumerate()
        .map(|(k, q)| Place {
            at: above(k).inverse().transform_point3(q.at),
            turn: (level(k).inverse() * q.turn * fix).normalize(),
        })
        .collect();
    write_tracks(scene, node, begin, &places, thing.half.length());
    ch.update(node);
    let leg = found.body.leg();
    for (j, list) in &turns {
        write_track(scene, j, TrackPath::Rotation, begin, list, 1e-5);
        ch.update(j);
    }
    if turns.contains_key(&found.sk.hips) {
        let near = (leg * 1e-5).clamp(1e-9, 1e-4);
        write_track(
            scene,
            &found.sk.hips,
            TrackPath::Translation,
            begin,
            &hips,
            near,
        );
    }

    let hand = if both {
        "both hands"
    } else if hands[0].left {
        "the left hand"
    } else {
        "the right hand"
    };
    let done = put.as_ref().map_or_else(
        || format!("to frame {end} and after"),
        |(to, ..)| format!("put down at frame {to}, the hand is back at {end}"),
    );
    if snap {
        let far = flat(thing.grip - stand).length();
        let how = if stands(&found, taken) {
            let near = thing.grip - to_it * 0.45 * leg;
            format!(
                "let the character walk to about [{:.2}, y, {:.2}] first, looking at it",
                near.x, near.z
            )
        } else {
            let near = stand + ahead * 0.5 * leg;
            format!(
                "put it nearer to where the character sits, at about [{:.2}, y, {:.2}]",
                near.x, near.z
            )
        };
        ch.warnings.push(format!(
            "character.hold '{id}': '{node}' was out of reach at frame {from} ({far:.2} m away), so it is in {hand} from then on. To have it picked up, {how}"
        ));
    }
    if !both && thing.thick > 1.4 * long && how != p::HoldCarry::Side {
        ch.warnings.push(format!(
            "character.hold '{id}': '{node}' is {:.2} m thick, too much for the fingers to go around; hand \"both\" carries it between the hands",
            thing.thick
        ));
    }
    ch.notes.push(format!(
        "character.hold '{id}': '{node}' in {hand} from frame {from}{}, {done}",
        if snap {
            String::new()
        } else {
            format!(" (reaching from {begin})")
        }
    ));
    Ok(())
}

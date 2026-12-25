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
use std::collections::BTreeMap;

/// Seconds to reach out, to lift, to put down, and to let go.
const REACH: f64 = 0.8;
const LIFT: f64 = 0.7;
const AWAY: f64 = 0.6;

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
    Some(Thing {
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
    let down = DVec3::NEG_Y * sink - s.toward * (0.15 * leg * lean.sin() + 0.12 * sink);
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

/// The least stoop with which these wrists are within reach of these arms.
fn least(
    scene: &Scene,
    found: &Found,
    pose: &Pose,
    hands: &[&Hand],
    toward: DVec3,
    wrist: &dyn Fn(usize, DVec3) -> DVec3,
) -> Option<Stoop> {
    let sk = &found.sk;
    let leg = found.body.leg();
    let ankle = |k: usize| pose.world[&sk.legs[k][2]].w_axis.y;
    let hip = pose.world[&sk.legs[0][0]].w_axis.y - ankle(0).min(ankle(1));
    // Somebody who sits only leans.
    let sinks = if hip > 0.8 * leg { 13 } else { 0 };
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

/// Puts the hand there: arm, and half its twist on the forearm.
fn arm_to(doll: &mut Doll, found: &Found, h: &Hand, to: &Place, share: f64, face: f64) {
    let Some(limb) = found.body.arms[usize::from(!h.left)].as_ref() else {
        return;
    };
    let (home, back) = (turned(found.built), turned(-found.built));
    let top = doll.spot(&h.arm[0]);
    let side = turned(face) * DVec3::X * if h.left { 1.0 } else { -1.0 };
    let ahead = turned(face) * DVec3::Z;
    let elbow = DVec3::NEG_Y + side * 0.45 - ahead * 0.35;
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

    // Where it is carried.
    let how = o.carry.unwrap_or(p::HoldCarry::Front);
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
        path.push(at);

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
        let side = how == p::HoldCarry::Side && !both;
        for (i, h) in hands.iter().enumerate() {
            let mut to = within(&at, &rel[i]);
            // Coming and going it keeps clear of the thing.
            let off = (1.0 - share) * h.long;
            let frame = DMat3::from_quat(to.turn) * h.palm.frame();
            to.at -= (frame.z_axis * 0.9 + frame.x_axis * 0.5) * off;
            // Hanging it is where it was: nothing to solve.
            let quiet = side && share == 1.0 && {
                let was = pose.world[&h.arm[2]].w_axis.truncate();
                was.distance(to.at) < 1e-6 && doll.local.is_empty()
            };
            if share > 0.0 && !quiet {
                arm_to(&mut doll, &found, h, &to, share, face(pose));
            }
            let fist = smooth((share - 0.55) / 0.45);
            for (j, q) in &fists[i] {
                let was = DQuat::from_array(pose.local[j].rotation);
                doll.set(j, was.slerp(*q, fist), None);
            }
        }
        // What was not touched stays as it was.
        let k = index(f);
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
        let near = thing.grip - to_it * 0.45 * leg;
        ch.warnings.push(format!(
            "character.hold '{id}': '{node}' was out of reach at frame {from} ({:.2} m away), so it is in {hand} from then on. To have it picked up, let the character walk to about [{:.2}, y, {:.2}] first, looking at it",
            flat(thing.grip - stand).length(), near.x, near.z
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

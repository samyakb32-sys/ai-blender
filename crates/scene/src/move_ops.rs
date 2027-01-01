//! `character.move`: finds the skeleton of a character and has it walk, run, jump, sit and wave.

use super::super::{require, Changes, Ctx};
use super::physics_ops::{
    frames_per_second, invalid, poses, ranged, subtree, triangles, vector, write_track,
};
use super::positive;
use crate::eval::Pose;
use crate::model::{Kind, Scene};
use crate::stride::{self, Act, Arms, Body, Ground, Limb, Posture, Print, Start, Step};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_protocol::{self as p, ErrorInfo, MoveKind, TrackPath};
use glam::{DMat4, DQuat, DVec2, DVec3, Vec3};
use std::collections::BTreeSet;

pub(super) const MAX_FRAMES: usize = 6000;
const MAX_STEPS: usize = 200;
pub(super) const MAX_POINTS: usize = 500;

/// The joints that do the moving.
#[derive(Debug, Default)]
pub(super) struct Skeleton {
    pub(super) hips: String,
    /// From above the hips to the chest, and from above the chest to the head.
    pub(super) spine: Vec<String>,
    pub(super) neck: Vec<String>,
    /// Hip, knee and foot, and the toes if there are any.
    pub(super) legs: [[String; 3]; 2],
    pub(super) toes: [Option<String>; 2],
    /// Shoulder, elbow and hand.
    pub(super) arms: [Option<[String; 3]>; 2],
}

/// The parts of a name: `mixamorig:LeftFoot` is `mixamorig`, `left`, `foot`.
pub(super) fn words(id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut before = ' ';
    for c in id.chars() {
        let cut = !c.is_alphabetic()
            || !before.is_alphabetic()
            || (c.is_uppercase() && before.is_lowercase());
        if c.is_alphabetic() {
            if cut {
                out.push(String::new());
            }
            if let Some(w) = out.last_mut() {
                w.extend(c.to_lowercase());
            }
        }
        before = c;
    }
    out
}

/// 0 left, 1 right.
fn side(words: &[String]) -> Option<usize> {
    let has = |all: &[&str]| words.iter().any(|w| all.contains(&w.as_str()));
    let in_one = |s: &str| words.iter().any(|w| w.starts_with(s) || w.ends_with(s));
    // `lfoot`, `RHand`: one letter written together with the part.
    let parts = ["foot", "ankle", "toe", "hand", "wrist"];
    let joined = |c: char| {
        let mut rest = words.iter().filter_map(|w| w.strip_prefix(c));
        rest.any(|w| parts.iter().any(|p| w.starts_with(p)))
    };
    if has(&["l", "left"]) || in_one("left") || joined('l') {
        Some(0)
    } else if has(&["r", "right"]) || in_one("right") || joined('r') {
        Some(1)
    } else {
        None
    }
}

pub(super) struct Rig<'a> {
    pub(super) scene: &'a Scene,
    /// The character's ID, which its joints' names may begin with: no hint of what they are.
    pub(super) name: &'a str,
    pub(super) joints: BTreeSet<String>,
    pub(super) rest: &'a Pose,
}

impl Rig<'_> {
    fn at(&self, id: &str) -> DVec3 {
        self.rest.world[id].w_axis.truncate()
    }

    fn words(&self, id: &str) -> Vec<String> {
        let own = id.strip_prefix(self.name);
        words(own.filter(|o| !o.is_empty()).unwrap_or(id))
    }

    fn up(&self, id: &str) -> Option<&String> {
        let up = self.scene.nodes[id].parent.as_ref();
        up.filter(|p| self.joints.contains(*p))
    }

    /// The joint and those above it.
    fn line(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_owned()];
        while let Some(p) = self.up(&out[out.len() - 1]) {
            out.push(p.clone());
        }
        out
    }

    /// Joints with one of these words in their names, the topmost of each chain.
    fn named(&self, yes: &[&str], no: &[&str]) -> Vec<&String> {
        let is = |id: &String| {
            let w = self.words(id);
            let any = |all: &[&str]| w.iter().any(|w| all.iter().any(|a| w.contains(a)));
            any(yes) && !any(no)
        };
        let all = self.joints.iter().filter(|id| is(id));
        all.filter(|id| !self.line(id)[1..].iter().any(is))
            .collect()
    }

    /// A left and a right one, by their names or by where they are.
    fn pair(&self, found: &[&String]) -> [Option<String>; 2] {
        let mut out = [None, None];
        for id in found {
            if let Some(s) = side(&self.words(id)) {
                out[s].get_or_insert_with(|| (*id).clone());
            }
        }
        if let ([None, None], [a, b]) = (&out, found) {
            let left = self.at(a).x > self.at(b).x;
            let (l, r) = if left { (a, b) } else { (b, a) };
            out = [Some((*l).clone()), Some((*r).clone())];
        }
        out
    }

    /// The two ends of chains that lie furthest along a direction, one on either side.
    fn ends(&self, far: impl Fn(DVec3) -> f64) -> [Option<String>; 2] {
        // `.._end` marks where the last bone ends; nothing turns there.
        let tip = |id: &String| id.to_lowercase().ends_with("_end");
        let other = |id: &String| {
            let not = ["wing", "tail", "head", "jaw", "ear", "horn"];
            self.words(id).iter().any(|w| not.contains(&w.as_str()))
        };
        let mut leaves: Vec<&String> = self
            .joints
            .iter()
            .filter(|id| {
                let mut below = self.scene.nodes[*id].children.iter();
                let last = !below.any(|c| self.joints.contains(c) && !tip(c));
                last && !tip(id) && !other(id) && self.line(id).len() > 2
            })
            .collect();
        leaves.sort_by(|a, b| far(self.at(b)).total_cmp(&far(self.at(a))));
        let [a, b, ..] = leaves[..] else {
            return [None, None];
        };
        self.pair(&[a, b])
    }

    fn above(&self, id: &str) -> Option<[String; 3]> {
        let l = self.line(id);
        (l.len() >= 3).then(|| [l[2].clone(), l[1].clone(), l[0].clone()])
    }
}

/// The lowest joint above (or at) all of these.
fn common(lines: &[Vec<String>]) -> Option<String> {
    let first = lines.first()?;
    let shared = |id: &&String| lines.iter().all(|l| l.contains(id));
    first.iter().find(shared).cloned()
}

/// `fields` are those of the request that name the character and its joints.
pub(super) fn skeleton(
    cx: &Ctx,
    who: &str,
    fields: (&str, &str),
    given: Option<&p::CharacterJoints>,
    rig: &Rig,
) -> Result<Skeleton, ErrorInfo> {
    let given = given.cloned().unwrap_or_default();
    let check = |name: &str, id: &Option<String>| -> Result<(), ErrorInfo> {
        let Some(id) = id else { return Ok(()) };
        let field = format!("{}/{name}", fields.1);
        require(rig.scene, cx, &field, id, Kind::Node)?;
        if !rig.joints.contains(id) {
            let m = format!("node '{id}' is no joint of '{who}'");
            return Err(invalid(cx, &field, id, m));
        }
        if name != "head" && rig.line(id).len() < 3 {
            let m = format!("'{id}' needs two joints above it to bend");
            return Err(invalid(cx, &field, id, m));
        }
        Ok(())
    };
    check("left_foot", &given.left_foot)?;
    check("right_foot", &given.right_foot)?;
    check("left_hand", &given.left_hand)?;
    check("right_hand", &given.right_hand)?;
    check("head", &given.head)?;

    let helpers = [
        "toe", "ik", "ctrl", "control", "pole", "target", "heel", "ball", "roll",
    ];
    let mut feet = rig.pair(&rig.named(&["foot", "ankle"], &helpers));
    if feet.contains(&None) {
        feet = rig.ends(|p| -p.y);
        // The end of a foot rather than its ankle.
        for f in feet.iter_mut().flatten() {
            let l = rig.line(f);
            let long = |i: usize| (rig.at(&l[i]) - rig.at(&l[i + 1])).length();
            let up = (0..l.len() - 1).find(|i| i + 3 >= l.len() || long(*i) >= 0.5 * long(i + 1));
            *f = l[up.unwrap_or(0)].clone();
        }
    }
    let [l, r] = feet;
    let feet = [given.left_foot.or(l), given.right_foot.or(r)];
    let lost = |what: &str| {
        let m = format!("no {what} found in the skeleton of '{who}'");
        invalid(cx, fields.0, who, m).with_hint(format!(
            "Say which joints they are: \"{}\":{{\"left_foot\":\"..\",\"right_foot\":\"..\",\"left_hand\":\"..\",\"right_hand\":\"..\"}}. Each needs two joints above it: hip > knee > foot. A mesh needs a skeleton first: joint nodes and skin.create.",
            fields.1
        ))
    };
    let [Some(l), Some(r)] = feet else {
        return Err(lost("two feet"));
    };
    let (Some(a), Some(b)) = (rig.above(&l), rig.above(&r)) else {
        return Err(lost("knees and hips"));
    };
    let legs = [a, b];
    if (0..3).any(|k| legs[0][k] == legs[1][k]) {
        return Err(lost("two separate legs"));
    }

    let mut skip = helpers.to_vec();
    skip.extend([
        "thumb", "finger", "index", "middle", "ring", "pinky", "little", "palm",
    ]);
    let mut hands = rig.pair(&rig.named(&["hand", "wrist"], &skip));
    if hands == [None, None] {
        let middle = (rig.at(&legs[0][0]) + rig.at(&legs[1][0])) / 2.0;
        let of_legs = |id: &String| {
            rig.line(id)
                .iter()
                .any(|j| *j == legs[0][0] || *j == legs[1][0])
        };
        hands = rig.ends(|p| {
            let d = p - middle;
            DVec2::new(d.x, d.z).length()
        });
        if hands.iter().flatten().any(of_legs) {
            hands = [None, None];
        }
    }
    let [l, r] = hands;
    let hands = [given.left_hand.or(l), given.right_hand.or(r)];
    let arms = hands.map(|h| h.and_then(|h| rig.above(&h)));
    let head = given.head.or_else(|| {
        let not = [
            "top", "end", "ik", "ctrl", "control", "target", "gear", "band",
        ];
        let heads = rig.named(&["head"], &not);
        let necks = rig.named(&["neck"], &not);
        heads.first().or(necks.first()).map(|h| (*h).clone())
    });

    // The hips carry everything: legs, arms and head.
    let mut lines = vec![
        rig.line(&legs[0][0])[1..].to_vec(),
        rig.line(&legs[1][0])[1..].to_vec(),
    ];
    for a in arms.iter().flatten() {
        lines.push(rig.line(&a[0])[1..].to_vec());
    }
    if let Some(h) = &head {
        lines.push(rig.line(h)[1..].to_vec());
    }
    let hips = common(&lines).ok_or_else(|| lost("hips joint above both legs"))?;
    let upper: Vec<Vec<String>> = lines[2..].to_vec();
    let chest = common(&upper).unwrap_or_else(|| hips.clone());
    // From the first up to the last, the first left out.
    let between = |low: &str, high: &str| -> Vec<String> {
        let mut l = rig.line(high);
        let k = l.iter().position(|j| j == low).unwrap_or(0);
        l.truncate(k);
        l.reverse();
        l
    };
    let spine = between(&hips, &chest);
    let neck = head.map_or_else(Vec::new, |h| between(&chest, &h));
    let toes = [0, 1].map(|k| {
        let foot = &legs[k][2];
        let below = rig.scene.nodes[foot].children.iter();
        let mut below = below.filter(|c| rig.joints.contains(*c));
        below
            .find(|c| {
                rig.words(c)
                    .iter()
                    .any(|w| w.contains("toe") || w.contains("ball"))
            })
            .cloned()
    });
    Ok(Skeleton {
        hips,
        spine,
        neck,
        legs,
        toes,
        arms,
    })
}

/// Rotations down the tree: those of a matrix, where nothing is sheared.
pub(super) fn turn_of(m: &DMat4) -> DQuat {
    let (_, q, _) = m.to_scale_rotation_translation();
    if q.is_finite() {
        q.normalize()
    } else {
        DQuat::IDENTITY
    }
}

/// The sole of the feet: the lowest point of the character, if it is close below the ankles.
fn sole(scene: &Scene, rig: &Rig, low: f64, leg: f64) -> f64 {
    let mut least = f64::INFINITY;
    for (id, n) in &scene.nodes {
        let bound = n.skin.as_ref().and_then(|s| scene.skins.get(s));
        let ours = match bound {
            Some(s) => s.joints.iter().any(|j| rig.joints.contains(j)),
            None => rig.joints.contains(id),
        };
        if n.mesh.is_some() && ours && rig.rest.world.contains_key(id) {
            if let Some(b) = rig.rest.node_bounds(scene, id) {
                least = least.min(b.min.y);
            }
        }
    }
    if (low - 0.3 * leg..=low).contains(&least) {
        least
    } else {
        low - 0.09 * leg
    }
}

/// What it walks on, as triangles.
pub(super) fn floor(
    scene: &Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    joints: &BTreeSet<String>,
) -> Result<Option<Bvh>, ErrorInfo> {
    let Some(on) = &o.on else { return Ok(None) };
    surface(scene, cx, on, o.from.unwrap_or(0), &o.character, joints).map(Some)
}

/// The meshes of these nodes and what is below them at a frame, for `who`, whose `own` nodes
/// cannot be among them.
pub(super) fn surface(
    scene: &Scene,
    cx: &Ctx,
    on: &p::Names,
    from: i64,
    who: &str,
    own: &BTreeSet<String>,
) -> Result<Bvh, ErrorInfo> {
    let mut all: BTreeSet<String> = BTreeSet::new();
    for (i, id) in on.list().iter().enumerate() {
        let field = on.field(i);
        require(scene, cx, &field, id, Kind::Node)?;
        let below = subtree(scene, id);
        if below.iter().any(|n| own.contains(n)) || below.iter().any(|n| n == who) {
            let m = format!("'{id}' is part of '{who}' itself");
            return Err(invalid(cx, &field, id, m));
        }
        all.extend(below);
    }
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let pose = poses(scene, cx, Some((from, from)), &ids)?;
    let mut tris = Vec::new();
    for id in &all {
        let Some(mesh) = scene.nodes[id]
            .mesh
            .as_ref()
            .and_then(|m| scene.meshes.get(m))
        else {
            continue;
        };
        let world = pose.at(0).world[id];
        let points: Vec<Vec3> = mesh
            .mesh
            .positions
            .iter()
            .map(|q| world.transform_point3(DVec3::from_array(*q)).as_vec3())
            .collect();
        tris.extend(triangles(&mesh.mesh).iter().map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            Tri {
                v0: a,
                e1: b - a,
                e2: c - a,
            }
        }));
    }
    if tris.is_empty() {
        let m = "nothing to stand on: these nodes have no mesh";
        return Err(invalid(cx, "on", who, m));
    }
    Ok(Bvh::new(&tris))
}

pub(super) fn too_long(cx: &Ctx, id: &str) -> ErrorInfo {
    let m = format!("these steps take more than {MAX_FRAMES} frames");
    invalid(cx, "steps", id, m)
        .with_hint("Do them in parts, each `from` where the last ended, or go faster or less far.")
}

/// The steps as asked for, with what was left out filled in.
fn plan(
    cx: &Ctx,
    o: &p::CharacterMove,
    body: &Body,
    (mut at, mut yaw): (DVec3, f64),
    fps: f64,
    ch: &mut Changes,
) -> Result<Vec<Step>, ErrorInfo> {
    let id = &o.character;
    let (leg, pace) = (body.leg(), body.pace());
    let flat = |a: DVec3| DVec2::new(a.x, a.z);
    let mut out = Vec::with_capacity(o.steps.len());
    let mut time = 0.0;
    for (i, s) in o.steps.iter().enumerate() {
        let field = |f: &str| format!("steps/{i}/{f}");
        let kind = format!("{:?}", s.kind).to_lowercase();
        let goes = matches!(s.kind, MoveKind::Walk | MoveKind::Run);
        for (f, given, fits) in [
            ("to", s.to.is_some(), goes || s.kind == MoveKind::Jump),
            ("seconds", s.seconds.is_some(), s.kind != MoveKind::Jump),
            ("speed", s.speed.is_some(), goes),
            ("height", s.height.is_some(), s.kind == MoveKind::Jump),
            ("face", s.face.is_some(), !goes),
            ("seat", s.seat.is_some(), s.kind == MoveKind::Sit),
        ] {
            if given && !fits {
                let m = format!("a step of kind {kind} has no {f}");
                let e = invalid(cx, &field(f), id, m);
                return Err(if f == "face" {
                    e.with_hint("It faces where it goes; the head can turn elsewhere: look.")
                } else {
                    e
                });
            }
        }
        let seconds =
            |usual: f64| ranged(cx, &field("seconds"), s.seconds.unwrap_or(usual), 600.0, id);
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
        let mut face = match s.face.as_ref().and_then(p::Spot::point) {
            None => None,
            Some(f) => {
                let d = flat(vector(cx, &field("face"), f, 1e5)? - at);
                (d.length() > 1e-6).then(|| d.x.atan2(d.y))
            }
        };
        let act = match s.kind {
            MoveKind::Fly | MoveKind::Perch => {
                return Err(invalid(
                    cx,
                    &field("kind"),
                    id,
                    "it has no wings to fly with",
                ));
            }
            MoveKind::Trot | MoveKind::Lie => {
                let m = format!("only animals {kind}");
                return Err(invalid(cx, &field("kind"), id, m).with_hint(
                    "People stand, walk, run, jump and sit. An animal: animal.create.",
                ));
            }
            MoveKind::Stand => Act::Stand {
                seconds: seconds(1.0)?,
            },
            MoveKind::Walk | MoveKind::Run => {
                let run = s.kind == MoveKind::Run;
                let (usual, most) = if run { (3.5, 12.0) } else { (1.35, 2.6) };
                let speed = positive(cx, &field("speed"), s.speed.unwrap_or(usual * pace), id)?;
                if speed > most * pace || speed < 0.1 * pace {
                    let m = format!(
                        "legs this long {kind} at {:.2} to {:.2} m/s, got {speed}",
                        0.1 * pace,
                        most * pace
                    );
                    let e = invalid(cx, &field("speed"), id, m);
                    return Err(if run {
                        e
                    } else {
                        e.with_hint("Faster than that is kind \"run\".")
                    });
                }
                if to.is_empty() {
                    let d = stride::turned(yaw) * DVec3::Z * speed * seconds(3.0)?;
                    to.push(at + d);
                } else if s.seconds.is_some() {
                    let m = "give to or seconds, not both: the way and the speed tell the time";
                    return Err(invalid(cx, &field("seconds"), id, m));
                }
                let mut last = at;
                let mut long = 0.0;
                for q in &to {
                    let d = flat(*q - last);
                    long += d.length();
                    if d.length() > 1e-3 * leg {
                        yaw = d.x.atan2(d.y);
                    }
                    last = *q;
                }
                if long < 0.05 * leg {
                    let m = format!("it is there already: step {i} goes nowhere");
                    return Err(invalid(cx, &field("to"), id, m));
                }
                time += long / speed;
                at = last;
                Act::Go {
                    way: to,
                    speed,
                    run,
                }
            }
            MoveKind::Jump => {
                let goal = to.pop().unwrap_or(at);
                if !to.is_empty() {
                    return Err(invalid(cx, &field("to"), id, "a jump goes to one point"));
                }
                let far = flat(goal - at).length();
                let usual = (0.33 * leg).max(0.22 * far);
                let height = positive(cx, &field("height"), s.height.unwrap_or(usual), id)?;
                if far > 12.0 * leg || height > 6.0 * leg || (goal.y - at.y).abs() > 6.0 * leg {
                    let m = format!("is too far for one jump: at most {:.1} m", 12.0 * leg);
                    return Err(invalid(cx, &field("to"), id, m));
                }
                if far > 0.25 * leg {
                    let d = flat(goal - at);
                    yaw = d.x.atan2(d.y);
                    face = None;
                }
                at = goal;
                Act::Jump { to: goal, height }
            }
            MoveKind::Sit => {
                let over = 0.1 * leg;
                let seat = match s.seat.as_ref().and_then(p::Spot::point) {
                    Some(q) => {
                        let q = vector(cx, &field("seat"), q, 1e5)?;
                        let d = flat(at - q);
                        let high = q.y - at.y;
                        if d.length() > 0.95 * leg || !(0.0..=1.1 * leg).contains(&high) {
                            let m = format!(
                                "the seat is {:.2} m away and {high:.2} m high: too far to sit down on",
                                d.length()
                            );
                            return Err(invalid(cx, &field("seat"), id, m).with_hint(format!(
                                "Walk to about {:.2} m in front of its middle first.",
                                0.5 * leg
                            )));
                        }
                        if d.length() > 0.12 * leg {
                            let away = d.x.atan2(d.y);
                            let face = face.get_or_insert(away);
                            if stride::wrap(*face - away).abs() > 1.05 {
                                ch.warnings.push(format!(
                                    "character.move '{id}': step {i} sits down looking sideways off its seat, so the legs go through it; leave out face, or stand on the other side first"
                                ));
                            }
                        }
                        q
                    }
                    None => {
                        let back = stride::turned(face.unwrap_or(yaw)) * DVec3::Z * 0.48 * leg;
                        at - back + DVec3::Y * 0.5 * leg
                    }
                };
                Act::Sit {
                    seat: seat + DVec3::Y * over,
                    seconds: seconds(2.0)?,
                }
            }
        };
        if let Act::Stand { seconds } | Act::Sit { seconds, .. } = &act {
            time += seconds;
        }
        // Before any of it is worked out: it could be more than there is memory for.
        if time * fps > MAX_FRAMES as f64 {
            return Err(too_long(cx, id));
        }
        yaw = face.unwrap_or(yaw);
        let look = s.look.as_ref().and_then(p::Spot::point);
        let look = look.map(|q| vector(cx, &field("look"), q, 1e5));
        out.push(Step {
            act,
            face,
            look: look.transpose()?,
            arms: match s.arms.unwrap_or(p::MoveArms::Swing) {
                p::MoveArms::Swing => Arms::Swing,
                p::MoveArms::Wave => Arms::Wave,
                p::MoveArms::Cheer => Arms::Cheer,
                p::MoveArms::Carry => Arms::Carry,
            },
        });
    }
    Ok(out)
}

/// The joints of the skins there are, else all nodes.
pub(super) fn joints_of(scene: &Scene, below: Vec<String>) -> BTreeSet<String> {
    let skins = below.iter().filter_map(|n| scene.nodes[n].skin.as_ref());
    let mut joints: BTreeSet<String> = skins
        .filter_map(|s| scene.skins.get(s))
        .flat_map(|s| s.joints.iter().cloned())
        .collect();
    if joints.is_empty() {
        joints = below.into_iter().collect();
    }
    // Those between two joints belong to them.
    for j in joints.clone() {
        let mut way = Vec::new();
        let mut up = scene.nodes[&j].parent.clone();
        while let Some(q) = up {
            if joints.contains(&q) {
                joints.append(&mut way.drain(..).collect());
                break;
            }
            up = scene.nodes[&q].parent.clone();
            way.push(q);
        }
    }
    joints
}

/// A character ready to be moved.
pub(super) struct Found {
    pub(super) joints: BTreeSet<String>,
    pub(super) rest: Pose,
    pub(super) sk: Skeleton,
    pub(super) body: Body,
    /// Where it looks as built.
    pub(super) ahead: DVec3,
    pub(super) built: f64,
}

pub(super) fn find(
    scene: &Scene,
    cx: &Ctx,
    id: &String,
    given: Option<&p::CharacterJoints>,
) -> Result<Found, ErrorInfo> {
    let joints = joints_of(scene, subtree(scene, id));
    if super::beast_ops::is_one(scene, id) {
        let m = format!("'{id}' is an animal, not a person");
        return Err(invalid(cx, "character", id, m).with_hint(
            "Animals move with character.move: walk, trot, run, jump, sit, lie, stand.",
        ));
    }
    let all = scene.nodes_in_order();
    let rest = Pose::evaluate_unconstrained(scene, None, &all);
    let rig = Rig {
        scene,
        name: id,
        joints,
        rest: &rest,
    };
    let sk = skeleton(cx, id, ("character", "joints"), given, &rig)?;

    let w = rest.world[&sk.hips];
    let sizes = [w.x_axis, w.y_axis, w.z_axis].map(|c| c.truncate().length());
    let (small, large) = sizes
        .iter()
        .fold((f64::INFINITY, 0.0f64), |(a, b), s| (a.min(*s), b.max(*s)));
    if large > small * 1.001 {
        let m = format!(
            "'{id}' is scaled unevenly, so its bones would change their length as they turn"
        );
        return Err(invalid(cx, "character", id, m)
            .with_hint("Give it one scale for all three axes, and shape the mesh instead."));
    }

    // Its own frame: left, up, forward.
    let limb = |j: &[String; 3]| [rig.at(&j[0]), rig.at(&j[1]), rig.at(&j[2])];
    let legs = [limb(&sk.legs[0]), limb(&sk.legs[1])];
    let long = |l: &[DVec3; 3]| (l[1] - l[0]).length() + (l[2] - l[1]).length();
    let leg = (long(&legs[0]) + long(&legs[1])) / 2.0;
    let across = legs[0][0] - legs[1][0];
    let across = DVec3::new(across.x, 0.0, across.z);
    let low = legs[0][2].y.min(legs[1][2].y);
    let hips = rig.at(&sk.hips);
    let thigh = |l: &[DVec3; 3]| (l[1] - l[0]).length().min((l[2] - l[1]).length());
    let fine = leg.is_finite()
        && leg > 1e-6
        && across.length() > 1e-3 * leg
        && legs
            .iter()
            .all(|l| thigh(l) > 0.1 * leg && l[0].y - l[2].y > 0.5 * leg);
    if !fine {
        let m = format!(
            "the legs of '{id}' ({} > {} > {}) must hang down side by side in the pose it was built in",
            sk.legs[0][0], sk.legs[0][1], sk.legs[0][2]
        );
        return Err(invalid(cx, "character", id, m).with_hint(
            "It is built standing upright along +Y. If these are not its legs, name them in joints.",
        ));
    }
    let ahead = across.cross(DVec3::Y).normalize();
    let built = ahead.x.atan2(ahead.z);
    let ground = sole(scene, &rig, low, leg);
    let middle = (legs[0][2] + legs[1][2]) / 2.0;
    let origin = DVec3::new(middle.x, ground, middle.z);
    let back = stride::turned(-built);
    let own = |q: DVec3| back * (q - origin);
    let as_limb = |l: [DVec3; 3]| Limb {
        top: own(l[0]),
        middle: own(l[1]),
        end: own(l[2]),
    };
    let toe = sk.toes[0]
        .as_ref()
        .map(|t| own(rig.at(t)) - own(legs[0][2]));
    let body = Body {
        hips: own(hips),
        legs: legs.map(as_limb),
        arms: [0, 1].map(|k| {
            let l = limb(sk.arms[k].as_ref()?);
            (thigh(&l) > 1e-3 * leg).then(|| as_limb(l))
        }),
        ball: toe.map_or(0.13 * leg, |t| t.z.clamp(0.05 * leg, 0.35 * leg)),
        head: sk.neck.last().map(|h| own(rig.at(h))),
    };
    let joints = rig.joints;
    Ok(Found {
        joints,
        rest,
        sk,
        body,
        ahead,
        built,
    })
}

impl Found {
    /// Every joint that turns, first the one that travels.
    fn driven(&self) -> Vec<&String> {
        let (sk, body) = (&self.sk, &self.body);
        let mut driven: Vec<&String> = vec![&sk.hips];
        driven.extend(sk.spine.iter().chain(&sk.neck));
        driven.extend(sk.legs.iter().flatten().chain(sk.toes.iter().flatten()));
        let upper = sk.arms.iter().zip(&body.arms);
        for (names, _) in upper.filter(|(_, a)| a.is_some()) {
            driven.extend(names.iter().flat_map(|n| &n[..2]));
        }
        driven
    }
}

/// Where a character is at a frame.
pub(super) struct Now {
    /// On the ground, between the feet.
    pub(super) at: DVec3,
    pub(super) facing: f64,
    ankles: [DVec3; 2],
    /// It has been moving before.
    goes_on: bool,
    pose: Pose,
}

pub(super) fn now(
    scene: &Scene,
    cx: &Ctx,
    id: &str,
    found: &Found,
    from: i64,
) -> Result<Now, ErrorInfo> {
    let Found {
        rest,
        sk,
        body,
        ahead,
        built,
        ..
    } = found;
    let driven = found.driven();
    let placed = scene.constraints.iter().find_map(|(c, k)| {
        let k = k.on_node().then(|| k.followers())?;
        let j = k.iter().find(|f| {
            let bends = sk.legs.iter().chain(sk.arms.iter().flatten()).flatten();
            driven
                .iter()
                .chain(&bends.collect::<Vec<_>>())
                .any(|b| *b == **f)
        })?;
        Some((c.clone(), (**j).to_owned()))
    });
    if let Some((c, j)) = placed {
        let m = format!("the joint '{j}' is already moved by the constraint '{c}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}.");
        return Err(invalid(cx, "character", &j, m).with_hint(hint));
    }

    // Where it is now.
    let keyed = |j: &str| {
        [TrackPath::Rotation, TrackPath::Translation]
            .iter()
            .any(|t| scene.tracks.contains_key(&(j.to_owned(), *t)))
    };
    let goes_on = driven.iter().any(|j| keyed(j));
    let names: Vec<&str> = scene.nodes_in_order();
    let now = poses(scene, cx, Some((from, from)), &names)?;
    let now = now.at(0);
    let spot = |j: &str| now.world[j].w_axis.truncate();
    let facing = {
        let q = turn_of(&now.world[&sk.hips]) * turn_of(&rest.world[&sk.hips]).inverse();
        let d = q * *ahead;
        if DVec2::new(d.x, d.z).length() > 0.1 {
            d.x.atan2(d.z)
        } else {
            *built
        }
    };
    let ankles = [spot(&sk.legs[0][2]), spot(&sk.legs[1][2])];
    let size = |w: &DMat4| w.x_axis.truncate().length();
    let grown = size(&now.world[&sk.hips]) / size(&rest.world[&sk.hips]).max(1e-300);
    if !(0.999..1.001).contains(&grown) {
        let m = format!(
            "'{id}' changes its size at frame {from}; it can only move at the size it has at rest"
        );
        return Err(invalid(cx, "character", id, m));
    }
    let high = body.legs[0].end.y.min(body.legs[1].end.y);
    let level = ankles[0].y.min(ankles[1].y) - high;
    let mid = (ankles[0] + ankles[1]) / 2.0;
    let at = DVec3::new(mid.x, level, mid.z);
    let pose = now.clone();
    Ok(Now {
        at,
        facing,
        ankles,
        goes_on,
        pose,
    })
}

/// Writes the movement as keys from a frame on. `shift` is taken off the way it goes.
#[allow(clippy::too_many_arguments)]
pub(super) fn go(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    found: &Found,
    begin: &Now,
    from: i64,
    frames: &[Posture],
    shift: Option<&[DVec2]>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let sk = &found.sk;
    let moves = Moves {
        rest: &found.rest,
        built: found.built,
        leg: found.body.leg(),
        driven: found.driven().into_iter().cloned().collect(),
        before: begin.goes_on.then_some(&begin.pose),
        count: frames.len(),
        turn: &|j, f| wanted(sk, j, &frames[f]),
        place: &|f| frames[f].hips_at,
        shift,
    };
    record(scene, cx, id, &moves, from, ch)
}

/// What a skeleton does, whatever kind of being it is.
pub(super) struct Moves<'a> {
    pub(super) rest: &'a Pose,
    /// The direction it looks along as built, about Y.
    pub(super) built: f64,
    pub(super) leg: f64,
    /// Every joint that turns, parents before children, first the one that travels.
    pub(super) driven: Vec<String>,
    /// How it was, if it goes on from there.
    pub(super) before: Option<&'a Pose>,
    pub(super) count: usize,
    /// The turn of a joint at a frame, from the pose it was built in looking along +Z.
    pub(super) turn: &'a dyn Fn(&String, usize) -> DQuat,
    pub(super) place: &'a dyn Fn(usize) -> DVec3,
    /// Taken off the way it goes.
    pub(super) shift: Option<&'a [DVec2]>,
}

pub(super) fn record(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    moves: &Moves,
    from: i64,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let (rest, driven) = (moves.rest, &moves.driven);
    let back = stride::turned(-moves.built);
    let to = from + moves.count as i64 - 1;
    let parent = scene.nodes[&driven[0]].parent.clone();
    let carriers = match &parent {
        Some(q) => Some(poses(scene, cx, Some((from, to)), &[q])?),
        None => None,
    };
    let old: Vec<Option<(DQuat, DVec3)>> = driven
        .iter()
        .map(|j| {
            let l = moves.before?.local.get(j)?;
            Some((
                DQuat::from_array(l.rotation),
                DVec3::from_array(l.translation),
            ))
        })
        .collect();
    let ease = (0.3 * frames_per_second(scene)).round().max(1.0);
    let mut turns: Vec<Vec<Vec<f64>>> = vec![Vec::new(); driven.len()];
    let mut path = Vec::with_capacity(moves.count);
    let mut before: Vec<Option<DQuat>> = vec![None; driven.len()];
    for f in 0..moves.count {
        let mut world = std::collections::BTreeMap::new();
        for j in driven {
            let q = (moves.turn)(j, f) * back;
            world.insert(j.as_str(), q);
        }
        let carrier = match (&carriers, &parent) {
            (Some(c), Some(q)) => c.at(f).world[q],
            _ => DMat4::IDENTITY,
        };
        let share = (f as f64 / ease).min(1.0);
        let share = share * share * (3.0 - 2.0 * share);
        for (k, j) in driven.iter().enumerate() {
            // What lies between it and the next that turns goes along as it was built.
            let mut up = scene.nodes[j].parent.as_deref();
            let q = world[j.as_str()] * turn_of(&rest.world[j]);
            let mut local = if k == 0 {
                turn_of(&carrier).inverse() * q
            } else {
                while let Some(u) = up.filter(|u| !world.contains_key(u)) {
                    up = scene.nodes[u].parent.as_deref();
                }
                let moved = up.map_or(back, |u| world[u]);
                let direct = scene.nodes[j].parent.as_deref();
                let held = direct.map_or(DQuat::IDENTITY, |u| turn_of(&rest.world[u]));
                (moved * held).inverse() * q
            }
            .normalize();
            if let Some((was, _)) = old[k] {
                local = was.slerp(local, share);
            }
            if before[k].is_some_and(|b| b.dot(local) < 0.0) {
                local = -local;
            }
            before[k] = Some(local);
            turns[k].push(local.to_array().to_vec());
        }
        let mut at = (moves.place)(f);
        if let Some(way) = moves.shift {
            at -= DVec3::new(way[f].x, 0.0, way[f].y);
        }
        let mut at = carrier.inverse().transform_point3(at);
        if let Some((_, was)) = old[0] {
            at = was.lerp(at, share);
        }
        if !at.is_finite() {
            let m = "a node above the hips has no size at some of these frames";
            return Err(invalid(cx, "character", id, m));
        }
        path.push(at.to_array().to_vec());
    }
    let near = (moves.leg * 1e-5).clamp(1e-9, 1e-4);
    for (j, t) in driven.iter().zip(&turns) {
        write_track(scene, j, TrackPath::Rotation, from, t, 1e-5);
        ch.update(j);
    }
    write_track(scene, &driven[0], TrackPath::Translation, from, &path, near);
    Ok(())
}

pub fn character_move(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let id = &o.character;
    require(scene, cx, "character", id, Kind::Node)?;
    if o.steps.is_empty() || o.steps.len() > MAX_STEPS {
        let m = format!("needs 1 to {MAX_STEPS} steps, got {}", o.steps.len());
        return Err(invalid(cx, "steps", id, m));
    }
    let from = o.from.unwrap_or(0);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(cx, "from", id, "must be within a million frames"));
    }

    // What flies does so by itself; what comes before and after goes on from there.
    let perches = |s: &p::MoveStep| s.kind == p::MoveKind::Perch;
    let flies = |s: &p::MoveStep| s.kind == p::MoveKind::Fly || perches(s);
    if o.steps.iter().any(flies) {
        let Some(pre) = super::roam_ops::wings(scene, id) else {
            let i = o.steps.iter().position(flies).unwrap_or(0);
            let m = format!("'{id}' has no wings to fly with");
            return Err(invalid(cx, &format!("steps/{i}/kind"), id, m)
                .with_hint("creature.create makes creatures with `wings`: a dragon has them."));
        };
        let (mut from, mut begin) = (from, 0);
        for part in o
            .steps
            .chunk_by(|a, b| flies(a) == flies(b) && !perches(a) && !perches(b))
        {
            let own = p::CharacterMove {
                steps: part.to_vec(),
                from: Some(from),
                ..o.clone()
            };
            let of: Vec<usize> = (begin..begin + part.len()).collect();
            let end = if perches(&part[0]) {
                super::perch_ops::perch(scene, cx, &own, from, &pre, ch)
            } else if flies(&part[0]) {
                super::roam_ops::roam(scene, cx, &own, from, (pre.clone(), None), false, ch)
            } else {
                super::perch_ops::let_go(scene, cx, &pre, from, ch)?;
                on_foot(scene, cx, &own, from, ch)
            };
            from = end.map_err(|e| super::spot_ops::as_asked(e, &of))?;
            begin += part.len();
        }
        return Ok(());
    }
    on_foot(scene, cx, o, from, ch).map(|_| ())
}

/// Everything but flying. The last frame of it.
fn on_foot(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    from: i64,
    ch: &mut Changes,
) -> Result<i64, ErrorInfo> {
    let id = &o.character;
    if super::beast_ops::is_one(scene, id) {
        return super::beast_ops::animal_move(scene, cx, o, from, ch);
    }
    if let Some((pre, sort)) = super::roam_ops::sort(scene, id) {
        return super::roam_ops::roam(scene, cx, o, from, (pre, Some(sort)), false, ch);
    }
    let found = find(scene, cx, id, o.joints.as_ref())?;
    let begin = now(scene, cx, id, &found, from)?;
    let body = &found.body;
    let (at, facing, leg) = (begin.at, begin.facing, body.leg());
    let fps = frames_per_second(scene);
    let named = super::spot_ops::placed(scene, cx, o, from, (at, facing), leg)?;
    let (o, of) = match &named {
        None => (o, None),
        Some((o, of)) => (o, Some(of)),
    };
    let asked = |e| match of {
        Some(of) => super::spot_ops::as_asked(e, of),
        None => e,
    };
    let steps = plan(cx, o, body, (at, facing), fps, ch).map_err(asked)?;

    let tree = floor(scene, cx, o, &found.joints)?;
    let below = |q: DVec2, near: f64| -> Option<f64> {
        let top = near + 0.9 * leg;
        let hit = tree.as_ref()?.trace(
            Vec3::new(q.x as f32, top as f32, q.y as f32),
            Vec3::NEG_Y,
            (leg * 6.0) as f32,
            false,
            |_| true,
        )?;
        Some(top - f64::from(hit.t))
    };
    let start = Start {
        at: DVec2::new(at.x, at.z),
        yaw: facing,
        level: at.y,
        feet: begin.goes_on.then_some(begin.ankles),
        frames_per_second: fps,
        clock: from as f64 / fps,
    };
    let floor: Option<&Ground> = if tree.is_some() { Some(&below) } else { None };
    let Some((moved, missed)) = stride::perform(body, &steps, &start, floor, MAX_FRAMES) else {
        return Err(too_long(cx, id));
    };
    if missed {
        ch.warnings.push(format!(
            "character.move '{id}': there is nothing of `on` under some of the steps; the feet keep their height there"
        ));
    }

    let shift = (o.in_place == Some(true)).then(|| {
        let way = moved.ways.iter().map(|n| *n - start.at);
        way.collect::<Vec<_>>()
    });
    go(
        scene,
        cx,
        id,
        &found,
        &begin,
        from,
        &moved.frames,
        shift.as_deref(),
        ch,
    )?;
    super::roam_ops::tail(scene, cx, &found.joints, from, &moved.frames, ch)?;
    if o.steps.iter().any(|s| s.kind == p::MoveKind::Sit) && o.in_place != Some(true) {
        let to = from + moved.frames.len() as i64 - 1;
        super::hold_ops::hands_on_tables(scene, cx, id, &found, (from, to), ch)?;
    }

    let list: Vec<String> = o
        .steps
        .iter()
        .zip(&moved.spans)
        .map(|(s, (a, b))| {
            let kind = format!("{:?}", s.kind).to_lowercase();
            format!("{kind} {}-{}", from + *a as i64, from + *b as i64)
        })
        .collect();
    let Print { at, yaw, .. } = moved.ends;
    ch.notes.push(format!(
        "character.move '{id}': frames {}; ends at [{:.2}, {:.2}, {:.2}], looking along [{:.2}, 0, {:.2}]",
        list.join(", "),
        at.x,
        at.y,
        at.z,
        yaw.sin(),
        yaw.cos()
    ));
    Ok(from + moved.frames.len() as i64 - 1)
}

/// The turn of a joint from the pose it was built in, that pose looking along +Z.
fn wanted(sk: &Skeleton, joint: &String, w: &Posture) -> DQuat {
    if *joint == sk.hips {
        return w.hips;
    }
    let part = |list: &[String]| {
        let k = list.iter().position(|j| j == joint)?;
        Some((k + 1) as f64 / list.len() as f64)
    };
    if let Some(t) = part(&sk.spine) {
        return w.hips.slerp(w.chest, t);
    }
    if let Some(t) = part(&sk.neck) {
        let chest = if sk.spine.is_empty() { w.hips } else { w.chest };
        return chest.slerp(w.head, t);
    }
    for k in 0..2 {
        if let Some(i) = sk.legs[k].iter().position(|j| j == joint) {
            return if i < 2 { w.legs[k][i] } else { w.feet[k] };
        }
        if sk.toes[k].as_ref() == Some(joint) {
            return w.feet[k] * DQuat::from_rotation_x(-w.toes[k]);
        }
        if let Some(a) = &sk.arms[k] {
            if let Some(i) = a[..2].iter().position(|j| j == joint) {
                return w.arms[k][i];
            }
        }
    }
    w.hips
}

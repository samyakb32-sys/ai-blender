//! `character.move` for the animals of `animal.create`.

use super::super::{Changes, Ctx};
use super::move_ops::{floor, joints_of, record, too_long, turn_of, Moves, MAX_FRAMES, MAX_POINTS};
use super::physics_ops::{frames_per_second, invalid, poses, ranged, subtree, vector};
use super::positive;
use crate::eval::Pose;
use crate::gait::{self, Act, Beast, Leg, Pace, Sole, Start, Step};
use crate::model::Scene;
use crate::stride::{turned, wrap, Ground};
use engine3d_protocol::{self as p, ErrorInfo, MoveKind, TrackPath};
use glam::{DQuat, DVec2, DVec3, Vec3};
use std::collections::BTreeSet;

const FEET: [(&str, [&str; 4]); 4] = [
    ("l", ["arm", "elbow", "wrist", "paw"]),
    ("r", ["arm", "elbow", "wrist", "paw"]),
    ("l", ["thigh", "knee", "hock", "foot"]),
    ("r", ["thigh", "knee", "hock", "foot"]),
];

/// The names its joints begin with.
fn prefix(scene: &Scene, id: &str) -> Option<String> {
    let joints = joints_of(scene, subtree(scene, id));
    let mut found = joints.iter().filter_map(|j| j.strip_suffix("_hock_l"));
    let is = |p: &&str| {
        let has = |n: &str| joints.contains(&format!("{p}_{n}"));
        let legs = FEET
            .iter()
            .all(|(s, l)| l.iter().all(|n| has(&format!("{n}_{s}"))));
        let blades = has("shoulder_l") && has("shoulder_r");
        let line = ["hips", "spine", "chest", "neck", "neck_2", "head"];
        legs && blades && line.iter().all(|n| has(n))
    };
    found.find(is).map(str::to_owned)
}

pub(super) fn is_one(scene: &Scene, id: &str) -> bool {
    scene.nodes.contains_key(id) && prefix(scene, id).is_some()
}

struct Bones {
    pre: String,
    /// Parents first.
    driven: Vec<String>,
    legs: [[String; 4]; 4],
    tail: Vec<String>,
}

impl Bones {
    fn new(scene: &Scene, pre: String) -> Self {
        let of = |n: &str| format!("{pre}_{n}");
        let legs = FEET.map(|(s, l)| l.map(|n| of(&format!("{n}_{s}"))));
        let tail: Vec<String> = (1..)
            .map(|k| of(&format!("tail_{k}")))
            .take_while(|j| scene.nodes.contains_key(j))
            .collect();
        let line = ["hips", "spine", "chest", "neck", "neck_2", "head"];
        let mut driven: Vec<String> = line.iter().map(|n| of(n)).collect();
        driven.extend(tail.iter().cloned());
        driven.extend([of("shoulder_l"), of("shoulder_r")]);
        driven.extend(legs.iter().flatten().cloned());
        Self {
            pre,
            driven,
            legs,
            tail,
        }
    }

    fn turn(&self, joint: &str, w: &gait::Pose) -> DQuat {
        if let Some(k) = self.tail.iter().position(|j| j == joint) {
            return w.tail[k];
        }
        for (names, turns) in self.legs.iter().zip(&w.legs) {
            if let Some(k) = names.iter().position(|j| j == joint) {
                return turns[k];
            }
        }
        match joint.strip_prefix(&self.pre).unwrap_or(joint) {
            "_spine" => w.spine,
            "_chest" => w.chest,
            "_neck" => w.neck,
            "_neck_2" => w.neck.slerp(w.head, 0.35),
            "_head" => w.head,
            "_shoulder_l" => w.blades[0],
            "_shoulder_r" => w.blades[1],
            _ => w.hips,
        }
    }
}

fn plan(
    cx: &Ctx,
    o: &p::CharacterMove,
    b: &Beast,
    (mut at, mut yaw): (DVec3, f64),
    fps: f64,
) -> Result<Vec<Step>, ErrorInfo> {
    let id = &o.character;
    let tall = b.tall();
    let flat = |a: DVec3| DVec2::new(a.x, a.z);
    let mut out = Vec::with_capacity(o.steps.len());
    let mut time = 0.0;
    for (i, s) in o.steps.iter().enumerate() {
        let field = |f: &str| format!("steps/{i}/{f}");
        let kind = format!("{:?}", s.kind).to_lowercase();
        let goes = matches!(s.kind, MoveKind::Walk | MoveKind::Trot | MoveKind::Run);
        let jumps = s.kind == MoveKind::Jump;
        for (f, given, fits) in [
            ("to", s.to.is_some(), goes || jumps),
            ("seconds", s.seconds.is_some(), !jumps),
            ("speed", s.speed.is_some(), goes),
            ("height", s.height.is_some(), jumps),
            ("face", s.face.is_some(), !goes),
        ] {
            if given && !fits {
                let m = format!("a step of kind {kind} has no {f}");
                return Err(invalid(cx, &field(f), id, m));
            }
        }
        if s.seat.is_some() {
            let e = invalid(cx, &field("seat"), id, "an animal sits on the ground");
            return Err(e.with_hint("Leave out seat; have it walk there first."));
        }
        if s.arms.is_some() {
            return Err(invalid(cx, &field("arms"), id, "an animal has no arms"));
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
        let face = match s.face.as_ref().and_then(p::Spot::point) {
            None => None,
            Some(f) => {
                let d = flat(vector(cx, &field("face"), f, 1e5)? - at);
                (d.length() > 1e-6).then(|| d.x.atan2(d.y))
            }
        };
        yaw = face.unwrap_or(yaw);
        let act = match s.kind {
            MoveKind::Stand => Act::Stand {
                seconds: seconds(1.0)?,
            },
            MoveKind::Sit if b.hoofed() => {
                let m = "an animal with hooves does not sit";
                return Err(invalid(cx, &field("kind"), id, m).with_hint("Use kind \"lie\"."));
            }
            MoveKind::Sit => Act::Sit {
                seconds: seconds(2.0)?,
            },
            MoveKind::Lie => Act::Lie {
                seconds: seconds(2.0)?,
            },
            MoveKind::Jump => {
                let goal = to.pop().unwrap_or(at);
                if !to.is_empty() {
                    return Err(invalid(cx, &field("to"), id, "a jump goes to one point"));
                }
                let far = flat(goal - at).length();
                let usual = (0.45 * tall).max(0.18 * far);
                let height = positive(cx, &field("height"), s.height.unwrap_or(usual), id)?;
                if far > 12.0 * tall || height > 6.0 * tall || (goal.y - at.y).abs() > 6.0 * tall {
                    let m = format!("is too far for one jump: at most {:.1} m", 12.0 * tall);
                    return Err(invalid(cx, &field("to"), id, m));
                }
                if far > 0.3 * tall {
                    let d = flat(goal - at);
                    yaw = d.x.atan2(d.y);
                }
                at = goal;
                time += 1.0;
                Act::Jump { to: goal, height }
            }
            MoveKind::Fly | MoveKind::Perch => {
                return Err(invalid(
                    cx,
                    &field("kind"),
                    id,
                    "it has no wings to fly with",
                ));
            }
            MoveKind::Walk | MoveKind::Trot | MoveKind::Run => {
                // Shares of gravity times height: usual, least and most.
                let (pace, x) = match s.kind {
                    MoveKind::Walk => (Pace::Walk, [0.2, 0.01, 0.6]),
                    MoveKind::Trot => (Pace::Trot, [1.2, 0.4, 3.2]),
                    _ => (Pace::Gallop, [4.0, 1.4, 16.0]),
                };
                let [usual, least, most] = x.map(|x| b.speed(x));
                let speed = positive(cx, &field("speed"), s.speed.unwrap_or(usual), id)?;
                if !(least * 0.999..=most * 1.001).contains(&speed) {
                    let m = format!(
                        "an animal of this size has {least:.2} to {most:.2} m/s for {kind}, got {speed}"
                    );
                    return Err(invalid(cx, &field("speed"), id, m)
                        .with_hint("From slow to quick: walk, trot, run."));
                }
                if to.is_empty() {
                    at += turned(yaw) * DVec3::Z * speed * seconds(3.0)?;
                    to.push(at);
                    time += s.seconds.unwrap_or(3.0);
                } else {
                    if s.seconds.is_some() {
                        let m = "give to or seconds, not both: the way and the speed tell the time";
                        return Err(invalid(cx, &field("seconds"), id, m));
                    }
                    let mut long = 0.0;
                    for q in &to {
                        let d = flat(*q - at);
                        long += d.length();
                        if d.length() > 1e-3 * tall {
                            yaw = d.x.atan2(d.y);
                        }
                        at = *q;
                    }
                    if long < 0.1 * tall {
                        let m = format!("it is there already: step {i} goes nowhere");
                        return Err(invalid(cx, &field("to"), id, m));
                    }
                    time += long / speed;
                }
                Act::Go {
                    way: to,
                    speed,
                    pace,
                }
            }
        };
        if let Act::Stand { seconds } | Act::Sit { seconds } | Act::Lie { seconds } = &act {
            time += seconds;
        }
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

pub(super) fn animal_move(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterMove,
    from: i64,
    ch: &mut Changes,
) -> Result<i64, ErrorInfo> {
    let id = &o.character;
    let Some(pre) = prefix(scene, id) else {
        return Err(invalid(cx, "character", id, "is no animal"));
    };
    if o.joints.is_some() {
        let m = "the joints of an animal are known";
        return Err(invalid(cx, "joints", id, m).with_hint("Leave out joints."));
    }
    let bones = Bones::new(scene, pre);
    let joints: BTreeSet<String> = joints_of(scene, subtree(scene, id));
    if let Some((c, j)) = scene.constraints.iter().find_map(|(c, k)| {
        let k = k.on_node().then(|| k.followers())?;
        let j = k.iter().find(|f| bones.driven.iter().any(|d| *d == ***f))?;
        Some((c.clone(), (**j).to_owned()))
    }) {
        let m = format!("the joint '{j}' is already moved by the constraint '{c}'");
        let hint = format!("Delete it first: {{\"op\":\"constraint.delete\",\"id\":\"{c}\"}}.");
        return Err(invalid(cx, "character", &j, m).with_hint(hint));
    }

    // As built: standing, looking the way its shoulders are from its hips.
    let all = scene.nodes_in_order();
    let rest = Pose::evaluate_unconstrained(scene, None, &all);
    let w = |j: &str| rest.world[j].w_axis.truncate();
    let of = |n: &str| w(&format!("{}_{n}", bones.pre));
    let world_legs: [Leg; 4] =
        std::array::from_fn(|k| std::array::from_fn(|j| w(&bones.legs[k][j])));
    let middle = |a: usize, k: usize| (world_legs[a][k] + world_legs[a + 1][k]) / 2.0;
    let ahead = middle(0, 0) - middle(2, 0);
    let built = ahead.x.atan2(ahead.z);
    let m = rest.world[&bones.driven[0]];
    let sizes = [m.x_axis, m.y_axis, m.z_axis].map(|c| c.truncate().length());
    let (small, large) = sizes
        .iter()
        .fold((f64::INFINITY, 0.0f64), |(a, b), s| (a.min(*s), b.max(*s)));
    let upright = m.y_axis.truncate().normalize_or(DVec3::Y).y > 0.999;
    if large > small * 1.001 || !upright || small <= 1e-6 {
        let m = format!("'{id}' must stand upright and have one scale for all three axes");
        return Err(invalid(cx, "character", id, m)
            .with_hint("Take the turn and the scale off the nodes above its hips."));
    }
    // The height of the paws above the ground is in proportion as animal.create makes them.
    let hip = middle(2, 0);
    let mid = (middle(0, 0) + hip) / 2.0;
    let ground = lowest(scene, &rest, &joints, &bones.tail).unwrap_or_else(|| middle(2, 3).y);
    let origin = DVec3::new(mid.x, ground, mid.z);
    let back = turned(-built);
    let own = |q: DVec3| back * (q - origin);
    let (thick, end) = thickness(scene, &rest, &joints, &bones.tail);
    let mut beast = Beast {
        hips: own(of("hips")),
        spine: own(of("spine")),
        chest: own(of("chest")),
        neck: own(of("neck")),
        head: own(of("head")),
        legs: world_legs.map(|l| l.map(own)),
        blades: [own(of("shoulder_l")), own(of("shoulder_r"))],
        tail: bones.tail.iter().map(|j| own(w(j))).collect(),
        thick,
        end,
        lift: 0.0,
        soles: soles(scene, &rest, &joints, (&bones.legs, back)),
    };

    // Where it is now.
    let goes_on = bones.driven.iter().any(|j| {
        [TrackPath::Rotation, TrackPath::Translation]
            .iter()
            .any(|t| scene.tracks.contains_key(&(j.clone(), *t)))
    });
    if o.steps.iter().any(|s| s.kind == MoveKind::Lie) {
        // Tried on a copy: how far belly and folded legs would sink into the ground.
        for _ in 0..2 {
            let step = [Step {
                act: Act::Lie { seconds: 2.0 },
                face: None,
                look: None,
            }];
            let start = Start {
                at: DVec2::new(origin.x, origin.z),
                yaw: built,
                level: ground,
                feet: None,
                frames_per_second: 10.0,
                clock: 0.0,
            };
            let Some(tried) = gait::perform(&beast, &step, &start, None, MAX_FRAMES) else {
                break;
            };
            let mut copy = scene.clone();
            copy.tracks.clear();
            let moves = Moves {
                rest: &rest,
                built,
                leg: beast.tall(),
                driven: bones.driven.clone(),
                before: None,
                count: tried.frames.len(),
                turn: &|j, f| bones.turn(j, &tried.frames[f]),
                place: &|f| tried.frames[f].hips_at,
                shift: None,
            };
            record(&mut copy, cx, id, &moves, 0, &mut Changes::default())?;
            let end = Some(tried.frames.len() as f64 - 1.0);
            let ids = copy.nodes_in_order();
            let pose = Pose::evaluate_unconstrained(&copy, end, &ids);
            let Some(low) = lowest(&copy, &pose, &joints, &bones.tail) else {
                break;
            };
            // Soft as it is, it settles a little.
            let sinks = ground - low - 0.008 * beast.tall();
            beast.lift = (beast.lift + sinks).clamp(0.0, 0.2 * beast.tall());
        }
    }
    let names: Vec<&str> = scene.nodes_in_order();
    let now = poses(scene, cx, Some((from, from)), &names)?;
    let now = now.at(0).clone();
    let place = |j: &str| now.world[j].w_axis.truncate();
    let hips = &bones.driven[0];
    let turn = turn_of(&now.world[hips]) * turn_of(&rest.world[hips]).inverse();
    let d = turn * turned(built) * DVec3::Z;
    let facing = if d.x.hypot(d.z) > 0.1 {
        d.x.atan2(d.z)
    } else {
        built
    };
    let feet: [DVec3; 4] = std::array::from_fn(|k| place(&bones.legs[k][3]));
    let level = feet.iter().map(|f| f.y).fold(f64::INFINITY, f64::min)
        - beast.legs[0][3].y.min(beast.legs[2][3].y);
    let sum: DVec3 = feet.iter().sum::<DVec3>() / 4.0;
    let homes = beast.legs.iter().map(|l| l[3]).sum::<DVec3>() / 4.0;
    let sum = sum - turned(facing) * homes;
    let at = DVec3::new(sum.x, level, sum.z);

    let fps = frames_per_second(scene);
    let tall = beast.tall();
    let steps = match super::spot_ops::placed(scene, cx, o, from, (at, facing), tall)? {
        None => plan(cx, o, &beast, (at, facing), fps)?,
        Some((o, of)) => plan(cx, &o, &beast, (at, facing), fps)
            .map_err(|e| super::spot_ops::as_asked(e, &of))?,
    };
    let tree = floor(scene, cx, o, &joints)?;
    let below = |q: DVec2, near: f64| -> Option<f64> {
        let top = near + 0.8 * tall;
        let hit = tree.as_ref()?.trace(
            Vec3::new(q.x as f32, top as f32, q.y as f32),
            Vec3::NEG_Y,
            (tall * 6.0) as f32,
            false,
            |_| true,
        )?;
        Some(top - f64::from(hit.t))
    };
    let start = Start {
        at: DVec2::new(at.x, at.z),
        yaw: facing,
        level: at.y,
        feet: goes_on.then_some(feet),
        frames_per_second: fps,
        clock: from as f64 / fps,
    };
    let floor: Option<&Ground> = if tree.is_some() { Some(&below) } else { None };
    let Some(moved) = gait::perform(&beast, &steps, &start, floor, MAX_FRAMES) else {
        return Err(too_long(cx, id));
    };
    if moved.missed {
        ch.warnings.push(format!(
            "character.move '{id}': there is nothing of `on` under some of the steps; the feet keep their height there"
        ));
    }
    let shift = (o.in_place == Some(true)).then(|| {
        let way = moved.ways.iter().map(|n| *n - start.at);
        way.collect::<Vec<_>>()
    });
    let moves = Moves {
        rest: &rest,
        built,
        leg: tall,
        driven: bones.driven.clone(),
        before: goes_on.then_some(&now),
        count: moved.frames.len(),
        turn: &|j, f| bones.turn(j, &moved.frames[f]),
        place: &|f| moved.frames[f].hips_at,
        shift: shift.as_deref(),
    };
    record(scene, cx, id, &moves, from, ch)?;
    let list: Vec<String> = o
        .steps
        .iter()
        .zip(&moved.spans)
        .map(|(s, (a, b))| {
            let kind = format!("{:?}", s.kind).to_lowercase();
            format!("{kind} {}-{}", from + *a as i64, from + *b as i64)
        })
        .collect();
    let (at, yaw) = (moved.at, wrap(moved.yaw));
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

/// Every point of the skins on these joints, and the joint that holds it most.
fn skins(scene: &Scene, pose: &Pose, joints: &BTreeSet<String>, mut each: impl FnMut(DVec3, &str)) {
    for (id, n) in &scene.nodes {
        let Some(skin) = Pose::skin_of(scene, id) else {
            continue;
        };
        if n.mesh.is_none() || !skin.joints.iter().any(|j| joints.contains(j)) {
            continue;
        }
        let points = pose.skinned_positions(scene, id).unwrap_or_default();
        for (k, p) in points.iter().enumerate() {
            let (at, share) = (&skin.joint_indices[k], &skin.weights[k]);
            let most = (0..4).max_by(|a, b| share[*a].total_cmp(&share[*b]));
            let joint = at[most.unwrap_or(0)] as usize;
            each(*p, skin.joints.get(joint).map_or("", String::as_str));
        }
    }
}

/// The lowest point of what the joints carry, tails aside.
fn lowest(scene: &Scene, pose: &Pose, joints: &BTreeSet<String>, tail: &[String]) -> Option<f64> {
    let mut least = f64::INFINITY;
    skins(scene, pose, joints, |p, j| {
        if p.y < least && !tail.iter().any(|t| t == j) {
            least = p.y;
        }
    });
    least.is_finite().then_some(least)
}

/// What each paw is like; `back` turns the beast to look along +Z.
fn soles(
    scene: &Scene,
    rest: &Pose,
    joints: &BTreeSet<String>,
    (legs, back): (&[[String; 4]; 4], DQuat),
) -> [Sole; 4] {
    let mut low = [[f64::INFINITY; 11]; 4];
    let mut ahead = [0.0f64; 4];
    skins(scene, rest, joints, |p, j| {
        if let Some(k) = legs.iter().position(|l| l[3] == j) {
            let d = back * (p - rest.world[j].w_axis.truncate());
            ahead[k] = ahead[k].max(d.z);
            for (i, low) in low[k].iter_mut().enumerate() {
                let (sin, cos) = (i as f64 * gait::TILT).sin_cos();
                *low = low.min(d.y * cos - d.z * sin);
            }
        }
    });
    std::array::from_fn(|k| match low[k][0].is_finite() {
        true => Sole {
            ahead: ahead[k],
            higher: low[k].map(|l| low[k][0] - l),
        },
        false => Sole::default(),
    })
}

/// How far skin and hair stand off each bone of the tail, and how far they go on after the last.
fn thickness(
    scene: &Scene,
    rest: &Pose,
    joints: &BTreeSet<String>,
    tail: &[String],
) -> (Vec<f64>, f64) {
    let at: Vec<DVec3> = tail
        .iter()
        .map(|j| rest.world[j].w_axis.truncate())
        .collect();
    let mut far: Vec<Vec<f64>> = vec![Vec::new(); tail.len()];
    let mut end: f64 = 0.0;
    skins(scene, rest, joints, |p, j| {
        if let Some(k) = tail.iter().position(|t| t == j) {
            let (a, b) = if k + 1 < at.len() {
                (at[k], at[k + 1])
            } else {
                (at[k.saturating_sub(1)], at[k])
            };
            let way = (b - a).normalize_or(DVec3::NEG_Z);
            far[k].push((p - a).reject_from(way).length());
            if k + 1 == at.len() {
                end = end.max((p - at[k]).dot(way));
            }
        }
    });
    let most = |mut v: Vec<f64>| {
        // A few stray hairs do not count.
        v.sort_by(f64::total_cmp);
        v.get(v.len() * 9 / 10).copied().unwrap_or(0.0)
    };
    (far.into_iter().map(most).collect(), end)
}

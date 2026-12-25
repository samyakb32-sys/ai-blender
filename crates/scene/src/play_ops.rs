//! `character.play`: a recorded movement put on any character.
//!
//! Joints turn as far as those of the recording do, seen from outside; legs then reach for the
//! recorded footsteps, made larger or smaller with the length of the legs, so feet stay put.

use super::super::{require, AssetLoader, Changes, Ctx};
use super::move_ops::{find, go, now, skeleton, turn_of, Found, Rig, Skeleton, MAX_FRAMES};
use super::physics_ops::{frames_per_second, invalid, subtree};
use crate::eval::Pose;
use crate::model::{Kind, Scene, TICKS_PER_FRAME};
use crate::stride::{bend, turned, wrap, Posture};
use engine3d_protocol::{self as p, ErrorInfo};
use glam::{DQuat, DVec2, DVec3};
use std::collections::BTreeSet;

/// The recording: a scene of its own, or the one there is.
struct Source {
    scene: Scene,
    name: String,
    joints: BTreeSet<String>,
    /// For notes and errors.
    label: String,
    field: &'static str,
}

fn source(
    scene: &Scene,
    cx: &Ctx,
    o: &p::CharacterPlay,
    assets: &dyn AssetLoader,
    ch: &mut Changes,
) -> Result<Source, ErrorInfo> {
    let id = &o.character;
    if let Some(from) = &o.source {
        if o.path.is_some() || o.data_base64.is_some() {
            let m = "give one of path, data_base64 or source";
            return Err(invalid(cx, "source", id, m));
        }
        require(scene, cx, "source", from, Kind::Node)?;
        let below = subtree(scene, from);
        if below.contains(id) || subtree(scene, id).contains(from) {
            let m = format!("'{from}' is part of the character itself");
            return Err(invalid(cx, "source", from, m));
        }
        return Ok(Source {
            scene: scene.clone(),
            name: from.clone(),
            joints: super::move_ops::joints_of(scene, below),
            label: format!("'{from}'"),
            field: "source",
        });
    }
    let mut own = Scene {
        fps: scene.fps,
        ..Scene::default()
    };
    let bvh = o.path.is_none().then(|| "bvh".to_owned());
    let import = p::SceneImport {
        path: o.path.clone(),
        data_base64: o.data_base64.clone(),
        format: o.format.clone().or(bvh),
        prefix: None,
        parent: None,
        lights_and_cameras: None,
        sidecar: None,
        sidecar_path: None,
        scale: None,
        up: None,
    };
    let mut said = Changes::default();
    super::scene_import(&mut own, cx, &import, &mut said, assets)?;
    // The unit does not matter here: sizes are taken from the legs.
    let said = said.warnings.into_iter().filter(|w| w.contains(" frame"));
    ch.warnings.extend(said);
    let all = own.nodes.keys().cloned().collect();
    let joints = super::move_ops::joints_of(&own, all);
    let field = if o.path.is_some() {
        "path"
    } else {
        "data_base64"
    };
    Ok(Source {
        name: String::new(),
        joints,
        label: o.path.clone().unwrap_or_else(|| "the recording".to_owned()),
        scene: own,
        field,
    })
}

/// Where the joints that count are in one pose.
struct Points {
    legs: [[DVec3; 3]; 2],
    /// From the hips to the neck or so.
    trunk: DVec3,
}

impl Points {
    fn of(sk: &Skeleton, pose: &Pose) -> Points {
        let at = |j: &String| pose.world[j].w_axis.truncate();
        let legs = [0, 1].map(|k| [0, 1, 2].map(|i| at(&sk.legs[k][i])));
        let tops: Vec<DVec3> = match (&sk.arms, sk.neck.last()) {
            ([Some(a), Some(b)], _) => vec![at(&a[0]), at(&b[0])],
            (_, Some(h)) => vec![at(h)],
            _ => sk.spine.last().iter().map(|j| at(j)).collect(),
        };
        let low = legs[0][0].midpoint(legs[1][0]);
        let trunk = if tops.is_empty() {
            DVec3::Y
        } else {
            tops.iter().sum::<DVec3>() / tops.len() as f64 - low
        };
        Points { legs, trunk }
    }

    fn leg(&self) -> f64 {
        let long = |l: &[DVec3; 3]| l[0].distance(l[1]) + l[1].distance(l[2]);
        (long(&self.legs[0]) + long(&self.legs[1])) / 2.0
    }

    /// 1 standing straight with the legs side by side, less otherwise.
    fn upright(&self) -> f64 {
        let leg = self.leg().max(1e-12);
        let down = |l: &[DVec3; 3]| (l[0].y - l[2].y) / leg;
        let flat = self.across().length() / leg;
        let stand = down(&self.legs[0]).min(down(&self.legs[1]));
        let stand = stand.min(self.trunk.normalize_or(DVec3::Y).y);
        if flat < 0.02 {
            stand - 1.0
        } else {
            stand
        }
    }

    fn across(&self) -> DVec3 {
        let d = self.legs[0][0] - self.legs[1][0];
        DVec3::new(d.x, 0.0, d.z)
    }
}

fn heading(q: DQuat) -> Option<f64> {
    let d = q * DVec3::Z;
    (DVec2::new(d.x, d.z).length() > 0.2).then(|| d.x.atan2(d.z))
}

/// One moment of the recording in the size of the character: from the first footprints,
/// looking along +Z there. Turns are from the pose the character was built in.
#[derive(Clone)]
struct Moment {
    /// Between the tops of the legs.
    middle: DVec3,
    ankles: [DVec3; 2],
    /// Where the knees point.
    knees: [DVec3; 2],
    /// Hips, chest, head, feet, and the two halves of both arms.
    turns: [DQuat; 9],
    toes: [f64; 2],
}

/// How the end of one round goes over into the next.
#[derive(Clone)]
struct Seam {
    middle: DVec3,
    ankles: [DVec3; 2],
    knees: [DVec3; 2],
    turns: [DQuat; 9],
    toes: [f64; 2],
}

impl Moment {
    fn placed(&self, yaw: f64, at: DVec3) -> Moment {
        let q = turned(yaw);
        Moment {
            middle: at + q * self.middle,
            ankles: self.ankles.map(|a| at + q * a),
            knees: self.knees.map(|k| q * k),
            turns: self.turns.map(|t| q * t),
            toes: self.toes,
        }
    }

    fn seam(&self, next: &Moment) -> Seam {
        Seam {
            middle: self.middle - next.middle,
            ankles: [0, 1].map(|k| self.ankles[k] - next.ankles[k]),
            knees: [0, 1].map(|k| self.knees[k] - next.knees[k]),
            turns: std::array::from_fn(|k| self.turns[k] * next.turns[k].inverse()),
            toes: [0, 1].map(|k| self.toes[k] - next.toes[k]),
        }
    }

    fn eased(&self, s: &Seam, share: f64) -> Moment {
        Moment {
            middle: self.middle + s.middle * share,
            ankles: [0, 1].map(|k| self.ankles[k] + s.ankles[k] * share),
            knees: [0, 1].map(|k| self.knees[k] + s.knees[k] * share),
            turns: std::array::from_fn(|k| {
                DQuat::IDENTITY.slerp(s.turns[k], share) * self.turns[k]
            }),
            toes: [0, 1].map(|k| self.toes[k] + s.toes[k] * share),
        }
    }
}

/// Reads the recording for this character.
fn moments(sk: &Skeleton, from: &Pose, poses: &[Pose], found: &Found) -> Vec<Moment> {
    let body = &found.body;
    let base = Points::of(sk, from);
    let across = base.across();
    let ahead = across.cross(DVec3::Y).normalize_or(DVec3::Z);
    let built = ahead.x.atan2(ahead.z);
    let (home, back) = (turned(built), turned(-built));
    let size = body.leg() / base.leg();

    // From the way a bone of the character was built to the way the recorded one points.
    let spot = |j: &String| from.world[j].w_axis.truncate();
    let onto = |own: DVec3, a: DVec3, b: DVec3| {
        let (own, to) = (
            own.normalize_or(DVec3::NEG_Y),
            (back * (b - a)).normalize_or(DVec3::NEG_Y),
        );
        DQuat::from_rotation_arc(own, to)
    };
    let arms: [Option<[DQuat; 2]>; 2] = [0, 1].map(|k| {
        let (l, a) = (body.arms[k].as_ref()?, sk.arms[k].as_ref()?);
        Some([
            onto(l.middle - l.top, spot(&a[0]), spot(&a[1])),
            onto(l.end - l.middle, spot(&a[1]), spot(&a[2])),
        ])
    });

    let turn = |pose: &Pose, j: &String| {
        turn_of(&pose.world[j]) * turn_of(&from.world[j]).inverse() * home
    };
    let points: Vec<Points> = poses.iter().map(|q| Points::of(sk, q)).collect();
    // The ground: about the lowest the ankles come.
    let mut lows: Vec<f64> = points
        .iter()
        .map(|q| q.legs[0][2].y.min(q.legs[1][2].y))
        .collect();
    lows.sort_by(f64::total_cmp);
    let low = lows[lows.len() / 50];
    let high = body.legs[0].end.y.min(body.legs[1].end.y);
    let first = points[0].legs[0][2].midpoint(points[0].legs[1][2]);
    let start = DVec3::new(first.x, low, first.z);
    let yaw = heading(turn(&poses[0], &sk.hips)).unwrap_or(built);
    let turn_back = turned(-yaw);
    let own = |q: DVec3| turn_back * (q - start) * size + DVec3::Y * high;

    let chest = sk.spine.last().unwrap_or(&sk.hips);
    let read = |(pose, at): (&Pose, &Points)| {
        let turn = |j: &String| turn_back * turn(pose, j);
        let hips = turn(&sk.hips);
        let chest = turn(chest);
        let head = sk.neck.last().map_or(chest, turn);
        let feet = [0, 1].map(|k| turn(&sk.legs[k][2]));
        let arm = |k: usize| -> [DQuat; 2] {
            match (&arms[k], &sk.arms[k]) {
                (Some(on), Some(a)) => [turn(&a[0]) * on[0], turn(&a[1]) * on[1]],
                // No arm in the recording: it hangs.
                _ => body.arms[k].as_ref().map_or([chest; 2], |l| {
                    [l.middle - l.top, l.end - l.middle].map(|d| {
                        chest * DQuat::from_rotation_arc(d.normalize_or(DVec3::NEG_Y), DVec3::NEG_Y)
                    })
                }),
            }
        };
        let (l, r) = (arm(0), arm(1));
        Moment {
            middle: own(at.legs[0][0].midpoint(at.legs[1][0])),
            ankles: [0, 1].map(|k| own(at.legs[k][2])),
            knees: [0, 1].map(|k| {
                let [a, b, c] = at.legs[k];
                let along = (c - a).normalize_or(DVec3::NEG_Y);
                let out = (b - a) - along * along.dot(b - a);
                // Nearly straight, the thigh tells where the knee points.
                turn_back * out * size + turn(&sk.legs[k][0]) * DVec3::Z * 0.04 * body.leg()
            }),
            turns: [hips, chest, head, feet[0], feet[1], l[0], l[1], r[0], r[1]],
            toes: [0, 1].map(|k| {
                let Some(t) = &sk.toes[k] else { return 0.0 };
                let q = feet[k].inverse() * turn(t);
                wrap(-2.0 * q.x.atan2(q.w)).clamp(-0.6, 1.2)
            }),
        }
    };
    poses.iter().zip(&points).map(read).collect()
}

fn posture(m: &Moment, found: &Found) -> Posture {
    let body = &found.body;
    let [hips, chest, head, fl, fr, lu, ll, ru, rl] = m.turns;
    let tops = body.legs[0].top.midpoint(body.legs[1].top);
    let hips_at = m.middle - hips * (tops - body.hips);
    let legs = [0, 1].map(|k| {
        let limb = &body.legs[k];
        bend(
            limb,
            hips_at + hips * (limb.top - body.hips),
            m.ankles[k],
            m.knees[k],
        )
    });
    Posture {
        hips_at,
        hips,
        chest,
        head,
        legs,
        feet: [fl, fr],
        toes: m.toes,
        arms: [[lu, ll], [ru, rl]],
        ankles: m.ankles,
    }
}

pub fn character_play(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterPlay,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    let id = &o.character;
    require(scene, cx, "character", id, Kind::Node)?;
    let from = o.from.unwrap_or(0);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(cx, "from", id, "must be within a million frames"));
    }
    let speed = o.speed.unwrap_or(1.0);
    if !(0.05..=20.0).contains(&speed) {
        let m = format!("speed must be 0.05 to 20 times that of the recording, got {speed}");
        return Err(invalid(cx, "speed", id, m));
    }
    let times = o.times.unwrap_or(1);
    if !(1..=1000).contains(&times) {
        return Err(invalid(cx, "times", id, "times must be 1 to 1000"));
    }
    let found = find(scene, cx, id, o.joints.as_ref())?;

    let src = source(scene, cx, o, assets, ch)?;
    let all: Vec<&str> = src.scene.nodes_in_order();
    let rest = Pose::evaluate_unconstrained(&src.scene, None, &all);
    let rig = Rig {
        scene: &src.scene,
        name: &src.name,
        joints: src.joints.clone(),
        rest: &rest,
    };
    let sk = skeleton(
        cx,
        &src.label,
        (src.field, "source_joints"),
        o.source_joints.as_ref(),
        &rig,
    )?;

    // What part of it, in frames of the scene.
    let within = |(n, _): &&(String, p::TrackPath)| {
        rig.joints.contains(n)
            || src.field != "source"
            || subtree(&src.scene, &src.name).contains(n)
    };
    let keys = src.scene.tracks.iter().filter(|(k, _)| within(k));
    let ends = keys.filter_map(|(_, t)| Some((t.keys.first()?.0, t.keys.last()?.0)));
    let ends = ends.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
    let Some((a, b)) = ends.map(|(a, b)| (a as f64, b as f64)) else {
        let m = format!("{} does not move: it has no keyframes", src.label);
        return Err(invalid(cx, src.field, id, m));
    };
    let ticks = TICKS_PER_FRAME as f64;
    let fps = frames_per_second(scene);
    let (mut a, mut b) = (a / ticks, b / ticks);
    if let Some([c, d]) = o.clip {
        let long = (b - a) / fps;
        if !(c >= 0.0 && d > c && c < long) {
            let m = format!("clip must be [from, to] in seconds within the {long:.2} s of the recording, got [{c}, {d}]");
            return Err(invalid(cx, "clip", id, m));
        }
        (a, b) = (a + c * fps, b.min(a + d * fps));
    }
    // Frame times are often written short: 0.033333.
    let count = ((b - a) / speed + 0.05).floor() + 1.0;
    let round = (count - 1.0).max(1.0);
    if round * f64::from(times) + 1.0 > MAX_FRAMES as f64 {
        let m = format!(
            "that is {:.0} frames; at most {MAX_FRAMES}",
            round * f64::from(times)
        );
        return Err(invalid(cx, if times > 1 { "times" } else { "clip" }, id, m)
            .with_hint("Take a part of it with clip:[from, to] in seconds."));
    }
    let count = count as usize;
    let ids: Vec<&str> = {
        let mut ids: BTreeSet<&str> = [&sk.hips].into_iter().map(String::as_str).collect();
        ids.extend(sk.spine.iter().chain(&sk.neck).map(String::as_str));
        ids.extend(
            sk.legs
                .iter()
                .flatten()
                .chain(sk.toes.iter().flatten())
                .map(String::as_str),
        );
        ids.extend(sk.arms.iter().flatten().flatten().map(String::as_str));
        ids.into_iter().collect()
    };
    let mut poses = Vec::with_capacity(count);
    for k in 0..count {
        let pose = Pose::try_evaluate_nodes(&src.scene, Some(a + k as f64 * speed), &ids);
        poses.push(pose.map_err(|mut e| {
            e.path = Some(format!("/ops/{}/{}", cx.index, src.field));
            e.op_index = Some(cx.index);
            e
        })?);
    }

    // The pose turns are measured from: as built, or the moment it stands most upright.
    let good = Points::of(&sk, &rest).upright();
    let from_pose = if good > 0.9 {
        &rest
    } else {
        let up = |q: &&Pose| Points::of(&sk, q).upright();
        let best = poses.iter().max_by(|a, b| up(a).total_cmp(&up(b)));
        best.filter(|q| up(q) > good).unwrap_or(&rest)
    };
    let base = Points::of(&sk, from_pose);
    if base.upright() < 0.5 || !(1e-9..1e9).contains(&base.leg()) {
        let m = format!(
            "{} never stands upright along +Y with its legs side by side ({} > {} > {})",
            src.label, sk.legs[0][0], sk.legs[0][1], sk.legs[0][2]
        );
        return Err(invalid(cx, src.field, id, m).with_hint(
            "If these are not its legs, name them in source_joints. A clip without any standing cannot be read.",
        ));
    }
    let one = moments(&sk, from_pose, &poses, &found);

    let begin = now(scene, cx, id, &found, from)?;
    let ease = (0.25 * fps).round().max(1.0);
    let (mut yaw, mut at) = (begin.facing, begin.at);
    let mut out: Vec<Moment> = one.iter().map(|m| m.placed(yaw, at)).collect();
    let turns_by = {
        let yaws = [&one[0], &one[one.len() - 1]].map(|m| heading(m.turns[0]).unwrap_or(0.0));
        let by = wrap(yaws[1] - yaws[0]);
        // A walk straight ahead ends with its hips a little askew.
        if by.abs() < 0.35 {
            0.0
        } else {
            by
        }
    };
    for _ in 1..times {
        let last = out[out.len() - 1].clone();
        yaw += turns_by;
        let to = last.middle - turned(yaw) * one[0].middle;
        at = DVec3::new(to.x, begin.at.y, to.z);
        let seam = last.seam(&one[0].placed(yaw, at));
        for (k, m) in one.iter().enumerate().skip(1) {
            let share = 1.0 - (k as f64 / ease).min(1.0);
            let share = share * share * (3.0 - 2.0 * share);
            out.push(m.placed(yaw, at).eased(&seam, share));
        }
    }
    let frames: Vec<Posture> = out.iter().map(|m| posture(m, &found)).collect();
    let shift = (o.in_place == Some(true)).then(|| {
        // The way it goes, without the sway of each step.
        let wide = (0.5 * fps).round() as usize;
        (0..out.len())
            .map(|k| {
                let r = wide.min(k).min(out.len() - 1 - k);
                let some = &out[k - r..=k + r];
                let sum: DVec3 = some.iter().map(|m| m.middle).sum();
                let q = sum / some.len() as f64 - out[0].middle;
                DVec2::new(q.x, q.z)
            })
            .collect::<Vec<_>>()
    });
    go(
        scene,
        cx,
        id,
        &found,
        &begin,
        from,
        &frames,
        shift.as_deref(),
        ch,
    )?;

    let last = &out[out.len() - 1];
    let end = last.ankles[0].midpoint(last.ankles[1]);
    let look = heading(last.turns[0]).unwrap_or(yaw);
    if sk.arms.iter().all(Option::is_none) {
        ch.warnings.push(format!(
            "character.play '{id}': {} has no arms; those of the character hang down",
            src.label
        ));
    }
    ch.notes.push(format!(
        "character.play '{id}': frames {from}-{}, {:.1} s of {}{}; ends at [{:.2}, {:.2}, {:.2}], looking along [{:.2}, 0, {:.2}]",
        from + out.len() as i64 - 1,
        (b - a) / fps,
        src.label,
        if times > 1 { format!(", {times} times") } else { String::new() },
        end.x,
        begin.at.y,
        end.z,
        look.sin(),
        look.cos()
    ));
    Ok(())
}

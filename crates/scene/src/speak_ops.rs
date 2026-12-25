//! `character.speak`: words and recordings become moving lips, blinks, brows and nods.

use super::super::{require, AssetLoader, Changes, Ctx};
use super::move_ops::{find, joints_of};
use super::physics_ops::{frames_per_second, invalid, subtree};
use crate::eval::{sample, Pose};
use crate::model::{Kind, Scene, Track, TICKS_PER_FRAME};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, Interpolation, TrackPath};
use engine3d_sound::{file, speech};
use glam::{DQuat, DVec3};
use std::sync::Arc;

/// What a shape of a face is good for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    Open,
    Round,
    Press,
    Wide,
    Blink,
    Brows,
}

/// Names of shapes, those of `character.create` first, then as other programs call them (Apple's
/// ARKit, Oculus, VRM, and the letters of cartoon mouths). The first row a mesh has is used.
const NAMES: [(Does, &[&[&str]]); 6] = [
    (
        Does::Open,
        &[
            &["open"],
            &["jawopen"],
            &["visemeaa"],
            &["mouthopen"],
            &["vrcvaa"],
            &["aa"],
            &["a"],
        ],
    ),
    (
        Does::Round,
        &[
            &["oo"],
            &["mouthpucker"],
            &["visemeu"],
            &["visemeou"],
            &["vrcvou"],
            &["ou"],
            &["u"],
        ],
    ),
    (
        Does::Press,
        &[
            &["press"],
            &[
                "mouthpressleft",
                "mouthpressright",
                "mouthpressl",
                "mouthpressr",
            ],
            &["visemepp"],
            &["vrcvpp"],
        ],
    ),
    (
        Does::Wide,
        &[
            &["smile"],
            &[
                "mouthsmileleft",
                "mouthsmileright",
                "mouthsmilel",
                "mouthsmiler",
            ],
            &["visemei"],
            &["visemeih"],
            &["vrcvih"],
            &["ih"],
            &["i"],
        ],
    ),
    (
        Does::Blink,
        &[
            &["blinkl", "blinkr"],
            &["eyeblinkleft", "eyeblinkright", "eyeblinkl", "eyeblinkr"],
            &["blink"],
            &["eyesclosed"],
        ],
    ),
    (
        Does::Brows,
        &[
            &["browsup"],
            &["browinnerup"],
            &["browsraised"],
            &["surprised"],
        ],
    ),
];

fn plain(name: &str) -> String {
    let name = name.rsplit(['.', ':']).next().unwrap_or(name);
    let own = name.chars().filter(char::is_ascii_alphanumeric);
    own.map(|c| c.to_ascii_lowercase()).collect()
}

/// (node, shape, what it does) of all meshes below a node.
fn shapes(scene: &Scene, below: &[String]) -> Vec<(String, String, Does)> {
    let mut out = Vec::new();
    for id in below {
        let mesh = scene.nodes[id].mesh.as_ref();
        let Some(all) = mesh.and_then(|m| scene.meshes[m].shapes.clone()) else {
            continue;
        };
        for (does, rows) in NAMES {
            let has = |row: &&&[&str]| all.keys().any(|k| row.contains(&plain(k).as_str()));
            if let Some(row) = rows.iter().find(has) {
                let own = all.keys().filter(|k| row.contains(&plain(k).as_str()));
                out.extend(own.map(|k| (id.clone(), k.clone(), does)));
            }
        }
    }
    out
}

/// A joint and the way it turns: `down` tips it forward, in the frame of its parent.
struct Turns {
    joint: String,
    left: DVec3,
    up: DVec3,
    ahead: DVec3,
}

fn turns(scene: &Scene, rest: &Pose, joint: &str, ahead: DVec3) -> Turns {
    let parent = scene.nodes[joint].parent.as_ref();
    let world = parent.map_or(DQuat::IDENTITY, |p| {
        super::move_ops::turn_of(&rest.world[p])
    });
    let back = world.inverse();
    Turns {
        joint: joint.to_owned(),
        left: back * DVec3::Y.cross(ahead),
        up: back * DVec3::Y,
        ahead: back * ahead,
    }
}

/// New values for some frames; the keys before and after stay, and so does what they were
/// between: one frame on either side is written out.
fn lay(
    old: Option<&Track>,
    rest: &[f64],
    from: i64,
    values: &[Vec<f64>],
    way: Interpolation,
    near: f64,
) -> Track {
    let tick = |f: i64| f * TICKS_PER_FRAME;
    let was = |f: i64| old.map_or_else(|| rest.to_vec(), |t| sample(t, tick(f) as f64));
    let (first, last) = (from - 1, from + values.len() as i64);
    let mut keys: Vec<(i64, Vec<f64>)> = Vec::new();
    // Where the old keys lead to and from it, frame by frame if they did so in another way.
    let other = old.filter(|t| t.interpolation != way && t.keys.len() > 1);
    let own = |keep: &dyn Fn(i64) -> bool| -> Vec<(i64, Vec<f64>)> {
        let Some(t) = old else { return Vec::new() };
        match other {
            None => t.keys.iter().filter(|k| keep(k.0)).cloned().collect(),
            Some(t) => {
                let lo = t.keys[0].0.div_euclid(TICKS_PER_FRAME);
                let hi = t.keys[t.keys.len() - 1].0.div_euclid(TICKS_PER_FRAME) + 1;
                let all = (lo..=hi).filter(|f| keep(tick(*f)));
                all.map(|f| (tick(f), was(f))).collect()
            }
        }
    };
    keys.extend(own(&|t| t < tick(first)));
    keys.push((tick(first), was(first)));
    // Only the frames a straight line between their neighbours does not reach.
    let mut kept = 0;
    let off = |a: &[f64], b: &[f64], u: f64, v: &[f64]| {
        (0..v.len()).any(|k| (a[k] + (b[k] - a[k]) * u - v[k]).abs() > near)
    };
    for k in 0..values.len() {
        let end = k + 1 == values.len();
        let long = k + 1 - kept;
        let bent = end
            || long > 30
            || (kept + 1..=k).any(|m| {
                let u = (m - kept) as f64 / long as f64;
                off(&values[kept], &values[k + 1], u, &values[m])
            });
        if k == 0 || bent {
            keys.push((tick(from + k as i64), values[k].clone()));
            kept = k;
        }
    }
    keys.push((tick(last), was(last)));
    keys.extend(own(&|t| t > tick(last)));
    if way == Interpolation::Slerp {
        // Never the long way round.
        for k in 1..keys.len() {
            let dot: f64 = keys[k - 1]
                .1
                .iter()
                .zip(&keys[k].1)
                .map(|(a, b)| a * b)
                .sum();
            if dot < 0.0 {
                keys[k].1.iter_mut().for_each(|v| *v = -*v);
            }
        }
    }
    Track {
        interpolation: way,
        keys,
    }
}

/// The same dice for the same words.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// 1 at the middle, 0 from `wide` away.
fn bump(x: f64, wide: f64) -> f64 {
    let t = (1.0 - (x / wide).abs()).max(0.0);
    t * t * (3.0 - 2.0 * t)
}

/// 0 at both ends of a stretch, 1 in it.
fn within(x: f64, from: f64, to: f64, soft: f64) -> f64 {
    let up = |v: f64| {
        let t = v.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    up((x - from) / soft) * up((to - x) / soft)
}

#[allow(clippy::too_many_lines)]
pub fn character_speak(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterSpeak,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    let id = &o.character;
    require(scene, cx, "character", id, Kind::Node)?;
    let from = o.from.unwrap_or(0);
    if from.unsigned_abs() > 1_000_000 {
        return Err(invalid(cx, "from", id, "must be within a million frames"));
    }
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m);
    if let Some(s) = o.seconds.filter(|s| !(0.1..=speech::LONGEST).contains(s)) {
        let m = format!("seconds must be 0.1 to {}, got {s}", speech::LONGEST);
        return Err(bad("seconds", m));
    }
    if let Some(s) = o.strength.filter(|s| !(0.0..=2.0).contains(s)) {
        return Err(bad("strength", format!("strength must be 0 to 2, got {s}")));
    }
    if o.text.is_none() && o.path.is_none() {
        let m = "nothing to say: give text, path or both".to_owned();
        return Err(bad("", m).with_hint(
            "{\"op\":\"character.speak\",\"character\":\"mia\",\"text\":\"Hello there!\"}",
        ));
    }
    if o.seconds.is_some() && o.path.is_some() {
        let m = "the recording says how long it takes; leave out seconds".to_owned();
        return Err(bad("seconds", m));
    }

    // What is said.
    let heard = match &o.path {
        None => None,
        Some(path) => {
            let bytes = assets.load(path).map_err(|mut e| {
                e.path = Some(format!("/ops/{}/path", cx.index));
                e.op_index = Some(cx.index);
                e
            })?;
            let [l, r] = file::read(&bytes).map_err(|m| bad("path", format!("{path}: {m}")))?;
            let long = l.len() as f64 / engine3d_sound::RATE as f64;
            if long > speech::LONGEST {
                let m = format!(
                    "{path} is {long:.0} s long; at most {} s are spoken at a time",
                    speech::LONGEST
                );
                return Err(bad("path", m).with_hint("Cut it into sentences."));
            }
            let one: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5).collect();
            let heard = speech::listen(&one);
            if !heard.iter().any(|h| h.loud > 0.3) {
                return Err(bad("path", format!("{path}: nobody is heard in it")));
            }
            Some(heard)
        }
    };
    let words = speech::read(o.text.as_deref().unwrap_or_default());
    if o.text.is_some() && words.is_empty() {
        let m = "none of the words can be read".to_owned();
        return Err(bad("text", m).with_hint(
            "Texts in Latin letters and in Devanagari are read. For another language write it as it sounds (\"konnichiwa\"), or give only the recording as path.",
        ));
    }
    if !words.unread.is_empty() {
        let list: Vec<&str> = words.unread.iter().take(8).map(String::as_str).collect();
        ch.warnings.push(format!(
            "character.speak '{id}': left out {}: only Latin letters and Devanagari are read",
            list.join(", ")
        ));
    }
    let said = match &heard {
        Some(h) => words.aligned(h),
        None => {
            let long = o.seconds.unwrap_or_else(|| words.seconds());
            if long > speech::LONGEST {
                let m = format!("takes {long:.0} s; at most {} s at a time", speech::LONGEST);
                return Err(bad("text", m).with_hint("Say it in several calls."));
            }
            words.paced(o.seconds)
        }
    };
    let alone = heard.as_ref().map(|h| speech::lips_heard(h));
    let long = match &heard {
        Some(h) => h.len() as f64 / speech::EARS,
        None => said.last().map_or(0.0, |s| s.to),
    };
    let fps = frames_per_second(scene);
    // The lips close again after the last sound.
    let frames = ((long + 0.15) * fps).ceil() as usize + 1;
    let lips = |t: f64| {
        let k = (t * speech::EARS) as usize;
        let by_ear = alone
            .as_ref()
            .map(|a| a.get(k).copied().unwrap_or_default());
        let mut l = match (&by_ear, said.is_empty()) {
            (Some(l), true) => *l,
            (_, _) => speech::lips(&said, t),
        };
        if let (Some(h), false) = (&heard, said.is_empty()) {
            // Louder is wider.
            let loud = h.get(k).map_or(0.0, |h| h.loud);
            l.open *= 0.55 + 0.6 * loud;
        }
        l
    };

    // What there is to move.
    let below = subtree(scene, id);
    let shapes = shapes(scene, &below);
    let has = |d: Does| shapes.iter().any(|s| s.2 == d);
    let all = scene.nodes_in_order();
    let rest = Pose::evaluate_unconstrained(scene, None, &all);
    let joints = joints_of(scene, below.clone());
    let own = |n: &str| joints.get(&format!("{id}_{n}")).cloned();
    let ending = |n: &str| joints.iter().find(|j| plain(j).ends_with(n)).cloned();
    let person = (!super::beast_ops::is_one(scene, id))
        .then(|| find(scene, cx, id, None).ok())
        .flatten();
    let ahead = match &person {
        Some(f) => f.ahead,
        None => super::move_ops::turn_of(&rest.world[id]) * DVec3::Z,
    };
    let head = match &person {
        Some(f) => f.sk.neck.last().cloned(),
        None => own("head").or_else(|| ending("head")),
    };
    let jaw = (!has(Does::Open)).then(|| own("jaw").or_else(|| ending("jaw")));
    let jaw = jaw.flatten();
    if !has(Does::Open) && jaw.is_none() {
        let m =
            format!("the face of '{id}' cannot open its mouth: no shape and no jaw joint found");
        return Err(invalid(cx, "character", id, &m).with_hint(
            "Faces need shapes called open, oo, press, smile (or jawOpen, mouthPucker ..., or visemes); mesh.shapes makes them. People of character.create and animals of animal.create have what it takes.",
        ));
    }
    let strength = o.strength.unwrap_or(1.0);
    let lively = if o.still.unwrap_or(false) { 0.0 } else { 1.0 };
    let seed = o.seed.unwrap_or_else(|| {
        let name = format!("{id} {from} {}", o.text.as_deref().unwrap_or("-"));
        name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    });
    let mut dice = Dice(seed);

    // When the voice is raised: on stressed words, or where a recording is loudest.
    let mut beats = speech::beats(&said);
    if let (true, Some(h)) = (said.is_empty(), &heard) {
        let mut last = -1.0;
        for k in 10..h.len().saturating_sub(10) {
            let t = k as f64 / speech::EARS;
            let top = h[k - 10..=k + 10].iter().all(|o| o.loud <= h[k].loud);
            if top && h[k].loud > 0.8 && t - last > 0.35 {
                beats.push(t);
                last = t;
            }
        }
    }
    let mut nods: Vec<(f64, f64)> = Vec::new();
    for t in &beats {
        if nods.last().is_none_or(|n| t - n.0 > 0.4) && dice.next() < 0.75 {
            nods.push((*t, 0.35 + 0.65 * dice.next()));
        }
    }
    let mut blinks: Vec<f64> = Vec::new();
    let mut t = 0.4 + 1.6 * dice.next();
    while t < long {
        blinks.push(t);
        t += 1.8 + 3.2 * dice.next();
    }
    let spans = words.spans(&said);
    // Brows go up in questions and exclamations, and now and then on a word that matters.
    let mut brows: Vec<(f64, f64, f64)> = Vec::new();
    for (k, s) in spans.iter().enumerate() {
        let ends = spans.get(k + 1).is_none_or(|n| n.1 - s.2 > 0.15);
        match s.3 {
            Some('?') if ends => brows.push((s.1 - 0.35, s.2 + 0.2, 0.55)),
            Some('!') if ends => brows.push((s.1 - 0.1, s.2 + 0.15, 0.4)),
            _ => {}
        }
    }
    for n in nods.iter().filter(|n| n.1 > 0.85) {
        brows.push((n.0 - 0.2, n.0 + 0.3, 0.3));
    }
    let wander: Vec<f64> = (0..6)
        .map(|_| dice.next() * std::f64::consts::TAU)
        .collect();

    let time = |k: usize| k as f64 / fps;
    let moments: Vec<speech::Lips> = (0..frames).map(|k| lips(time(k))).collect();
    for (node, shape, does) in &shapes {
        let key = (node.clone(), shape.clone());
        let old = scene.shape_tracks.get(&key).cloned();
        let weight = scene.nodes[node].shapes.get(shape).copied().unwrap_or(0.0);
        let value = |k: usize| {
            let t = time(k);
            let tick = (from + k as i64) * TICKS_PER_FRAME;
            let was = old.as_ref().map_or(weight, |t| sample(t, tick as f64)[0]);
            let l = &moments[k];
            let new = match does {
                Does::Open => was.max(l.open * 0.62 * strength),
                Does::Round => was.max(l.round * 0.8 * strength),
                Does::Press => was.max(l.press * 0.42 * strength.min(1.0)),
                // A smile gives way to round lips, and stays under all else.
                Does::Wide => was * (1.0 - 0.6 * l.round) + l.wide * 0.3 * strength,
                Does::Blink => {
                    let shut = blinks.iter().map(|b| {
                        // Shut faster than opened.
                        let x = t - b;
                        bump(x, if x < 0.0 { 0.1 } else { 0.17 })
                    });
                    was.max(shut.fold(0.0, f64::max) * lively)
                }
                Does::Brows => {
                    let up = brows.iter().map(|b| b.2 * within(t, b.0, b.1, 0.18));
                    was + up.fold(0.0, f64::max) * lively * strength.min(1.0)
                }
            };
            vec![new.clamp(0.0, was.max(1.0))]
        };
        let values: Vec<Vec<f64>> = (0..frames).map(value).collect();
        let still = |v: &Vec<f64>| old.is_none() && (v[0] - weight).abs() < 1e-3;
        if values.iter().all(still) {
            continue;
        }
        let track = lay(
            old.as_deref(),
            &[weight],
            from,
            &values,
            Interpolation::Linear,
            0.008,
        );
        scene.shape_tracks.insert(key, Arc::new(track));
        ch.update(node);
    }

    // The head, and the jaw of those who have one.
    let nodding = lively * strength.min(1.0);
    let head = head.filter(|_| nodding > 0.0);
    let axes = |j: &Option<String>| j.as_ref().map(|j| turns(scene, &rest, j, ahead));
    let (head, jaw) = (axes(&head), axes(&jaw));
    let mut turn = |w: &Turns, by: &dyn Fn(usize) -> DQuat| {
        let key = (w.joint.clone(), TrackPath::Rotation);
        let old = scene.tracks.get(&key).cloned();
        let own = scene.nodes[&w.joint].local.rotation;
        let value = |k: usize| {
            let tick = (from + k as i64) * TICKS_PER_FRAME;
            let was = old
                .as_ref()
                .map_or_else(|| own.to_vec(), |t| sample(t, tick as f64));
            let new = by(k) * DQuat::from_slice(&was).normalize();
            new.normalize().to_array().to_vec()
        };
        let values: Vec<Vec<f64>> = (0..frames).map(value).collect();
        let track = lay(
            old.as_deref(),
            &own,
            from,
            &values,
            Interpolation::Slerp,
            4e-4,
        );
        scene.tracks.insert(key, Arc::new(track));
        ch.update(&w.joint);
    };
    if let Some(w) = &head {
        let by = |k: usize| {
            let t = time(k);
            let on = within(t, 0.0, long + 0.1, 0.4) * nodding;
            let slow = |k: usize, hz: f64| (t * hz * std::f64::consts::TAU + wander[k]).sin();
            let nod: f64 = nods.iter().map(|n| n.1 * bump(t - n.0 - 0.04, 0.24)).sum();
            let tip = (4.2 * nod.min(1.2) + 0.9 * slow(0, 0.31) - 0.8) * on;
            let look = (2.0 * slow(1, 0.17) + 1.3 * slow(2, 0.41)) * on;
            let lean = (1.3 * slow(3, 0.13) + 0.7 * slow(4, 0.37)) * on;
            DQuat::from_axis_angle(w.up, look.to_radians())
                * DQuat::from_axis_angle(w.left, tip.to_radians())
                * DQuat::from_axis_angle(w.ahead, lean.to_radians())
        };
        turn(w, &by);
    }
    if let Some(w) = &jaw {
        let by = |k: usize| {
            let l = &moments[k];
            let open = (l.open * 26.0 + l.wide * 4.0) * strength;
            DQuat::from_axis_angle(w.left, open.to_radians())
        };
        turn(w, &by);
    }

    // What the caller needs next: where each word is, and how to hear it in a film.
    let at = |t: f64| from + (t * fps).round() as i64;
    let mut list: Vec<String> = spans
        .iter()
        .take(60)
        .map(|s| format!("{} {}", s.0, at(s.1)))
        .collect();
    if spans.len() > list.len() {
        list.push("...".into());
    }
    let words = if list.is_empty() {
        String::new()
    } else {
        format!("; words begin at frames: {}", list.join(", "))
    };
    let text = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let hear = match (&o.path, &o.text) {
        (Some(path), _) => format!(
            "{{\"file\":{},\"frame\":{from},\"node\":\"{id}\"}}",
            text(path)
        ),
        (None, Some(t)) => {
            let long = o
                .seconds
                .map_or(String::new(), |s| format!(",\"seconds\":{s}"));
            let voice = "man|woman|child|deep|robot";
            format!(
                "{{\"say\":{},\"voice\":\"{voice}\",\"frame\":{from}{long},\"node\":\"{id}\"}}",
                text(t)
            )
        }
        _ => String::new(),
    };
    ch.notes.push(format!(
        "character.speak '{id}': frames {from}-{}, {long:.1} s{words}; to hear it, in a film's sound: {hear}",
        at(long)
    ));
    Ok(())
}

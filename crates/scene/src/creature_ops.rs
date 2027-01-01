//! `creature.create`: a creature of one's own, with skeleton, skin and materials.

use super::super::{Changes, Ctx};
use super::person_ops::{color, place, seed, within, Made};
use crate::model::Scene;
use engine3d_people::animal::creature::{creature, Eye, Limb, Plumage, Spec, Start};
use engine3d_people::look::Cover;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::DVec3;

/// More joints than this in limbs of one's own are too many for one skin.
const MOST_JOINTS: usize = 150;

fn count(
    cx: &Ctx,
    name: &str,
    v: Option<u32>,
    of: &[u32],
    usual: usize,
) -> Result<usize, ErrorInfo> {
    match v {
        None => Ok(usual),
        Some(v) if of.contains(&v) => Ok(v as usize),
        Some(v) => {
            let all: Vec<String> = of.iter().map(u32::to_string).collect();
            let m = format!("{name} must be one of {}, got {v}", all.join(", "));
            Err(cx.err(ErrorCode::InvalidValue, name, m))
        }
    }
}

fn spec(cx: &Ctx, o: &p::CreatureCreate) -> Result<Spec, ErrorInfo> {
    let mut s = Spec::of(match o.kind.unwrap_or(p::CreatureKind::Dragon) {
        p::CreatureKind::Dragon => Start::Dragon,
        p::CreatureKind::Wyvern => Start::Wyvern,
        p::CreatureKind::Dinosaur => Start::Dinosaur,
        p::CreatureKind::Lizard => Start::Lizard,
        p::CreatureKind::Alien => Start::Alien,
        p::CreatureKind::Troll => Start::Troll,
        p::CreatureKind::Spider => Start::Spider,
        p::CreatureKind::Serpent => Start::Serpent,
        p::CreatureKind::Bird => Start::Bird,
        p::CreatureKind::Owl => Start::Owl,
        p::CreatureKind::Griffin => Start::Griffin,
    });
    let legs = s.legs;
    s.legs = count(cx, "legs", o.legs, &[0, 2, 4, 6, 8], s.legs)?;
    if s.legs != 2 {
        if o.arms.is_some_and(|a| a > 0) {
            let m = format!("arms need two legs, this creature has {}", s.legs);
            return Err(cx
                .err(ErrorCode::InvalidValue, "arms", m)
                .with_hint("Set \"legs\":2, or make the arms with limbs."));
        }
        s.arms = 0;
    } else if legs != 2 {
        s.arms = 2;
        s.upright = if s.wings > 0.0 { 0.35 } else { 0.8 };
    }
    // Before the lengths: what is given wins.
    if let Some(v) = o.skin {
        s.plumage = None;
        s.cover = match v {
            p::CreatureSkin::Smooth => None,
            p::CreatureSkin::Scales => Some(Cover::Scales),
            p::CreatureSkin::Leather => Some(Cover::Leather),
            p::CreatureSkin::Fur => Some(Cover::Fur),
            p::CreatureSkin::Feathers => {
                s.plumage = Some(Plumage::Whole);
                s.quills = true;
                None
            }
        };
    }
    if let Some(v) = o.wing_kind {
        s.quills = v == p::WingKind::Feathers;
    }
    if o.beak.is_some_and(|b| b > 0.0) && s.beak <= 0.0 {
        (s.muzzle, s.jaws, s.teeth) = (0.0, 0.62, 0.0);
    } else if o.beak == Some(0.0) && s.beak > 0.0 {
        (s.muzzle, s.jaws) = (0.6, 1.0);
    }
    s.arms = count(cx, "arms", o.arms, &[0, 2, 4], s.arms)?;
    s.eyes = count(cx, "eyes", o.eyes, &[0, 1, 2, 3, 4, 5, 6, 7, 8], s.eyes)?;
    s.horns = count(cx, "horns", o.horns, &[0, 1, 2, 3, 4, 5, 6], s.horns)?;
    for (name, given, lo, hi, to) in [
        ("height", o.height, 0.02, 100.0, &mut s.height),
        ("upright", o.upright, 0.0, 1.0, &mut s.upright),
        ("leg_length", o.leg_length, 0.3, 3.0, &mut s.leg),
        ("arm_length", o.arm_length, 0.3, 3.0, &mut s.arm),
        ("body_length", o.body_length, 0.3, 3.0, &mut s.body),
        ("bulk", o.bulk, 0.3, 3.0, &mut s.bulk),
        ("rump", o.rump, 0.4, 3.0, &mut s.rump),
        ("neck", o.neck, 0.0, 4.0, &mut s.neck),
        ("neck_deg", o.neck_deg, 0.0, 90.0, &mut s.neck_deg),
        ("tail", o.tail, 0.0, 4.0, &mut s.tail),
        ("head", o.head, 0.4, 3.0, &mut s.head),
        ("muzzle", o.muzzle, 0.0, 2.5, &mut s.muzzle),
        ("brow", o.brow, 0.0, 2.0, &mut s.brow),
        ("eye_size", o.eye_size, 0.3, 3.0, &mut s.eye),
        ("teeth", o.teeth, 0.0, 2.0, &mut s.teeth),
        ("ears", o.ears, 0.0, 4.0, &mut s.ears),
        ("horn_length", o.horn_length, 0.2, 4.0, &mut s.horn),
        ("spikes", o.spikes, 0.0, 3.0, &mut s.spikes),
        ("claws", o.claws, 0.0, 2.0, &mut s.claws),
        ("fur", o.fur, 0.0, 3.0, &mut s.fur),
        ("wings", o.wings, 0.0, 3.0, &mut s.wings),
        ("beak", o.beak, 0.0, 4.0, &mut s.beak),
        ("tail_feathers", o.tail_feathers, 0.0, 4.0, &mut s.fan),
        ("wings_open", o.wings_open, 0.0, 1.0, &mut s.wings_open),
        ("stripes", o.stripes, 0.0, 1.0, &mut s.stripes),
        ("spots", o.spots, 0.0, 1.0, &mut s.spots),
    ] {
        if let Some(v) = within(cx, name, given, lo, hi)? {
            *to = v;
        }
    }
    let plain = color(cx, "color", o.color)?;
    if let Some(c) = plain {
        // The others go along with it.
        let pale = |t: f64, to: [f64; 3]| [0, 1, 2].map(|k| c[k] + (to[k] - c[k]) * t);
        s.belly = pale(0.45, [0.75, 0.62, 0.40]);
        s.second = c.map(|v| v * 0.25);
        s.wing_color = pale(0.25, [0.75, 0.45, 0.25]);
        if s.quills {
            s.wing_color = c.map(|v| v * 0.85);
            s.fan_color = s.wing_color;
            s.head_color = None;
        }
    }
    for (name, given, to) in [
        ("color", o.color, &mut s.color),
        ("belly_color", o.belly_color, &mut s.belly),
        ("second_color", o.second_color, &mut s.second),
        ("eye_color", o.eye_color, &mut s.eye_color),
        ("horn_color", o.horn_color, &mut s.horn_color),
        ("wing_color", o.wing_color, &mut s.wing_color),
        ("beak_color", o.beak_color, &mut s.beak_color),
        ("tail_color", o.tail_color, &mut s.fan_color),
    ] {
        if let Some(c) = color(cx, name, given)? {
            *to = c;
        }
    }
    for (name, given, to) in [
        ("suit_color", o.suit_color, &mut s.suit),
        ("head_color", o.head_color, &mut s.head_color),
        ("leg_color", o.leg_color, &mut s.leg_color),
    ] {
        if let Some(c) = color(cx, name, given)? {
            *to = Some(c);
        }
    }
    if let Some(v) = o.pupil {
        s.pupil = match v {
            p::Pupil::Round => Eye::Round,
            p::Pupil::Slit => Eye::Slit,
            p::Pupil::Bar => Eye::Bar,
        };
    }
    s.seed = seed(o.seed, &o.id);
    s.limbs = limbs(cx, o)?;
    Ok(s)
}

fn limbs(cx: &Ctx, o: &p::CreatureCreate) -> Result<Vec<Limb>, ErrorInfo> {
    let mut out: Vec<Limb> = Vec::new();
    let mut joints = 0;
    for (i, l) in o.limbs.iter().flatten().enumerate() {
        let at = |f: &str| format!("limbs/{i}/{f}");
        let bad = |f: &str, m: String| Err(cx.err(ErrorCode::InvalidValue, &at(f), m));
        let fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if l.name.is_empty() || l.name.len() > 40 || !l.name.chars().all(fine) {
            return bad("name", "must be 1 to 40 letters, digits, _ or -".into());
        }
        if out.iter().any(|k| k.name == l.name) {
            return bad("name", format!("two limbs are called '{}'", l.name));
        }
        if !(2..=16).contains(&l.points.len()) {
            return bad(
                "points",
                format!("needs 2 to 16 points, got {}", l.points.len()),
            );
        }
        let mut points = Vec::with_capacity(l.points.len());
        for (k, q) in l.points.iter().enumerate() {
            let near = q[..3].iter().all(|v| v.abs() <= 1000.0);
            if !near || !(1e-4..=100.0).contains(&q[3]) {
                let m = "is [x, y, z, radius]: metres from the joint, and a radius above 0";
                return bad(&format!("points/{k}"), m.into());
            }
            points.push((DVec3::new(q[0], q[1], q[2]), q[3]));
        }
        joints += (points.len() - 1) * if l.mirror { 2 } else { 1 };
        if joints > MOST_JOINTS {
            return bad(
                "points",
                format!("all limbs together have more than {MOST_JOINTS} joints"),
            );
        }
        out.push(Limb {
            name: l.name.clone(),
            on: l.on.clone().unwrap_or_else(|| "head".into()),
            points,
            mirror: l.mirror,
            color: color(cx, &at("color"), l.color)?,
        });
    }
    Ok(out)
}

pub(in crate::ops) fn creature_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CreatureCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let mut at = super::super::finite3(cx, "at", o.at.unwrap_or_default())?;
    if let Some(on) = &o.on {
        at[1] += super::stand_ops::below(scene, cx, on, &o.id, at)?;
    }
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let s = spec(cx, o)?;
    let (made, apart) = creature(&s);
    let has = |n: &str| made.joints.iter().any(|j| j.name == n);
    for (i, l) in s.limbs.iter().enumerate() {
        let grown = has(&format!("{}_1", l.name)) || has(&format!("{}_1_l", l.name));
        if !grown {
            let names: Vec<&str> = made.joints.iter().map(|j| j.name.as_str()).collect();
            let m = format!("it has no joint '{}' to grow on", l.on);
            return Err(cx
                .err(ErrorCode::InvalidValue, &format!("limbs/{i}/on"), m)
                .with_hint(format!("Its joints: {}.", names.join(", "))));
        }
    }
    for a in apart {
        let [x, y, z] = a.joint;
        let on = s.limbs.iter().find(|l| l.name == a.limb);
        let on = on.map_or("head", |l| l.on.as_str());
        ch.warnings.push(format!(
            "{}: limb '{}' begins {:.2} m away from the body and hangs in the air. Its points are measured from the joint `{on}`, which is at [{x:.2}, {y:.2}, {z:.2}]; [0, 0, 0, r] is right there.",
            o.id, a.limb, a.off
        ));
    }
    let joints = made.joints.len();
    let made = Made {
        joints: made.joints,
        parts: made.parts,
        lift: 0.0,
        as_made: true,
    };
    let none = std::collections::BTreeMap::new();
    place(scene, cx, &o.id, (at, turn), made, &none, ch)?;
    ch.notes.push(format!(
        "{0}: {1} m high, {joints} joints `{0}_hips`, `{0}_chest`, `{0}_head`, `{0}_jaw` ... The skin `{0}_body` has the material `{0}_body_mat`. character.move makes it move.",
        o.id, s.height
    ));
    Ok(())
}

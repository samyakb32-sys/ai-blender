//! Creatures of one's own: a spine from the head to the tail, with as many legs, arms, wings,
//! eyes and horns as asked for, made into a single smooth skin over a skeleton.
//!
//! Lengths are in units of a usual leg and scaled to the height asked for at the end. Built
//! standing, looking along +Z with the left at +X; the ground is y = 0.

use super::features::{self, Gaze, Graft};
use super::{empty, lips, mouth, Animal, Build, Ears, Kind, Look, Model};
use crate::look::{Cover, Surface};
use crate::muzzle::Lips;
use crate::sheet::Sheet;
use crate::{blend, paint, step, Color, Part, Weights};
use engine3d_geometry::noise::noise;
use engine3d_geometry::sculpt::{field, sculpt, Form};
use engine3d_geometry::Mesh;
use glam::{DMat3, DQuat, DVec3, Vec3};
use std::f64::consts::{PI, TAU};

#[path = "plumes.rs"]
mod plumes;
pub use plumes::Plumage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eye {
    Round,
    Slit,
    Bar,
}

/// A limb of one's own: points from its root on, metres from the joint it grows on.
#[derive(Debug, Clone)]
pub struct Limb {
    pub name: String,
    pub on: String,
    pub points: Vec<(DVec3, f64)>,
    pub mirror: bool,
    pub color: Option<Color>,
}

/// Lengths and sizes are 1 as usual, 0 for none.
#[derive(Debug, Clone)]
pub struct Spec {
    /// Metres from the ground to the top of the head.
    pub height: f64,
    /// 0, 2, 4, 6 or 8.
    pub legs: usize,
    /// 0, 2 or 4; only with two legs.
    pub arms: usize,
    /// How upright it stands on two legs: 0 like a bird, 1 like a person.
    pub upright: f64,
    pub leg: f64,
    pub arm: f64,
    pub body: f64,
    pub bulk: f64,
    pub rump: f64,
    pub neck: f64,
    pub neck_deg: f64,
    pub tail: f64,
    pub head: f64,
    pub muzzle: f64,
    /// How deep the muzzle is.
    pub jaws: f64,
    pub brow: f64,
    pub eyes: usize,
    pub eye: f64,
    pub pupil: Eye,
    pub teeth: f64,
    pub ears: f64,
    pub horns: usize,
    pub horn: f64,
    pub spikes: f64,
    pub claws: f64,
    pub wings: f64,
    /// 0 folded, 1 spread.
    pub wings_open: f64,
    pub cover: Option<Cover>,
    /// How long fur and feathers are.
    pub fur: f64,
    pub plumage: Option<Plumage>,
    /// Wings with feathers and not with skin.
    pub quills: bool,
    /// Length of the beak; with one there are no muzzle and teeth.
    pub beak: f64,
    /// Length of the long feathers of the tail.
    pub fan: f64,
    pub fan_color: Color,
    pub beak_color: Color,
    /// Of head and neck.
    pub head_color: Option<Color>,
    /// Of the lower legs of one with feathers.
    pub leg_color: Option<Color>,
    pub color: Color,
    pub belly: Color,
    pub second: Color,
    pub stripes: f64,
    pub spots: f64,
    pub eye_color: Color,
    pub horn_color: Color,
    pub wing_color: Color,
    /// Clothes all over but for head, hands and feet.
    pub suit: Option<Color>,
    pub limbs: Vec<Limb>,
    pub seed: u64,
}

/// A limb of one's own that begins off the body.
pub struct Apart {
    pub limb: String,
    /// Metres from its root to the skin.
    pub off: f64,
    /// Where the joint is that its points are measured from.
    pub joint: [f64; 3],
}

/// A place on the line from the head to the end of the tail.
struct Place {
    at: DVec3,
    r: f64,
    /// Which way its back is.
    up: DVec3,
    joint: usize,
    /// How far from the head.
    along: f64,
}

/// What the parts have in common.
struct Plan<'a> {
    s: &'a Spec,
    /// The way of the trunk from the hips to the chest, and out of its back.
    dir: DVec3,
    back: DVec3,
    hips: (DVec3, usize),
    chest: (DVec3, usize),
    spine: usize,
    /// Half as wide as the trunk is at the chest and the hips.
    wide: [f64; 2],
    /// How strong its limbs are.
    strong: f64,
    /// Nothing thinner than this can be made of clay.
    least: f64,
}

const LINKS: usize = 8;
/// One without legs bends everywhere.
const SNAKE: usize = 32;

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Goes on from the last piece of clay as one limb.
fn chain(m: &mut Model, soft: f64) {
    if let Some(c) = m.clay.last_mut() {
        c.chain = Some(soft);
    }
}

fn sides() -> [(f64, &'static str); 2] {
    [(1.0, "l"), (-1.0, "r")]
}

fn on(x: f64, y: f64, z: f64) -> DVec3 {
    DVec3::new(x, y, z)
}

pub fn creature(s: &Spec) -> (Animal, Vec<Apart>) {
    let mut m = Model::default();
    let two = s.legs == 2;
    let u = if two { s.upright } else { 0.0 };
    let pitch = u * 1.5;
    let dir = on(0.0, pitch.sin(), pitch.cos());
    let back = on(0.0, pitch.cos(), -pitch.sin());
    let wide = [0.29 * s.bulk, 0.25 * s.bulk * s.rump];
    // Without legs most of it is as bendy as a tail.
    let long = s.body
        * if s.legs == 0 {
            0.33
        } else {
            lerp(1.2, 0.56, u)
        };
    let high = match s.legs {
        0 => 0.9 * wide[0].max(wide[1]),
        2 | 4 => s.leg,
        _ => (0.62 * s.leg).max(1.15 * wide[1].max(wide[0])),
    };
    let from = match s.legs {
        2 => -0.1 * long * (1.0 - u),
        _ => -long / 2.0,
    };
    let p0 = on(0.0, high, from);
    let p1 = p0 + dir * long;
    let hips = m.joint("hips", None, p0);
    let spine = m.joint("spine", Some(hips), p0.lerp(p1, 0.35));
    let chest = m.joint("chest", Some(spine), p0.lerp(p1, 0.72));
    let turn = DQuat::from_rotation_x(-pitch);
    let egg = |c: DVec3, r: [f64; 3]| Form::Ellipsoid(c, DVec3::from_array(r), turn);
    let soft = 0.35 * wide[0];
    let (c, r) = (wide[0], wide[1]);
    if s.legs > 0 {
        let round = [r * 0.95, r * lerp(1.0, 0.72, u), r * 1.2];
        m.put(egg(p0, round), soft, hips);
    }
    let waist = (c + r.min(c)) / 2.0 * lerp(0.86, 0.74, u);
    // One line of clay from the hips to the chest, wide in between as well.
    let thick = |t: f64| {
        let ends = lerp(r * 0.86, c * 0.9, t);
        lerp(ends, waist, (PI * t).sin().powi(2))
    };
    const BITS: usize = 12;
    let low = on(0.0, -0.05 * c * (1.0 - u), 0.0);
    for i in 0..BITS {
        let (a, b) = (i as f64 / BITS as f64, (i + 1) as f64 / BITS as f64);
        let at = |t: f64| p0.lerp(p1, t) + low * (PI * t).sin();
        let joint = match (a + b) / 2.0 {
            t if t > 0.66 => chest,
            t if t > 0.25 => spine,
            _ => hips,
        };
        let form = Form::Limb(at(a), thick(a), at(b), thick(b));
        m.put(form, if i == 0 { soft } else { 0.0 }, joint);
        if i > 0 {
            chain(&mut m, 0.04);
        }
        if let Some(h) = m.held.last_mut() {
            h.2 = 0.7 * thick(a);
        }
    }
    if s.legs > 0 {
        // Deeper than wide on four legs, wider than deep on two.
        let ribs = [c * lerp(0.95, 1.15, u), c * lerp(1.10, 0.80, u), c * 1.25];
        m.put(egg(p1 - back * 0.05 * c, ribs), soft, chest);
    }
    let plan = Plan {
        s,
        dir,
        back,
        hips: (p0, hips),
        chest: (p1, chest),
        spine,
        wide,
        strong: s.bulk.sqrt(),
        least: 0.0042 * (long + s.neck + 1.7 * s.tail + 0.4 * s.head).max(1.0 + long),
    };

    let mut line: Vec<Place> = Vec::new();
    let (nape, n2) = neck(&mut m, &plan, &mut line);
    // The trunk, from the chest back.
    for k in 0..=12 {
        let t = 1.0 - f64::from(k) / 12.0;
        let r = lerp(wide[1], wide[0], step(0.0, 1.0, t));
        let joint = match t {
            t if t > 0.66 => chest,
            t if t > 0.25 => spine,
            _ => hips,
        };
        line.push(Place {
            at: p0.lerp(p1, t),
            r,
            up: back,
            joint,
            along: 0.0,
        });
    }
    tail(&mut m, &plan, &mut line);
    for i in 1..line.len() {
        line[i].along = line[i - 1].along + line[i].at.distance(line[i - 1].at);
    }

    if s.legs == 0 {
        winding(&mut m, &mut line, p1.z, 1.9 * wide[0], 9.0 * wide[0]);
    }

    // The head, in the terms the animals' mouths are made in.
    let k = 0.16 * s.head;
    let b = Build {
        skull: k,
        muzzle: k * (1.15 + 1.25 * s.muzzle),
        muzzle_r: [
            k * 0.68 * lerp(1.0, s.jaws, 0.5),
            k * lerp(0.42, 0.5, s.muzzle.min(1.0)) * s.jaws,
        ],
        lip: 0.017,
        fur: [0.055, 0.055],
        nose_down: lerp(16.0, 4.0, u),
        ears: if u > 0.5 { Ears::Leaf } else { Ears::Pointed },
        ear: 0.9 * k * s.ears,
        teeth: if s.legs > 4 { 0.0 } else { s.teeth },
        ..super::build(Kind::Dog)
    };
    let look = Look {
        kind: match s.pupil {
            Eye::Round => Kind::Dog,
            Eye::Slit => Kind::Cat,
            Eye::Bar => Kind::Deer,
        },
        height: None,
        weight: 0.0,
        color: Some(s.color),
        second: None,
        patches: None,
        stripes: None,
        eyes: None,
        mane: None,
        fur: s.fur,
        horns: false,
        seed: s.seed,
    };
    let of_mouth = Look {
        kind: Kind::Dog,
        ..look.clone()
    };
    let head = m.joint("head", Some(nape), n2);
    let (sin, cos) = b.nose_down.to_radians().sin_cos();
    let ahead = on(0.0, -sin, cos);
    let crown = DVec3::X.cross(-ahead);
    let brain = n2 + on(0.0, 0.25 * k, 0.45 * k);
    let from = |a: f64, u: f64, x: f64| brain + ahead * a + crown * u + DVec3::X * x;
    let jaw = skull(&mut m, &b, s, &from, head);
    let ears = if s.ears > 0.0 {
        let lining = blend(s.belly, [0.50, 0.22, 0.17], 0.4);
        let c = s.color.map(|v| v * 0.85);
        Some(features::ears(&mut m, &b, &of_mouth, &from, head, (c, lining)).0)
    } else {
        None
    };

    match s.legs {
        0 => {}
        2 => stand(&mut m, &plan),
        4 => trot(&mut m, &plan),
        n => crawl(&mut m, &plan, n / 2),
    }
    if two {
        arms(&mut m, &plan);
    }
    let top = m.clay.iter().filter(|c| !c.paint);
    let top = top.fold(brain.y + k, |t, c| {
        if s.legs == 0 {
            t
        } else {
            t.max(c.form.bounds().max.y)
        }
    });
    let size = s.height / top;
    let apart = own(&mut m, s, size);
    let mut plumes = plumes::Plumes::default();
    let wings = if s.quills {
        plumes::wings(&mut plumes, &mut m, &plan);
        Graft::default()
    } else {
        wings(&mut m, &plan)
    };
    if s.fan > 0.0 {
        // At the end of a short tail, or right behind the hips.
        let last = line.len() - 1;
        let i = if s.tail > 0.0 { last - 1 } else { last };
        let (l, before) = (&line[i], &line[i - 2]);
        let way = (l.at - before.at).normalize_or(DVec3::NEG_Z);
        let way = (way * 0.15 - plan.dir - DVec3::Y * 0.08).normalize();
        let up = (plan.back - way * plan.back.dot(way)).normalize_or(DVec3::Y);
        let at = if s.tail > 0.0 {
            line[last - (last / 6).min(LINKS)].at
        } else {
            l.at - plan.dir * 0.5 * l.r
        };
        let r = if s.tail > 0.0 { 0.35 } else { 0.5 } * wide[1];
        // Not so steep that it would drag on the ground.
        let steepest = (0.10 - at.y) / (0.85 * s.fan);
        let way = on(0.0, way.y.max(steepest.min(0.2)), way.z).normalize();
        let up = (up - way * up.dot(way)).normalize_or(DVec3::Y);
        plumes::fan(&mut plumes, s, (at, way, up, r), l.joint);
    }

    let longest = line.last().map_or(0.0, |l| l.along).max(1.0);
    let detail = (longest * 75.0).clamp(170.0, 340.0) as u32;
    let made = sculpt(&m.clay, [0.5; 3], detail, u64::MAX);
    let mut mesh = made.map_or_else(|_| empty(), |s| s.mesh);
    let gazes = gazes(&m, &b, s, &from);
    crown_of(&mut m, s, k, &from, head);
    spikes(&mut m, s, &line);
    color(&mut mesh, s, &line);
    let points = mesh.positions.iter();
    let mut weights: Vec<Weights> = points.map(|p| m.weights(DVec3::from_array(*p))).collect();
    if let Some(c) = s.head_color {
        plumes::tint(&mut mesh, &m, &weights, c, |j| {
            ["head", "jaw", "neck_2"].contains(&j)
        });
    }
    if let Some(c) = s.leg_color {
        let low: &[&str] = if s.plumage == Some(Plumage::Front) {
            &["elbow", "wrist", "paw"]
        } else {
            &[
                "knee", "foot", "toe", "hock", "elbow", "wrist", "paw", "leg",
            ]
        };
        plumes::tint(&mut mesh, &m, &weights, c, |j| {
            low.iter().any(|n| j.starts_with(n))
        });
    }
    if let Some(of) = s.plumage {
        let beak = (from(0.95 * k, -0.25 * k, 0.0), 0.36 * k * s.beak.min(1.0));
        plumes::coat(
            &mut plumes,
            (&m, s, of),
            (&mesh, &weights),
            (ahead, dir),
            (&gazes, beak),
        );
    }
    plumes::beak(&mut m, s, k, &from, (head, jaw));
    if let Some(cloth) = s.suit {
        dress(&mut mesh, &m, &weights, cloth);
    }

    if s.legs > 4 && s.teeth > 0.0 {
        fangs(&mut m, s, &b, &from, head);
    }

    let hair = if s.cover == Some(Cover::Fur) && s.fur > 0.0 && !mesh.faces.is_empty() {
        let nose = brain + ahead * b.muzzle;
        let bald = |p: DVec3| {
            let eye = gazes.iter().map(|g| g.c.distance(p) / g.r);
            let eye = step(1.25, 2.4, eye.fold(f64::INFINITY, f64::min));
            eye * step(0.8, 2.0, (nose - p).length() / b.muzzle_r[1])
        };
        let bare = |j: &super::Joint| {
            let dressed = s.suit.is_some() && !BARE.iter().any(|b| j.name.starts_with(b));
            dressed || s.plumage.is_some_and(|of| plumes::covers(&j.name, of))
        };
        let pelt = super::Pelt {
            locks: 24000,
            wide: 2.2,
            upright: step(0.4, 0.8, dir.y),
            bare: m.joints.iter().map(bare).collect(),
        };
        let mut coat = super::Coat {
            m: &m,
            b: &b,
            look: &look,
            sheet: Sheet::default(),
            tail: Vec::new(),
            mane: s.color,
        };
        coat.fur(&mesh, &weights, ahead, bald, Some(pelt));
        coat.sheet
    } else {
        Sheet::default()
    };

    // The mouth, cut open; those with many legs have none.
    let smile = lips(&m, &b, &of_mouth, &from);
    let seen = |p: DVec3| [(p - brain).dot(ahead), (p - brain).dot(crown)];
    let lips = Lips {
        origin: brain,
        ahead,
        up: crown,
        line: smile[1..].iter().rev().map(|(p, _)| seen(*p)).collect(),
        hinge: -0.1 * k,
        wide: b.muzzle_r[0],
        head: head as u8,
        jaw: jaw as u8,
    };
    let mut inner = Sheet::default();
    if !mesh.faces.is_empty() {
        if s.legs <= 4 && s.beak <= 0.0 {
            let sides = lips.cut(&mut mesh, &mut weights);
            inner = lips.inside(&sides, |p| field(&m.clay, p));
            mouth(&mut m, &b, &lips, &smile, &sides);
        }
        let skin: Vec<(DVec3, [f32; 3])> = mesh
            .positions
            .iter()
            .zip(&mesh.colors)
            .map(|(p, c)| (DVec3::from_array(*p), *c))
            .filter(|(p, _)| gazes.iter().any(|g| g.c.distance(*p) < 3.5 * g.r))
            .collect();
        let coat = |p: DVec3| {
            let near = |a: &&(DVec3, [f32; 3]), b: &&(DVec3, [f32; 3])| {
                a.0.distance_squared(p).total_cmp(&b.0.distance_squared(p))
            };
            skin.iter().min_by(near).map_or([0.5; 3], |s| s.1)
        };
        let lids = features::lids(&gazes, look.kind, head, coat);
        lids.onto(&mut mesh, &mut weights, "lids");
        if let Some(ears) = ears {
            ears.onto(&mut mesh, &mut weights, "ears");
        }
    }
    let name = |i: u32| {
        m.joints[usize::from(weights[i as usize][0].0)]
            .name
            .as_str()
    };
    const DOWN: [&str; 8] = [
        "arm", "elbow", "hand", "knee", "hock", "foot", "wrist", "paw",
    ];
    let legs = |i: u32| DOWN.iter().any(|l| name(i).starts_with(l)) || (u > 0.5 && i != u32::MAX);
    let face = |i: u32| ["head", "jaw"].contains(&name(i));
    let tile = match s.cover {
        Some(Cover::Fur) => 0.13,
        Some(Cover::Scales) => 0.42,
        _ => 0.5,
    };
    features::lay_hair(&mut mesh, legs, face, ahead, tile);
    let plain = |name, (mesh, weights): (Mesh, Vec<Weights>), roughness| Part {
        name,
        mesh,
        weights,
        shapes: Vec::new(),
        color: [1.0; 3],
        roughness,
        double_sided: true,
        surface: Surface::Plain,
    };
    let mut parts = vec![Part {
        double_sided: false,
        surface: match s.cover {
            Some(Cover::Fur) => Surface::Hide { shine: 0.0 },
            Some(c) => Surface::Covered(c),
            None => Surface::Plain,
        },
        ..plain(
            "body",
            (mesh, weights),
            match s.cover {
                Some(Cover::Fur) => 0.8,
                Some(Cover::Scales) => 0.42,
                Some(Cover::Leather) => 0.6,
                None => 0.38,
            },
        )
    }];
    if !hair.faces.is_empty() {
        parts.push(Part {
            surface: Surface::Strands,
            ..plain("fur", hair.mesh("fur"), 0.75)
        });
    }
    parts.extend(plumes.part("feathers"));
    if !inner.faces.is_empty() {
        parts.push(plain("mouth", inner.mesh("mouth"), 0.4));
    }
    if !wings.faces.is_empty() {
        let (mut mesh, mut weights) = (empty(), Vec::new());
        wings.onto(&mut mesh, &mut weights, "wings");
        parts.push(plain("wings", (mesh, weights), 0.55));
    }
    if !gazes.is_empty() {
        parts.push(features::eyeballs(&gazes, look.kind, s.eye_color, head));
    }
    parts.push(std::mem::take(&mut m.hard).part("horn", 0.35));
    parts.retain(|p| !p.mesh.faces.is_empty());
    for part in &mut parts {
        for p in &mut part.mesh.positions {
            *p = p.map(|v| v * size);
        }
    }
    for j in &mut m.joints {
        j.at *= size;
    }
    let made = Animal {
        joints: m.joints,
        parts,
        height: s.height,
    };
    (made, apart)
}

/// Lays a body without legs in waves, from the chest back.
fn winding(m: &mut Model, line: &mut [Place], from: f64, wide: f64, long: f64) {
    let to = |p: DVec3| {
        let back = (from - p.z).max(0.0) / long;
        p + DVec3::X * wide * step(0.0, 0.5, back) * (TAU * back).sin()
    };
    let bent = |f: Form| match f {
        Form::Limb(a, ra, b, rb) => Form::Limb(to(a), ra, to(b), rb),
        f => f,
    };
    for c in &mut m.clay {
        c.form = bent(c.form);
    }
    for h in &mut m.held {
        h.0 = bent(h.0);
    }
    for j in &mut m.joints {
        j.at = to(j.at);
    }
    for l in line {
        l.at = to(l.at);
    }
}

/// The neck, bent upwards. Its last joint, and where the head begins.
fn neck(m: &mut Model, p: &Plan, line: &mut Vec<Place>) -> (usize, DVec3) {
    const N: usize = 10;
    let s = p.s;
    let u = p.back.z.abs();
    let c = p.wide[0];
    let (r0, r1) = (c * lerp(0.62, 0.5, u), (0.105 * s.head).min(c * 0.62));
    let start = p.chest.0 + p.dir * c * lerp(0.55, 0.75, u) + p.back * c * lerp(0.3, 0.0, u);
    let long = s.neck * lerp(0.8, 0.26, u) + 0.4 * r1;
    let (a0, a1) = (lerp(26.0, 86.0, u), lerp(s.neck_deg, 88.0, u));
    let mut at = start;
    let mut up = p.chest.1;
    let mut made = Vec::new();
    for k in 0..N {
        let t = (k as f64 + 0.5) / N as f64;
        // Steep in the middle, level again at the head.
        let a = lerp(a0, a1, step(0.0, 0.5, t)) - 18.0 * (1.0 - u) * step(0.7, 1.0, t);
        let (sin, cos) = a.to_radians().sin_cos();
        let next = at + on(0.0, sin, cos) * long / N as f64;
        if k == 0 || k == N / 2 {
            let name = if k == 0 { "neck" } else { "neck_2" };
            up = m.joint(name, Some(up), at);
        }
        let thick = |t: f64| lerp(r0, r1, step(0.0, 1.0, t.powf(0.8)));
        let (ra, rb) = (thick(k as f64 / N as f64), thick((k + 1) as f64 / N as f64));
        m.put(Form::Limb(at, ra, next, rb), 0.4 * c, up);
        if k > 0 {
            chain(m, 0.01);
        }
        if let Some(h) = m.held.last_mut() {
            h.2 = 0.8 * ra;
        }
        made.push(Place {
            at,
            r: ra,
            up: on(0.0, cos, -sin),
            joint: up,
            along: 0.0,
        });
        at = next;
    }
    made.reverse();
    line.extend(made);
    (up, at)
}

fn tail(m: &mut Model, p: &Plan, line: &mut Vec<Place>) {
    let s = p.s;
    if s.tail <= 0.0 && s.legs > 0 {
        return;
    }
    let u = p.back.z.abs();
    let (r, none) = (p.wide[1] / s.rump.max(0.6), s.legs == 0);
    let fine = if none { 2 } else { 4 };
    let n = fine * if none { SNAKE } else { LINKS };
    let long = if none {
        s.tail * 3.2 + s.body * 0.87
    } else {
        s.tail * 1.7
    };
    let (r0, r1) = (r * if none { 0.95 } else { 0.62 }, 0.012);
    let mut at = p.hips.0 - p.dir * p.wide[1] * 0.55 - p.back * 0.1 * r * u;
    let mut up = p.hips.1;
    let start = lerp(14.0, 62.0, u);
    let thick = |k: usize| lerp(r0, r1, (k as f64 / n as f64).powf(0.8));
    for k in 0..n {
        let t = (k as f64 + 0.5) / n as f64;
        let down = lerp(start, -14.0, step(0.0, 0.9, t)).to_radians();
        let mut way = on(0.0, -down.sin(), -down.cos());
        let next = at + way * long / n as f64;
        let low = thick(k + 1) * 1.02;
        if none || next.y < low {
            // On the ground it lies.
            way = on(0.0, low.min(next.y.max(low)) - at.y, -long / n as f64).normalize();
        }
        let next = at + way * long / n as f64;
        if k % fine == 0 {
            up = m.joint(format!("tail_{}", k / fine + 1), Some(up), at);
        }
        let form = Form::Limb(at, thick(k), next, thick(k + 1));
        m.put(form, 0.35 * r, up);
        if k > 0 {
            chain(m, 0.004);
        }
        line.push(Place {
            at,
            r: thick(k),
            up: DVec3::X.cross(way).normalize_or(DVec3::Y),
            joint: up,
            along: 0.0,
        });
        at = next;
    }
}

/// Skull, muzzle and brows. The joint of the jaw.
fn skull(m: &mut Model, b: &Build, s: &Spec, from: super::From, head: usize) -> usize {
    let k = b.skull;
    let flat = DQuat::from_rotation_x(b.nose_down.to_radians());
    let round = {
        let long = s.muzzle.min(1.0);
        DVec3::new(
            lerp(0.94, 0.88, long),
            lerp(0.98, 0.76, long),
            lerp(1.05, 1.16, long),
        ) * k
    };
    m.put(
        Form::Ellipsoid(from(0.0, 0.0, 0.0), round, flat),
        0.35 * k,
        head,
    );
    let [m0, m1] = b.muzzle_r;
    let tip = b.muzzle - m1;
    m.put(
        Form::Limb(
            from(k * 0.4, -0.22 * k, 0.0),
            m0,
            from(tip, -0.30 * k, 0.0),
            m1,
        ),
        k * 0.4,
        head,
    );
    let jaw = m.joint("jaw", Some(head), from(0.05 * k, -0.55 * k, 0.0));
    m.put(
        Form::Limb(
            from(0.25 * k, -0.55 * k, 0.0),
            m0 * 0.74,
            from(tip * 0.93, -0.30 * k - m1 * 0.75, 0.0),
            m1 * 0.62,
        ),
        k * 0.12,
        jaw,
    );
    for x in [1.0, -1.0] {
        let cheek = Form::Ellipsoid(
            from(0.25 * k, -0.35 * k, 0.40 * k * x),
            DVec3::splat(0.42 * k),
            DQuat::IDENTITY,
        );
        m.put(cheek, k * 0.3, head);
        if s.brow > 0.0 {
            // Ridges that run down to the nose, over the eyes.
            let r = 0.15 * k * s.brow;
            let place = |a: f64, u: f64, o: f64| from(a * k, u * k, o * k * x);
            let (a, c) = {
                // Not beyond the face where there is no muzzle.
                let far = lerp(0.72, 1.15, step(0.2, 0.9, s.muzzle));
                (place(0.05, 0.62, 0.80), place(far, 0.36, 0.34))
            };
            m.put(Form::Limb(a, r * 0.8, c, r), 0.10 * k, head);
            if s.muzzle > 0.5 {
                // Nostrils.
                let at = from(b.muzzle - m1 * 0.9, -0.3 * k + m1 * 0.72, m1 * 0.42 * x);
                m.put(
                    Form::Ellipsoid(at, DVec3::splat(m1 * 0.34), flat),
                    m1 * 0.3,
                    head,
                );
            }
        }
    }
    jaw
}

/// Eyes in pairs, outer and inner; the odd one looks ahead.
fn gazes(m: &Model, b: &Build, s: &Spec, from: super::From) -> Vec<Gaze> {
    let k = b.skull;
    let o = from(0.0, 0.0, 0.0);
    // Hunted ones and hunters by day look sideways as well, an owl ahead.
    let long = match s.beak > 0.0 {
        true => step(1.6, 1.1, s.head) * 0.8,
        false => step(0.2, 1.2, s.muzzle),
    };
    let mut out = Vec::new();
    let mut put = |to: DVec3, way: DVec3, r: f64, slant: f64| {
        let at = m.surface(o, to);
        let normal = m.out(at).0;
        let z = (way.normalize() + normal * 0.7).normalize();
        let side = DVec3::Y.cross(z).normalize_or(DVec3::X);
        let turn = DQuat::from_mat3(&DMat3::from_cols(side, z.cross(side), z));
        let turn = turn * DQuat::from_rotation_z(slant.to_radians());
        out.push(Gaze {
            c: at - normal * r * 0.55,
            turn,
            r,
        });
    };
    let usual = 0.21 * k * s.eye;
    if s.eyes % 2 == 1 {
        let (up, r) = if s.eyes == 1 {
            (0.16, usual * 1.5)
        } else {
            (0.62, usual * 0.9)
        };
        put(from(0.9, up, 0.0) - o, on(0.0, 0.05, 1.0), r, 0.0);
    }
    for i in 0..s.eyes / 2 {
        // Smaller ones, higher and further back.
        let i = i as f64;
        let r = usual * (1.0 - 0.17 * i);
        for x in [1.0, -1.0] {
            let to = from(
                lerp(0.86, 0.62, long) - 0.28 * i,
                0.20 + 0.10 * long + 0.24 * i,
                (lerp(0.42, 0.72, long) + 0.13 * i) * x,
            );
            let way = on((lerp(0.35, 1.0, long) + 0.25 * i) * x, 0.08 + 0.2 * i, 1.0);
            put(to - o, way, r, (12.0 + 6.0 * s.brow) * x);
        }
    }
    out
}

fn horn_color(s: &Spec, t: f64) -> Color {
    let dark = s.horn_color.map(|v| v * 0.42);
    blend(dark, s.horn_color, step(0.0, 0.75, t))
}

/// Horns on the head.
fn crown_of(m: &mut Model, s: &Spec, k: f64, from: super::From, head: usize) {
    let mut put = |root: DVec3, first: DVec3, last: DVec3, long: f64, r: f64| {
        const N: usize = 14;
        let mut at = root - first.normalize() * r * 1.2;
        let mut line = Vec::new();
        for i in 0..=N {
            let t = i as f64 / N as f64;
            // Rings one could count.
            let ring = 1.0 + 0.05 * (t * 46.0).sin() * (1.0 - t);
            line.push((at, r * ring * (1.0 - t.powf(1.3)).max(0.03)));
            let way = first.normalize().lerp(last.normalize(), t).normalize();
            at += way * long / N as f64;
        }
        m.hard.horn(&line, |t| horn_color(s, t), head);
    };
    let long = 1.7 * k * s.horn;
    if s.horns % 2 == 1 {
        let root = from(0.75 * k, 0.62 * k, 0.0);
        put(
            root,
            on(0.0, 0.8, 0.7),
            on(0.0, 1.0, 0.1),
            long * 0.9,
            0.17 * k,
        );
    }
    for i in 0..s.horns / 2 {
        let i = i as f64;
        for x in [1.0, -1.0] {
            let root = from(
                (-0.25 - 0.16 * i) * k,
                (0.72 - 0.42 * i) * k,
                (0.42 + 0.30 * i) * k * x,
            );
            let first = on((0.35 + 0.35 * i) * x, 0.75 - 0.45 * i, -0.65);
            let last = on((0.12 + 0.25 * i) * x, 0.55 - 0.3 * i, -0.75 + 0.2 * i);
            put(
                root,
                first,
                last,
                long * (1.0 - 0.32 * i),
                0.20 * k * (1.0 - 0.22 * i),
            );
        }
    }
}

/// Two thick stumps under the face with a bent point each.
fn fangs(m: &mut Model, s: &Spec, b: &Build, from: super::From, head: usize) {
    let k = b.skull;
    for x in [1.0, -1.0] {
        let place = |a: f64, u: f64, o: f64| from(a * k, u * k, o * k * x);
        let root = place(0.75, -0.35, 0.26);
        let end = place(1.12, -0.95, 0.24);
        let dark = s.color.map(|v| v * 0.6);
        let line: Vec<_> = (0..=8)
            .map(|i| {
                let t = f64::from(i) / 8.0;
                let r = 0.23 * k * (1.0 - 0.45 * t * t) * if i == 8 { 0.4 } else { 1.0 };
                (root.lerp(end, t), r)
            })
            .collect();
        m.hard.horn(&line, |_| dark, head);
        let tip = place(0.92, -1.45, 0.10);
        let line: Vec<_> = (0..=8)
            .map(|i| {
                let t = f64::from(i) / 8.0;
                let out = place(1.18, -1.25, 0.20);
                let at = end.lerp(out, t).lerp(out.lerp(tip, t), t);
                (
                    at,
                    0.10 * k * s.teeth.sqrt() * (1.0 - t.powf(1.5)).max(0.05),
                )
            })
            .collect();
        m.hard
            .horn(&line, |t| dark.map(|v| v * (1.0 - 0.8 * t)), head);
    }
}

/// A row of plates down the back.
fn spikes(m: &mut Model, s: &Spec, line: &[Place]) {
    if s.spikes <= 0.0 {
        return;
    }
    let all = line.last().map_or(0.0, |l| l.along);
    let mut next = 0.0;
    for (i, p) in line.iter().enumerate() {
        if p.along < next || p.along > 0.94 * all {
            continue;
        }
        let t = p.along / all;
        let high = (0.05 + 0.6 * p.r) * s.spikes * (0.55 + 0.45 * (PI * t.powf(0.8)).sin());
        next = p.along + (0.95 * high).max(0.045);
        let root = m.surface(p.at, p.up);
        let after = &line[(i + 1).min(line.len() - 1)];
        let aft = (after.at - p.at).normalize_or(DVec3::NEG_Z);
        let up = (p.up + aft * 0.55).normalize();
        let across = DQuat::from_mat3(&DMat3::from_cols(DVec3::X, up.cross(DVec3::X), up));
        let rings: Vec<_> = (0..=6)
            .map(|j| {
                let t = f64::from(j) / 6.0;
                let w = (1.0 - t.powf(1.25)).max(0.04);
                let at = root - up * 0.22 * high + up * high * 1.22 * t + aft * high * 0.25 * t * t;
                let size = [high * 0.13 * w, high * 0.46 * w];
                (at, size, across, horn_color(s, t))
            })
            .collect();
        let joint = m.weights(root).first().map_or(p.joint, |w| w.0.into());
        m.hard.rings(&rings, joint);
    }
}

/// Toes and claws on a pad; the toes point along `ahead`.
fn foot(m: &mut Model, s: &Spec, joint: usize, at: DVec3, r: f64, ahead: DVec3) {
    let toes = 3;
    let side = DVec3::Y.cross(ahead).normalize();
    let pad = on(at.x, r * 0.8, at.z) + ahead * r * 0.5;
    let turn = DQuat::from_mat3(&DMat3::from_cols(side, DVec3::Y, ahead));
    m.put(
        Form::Ellipsoid(pad, DVec3::new(1.15, 0.8, 1.35) * r, turn),
        0.6 * r,
        joint,
    );
    for k in 0..toes {
        let a = (f64::from(k) - 1.0) * 0.50;
        let way = ahead * a.cos() + side * a.sin();
        let root = pad + way * 0.55 * r;
        let knuckle = root.with_y(r * 0.62) + way * r * 0.95;
        let tip = root.with_y(r * 0.40) + way * r * 1.75;
        m.put(Form::Limb(root, 0.5 * r, knuckle, 0.42 * r), 0.3 * r, joint);
        m.put(
            Form::Limb(knuckle, 0.42 * r, tip, 0.36 * r),
            0.05 * r,
            joint,
        );
        claw(m, s, tip, way, 0.30 * r, joint);
    }
}

fn claw(m: &mut Model, s: &Spec, tip: DVec3, way: DVec3, r: f64, joint: usize) {
    if s.claws <= 0.0 {
        return;
    }
    let long = 3.6 * r * s.claws;
    let line: Vec<_> = (0..=7)
        .map(|i| {
            let t = f64::from(i) / 7.0;
            // Down to the ground at its end.
            let drop = DVec3::NEG_Y * (tip.y.min(long * 0.6)) * 0.9 * t * t;
            let at = tip + way * long * (t - 0.12) + DVec3::Y * r * 0.35 * (1.0 - t) + drop;
            (at, r * (1.0 - t.powf(1.5)).max(0.05))
        })
        .collect();
    m.hard.horn(&line, |t| horn_color(s, t), joint);
}

/// Two legs.
fn stand(m: &mut Model, p: &Plan) {
    let s = p.s;
    let u = p.back.z.abs();
    let bent = 1.0 - u;
    let h = p.hips.0;
    for (x, of) in sides() {
        let bird = s.plumage == Some(Plumage::Whole) && s.beak > 0.0;
        let out = p.wide[1] * if bird { 0.50 } else { 0.62 } * x;
        let hip = on(out, h.y - 0.02, h.z);
        let knee = on(out * 1.05, h.y * 0.53, h.z + 0.04 + 0.17 * bent);
        let ankle = on(
            out * 1.05,
            h.y * lerp(0.075, 0.22, bent),
            h.z - 0.02 - 0.12 * bent,
        );
        let r = p.strong * s.leg.sqrt();
        let ball = on(out * 1.08, 0.05 * r, ankle.z + 0.05 + 0.12 * bent);
        let top = m.joint(format!("hip_{of}"), Some(p.hips.1), hip);
        let low = m.joint(format!("knee_{of}"), Some(top), knee);
        let foot_of = m.joint(format!("foot_{of}"), Some(low), ankle);
        let toe = m.joint(format!("toe_{of}"), Some(foot_of), ball);
        let thigh = if bird { 0.13 } else { 0.165 };
        m.put(Form::Limb(hip, thigh * r, knee, 0.088 * r), 0.09, top);
        let calf = knee.lerp(ankle, 0.3) - DVec3::Z * 0.02;
        // Nothing but skin and bone below the knee of a bird.
        let r = if bird { 0.55 * r } else { r };
        m.put(Form::Limb(knee, 0.086 * r, calf, 0.085 * r), 0.03, low);
        chain(m, 0.03);
        m.put(Form::Limb(calf, 0.085 * r, ankle, 0.052 * r), 0.03, low);
        chain(m, 0.02);
        m.put(
            Form::Limb(ankle, 0.054 * r, ball.with_y(0.055 * r), 0.055 * r),
            0.02,
            foot_of,
        );
        chain(m, 0.02);
        if !bird {
            foot(m, s, toe, ball, 0.068 * r, DVec3::Z);
        } else {
            // One toe points backwards, all are long and close round a branch.
            let pad = on(ball.x, 0.06 * r, ball.z);
            let ball = Form::Ellipsoid(pad, DVec3::new(0.075, 0.055, 0.085) * r, DQuat::IDENTITY);
            m.put(ball, 0.02, toe);
            for (k, a) in [0.0, 0.52, -0.52, PI].into_iter().enumerate() {
                let way = on(a.sin(), 0.0, a.cos());
                let tip = pad + way * r * if a == PI { 0.20 } else { 0.30 };
                let mid = pad.lerp(tip, 0.45);
                let grip = m.joint(format!("grip_{}_{of}", k + 1), Some(toe), mid);
                m.put(Form::Limb(pad, 0.05 * r, mid, 0.044 * r), 0.02, toe);
                m.put(Form::Limb(mid, 0.044 * r, tip, 0.036 * r), 0.02, grip);
                claw(m, s, tip, way, 0.032 * r, grip);
            }
        }
    }
}

fn arms(m: &mut Model, p: &Plan) {
    let s = p.s;
    let u = p.back.z.abs();
    let r = p.strong * lerp(0.62, 1.0, u) * s.arm.sqrt();
    let long = s.arm * lerp(0.36, 0.80, u);
    for pair in 0..s.arms / 2 {
        let down = pair as f64;
        let c = p.wide[0];
        let at = p.chest.0 + p.dir * c * lerp(0.1, 0.42, u) - p.dir * down * 0.85 * c
            + p.back * -c * lerp(0.35, 0.0, u);
        for (x, of) in sides() {
            let (names, end) = if pair == 0 {
                (["shoulder", "arm", "elbow", "hand"], of.to_owned())
            } else {
                // Not hands by name: what moves people finds the upper ones.
                (
                    ["blade", "upper", "fore", "palm"],
                    format!("{}_{of}", pair + 1),
                )
            };
            let root = at + DVec3::X * x * c * lerp(0.72, 1.12, u) * (1.0 - 0.08 * down);
            let elbow = root + on(0.20 * x, -0.86, lerp(-0.42, -0.10, u)) * 0.5 * long;
            let hand = elbow + on(0.02 * x, lerp(-0.30, -0.88, u), lerp(0.9, 0.42, u)) * 0.5 * long;
            let way = (hand - elbow).normalize();
            let blade = m.joint(
                format!("{}_{end}", names[0]),
                Some(p.chest.1),
                at.lerp(root, 0.35),
            );
            let upper = m.joint(format!("{}_{end}", names[1]), Some(blade), root);
            let fore = m.joint(format!("{}_{end}", names[2]), Some(upper), elbow);
            let palm = m.joint(format!("{}_{end}", names[3]), Some(fore), hand);
            m.put(
                Form::Ellipsoid(root, DVec3::splat(0.125 * r), DQuat::IDENTITY),
                0.10,
                blade,
            );
            m.put(Form::Limb(root, 0.105 * r, elbow, 0.064 * r), 0.05, upper);
            let bulge = elbow.lerp(hand, 0.3);
            m.put(Form::Limb(elbow, 0.064 * r, bulge, 0.070 * r), 0.02, fore);
            chain(m, 0.02);
            m.put(Form::Limb(bulge, 0.070 * r, hand, 0.040 * r), 0.02, fore);
            chain(m, 0.02);
            // The palm faces the body.
            let size = 0.046 * r;
            let mid = hand + way * size * 1.2;
            let across = DVec3::X.cross(way).normalize();
            let turn = DQuat::from_mat3(&DMat3::from_cols(across.cross(way), across, way));
            m.put(
                Form::Ellipsoid(mid, DVec3::new(0.60, 1.0, 1.35) * size, turn),
                0.5 * size,
                palm,
            );
            let thin = |r: f64| (r * size).max(p.least);
            for f in 0..4 {
                let (a, long) = if f == 0 {
                    (-0.95, 2.6)
                } else {
                    ((f64::from(f) - 2.0) * 0.30, 4.0)
                };
                let w = (way * f64::cos(a) - across * f64::sin(a)).normalize();
                let root = mid + w * size * if f == 0 { 0.5 } else { 0.9 };
                let knuckle = root + w * size * long * 0.5;
                let bent = (w - DVec3::X * x * 0.45).normalize();
                let tip = knuckle + bent * size * long * 0.5;
                let j = m.joint(format!("finger_{}_{end}", f + 1), Some(palm), root);
                m.put(
                    Form::Limb(root, thin(0.40), knuckle, thin(0.36)),
                    0.10 * size,
                    j,
                );
                m.put(
                    Form::Limb(knuckle, thin(0.36), tip, thin(0.29)),
                    0.10 * size,
                    j,
                );
                chain(m, 0.05 * size);
                claw(m, s, tip, bent, 0.27 * size, j);
            }
        }
    }
}

/// Four legs, with the joints an animal has.
fn trot(m: &mut Model, p: &Plan) {
    let s = p.s;
    let r = p.strong * s.leg.sqrt();
    let h = p.hips.0.y;
    let (fore, aft) = (p.chest.0.z, p.hips.0.z);
    for (x, of) in sides() {
        let out = p.wide[0] * 0.86 * x;
        let at = |y: f64, z: f64| on(out, y * h, fore + z);
        let q = [
            on(out * 0.7, h + p.wide[0] * 0.55, fore - 0.08),
            at(0.80, 0.10),
            at(0.49, -0.08),
            at(0.19, 0.0),
            on(out, 0.055 * r, fore + 0.03),
        ];
        let shoulder = m.joint(format!("shoulder_{of}"), Some(p.chest.1), q[0]);
        let arm = m.joint(format!("arm_{of}"), Some(shoulder), q[1]);
        let elbow = m.joint(format!("elbow_{of}"), Some(arm), q[2]);
        let wrist = m.joint(format!("wrist_{of}"), Some(elbow), q[3]);
        let paw = m.joint(format!("paw_{of}"), Some(wrist), q[4]);
        m.put(Form::Limb(q[0], 0.09 * r, q[1], 0.135 * r), 0.12, shoulder);
        m.put(Form::Limb(q[1], 0.13 * r, q[2], 0.088 * r), 0.07, arm);
        m.put(Form::Limb(q[2], 0.088 * r, q[3], 0.060 * r), 0.03, elbow);
        chain(m, 0.035);
        m.put(
            Form::Limb(q[3], 0.062 * r, q[4].with_y(0.075 * r), 0.062 * r),
            0.02,
            wrist,
        );
        chain(m, 0.02);
        foot(m, s, paw, q[4], 0.075 * r, DVec3::Z);

        let out = p.wide[1] * 0.80 * x;
        let at = |y: f64, z: f64| on(out, y * h, aft + z);
        let q = [
            at(0.94, 0.02),
            at(0.53, 0.17),
            at(0.25, -0.13),
            on(out, 0.055 * r, aft - 0.05),
        ];
        let thigh = m.joint(format!("thigh_{of}"), Some(p.hips.1), q[0]);
        let knee = m.joint(format!("knee_{of}"), Some(thigh), q[1]);
        let hock = m.joint(format!("hock_{of}"), Some(knee), q[2]);
        let back = m.joint(format!("foot_{of}"), Some(hock), q[3]);
        m.put(Form::Limb(q[0], 0.175 * r, q[1], 0.102 * r), 0.10, thigh);
        m.put(Form::Limb(q[1], 0.100 * r, q[2], 0.058 * r), 0.03, knee);
        chain(m, 0.04);
        m.put(
            Form::Limb(q[2], 0.060 * r, q[3].with_y(0.075 * r), 0.060 * r),
            0.02,
            hock,
        );
        chain(m, 0.025);
        foot(m, s, back, q[3], 0.078 * r, DVec3::Z);
    }
}

/// Three pairs or more: up from the body and down again far out.
fn crawl(m: &mut Model, p: &Plan, pairs: usize) {
    let s = p.s;
    let r = p.strong * s.leg.sqrt();
    let c = p.wide[0];
    let (front, end) = (p.chest.0 + p.dir * 0.75 * c, p.hips.0.lerp(p.chest.0, 0.30));
    for k in 0..pairs {
        let t = k as f64 / (pairs - 1).max(1) as f64;
        let a = lerp(0.95, -0.95, t);
        // The middle ones shorter.
        let long = s.leg * (0.82 + 0.25 * (2.0 * t - 1.0).powi(2));
        let mid = front.lerp(end, t);
        let joint = if t < 0.6 { p.chest.1 } else { p.spine };
        for (x, of) in sides() {
            let way = on(a.cos() * x, 0.0, a.sin());
            let root = mid + on(0.72 * c * x, -0.15 * c, 0.0);
            let knee = root + way * 0.46 * long + DVec3::Y * 0.52 * long;
            let ankle = (root + way * 0.86 * long).with_y(0.30 * long);
            let tip = (root + way * 1.04 * long).with_y(0.018 * r);
            let of = |n: &str| format!("leg_{}_{n}{of}", k + 1);
            let top = m.joint(of(""), Some(joint), root);
            let low = m.joint(of("knee_"), Some(top), knee);
            let shin = m.joint(of("shin_"), Some(low), ankle);
            let end = m.joint(of("tip_"), Some(shin), tip);
            m.put(Form::Limb(root, 0.075 * r, knee, 0.050 * r), 0.05, top);
            m.put(Form::Limb(knee, 0.050 * r, ankle, 0.033 * r), 0.01, low);
            chain(m, 0.02);
            m.put(Form::Limb(ankle, 0.033 * r, tip, 0.018 * r), 0.01, shin);
            chain(m, 0.01);
            m.held.push((
                Form::Ellipsoid(tip, DVec3::splat(0.012 * r), DQuat::IDENTITY),
                end,
                0.004,
            ));
        }
    }
}

/// Limbs of one's own. Those that begin off the body, with how far off.
fn own(m: &mut Model, s: &Spec, size: f64) -> Vec<Apart> {
    let mut apart = Vec::new();
    for l in &s.limbs {
        let Some(on) = m.joints.iter().position(|j| j.name == l.on) else {
            continue;
        };
        let base = m.joints[on].at;
        let ways: &[(f64, &str)] = if l.mirror {
            &[(1.0, "_l"), (-1.0, "_r")]
        } else {
            &[(1.0, "")]
        };
        for (x, end) in ways {
            let at: Vec<(DVec3, f64)> = l
                .points
                .iter()
                .map(|(p, r)| {
                    let p = base * DVec3::new(if l.mirror { 0.0 } else { 1.0 }, 1.0, 1.0)
                        + *p * DVec3::new(*x, 1.0, 1.0) / size;
                    (p, r / size)
                })
                .collect();
            let off = m.out(at[0].0).1 - at[0].1;
            if off > 0.0 && *x > 0.0 {
                apart.push(Apart {
                    limb: l.name.clone(),
                    off: off * size,
                    joint: (base * size).to_array(),
                });
            }
            let mut up = on;
            for (k, w) in at.windows(2).enumerate() {
                let [(a, ra), (b, rb)] = [w[0], w[1]];
                up = m.joint(format!("{}_{}{end}", l.name, k + 1), Some(up), a);
                let form = Form::Limb(a, ra, b, rb);
                m.put(form, if k == 0 { ra * 0.8 } else { ra.min(rb) * 0.3 }, up);
                if let Some(c) = l.color {
                    m.color(wider(form, 1.06), 0.3 * ra.min(rb), c, false);
                }
            }
        }
    }
    apart
}

fn wider(form: Form, by: f64) -> Form {
    match form {
        Form::Ellipsoid(c, r, q) => Form::Ellipsoid(c, r * by, q),
        Form::Limb(a, ra, b, rb) => Form::Limb(a, ra * by, b, rb * by),
    }
}

/// Bones of the wings, and the skin between them.
fn wings(m: &mut Model, p: &Plan) -> Graft {
    let s = p.s;
    let mut out = Graft::default();
    if s.wings <= 0.0 {
        return out;
    }
    let u = p.back.z.abs();
    let c = p.wide[0];
    let w = 1.45 * s.wings;
    let o = s.wings_open;
    let root = p.chest.0 + p.back * 0.80 * c - p.dir * 0.15 * c;
    // Ways when folded and when spread.
    let way = |x: f64, a: [f64; 3], b: [f64; 3]| {
        let v = DVec3::from_array(a)
            .normalize()
            .lerp(DVec3::from_array(b).normalize(), o);
        let v = v.normalize_or(DVec3::Y);
        on(v.x * x, v.y, v.z)
    };
    for (x, of) in sides() {
        let a = root + DVec3::X * 0.42 * c * x;
        let e = a + way(x, [0.25, 0.60, -0.75], [0.80, 0.42, -0.42]) * 0.42 * w;
        let h = e + way(x, [0.12, 0.62, 0.70], [0.80, 0.42, 0.35]) * 0.55 * w;
        let arm = m.joint(format!("wing_{of}"), Some(p.chest.1), a);
        let fore = m.joint(format!("wing_fore_{of}"), Some(arm), e);
        let hand = m.joint(format!("wing_fan_{of}"), Some(fore), h);
        let r = 0.052 * s.wings.sqrt() * p.strong;
        let skin = |_: f64| s.color.map(|v| v * 0.8);
        let inside = a - (p.back * 0.5 + p.dir * 0.1) * c;
        let bone = |a: DVec3, ra: f64, b: DVec3, rb: f64| -> Vec<(DVec3, f64)> {
            (0..=8)
                .map(|i| {
                    let t = f64::from(i) / 8.0;
                    (a.lerp(b, t), lerp(ra, rb, step(0.0, 1.0, t)))
                })
                .collect()
        };
        let mut upper = vec![(inside, r * 2.0)];
        upper.extend(bone(a, r * 1.5, e, r * 0.85));
        m.hard.horn(&upper, skin, arm);
        m.hard.horn(&bone(e, r * 0.9, h, r * 0.62), skin, fore);
        for (at, r, j) in [(e, r * 0.92, fore), (h, r * 0.72, hand)] {
            m.hard.ball(at, DVec3::splat(r), DQuat::IDENTITY, j, skin);
        }
        if s.claws > 0.0 {
            let up = (h - e).normalize();
            let line: Vec<_> = (0..=7)
                .map(|i| {
                    let t = f64::from(i) / 7.0;
                    let at = h + (up + DVec3::Z * 0.6 * t) * r * 4.0 * s.claws * t;
                    (at, r * 0.55 * (1.0 - t.powf(1.4)).max(0.05))
                })
                .collect();
            m.hard.horn(&line, |t| horn_color(s, t), hand);
        }
        // From the front finger to the one nearest to the body.
        const FOLDED: [[f64; 3]; 4] = [
            [0.10, -0.42, -0.90],
            [0.13, -0.50, -0.86],
            [0.15, -0.60, -0.80],
            [0.16, -0.72, -0.70],
        ];
        const SPREAD: [[f64; 3]; 4] = [
            [0.96, 0.05, -0.28],
            [0.78, -0.06, -0.62],
            [0.50, -0.15, -0.85],
            [0.16, -0.20, -0.96],
        ];
        const LONG: [f64; 4] = [1.05, 1.02, 0.92, 0.80];
        let fingers: Vec<(Vec<DVec3>, usize)> = (0..4)
            .map(|f| {
                let d = way(x, FOLDED[f], SPREAD[f]);
                let j = m.joint(format!("wing_{}_{of}", f + 1), Some(hand), h);
                let long = LONG[f] * w;
                // Bent a little inwards.
                let bow = on(0.0, 0.10, -0.06) * long;
                let line: Vec<DVec3> = (0..=RIB)
                    .map(|i| {
                        let t = i as f64 / RIB as f64;
                        h + d * long * t + bow * (PI * t).sin() * 0.5 - DVec3::Y * 0.05 * t * t
                    })
                    .collect();
                let tube: Vec<_> = line
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (*p, r * 0.42 * (1.0 - 0.8 * i as f64 / RIB as f64)))
                    .collect();
                m.hard.horn(&tube, skin, j);
                m.joint(format!("wing_tip_{}_{of}", f + 1), Some(j), line[RIB]);
                (line, j)
            })
            .collect();
        let paint_of = |t: f64, v: f64| {
            // Darker along the bones, lighter where it is thin.
            let near = 1.0 - (2.0 * v - 1.0).powi(2);
            paint(
                s.wing_color
                    .map(|c| c * (0.62 + 0.38 * near * step(0.0, 0.5, t))),
            )
        };
        let hold = |all: &[(usize, f64)]| -> Weights {
            let sum: f64 = all.iter().map(|w| w.1).sum();
            let keep = all.iter().filter(|w| w.1 > 1e-3 * sum);
            keep.map(|w| (w.0 as u8, w.1 / sum)).collect()
        };
        for pair in fingers.windows(2) {
            let ((a, ja), (b, jb)) = (&pair[0], &pair[1]);
            let first = out.points.len() as u32;
            for i in 0..=RIB {
                for k in 0..=WEB {
                    let v = k as f64 / WEB as f64;
                    let t = i as f64 / RIB as f64 * (1.0 - 0.20 * (PI * v).sin());
                    let p = along(a, t).lerp(along(b, t), v);
                    let sag = 0.05 * w * t * (PI * v).sin();
                    out.points.push(p - DVec3::Y * sag);
                    out.weights.push(hold(&[(*ja, 1.0 - v), (*jb, v)]));
                    out.colors.push(paint_of(t, v));
                }
            }
            sheet(&mut out, first);
        }
        // From the last finger over the arm to the body.
        let (last, jl) = &fingers[3];
        let end = p.hips.0 + p.back * p.wide[1] * 0.55 + DVec3::X * 0.55 * p.wide[1] * x
            - p.dir * 0.1 * p.wide[1] * (1.0 - u);
        let lead = [h, h.lerp(e, 0.5), e, e.lerp(a, 0.5), a];
        let first = out.points.len() as u32;
        for i in 0..=RIB {
            for k in 0..=WEB {
                let (t, v) = (i as f64 / RIB as f64, k as f64 / WEB as f64);
                let from = along(&lead, v);
                let to = last[RIB].lerp(end, v);
                let scallop = 1.0 - 0.24 * (PI * v).sin();
                // Along the finger on one side, down the back on the other.
                let line = from.lerp(to, t * scallop);
                let at = line + (along(last, t) - h.lerp(last[RIB], t)) * (1.0 - v);
                let sag = 0.07 * w * (PI * t).sin() * (PI * v).sin();
                out.points.push(at - DVec3::Y * sag);
                out.colors.push(paint_of(t, v));
                let free = t.sqrt();
                let (f, b) = ((1.0 - v).powi(2), v.powi(2));
                // Beside the finger it goes with nothing but that.
                let off = step(0.0, 0.18, v);
                let bone = ((1.0 - free) + 2.0 * v * (1.0 - v) * free) * off;
                let (ja, je) = if v > 0.5 { (arm, fore) } else { (fore, arm) };
                let share = 1.0 - (2.0 * v - 1.0).abs().powf(0.5) * 0.5 - 0.5;
                let own = f * free + (1.0 - free) * (1.0 - off);
                out.weights.push(hold(&[
                    (*jl, own),
                    (ja, bone * (1.0 - share)),
                    (je, bone * share),
                    (held(v * t, p), b * free),
                ]));
            }
        }
        sheet(&mut out, first);
    }
    out
}

/// What holds the inner edge so far down the back.
fn held(down: f64, p: &Plan) -> usize {
    match down {
        d if d < 0.35 => p.chest.1,
        d if d < 0.8 => p.spine,
        _ => p.hips.1,
    }
}

/// Points along a finger, and across the skin between two.
const RIB: usize = 14;
const WEB: usize = 8;

fn along(line: &[DVec3], t: f64) -> DVec3 {
    let at = t.clamp(0.0, 1.0) * (line.len() - 1) as f64;
    let i = (at as usize).min(line.len() - 2);
    line[i].lerp(line[i + 1], at - i as f64)
}

/// Joins the last points of a wing to a piece of skin.
fn sheet(out: &mut Graft, first: u32) {
    let row = WEB as u32 + 1;
    for i in 0..RIB as u32 {
        for k in 0..WEB as u32 {
            let a = first + i * row + k;
            out.faces.push([a, a + 1, a + 1 + row, a + row]);
        }
    }
}

/// Where no suit reaches.
const BARE: [&str; 9] = [
    "neck_2", "head", "jaw", "hand", "palm", "finger", "foot", "toe", "tail",
];

/// Clothes painted on, but for head, hands and feet, with dark edges.
fn dress(mesh: &mut Mesh, m: &Model, weights: &[Weights], cloth: Color) {
    let bare = |j: u8| {
        let name = &m.joints[usize::from(j)].name;
        BARE.iter().any(|b| name.starts_with(b))
    };
    for (c, w) in mesh.colors.iter_mut().zip(weights) {
        let skin: f64 = w.iter().filter(|w| bare(w.0)).map(|w| w.1).sum();
        let edge = step(0.22, 0.42, skin) * step(0.62, 0.5, skin);
        let on = paint(blend(cloth, cloth.map(|v| v * 0.2), edge));
        let on = Vec3::from_array(on);
        let much = step(0.62, 0.5, skin) as f32;
        *c = Vec3::from_array(*c).lerp(on, much).to_array();
    }
}

/// Lighter below with cross lines, darker above, stripes and spots.
fn color(mesh: &mut Mesh, s: &Spec, line: &[Place]) {
    let mut normals = vec![DVec3::ZERO; mesh.positions.len()];
    for (k, f) in mesh.faces.iter().enumerate() {
        let n = mesh.face_normal(k);
        for i in &f.indices {
            normals[*i as usize] += DVec3::new(n.x, n.y, n.z);
        }
    }
    let vec = |c: Color| Vec3::from_array(paint(c));
    let (base, belly, second) = (vec(s.color), vec(s.belly), vec(s.second));
    let own = std::mem::take(&mut mesh.colors);
    let plain = Vec3::splat(0.5);
    let colors = mesh
        .positions
        .iter()
        .zip(&normals)
        .enumerate()
        .map(|(i, (p, n))| {
            let p = DVec3::from_array(*p);
            let n = n.normalize_or(DVec3::Y);
            let near = |l: &&Place| (l.at.distance(p) / l.r.max(0.02), l.along);
            let l = line
                .iter()
                .min_by(|a, b| near(a).0.total_cmp(&near(b).0))
                .map(|l| (l, l.at.distance(p) / l.r.max(0.02)));
            let Some((l, far)) = l else {
                return base.to_array();
            };
            let trunk = step(1.9, 1.25, far);
            let rough = noise(p * 7.0, s.seed, None);
            let under = -n.dot(l.up) + 0.12 * rough;
            let mut c = base * (1.0 - 0.30 * step(0.2, 0.95, -under) as f32 * trunk as f32);
            let axis = |q: DVec3| {
                // Where it is along the line, between the places.
                let way = l.up.cross(DVec3::X);
                l.along - (q - l.at).dot(way)
            };
            let a = axis(p);
            if s.spots > 0.0 {
                let q = noise(p * 6.5, s.seed.wrapping_add(5), None)
                    + 0.4 * noise(p * 15.0, s.seed.wrapping_add(6), None);
                let least = lerp(0.55, -0.15, s.spots);
                c = c.lerp(second, step(least, least + 0.10, q) as f32);
            }
            if s.stripes > 0.0 {
                let at = lerp(p.y * 1.6, a, trunk);
                let wave = 0.16 * noise(p * 4.0, s.seed.wrapping_add(7), None);
                let band = (TAU * (at / 0.24 + wave * 2.0)).sin();
                let much = step(0.05, 0.45, band) * step(0.35, -0.25, under);
                c = c.lerp(second, (much * s.stripes) as f32);
            }
            let share = step(0.25, 0.62, under) * trunk;
            let gap = (a / 0.085).rem_euclid(1.0);
            let lines = if s.plumage.is_some() { 0.0 } else { 0.30 };
            let plates = 1.0 - lines * step(0.16, 0.0, gap.min(1.0 - gap)) * step(0.5, 1.0, share);
            c = c.lerp(belly * plates as f32, share as f32);
            c *= 1.0 + 0.10 * noise(p * 11.0, s.seed.wrapping_add(8), None) as f32;
            // What has a colour of its own keeps it.
            let given = own.get(i).map_or(plain, |c| Vec3::from_array(*c));
            let much = ((given - plain).abs().max_element() * 6.0).min(1.0);
            c.lerp(given, much).clamp(Vec3::ZERO, Vec3::ONE).to_array()
        });
    mesh.colors = colors.collect();
}

/// What one starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Dragon,
    Wyvern,
    Dinosaur,
    Lizard,
    Alien,
    Troll,
    Spider,
    Serpent,
    Bird,
    Owl,
    Griffin,
}

impl Spec {
    pub fn of(kind: Start) -> Self {
        let bone = [0.62, 0.52, 0.36];
        let dragon = Self {
            height: 2.6,
            legs: 4,
            arms: 0,
            upright: 0.0,
            leg: 1.0,
            arm: 1.0,
            body: 1.15,
            bulk: 1.0,
            rump: 1.0,
            neck: 1.15,
            neck_deg: 66.0,
            tail: 1.2,
            head: 1.0,
            muzzle: 1.1,
            jaws: 1.0,
            brow: 1.0,
            eyes: 2,
            eye: 1.0,
            suit: None,
            pupil: Eye::Slit,
            teeth: 1.0,
            ears: 0.0,
            horns: 4,
            horn: 1.2,
            spikes: 1.0,
            claws: 1.0,
            wings: 1.2,
            wings_open: 0.6,
            fur: 1.0,
            plumage: None,
            quills: false,
            beak: 0.0,
            fan: 0.0,
            fan_color: [0.10, 0.055, 0.03],
            beak_color: [0.62, 0.36, 0.04],
            head_color: None,
            leg_color: None,
            cover: Some(Cover::Scales),
            color: [0.20, 0.035, 0.022],
            belly: [0.50, 0.30, 0.13],
            second: [0.05, 0.012, 0.012],
            stripes: 0.0,
            spots: 0.0,
            eye_color: [0.85, 0.42, 0.03],
            horn_color: bone,
            wing_color: [0.42, 0.10, 0.045],
            limbs: Vec::new(),
            seed: 0,
        };
        match kind {
            Start::Dragon => dragon,
            Start::Wyvern => Self {
                height: 2.4,
                legs: 2,
                upright: 0.35,
                body: 0.95,
                bulk: 0.85,
                neck: 1.0,
                neck_deg: 60.0,
                tail: 1.25,
                wings: 1.6,
                horns: 2,
                color: [0.045, 0.085, 0.075],
                belly: [0.30, 0.33, 0.24],
                second: [0.015, 0.03, 0.03],
                wing_color: [0.10, 0.20, 0.17],
                ..dragon
            },
            Start::Dinosaur => Self {
                height: 4.2,
                legs: 2,
                arms: 2,
                arm: 0.62,
                upright: 0.12,
                bulk: 1.12,
                body: 1.05,
                neck: 0.42,
                neck_deg: 52.0,
                tail: 1.25,
                head: 1.45,
                muzzle: 1.45,
                jaws: 1.45,
                eye: 0.7,
                horns: 0,
                spikes: 0.0,
                wings: 0.0,
                cover: Some(Cover::Leather),
                color: [0.17, 0.135, 0.065],
                belly: [0.44, 0.38, 0.25],
                second: [0.05, 0.035, 0.018],
                stripes: 0.7,
                eye_color: [0.55, 0.36, 0.05],
                ..dragon
            },
            Start::Lizard => Self {
                height: 0.42,
                leg: 0.62,
                body: 1.3,
                bulk: 0.82,
                neck: 0.4,
                neck_deg: 30.0,
                tail: 1.35,
                head: 1.05,
                muzzle: 0.9,
                brow: 0.5,
                horns: 0,
                spikes: 0.7,
                wings: 0.0,
                claws: 0.8,
                teeth: 0.4,
                color: [0.07, 0.17, 0.035],
                belly: [0.45, 0.50, 0.24],
                second: [0.02, 0.05, 0.015],
                spots: 0.45,
                ..dragon
            },
            Start::Alien => Self {
                height: 1.7,
                legs: 2,
                arms: 2,
                upright: 1.0,
                bulk: 0.55,
                body: 0.92,
                neck: 0.8,
                tail: 0.0,
                head: 1.65,
                muzzle: 0.0,
                brow: 0.0,
                eyes: 2,
                eye: 1.9,
                suit: Some([0.12, 0.16, 0.24]),
                pupil: Eye::Round,
                teeth: 0.0,
                horns: 0,
                spikes: 0.0,
                claws: 0.0,
                wings: 0.0,
                cover: None,
                color: [0.24, 0.31, 0.25],
                belly: [0.40, 0.46, 0.38],
                second: [0.10, 0.17, 0.14],
                eye_color: [0.004, 0.004, 0.006],
                ..dragon
            },
            Start::Troll => Self {
                height: 2.7,
                legs: 2,
                arms: 2,
                upright: 0.86,
                leg: 0.72,
                arm: 1.3,
                bulk: 1.12,
                rump: 0.86,
                body: 1.05,
                neck: 0.4,
                tail: 0.0,
                head: 1.35,
                muzzle: 0.25,
                brow: 1.3,
                eye: 0.7,
                pupil: Eye::Round,
                ears: 1.5,
                horns: 2,
                horn: 0.5,
                spikes: 0.0,
                claws: 0.7,
                wings: 0.0,
                cover: Some(Cover::Leather),
                color: [0.115, 0.15, 0.085],
                belly: [0.26, 0.27, 0.18],
                second: [0.05, 0.07, 0.04],
                spots: 0.25,
                eye_color: [0.60, 0.30, 0.03],
                ..dragon
            },
            Start::Spider => Self {
                height: 0.5,
                legs: 8,
                body: 0.62,
                bulk: 0.82,
                rump: 2.1,
                neck: 0.0,
                neck_deg: 0.0,
                tail: 0.0,
                head: 1.25,
                muzzle: 0.0,
                brow: 0.0,
                eyes: 8,
                eye: 0.85,
                pupil: Eye::Round,
                horns: 0,
                spikes: 0.0,
                wings: 0.0,
                cover: Some(Cover::Fur),
                color: [0.05, 0.028, 0.018],
                belly: [0.10, 0.06, 0.035],
                second: [0.30, 0.12, 0.03],
                stripes: 0.8,
                eye_color: [0.01, 0.004, 0.004],
                ..dragon
            },
            Start::Bird => Self {
                height: 0.8,
                legs: 2,
                upright: 0.34,
                leg: 0.62,
                body: 0.72,
                bulk: 0.95,
                rump: 0.86,
                neck: 0.42,
                neck_deg: 62.0,
                tail: 0.16,
                head: 0.95,
                muzzle: 0.0,
                jaws: 0.62,
                brow: 0.9,
                eye: 0.95,
                pupil: Eye::Round,
                teeth: 0.0,
                horns: 0,
                spikes: 0.0,
                claws: 1.0,
                wings: 1.0,
                wings_open: 0.0,
                cover: None,
                plumage: Some(Plumage::Whole),
                quills: true,
                beak: 1.0,
                fan: 0.9,
                color: [0.085, 0.045, 0.022],
                belly: [0.16, 0.09, 0.045],
                second: [0.018, 0.011, 0.007],
                wing_color: [0.12, 0.066, 0.033],
                fan_color: [0.10, 0.055, 0.028],
                leg_color: Some([0.62, 0.38, 0.06]),
                eye_color: [0.72, 0.42, 0.05],
                horn_color: [0.06, 0.05, 0.045],
                ..dragon
            },
            Start::Owl => Self {
                height: 0.45,
                upright: 0.72,
                leg: 0.45,
                body: 0.78,
                bulk: 1.05,
                neck: 0.10,
                head: 1.75,
                brow: 0.35,
                eye: 1.5,
                beak: 0.5,
                wings: 0.70,
                fan: 0.55,
                color: [0.30, 0.19, 0.10],
                belly: [0.62, 0.52, 0.38],
                second: [0.06, 0.035, 0.02],
                wing_color: [0.27, 0.17, 0.09],
                fan_color: [0.27, 0.17, 0.09],
                leg_color: Some([0.50, 0.42, 0.30]),
                spots: 0.05,
                stripes: 0.8,
                eye_color: [0.85, 0.42, 0.02],
                beak_color: [0.10, 0.085, 0.07],
                ..Self::of(Start::Bird)
            },
            Start::Griffin => Self {
                height: 2.1,
                legs: 4,
                body: 1.05,
                neck: 0.85,
                neck_deg: 66.0,
                tail: 1.0,
                head: 1.15,
                muzzle: 0.0,
                jaws: 0.62,
                brow: 1.0,
                teeth: 0.0,
                ears: 0.9,
                horns: 0,
                spikes: 0.0,
                pupil: Eye::Round,
                wings: 1.35,
                wings_open: 0.0,
                cover: Some(Cover::Fur),
                fur: 0.8,
                plumage: Some(Plumage::Front),
                quills: true,
                beak: 1.05,
                color: [0.36, 0.21, 0.085],
                belly: [0.52, 0.36, 0.18],
                second: [0.03, 0.018, 0.01],
                head_color: Some([0.62, 0.50, 0.34]),
                wing_color: [0.20, 0.11, 0.05],
                leg_color: Some([0.55, 0.34, 0.06]),
                horn_color: [0.05, 0.045, 0.04],
                ..dragon
            },
            Start::Serpent => Self {
                height: 1.3,
                legs: 0,
                body: 1.5,
                bulk: 0.6,
                neck: 1.3,
                neck_deg: 82.0,
                tail: 1.2,
                head: 1.1,
                muzzle: 0.7,
                horns: 0,
                spikes: 0.0,
                wings: 0.0,
                color: [0.05, 0.12, 0.05],
                belly: [0.50, 0.47, 0.22],
                second: [0.012, 0.03, 0.014],
                stripes: 0.8,
                ..dragon
            },
        }
    }
}

//! Clothed people from a few numbers: sex, age, build, features, hair and clothes in,
//! skinned meshes with a skeleton and face shapes out. Metres, Y up, facing +Z, feet at 0.

pub mod animal;
mod data;
mod hair;
mod head;
pub mod look;
mod muzzle;
mod near;
mod sheet;
mod shoes;
mod teeth;
mod wear;

pub use hair::HairStyle;
pub use look::Surface;
pub use sheet::Weights;
pub use wear::{Bottom, Shoes, Top};

use data::{data, Data};
use engine3d_geometry::Mesh;
use glam::{DQuat, DVec3};
use sheet::Sheet;

/// Linear red, green and blue.
pub type Color = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beard {
    None,
    Stubble,
    Full,
}

/// Everything about a person. Colours are linear.
#[derive(Debug, Clone)]
pub struct Look {
    /// 0 female, 1 male; between is between.
    pub sex: f64,
    /// Years, 3 to 95.
    pub age: f64,
    /// -1 to 1.
    pub weight: f64,
    pub muscle: f64,
    /// Shares of African, Asian and European features.
    pub features: [f64; 3],
    /// Metres; as the others say when none.
    pub height: Option<f64>,
    pub skin: Color,
    pub eyes: Color,
    pub hair: HairStyle,
    pub hair_color: Color,
    pub beard: Beard,
    pub top: Top,
    pub top_color: Color,
    pub bottom: Bottom,
    pub bottom_color: Color,
    pub shoes: Shoes,
    pub shoe_color: Color,
    pub seed: u64,
}

pub struct Joint {
    pub name: String,
    pub parent: Option<usize>,
    /// Where it is when the meshes are as made: no joint turned.
    pub at: DVec3,
    /// How it is turned, within its parent, when standing at ease.
    pub ease: DQuat,
}

pub struct Part {
    pub name: &'static str,
    pub mesh: Mesh,
    /// Joint and share, for each point.
    pub weights: Vec<Weights>,
    /// How far each point moves with a face shape.
    pub shapes: Vec<(String, Vec<[f32; 3]>)>,
    pub color: Color,
    pub roughness: f64,
    pub double_sided: bool,
    pub surface: Surface,
}

pub struct Person {
    pub joints: Vec<Joint>,
    pub parts: Vec<Part>,
    /// How much higher the hips are when standing at ease.
    pub lift: f64,
    /// From the ground to the top of the head, without hair.
    pub height: f64,
}

/// The names of the face shapes.
pub const FACE: [&str; 12] = [
    "blink_l",
    "blink_r",
    "wide",
    "brows_up",
    "brows_down",
    "brows_worry",
    "smile",
    "frown",
    "open",
    "oo",
    "press",
    "sneer",
];

/// A person's body, before clothes.
pub(crate) struct Body<'a> {
    pub data: &'a Data,
    pub points: Vec<DVec3>,
    pub size: f64,
}

pub(crate) fn step(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn blend(a: Color, b: Color, t: f64) -> Color {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

pub(crate) fn paint(c: Color) -> [f32; 3] {
    c.map(|v| v.clamp(0.0, 1.0) as f32)
}

impl Body<'_> {
    pub fn at(&self, name: &str) -> DVec3 {
        self.points[self.data.point(name)]
    }

    fn share(&self, w: &Weights, of: &[usize]) -> f64 {
        w.iter()
            .filter(|w| of.contains(&usize::from(w.0)))
            .map(|w| w.1)
            .sum()
    }

    fn bones(&self, side: &str, first: &str) -> Vec<usize> {
        let all = &self.data.bones;
        let start = all.iter().position(|b| *b == format!("{first}_{side}"));
        let start = start.unwrap_or(0);
        let below = |k: &usize| {
            let mut at = Some(*k);
            while let Some(a) = at {
                if a == start {
                    return true;
                }
                at = self.data.parents[a];
            }
            false
        };
        (0..all.len()).filter(below).collect()
    }

    /// How much of a point the arms carry, and the legs.
    pub fn limbs(&self) -> impl Fn(&Weights) -> (f64, f64) + '_ {
        let of = |n| {
            let mut b = self.bones("l", n);
            b.extend(self.bones("r", n));
            b
        };
        let (arms, legs) = (of("arm"), of("hip"));
        move |w| (self.share(w, &arms), self.share(w, &legs))
    }

    /// 0 at the first joint of a limb, 1 at the second, 2 at the third.
    pub fn along(&self, p: DVec3, joints: [&str; 3]) -> f64 {
        let side = if p.x >= 0.0 { "l" } else { "r" };
        let [a, b, c] = joints.map(|j| self.at(&format!("{j}_{side}")));
        let on = |a: DVec3, b: DVec3| (p - a).dot(b - a) / (b - a).length_squared();
        on(a, b).min(1.0) + on(b, c).max(0.0)
    }

    pub fn along_arm(&self, p: DVec3) -> f64 {
        self.along(p, ["arm", "elbow", "hand"])
    }

    pub fn along_leg(&self, p: DVec3) -> f64 {
        self.along(p, ["hip", "knee", "foot"])
    }

    /// Some of the faces, as a sheet of its own, with the number each point had.
    pub fn sheet(&self, group: &str, keep: impl Fn(usize) -> bool) -> (Sheet, Vec<u32>) {
        let mut to = vec![u32::MAX; self.points.len()];
        let (mut s, mut from) = (Sheet::default(), Vec::new());
        for k in self.data.group(group).filter(|k| keep(*k)) {
            let f = self.data.faces[k].map(|i| {
                let at = &mut to[i as usize];
                if *at == u32::MAX {
                    *at = from.len() as u32;
                    from.push(i);
                    s.points.push(self.points[i as usize]);
                    s.weights.push(self.data.weights[i as usize].clone());
                }
                *at
            });
            s.faces.push(f.to_vec());
            s.uvs.push(self.data.uvs[k].to_vec());
            s.paint.push([1.0; 3]);
        }
        (s, from)
    }

    /// How far points of the data move with each face shape.
    pub fn shapes(&self, from: &[u32]) -> Vec<(String, Vec<[f32; 3]>)> {
        let of = |name: &&str| {
            let d = self.data.shape(&format!("face-{name}"));
            let size = self.size as f32;
            let by = from.iter().map(|i| d[*i as usize].map(|v| v * size));
            ((*name).to_owned(), by.collect())
        };
        FACE.iter().map(of).collect()
    }
}

/// The value at a place on a line through points.
fn along(line: &[(f64, f64)], x: f64) -> f64 {
    let k = line.partition_point(|p| p.0 < x).clamp(1, line.len() - 1);
    let (a, b) = (line[k - 1], line[k]);
    a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
}

/// How tall people of an age are, metres, some more and some less.
fn usual_height(look: &Look) -> f64 {
    const GIRLS: [(f64, f64); 9] = [
        (1.0, 0.75),
        (3.0, 0.95),
        (5.0, 1.09),
        (8.0, 1.27),
        (10.0, 1.38),
        (12.0, 1.51),
        (14.0, 1.60),
        (17.0, 1.64),
        (60.0, 1.64),
    ];
    const BOYS: [(f64, f64); 9] = [
        (1.0, 0.76),
        (3.0, 0.96),
        (5.0, 1.10),
        (8.0, 1.28),
        (10.0, 1.38),
        (12.0, 1.49),
        (14.0, 1.64),
        (18.0, 1.77),
        (60.0, 1.77),
    ];
    let [girl, boy] = [GIRLS, BOYS].map(|l| along(&l, look.age));
    let usual = girl + (boy - girl) * look.sex.clamp(0.0, 1.0);
    // Two dice: far from the usual is rare.
    let dice = |n| engine3d_geometry::noise::random([n, 41, 7], look.seed) - 0.5;
    usual * (1.0 + 0.07 * (dice(1) + dice(2))) - 0.0012 * (look.age - 60.0).max(0.0)
}

/// How much of each body shape makes this person.
fn shares(look: &Look) -> Vec<(String, f64)> {
    // The years the four ages of the data stand for.
    const AGES: [(&str, f64); 4] = [
        ("baby", 1.0),
        ("child", 10.0),
        ("young", 25.0),
        ("old", 90.0),
    ];
    let age = look.age.clamp(1.0, 90.0);
    let next = AGES.iter().position(|a| age <= a.1).unwrap_or(3).max(1);
    let (lo, hi) = (AGES[next - 1], AGES[next]);
    let t = (age - lo.1) / (hi.1 - lo.1);
    // The body is grown up long before 25.
    let t = if lo.0 == "child" {
        along(
            &[
                (10.0, 0.0),
                (13.0, 0.4),
                (16.0, 0.85),
                (18.0, 0.96),
                (25.0, 1.0),
            ],
            age,
        )
    } else {
        t
    };
    let sum: f64 = look.features.iter().sum::<f64>().max(1e-9);
    // At rest the data looks stern.
    let mut out = vec![("face-smile".to_owned(), 0.16)];
    for (sex, a) in [("female", 1.0 - look.sex), ("male", look.sex)] {
        for ((name, _), b) in [(lo, 1.0 - t), (hi, t)] {
            let s = a * b;
            let of = |k: &str| format!("{sex}-{name}{k}");
            out.push((of(""), s));
            out.push((of("-fat"), s * look.weight.max(0.0)));
            out.push((of("-thin"), s * (-look.weight).max(0.0)));
            out.push((of("-strong"), s * look.muscle.max(0.0)));
            out.push((of("-weak"), s * (-look.muscle).max(0.0)));
            for (k, r) in ["-african", "-asian", "-caucasian"]
                .iter()
                .zip(look.features)
            {
                out.push((of(k), s * r / sum));
            }
        }
    }
    out
}

/// Turns within the parent that let the arms hang and put the feet under the hips, and how far
/// that lets the feet down.
fn at_ease(body: &Body) -> (Vec<DQuat>, f64) {
    let bones = &body.data.bones;
    let mut down = 0.0;
    let mut world = vec![DQuat::IDENTITY; bones.len()];
    for (side, out) in [("l", 1.0), ("r", -1.0)] {
        let id = |n: &str| {
            bones
                .iter()
                .position(|b| *b == format!("{n}_{side}"))
                .unwrap_or(0)
        };
        let at = |n: &str| body.at(&format!("{n}_{side}"));
        let arc = |a: &str, b: &str, to: DVec3| {
            DQuat::from_rotation_arc((at(b) - at(a)).normalize(), to.normalize())
        };
        let arm = arc("arm", "elbow", DVec3::new(0.2 * out, -1.0, -0.03));
        let elbow = arc("elbow", "hand", DVec3::new(0.08 * out, -1.0, 0.2));
        // The collar bone comes down a little with the arm.
        let shoulder = DQuat::IDENTITY.slerp(arm, 0.3);
        let set = [("shoulder", shoulder), ("arm", arm), ("elbow", elbow)];
        for (n, q) in set {
            world[id(n)] = q;
        }
        // The whole leg turns at the hip; the foot stays level.
        let leg = at("foot") - at("hip");
        let to = DVec3::new(0.035 * out, -1.0, leg.z / -leg.y);
        let hip = DQuat::from_rotation_arc(leg.normalize(), to.normalize());
        down = leg.y - (hip * leg).y;
        (world[id("hip")], world[id("knee")]) = (hip, hip);
        for k in body.bones(side, "hand") {
            world[k] = elbow;
        }
    }
    let local = |(k, q): (usize, &DQuat)| {
        let up = body.data.parents[k].map_or(DQuat::IDENTITY, |p| world[p]);
        (up.inverse() * *q).normalize()
    };
    (world.iter().enumerate().map(local).collect(), down)
}

/// Makes a person.
pub fn person(look: &Look) -> Person {
    let data = data();
    let mut body = Body {
        data,
        points: data.mixed(&shares(look)),
        size: 1.0,
    };
    let sole = if matches!(look.shoes, Shoes::Barefoot | Shoes::Sandals) {
        "body"
    } else {
        "suit"
    };
    let suit = data.group(sole).flat_map(|k| data.faces[k]);
    let low = suit
        .map(|i| body.points[i as usize].y)
        .fold(f64::MAX, f64::min);
    let top = data.group("body").flat_map(|k| data.faces[k]);
    let top = top
        .map(|i| body.points[i as usize].y)
        .fold(f64::MIN, f64::max);
    let tall = top - low;
    let high = look.height.unwrap_or_else(|| usual_height(look));
    body.size = (high - look.shoes.sole()) / tall;
    let ground = DVec3::new(0.0, look.shoes.sole() - low * body.size, 0.0);
    for p in &mut body.points {
        *p = *p * body.size + ground;
    }
    head::fit_mouth(&mut body);
    let mut parts = Vec::new();
    let clothes = wear::clothes(&body, look);
    head::parts(&body, look, &mut parts);
    let over = matches!(look.hair, HairStyle::Bob | HairStyle::Long);
    let solid = near::Near::new(&body, &clothes, over);
    let mut loose = hair::parts(&body, look, &solid, &mut parts);
    parts.extend(clothes);
    if wear::skirted(look) {
        if let Some(p) = parts.iter_mut().find(|p| p.name == "bottom") {
            let first = data.bones.len() + loose.len();
            loose.extend(wear::hang(p, &body, first));
        }
    }
    // What is missing from one would pull a point back to where the walk began.
    for w in parts.iter_mut().flat_map(|p| &mut p.weights) {
        let sum: f64 = w.iter().map(|w| w.1).sum();
        w.iter_mut().for_each(|w| w.1 /= sum);
    }
    let (ease, lift) = at_ease(&body);
    let joints = data.bones.iter().zip(ease).enumerate();
    let joints = joints.map(|(k, (name, ease))| Joint {
        name: name.clone(),
        parent: data.parents[k],
        at: body.at(name),
        ease,
    });
    let hair = loose.into_iter().map(|l| Joint {
        name: l.name,
        parent: Some(l.parent),
        at: l.at,
        ease: DQuat::IDENTITY,
    });
    Person {
        joints: joints.chain(hair).collect(),
        parts,
        lift,
        height: tall * body.size + look.shoes.sole(),
    }
}

//! Four-legged animals: one table of proportions for each kind, made into a single smooth skin
//! over a skeleton. Lengths are shares of the height at the shoulder.
//!
//! Built standing, looking along +Z with their left at +X; the ground is y = 0.

#[path = "creature.rs"]
pub mod creature;
#[path = "features.rs"]
mod features;

use crate::hair::ridge;
use crate::look::{window, Surface};
use crate::muzzle::{Lips, Sides};
use crate::sheet::Sheet;
use crate::{blend, paint, step, Color, Joint, Part, Weights};
use engine3d_geometry::noise::random;
use engine3d_geometry::sculpt::{field, sculpt, Form, Part as Clay};
use engine3d_geometry::{Face, Mesh};
use glam::{DQuat, DVec3};
use std::f64::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dog,
    Cat,
    Fox,
    Horse,
    Cow,
    Deer,
}

#[derive(Debug, Clone)]
pub struct Look {
    pub kind: Kind,
    /// Metres at the shoulder; as usual for the kind when none.
    pub height: Option<f64>,
    /// -1 (thin) to 1 (heavy).
    pub weight: f64,
    pub color: Option<Color>,
    /// Of belly, throat, muzzle and paws.
    pub second: Option<Color>,
    /// How much of the back has patches of the second colour, 0..1.
    pub patches: Option<f64>,
    /// How dark the stripes of a tabby are, 0..1.
    pub stripes: Option<f64>,
    pub eyes: Option<Color>,
    /// Of the mane and the long hair of the tail.
    pub mane: Option<Color>,
    /// Length of the fur, 1 as usual for the kind, 0 none.
    pub fur: f64,
    /// Of cow and deer.
    pub horns: bool,
    pub seed: u64,
}

pub struct Animal {
    pub joints: Vec<Joint>,
    pub parts: Vec<Part>,
    pub height: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Ears {
    Hanging,
    Pointed,
    Leaf,
}

/// Points are `[y, z]`; the z of a leg counts from its place on the back.
struct Build {
    height: f64,
    /// Between the shoulders and the hips.
    back: f64,
    /// Middle and half sizes.
    chest: ([f64; 2], [f64; 3]),
    waist: ([f64; 2], [f64; 3]),
    rump: ([f64; 2], [f64; 3]),
    /// Out from the middle.
    front_x: f64,
    hind_x: f64,
    /// Top of the shoulder blade, shoulder, elbow, wrist, foot.
    front: [[f64; 2]; 5],
    front_r: [f64; 4],
    /// Hip, knee, hock, foot.
    hind: [[f64; 2]; 4],
    hind_r: [f64; 4],
    hoof: bool,
    /// Base and end, from the shoulders.
    neck: [[f64; 2]; 2],
    neck_r: [f64; 2],
    /// Radius of the skull.
    skull: f64,
    /// Length of the muzzle from the middle of the skull, and its two radii.
    muzzle: f64,
    muzzle_r: [f64; 2],
    /// How far the nose hangs, in degrees.
    nose_down: f64,
    ears: Ears,
    ear: f64,
    /// Length, radius at the root and near the end, and degrees below level at the root and end.
    tail: f64,
    tail_r: [f64; 2],
    tail_down: [f64; 2],
    eye: f64,
    /// How long the teeth are: 1 as usual, 0 none.
    teeth: f64,
    /// How thick the line of the lips is.
    lip: f64,
    /// Length of the fur on the back and on the tail.
    fur: [f64; 2],
    color: Color,
    second: Color,
    nose: Color,
    eyes: Color,
    patches: f64,
}

fn build(kind: Kind) -> Build {
    let dog = Build {
        height: 0.56,
        back: 0.86,
        chest: ([0.715, -0.13], [0.15, 0.225, 0.27]),
        waist: ([0.745, 0.0], [0.125, 0.15, 0.30]),
        rump: ([0.775, 0.05], [0.135, 0.155, 0.19]),
        front_x: 0.105,
        hind_x: 0.105,
        front: [
            [0.93, -0.06],
            [0.66, 0.09],
            [0.49, -0.05],
            [0.17, -0.02],
            [0.045, 0.02],
        ],
        front_r: [0.105, 0.075, 0.043, 0.04],
        hind: [[0.79, 0.02], [0.50, 0.13], [0.235, -0.12], [0.045, -0.06]],
        hind_r: [0.135, 0.075, 0.035, 0.036],
        hoof: false,
        neck: [[0.83, 0.05], [1.10, 0.23]],
        neck_r: [0.135, 0.09],
        skull: 0.098,
        muzzle: 0.205,
        muzzle_r: [0.07, 0.052],
        nose_down: 14.0,
        ears: Ears::Hanging,
        ear: 0.15,
        tail: 0.62,
        tail_r: [0.04, 0.018],
        tail_down: [35.0, -10.0],
        eye: 0.024,
        teeth: 1.0,
        lip: 0.010,
        fur: [0.026, 0.045],
        color: [0.62, 0.36, 0.13],
        second: [0.82, 0.66, 0.44],
        nose: [0.015, 0.012, 0.012],
        eyes: [0.10, 0.04, 0.012],
        patches: 0.0,
    };
    match kind {
        Kind::Dog => dog,
        Kind::Fox => Build {
            height: 0.38,
            back: 0.98,
            chest: ([0.71, -0.13], [0.14, 0.19, 0.28]),
            neck: [[0.80, 0.05], [1.02, 0.23]],
            neck_r: [0.135, 0.1],
            skull: 0.105,
            muzzle: 0.235,
            muzzle_r: [0.05, 0.024],
            ears: Ears::Pointed,
            ear: 0.112,
            tail: 0.95,
            tail_r: [0.05, 0.095],
            tail_down: [40.0, 12.0],
            eye: 0.027,
            fur: [0.042, 0.115],
            color: [0.60, 0.17, 0.035],
            second: [0.85, 0.78, 0.68],
            eyes: [0.35, 0.16, 0.02],
            ..dog
        },
        Kind::Cat => Build {
            height: 0.26,
            back: 1.02,
            chest: ([0.71, -0.12], [0.145, 0.195, 0.28]),
            waist: ([0.72, 0.0], [0.15, 0.175, 0.32]),
            rump: ([0.76, 0.05], [0.15, 0.17, 0.2]),
            front_r: [0.095, 0.06, 0.04, 0.04],
            hind_r: [0.135, 0.075, 0.036, 0.038],
            neck: [[0.83, 0.07], [1.03, 0.21]],
            neck_r: [0.13, 0.105],
            skull: 0.150,
            muzzle: 0.192,
            muzzle_r: [0.074, 0.054],
            nose_down: 22.0,
            ears: Ears::Pointed,
            ear: 0.102,
            tail: 1.05,
            tail_r: [0.04, 0.032],
            tail_down: [20.0, -65.0],
            eye: 0.036,
            fur: [0.034, 0.045],
            color: [0.42, 0.22, 0.09],
            second: [0.82, 0.76, 0.68],
            nose: [0.45, 0.17, 0.15],
            eyes: [0.24, 0.30, 0.055],
            ..dog
        },
        Kind::Horse => Build {
            height: 1.6,
            back: 0.80,
            chest: ([0.75, -0.10], [0.15, 0.215, 0.255]),
            waist: ([0.765, 0.0], [0.16, 0.19, 0.30]),
            rump: ([0.80, 0.03], [0.155, 0.185, 0.21]),
            front_x: 0.085,
            hind_x: 0.09,
            front: [
                [0.95, -0.08],
                [0.69, 0.12],
                [0.575, -0.03],
                [0.30, -0.01],
                [0.06, 0.02],
            ],
            front_r: [0.105, 0.078, 0.035, 0.026],
            hind: [[0.80, 0.0], [0.59, 0.12], [0.345, -0.10], [0.06, -0.06]],
            hind_r: [0.155, 0.1, 0.04, 0.028],
            hoof: true,
            neck: [[0.83, 0.06], [1.22, 0.40]],
            neck_r: [0.165, 0.085],
            skull: 0.086,
            muzzle: 0.315,
            muzzle_r: [0.078, 0.047],
            nose_down: 48.0,
            ears: Ears::Leaf,
            ear: 0.095,
            tail: 0.62,
            tail_r: [0.026, 0.03],
            tail_down: [55.0, 88.0],
            eye: 0.017,
            fur: [0.0, 0.0],
            color: [0.20, 0.07, 0.025],
            second: [0.20, 0.07, 0.025],
            nose: [0.03, 0.02, 0.018],
            eyes: [0.03, 0.014, 0.008],
            ..dog
        },
        Kind::Cow => Build {
            height: 1.4,
            back: 0.98,
            chest: ([0.69, -0.09], [0.185, 0.26, 0.31]),
            waist: ([0.68, 0.0], [0.225, 0.255, 0.37]),
            rump: ([0.76, 0.03], [0.18, 0.21, 0.22]),
            front_x: 0.115,
            hind_x: 0.12,
            front: [
                [0.93, -0.06],
                [0.62, 0.10],
                [0.50, -0.03],
                [0.26, -0.01],
                [0.05, 0.02],
            ],
            front_r: [0.105, 0.075, 0.042, 0.033],
            hind: [[0.78, 0.0], [0.53, 0.11], [0.32, -0.09], [0.05, -0.05]],
            hind_r: [0.145, 0.09, 0.042, 0.034],
            hoof: true,
            neck: [[0.80, 0.08], [0.98, 0.42]],
            neck_r: [0.17, 0.105],
            skull: 0.105,
            muzzle: 0.27,
            muzzle_r: [0.085, 0.066],
            nose_down: 42.0,
            ears: Ears::Leaf,
            ear: 0.125,
            tail: 0.62,
            tail_r: [0.022, 0.014],
            tail_down: [70.0, 89.0],
            eye: 0.018,
            teeth: 1.0,
            lip: 0.010,
            fur: [0.0, 0.0],
            color: [0.018, 0.015, 0.014],
            second: [0.80, 0.77, 0.72],
            nose: [0.30, 0.17, 0.15],
            eyes: [0.03, 0.014, 0.008],
            patches: 0.55,
        },
        Kind::Deer => Build {
            height: 1.05,
            back: 0.82,
            chest: ([0.755, -0.09], [0.115, 0.165, 0.25]),
            waist: ([0.77, 0.0], [0.11, 0.145, 0.28]),
            rump: ([0.80, 0.03], [0.115, 0.15, 0.18]),
            front_x: 0.07,
            hind_x: 0.075,
            front: [
                [0.94, -0.06],
                [0.70, 0.10],
                [0.60, -0.03],
                [0.31, -0.01],
                [0.05, 0.015],
            ],
            front_r: [0.075, 0.052, 0.025, 0.019],
            hind: [[0.80, 0.0], [0.61, 0.11], [0.37, -0.11], [0.05, -0.07]],
            hind_r: [0.115, 0.065, 0.026, 0.02],
            hoof: true,
            neck: [[0.85, 0.06], [1.25, 0.27]],
            neck_r: [0.105, 0.055],
            skull: 0.068,
            muzzle: 0.19,
            muzzle_r: [0.045, 0.026],
            nose_down: 24.0,
            ears: Ears::Leaf,
            ear: 0.15,
            tail: 0.14,
            tail_r: [0.03, 0.02],
            tail_down: [55.0, 70.0],
            eye: 0.0185,
            fur: [0.014, 0.03],
            color: [0.34, 0.16, 0.065],
            second: [0.78, 0.68, 0.55],
            eyes: [0.02, 0.01, 0.006],
            ..dog
        },
    }
}

fn mirrored(form: Form) -> Form {
    let m = |p: DVec3| DVec3::new(-p.x, p.y, p.z);
    match form {
        Form::Ellipsoid(c, r, q) => {
            Form::Ellipsoid(m(c), r, DQuat::from_xyzw(q.x, -q.y, -q.z, q.w))
        }
        Form::Limb(a, ra, b, rb) => Form::Limb(m(a), ra, m(b), rb),
    }
}

/// Clay on bones.
#[derive(Default)]
struct Model {
    joints: Vec<Joint>,
    clay: Vec<Clay>,
    /// What moves the surface near a form, and how far its share reaches.
    held: Vec<(Form, usize, f64)>,
    /// Nose, hooves, horns.
    hard: Solid,
}

/// A mesh held by single joints.
#[derive(Default)]
struct Solid {
    points: Vec<DVec3>,
    colors: Vec<[f32; 3]>,
    weights: Vec<Weights>,
    faces: Vec<Vec<u32>>,
}

impl Solid {
    const ROUND: u32 = 20;
    /// Rings of (middle, half sizes, turn, colour), closed at both ends.
    fn rings(&mut self, rings: &[(DVec3, [f64; 2], DQuat, Color)], joint: usize) {
        let n = Self::ROUND;
        let first = self.points.len() as u32;
        for (c, size, turn, color) in rings {
            for k in 0..n {
                let (sin, cos) = (TAU * f64::from(k) / f64::from(n)).sin_cos();
                let p = DVec3::new(size[0] * cos, size[1] * sin, 0.0);
                self.points.push(*c + *turn * p);
                self.colors.push(paint(*color));
                self.weights.push(vec![(joint as u8, 1.0)]);
            }
        }
        let last = first + (rings.len() as u32 - 1) * n;
        for i in 0..rings.len() as u32 - 1 {
            for k in 0..n {
                let (a, b, e) = (first + i * n, first + (i + 1) * n, (k + 1) % n);
                self.faces.push(vec![a + k, a + e, b + e, b + k]);
            }
        }
        self.faces.push((first..first + n).rev().collect());
        self.faces.push((last..last + n).collect());
    }
    /// An egg; `color` by the angle from its own +Z.
    fn ball(
        &mut self,
        at: DVec3,
        half: DVec3,
        turn: DQuat,
        joint: usize,
        color: impl Fn(f64) -> Color,
    ) {
        const RINGS: usize = 14;
        let rings = (0..=RINGS).map(|i| {
            // Finer near the front.
            let t = 1.0 - (i as f64 + 0.08) / (RINGS as f64 + 0.16);
            let a = PI * t.powf(1.4);
            let c = at + turn * DVec3::Z * half.z * a.cos();
            (c, [half.x * a.sin(), half.y * a.sin()], turn, color(a))
        });
        self.rings(&rings.collect::<Vec<_>>(), joint);
    }
    /// A round, tapering tube along a line.
    fn horn(&mut self, line: &[(DVec3, f64)], color: impl Fn(f64) -> Color, joint: usize) {
        let last = line.len() - 1;
        let rings = line.iter().enumerate().map(|(i, (p, r))| {
            let way = line[(i + 1).min(last)].0 - line[i.saturating_sub(1)].0;
            let turn = DQuat::from_rotation_arc(DVec3::Z, way.normalize_or(DVec3::Z));
            (*p, [*r; 2], turn, color(i as f64 / last as f64))
        });
        self.rings(&rings.collect::<Vec<_>>(), joint);
    }
    fn part(self, name: &'static str, roughness: f64) -> Part {
        let faces = self.faces.into_iter().map(|indices| Face {
            indices,
            uvs: Vec::new(),
            tag: Some(name.to_owned()),
        });
        Part {
            name,
            mesh: Mesh {
                positions: self.points.iter().map(DVec3::to_array).collect(),
                faces: faces.collect(),
                colors: self.colors,
                smooth_deg: (name == "body").then_some(180.0),
            },
            weights: self.weights,
            shapes: Vec::new(),
            color: [1.0; 3],
            roughness,
            double_sided: false,
            surface: Surface::Plain,
        }
    }
}

impl Model {
    fn joint(&mut self, name: impl Into<String>, parent: Option<usize>, at: DVec3) -> usize {
        self.joints.push(Joint {
            name: name.into(),
            parent,
            at,
            ease: DQuat::IDENTITY,
        });
        self.joints.len() - 1
    }
    fn put(&mut self, form: Form, blend: f64, joint: usize) {
        self.clay.push(clay(form, blend));
        self.held.push((form, joint, form.thinnest() * 0.55));
    }
    fn color(&mut self, form: Form, soft: f64, color: Color, twin: bool) {
        self.clay.push(Clay {
            color: Some(paint(color)),
            paint: true,
            twin: twin.then(|| mirrored(form)),
            ..clay(form, soft)
        });
    }
    /// The surface as seen from a point inside.
    fn surface(&self, mut p: DVec3, way: DVec3) -> DVec3 {
        let way = way.normalize();
        for _ in 0..60 {
            let d = field(&self.clay, p);
            if d > -1e-4 {
                break;
            }
            p -= way * d * 0.8;
        }
        p
    }
    /// Which way is out at a point near the surface, and how far it is from it.
    fn out(&self, p: DVec3) -> (DVec3, f64) {
        let d = field(&self.clay, p);
        let e = 2e-3;
        let g = DVec3::from_array(
            [DVec3::X, DVec3::Y, DVec3::Z].map(|a| field(&self.clay, p + a * e) - d),
        );
        (g.normalize_or(DVec3::Y), d)
    }
    /// Shares of the joints at a point of the surface.
    fn weights(&self, p: DVec3) -> Weights {
        let mut near: Vec<(u8, f64)> = Vec::new();
        let least = self.held.iter().map(|(f, ..)| f.distance(p));
        let least = least.fold(f64::INFINITY, f64::min);
        for (form, joint, soft) in &self.held {
            let share = (-((form.distance(p) - least) / soft).powi(2)).exp();
            let joint = *joint as u8;
            match near.iter_mut().find(|n| n.0 == joint) {
                Some(n) => n.1 = n.1.max(share),
                None => near.push((joint, share)),
            }
        }
        near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        near.truncate(4);
        near.retain(|n| n.1 > 0.01);
        let sum: f64 = near.iter().map(|n| n.1).sum();
        near.iter().map(|n| (n.0, n.1 / sum)).collect()
    }
}

fn clay(form: Form, blend: f64) -> Clay {
    Clay {
        form,
        blend,
        carve: false,
        twin: None,
        chain: None,
        color: None,
        paint: false,
    }
}

fn empty() -> Mesh {
    Mesh {
        positions: Vec::new(),
        faces: Vec::new(),
        colors: Vec::new(),
        smooth_deg: None,
    }
}

/// Grid cells along the longest side.
const DETAIL: u32 = 170;

pub fn animal(look: &Look) -> Animal {
    let b = build(look.kind);
    let fat = 1.0 + 0.16 * look.weight;
    let color = look.color.unwrap_or(b.color);
    // A colour of one's own gives lighter ones where the usual coat has them.
    let second = look.second.unwrap_or(match look.color {
        Some(c) => blend(c, [1.0, 0.95, 0.88], if b.hoof { 0.0 } else { 0.55 }),
        None => b.second,
    });
    let (fore, aft) = (b.back / 2.0, -b.back / 2.0);
    let on = |x: f64, p: [f64; 2], z: f64| DVec3::new(x, p[0], p[1] + z);
    let mut m = Model::default();

    // The trunk.
    let hips = m.joint("hips", None, DVec3::new(0.0, b.hind[0][0] + 0.03, aft));
    let high = |p: [f64; 2]| p[0] + 0.04;
    let spine = m.joint(
        "spine",
        Some(hips),
        DVec3::new(0.0, high(b.waist.0), aft * 0.42),
    );
    let chest = m.joint(
        "chest",
        Some(spine),
        DVec3::new(0.0, high(b.waist.0), fore * 0.30),
    );
    let bulk = |r: [f64; 3]| DVec3::new(r[0] * fat, r[1] * (1.0 + 0.08 * look.weight), r[2]);
    let egg = |c: DVec3, r: DVec3| Form::Ellipsoid(c, r, DQuat::IDENTITY);
    let middle = |x: ([f64; 2], [f64; 3]), z: f64| egg(on(0.0, x.0, z), bulk(x.1));
    m.put(middle(b.waist, 0.0), 0.1, spine);
    // The ribs rise to the front.
    let tilt = DQuat::from_rotation_x(-0.42);
    let ribs = Form::Ellipsoid(on(0.0, b.chest.0, fore), bulk(b.chest.1), tilt);
    m.put(ribs, 0.12, chest);
    m.put(middle(b.rump, aft), 0.14, hips);
    // Withers and back, one line from the neck to the tail.
    let top = |z: f64, y: f64| DVec3::new(0.0, y, z);
    let r = b.front_r[0] * 0.62;
    let (w, l) = (
        top(fore - 0.05, 0.99 - r),
        top(aft, b.hind[0][0] + b.rump.1[1] - r),
    );

    m.clay.push(clay(Form::Limb(w, r, l, r), 0.1));
    let (a, c) = (w.lerp(l, 0.36), w.lerp(l, 0.68));
    m.held.push((Form::Limb(w, r, a, r), chest, r * 1.1));
    m.held.push((Form::Limb(a, r, c, r), spine, r * 1.1));
    m.held.push((Form::Limb(c, r, l, r), hips, r * 1.1));

    // Neck and head.
    let (n0, n2) = (on(0.0, b.neck[0], fore), on(0.0, b.neck[1], fore));
    let n1 = (n0 + n2) / 2.0;
    let mid_r = (b.neck_r[0] + b.neck_r[1]) / 2.0 * 0.96;
    let neck = m.joint("neck", Some(chest), n0);
    let nape = m.joint("neck_2", Some(neck), n1);
    m.put(Form::Limb(n0, b.neck_r[0], n1, mid_r), 0.12, neck);
    m.put(Form::Limb(n1, mid_r, n2, b.neck_r[1]), 0.05, nape);
    // From the throat down to the breast.
    let breast = on(0.0, [b.chest.0[0] + 0.02, 0.05], fore);
    m.put(
        Form::Limb(n0.lerp(n1, 0.5), mid_r * 0.8, breast, b.front_r[0] * 1.05),
        0.12,
        chest,
    );
    let head = m.joint("head", Some(nape), n2);
    let s = b.skull;
    let along = |deg: f64| {
        let (sin, cos) = deg.to_radians().sin_cos();
        DVec3::new(0.0, -sin, cos)
    };
    let ahead = along(b.nose_down);
    let crown = DVec3::X.cross(-ahead);
    let brain = n2 + DVec3::new(0.0, 0.25 * s, 0.55 * s);
    let from = |a: f64, u: f64, x: f64| brain + ahead * a + crown * u + DVec3::X * x;
    let flat = DQuat::from_rotation_x(b.nose_down.to_radians());
    let round = DVec3::new(s * 0.94, s * 0.95, s * 1.05);
    m.put(Form::Ellipsoid(brain, round, flat), 0.05, head);
    let [m0, m1] = b.muzzle_r;
    let tip = b.muzzle - m1;
    m.put(
        Form::Limb(
            from(s * 0.45, -0.22 * s, 0.0),
            m0,
            from(tip, -0.30 * s, 0.0),
            m1,
        ),
        s * 0.45,
        head,
    );
    let jaw = m.joint("jaw", Some(head), from(0.15 * s, -0.55 * s, 0.0));
    m.put(
        Form::Limb(
            from(0.3 * s, -0.55 * s, 0.0),
            m0 * 0.72,
            from(tip * 0.93, -0.30 * s - m1 * 0.75, 0.0),
            m1 * 0.62,
        ),
        s * 0.12,
        jaw,
    );
    // Cheeks and brows.
    let broad = !b.hoof;
    for x in [1.0, -1.0] {
        let cheek = if broad { 0.42 } else { 0.5 };
        m.put(
            egg(
                from(0.3 * s, -0.32 * s, 0.38 * s * x),
                DVec3::splat(s * cheek),
            ),
            s * 0.3,
            head,
        );
    }

    let side = |l: bool| if l { (1.0, "l") } else { (-1.0, "r") };
    features::bones(&mut m, &b, look, &from, head);
    let outer = if look.kind == Kind::Cow {
        color
    } else {
        color.map(|v| v * 0.85)
    };
    let lining = blend(second, [0.50, 0.22, 0.17], if b.hoof { 0.35 } else { 0.5 });
    let (ears, tufts) = features::ears(&mut m, &b, look, &from, head, (outer, lining));

    // The tail.
    let root = DVec3::new(0.0, l.y + r * 0.35, aft - b.rump.1[2] * 0.72);
    const LINKS: usize = 5;
    const FINE: usize = 4;
    let (mut at, mut up) = (root, hips);
    let mut line = vec![root];
    for k in 0..LINKS * FINE {
        let t = (k as f64 + 0.5) / (LINKS * FINE) as f64;
        let down = b.tail_down[0] + (b.tail_down[1] - b.tail_down[0]) * t;
        let (sin, cos) = down.to_radians().sin_cos();
        let next = at + DVec3::new(0.0, -sin, -cos) * b.tail / (LINKS * FINE) as f64;
        let bushy = b.tail_r[1] > b.tail_r[0] * 1.2;
        let thick = |k: usize| {
            let t = k as f64 / (LINKS * FINE) as f64;
            let r = b.tail_r[0] + (b.tail_r[1] - b.tail_r[0]) * step(0.0, 0.6, t);
            // A brush narrows again at its end.
            r * if bushy {
                1.0 - 0.85 * step(0.6, 1.0, t)
            } else {
                1.0 - 0.35 * step(0.5, 1.0, t)
            }
        };
        if k % FINE == 0 {
            up = m.joint(format!("tail_{}", k / FINE + 1), Some(up), at);
        }
        let form = Form::Limb(at, thick(k), next, thick(k + 1));
        m.put(form, if k == 0 { 0.05 } else { 0.0 }, up);
        at = next;
        line.push(at);
    }
    if look.kind == Kind::Fox {
        m.color(egg(at, DVec3::splat(0.17)), 0.05, second, false);
    }

    // The legs.
    let toes = if b.hoof { 0.0 } else { 0.065 };
    for (x, of) in [side(true), side(false)] {
        let p = b.front.map(|q| on(b.front_x * x, q, fore));
        let blade = p[0] * DVec3::new(0.62, 1.0, 1.0);
        let shoulder = m.joint(format!("shoulder_{of}"), Some(chest), blade);
        let arm = m.joint(format!("arm_{of}"), Some(shoulder), p[1]);
        let elbow = m.joint(format!("elbow_{of}"), Some(arm), p[2]);
        let wrist = m.joint(format!("wrist_{of}"), Some(elbow), p[3]);
        let paw = m.joint(format!("paw_{of}"), Some(wrist), p[4]);
        let [r0, r1, r2, r3] = b.front_r;
        // What grazes has no round breast.
        let full = if b.hoof { 0.80 } else { 1.0 };
        m.put(
            Form::Limb(
                blade - DVec3::Y * 0.1,
                r0 * 0.75,
                p[1] - DVec3::Z * 0.02,
                r0 * 0.86 * full,
            ),
            0.11,
            shoulder,
        );
        m.put(
            Form::Limb(p[1] - DVec3::Z * 0.02, r0 * 0.84 * full, p[2], r1),
            0.07,
            arm,
        );
        m.put(Form::Limb(p[2], r1, p[3], r2), 0.035, elbow);
        m.put(
            Form::Limb(p[3], r2 * 1.06, p[4] + DVec3::Y * r3 * 0.6, r3),
            0.012,
            wrist,
        );
        m.put(
            Form::Limb(
                p[3] + DVec3::Y * 0.02,
                r2 * 1.13,
                p[3] - DVec3::Y * 0.02,
                r2 * 1.08,
            ),
            0.03,
            wrist,
        );
        foot(&mut m, &b, paw, p[4], r3, toes);

        let p = b.hind.map(|q| on(b.hind_x * x, q, aft));
        let thigh = m.joint(format!("thigh_{of}"), Some(hips), p[0]);
        let knee = m.joint(format!("knee_{of}"), Some(thigh), p[1]);
        let hock = m.joint(format!("hock_{of}"), Some(knee), p[2]);
        let back = m.joint(format!("foot_{of}"), Some(hock), p[3]);
        let [r0, r1, r2, r3] = b.hind_r;
        m.put(Form::Limb(p[0], r0, p[1], r1), 0.08, thigh);
        m.put(
            Form::Limb(p[1] - DVec3::Z * 0.01, r1 * 0.95, p[2], r2),
            0.045,
            knee,
        );
        m.put(
            Form::Limb(p[2], r2 * 1.08, p[3] + DVec3::Y * r3 * 0.6, r3),
            0.012,
            hock,
        );
        foot(&mut m, &b, back, p[3], r3, toes);
    }

    coat(&mut m, &b, look, second, (fore, aft), &from);
    let mane = look.mane.unwrap_or(match (look.kind, look.color) {
        (Kind::Horse, None) => [0.02, 0.013, 0.01],
        (Kind::Horse, Some(c)) => c.map(|v| v * 0.45),
        _ => color,
    });
    face(&mut m, &b, look, &from, head);

    let made = sculpt(&m.clay, paint(color), DETAIL, u64::MAX);
    let mut mesh = made.map_or_else(|_| empty(), |s| s.mesh);
    let gazes = features::gazes(&m, &b, look, &from);
    features::mark(&mut mesh, &b, look, &from, &gazes, second);
    let mut weights: Vec<Weights> = mesh
        .positions
        .iter()
        .map(|p| m.weights(DVec3::from_array(*p)))
        .collect();
    let nose = from(b.muzzle, -0.2 * s, 0.0);
    // The mouth, cut open.
    let smile = lips(&m, &b, look, &from);
    let seen = |p: DVec3| [(p - brain).dot(ahead), (p - brain).dot(crown)];
    let lips = Lips {
        origin: brain,
        ahead,
        up: crown,
        line: smile[1..].iter().rev().map(|(p, _)| seen(*p)).collect(),
        hinge: -0.1 * s,
        wide: m0,
        head: head as u8,
        jaw: jaw as u8,
    };
    let mut inner = Sheet::default();
    if !mesh.faces.is_empty() {
        let sides = lips.cut(&mut mesh, &mut weights);
        inner = lips.inside(&sides, |p| field(&m.clay, p));
        mouth(&mut m, &b, &lips, &smile, &sides);
    }
    let bald = |p: DVec3| {
        let eye = gazes.iter().map(|g| g.c.distance(p) / g.r);
        let eye = step(1.25, 2.8, eye.fold(f64::INFINITY, f64::min));
        eye * step(0.9, 2.2, (nose - p).length() / b.muzzle_r[1])
    };
    if !mesh.faces.is_empty() {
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
    }
    let mut coat = Coat {
        m: &m,
        b: &b,
        look,
        sheet: Sheet::default(),
        tail: line,
        mane,
    };
    coat.fur(&mesh, &weights, ahead, bald, None);
    coat.tufts(&tufts);
    if look.fur > 0.0 {
        features::whiskers(&m, &b, look, &from, head, &mut coat.sheet);
    }
    coat.brush();
    if look.kind == Kind::Horse {
        coat.mane([n0, n1, n2], crown, &from);
    }
    let hair = coat.sheet;
    let iris = look.eyes.unwrap_or(b.eyes);
    let eyes = features::eyeballs(&gazes, look.kind, iris, head);
    if !mesh.faces.is_empty() {
        ears.onto(&mut mesh, &mut weights, "ears");
    }
    let name = |i: u32| {
        m.joints[usize::from(weights[i as usize][0].0)]
            .name
            .as_str()
    };
    const LEGS: [&str; 6] = ["elbow", "wrist", "paw", "knee", "hock", "foot"];
    let legs = |i: u32| LEGS.iter().any(|l| name(i).starts_with(l));
    let skull = |i: u32| ["head", "jaw"].contains(&name(i));
    features::lay_hair(&mut mesh, legs, skull, ahead, 0.075);
    let mut parts = vec![Part {
        name: "body",
        weights,
        shapes: Vec::new(),
        color: [1.0; 3],
        roughness: match look.kind {
            Kind::Horse => 0.55,
            Kind::Cow => 0.62,
            _ => 0.8,
        },
        double_sided: false,
        surface: Surface::Hide {
            shine: if b.hoof { 0.05 } else { 0.0 },
        },
        mesh,
    }];
    if !hair.faces.is_empty() {
        let (mesh, weights) = hair.mesh("fur");
        parts.push(Part {
            name: "fur",
            mesh,
            weights,
            shapes: Vec::new(),
            color: [1.0; 3],
            roughness: 0.75,
            double_sided: true,
            surface: Surface::Strands,
        });
    }
    if !inner.faces.is_empty() {
        let (mesh, weights) = inner.mesh("mouth");
        parts.push(Part {
            name: "mouth",
            mesh,
            weights,
            shapes: Vec::new(),
            color: [1.0; 3],
            roughness: 0.4,
            double_sided: true,
            surface: Surface::Plain,
        });
    }
    parts.push(eyes);
    parts.push(std::mem::take(&mut m.hard).part("horn", 0.35));

    let size = look.height.unwrap_or(b.height);
    for part in &mut parts {
        for p in &mut part.mesh.positions {
            *p = p.map(|v| v * size);
        }
    }
    for j in &mut m.joints {
        j.at *= size;
    }
    Animal {
        joints: m.joints,
        parts,
        height: size,
    }
}

type From<'a> = &'a dyn Fn(f64, f64, f64) -> DVec3;

/// The line of the mouth on the left, down from the nose and back; how thick it is drawn.
fn lips(m: &Model, b: &Build, look: &Look, from: From) -> Vec<(DVec3, f64)> {
    let (s, m1) = (b.skull, b.muzzle_r[1]);
    let ahead = (from(1.0, 0.0, 0.0) - from(0.0, 0.0, 0.0)).normalize();
    let up = (from(0.0, 1.0, 0.0) - from(0.0, 0.0, 0.0)).normalize();
    let low = if b.hoof { -0.55 } else { -0.35 };
    let reach = if look.kind == Kind::Cat { 0.3 } else { 0.62 };
    let n = 24;
    let one = |i: usize| {
        let t = i as f64 / n as f64;
        let c = from(
            b.muzzle - m1 - t * (b.muzzle * reach - m1 * 0.5),
            -0.30 * s,
            0.0,
        );
        let turn = (t * 3.0).min(1.0) * 1.35;
        let way = ahead * turn.cos() + DVec3::X * turn.sin();
        let curl = 0.10 * step(0.6, 1.0, t) + 0.20 * step(0.25, 0.0, t);
        let at = m.surface(c, way + up * (low + curl));
        let thick = (if b.hoof { 0.018 } else { b.lip } * s).max(0.0007);
        let at = at + m.out(at).0 * thick * 0.4;
        (at, thick * (1.0 - 0.7 * step(0.6, 1.0, t)))
    };
    (0..=n).map(one).collect()
}

/// Lips, tongue and teeth.
fn mouth(m: &mut Model, b: &Build, lips: &Lips, line: &[(DVec3, f64)], sides: &Sides) {
    let dark: Color = [0.012, 0.008, 0.008];
    let (head, jaw) = (usize::from(lips.head), usize::from(lips.jaw));
    let (corner, front) = (lips.corner(), sides.front());
    let long = front - corner;
    for x in [1.0, -1.0] {
        let line = line.iter().map(|(p, r)| (p.with_x(p.x * x), *r));
        let line: Vec<_> = line.collect();
        m.hard.horn(&line, |_| dark, head);
        let first = m.hard.points.len();
        m.hard.horn(&line[1..], |_| dark, jaw);
        for i in first..m.hard.points.len() {
            let [a, ..] = lips.local(m.hard.points[i]);
            m.hard.weights[i] = lips.hold(a, 0.0);
        }
    }
    // The tongue, on the floor.
    let first = m.hard.points.len();
    let turn = DQuat::from_mat3(&glam::DMat3::from_cols(DVec3::NEG_X, lips.up, lips.ahead));
    let rings = (0..=10).map(|i| {
        let t = f64::from(i) / 10.0;
        let a = corner - 0.1 * long + (0.97 * long) * t;
        let half = sides.half(a.max(corner + 1e-4));
        let round = (1.0 - ((t - 0.55) / 0.46).max(0.0).powi(3)).max(0.0).sqrt();
        let size = [half * 0.56 * round, half * 0.15 * round];
        let at = lips.at(a, lips.high(a) - half * 0.24, 0.0);
        let c = blend([0.20, 0.05, 0.05], [0.52, 0.19, 0.18], step(0.0, 0.6, t));
        (at, size, turn, c)
    });
    m.hard.rings(&rings.collect::<Vec<_>>(), jaw);
    for i in first..m.hard.points.len() {
        let [a, ..] = lips.local(m.hard.points[i]);
        m.hard.weights[i] = lips.hold(a, lips.wide);
    }
    // Teeth: how far back from the front, how far out, how long and how thick, of which jaw.
    let m1 = b.muzzle_r[1];
    let mut teeth: Vec<[f64; 5]> = Vec::new();
    if b.hoof {
        for jaw in [1.0, -1.0] {
            for k in 0..4 {
                let k = f64::from(k);
                teeth.push([0.05 + 0.012 * k * k, 0.12 + 0.24 * k, 0.24, 0.13, jaw]);
            }
            for k in 0..5 {
                teeth.push([0.42 + 0.09 * f64::from(k), 0.72, 0.13, 0.15, jaw]);
            }
        }
    } else {
        teeth.push([0.15, 0.76, 0.52, 0.12, 1.0]);
        teeth.push([0.09, 0.72, 0.44, 0.11, -1.0]);
        for jaw in [1.0, -1.0] {
            for k in 0..3 {
                let k = f64::from(k);
                teeth.push([0.035 + 0.01 * k * k, 0.14 + 0.24 * k, 0.17, 0.065, jaw]);
            }
            for k in 0..5 {
                let k = f64::from(k);
                teeth.push([0.27 + 0.095 * k, 0.80, 0.2 + 0.03 * k, 0.10, jaw]);
            }
        }
    }
    let ivory = |t: f64| blend([0.62, 0.52, 0.36], [0.78, 0.73, 0.62], t);
    if b.teeth <= 0.0 {
        return;
    }
    for [back, out, tall, thick, way] in teeth {
        let tall = tall * b.teeth;
        let a = front - back * long;
        for x in [1.0, -1.0] {
            // Behind the lips, however the front of the muzzle is shaped.
            let place = |k: usize| {
                let a = a - 0.02 * long * k as f64;
                let half = sides.half(a);
                lips.at(a, lips.high(a) + way * 0.06 * m1, x * half * out)
            };
            let deep = |p: &DVec3| field(&m.clay, *p) < -(0.10 + thick) * m1;
            let root = (0..12).map(place).find(deep).unwrap_or_else(|| place(12));
            // Shorter where it would come through the skin of the other lip.
            let tip = |k: usize| {
                let tall = tall * (1.0 - 0.1 * k as f64);
                let down = lips.up * way * (tall + 0.06) + lips.ahead * 0.12 * tall;
                root - down * m1
            };
            let inside = |p: &DVec3| field(&m.clay, *p) < -(0.10 + 0.6 * thick) * m1;
            let end = (0..8).map(tip).find(inside).unwrap_or_else(|| tip(8));
            let blunt = if b.hoof { 0.75 } else { 0.0 };
            let line = (0..=4).map(|i| {
                let t = f64::from(i) / 4.0;
                let r = thick * m1 * (1.0 - (1.0 - blunt) * t.powf(1.4)).max(0.12);
                (root.lerp(end, t), r)
            });
            let first = m.hard.points.len();
            m.hard.horn(&line.collect::<Vec<_>>(), ivory, head);
            if way < 0.0 {
                m.hard.weights[first..].fill(lips.hold(a, 0.0));
            }
        }
    }
}

/// Nose and horns.
fn face(m: &mut Model, b: &Build, look: &Look, from: From, head: usize) {
    let s = b.skull;
    let m1 = b.muzzle_r[1];
    let inside = from(b.muzzle - m1, -0.30 * s, 0.0);
    let ahead = (from(1.0, 0.0, 0.0) - from(0.0, 0.0, 0.0)).normalize();
    let up = (from(0.0, 1.0, 0.0) - from(0.0, 0.0, 0.0)).normalize();
    let dark: Color = [0.012, 0.008, 0.008];
    if b.hoof && look.kind != Kind::Deer {
        for x in [1.0, -1.0] {
            let at = m.surface(inside, ahead * 0.9 + up * 0.35 + DVec3::X * 0.62 * x);
            let turn = DQuat::from_rotation_arc(DVec3::Z, m.out(at).0);
            let half = DVec3::new(0.17, 0.30, 0.07) * m1;
            // Sunk in, so that only a dark opening shows.
            let at = at - m.out(at).0 * 0.045 * m1;
            m.hard.ball(at, half, turn, head, |_| dark);
        }
    } else {
        let at = m.surface(inside, ahead + up * 0.50);
        features::nose(&mut m.hard, m1, at, (ahead, up), b.nose, head);
        // Down to where the lips meet.
        let line = (0..=5).map(|i| {
            let t = f64::from(i) / 5.0;
            let p = m.surface(inside, ahead + up * (0.32 - 0.62 * t));
            (p + m.out(p).0 * 0.0004, (0.010 * s).max(0.0008))
        });
        let line: Vec<_> = line.collect();
        m.hard.horn(&line, |_| dark, head);
    }
    if !look.horns {
        return;
    }
    let bone = |t: f64| blend([0.50, 0.42, 0.30], [0.12, 0.09, 0.07], step(0.60, 0.95, t));
    for x in [1.0, -1.0] {
        match look.kind {
            Kind::Cow => {
                let root = from(-0.35 * s, 0.62 * s, 0.42 * s * x);
                let line = (-1..=10).map(|i| {
                    // From below the skin on.
                    let t = f64::from(i) / 10.0;
                    let a = t * 1.25;
                    let p = DVec3::new(
                        x * a.sin() * 0.14,
                        (1.0 - a.cos()) * 0.13 + 0.01 * t,
                        0.04 * t,
                    );
                    (root + p, 0.026 * (1.0 - t.max(0.0).powf(1.4)).max(0.03))
                });
                m.hard.horn(&line.collect::<Vec<_>>(), bone, head);
            }
            Kind::Deer => {
                let root = from(-0.25 * s, 0.7 * s, 0.35 * s * x);
                let wood = |t: f64| blend([0.13, 0.075, 0.04], [0.55, 0.45, 0.33], t.powi(2));
                let beam = |t: f64| {
                    let a = t * 1.7;
                    root + DVec3::new(
                        x * (0.24 * (a * 0.9).sin()),
                        0.42 * t,
                        -0.13 * (t * PI).sin() + 0.09 * t * t,
                    )
                };
                let line = (0..=14).map(|i| f64::from(i) / 14.0);
                let line = line.map(|t| (beam(t), 0.0135 * (1.0 - 0.7 * t)));
                m.hard.horn(&line.collect::<Vec<_>>(), wood, head);
                for (t, long) in [(0.12, 0.12), (0.45, 0.14), (0.72, 0.12)] {
                    let line = (0..=6).map(|i| {
                        let u = f64::from(i) / 6.0;
                        let way = DVec3::new(0.10 * x * (t - 0.4), 0.55 * u + 0.25, 0.85 - 0.3 * u);
                        (
                            beam(t) + way * long * u,
                            0.0115 * (1.0 - 0.65 * t) * (1.0 - 0.75 * u),
                        )
                    });
                    let tip = move |u: f64| wood(t + (1.0 - t) * u);
                    m.hard.horn(&line.collect::<Vec<_>>(), tip, head);
                }
            }
            _ => {}
        }
    }
}

/// What grows on the skin.
struct Coat<'a> {
    m: &'a Model,
    b: &'a Build,
    look: &'a Look,
    sheet: Sheet,
    tail: Vec<DVec3>,
    mane: Color,
}

/// How the fur of a creature of one's own differs from that of an animal.
struct Pelt {
    locks: usize,
    /// How wide a lock is against an animal's.
    wide: f64,
    /// 0 with a level back, 1 upright.
    upright: f64,
    /// No fur on these joints.
    bare: Vec<bool>,
}

impl Coat<'_> {
    fn rnd(&self, k: usize, n: i64) -> f64 {
        random([k as i64, n, 29], self.look.seed)
    }

    /// A lock from `p` that turns to `flow` and keeps above the skin.
    #[allow(clippy::too_many_arguments)]
    fn grow(
        &mut self,
        p: DVec3,
        first: DVec3,
        (long, steps, half): (f64, usize, f64),
        gap: f64,
        color: [f32; 3],
        flow: impl Fn(DVec3, DVec3, f64) -> DVec3,
        weights: impl Fn(DVec3) -> Weights,
    ) {
        let (mut q, mut dir) = (p, first);
        let (mut path, mut ups) = (vec![p], vec![self.m.out(p).0]);
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            dir = flow(q, dir, t).normalize_or(dir);
            q += dir * long / steps as f64;
            let (out, d) = self.m.out(q);
            let least = gap * t.min(0.5) * 2.0;
            if d < least {
                q += out * (least - d);
            }
            path.push(q);
            ups.push(out);
        }
        let thin = |i: usize| {
            let t = i as f64 / steps as f64;
            half * (0.75 + t).min(1.0) * (1.0 - t.powi(2) * 0.92)
        };
        let half: Vec<f64> = (0..=steps).map(thin).collect();
        let hairs = if steps > 3 { 22 } else { 9 };
        let across = window(hairs, self.sheet.faces.len()).into();
        let weights = |p: DVec3, _: f64| weights(p);
        ridge(
            &mut self.sheet,
            &path,
            (&half, if steps > 2 { 0.45 } else { 0.15 }),
            across,
            |i| ups[i],
            color,
            weights,
        );
    }

    fn fur(
        &mut self,
        mesh: &Mesh,
        weights: &[Weights],
        ahead: DVec3,
        bald: impl Fn(DVec3) -> f64,
        pelt: Option<Pelt>,
    ) {
        let [back, _] = self.b.fur.map(|v| v * self.look.fur);
        // Shorter than this, the picture of the skin shows it better.
        if back < 0.02 || mesh.faces.is_empty() {
            return;
        }
        // Along each joint, and how long it is there.
        let m = self.m;
        let flows: Vec<(DVec3, f64)> = m
            .joints
            .iter()
            .enumerate()
            .map(|(k, j)| {
                let next = m.joints.iter().find(|n| n.parent == Some(k));
                let on = next.map_or(DVec3::NEG_Y, |n| (n.at - j.at).normalize_or(DVec3::NEG_Y));
                let name = j.name.as_str();
                let part = name.split('_').next().unwrap_or(name);
                if let Some(pelt) = &pelt {
                    let down = DVec3::new(0.0, -0.4 - pelt.upright, pelt.upright - 1.0);
                    match part {
                        _ if pelt.bare[k] => return (DVec3::NEG_Y, 0.0),
                        "hips" | "spine" | "chest" => return (down, 1.0),
                        "hand" | "palm" | "foot" => return (on, 0.3),
                        "finger" | "toe" | "tip" => return (on, 0.0),
                        "hip" => return (DVec3::new(0.0, -1.0, -0.45), 0.85),
                        "elbow" | "knee" if pelt.upright > 0.5 => return (on, 0.8),
                        "head" | "jaw" | "neck" | "tail" | "shoulder" | "arm" | "thigh"
                        | "elbow" | "knee" | "wrist" | "hock" | "paw" => {}
                        _ => return (on, 0.45),
                    }
                }
                match part {
                    "head" => (-ahead, 0.42),
                    "jaw" => (-ahead + DVec3::NEG_Y * 0.3, 0.4),
                    "neck" => (DVec3::new(0.0, -0.8, -0.75), 1.15),
                    "tail" => (on, 0.9),
                    "shoulder" => (DVec3::new(0.0, -0.8, -0.6), 0.9),
                    "arm" | "thigh" => (DVec3::new(0.0, -1.0, -0.45), 0.85),
                    "elbow" | "knee" => (on + DVec3::NEG_Z * 0.2, 0.42),
                    "wrist" | "hock" | "paw" | "foot" => (DVec3::NEG_Y, 0.2),
                    _ => (DVec3::new(0.0, -0.4, -1.0), 1.0),
                }
            })
            .collect();
        let at = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
        let mut sum = 0.0;
        let sums = mesh.faces.iter().map(|f| {
            let q = &f.indices;
            for k in 1..q.len() - 1 {
                sum += (at(q[k]) - at(q[0]))
                    .cross(at(q[k + 1]) - at(q[0]))
                    .length()
                    / 2.0;
            }
            sum
        });
        let sums: Vec<f64> = sums.collect();
        let (locks, wide) = pelt.map_or((15000, 1.0), |p| (p.locks, p.wide));
        for k in 0..locks {
            let r = self.rnd(k, 0) * sum;
            let f = &mesh.faces[sums.partition_point(|s| *s <= r).min(sums.len() - 1)];
            let n = f.indices.len();
            let share: Vec<f64> = (0..n).map(|i| self.rnd(k, 1 + i as i64) + 0.05).collect();
            let whole: f64 = share.iter().sum();
            let mix = |v: &dyn Fn(usize) -> DVec3| {
                let each = f.indices.iter().zip(&share);
                each.map(|(i, s)| v(*i as usize) * *s).sum::<DVec3>() / whole
            };
            let p = mix(&|i| DVec3::from_array(mesh.positions[i]));
            let c = mix(&|i| DVec3::from_array(mesh.colors[i].map(f64::from)));
            let held = &weights[f.indices[0] as usize];
            let (mut way, mut long) = (DVec3::ZERO, 0.0);
            for (j, w) in held {
                let (d, l) = flows[usize::from(*j)];
                way += d.normalize() * *w;
                long += l * w;
            }
            // Bare round the eyes, nose and pads.
            long *= step(-0.02, 0.10, p.y) * 1.45 * back * bald(p);
            let (out, _) = self.m.out(p);
            let stray = DVec3::from_array([10, 11, 12].map(|n| self.rnd(k, n) - 0.5)) * 0.5;
            let along = way + stray;
            let along = (along - out * along.dot(out)).normalize_or(along);
            let long = long * (0.75 + 0.5 * self.rnd(k, 13));
            if long < 0.012 {
                continue;
            }
            let tone = 0.90 + 0.22 * self.rnd(k, 14);
            let color = (c * tone).as_vec3().to_array();
            let half = (long * 0.20).clamp(0.0030, 0.011 * wide);
            let first = (along + out * 0.16).normalize();
            self.grow(
                p - out * 0.002,
                first,
                (long, 2, half),
                long * 0.07,
                color,
                |_, d, _| d * 0.4 + along,
                |_| held.clone(),
            );
        }
    }

    /// Short hair on the ears, and longer at their inner edge.
    fn tufts(&mut self, on: &[features::Tuft]) {
        let back = self.b.fur[0] * self.look.fur;
        if back < 0.02 {
            return;
        }
        for (k, t) in on.iter().enumerate() {
            for more in 0..4 {
                let r = |n: i64| self.rnd(k * 4 + more, 60 + n);
                let long = back * if t.inner { 0.75 } else { 0.62 } * (0.7 + 0.6 * r(0));
                let stray = DVec3::new(r(1) - 0.5, r(2) - 0.5, r(3) - 0.5) * 0.45;
                let dir = (t.way + stray + t.out * 0.06).normalize();
                let from = t.at + stray * self.b.ear * 0.12 - t.out * 0.002;
                let path: Vec<DVec3> = (0..=2)
                    .map(|i| from + dir * long * f64::from(i) / 2.0)
                    .collect();
                let half = (long * 0.22).clamp(0.0025, 0.008);
                let across = window(12, self.sheet.faces.len()).into();
                let tone = 0.9 + 0.3 * r(4) as f32;
                ridge(
                    &mut self.sheet,
                    &path,
                    (&[half, half, half * 0.4], 0.2),
                    across,
                    |_| t.out,
                    t.color.map(|v| v * tone),
                    |_, _| vec![(t.joint as u8, 1.0)],
                );
            }
        }
    }

    /// Long hair along the tail.
    fn brush(&mut self) {
        let of = self.look.kind;
        // From where on, how many, and how far off the bone at most.
        let (start, count, wide, color) = match of {
            Kind::Horse => (0.04, 520, 0.055, Some(self.mane)),
            Kind::Cow => (0.80, 90, 0.035, Some(self.mane)),
            Kind::Fox => (0.10, 1500, 0.0, None),
            _ => return,
        };
        if self.look.fur <= 0.0 {
            return;
        }
        let first = self
            .m
            .joints
            .iter()
            .position(|j| j.name == "tail_1")
            .unwrap_or(0);
        let line = self.tail.clone();
        let n = line.len() - 1;
        // A place on the bone; beyond its end the hair hangs on.
        let bone = |t: f64| {
            let u = (t * n as f64).max(0.0);
            let i = (u as usize).min(n - 1);
            let ahead =
                (line[i + 1] - line[i]) * (u - i as f64).min(1.0 + (t - 1.0).max(0.0) * n as f64);
            line[i] + ahead
        };
        let held = |t: f64| -> Weights {
            let u = (t * 5.0 - 0.5).clamp(0.0, 4.0);
            let (i, f) = ((u as usize).min(3), u - (u as usize).min(3) as f64);
            vec![((first + i) as u8, 1.0 - f), ((first + i + 1) as u8, f)]
        };
        for k in 0..count {
            let r = |n: i64| random([k, n, 31], self.look.seed);
            let t0 = start + (1.0 - start) * r(0) * if of == Kind::Horse { 0.55 } else { 0.92 };
            let a = r(1) * TAU;
            let radial = |t: f64| {
                let along = (bone(t + 0.02) - bone(t)).normalize_or(DVec3::NEG_Z);
                let side = DVec3::X;
                (side * a.cos() + along.cross(side) * a.sin(), along)
            };
            let long = match of {
                Kind::Horse => 0.55 + 0.35 * r(2),
                Kind::Cow => 0.28 + 0.12 * r(2),
                _ => 0.13 + 0.07 * r(2),
            };
            let steps = if of == Kind::Horse { 9 } else { 4 };
            let mut path = Vec::new();
            let mut ups = Vec::new();
            for i in 0..=steps {
                let u = i as f64 / steps as f64;
                let t = t0 + long * u;
                let (out, _) = radial(t.min(0.98));
                let off = match of {
                    Kind::Horse => 0.012 + wide * r(3).sqrt() * (u * PI * 0.8).sin().max(0.0),
                    Kind::Cow => 0.006 + wide * r(3) * (u * PI * 0.85).sin(),
                    _ => {
                        let root = field(&self.m.clay, bone(t0)).abs();
                        root * (1.0 - 0.2 * u) + 0.035 * (u * PI * 0.75).sin() * r(3)
                    }
                };
                path.push(bone(t) + out * off);
                ups.push(out);
            }
            let tone = 0.7 + 0.6 * r(4);
            let color = match color {
                Some(c) => paint(c.map(|v| v * tone + 0.002)),
                None => {
                    let end = step(0.74, 0.86, t0 + 0.08 * (r(5) - 0.5));
                    let base = self.look.color.unwrap_or(self.b.color);
                    let tip = self.look.second.unwrap_or(self.b.second);
                    paint(blend(base, tip, end).map(|v| v * tone))
                }
            };
            let half = if of == Kind::Horse { 0.0065 } else { 0.008 };
            let half: Vec<f64> = (0..=steps)
                .map(|i| half * (1.0 - (i as f64 / steps as f64).powi(3) * 0.9))
                .collect();
            let whole = (t0, long);
            let across = window(26, self.sheet.faces.len()).into();
            ridge(
                &mut self.sheet,
                &path,
                (&half, 0.45),
                across,
                |i| ups[i],
                color,
                |_, u| held(whole.0 + whole.1 * u),
            );
        }
    }

    /// From the withers to between the ears, falling to one side.
    fn mane(&mut self, [n0, n1, n2]: [DVec3; 3], crown: DVec3, from: From) {
        if self.look.fur <= 0.0 {
            return;
        }
        let m = self.m;
        let top = from(-0.2 * self.b.skull, 0.0, 0.0);
        let bone = |t: f64| {
            let u = t * 3.0;
            match u as usize {
                0 => n0.lerp(n1, u),
                1 => n1.lerp(n2, u - 1.0),
                _ => n2.lerp(top, (u - 2.0).min(1.0)),
            }
        };
        for k in 0..620 {
            let r = |n: i64| random([k, n, 37], self.look.seed);
            let fore = k % 9 == 0;
            let t = if fore { 1.0 } else { 0.14 + 0.54 * r(0) };
            let back = (n2 - n0).cross(DVec3::X).normalize();
            let back = if back.y < 0.0 { -back } else { back };
            let way = if t > 0.7 { crown } else { back };
            let p = m.surface(bone(t), way + DVec3::X * 0.18 * (r(1) - 0.5));
            let long = if fore {
                0.11 + 0.05 * r(2)
            } else {
                (0.17 + 0.08 * r(2)) * (0.6 + 0.4 * step(0.0, 0.25, t))
            };
            let side = if fore {
                DVec3::new(0.20 * (r(3) - 0.5), -0.35, 1.0)
            } else {
                DVec3::new(1.0, 0.1, -0.25 + 0.3 * (r(3) - 0.5))
            };
            let tone = 0.7 + 0.6 * r(4);
            let color = paint(self.mane.map(|v| v * tone + 0.002));
            let lift = 0.004 + 0.012 * r(5);
            let wave = r(6) * TAU;
            self.grow(
                p,
                (way * 0.7 + side).normalize(),
                (long, 7, 0.0065),
                lift,
                color,
                |_, d, t| {
                    let sway = DVec3::Z * 0.10 * (t * 5.0 + wave).sin();
                    d * 0.75 + DVec3::NEG_Y * 0.55 + sway
                },
                |q| m.weights(q),
            );
        }
    }
}

fn foot(m: &mut Model, b: &Build, joint: usize, at: DVec3, r: f64, toes: f64) {
    if b.hoof {
        // A block of horn that widens to the ground, under a pastern.
        let low = DVec3::new(at.x, r * 1.5, at.z + r * 0.35);
        m.put(
            Form::Limb(at + DVec3::Y * r * 0.3, r * 1.12, low, r * 1.0),
            0.02,
            joint,
        );
        let flat = DQuat::from_rotation_x(-PI / 2.0);
        let dark: Color = [0.035, 0.026, 0.02];
        let ring = |y: f64, z: f64, size: f64| {
            let c = DVec3::new(at.x, y * r, at.z + z * r);
            (c, [size * r, size * r * 1.12], flat, dark)
        };
        let rings = [
            ring(0.0, 0.62, 1.42),
            ring(0.12, 0.6, 1.45),
            ring(1.35, 0.36, 1.12),
            ring(1.5, 0.35, 0.95),
        ];
        m.hard.rings(&rings, joint);
        return;
    }
    let pad = DVec3::new(at.x, r * 0.92, at.z + toes * 0.35);
    let form = Form::Ellipsoid(pad, DVec3::new(1.18, 0.92, 1.45) * r, DQuat::IDENTITY);
    m.put(form, 0.015, joint);
    for k in 0..4 {
        let x = (k as f64 - 1.5) * r * 0.56;
        let z = toes * 0.35 + r * if k % 3 == 0 { 0.95 } else { 1.25 };
        let toe = DVec3::new(at.x + x, r * 0.5, at.z + z);
        let form = Form::Ellipsoid(toe, DVec3::new(0.36, 0.5, 0.6) * r, DQuat::IDENTITY);
        m.put(form, 0.006, joint);
    }
}

/// What is not of the main colour.
fn coat(
    m: &mut Model,
    b: &Build,
    look: &Look,
    second: Color,
    (fore, aft): (f64, f64),
    from: &dyn Fn(f64, f64, f64) -> DVec3,
) {
    let egg = |c: DVec3, r: DVec3| Form::Ellipsoid(c, r, DQuat::IDENTITY);
    let s = b.skull;
    let under = |y: f64, z: f64| DVec3::new(0.0, y, z);
    let low = b.waist.0[0] - b.waist.1[1];
    let dark: Color = [0.02, 0.015, 0.013];
    match look.kind {
        Kind::Horse => {
            // Dark legs.
            for z in [b.front[3][1] + fore, b.hind[2][1] + aft + 0.03] {
                m.color(
                    egg(under(0.0, z), DVec3::new(0.3, 0.36, 0.2)),
                    0.12,
                    dark,
                    false,
                );
            }
            let end = from(b.muzzle, -0.3 * s, 0.0);
            m.color(
                egg(end, DVec3::splat(b.muzzle_r[1] * 1.6)),
                0.05,
                dark,
                false,
            );
        }
        Kind::Cow => {
            let end = from(b.muzzle, -0.3 * s, 0.0);
            m.color(
                egg(end, DVec3::splat(b.muzzle_r[1] * 1.7)),
                0.02,
                b.nose,
                false,
            );
        }
        _ => {
            m.color(
                egg(
                    under(low - 0.02, 0.0),
                    DVec3::new(0.10, 0.13, b.back * 0.40),
                ),
                0.07,
                second,
                false,
            );
            let throat = under(b.neck[0][0] - 0.06, fore + b.neck[0][1] + 0.12);
            m.color(
                egg(throat, DVec3::new(0.09, 0.2, 0.13)),
                0.07,
                second,
                false,
            );
            let chin = from(b.muzzle * 0.8, -0.9 * s, 0.0);
            m.color(
                egg(chin, DVec3::new(1.0, 0.62, 1.5) * s),
                0.04,
                second,
                false,
            );
        }
    }
    if matches!(look.kind, Kind::Fox | Kind::Dog | Kind::Cat) {
        let socks = if look.kind == Kind::Fox { dark } else { second };
        let high = if look.kind == Kind::Fox { 0.2 } else { 0.07 };
        for z in [b.front[4][1] + fore, b.hind[3][1] + aft] {
            let form = egg(under(0.0, z + 0.03), DVec3::new(0.3, high * 1.4, 0.2));
            m.color(form, 0.05, socks, false);
        }
    }
    if look.kind == Kind::Cow {
        // A blaze, and light lower legs.
        let blaze = from(b.muzzle * 0.45, 0.35 * s, 0.0);
        m.color(
            egg(blaze, DVec3::new(0.32, 0.7, 1.3) * s),
            0.01,
            second,
            false,
        );
        for z in [b.front[3][1] + fore, b.hind[2][1] + aft + 0.03] {
            m.color(
                egg(under(0.06, z), DVec3::new(0.3, 0.2, 0.2)),
                0.02,
                second,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: Kind) -> Look {
        Look {
            kind,
            height: None,
            weight: 0.0,
            color: None,
            second: None,
            patches: None,
            stripes: None,
            eyes: None,
            mane: None,
            fur: 0.0,
            horns: false,
            seed: 1,
        }
    }

    /// How bright the points of the skin are.
    fn bright(look: &Look) -> Vec<f32> {
        let made = animal(look);
        let body = &made.parts[0].mesh;
        body.colors.iter().map(|c| c.iter().sum()).collect()
    }

    #[test]
    fn stripes_darken_and_patches_cover_what_they_say() {
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        let plain = bright(&Look {
            stripes: Some(0.0),
            ..of(Kind::Cat)
        });
        let tabby = bright(&Look {
            stripes: Some(1.0),
            ..of(Kind::Cat)
        });
        assert!(mean(&tabby) < 0.93 * mean(&plain));
        let light = |patches: f64| {
            let v = bright(&Look {
                patches: Some(patches),
                ..of(Kind::Cow)
            });
            v.iter().filter(|b| **b > 1.4).count() as f64 / v.len() as f64
        };
        let (none, some, many) = (light(0.0), light(0.4), light(0.9));
        assert!(
            some > none + 0.1 && many > some + 0.15,
            "{none} {some} {many}"
        );
    }

    #[test]
    fn eyes_look_out_from_under_their_lids_on_both_sides() {
        for kind in [
            Kind::Dog,
            Kind::Cat,
            Kind::Fox,
            Kind::Horse,
            Kind::Cow,
            Kind::Deer,
        ] {
            let made = animal(&of(kind));
            let body = &made.parts[0].mesh;
            let eyes = &made.parts.iter().find(|p| p.name == "eyes").unwrap().mesh;
            let tagged = |t: &str| {
                body.faces
                    .iter()
                    .filter(|f| f.tag.as_deref() == Some(t))
                    .count()
            };
            assert!(tagged("lids") > 400 && tagged("ears") > 600, "{kind:?}");
            assert!(body.faces.iter().all(|f| f.uvs.len() == f.indices.len()));
            let sum: f64 = eyes.positions.iter().map(|p| p[0]).sum();
            let far = eyes.positions.iter().fold(0.0f64, |m, p| m.max(p[0].abs()));
            assert!(
                sum.abs() < 0.02 * far * eyes.positions.len() as f64,
                "{kind:?}"
            );
        }
    }
}

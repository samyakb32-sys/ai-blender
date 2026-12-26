//! Clothes and shoes, cut from a suit and a skirt that fit every body.

use crate::hair::{ridge, Loose};
use crate::look::{Surface, SOLID};
use crate::sheet::{mix, Sheet, Weights};
use crate::{paint, step, Body, Color, Look, Part};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::noise::noise;
use glam::{DVec2, DVec3, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Top {
    Tshirt,
    Shirt,
    Sweater,
    Jacket,
    Dress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bottom {
    Trousers,
    Shorts,
    Skirt,
    LongSkirt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shoes {
    Sneakers,
    Boots,
    Barefoot,
}

impl Top {
    /// Where the sleeves end: 1 at the elbow, 2 at the wrist.
    pub(crate) fn sleeve(self) -> f64 {
        match self {
            Top::Tshirt | Top::Dress => 0.62,
            Top::Shirt | Top::Sweater | Top::Jacket => 1.93,
        }
    }

    /// Room between body and cloth, metres.
    fn loose(self) -> f64 {
        match self {
            Top::Tshirt | Top::Shirt => 0.011,
            Top::Dress => 0.008,
            Top::Sweater => 0.016,
            Top::Jacket => 0.021,
        }
    }
}

impl Bottom {
    /// Where the legs end: 1 at the knee, 2 at the ankle.
    pub(crate) fn leg(self) -> f64 {
        match self {
            Bottom::Trousers => 2.02,
            Bottom::Shorts => 0.82,
            Bottom::Skirt => 0.75,
            Bottom::LongSkirt => 1.6,
        }
    }
}

impl Shoes {
    /// Metres under the foot.
    pub(crate) fn sole(self) -> f64 {
        match self {
            Shoes::Sneakers => 0.018,
            Shoes::Boots => 0.022,
            Shoes::Barefoot => 0.0,
        }
    }

    /// How far above the ankle joint they reach.
    pub(crate) fn height(self) -> Option<f64> {
        match self {
            Shoes::Sneakers => Some(0.022),
            Shoes::Boots => Some(0.11),
            Shoes::Barefoot => None,
        }
    }
}

struct Tailor<'a> {
    body: &'a Body<'a>,
    size: f64,
    seed: u64,
}

fn part(name: &'static str, s: &Sheet, color: Color, roughness: f64) -> Part {
    let (mesh, weights) = s.mesh("cloth");
    Part {
        name,
        mesh,
        weights,
        shapes: Vec::new(),
        color,
        roughness,
        double_sided: true,
        surface: Surface::Plain,
    }
}

impl Tailor<'_> {
    /// Folds: long soft ones that run across the pull of the cloth.
    fn folds(&self, s: &mut Sheet, deep: f64, at: impl Fn(DVec3) -> (DVec3, f64)) {
        let out = s.normals();
        for (p, n) in s.points.iter_mut().zip(&out) {
            let (q, much) = at(*p);
            let f = noise(q / self.size, self.seed, None)
                + 0.5 * noise(q / self.size * 2.1, self.seed + 1, None);
            *p += *n * f * deep * much * self.size;
        }
    }

    /// Below 0 where the neck goes through, in metres from the edge.
    fn neck_hole(&self, kind: Top, p: DVec3) -> f64 {
        // How far below the neck joint, and how much lower for each metre ahead.
        let (low, lean) = match kind {
            Top::Tshirt => (0.050, 0.42),
            Top::Dress => (0.052, 0.52),
            Top::Shirt | Top::Jacket => (0.040, 0.42),
            Top::Sweater => (0.042, 0.36),
        };
        let q = (p - self.body.at("neck")) / self.size;
        // The shoulders rise beside the neck; they stay covered.
        let beside = (q.x.abs() - 0.045).max(0.0);
        (1.6 * beside - low - lean * q.z - q.y) * self.size
    }

    fn top(&self, look: &Look) -> Sheet {
        let b = self.body;
        let size = self.size;
        let (mut s, _) = b.sheet("suit", |_| true);
        let limbs = b.limbs();
        let neck = b.at("neck");
        let kind = look.top;
        let dress = kind == Top::Dress;
        let sleeve = kind.sleeve();
        s.split();
        s.smooth(1);
        s.cut(|p, _| self.neck_hole(kind, p));
        let hem = if dress {
            b.at("spine").y
        } else {
            b.at("hip_l").y - if kind == Top::Jacket { 0.005 } else { 0.03 } * size
        };
        s.cut(|p, w| if limbs(w).0 > 0.4 { 1.0 } else { p.y - hem });
        s.cut(|p, w| {
            let arm = limbs(w).0;
            sleeve + 0.05 - b.along_arm(p) * step(0.25, 0.6, arm)
        });
        let loose = kind.loose() * size;
        let near_neck = |p: DVec3| step(0.02, 0.09, (neck.y - p.y) / size + 0.3 * p.x.abs() / size);
        s.ease(5, |p, _| loose * (0.35 + 0.65 * near_neck(p)));
        let axis = |y: f64| {
            let (hips, chest) = (b.at("hips"), b.at("upper_chest"));
            let t = ((y - hips.y) / (chest.y - hips.y)).clamp(0.0, 1.0);
            DVec2::new(0.0, hips.z + (chest.z - hips.z) * t)
        };
        let down = if dress { 0.9 } else { 0.22 };
        s.hang(axis, down, |p, w| {
            let t = 1.0 - step(0.0, 0.35, limbs(w).0);
            t * step(
                b.at("upper_chest").y + 0.09 * size,
                b.at("upper_chest").y - 0.02 * size,
                p.y,
            )
        });
        let stiff = match kind {
            Top::Tshirt | Top::Dress => 0.0035,
            Top::Shirt => 0.0045,
            Top::Sweater | Top::Jacket => 0.0055,
        };
        self.folds(&mut s, stiff, |p| {
            let arm = b.along_arm(p);
            let on_arm = p.x.abs() > b.at("arm_l").x + 0.01 * size;
            let low = step(neck.y - 0.12 * size, neck.y - 0.35 * size, p.y);
            if on_arm {
                // Rings round the elbow.
                let e = 1.0 - ((arm - 1.0).abs() / 0.8).min(1.0);
                (DVec3::new(arm * 6.0, p.z * 5.0, p.y * 3.0) * size, 0.4 + e)
            } else {
                (
                    DVec3::new(p.x * 13.0, p.y * 7.0 + p.x.abs() * 9.0, p.z * 13.0),
                    0.25 + 0.9 * low,
                )
            }
        });
        s.smooth(1);
        // It hangs from the hips and follows the legs only a little.
        let hips = b.data.bones.iter().position(|n| n == "hips").unwrap_or(0) as u8;
        let legs = |j: u8| {
            let n = &b.data.bones[usize::from(j)];
            n.starts_with("hip_") || n.starts_with("knee_")
        };
        for w in &mut s.weights {
            let all = w.clone();
            let stay: Weights = all
                .iter()
                .map(|(j, v)| (if legs(*j) { hips } else { *j }, *v))
                .collect();
            *w = mix(&[(&all, 0.4), (&stay, 0.6)]);
        }
        s
    }

    /// A ring of cloth that grows from the edge round the neck: each step says how far out and
    /// up it goes, and how wide it stands open in front.
    fn collar(&self, s: &mut Sheet, steps: &[(f64, f64)], open: f64, color: [f32; 3]) {
        let neck = self.body.at("neck");
        let rim = s.rim();
        let near = |i: u32| {
            let p = s.points[i as usize];
            p.y > neck.y - 0.11 * self.size && p.x.abs() < 0.11 * self.size
        };
        let Some(start) = rim.keys().filter(|i| near(**i)).min().copied() else {
            return;
        };
        let mut ring = vec![start];
        while let Some(n) = rim.get(&ring[ring.len() - 1]) {
            if *n == start || ring.len() > rim.len() {
                break;
            }
            ring.push(*n);
        }
        let mid: DVec3 =
            ring.iter().map(|i| s.points[*i as usize]).sum::<DVec3>() / ring.len() as f64;
        let mut rows: Vec<Vec<u32>> = vec![ring.clone()];
        for (out, up) in steps {
            let row = ring.iter().map(|i| {
                let p = s.points[*i as usize];
                let away = DVec3::new(p.x - mid.x, 0.0, p.z - mid.z).normalize_or(DVec3::Z);
                let front = step(0.86, 1.0, away.z) * open;
                let up = up * (1.0 - front);
                s.points.push(p + (away * *out + DVec3::Y * up) * self.size);
                let w = s.weights[*i as usize].clone();
                s.weights.push(w);
                s.points.len() as u32 - 1
            });
            let row = row.collect();
            rows.push(row);
        }
        let n = ring.len();
        for r in rows.windows(2) {
            for i in 0..n {
                let j = (i + 1) % n;
                s.faces.push(vec![r[0][j], r[0][i], r[1][i], r[1][j]]);
                s.uvs.push(vec![[0.0; 2]; 4]);
                s.paint.push(color);
            }
        }
    }

    fn trousers(&self, look: &Look) -> Sheet {
        let b = self.body;
        let size = self.size;
        let (mut s, _) = b.sheet("suit", |_| true);
        let limbs = b.limbs();
        s.cut(|_, w| 0.5 - limbs(w).0);
        s.split();
        s.smooth(1);
        let waist = b.at("spine").y.midpoint(b.at("chest").y);
        s.cut(|p, _| waist - p.y);
        let leg = look.bottom.leg();
        s.cut(|p, _| leg + 0.03 - b.along_leg(p));
        let wide = if look.bottom == Bottom::Shorts {
            0.020
        } else {
            0.014
        } * size;
        s.ease(4, |p, _| {
            0.004 * size + wide * step(-0.05, 0.75, b.along_leg(p))
        });
        self.folds(&mut s, 0.0045, |p| {
            let a = b.along_leg(p);
            let knee = 1.0 - ((a - 1.05).abs() / 0.35).min(1.0);
            let ankle = step(1.5, 1.95, a);
            let hip = step(0.35, 0.0, a.abs());
            (
                DVec3::new(p.x * 9.0, p.y * 19.0 + p.z * 8.0, p.z * 9.0),
                0.25 + 0.7 * knee + 1.1 * ankle + 0.4 * hip,
            )
        });
        s.smooth(1);
        s
    }

    fn skirt(&self, look: &Look) -> Sheet {
        let b = self.body;
        let size = self.size;
        let (mut s, _) = b.sheet("skirt", |_| true);
        s.split();
        s.smooth(2);
        s.split();
        let (hip, foot) = (b.at("hip_l").y, b.at("foot_l").y);
        let leg = look.bottom.leg();
        let end = hip + (foot - hip) * leg / 2.0;
        s.cut(|p, _| p.y - end);
        let c = b.at("hips");
        let top = b.at("spine").y;
        for p in &mut s.points {
            // Folds that open towards the hem.
            let t = ((top - p.y) / (0.5 * size)).clamp(0.0, 1.6);
            let d = DVec2::new(p.x - c.x, p.z - c.z);
            let turn = d.y.atan2(d.x);
            let wave = (turn * 13.0
                + 1.5
                    * noise(
                        DVec3::new(turn.cos(), turn.sin(), 0.3) * 2.0,
                        self.seed,
                        None,
                    ))
            .sin();
            // Close to the body under the hem of the top.
            let under = 0.035 * step(hip - 0.07 * size, hip + 0.02 * size, p.y);
            let by = 1.012 + 0.10 * t + 0.05 * t * wave - under;
            p.x = c.x + d.x * by;
            p.z = c.z + d.y * by;
        }
        s.ease(1, |_, _| 0.004 * size);
        s
    }

    /// Straps across the instep.
    fn laces(&self, s: &mut Sheet, kind: Shoes) {
        let b = self.body;
        let mut tris = Vec::new();
        for f in &s.faces {
            let p = |k: usize| s.points[f[k] as usize].as_vec3();
            tris.extend((1..f.len() - 1).map(|k| Tri {
                v0: p(0),
                e1: p(k) - p(0),
                e2: p(k + 1) - p(0),
            }));
        }
        let bvh = Bvh::new(&tris);
        let color = if kind == Shoes::Sneakers {
            [0.75; 3]
        } else {
            [0.02, 0.015, 0.01]
        };
        for side in ["l", "r"] {
            let (foot, toe) = (b.at(&format!("foot_{side}")), b.at(&format!("toe_{side}")));
            let bone = b
                .data
                .bones
                .iter()
                .position(|n| *n == format!("foot_{side}"));
            let ahead = DVec3::new(toe.x - foot.x, 0.0, toe.z - foot.z);
            let across = ahead.cross(DVec3::Y).normalize();
            for k in 0..5 {
                let at = foot + ahead * (0.42 + 0.13 * f64::from(k)) + DVec3::Y * 0.2 * self.size;
                let path = (-4..=4).filter_map(|i| {
                    let p = at + across * f64::from(i) * 0.0052 * self.size;
                    let hit = bvh.trace(p.as_vec3(), Vec3::NEG_Y, 0.5, false, |_| true)?;
                    Some(p + DVec3::Y * (0.0012 * self.size - f64::from(hit.t)))
                });
                let path: Vec<DVec3> = path.collect();
                if path.len() == 9 {
                    let half = [0.0028 * self.size; 9];
                    let w = |_, _| vec![(bone.unwrap_or(0) as u8, 1.0)];
                    ridge(s, &path, &half, [SOLID[0]; 2], |_| DVec3::Y, color, w);
                }
            }
        }
    }

    fn shoes(&self, look: &Look) -> Option<Sheet> {
        let b = self.body;
        let size = self.size;
        let high = look.shoes.height()? * size;
        let sole = look.shoes.sole();
        let (mut s, _) = b.sheet("suit", |_| true);
        let ankle = b.at("foot_l");
        let toe = b.at("toe_l");
        let limbs = b.limbs();
        s.cut(|_, w| limbs(w).1 - 0.5);
        s.split();
        // Lower in front of and below the ankle bone, higher behind.
        s.cut(|p, _| {
            ankle.y + high - p.y + 0.35 * (ankle.z - p.z).clamp(-0.02 * size, 0.05 * size)
        });
        s.smooth(2);
        s.split();
        s.ease(6, |_, _| 0.0055 * size);
        let low = s.points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        let flat = 0.016 * size;
        for p in &mut s.points {
            // A flat underside with a sole.
            let h = p.y - low;
            let down = step(1.6 * flat, 0.4 * flat, h);
            p.y -= (p.y - 0.0) * down.max(0.0) * if h < 0.8 * flat { 1.0 } else { down };
            // Rounder at the front, which turns up a little.
            let side = if p.x > 0.0 { 1.0 } else { -1.0 };
            let ahead = DVec3::new((toe.x - ankle.x) * side, 0.0, toe.z - ankle.z).normalize();
            let from = *p - DVec3::new(toe.x * side, p.y, toe.z);
            let front = step(-0.02 * size, 0.085 * size, from.dot(ahead));
            *p -= (from - ahead * from.dot(ahead)) * 0.42 * front * front;
            p.y += 0.007 * size * front * step(0.05 * size, 0.0, p.y);
        }
        s.smooth(1);
        let low = s.points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
        for p in &mut s.points {
            p.y = (p.y - low).max(0.0);
        }
        let white = look.shoes == Shoes::Sneakers;
        s.paint.fill(paint(look.shoe_color));
        let edge = if white {
            [0.8, 0.79, 0.76]
        } else {
            [0.03, 0.025, 0.02]
        };
        s.dye(|_| edge, |p, _| p.y - sole - 0.008 * size);
        s.hem(0.003 * size, 0.02 * size);
        self.laces(&mut s, look.shoes);
        Some(s)
    }
}

/// How far a place is from the edge of the neck hole.
fn from_neck(s: &Sheet, body: &Body) -> impl Fn(DVec3) -> f64 {
    let low = body.at("neck").y - 0.16 * body.size;
    let at = |i: u32| s.points[i as usize];
    let edge = s.rim().into_iter().map(|(a, b)| (at(a), at(b)));
    let edge = edge.filter(|(a, _)| a.y > low && a.x.abs() < 0.14 * body.size);
    let edge: Vec<_> = edge.collect();
    move |p| {
        let far = edge.iter().map(|(a, b)| {
            let along = *b - *a;
            let t = (p - *a).dot(along) / along.length_squared().max(1e-18);
            p.distance(*a + along * t.clamp(0.0, 1.0))
        });
        far.fold(f64::MAX, f64::min)
    }
}

pub(crate) fn skirted(look: &Look) -> bool {
    matches!(look.bottom, Bottom::Skirt | Bottom::LongSkirt) || look.top == Top::Dress
}

/// Chains of joints around a skirt.
const HANGS: usize = 12;

/// Joints that let a skirt swing, numbered from `first`: chains side by side from the hips down
/// to the hem. The skirt goes with them instead of the legs.
pub(crate) fn hang(part: &mut Part, body: &Body, first: usize) -> Vec<Loose> {
    let points: Vec<DVec3> = part.mesh.positions.iter().map(|p| (*p).into()).collect();
    let size = body.size;
    let bone = |n: &str| body.data.bones.iter().position(|b| b == n).unwrap_or(0);
    let hips = bone("hips");
    let top = body.at("hip_l").y - 0.045 * size;
    let low = points.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    let long = ((top - low) / (0.12 * size)).round().clamp(2.0, 6.0);
    let part_of = (top - low) / long;
    let long = long as usize;
    let mid = points.iter().sum::<DVec3>() / points.len().max(1) as f64;
    // Which chain, going round, and which joint of it, going down.
    let spot = |p: &DVec3| {
        let round = (p.x - mid.x).atan2(p.z - mid.z) / std::f64::consts::TAU;
        let x = round.rem_euclid(1.0) * HANGS as f64;
        (x.min(HANGS as f64 - 1e-9), (top - p.y) / part_of)
    };
    let mut out: Vec<Loose> = Vec::new();
    for c in 0..HANGS {
        for j in 0..long {
            let (mut sum, mut all) = (DVec3::ZERO, 0.0);
            for p in &points {
                let (x, y) = spot(p);
                let aside = (x - c as f64).abs();
                let aside = aside.min(HANGS as f64 - aside);
                let w = (1.0 - aside).max(0.0) * (1.0 - (y - j as f64).abs() * 2.0).max(0.0);
                sum += *p * w;
                all += w;
            }
            let around = c as f64 / HANGS as f64 * std::f64::consts::TAU;
            let bare = mid + DVec3::new(around.sin(), 0.0, around.cos()) * 0.17 * size;
            let mut at = if all > 1e-6 { sum / all } else { bare };
            at.y = top - part_of * j as f64;
            out.push(Loose {
                name: format!("skirt_{}_{}", c + 1, j + 1),
                parent: if j == 0 { hips } else { first + out.len() - 1 },
                at,
            });
        }
    }
    let ids = |c: usize, j: usize| (first + (c % HANGS) * long + j) as u8;
    for (p, w) in points.iter().zip(&mut part.weights) {
        let (x, y) = spot(p);
        let (c, u) = (x.floor() as usize, x.fract());
        // Halfway between two joints it goes with the upper one alone.
        let y = (y - 0.5).clamp(-1.0, long as f64 - 1.0);
        let (j, v) = (y.floor(), step(0.0, 1.0, y - y.floor()));
        let of = |j: f64| -> Weights {
            if j < 0.0 {
                w.clone()
            } else {
                vec![(ids(c, j as usize), 1.0 - u), (ids(c + 1, j as usize), u)]
            }
        };
        let (upper, lower) = (of(j), of((j + 1.0).min(long as f64 - 1.0)));
        *w = mix(&[(&upper, 1.0 - v), (&lower, v)]);
    }
    out
}

pub(crate) fn clothes(body: &Body, look: &Look) -> Vec<Part> {
    let t = Tailor {
        body,
        size: body.size,
        seed: look.seed,
    };
    let size = body.size;
    let mut out = Vec::new();
    let mut top = t.top(look);
    let shade = |by: f32| move |c: [f32; 3]| c.map(|v| v * by);
    let limbs = body.limbs();
    let cuff = |p: DVec3, w: &Weights, long: f64| {
        let arm = limbs(w).0;
        look.top.sleeve() + 0.05 - long - body.along_arm(p) * step(0.25, 0.6, arm)
    };
    let low = top
        .points
        .iter()
        .zip(&top.weights)
        .filter(|(_, w)| limbs(w).0 < 0.2);
    let low = low.map(|(p, _)| p.y).fold(f64::MAX, f64::min);
    let hem = |p: DVec3, w: &Weights, high: f64| {
        if limbs(w).0 > 0.4 {
            1.0
        } else {
            p.y - low - high * size
        }
    };
    match look.top {
        Top::Tshirt => {
            let from = from_neck(&top, body);
            top.dye(shade(0.78), |p, _| from(p) - 0.016 * size);
        }
        Top::Sweater => {
            let from = from_neck(&top, body);
            top.dye(shade(0.72), |p, _| from(p) - 0.022 * size);
            top.dye(shade(0.72), |p, w| cuff(p, w, 0.24));
            top.dye(shade(0.72), |p, w| hem(p, w, 0.05));
        }
        Top::Jacket => {
            top.dye(shade(0.6), |p, w| cuff(p, w, 0.2));
            top.dye(shade(0.6), |p, w| hem(p, w, 0.045));
            t.collar(
                &mut top,
                &[(-0.006, 0.012), (-0.010, 0.026), (-0.009, 0.036)],
                0.6,
                [0.6; 3],
            );
        }
        Top::Shirt => {
            top.dye(shade(0.88), |p, w| cuff(p, w, 0.2));
            t.collar(
                &mut top,
                &[
                    (-0.007, 0.012),
                    (-0.012, 0.027),
                    (-0.006, 0.031),
                    (0.004, 0.022),
                    (0.014, 0.004),
                ],
                0.85,
                [1.0; 3],
            );
        }
        Top::Dress => {}
    }
    if matches!(look.top, Top::Shirt | Top::Jacket) {
        // The strip where it closes.
        let (half, by) = if look.top == Top::Shirt {
            (0.013, 0.85)
        } else {
            (0.006, 0.35)
        };
        let neck = body.at("neck");
        top.dye(shade(by), |p, _| {
            if p.z > neck.z {
                p.x.abs() - half * size
            } else {
                1.0
            }
        });
    }
    top.hem(0.0018 * size, 0.014 * size);
    let rough = if look.top == Top::Jacket { 0.6 } else { 0.85 };
    out.push(part("top", &top, look.top_color, rough));

    let mut low = if skirted(look) {
        t.skirt(look)
    } else {
        t.trousers(look)
    };
    low.hem(0.0018 * size, 0.014 * size);
    let color = if look.top == Top::Dress {
        look.top_color
    } else {
        look.bottom_color
    };
    out.push(part("bottom", &low, color, 0.85));
    if let Some(shoes) = t.shoes(look) {
        out.push(part("shoes", &shoes, [1.0; 3], 0.5));
    }
    out
}

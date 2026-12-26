//! Clothes and shoes, cut from a suit and a skirt that fit every body.

use crate::hair::{ridge, Loose};
use crate::look::{Fabric, Surface, SOLID};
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

fn part(name: &'static str, s: &Sheet, color: Color, roughness: f64, of: Surface) -> Part {
    let (mut mesh, weights) = s.mesh("cloth");
    if matches!(of, Surface::Cloth(_)) {
        // Creases are round however deep.
        mesh.smooth_deg = Some(180.0);
    }
    Part {
        name,
        mesh,
        weights,
        shapes: Vec::new(),
        color,
        roughness,
        double_sided: true,
        surface: of,
    }
}

impl Tailor<'_> {
    /// Creases: soft ridges that stand out from the cloth, never into the body. `at` stretches
    /// space along them, and says how high they are.
    fn folds(&self, s: &mut Sheet, deep: f64, at: impl Fn(DVec3) -> (DVec3, f64)) {
        let out = s.normals();
        for (p, n) in s.points.iter_mut().zip(&out) {
            let (q, much) = at(*p);
            let q = q / self.size;
            // Highest where the noise is 0, which is along winding lines.
            let ridge = |q: DVec3, seed| {
                let v = noise(q, seed, None).abs() / 0.34;
                (1.0 - v * v).max(0.0).powi(2)
            };
            let here = 0.55 + 1.1 * noise(q * 0.45, self.seed + 2, None);
            let f = ridge(q, self.seed) * here.clamp(0.0, 1.0)
                + 0.45 * ridge(q * 1.9, self.seed + 1) * (1.1 - here).clamp(0.0, 1.0);
            *p += *n * f * deep * much * self.size;
        }
    }

    /// Lays the threads: round the arms and the legs, and round the body.
    fn thread(&self, s: &mut Sheet, of: Fabric, legs: bool) {
        let b = self.body;
        let limbs = b.limbs();
        let (hips, chest) = (b.at("hips"), b.at("upper_chest"));
        let crotch = b.at("hip_l").y - 0.06 * self.size;
        // Along a limb that bends, turning little by little.
        let limb = |joints: [&str; 3], side: &str| {
            let [a, m, c] = joints.map(|n| b.at(&format!("{n}_{side}")));
            let (up, low) = (m - a, c - m);
            move |p: DVec3| {
                let on = |a: DVec3, way: DVec3| (p - a).dot(way) / way.length_squared();
                let (first, second) = (on(a, up).min(1.0), on(m, low).max(0.0));
                let t = first + second;
                let bend = step(0.6, 1.4, t);
                // The corner of the middle line is cut, or threads would crowd inside it.
                let near = (1.0 - (t - 1.0).abs() / 0.4).max(0.0);
                let at = a + up * first + low * second + (low - up) * 0.05 * near * near;
                let way = up.normalize().lerp(low.normalize(), bend).normalize();
                (at, way, up.length() * first + low.length() * second)
            }
        };
        let arms = ["l", "r"].map(|s| limb(["arm", "elbow", "hand"], s));
        let shins = ["l", "r"].map(|s| limb(["hip", "knee", "foot"], s));
        let body = |p: DVec3| {
            let t = (chest.y - p.y) / (chest.y - hips.y);
            // The neck stands in front of the spine.
            let neck = step(chest.y, b.at("neck").y, p.y) * 0.04 * self.size;
            let z = chest.z + (hips.z - chest.z) * t.clamp(0.0, 1.0) + neck;
            let at = DVec3::new(0.0, p.y, z);
            (at, DVec3::NEG_Y, chest.y - p.y)
        };
        s.lay(of.tile() * self.size, |p, w| {
            let side = usize::from(p.x < 0.0);
            if limbs(w).0 > 0.5 {
                (&arms[side], 0.36 * self.size)
            } else if legs && p.y < crotch {
                (&shins[side], 0.48 * self.size)
            } else {
                (&body, self.size)
            }
        });
    }

    /// Buttons down the front.
    fn buttons(&self, s: &mut Sheet) {
        const ROUND: usize = 14;
        let front: Vec<(DVec3, usize)> = (0..s.points.len())
            .map(|i| (s.points[i], i))
            .filter(|(p, _)| p.z > self.body.at("neck").z && p.x.abs() < 0.03 * self.size)
            .collect();
        let (lo, hi) = front.iter().fold((f64::MAX, f64::MIN), |(l, h), (p, _)| {
            (l.min(p.y), h.max(p.y))
        });
        let mut y = hi - 0.035 * self.size;
        while y > lo + 0.03 * self.size {
            let far = |p: &DVec3| DVec2::new(p.x, p.y - y).length_squared();
            let near = front.iter().min_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
            let Some((p, i)) = near else { return };
            let weights = s.weights[*i].clone();
            let out = {
                // As steep as the front is there.
                let other = |by: f64| {
                    let far = |p: &DVec3| DVec2::new(p.x, p.y - y - by).length_squared();
                    let n = front.iter().min_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
                    n.map_or(*p, |n| n.0)
                };
                let up = other(0.02 * self.size) - other(-0.02 * self.size);
                DVec3::new(0.0, -up.z, up.y).normalize_or(DVec3::Z)
            };
            let up = DVec3::X.cross(out) * -1.0;
            let mid = DVec3::new(0.0, y, p.z + (y - p.y) * up.z / up.y);
            let first = s.points.len() as u32;
            for (r, h) in [
                (0.0056, 0.0),
                (0.0056, 0.0022),
                (0.0044, 0.0030),
                (0.0036, 0.0022),
            ] {
                for k in 0..ROUND {
                    let a = k as f64 / ROUND as f64 * std::f64::consts::TAU;
                    let at = DVec3::X * a.cos() * r + up * a.sin() * r + out * h;
                    s.points.push(mid + at * self.size);
                    s.weights.push(weights.clone());
                }
            }
            let n = ROUND as u32;
            for ring in 0..3 {
                for k in 0..n {
                    let (a, b) = (first + ring * n + k, first + ring * n + (k + 1) % n);
                    s.faces.push(vec![a, b, b + n, a + n]);
                    s.uvs.push(vec![[0.0; 2]; 4]);
                    s.paint.push([0.42; 3]);
                }
            }
            s.faces.push((0..n).map(|k| first + 3 * n + k).collect());
            s.uvs.push(vec![[0.0; 2]; ROUND]);
            s.paint.push([0.36; 3]);
            y -= 0.088 * self.size;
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
        let down = if dress { 0.9 } else { 0.10 };
        s.hang(axis, down, |p, w| {
            let t = 1.0 - step(0.0, 0.35, limbs(w).0);
            t * step(
                b.at("upper_chest").y + 0.09 * size,
                b.at("upper_chest").y - 0.02 * size,
                p.y,
            )
        });
        let deep = match kind {
            Top::Dress => 0.007,
            Top::Tshirt => 0.0125,
            Top::Shirt | Top::Jacket => 0.0155,
            Top::Sweater => 0.013,
        };
        s.split();
        let wrist = sleeve > 1.5;
        self.folds(&mut s, deep, |p| {
            let arm = b.along_arm(p);
            let on_arm = p.x.abs() > b.at("arm_l").x + 0.01 * size;
            let low = step(neck.y - 0.12 * size, neck.y - 0.35 * size, p.y);
            if on_arm {
                // Rings that wind round the elbow, and where the sleeve is pushed up at the wrist.
                let e = 1.0 - ((arm - 0.95).abs() / 0.55).min(1.0);
                let end = if wrist {
                    step(1.45, 1.75, arm) * step(1.9, 1.8, arm)
                } else {
                    0.0
                };
                (
                    DVec3::new(
                        arm * 4.6 + p.z / size * 7.0,
                        p.z / size * 6.0,
                        p.y / size * 2.0,
                    ) * size,
                    (0.15 + 0.9 * e + 0.8 * end) * step(0.15, 0.5, arm),
                )
            } else {
                // From the armpits and the chest down and inwards; it gathers above the hem.
                let q = p / size;
                let pit = (p - b.at(if p.x > 0.0 { "arm_l" } else { "arm_r" })) / size;
                let pit = step(0.17, 0.05, (pit + DVec3::Y * 0.07).length());
                let gather = step(hem + 0.16 * size, hem + 0.05 * size, p.y);
                let lean = q.y * (3.0 + 5.0 * gather) + q.x.abs() * (7.0 - 5.0 * gather);
                (
                    DVec3::new(q.x * 9.5, lean, q.z * 9.5) * size,
                    (0.85 * low + 0.45 * pit) * step(hem, hem + 0.03 * size, p.y).max(0.25),
                )
            }
        });
        s.smooth(1);
        s.even_edges(14);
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
    /// up it goes, and how wide it stands open in front. The last `fall` steps hang down in two
    /// points that part in front.
    fn collar(&self, s: &mut Sheet, steps: &[(f64, f64)], open: f64, fall: usize, color: [f32; 3]) {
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
        // The cut edge is a little ragged; the collar is not.
        let n = ring.len();
        let mut line: Vec<DVec3> = ring.iter().map(|i| s.points[*i as usize]).collect();
        for _ in 0..8 {
            let of = |k: usize| line[(k + n - 1) % n].midpoint(line[(k + 1) % n]);
            line = (0..n).map(|k| line[k].midpoint(of(k))).collect();
        }
        let ahead = |p: DVec3| (p.z - mid.z) / (p.x - mid.x).hypot(p.z - mid.z).max(1e-9);
        // What folds over shows its other side: it is a piece of its own, the other way round.
        let first = if fall > 0 {
            let copy = |i: &u32| {
                s.points.push(s.points[*i as usize]);
                s.weights.push(s.weights[*i as usize].clone());
                s.points.len() as u32 - 1
            };
            ring.iter().map(copy).collect()
        } else {
            ring.clone()
        };
        let mut rows: Vec<Vec<u32>> = vec![first];
        for (k, (out, up)) in steps.iter().enumerate() {
            let hang = (k + 1 + fall).saturating_sub(steps.len()) as f64 / fall.max(1) as f64;
            let row = ring.iter().zip(&line).map(|(i, p)| {
                let p = *p;
                let away = DVec3::new(p.x - mid.x, 0.0, p.z - mid.z).normalize_or(DVec3::Z);
                let front = step(0.86, 1.0, away.z) * open;
                let point = step(0.55, 0.97, away.z) * hang;
                let up = up * (1.0 - front) - 0.034 * point;
                let out = &(out + 0.006 * point);
                s.points.push(p + (away * *out + DVec3::Y * up) * self.size);
                let w = s.weights[*i as usize].clone();
                s.weights.push(w);
                s.points.len() as u32 - 1
            });
            let row = row.collect();
            rows.push(row);
        }
        for (k, r) in rows.windows(2).enumerate() {
            for i in 0..n {
                let j = (i + 1) % n;
                let parted = ahead(line[i]).max(ahead(line[j])) > 0.985;
                if parted && k + fall >= steps.len() {
                    continue;
                }
                let mut face = vec![r[0][j], r[0][i], r[1][i], r[1][j]];
                if fall > 0 {
                    face.reverse();
                }
                s.faces.push(face);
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
        // Flat where the top hangs over it.
        let hip = b.at("hip_l").y;
        let out = move |p: DVec3| step(hip - 0.035 * size, hip - 0.12 * size, p.y);
        // Straight down from the thigh: wider where the leg is thin.
        s.ease(4, |p, _| {
            let a = b.along_leg(p);
            (0.004 + 0.018 * step(0.0, 0.6, a) * out(p) + 0.016 * step(1.45, 1.95, a)) * size
        });
        // The heel does not show.
        for p in &mut s.points {
            let side = if p.x >= 0.0 { "l" } else { "r" };
            let [knee, foot] = ["knee", "foot"].map(|n| b.at(&format!("{n}_{side}")));
            let down = (foot - knee).normalize();
            let on = knee + down * (*p - knee).dot(down);
            let d = *p - on;
            let ahead = (d.z / d.length().max(1e-9)).max(0.0);
            let most = (0.073 + 0.02 * ahead + 0.03 * step(1.6, 1.1, b.along_leg(*p))) * size;
            if b.along_leg(*p) > 1.1 && d.length() > most {
                *p = on + d.normalize() * (most + 0.15 * (d.length() - most));
            }
        }
        s.split();
        self.folds(&mut s, 0.014, |p| {
            let a = b.along_leg(p);
            let q = p / size;
            let knee = 1.0 - ((a - 1.02).abs() / 0.33).min(1.0);
            let ankle = step(1.5, 1.85, a) * step(leg, leg - 0.16, a);
            // Fanning out from between the legs.
            let hip = step(0.5, 0.08, a) * step(-0.25, 0.0, a);
            let across = 5.0 + 9.0 * knee + 11.0 * ankle;
            (
                DVec3::new(
                    q.x * 8.0,
                    q.y * across + q.x.abs() * 12.0 * hip + q.z * 6.0,
                    q.z * 8.0,
                ) * size,
                (0.10 + 0.65 * knee + 0.95 * ankle + 0.55 * hip) * out(p),
            )
        });
        s.smooth(1);
        s.even_edges(8);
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
                    ridge(
                        s,
                        &path,
                        (&half, 0.45),
                        [SOLID[0]; 2],
                        |_| DVec3::Y,
                        color,
                        w,
                    );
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
                0,
                [0.6; 3],
            );
        }
        Top::Shirt => {
            top.dye(shade(0.88), |p, w| cuff(p, w, 0.2));
            t.collar(
                &mut top,
                &[
                    (-0.006, 0.012),
                    (-0.009, 0.030),
                    (-0.004, 0.036),
                    (0.003, 0.031),
                    (0.009, 0.016),
                    (0.014, -0.001),
                ],
                0.45,
                3,
                [1.0; 3],
            );
        }
        Top::Dress => {}
    }
    let cloth = match look.top {
        Top::Tshirt | Top::Dress => Fabric::Jersey,
        Top::Shirt => Fabric::Weave,
        Top::Sweater => Fabric::Knit,
        Top::Jacket => Fabric::Shell,
    };
    if matches!(look.top, Top::Tshirt | Top::Shirt) {
        // A seam above the hem and at the end of short sleeves.
        for (by, high) in [(0.62, 0.0205), (1.0 / 0.62, 0.0190)] {
            top.dye(shade(by), |p, w| hem(p, w, high));
            if look.top == Top::Tshirt {
                top.dye(shade(by), |p, w| cuff(p, w, high * 4.0));
            }
        }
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
    t.thread(&mut top, cloth, false);
    top.hem(0.0016 * size, 0.009 * size);
    if look.top == Top::Shirt {
        t.buttons(&mut top);
    }
    let rough = if look.top == Top::Jacket { 0.62 } else { 0.85 };
    out.push(part(
        "top",
        &top,
        look.top_color,
        rough,
        Surface::Cloth(cloth),
    ));

    let mut low = if skirted(look) {
        t.skirt(look)
    } else {
        t.trousers(look)
    };
    let cloth = match (look.top, look.bottom) {
        (Top::Dress, _) => Fabric::Jersey,
        (_, Bottom::Trousers | Bottom::Shorts) => Fabric::Twill,
        _ => Fabric::Weave,
    };
    t.thread(&mut low, cloth, !skirted(look));
    low.hem(0.0016 * size, 0.009 * size);
    let color = if look.top == Top::Dress {
        look.top_color
    } else {
        look.bottom_color
    };
    out.push(part("bottom", &low, color, 0.85, Surface::Cloth(cloth)));
    if let Some(shoes) = t.shoes(look) {
        out.push(part("shoes", &shoes, [1.0; 3], 0.5, Surface::Plain));
    }
    out
}

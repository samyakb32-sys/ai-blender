//! The mouth of an animal: a cut through the muzzle along the line of its lips, what is behind
//! it, and which part of the skin goes with the lower jaw.

use crate::sheet::Sheet;
use crate::{step, Weights};
use engine3d_geometry::{Face, Mesh};
use glam::DVec3;
use std::collections::HashMap;

/// Where the lips are, seen along the muzzle.
pub struct Lips {
    pub origin: DVec3,
    pub ahead: DVec3,
    pub up: DVec3,
    /// How far ahead and how high the line of the lips is, from the corner to the front.
    pub line: Vec<[f64; 2]>,
    /// How far ahead the skin begins to go with the jaw.
    pub hinge: f64,
    /// Half as wide as the muzzle can be.
    pub wide: f64,
    pub head: u8,
    pub jaw: u8,
}

/// The sides of the mouth: how far ahead, and half the width there, squared.
pub struct Sides(Vec<[f64; 2]>);

impl Sides {
    pub fn front(&self) -> f64 {
        self.0.last().map_or(0.0, |s| s[0])
    }
    pub fn half(&self, a: f64) -> f64 {
        let k = self.0.partition_point(|s| s[0] < a);
        let of = |k: usize| self.0[k.min(self.0.len() - 1)];
        let (p, q) = (of(k.saturating_sub(1)), of(k));
        let t = ((a - p[0]) / (q[0] - p[0]).max(1e-9)).clamp(0.0, 1.0);
        (p[1] + (q[1] - p[1]) * t).max(0.0).sqrt()
    }
}

impl Lips {
    /// Ahead, up, to the side.
    pub fn local(&self, p: DVec3) -> [f64; 3] {
        let d = p - self.origin;
        [d.dot(self.ahead), d.dot(self.up), d.x]
    }
    pub fn at(&self, a: f64, u: f64, x: f64) -> DVec3 {
        self.origin + self.ahead * a + self.up * u + DVec3::X * x
    }
    pub fn corner(&self) -> f64 {
        self.line[0][0]
    }
    pub fn high(&self, a: f64) -> f64 {
        let k = self.line.partition_point(|l| l[0] < a);
        if k == 0 || k == self.line.len() {
            return self.line[k.min(self.line.len() - 1)][1];
        }
        let (p, q) = (self.line[k - 1], self.line[k]);
        p[1] + (q[1] - p[1]) * (a - p[0]) / (q[0] - p[0]).max(1e-9)
    }
    /// How much of what lies `deep` under the lips goes with the jaw.
    pub fn share(&self, a: f64, deep: f64) -> f64 {
        let corner = self.corner();
        let long = self.line[self.line.len() - 1][0] - corner;
        let lip = step(0.0, 0.3 * long, a - corner);
        let cheek = step(self.hinge, corner, a) * step(0.0, 0.5 * self.wide, deep);
        lip.max(cheek)
    }
    pub fn hold(&self, a: f64, deep: f64) -> Weights {
        let s = self.share(a, deep);
        let mut out = vec![(self.jaw, s), (self.head, 1.0 - s)];
        out.retain(|w| w.1 > 1e-3);
        out
    }

    /// Cuts the mouth open, and gives the skin under it to the jaw.
    pub fn cut(&self, mesh: &mut Mesh, weights: &mut Vec<Weights>) -> Sides {
        let corner = self.corner();
        let at: Vec<[f64; 3]> = mesh
            .positions
            .iter()
            .map(|p| self.local(DVec3::from_array(*p)))
            .collect();
        let over: Vec<f64> = at.iter().map(|p| p[1] - self.high(p[0])).collect();
        // The skin itself first.
        for (i, w) in weights.iter_mut().enumerate() {
            let [a, _, x] = at[i];
            let was: f64 = w
                .iter()
                .filter(|w| w.0 == self.jaw || w.0 == self.head)
                .map(|w| w.1)
                .sum();
            w.retain(|w| w.0 != self.jaw && w.0 != self.head);
            let near = x.abs() < 1.6 * self.wide && over[i] < 0.0;
            let s = if near { self.share(a, -over[i]) } else { 0.0 };
            for (j, share) in [(self.jaw, s), (self.head, 1.0 - s)] {
                if was * share > 1e-3 {
                    w.push((j, was * share));
                }
            }
            w.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            w.truncate(4);
            let sum: f64 = w.iter().map(|w| w.1).sum();
            w.iter_mut().for_each(|w| w.1 /= sum.max(1e-12));
        }
        let mut made: HashMap<(u32, u32), Option<[u32; 2]>> = HashMap::new();
        let mut sides: Vec<[f64; 2]> = Vec::new();
        let mut faces = Vec::with_capacity(mesh.faces.len());
        for f in std::mem::take(&mut mesh.faces) {
            let n = f.indices.len();
            // Once round, with what the cut puts in between; which parts belong to which half.
            let (mut upper, mut lower, mut whole) = (Vec::new(), Vec::new(), Vec::new());
            let mut cuts = 0;
            for c in 0..n {
                let (i, j) = (f.indices[c], f.indices[(c + 1) % n]);
                let (fi, fj) = (over[i as usize], over[j as usize]);
                let high = fi >= 0.0;
                if high { &mut upper } else { &mut lower }.push(i);
                whole.push(i);
                if high == (fj >= 0.0) {
                    continue;
                }
                let new = *made.entry((i.min(j), i.max(j))).or_insert_with(|| {
                    let (p, q) = (at[i as usize], at[j as usize]);
                    let t = fi / (fi - fj);
                    let [a, u, x] = [0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * t);
                    if a <= corner || x.abs() > 1.6 * self.wide {
                        return None;
                    }
                    sides.push([a, x * x]);
                    let first = mesh.positions.len() as u32;
                    let color = [0, 1, 2].map(|k| {
                        let (p, q) = (mesh.colors[i as usize][k], mesh.colors[j as usize][k]);
                        p + (q - p) * t as f32
                    });
                    for hold in [vec![(self.head, 1.0)], self.hold(a, 0.0)] {
                        mesh.positions.push(self.at(a, u, x).to_array());
                        mesh.colors.push(color);
                        weights.push(hold);
                    }
                    Some([first, first + 1])
                });
                if let Some([up, low]) = new {
                    cuts += 1;
                    upper.push(up);
                    lower.push(low);
                    whole.extend(if high { [up, low] } else { [low, up] });
                }
            }
            let mut put = |indices: Vec<u32>| {
                if indices.len() > 2 {
                    faces.push(Face {
                        indices,
                        uvs: Vec::new(),
                        tag: f.tag.clone(),
                    });
                }
            };
            if cuts == 2 {
                put(upper);
                put(lower);
            } else if cuts == 0 {
                faces.push(f);
            } else {
                // The corner of the mouth, or a face the cut meets more often than twice.
                put(whole);
            }
        }
        mesh.faces = faces;
        sides.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let even = |k: usize| {
            let near = &sides[k.saturating_sub(2)..(k + 3).min(sides.len())];
            let n = near.len() as f64;
            [0, 1].map(|i| near.iter().map(|s| s[i]).sum::<f64>() / n)
        };
        let mut out: Vec<[f64; 2]> = (0..sides.len()).map(even).collect();
        if let Some(last) = sides.last() {
            out.push([last[0], 0.0]);
        }
        Sides(out)
    }

    /// Palate and floor of the mouth, each from lip to lip. `skin` tells how far a point is
    /// from the skin, less than nothing inside.
    pub fn inside(&self, sides: &Sides, skin: impl Fn(DVec3) -> f64) -> Sheet {
        const ALONG: usize = 14;
        const BACK: usize = 4;
        const ACROSS: usize = 10;
        let mut s = Sheet::default();
        let (corner, front) = (self.corner(), sides.front());
        for way in [1.0, -1.0] {
            let first = s.points.len() as u32;
            for i in 0..=ALONG + BACK {
                let t = (i as f64 / ALONG as f64).min(1.0);
                let back = i.saturating_sub(ALONG) as f64 / BACK as f64;
                let a = front - (front - corner) * t * t - back * (corner - self.hinge) * 0.8;
                let half = sides.half(a.max(corner + 1e-4)) * (1.0 - 0.5 * back);
                let arch = half.min(self.wide) * 0.5 * (1.0 - back * back);
                for k in 0..=ACROSS {
                    let v = k as f64 / ACROSS as f64 * 2.0 - 1.0;
                    let v = (v * std::f64::consts::FRAC_PI_2).sin();
                    let most = arch * (1.0 - v.powi(4));
                    let at = |deep: f64| self.at(a, self.high(a) + way * deep, v * half);
                    let fits = |deep: &f64| skin(at(*deep)) < -0.10 * self.wide;
                    let mut less = (0..10).map(|k| most * (1.0 - f64::from(k) / 10.0));
                    let deep = less.find(fits).unwrap_or(0.0);
                    s.points.push(at(deep));
                    s.weights.push(if way > 0.0 {
                        vec![(self.head, 1.0)]
                    } else {
                        self.hold(a, deep)
                    });
                }
            }
            let row = ACROSS as u32 + 1;
            for i in 0..(ALONG + BACK) as u32 {
                let t = f64::from(i) / (ALONG + BACK) as f64;
                let c = crate::blend([0.30, 0.095, 0.085], [0.025, 0.006, 0.006], t);
                for k in 0..ACROSS as u32 {
                    let at = first + i * row + k;
                    let mut f = vec![at, at + 1, at + row + 1, at + row];
                    // The palate is seen from below, the floor from above.
                    if way > 0.0 {
                        f.reverse();
                    }
                    s.faces.push(f);
                    s.uvs.push(vec![[0.0; 2]; 4]);
                    s.paint.push(crate::paint(c));
                }
            }
        }
        s
    }
}

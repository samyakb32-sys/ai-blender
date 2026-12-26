//! Cloth as a sheet of polygons that knows which joints carry it: cut, split, smoothed, let out.

use engine3d_geometry::{Face, Mesh};
use glam::{DVec2, DVec3};
use std::collections::HashMap;

/// Joint and share.
pub type Weights = Vec<(u8, f64)>;

#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub points: Vec<DVec3>,
    pub weights: Vec<Weights>,
    pub faces: Vec<Vec<u32>>,
    pub uvs: Vec<Vec<[f32; 2]>>,
    /// Colour of each face, times that of the material.
    pub paint: Vec<[f32; 3]>,
}

/// A mixture of the weights of several points.
pub fn mix(of: &[(&Weights, f64)]) -> Weights {
    let mut out: Weights = Vec::new();
    for (w, share) in of {
        for (j, v) in w.iter() {
            match out.iter_mut().find(|o| o.0 == *j) {
                Some(o) => o.1 += v * share,
                None => out.push((*j, v * share)),
            }
        }
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    out.truncate(4);
    let sum: f64 = out.iter().map(|w| w.1).sum();
    out.iter_mut().for_each(|w| w.1 /= sum.max(1e-12));
    out
}

/// The middle of a part of the body beside a point, the way down there, metres along.
pub type Around<'a> = &'a dyn Fn(DVec3) -> (DVec3, DVec3, f64);

impl Sheet {
    /// Leaves out points that no face uses.
    pub fn tidy(&mut self) {
        let mut to = vec![u32::MAX; self.points.len()];
        let (mut points, mut weights) = (Vec::new(), Vec::new());
        for i in self.faces.iter_mut().flatten() {
            let at = *i as usize;
            if to[at] == u32::MAX {
                to[at] = points.len() as u32;
                points.push(self.points[at]);
                weights.push(std::mem::take(&mut self.weights[at]));
            }
            *i = to[at];
        }
        (self.points, self.weights) = (points, weights);
    }

    /// Cuts the sheet where `field` is 0 and keeps what is above.
    pub fn cut(&mut self, field: impl Fn(DVec3, &Weights) -> f64) {
        self.divide(field, None);
        self.tidy();
    }

    /// Paints what lies below 0 of `field`, with a sharp edge.
    pub fn dye(
        &mut self,
        below: impl Fn([f32; 3]) -> [f32; 3],
        field: impl Fn(DVec3, &Weights) -> f64,
    ) {
        self.divide(field, Some(&below));
    }

    fn divide(
        &mut self,
        field: impl Fn(DVec3, &Weights) -> f64,
        dye: Option<&dyn Fn([f32; 3]) -> [f32; 3]>,
    ) {
        let of: Vec<f64> = (0..self.points.len())
            .map(|i| field(self.points[i], &self.weights[i]))
            .collect();
        let mut made: HashMap<(u32, u32), u32> = HashMap::new();
        let (mut faces, mut uvs, mut paint) = (Vec::new(), Vec::new(), Vec::new());
        for (k, f) in self.faces.iter().enumerate() {
            let (mut face, mut uv) = (Vec::new(), Vec::new());
            let (mut under, mut under_uv) = (Vec::new(), Vec::new());
            for c in 0..f.len() {
                let d = (c + 1) % f.len();
                let (a, b) = (f[c], f[d]);
                let (fa, fb) = (of[a as usize], of[b as usize]);
                let (ua, ub) = (self.uvs[k][c], self.uvs[k][d]);
                if fa >= 0.0 {
                    face.push(a);
                    uv.push(ua);
                } else {
                    under.push(a);
                    under_uv.push(ua);
                }
                if (fa >= 0.0) != (fb >= 0.0) {
                    let t = fa / (fa - fb);
                    let i = *made.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        let (p, q) = (self.points[a as usize], self.points[b as usize]);
                        self.points.push(p.lerp(q, t));
                        let w = mix(&[
                            (&self.weights[a as usize], 1.0 - t),
                            (&self.weights[b as usize], t),
                        ]);
                        self.weights.push(w);
                        self.points.len() as u32 - 1
                    });
                    let u = [0, 1].map(|k| ua[k] + (ub[k] - ua[k]) * t as f32);
                    face.push(i);
                    uv.push(u);
                    under.push(i);
                    under_uv.push(u);
                }
            }
            if let Some(dye) = dye.filter(|_| under.len() > 2) {
                faces.push(under);
                uvs.push(under_uv);
                paint.push(dye(self.paint[k]));
            }
            if face.len() > 2 {
                faces.push(face);
                uvs.push(uv);
                paint.push(self.paint[k]);
            }
        }
        (self.faces, self.uvs, self.paint) = (faces, uvs, paint);
    }

    /// Every polygon becomes four-sided pieces around its middle.
    pub fn split(&mut self) {
        let mut middle: HashMap<(u32, u32), u32> = HashMap::new();
        let (mut faces, mut uvs, mut paint) = (Vec::new(), Vec::new(), Vec::new());
        for (k, f) in std::mem::take(&mut self.faces).iter().enumerate() {
            let n = f.len();
            let half: Vec<u32> = (0..n)
                .map(|c| {
                    let (a, b) = (f[c], f[(c + 1) % n]);
                    *middle.entry((a.min(b), a.max(b))).or_insert_with(|| {
                        let (i, j) = (a as usize, b as usize);
                        self.points.push(self.points[i].midpoint(self.points[j]));
                        let w = mix(&[(&self.weights[i], 0.5), (&self.weights[j], 0.5)]);
                        self.weights.push(w);
                        self.points.len() as u32 - 1
                    })
                })
                .collect();
            let share = 1.0 / n as f64;
            let sum: DVec3 = f.iter().map(|i| self.points[*i as usize]).sum();
            let all: Vec<_> = f
                .iter()
                .map(|i| (&self.weights[*i as usize], share))
                .collect();
            let w = mix(&all);
            self.points.push(sum * share);
            self.weights.push(w);
            let center = self.points.len() as u32 - 1;
            let uv = &self.uvs[k];
            let mean = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let mid = [0, 1].map(|c| uv.iter().map(|u| u[c]).sum::<f32>() / n as f32);
            for c in 0..n {
                let before = (c + n - 1) % n;
                faces.push(vec![f[c], half[c], center, half[before]]);
                let (a, b) = (uv[(c + 1) % n], uv[before]);
                uvs.push(vec![uv[c], mean(uv[c], a), mid, mean(uv[c], b)]);
                paint.push(self.paint[k]);
            }
        }
        (self.faces, self.uvs, self.paint) = (faces, uvs, paint);
    }

    /// Edges of one face only, going round the hole: from a point to the next.
    pub fn rim(&self) -> HashMap<u32, u32> {
        let mut seen: HashMap<(u32, u32), bool> = HashMap::new();
        for f in &self.faces {
            for c in 0..f.len() {
                seen.insert((f[c], f[(c + 1) % f.len()]), true);
            }
        }
        let alone = seen.keys().filter(|(a, b)| !seen.contains_key(&(*b, *a)));
        alone.map(|(a, b)| (*a, *b)).collect()
    }

    /// Points go towards the middle of those around them; the edge only along itself.
    pub fn smooth(&mut self, rounds: usize) {
        let n = self.points.len();
        let rim = self.rim();
        let mut around: Vec<Vec<u32>> = vec![Vec::new(); n];
        for f in &self.faces {
            for c in 0..f.len() {
                let (a, b) = (f[c], f[(c + 1) % f.len()]);
                for (a, b) in [(a, b), (b, a)] {
                    let both = rim.contains_key(&a)
                        && !(rim.get(&a) == Some(&b) || rim.get(&b) == Some(&a));
                    if !both && !around[a as usize].contains(&b) {
                        around[a as usize].push(b);
                    }
                }
            }
        }
        for _ in 0..rounds {
            let of = |i: usize| {
                let all = &around[i];
                if all.is_empty() {
                    return self.points[i];
                }
                let sum: DVec3 = all.iter().map(|k| self.points[*k as usize]).sum();
                self.points[i].midpoint(sum / all.len() as f64)
            };
            self.points = (0..n).map(of).collect();
        }
    }

    pub fn normals(&self) -> Vec<DVec3> {
        let mut out = vec![DVec3::ZERO; self.points.len()];
        for f in &self.faces {
            let p = |c: usize| self.points[f[c % f.len()] as usize];
            let n: DVec3 = (1..f.len() - 1)
                .map(|c| (p(c) - p(0)).cross(p(c + 1) - p(0)))
                .sum();
            f.iter().for_each(|i| out[*i as usize] += n);
        }
        out.iter().map(|n| n.normalize_or(DVec3::Y)).collect()
    }

    /// Smooth, but nowhere closer to where it was than `ease` metres.
    pub fn ease(&mut self, rounds: usize, ease: impl Fn(DVec3, &Weights) -> f64) {
        let was = self.points.clone();
        let out = self.normals();
        let by: Vec<f64> = (0..was.len())
            .map(|i| ease(was[i], &self.weights[i]))
            .collect();
        for i in 0..was.len() {
            self.points[i] += out[i] * by[i];
        }
        for _ in 0..rounds {
            self.smooth(1);
            for i in 0..was.len() {
                let gap = (self.points[i] - was[i]).dot(out[i]);
                self.points[i] += out[i] * (by[i] - gap).max(0.0);
            }
        }
    }

    /// Lets it hang down from where it is widest, around an upright axis (x and z at a height),
    /// where `loose` (0 to 1) says. `down` is how much it may narrow, metres in a metre.
    pub fn hang(
        &mut self,
        axis: impl Fn(f64) -> DVec2,
        down: f64,
        loose: impl Fn(DVec3, &Weights) -> f64,
    ) {
        const ROUND: usize = 48;
        const HIGH: usize = 60;
        let by: Vec<f64> = (0..self.points.len())
            .map(|i| loose(self.points[i], &self.weights[i]))
            .collect();
        let of = self.points.iter().zip(&by).filter(|(_, l)| **l > 0.0);
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for (p, _) in of.clone() {
            (lo, hi) = (lo.min(p.y), hi.max(p.y));
        }
        if hi - lo < 1e-6 {
            return;
        }
        let polar = |p: DVec3| {
            let c = axis(p.y);
            let d = DVec2::new(p.x - c.x, p.z - c.y);
            let turn = d.y.atan2(d.x) / std::f64::consts::TAU;
            (
                turn.rem_euclid(1.0) * ROUND as f64,
                (p.y - lo) / (hi - lo) * (HIGH - 1) as f64,
                d,
            )
        };
        let mut wide = vec![[0.0f64; ROUND]; HIGH];
        for (p, _) in of {
            let (a, h, d) = polar(*p);
            let (a, h) = (a as usize % ROUND, h.round() as usize);
            for row in &mut wide[h.saturating_sub(1)..=(h + 1).min(HIGH - 1)] {
                for a in [a + ROUND - 1, a, a + 1] {
                    row[a % ROUND] = row[a % ROUND].max(d.length());
                }
            }
        }
        let step = (hi - lo) / (HIGH - 1) as f64 * down;
        let mut above = wide[HIGH - 1];
        for row in wide.iter_mut().rev().skip(1) {
            for (w, up) in row.iter_mut().zip(above) {
                *w = w.max(up - step);
            }
            above = *row;
        }
        // Cloth spans hollows instead of going into them: the way of a tight string around each
        // height.
        for row in &mut wide {
            let old = *row;
            let at = |k: usize| {
                let a = k as f64 / ROUND as f64 * std::f64::consts::TAU;
                DVec2::new(a.cos(), a.sin()) * old[k % ROUND]
            };
            for (k, w) in row.iter_mut().enumerate() {
                let a = k as f64 / ROUND as f64 * std::f64::consts::TAU;
                let ray = DVec2::new(a.cos(), a.sin());
                for back in 1..ROUND / 3 {
                    // Less than half way round, or the line would pass behind.
                    for on in 1..(ROUND / 2 - back).min(ROUND / 3) {
                        let (a, b) = (at(k + ROUND - back), at(k + on));
                        // Where the line from one to the other meets the ray.
                        let along = b - a;
                        let side = ray.perp_dot(along);
                        if side.abs() > 1e-9 {
                            *w = w.max(old[k] * 0.1 + 0.9 * a.perp_dot(along) / side);
                        }
                    }
                }
            }
        }
        for _ in 0..6 {
            let old = wide.clone();
            for (h, row) in wide.iter_mut().enumerate() {
                for (a, w) in row.iter_mut().enumerate() {
                    let up = old[(h + 1).min(HIGH - 1)][a] + old[h.saturating_sub(1)][a];
                    let side = old[h][(a + 1) % ROUND] + old[h][(a + ROUND - 1) % ROUND];
                    *w = old[h][a] / 3.0 + (up + side) / 6.0;
                }
            }
        }
        for (p, l) in self.points.iter_mut().zip(&by).filter(|(_, l)| **l > 0.0) {
            let (a, h, d) = polar(*p);
            let (a, u) = (a - 0.5, (a - 0.5).rem_euclid(1.0));
            let a = a.floor().rem_euclid(ROUND as f64) as usize;
            let (k, v) = (h.floor() as usize, h.fract());
            let row = |k: usize| {
                let w = &wide[k.min(HIGH - 1)];
                w[a % ROUND] * (1.0 - u) + w[(a + 1) % ROUND] * u
            };
            let r = row(k) * (1.0 - v) + row(k + 1) * v;
            let now = d.length().max(1e-9);
            let grow = (r / now - 1.0).max(0.0) * l;
            p.x += d.x * grow;
            p.z += d.y * grow;
        }
    }

    /// Takes small steps out of the edges.
    pub fn even_edges(&mut self, rounds: usize) {
        // In order, or sums would differ in their last digit from run to run.
        let mut rim: Vec<(u32, u32)> = self.rim().into_iter().collect();
        rim.sort_unstable();
        for _ in 0..rounds {
            let mut sums: HashMap<u32, (DVec3, f64)> = HashMap::new();
            for (a, b) in &rim {
                for (at, other) in [(a, b), (b, a)] {
                    let s = sums.entry(*at).or_default();
                    *s = (s.0 + self.points[*other as usize], s.1 + 1.0);
                }
            }
            for (i, (sum, n)) in sums {
                let p = &mut self.points[i as usize];
                *p = p.lerp(sum / n, 0.5);
            }
        }
    }

    /// Lays the picture out in tiles of about this size around the parts of the body that `of`
    /// picks for each face, starting behind. A part says for a point where its middle is, which
    /// way it runs there and how far along that is, and how far round it is, metres.
    pub fn lay<'a>(&mut self, tile: f64, of: impl Fn(DVec3, &Weights) -> (Around<'a>, f64)) {
        use std::f64::consts::TAU;
        for (f, uv) in self.faces.iter().zip(&mut self.uvs) {
            let points = f.iter().map(|i| self.points[*i as usize]);
            let mid = points.clone().sum::<DVec3>() / f.len() as f64;
            let (part, around) = of(mid, &self.weights[f[0] as usize]);
            // A whole number of tiles, so that no seam shows.
            let count = (around / tile).round().max(1.0);
            let turn = |p: DVec3| {
                let (at, down, along) = part(p);
                let ahead = (DVec3::Z - down * down.z).normalize_or(DVec3::X);
                let d = p - at;
                let turn = d.dot(down.cross(ahead)).atan2(d.dot(ahead)) / TAU;
                (turn, along)
            };
            let first = turn(mid).0;
            let lay = |p| {
                let (t, along) = turn(p);
                let t = t - first;
                let u = first + t - t.round();
                [(u * count) as f32, (along / tile) as f32]
            };
            *uv = points.map(lay).collect();
        }
    }

    /// Folds the edges inwards, so that cloth looks as thick as it is.
    pub fn hem(&mut self, thick: f64, deep: f64) {
        let out = self.normals();
        let rim = self.rim();
        let mut starts: Vec<u32> = rim.keys().copied().collect();
        starts.sort_unstable();
        let mut of: HashMap<u32, [u32; 3]> = HashMap::new();
        let cloth = self.points.clone();
        for a in &starts {
            let i = *a as usize;
            // Into the cloth: across the edge, away from the hole.
            let next = self.points[rim[a] as usize];
            let along = (next - self.points[i]).normalize_or_zero();
            let inside = out[i].cross(along).normalize_or_zero();
            let p = self.points[i];
            let first = self.points.len() as u32;
            // Where the cloth narrows, its inner edge does too.
            let mut end = p + inside * deep - out[i] * thick * 3.0;
            let far = |k: &usize| cloth[*k].distance_squared(end);
            let near = (0..cloth.len()).min_by(|a, b| far(a).total_cmp(&far(b)));
            if let Some(k) = near {
                let above = (end - cloth[k]).dot(out[k]) + thick * 2.0;
                end -= out[k] * above.max(0.0);
            }
            // On in the direction of the cloth and round, so that light on the edge does not
            // change; then deep in, or a bend in the cloth lets it show outside.
            self.points.extend([
                p - (inside + out[i] * 0.35) * thick,
                p - (inside * 0.6 + out[i] * 1.4) * thick,
                end,
            ]);
            let w = self.weights[i].clone();
            self.weights.extend([w.clone(), w.clone(), w]);
            of.insert(*a, [first, first + 1, first + 2]);
        }
        // Of the face at each edge: another may lie at the other end of the picture.
        let mut near: HashMap<u32, [[f32; 2]; 2]> = HashMap::new();
        let mut color: HashMap<u32, [f32; 3]> = HashMap::new();
        for (k, f) in self.faces.iter().enumerate() {
            for (c, i) in f.iter().enumerate() {
                let d = (c + 1) % f.len();
                if rim.get(i) == Some(&f[d]) {
                    near.insert(*i, [self.uvs[k][c], self.uvs[k][d]]);
                    color.insert(*i, self.paint[k]);
                }
            }
        }
        for a in &starts {
            let b = rim[a];
            let (Some(p), Some(q)) = (of.get(a), of.get(&b)) else {
                continue;
            };
            let ([ua, ub], paint) = (near[a], color[a]);
            self.faces.push(vec![b, *a, p[0], q[0]]);
            self.faces.push(vec![q[0], p[0], p[1], q[1]]);
            self.faces.push(vec![q[1], p[1], p[2], q[2]]);
            for _ in 0..3 {
                self.uvs.push(vec![ub, ua, ua, ub]);
                self.paint.push(paint);
            }
        }
    }

    pub fn join(&mut self, other: Sheet) {
        let first = self.points.len() as u32;
        self.points.extend(other.points);
        self.weights.extend(other.weights);
        let faces = other.faces.into_iter();
        self.faces
            .extend(faces.map(|f| f.iter().map(|i| i + first).collect::<Vec<_>>()));
        self.uvs.extend(other.uvs);
        self.paint.extend(other.paint);
    }

    /// As a mesh, with a point of its own for each colour that meets there.
    pub fn mesh(&self, tag: &str) -> (Mesh, Vec<Weights>) {
        let mut to: HashMap<(u32, [u32; 3]), u32> = HashMap::new();
        let mut m = Mesh {
            positions: Vec::new(),
            faces: Vec::with_capacity(self.faces.len()),
            colors: Vec::new(),
            smooth_deg: None,
        };
        let mut weights = Vec::new();
        for (k, f) in self.faces.iter().enumerate() {
            let c = self.paint[k];
            let indices = f.iter().map(|i| {
                *to.entry((*i, c.map(f32::to_bits))).or_insert_with(|| {
                    m.positions.push(self.points[*i as usize].to_array());
                    m.colors.push(c);
                    weights.push(self.weights[*i as usize].clone());
                    m.positions.len() as u32 - 1
                })
            });
            let indices = indices.collect();
            m.faces.push(Face {
                indices,
                uvs: self.uvs[k].clone(),
                tag: Some(tag.to_owned()),
            });
        }
        if m.colors.iter().all(|c| *c == [1.0; 3]) {
            m.colors.clear();
        }
        (m, weights)
    }
}

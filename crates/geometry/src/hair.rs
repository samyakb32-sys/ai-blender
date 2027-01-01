//! Hair, fur and grass: thin tapered strands that grow from a mesh.

use crate::bvh::{Bvh, Tri};
use crate::expr::{Program, Var, BATCH};
use crate::noise::{noise, random};
use crate::{par, Face, Mesh};
use glam::{DVec3, I64Vec3, Vec3};
use std::collections::HashMap;

/// The values its formulas can use, in this order.
pub const VARS: [Var; 4] = {
    const fn var(name: &'static str, wide: bool) -> Var<'static> {
        Var {
            name,
            wide,
            wind: [DVec3::ZERO; 2],
        }
    }
    [
        var("p", true),
        var("n", true),
        // 0 at the root, 1 at the tip.
        var("along", false),
        // Another number for every strand, 0 to 1.
        var("strand", false),
    ]
};

/// Outputs of the program, in this order.
pub const OUTPUTS: [(&str, bool); 4] = [
    ("length", false),
    ("density", false),
    ("comb", true),
    ("color", true),
];

#[derive(Debug, Clone)]
pub struct Hair {
    pub count: usize,
    pub segments: usize,
    /// Half the thickness at the root, metres.
    pub radius: f64,
    /// Thickness at the tip, as a share of that at the root.
    pub tip: f64,
    /// Thickness across, as a share of the width: 1 is a round hair, less a blade.
    pub flat: f64,
    /// Pull of gravity, 0 (none) to 1 (hangs down).
    pub droop: f64,
    pub down: DVec3,
    /// How much shorter a strand can be than its length, 0 to 1.
    pub vary: f64,
    pub frizz: f64,
    /// Radius in metres and turns from root to tip.
    pub curl: (f64, f64),
    /// How far tips move to those of their lock, 0 to 1, and how many locks there are.
    pub clump: (f64, usize),
    /// Feathers in place of hairs, and half their width as a share of their length: 0 takes
    /// `radius`.
    pub feather: Option<(Feather, f64)>,
    pub seed: u64,
}

/// Which feather of the picture: its left half shows a round one, its right half a long one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feather {
    Round,
    Long,
}

struct Root {
    p: DVec3,
    n: DVec3,
    length: f64,
    comb: DVec3,
    /// 0 to 1.
    own: f64,
}

/// Strands at rest: `segments + 1` points each.
pub struct Strands {
    points: Vec<Vec<DVec3>>,
    colors: Vec<Vec<[f32; 3]>>,
    roots: Vec<DVec3>,
    outs: Vec<DVec3>,
    of: Hair,
}

/// Grows `of.count` strands, or as many as find a place. `None` if there is no surface.
pub fn grow(mesh: &Mesh, of: &Hair, program: &Program) -> Option<Strands> {
    let draw = mesh.to_draw_mesh();
    let corner = |i: u32| Vec3::from_array(draw.positions[i as usize]);
    let mut sums = Vec::with_capacity(draw.indices.len() / 3);
    let mut area = 0.0;
    let mut tris = Vec::with_capacity(sums.capacity());
    for c in draw.indices.chunks_exact(3) {
        let q = [0, 1, 2].map(|k| corner(c[k]));
        let (e1, e2) = (q[1] - q[0], q[2] - q[0]);
        area += f64::from(e1.cross(e2).length());
        sums.push(area);
        tris.push(Tri { v0: q[0], e1, e2 });
    }
    if area.is_nan() || area <= 0.0 {
        return None;
    }
    let bvh = Bvh::new(&tris);
    let mut roots: Vec<Root> = Vec::with_capacity(of.count);
    let mut room = Vec::new();
    let mut vars = vec![vec![DVec3::ZERO; BATCH]; VARS.len()];
    let tries = of.count as i64 * 30;
    // Feathers keep apart, so that they lie like tiles. Squares as wide as the first needs.
    let mut wide = 0.0;
    let mut taken: HashMap<I64Vec3, Vec<DVec3>> = HashMap::new();
    let mut at = 0i64;
    while roots.len() < of.count && at < tries {
        for k in 0..BATCH {
            let r = |s: i64| random([at + k as i64, s, 0], of.seed);
            let t = sums
                .partition_point(|s| *s < r(0) * area)
                .min(sums.len() - 1);
            let (s, v) = (r(1).sqrt(), r(2));
            let w = [1.0 - s, s * (1.0 - v), s * v];
            let c = &draw.indices[t * 3..t * 3 + 3];
            let mix = |of: &[[f32; 3]]| {
                (0..3)
                    .map(|k| Vec3::from_array(of[c[k] as usize]).as_dvec3() * w[k])
                    .sum::<DVec3>()
            };
            let normal = mix(&draw.normals).normalize_or_zero();
            let all = [
                mix(&draw.positions),
                normal,
                DVec3::ZERO,
                DVec3::splat(r(3)),
            ];
            for (var, v) in vars.iter_mut().zip(all) {
                var[k] = v;
            }
        }
        program.run(BATCH, &vars, &[], &mut room);
        for (k, (p, n)) in vars[0].iter().zip(&vars[1]).enumerate() {
            let r = |s: i64| random([at + k as i64, s, 0], of.seed);
            let length = program.output(&room, 0, k).x;
            if r(4) < program.output(&room, 1, k).x && length > 0.0 && roots.len() < of.count {
                if let Some((kind, share)) = of.feather {
                    let half = if share > 0.0 {
                        share * length
                    } else {
                        of.radius
                    };
                    let apart = half * if kind == Feather::Long { 0.5 } else { 1.0 };
                    if wide == 0.0 {
                        wide = apart;
                    }
                    let c = (*p / wide).floor().as_i64vec3();
                    let near = |q: &DVec3| q.distance_squared(*p) < apart * apart;
                    let reach = ((apart / wide).ceil() as i64).clamp(1, 3);
                    let n = 2 * reach + 1;
                    let close = (0..n * n * n).any(|k| {
                        let c = c + I64Vec3::new(k % n, k / n % n, k / n / n) - reach;
                        taken.get(&c).is_some_and(|l| l.iter().any(near))
                    });
                    if close {
                        continue;
                    }
                    taken.entry(c).or_default().push(*p);
                }
                roots.push(Root {
                    p: *p,
                    n: *n,
                    length: length * (1.0 - of.vary * r(5)),
                    comb: program.output(&room, 2, k),
                    own: r(3),
                });
            }
        }
        at += BATCH as i64;
    }
    let steps = of.segments;
    // Each strand grows on its own.
    let mut points = par::map(roots.len(), |i| {
        let r = &roots[i];
        let mut out = Vec::with_capacity(steps + 1);
        let mut p = r.p;
        let mut way = (r.n + r.comb).try_normalize().unwrap_or(r.n);
        out.push(p);
        let step = r.length / steps as f64;
        if matches!(of.feather, Some((Feather::Round, _))) {
            // Along the surface, ever further above it, or they would hide those before them.
            let stray = |s: i64| random([i as i64, s, 9], of.seed) - 0.5;
            let stray = DVec3::new(stray(0), stray(1), stray(2)) * (0.5 * of.vary);
            let (mut n, mut at) = (r.n, r.p);
            out[0] = at - n * (0.02 * r.length);
            way += stray;
            for k in 0..steps {
                let t = (k + 1) as f64 / steps as f64;
                let flat = way - n * way.dot(n);
                let dir = flat
                    .try_normalize()
                    .unwrap_or_else(|| n.any_orthonormal_vector());
                at += dir * step;
                let up = at + n * r.length * 0.4;
                let hit = bvh.trace(up.as_vec3(), -n.as_vec3(), r.length as f32, false, |_| true);
                if let Some(h) = hit {
                    let t = &tris[h.tri as usize];
                    at = up - n * f64::from(h.t);
                    let new = t.e1.cross(t.e2).as_dvec3().normalize_or(n);
                    // Not over a sharp edge.
                    if new.dot(n) > 0.5 {
                        n = new;
                    }
                }
                way = dir;
                out.push(at + n * (0.16 * t * r.length));
            }
            return out;
        }
        for k in 0..steps {
            let t = (k + 1) as f64 / steps as f64;
            let rough =
                |s: u64| noise(DVec3::new(t * 3.0, i as f64 * 7.31, 0.5), of.seed + s, None);
            let mut dir = way + of.down * (of.droop * t * 1.5);
            dir += DVec3::new(rough(1), rough(2), rough(3)) * (of.frizz * 1.5);
            dir = dir.try_normalize().unwrap_or(way);
            // Along the surface where it would go in.
            for _ in 0..3 {
                let from = p + r.n * (of.radius + step * 1e-3);
                let hit = bvh.trace(
                    from.as_vec3(),
                    dir.as_vec3(),
                    (step * 1.3) as f32,
                    false,
                    |_| true,
                );
                let Some(h) = hit else { break };
                let t = &tris[h.tri as usize];
                let n = t.e1.cross(t.e2).as_dvec3().normalize_or_zero();
                let into = dir.dot(n);
                if into >= 0.0 {
                    break;
                }
                dir = (dir - n * (into * 1.15)).try_normalize().unwrap_or(n);
            }
            p += dir * step;
            way = way.lerp(dir, 0.6).try_normalize().unwrap_or(dir);
            out.push(p);
        }
        out
    });
    // Strands of a lock end where its first one does, each a little beside it.
    let (pull, locks) = of.clump;
    let locks = locks.clamp(1, roots.len().max(1));
    let mut lock: Vec<usize> = (0..roots.len()).collect();
    if (pull > 0.0 || of.curl.0 > 0.0) && locks < roots.len() {
        lock = par::map(roots.len(), |i| {
            let near = |k: &usize| roots[*k].p.distance_squared(roots[i].p);
            (0..locks)
                .min_by(|a, b| near(a).total_cmp(&near(b)))
                .unwrap_or(i)
        });
    }
    if pull > 0.0 {
        let old = points.clone();
        for (i, p) in points.iter_mut().enumerate() {
            let k = lock[i];
            let side = roots[i].p - roots[k].p;
            for (j, p) in p.iter_mut().enumerate() {
                let t = j as f64 / steps as f64;
                // As far along its leader as along itself.
                let u = (t * roots[i].length / roots[k].length).min(1.0) * steps as f64;
                let a = (u as usize).min(steps - 1);
                let lead = old[k][a].lerp(old[k][a + 1], u - a as f64);
                *p = p.lerp(lead + side * (1.0 - t), pull * t);
            }
        }
    }
    if of.curl.0 > 0.0 {
        for (i, p) in points.iter_mut().enumerate() {
            let axis = (p[steps] - p[0]).try_normalize().unwrap_or(roots[i].n);
            let (a, b) = axis.any_orthonormal_pair();
            let phase = roots[if pull > 0.0 { lock[i] } else { i }].own;
            for (j, p) in p.iter_mut().enumerate() {
                let t = j as f64 / steps as f64;
                let turn = (phase + of.curl.1 * t) * std::f64::consts::TAU;
                let (sin, cos) = turn.sin_cos();
                let first = (phase * std::f64::consts::TAU).sin_cos();
                let r = of.curl.0 * (t * 4.0).min(1.0);
                *p += (a * (cos - first.1) + b * (sin - first.0)) * r;
            }
        }
    }
    let colors = par::map(roots.len(), |i| {
        let mut room = Vec::new();
        let n = steps + 1;
        let vars = vec![
            vec![roots[i].p; n],
            vec![roots[i].n; n],
            (0..n)
                .map(|j| DVec3::splat(j as f64 / steps as f64))
                .collect(),
            vec![DVec3::splat(roots[i].own); n],
        ];
        program.run(n, &vars, &[], &mut room);
        (0..n)
            .map(|j| {
                let c = program.output(&room, 3, j);
                c.clamp(DVec3::ZERO, DVec3::ONE).as_vec3().to_array()
            })
            .collect::<Vec<_>>()
    });
    Some(Strands {
        points,
        colors,
        roots: roots.iter().map(|r| r.p).collect(),
        outs: roots.iter().map(|r| r.n).collect(),
        of: of.clone(),
    })
}

impl Strands {
    pub fn count(&self) -> usize {
        self.points.len()
    }

    /// The strands bent by wind at a time in seconds: `wind` in m/s, stronger the further from
    /// the root, in waves that pass over the field.
    pub fn blown(&self, wind: DVec3, time: f64) -> Vec<Vec<DVec3>> {
        let speed = wind.length();
        let way = wind.normalize_or_zero();
        par::map(self.points.len(), |i| {
            let p = &self.points[i];
            let root = self.roots[i];
            // Gusts a few metres long travel with the wind; each strand quivers on its own.
            let gust = noise((root - wind * time) * 0.6, 11, None) * 0.5 + 0.5;
            let own = random([i as i64, 0, 0], 13);
            let quiver = ((time * (5.0 + 3.0 * own) + own * 50.0).sin()) * 0.18;
            let bend = (speed * 0.22 * (0.25 + gust) * (1.0 + quiver)).min(1.6);
            // What lies on a surface is pressed against it from ahead and lifted from behind.
            let (way, bend) = if matches!(self.of.feather, Some((Feather::Round, _))) {
                let n = self.outs[i];
                let flutter = n * (0.15 + 0.15 * quiver / 0.18);
                (way - n * way.dot(n).min(0.0) + flutter, bend * 0.4)
            } else {
                (way, bend)
            };
            let mut out = Vec::with_capacity(p.len());
            out.push(p[0]);
            for (k, w) in p.windows(2).enumerate() {
                let t = (k + 1) as f64 / (p.len() - 1) as f64;
                let step = w[1] - w[0];
                let len = step.length();
                let dir = (step / len.max(1e-300) + way * (bend * t))
                    .try_normalize()
                    .unwrap_or(way);
                out.push(out[k] + dir * len);
            }
            out
        })
    }

    pub fn at_rest(&self) -> &[Vec<DVec3>] {
        &self.points
    }

    /// Corners of three-sided tubes round the strands.
    pub fn skin(&self, strands: &[Vec<DVec3>]) -> Vec<[f64; 3]> {
        let of = &self.of;
        let rows = par::map(strands.len(), |i| {
            let p = &strands[i];
            let last = p.len() - 1;
            let mut out = Vec::with_capacity(p.len() * 3);
            let long: f64 = p.windows(2).map(|w| w[0].distance(w[1])).sum();
            let spin = random([i as i64, 1, 0], 17) * std::f64::consts::TAU;
            let first = (p[1] - p[0]).try_normalize().unwrap_or(DVec3::Y);
            let (a, b) = first.any_orthonormal_pair();
            let mut side = a * spin.cos() + b * spin.sin();
            if of.feather.is_some() {
                // Flat on what it lies on; one that stands up looks any way.
                side += self.outs[i].cross(first) * 20.0;
            }
            for j in 0..=last {
                let (from, to) = (p[j.saturating_sub(1)], p[(j + 1).min(last)]);
                let way = (to - from).try_normalize().unwrap_or(first);
                side = (side - way * side.dot(way))
                    .try_normalize()
                    .unwrap_or_else(|| way.any_orthonormal_vector());
                if of.feather.is_some() {
                    // Its edges hang a little.
                    let half = match of.feather {
                        Some((_, share)) if share > 0.0 => share * long,
                        _ => of.radius,
                    };
                    let low = side.cross(way) * (0.2 * half);
                    let low = if low.dot(self.outs[i]) > 0.0 {
                        -low
                    } else {
                        low
                    };
                    for x in [-1.0, 0.0, 1.0f64] {
                        let q = p[j] + side * (x * half) + low * x.abs();
                        out.push(q.to_array());
                    }
                    continue;
                }
                let up = way.cross(side) * of.flat;
                let t = j as f64 / last as f64;
                // Blades stay wide for longer than hairs.
                let thin = if of.flat < 1.0 { t * t } else { t };
                let r = of.radius * (1.0 + (of.tip - 1.0) * thin);
                for k in 0..3 {
                    let (s, c) = (f64::from(k) * std::f64::consts::TAU / 3.0).sin_cos();
                    out.push((p[j] + (side * c + up * s) * r).to_array());
                }
            }
            out
        });
        rows.concat()
    }

    pub fn mesh(&self) -> Mesh {
        if let Some((kind, _)) = self.of.feather {
            return self.feathers(kind);
        }
        let rings = self.of.segments + 1;
        let mut faces = Vec::with_capacity(self.count() * self.of.segments * 3);
        for i in 0..self.count() {
            for j in 0..rings - 1 {
                for k in 0..3 {
                    let at = |j: usize, k: usize| ((i * rings + j) * 3 + k % 3) as u32;
                    faces.push(Face {
                        indices: vec![at(j, k), at(j, k + 1), at(j + 1, k + 1), at(j + 1, k)],
                        uvs: Vec::new(),
                        tag: Some("hair".to_owned()),
                    });
                }
            }
        }
        Mesh {
            positions: self.skin(&self.points),
            faces,
            colors: self.colors.iter().flatten().flat_map(|c| [*c; 3]).collect(),
            smooth_deg: None,
        }
    }
}

impl Strands {
    fn feathers(&self, kind: Feather) -> Mesh {
        let steps = self.of.segments;
        let mut faces = Vec::with_capacity(self.count() * steps * 2);
        for i in 0..self.count() {
            // The narrow side of a long one is on the left or on the right.
            let turned = random([i as i64, 2, 0], 17) < 0.5;
            let (from, to) = match kind {
                Feather::Round => (0.0, 0.5),
                Feather::Long if turned => (1.0, 0.5),
                Feather::Long => (0.5, 1.0),
            };
            let u = |k: usize| from + (to - from) * k as f32 / 2.0;
            let v = |j: usize| j as f32 / steps as f32;
            for (j, k) in (0..steps).flat_map(|j| [(j, 0), (j, 1)]) {
                let at = |j: usize, k: usize| ((i * (steps + 1) + j) * 3 + k) as u32;
                faces.push(Face {
                    indices: vec![at(j, k), at(j, k + 1), at(j + 1, k + 1), at(j + 1, k)],
                    uvs: vec![
                        [u(k), v(j)],
                        [u(k + 1), v(j)],
                        [u(k + 1), v(j + 1)],
                        [u(k), v(j + 1)],
                    ],
                    tag: Some("feathers".to_owned()),
                });
            }
        }
        Mesh {
            positions: self.skin(&self.points),
            faces,
            colors: self.colors.iter().flatten().flat_map(|c| [*c; 3]).collect(),
            smooth_deg: Some(180.0),
        }
    }
}

/// Fewer, thicker strands that cover about the same, with at most `most` triangles: what light
/// is traced through. `None` for a mesh that has no more, or is not as [`Strands::mesh`] makes it.
pub fn sparse(mesh: &Mesh, most: usize) -> Option<Mesh> {
    let hair = |f: &Face| f.tag.as_deref() == Some("hair") && f.indices.len() == 4;
    if mesh.faces.len() * 2 <= most || !mesh.faces.iter().all(hair) {
        return None;
    }
    // A strand ends where a face starts beyond every point so far.
    let mut top = 0;
    let strand = mesh.faces.iter().position(|f| {
        let new = f.indices[0] > top;
        top = top.max(*f.indices.iter().max().unwrap_or(&0));
        new
    })?;
    let points = strand + 3;
    let count = mesh.faces.len() / strand;
    let as_made = |i: usize| mesh.faces[i * strand].indices[0] as usize == i * points;
    if strand % 3 != 0 || count * points != mesh.positions.len() || !(0..count).all(as_made) {
        return None;
    }
    let every = mesh.faces.len().saturating_mul(2).div_ceil(most.max(1));
    let wide = (every as f64).powf(0.75);
    let mut out = Mesh {
        positions: Vec::new(),
        faces: Vec::new(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    for i in (0..count).step_by(every) {
        let shift = (i * points) as u32 - out.positions.len() as u32;
        for ring in mesh.positions[i * points..(i + 1) * points].chunks_exact(3) {
            let q = [0, 1, 2].map(|k| DVec3::from_array(ring[k]));
            let mid = (q[0] + q[1] + q[2]) / 3.0;
            out.positions
                .extend(q.map(|q| (mid + (q - mid) * wide).to_array()));
        }
        if !mesh.colors.is_empty() {
            out.colors
                .extend(&mesh.colors[i * points..(i + 1) * points]);
        }
        out.faces.extend(
            mesh.faces[i * strand..(i + 1) * strand]
                .iter()
                .map(|f| Face {
                    indices: f.indices.iter().map(|v| v - shift).collect(),
                    uvs: Vec::new(),
                    tag: f.tag.clone(),
                }),
        );
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{compile, Setting};

    fn program(length: &str, density: &str, comb: &str) -> Program {
        let of = Setting {
            lets: &Default::default(),
            vars: &VARS,
            seed: 0,
            reach: None,
        };
        let text = [length, density, comb, "mix(#000000, #ffffff, along)"];
        let out: Vec<_> = (0..4)
            .map(|k| (OUTPUTS[k].0, text[k], OUTPUTS[k].1))
            .collect();
        compile(&of, &out).unwrap()
    }

    fn plain() -> Hair {
        Hair {
            count: 2000,
            segments: 8,
            radius: 0.001,
            tip: 0.3,
            flat: 1.0,
            droop: 0.0,
            down: DVec3::NEG_Y,
            vary: 0.0,
            frizz: 0.0,
            curl: (0.0, 3.0),
            clump: (0.0, 50),
            feather: None,
            seed: 1,
        }
    }

    fn ball() -> Mesh {
        Mesh::uv_sphere(1.0, 48, 24)
    }

    #[test]
    fn strands_stand_on_the_surface_where_asked() {
        let s = grow(
            &ball(),
            &plain(),
            &program("0.2 + 0.1 * (p.x > 0)", "p.y > 0", "0"),
        )
        .unwrap();
        assert_eq!(s.count(), 2000);
        for p in s.at_rest() {
            assert!(p[0].y > 0.0 && (p[0].length() - 1.0).abs() < 0.01);
            let long = if p[0].x > 0.0 { 0.3 } else { 0.2 };
            assert!(
                (p[8].length() - 1.0 - long).abs() < 0.01,
                "{}",
                p[8].length()
            );
        }
        let m = s.mesh();
        assert_eq!(m.positions.len(), 2000 * 9 * 3);
        assert_eq!((m.colors[0], m.colors[26]), ([0.0; 3], [1.0; 3]));
        // Seen from outside: the triangles' normals point away from the strand.
        for f in m.faces.iter().take(300) {
            let q: Vec<DVec3> = f
                .indices
                .iter()
                .map(|i| DVec3::from_array(m.positions[*i as usize]))
                .collect();
            let ring = f.indices[0] as usize / 3 * 3;
            let mid = (0..3)
                .map(|k| DVec3::from_array(m.positions[ring + k]))
                .sum::<DVec3>()
                / 3.0;
            assert!(
                (q[1] - q[0])
                    .cross(q[3] - q[0])
                    .dot(q[0] + q[1] - mid * 2.0)
                    > 0.0
            );
        }
    }

    #[test]
    fn long_hair_hangs_over_the_head_not_through_it() {
        let mut h = plain();
        (h.droop, h.frizz, h.segments) = (1.0, 0.1, 16);
        let s = grow(&ball(), &h, &program("1.5", "p.y > 0.3", "0")).unwrap();
        let (mut low, mut inside) = (0, 0);
        for p in s.at_rest() {
            low += usize::from(p[16].y < p[0].y - 0.5);
            inside += p[1..].iter().filter(|p| p.length() < 0.97).count();
        }
        assert!(low > 1700, "{low} hang");
        assert!(inside < 2000 * 16 / 100, "{inside} points inside");
    }

    #[test]
    fn the_sparse_one_is_the_same_hair_with_fewer_strands() {
        let m = grow(&ball(), &plain(), &program("0.2", "1", "0"))
            .unwrap()
            .mesh();
        assert!(sparse(&m, 1_000_000).is_none() && sparse(&ball(), 10).is_none());
        let few = sparse(&m, 10_000).unwrap();
        assert!(few.faces.len() * 2 <= 10_000 && few.faces.len() * 2 > 8_000);
        let last = few.positions.len() as u32;
        assert!(few.faces.iter().flat_map(|f| &f.indices).all(|i| *i < last));
        assert_eq!(few.colors.len(), few.positions.len());
        // The second strand kept is the eleventh.
        let mid = |m: &Mesh, i: usize| {
            (0..3)
                .map(|k| DVec3::from_array(m.positions[i * 27 + k]))
                .sum::<DVec3>()
        };
        assert!(mid(&m, 10).distance(mid(&few, 1)) < 1e-9);
    }

    #[test]
    fn locks_curls_and_wind_move_the_tips() {
        let of = |f: &dyn Fn(&mut Hair)| {
            let mut h = plain();
            f(&mut h);
            grow(&ball(), &h, &program("0.5", "1", "0")).unwrap()
        };
        let spread = |s: &Strands| {
            let near = |i: usize| {
                let tips = s.at_rest().iter().enumerate().filter(|(j, _)| *j != i);
                tips.map(|(_, p)| p[8].distance(s.at_rest()[i][8]))
                    .fold(9.0, f64::min)
            };
            (0..200).map(near).sum::<f64>() / 200.0
        };
        let (loose, locks) = (of(&|_| {}), of(&|h| h.clump = (0.9, 60)));
        assert!(spread(&locks) < spread(&loose) * 0.4);
        let curly = of(&|h| h.curl = (0.05, 3.0));
        let long = |p: &[DVec3]| p.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>();
        assert!(long(&curly.at_rest()[5]) > long(&loose.at_rest()[5]) * 1.3);
        let blown = loose.blown(DVec3::X * 5.0, 1.0);
        let shift = blown
            .iter()
            .zip(loose.at_rest())
            .map(|(a, b)| a[8].x - b[8].x);
        assert!(shift.sum::<f64>() / 2000.0 > 0.05);
        assert!((long(&blown[3]) - 0.5).abs() < 1e-6);
    }
}

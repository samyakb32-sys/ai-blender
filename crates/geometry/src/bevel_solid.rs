//! Edge bevel for any closed mesh: rims of holes, inside corners, what a boolean leaves.
//!
//! Faces in one plane are first joined into regions, which undoes a boolean's
//! triangulation. Around every vertex of a selected edge the regions' corners then move
//! inwards: to where two bevels meet, or along an edge that is not bevelled. A strip along
//! each edge joins its two sides, and a patch closes each corner where three or more
//! strips end. Convex edges lose material and concave ones gain it by the same formulas.
//!
//! The faces only shrink within their planes, so the result is closed by construction. What
//! can go wrong is a width for which a region has no room; that is detected, not patched up.

use crate::bevel::{BevelError, UvMap};
use crate::select::Edge;
use crate::{Face, Mesh, AUTO_SMOOTH_DEG};
use glam::{DVec2, DVec3};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::PI;

/// Tag of the faces a bevel makes.
pub const TAG: &str = "bevel";

/// Smallest sine of the angle between a bevelled edge and one its bevel slides along.
const SLANT: f64 = 0.05;

/// Bevel the sharp ones among `edges` of a closed mesh.
pub fn bevel_solid(
    mesh: &Mesh,
    edges: &BTreeSet<Edge>,
    width: f64,
    segments: u32,
) -> Result<Mesh, BevelError> {
    let solid = Solid::new(mesh, edges)?;
    let n = segments.clamp(1, 64) as usize;
    solid.bevel(width, n).map_err(|e| {
        let BevelError::TooWide { face, tag, .. } = e else {
            return e;
        };
        // Tell how much would fit.
        let (mut low, mut high) = (0.0, width);
        for _ in 0..12 {
            let mid = (low + high) * 0.5;
            if solid.bevel(mid, 1).is_ok() {
                low = mid;
            } else {
                high = mid;
            }
        }
        let fits = (low > 0.0).then_some(low);
        BevelError::TooWide { face, tag, fits }
    })
}

/// Edges at which the surface turns less than this (radians) are seams in a flat face.
const FLAT: f64 = 1e-3;

/// Faces in one plane that share a tag and a texture mapping.
struct Region {
    normal: DVec3,
    /// Its largest face.
    face: usize,
    uv: Option<UvMap>,
}

/// The mesh as half-edges. Half-edge `h` runs along its face, which lies to its left.
struct Solid<'a> {
    mesh: &'a Mesh,
    pos: Vec<DVec3>,
    diag: f64,
    from: Vec<u32>,
    face: Vec<u32>,
    next: Vec<u32>,
    prev: Vec<u32>,
    twin: Vec<u32>,
    regions: Vec<Region>,
    region: Vec<u32>,
    selected: Vec<bool>,
}

/// What the bevel does around one vertex.
#[derive(Default)]
struct Corners {
    /// By outgoing half-edge: what replaces the vertex in the region to its left, in the
    /// order in which that region's outline runs.
    wedge: HashMap<u32, Vec<u32>>,
    /// By outgoing selected half-edge: the end of its strip, from its right to its left.
    arc: HashMap<u32, Vec<u32>>,
    dropped: BTreeSet<u32>,
}

/// A hole left where strips end at a corner.
struct Patch {
    /// Its outline, with the surface's normals.
    around: Vec<(u32, DVec3)>,
    /// Its texture runs on from here.
    region: usize,
    /// Where three flat chamfers meet, if they do.
    tip: Option<DVec3>,
    /// The patch itself, where it is known exactly: rows of points.
    grid: Vec<Vec<u32>>,
}

struct Builder {
    out: Mesh,
    /// Output index of an original vertex that is still used.
    kept: HashMap<u32, u32>,
    original: HashSet<u32>,
}

impl Builder {
    fn point(&mut self, p: DVec3) -> u32 {
        self.out.positions.push(p.to_array());
        self.out.positions.len() as u32 - 1
    }

    fn keep(&mut self, solid: &Solid, v: u32) -> u32 {
        if let Some(&i) = self.kept.get(&v) {
            return i;
        }
        let i = self.point(solid.pos[v as usize]);
        self.kept.insert(v, i);
        self.original.insert(i);
        i
    }

    fn at(&self, i: u32) -> DVec3 {
        DVec3::from_array(self.out.positions[i as usize])
    }

    /// Add a face, leaving out corners that fall together.
    fn face(
        &mut self,
        corners: &[u32],
        tag: Option<&str>,
        uv: impl Fn(usize, DVec3) -> Option<[f32; 2]>,
    ) {
        let mut keep: Vec<usize> = Vec::new();
        for (k, c) in corners.iter().enumerate() {
            if keep.last().is_none_or(|&l| corners[l] != *c) {
                keep.push(k);
            }
        }
        while keep.len() > 1 && corners[keep[0]] == corners[keep[keep.len() - 1]] {
            keep.pop();
        }
        if keep.len() < 3 {
            return;
        }
        let uvs: Option<Vec<[f32; 2]>> = keep.iter().map(|&k| uv(k, self.at(corners[k]))).collect();
        self.out.faces.push(Face {
            indices: keep.iter().map(|&k| corners[k]).collect(),
            uvs: uvs.unwrap_or_default(),
            tag: tag.map(str::to_owned),
        });
    }
}

/// Point `t` (0..1) along the circular arc that leaves `a` towards `m` and arrives at `b` from
/// `m`, turning by `alpha`. Slanted ends are the same arc seen at an angle, so they lie on
/// the same cylinder.
fn arc_point(a: DVec3, m: DVec3, b: DVec3, alpha: f64, t: f64) -> DVec3 {
    let c = m + ((a + b) * 0.5 - m) / (alpha * 0.5).sin().powi(2);
    let s = alpha.sin();
    let (ka, kb) = (((1.0 - t) * alpha).sin() / s, (t * alpha).sin() / s);
    c * (1.0 - ka - kb) + a * ka + b * kb
}

fn turn(a: DVec3, b: DVec3, alpha: f64, t: f64) -> DVec3 {
    (a * ((1.0 - t) * alpha).sin() + b * (t * alpha).sin()) / alpha.sin()
}

impl<'a> Solid<'a> {
    fn new(mesh: &'a Mesh, edges: &BTreeSet<Edge>) -> Result<Solid<'a>, BevelError> {
        let pos: Vec<DVec3> = mesh
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect();
        let b = mesh.local_bounds();
        let (mut from, mut face, mut next, mut prev) = (vec![], vec![], vec![], vec![]);
        let mut by_ends: HashMap<(u32, u32), u32> = HashMap::new();
        for (fi, f) in mesh.faces.iter().enumerate() {
            let (base, n) = (from.len(), f.indices.len());
            for c in 0..n {
                let ends = (f.indices[c], f.indices[(c + 1) % n]);
                if by_ends.insert(ends, (base + c) as u32).is_some() {
                    return Err(BevelError::NotClosed);
                }
                from.push(ends.0);
                face.push(fi as u32);
                next.push((base + (c + 1) % n) as u32);
                prev.push((base + (c + n - 1) % n) as u32);
            }
        }
        let twin: Option<Vec<u32>> = (0..from.len())
            .map(|h| by_ends.get(&(from[next[h] as usize], from[h])).copied())
            .collect();
        let mut s = Solid {
            mesh,
            pos,
            diag: (b.max - b.min).length(),
            from,
            face,
            next,
            prev,
            twin: twin.ok_or(BevelError::NotClosed)?,
            regions: Vec::new(),
            region: Vec::new(),
            selected: Vec::new(),
        };
        s.find_regions();
        let sharp = AUTO_SMOOTH_DEG.to_radians();
        s.selected = (0..s.from.len() as u32)
            .map(|h| {
                let (a, b) = (s.from[h as usize], s.to(h));
                edges.contains(&(a.min(b), a.max(b)))
                    && s.is_real(h)
                    && (sharp..PI - FLAT).contains(&s.angle(h))
            })
            .collect();
        if !s.selected.contains(&true) {
            return Err(BevelError::NoneSharp);
        }
        Ok(s)
    }

    fn to(&self, h: u32) -> u32 {
        self.from[self.next[h as usize] as usize]
    }

    fn twin(&self, h: u32) -> u32 {
        self.twin[h as usize]
    }

    /// Region to the left of a half-edge.
    fn left(&self, h: u32) -> usize {
        self.region[self.face[h as usize] as usize] as usize
    }

    /// Whether an edge separates two regions.
    fn is_real(&self, h: u32) -> bool {
        self.left(h) != self.left(self.twin(h))
    }

    fn normal(&self, h: u32) -> DVec3 {
        self.regions[self.left(h)].normal
    }

    /// Angle by which the surface turns at an edge.
    fn angle(&self, h: u32) -> f64 {
        self.normal(h).angle_between(self.normal(self.twin(h)))
    }

    fn dir(&self, h: u32) -> DVec3 {
        (self.pos[self.to(h) as usize] - self.pos[self.from[h as usize] as usize])
            .normalize_or_zero()
    }

    fn too_wide(&self, region: usize) -> BevelError {
        let face = self.regions[region].face;
        BevelError::TooWide {
            face,
            tag: self.mesh.faces[face].tag.clone(),
            fits: None,
        }
    }

    fn find_regions(&mut self) {
        let faces = &self.mesh.faces;
        let area2 = |i: usize| {
            let p = |c: usize| self.pos[faces[i].indices[c] as usize];
            let v: DVec3 = (1..faces[i].indices.len().saturating_sub(1))
                .map(|c| (p(c) - p(0)).cross(p(c + 1) - p(0)))
                .sum();
            v.length()
        };
        let areas: Vec<f64> = (0..faces.len()).map(area2).collect();
        let normals: Vec<DVec3> = (0..faces.len()).map(|i| self.mesh.face_normal(i)).collect();
        let mut order: Vec<usize> = (0..faces.len()).collect();
        order.sort_by(|&a, &b| areas[b].total_cmp(&areas[a]).then(a.cmp(&b)));
        let mut start = vec![0u32; faces.len() + 1];
        for (i, f) in faces.iter().enumerate() {
            start[i + 1] = start[i] + f.indices.len() as u32;
        }
        let near = 1e-7 * self.diag;
        const NONE: u32 = u32::MAX;
        let mut region = vec![NONE; faces.len()];
        let mut regions = Vec::new();
        for seed in order {
            if region[seed] != NONE {
                continue;
            }
            let id = regions.len() as u32;
            let n = normals[seed];
            let p0 = self.pos[faces[seed].indices[0] as usize];
            let uv = UvMap::of(&faces[seed], |i| self.pos[i as usize]);
            let fits = |i: usize| {
                let f = &faces[i];
                let flat = |&v: &u32| n.dot(self.pos[v as usize] - p0).abs() < near;
                // A sliver's own normal is noise.
                let sliver = areas[i] < near * self.diag;
                f.tag == faces[seed].tag
                    && (sliver || normals[i].dot(n) > 0.9999)
                    && f.indices.iter().all(flat)
                    && match &uv {
                        None => f.uvs.len() != f.indices.len(),
                        Some(m) => {
                            f.uvs.len() == f.indices.len()
                                && f.indices.iter().zip(&f.uvs).all(|(&v, u)| {
                                    let w = m.at(self.pos[v as usize]);
                                    (0..2).all(|c| (w[c] - u[c]).abs() < 1e-4 * (1.0 + u[c].abs()))
                                })
                        }
                    }
            };
            region[seed] = id;
            let mut open = vec![seed];
            while let Some(i) = open.pop() {
                for h in start[i]..start[i + 1] {
                    let j = self.face[self.twin(h) as usize] as usize;
                    if region[j] == NONE && fits(j) {
                        region[j] = id;
                        open.push(j);
                    }
                }
            }
            regions.push(Region {
                normal: n,
                face: seed,
                uv,
            });
        }
        self.region = region;
        self.regions = regions;
    }

    fn bevel(&self, width: f64, n: usize) -> Result<Mesh, BevelError> {
        let mut b = Builder {
            out: Mesh {
                positions: Vec::new(),
                faces: Vec::new(),
                colors: Vec::new(),
                smooth_deg: None,
            },
            kept: HashMap::new(),
            original: HashSet::new(),
        };
        let mut c = Corners::default();
        let mut patches = Vec::new();
        let mut done = vec![false; self.from.len()];
        for h in 0..self.from.len() as u32 {
            if self.selected[h as usize] && !done[h as usize] {
                // Edges out of the vertex, counter-clockwise seen from outside.
                let mut out = Vec::new();
                let mut e = h;
                loop {
                    done[e as usize] = true;
                    if self.is_real(e) {
                        out.push(e);
                    }
                    e = self.twin(self.prev[e as usize]);
                    if e == h {
                        break;
                    }
                }
                self.vertex(&out, width, n, &mut b, &mut c, &mut patches)?;
            }
        }
        self.rebuild_regions(&mut b, &c)?;
        self.strips(width, n, &mut b, &c);
        for p in patches {
            self.patch(&mut b, &p, n);
        }
        let topo = b.out.topology();
        if !topo.closed_manifold {
            return Err(BevelError::Degenerate);
        }
        Ok(b.out)
    }

    /// Work out what becomes of a vertex with the real edges `all`.
    fn vertex(
        &self,
        all: &[u32],
        width: f64,
        n: usize,
        b: &mut Builder,
        c: &mut Corners,
        patches: &mut Vec<Patch>,
    ) -> Result<(), BevelError> {
        // Seams within a flat face, where two tags or textures meet, do not shape the corner.
        let bent = |&h: &u32| self.angle(h) > FLAT;
        let mut out: Vec<u32> = all.iter().copied().filter(bent).collect();
        if out.len() < 2 {
            out = all.to_vec();
        }
        let out = &out[..];
        let k = out.len();
        let sel = |i: usize| self.selected[out[i % k] as usize];
        let v = self.from[out[0] as usize];
        let at = self.pos[v as usize];
        let d: Vec<DVec3> = out.iter().map(|&h| self.dir(h)).collect();
        let picked: Vec<usize> = (0..k).filter(|&i| sel(i)).collect();
        if all.len() == 2 && picked.len() == 2 && d[0].dot(d[1]) < -1.0 + 1e-10 {
            // Midway along a straight edge.
            c.dropped.extend(out);
            return Ok(());
        }
        // Where the bevel ends halfway along a crease it tapers to a point.
        let taper = picked.len() == 1 && k == 2;
        // For an edge that stays: where it now ends.
        let mut stay = vec![0u32; k];
        for i in (0..k).filter(|&i| !sel(i)) {
            let mut slide = Vec::new();
            for j in [(i + k - 1) % k, (i + 1) % k] {
                if sel(j) && !taper {
                    let s = d[j].cross(d[i]).length();
                    if s < SLANT {
                        return Err(self.too_wide(self.left(out[i])));
                    }
                    slide.push(width / s);
                }
            }
            stay[i] = if slide.is_empty() {
                b.keep(self, v)
            } else {
                b.point(at + d[i] * (slide.iter().sum::<f64>() / slide.len() as f64))
            };
        }
        // Both ends of each selected edge's strip.
        let (mut right, mut left) = (vec![0u32; k], vec![0u32; k]);
        for i in 0..k {
            let j = (i + 1) % k;
            match (sel(i), sel(j)) {
                (true, true) => {
                    let m = self.normal(out[i]);
                    let (h1, h2) = (m.cross(d[i]), d[j].cross(m));
                    let q = 1.0 + h1.dot(h2);
                    if q < 1e-2 {
                        return Err(self.too_wide(self.left(out[i])));
                    }
                    left[i] = b.point(at + (h1 + h2) * (width / q));
                    right[j] = left[i];
                }
                (true, false) => left[i] = stay[j],
                (false, true) => right[j] = stay[i],
                (false, false) => {}
            }
        }
        // One inside edge meets two outside ones, or the other way round: a ball rolling
        // around the corner draws an arc on the face between the two.
        let odd = (k == 3 && picked.len() == 3)
            .then(|| {
                let c = [0, 1, 2].map(|i| self.is_convex(out[i]));
                (0..3).find(|&o| c[(o + 1) % 3] == c[(o + 2) % 3] && c[o] != c[(o + 1) % 3])
            })
            .flatten();
        let mut bend = Vec::new();
        if let Some(o) = odd {
            let (i, j) = ((o + 1) % 3, (o + 2) % 3);
            let m = self.normal(out[i]);
            let middle = b.at(left[i]);
            let end = |e: usize, inner: u32, side: DVec3| {
                at + d[e] * (b.at(inner) - at).dot(d[e]) + side * width
            };
            let (pi, pj) = (
                end(i, right[i], m.cross(d[i])),
                end(j, left[j], d[j].cross(m)),
            );
            let angle = d[i].angle_between(-d[j]);
            left[i] = b.point(pi);
            right[j] = b.point(pj);
            bend.push(right[j]);
            for t in 1..n {
                bend.push(b.point(arc_point(pj, middle, pi, angle, t as f64 / n as f64)));
            }
            bend.push(left[i]);
        }
        // Two strips that run into each other share one arc.
        let pass = picked.len() == 2
            && right[picked[0]] == left[picked[1]]
            && left[picked[0]] == right[picked[1]];
        let end = self.normal_of_end(out, &picked);
        let mut arcs: Vec<Vec<u32>> = vec![Vec::new(); k];
        for &i in &picked {
            if pass && i == picked[1] {
                arcs[i] = arcs[picked[0]].iter().rev().copied().collect();
                continue;
            }
            let (r, l) = (b.at(right[i]), b.at(left[i]));
            let mut alpha = self.angle(out[i]);
            let mut m = at;
            if pass {
                alpha = (alpha + self.angle(out[picked[1]])) * 0.5;
            } else {
                m += d[i] * ((r + l) * 0.5 - at).dot(d[i]);
            }
            arcs[i].push(right[i]);
            for t in 1..n {
                if taper {
                    break;
                }
                let mut p = arc_point(r, m, l, alpha, t as f64 / n as f64);
                if let Some(e) = end {
                    // Down to the face the edge ends at.
                    let along = e.dot(d[i]);
                    if along.abs() < SLANT {
                        return Err(self.too_wide(self.left(out[i])));
                    }
                    p -= d[i] * (e.dot(p - at) / along);
                }
                let p = b.point(p);
                arcs[i].push(p);
            }
            arcs[i].resize(n, right[i]);
            arcs[i].push(left[i]);
        }
        for i in 0..k {
            let j = (i + 1) % k;
            let list = match (sel(i), sel(j)) {
                (true, true) if odd == Some((i + 2) % 3) => bend.clone(),
                (true, _) => vec![left[i]],
                (_, true) => vec![right[j]],
                _ if end.is_some() => arcs[picked[0]].clone(),
                _ if stay[i] == stay[j] => vec![stay[i]],
                _ => vec![stay[j], stay[i]],
            };
            // Seams between the two edges end on the new outline, which runs from `j` to `i`.
            let from = all.iter().position(|&h| h == out[i]).unwrap_or(0);
            let seams = (1..all.len())
                .map(|t| all[(from + t) % all.len()])
                .take_while(|&h| h != out[j]);
            let (mut edge, mut upto) = (out[i], list.len() - 1);
            for h in seams {
                let toward = |t: usize| (b.at(list[t]) - at).normalize_or_zero().dot(self.dir(h));
                let stop = (0..=upto)
                    .max_by(|&x, &y| toward(x).total_cmp(&toward(y)))
                    .unwrap_or(0);
                c.wedge.insert(edge, list[stop..=upto].to_vec());
                (edge, upto) = (h, stop);
            }
            c.wedge.insert(edge, list[..=upto].to_vec());
        }
        if !(pass || taper || end.is_some()) {
            let mut around: Vec<(u32, DVec3)> = Vec::new();
            let mut add = |p: u32, n: DVec3| {
                if around.last().is_none_or(|l| l.0 != p) {
                    around.push((p, n));
                }
            };
            for i in 0..k {
                let (nl, nr) = (self.normal(out[i]), self.normal(self.twin(out[i])));
                if sel(i) {
                    let a = self.angle(out[i]);
                    for (t, &p) in arcs[i].iter().enumerate() {
                        add(p, turn(nr, nl, a, t as f64 / n as f64));
                    }
                } else {
                    add(stay[i], nl);
                }
            }
            let grid = match odd {
                Some(o) => self.saddle(out, o, &arcs, &bend, b),
                None => Vec::new(),
            };
            while around.len() > 1 && around[0].0 == around[around.len() - 1].0 {
                around.pop();
            }
            let tip = (n == 1 && k == 3 && picked.len() == 3)
                .then(|| self.tip(out, &arcs, b))
                .flatten();
            patches.push(Patch {
                around,
                region: self.left(out[picked[0]]),
                tip,
                grid,
            });
        }
        for &i in &picked {
            c.arc.insert(out[i], std::mem::take(&mut arcs[i]));
        }
        Ok(())
    }

    fn is_convex(&self, h: u32) -> bool {
        let across = self.dir(h).cross(self.normal(self.twin(h)));
        self.normal(h).dot(across) < 0.0
    }

    /// The patch where strip `o` ends between two of the other kind: part of a torus if the
    /// edges are square to each other. Its rows lead from that strip's end to `bend`.
    fn saddle(
        &self,
        out: &[u32],
        o: usize,
        arcs: &[Vec<u32>],
        bend: &[u32],
        b: &mut Builder,
    ) -> Vec<Vec<u32>> {
        let (i, j) = ((o + 1) % 3, (o + 2) % 3);
        let n = bend.len() - 1;
        let (d, m) = (self.dir(out[o]), self.normal(out[i]));
        let at = self.pos[self.from[out[o] as usize] as usize];
        let (first, last) = (self.angle(out[j]), self.angle(out[i]));
        (0..=n)
            .map(|t| match t {
                0 => arcs[j].iter().rev().copied().collect(),
                t if t == n => arcs[i].clone(),
                t => {
                    let (p, q) = (b.at(arcs[o][t]), b.at(bend[t]));
                    let corner = p + d * ((at - p).dot(m) / d.dot(m));
                    let s = t as f64 / n as f64;
                    let angle = first + (last - first) * s;
                    let mut row = vec![arcs[o][t]];
                    for u in 1..n {
                        let u = u as f64 / n as f64;
                        row.push(b.point(arc_point(p, corner, q, angle, u)));
                    }
                    row.push(bend[t]);
                    row
                }
            })
            .collect()
    }

    /// The point in which three chamfers meet, all convex or all concave.
    fn tip(&self, out: &[u32], arcs: &[Vec<u32>], b: &Builder) -> Option<DVec3> {
        if out
            .iter()
            .any(|&h| self.is_convex(h) != self.is_convex(out[0]))
        {
            return None;
        }
        let m =
            [0, 1, 2].map(|i| (self.normal(out[i]) + self.normal(self.twin(out[i]))).normalize());
        let at = [0, 1, 2].map(|i| m[i].dot(b.at(arcs[i][0])));
        let det = m[0].cross(m[1]).dot(m[2]);
        (det.abs() > 0.05).then(|| {
            (m[1].cross(m[2]) * at[0] + m[2].cross(m[0]) * at[1] + m[0].cross(m[1]) * at[2]) / det
        })
    }

    /// If a single strip ends at one face across it: that face's normal.
    fn normal_of_end(&self, out: &[u32], picked: &[usize]) -> Option<DVec3> {
        (picked.len() == 1 && out.len() == 3).then(|| self.normal(out[(picked[0] + 1) % 3]))
    }

    /// Outline every region anew and fill it. Untouched regions keep their faces.
    fn rebuild_regions(&self, b: &mut Builder, c: &Corners) -> Result<(), BevelError> {
        let mut seen = vec![false; self.from.len()];
        let mut loops: Vec<Vec<Vec<u32>>> = vec![Vec::new(); self.regions.len()];
        let mut touched = vec![false; self.regions.len()];
        for h in 0..self.from.len() as u32 {
            if seen[h as usize] || !self.is_real(h) {
                continue;
            }
            let g = self.left(h);
            let mut outline: Vec<u32> = Vec::new();
            // Direction of the original edge that leads to the next point.
            let mut heading: Vec<Option<DVec3>> = Vec::new();
            let mut e = h;
            loop {
                seen[e as usize] = true;
                if c.dropped.contains(&e) {
                    touched[g] = true;
                } else {
                    let list = match c.wedge.get(&e) {
                        Some(l) => {
                            touched[g] = true;
                            l.clone()
                        }
                        None => vec![b.keep(self, self.from[e as usize])],
                    };
                    heading.resize(outline.len() + list.len() - 1, None);
                    heading.push(Some(self.dir(e)));
                    outline.extend(list);
                }
                e = self.next[e as usize];
                while !self.is_real(e) {
                    e = self.next[self.twin(e) as usize];
                }
                if e == h {
                    break;
                }
            }
            // No edge may shrink to nothing or turn round.
            for (i, dir) in heading.iter().enumerate() {
                let (p, q) = (outline[i], outline[(i + 1) % outline.len()]);
                if let Some(dir) = dir {
                    let moved = [p, q].iter().any(|x| !b.original.contains(x));
                    if moved && (b.at(q) - b.at(p)).dot(*dir) < 1e-9 * self.diag {
                        return Err(self.too_wide(g));
                    }
                }
            }
            loops[g].push(outline);
        }
        for (g, r) in self.regions.iter().enumerate() {
            if !touched[g] {
                continue;
            }
            let (x, y) = r.normal.any_orthonormal_pair();
            let flat = |i: u32| {
                let p = b.at(i);
                DVec2::new(p.dot(x), p.dot(y))
            };
            // (x, y, normal) may be left-handed.
            let hand = x.cross(y).dot(r.normal).signum();
            let flat = |i: u32| flat(i) * DVec2::new(hand, 1.0);
            let shapes: Vec<Vec<DVec2>> = loops[g]
                .iter()
                .map(|l| l.iter().map(|&i| flat(i)).collect())
                .collect();
            if crosses(&shapes) {
                return Err(self.too_wide(g));
            }
            let tag = self.mesh.faces[r.face].tag.as_deref();
            let uv = |_: usize, p: DVec3| r.uv.as_ref().map(|m| m.at(p));
            if let [one] = &loops[g][..] {
                b.face(one, tag, uv);
                continue;
            }
            let ids: Vec<u32> = loops[g].iter().flatten().copied().collect();
            let tris = fill(&shapes).ok_or_else(|| self.too_wide(g))?;
            for t in tris {
                b.face(&t.map(|i| ids[i]), tag, uv);
            }
        }
        for (fi, f) in self.mesh.faces.iter().enumerate() {
            if !touched[self.region[fi] as usize] {
                let ids: Vec<u32> = f.indices.iter().map(|&v| b.keep(self, v)).collect();
                b.face(&ids, f.tag.as_deref(), |k, _| f.uvs.get(k).copied());
            }
        }
        Ok(())
    }

    fn strips(&self, width: f64, n: usize, b: &mut Builder, c: &Corners) {
        for h in 0..self.from.len() as u32 {
            let Some(near) = c.arc.get(&h) else { continue };
            // On to the end of the straight edge.
            let mut e = h;
            let far = loop {
                if let Some(a) = c.arc.get(&self.twin(e)) {
                    break a;
                }
                // The vertex ahead was dropped: go on opposite to where we came from.
                let mut o = self.twin(self.prev[self.twin(e) as usize]);
                while !self.is_real(o) {
                    o = self.twin(self.prev[o as usize]);
                }
                e = o;
            };
            if h > self.twin(e) {
                continue; // done from the other end
            }
            let far: Vec<u32> = far.iter().rev().copied().collect();
            let d = self.dir(h);
            let alpha = self.angle(h);
            let radius = width / (alpha * 0.5).tan();
            // The texture runs on from the larger of the two regions, unrolled.
            let (l, r) = (self.left(h), self.left(self.twin(h)));
            let from_left = l < r;
            let g = &self.regions[if from_left { l } else { r }];
            let across = if from_left {
                d.cross(g.normal)
            } else {
                g.normal.cross(d)
            };
            let first = b.at(near[if from_left { n } else { 0 }]);
            for j in 0..n {
                let at = [j, j, j + 1, j + 1];
                b.face(
                    &[near[j], far[j], far[j + 1], near[j + 1]],
                    Some(TAG),
                    |k, p| {
                        let steps = if from_left { n - at[k] } else { at[k] };
                        let round = radius * alpha * steps as f64 / n as f64;
                        let q = first + d * (p - first).dot(d) + across * round;
                        g.uv.as_ref().map(|m| m.at(q))
                    },
                );
            }
        }
    }

    /// Close the hole that strips leave at a corner. Equal round bevels on a cube's corner
    /// give part of a sphere.
    fn patch(&self, b: &mut Builder, patch: &Patch, n: usize) {
        let around = &patch.around;
        let uv = |_: usize, p: DVec3| self.regions[patch.region].uv.as_ref().map(|m| m.at(p));
        if !patch.grid.is_empty() {
            for r in patch.grid.windows(2) {
                for u in 1..r[0].len() {
                    let q = [r[0][u - 1], r[1][u - 1], r[1][u], r[0][u]];
                    b.face(&q, Some(TAG), uv);
                }
            }
            return;
        }
        let ids: Vec<u32> = around.iter().map(|a| a.0).collect();
        let k = ids.len();
        if k <= 3 && patch.tip.is_none() {
            return b.face(&ids, Some(TAG), uv);
        }
        let mean = ids.iter().map(|&i| b.at(i)).sum::<DVec3>() / k as f64;
        let up = around
            .iter()
            .map(|a| a.1)
            .sum::<DVec3>()
            .normalize_or_zero();
        let mut rings: Vec<Vec<u32>> = vec![ids.clone()];
        let mut centre = patch.tip.unwrap_or(mean);
        if n > 1 && up != DVec3::ZERO {
            // A circle through each point of the outline, square to the surface there and to
            // `up` in the middle. `lean`: how much it turns on the way.
            let side = |i: usize| {
                let (p, m) = (b.at(ids[i]), around[i].1);
                let flat = (mean - p) - up * (mean - p).dot(up);
                let q = flat.normalize_or_zero();
                let lean = (-m.dot(q)).atan2(m.dot(up).max(0.05));
                (p, q, flat.length(), lean)
            };
            let sides: Vec<_> = (0..k).map(side).collect();
            let high = sides
                .iter()
                .map(|(p, _, far, lean)| (*p - mean).dot(up) + far * (lean * 0.5).tan())
                .sum::<f64>()
                / k as f64;
            centre = mean + up * high;
            let count = n.div_ceil(2);
            for r in 1..count {
                let t = r as f64 / count as f64;
                let ring = sides
                    .iter()
                    .map(|&(p, q, _, lean)| {
                        let start = q * lean.cos() + up * lean.sin();
                        let half = (lean * 0.5).sin();
                        let grip = if half.abs() < 1e-6 {
                            1.0 / 3.0
                        } else {
                            2.0 / 3.0 * (lean * 0.25).tan() / half
                        } * (centre - p).length();
                        let (p1, p2) = (p + start * grip, centre - q * grip);
                        let s = 1.0 - t;
                        p * (s * s * s)
                            + p1 * (3.0 * s * s * t)
                            + p2 * (3.0 * s * t * t)
                            + centre * (t * t * t)
                    })
                    .collect::<Vec<_>>();
                rings.push(ring.into_iter().map(|p| b.point(p)).collect());
            }
        }
        for w in 1..rings.len() {
            for i in 0..k {
                let j = (i + 1) % k;
                let q = [rings[w - 1][i], rings[w - 1][j], rings[w][j], rings[w][i]];
                b.face(&q, Some(TAG), uv);
            }
        }
        let c = b.point(centre);
        let last = &rings[rings.len() - 1];
        for i in 0..k {
            b.face(&[last[i], last[(i + 1) % k], c], Some(TAG), uv);
        }
    }
}

fn cross(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    (b - a).perp_dot(c - a)
}

/// Whether any two sides of these outlines cross.
fn crosses(shapes: &[Vec<DVec2>]) -> bool {
    let mut sides: Vec<(DVec2, DVec2)> = shapes
        .iter()
        .flat_map(|s| (0..s.len()).map(|i| (s[i], s[(i + 1) % s.len()])))
        .collect();
    let low = |s: &(DVec2, DVec2)| s.0.x.min(s.1.x);
    sides.sort_by(|a, b| low(a).total_cmp(&low(b)));
    for (i, a) in sides.iter().enumerate() {
        let right = a.0.x.max(a.1.x);
        for b in sides[i + 1..].iter().take_while(|b| low(b) < right) {
            if a.0 == b.0 || a.0 == b.1 || a.1 == b.0 || a.1 == b.1 {
                continue;
            }
            let apart = |p: DVec2, q: DVec2, r: DVec2, s: DVec2| {
                let (u, v) = (cross(p, q, r), cross(p, q, s));
                let tiny = 1e-12 * (q - p).length_squared();
                (u > tiny && v < -tiny) || (u < -tiny && v > tiny)
            };
            if apart(a.0, a.1, b.0, b.1) && apart(b.0, b.1, a.0, a.1) {
                return true;
            }
        }
    }
    false
}

/// Triangles that fill an outline (counter-clockwise) with holes (clockwise), as indices
/// into all points in order.
fn fill(shapes: &[Vec<DVec2>]) -> Option<Vec<[usize; 3]>> {
    let area = |s: &[DVec2]| -> f64 {
        (0..s.len())
            .map(|i| s[i].perp_dot(s[(i + 1) % s.len()]))
            .sum()
    };
    let points: Vec<DVec2> = shapes.iter().flatten().copied().collect();
    let mut starts = vec![0];
    for s in shapes {
        starts.push(starts[starts.len() - 1] + s.len());
    }
    let outer = (0..shapes.len()).max_by(|&a, &b| area(&shapes[a]).total_cmp(&area(&shapes[b])))?;
    let mut ring: Vec<usize> = (starts[outer]..starts[outer + 1]).collect();
    // Join each hole to the outline by a cut, the rightmost hole first.
    let rightmost =
        |s: usize| (starts[s]..starts[s + 1]).max_by(|&a, &b| points[a].x.total_cmp(&points[b].x));
    let mut holes: Vec<(usize, usize)> = (0..shapes.len())
        .filter(|&s| s != outer)
        .map(|s| Some((s, rightmost(s)?)))
        .collect::<Option<_>>()?;
    holes.sort_by(|a, b| points[b.1].x.total_cmp(&points[a.1].x));
    for (s, from) in holes {
        let p = points[from];
        // Straight to the right until the outline.
        let mut hit: Option<(f64, usize)> = None;
        for i in 0..ring.len() {
            let j = (i + 1) % ring.len();
            let (a, b) = (points[ring[i]], points[ring[j]]);
            if a.y <= p.y && b.y > p.y {
                let x = a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y);
                if x >= p.x && hit.is_none_or(|h| x < h.0) {
                    hit = Some((x, if a.x > b.x { i } else { j }));
                }
            }
        }
        let (x, mut to) = hit?;
        // A corner of the outline inside the triangle to that side's end is in the way.
        let (q, end) = (DVec2::new(x, p.y), points[ring[to]]);
        let mut best = f64::INFINITY;
        for i in 0..ring.len() {
            let r = points[ring[i]];
            let (t0, t1) = if end.y > p.y { (q, end) } else { (end, q) };
            let inside =
                cross(p, t0, r) >= 0.0 && cross(t0, t1, r) >= 0.0 && cross(t1, p, r) >= 0.0;
            let before = points[ring[(i + ring.len() - 1) % ring.len()]];
            let after = points[ring[(i + 1) % ring.len()]];
            // The cut must leave the corner into the shape.
            let open = if cross(before, r, after) >= 0.0 {
                cross(before, r, p) >= 0.0 && cross(r, after, p) >= 0.0
            } else {
                cross(before, r, p) >= 0.0 || cross(r, after, p) >= 0.0
            };
            if inside && open && r.x >= p.x {
                let slope = (r.y - p.y).abs() / (r.x - p.x).max(1e-300);
                if slope < best {
                    best = slope;
                    to = i;
                }
            }
        }
        let size = shapes[s].len();
        let hole = (0..=size).map(|i| starts[s] + (from - starts[s] + i) % size);
        let cut: Vec<usize> = hole.chain([ring[to]]).collect();
        ring.splice(to + 1..to + 1, cut);
    }
    clip_ears(&points, ring)
}

fn clip_ears(points: &[DVec2], ring: Vec<usize>) -> Option<Vec<[usize; 3]>> {
    let n = ring.len();
    let mut next: Vec<usize> = (0..n).map(|i| (i + 1) % n).collect();
    let mut prev: Vec<usize> = (0..n).map(|i| (i + n - 1) % n).collect();
    let at = |i: usize| points[ring[i]];
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    let (mut i, mut left, mut idle) = (0, n, 0);
    while left > 3 {
        let (p, q) = (prev[i], next[i]);
        let (a, b, c) = (at(p), at(i), at(q));
        // After a full round without an ear, take flat ones too.
        let enough = if idle > left { -1e-12 } else { 1e-12 };
        let ear = cross(a, b, c) > enough * (c - a).length_squared() && {
            let mut j = next[q];
            loop {
                if j == p {
                    break true;
                }
                let r = at(j);
                let on_corner = r == a || r == b || r == c;
                if !on_corner
                    && cross(a, b, r) >= 0.0
                    && cross(b, c, r) >= 0.0
                    && cross(c, a, r) >= 0.0
                {
                    break false;
                }
                j = next[j];
            }
        };
        if ear {
            out.push([ring[p], ring[i], ring[q]]);
            next[p] = q;
            prev[q] = p;
            left -= 1;
            idle = 0;
            // Skipping one keeps the triangles from all meeting in one corner.
            i = next[q];
        } else {
            idle += 1;
            if idle > 2 * left + 2 {
                return None;
            }
            i = q;
        }
    }
    out.push([ring[prev[i]], ring[i], ring[next[i]]]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csg::{boolean, default_kernel, BoolOp, Operand};
    use crate::select::{all_edges, around_tag, between};

    fn cut(base: &Mesh, tools: &[(&Mesh, DVec3)], op: BoolOp) -> Mesh {
        let moved: Vec<Mesh> = tools
            .iter()
            .map(|(m, t)| {
                let mut m = (*m).clone();
                for p in &mut m.positions {
                    *p = (DVec3::from_array(*p) + *t).to_array();
                }
                m
            })
            .collect();
        let tools: Vec<_> = moved
            .iter()
            .map(|mesh| Operand {
                mesh,
                tag: Some("hole"),
            })
            .collect();
        let base = Operand {
            mesh: base,
            tag: None,
        };
        boolean(default_kernel().unwrap(), op, base, &tools).unwrap()
    }

    /// Closed, no face turned over, and the drawing form encloses the same volume.
    fn sound(m: &Mesh) -> f64 {
        assert!(m.topology().closed_manifold);
        let v = m.volume();
        let d = m.to_draw_mesh();
        let p = |i: u32| DVec3::from_array(d.positions[i as usize].map(f64::from));
        let drawn: f64 = d
            .indices
            .chunks(3)
            .map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0)
            .sum();
        assert!((v - drawn).abs() < 1e-5 * v.abs(), "{v} drawn as {drawn}");
        v
    }

    /// Area between a corner and its rounding of `n` chords, for unit width.
    fn corner(n: usize) -> f64 {
        let a = PI / 2.0 / n as f64;
        1.0 - n as f64 * a.sin() / 2.0
    }

    #[test]
    fn hole_rims_in_a_plate() {
        let plate = Mesh::cuboid([1.0, 0.1, 1.0]);
        let k = 64;
        let drill = Mesh::cylinder(0.1, 0.3, k);
        let m = cut(
            &plate,
            &[
                (&drill, DVec3::new(-0.2, 0.0, 0.0)),
                (&drill, DVec3::new(0.2, 0.0, 0.1)),
            ],
            BoolOp::Difference,
        );
        for n in [1, 5] {
            let w = 0.02;
            let out = bevel_solid(&m, &between(&m, "top", "hole"), w, n).unwrap();
            assert_eq!(out.topology().genus, Some(2));
            // The ring removed from each rim: a k-sided one, its corners pushed outwards.
            let taken = m.volume() - sound(&out);
            let round = 2.0 * PI * 0.1 * w * w * corner(n as usize) * 2.0;
            assert!(
                (taken / round - 1.0).abs() < 0.12,
                "{n}: {taken} vs {round}"
            );
            assert!(
                out.faces
                    .iter()
                    .filter(|f| f.tag.as_deref() == Some(TAG))
                    .count() as u32
                    == 2 * k * n
            );
        }
    }

    #[test]
    fn inside_edges_gain_material() {
        // An L-shaped bar: one concave edge.
        let bar = Mesh::cuboid([1.0, 1.0, 1.0]);
        let m = cut(
            &bar,
            &[(&bar, DVec3::new(0.5, 0.5, 0.0))],
            BoolOp::Difference,
        );
        let inner = crate::select::sharp(&m, true);
        let (w, n) = (0.1, 8);
        let out = bevel_solid(&m, &inner, w, n).unwrap();
        let gain = sound(&out) - 0.75;
        assert!((gain - w * w * corner(8)).abs() < 1e-9, "{gain}");
        // All its edges, inner and outer, with corners of both kinds. The second is made of
        // two boxes, with seams where their textures meet.
        let (tall, low) = (Mesh::cuboid([0.5, 1.0, 1.0]), Mesh::cuboid([1.0, 0.5, 1.0]));
        let two = cut(
            &tall,
            &[(&low, DVec3::new(0.25, -0.25, 0.0))],
            BoolOp::Union,
        );
        let mut volumes = Vec::new();
        for (m, n) in [1, 2, 3, 6].iter().flat_map(|&n| [(&m, n), (&two, n)]) {
            let out = bevel_solid(m, &all_edges(m), 0.05, n).unwrap();
            volumes.push(sound(&out));
            assert!(sound(&out) < 0.75);
            assert_eq!(out.topology().genus, Some(0));
            // Smooth all over: nowhere more than the 90 degrees split over the segments.
            let most = crate::select::edge_faces(&out)
                .values()
                .map(|f| {
                    out.face_normal(f[0] as usize)
                        .angle_between(out.face_normal(f[1] as usize))
                })
                .fold(0.0, f64::max);
            assert!(
                most < 1.35 * PI / 2.0 / n as f64,
                "{n}: {}",
                most.to_degrees()
            );
        }
        for v in volumes.chunks(2) {
            assert!((v[0] - v[1]).abs() < 1e-9, "{v:?}");
        }
    }

    #[test]
    fn box_matches_the_convex_method() {
        let m = Mesh::cuboid([1.0, 0.6, 0.8]);
        for n in [1, 4, 8] {
            let a = crate::bevel::bevel(&m, &all_edges(&m), 0.1, n).unwrap();
            let b = bevel_solid(&m, &all_edges(&m), 0.1, n).unwrap();
            let (va, vb) = (a.volume(), sound(&b));
            assert!((va - vb).abs() < 2e-4, "{n}: {va} vs {vb}");
        }
        // One edge, ending at faces across it.
        let one = between(&m, "top", "front");
        let a = crate::bevel::bevel(&m, &one, 0.1, 4).unwrap();
        let b = bevel_solid(&m, &one, 0.1, 4).unwrap();
        assert!((a.volume() - sound(&b)).abs() < 1e-12);
    }

    #[test]
    fn a_width_without_room_is_refused_with_one_that_fits() {
        let plate = Mesh::cuboid([1.0, 0.1, 1.0]);
        let drill = Mesh::cylinder(0.1, 0.3, 32);
        let m = cut(
            &plate,
            &[(&drill, DVec3::new(0.35, 0.0, 0.0))],
            BoolOp::Difference,
        );
        let rim = around_tag(&m, "hole");
        let Err(BevelError::TooWide { fits: Some(w), .. }) = bevel_solid(&m, &rim, 0.2, 3) else {
            panic!("too wide");
        };
        // Both rims share the hole's 0.1 wall; the edge of the plate is 0.05 away.
        assert!((0.045..=0.05).contains(&w), "{w}");
        sound(&bevel_solid(&m, &rim, w * 0.99, 3).unwrap());
    }

    #[test]
    fn smooth_seams_are_not_bevelled() {
        let c = Mesh::cylinder(0.5, 1.0, 32);
        let seams = between(&c, "side", "side");
        assert_eq!(bevel_solid(&c, &seams, 0.01, 1), Err(BevelError::NoneSharp));
        // "all" takes the rims alone.
        let out = bevel_solid(&c, &all_edges(&c), 0.05, 4).unwrap();
        sound(&out);
        assert_eq!(out.faces.len(), 32 + 2 + 2 * 32 * 4);
    }

    #[test]
    fn random_cuts_come_out_sound_or_say_why() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut r = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 100_000) as f64 / 100_000.0
        };
        let mut done = 0;
        for _ in 0..70 {
            let base = Mesh::cuboid([1.0, 0.3 + r(), 1.0]);
            let sides = [6, 16, 32][(r() * 3.0) as usize];
            let rod = Mesh::cylinder(0.05 + 0.3 * r(), 0.4 + r(), sides);
            let block = Mesh::cuboid([0.1 + r(), 0.1 + r(), 0.1 + r()]);
            let mut at = || DVec3::new(r() - 0.5, r() - 0.5, r() - 0.5);
            let m = cut(&base, &[(&rod, at())], BoolOp::Difference);
            let m = cut(&m, &[(&block, at())], BoolOp::Union);
            let (w, n) = (0.002 + 0.02 * r(), 1 + (r() * 4.0) as u32);
            match crate::bevel::bevel(&m, &all_edges(&m), w, n) {
                Ok(out) => {
                    let v = sound(&out);
                    assert!((v / m.volume() - 1.0).abs() < 0.1);
                    done += 1;
                }
                Err(e) => assert!(matches!(e, BevelError::TooWide { .. }), "{e:?}"),
            }
        }
        assert!(done > 25, "{done}");
    }
}

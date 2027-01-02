//! A new skin of even squares round a mesh, from a grid: every edge of the grid that goes
//! through the surface gives a square, every cell on it a point. Only what is near the surface
//! is ever kept.

use crate::csg::{self, BoolOp, Operand};
use crate::modify::{nearest, triangulated, weld};
use crate::{cut, Face, Mesh};
use glam::{DMat3, DVec3};
use std::collections::{BTreeMap, HashMap};

/// Where the point of a cell lies.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Look {
    /// In its middle: a shape of cubes.
    Blocks,
    /// In the middle of where its edges meet the surface: corners get rounded off.
    Smooth,
    /// Where the planes of the surface meet: corners stay.
    Sharp,
}

type Spot = [i32; 3];

/// An edge of the grid that meets the surface.
struct Meeting {
    axis: usize,
    low: Spot,
    /// Whether its lower end is the one inside.
    inside: bool,
    at: DVec3,
    n: DVec3,
}

/// How far apart planes must lie in a direction for it to have a corner.
const LEAST: f64 = 0.105;

/// The most squares that are made.
const MOST: f64 = 4e6;

const MUCH: &str = "the squares are so small that there would be too many";
const FLAT: &str = "it has no inside";

/// Where the grid lies. Its lines are moved a little, so that none goes through an edge.
struct Lines {
    lo: DVec3,
    cell: f64,
}

const SHIFT: DVec3 = DVec3::new(1.234_567e-6, 2.345_678e-6, 0.812_345e-6);

type Hits = HashMap<[i32; 2], Vec<(f64, DVec3, i32)>>;

impl Lines {
    fn of(&self, p: DVec3) -> DVec3 {
        (p - self.lo) / self.cell - SHIFT
    }

    fn at(&self, p: DVec3) -> DVec3 {
        self.lo + p * self.cell
    }

    /// Where the lines along an axis go through the triangles, from low to high.
    fn hits(&self, tris: &[[DVec3; 3]], axis: usize) -> Hits {
        let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut out = Hits::new();
        for t in tris {
            let t = t.map(|p| self.of(p));
            let (lo, hi) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
            let cross = (t[1] - t[0]).cross(t[2] - t[0]);
            let n = cross.normalize_or_zero();
            let side = |p: DVec3, q: DVec3, u: f64, v: f64| {
                (q[b] - p[b]) * (v - p[c]) - (q[c] - p[c]) * (u - p[b])
            };
            for k in lo[c].ceil() as i32..=hi[c].floor() as i32 {
                for j in lo[b].ceil() as i32..=hi[b].floor() as i32 {
                    let (u, v) = (f64::from(j), f64::from(k));
                    let w = [
                        side(t[1], t[2], u, v),
                        side(t[2], t[0], u, v),
                        side(t[0], t[1], u, v),
                    ];
                    let all = w[0] + w[1] + w[2];
                    if w.iter().all(|w| *w > 0.0) || w.iter().all(|w| *w < 0.0) {
                        let x = (t[0][axis] * w[0] + t[1][axis] * w[1] + t[2][axis] * w[2]) / all;
                        let into = if all > 0.0 { -1 } else { 1 };
                        out.entry([j, k]).or_default().push((x, n, into));
                    }
                }
            }
        }
        for h in out.values_mut() {
            h.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        }
        out
    }
}

/// The triangles of a mesh without openings, each with the part it is of. The surface of each
/// part is to the outside.
fn solid(m: &Mesh) -> Result<Vec<([DVec3; 3], u32)>, &'static str> {
    let b = m.local_bounds();
    let mut m = weld(m, (b.max - b.min).max_element().max(1e-9) * 1e-7);
    let open = |m: &Mesh| {
        let mut count: HashMap<(u32, u32), u32> = HashMap::new();
        for f in &m.faces {
            for (i, a) in f.indices.iter().enumerate() {
                let b = f.indices[(i + 1) % f.indices.len()];
                *count.entry((*a.min(&b), *a.max(&b))).or_default() += 1;
            }
        }
        count.values().any(|n| n % 2 != 0)
    };
    if open(&m) {
        m = cut::fill_openings(&m);
    }
    let m = triangulated(&m);
    let mut part = Parts::new(m.positions.len());
    for f in &m.faces {
        part.join(f.indices[0], f.indices[1]);
        part.join(f.indices[0], f.indices[2]);
    }
    let p = |i: u32| DVec3::from_array(m.positions[i as usize]);
    let tris: Vec<([DVec3; 3], u32)> = m
        .faces
        .iter()
        .map(|f| ([0, 1, 2].map(|i| p(f.indices[i])), part.of(f.indices[0])))
        .collect();
    let mut volume: HashMap<u32, f64> = HashMap::new();
    let middle = (b.min + b.max) / 2.0;
    for (t, k) in &tris {
        let [x, y, z] = t.map(|q| q - middle);
        *volume.entry(*k).or_default() += x.dot(y.cross(z));
    }
    let turned = |([x, y, z], k): &([DVec3; 3], u32)| match volume[k] < 0.0 {
        true => ([*x, *z, *y], *k),
        false => ([*x, *y, *z], *k),
    };
    match tris.is_empty() {
        true => Err(FLAT),
        false => Ok(tris.iter().map(turned).collect()),
    }
}

/// Parts that overlap as one, if that can be done: what is inside another is no surface.
fn joined(tris: Vec<([DVec3; 3], u32)>) -> Vec<[DVec3; 3]> {
    let mut parts: BTreeMap<u32, Vec<[DVec3; 3]>> = BTreeMap::new();
    for (t, k) in &tris {
        parts.entry(*k).or_default().push(*t);
    }
    let whole = || tris.iter().map(|t| t.0).collect();
    if !(2..=200).contains(&parts.len()) {
        return whole();
    }
    let mesh = |t: &Vec<[DVec3; 3]>| {
        let face = |i: u32| Face {
            indices: vec![3 * i, 3 * i + 1, 3 * i + 2],
            uvs: Vec::new(),
            tag: None,
        };
        let m = Mesh {
            positions: t.iter().flatten().map(|p| p.to_array()).collect(),
            faces: (0..t.len() as u32).map(face).collect(),
            ..Mesh::default()
        };
        weld(&m, 1e-12)
    };
    let all: Vec<Mesh> = parts.values().map(mesh).collect();
    let mut all = all.iter().map(|mesh| Operand { mesh, tag: None });
    let (Some(kernel), Some(first)) = (csg::default_kernel(), all.next()) else {
        return whole();
    };
    let rest: Vec<Operand> = all.collect();
    let Ok(m) = csg::boolean(kernel, BoolOp::Union, first, &rest) else {
        return whole();
    };
    let m = triangulated(&m);
    let p = |i: u32| DVec3::from_array(m.positions[i as usize]);
    let of = |f: &Face| [0, 1, 2].map(|i| p(f.indices[i]));
    m.faces.iter().map(of).collect()
}

fn surface(tris: &[[DVec3; 3]]) -> f64 {
    let of = |t: &[DVec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0;
    tris.iter().map(of).sum()
}

/// A skin of even squares: as many cells as a power of two along the longest side of the shape,
/// which fills `scale` of them. Where parts overlap is outside. Parts with fewer squares than
/// that share of the largest are left out.
pub fn squares(
    m: &Mesh,
    look: Look,
    depth: u32,
    scale: f64,
    small: Option<f64>,
) -> Result<Mesh, &'static str> {
    let tris: Vec<[DVec3; 3]> = solid(m)?.into_iter().map(|t| t.0).collect();
    let b = m.local_bounds();
    let n = f64::from(1u32 << depth.clamp(1, 12));
    let cell = (b.max - b.min).max_element() / scale.clamp(0.01, 1.0) / n;
    if cell <= 0.0 {
        return Err(FLAT);
    }
    if surface(&tris) / (cell * cell) > MOST {
        return Err(MUCH);
    }
    let lo = (b.min + b.max) / 2.0 - cell * n / 2.0;
    let lines = Lines { lo, cell };
    let hits = [0, 1, 2].map(|a| lines.hits(&tris, a));
    let mut all = Vec::new();
    for (axis, hits) in hits.iter().enumerate() {
        for (at, h) in hits {
            let mut i = 0;
            while i < h.len() {
                let cell = h[i].0.ceil() as i32 - 1;
                let same = h[i..].iter().take_while(|h| h.0.ceil() as i32 - 1 == cell);
                let same = same.count();
                // Even: through the surface and back again.
                if same % 2 != 0 {
                    let (x, n, _) = h[i + same / 2];
                    let mut low = [0; 3];
                    (low[axis], low[(axis + 1) % 3], low[(axis + 2) % 3]) = (cell, at[0], at[1]);
                    let mut p = DVec3::from(low.map(f64::from));
                    p[axis] = x + SHIFT[axis];
                    all.push(Meeting {
                        axis,
                        low,
                        inside: i % 2 != 0,
                        at: p,
                        n,
                    });
                }
                i += same;
            }
        }
    }
    let made = skin(all, |_| None, look, &lines);
    Ok(match small {
        Some(share) => without_small(made, share),
        None => made,
    })
}

/// A skin of squares of a size, with overlapping parts as one and hollows filled.
pub fn voxels(m: &Mesh, size: f64) -> Result<Mesh, &'static str> {
    let tris = joined(solid(m)?);
    if size <= 0.0 || surface(&tris) / (size * size) > MOST {
        return Err(MUCH);
    }
    let lines = Lines {
        lo: DVec3::ZERO,
        cell: size,
    };
    let hits = lines.hits(&tris, 0);
    // How far from the surface, for what is no more than a cell away.
    let mut far: BTreeMap<Spot, f64> = BTreeMap::new();
    for t in &tris {
        let t = t.map(|p| p / size);
        let lo = (t[0].min(t[1]).min(t[2]) - 1.0).ceil().as_ivec3();
        let hi = (t[0].max(t[1]).max(t[2]) + 1.0).floor().as_ivec3();
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let p = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                    let d = nearest(p, t).distance(p);
                    if d <= 1.0 + 1e-6 {
                        let o = far.entry([x, y, z]).or_insert(d);
                        *o = o.min(d);
                    }
                }
            }
        }
    }
    // What lies right on the surface counts as inside.
    let within = |s: Spot, d: Option<&f64>| {
        d.is_some_and(|d| *d < 1e-6)
            || hits.get(&[s[1], s[2]]).is_some_and(|h| {
                let below = h.iter().take_while(|h| h.0 < f64::from(s[0]));
                below.map(|h| h.2).sum::<i32>() > 0
            })
    };
    let mut all = Vec::new();
    for (s, d) in &far {
        let here = within(*s, Some(d));
        for axis in 0..3 {
            let mut next = *s;
            next[axis] += 1;
            let Some(e) = far.get(&next) else {
                continue;
            };
            if here != within(next, Some(e)) {
                let mut at = DVec3::from(s.map(f64::from));
                at[axis] += d / (d + e).max(1e-12);
                all.push(Meeting {
                    axis,
                    low: *s,
                    inside: here,
                    at,
                    n: DVec3::ZERO,
                });
            }
        }
    }
    Ok(skin(
        all,
        |s| Some(within(s, far.get(&s))),
        Look::Smooth,
        &lines,
    ))
}

/// Groups of things that hang together.
struct Parts(Vec<u32>);

impl Parts {
    fn new(n: usize) -> Self {
        Parts((0..n as u32).collect())
    }

    fn of(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            self.0[i as usize] = self.0[self.0[i as usize] as usize];
            i = self.0[i as usize];
        }
        i
    }

    fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.of(a), self.of(b));
        self.0[a.max(b) as usize] = a.min(b);
    }
}

fn skin(
    mut all: Vec<Meeting>,
    inside: impl Fn(Spot) -> Option<bool>,
    look: Look,
    lines: &Lines,
) -> Mesh {
    all.sort_by_key(|m| (m.low, m.axis));
    // The cells round every edge, each with the edges of its own that meet the surface.
    let cells = |m: &Meeting| {
        let (b, c) = ((m.axis + 1) % 3, (m.axis + 2) % 3);
        [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(i, j)| {
            let mut s = m.low;
            s[b] -= i;
            s[c] -= j;
            (s, (m.axis as i32 * 4 + i + 2 * j) as usize)
        })
    };
    let mut on: BTreeMap<Spot, Vec<(usize, usize)>> = BTreeMap::new();
    for (k, m) in all.iter().enumerate() {
        for (s, e) in cells(m) {
            on.entry(s).or_default().push((e, k));
        }
    }
    let mut points = Vec::new();
    let mut name: HashMap<(Spot, usize), u32> = HashMap::new();
    for (s, list) in &on {
        let has = |e: usize| list.iter().any(|l| l.0 == e);
        let mut part = Parts::new(12);
        for f in 0..3usize {
            let (b, c) = ((f + 1) % 3, (f + 2) % 3);
            for side in 0..2usize {
                // On that side of the cell: the edges along b, and those along c.
                let along = [b * 4 + 2 * side, b * 4 + 2 * side + 1];
                let across = [c * 4 + side, c * 4 + side + 2];
                let there: Vec<usize> = along
                    .into_iter()
                    .chain(across)
                    .filter(|e| has(*e))
                    .collect();
                if there.len() == 2 {
                    part.join(there[0] as u32, there[1] as u32);
                } else if there.len() == 4 {
                    // Two corners opposite each other are inside: what is between them
                    // belongs together. Or there is one point for the whole cell.
                    let mut first = *s;
                    first[f] += side as i32;
                    let same = usize::from(inside(first) == Some(true));
                    for i in 0..2 {
                        let (i, j) = (i, i ^ same);
                        part.join(along[j] as u32, across[i] as u32);
                    }
                }
            }
        }
        if inside(*s).is_none() {
            list.iter()
                .for_each(|l| part.join(list[0].0 as u32, l.0 as u32));
        }
        for first in 0..12u32 {
            let of: Vec<&Meeting> = list
                .iter()
                .filter(|l| part.of(l.0 as u32) == first)
                .map(|l| &all[l.1])
                .collect();
            if of.is_empty() {
                continue;
            }
            let p = match look {
                Look::Blocks => DVec3::from(s.map(f64::from)) + 0.5,
                _ => {
                    let mean = of.iter().map(|m| m.at).sum::<DVec3>() / of.len() as f64;
                    match look {
                        Look::Sharp => mean + corner(&of, mean),
                        _ => mean,
                    }
                }
            };
            for l in list.iter().filter(|l| part.of(l.0 as u32) == first) {
                name.insert((*s, l.0), points.len() as u32);
            }
            points.push(lines.at(p).to_array());
        }
    }
    let faces = all.iter().map(|m| {
        let mut f = cells(m).map(|c| name[&c]).to_vec();
        if !m.inside {
            f.reverse();
        }
        Face {
            indices: f,
            uvs: Vec::new(),
            tag: None,
        }
    });
    Mesh {
        faces: faces.collect(),
        positions: points,
        colors: Vec::new(),
        smooth_deg: None,
    }
}

/// How far from their middle the planes through the meetings come together. Where they are
/// nearly the same plane, no further than it.
fn corner(of: &[&Meeting], mean: DVec3) -> DVec3 {
    let mut a = DMat3::ZERO;
    let mut b = DVec3::ZERO;
    for m in of {
        a += DMat3::from_cols(m.n * m.n.x, m.n * m.n.y, m.n * m.n.z);
        b += m.n * m.n.dot(m.at - mean);
    }
    let (ways, sizes) = axes(a);
    let go = |i: usize| match sizes[i] > LEAST {
        true => ways.col(i) * (ways.col(i).dot(b) / sizes[i]),
        false => DVec3::ZERO,
    };
    go(0) + go(1) + go(2)
}

/// The axes of a symmetric matrix and how far it stretches along each.
fn axes(mut a: DMat3) -> (DMat3, DVec3) {
    let mut ways = DMat3::IDENTITY;
    for _ in 0..12 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            let off = a.col(q)[p];
            if off.abs() < 1e-15 {
                continue;
            }
            let angle = 0.5 * (2.0 * off).atan2(a.col(q)[q] - a.col(p)[p]);
            let (s, c) = angle.sin_cos();
            let mut turn = DMat3::IDENTITY;
            turn.col_mut(p)[p] = c;
            turn.col_mut(q)[q] = c;
            turn.col_mut(q)[p] = s;
            turn.col_mut(p)[q] = -s;
            a = turn.transpose() * a * turn;
            ways *= turn;
        }
    }
    (ways, DVec3::new(a.x_axis.x, a.y_axis.y, a.z_axis.z))
}

fn without_small(mut m: Mesh, share: f64) -> Mesh {
    let mut part = Parts::new(m.positions.len());
    for f in &m.faces {
        f.indices[1..]
            .iter()
            .for_each(|i| part.join(f.indices[0], *i));
    }
    let of: Vec<u32> = m.faces.iter().map(|f| part.of(f.indices[0])).collect();
    let mut many: HashMap<u32, usize> = HashMap::new();
    of.iter().for_each(|k| *many.entry(*k).or_default() += 1);
    let most = many.values().copied().max().unwrap_or(0) as f64;
    let mut of = of.iter();
    m.faces.retain(|_| {
        let n = of.next().map_or(0, |k| many[k]);
        n as f64 >= share * most
    });
    crate::modify::compact(&mut m);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of eight sides made round.
    fn ball() -> Mesh {
        let p = [
            [1, 0, 0],
            [0, 1, 0],
            [-1, 0, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ];
        let f = |i: &[u32; 3]| Face {
            indices: i.to_vec(),
            uvs: Vec::new(),
            tag: None,
        };
        let m = Mesh {
            positions: p.iter().map(|p| p.map(f64::from)).collect(),
            faces: [
                [0, 1, 4],
                [1, 2, 4],
                [2, 3, 4],
                [3, 0, 4],
                [1, 0, 5],
                [2, 1, 5],
                [3, 2, 5],
                [0, 3, 5],
            ]
            .iter()
            .map(f)
            .collect(),
            ..Mesh::default()
        };
        let mut m = crate::subdivide::subdivide(&m, 3, &Default::default()).unwrap();
        for p in &mut m.positions {
            *p = DVec3::from_array(*p).normalize().to_array();
        }
        m
    }

    #[test]
    fn every_look_is_a_closed_skin_of_squares() {
        for look in [Look::Blocks, Look::Smooth, Look::Sharp] {
            let m = squares(&ball(), look, 4, 0.9, None).unwrap();
            assert!(m.topology().closed_manifold, "{look:?}");
            assert!(m.faces.iter().all(|f| f.indices.len() == 4));
            let far = m.positions.iter().map(|p| DVec3::from_array(*p).length());
            let far = far.fold(0.0, f64::max);
            assert!((0.95..1.25).contains(&far), "{look:?} {far}");
        }
        let m = voxels(&ball(), 0.1).unwrap();
        assert!(m.topology().closed_manifold);
    }

    #[test]
    fn too_fine_or_flat_is_told() {
        assert!(voxels(&ball(), 1e-5).is_err());
        assert!(squares(&Mesh::default(), Look::Smooth, 4, 0.9, None).is_err());
    }
}

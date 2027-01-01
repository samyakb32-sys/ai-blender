//! Changes to whole meshes: mirror, bend, twist, taper, shell, wire frame, pull faces out,
//! smooth, thin out, remesh, wrap.

use crate::select::edge_faces;
use crate::triangulate::triangulate_polygon;
use crate::{Aabb, Face, Mesh};
use glam::{DMat3, DVec3};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

/// Most slices a bend or twist cuts a mesh into.
const MAX_SLICES: usize = 240;
/// Turn between two slices, in degrees.
pub(crate) const SLICE_DEG: f64 = 6.0;
/// Pieces a twist cuts wide sides into.
const TWIST_CUTS: usize = 6;
/// Longest shift of a point against the wall thickness, at sharp corners.
const MAX_MITER: f64 = 4.0;

fn at(m: &Mesh, i: u32) -> DVec3 {
    DVec3::from_array(m.positions[i as usize])
}

fn size(b: &Aabb) -> f64 {
    if b.is_empty() {
        0.0
    } else {
        (b.max - b.min).max_element()
    }
}

/// Adds a point between two others.
fn between(m: &mut Mesh, a: u32, b: u32, t: f64) -> u32 {
    let p = at(m, a).lerp(at(m, b), t);
    m.positions.push(p.to_array());
    if !m.colors.is_empty() {
        let (a, b) = (m.colors[a as usize], m.colors[b as usize]);
        let mix = |i: usize| a[i] + (b[i] - a[i]) * t as f32;
        m.colors.push([mix(0), mix(1), mix(2)]);
    }
    m.positions.len() as u32 - 1
}

fn copy_point(m: &mut Mesh, i: u32, p: DVec3) -> u32 {
    m.positions.push(p.to_array());
    if !m.colors.is_empty() {
        m.colors.push(m.colors[i as usize]);
    }
    m.positions.len() as u32 - 1
}

fn mix_uv(a: [f32; 2], b: [f32; 2], t: f64) -> [f32; 2] {
    let t = t as f32;
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Drops points no face uses.
pub(crate) fn compact(m: &mut Mesh) {
    let mut to = vec![u32::MAX; m.positions.len()];
    let mut kept = Vec::new();
    for i in m.faces.iter_mut().flat_map(|f| &mut f.indices) {
        let t = &mut to[*i as usize];
        if *t == u32::MAX {
            *t = kept.len() as u32;
            kept.push(*i as usize);
        }
        *i = *t;
    }
    m.positions = kept.iter().map(|&i| m.positions[i]).collect();
    if !m.colors.is_empty() {
        m.colors = kept.iter().map(|&i| m.colors[i]).collect();
    }
}

fn convex(m: &Mesh, fi: usize) -> bool {
    let f = &m.faces[fi].indices;
    let (n, normal) = (f.len(), m.face_normal(fi));
    n == 3
        || (0..n).all(|i| {
            let [a, b, c] = [f[i], f[(i + 1) % n], f[(i + 2) % n]].map(|i| at(m, i));
            (b - a).cross(c - b).dot(normal) >= -1e-9 * (b - a).length() * (c - b).length()
        })
}

fn triangles(m: &Mesh, fi: usize) -> Vec<Face> {
    let f = &m.faces[fi];
    let pts: Vec<DVec3> = f.indices.iter().map(|&i| at(m, i)).collect();
    triangulate_polygon(&pts, m.face_normal(fi))
        .into_iter()
        .map(|t| Face {
            indices: t.map(|i| f.indices[i as usize]).to_vec(),
            uvs: if f.uvs.len() == f.indices.len() {
                t.map(|i| f.uvs[i as usize]).to_vec()
            } else {
                Vec::new()
            },
            tag: f.tag.clone(),
        })
        .collect()
}

/// The same mesh in triangles.
pub fn triangulated(m: &Mesh) -> Mesh {
    Mesh {
        faces: (0..m.faces.len()).flat_map(|i| triangles(m, i)).collect(),
        ..m.clone()
    }
}

/// Cuts every face that crosses the plane where coordinate `axis` is `d`; all pieces stay.
pub(crate) fn slice(m: &mut Mesh, axis: usize, d: f64, near: f64) {
    let side: Vec<i8> = m
        .positions
        .iter()
        .map(|p| match p[axis] - d {
            s if s > near => 1,
            s if s < -near => -1,
            _ => 0,
        })
        .collect();
    let crosses = |f: &Face| {
        let has = |s| f.indices.iter().any(|&i| side[i as usize] == s);
        has(1) && has(-1)
    };
    let mut todo = Vec::with_capacity(m.faces.len());
    for i in 0..m.faces.len() {
        if crosses(&m.faces[i]) && !convex(m, i) {
            todo.extend(triangles(m, i));
        } else {
            todo.push(m.faces[i].clone());
        }
    }
    let mut cuts: HashMap<(u32, u32), u32> = HashMap::new();
    let mut faces = Vec::with_capacity(todo.len());
    for f in todo {
        if !crosses(&f) {
            faces.push(f);
            continue;
        }
        let n = f.indices.len();
        let has_uvs = f.uvs.len() == n;
        let mut halves = [(); 2].map(|()| Face {
            indices: Vec::new(),
            uvs: Vec::new(),
            tag: f.tag.clone(),
        });
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (f.indices[i], f.indices[j]);
            let (sa, sb) = (side[a as usize], side[b as usize]);
            for (h, s) in halves.iter_mut().zip([1, -1]) {
                if sa != -s {
                    h.indices.push(a);
                    if has_uvs {
                        h.uvs.push(f.uvs[i]);
                    }
                }
            }
            if sa * sb < 0 {
                // The same way round for both faces at the edge.
                let (lo, hi) = (a.min(b), a.max(b));
                let (pl, ph) = (
                    m.positions[lo as usize][axis],
                    m.positions[hi as usize][axis],
                );
                let t = (d - pl) / (ph - pl);
                let c = *cuts.entry((lo, hi)).or_insert_with(|| {
                    let c = between(m, lo, hi, t);
                    m.positions[c as usize][axis] = d;
                    c
                });
                let uv =
                    has_uvs.then(|| mix_uv(f.uvs[i], f.uvs[j], if a == lo { t } else { 1.0 - t }));
                for h in &mut halves {
                    h.indices.push(c);
                    h.uvs.extend(uv);
                }
            }
        }
        faces.extend(halves.into_iter().filter(|h| h.indices.len() >= 3));
    }
    m.faces = faces;
}

/// The part of the mesh on one side of a plane. `positive` keeps the side with larger
/// coordinates. Faces in the plane are dropped.
pub fn half(m: &Mesh, axis: usize, d: f64, positive: bool) -> Mesh {
    halved(
        m,
        axis,
        d,
        positive,
        (size(&m.local_bounds()) * 1e-6).max(1e-9),
    )
}

fn halved(m: &Mesh, axis: usize, d: f64, positive: bool, near: f64) -> Mesh {
    let mut out = m.clone();
    slice(&mut out, axis, d, near);
    let sign = if positive { 1.0 } else { -1.0 };
    let off = |p: &[f64; 3]| (p[axis] - d) * sign;
    let positions = std::mem::take(&mut out.positions);
    out.faces.retain(|f| {
        f.indices
            .iter()
            .any(|&i| off(&positions[i as usize]) > near)
    });
    out.positions = positions;
    compact(&mut out);
    out
}

/// The part of the mesh on one side of a plane, and its mirror image. `positive` keeps the
/// side with larger coordinates. Points on the plane are shared, faces in it dropped.
pub fn mirror(m: &Mesh, axis: usize, d: f64, positive: bool) -> Mesh {
    let near = (size(&m.local_bounds()) * 1e-6).max(1e-9);
    let sign = if positive { 1.0 } else { -1.0 };
    let off = |p: &[f64; 3]| (p[axis] - d) * sign;
    let mut out = halved(m, axis, d, positive, near);
    let swap = [("left", "right"), ("bottom", "top"), ("back", "front")][axis];
    let n = out.positions.len();
    let twin: Vec<u32> = (0..n)
        .map(|i| {
            let mut p = out.positions[i];
            if off(&p).abs() <= near {
                out.positions[i][axis] = d;
                return i as u32;
            }
            p[axis] = 2.0 * d - p[axis];
            copy_point(&mut out, i as u32, DVec3::from_array(p))
        })
        .collect();
    for i in 0..out.faces.len() {
        let mut f = out.faces[i].clone();
        f.indices.reverse();
        f.uvs.reverse();
        for i in &mut f.indices {
            *i = twin[*i as usize];
        }
        f.tag = f.tag.map(|t| match t {
            t if t == swap.0 => swap.1.to_owned(),
            t if t == swap.1 => swap.0.to_owned(),
            t => t,
        });
        out.faces.push(f);
    }
    out
}

/// What a deformation does along its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Deform {
    /// Degrees of turn about the axis from one end to the other.
    Twist(f64),
    /// Degrees, and the direction it bends to: an axis and whether to its positive side.
    Bend(f64, usize, bool),
    /// Size across the axis at the far end.
    Taper(f64),
}

/// Bends, twists or tapers between `span.0` and `span.1` along `axis`; what lies past the
/// far end goes along as a whole. A mesh with too few points to bend at is sliced first.
pub fn deform(m: &Mesh, axis: usize, span: (f64, f64), how: Deform) -> Mesh {
    let b = m.local_bounds();
    let near = (size(&b) * 1e-6).max(1e-9);
    let mut out = m.clone();
    let (from, to) = span;
    let long = to - from;
    let turn = match how {
        Deform::Twist(d) | Deform::Bend(d, ..) => d.abs(),
        Deform::Taper(_) => 0.0,
    };
    let slices = ((turn / SLICE_DEG).ceil() as usize).clamp(1, MAX_SLICES);
    let step = long / slices as f64;
    let (lo, hi) = (b.min[axis], b.max[axis]);
    let coarse = m.faces.iter().any(|f| {
        let (l, h) = f.indices.iter().fold((to, from), |(l, h), &i| {
            let v = m.positions[i as usize][axis].clamp(from, to);
            (l.min(v), h.max(v))
        });
        h - l > step * 1.5
    });
    for i in 0..=slices {
        let d = from + step * i as f64;
        let end = i == 0 || i == slices;
        if (coarse || end) && d > lo + near && d < hi - near {
            slice(&mut out, axis, d, near);
        }
    }
    let mid = b.center();
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    if coarse && matches!(how, Deform::Twist(_)) {
        // Across too: a wide side turns into a curved one.
        for a in [u, v] {
            for i in 1..TWIST_CUTS {
                let d = b.min[a] + (b.max[a] - b.min[a]) * i as f64 / TWIST_CUTS as f64;
                slice(&mut out, a, d, near);
            }
        }
    }
    for p in &mut out.positions {
        let s = p[axis].clamp(from, to);
        let part = (s - from) / long;
        match how {
            Deform::Twist(deg) => {
                let (sin, cos) = (deg * part).to_radians().sin_cos();
                let (x, y) = (p[u] - mid[u], p[v] - mid[v]);
                p[u] = mid[u] + x * cos - y * sin;
                p[v] = mid[v] + x * sin + y * cos;
            }
            Deform::Taper(end) => {
                let k = 1.0 + (end - 1.0) * part;
                p[u] = mid[u] + (p[u] - mid[u]) * k;
                p[v] = mid[v] + (p[v] - mid[v]) * k;
            }
            Deform::Bend(deg, to_axis, positive) => {
                let all = deg.to_radians();
                if all.abs() < 1e-9 {
                    continue;
                }
                let sign = if positive { 1.0 } else { -1.0 };
                let radius = long / all;
                let (sin, cos) = (all * part).sin_cos();
                let q = (p[to_axis] - mid[to_axis]) * sign;
                let past = p[axis] - s;
                p[axis] = from + (radius - q) * sin + past * cos;
                let q = radius - (radius - q) * cos + past * sin;
                p[to_axis] = mid[to_axis] + q * sign;
            }
        }
    }
    out
}

/// Bends the space a mesh lies in: `cage` holds how far each point of a `grid` over its bounds
/// moves, X fastest. Between them it goes along smoothly, and exactly so at each.
pub fn lattice(m: &Mesh, grid: [usize; 3], cage: &[DVec3]) -> Mesh {
    const CUTS: usize = 6;
    let b = m.local_bounds();
    let near = (size(&b) * 1e-6).max(1e-9);
    let long = b.max - b.min;
    let mut out = m.clone();
    for axis in 0..3 {
        let slices = (grid[axis] - 1) * CUTS;
        let step = long[axis] / slices as f64;
        let coarse = m.faces.iter().any(|f| {
            let all = f.indices.iter().map(|&i| m.positions[i as usize][axis]);
            let (l, h) = all.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
            h - l > step * 1.5
        });
        if coarse && step > near * 4.0 {
            for i in 1..slices {
                slice(&mut out, axis, b.min[axis] + step * i as f64, near);
            }
        }
    }
    // Four shares a side; what lies beyond an end goes on as straight as it got there.
    let shares = |s: f64, n: usize| -> [(usize, f64); 4] {
        let s = s.clamp(0.0, 1.0) * (n - 1) as f64;
        let i = (s as usize).min(n - 2);
        let t = s - i as f64;
        let (t2, t3) = (t * t, t * t * t);
        let mut w = [
            (-t3 + 2.0 * t2 - t) / 2.0,
            (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
            (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
            (t3 - t2) / 2.0,
        ];
        if i == 0 {
            (w[1], w[2]) = (w[1] + 2.0 * w[0], w[2] - w[0]);
            w[0] = 0.0;
        }
        if i + 2 == n {
            (w[2], w[1]) = (w[2] + 2.0 * w[3], w[1] - w[3]);
            w[3] = 0.0;
        }
        [0, 1, 2, 3].map(|k| ((i + k).saturating_sub(1).min(n - 1), w[k]))
    };
    for p in &mut out.positions {
        let q = DVec3::from_array(*p);
        let w = [0, 1, 2].map(|k| {
            let s = if long[k] > near {
                (q[k] - b.min[k]) / long[k]
            } else {
                0.0
            };
            shares(s, grid[k])
        });
        let mut by = DVec3::ZERO;
        for (z, c) in w[2] {
            for (y, b) in w[1] {
                for (x, a) in w[0] {
                    by += cage[x + grid[0] * (y + grid[1] * z)] * (a * b * c);
                }
            }
        }
        *p = (q + by).to_array();
    }
    out
}

/// How to move every point so that all faces around it move by one along their normals.
fn offsets(m: &Mesh, faces: impl Iterator<Item = usize>) -> Vec<DVec3> {
    let mut sums = vec![(DMat3::ZERO, DVec3::ZERO); m.positions.len()];
    for fi in faces {
        let n = m.face_normal(fi);
        let outer = DMat3::from_cols(n * n.x, n * n.y, n * n.z);
        for &i in &m.faces[fi].indices {
            sums[i as usize].0 += outer;
            sums[i as usize].1 += n;
        }
    }
    sums.into_iter()
        .map(|(a, b)| {
            let little = (a.x_axis.x + a.y_axis.y + a.z_axis.z) * 1e-5;
            if little <= 0.0 {
                return DVec3::ZERO;
            }
            // Along the mean normal, and what that leaves to be done.
            let n = b.normalize_or_zero();
            let more = (a + DMat3::from_diagonal(DVec3::splat(little))).inverse() * (b - a * n);
            (n + more).clamp_length_max(MAX_MITER)
        })
        .collect()
}

/// Mean normal at every point, wide faces counting more.
pub fn normals(m: &Mesh) -> Vec<DVec3> {
    let mut sums = vec![DVec3::ZERO; m.positions.len()];
    for f in &m.faces {
        let first = at(m, f.indices[0]);
        let cross = |w: &[u32]| (at(m, w[0]) - first).cross(at(m, w[1]) - first);
        let n: DVec3 = f.indices[1..].windows(2).map(cross).sum();
        for &i in &f.indices {
            sums[i as usize] += n;
        }
    }
    sums.into_iter().map(DVec3::normalize_or_zero).collect()
}

/// Open borders, as the face at each runs along it.
pub(crate) fn borders(m: &Mesh, faces: &BTreeSet<usize>) -> Vec<(u32, u32, usize)> {
    let mut seen: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut all = Vec::new();
    for &fi in faces {
        let f = &m.faces[fi].indices;
        for i in 0..f.len() {
            let e = (f[i], f[(i + 1) % f.len()]);
            seen.insert(e);
            all.push((e.0, e.1, fi));
        }
    }
    all.retain(|&(a, b, _)| !seen.contains(&(b, a)));
    all
}

fn wall(a: u32, b: u32, c: u32, d: u32, tag: &str) -> Face {
    Face {
        indices: vec![a, b, c, d],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        tag: Some(tag.to_owned()),
    }
}

/// Gives a surface a thickness: `place` -1 puts it behind the surface, 1 in front, 0 half
/// and half. New faces are tagged `inside` and `rim`.
pub fn shell(m: &Mesh, thick: f64, place: f64) -> Mesh {
    let shift = offsets(m, 0..m.faces.len());
    let n = m.positions.len() as u32;
    let mut out = m.clone();
    let (outer, inner) = (thick * (place + 1.0) / 2.0, thick * (place - 1.0) / 2.0);
    for i in 0..n {
        let p = at(m, i);
        out.positions[i as usize] = (p + shift[i as usize] * outer).to_array();
        copy_point(&mut out, i, p + shift[i as usize] * inner);
    }
    for f in &m.faces {
        out.faces.push(Face {
            indices: f.indices.iter().rev().map(|i| i + n).collect(),
            uvs: f.uvs.iter().rev().copied().collect(),
            tag: Some("inside".to_owned()),
        });
    }
    for (a, b, _) in borders(m, &(0..m.faces.len()).collect()) {
        out.faces.push(wall(b, a, a + n, b + n, "rim"));
    }
    out
}

/// How far to move a corner so that both its edges move inwards by one. `before` and
/// `after` point inwards from them.
fn miter(before: DVec3, after: DVec3) -> DVec3 {
    (before + after) / (1.0 + before.dot(after)).max(0.15)
}

/// A bar along every edge, `thick` wide and deep.
pub fn wire(m: &Mesh, thick: f64) -> Mesh {
    let shift = offsets(m, 0..m.faces.len());
    let n = m.positions.len() as u32;
    let half = thick / 2.0;
    let mut out = Mesh {
        positions: Vec::new(),
        faces: Vec::new(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    let mut put = |i: u32, p: DVec3| {
        out.positions.push(p.to_array());
        if !m.colors.is_empty() {
            out.colors.push(m.colors[i as usize]);
        }
        out.positions.len() as u32 - 1
    };
    for side in [half, -half] {
        for i in 0..n {
            put(i, at(m, i) + shift[i as usize] * side);
        }
    }
    for (fi, f) in m.faces.iter().enumerate() {
        let (k, normal) = (f.indices.len(), m.face_normal(fi));
        let p: Vec<DVec3> = f.indices.iter().map(|&i| at(m, i)).collect();
        let centre = p.iter().sum::<DVec3>() / k as f64;
        let inward: Vec<DVec3> = (0..k)
            .map(|i| normal.cross(p[(i + 1) % k] - p[i]).normalize_or_zero())
            .collect();
        let room = (0..k).fold(f64::INFINITY, |r, i| r.min((centre - p[i]).dot(inward[i])));
        let width = half.min(room.max(0.0) * 0.9);
        let mut ring = [Vec::new(), Vec::new()];
        for i in 0..k {
            let q = p[i] + miter(inward[(i + k - 1) % k], inward[i]) * width;
            ring[0].push(put(f.indices[i], q + normal * half));
            ring[1].push(put(f.indices[i], q - normal * half));
        }
        for i in 0..k {
            let j = (i + 1) % k;
            let (a, b) = (f.indices[i], f.indices[j]);
            let [o, d] = &ring;
            out.faces.push(wall(a, b, o[j], o[i], "wire"));
            out.faces.push(wall(b + n, a + n, d[i], d[j], "wire"));
            out.faces.push(wall(o[i], o[j], d[j], d[i], "wire"));
        }
    }
    for (a, b, _) in borders(m, &(0..m.faces.len()).collect()) {
        out.faces.push(wall(b, a, a + n, b + n, "wire"));
    }
    compact(&mut out);
    out
}

/// Pulls faces out by `depth` (in, if below zero), first drawn in by `inset` from the
/// border. Together, or `each` on its own. New faces are tagged `wall`. `Err`: the inset is
/// too wide for this face.
pub fn extrude_faces(
    m: &Mesh,
    faces: &BTreeSet<usize>,
    inset: f64,
    depth: f64,
    each: bool,
) -> Result<Mesh, usize> {
    let mut out = m.clone();
    let groups: Vec<BTreeSet<usize>> = if each {
        faces.iter().map(|&f| BTreeSet::from([f])).collect()
    } else {
        vec![faces.clone()]
    };
    let together = if each {
        Vec::new()
    } else {
        offsets(m, faces.iter().copied())
    };
    for g in &groups {
        let border = borders(m, g);
        // Inward directions of the border before and after each point on it.
        let mut inward: BTreeMap<u32, [DVec3; 2]> = BTreeMap::new();
        for &(a, b, fi) in &border {
            let d = m
                .face_normal(fi)
                .cross(at(m, b) - at(m, a))
                .normalize_or_zero();
            inward.entry(b).or_default()[0] = d;
            inward.entry(a).or_default()[1] = d;
        }
        let used: BTreeSet<u32> = g
            .iter()
            .flat_map(|&f| m.faces[f].indices.iter().copied())
            .collect();
        let step = |out: &mut Mesh, inset: f64, depth: f64| -> BTreeMap<u32, u32> {
            let first = g.first().map_or(DVec3::ZERO, |&f| m.face_normal(f));
            used.iter()
                .map(|&i| {
                    let along = together.get(i as usize).copied().unwrap_or(first);
                    let side = inward.get(&i).map_or(DVec3::ZERO, |d| miter(d[0], d[1]));
                    let p = at(m, i) + side * inset + along * depth;
                    (i, copy_point(out, i, p))
                })
                .collect()
        };
        let mut now: BTreeMap<u32, u32> = used.iter().map(|&i| (i, i)).collect();
        let mut levels = Vec::new();
        if inset > 0.0 {
            levels.push((inset, 0.0));
        }
        if depth != 0.0 {
            levels.push((inset, depth));
        }
        for (inset, depth) in levels {
            let next = step(&mut out, inset, depth);
            for (a, b, _) in &border {
                out.faces
                    .push(wall(now[a], now[b], next[b], next[a], "wall"));
            }
            now = next;
        }
        for &fi in g {
            for i in &mut out.faces[fi].indices {
                *i = now[i];
            }
            let shrunk = out.face_normal(fi).dot(m.face_normal(fi));
            if inset > 0.0 && (shrunk < 0.5 || turned(m, &out, fi)) {
                return Err(fi);
            }
        }
    }
    compact(&mut out);
    Ok(out)
}

/// Whether an edge of a face points the other way than before.
fn turned(before: &Mesh, after: &Mesh, fi: usize) -> bool {
    let (a, b) = (&before.faces[fi].indices, &after.faces[fi].indices);
    (0..a.len()).any(|i| {
        let j = (i + 1) % a.len();
        let d = at(before, a[j]) - at(before, a[i]);
        d.dot(at(after, b[j]) - at(after, b[i])) <= 0.0
    })
}

/// Without these faces.
pub fn without(m: &Mesh, faces: &BTreeSet<usize>) -> Mesh {
    let mut out = m.clone();
    let mut i = 0;
    out.faces.retain(|_| {
        i += 1;
        !faces.contains(&(i - 1))
    });
    compact(&mut out);
    out
}

/// Joins points closer than `near`, and drops faces that close up.
pub fn weld(m: &Mesh, near: f64) -> Mesh {
    let cell = |p: &[f64; 3]| p.map(|v| (v / near).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut to = Vec::with_capacity(m.positions.len());
    for (i, p) in m.positions.iter().enumerate() {
        let c = cell(p);
        let mut found = u32::MAX;
        for k in 0..27 {
            let d = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let c = [0, 1, 2].map(|a| c[a] + d[a]);
            for &j in grid.get(&c).into_iter().flatten() {
                if j < found && at(m, j).distance(DVec3::from_array(*p)) <= near {
                    found = j;
                }
            }
        }
        if found == u32::MAX {
            found = i as u32;
            grid.entry(c).or_default().push(found);
        }
        to.push(found);
    }
    let mut out = m.clone();
    for f in &mut out.faces {
        let has_uvs = f.uvs.len() == f.indices.len();
        let new: Vec<u32> = f.indices.iter().map(|&i| to[i as usize]).collect();
        let keep: Vec<usize> = (0..new.len())
            .filter(|&i| new[i] != new[(i + 1) % new.len()])
            .collect();
        f.indices = keep.iter().map(|&i| new[i]).collect();
        if has_uvs {
            f.uvs = keep.iter().map(|&i| f.uvs[i]).collect();
        }
    }
    out.faces.retain(|f| {
        let different: BTreeSet<_> = f.indices.iter().collect();
        f.indices.len() >= 3 && different.len() == f.indices.len()
    });
    compact(&mut out);
    out
}

/// `count` copies, each where `place` puts it.
pub fn repeat(m: &Mesh, count: u32, place: impl Fn(u32, DVec3) -> DVec3) -> Mesh {
    let mut out = m.clone();
    for c in 1..count {
        let n = out.positions.len() as u32;
        let points = m.positions.iter().map(|p| DVec3::from_array(*p));
        out.positions.extend(points.map(|p| place(c, p).to_array()));
        out.colors.extend(&m.colors);
        out.faces.extend(m.faces.iter().map(|f| Face {
            indices: f.indices.iter().map(|i| i + n).collect(),
            ..f.clone()
        }));
    }
    out
}

/// Evens out bumps in `rounds`, keeping the size. Borders only move along themselves.
pub fn smooth(m: &Mesh, rounds: u32) -> Mesh {
    let mut around: Vec<Vec<u32>> = vec![Vec::new(); m.positions.len()];
    let mut border: Vec<Vec<u32>> = around.clone();
    for ((a, b), faces) in edge_faces(m) {
        for (a, b) in [(a, b), (b, a)] {
            around[a as usize].push(b);
            if faces.len() != 2 {
                border[a as usize].push(b);
            }
        }
    }
    for (a, b) in around.iter_mut().zip(border) {
        if !b.is_empty() {
            *a = b;
        }
    }
    let mut out = m.clone();
    for i in 0..rounds * 2 {
        let by = if i % 2 == 0 { 0.5 } else { -0.52 };
        let old: Vec<DVec3> = out
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect();
        for (i, near) in around.iter().enumerate() {
            if !near.is_empty() {
                let mean = near.iter().map(|&j| old[j as usize]).sum::<DVec3>() / near.len() as f64;
                out.positions[i] = old[i].lerp(mean, by).to_array();
            }
        }
    }
    out
}

/// Sum of squared distances to planes, weighted.
#[derive(Clone, Copy)]
struct Quadric {
    a: DMat3,
    b: DVec3,
    c: f64,
}

impl Quadric {
    const ZERO: Quadric = Quadric {
        a: DMat3::ZERO,
        b: DVec3::ZERO,
        c: 0.0,
    };

    fn plane(n: DVec3, p: DVec3, w: f64) -> Quadric {
        let d = -n.dot(p);
        Quadric {
            a: DMat3::from_cols(n * n.x, n * n.y, n * n.z) * w,
            b: n * (d * w),
            c: d * d * w,
        }
    }

    fn add(&mut self, o: &Quadric) {
        self.a += o.a;
        self.b += o.b;
        self.c += o.c;
    }

    fn at(&self, p: DVec3) -> f64 {
        (p.dot(self.a * p) + 2.0 * self.b.dot(p) + self.c).max(0.0)
    }

    /// Where it is least, not far from `p`.
    fn best(&self, p: DVec3) -> DVec3 {
        let little = (self.a.x_axis.x + self.a.y_axis.y + self.a.z_axis.z) * 1e-6;
        if little <= 0.0 {
            return p;
        }
        let a = self.a + DMat3::from_diagonal(DVec3::splat(little));
        a.inverse() * (p * little - self.b)
    }
}

/// An edge to close: what it costs, its ends, and how often each had moved by then.
type Plan = (u64, u32, u32, u32, u32);

/// Fewer triangles, `target` or as near as can be, where they are missed least. Borders,
/// tags and texture seams stay in place as far as possible.
pub fn decimate(m: &Mesh, target: usize) -> Mesh {
    let mut m = triangulated(m);
    m.faces.retain(|f| {
        f.indices[0] != f.indices[1] && f.indices[1] != f.indices[2] && f.indices[2] != f.indices[0]
    });
    let nv = m.positions.len();
    let mut quadrics = vec![Quadric::ZERO; nv];
    let mut faces_at: Vec<Vec<u32>> = vec![Vec::new(); nv];
    let cross = |m: &Mesh, f: &[u32]| (at(m, f[1]) - at(m, f[0])).cross(at(m, f[2]) - at(m, f[0]));
    for (fi, f) in m.faces.iter().enumerate() {
        let c = cross(&m, &f.indices);
        let q = Quadric::plane(
            c.normalize_or_zero(),
            at(&m, f.indices[0]),
            c.length() / 6.0,
        );
        for &i in &f.indices {
            quadrics[i as usize].add(&q);
            faces_at[i as usize].push(fi as u32);
        }
    }
    let edges = edge_faces(&m);
    for (&(a, b), fs) in &edges {
        let uv = |f: u32, v: u32| {
            let f = &m.faces[f as usize];
            let i = f.indices.iter().position(|&i| i == v).unwrap_or(0);
            f.uvs.get(i).copied().unwrap_or_default()
        };
        let kept = match fs[..] {
            [f, g] => {
                m.faces[f as usize].tag != m.faces[g as usize].tag
                    || uv(f, a) != uv(g, a)
                    || uv(f, b) != uv(g, b)
            }
            _ => true,
        };
        if kept {
            let d = at(&m, b) - at(&m, a);
            for &f in fs {
                let n = d.cross(m.face_normal(f as usize)).normalize_or_zero();
                let w = if fs.len() == 2 { 1.0 } else { 10.0 };
                let q = Quadric::plane(n, at(&m, a), d.length_squared() * w);
                quadrics[a as usize].add(&q);
                quadrics[b as usize].add(&q);
            }
        }
    }
    // Total order by cost, then by points: the same result on every machine.
    let mut age = vec![0u32; nv];
    let mut heap: BinaryHeap<Reverse<Plan>> = BinaryHeap::new();
    let plan = |m: &Mesh, q: &[Quadric], a: u32, b: u32| -> (f64, DVec3) {
        let mut sum = q[a as usize];
        sum.add(&q[b as usize]);
        let (pa, pb) = (at(m, a), at(m, b));
        let mid = (pa + pb) * 0.5;
        let best = sum.best(mid);
        let far = (pb - pa).length();
        let mut options = vec![mid, pa, pb];
        if (best - mid).length() <= far * 2.0 {
            options.push(best);
        }
        let mut found = (f64::INFINITY, mid);
        for p in options {
            // Short edges first where nothing else tells them apart.
            let cost = sum.at(p) + far * far * far * far * 1e-9;
            if cost < found.0 {
                found = (cost, p);
            }
        }
        found
    };
    for &(a, b) in edges.keys() {
        let (cost, _) = plan(&m, &quadrics, a, b);
        heap.push(Reverse((cost.to_bits(), a, b, 0, 0)));
    }
    let mut alive = vec![true; m.faces.len()];
    let mut left = m.faces.len();
    let neighbours = |m: &Mesh, faces: &[u32], v: u32| -> BTreeSet<u32> {
        let all = faces
            .iter()
            .flat_map(|&f| m.faces[f as usize].indices.iter());
        all.copied().filter(|&i| i != v).collect()
    };
    while left > target {
        let Some(Reverse((_, a, b, ga, gb))) = heap.pop() else {
            break;
        };
        if age[a as usize] != ga || age[b as usize] != gb {
            continue;
        }
        let (_, p) = plan(&m, &quadrics, a, b);
        let has = |m: &Mesh, f: u32, v: u32| m.faces[f as usize].indices.contains(&v);
        let shared: Vec<u32> = faces_at[a as usize]
            .iter()
            .copied()
            .filter(|&f| has(&m, f, b))
            .collect();
        // Anything else in common would pinch the surface together.
        let (na, nb) = (
            neighbours(&m, &faces_at[a as usize], a),
            neighbours(&m, &faces_at[b as usize], b),
        );
        if shared.is_empty()
            || na.intersection(&nb).count() != shared.len()
            || na.len() + nb.len() < 7
        {
            continue;
        }
        let flips = [(a, b), (b, a)].iter().any(|&(v, w)| {
            faces_at[v as usize].iter().any(|&f| {
                if has(&m, f, w) {
                    return false;
                }
                let ids = &m.faces[f as usize].indices;
                let before = cross(&m, ids);
                let q = [0, 1, 2].map(|i| if ids[i] == v { p } else { at(&m, ids[i]) });
                let after = (q[1] - q[0]).cross(q[2] - q[0]);
                let longest = (q[1] - q[0])
                    .length_squared()
                    .max((q[2] - q[0]).length_squared())
                    .max((q[2] - q[1]).length_squared());
                before.dot(after) < 0.2 * before.length() * after.length()
                    || after.length() < longest * 1e-3
            })
        });
        if flips {
            continue;
        }
        let d = at(&m, b) - at(&m, a);
        let t = ((p - at(&m, a)).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0);
        // Texture positions slide along the edge with the point.
        let mut slides: Vec<([f32; 2], [f32; 2], [f32; 2])> = Vec::new();
        for &f in &shared {
            let f = &m.faces[f as usize];
            if f.uvs.len() == 3 {
                let of = |v: u32| f.uvs[f.indices.iter().position(|&i| i == v).unwrap_or(0)];
                let (ua, ub) = (of(a), of(b));
                slides.push((ua, ub, mix_uv(ua, ub, t)));
            }
        }
        for v in [a, b] {
            for &f in &faces_at[v as usize] {
                let f = &mut m.faces[f as usize];
                for i in 0..3 {
                    if f.indices[i] == v && f.uvs.len() == 3 {
                        let old = f.uvs[i];
                        let hit = slides
                            .iter()
                            .find(|s| (if v == a { s.0 } else { s.1 }) == old);
                        if let Some(s) = hit {
                            f.uvs[i] = s.2;
                        }
                    }
                }
            }
        }
        if !m.colors.is_empty() {
            let (ca, cb) = (m.colors[a as usize], m.colors[b as usize]);
            m.colors[a as usize] = [0, 1, 2].map(|i| ca[i] + (cb[i] - ca[i]) * t as f32);
        }
        m.positions[a as usize] = p.to_array();
        let other = quadrics[b as usize];
        quadrics[a as usize].add(&other);
        for &f in &shared {
            alive[f as usize] = false;
            left -= 1;
            for v in m.faces[f as usize].indices.clone() {
                faces_at[v as usize].retain(|&g| g != f);
            }
        }
        for f in std::mem::take(&mut faces_at[b as usize]) {
            for i in &mut m.faces[f as usize].indices {
                if *i == b {
                    *i = a;
                }
            }
            faces_at[a as usize].push(f);
        }
        age[a as usize] += 1;
        age[b as usize] = u32::MAX;
        for v in neighbours(&m, &faces_at[a as usize], a) {
            let (x, y) = (a.min(v), a.max(v));
            let (cost, _) = plan(&m, &quadrics, x, y);
            heap.push(Reverse((
                cost.to_bits(),
                x,
                y,
                age[x as usize],
                age[y as usize],
            )));
        }
    }
    let mut keep = alive.iter();
    m.faces.retain(|_| *keep.next().unwrap_or(&false));
    compact(&mut m);
    m
}

/// The point of a triangle nearest to `p`.
pub fn nearest(p: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let k = 1.0 / (va + vb + vc);
    a + ab * (vb * k) + ac * (vc * k)
}

fn corners(m: &Mesh) -> Vec<[DVec3; 3]> {
    let m = triangulated(m);
    let of = |f: &Face| [0, 1, 2].map(|i| at(&m, f.indices[i]));
    m.faces.iter().map(of).collect()
}

/// A new skin of even squares round a closed mesh, `detail` of them along its longest side.
/// Parts that overlap become one. `None`: too coarse for its thin parts.
pub fn remesh(m: &Mesh, detail: u32) -> Option<Mesh> {
    let b = m.local_bounds();
    let tris = corners(m);
    let mut cell = size(&b) / detail as f64;
    for _ in 0..5 {
        let lo = b.min - cell * 2.5;
        let n = ((b.max + cell * 2.5 - lo) / cell).ceil() + 1.0;
        let n = n.to_array().map(|v| v as usize);
        let values = distances(&tris, lo, cell, n);
        let (points, quads) = crate::sculpt::surface(lo, cell, n, values);
        let out = Mesh {
            positions: points.iter().map(|p| p.to_array()).collect(),
            faces: quads
                .iter()
                .map(|q| Face {
                    indices: q.to_vec(),
                    uvs: Vec::new(),
                    tag: None,
                })
                .collect(),
            colors: Vec::new(),
            smooth_deg: None,
        };
        if out.topology().closed_manifold {
            return Some(out);
        }
        cell *= 0.96;
    }
    None
}

/// Distance to the surface near it, below zero inside.
fn distances(tris: &[[DVec3; 3]], lo: DVec3, cell: f64, n: [usize; 3]) -> Vec<f64> {
    let band = cell * 2.0;
    let mut out = vec![band; n[0] * n[1] * n[2]];
    // A little off the grid, so that no ray meets an edge.
    let shift = [cell * 1.234_567e-5, cell * 2.345_678e-5];
    let mut hits: HashMap<usize, Vec<(f64, i32)>> = HashMap::new();
    for t in tris {
        let (min, max) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        let first = ((min - band - lo) / cell).ceil().max(DVec3::ZERO);
        let last = ((max + band - lo) / cell).floor();
        let (f, l) = (first.to_array(), last.to_array());
        let range = |a: usize| f[a] as usize..=(l[a] as usize).min(n[a] - 1);
        let side =
            |a: DVec3, b: DVec3, y: f64, z: f64| (b.y - a.y) * (z - a.z) - (b.z - a.z) * (y - a.y);
        for k in range(2) {
            for j in range(1) {
                let row = (k * n[1] + j) * n[0];
                let (y, z) = (lo.y + j as f64 * cell, lo.z + k as f64 * cell);
                for i in range(0) {
                    let p = DVec3::new(lo.x + i as f64 * cell, y, z);
                    let d = nearest(p, *t).distance(p);
                    let o = &mut out[row + i];
                    *o = o.min(d);
                }
                let (y, z) = (y + shift[0], z + shift[1]);
                let w = [
                    side(t[1], t[2], y, z),
                    side(t[2], t[0], y, z),
                    side(t[0], t[1], y, z),
                ];
                let all = w[0] + w[1] + w[2];
                let inside = w.iter().all(|v| *v > 0.0) || w.iter().all(|v| *v < 0.0);
                if inside {
                    let x = (t[0].x * w[0] + t[1].x * w[1] + t[2].x * w[2]) / all;
                    // Coming from -x: into the solid where the surface faces -x.
                    let into = if all > 0.0 { -1 } else { 1 };
                    hits.entry(row).or_default().push((x, into));
                }
            }
        }
    }
    for (row, mut h) in hits {
        h.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (mut deep, mut next) = (0, 0);
        for i in 0..n[0] {
            let x = lo.x + i as f64 * cell;
            while next < h.len() && h[next].0 <= x {
                deep += h[next].1;
                next += 1;
            }
            if deep > 0 {
                let o = &mut out[row + i];
                *o = -o.max(cell * 1e-9);
            }
        }
    }
    out
}

/// One closed skin round everything there is, open sheets and overlapping parts included, with
/// `detail` cells along the longest side. What cannot be reached from outside is filled. It lies
/// about half a cell outside of the surfaces, so that sheets become thin walls.
pub fn envelope(m: &Mesh, detail: u32) -> Option<Mesh> {
    let b = m.local_bounds();
    let tris = corners(m);
    if tris.is_empty() || size(&b) <= 0.0 {
        return None;
    }
    let cell = size(&b) / f64::from(detail);
    // More than a cell, so that no step of the grid goes through a sheet to its other side.
    let half = 1.02 * cell;
    let lo = b.min - cell * 3.5;
    let n = ((b.max + cell * 3.5 - lo) / cell).ceil() + 1.0;
    let n = n.to_array().map(|v| v as usize);
    let mut values = near_field(&tris, lo, cell, n, cell * 2.2);
    values.iter_mut().for_each(|v| *v -= half);

    // From a corner into all that is free; the rest is solid.
    let step = [1, n[0], n[0] * n[1]];
    let mut free = vec![false; values.len()];
    let mut open = vec![0usize];
    free[0] = true;
    while let Some(i) = open.pop() {
        let at = [i % n[0], i / n[0] % n[1], i / step[2]];
        for a in 0..3 {
            let sides = [
                (at[a] > 0).then(|| i.wrapping_sub(step[a])),
                (at[a] + 1 < n[a]).then(|| i + step[a]),
            ];
            for j in sides.into_iter().flatten() {
                if !free[j] && values[j] > 0.0 {
                    free[j] = true;
                    open.push(j);
                }
            }
        }
    }
    for (v, f) in values.iter_mut().zip(&free) {
        if !f {
            *v = -v.abs().max(cell * 1e-3);
        }
    }
    drop(free);

    // Where solid cells meet only along an edge or at a corner the skin would touch itself:
    // one more is filled, until there is no such place.
    let mut fill: Vec<usize> = (0..values.len()).collect();
    while !fill.is_empty() {
        let mut next = Vec::new();
        for i in fill {
            let at = [i % n[0], i / n[0] % n[1], i / step[2]];
            if (0..3).any(|a| at[a] + 1 >= n[a]) {
                continue;
            }
            let of = |c: usize| {
                i + (0..3)
                    .map(|a| if c >> a & 1 == 1 { step[a] } else { 0 })
                    .sum::<usize>()
            };
            let solid = |values: &[f64], c: usize| values[of(c)] < 0.0;
            let first = solid(&values, 0);
            if (1..8).all(|c| solid(&values, c) == first) {
                continue;
            }
            let mut found = None;
            for (a, b) in [(1, 2), (1, 4), (2, 4)] {
                for side in [0, 7 - a - b] {
                    let c = [side, side + a, side + b, side + a + b].map(|c| solid(&values, c));
                    if c[0] == c[3] && c[1] == c[2] && c[0] != c[1] {
                        found = Some(if c[0] { side + a } else { side });
                    }
                }
            }
            for c in 0..4 {
                let count = (0..8).filter(|c| solid(&values, *c)).count();
                let two = solid(&values, c) && solid(&values, 7 - c) && count == 2;
                let six = !solid(&values, c) && !solid(&values, 7 - c) && count == 6;
                if two {
                    found = found.or(Some(c ^ 1));
                } else if six {
                    found = found.or(Some(c));
                }
            }
            if let Some(c) = found {
                let j = of(c);
                values[j] = -cell * 0.05;
                // Everything round it is looked at again.
                for d in 0..8usize {
                    let back = (0..3).map(|a| if d >> a & 1 == 1 { step[a] } else { 0 });
                    next.push(j.saturating_sub(back.sum::<usize>()));
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        fill = next;
    }
    let (mut points, quads) = crate::sculpt::surface(lo, cell, n, values);
    // Half of what it stands off is taken back.
    let mut up = vec![DVec3::ZERO; points.len()];
    for q in &quads {
        let p = q.map(|i| points[i as usize]);
        let n = (p[2] - p[0]).cross(p[3] - p[1]);
        q.iter().for_each(|i| up[*i as usize] += n);
    }
    for (p, n) in points.iter_mut().zip(up) {
        *p -= n.normalize_or_zero() * (half * 0.5);
    }
    Some(Mesh {
        positions: points.iter().map(|p| p.to_array()).collect(),
        faces: quads
            .iter()
            .map(|q| Face {
                indices: q.to_vec(),
                uvs: Vec::new(),
                tag: None,
            })
            .collect(),
        colors: Vec::new(),
        smooth_deg: None,
    })
}

/// Distance to the nearest triangle on a grid, at most `band`.
fn near_field(tris: &[[DVec3; 3]], lo: DVec3, cell: f64, n: [usize; 3], band: f64) -> Vec<f64> {
    let mut out = vec![band; n[0] * n[1] * n[2]];
    for t in tris {
        let (min, max) = (t[0].min(t[1]).min(t[2]), t[0].max(t[1]).max(t[2]));
        let first = ((min - band - lo) / cell)
            .ceil()
            .max(DVec3::ZERO)
            .to_array();
        let last = ((max + band - lo) / cell).floor().to_array();
        let up = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
        for k in first[2] as usize..=(last[2] as usize).min(n[2] - 1) {
            for j in first[1] as usize..=(last[1] as usize).min(n[1] - 1) {
                let row = (k * n[1] + j) * n[0];
                let p = lo + DVec3::new(0.0, j as f64, k as f64) * cell;
                // Only as far along the row as its plane is near.
                let (off, tilt) = ((p - t[0]).dot(up), up.x * cell);
                let (mut a, mut b) = (first[0], last[0].min((n[0] - 1) as f64));
                if tilt.abs() > 1e-9 * cell {
                    let (u, v) = ((-band - off) / tilt, (band - off) / tilt);
                    a = a.max(u.min(v).floor());
                    b = b.min(u.max(v).ceil());
                } else if off.abs() > band {
                    continue;
                }
                if a > b {
                    continue;
                }
                for i in a as usize..=b as usize {
                    let p = p + DVec3::X * (i as f64 * cell);
                    let d = nearest(p, *t).distance(p);
                    let o = &mut out[row + i];
                    *o = o.min(d);
                }
            }
        }
    }
    out
}

/// Puts points onto the nearest spot of another surface, `off` in front of it. Only those
/// within `reach`.
pub fn wrap(m: &Mesh, onto: &Mesh, off: f64, reach: f64) -> Mesh {
    let skin = Skin::new(onto);
    let mut out = m.clone();
    for q in &mut out.positions {
        if let Some((s, normal)) = skin.nearest(DVec3::from_array(*q), reach) {
            *q = (s + normal * off).to_array();
        }
    }
    out
}

/// A triangle's corners, and which points of the mesh they are.
type Patch = ([DVec3; 3], [u32; 3]);

/// Points of a mesh and how much of each.
pub type Mix = ([u32; 3], [f64; 3]);

/// A surface to look for the nearest spot of.
pub struct Skin {
    tris: Vec<Patch>,
    tree: Vec<Branch>,
}

impl Skin {
    pub fn new(m: &Mesh) -> Skin {
        let (mut tris, mut tree) = (Vec::new(), Vec::new());
        for f in &triangulated(m).faces {
            let of = [f.indices[0], f.indices[1], f.indices[2]];
            tris.push((of.map(|i| at(m, i)), of));
        }
        let n = tris.len();
        grow(&mut tris, 0, n, &mut tree);
        Skin { tris, tree }
    }

    /// Lines instead of a surface.
    pub fn of_lines(lines: &[[DVec3; 2]]) -> Skin {
        let mut tris: Vec<Patch> = lines.iter().map(|[a, b]| ([*a, *b, *b], [0; 3])).collect();
        let (n, mut tree) = (tris.len(), Vec::new());
        grow(&mut tris, 0, n, &mut tree);
        Skin { tris, tree }
    }

    /// The nearest spot that looks the way `normal` does, or the nearest at all, and its way.
    pub fn facing(&self, p: DVec3, normal: DVec3) -> Option<(DVec3, DVec3)> {
        let whole = f64::INFINITY;
        let found = self.find(p, whole, Some(normal));
        found
            .or_else(|| self.find(p, whole, None))
            .map(|f| (f.0, f.1))
    }

    /// The nearest spot within `reach`, and where the surface looks there.
    pub fn nearest(&self, p: DVec3, reach: f64) -> Option<(DVec3, DVec3)> {
        self.find(p, reach, None).map(|f| (f.0, f.1))
    }

    /// What the nearest spot is made of. One that looks the same way goes first.
    pub fn mix(&self, p: DVec3, normal: DVec3) -> Option<Mix> {
        let whole = f64::INFINITY;
        let facing = self.find(p, whole, Some(normal));
        let (s, _, i) = facing.or_else(|| self.find(p, whole, None))?;
        let ([a, b, c], of) = self.tris[i];
        let (u, v, w) = (b - a, c - a, s - a);
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let (wu, wv) = (w.dot(u), w.dot(v));
        let d = uu * vv - uv * uv;
        if d <= 0.0 {
            return Some((of, [1.0, 0.0, 0.0]));
        }
        let y = ((vv * wu - uv * wv) / d).clamp(0.0, 1.0);
        let z = ((uu * wv - uv * wu) / d).clamp(0.0, 1.0 - y);
        Some((of, [1.0 - y - z, y, z]))
    }

    fn find(&self, p: DVec3, reach: f64, way: Option<DVec3>) -> Option<(DVec3, DVec3, usize)> {
        let mut found = (reach * reach, None);
        let mut open = Vec::new();
        if !self.tree.is_empty() {
            open.push(0usize);
        }
        while let Some(i) = open.pop() {
            let b = &self.tree[i];
            if (p.clamp(b.min, b.max) - p).length_squared() > found.0 {
                continue;
            }
            match b.next {
                Some([l, r]) => open.extend([r, l]),
                None => {
                    for (i, (t, _)) in self.tris[b.from..b.to].iter().enumerate() {
                        let s = nearest(p, *t);
                        let d = (s - p).length_squared();
                        if d <= found.0 {
                            let normal = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                            if way.is_none_or(|w| w.dot(normal) > -0.1) {
                                found = (d, Some((s, normal, b.from + i)));
                            }
                        }
                    }
                }
            }
        }
        found.1
    }
}

/// Where a mix of these points lies.
pub fn blend(points: &[[f64; 3]], mix: &Option<Mix>) -> [f64; 3] {
    let Some((of, share)) = mix else {
        return [0.0; 3];
    };
    let one = |k: usize| DVec3::from_array(points[of[k] as usize]) * share[k];
    (one(0) + one(1) + one(2)).to_array()
}

/// What each point of `m` is made of on another surface: where it is nearest.
pub fn mixes(m: &Mesh, on: &Mesh) -> Vec<Option<Mix>> {
    let skin = Skin::new(on);
    let ways = normals(m);
    // Closed lips lie on each other: a little towards its own faces tells which one it is.
    let mut own = vec![(DVec3::ZERO, 0.0); m.positions.len()];
    for f in &m.faces {
        let mid = f.indices.iter().map(|&i| at(m, i)).sum::<DVec3>() / f.indices.len() as f64;
        for &i in &f.indices {
            own[i as usize].0 += mid;
            own[i as usize].1 += 1.0;
        }
    }
    crate::par::map(m.positions.len(), |i| {
        let p = at(m, i as u32);
        let (sum, n) = own[i];
        let q = if n > 0.0 { p.lerp(sum / n, 0.15) } else { p };
        skin.mix(q, ways[i])
    })
}

struct Branch {
    min: DVec3,
    max: DVec3,
    from: usize,
    to: usize,
    next: Option<[usize; 2]>,
}

fn grow(tris: &mut [Patch], from: usize, to: usize, tree: &mut Vec<Branch>) -> usize {
    let mut b = Aabb::EMPTY;
    for p in tris[from..to].iter().flat_map(|t| &t.0) {
        b.include(*p);
    }
    let me = tree.len();
    if from == to {
        return me;
    }
    tree.push(Branch {
        min: b.min,
        max: b.max,
        from,
        to,
        next: None,
    });
    if to - from > 6 {
        let d = b.max - b.min;
        let axis = (0..3).fold(0, |a, i| if d[i] > d[a] { i } else { a });
        let key = |(t, _): &Patch| t[0][axis] + t[1][axis] + t[2][axis];
        let mid = (to - from) / 2;
        tris[from..to].select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
        let l = grow(tris, from, from + mid, tree);
        let r = grow(tris, from + mid, to, tree);
        tree[me].next = Some([l, r]);
    }
    me
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn cube() -> Mesh {
        Mesh::cuboid([1.0; 3])
    }

    fn tagged(m: &Mesh, tag: &str) -> BTreeSet<usize> {
        let is = |i: &usize| m.faces[*i].tag.as_deref() == Some(tag);
        (0..m.faces.len()).filter(is).collect()
    }

    fn closed(m: &Mesh, volume: f64, off: f64) {
        let t = m.topology();
        assert!(t.closed_manifold, "{t:?}");
        let v = m.volume();
        assert!((v - volume).abs() <= off, "{v} is not {volume}");
    }

    #[test]
    fn an_envelope_closes_what_is_open() {
        // A sheet becomes a wall, a box without a lid a cup, a closed one is filled.
        let sheet = Mesh::plane([1.0, 1.0], 1);
        let e = envelope(&sheet, 50).unwrap();
        closed(&e, 0.0204 * 1.0204 * 1.0204, 0.003);
        let mut cup = cube();
        cup.faces.remove(0);
        let e = envelope(&cup, 40).unwrap();
        assert!(e.volume() < 0.25, "{}", e.volume());
        closed(&e, e.volume(), 0.0);
        let shell = shell(&cube(), 0.05, -1.0);
        closed(&envelope(&shell, 40).unwrap(), 1.0255f64.powi(3), 0.01);
        // Many needles that touch and cross at all angles.
        let mut many = Mesh::cuboid([0.01; 3]);
        for k in 0..60 {
            let a = f64::from(k);
            let mut one = Mesh::cuboid([0.004, 0.9, 0.004]);
            let turn = glam::DQuat::from_euler(glam::EulerRot::XYZ, a, a * 1.7, a * 0.3);
            for p in &mut one.positions {
                *p = (turn * DVec3::from_array(*p)).to_array();
            }
            let first = many.positions.len() as u32;
            many.positions.extend(one.positions);
            for mut f in one.faces {
                f.indices.iter_mut().for_each(|i| *i += first);
                many.faces.push(f);
            }
        }
        for detail in [30, 61, 90] {
            let e = envelope(&many, detail).unwrap();
            closed(&e, e.volume(), 0.0);
        }
    }

    #[test]
    fn a_mirror_joins_both_halves() {
        // Cut through the middle: the same box again. Beyond its left side: two of them.
        for positive in [true, false] {
            closed(&mirror(&cube(), 0, 0.0, positive), 1.0, 1e-9);
        }
        closed(&mirror(&cube(), 0, 0.25, false), 1.5, 1e-9);
        closed(&mirror(&cube(), 0, -0.5, true), 2.0, 1e-9);
        closed(&mirror(&cube(), 1, -2.0, true), 2.0, 1e-9);
        let m = mirror(&cube(), 0, -0.5, true);
        assert_eq!(m.positions.len(), 12);
        assert_eq!(tagged(&m, "left").len(), 1);
        assert_eq!(tagged(&m, "right").len(), 1);
        closed(
            &mirror(&Mesh::uv_sphere(1.0, 24, 12), 1, 0.1, false),
            4.4,
            0.4,
        );
    }

    #[test]
    fn a_bar_bends_into_a_ring() {
        let bar = Mesh::cuboid([10.0, 1.0, 1.0]);
        // Pappus: the middle line keeps its length.
        for deg in [90.0, 180.0, -270.0] {
            let m = deform(&bar, 0, (-5.0, 5.0), Deform::Bend(deg, 1, true));
            closed(&m, 10.0, 0.05);
        }
        let m = deform(&bar, 0, (-5.0, 5.0), Deform::Bend(180.0, 1, true));
        let b = m.local_bounds();
        let r = 10.0 / PI;
        assert!((b.max.y - (2.0 * r + 0.5)).abs() < 0.01, "{b:?}");
        assert!((b.max.x - (-5.0 + r + 0.5)).abs() < 0.02, "{b:?}");
        // Only half of it: the rest stays straight and points up.
        let m = deform(&bar, 0, (-5.0, 0.0), Deform::Bend(90.0, 1, true));
        let r = 5.0 / (PI / 2.0);
        assert!((m.local_bounds().max.y - (r + 5.0)).abs() < 1e-6);
        closed(&m, 10.0, 0.05);
    }

    #[test]
    fn a_cage_takes_its_mesh_along() {
        let m = Mesh::cuboid([2.0, 2.0, 2.0]);
        let mut cage = vec![DVec3::ZERO; 27];
        let same = lattice(&m, [3; 3], &cage);
        assert!(same.faces.len() > 6 * 100 && (same.volume() - 8.0).abs() < 1e-9);
        // The middle of the top up, which the mesh follows to the full there and not at all at
        // the other points of the cage.
        cage[1 + 3 * (2 + 3)] = DVec3::new(0.0, 0.5, 0.0);
        let out = lattice(&m, [3; 3], &cage);
        let top = |x: f64, z: f64| {
            let all = out
                .positions
                .iter()
                .filter(|p| (p[0] - x).hypot(p[2] - z) < 1e-9);
            all.map(|p| p[1]).fold(f64::MIN, f64::max)
        };
        assert!((top(0.0, 0.0) - 1.5).abs() < 1e-9);
        assert!((top(1.0, 0.0) - 1.0).abs() < 1e-9 && (top(1.0, 1.0) - 1.0).abs() < 1e-9);
        assert!(top(0.5, 0.0) > 1.2 && top(0.5, 0.0) < 1.4);
        // All of a side alike: nothing but moved there, straight in between with two points.
        let cage: Vec<DVec3> = (0..8).map(|i| DVec3::X * f64::from(i / 2 % 2)).collect();
        let out = lattice(&m, [2; 3], &cage);
        assert!((out.volume() - 8.0).abs() < 1e-9);
        let b = out.local_bounds();
        assert!((b.max.x - 2.0).abs() < 1e-9 && (b.min.x + 1.0).abs() < 1e-9);
    }

    #[test]
    fn twist_and_taper() {
        let post = Mesh::cuboid([1.0, 4.0, 1.0]);
        let m = deform(&post, 1, (-2.0, 2.0), Deform::Twist(360.0));
        closed(&m, 4.0, 0.05);
        assert!(m.positions.len() > 200);
        let m = deform(&post, 1, (-2.0, 2.0), Deform::Taper(0.5));
        closed(&m, 4.0 * (1.0 + 0.5 + 0.25) / 3.0, 1e-9);
        // Already fine enough: no more points.
        let fine = Mesh::cylinder_rings(0.5, 4.0, 16, 40);
        let m = deform(&fine, 1, (-2.0, 2.0), Deform::Twist(90.0));
        assert_eq!(m.positions.len(), fine.positions.len());
    }

    #[test]
    fn walls_are_as_thick_as_asked() {
        closed(&shell(&cube(), 0.1, -1.0), 1.0 - 0.8f64.powi(3), 1e-4);
        closed(&shell(&cube(), 0.1, 1.0), 1.2f64.powi(3) - 1.0, 1e-4);
        let open = without(&cube(), &tagged(&cube(), "top"));
        closed(&shell(&open, 0.1, -1.0), 1.0 - 0.8 * 0.8 * 0.9, 1e-4);
        closed(&shell(&Mesh::plane([2.0, 1.0], 3), 0.05, 0.0), 0.1, 1e-6);
    }

    #[test]
    fn a_wire_frame_is_one_solid() {
        // Twelve bars of 0.1 by 0.1 round a cube whose faces are 0.05 in and out.
        let m = wire(&cube(), 0.1);
        closed(
            &m,
            1.1f64.powi(3) - 0.9f64.powi(3) - 6.0 * 0.9 * 0.9 * 0.1,
            0.01,
        );
        assert!(
            wire(&Mesh::plane([1.0, 1.0], 4), 0.02)
                .topology()
                .closed_manifold
        );
        assert!(
            wire(&Mesh::uv_sphere(1.0, 12, 8), 0.02)
                .topology()
                .closed_manifold
        );
    }

    #[test]
    fn faces_come_out_and_go_in() {
        let top = |m: &Mesh| tagged(m, "top");
        let c = cube();
        closed(
            &extrude_faces(&c, &top(&c), 0.0, 0.5, false).unwrap(),
            1.5,
            1e-6,
        );
        closed(
            &extrude_faces(&c, &top(&c), 0.1, -0.5, false).unwrap(),
            1.0 - 0.32,
            1e-4,
        );
        let m = extrude_faces(&c, &top(&c), 0.2, 0.0, false).unwrap();
        closed(&m, 1.0, 1e-9);
        assert_eq!(m.faces.len(), 10);
        assert!(extrude_faces(&c, &top(&c), 0.51, 0.1, false).is_err());
        // All six sides together grow it; each for itself makes a cross.
        let all: BTreeSet<usize> = (0..6).collect();
        closed(
            &extrude_faces(&c, &all, 0.1, 1.0, true).unwrap(),
            1.0 + 6.0 * 0.64,
            1e-6,
        );
        // A field of tiles.
        let p = shell(&Mesh::plane([1.0, 1.0], 4), 0.1, -1.0);
        let tops: BTreeSet<usize> = (0..16).collect();
        let m = extrude_faces(&p, &tops, 0.025, 0.1, true).unwrap();
        closed(&m, 0.1 + 16.0 * 0.2 * 0.2 * 0.1, 1e-6);
        let m = extrude_faces(&p, &tops, 0.1, 0.1, false).unwrap();
        closed(&m, 0.1 + 0.8 * 0.8 * 0.1, 1e-4);
    }

    #[test]
    fn fewer_triangles_keep_the_shape() {
        let ball = Mesh::uv_sphere(1.0, 64, 32);
        let m = decimate(&ball, 400);
        assert!((390..=400).contains(&m.faces.len()), "{}", m.faces.len());
        closed(&m, 4.0 / 3.0 * PI, 0.12);
        // Flat sides cost nothing.
        let mut fine =
            crate::subdivide::subdivide(&cube(), 4, &crate::select::all_edges(&cube())).unwrap();
        let m = decimate(&fine, 12);
        assert!(m.faces.len() <= 40, "{}", m.faces.len());
        closed(&m, 1.0, 1e-3);
        assert_eq!(decimate(&fine, 12), m);
        fine.faces.truncate(200);
        let m = decimate(&fine, 60);
        assert!(m.faces.len() <= 60);
        // A picture on a plane stays where it was.
        let m = decimate(&Mesh::plane([1.0, 1.0], 20), 20);
        for f in &m.faces {
            for (i, uv) in f.indices.iter().zip(&f.uvs) {
                let p = m.positions[*i as usize];
                assert!((p[0] + 0.5 - f64::from(uv[0])).abs() < 1e-4, "{p:?} {uv:?}");
            }
        }
    }

    #[test]
    fn a_new_skin_joins_what_overlaps() {
        closed(
            &remesh(&Mesh::uv_sphere(1.0, 32, 16), 40).unwrap(),
            4.1,
            0.1,
        );
        let two = repeat(&cube(), 2, |_, p| p + DVec3::new(0.5, 0.3, 0.2));
        closed(&remesh(&two, 60).unwrap(), 2.0 - 0.5 * 0.7 * 0.8, 0.05);
        let shell = shell(&cube(), 0.2, -1.0);
        closed(&remesh(&shell, 50).unwrap(), 1.0 - 0.6f64.powi(3), 0.04);
    }

    #[test]
    fn small_jobs() {
        let row = repeat(&cube(), 3, |i, p| p + DVec3::X * f64::from(i) * 2.0);
        assert!((row.volume() - 3.0).abs() < 1e-9);
        let split = Mesh {
            positions: cube()
                .faces
                .iter()
                .flat_map(|f| f.indices.iter().map(|&i| at(&cube(), i).to_array()))
                .collect(),
            faces: (0..6)
                .map(|i| Face {
                    indices: (i * 4..i * 4 + 4).collect(),
                    uvs: Vec::new(),
                    tag: None,
                })
                .collect(),
            colors: Vec::new(),
            smooth_deg: None,
        };
        assert!(!split.topology().closed_manifold);
        closed(&weld(&split, 1e-6), 1.0, 1e-9);
        let rough =
            crate::noise::displace(&Mesh::uv_sphere(1.0, 64, 32), 0.1, 0.1, 1, false, false, 1);
        let even = smooth(&rough, 20);
        let bumps = |m: &Mesh| {
            let r: Vec<f64> = m
                .positions
                .iter()
                .map(|p| DVec3::from_array(*p).length())
                .collect();
            let mean = r.iter().sum::<f64>() / r.len() as f64;
            (r.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / r.len() as f64).sqrt()
        };
        assert!(
            bumps(&even) < bumps(&rough) * 0.5,
            "{} {}",
            bumps(&even),
            bumps(&rough)
        );
        assert!((even.volume() / rough.volume() - 1.0).abs() < 0.03);
        let sheet = wrap(
            &Mesh::plane([1.0, 1.0], 8),
            &Mesh::uv_sphere(2.0, 96, 48),
            0.1,
            10.0,
        );
        for p in &sheet.positions {
            assert!((DVec3::from_array(*p).length() - 2.1).abs() < 0.01, "{p:?}");
        }
    }
}

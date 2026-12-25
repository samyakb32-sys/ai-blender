//! Edge bevel. Convex meshes are done here, as a sequence of half-space clips; all others
//! by [`bevel_solid`].
//!
//! For each selected edge between faces with outward normals `n1` and `n2`, the fillet
//! circle touches both faces at distance `width` from the edge. With `segments = k` the
//! profile is the k-sided chord polygon inscribed in that circle (k = 1 is a flat chamfer
//! through the two touch lines). Each chord is a plane; the result is the input solid
//! intersected with all those half-spaces. That is exact for convex solids and keeps
//! the mesh closed by construction: clipping a convex polyhedron by a plane yields a
//! convex polyhedron. Where several bevelled edges meet, their planes trim each other.

use crate::bevel_solid::bevel_solid;
use crate::select::{edge_faces, Edge};
use crate::{Face, Mesh, AUTO_SMOOTH_DEG};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub enum BevelError {
    /// The mesh is not a closed manifold.
    NotClosed,
    /// The bevel consumes a whole original face; the width must be smaller.
    TooWide {
        face: usize,
        tag: Option<String>,
        /// About the largest width that works, if any was found.
        fits: Option<f64>,
    },
    /// None of the edges is sharp: the faces beside them are shaded as one smooth surface.
    NoneSharp,
    /// Too many edges times segments for this method, which cuts every face with every plane.
    TooMany { cuts: usize },
    /// The clipped result was not a valid closed mesh (numerical degeneracy).
    Degenerate,
}

impl std::fmt::Display for BevelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BevelError::NotClosed => write!(f, "bevel needs a closed mesh"),
            BevelError::NoneSharp => write!(
                f,
                "none of the selected edges is sharp: their faces meet at less than {AUTO_SMOOTH_DEG} degrees"
            ),
            BevelError::TooWide { face, tag, fits } => {
                write!(f, "the bevel width removes face {face}")?;
                if let Some(t) = tag {
                    write!(f, " (tag '{t}')")?;
                }
                match fits {
                    Some(w) => write!(f, "; about {w:.3e} m is the most that fits here"),
                    None => write!(f, "; use a smaller width"),
                }
            }
            BevelError::TooMany { cuts } => write!(
                f,
                "edges times segments make {cuts} cuts, too many for this mesh; use fewer segments or edges (mesh.subdivide rounds a whole mesh)"
            ),
            BevelError::Degenerate => write!(f, "the bevel produced a degenerate mesh"),
        }
    }
}

/// Faces that meet at less than this (radians) are coplanar: `acos` is no better near 0.
const FLAT: f64 = 1e-6;

/// Most face-by-plane cuts (a few seconds).
const MAX_WORK: usize = 100_000_000;

#[derive(Clone)]
struct Poly {
    pts: Vec<DVec3>,
    uvs: Vec<[f32; 2]>,
    tag: Option<String>,
    origin: Option<usize>,
    /// The edge this strip replaces.
    strip: Option<Edge>,
}

/// Bevel `edges` of a closed `mesh`. New faces are tagged `bevel`. Where three round
/// bevels of equal radius meet, the corner becomes part of a sphere.
pub fn bevel(
    mesh: &Mesh,
    edges: &BTreeSet<Edge>,
    width: f64,
    segments: u32,
) -> Result<Mesh, BevelError> {
    if !mesh.topology().closed_manifold {
        return Err(BevelError::NotClosed);
    }
    if !is_convex(mesh) {
        return bevel_solid(mesh, edges, width, segments);
    }
    match clip_edges(mesh, edges, width, segments) {
        // A boolean leaves triangles, which run out of room before the flat face they are
        // part of does; and only the other method can tell how much would fit.
        Err(e @ (BevelError::TooWide { .. } | BevelError::Degenerate)) => {
            match bevel_solid(mesh, edges, width, segments) {
                Err(BevelError::NoneSharp) => Err(e),
                Ok(_) if has_shallow(mesh, edges) => Err(e),
                other => other,
            }
        }
        other => other,
    }
}

fn is_convex(mesh: &Mesh) -> bool {
    let b = mesh.local_bounds();
    let eps = 1e-9 * (b.max - b.min).length().max(f64::MIN_POSITIVE);
    let pos = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    mesh.faces.iter().enumerate().all(|(fi, f)| {
        let (n, p0) = (mesh.face_normal(fi), pos(f.indices[0]));
        let mut all = mesh.positions.iter();
        all.all(|q| n.dot(DVec3::from_array(*q) - p0) <= eps)
    })
}

/// Whether some of `edges` are edges for [`clip_edges`] but too shallow for [`bevel_solid`].
fn has_shallow(mesh: &Mesh, edges: &BTreeSet<Edge>) -> bool {
    let map = edge_faces(mesh);
    edges.iter().any(|e| {
        let Some([a, b]) = map.get(e).map(|f| &f[..]) else {
            return false;
        };
        let angle = mesh
            .face_normal(*a as usize)
            .angle_between(mesh.face_normal(*b as usize));
        (FLAT..AUTO_SMOOTH_DEG.to_radians()).contains(&angle)
    })
}

/// The convex case.
fn clip_edges(
    mesh: &Mesh,
    edges: &BTreeSet<Edge>,
    width: f64,
    segments: u32,
) -> Result<Mesh, BevelError> {
    let b = mesh.local_bounds();
    let diag = (b.max - b.min).length().max(f64::MIN_POSITIVE);
    let eps = 1e-9 * diag;
    let pos = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    let normals: Vec<DVec3> = (0..mesh.faces.len()).map(|i| mesh.face_normal(i)).collect();

    let k = segments.clamp(1, 64) as usize;
    let map = edge_faces(mesh);
    let mut planes: Vec<(DVec3, f64, Edge)> = Vec::new();
    let mut round: BTreeMap<u32, Vec<Rounded>> = BTreeMap::new();
    for e in edges {
        let Some(fs) = map.get(e) else { continue };
        if fs.len() != 2 {
            continue;
        }
        let (n1, n2) = (normals[fs[0] as usize], normals[fs[1] as usize]);
        let alpha = n1.angle_between(n2);
        if !(FLAT..std::f64::consts::PI - 1e-9).contains(&alpha) {
            continue; // coplanar faces: nothing to bevel
        }
        let (a, bpt) = (pos(e.0), pos(e.1));
        let dir = (bpt - a).normalize();
        // Into face 1, away from the edge: perpendicular to the edge, inside face 1's plane.
        let mut d1 = dir.cross(n1);
        if d1.dot(n2) > 0.0 {
            d1 = -d1;
        }
        let rho = width / (alpha * 0.5).tan();
        let center = a + d1 * width - n1 * rho;
        let arc = |t: f64| center + slerp(n1, n2, alpha, t) * rho;
        for j in 0..k {
            let m = slerp(n1, n2, alpha, (j as f64 + 0.5) / k as f64).normalize();
            planes.push((m, m.dot(arc(j as f64 / k as f64)), *e));
        }
        for (v, to_v) in [(e.0, -dir), (e.1, dir)] {
            round.entry(v).or_default().push(Rounded {
                edge: *e,
                to_v,
                rho,
                alpha,
            });
        }
    }

    // Every cut may add a face.
    let cuts = planes.len();
    if cuts.saturating_mul(mesh.faces.len() + cuts / 2) > MAX_WORK {
        return Err(BevelError::TooMany { cuts });
    }
    let mut polys: Vec<Poly> = mesh
        .faces
        .iter()
        .enumerate()
        .map(|(fi, f)| Poly {
            pts: f.indices.iter().map(|&i| pos(i)).collect(),
            uvs: (0..f.indices.len())
                .map(|c| f.uvs.get(c).copied().unwrap_or([0.0, 0.0]))
                .collect(),
            tag: f.tag.clone(),
            origin: Some(fi),
            strip: None,
        })
        .collect();
    for (m, d, e) in planes {
        polys = clip(polys, m, d, e, eps);
    }
    if k > 1 {
        for (v, edges) in &round {
            let around: Vec<DVec3> = (0..mesh.faces.len())
                .filter(|&fi| mesh.faces[fi].indices.contains(v))
                .map(|fi| normals[fi])
                .collect();
            if let (&[a, b, c], [_, _, _]) = (&around[..], &edges[..]) {
                round_corner(&mut polys, pos(*v), [a, b, c], edges, k, eps);
            }
        }
    }
    // Caps continue the texture of the original face they lean towards, so a pattern keeps
    // its size and direction over the bevel instead of starting afresh on every strip.
    let uv_maps: Vec<Option<UvMap>> = mesh.faces.iter().map(|f| UvMap::of(f, pos)).collect();
    for p in polys.iter_mut().filter(|p| p.origin.is_none()) {
        let m = area_vector(&p.pts).normalize_or_zero();
        let mut best = (f64::NEG_INFINITY, None);
        for (n, map) in normals.iter().zip(&uv_maps) {
            // The margin makes ties go to the first face, whatever the rounding.
            if n.dot(m) > best.0 + 1e-9 {
                best = (n.dot(m), map.as_ref());
            }
        }
        if let Some(map) = best.1 {
            p.uvs = p.pts.iter().map(|q| map.at(*q)).collect();
        }
    }

    for (fi, f) in mesh.faces.iter().enumerate() {
        let survives = polys
            .iter()
            .any(|p| p.origin == Some(fi) && polygon_area(&p.pts, normals[fi]) > eps * eps);
        if !survives {
            return Err(BevelError::TooWide {
                face: fi,
                tag: f.tag.clone(),
                fits: None,
            });
        }
    }
    let out = weld(&polys, eps);
    if !out.topology().closed_manifold {
        return Err(BevelError::Degenerate);
    }
    Ok(out)
}

fn slerp(a: DVec3, b: DVec3, angle: f64, t: f64) -> DVec3 {
    let s = angle.sin();
    a * (((1.0 - t) * angle).sin() / s) + b * ((t * angle).sin() / s)
}

/// Twice the area, along the normal.
fn area_vector(pts: &[DVec3]) -> DVec3 {
    (1..pts.len().saturating_sub(1))
        .map(|i| (pts[i] - pts[0]).cross(pts[i + 1] - pts[0]))
        .sum()
}

fn polygon_area(pts: &[DVec3], n: DVec3) -> f64 {
    0.5 * area_vector(pts).dot(n)
}

/// A face's UVs as a linear function of position, usable outside the face too.
pub(crate) struct UvMap {
    origin: DVec3,
    uv: [f64; 2],
    grad: [DVec3; 2],
}

impl UvMap {
    /// From the face's largest corner triangle; `None` without UVs.
    pub(crate) fn of(f: &Face, pos: impl Fn(u32) -> DVec3) -> Option<UvMap> {
        if f.uvs.len() != f.indices.len() {
            return None;
        }
        let p = |i: usize| pos(f.indices[i]);
        let i = (1..f.indices.len().saturating_sub(1)).max_by(|&a, &b| {
            let area = |i: usize| (p(i) - p(0)).cross(p(i + 1) - p(0)).length_squared();
            area(a).total_cmp(&area(b))
        })?;
        let (e1, e2) = (p(i) - p(0), p(i + 1) - p(0));
        let n = e1.cross(e2);
        let nn = n.length_squared();
        if nn <= 0.0 {
            return None;
        }
        // Dual basis: g1·e1 = 1, g1·e2 = 0 and the other way round.
        let (g1, g2) = (e2.cross(n) / nn, n.cross(e1) / nn);
        let uv = |i: usize, c: usize| f.uvs[i][c] as f64;
        Some(UvMap {
            origin: p(0),
            uv: [uv(0, 0), uv(0, 1)],
            grad: [0, 1].map(|c| g1 * (uv(i, c) - uv(0, c)) + g2 * (uv(i + 1, c) - uv(0, c))),
        })
    }

    pub(crate) fn at(&self, q: DVec3) -> [f32; 2] {
        [0, 1].map(|c| (self.uv[c] + self.grad[c].dot(q - self.origin)) as f32)
    }
}

/// One end of a bevelled edge: its direction towards the vertex, radius and turn.
struct Rounded {
    edge: Edge,
    to_v: DVec3,
    rho: f64,
    alpha: f64,
}

/// Replace the creased corner where three strips run into each other by a patch of the
/// sphere that touches all three faces: each strip ends level with the sphere's centre.
/// Needs one radius for all three edges; otherwise the creases stay.
fn round_corner(
    polys: &mut Vec<Poly>,
    v: DVec3,
    mut n: [DVec3; 3],
    edges: &[Rounded],
    k: usize,
    eps: f64,
) {
    let (rho, alpha) = (edges[0].rho, edges[0].alpha);
    let det = n[0].cross(n[1]).dot(n[2]);
    if det.abs() < 1e-6 || edges.iter().any(|e| (e.rho - rho).abs() > 1e-6 * rho) {
        return;
    }
    if det < 0.0 {
        n.swap(1, 2);
    }
    // The point `rho` inside all three planes: v - rho * x with n·x = 1 for each n.
    let x = (n[1].cross(n[2]) + n[2].cross(n[0]) + n[0].cross(n[1])) / det.abs();
    let c = v - x * rho;
    for e in edges {
        for p in polys.iter_mut().filter(|p| p.strip == Some(e.edge)) {
            let s: Vec<f64> = p.pts.iter().map(|q| e.to_v.dot(*q - c)).collect();
            if s.iter().any(|&t| t > eps) {
                *p = keep_below(p, &s, eps, &mut Vec::new());
            }
        }
    }
    polys.retain(|p| p.pts.len() >= 3);
    // Triangular grid; along each side it falls on the same points as the strip's arc.
    let at = |i: usize, j: usize| {
        let w = |t: usize| (t as f64 / k as f64 * alpha).sin();
        c + (n[0] * w(k - i - j) + n[1] * w(i) + n[2] * w(j)).normalize() * rho
    };
    let mut tri = |a: DVec3, b: DVec3, c: DVec3| {
        polys.push(Poly {
            pts: vec![a, b, c],
            uvs: vec![[0.0; 2]; 3],
            tag: Some("bevel".into()),
            origin: None,
            strip: None,
        });
    };
    for i in 0..k {
        for j in 0..k - i {
            tri(at(i, j), at(i + 1, j), at(i, j + 1));
            if i + j + 1 < k {
                tri(at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            }
        }
    }
}

/// Keep the part of every polygon with `m·x <= d` and close the cut with a cap.
fn clip(polys: Vec<Poly>, m: DVec3, d: f64, edge: Edge, eps: f64) -> Vec<Poly> {
    let mut out = Vec::with_capacity(polys.len() + 1);
    let mut section: Vec<DVec3> = Vec::new();
    let mut cut = false;
    for p in polys {
        let s: Vec<f64> = p.pts.iter().map(|q| m.dot(*q) - d).collect();
        if s.iter().all(|&v| v <= eps) {
            section.extend(
                p.pts
                    .iter()
                    .zip(&s)
                    .filter(|(_, v)| v.abs() <= eps)
                    .map(|(q, _)| *q),
            );
            out.push(p);
            continue;
        }
        cut = true;
        let q = keep_below(&p, &s, eps, &mut section);
        if q.pts.len() >= 3 {
            out.push(q);
        }
    }
    if cut {
        if let Some(mut cap) = cap(&section, m, eps) {
            cap.strip = Some(edge);
            out.push(cap);
        }
    }
    out
}

/// The part of `p` where the corner distances `s` are at most 0; points on the cut are
/// added to `section`.
fn keep_below(p: &Poly, s: &[f64], eps: f64, section: &mut Vec<DVec3>) -> Poly {
    let n = p.pts.len();
    let mut q = Poly {
        pts: Vec::new(),
        uvs: Vec::new(),
        ..p.clone()
    };
    for i in 0..n {
        let j = (i + 1) % n;
        if s[i] <= eps {
            q.pts.push(p.pts[i]);
            q.uvs.push(p.uvs[i]);
            if s[i].abs() <= eps {
                section.push(p.pts[i]);
            }
        }
        if (s[i] > eps && s[j] < -eps) || (s[i] < -eps && s[j] > eps) {
            let (x, uv) = crossing((p.pts[i], p.uvs[i], s[i]), (p.pts[j], p.uvs[j], s[j]));
            q.pts.push(x);
            q.uvs.push(uv);
            section.push(x);
        }
    }
    q
}

/// Edge/plane intersection computed in a canonical endpoint order, so both faces that
/// share the edge get bit-identical points.
fn crossing(a: (DVec3, [f32; 2], f64), b: (DVec3, [f32; 2], f64)) -> (DVec3, [f32; 2]) {
    let (a, b) = if a.0.to_array() <= b.0.to_array() {
        (a, b)
    } else {
        (b, a)
    };
    let t = a.2 / (a.2 - b.2);
    let x = a.0 + (b.0 - a.0) * t;
    let tf = t as f32;
    (
        x,
        [
            a.1[0] + (b.1[0] - a.1[0]) * tf,
            a.1[1] + (b.1[1] - a.1[1]) * tf,
        ],
    )
}

fn cap(points: &[DVec3], m: DVec3, eps: f64) -> Option<Poly> {
    let mut uniq: Vec<DVec3> = Vec::new();
    for p in points {
        if !uniq.iter().any(|q| q.distance(*p) <= eps) {
            uniq.push(*p);
        }
    }
    if uniq.len() < 3 {
        return None;
    }
    let c = uniq.iter().copied().sum::<DVec3>() / uniq.len() as f64;
    let u = m.any_orthonormal_vector();
    let v = m.cross(u);
    uniq.sort_by(|a, b| {
        let (pa, pb) = (*a - c, *b - c);
        pa.dot(v)
            .atan2(pa.dot(u))
            .total_cmp(&pb.dot(v).atan2(pb.dot(u)))
    });
    // Drop collinear points so the cap is strictly convex.
    let mut hull: Vec<DVec3> = Vec::new();
    for p in uniq {
        while hull.len() >= 2 {
            let (a, b) = (hull[hull.len() - 2], hull[hull.len() - 1]);
            if (b - a).cross(p - b).dot(m) <= eps * eps {
                hull.pop();
            } else {
                break;
            }
        }
        hull.push(p);
    }
    while hull.len() >= 3 {
        let (a, b, p) = (hull[hull.len() - 2], hull[hull.len() - 1], hull[0]);
        if (b - a).cross(p - b).dot(m) <= eps * eps {
            hull.pop();
        } else {
            break;
        }
    }
    if hull.len() < 3 {
        return None;
    }
    let uvs = hull
        .iter()
        .map(|p| [p.dot(u) as f32, p.dot(v) as f32])
        .collect();
    Some(Poly {
        pts: hull,
        uvs,
        tag: Some("bevel".into()),
        origin: None,
        strip: None,
    })
}

/// Build an indexed mesh, merging points closer than `eps`.
fn weld(polys: &[Poly], eps: f64) -> Mesh {
    let cell = eps * 4.0;
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut index_of = |p: DVec3, positions: &mut Vec<[f64; 3]>| -> u32 {
        let c = (p / cell).floor();
        let base = [c.x as i64, c.y as i64, c.z as i64];
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&[base[0] + dx, base[1] + dy, base[2] + dz]) {
                        for &i in list {
                            if DVec3::from_array(positions[i as usize]).distance(p) <= eps {
                                return i;
                            }
                        }
                    }
                }
            }
        }
        let i = positions.len() as u32;
        positions.push(p.to_array());
        grid.entry(base).or_default().push(i);
        i
    };
    let mut faces = Vec::with_capacity(polys.len());
    for p in polys {
        let mut idx: Vec<u32> = Vec::with_capacity(p.pts.len());
        let mut uvs = Vec::with_capacity(p.pts.len());
        for (q, uv) in p.pts.iter().zip(&p.uvs) {
            let i = index_of(*q, &mut positions);
            if idx.last() != Some(&i) {
                idx.push(i);
                uvs.push(*uv);
            }
        }
        while idx.len() > 1 && idx.first() == idx.last() {
            idx.pop();
            uvs.pop();
        }
        if idx.len() >= 3 {
            faces.push(Face {
                indices: idx,
                uvs,
                tag: p.tag.clone(),
            });
        }
    }
    Mesh {
        positions,
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::{all_edges, around_tag};

    #[test]
    fn too_many_cuts_are_refused_quickly() {
        let m = Mesh::uv_sphere(2.0, 48, 24);
        let r = bevel(&m, &all_edges(&m), 0.01, 16);
        assert!(matches!(r, Err(BevelError::TooMany { .. })));
    }

    #[test]
    fn chamfered_box_edge_has_exact_volume() {
        let m = Mesh::cuboid([1.0, 1.0, 1.0]);
        let e = crate::select::between(&m, "top", "front");
        let out = bevel(&m, &e, 0.1, 1).unwrap();
        assert!(out.topology().closed_manifold);
        // One prism of cross-section 0.1 x 0.1 / 2 removed along a 1 m edge.
        assert!(
            (out.volume() - (1.0 - 0.005)).abs() < 1e-12,
            "{}",
            out.volume()
        );
        assert_eq!(
            out.faces
                .iter()
                .filter(|f| f.tag.as_deref() == Some("bevel"))
                .count(),
            1
        );
    }

    #[test]
    fn rounded_corners_are_parts_of_a_sphere() {
        let m = Mesh::cuboid([1.0, 0.6, 0.8]);
        for k in [2, 3, 7] {
            let r = 0.15;
            let out = bevel(&m, &all_edges(&m), r, k).unwrap();
            let t = out.topology();
            assert!(t.closed_manifold && t.genus == Some(0), "{k} segments");
            let centre = DVec3::new(0.5 - r, 0.3 - r, 0.4 - r);
            let mut n = 0;
            for p in &out.positions {
                let d = DVec3::from_array(*p).abs() - centre;
                if d.min_element() >= -1e-9 {
                    assert!((d.length() - r).abs() < 1e-9, "{p:?} is off the sphere");
                    n += 1;
                }
            }
            let grid = (k + 1) * (k + 2) / 2;
            assert_eq!(n, 8 * grid, "{k} segments");
        }
    }

    #[test]
    fn unequal_or_partial_corners_still_close() {
        // Only two of the three edges at each top corner are round: a mitre, no patch.
        let m = Mesh::cuboid([1.0, 0.6, 0.8]);
        let out = bevel(&m, &around_tag(&m, "top"), 0.1, 6).unwrap();
        assert!(out.topology().closed_manifold);
        // A wedge meets at different angles, so the radii differ.
        let mut wedge = m.clone();
        for p in &mut wedge.positions {
            if p[1] > 0.0 && p[0] > 0.0 {
                p[0] = 0.1;
            }
        }
        let out = bevel(&wedge, &all_edges(&wedge), 0.05, 5).unwrap();
        assert!(out.topology().closed_manifold);
        assert!(out.volume() > 0.0 && out.volume() < wedge.volume());
    }

    #[test]
    fn bevel_strips_continue_the_texture_of_the_face_beside_them() {
        let m = Mesh::cuboid([2.0, 1.0, 1.0]);
        let e = crate::select::between(&m, "top", "front");
        let out = bevel(&m, &e, 0.1, 4).unwrap();
        // UV of each corner of the faces with this tag, by position.
        let corner_uvs = |f: &Face| -> Vec<([f64; 3], [f32; 2])> {
            f.indices
                .iter()
                .zip(&f.uvs)
                .map(|(&i, &uv)| (out.positions[i as usize], uv))
                .collect()
        };
        let find = |tag: &str| {
            let f = out.faces.iter().find(|f| f.tag.as_deref() == Some(tag));
            corner_uvs(f.unwrap())
        };
        let (top, front) = (find("top"), find("front"));
        let mut shared = 0;
        for f in &out.faces {
            if f.tag.as_deref() != Some("bevel") {
                continue;
            }
            for (p, uv) in corner_uvs(f) {
                for (q, flat) in top.iter().chain(&front) {
                    if p == *q {
                        assert!((uv[0] - flat[0]).abs() < 1e-6, "{uv:?} {flat:?}");
                        assert!((uv[1] - flat[1]).abs() < 1e-6, "{uv:?} {flat:?}");
                        shared += 1;
                    }
                }
            }
        }
        assert_eq!(
            shared, 4,
            "two edges, each shared by a strip and a flat face"
        );
    }

    #[test]
    fn rounded_box_converges_to_the_analytic_volume() {
        let m = Mesh::cuboid([1.0, 1.0, 1.0]);
        let out = bevel(&m, &all_edges(&m), 0.1, 8).unwrap();
        let t = out.topology();
        assert!(t.closed_manifold);
        assert_eq!(t.genus, Some(0));
        // Exact rounded cube: 1 - (12 edges)(1-π/4)r²(1-2r) - 8 corners (r³ - 4/3πr³/8).
        let r: f64 = 0.1;
        let pi = std::f64::consts::PI;
        let exact = 1.0
            - 12.0 * (1.0 - pi / 4.0) * r * r * (1.0 - 2.0 * r)
            - 8.0 * (r.powi(3) - pi * r.powi(3) / 6.0);
        // Inscribed chords remove slightly more than the true fillet.
        let deficit = exact - out.volume();
        assert!(
            (0.0..1e-3).contains(&deficit),
            "{} vs {exact}",
            out.volume()
        );
    }

    #[test]
    fn a_box_trimmed_by_a_boolean_bevels_like_a_plain_one() {
        use crate::csg::{boolean, default_kernel, BoolOp, Operand};
        let of = |mesh| Operand { mesh, tag: None };
        let (a, b) = (Mesh::cuboid([1.0; 3]), Mesh::cuboid([0.7, 3.0, 3.0]));
        let k = default_kernel().unwrap();
        // Triangles: their diagonals are not edges, and one triangle may vanish.
        let m = boolean(k, BoolOp::Intersection, of(&a), &[of(&b)]).unwrap();
        for w in [0.05, 0.3] {
            let out = bevel(&m, &all_edges(&m), w, 1).unwrap();
            let plain = Mesh::cuboid([0.7, 1.0, 1.0]);
            let plain = bevel(&plain, &all_edges(&plain), w, 1).unwrap();
            assert!((out.volume() - plain.volume()).abs() < 1e-9, "{w}");
        }
    }

    #[test]
    fn cylinder_rim_bevel_and_errors() {
        let c = Mesh::cylinder(0.5, 1.0, 32);
        let out = bevel(&c, &around_tag(&c, "top"), 0.05, 3).unwrap();
        assert!(out.topology().closed_manifold);
        assert!(out.volume() < c.volume());
        let too = bevel(&c, &around_tag(&c, "top"), 0.6, 1);
        assert!(matches!(too, Err(BevelError::TooWide { .. })), "{too:?}");
    }
}

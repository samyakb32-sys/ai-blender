//! Edge bevel for convex meshes, as a sequence of half-space clips.
//!
//! For each selected edge between faces with outward normals `n1` and `n2`, the fillet
//! circle touches both faces at distance `width` from the edge. With `segments = k` the
//! profile is the k-sided chord polygon inscribed in that circle (k = 1 is a flat chamfer
//! through the two touch lines). Each chord is a plane; the result is the input solid
//! intersected with all those half-spaces. That is exact for convex solids and keeps
//! the mesh closed by construction: clipping a convex polyhedron by a plane yields a
//! convex polyhedron. Where several bevelled edges meet, their planes trim each other.

use crate::select::{edge_faces, Edge};
use crate::{Face, Mesh};
use glam::DVec3;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub enum BevelError {
    /// The mesh is not a closed manifold.
    NotClosed,
    /// The mesh is not convex (or has a non-planar face).
    NotConvex,
    /// The bevel consumes a whole original face; the width must be smaller.
    TooWide { face: usize, tag: Option<String> },
    /// The clipped result was not a valid closed mesh (numerical degeneracy).
    Degenerate,
}

impl std::fmt::Display for BevelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BevelError::NotClosed => write!(f, "bevel needs a closed mesh"),
            BevelError::NotConvex => write!(
                f,
                "bevel currently supports convex meshes only; bevel primitives before booleans"
            ),
            BevelError::TooWide { face, tag } => write!(
                f,
                "the bevel width removes face {face}{}; use a smaller width",
                tag.as_ref()
                    .map(|t| format!(" (tag '{t}')"))
                    .unwrap_or_default()
            ),
            BevelError::Degenerate => write!(f, "the bevel produced a degenerate mesh"),
        }
    }
}

#[derive(Clone)]
struct Poly {
    pts: Vec<DVec3>,
    uvs: Vec<[f32; 2]>,
    tag: Option<String>,
    origin: Option<usize>,
}

/// Bevel `edges` of a convex closed `mesh`. New faces are tagged `bevel`.
pub fn bevel(
    mesh: &Mesh,
    edges: &BTreeSet<Edge>,
    width: f64,
    segments: u32,
) -> Result<Mesh, BevelError> {
    let topo = mesh.topology();
    if !topo.closed_manifold {
        return Err(BevelError::NotClosed);
    }
    let b = mesh.local_bounds();
    let diag = (b.max - b.min).length().max(f64::MIN_POSITIVE);
    let eps = 1e-9 * diag;
    let pos = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    let normals: Vec<DVec3> = (0..mesh.faces.len()).map(|i| mesh.face_normal(i)).collect();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let p0 = pos(f.indices[0]);
        if mesh
            .positions
            .iter()
            .any(|q| normals[fi].dot(DVec3::from_array(*q) - p0) > eps)
        {
            return Err(BevelError::NotConvex);
        }
    }

    let k = segments.clamp(1, 64) as usize;
    let map = edge_faces(mesh);
    let mut planes: Vec<(DVec3, f64)> = Vec::new();
    for e in edges {
        let Some(fs) = map.get(e) else { continue };
        if fs.len() != 2 {
            continue;
        }
        let (n1, n2) = (normals[fs[0] as usize], normals[fs[1] as usize]);
        let alpha = n1.angle_between(n2);
        if !(1e-9..std::f64::consts::PI - 1e-9).contains(&alpha) {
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
            planes.push((m, m.dot(arc(j as f64 / k as f64))));
        }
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
        })
        .collect();
    for (m, d) in planes {
        polys = clip(polys, m, d, eps);
    }

    for (fi, f) in mesh.faces.iter().enumerate() {
        let survives = polys
            .iter()
            .any(|p| p.origin == Some(fi) && polygon_area(&p.pts, normals[fi]) > eps * eps);
        if !survives {
            return Err(BevelError::TooWide {
                face: fi,
                tag: f.tag.clone(),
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

fn polygon_area(pts: &[DVec3], n: DVec3) -> f64 {
    let mut a = DVec3::ZERO;
    for i in 0..pts.len() {
        a += pts[i].cross(pts[(i + 1) % pts.len()]);
    }
    0.5 * a.dot(n)
}

/// Keep the part of every polygon with `m·x <= d` and close the cut with a cap.
fn clip(polys: Vec<Poly>, m: DVec3, d: f64, eps: f64) -> Vec<Poly> {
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
        let n = p.pts.len();
        let mut q = Poly {
            pts: Vec::new(),
            uvs: Vec::new(),
            tag: p.tag.clone(),
            origin: p.origin,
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
        if q.pts.len() >= 3 {
            out.push(q);
        }
    }
    if cut {
        if let Some(cap) = cap(&section, m, eps) {
            out.push(cap);
        }
    }
    out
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
    Mesh { positions, faces }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::{all_edges, around_tag};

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
    fn cylinder_rim_bevel_and_errors() {
        let c = Mesh::cylinder(0.5, 1.0, 32);
        let out = bevel(&c, &around_tag(&c, "top"), 0.05, 3).unwrap();
        assert!(out.topology().closed_manifold);
        assert!(out.volume() < c.volume());
        let too = bevel(&c, &around_tag(&c, "top"), 0.6, 1);
        assert!(matches!(too, Err(BevelError::TooWide { .. })), "{too:?}");
        // An L-shaped (non-convex) prism is refused.
        let mut l = Mesh::cuboid([1.0; 3]);
        l.positions[7] = [0.0, 0.0, 0.0];
        assert!(matches!(
            bevel(&l, &all_edges(&l), 0.05, 1),
            Err(BevelError::NotConvex) | Err(BevelError::NotClosed)
        ));
    }
}

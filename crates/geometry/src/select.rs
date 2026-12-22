//! Semantic edge selection from face tags. Edges are undirected vertex pairs `(a, b)`
//! with `a < b`, so selectors need welded meshes (all generated primitives are).

use crate::{Mesh, AUTO_SMOOTH_DEG};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};

pub type Edge = (u32, u32);

fn key(a: u32, b: u32) -> Edge {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

/// Every edge with the faces that use it.
pub fn edge_faces(mesh: &Mesh) -> BTreeMap<Edge, Vec<u32>> {
    let mut map: BTreeMap<Edge, Vec<u32>> = BTreeMap::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        let n = f.indices.len();
        for i in 0..n {
            map.entry(key(f.indices[i], f.indices[(i + 1) % n]))
                .or_default()
                .push(fi as u32);
        }
    }
    map
}

pub fn all_edges(mesh: &Mesh) -> BTreeSet<Edge> {
    edge_faces(mesh).into_keys().collect()
}

fn has_tag(mesh: &Mesh, f: u32, tag: &str) -> bool {
    mesh.faces[f as usize].tag.as_deref() == Some(tag)
}

/// The boundary of the region of faces tagged `tag`: edges with a `tag` face on one
/// side and some other face (or nothing) on the other. For a cylinder, `top` is the
/// top rim.
pub fn around_tag(mesh: &Mesh, tag: &str) -> BTreeSet<Edge> {
    edge_faces(mesh)
        .into_iter()
        .filter(|(_, fs)| {
            let tagged = fs.iter().filter(|&&f| has_tag(mesh, f, tag)).count();
            tagged > 0 && (tagged < fs.len() || fs.len() == 1)
        })
        .map(|(e, _)| e)
        .collect()
}

/// Edges shared by a face tagged `a` and a face tagged `b`.
pub fn between(mesh: &Mesh, a: &str, b: &str) -> BTreeSet<Edge> {
    edge_faces(mesh)
        .into_iter()
        .filter(|(_, fs)| {
            fs.iter().any(|&f| has_tag(mesh, f, a))
                && fs.iter().any(|&f| has_tag(mesh, f, b))
                && (a != b || fs.iter().filter(|&&f| has_tag(mesh, f, a)).count() >= 2)
        })
        .map(|(e, _)| e)
        .collect()
}

/// Sharp edges (the surface turns more than [`AUTO_SMOOTH_DEG`]) that stick out, or with
/// `concave` those that lie in an inside corner.
pub fn sharp(mesh: &Mesh, concave: bool) -> BTreeSet<Edge> {
    let least = AUTO_SMOOTH_DEG.to_radians();
    let at = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
    edge_faces(mesh)
        .into_iter()
        .filter(|(e, fs)| {
            let &[a, b] = &fs[..] else { return false };
            let (na, nb) = (mesh.face_normal(a as usize), mesh.face_normal(b as usize));
            // Along the edge as face `a` runs.
            let f = &mesh.faces[a as usize].indices;
            let along = (0..f.len()).any(|i| (f[i], f[(i + 1) % f.len()]) == *e);
            let d = (at(e.1) - at(e.0)) * if along { 1.0 } else { -1.0 };
            na.angle_between(nb) > least && (na.dot(d.cross(nb)) > 0.0) == concave
        })
        .map(|(e, _)| e)
        .collect()
}

/// Edges parallel to `axis` within 0.01°.
pub fn parallel(mesh: &Mesh, axis: DVec3) -> BTreeSet<Edge> {
    let axis = axis.normalize();
    let cos = 0.01f64.to_radians().cos();
    all_edges(mesh)
        .into_iter()
        .filter(|&(a, b)| {
            let d = DVec3::from_array(mesh.positions[b as usize])
                - DVec3::from_array(mesh.positions[a as usize]);
            let l = d.length();
            l > 0.0 && (d.dot(axis) / l).abs() >= cos
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cylinder_rims_and_box_selectors() {
        let c = Mesh::cylinder(0.5, 1.0, 32);
        assert_eq!(around_tag(&c, "top").len(), 32);
        assert_eq!(between(&c, "top", "side"), around_tag(&c, "top"));
        assert_eq!(parallel(&c, DVec3::Y).len(), 32);
        assert_eq!(all_edges(&c).len(), 96);
        let b = Mesh::cuboid([1.0; 3]);
        assert_eq!(around_tag(&b, "top").len(), 4);
        assert_eq!(between(&b, "top", "front").len(), 1);
        assert_eq!(between(&b, "top", "bottom").len(), 0);
        assert_eq!(parallel(&b, DVec3::Y).len(), 4);
        assert_eq!(sharp(&b, false).len(), 12);
        assert_eq!(sharp(&b, true).len(), 0);
        assert_eq!(sharp(&c, false), around_tag(&c, "side"));
    }
}

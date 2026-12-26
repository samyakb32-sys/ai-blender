//! Which edges a file shades smooth is written in its normals. A mesh here has one angle
//! instead, up to which faces are one surface: this finds the one that fits the normals best.

use engine3d_geometry::{Mesh, AUTO_SMOOTH_DEG};
use glam::{DVec3, Vec3};
use std::collections::HashMap;

/// The normals at the corners of one face, by point.
pub type Corners = Vec<(u32, [f32; 3])>;

/// Faces that turn less than this are level: how they are shaded cannot be seen.
const LEVEL: f64 = 3.0;
/// Of the length of all edges, how much may be shaded in another way than in the file before
/// the usual angle is given up.
const FEW: f64 = 0.005;

/// `None` if the usual angle does it, or if the file says nothing. `normals` has one entry for
/// each face.
pub fn smooth_deg(mesh: &Mesh, normals: &[Corners]) -> Option<f32> {
    if normals.len() != mesh.faces.len() {
        return None;
    }
    let ways: Vec<DVec3> = (0..mesh.faces.len()).map(|i| mesh.face_normal(i)).collect();
    let soft = |f: usize| {
        let tag = mesh.faces[f].tag.as_deref();
        matches!(tag, Some("cloth" | "liquid" | "hair" | "bark"))
    };
    let same = |a: usize, b: usize, at: u32| {
        let of = |f: usize| {
            let n = normals[f].iter().find(|n| n.0 == at)?;
            Vec3::from_array(n.1).try_normalize()
        };
        Some(of(a)?.dot(of(b)?) > 0.9995)
    };
    // The length of the edges by whole degrees: smooth ones and sharp ones.
    let (mut smooth, mut sharp) = ([0.0f64; 181], [0.0f64; 181]);
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, f) in mesh.faces.iter().enumerate() {
        for (k, &a) in f.indices.iter().enumerate() {
            let b = f.indices[(k + 1) % f.indices.len()];
            let Some(j) = first.insert((a.min(b), a.max(b)), i) else {
                continue;
            };
            let deg = ways[i].angle_between(ways[j]).to_degrees();
            if i == j || !deg.is_finite() || deg < LEVEL || (soft(i) && soft(j)) {
                continue;
            }
            let (Some(p), Some(q)) = (same(i, j, a), same(i, j, b)) else {
                continue;
            };
            let place = |i: u32| DVec3::from_array(mesh.positions[i as usize]);
            let list = if p && q { &mut smooth } else { &mut sharp };
            list[deg as usize] += place(a).distance(place(b));
        }
    }
    best(&smooth, &sharp)
}

/// The same from the length of the edges by whole degrees: smooth ones and sharp ones.
pub(crate) fn best(smooth: &[f64; 181], sharp: &[f64; 181]) -> Option<f32> {
    let all: f64 = smooth.iter().chain(sharp).sum();
    if all.is_nan() || all <= 0.0 {
        return None;
    }
    // What is shaded wrongly if everything below an angle is smooth.
    let wrong: Vec<f64> = (0..=181)
        .map(|t| smooth[t.min(181)..].iter().sum::<f64>() + sharp[..t].iter().sum::<f64>())
        .collect();
    let least = wrong.iter().copied().fold(f64::MAX, f64::min);
    let slack = all * 1e-9;
    if wrong[AUTO_SMOOTH_DEG as usize] <= least + all * FEW {
        return None;
    }
    let fits = |t: &usize| wrong[*t] <= least + slack;
    let lo = (0..=181).find(fits)?;
    let hi = (lo..=181).take_while(fits).last()?;
    Some(match (lo, hi) {
        (_, 181) => 180.0,
        (0, _) => 0.0,
        _ => (lo + hi) as f32 / 2.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The normals a mesh is drawn with, as a file would have them.
    fn drawn(m: &Mesh) -> Vec<Corners> {
        let d = m.to_draw_mesh();
        let mut at = 0;
        let mut out = Vec::new();
        for f in &m.faces {
            let n = f.indices.len();
            let of = |k: usize| (f.indices[k], d.normals[at + k]);
            out.push((0..n).map(of).collect());
            at += n;
        }
        out
    }

    #[test]
    fn the_angle_is_found_again() {
        let ball = Mesh::uv_sphere(1.0, 12, 8);
        let tube = Mesh::cylinder(0.5, 1.0, 8);
        for (m, name) in [(&ball, "ball"), (&tube, "tube")] {
            for deg in [None, Some(0.0), Some(60.0), Some(180.0)] {
                let mut m = m.clone();
                m.smooth_deg = deg;
                let n = drawn(&m);
                m.smooth_deg = smooth_deg(&m, &n);
                let (a, b) = (n.iter().flatten(), drawn(&m));
                for (a, b) in a.zip(b.iter().flatten()) {
                    let near = Vec3::from_array(a.1).dot(Vec3::from_array(b.1));
                    assert!(near > 0.999, "{name} {deg:?} {:?}", m.smooth_deg);
                }
                if deg.is_none() && name == "ball" {
                    assert_eq!(m.smooth_deg, None);
                }
            }
        }
    }

    #[test]
    fn a_file_without_normals_says_nothing() {
        let m = Mesh::cuboid([1.0; 3]);
        assert_eq!(smooth_deg(&m, &[]), None);
        assert_eq!(smooth_deg(&m, &vec![Vec::new(); 6]), None);
    }
}

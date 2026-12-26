//! Catmull-Clark subdivision: rounds a mesh off by splitting every face and averaging.

use crate::select::Edge;
use crate::{Face, Mesh};
use glam::DVec3;
use std::collections::{BTreeSet, HashMap};

/// The mesh has an edge shared by three or more faces, or by two that disagree on its
/// direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotManifold;

fn key(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

/// Faces after `levels` rounds: every corner becomes a quad, then each round has four times
/// as many.
pub fn faces_after(mesh: &Mesh, levels: u32) -> usize {
    let corners: usize = mesh.faces.iter().map(|f| f.indices.len()).sum();
    (1..levels).fold(corners, |n, _| n.saturating_mul(4))
}

/// `mesh` after `levels` rounds of Catmull-Clark. Edges in `sharp` and open borders stay
/// creases (a vertex where three or more meet stays put). Tags and UVs carry over.
pub fn subdivide(mesh: &Mesh, levels: u32, sharp: &BTreeSet<Edge>) -> Result<Mesh, NotManifold> {
    let mut m = mesh.clone();
    let mut sharp = sharp.clone();
    for _ in 0..levels {
        (m, sharp) = round(&m, &sharp)?;
    }
    Ok(m)
}

/// The same, its points on the smooth surface that endless rounds would lead to.
pub fn subdivide_fully(
    mesh: &Mesh,
    levels: u32,
    sharp: &BTreeSet<Edge>,
) -> Result<Mesh, NotManifold> {
    let mut m = mesh.clone();
    let mut sharp = sharp.clone();
    for _ in 0..levels {
        (m, sharp) = round(&m, &sharp)?;
    }
    if levels > 0 {
        settle(&mut m, &sharp);
    }
    Ok(m)
}

/// Moves the points of a mesh of four-sided faces to where endless rounds would take them.
fn settle(m: &mut Mesh, sharp: &BTreeSet<Edge>) {
    let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
    // Per point: faces, neighbours along edges (each edge counted once per face), the points
    // across, and those along creases.
    let mut sum = vec![(0u32, DVec3::ZERO, DVec3::ZERO); m.positions.len()];
    let mut ends: HashMap<Edge, u32> = HashMap::new();
    for f in &m.faces {
        let [a, b, c, d] = f.indices[..] else { return };
        for [p, q, r, s] in [[a, b, c, d], [b, c, d, a], [c, d, a, b], [d, a, b, c]] {
            let one = &mut sum[p as usize];
            one.0 += 1;
            one.1 += (at(q) + at(s)) * 0.5;
            one.2 += at(r);
            *ends.entry(key(p, q)).or_default() += 1;
        }
    }
    let mut along = vec![(0u32, DVec3::ZERO); m.positions.len()];
    for (e, n) in &ends {
        if *n == 1 || sharp.contains(e) {
            for (p, q) in [(e.0, e.1), (e.1, e.0)] {
                along[p as usize].0 += 1;
                along[p as usize].1 += at(q);
            }
        }
    }
    let settled: Vec<[f64; 3]> = (0..m.positions.len())
        .map(|i| {
            let p = at(i as u32);
            let (n, edges, across) = sum[i];
            let n = f64::from(n);
            let to = match along[i] {
                _ if n == 0.0 => p,
                (0 | 1, _) => (p * n * n + edges * 4.0 + across) / (n * (n + 5.0)),
                (2, far) => (p * 4.0 + far) / 6.0,
                _ => p,
            };
            to.to_array()
        })
        .collect();
    m.positions = settled;
}

struct EdgeInfo {
    ends: Edge,
    faces: u32,
    /// Sum of the neighbouring face centres.
    centres: DVec3,
    /// Direction of the first face's use.
    forward: bool,
}

fn round(m: &Mesh, sharp: &BTreeSet<Edge>) -> Result<(Mesh, BTreeSet<Edge>), NotManifold> {
    let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
    let nv = m.positions.len();
    let mut index: HashMap<Edge, u32> = HashMap::new();
    let mut edges: Vec<EdgeInfo> = Vec::new();
    let mut centres = Vec::with_capacity(m.faces.len());
    // Per vertex: faces around it and the sum of their centres.
    let mut around = vec![(0u32, DVec3::ZERO); nv];
    for f in &m.faces {
        let k = f.indices.len();
        let c = f.indices.iter().map(|&i| at(i)).sum::<DVec3>() / k as f64;
        centres.push(c);
        for i in 0..k {
            let (a, b) = (f.indices[i], f.indices[(i + 1) % k]);
            around[a as usize].0 += 1;
            around[a as usize].1 += c;
            let e = *index.entry(key(a, b)).or_insert_with(|| {
                edges.push(EdgeInfo {
                    ends: key(a, b),
                    faces: 0,
                    centres: DVec3::ZERO,
                    forward: a < b,
                });
                edges.len() as u32 - 1
            });
            let e = &mut edges[e as usize];
            if e.faces == 2 || (e.faces == 1 && e.forward == (a < b)) {
                return Err(NotManifold);
            }
            e.faces += 1;
            e.centres += c;
        }
    }
    // Per vertex: edges, the sum of their middles, crease edges, the sum of their far ends.
    let mut ring = vec![(0u32, DVec3::ZERO, 0u32, DVec3::ZERO); nv];
    let mut edge_points = Vec::with_capacity(edges.len());
    let mut next_sharp = BTreeSet::new();
    for (ei, e) in edges.iter().enumerate() {
        let (a, b) = e.ends;
        let mid = (at(a) + at(b)) * 0.5;
        let crease = e.faces == 1 || sharp.contains(&e.ends);
        for (v, far) in [(a, b), (b, a)] {
            let r = &mut ring[v as usize];
            r.0 += 1;
            r.1 += mid;
            if crease {
                r.2 += 1;
                r.3 += at(far);
                next_sharp.insert(key(v, (nv + ei) as u32));
            }
        }
        edge_points.push(if crease {
            mid
        } else {
            (mid * 2.0 + e.centres) * 0.25
        });
    }
    let mut positions = Vec::with_capacity(nv + edges.len() + centres.len());
    for v in 0..nv {
        let p = at(v as u32);
        let (n, mids, creases, far) = ring[v];
        positions.push(match creases {
            _ if n == 0 => p,
            0 | 1 => {
                let (faces, centre) = around[v];
                let n = n as f64;
                (centre / faces as f64 + mids * (2.0 / n) + p * (n - 3.0)) / n
            }
            2 => p * 0.75 + far * 0.125,
            _ => p,
        });
    }
    positions.extend(edge_points);
    positions.extend(&centres);
    let mut faces = Vec::with_capacity(faces_after(m, 1));
    for (fi, f) in m.faces.iter().enumerate() {
        let k = f.indices.len();
        let centre = (nv + edges.len() + fi) as u32;
        let edge = |i: usize| nv as u32 + index[&key(f.indices[i % k], f.indices[(i + 1) % k])];
        let half = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let has_uvs = f.uvs.len() == k;
        let middle = f.uvs.iter().fold([0.0f32; 2], |s, u| {
            [s[0] + u[0] / k as f32, s[1] + u[1] / k as f32]
        });
        for i in 0..k {
            let before = (i + k - 1) % k;
            faces.push(Face {
                indices: vec![f.indices[i], edge(i), centre, edge(before)],
                uvs: if has_uvs {
                    vec![
                        f.uvs[i],
                        half(f.uvs[i], f.uvs[(i + 1) % k]),
                        middle,
                        half(f.uvs[before], f.uvs[i]),
                    ]
                } else {
                    Vec::new()
                },
                tag: f.tag.clone(),
            });
        }
    }
    let positions = positions.iter().map(DVec3::to_array).collect();
    let mut colors = m.colors.clone();
    if !colors.is_empty() {
        let mean = |of: &[u32]| {
            let sum: glam::Vec3 = of
                .iter()
                .map(|&i| glam::Vec3::from_array(m.colors[i as usize]))
                .sum();
            (sum / of.len() as f32).to_array()
        };
        colors.extend(edges.iter().map(|e| mean(&[e.ends.0, e.ends.1])));
        colors.extend(m.faces.iter().map(|f| mean(&f.indices)));
    }
    Ok((
        Mesh {
            positions,
            faces,
            colors,
            smooth_deg: m.smooth_deg,
        },
        next_sharp,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select;

    #[test]
    fn a_cube_becomes_the_known_first_step() {
        let m = subdivide(&Mesh::cuboid([2.0; 3]), 1, &BTreeSet::new()).unwrap();
        let t = m.topology();
        assert!(t.closed_manifold);
        assert_eq!((t.vertices, t.faces), (26, 24));
        // Corners go to 5/9, edge points to 3/4 (textbook values); face points stay.
        assert!((m.positions[7][0] - 5.0 / 9.0).abs() < 1e-12);
        assert!((m.positions[8].iter().fold(0.0f64, |a, v| a.max(v.abs())) - 0.75).abs() < 1e-12);
        assert!((m.local_bounds().max.x - 1.0).abs() < 1e-12);
        assert_eq!(m.tags().len(), 6);
    }

    #[test]
    fn sharp_edges_and_borders_hold() {
        let c = Mesh::cuboid([2.0; 3]);
        let m = subdivide(&c, 3, &select::all_edges(&c)).unwrap();
        assert!((m.volume() - 8.0).abs() < 1e-9);
        // A sharp top keeps a flat disc at full height.
        let m = subdivide(&c, 3, &select::around_tag(&c, "top")).unwrap();
        let b = m.local_bounds();
        assert!((b.max.y - 1.0).abs() < 1e-12 && b.max.x < 1.0);
        for f in m.faces.iter().filter(|f| f.tag.as_deref() == Some("top")) {
            assert!(f
                .indices
                .iter()
                .all(|&i| (m.positions[i as usize][1] - 1.0).abs() < 1e-12));
        }
        let p = subdivide(&Mesh::plane([2.0, 2.0], 2), 2, &BTreeSet::new()).unwrap();
        assert!(p.positions.iter().all(|v| v[1] == 0.0));
        assert_eq!(p.faces.len(), faces_after(&Mesh::plane([2.0, 2.0], 2), 2));
    }

    #[test]
    fn three_faces_on_an_edge_are_refused() {
        let mut m = Mesh::cuboid([1.0; 3]);
        let extra = m.faces[0].clone();
        m.faces.push(extra);
        assert_eq!(subdivide(&m, 1, &BTreeSet::new()), Err(NotManifold));
    }
}

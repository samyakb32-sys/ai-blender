//! Editable geometry.
//!
//! [`Mesh`] is the authoring form: f64 positions, polygon faces with corner UVs and an
//! optional semantic tag per face (used by selectors). [`DrawMesh`] is the derived
//! drawing form: indexed f32 triangles with flat per-face normals, ready for GPU upload
//! or export. Meshes are immutable once built and shared through `Arc` by the scene.

use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One polygon. Vertices wind counter-clockwise seen from outside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub indices: Vec<u32>,
    /// One UV per corner, same length as `indices` (may be empty).
    pub uvs: Vec<[f32; 2]>,
    /// Semantic tag such as `top` or `front`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub positions: Vec<[f64; 3]>,
    pub faces: Vec<Face>,
}

/// Axis-aligned bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: DVec3,
    pub max: DVec3,
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: DVec3::splat(f64::INFINITY),
        max: DVec3::splat(f64::NEG_INFINITY),
    };

    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x
    }

    pub fn include(&mut self, p: DVec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub fn union(&self, other: &Aabb) -> Aabb {
        Aabb {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    pub fn center(&self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    pub fn corners(&self) -> [DVec3; 8] {
        let (a, b) = (self.min, self.max);
        [
            DVec3::new(a.x, a.y, a.z),
            DVec3::new(b.x, a.y, a.z),
            DVec3::new(a.x, b.y, a.z),
            DVec3::new(b.x, b.y, a.z),
            DVec3::new(a.x, a.y, b.z),
            DVec3::new(b.x, a.y, b.z),
            DVec3::new(a.x, b.y, b.z),
            DVec3::new(b.x, b.y, b.z),
        ]
    }
}

/// Topology summary of a mesh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopologyInfo {
    pub vertices: usize,
    pub faces: usize,
    pub triangles: usize,
    /// Every edge is shared by exactly two faces with opposite winding.
    pub closed_manifold: bool,
}

impl Mesh {
    /// Axis-aligned box centred at the origin with full extents `size`.
    /// Faces are tagged `right` (+X), `left` (-X), `top` (+Y), `bottom` (-Y),
    /// `front` (+Z) and `back` (-Z).
    pub fn cuboid(size: [f64; 3]) -> Mesh {
        let h = [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5];
        let mut positions = Vec::with_capacity(8);
        for i in 0..8u32 {
            positions.push([
                if i & 1 == 0 { -h[0] } else { h[0] },
                if i & 2 == 0 { -h[1] } else { h[1] },
                if i & 4 == 0 { -h[2] } else { h[2] },
            ]);
        }
        // Corner index = x | y<<1 | z<<2. Each quad is CCW seen from outside.
        let quads: [([u32; 4], &str); 6] = [
            ([1, 3, 7, 5], "right"),
            ([0, 4, 6, 2], "left"),
            ([2, 6, 7, 3], "top"),
            ([0, 1, 5, 4], "bottom"),
            ([4, 5, 7, 6], "front"),
            ([0, 2, 3, 1], "back"),
        ];
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let faces = quads
            .iter()
            .map(|(idx, tag)| Face {
                indices: idx.to_vec(),
                uvs: uv.to_vec(),
                tag: Some((*tag).to_owned()),
            })
            .collect();
        Mesh { positions, faces }
    }

    pub fn local_bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.positions {
            b.include(DVec3::from_array(*p));
        }
        b
    }

    /// Exact bounds of the mesh after transforming every vertex by `m`.
    pub fn transformed_bounds(&self, m: &DMat4) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.positions {
            b.include(m.transform_point3(DVec3::from_array(*p)));
        }
        b
    }

    pub fn triangle_count(&self) -> usize {
        self.faces
            .iter()
            .map(|f| f.indices.len().saturating_sub(2))
            .sum()
    }

    pub fn topology(&self) -> TopologyInfo {
        let mut directed: HashMap<(u32, u32), u32> = HashMap::new();
        for f in &self.faces {
            let n = f.indices.len();
            for i in 0..n {
                let e = (f.indices[i], f.indices[(i + 1) % n]);
                *directed.entry(e).or_default() += 1;
            }
        }
        let closed_manifold = !directed.is_empty()
            && directed
                .iter()
                .all(|(&(a, b), &c)| c == 1 && directed.get(&(b, a)) == Some(&1));
        TopologyInfo {
            vertices: self.positions.len(),
            faces: self.faces.len(),
            triangles: self.triangle_count(),
            closed_manifold,
        }
    }

    /// Signed volume (positive for closed, outward-wound meshes).
    pub fn volume(&self) -> f64 {
        let mut v = 0.0;
        for f in &self.faces {
            let p0 = DVec3::from_array(self.positions[f.indices[0] as usize]);
            for w in f.indices[1..].windows(2) {
                let p1 = DVec3::from_array(self.positions[w[0] as usize]);
                let p2 = DVec3::from_array(self.positions[w[1] as usize]);
                v += p0.dot(p1.cross(p2));
            }
        }
        v / 6.0
    }

    /// Fan-triangulate into the drawing form with flat normals. Valid for convex faces,
    /// which is all the current primitives produce.
    pub fn to_draw_mesh(&self) -> DrawMesh {
        let mut out = DrawMesh::default();
        for (fi, f) in self.faces.iter().enumerate() {
            if f.indices.len() < 3 {
                continue;
            }
            let pts: Vec<DVec3> = f
                .indices
                .iter()
                .map(|&i| DVec3::from_array(self.positions[i as usize]))
                .collect();
            // Newell normal: robust for any planar polygon.
            let mut n = DVec3::ZERO;
            for i in 0..pts.len() {
                let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                n += DVec3::new(
                    (a.y - b.y) * (a.z + b.z),
                    (a.z - b.z) * (a.x + b.x),
                    (a.x - b.x) * (a.y + b.y),
                );
            }
            let n = n.normalize_or_zero().as_vec3().to_array();
            let base = out.positions.len() as u32;
            for (k, p) in pts.iter().enumerate() {
                out.positions.push(p.as_vec3().to_array());
                out.normals.push(n);
                out.uvs.push(f.uvs.get(k).copied().unwrap_or([0.0, 0.0]));
            }
            for k in 1..(pts.len() as u32 - 1) {
                out.indices
                    .extend_from_slice(&[base, base + k, base + k + 1]);
                out.triangle_face.push(fi as u32);
            }
        }
        out
    }
}

/// Indexed triangle mesh for drawing and export (f32, one vertex per face corner).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// Source face of each triangle (for picking and selectors).
    pub triangle_face: Vec<u32>,
}

impl DrawMesh {
    pub fn bounds_f32(&self) -> ([f32; 3], [f32; 3]) {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        (min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuboid_is_closed_with_correct_volume() {
        let m = Mesh::cuboid([2.0, 1.0, 0.7]);
        let t = m.topology();
        assert!(t.closed_manifold);
        assert_eq!((t.vertices, t.faces, t.triangles), (8, 6, 12));
        assert!(
            (m.volume() - 1.4).abs() < 1e-12,
            "outward winding gives positive volume"
        );
        let b = m.local_bounds();
        assert_eq!(b.min, DVec3::new(-1.0, -0.5, -0.35));
        assert_eq!(b.max, DVec3::new(1.0, 0.5, 0.35));
    }

    #[test]
    fn face_normals_point_outwards() {
        let m = Mesh::cuboid([1.0, 1.0, 1.0]);
        let d = m.to_draw_mesh();
        for (fi, f) in m.faces.iter().enumerate() {
            let n = d.normals[fi * 4];
            let expect = match f.tag.as_deref() {
                Some("right") => [1.0, 0.0, 0.0],
                Some("left") => [-1.0, 0.0, 0.0],
                Some("top") => [0.0, 1.0, 0.0],
                Some("bottom") => [0.0, -1.0, 0.0],
                Some("front") => [0.0, 0.0, 1.0],
                Some("back") => [0.0, 0.0, -1.0],
                _ => unreachable!(),
            };
            assert_eq!(n, expect, "{:?}", f.tag);
        }
        assert_eq!(d.indices.len(), 36);
    }

    #[test]
    fn rotated_bounds_are_exact() {
        let m = Mesh::cuboid([2.0, 2.0, 2.0]);
        let r = DMat4::from_rotation_y(std::f64::consts::FRAC_PI_4);
        let b = m.transformed_bounds(&r);
        assert!((b.max.x - 2f64.sqrt()).abs() < 1e-12);
        assert!((b.max.y - 1.0).abs() < 1e-12);
    }
}

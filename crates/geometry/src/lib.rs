//! Editable geometry.
//!
//! [`Mesh`] is the authoring form: f64 positions, polygon faces with corner UVs and an
//! optional semantic tag per face (used by selectors). [`DrawMesh`] is the derived
//! drawing form: indexed f32 triangles with flat per-face normals, ready for GPU upload
//! or export. Meshes are immutable once built and shared through `Arc` by the scene.

use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

pub mod bake;
pub mod bevel;
mod bevel_solid;
pub mod brep;
pub mod bridge;
pub mod brush;
pub mod bvh;
pub mod csg;
pub mod cut;
pub mod decal;
pub mod expr;
pub mod extrude;
pub mod flat;
pub mod flock;
pub mod formula;
pub mod fracture;
pub mod gear;
pub mod grass;
pub mod grid;
pub mod hair;
pub mod hand;
pub mod ink;
pub mod land;
pub mod loft;
pub mod modify;
pub mod noise;
pub mod onto;
pub mod par;
pub mod particles;
pub mod path;
pub mod quads;
pub mod roost;
pub mod sculpt;
pub mod sea;
pub mod select;
pub mod subdivide;
pub mod surf;
pub mod sweep;
pub mod text;
pub mod thread;
pub mod tread;
pub mod tree;
mod triangulate;
pub mod unwrap;
pub mod wake;

pub use triangulate::triangulate_polygon;

/// Faces meeting at less than this angle are shaded smooth across their shared vertex.
/// Those tagged `cloth` always are: a fold is tight, but never a crease. So is the bark of trees.
pub const AUTO_SMOOTH_DEG: f64 = 40.0;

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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub positions: Vec<[f64; 3]>,
    pub faces: Vec<Face>,
    /// Linear RGB per position, multiplied with the material's base colour. Empty: white.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<[f32; 3]>,
    /// Faces that meet at less than this many degrees are shaded as one surface; `None` for
    /// [`AUTO_SMOOTH_DEG`]. 0 shows every facet, 180 none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smooth_deg: Option<f32>,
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
    /// Edges used by one face only.
    pub boundary_edges: usize,
    /// Total genus (through-holes) over all connected parts, for closed meshes.
    pub genus: Option<i64>,
}

impl Mesh {
    /// Axis-aligned box centred at the origin with full extents `size`.
    /// Faces are tagged `right` (+X), `left` (-X), `top` (+Y), `bottom` (-Y),
    /// `front` (+Z) and `back` (-Z). Every face shows a whole picture, upright.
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
        // Corner index = x | y<<1 | z<<2. Each quad is CCW seen from outside. The number says
        // which of its corners is at the bottom left of a picture that stands upright (on
        // top and bottom: as seen from the front).
        let quads: [([u32; 4], &str, usize); 6] = [
            ([1, 3, 7, 5], "right", 3),
            ([0, 4, 6, 2], "left", 0),
            ([2, 6, 7, 3], "top", 1),
            ([0, 1, 5, 4], "bottom", 0),
            ([4, 5, 7, 6], "front", 0),
            ([0, 2, 3, 1], "back", 3),
        ];
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let faces = quads
            .iter()
            .map(|(idx, tag, first)| Face {
                indices: idx.to_vec(),
                uvs: (0..4).map(|k| uv[(k + 4 - first) % 4]).collect(),
                tag: Some((*tag).to_owned()),
            })
            .collect();
        Mesh {
            positions,
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// Cylinder along +Y centred at the origin with `segments` sides. Faces are tagged
    /// `top`, `bottom` and `side`; the first side vertex is at +X. Side UVs wrap once
    /// around (u) from bottom to top (v); cap UVs map the disc into the unit square.
    /// Cylinder split into `rings` bands along its axis (1 = [`Mesh::cylinder`]), so it can
    /// bend smoothly when skinned. Side faces keep the `side` tag; ring `k` of `n` vertices
    /// starts at index `k * n` (bottom ring first).
    pub fn cylinder_rings(radius: f64, height: f64, segments: u32, rings: u32) -> Mesh {
        if rings <= 1 {
            return Self::cylinder(radius, height, segments);
        }
        let n = segments.max(3) as usize;
        let r = rings as usize;
        let h = height * 0.5;
        let mut positions = Vec::with_capacity((r + 1) * n);
        for k in 0..=r {
            let y = -h + height * k as f64 / r as f64;
            for i in 0..n {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                positions.push([radius * a.cos(), y, -radius * a.sin()]);
            }
        }
        let mut faces = Vec::with_capacity(r * n + 2);
        let idx = |k: usize, i: usize| (k * n + i % n) as u32;
        for k in 0..r {
            let (v0, v1) = (1.0 - k as f32 / r as f32, 1.0 - (k + 1) as f32 / r as f32);
            for i in 0..n {
                let (u0, u1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
                faces.push(Face {
                    indices: vec![idx(k, i), idx(k, i + 1), idx(k + 1, i + 1), idx(k + 1, i)],
                    uvs: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                    tag: Some("side".into()),
                });
            }
        }
        let cap_uv = |i: usize, flip: f32| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [
                0.5 + 0.5 * a.cos() as f32,
                0.5 + 0.5 * flip * a.sin() as f32,
            ]
        };
        faces.push(Face {
            indices: (0..n).map(|i| idx(r, i)).collect(),
            uvs: (0..n).map(|i| cap_uv(i, -1.0)).collect(),
            tag: Some("top".into()),
        });
        faces.push(Face {
            indices: (0..n).rev().map(|i| idx(0, i)).collect(),
            uvs: (0..n).rev().map(|i| cap_uv(i, 1.0)).collect(),
            tag: Some("bottom".into()),
        });
        Mesh {
            positions,
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    pub fn cylinder(radius: f64, height: f64, segments: u32) -> Mesh {
        let n = segments.max(3) as usize;
        let h = height * 0.5;
        let mut positions = Vec::with_capacity(2 * n);
        for i in 0..n {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            // Counter-clockwise seen from +Y: x = cos, z = -sin.
            let (x, z) = (radius * a.cos(), -radius * a.sin());
            positions.push([x, -h, z]);
            positions.push([x, h, z]);
        }
        let mut faces = Vec::with_capacity(n + 2);
        for i in 0..n {
            let j = (i + 1) % n;
            let (u0, u1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            faces.push(Face {
                indices: vec![
                    2 * i as u32,
                    2 * j as u32,
                    2 * j as u32 + 1,
                    2 * i as u32 + 1,
                ],
                uvs: vec![[u0, 1.0], [u1, 1.0], [u1, 0.0], [u0, 0.0]],
                tag: Some("side".into()),
            });
        }
        let cap_uv = |i: usize, flip: f32| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [
                0.5 + 0.5 * a.cos() as f32,
                0.5 + 0.5 * flip * a.sin() as f32,
            ]
        };
        faces.push(Face {
            indices: (0..n).map(|i| 2 * i as u32 + 1).collect(),
            uvs: (0..n).map(|i| cap_uv(i, -1.0)).collect(),
            tag: Some("top".into()),
        });
        faces.push(Face {
            indices: (0..n).rev().map(|i| 2 * i as u32).collect(),
            uvs: (0..n).rev().map(|i| cap_uv(i, 1.0)).collect(),
            tag: Some("bottom".into()),
        });
        Mesh {
            positions,
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// Frustum along +Y centred at the origin: `bottom` radius at -height/2, `top` radius at
    /// +height/2, split into `rings` bands. A `top` of 0 gives a cone whose side ends at one
    /// apex vertex (no top cap). Faces are tagged `side`, `bottom` and (if `top` > 0) `top`.
    pub fn frustum(bottom: f64, top: f64, height: f64, segments: u32, rings: u32) -> Mesh {
        let n = segments.max(3) as usize;
        let r = rings.max(1) as usize;
        let h = height * 0.5;
        let apex = top <= 0.0;
        // Full rings: r + 1, or r when the last one collapses into the apex.
        let full = if apex { r } else { r + 1 };
        let mut positions = Vec::with_capacity(full * n + 1);
        for k in 0..full {
            let t = k as f64 / r as f64;
            let (y, rad) = (-h + height * t, bottom + (top - bottom) * t);
            for i in 0..n {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                positions.push([rad * a.cos(), y, -rad * a.sin()]);
            }
        }
        let tip = positions.len() as u32;
        if apex {
            positions.push([0.0, h, 0.0]);
        }
        let idx = |k: usize, i: usize| (k * n + i % n) as u32;
        let mut faces = Vec::with_capacity(r * n + 2);
        for k in 0..r {
            let (v0, v1) = (1.0 - k as f32 / r as f32, 1.0 - (k + 1) as f32 / r as f32);
            for i in 0..n {
                let (u0, u1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
                let face = if apex && k + 1 == r {
                    Face {
                        indices: vec![idx(k, i), idx(k, i + 1), tip],
                        uvs: vec![[u0, v0], [u1, v0], [(u0 + u1) * 0.5, v1]],
                        tag: Some("side".into()),
                    }
                } else {
                    Face {
                        indices: vec![idx(k, i), idx(k, i + 1), idx(k + 1, i + 1), idx(k + 1, i)],
                        uvs: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                        tag: Some("side".into()),
                    }
                };
                faces.push(face);
            }
        }
        let cap_uv = |i: usize, flip: f32| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [
                0.5 + 0.5 * a.cos() as f32,
                0.5 + 0.5 * flip * a.sin() as f32,
            ]
        };
        if !apex {
            faces.push(Face {
                indices: (0..n).map(|i| idx(r, i)).collect(),
                uvs: (0..n).map(|i| cap_uv(i, -1.0)).collect(),
                tag: Some("top".into()),
            });
        }
        faces.push(Face {
            indices: (0..n).rev().map(|i| idx(0, i)).collect(),
            uvs: (0..n).rev().map(|i| cap_uv(i, 1.0)).collect(),
            tag: Some("bottom".into()),
        });
        Mesh {
            positions,
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// UV sphere centred at the origin: `segments` around +Y, `rings` from pole to pole,
    /// single vertices at the poles. Every face is tagged `surface`; u wraps around Y and
    /// v runs from the north pole (0) to the south pole (1).
    pub fn uv_sphere(radius: f64, segments: u32, rings: u32) -> Mesh {
        let n = segments.max(3) as usize;
        let r = rings.max(2) as usize;
        let mut positions = Vec::with_capacity((r - 1) * n + 2);
        positions.push([0.0, radius, 0.0]);
        for k in 1..r {
            let th = std::f64::consts::PI * k as f64 / r as f64;
            let (y, rad) = (radius * th.cos(), radius * th.sin());
            for i in 0..n {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                positions.push([rad * a.cos(), y, -rad * a.sin()]);
            }
        }
        let south = positions.len() as u32;
        positions.push([0.0, -radius, 0.0]);
        // Ring k (1..r) vertex i.
        let idx = |k: usize, i: usize| (1 + (k - 1) * n + i % n) as u32;
        let tag = || Some("surface".to_owned());
        let mut faces = Vec::with_capacity(r * n);
        for i in 0..n {
            let (u0, u1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let v1 = 1.0 / r as f32;
            faces.push(Face {
                indices: vec![idx(1, i), idx(1, i + 1), 0],
                uvs: vec![[u0, v1], [u1, v1], [(u0 + u1) * 0.5, 0.0]],
                tag: tag(),
            });
            for k in 1..r - 1 {
                let (va, vb) = (k as f32 / r as f32, (k + 1) as f32 / r as f32);
                faces.push(Face {
                    indices: vec![idx(k + 1, i), idx(k + 1, i + 1), idx(k, i + 1), idx(k, i)],
                    uvs: vec![[u0, vb], [u1, vb], [u1, va], [u0, va]],
                    tag: tag(),
                });
            }
            let vl = (r - 1) as f32 / r as f32;
            faces.push(Face {
                indices: vec![south, idx(r - 1, i + 1), idx(r - 1, i)],
                uvs: vec![[(u0 + u1) * 0.5, 1.0], [u1, vl], [u0, vl]],
                tag: tag(),
            });
        }
        Mesh {
            positions,
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// Torus around +Y centred at the origin: `radius` from the centre to the middle of
    /// the tube, `tube` the tube's radius, `segments` around Y and `sides` around the tube.
    /// Every face is tagged `surface`.
    pub fn torus(radius: f64, tube: f64, segments: u32, sides: u32) -> Mesh {
        let (n, m) = (segments.max(3) as usize, sides.max(3) as usize);
        let mut positions = Vec::with_capacity(n * m);
        for i in 0..n {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            let d = [a.cos(), -a.sin()];
            for j in 0..m {
                let b = std::f64::consts::TAU * j as f64 / m as f64;
                let rr = radius + tube * b.cos();
                positions.push([rr * d[0], tube * b.sin(), rr * d[1]]);
            }
        }
        let idx = |i: usize, j: usize| ((i % n) * m + j % m) as u32;
        let mut faces = Vec::with_capacity(n * m);
        for i in 0..n {
            let (u0, u1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            for j in 0..m {
                let (v0, v1) = (j as f32 / m as f32, (j + 1) as f32 / m as f32);
                faces.push(Face {
                    indices: vec![idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1)],
                    uvs: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                    tag: Some("surface".into()),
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

    /// Flat rectangle in the XZ plane facing +Y, centred at the origin, `size` = [x, z]
    /// extents, split into `divisions` x `divisions` quads. Faces are tagged `top`. It is
    /// one-sided: seen from below it is not drawn.
    pub fn plane(size: [f64; 2], divisions: u32) -> Mesh {
        let d = divisions.max(1) as usize;
        let mut positions = Vec::with_capacity((d + 1) * (d + 1));
        for k in 0..=d {
            for i in 0..=d {
                let (s, t) = (i as f64 / d as f64, k as f64 / d as f64);
                positions.push([(s - 0.5) * size[0], 0.0, (t - 0.5) * size[1]]);
            }
        }
        let idx = |i: usize, k: usize| (k * (d + 1) + i) as u32;
        let mut faces = Vec::with_capacity(d * d);
        for k in 0..d {
            for i in 0..d {
                let (u0, u1) = (i as f32 / d as f32, (i + 1) as f32 / d as f32);
                let (v0, v1) = (k as f32 / d as f32, (k + 1) as f32 / d as f32);
                // CCW seen from +Y: -X,-Z -> -X,+Z -> +X,+Z -> +X,-Z.
                faces.push(Face {
                    indices: vec![idx(i, k), idx(i, k + 1), idx(i + 1, k + 1), idx(i + 1, k)],
                    uvs: vec![[u0, v0], [u0, v1], [u1, v1], [u1, v0]],
                    tag: Some("top".into()),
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

    /// Copy with every vertex transformed by `m`. A mirroring transform (negative
    /// determinant) reverses face winding so normals still point outwards.
    pub fn transformed(&self, m: &DMat4) -> Mesh {
        let positions = self
            .positions
            .iter()
            .map(|p| m.transform_point3(DVec3::from_array(*p)).to_array())
            .collect();
        let mut faces = self.faces.clone();
        if m.determinant() < 0.0 {
            for f in &mut faces {
                f.indices.reverse();
                f.uvs.reverse();
            }
        }
        Mesh {
            positions,
            faces,
            colors: self.colors.clone(),
            smooth_deg: None,
        }
    }

    /// Distinct face tags, sorted.
    pub fn tags(&self) -> Vec<String> {
        let set: BTreeSet<&str> = self.faces.iter().filter_map(|f| f.tag.as_deref()).collect();
        set.into_iter().map(str::to_owned).collect()
    }

    /// Newell normal of face `fi` (unit length, or zero for a degenerate face).
    pub fn face_normal(&self, fi: usize) -> DVec3 {
        let f = &self.faces[fi];
        let mut n = DVec3::ZERO;
        for i in 0..f.indices.len() {
            let a = DVec3::from_array(self.positions[f.indices[i] as usize]);
            let b =
                DVec3::from_array(self.positions[f.indices[(i + 1) % f.indices.len()] as usize]);
            n += DVec3::new(
                (a.y - b.y) * (a.z + b.z),
                (a.z - b.z) * (a.x + b.x),
                (a.x - b.x) * (a.y + b.y),
            );
        }
        n.normalize_or_zero()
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
        let boundary_edges = directed
            .keys()
            .filter(|&&(a, b)| !directed.contains_key(&(b, a)))
            .count();
        let genus = closed_manifold.then(|| {
            // Euler characteristic per closed part: V - E + F = 2 - 2g.
            let mut parent: Vec<u32> = (0..self.positions.len() as u32).collect();
            fn find(p: &mut [u32], mut x: u32) -> u32 {
                while p[x as usize] != x {
                    p[x as usize] = p[p[x as usize] as usize];
                    x = p[x as usize];
                }
                x
            }
            let mut used = vec![false; self.positions.len()];
            for &(a, b) in directed.keys() {
                used[a as usize] = true;
                used[b as usize] = true;
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                if ra != rb {
                    parent[ra as usize] = rb;
                }
            }
            let v = used.iter().filter(|&&u| u).count() as i64;
            let parts = (0..self.positions.len() as u32)
                .filter(|&i| used[i as usize] && find(&mut parent, i) == i)
                .count() as i64;
            let e = directed.len() as i64 / 2;
            let f = self.faces.iter().filter(|f| f.indices.len() >= 3).count() as i64;
            (2 * parts - (v - e + f)) / 2
        });
        TopologyInfo {
            vertices: self.positions.len(),
            faces: self.faces.len(),
            triangles: self.triangle_count(),
            closed_manifold,
            boundary_edges,
            genus,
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

    /// Cloth that will tear has its points double where it does. Until they part they are shaded
    /// as one: for each that lies on another, which.
    fn still_whole(&self) -> HashMap<u32, u32> {
        let torn = self
            .faces
            .iter()
            .filter(|f| f.tag.as_deref() == Some("torn"));
        let mut first: HashMap<[u64; 3], u32> = HashMap::new();
        let mut out = HashMap::new();
        for &i in torn.flat_map(|f| &f.indices) {
            let one = *first
                .entry(self.positions[i as usize].map(f64::to_bits))
                .or_insert(i);
            if one != i {
                out.insert(i, one);
            }
        }
        out
    }

    /// Triangulate into the drawing form. Corner normals are smoothed across faces that
    /// meet at less than [`AUTO_SMOOTH_DEG`] (angle-weighted), so cylinders look round
    /// while box edges stay sharp. Beside a bevel, flat faces keep their own normal. Concave faces are ear-clipped.
    pub fn to_draw_mesh(&self) -> DrawMesh {
        let normals: Vec<DVec3> = (0..self.faces.len()).map(|i| self.face_normal(i)).collect();
        // Angle-weighted face normals around each vertex.
        let mut around: Vec<Vec<(u32, DVec3)>> = vec![Vec::new(); self.positions.len()];
        let same = self.still_whole();
        let at = |i: u32| same.get(&i).copied().unwrap_or(i) as usize;
        for (fi, f) in self.faces.iter().enumerate() {
            let k = f.indices.len();
            if k < 3 {
                continue;
            }
            for c in 0..k {
                let p = DVec3::from_array(self.positions[f.indices[c] as usize]);
                let a = DVec3::from_array(self.positions[f.indices[(c + k - 1) % k] as usize]);
                let b = DVec3::from_array(self.positions[f.indices[(c + 1) % k] as usize]);
                let w = (a - p).angle_between(b - p);
                if w.is_finite() {
                    around[at(f.indices[c])].push((fi as u32, normals[fi] * w));
                }
            }
        }
        let cos_limit = match self.smooth_deg {
            None => AUTO_SMOOTH_DEG.to_radians().cos(),
            Some(d) if d >= 180.0 => -2.0,
            // Halves of one flat face are never quite level.
            Some(d) => f64::from(d).to_radians().cos().min(1.0 - 1e-7),
        };
        let tag = |f: usize| {
            let t = self.faces[f].tag.as_deref()?;
            Some(t.strip_prefix(APART).unwrap_or(t))
        };
        let cloth =
            |f: usize| matches!(tag(f), Some("cloth" | "torn" | "liquid" | "hair" | "bark"));
        let mut out = DrawMesh::default();
        for (fi, f) in self.faces.iter().enumerate() {
            let apart = f.tag.as_ref().is_some_and(|t| t.starts_with(APART));
            if f.indices.len() < 3 || apart {
                continue;
            }
            let nf = normals[fi];
            let pts: Vec<DVec3> = f
                .indices
                .iter()
                .map(|&i| DVec3::from_array(self.positions[i as usize]))
                .collect();
            let base = out.positions.len() as u32;
            for (k, p) in pts.iter().enumerate() {
                // Where a bevel meets other faces it follows them, so flat faces stay flat.
                let (mut n, mut bevels) = (DVec3::ZERO, DVec3::ZERO);
                for (gi, wn) in &around[at(f.indices[k])] {
                    let gi = *gi as usize;
                    if gi == fi || normals[gi].dot(nf) >= cos_limit || (cloth(gi) && cloth(fi)) {
                        if tag(gi) == Some("bevel") {
                            bevels += *wn;
                        } else {
                            n += *wn;
                        }
                    }
                }
                if n.length_squared() == 0.0 {
                    n = bevels;
                }
                let n = if tag(fi) == Some("grass") {
                    // Lit as the ground it grows on, whose way up is in its uv.
                    let [x, z] = f.uvs.get(k).copied().unwrap_or_default();
                    let y = (1.0 - x * x - z * z).max(0.0).sqrt();
                    let up = DVec3::new(x.into(), y.into(), z.into());
                    (up + nf * (0.35 * nf.dot(up).signum())).normalize_or(DVec3::Y)
                } else if n.length_squared() > 0.0 {
                    n.normalize()
                } else {
                    nf
                };
                out.positions.push(p.as_vec3().to_array());
                out.source_vertex.push(f.indices[k]);
                out.normals.push(n.as_vec3().to_array());
                if let Some(c) = self.colors.get(f.indices[k] as usize) {
                    out.colors.push(*c);
                }
                out.uvs.push(f.uvs.get(k).copied().unwrap_or([0.0, 0.0]));
            }
            for t in triangulate_polygon(&pts, nf) {
                out.indices
                    .extend_from_slice(&[base + t[0], base + t[1], base + t[2]]);
                out.triangle_face.push(fi as u32);
            }
        }
        out
    }
}

/// Begins the tag of faces that are not drawn with a mesh but shade what is beside them: they
/// belong to the same surface and are drawn with another material. No tag of a scene has it.
pub const APART: char = '\n';

/// Indexed triangle mesh for drawing and export (f32, one vertex per face corner).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrawMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Linear RGB per draw vertex, or empty.
    pub colors: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// Source face of each triangle (for picking and selectors).
    pub triangle_face: Vec<u32>,
    /// Source mesh vertex of each draw vertex (for per-vertex data such as skin weights).
    pub source_vertex: Vec<u32>,
}

impl DrawMesh {
    /// Leaves one of each set of equal vertices. Returns the vertex each that is left was.
    pub fn weld(&mut self) -> Vec<u32> {
        let bits = |v: &[f32]| -> u64 {
            let two = |a: f32, b: f32| u64::from(a.to_bits()) << 32 | u64::from(b.to_bits());
            two(v[0], v[1])
        };
        let mut seen: HashMap<(u32, u64, u32, u64), u32> = HashMap::new();
        let mut kept: Vec<u32> = Vec::new();
        let map: Vec<u32> = (0..self.positions.len())
            .map(|i| {
                let n = &self.normals[i];
                let key = (
                    self.source_vertex[i],
                    bits(&n[..2]),
                    n[2].to_bits(),
                    bits(&self.uvs[i]),
                );
                *seen.entry(key).or_insert_with(|| {
                    kept.push(i as u32);
                    kept.len() as u32 - 1
                })
            })
            .collect();
        self.pick(&kept);
        for i in &mut self.indices {
            *i = map[*i as usize];
        }
        kept
    }

    /// Only these vertices; the triangles are left as they are.
    pub fn pick(&mut self, kept: &[u32]) {
        fn some<T: Copy>(all: &mut Vec<T>, kept: &[u32]) {
            if !all.is_empty() {
                *all = kept.iter().map(|i| all[*i as usize]).collect();
            }
        }
        some(&mut self.positions, kept);
        some(&mut self.normals, kept);
        some(&mut self.uvs, kept);
        some(&mut self.colors, kept);
        some(&mut self.source_vertex, kept);
    }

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

    fn outward(m: &Mesh) -> bool {
        // Every face normal points away from the origin (all these shapes are star-shaped
        // about it, except the torus, which is checked against its tube centre).
        (0..m.faces.len()).all(|fi| {
            let f = &m.faces[fi];
            let c = f
                .indices
                .iter()
                .map(|&i| DVec3::from_array(m.positions[i as usize]))
                .sum::<DVec3>()
                / f.indices.len() as f64;
            m.face_normal(fi).dot(c) > 0.0
        })
    }

    #[test]
    fn pictures_stand_upright_on_a_box() {
        let m = Mesh::cuboid([1.0; 3]);
        for f in &m.faces {
            let p: Vec<_> = f.indices.iter().map(|i| m.positions[*i as usize]).collect();
            let along = |k: usize| {
                let of = |on: f32| {
                    let c = (0..4).filter(|c| f.uvs[*c][k] == on);
                    let s = c.fold([0.0; 3], |s, c| [0, 1, 2].map(|a| s[a] + p[c][a] / 2.0));
                    glam::DVec3::from_array(s)
                };
                of(1.0) - of(0.0)
            };
            let (right, down) = (along(0), along(1));
            let mid = p
                .iter()
                .fold(glam::DVec3::ZERO, |s, p| s + glam::DVec3::from_array(*p));
            // Not mirrored: right, up and out are as they should be.
            assert!(right.cross(-down).dot(mid) > 0.0, "{:?}", f.tag);
            match f.tag.as_deref() {
                Some("top") => assert_eq!(down, glam::DVec3::Z),
                Some("bottom") => assert_eq!(right, glam::DVec3::X),
                _ => assert_eq!(down, -glam::DVec3::Y, "{:?}", f.tag),
            }
        }
    }

    #[test]
    fn new_primitives_are_closed_outward_and_measure_right() {
        use std::f64::consts::PI;
        let s = Mesh::uv_sphere(1.0, 64, 32);
        let t = s.topology();
        assert!(t.closed_manifold && t.boundary_edges == 0 && t.genus == Some(0));
        assert!(outward(&s));
        let v = s.volume();
        assert!((v - 4.0 / 3.0 * PI).abs() / v < 0.02, "sphere volume {v}");

        let c = Mesh::frustum(0.5, 0.0, 2.0, 48, 1);
        let t = c.topology();
        assert!(t.closed_manifold && t.genus == Some(0));
        let v = c.volume();
        let want = PI * 0.25 * 2.0 / 3.0;
        assert!((v - want).abs() / want < 0.01, "cone volume {v}");
        let f = Mesh::frustum(0.5, 0.25, 1.0, 48, 3);
        assert!(f.topology().closed_manifold);
        let want = PI * 1.0 / 3.0 * (0.25 + 0.125 + 0.0625);
        assert!((f.volume() - want).abs() / want < 0.01);
        assert!(outward(&Mesh::frustum(0.5, 0.0, 0.5, 8, 2)));

        let to = Mesh::torus(1.0, 0.25, 48, 24);
        let t = to.topology();
        assert!(t.closed_manifold && t.genus == Some(1));
        let want = 2.0 * PI * PI * 1.0 * 0.0625;
        assert!(
            (to.volume() - want).abs() / want < 0.02,
            "torus {}",
            to.volume()
        );

        let p = Mesh::plane([2.0, 4.0], 3);
        assert_eq!(p.faces.len(), 9);
        assert!((0..9).all(|i| p.face_normal(i).y > 0.99));
        let (lo, hi) = p.to_draw_mesh().bounds_f32();
        assert_eq!((lo, hi), ([-1.0, 0.0, -2.0], [1.0, 0.0, 2.0]));
    }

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
    fn ringed_cylinder_is_closed_and_maps_draw_vertices() {
        let m = Mesh::cylinder_rings(0.1, 2.0, 12, 8);
        let t = m.topology();
        assert!(t.closed_manifold);
        assert_eq!(t.vertices, 12 * 9);
        assert_eq!(t.genus, Some(0));
        let area = 0.5 * 12.0 * 0.01 * (std::f64::consts::TAU / 12.0).sin();
        assert!((m.volume() - area * 2.0).abs() < 1e-12);
        let d = m.to_draw_mesh();
        assert_eq!(d.source_vertex.len(), d.positions.len());
        for (dv, &sv) in d.source_vertex.iter().enumerate() {
            let p = m.positions[sv as usize];
            assert_eq!(d.positions[dv], [p[0] as f32, p[1] as f32, p[2] as f32]);
        }
        assert_eq!(
            Mesh::cylinder_rings(0.1, 2.0, 12, 1),
            Mesh::cylinder(0.1, 2.0, 12)
        );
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

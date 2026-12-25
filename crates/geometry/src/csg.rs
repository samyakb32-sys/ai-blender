//! Solid booleans behind the [`CsgKernel`] trait.
//!
//! A kernel only sees triangle soups (positions + indices) and returns one. Face
//! provenance is recovered afterwards, independently of the kernel: every result
//! triangle lies in the plane of the input face it came from (kernels never move input
//! geometry, they only split it), so it is matched to the input face whose plane holds
//! all three of its vertices and whose polygon contains its centroid. The result
//! triangle then inherits that face's tag and its UVs (evaluated through the face's
//! affine UV map), whichever kernel produced it.
//!
//! Kernels are cargo features of this crate, both on by default: `csg-manifold`
//! (Manifold through C++ FFI, Apache-2.0; needs cmake and a C++17 compiler, and its
//! build script fetches Manifold's sources) and `csg-boolmesh` (pure Rust, MPL-2.0).
//! Manifold is used when built; `E3_CSG_KERNEL=boolmesh` selects the other.

use crate::{triangulate_polygon, Face, Mesh};
use glam::{DVec2, DVec3};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolOp {
    Union,
    Difference,
    Intersection,
}

/// Indexed triangles, as exchanged with a kernel.
#[derive(Debug, Clone, Default)]
pub struct Tris {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// A boolean engine. Implementations must be deterministic: the same inputs give the
/// same triangles, in the same order.
pub trait CsgKernel: Send + Sync {
    /// Short name, e.g. `manifold`.
    fn name(&self) -> &'static str;
    /// Version string, part of the geometry cache key.
    fn version(&self) -> &'static str;
    /// `base op tools`: union of all, base minus every tool, or base intersected with
    /// every tool. Inputs are closed and consistently wound.
    fn run(&self, op: BoolOp, base: &Tris, tools: &[Tris]) -> Result<Tris, String>;
}

/// Kernels compiled into this build, default first.
pub fn kernels() -> Vec<&'static dyn CsgKernel> {
    let all: [Option<&'static dyn CsgKernel>; 2] = [
        #[cfg(feature = "csg-manifold")]
        Some(&manifold_kernel::Manifold),
        #[cfg(not(feature = "csg-manifold"))]
        None,
        #[cfg(feature = "csg-boolmesh")]
        Some(&boolmesh_kernel::Boolmesh),
        #[cfg(not(feature = "csg-boolmesh"))]
        None,
    ];
    all.into_iter().flatten().collect()
}

/// The kernel named by `E3_CSG_KERNEL`, else the first compiled in.
pub fn default_kernel() -> Option<&'static dyn CsgKernel> {
    let all = kernels();
    if let Ok(name) = std::env::var("E3_CSG_KERNEL") {
        if let Some(k) = all.iter().find(|k| k.name() == name.trim()) {
            return Some(*k);
        }
    }
    all.first().copied()
}

#[derive(Debug, Clone, PartialEq)]
pub enum CsgError {
    /// No kernel was compiled into this build.
    NoKernel,
    /// Operand `index` (0 = base) is not a closed manifold mesh.
    NotClosed { index: usize },
    /// The kernel failed.
    Kernel(String),
    /// The result has no triangles.
    Empty,
}

impl std::fmt::Display for CsgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CsgError::NoKernel => write!(f, "no boolean kernel in this build"),
            CsgError::NotClosed { index } => write!(
                f,
                "operand {index} is not a closed manifold mesh; booleans need solids"
            ),
            CsgError::Kernel(m) => write!(f, "boolean kernel failed: {m}"),
            CsgError::Empty => write!(f, "the result is empty"),
        }
    }
}

/// One input of [`boolean`], already placed in the result's frame.
pub struct Operand<'a> {
    pub mesh: &'a Mesh,
    /// Replaces the tags of this operand's faces in the result.
    pub tag: Option<&'a str>,
}

pub fn to_tris(mesh: &Mesh) -> Tris {
    let mut triangles = Vec::with_capacity(mesh.triangle_count());
    for (fi, f) in mesh.faces.iter().enumerate() {
        if f.indices.len() < 3 {
            continue;
        }
        let pts: Vec<DVec3> = f
            .indices
            .iter()
            .map(|&i| DVec3::from_array(mesh.positions[i as usize]))
            .collect();
        for t in triangulate_polygon(&pts, mesh.face_normal(fi)) {
            triangles.push(t.map(|c| f.indices[c as usize]));
        }
    }
    Tris {
        positions: mesh.positions.clone(),
        triangles,
    }
}

/// Run `op` on closed meshes and rebuild a tagged, UV-mapped [`Mesh`] (one triangle per
/// face) from the kernel's output.
pub fn boolean(
    kernel: &dyn CsgKernel,
    op: BoolOp,
    base: Operand,
    tools: &[Operand],
) -> Result<Mesh, CsgError> {
    let all: Vec<&Operand> = std::iter::once(&base).chain(tools.iter()).collect();
    for (i, o) in all.iter().enumerate() {
        if !o.mesh.topology().closed_manifold {
            return Err(CsgError::NotClosed { index: i });
        }
    }
    // Disjoint intersection: empty without asking the kernel.
    if op == BoolOp::Intersection {
        let b = base.mesh.local_bounds();
        let disjoint = tools.iter().any(|t| {
            let o = t.mesh.local_bounds();
            o.min.cmpgt(b.max).any() || o.max.cmplt(b.min).any()
        });
        if disjoint {
            return Err(CsgError::Empty);
        }
    }
    let base_t = to_tris(base.mesh);
    let tool_t: Vec<Tris> = tools.iter().map(|o| to_tris(o.mesh)).collect();
    let out = kernel.run(op, &base_t, &tool_t).map_err(CsgError::Kernel)?;
    if out.triangles.is_empty() {
        return Err(CsgError::Empty);
    }
    let sources = Sources::new(&all, op);
    Ok(sources.attribute(&out))
}

struct Src {
    normal: DVec3,
    d: f64,
    u: DVec3,
    v: DVec3,
    poly: Vec<DVec2>,
    /// Affine UV map from plane coordinates: uv = a * (pu, pv, 1).
    uv: [[f64; 3]; 2],
    tag: Option<String>,
}

struct Sources {
    srcs: Vec<Src>,
    grid: HashMap<[i32; 3], Vec<u32>>,
    origin: DVec3,
    cell: f64,
    tol: f64,
}

impl Sources {
    fn new(all: &[&Operand], op: BoolOp) -> Sources {
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = DVec3::splat(f64::NEG_INFINITY);
        for o in all {
            for p in &o.mesh.positions {
                lo = lo.min(DVec3::from_array(*p));
                hi = hi.max(DVec3::from_array(*p));
            }
        }
        let diag = (hi - lo).length().max(1e-12);
        let tol = 1e-7 * diag;
        let cell = diag / 32.0;
        let mut s = Sources {
            srcs: Vec::new(),
            grid: HashMap::new(),
            origin: lo,
            cell,
            tol,
        };
        for (oi, o) in all.iter().enumerate() {
            // Tools of a difference end up inside out in the result.
            let flip = oi > 0 && op == BoolOp::Difference;
            for (fi, f) in o.mesh.faces.iter().enumerate() {
                if f.indices.len() < 3 {
                    continue;
                }
                let mut n = o.mesh.face_normal(fi);
                if n == DVec3::ZERO {
                    continue;
                }
                let pts: Vec<DVec3> = f
                    .indices
                    .iter()
                    .map(|&i| DVec3::from_array(o.mesh.positions[i as usize]))
                    .collect();
                let u = n.any_orthonormal_vector();
                let v = n.cross(u);
                let poly: Vec<DVec2> = pts.iter().map(|p| DVec2::new(p.dot(u), p.dot(v))).collect();
                let uvs: Vec<[f32; 2]> = (0..pts.len())
                    .map(|c| f.uvs.get(c).copied().unwrap_or([0.0, 0.0]))
                    .collect();
                let uv = affine_uv(&poly, &uvs);
                let d = n.dot(pts[0]);
                let (mut flo, mut fhi) = (pts[0], pts[0]);
                for p in &pts {
                    flo = flo.min(*p);
                    fhi = fhi.max(*p);
                }
                let tag = o.tag.map(str::to_owned).or_else(|| f.tag.clone());
                let (u, v, poly, d) = if flip {
                    n = -n;
                    (u, v, poly, -d)
                } else {
                    (u, v, poly, d)
                };
                let id = s.srcs.len() as u32;
                s.srcs.push(Src {
                    normal: n,
                    d,
                    u,
                    v,
                    poly,
                    uv,
                    tag,
                });
                let (a, b) = (
                    s.cell_of(flo - DVec3::splat(tol)),
                    s.cell_of(fhi + DVec3::splat(tol)),
                );
                for x in a[0]..=b[0] {
                    for y in a[1]..=b[1] {
                        for z in a[2]..=b[2] {
                            s.grid.entry([x, y, z]).or_default().push(id);
                        }
                    }
                }
            }
        }
        s
    }

    fn cell_of(&self, p: DVec3) -> [i32; 3] {
        let c = ((p - self.origin) / self.cell).floor();
        [c.x as i32, c.y as i32, c.z as i32]
    }

    fn attribute(&self, out: &Tris) -> Mesh {
        let mut faces = Vec::with_capacity(out.triangles.len());
        for t in &out.triangles {
            let p = t.map(|i| DVec3::from_array(out.positions[i as usize]));
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let c = (p[0] + p[1] + p[2]) / 3.0;
            let found = self.find(&p, n, c);
            let (tag, uvs) = match found {
                Some(s) => {
                    let s = &self.srcs[s as usize];
                    let uvs = p
                        .iter()
                        .map(|q| {
                            let (a, b) = (q.dot(s.u), q.dot(s.v));
                            [
                                (s.uv[0][0] * a + s.uv[0][1] * b + s.uv[0][2]) as f32,
                                (s.uv[1][0] * a + s.uv[1][1] * b + s.uv[1][2]) as f32,
                            ]
                        })
                        .collect();
                    (s.tag.clone(), uvs)
                }
                None => (None, vec![[0.0, 0.0]; 3]),
            };
            faces.push(Face {
                indices: t.to_vec(),
                uvs,
                tag,
            });
        }
        Mesh {
            positions: out.positions.clone(),
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// The source face holding triangle `p`: same orientation, all three vertices on its
    /// plane, centroid inside its polygon. Falls back to the plane match alone.
    fn find(&self, p: &[DVec3; 3], n: DVec3, c: DVec3) -> Option<u32> {
        let list = self.grid.get(&self.cell_of(c))?;
        let mut plane_only = None;
        for &id in list {
            let s = &self.srcs[id as usize];
            if s.normal.dot(n) <= 0.0 && n != DVec3::ZERO {
                continue;
            }
            if p.iter().any(|q| (s.normal.dot(*q) - s.d).abs() > self.tol) {
                continue;
            }
            let q = DVec2::new(c.dot(s.u), c.dot(s.v));
            if point_in_polygon(q, &s.poly, self.tol) {
                return Some(id);
            }
            plane_only.get_or_insert(id);
        }
        plane_only
    }
}

/// Affine map from plane coordinates to UV through the widest corner triangle.
fn affine_uv(poly: &[DVec2], uvs: &[[f32; 2]]) -> [[f64; 3]; 2] {
    let n = poly.len();
    let mut best = (0.0, 1, 2);
    for i in 1..n {
        for j in i + 1..n {
            let a = (poly[i] - poly[0]).perp_dot(poly[j] - poly[0]).abs();
            if a > best.0 {
                best = (a, i, j);
            }
        }
    }
    let (_, i, j) = best;
    if best.0 == 0.0 {
        return [[0.0; 3]; 2];
    }
    let (e1, e2) = (poly[i] - poly[0], poly[j] - poly[0]);
    let det = e1.perp_dot(e2);
    let mut out = [[0.0; 3]; 2];
    for k in 0..2 {
        let (t0, t1, t2) = (uvs[0][k] as f64, uvs[i][k] as f64, uvs[j][k] as f64);
        // Solve uv = t0 + a*(t1-t0) + b*(t2-t0) where (a, b) are e1/e2 coordinates.
        let (d1, d2) = (t1 - t0, t2 - t0);
        // a = perp(q - p0, e2)/det, b = perp(e1, q - p0)/det, expanded as linear in q.
        let ax = e2.y / det;
        let ay = -e2.x / det;
        let bx = -e1.y / det;
        let by = e1.x / det;
        let gx = d1 * ax + d2 * bx;
        let gy = d1 * ay + d2 * by;
        out[k] = [gx, gy, t0 - gx * poly[0].x - gy * poly[0].y];
    }
    out
}

fn point_in_polygon(q: DVec2, poly: &[DVec2], tol: f64) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        // On an edge (within tolerance) counts as inside.
        let ab = b - a;
        let t = ((q - a).dot(ab) / ab.length_squared().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
        if (a + ab * t).distance(q) <= tol {
            return true;
        }
        if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

#[cfg(feature = "csg-boolmesh")]
mod boolmesh_kernel {
    use super::{BoolOp, CsgKernel, Tris};
    use boolmesh::prelude::{compute_boolean, Manifold, OpType};

    pub struct Boolmesh;

    fn load(t: &Tris) -> Result<Manifold, String> {
        let pos: Vec<f64> = t.positions.iter().flatten().copied().collect();
        let idx: Vec<usize> = t.triangles.iter().flatten().map(|&i| i as usize).collect();
        Manifold::new(&pos, &idx)
    }

    /// boolmesh reports an empty result as an error; map that to `None`.
    fn apply(a: &Manifold, b: &Manifold, kind: OpType) -> Result<Option<Manifold>, String> {
        match compute_boolean(a, b, kind) {
            Ok(m) => Ok(Some(m)),
            Err(e) if e.contains("empty") => Ok(None),
            Err(e) => Err(e),
        }
    }

    impl CsgKernel for Boolmesh {
        fn name(&self) -> &'static str {
            "boolmesh"
        }
        fn version(&self) -> &'static str {
            "0.2.3"
        }
        fn run(&self, op: BoolOp, base: &Tris, tools: &[Tris]) -> Result<Tris, String> {
            let mut acc = load(base)?;
            if !tools.is_empty() {
                match op {
                    BoolOp::Intersection => {
                        for t in tools {
                            match apply(&acc, &load(t)?, OpType::Intersect)? {
                                Some(m) => acc = m,
                                None => return Ok(Tris::default()),
                            }
                        }
                    }
                    _ => {
                        // Union the tools pairwise (balanced), then one op with the base:
                        // measured ~2x faster than subtracting tools one by one.
                        let mut level: Vec<Manifold> =
                            tools.iter().map(load).collect::<Result<_, _>>()?;
                        while level.len() > 1 {
                            let mut next = Vec::with_capacity(level.len().div_ceil(2));
                            let mut it = level.into_iter();
                            while let Some(a) = it.next() {
                                match it.next() {
                                    Some(b) => next.push(compute_boolean(&a, &b, OpType::Add)?),
                                    None => next.push(a),
                                }
                            }
                            level = next;
                        }
                        let t = level.pop().expect("one tool union");
                        let kind = if op == BoolOp::Union {
                            OpType::Add
                        } else {
                            OpType::Subtract
                        };
                        match apply(&acc, &t, kind)? {
                            Some(m) => acc = m,
                            None => return Ok(Tris::default()),
                        }
                    }
                }
            }
            let positions = acc.ps.iter().map(|v| [v.x, v.y, v.z]).collect();
            let idx: Vec<u32> = acc.hs.iter().map(|h| h.tail as u32).collect();
            let triangles = idx.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
            Ok(Tris {
                positions,
                triangles,
            })
        }
    }
}

#[cfg(feature = "csg-manifold")]
mod manifold_kernel {
    use super::{BoolOp, CsgKernel, Tris};
    use manifold3d::{Manifold as M, OpType};

    pub struct Manifold;

    fn load(t: &Tris) -> Result<M, String> {
        let pos: Vec<f64> = t.positions.iter().flatten().copied().collect();
        let idx: Vec<u64> = t.triangles.iter().flatten().map(|&i| i as u64).collect();
        M::from_mesh_f64(&pos, 3, &idx).map_err(|e| e.to_string())
    }

    impl CsgKernel for Manifold {
        fn name(&self) -> &'static str {
            "manifold"
        }
        fn version(&self) -> &'static str {
            "4.0.0"
        }
        fn run(&self, op: BoolOp, base: &Tris, tools: &[Tris]) -> Result<Tris, String> {
            let mut all = vec![load(base)?];
            for t in tools {
                all.push(load(t)?);
            }
            let r = match op {
                BoolOp::Union => M::batch_boolean(&all, OpType::Add),
                BoolOp::Difference => M::batch_boolean(&all, OpType::Subtract),
                BoolOp::Intersection => M::batch_boolean(&all, OpType::Intersect),
            };
            r.status().map_err(|e| e.to_string())?;
            let (p, n, i) = r.to_mesh_f64();
            Ok(Tris {
                positions: p.chunks_exact(n).map(|c| [c[0], c[1], c[2]]).collect(),
                triangles: i
                    .chunks_exact(3)
                    .map(|c| [c[0] as u32, c[1] as u32, c[2] as u32])
                    .collect(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DMat4;

    /// The 20-hole plate of the design's plate20 case.
    pub(crate) fn plate20(kernel: &dyn CsgKernel) -> Mesh {
        let plate = Mesh::cuboid([1.0, 0.05, 0.8]);
        let hole = Mesh::cylinder(0.03, 0.1, 32);
        let cutters: Vec<Mesh> = (0..20)
            .map(|i| {
                let (x, z) = (-0.3 + 0.15 * (i % 5) as f64, -0.225 + 0.15 * (i / 5) as f64);
                hole.transformed(&DMat4::from_translation(DVec3::new(x, 0.0, z)))
            })
            .collect();
        let tools: Vec<Operand> = cutters
            .iter()
            .map(|m| Operand {
                mesh: m,
                tag: Some("hole"),
            })
            .collect();
        boolean(
            kernel,
            BoolOp::Difference,
            Operand {
                mesh: &plate,
                tag: None,
            },
            &tools,
        )
        .unwrap()
    }

    #[test]
    fn plate20_with_every_kernel() {
        let ngon = 0.5 * 32.0 * 0.03f64.powi(2) * (std::f64::consts::TAU / 32.0).sin();
        let expect = 0.04 - 20.0 * ngon * 0.05;
        assert!(!kernels().is_empty(), "build has a kernel");
        for k in kernels() {
            let m = plate20(k);
            let t = m.topology();
            assert!(t.closed_manifold, "{}", k.name());
            assert_eq!(t.genus, Some(20), "{}", k.name());
            assert!(
                (m.volume() - expect).abs() < 1e-12,
                "{} {}",
                k.name(),
                m.volume()
            );
            // Provenance: hole walls tagged, plate faces keep theirs, nothing untagged.
            assert_eq!(
                m.tags(),
                vec!["back", "bottom", "front", "hole", "left", "right", "top"],
                "{}",
                k.name()
            );
            assert!(m.faces.iter().all(|f| f.tag.is_some()));
            // Hole walls face the hole axis (inwards), so normals point to the centre.
            for (fi, f) in m.faces.iter().enumerate() {
                if f.tag.as_deref() == Some("top") {
                    assert!(m.face_normal(fi).y > 0.999);
                }
                if f.tag.as_deref() == Some("hole") {
                    assert!(m.face_normal(fi).y.abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn uvs_survive_a_cut() {
        for k in kernels() {
            let b = Mesh::cuboid([1.0; 3]);
            let c = Mesh::cuboid([0.5, 2.0, 0.5]);
            let m = boolean(
                k,
                BoolOp::Difference,
                Operand {
                    mesh: &b,
                    tag: None,
                },
                &[Operand {
                    mesh: &c,
                    tag: Some("cut"),
                }],
            )
            .unwrap();
            assert!(m.tags().contains(&"cut".to_string()));
            // A point on the front face (+Z) keeps the box's front UV mapping: u = x + 0.5.
            for f in m.faces.iter().filter(|f| f.tag.as_deref() == Some("front")) {
                for (c, &i) in f.indices.iter().enumerate() {
                    let x = m.positions[i as usize][0];
                    assert!(
                        (f.uvs[c][0] as f64 - (x + 0.5)).abs() < 1e-6,
                        "{} x={x} uv={:?} pos={:?}",
                        k.name(),
                        f.uvs[c],
                        m.positions[i as usize]
                    );
                }
            }
        }
    }
}

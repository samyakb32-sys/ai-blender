//! Breaking a solid into pieces: every point of it belongs to the nearest of some seeds, so
//! the pieces are flat where they meet and fit together again exactly.

use crate::csg::{self, BoolOp, CsgError, CsgKernel, Operand};
use crate::noise::random;
use crate::{par, triangulate_polygon, Face, Mesh};
use glam::DVec3;

/// Tag of the faces where it broke.
pub const INSIDE: &str = "inside";

/// Where the pieces are, and how they are shaped.
#[derive(Debug, Clone, PartialEq)]
pub struct Cracks {
    pub pieces: usize,
    pub seed: u64,
    /// Pieces get smaller towards here.
    pub around: Option<DVec3>,
    /// How much longer pieces are along each axis: splinters.
    pub stretch: DVec3,
}

struct Solid {
    triangles: Vec<[DVec3; 3]>,
    /// Areas added up.
    areas: Vec<f64>,
}

impl Solid {
    fn new(mesh: &Mesh) -> Solid {
        let mut triangles = Vec::with_capacity(mesh.triangle_count());
        for (i, f) in mesh.faces.iter().enumerate() {
            let at = |k: &u32| DVec3::from_array(mesh.positions[*k as usize]);
            let points: Vec<DVec3> = f.indices.iter().map(at).collect();
            let cut = triangulate_polygon(&points, mesh.face_normal(i));
            triangles.extend(cut.iter().map(|t| t.map(|k| points[k as usize])));
        }
        let mut sum = 0.0;
        let areas = triangles.iter().map(|[a, b, c]| {
            sum += (*b - *a).cross(*c - *a).length();
            sum
        });
        Solid {
            areas: areas.collect(),
            triangles,
        }
    }

    /// Whether a ray upwards leaves it an odd number of times.
    fn holds(&self, p: DVec3) -> bool {
        let mut odd = false;
        for [a, b, c] in &self.triangles {
            let side = |a: &DVec3, b: &DVec3| (b.x - a.x) * (p.z - a.z) - (b.z - a.z) * (p.x - a.x);
            let (u, v, w) = (side(a, b), side(b, c), side(c, a));
            let inside = (u >= 0.0 && v >= 0.0 && w >= 0.0) || (u < 0.0 && v < 0.0 && w < 0.0);
            let sum = u + v + w;
            if inside && sum != 0.0 && (c.y * u + a.y * v + b.y * w) / sum > p.y {
                odd = !odd;
            }
        }
        odd
    }

    fn on_surface(&self, r: [f64; 3]) -> DVec3 {
        let total = self.areas.last().copied().unwrap_or(0.0);
        let i = self.areas.partition_point(|a| *a < r[0] * total);
        let [a, b, c] = self.triangles[i.min(self.triangles.len() - 1)];
        let (s, t) = (r[1].sqrt(), r[2]);
        a * (1.0 - s) + b * (s * (1.0 - t)) + c * (s * t)
    }
}

/// Points in the solid, one for each piece.
pub fn seeds(mesh: &Mesh, how: &Cracks) -> Vec<DVec3> {
    /// Triangles looked at to find points inside.
    const WORK: usize = 40_000_000;
    let solid = Solid::new(mesh);
    if solid.triangles.is_empty() {
        return Vec::new();
    }
    let b = mesh.local_bounds();
    let (span, size) = (b.max - b.min, (b.max - b.min).length());
    let mut tries = 0i64;
    let most = (WORK / solid.triangles.len()).clamp(200, 200_000) as i64;
    let mut one = |k: i64| -> DVec3 {
        let r = |n: i64, i: i64| random([k, n, i], how.seed);
        while tries < most {
            tries += 1;
            let n = tries;
            let mut p = b.min + span * DVec3::new(r(n, 0), r(n, 1), r(n, 2));
            if let Some(c) = how.around {
                // Half as far is eight times as likely.
                p = c + (p - c) * (0.08 + 0.92 * r(n, 3).powf(1.2));
            }
            if solid.holds(p) {
                return p;
            }
        }
        // Thin walls: their skin is as good.
        let mut best = (f64::INFINITY, DVec3::ZERO);
        for n in 0..if how.around.is_some() { 4 } else { 1 } {
            let p = solid.on_surface([r(-1 - n, 0), r(-1 - n, 1), r(-1 - n, 2)]);
            let far = how.around.map_or(0.0, |c| p.distance(c));
            if far < best.0 {
                best = (far, p);
            }
        }
        best.1
    };
    let mut out: Vec<DVec3> = Vec::with_capacity(how.pieces);
    let mut k = 0;
    while out.len() < how.pieces && k < how.pieces as i64 * 8 {
        // The one of two that is farther from the rest: fewer crumbs beside big blocks. Near
        // a blow the distance counts less, where many are wanted.
        let mut best = (-1.0, DVec3::ZERO);
        for _ in 0..2 {
            let p = one(k);
            k += 1;
            let near = out.iter().map(|q| ((p - *q) / how.stretch).length());
            let mut far = near.fold(size, f64::min);
            if let Some(c) = how.around {
                far /= p.distance(c) + 0.1 * size;
            }
            if far > best.0 {
                best = (far, p);
            }
        }
        if best.0 > size * 1e-6 {
            out.push(best.1);
        }
    }
    out
}

/// A convex solid while it is cut.
#[derive(Clone, Default)]
struct Cell {
    points: Vec<DVec3>,
    faces: Vec<Vec<u32>>,
}

impl Cell {
    fn block(lo: DVec3, hi: DVec3) -> Cell {
        let m = Mesh::cuboid((hi - lo).to_array());
        let mid = (lo + hi) / 2.0;
        Cell {
            points: m
                .positions
                .iter()
                .map(|p| mid + DVec3::from_array(*p))
                .collect(),
            faces: m.faces.into_iter().map(|f| f.indices).collect(),
        }
    }

    /// Keep what is behind a plane.
    fn cut(&mut self, normal: DVec3, d: f64) {
        let over: Vec<f64> = self.points.iter().map(|p| normal.dot(*p) - d).collect();
        if over.iter().all(|o| *o <= 0.0) {
            return;
        }
        let mut points: Vec<DVec3> = Vec::new();
        let mut kept = vec![u32::MAX; over.len()];
        for (i, p) in self
            .points
            .iter()
            .enumerate()
            .filter(|(i, _)| over[*i] <= 0.0)
        {
            kept[i] = points.len() as u32;
            points.push(*p);
        }
        let mut crossings: Vec<((u32, u32), u32)> = Vec::new();
        let mut faces = Vec::with_capacity(self.faces.len() + 1);
        // Edges of the new face, from corner to corner.
        let mut rim: Vec<(u32, u32)> = Vec::new();
        for f in &self.faces {
            let mut out = Vec::with_capacity(f.len() + 1);
            let (mut leaves, mut enters) = (None, None);
            for (k, &a) in f.iter().enumerate() {
                let b = f[(k + 1) % f.len()];
                let (oa, ob) = (over[a as usize], over[b as usize]);
                if oa <= 0.0 {
                    out.push(kept[a as usize]);
                }
                if (oa <= 0.0) == (ob <= 0.0) {
                    continue;
                }
                let key = (a.min(b), a.max(b));
                let at = crossings.iter().find(|c| c.0 == key).map(|c| c.1);
                let at = at.unwrap_or_else(|| {
                    let (i, j) = (key.0 as usize, key.1 as usize);
                    let t = over[i] / (over[i] - over[j]);
                    points.push(self.points[i].lerp(self.points[j], t));
                    let id = points.len() as u32 - 1;
                    crossings.push((key, id));
                    id
                });
                out.push(at);
                if oa <= 0.0 {
                    leaves = Some(at);
                } else {
                    enters = Some(at);
                }
            }
            if let (Some(a), Some(b)) = (leaves, enters) {
                rim.push((b, a));
            }
            if out.len() >= 3 {
                faces.push(out);
            }
        }
        if let Some(&(first, mut at)) = rim.first() {
            let mut cap = vec![first];
            while at != first && cap.len() <= rim.len() {
                cap.push(at);
                match rim.iter().find(|e| e.0 == at) {
                    Some(e) => at = e.1,
                    None => break,
                }
            }
            faces.push(cap);
        }
        *self = Cell { points, faces };
    }

    fn mesh(&self) -> Mesh {
        let mut mesh = Mesh {
            positions: self.points.iter().map(|p| p.to_array()).collect(),
            faces: Vec::with_capacity(self.faces.len()),
            colors: Vec::new(),
            smooth_deg: None,
        };
        for f in &self.faces {
            mesh.faces.push(Face {
                indices: f.clone(),
                uvs: Vec::new(),
                tag: None,
            });
            // Pictures lie on the break in metres.
            let i = mesh.faces.len() - 1;
            let u = mesh.face_normal(i).any_orthonormal_vector();
            let v = mesh.face_normal(i).cross(u);
            let at = |k: &u32| self.points[*k as usize];
            let uvs = f.iter().map(|k| [at(k).dot(u) as f32, at(k).dot(v) as f32]);
            mesh.faces[i].uvs = uvs.collect();
        }
        mesh
    }
}

/// The cell of each seed, reaching a little beyond the bounds.
fn cells(lo: DVec3, hi: DVec3, seeds: &[DVec3], stretch: DVec3) -> Vec<Cell> {
    let room = (hi - lo).length() * 0.0713;
    let (lo, hi) = (lo - DVec3::splat(room), hi + DVec3::splat(room * 1.093));
    par::map(seeds.len(), |i| {
        let mut c = Cell::block(lo, hi);
        let me = seeds[i] / stretch;
        let mut others: Vec<(f64, usize)> = (0..seeds.len())
            .filter(|j| *j != i)
            .map(|j| ((seeds[j] / stretch).distance_squared(me), j))
            .collect();
        others.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (far, j) in others {
            // Nothing beyond twice the farthest corner can cut it.
            let reach = c.points.iter().map(|p| (*p / stretch).distance_squared(me));
            if far > 4.0 * reach.fold(0.0, f64::max) {
                break;
            }
            // The same plane from both sides, to the last bit.
            let (a, b) = (i.min(j), i.max(j));
            let (pa, pb) = (seeds[a] / stretch, seeds[b] / stretch);
            let normal = (pb - pa) / stretch;
            let d = (pb - pa).dot((pa + pb) / 2.0);
            let sign = if i == a { 1.0 } else { -1.0 };
            c.cut(normal * sign, d * sign);
        }
        c
    })
}

/// The parts of a mesh that hang together by shared points.
pub fn islands(mesh: &Mesh) -> Vec<Mesh> {
    let mut to: Vec<u32> = (0..mesh.positions.len() as u32).collect();
    fn root(to: &mut [u32], mut i: u32) -> u32 {
        while to[i as usize] != i {
            to[i as usize] = to[to[i as usize] as usize];
            i = to[i as usize];
        }
        i
    }
    for f in &mesh.faces {
        for k in 1..f.indices.len() {
            let (a, b) = (root(&mut to, f.indices[0]), root(&mut to, f.indices[k]));
            to[a.max(b) as usize] = a.min(b);
        }
    }
    let mut names: Vec<u32> = Vec::new();
    let mut lists: Vec<Vec<usize>> = Vec::new();
    for (i, f) in mesh.faces.iter().enumerate() {
        let Some(first) = f.indices.first() else {
            continue;
        };
        let r = root(&mut to, *first);
        let at = names.iter().position(|n| *n == r).unwrap_or_else(|| {
            names.push(r);
            lists.push(Vec::new());
            names.len() - 1
        });
        lists[at].push(i);
    }
    lists.iter().map(|l| some_faces(mesh, l)).collect()
}

/// These faces only, with the points they use.
pub fn some_faces(mesh: &Mesh, faces: &[usize]) -> Mesh {
    let mut new = vec![u32::MAX; mesh.positions.len()];
    let mut out = Mesh {
        positions: Vec::new(),
        faces: Vec::with_capacity(faces.len()),
        colors: Vec::new(),
        smooth_deg: mesh.smooth_deg,
    };
    for &i in faces {
        let mut f = mesh.faces[i].clone();
        for k in &mut f.indices {
            let old = *k as usize;
            if new[old] == u32::MAX {
                new[old] = out.positions.len() as u32;
                out.positions.push(mesh.positions[old]);
                out.colors.extend(mesh.colors.get(old));
            }
            *k = new[old];
        }
        out.faces.push(f);
    }
    out
}

fn volume(m: &Mesh) -> f64 {
    let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
    let mut sum = 0.0;
    for f in &m.faces {
        for k in 2..f.indices.len() {
            let (a, b, c) = (f.indices[0], f.indices[k - 1], f.indices[k]);
            sum += at(a).dot(at(b).cross(at(c))) / 6.0;
        }
    }
    sum
}

/// The pieces, each where it was in the whole. The faces where it broke are tagged
/// [`INSIDE`]; the others keep their tags and texture coordinates.
pub fn fracture(kernel: &dyn CsgKernel, mesh: &Mesh, how: &Cracks) -> Result<Vec<Mesh>, CsgError> {
    if !mesh.topology().closed_manifold {
        return Err(CsgError::NotClosed { index: 0 });
    }
    let b = mesh.local_bounds();
    let cells = cells(b.min, b.max, &seeds(mesh, how), how.stretch);
    let cut = par::map(cells.len(), |i| {
        let base = Operand { mesh, tag: None };
        let cell = Operand {
            mesh: &cells[i].mesh(),
            tag: Some(INSIDE),
        };
        Some(csg::boolean(kernel, BoolOp::Intersection, base, &[cell]))
    });
    let whole = volume(mesh).abs();
    let mut out = Vec::with_capacity(cut.len());
    for piece in cut.into_iter().flatten() {
        match piece {
            Ok(m) => out.extend(islands(&m).into_iter().filter(|m| volume(m) > whole * 1e-7)),
            Err(CsgError::Empty) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn how(pieces: usize) -> Cracks {
        Cracks {
            pieces,
            seed: 1,
            around: None,
            stretch: DVec3::ONE,
        }
    }

    #[test]
    fn pieces_are_solid_and_fill_the_whole() {
        let kernel = csg::default_kernel().expect("a kernel");
        let block = Mesh::cuboid([3.0, 2.0, 0.2]);
        for stretch in [DVec3::ONE, DVec3::new(1.0, 6.0, 1.0)] {
            let cracks = Cracks { stretch, ..how(40) };
            let all = fracture(kernel, &block, &cracks).unwrap();
            assert_eq!(all.len(), 40);
            assert!(all.iter().all(|m| m.topology().closed_manifold));
            let sum: f64 = all.iter().map(volume).sum();
            assert!((sum - 1.2).abs() < 1e-9, "{sum}");
            let tags = |t: &str| {
                all.iter()
                    .flat_map(|m| &m.faces)
                    .any(|f| f.tag.as_deref() == Some(t))
            };
            assert!(tags(INSIDE) && tags("front"));
            assert_eq!(all, fracture(kernel, &block, &cracks).unwrap());
        }
    }

    #[test]
    fn thin_walls_break_into_shards() {
        let kernel = csg::default_kernel().expect("a kernel");
        let bowl = Mesh::uv_sphere(0.2, 32, 16);
        let bowl = crate::modify::shell(&bowl, 0.004, -1.0);
        let all = fracture(kernel, &bowl, &how(30)).unwrap();
        assert!((30..45).contains(&all.len()), "{}", all.len());
        let sum: f64 = all.iter().map(volume).sum();
        assert!((sum / volume(&bowl) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn small_ones_lie_near_the_blow() {
        let sheet = Mesh::cuboid([2.0, 2.0, 0.01]);
        let hit = DVec3::new(0.5, 0.5, 0.0);
        let near = |around| {
            let all = seeds(&sheet, &Cracks { around, ..how(100) });
            assert_eq!(all.len(), 100);
            all.iter().filter(|p| p.distance(hit) < 0.4).count()
        };
        let (even, close) = (near(None), near(Some(hit)));
        assert!(close > even * 2, "{close} against {even}");
    }
}

//! One smooth skin over balls, ellipsoids and limbs that melt into each other, or are
//! carved out: a smooth union of distance fields, meshed with quads on a grid.

use crate::{Aabb, Face, Mesh};
use glam::{DQuat, DVec3, Vec3};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// Centre, half extents and turn.
    Ellipsoid(DVec3, DVec3, DQuat),
    /// Two ends with a radius each, and the straight sides between.
    Limb(DVec3, f64, DVec3, f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub form: Form,
    /// Width of the soft join with the parts before it.
    pub blend: f64,
    /// Remove this part from those before it.
    pub carve: bool,
    /// The same form on the other side of a mirror; the two are joined first.
    pub twin: Option<Form>,
    /// This limb goes on where the last one ended (see [`Part::follows`]): the two are one
    /// limb, joined this softly before they meet the other parts.
    pub chain: Option<f64>,
    /// Linear RGB of its surface. A carved part without one leaves the colour alone.
    pub color: Option<[f32; 3]>,
    /// Only colours the surface inside it; the shape stays as it is.
    pub paint: bool,
}

impl Part {
    /// How softly this limb joins `last` if it starts where that one ends, equally thick:
    /// not at all when straight, so the joint does not swell, and more the sharper the bend.
    pub fn follows(&self, last: &Part) -> Option<f64> {
        let (Form::Limb(a, _, b, rb), Form::Limb(c, rc, d, _)) = (last.form, self.form) else {
            return None;
        };
        let meets = (b - c).length() <= rb * 1e-3 && (rb - rc).abs() <= rb * 0.02;
        let bend = (b - a).normalize_or_zero().dot((d - c).normalize_or_zero());
        (meets && self.carve == last.carve && !self.paint && !last.paint)
            .then_some(self.blend * (1.0 - bend) * 0.5)
    }

    /// Distance to this part and its mirror twin.
    fn distance(&self, p: DVec3) -> f64 {
        let e = self.form.distance(p);
        match &self.twin {
            // The nearer the two lie, the harder their join: where they cover each other they
            // are one part, not a swollen pair.
            Some(t) => soft_min(e, t.distance(p), self.blend.min(self.form.apart(t))),
            None => e,
        }
    }
}

impl Form {
    /// How far a point is from the surface, less than 0 inside.
    pub fn distance(&self, p: DVec3) -> f64 {
        match *self {
            Form::Ellipsoid(c, r, q) => {
                let p = q.conjugate() * (p - c);
                if r.x == r.y && r.y == r.z {
                    return p.length() - r.x;
                }
                // Exact on the surface and to first order near it.
                let (k0, k1) = ((p / r).length(), (p / (r * r)).length());
                if k1 < 1e-12 / r.min_element() {
                    return -r.min_element();
                }
                k0 * (k0 - 1.0) / k1
            }
            Form::Limb(a, ra, b, rb) => {
                let ab = b - a;
                let len2 = ab.length_squared();
                let dr = ra - rb;
                if len2 <= dr * dr {
                    // One end lies inside the other.
                    return if ra > rb {
                        (p - a).length() - ra
                    } else {
                        (p - b).length() - rb
                    };
                }
                // In the half plane through the limb: along it, and out from it.
                let len = len2.sqrt();
                let along = (p - a).dot(ab) / len;
                let out = ((p - a).length_squared() - along * along).max(0.0).sqrt();
                // The side leans by the angle whose sine is dr / len.
                let (s, c) = (dr / len, (1.0 - dr * dr / len2).sqrt());
                let t = along * c - out * s;
                if t <= 0.0 {
                    (p - a).length() - ra
                } else if t >= len * c {
                    (p - b).length() - rb
                } else {
                    along * s + out * c - ra
                }
            }
        }
    }

    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        match *self {
            Form::Ellipsoid(c, r, q) => {
                let (x, y, z) = (q * DVec3::X * r.x, q * DVec3::Y * r.y, q * DVec3::Z * r.z);
                let h = (x * x + y * y + z * z).map(f64::sqrt);
                b.include(c - h);
                b.include(c + h);
            }
            Form::Limb(p, rp, q, rq) => {
                for (c, r) in [(p, rp), (q, rq)] {
                    b.include(c - r);
                    b.include(c + r);
                }
            }
        }
        b
    }

    /// How far the ends of two forms of a kind lie apart.
    fn apart(&self, o: &Form) -> f64 {
        match (self, o) {
            (Form::Ellipsoid(a, ..), Form::Ellipsoid(b, ..)) => (*a - *b).length(),
            (Form::Limb(a, _, b, _), Form::Limb(c, _, d, _)) => {
                (*a - *c).length().min((*b - *d).length())
            }
            _ => f64::INFINITY,
        }
    }

    /// Smallest half width.
    pub fn thinnest(&self) -> f64 {
        match *self {
            Form::Ellipsoid(_, r, _) => r.min_element(),
            Form::Limb(_, a, _, b) => a.max(b),
        }
    }

    /// The same form on the other side of the plane through the origin across `axis`.
    pub fn mirrored(&self, axis: usize) -> Form {
        let flip = |mut p: DVec3| {
            p[axis] = -p[axis];
            p
        };
        match *self {
            // A mirrored turn keeps the part of its axis along the mirror's normal.
            Form::Ellipsoid(c, r, q) => {
                let mut v = -DVec3::new(q.x, q.y, q.z);
                v[axis] = -v[axis];
                Form::Ellipsoid(flip(c), r, DQuat::from_xyzw(v.x, v.y, v.z, q.w))
            }
            Form::Limb(a, ra, b, rb) => Form::Limb(flip(a), ra, flip(b), rb),
        }
    }
}

/// Minimum with a soft join of width `k`.
fn soft_min(a: f64, b: f64, k: f64) -> f64 {
    let h = if k > 0.0 {
        (k - (a - b).abs()).max(0.0) / k
    } else {
        0.0
    };
    a.min(b) - h * h * k * 0.25
}

/// How far a point is from the surface of all parts together, less than 0 inside.
pub fn field(parts: &[Part], p: DVec3) -> f64 {
    let mut d = f64::INFINITY;
    let mut i = 0;
    while let Some(part) = parts.get(i) {
        i += 1;
        if part.paint {
            continue;
        }
        let mut e = part.distance(p);
        while let Some((next, k)) = parts.get(i).and_then(|n| Some((n, n.chain?))) {
            e = soft_min(e, next.distance(p), k);
            i += 1;
        }
        d = if part.carve {
            -soft_min(-d, e, part.blend)
        } else if d == f64::INFINITY {
            e
        } else {
            soft_min(d, e, part.blend)
        };
    }
    d
}

/// Share of the second of two distances where the smaller counts, mixed over a width `k`.
fn share(a: f64, b: f64, k: f64) -> f32 {
    let t = (0.5 + 0.5 * (a - b) / k).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// Colour of the surface at `p`, following [`field`]. Colours meet over the width of the
/// parts' joins, but no less than a grid cell, or the edge would show the grid's steps.
fn color(parts: &[Part], base: Vec3, cell: f64, p: DVec3) -> Vec3 {
    let own = |q: &Part| q.color.map_or(base, Vec3::from_array);
    let (mut d, mut c) = (f64::INFINITY, base);
    let mut i = 0;
    while let Some(part) = parts.get(i) {
        i += 1;
        let mut e = part.distance(p);
        if part.paint {
            c = c.lerp(own(part), share(0.0, e, part.blend.max(cell)));
            continue;
        }
        let mut mine = own(part);
        while let Some((next, k)) = parts.get(i).and_then(|n| Some((n, n.chain?))) {
            let f = next.distance(p);
            mine = mine.lerp(own(next), share(e, f, k.max(cell)));
            e = soft_min(e, f, k);
            i += 1;
        }
        let k = part.blend.max(cell);
        if part.carve {
            if part.color.is_some() {
                c = c.lerp(mine, share(-d, e, k));
            }
            d = -soft_min(-d, e, part.blend);
        } else if d == f64::INFINITY {
            (d, c) = (e, mine);
        } else {
            c = c.lerp(mine, share(d, e, k));
            d = soft_min(d, e, part.blend);
        }
    }
    c
}

#[derive(Debug, Clone, PartialEq)]
pub enum SculptError {
    /// Nothing is left (all carved away, or thinner than a grid cell).
    Empty,
    /// Field evaluations needed, above the limit.
    TooBig(u64),
    /// The grid is too coarse for the shape: walls or gaps thinner than a cell.
    TooCoarse,
}

#[derive(Debug)]
pub struct Sculpted {
    pub mesh: Mesh,
    /// Edge length of the grid.
    pub cell: f64,
    /// Separate closed surfaces.
    pub pieces: usize,
}

/// Skin of `parts`, coloured `base` where they set no colour of their own (no part with a
/// colour: none at all), applied in order, with `detail` grid cells along the longest side and at
/// most `budget` field evaluations (grid points times parts).
pub fn sculpt(
    parts: &[Part],
    base: [f32; 3],
    detail: u32,
    budget: u64,
) -> Result<Sculpted, SculptError> {
    let mut b = Aabb::EMPTY;
    for p in parts.iter().filter(|p| !p.carve && !p.paint) {
        b = b.union(&p.form.bounds());
        if let Some(t) = &p.twin {
            b = b.union(&t.bounds());
        }
    }
    if b.is_empty() {
        return Err(SculptError::Empty);
    }
    let longest = (b.max - b.min).max_element();
    let mut cell = longest / detail as f64;
    let shape = parts.iter().filter(|p| !p.paint);
    let mut pad = shape.fold(0.0f64, |m, p| m.max(p.blend)) * 0.5;
    // Another try shifts the grid (a wall or gap hit just wrong) or widens it (joins that
    // bulge past the parts' own bounds).
    for _ in 0..6 {
        let lo = b.min - pad - cell * 1.5;
        let n = ((b.max + pad - lo) / cell).ceil() + 2.0;
        let forms = parts.len() + parts.iter().filter(|p| p.twin.is_some()).count();
        let work = n.x * n.y * n.z * forms as f64;
        if work > budget as f64 {
            return Err(SculptError::TooBig(work as u64));
        }
        let grid = Grid::new(
            &|p| field(parts, p),
            lo,
            cell,
            [n.x as usize, n.y as usize, n.z as usize],
        );
        if grid.reaches_border() {
            pad = (pad * 2.0).max(cell * 2.0);
            continue;
        }
        let mut mesh = grid.skin(parts);
        if mesh.faces.is_empty() {
            return Err(SculptError::Empty);
        }
        if mesh.topology().closed_manifold {
            let pieces = pieces(&mesh);
            if base != [1.0; 3] || parts.iter().any(|p| p.color.is_some()) {
                let base = Vec3::from_array(base);
                let at = |p: &[f64; 3]| color(parts, base, cell, DVec3::from_array(*p));
                mesh.colors = mesh.positions.iter().map(|p| at(p).to_array()).collect();
            }
            return Ok(Sculpted { mesh, cell, pieces });
        }
        cell *= 0.93;
    }
    Err(SculptError::TooCoarse)
}

/// The surface where a field on a grid passes zero, below zero inside, rounded a little. The
/// values run along x first; those at the border must be above zero for it to be closed.
pub fn surface(
    lo: DVec3,
    cell: f64,
    n: [usize; 3],
    values: Vec<f64>,
) -> (Vec<DVec3>, Vec<[u32; 4]>) {
    let grid = Grid {
        lo,
        cell,
        n,
        values,
    };
    let (mut points, quads) = grid.net();
    // Out again after every pass in, so that drops do not shrink.
    for by in [0.5, -0.52, 0.5, -0.52] {
        let mut sum = vec![(DVec3::ZERO, 0.0); points.len()];
        for q in &quads {
            for i in 0..4 {
                let s = &mut sum[q[i] as usize];
                s.0 += points[q[(i + 1) % 4] as usize];
                s.1 += 1.0;
            }
        }
        for (p, (s, n)) in points.iter_mut().zip(sum) {
            *p = p.lerp(s / f64::max(n, 1.0), by);
        }
    }
    (points, quads)
}

/// The surface where a field passes zero within a box, below zero inside, with its points on it
/// and spread evenly over squares of about that size.
pub fn level(
    lo: DVec3,
    hi: DVec3,
    cell: f64,
    f: &(impl Fn(DVec3) -> f64 + Sync),
) -> (Vec<DVec3>, Vec<[u32; 4]>) {
    let lo = lo - cell * 1.5;
    let n = ((hi - lo) / cell).ceil() + 2.0;
    let grid = Grid::new(f, lo, cell, [n.x as usize, n.y as usize, n.z as usize]);
    let (mut points, quads) = grid.net();
    grid.settle(f, &mut points, &quads);
    (points, quads)
}

struct Grid {
    lo: DVec3,
    cell: f64,
    n: [usize; 3],
    values: Vec<f64>,
}

/// Cube corners are numbered x | y<<1 | z<<2; an edge is its lower corner and direction.
const EDGES: [(usize, usize); 12] = [
    (0, 0),
    (2, 0),
    (4, 0),
    (6, 0),
    (0, 1),
    (1, 1),
    (4, 1),
    (5, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (3, 2),
];

fn edge_id(corner: usize, dir: usize) -> usize {
    EDGES
        .iter()
        .position(|&e| e == (corner, dir))
        .unwrap_or_default()
}

impl Grid {
    fn new(f: &(impl Fn(DVec3) -> f64 + Sync), lo: DVec3, cell: f64, n: [usize; 3]) -> Grid {
        let mut values = vec![0.0; n[0] * n[1] * n[2]];
        let slab = n[0] * n[1];
        let threads = std::thread::available_parallelism().map_or(1, |t| t.get().min(8));
        let per = n[2].div_ceil(threads);
        std::thread::scope(|s| {
            for (t, chunk) in values.chunks_mut(slab * per).enumerate() {
                s.spawn(move || {
                    for (i, v) in chunk.iter_mut().enumerate() {
                        let (x, y, z) = (i % n[0], i / n[0] % n[1], i / slab + t * per);
                        let p = DVec3::new(x as f64, y as f64, z as f64);
                        *v = f(lo + p * cell);
                    }
                });
            }
        });
        Grid {
            lo,
            cell,
            n,
            values,
        }
    }

    fn reaches_border(&self) -> bool {
        let n = self.n;
        self.values.iter().enumerate().any(|(i, v)| {
            let (x, y, z) = (i % n[0], i / n[0] % n[1], i / (n[0] * n[1]));
            *v < 0.0
                && (x == 0 || y == 0 || z == 0) | (x == n[0] - 1 || y == n[1] - 1 || z == n[2] - 1)
        })
    }

    /// One vertex per sheet of surface in a cell, one quad per grid edge that crosses it.
    fn skin(&self, parts: &[Part]) -> Mesh {
        let (mut points, quads) = self.net();
        self.settle(&|p| field(parts, p), &mut points, &quads);
        finish(points, quads)
    }

    fn net(&self) -> (Vec<DVec3>, Vec<[u32; 4]>) {
        let n = self.n;
        let step = [1, n[0], n[0] * n[1]];
        let corner = |c: usize| (c & 1) * step[0] + (c >> 1 & 1) * step[1] + (c >> 2) * step[2];
        let mut points: Vec<DVec3> = Vec::new();
        // For cells the surface passes: the vertex of each crossed edge.
        let mut cells: std::collections::HashMap<usize, [u32; 12]> = Default::default();
        for z in 0..n[2] - 1 {
            for y in 0..n[1] - 1 {
                for x in 0..n[0] - 1 {
                    let at = x + y * step[1] + z * step[2];
                    let v: [f64; 8] = std::array::from_fn(|c| self.values[at + corner(c)]);
                    let inside = v.iter().filter(|v| **v < 0.0).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let sheets = sheets(&v);
                    let mut vertex = [u32::MAX; 12];
                    for s in 0..12 {
                        if sheets[s] != s {
                            continue;
                        }
                        let (mut sum, mut count) = (DVec3::ZERO, 0.0);
                        for e in (0..12).filter(|&e| sheets[e] == s) {
                            let (c, d) = EDGES[e];
                            let (a, b) = (v[c], v[c | 1 << d]);
                            let mut p =
                                DVec3::new((c & 1) as f64, (c >> 1 & 1) as f64, (c >> 2) as f64);
                            p[d] += a / (a - b);
                            sum += p;
                            count += 1.0;
                            vertex[e] = points.len() as u32;
                        }
                        let base = DVec3::new(x as f64, y as f64, z as f64);
                        points.push(self.lo + (base + sum / count) * self.cell);
                    }
                    cells.insert(at, vertex);
                }
            }
        }
        let mut quads: Vec<[u32; 4]> = Vec::new();
        for z in 1..n[2] - 1 {
            for y in 1..n[1] - 1 {
                for x in 1..n[0] - 1 {
                    let at = x + y * step[1] + z * step[2];
                    for d in 0..3 {
                        let (a, b) = (self.values[at] < 0.0, self.values[at + step[d]] < 0.0);
                        if a == b {
                            continue;
                        }
                        // The four cells around the edge, counter-clockwise about +d.
                        let (u, w) = ((d + 1) % 3, (d + 2) % 3);
                        let quad = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| {
                            // The edge sits at the far side of a cell that lies before it.
                            let c = (1 - i) << u | (1 - j) << w;
                            let cell = at + i * step[u] + j * step[w] - step[u] - step[w];
                            cells[&cell][edge_id(c, d)]
                        });
                        quads.push(if a {
                            quad
                        } else {
                            [quad[3], quad[2], quad[1], quad[0]]
                        });
                    }
                }
            }
        }
        (points, quads)
    }

    /// Move the vertices onto the true surface, evenly spread.
    fn settle(&self, f: &(impl Fn(DVec3) -> f64 + Sync), points: &mut [DVec3], quads: &[[u32; 4]]) {
        let e = self.cell * 1e-3;
        let onto = |mut p: DVec3| {
            let start = p;
            for _ in 0..3 {
                let d = |a: DVec3| f(p + a) - f(p - a);
                let g = DVec3::new(d(DVec3::X * e), d(DVec3::Y * e), d(DVec3::Z * e)) / (2.0 * e);
                let s = g * (f(p) / g.length_squared().max(0.05));
                p -= s;
            }
            start + (p - start).clamp_length_max(self.cell)
        };
        let threads = std::thread::available_parallelism().map_or(1, |t| t.get().min(8));
        let per = points.len().div_ceil(threads).max(1);
        for pass in 0..3 {
            if pass > 0 {
                let mut sum = vec![(DVec3::ZERO, 0.0); points.len()];
                for q in quads {
                    for i in 0..4 {
                        let s = &mut sum[q[i] as usize];
                        s.0 += points[q[(i + 1) % 4] as usize];
                        s.1 += 1.0;
                    }
                }
                for (p, (s, n)) in points.iter_mut().zip(sum) {
                    *p = p.lerp(s / n, 0.5);
                }
            }
            std::thread::scope(|s| {
                for chunk in points.chunks_mut(per) {
                    s.spawn(move || chunk.iter_mut().for_each(|p| *p = onto(*p)));
                }
            });
        }
    }
}

/// Which crossed edges of a cube belong to the same sheet of surface: every crossed edge
/// maps to the lowest one of its sheet, the others to `usize::MAX`. Where a face is crossed
/// four times its inside corners are kept apart, the same way seen from both sides.
fn sheets(v: &[f64; 8]) -> [usize; 12] {
    let crossed = |e: usize| {
        let (c, d) = EDGES[e];
        (v[c] < 0.0) != (v[c | 1 << d] < 0.0)
    };
    let mut of: [usize; 12] = std::array::from_fn(|e| if crossed(e) { e } else { usize::MAX });
    let mut join = |a: usize, b: usize| {
        let (x, y) = (of[a].min(of[b]), of[a].max(of[b]));
        of.iter_mut().filter(|o| **o == y).for_each(|o| *o = x);
    };
    for d in 0..3 {
        let (u, w) = ((d + 1) % 3, (d + 2) % 3);
        for side in 0..2 {
            let base = side << d;
            // Edges around the face; edge i joins corners i and i + 1.
            let corners = [base, base | 1 << u, base | 1 << u | 1 << w, base | 1 << w];
            let around = [
                edge_id(corners[0], u),
                edge_id(corners[1], w),
                edge_id(corners[3], u),
                edge_id(corners[0], w),
            ];
            let hit: Vec<usize> = (0..4).filter(|&i| crossed(around[i])).collect();
            if hit.len() == 2 {
                join(around[hit[0]], around[hit[1]]);
            } else if hit.len() == 4 {
                for i in (0..4).filter(|&i| v[corners[i]] < 0.0) {
                    join(around[i], around[(i + 3) % 4]);
                }
            }
        }
    }
    of
}

/// Wrap a texture around +Y through the middle and build the faces.
fn finish(points: Vec<DVec3>, quads: Vec<[u32; 4]>) -> Mesh {
    let mut b = Aabb::EMPTY;
    points.iter().for_each(|p| b.include(*p));
    let (c, h) = (b.center(), (b.max.y - b.min.y).max(1e-300));
    let faces = quads
        .iter()
        .map(|q| {
            let around = |p: DVec3| f64::atan2(-(p.z - c.z), p.x - c.x) / std::f64::consts::TAU;
            let first = around(points[q[0] as usize]);
            let uvs = q
                .iter()
                .map(|&i| {
                    let p = points[i as usize];
                    let u = around(p);
                    // Stay on the first corner's side of the seam.
                    let u = u - (u - first).round();
                    [u as f32, ((b.max.y - p.y) / h) as f32]
                })
                .collect();
            Face {
                indices: q.to_vec(),
                uvs,
                tag: Some("surface".into()),
            }
        })
        .collect();
    Mesh {
        positions: points.iter().map(DVec3::to_array).collect(),
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    }
}

fn pieces(m: &Mesh) -> usize {
    let mut parent: Vec<u32> = (0..m.positions.len() as u32).collect();
    fn root(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut n = parent.len();
    for f in &m.faces {
        for w in f.indices.windows(2) {
            let (a, b) = (root(&mut parent, w[0]), root(&mut parent, w[1]));
            if a != b {
                parent[a as usize] = b;
                n -= 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const BUDGET: u64 = 100_000_000;

    fn ball(x: f64, r: f64) -> Part {
        Part {
            form: Form::Ellipsoid(DVec3::X * x, DVec3::splat(r), DQuat::IDENTITY),
            blend: 0.1,
            carve: false,
            twin: None,
            chain: None,
            color: None,
            paint: false,
        }
    }

    fn near(a: f64, b: f64, rel: f64) {
        assert!((a - b).abs() <= rel * b.abs(), "{a} is not close to {b}");
    }

    #[test]
    fn single_parts_measure_right() {
        let s = sculpt(&[ball(0.3, 0.5)], [1.0; 3], 40, BUDGET).unwrap();
        near(s.mesh.volume(), 4.0 / 3.0 * PI * 0.125, 0.01);
        for p in &s.mesh.positions {
            near((DVec3::from_array(*p) - DVec3::X * 0.3).length(), 0.5, 1e-6);
        }
        let turned = Form::Ellipsoid(
            DVec3::ZERO,
            DVec3::new(0.5, 0.2, 0.3),
            DQuat::from_rotation_z(0.7),
        );
        let e = Part {
            form: turned,
            ..ball(0.0, 1.0)
        };
        let s = sculpt(&[e], [1.0; 3], 60, BUDGET).unwrap();
        near(s.mesh.volume(), 4.0 / 3.0 * PI * 0.03, 0.01);
        let (got, want) = (s.mesh.local_bounds(), turned.bounds());
        assert!(
            (got.max - want.max).abs().max_element() < 0.01,
            "{got:?} {want:?}"
        );
        // A tapered limb: two part-balls and a frustum between their tangent circles.
        let (r1, r2, l) = (0.3, 0.1, 1.0);
        let limb = Part {
            form: Form::Limb(DVec3::ZERO, r1, DVec3::Y * l, r2),
            ..ball(0.0, 1.0)
        };
        let sn: f64 = (r1 - r2) / l;
        let cs = (1.0 - sn * sn).sqrt();
        let cap = |r: f64, h: f64| PI * h * h * (3.0 * r - h) / 3.0;
        let (a, b, h) = (r1 * cs, r2 * cs, l - (r1 - r2) * sn);
        let want = cap(r1, r1 * (1.0 + sn))
            + cap(r2, r2 * (1.0 - sn))
            + PI * h / 3.0 * (a * a + a * b + b * b);
        near(
            sculpt(&[limb], [1.0; 3], 60, BUDGET).unwrap().mesh.volume(),
            want,
            0.01,
        );
    }

    #[test]
    fn parts_melt_or_stay_apart() {
        let s = sculpt(&[ball(-0.4, 0.5), ball(0.4, 0.5)], [1.0; 3], 48, BUDGET).unwrap();
        assert_eq!(s.pieces, 1);
        let lens = PI / 12.0 * (4.0 * 0.5 + 0.8) * (2.0 * 0.5 - 0.8f64).powi(2);
        let hard = 2.0 * (4.0 / 3.0 * PI * 0.125) - lens;
        assert!(s.mesh.volume() > hard, "a soft join adds material");
        let s = sculpt(&[ball(-1.0, 0.5), ball(1.0, 0.5)], [1.0; 3], 48, BUDGET).unwrap();
        assert_eq!(s.pieces, 2);
    }

    #[test]
    fn carving_removes_and_can_empty() {
        let bite = Part {
            carve: true,
            blend: 0.0,
            ..ball(0.5, 0.3)
        };
        let s = sculpt(&[ball(0.0, 0.5), bite], [1.0; 3], 48, BUDGET).unwrap();
        assert!(s.mesh.volume() < 0.48 && s.pieces == 1);
        let all = Part {
            carve: true,
            ..ball(0.0, 2.0)
        };
        assert_eq!(
            sculpt(&[ball(0.0, 0.5), all], [1.0; 3], 32, BUDGET).unwrap_err(),
            SculptError::Empty
        );
        assert!(matches!(
            sculpt(&[ball(0.0, 0.5)], [1.0; 3], 200, 1000),
            Err(SculptError::TooBig(_))
        ));
    }

    #[test]
    fn limbs_in_a_row_do_not_swell_at_their_joints() {
        let limb = |a: DVec3, b: DVec3| Part {
            form: Form::Limb(a, 0.1, b, 0.1),
            blend: 0.1,
            ..ball(0.0, 0.1)
        };
        let first = limb(DVec3::ZERO, DVec3::X);
        let mut next = limb(DVec3::X, DVec3::X * 2.0);
        next.chain = next.follows(&first);
        assert_eq!(next.chain, Some(0.0));
        let parts = [first, next];
        for x in [0.5, 0.95, 1.0, 1.1] {
            near(field(&parts, DVec3::new(x, 0.3, 0.0)), 0.2, 1e-9);
        }
        let knee = limb(DVec3::X, DVec3::new(1.0, 1.0, 0.0)).follows(&first);
        near(knee.unwrap(), 0.05, 1e-9);
        assert_eq!(limb(DVec3::Y, DVec3::X).follows(&first), None);
    }

    #[test]
    fn mirrored_pairs_are_even_and_do_not_swell() {
        let pair = |x: f64| Part {
            twin: Some(ball(-x, 0.5).form),
            blend: 0.3,
            ..ball(x, 0.5)
        };
        // Nearly on the mirror: one ball, not a swollen one.
        let s = sculpt(&[pair(0.001)], [1.0; 3], 48, BUDGET).unwrap();
        near(s.mesh.volume(), 4.0 / 3.0 * PI * 0.125, 0.02);
        let p = [ball(0.0, 0.4), pair(0.3)];
        for q in [DVec3::new(0.2, 0.7, 0.1), DVec3::new(0.05, 0.3, -0.4)] {
            assert_eq!(field(&p, q), field(&p, q * DVec3::new(-1.0, 1.0, 1.0)));
        }
    }

    #[test]
    fn mirrored_forms_match_a_mirrored_field() {
        let q = DQuat::from_euler(glam::EulerRot::XYZ, 0.4, -0.9, 1.3);
        let e = Form::Ellipsoid(DVec3::new(0.3, 0.1, -0.2), DVec3::new(0.5, 0.2, 0.1), q);
        for axis in 0..3 {
            let m = e.mirrored(axis);
            for p in [DVec3::new(0.7, 0.2, 0.1), DVec3::new(-0.3, 0.6, -0.5)] {
                let mut f = p;
                f[axis] = -f[axis];
                assert!((m.distance(f) - e.distance(p)).abs() < 1e-9, "axis {axis}");
            }
        }
    }

    /// Many random blobs with thin gaps and walls: always closed, facing outwards.
    #[test]
    fn random_blobs_are_always_closed() {
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        for _ in 0..60 {
            let parts: Vec<Part> = (0..12)
                .map(|i| Part {
                    color: None,
                    paint: false,
                    form: Form::Ellipsoid(
                        DVec3::new(rnd(), rnd(), rnd()),
                        DVec3::new(0.05 + 0.2 * rnd(), 0.05 + 0.2 * rnd(), 0.05 + 0.2 * rnd()),
                        DQuat::from_rotation_y(rnd() * 3.0),
                    ),
                    blend: 0.1 * rnd(),
                    carve: i > 2 && rnd() < 0.3,
                    twin: None,
                    chain: None,
                })
                .collect();
            let s = sculpt(&parts, [1.0; 3], 24, BUDGET).unwrap();
            assert!(s.mesh.topology().closed_manifold && s.mesh.volume() > 0.0);
        }
    }

    #[test]
    fn parts_keep_their_colours_and_paint_changes_no_shape() {
        let red = Some([1.0, 0.0, 0.0]);
        let head = Part {
            color: red,
            ..ball(0.6, 0.3)
        };
        let plain = sculpt(
            &[
                ball(0.0, 0.5),
                Part {
                    color: None,
                    ..head
                },
            ],
            [1.0; 3],
            48,
            BUDGET,
        );
        let plain = plain.unwrap().mesh;
        assert!(plain.colors.is_empty());
        // Green under the first ball, red where the second is.
        let mut spot = Part {
            color: Some([0.0, 1.0, 0.0]),
            paint: true,
            blend: 0.0,
            ..ball(0.0, 0.2)
        };
        spot.form = Form::Ellipsoid(DVec3::NEG_Y * 0.5, DVec3::splat(0.2), DQuat::IDENTITY);
        let m = sculpt(&[ball(0.0, 0.5), head, spot], [1.0, 1.0, 0.0], 48, BUDGET)
            .unwrap()
            .mesh;
        assert_eq!(m.positions, plain.positions);
        let at = |p: DVec3| {
            let far = |q: &[f64; 3]| (DVec3::from_array(*q) - p).length();
            let i = (0..m.positions.len())
                .min_by(|a, b| far(&m.positions[*a]).total_cmp(&far(&m.positions[*b])));
            m.colors[i.unwrap()]
        };
        assert_eq!(at(DVec3::X * 0.9), [1.0, 0.0, 0.0]);
        assert_eq!(at(DVec3::NEG_Y * 0.5), [0.0, 1.0, 0.0]);
        assert_eq!(at(DVec3::NEG_X * 0.5), [1.0, 1.0, 0.0]);
        // The colours survive drawing and subdividing.
        assert_eq!(
            m.to_draw_mesh().colors.len(),
            m.to_draw_mesh().positions.len()
        );
        let fine = crate::subdivide::subdivide(&m, 1, &Default::default()).unwrap();
        assert_eq!(fine.colors.len(), fine.positions.len());
    }
}

//! Pictures that lie on one mesh: an atlas in which every part of the surface has its own
//! place, what is found at each of its texels, and maps worked out there by formula.

use crate::bvh::{Bvh, Tri};
use crate::expr::{Probe, Program, BATCH};
use crate::{par, DrawMesh, Mesh};
use glam::{DVec2, DVec3, Vec3};
use std::collections::{HashMap, HashSet};

/// Empty border around each part of an atlas, as a share of the picture's width.
const MARGIN: f64 = 1.0 / 160.0;
const NONE: u32 = u32::MAX;

fn way(axis: usize) -> DVec3 {
    DVec3::AXES[axis % 3] * if axis < 3 { 1.0 } else { -1.0 }
}

/// Where a point falls when seen along an axis, x to the right and y down, in metres.
fn flat(p: DVec3, axis: usize) -> DVec2 {
    let s = if axis < 3 { 1.0 } else { -1.0 };
    match axis % 3 {
        0 => DVec2::new(-p.z * s, -p.y),
        1 => DVec2::new(p.x, p.z * s),
        _ => DVec2::new(p.x * s, -p.y),
    }
}

/// Cells across the whole surface to tell whether a part folds over itself.
const CELLS: f64 = 1024.0;

/// The cells of a part's plane whose middles lie in a polygon.
pub(crate) fn covers(q: &[DVec2], cell: f64, mut on: impl FnMut([i32; 2])) {
    let q: Vec<DVec2> = q.iter().map(|p| *p / cell).collect();
    let lo = q.iter().fold(DVec2::INFINITY, |a, p| a.min(*p));
    let hi = q.iter().fold(DVec2::NEG_INFINITY, |a, p| a.max(*p));
    for y in (lo.y - 0.5).ceil() as i32..=(hi.y - 0.5).floor() as i32 {
        let at = f64::from(y) + 0.5;
        // Where the sides cross this row: between the first and the second it is inside, ...
        let mut cuts: Vec<f64> = (0..q.len())
            .map(|i| (q[i], q[(i + 1) % q.len()]))
            .filter(|(a, b)| (a.y <= at) != (b.y <= at))
            // The same sum for both faces at a side.
            .map(|(a, b)| {
                if (a.y, a.x) < (b.y, b.x) {
                    (a, b)
                } else {
                    (b, a)
                }
            })
            .map(|(a, b)| a.x + (b.x - a.x) * (at - a.y) / (b.y - a.y))
            .collect();
        cuts.sort_by(f64::total_cmp);
        for c in cuts.chunks_exact(2) {
            for x in (c[0] - 0.5).ceil() as i32..(c[1] - 0.5).ceil() as i32 {
                on([x, y]);
            }
        }
    }
}

/// The mesh with UVs that give every part of its surface a place of its own in the picture.
/// Parts are what one sees from one of six sides, all at one scale.
pub fn atlas(mesh: &Mesh) -> Mesh {
    atlas_with(mesh, |_| 1.0)
}

/// Where boxes of these sizes go in a picture 1 wide and high, and the scale at which they all
/// fit with a border around each.
pub(crate) fn pack(size: &[DVec2]) -> (Vec<DVec2>, f64) {
    // Shelves, highest first, at the largest scale at which all fit.
    let mut order: Vec<usize> = (0..size.len()).collect();
    order.sort_by(|a, b| size[*b].y.total_cmp(&size[*a].y).then(a.cmp(b)));
    // Many small parts get by with less of a border.
    let margin = MARGIN.min(0.25 / (size.len().max(1) as f64).sqrt());
    let place = |scale: f64, at: &mut Vec<DVec2>| {
        at.resize(size.len(), DVec2::ZERO);
        let (mut x, mut y, mut high) = (margin, margin, 0.0f64);
        for i in &order {
            let s = size[*i] * scale;
            if x + s.x + margin > 1.0 {
                (x, y, high) = (margin, y + high + margin, 0.0);
            }
            at[*i] = DVec2::new(x, y);
            x += s.x + margin;
            high = high.max(s.y);
            if x > 1.0 + 1e-12 || y + high + margin > 1.0 {
                return false;
            }
        }
        true
    };
    let long = size.iter().map(|s| s.max_element()).fold(1e-300, f64::max);
    let (mut low, mut high) = (0.0, 1.0 / long);
    let mut at = Vec::new();
    for _ in 0..40 {
        let mid = (low + high) / 2.0;
        if place(mid, &mut at) {
            low = mid;
        } else {
            high = mid;
        }
    }
    place(low, &mut at);
    (at, low)
}

/// Like [`atlas`]; a face takes `scale` times as much of the picture's width as others.
pub fn atlas_with(mesh: &Mesh, scale: impl Fn(usize) -> f64) -> Mesh {
    let n = mesh.faces.len();
    let normals: Vec<DVec3> = (0..n).map(|i| mesh.face_normal(i)).collect();
    let mut side: Vec<usize> = normals
        .iter()
        .map(|n| {
            (0..6)
                .max_by(|a, b| way(*a).dot(*n).total_cmp(&way(*b).dot(*n)).then(b.cmp(a)))
                .unwrap_or(0)
        })
        .collect();
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (i, f) in mesh.faces.iter().enumerate() {
        for k in 0..f.indices.len() {
            let (a, b) = (f.indices[k], f.indices[(k + 1) % f.indices.len()]);
            edges
                .entry((a.min(b), a.max(b)))
                .or_default()
                .push(i as u32);
        }
    }
    let mut beside: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (i, f) in mesh.faces.iter().enumerate() {
        for k in 0..f.indices.len() {
            let (a, b) = (f.indices[k], f.indices[(k + 1) % f.indices.len()]);
            let near = &edges[&(a.min(b), a.max(b))];
            beside[i].extend(near.iter().filter(|j| **j != i as u32));
        }
    }
    // Lone faces join the side most of their neighbours are seen from.
    for _ in 0..4 {
        let old = side.clone();
        for i in 0..n {
            let mut votes = [0; 6];
            for j in &beside[i] {
                votes[old[*j as usize]] += 1;
            }
            let best = (0..6).max_by_key(|a| (votes[*a], 6 - a)).unwrap_or(0);
            if votes[best] * 2 > beside[i].len() && way(best).dot(normals[i]) > 0.4 {
                side[i] = best;
            }
        }
    }
    let large: Vec<f64> = (0..n).map(scale).collect();
    let seen = |f: usize| -> Vec<DVec2> {
        let at = |v: &u32| flat(DVec3::from_array(mesh.positions[*v as usize]), side[f]);
        let all = mesh.faces[f].indices.iter();
        all.map(|v| at(v) * large[f]).collect()
    };
    let area = |f: usize| {
        let q = seen(f);
        let turn = |k: usize| q[k].perp_dot(q[(k + 1) % q.len()]);
        (0..q.len()).map(turn).sum::<f64>().abs() / 2.0
    };
    let cell = ((0..n).map(area).sum::<f64>().sqrt() / CELLS).max(1e-300);
    // Connected faces of one side are a part, as long as none lies over another.
    let mut part = vec![NONE; n];
    let mut boxes: Vec<(DVec2, DVec2)> = Vec::new();
    let mut open = Vec::new();
    for i in 0..n {
        if part[i] != NONE || mesh.faces[i].indices.is_empty() {
            continue;
        }
        let id = boxes.len() as u32;
        let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        part[i] = id;
        open.push(i);
        let mut taken: HashSet<[i32; 2]> = HashSet::new();
        covers(&seen(i), cell, |c| {
            taken.insert(c);
        });
        while let Some(f) = open.pop() {
            for p in seen(f) {
                lo = lo.min(p);
                hi = hi.max(p);
            }
            for j in &beside[f] {
                let j = *j as usize;
                if part[j] == NONE && side[j] == side[f] && large[j] == large[f] {
                    let (mut cells, mut over) = (Vec::new(), 0);
                    covers(&seen(j), cell, |c| {
                        cells.push(c);
                        over += usize::from(taken.contains(&c));
                    });
                    if over > 0 {
                        continue;
                    }
                    taken.extend(cells);
                    part[j] = id;
                    open.push(j);
                }
            }
        }
        boxes.push((lo, hi));
    }
    let size: Vec<DVec2> = boxes.iter().map(|(lo, hi)| *hi - *lo).collect();
    let (at, low) = pack(&size);
    let mut out = mesh.clone();
    for (i, f) in out.faces.iter_mut().enumerate() {
        if part[i] == NONE {
            continue;
        }
        let k = part[i] as usize;
        f.uvs = seen(i)
            .into_iter()
            .map(|p| {
                let q = at[k] + (p - boxes[k].0) * low;
                [q.x as f32, q.y as f32]
            })
            .collect();
    }
    out
}

/// What the texels of a picture show of a mesh.
pub struct Texels {
    pub size: usize,
    /// Triangle and weights of its second and third corner; [`NONE`] where nothing is.
    at: Vec<(u32, f32, f32)>,
    draw: DrawMesh,
    /// Metres from one texel to the next, about.
    texel: f32,
}

/// A place on the surface.
#[derive(Debug, Clone, Copy, Default)]
struct Spot {
    p: Vec3,
    n: Vec3,
    /// Normal of the triangle.
    face: Vec3,
    /// Towards the triangle's middle.
    inside: Vec3,
}

impl Texels {
    /// `mesh` needs UVs from [`atlas`].
    pub fn new(mesh: &Mesh, size: usize) -> Texels {
        let draw = mesh.to_draw_mesh();
        let mut at = vec![(NONE, 0.0, 0.0); size * size];
        let s = size as f32;
        // First what lies under a texel's middle, then what only touches it.
        for loose in [0.0f32, 0.8] {
            for (t, c) in draw.indices.chunks_exact(3).enumerate() {
                let q = [0, 1, 2].map(|k| glam::Vec2::from_array(draw.uvs[c[k] as usize]) * s);
                let (e1, e2) = (q[1] - q[0], q[2] - q[0]);
                let area = e1.perp_dot(e2);
                if area.is_nan() || area.abs() < 1e-12 {
                    continue;
                }
                let lo = (q[0].min(q[1]).min(q[2]) - loose - 0.5)
                    .floor()
                    .max(glam::Vec2::ZERO);
                let hi = (q[0].max(q[1]).max(q[2]) + loose).min(glam::Vec2::splat(s - 1.0));
                // How much a weight changes over one texel, at most.
                let slack = [
                    (q[2] - q[1]).length() * loose / area.abs(),
                    e2.length() * loose / area.abs(),
                    e1.length() * loose / area.abs(),
                ];
                for y in lo.y as usize..=hi.y.max(0.0) as usize {
                    for x in lo.x as usize..=hi.x.max(0.0) as usize {
                        let cell = &mut at[y * size + x];
                        if cell.0 != NONE {
                            continue;
                        }
                        let d = glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - q[0];
                        let u = d.perp_dot(e2) / area;
                        let v = e1.perp_dot(d) / area;
                        let w = 1.0 - u - v;
                        if w >= -slack[0] && u >= -slack[1] && v >= -slack[2] {
                            // Kept on the triangle.
                            let c = [w.max(0.0), u.max(0.0), v.max(0.0)];
                            let sum = c[0] + c[1] + c[2];
                            *cell = (t as u32, c[1] / sum, c[2] / sum);
                        }
                    }
                }
            }
        }
        let mut out = Texels {
            size,
            at,
            draw,
            texel: 0.0,
        };
        let area: f32 = (0..out.draw.indices.len() / 3)
            .map(|t| {
                let q = out.corners(t as u32);
                (q[1] - q[0]).cross(q[2] - q[0]).length() / 2.0
            })
            .sum();
        let used = out.at.iter().filter(|a| a.0 != NONE).count();
        out.texel = (area / used.max(1) as f32).sqrt();
        out
    }

    /// The triangle a texel shows, and how much of each of its corners.
    pub fn shares(&self, i: usize) -> Option<(u32, [f32; 3])> {
        let (t, u, v) = self.at[i];
        (t != NONE).then_some((t, [1.0 - u - v, u, v]))
    }

    /// The mesh as it is drawn.
    pub fn draw(&self) -> &DrawMesh {
        &self.draw
    }

    /// Metres from one texel to the next, about.
    pub fn texel(&self) -> f32 {
        self.texel
    }

    /// What a texel shows: the triangle, the place, and the ways right, up and out in which a
    /// normal map is read there. `None`: nothing.
    pub fn place(&self, i: usize) -> Option<(u32, Vec3, [Vec3; 3])> {
        let s = self.spot(i)?;
        let t = self.at[i].0;
        let q = self.corners(t);
        let uv = |k: usize| {
            let v = self.draw.indices[t as usize * 3 + k] as usize;
            glam::Vec2::from_array(self.draw.uvs[v])
        };
        let (a, b) = (uv(1) - uv(0), uv(2) - uv(0));
        let turn = a.perp_dot(b).signum();
        let right = ((q[1] - q[0]) * b.y - (q[2] - q[0]) * a.y) * turn;
        let right = (right - s.n * right.dot(s.n)).normalize_or_zero();
        // Down the picture is +v.
        let up = s.n.cross(right) * -turn;
        Some((t, s.p, [right, up, s.n]))
    }

    /// Triangle and the weights of its second and third corner.
    pub(crate) fn on(&self, i: usize) -> Option<(u32, f32, f32)> {
        Some(self.at[i]).filter(|a| a.0 != NONE)
    }

    fn corners(&self, t: u32) -> [Vec3; 3] {
        let i = t as usize * 3;
        [0, 1, 2].map(|k| Vec3::from_array(self.draw.positions[self.draw.indices[i + k] as usize]))
    }

    fn spot(&self, i: usize) -> Option<Spot> {
        let (t, u, v) = self.at[i];
        if t == NONE {
            return None;
        }
        let q = self.corners(t);
        let k = t as usize * 3;
        let m = [0, 1, 2]
            .map(|c| Vec3::from_array(self.draw.normals[self.draw.indices[k + c] as usize]));
        let w = 1.0 - u - v;
        let face = (q[1] - q[0]).cross(q[2] - q[0]).normalize_or_zero();
        let p = q[0] * w + q[1] * u + q[2] * v;
        Some(Spot {
            inside: ((q[0] + q[1] + q[2]) / 3.0 - p).normalize_or_zero(),
            p,
            n: (m[0] * w + m[1] * u + m[2] * v)
                .try_normalize()
                .unwrap_or(face),
            face,
        })
    }

    /// Casts rays from the surface; one value per texel.
    pub fn probe(&self, bvh: &Bvh, probe: Probe) -> Vec<f32> {
        let n = self.size;
        let block = n.div_ceil(256).max(1);
        let side = n.div_ceil(block);
        // One texel of each block stands for it.
        let chosen: Vec<Option<(Spot, f32)>> = par::map(side * side, |b| {
            let (bx, by) = (b % side * block, b / side * block);
            let mid = block / 2;
            let mut order: Vec<(usize, usize)> = (0..block * block)
                .map(|k| (bx + k % block, by + k / block))
                .filter(|(x, y)| *x < n && *y < n)
                .collect();
            order.sort_by_key(|(x, y)| x.abs_diff(bx + mid) + y.abs_diff(by + mid));
            let spot = order.iter().find_map(|(x, y)| self.spot(y * n + x))?;
            Some((spot, self.look_around(bvh, &spot, probe, b as u32)))
        });
        par::map(n * n, |i| {
            let Some(spot) = self.spot(i) else {
                return 0.0;
            };
            let (x, y) = (i % n, i / n);
            let (mut sum, mut total) = (0.0, 0.0f32);
            for k in 0..9 {
                let (bx, by) = (
                    (x / block + k % 3).wrapping_sub(1),
                    (y / block + k / 3).wrapping_sub(1),
                );
                if bx >= side || by >= side {
                    continue;
                }
                let Some((s, v)) = &chosen[by * side + bx] else {
                    continue;
                };
                let mid = |b: usize| (b * block) as f32 + block as f32 / 2.0;
                let far = |a: usize, b: usize| {
                    1.0 - ((a as f32 + 0.5 - mid(b)) / (1.5 * block as f32))
                        .abs()
                        .min(1.0)
                };
                let w = far(x, bx) * far(y, by) * s.n.dot(spot.n).max(0.0).powi(8);
                // Parts that lie side by side in the picture need not on the mesh.
                let off = (s.p - spot.p).dot(spot.n).abs();
                let gap = (s.p - spot.p).length();
                if w > 0.0 && off <= gap * 0.5 + 1e-9 && gap <= self.near(block) {
                    sum += v * w;
                    total += w;
                }
            }
            if total > 0.05 {
                sum / total
            } else {
                self.look_around(bvh, &spot, probe, i as u32)
            }
        })
    }

    /// Share of 48 rays that meet the surface within reach: outward ones for a cavity, inward ones
    /// that leave through a side for an edge.
    fn look_around(&self, bvh: &Bvh, s: &Spot, probe: Probe, turn: u32) -> f32 {
        const RAYS: u32 = 48;
        let (reach, inward) = match probe {
            Probe::Edge(r) => (r as f32, true),
            Probe::Cavity(r) => (r as f32, false),
        };
        let axis = if inward { -s.face } else { s.face };
        if axis == Vec3::ZERO {
            return 0.0;
        }
        let (a, b) = axis.any_orthonormal_pair();
        let spin = crate::noise::random([turn.into(), 0, 0], 7) as f32;
        // A little inside its own triangle, or rays right at an edge miss the wall there.
        let from = s.p
            + s.inside * (reach * 5e-3)
            + axis * (reach * 1e-3 + s.p.abs().max_element() * 1e-6);
        // Not straight through a thin sheet.
        let beside = |t: u32| {
            let q = self.corners(t);
            (q[1] - q[0])
                .cross(q[2] - q[0])
                .normalize_or_zero()
                .dot(s.face)
                > -0.5
        };
        let mut met = 0;
        for k in 0..RAYS {
            // Evenly over the half sphere, more of them straight ahead.
            let u = (k as f32 + 0.5) / RAYS as f32;
            let phi = std::f32::consts::TAU * (k as f32 * 0.618_034 + spin).fract();
            let r = u.sqrt();
            let dir = (a * phi.cos() + b * phi.sin()) * r + axis * (1.0 - u).sqrt();
            let hit = bvh.trace(from, dir, reach, false, |_| true);
            met += u32::from(hit.is_some_and(|h| !inward || beside(h.tri)));
        }
        // At a right-angled edge half of them get out, and half meet the wall in such a corner.
        (met as f32 / RAYS as f32 * 2.0).min(1.0)
    }

    fn near(&self, block: usize) -> f32 {
        self.texel * block as f32 * 5.0
    }
}

/// The mesh's triangles, for [`Texels::probe`].
pub fn rays(texels: &Texels) -> Bvh {
    let tri = |t: u32| {
        let q = texels.corners(t);
        Tri {
            v0: q[0],
            e1: q[1] - q[0],
            e2: q[2] - q[0],
        }
    };
    let all: Vec<Tri> = (0..texels.draw.indices.len() as u32 / 3).map(tri).collect();
    Bvh::new(&all)
}

/// The values formulas can use when painting, in the order [`paint`] gives them.
pub fn vars(on_mesh: bool) -> [crate::expr::Var<'static>; 3] {
    let wind = |on: bool| {
        if on {
            [DVec3::X, DVec3::Y]
        } else {
            [DVec3::ZERO; 2]
        }
    };
    let var = |name, on| crate::expr::Var {
        name,
        wide: true,
        wind: wind(on),
    };
    [var("p", !on_mesh), var("n", false), var("uv", !on_mesh)]
}

/// Every output of the program at every texel. `p` is the place on the mesh, `n` the normal
/// and `uv` where a picture one metre wide would lie, seen from the nearest of six sides.
/// Without a mesh `p` and `uv` are the place in the picture, 0 to 1.
pub fn paint(
    program: &Program,
    outputs: usize,
    size: usize,
    on: Option<&Texels>,
) -> Vec<Vec<Vec3>> {
    paint_over(program, outputs, size, on, None, &[])
}

/// The same where other things stand around, for `cavity`, and with a map for each further
/// value that formulas can name.
pub fn paint_over(
    program: &Program,
    outputs: usize,
    size: usize,
    on: Option<&Texels>,
    around: Option<&Bvh>,
    more: &[&[Vec3]],
) -> Vec<Vec<Vec3>> {
    let probes: Vec<Vec<f32>> = match on {
        Some(t) if !program.probes.is_empty() => {
            let own = rays(t);
            let of = |p: &Probe| match (p, around) {
                (Probe::Cavity(_), Some(all)) => t.probe(all, *p),
                _ => t.probe(&own, *p),
            };
            program.probes.iter().map(of).collect()
        }
        _ => Vec::new(),
    };
    let mut out = vec![vec![Vec3::ZERO; size * size]; outputs];
    // The same stretch of every output, for one thread each.
    let mut parts: Vec<(usize, Vec<&mut [Vec3]>)> = Vec::new();
    let long = BATCH * 16;
    for o in &mut out {
        for (k, c) in o.chunks_mut(long).enumerate() {
            if parts.len() <= k {
                parts.push((k * long, Vec::new()));
            }
            parts[k].1.push(c);
        }
    }
    par::for_each(&mut parts, |(from, part)| {
        let mut room = Vec::new();
        let mut vars = vec![vec![DVec3::ZERO; BATCH]; 3 + more.len()];
        let mut seen = vec![vec![0.0; BATCH]; probes.len()];
        let mut place = [0; BATCH];
        let all = part.first().map_or(0, |p| p.len());
        let mut i = 0;
        while i < all {
            let mut n = 0;
            while i < all && n < BATCH {
                let t = *from + i;
                let known = match on {
                    None => {
                        let at = |v: usize| (v as f64 + 0.5) / size as f64;
                        let p = DVec3::new(at(t % size), at(t / size), 0.0);
                        Some((p, DVec3::Z, p))
                    }
                    Some(m) => m.spot(t).map(|s| {
                        let p = s.p.as_dvec3();
                        let f = s.face.as_dvec3();
                        let side = (0..6)
                            .max_by(|a, b| way(*a).dot(f).total_cmp(&way(*b).dot(f)))
                            .unwrap_or(0);
                        (p, s.n.as_dvec3(), flat(p, side).extend(0.0))
                    }),
                };
                if let Some((p, normal, uv)) = known {
                    (vars[0][n], vars[1][n], vars[2][n]) = (p, normal, uv);
                    for (v, map) in vars[3..].iter_mut().zip(more) {
                        v[n] = map[t].as_dvec3();
                    }
                    for (s, all) in seen.iter_mut().zip(&probes) {
                        s[n] = f64::from(all[t]);
                    }
                    place[n] = i;
                    n += 1;
                }
                i += 1;
            }
            program.run(n, &vars, &seen, &mut room);
            for (o, part) in part.iter_mut().enumerate() {
                for k in 0..n {
                    part[place[k]] = program.output(&room, o, k).as_vec3();
                }
            }
        }
    });
    out
}

/// The normal map of a surface raised by `height` metres, components -1 to 1, green up.
/// `wide` is the width of the picture in metres where there is no mesh.
pub fn normals(height: &[Vec3], size: usize, on: Option<&Texels>, wide: f64) -> Vec<Vec3> {
    let h = |i: usize| height[i].x;
    par::map(size * size, |i| {
        let (x, y) = (i % size, i / size);
        let Some(m) = on else {
            let k = size as f32 / wide as f32 / 2.0;
            let at = |x: usize, y: usize| h(y % size * size + x % size);
            let dx = (at(x + 1, y) - at(x + size - 1, y)) * k;
            let dy = (at(x, y + 1) - at(x, y + size - 1)) * k;
            return Vec3::new(-dx, dy, 1.0).normalize();
        };
        let Some(s) = m.spot(i) else {
            return Vec3::Z;
        };
        // How far the surface goes per texel to the right and down.
        let q = m.corners(m.at[i].0);
        let k = m.at[i].0 as usize * 3;
        let w = [0, 1, 2].map(|c| {
            glam::Vec2::from_array(m.draw.uvs[m.draw.indices[k + c] as usize]) * size as f32
        });
        let (e1, e2, a, b) = (q[1] - q[0], q[2] - q[0], w[1] - w[0], w[2] - w[0]);
        let area = a.perp_dot(b);
        if area == 0.0 {
            return Vec3::Z;
        }
        let right = (e1 * b.y - e2 * a.y) / area;
        let down = (e2 * a.x - e1 * b.x) / area;
        // Seen in the frame the picture lies in.
        let u = right.normalize_or_zero();
        let v = -(down - u * down.dot(u)).normalize_or_zero();
        let reach = right.length().max(down.length()) * 3.0;
        // The slope that fits those neighbours best that are neighbours on the mesh too.
        let (mut uu, mut uv, mut vv, mut hu, mut hv) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (dx, dy) in [(0, 1), (1, 0), (2, 1), (1, 2)] {
            let (x, y) = ((x + dx).wrapping_sub(1), (y + dy).wrapping_sub(1));
            if x >= size || y >= size {
                continue;
            }
            let j = y * size + x;
            let Some(way) = m.spot(j).map(|t| t.p - s.p) else {
                continue;
            };
            if way.length() < reach {
                let (a, b, d) = (way.dot(u), way.dot(v), h(j) - h(i));
                uu += a * a;
                uv += a * b;
                vv += b * b;
                hu += a * d;
                hv += b * d;
            }
        }
        let det = uu * vv - uv * uv;
        if det.is_nan() || det <= 1e-6 * uu * vv {
            return Vec3::Z;
        }
        Vec3::new(-(vv * hu - uv * hv) / det, -(uu * hv - uv * hu) / det, 1.0).normalize()
    })
}

/// Fills what the mesh does not use from what is next to it, so that nothing else shows at the
/// borders, even from afar.
pub fn spread(map: &mut [Vec3], on: &Texels) {
    let known = on.at.iter().map(|a| a.0 != NONE).collect();
    fill(map, known, on.size, 8);
}

/// Fills what is not known from what is next to it, `rounds` texels far, and the rest with the
/// mean.
pub fn fill(map: &mut [Vec3], mut known: Vec<bool>, n: usize, rounds: usize) {
    let count = known.iter().filter(|k| **k).count().max(1);
    let mean = map
        .iter()
        .zip(&known)
        .filter(|m| *m.1)
        .map(|m| m.0.as_dvec3())
        .sum::<DVec3>()
        / count as f64;
    let mut rim: Vec<usize> = (0..n * n).collect();
    for _ in 0..rounds {
        let mut new = Vec::new();
        rim.retain(|i| {
            if known[*i] {
                return false;
            }
            let (x, y) = (i % n, i / n);
            let (mut sum, mut total) = (Vec3::ZERO, 0.0);
            for (dx, dy) in [(0, 1), (1, 0), (2, 1), (1, 2)] {
                let (x, y) = ((x + dx).wrapping_sub(1), (y + dy).wrapping_sub(1));
                if x < n && y < n && known[y * n + x] {
                    sum += map[y * n + x];
                    total += 1.0;
                }
            }
            if total > 0.0 {
                new.push((*i, sum / total));
            }
            true
        });
        for (i, v) in new {
            map[i] = v;
            known[i] = true;
        }
    }
    for i in rim {
        if !known[i] {
            map[i] = mean.as_vec3();
        }
    }
}

/// Takes the grain out of light that was found at the texels of a picture, each with how far off
/// it may be, squared: every round looks twice as far for places that lie in the same surface and
/// are as bright, as far as one can tell (Dammertz 2010, Schied 2017). `soft` light has no
/// sharp edges that could get lost.
pub fn calm(light: &mut Vec<(Vec3, f32)>, spots: &[Option<(Vec3, Vec3)>], on: &Texels, soft: bool) {
    let (rounds, sure, same) = if soft { (6, 8.0, 0.06) } else { (5, 3.0, 0.01) };
    let n = on.size as isize;
    let level = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    for round in 0..rounds {
        let step = 1isize << round;
        let reach = on.texel() * step as f32;
        let old = std::mem::take(light);
        // One texel alone says little about how far off it is.
        let off = |i: usize| -> f32 {
            let (x, y) = (i as isize % n, i as isize / n);
            let (mut sum, mut all) = (0.0, 0.0);
            for (dx, dy) in (-1..=1).flat_map(|y| (-1..=1).map(move |x| (x, y))) {
                let (a, b) = (x + dx, y + dy);
                let j = (b * n + a) as usize;
                if (0..n).contains(&a) && (0..n).contains(&b) && spots[j].is_some() {
                    sum += old[j].1;
                    all += 1.0;
                }
            }
            sum / f32::max(all, 1.0)
        };
        *light = par::map(old.len(), |i| {
            let Some((p, out)) = spots[i] else {
                return old[i];
            };
            let (x, y) = (i as isize % n, i as isize / n);
            let own = level(old[i].0);
            let wide = sure * off(i).sqrt() + same * own + 1e-6;
            let (mut sum, mut spread, mut all) = (old[i].0 * 0.140_625, 0.0f32, 0.140_625f32);
            spread += old[i].1 * all * all;
            for (dx, dy) in (-2..=2).flat_map(|y| (-2..=2).map(move |x| (x, y))) {
                let (a, b) = (x + dx * step, y + dy * step);
                if dx == 0 && dy == 0 || !(0..n).contains(&a) || !(0..n).contains(&b) {
                    continue;
                }
                let j = (b * n + a) as usize;
                let Some((q, way)) = spots[j] else { continue };
                let to = q - p;
                if to.length_squared() > (4.0 * reach).powi(2) {
                    continue;
                }
                let share = |d: isize| [0.375f32, 0.25, 0.0625][d.unsigned_abs()];
                let mut w = share(dx) * share(dy) * way.dot(out).max(0.0).powi(32);
                w *= (-to.dot(out).abs() / reach - (level(old[j].0) - own).abs() / wide).exp();
                sum += old[j].0 * w;
                spread += old[j].1 * w * w;
                all += w;
            }
            (sum / all, spread / (all * all))
        });
    }
}

/// How the numbers of a map are kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kept {
    /// Colours, with the brightness steps of a screen.
    Color,
    Plain,
    /// -1 to 1.
    Signed,
}

/// A map as a PNG file, with an optional fourth channel.
pub fn png(map: &[Vec3], alpha: Option<&[Vec3]>, size: usize, kept: Kept) -> Vec<u8> {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let channel = |v: f32| match kept {
        Kept::Plain => byte(v),
        Kept::Signed => byte(v * 0.5 + 0.5),
        Kept::Color if v <= 0.003_130_8 => byte(v * 12.92),
        Kept::Color => byte(1.055 * v.powf(1.0 / 2.4) - 0.055),
    };
    let rows = par::map(size, |y| {
        let mut row = Vec::with_capacity(size * 4);
        for i in y * size..(y + 1) * size {
            row.extend(map[i].to_array().map(channel));
            row.extend(alpha.map(|a| byte(a[i].x)));
        }
        row
    });
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size as u32, size as u32);
    enc.set_color(if alpha.is_some() {
        png::ColorType::Rgba
    } else {
        png::ColorType::Rgb
    });
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut w = enc.write_header().expect("a header into memory");
    w.write_image_data(&rows.concat())
        .expect("as many bytes as the header says");
    w.finish().expect("an end into memory");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::{compile, Setting};

    fn meshes() -> Vec<Mesh> {
        vec![
            Mesh::cuboid([1.0, 2.0, 0.5]),
            Mesh::uv_sphere(0.5, 32, 16),
            Mesh::torus(0.5, 0.2, 48, 24),
            Mesh::cylinder(0.3, 1.0, 48),
        ]
    }

    #[test]
    fn grain_goes_and_the_edge_of_a_shadow_stays() {
        let on = Texels::new(&atlas(&Mesh::cuboid([1.0, 1.0, 1.0])), 128);
        let n = on.size;
        // The top: dark on one side, light on the other, with grain.
        let places: Vec<Option<(Vec3, Vec3)>> = (0..n * n)
            .map(|i| on.place(i).map(|(_, p, [_, _, out])| (p, out)))
            .collect();
        let truth = |p: Vec3| if p.x > 0.02 { 1.0 } else { 0.1 };
        let mut light: Vec<(Vec3, f32)> = places
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let grain = ((i * 7919) % 101) as f32 / 50.0 - 1.0;
                let c = s.map_or(0.0, |s| truth(s.0) * (1.0 + 0.3 * grain));
                (Vec3::splat(c), (0.17 * c) * (0.17 * c))
            })
            .collect();
        let off = |light: &[(Vec3, f32)]| -> f32 {
            let top = places.iter().zip(light);
            let top = top.filter_map(|(s, l)| s.filter(|s| s.1.y > 0.9).map(|s| (s, l)));
            let all: Vec<f32> = top.map(|(s, l)| (l.0.x - truth(s.0)).powi(2)).collect();
            (all.iter().sum::<f32>() / all.len() as f32).sqrt()
        };
        let before = off(&light);
        calm(&mut light, &places, &on, false);
        let after = off(&light);
        assert!(after < before * 0.35, "{before} then {after}");
    }

    #[test]
    fn an_atlas_uses_no_place_twice_and_most_of_the_picture() {
        for m in meshes() {
            let a = atlas(&m);
            let n = 400;
            let mut taken = vec![0u8; n * n];
            let d = a.to_draw_mesh();
            for c in d.indices.chunks_exact(3) {
                let q = [0, 1, 2].map(|k| glam::Vec2::from_array(d.uvs[c[k] as usize]) * n as f32);
                assert!(q
                    .iter()
                    .all(|q| q.min_element() >= 0.0 && q.max_element() <= n as f32));
                let area = (q[1] - q[0]).perp_dot(q[2] - q[0]);
                // Down is +v, so what is seen from outside turns the other way.
                assert!(area <= 1e-3, "mirrored: {area}");
                let lo = q[0].min(q[1]).min(q[2]).floor().as_usizevec2();
                let hi = q[0]
                    .max(q[1])
                    .max(q[2])
                    .ceil()
                    .as_usizevec2()
                    .min(glam::USizeVec2::splat(n));
                for i in (lo.y..hi.y).flat_map(|y| (lo.x..hi.x).map(move |x| y * n + x)) {
                    let p = glam::Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
                    let inside = (0..3)
                        .all(|k| (q[(k + 1) % 3] - q[k]).perp_dot(p - q[k]) * area.signum() > 1e-2);
                    taken[i] += u8::from(inside && area != 0.0);
                }
            }
            assert!(taken.iter().all(|t| *t < 2), "overlap");
            let used = taken.iter().filter(|t| **t == 1).count() as f64 / (n * n) as f64;
            assert!(used > 0.4, "{used}");
        }
    }

    #[test]
    fn what_winds_over_itself_is_cut() {
        // A ramp of two turns: all of it faces up, and the second lies over the first.
        let n = 48u32;
        let at = |i: u32| std::f64::consts::TAU * 2.0 * f64::from(i) / f64::from(n);
        let ring = |i: u32| [0.3, 1.0].map(|r| [r * at(i).cos(), at(i) * 0.05, -r * at(i).sin()]);
        let ramp = Mesh {
            positions: (0..=n).flat_map(ring).collect(),
            faces: (0..n)
                .map(|i| crate::Face {
                    indices: vec![2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2],
                    uvs: Vec::new(),
                    tag: None,
                })
                .collect(),
            colors: Vec::new(),
            smooth_deg: None,
        };
        let a = atlas(&ramp);
        let mut taken = HashSet::new();
        for f in &a.faces {
            let q: Vec<DVec2> = f
                .uvs
                .iter()
                .map(|u| glam::Vec2::from_array(*u).as_dvec2())
                .collect();
            covers(&q, 1.0 / 300.0, |c| assert!(taken.insert(c), "{c:?} twice"));
        }
        assert!(taken.len() > 20_000, "{}", taken.len());
    }

    fn painted(m: &Mesh, text: &str) -> (Texels, Vec<Vec3>) {
        let t = Texels::new(&atlas(m), 256);
        let vars = vars(true);
        let of = Setting {
            lets: &Default::default(),
            vars: &vars,
            seed: 0,
            reach: Some(0.05),
        };
        let p = compile(&of, &[("o", text, true)]).unwrap();
        let mut out = paint(&p, 1, 256, Some(&t));
        (t, out.remove(0))
    }

    #[test]
    fn edges_and_corners_are_found() {
        let (t, v) = painted(&Mesh::cuboid([1.0, 1.0, 1.0]), "edge(0.1)");
        for (i, v) in v.iter().enumerate() {
            let Some(s) = t.spot(i) else { continue };
            let mut c = s.p.abs().to_array();
            c.sort_by(f32::total_cmp);
            let far = 0.5 - c[1];
            if far > 0.13 {
                assert!(v.x < 0.05, "{far} {}", v.x);
            } else if far < 0.01 {
                assert!(v.x > 0.5, "{far} {}", v.x);
            }
        }
        // Two boxes that make an inner corner.
        let mut m = Mesh::cuboid([1.0, 0.2, 1.0]);
        let mut b = Mesh::cuboid([0.2, 1.0, 1.0]);
        for p in &mut b.positions {
            p[1] += 0.6;
        }
        let k = m.positions.len() as u32;
        m.positions.extend(b.positions);
        m.faces.extend(b.faces.into_iter().map(|mut f| {
            f.indices.iter_mut().for_each(|i| *i += k);
            f
        }));
        let (t, v) = painted(&m, "cavity(0.1)");
        let (mut deep, mut open) = (0, 0);
        for (i, v) in v.iter().enumerate() {
            let Some(s) = t.spot(i) else { continue };
            if s.n.y > 0.9 && s.p.y < 0.2 && s.p.z.abs() < 0.3 {
                let far = s.p.x.abs() - 0.1;
                if far > 0.0 && far < 0.01 {
                    deep += 1;
                    assert!(v.x > 0.6, "{far} {}", v.x);
                } else if far > 0.13 {
                    open += 1;
                    assert!(v.x < 0.05, "{far} {}", v.x);
                }
            }
        }
        assert!(deep > 5 && open > 50);
    }

    #[test]
    fn heights_tilt_the_normal_the_right_way() {
        // Rising along each axis by a tenth.
        let mut bad = 0;
        for m in meshes() {
            for (axis, text) in ["p.x * 0.1", "p.y * 0.1", "p.z * 0.1"].iter().enumerate() {
                let (t, h) = painted(&m, text);
                let map = normals(&h, 256, Some(&t), 1.0);
                let mut worst = 0.0f32;
                let mut seen = 0;
                for (i, m) in map.iter().enumerate() {
                    let Some(s) = t.spot(i) else { continue };
                    if t.at[i].1.min(t.at[i].2).min(1.0 - t.at[i].1 - t.at[i].2) < 0.2 {
                        continue;
                    }
                    let up = Vec3::AXES[axis] * 0.1;
                    let want = (s.face - (up - s.face * up.dot(s.face))).normalize();
                    // The frame the shader makes from positions and UVs.
                    let q = t.corners(t.at[i].0);
                    let k = t.at[i].0 as usize * 3;
                    let w = [0, 1, 2].map(|c| {
                        glam::Vec2::from_array(t.draw.uvs[t.draw.indices[k + c] as usize])
                    });
                    let (e1, e2, a, b) = (q[1] - q[0], q[2] - q[0], w[1] - w[0], w[2] - w[0]);
                    let f = a.perp_dot(b);
                    let right = ((e1 * b.y - e2 * a.y) / f).normalize();
                    let up = -(e2 * a.x - e1 * b.x) / f;
                    let up = (up - right * up.dot(right)).normalize();
                    let got = (right * m.x + up * m.y + s.face * m.z).normalize();
                    worst = worst.max(got.angle_between(want).to_degrees());
                    seen += 1;
                }
                println!("{text}: {worst} of {seen}");
                if seen < 500 || worst > 0.6 {
                    bad += 1;
                }
            }
        }
        assert_eq!(bad, 0);
    }
}

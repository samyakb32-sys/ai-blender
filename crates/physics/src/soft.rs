//! Soft solids: jelly, rubber, cushions, clay.
//!
//! An even grid of cells around the mesh carries it along. Each cell is cut into five
//! tetrahedra that want their shape and their volume back (position based, with the true
//! stiffness of the material, in many short steps). The mesh's own points meet the world, so
//! things touch what is seen and not the cells.

use super::{v, w, PhysicsWorld};
use glam::{DAffine3, DMat3, DQuat, DVec3};
use rapier3d_f64::parry::shape::{TriMesh, TriMeshFlags};
use rapier3d_f64::prelude as r;
use rapier3d_f64::prelude::PointQuery;
use std::collections::BTreeMap;

/// Short steps in a second.
const RATE: f64 = 1200.0;
/// Most points of a mesh that feel for other things.
const FEELERS: usize = 2500;
/// Fastest that what starts inside something is pushed out, in cells a second.
const PUSH: f64 = 20.0;

/// Something that gives way and comes back.
#[derive(Debug, Clone, PartialEq)]
pub struct Soft {
    /// In the world, at the start.
    pub points: Vec<DVec3>,
    /// A closed surface, facing out.
    pub triangles: Vec<[u32; 3]>,
    /// Edge of the cells it is worked out with.
    pub cell: f64,
    /// Kilograms per cubic metre.
    pub density: f64,
    /// Pascals.
    pub stiffness: f64,
    /// How much it keeps its volume: 0 like foam, towards 0.5 like water.
    pub fullness: f64,
    /// Share of its wobble it loses in a second, as a rate.
    pub damping: f64,
    /// How far it can be bent and still come back; what goes beyond stays. None: always.
    pub gives: Option<f64>,
    pub friction: f64,
    pub velocity: DVec3,
    /// Radians per second about the middle.
    pub spin: DVec3,
    /// Points of the mesh that are held; what is near them is, too. Empty: none.
    pub held: Vec<bool>,
    /// The frame at which all that is held lets go.
    pub release: Option<usize>,
    /// The way from the start to every frame for what is held, if that moves.
    pub led: Vec<DAffine3>,
}

/// A place on the grid: the eight corners of its cell, and how much of each.
#[derive(Clone, Copy)]
struct Tie {
    corner: [u32; 8],
    weight: [f64; 8],
}

struct Tetra {
    corner: [u32; 4],
    /// From its edges to how it is bent.
    back: DMat3,
    volume: f64,
    turn: DQuat,
}

/// A feeler that is near something.
struct Touch {
    /// The feeler.
    of: usize,
    /// Where it may not pass: a point, and the way out there.
    at: DVec3,
    out: DVec3,
    friction: f64,
    with: With,
}

enum With {
    /// A rigid thing, by its place in the list.
    Rigid(usize),
    Soft(usize, Tie),
}

/// A rigid thing while the soft ones move: how far it has gone since then.
struct Rigid {
    body: Option<r::RigidBodyHandle>,
    middle: DVec3,
    /// One over its mass, and over what it takes to turn it.
    light: f64,
    turns: DMat3,
    lin: DVec3,
    ang: DVec3,
    gone: DVec3,
    turned: DVec3,
    met: bool,
}

pub(crate) struct Jelly {
    cell: f64,
    start: Vec<DVec3>,
    now: Vec<DVec3>,
    before: Vec<DVec3>,
    speed: Vec<DVec3>,
    /// One over the mass; none for what is held.
    light: Vec<f64>,
    free: Vec<f64>,
    tetras: Vec<Tetra>,
    edges: Vec<[u32; 2]>,
    /// For every point of the mesh.
    ties: Vec<(Tie, [DVec3; 8])>,
    feelers: Vec<Tie>,
    pins: Vec<u32>,
    /// Its surface at the start, for others to feel, and where a cell is in the list.
    skin: Option<TriMesh>,
    low: DVec3,
    n: [usize; 3],
    cells: Vec<Option<[u32; 8]>>,
    /// The tetrahedra of each cell.
    first: Vec<u32>,
}

/// How often a line along x from every place crosses the surface before it, as in or out.
fn insides(
    points: &[DVec3],
    triangles: &[[u32; 3]],
    low: DVec3,
    step: f64,
    n: [usize; 3],
) -> Vec<bool> {
    let mut hits: Vec<Vec<f64>> = vec![Vec::new(); n[1] * n[2]];
    let local: Vec<DVec3> = points.iter().map(|p| (*p - low) / step).collect();
    // A little off the middle, so that no line runs along an edge.
    let off = |k: usize| k as f64 + 0.5 + 1.37e-5 + k as f64 * 1.1e-8;
    for t in triangles {
        let [a, b, c] = t.map(|i| local[i as usize]);
        let span = |l: f64, h: f64, n: usize| {
            let to = (h + 1.0).clamp(0.0, n as f64) as usize;
            ((l - 1.0).max(0.0) as usize, to)
        };
        let (y0, y1) = span(a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y), n[1]);
        let (z0, z1) = span(a.z.min(b.z).min(c.z), a.z.max(b.z).max(c.z), n[2]);
        for z in z0..z1 {
            for y in y0..y1 {
                let (py, pz) = (off(y), off(z));
                let side = |p: DVec3, q: DVec3| (q.y - p.y) * (pz - p.z) - (q.z - p.z) * (py - p.y);
                // The same edge gives the same sign to both of its triangles.
                let edge = |p: DVec3, q: DVec3| {
                    if (p.y, p.z, p.x) <= (q.y, q.z, q.x) {
                        side(p, q)
                    } else {
                        -side(q, p)
                    }
                };
                let (u, v, w) = (edge(b, c), edge(c, a), edge(a, b));
                if (u > 0.0 && v > 0.0 && w > 0.0) || (u < 0.0 && v < 0.0 && w < 0.0) {
                    hits[y + n[1] * z].push((a.x * u + b.x * v + c.x * w) / (u + v + w));
                }
            }
        }
    }
    let mut inside = vec![false; n[0] * n[1] * n[2]];
    for (line, hits) in hits.iter_mut().enumerate() {
        hits.sort_by(f64::total_cmp);
        for pair in hits.chunks_exact(2) {
            let a = (pair[0] - 0.5).ceil().clamp(0.0, n[0] as f64) as usize;
            let b = (pair[1] + 0.5).floor().clamp(0.0, n[0] as f64) as usize;
            for x in a..b.max(a) {
                inside[line * n[0] + x] = true;
            }
        }
    }
    inside
}

/// The cube root, the same on every machine.
fn cube_root(x: f64) -> f64 {
    let mut y = if x > 1.0 { x.sqrt() } else { 1.0 };
    for _ in 0..40 {
        let next = (2.0 * y + x / (y * y)) / 3.0;
        if (next - y).abs() <= 1e-14 * y {
            break;
        }
        y = next;
    }
    y
}

/// How long the axes of a stretch are, and which way they lie (Jacobi).
fn axes(m: DMat3) -> (DVec3, DMat3) {
    let mut a = m;
    let mut turned = DMat3::IDENTITY;
    for _ in 0..12 {
        let (mut p, mut q, mut most) = (0, 1, 0.0);
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            if a.col(j)[i].abs() > most {
                (p, q, most) = (i, j, a.col(j)[i].abs());
            }
        }
        if most <= 1e-14 * (a.x_axis.x.abs() + a.y_axis.y.abs() + a.z_axis.z.abs()) {
            break;
        }
        let far = (a.col(q)[q] - a.col(p)[p]) / (2.0 * a.col(q)[p]);
        let t = far.signum() / (far.abs() + (far * far + 1.0).sqrt());
        let c = 1.0 / (t * t + 1.0).sqrt();
        let mut j = DMat3::IDENTITY;
        j.col_mut(p)[p] = c;
        j.col_mut(q)[q] = c;
        j.col_mut(q)[p] = t * c;
        j.col_mut(p)[q] = -t * c;
        a = j.transpose() * a * j;
        turned *= j;
    }
    let long = DVec3::new(a.x_axis.x, a.y_axis.y, a.z_axis.z);
    (long.max(DVec3::ZERO), turned)
}

impl Tetra {
    fn bent(&self, now: &[DVec3]) -> DMat3 {
        let [a, b, c, d] = self.corner.map(|i| now[i as usize]);
        DMat3::from_cols(b - a, c - a, d - a) * self.back
    }

    /// Follows the turn of the cell: a few steps from where it was.
    fn follow(&mut self, bent: &DMat3) {
        for _ in 0..2 {
            let m = DMat3::from_quat(self.turn);
            let (mut by, mut along) = (DVec3::ZERO, 0.0);
            for k in 0..3 {
                by += m.col(k).cross(bent.col(k));
                along += m.col(k).dot(bent.col(k));
            }
            let by = by / (along.abs() + 1e-9);
            if by.length_squared() < 1e-20 {
                break;
            }
            let half = by * 0.5;
            let q = DQuat::from_xyzw(half.x, half.y, half.z, 1.0);
            self.turn = (q.normalize() * self.turn).normalize();
        }
    }

    /// Pulls the corners so that what is off by `off` becomes less, by its softness.
    fn pull(&self, now: &mut [DVec3], light: &[f64], off: f64, slope: &DMat3, soft: f64) {
        let m = *slope * self.back.transpose();
        let g = [
            -(m.x_axis + m.y_axis + m.z_axis),
            m.x_axis,
            m.y_axis,
            m.z_axis,
        ];
        let i = self.corner.map(|i| i as usize);
        let sum: f64 = (0..4).map(|k| light[i[k]] * g[k].length_squared()).sum();
        if sum > 0.0 {
            let by = -off / (sum + soft);
            for k in 0..4 {
                now[i[k]] += g[k] * (by * light[i[k]]);
            }
        }
    }

    /// Keeps a bend beyond what the material takes.
    fn yield_to(&mut self, now: &[DVec3], gives: f64) {
        let bent = self.bent(now);
        let (long, way) = axes(bent.transpose() * bent);
        if long.min_element() < 1e-4 || bent.determinant() <= 0.0 {
            return;
        }
        let long = DVec3::new(long.x.sqrt(), long.y.sqrt(), long.z.sqrt());
        // Squeezing it as a whole leaves no trace.
        let all = cube_root(long.element_product());
        let shape = long / all;
        let kept = shape.clamp(DVec3::splat(1.0 / (1.0 + gives)), DVec3::splat(1.0 + gives));
        if kept == shape {
            return;
        }
        let by = kept / shape;
        let by = by / cube_root(by.element_product());
        let back = self.back * (way * DMat3::from_diagonal(by) * way.transpose());
        // Beyond this the cells would be slivers.
        if back.is_finite() && back.determinant() > 0.0 {
            let long = back
                .x_axis
                .length()
                .max(back.y_axis.length())
                .max(back.z_axis.length());
            let was = cube_root(back.determinant());
            if long < 6.0 * was {
                self.back = back;
            }
        }
    }
}

impl Tie {
    fn at(&self, list: &[DVec3]) -> DVec3 {
        let each = self.corner.iter().zip(self.weight);
        each.map(|(i, w)| list[*i as usize] * w).sum()
    }
    /// How easily it is moved.
    fn light(&self, light: &[f64]) -> f64 {
        let each = self.corner.iter().zip(self.weight);
        each.map(|(i, w)| light[*i as usize] * w * w).sum()
    }
    fn push(&self, list: &mut [DVec3], light: &[f64], by: DVec3) {
        for (i, w) in self.corner.iter().zip(self.weight) {
            list[*i as usize] += by * (w * light[*i as usize]);
        }
    }
}

impl Jelly {
    /// None: the mesh encloses nothing.
    pub fn new(s: &Soft) -> Option<Self> {
        const FINER: usize = 3;
        let first = *s.points.first()?;
        let (lo, hi) = s
            .points
            .iter()
            .fold((first, first), |(l, h), p| (l.min(*p), h.max(*p)));
        if !(s.cell > 0.0 && (hi - lo).is_finite()) {
            return None;
        }
        // As many cells as it takes, with the mesh in the middle of them.
        let count = ((hi - lo) / s.cell - 1e-6).ceil().max(DVec3::ONE);
        let low = (lo + hi) / 2.0 - count * (s.cell / 2.0);
        let n = [count.x as usize, count.y as usize, count.z as usize];
        let fine = n.map(|n| n * FINER);
        let inside = insides(&s.points, &s.triangles, low, s.cell / FINER as f64, fine);
        let mut full = vec![0.0f64; n[0] * n[1] * n[2]];
        let one = 1.0 / FINER.pow(3) as f64;
        for (i, _) in inside.iter().enumerate().filter(|(_, x)| **x) {
            let c =
                [i % fine[0], i / fine[0] % fine[1], i / (fine[0] * fine[1])].map(|c| c / FINER);
            full[c[0] + n[0] * (c[1] + n[1] * c[2])] += one;
        }
        let place = |p: DVec3| {
            let x = (p - low) / s.cell;
            [0, 1, 2].map(|a| (x[a].max(0.0) as usize).min(n[a] - 1))
        };
        if full.iter().all(|f| *f == 0.0) {
            return None;
        }
        // Thin parts have cells, too.
        for p in &s.points {
            let c = place(*p);
            let f = &mut full[c[0] + n[0] * (c[1] + n[1] * c[2])];
            *f = f.max(0.08);
        }
        let mut number: BTreeMap<[usize; 3], u32> = BTreeMap::new();
        let mut start = Vec::new();
        let mut cells: Vec<Option<[u32; 8]>> = vec![None; full.len()];
        let mut mass: Vec<f64> = Vec::new();
        let mut tetras = Vec::new();
        let mut from = vec![0u32; full.len() + 1];
        for (i, f) in full.iter().enumerate() {
            from[i + 1] = from[i];
            if *f == 0.0 {
                continue;
            }
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            let corner: [u32; 8] = std::array::from_fn(|k| {
                let at = [c[0] + (k & 1), c[1] + (k >> 1 & 1), c[2] + (k >> 2)];
                *number.entry(at).or_insert_with(|| {
                    let p = DVec3::new(at[0] as f64, at[1] as f64, at[2] as f64);
                    start.push(low + p * s.cell);
                    mass.push(0.0);
                    start.len() as u32 - 1
                })
            });
            cells[i] = Some(corner);
            let volume = s.cell.powi(3) * f;
            corner
                .iter()
                .for_each(|k| mass[*k as usize] += volume * s.density / 8.0);
            // Cut the other way in every other cell, so that no direction is stiffer.
            let cut = if (c[0] + c[1] + c[2]).is_multiple_of(2) {
                [
                    [0, 1, 2, 4],
                    [3, 2, 1, 7],
                    [5, 4, 7, 1],
                    [6, 7, 4, 2],
                    [1, 2, 4, 7],
                ]
            } else {
                [
                    [1, 3, 0, 5],
                    [2, 0, 3, 6],
                    [4, 5, 6, 0],
                    [7, 6, 5, 3],
                    [0, 3, 5, 6],
                ]
            };
            for t in cut {
                let mut corner = t.map(|k: usize| corner[k]);
                let edges = |c: [u32; 4]| {
                    let [a, b, c, d] = c.map(|i| start[i as usize]);
                    DMat3::from_cols(b - a, c - a, d - a)
                };
                if edges(corner).determinant() < 0.0 {
                    corner.swap(2, 3);
                }
                let m = edges(corner);
                tetras.push(Tetra {
                    corner,
                    back: m.inverse(),
                    volume: m.determinant() / 6.0 * f,
                    turn: DQuat::IDENTITY,
                });
                from[i + 1] += 1;
            }
        }
        let tie = |p: DVec3| -> Option<Tie> {
            let c = place(p);
            let corner = cells[c[0] + n[0] * (c[1] + n[1] * c[2])]?;
            Some(Tie::new(corner, (p - low) / s.cell, c))
        };
        let ties: Vec<(Tie, [DVec3; 8])> = s
            .points
            .iter()
            .filter_map(|p| tie(*p).map(|t| (t, t.corner.map(|i| *p - start[i as usize]))))
            .collect();
        if ties.len() != s.points.len() {
            return None;
        }
        // The feelers: every point, or one of those that lie close together.
        let feelers = if ties.len() <= FEELERS {
            ties.iter().map(|t| t.0).collect()
        } else {
            let mut seen = BTreeMap::new();
            for (p, t) in s.points.iter().zip(&ties) {
                let c = ((*p - low) / s.cell * 2.5).as_ivec3();
                seen.entry(c.to_array()).or_insert(t.0);
            }
            seen.into_values().collect()
        };
        let mut light: Vec<f64> = mass.iter().map(|m| 1.0 / m).collect();
        let free = light.clone();
        let mut pins = Vec::new();
        if s.held.iter().any(|h| *h) {
            let mut share = vec![(0.0, 0.0); start.len()];
            for (t, held) in ties.iter().zip(&s.held) {
                for (i, w) in t.0.corner.iter().zip(t.0.weight) {
                    let s = &mut share[*i as usize];
                    s.0 += if *held { w } else { 0.0 };
                    s.1 += w;
                }
            }
            let all = s.held.iter().all(|h| *h);
            let held = |i: &u32| {
                let s = share[*i as usize];
                all || s.0 > 0.5 * s.1
            };
            pins = (0..start.len() as u32).filter(held).collect();
            pins.iter().for_each(|i| light[*i as usize] = 0.0);
        }
        let mut edges: Vec<[u32; 2]> = Vec::new();
        for t in &tetras {
            for (a, b) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
                let (a, b) = (t.corner[a], t.corner[b]);
                edges.push([a.min(b), a.max(b)]);
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let flags = TriMeshFlags::ORIENTED | TriMeshFlags::DELETE_DEGENERATE_TRIANGLES;
        let points = s.points.iter().map(|p| v(*p)).collect();
        let mut out = Jelly {
            cell: s.cell,
            now: start.clone(),
            before: start.clone(),
            speed: vec![DVec3::ZERO; start.len()],
            start,
            light,
            free,
            tetras,
            edges,
            ties,
            feelers,
            pins,
            skin: TriMesh::with_flags(points, s.triangles.clone(), flags).ok(),
            low,
            n,
            cells,
            first: from,
        };
        out.push_off(s);
        Some(out)
    }

    /// Sets what is free off with the speed it starts with, on top of what it has.
    fn push_off(&mut self, s: &Soft) {
        let mass: f64 = self.free.iter().map(|l| 1.0 / l).sum();
        let each = self.now.iter().zip(&self.free);
        let middle = each.map(|(p, l)| *p / *l).sum::<DVec3>() / mass;
        for ((v, p), l) in self.speed.iter_mut().zip(&self.now).zip(&self.light) {
            if *l > 0.0 {
                *v += s.velocity + s.spin.cross(*p - middle);
            }
        }
    }

    pub fn let_go(&mut self, s: &Soft) {
        let all = self.pins.len() == self.start.len();
        self.pins.clear();
        self.light.clone_from(&self.free);
        if all {
            self.push_off(s);
        }
    }

    /// Where the points of the mesh are.
    pub fn points(&self) -> Vec<DVec3> {
        // How the surroundings of every corner are turned and stretched: blended, the cells
        // do not show.
        let mut bent = vec![(DMat3::ZERO, 0.0); self.now.len()];
        for t in &self.tetras {
            let edges = t.corner.map(|i| self.now[i as usize]);
            let rest = t.corner.map(|i| self.start[i as usize]);
            let m = |c: [DVec3; 4]| DMat3::from_cols(c[1] - c[0], c[2] - c[0], c[3] - c[0]);
            let f = m(edges) * m(rest).inverse();
            for i in t.corner {
                bent[i as usize].0 += f * t.volume;
                bent[i as usize].1 += t.volume;
            }
        }
        let bent: Vec<DMat3> = bent.iter().map(|(f, v)| *f * (1.0 / v)).collect();
        let at = |(t, from): &(Tie, [DVec3; 8])| {
            let mut p = DVec3::ZERO;
            for ((i, w), from) in t.corner.iter().zip(t.weight).zip(from) {
                let i = *i as usize;
                p += (self.now[i] + bent[i] * *from) * w;
            }
            p
        };
        self.ties.iter().map(at).collect()
    }

    fn bounds(&self) -> (DVec3, DVec3) {
        let start = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        let each = self.now.iter();
        each.fold(start, |(l, h), p| (l.min(*p), h.max(*p)))
    }

    /// Where a place in the world is inside it: its place at the start.
    fn inside(&self, p: DVec3, near: &Near) -> Option<DVec3> {
        for k in near.at(p)? {
            let t = &self.tetras[*k as usize];
            let [a, b, c, d] = t.corner.map(|i| self.now[i as usize]);
            let m = DMat3::from_cols(b - a, c - a, d - a);
            if m.determinant().abs() < 1e-6 * self.cell.powi(3) {
                continue;
            }
            let u = m.inverse() * (p - a);
            if u.min_element() < 0.0 || u.element_sum() > 1.0 {
                continue;
            }
            let [a, b, c, d] = t.corner.map(|i| self.start[i as usize]);
            return Some(a + (b - a) * u.x + (c - a) * u.y + (d - a) * u.z);
        }
        None
    }

    fn step(&mut self, s: &Soft, time: f64, pull: DVec3, back: bool) {
        for i in 0..self.now.len() {
            self.before[i] = self.now[i];
            if self.light[i] > 0.0 {
                self.speed[i] += pull * time;
                self.now[i] += self.speed[i] * time;
            }
        }
        let (e, f) = (s.stiffness, s.fullness);
        let (shape, whole) = (e / (2.0 * (1.0 + f)), e * f / ((1.0 + f) * (1.0 - 2.0 * f)));
        let per = 1.0 / (time * time);
        let count = self.tetras.len();
        for k in 0..count {
            // To and fro, so that no side is always first.
            let t = &mut self.tetras[if back { count - 1 - k } else { k }];
            let bent = t.bent(&self.now);
            t.follow(&bent);
            let off = bent - DMat3::from_quat(t.turn);
            let far = (off.x_axis.length_squared()
                + off.y_axis.length_squared()
                + off.z_axis.length_squared())
            .sqrt();
            if far > 1e-9 {
                let soft = per / (2.0 * shape * t.volume);
                t.pull(&mut self.now, &self.light, far, &(off * (1.0 / far)), soft);
            }
            if whole > 0.0 {
                let bent = t.bent(&self.now);
                let (a, b, c) = (bent.x_axis, bent.y_axis, bent.z_axis);
                let slope = DMat3::from_cols(b.cross(c), c.cross(a), a.cross(b));
                let soft = per / (whole * t.volume);
                t.pull(
                    &mut self.now,
                    &self.light,
                    a.dot(slope.x_axis) - 1.0,
                    &slope,
                    soft,
                );
            }
        }
    }

    /// Gives every corner the speed of its way, and lets the wobble die down.
    fn finish(&mut self, s: &Soft, time: f64) {
        for i in 0..self.now.len() {
            self.speed[i] = (self.now[i] - self.before[i]) / time;
        }
        let ease = s.damping * time;
        let ease = ease / (1.0 + ease);
        if ease > 0.0 {
            for [a, b] in &self.edges {
                let (a, b) = (*a as usize, *b as usize);
                let light = self.light[a] + self.light[b];
                if light == 0.0 {
                    continue;
                }
                let way = (self.now[b] - self.now[a]).normalize_or_zero();
                let by = way * ((self.speed[b] - self.speed[a]).dot(way) * ease / light);
                self.speed[a] += by * self.light[a];
                self.speed[b] -= by * self.light[b];
            }
        }
    }
}

impl Tie {
    fn new(corner: [u32; 8], x: DVec3, c: [usize; 3]) -> Self {
        let u = [0, 1, 2].map(|a| (x[a] - c[a] as f64).clamp(0.0, 1.0));
        let weight = std::array::from_fn(|k| {
            let part = |a: usize| if k >> a & 1 == 1 { u[a] } else { 1.0 - u[a] };
            part(0) * part(1) * part(2)
        });
        Tie { corner, weight }
    }
}

/// The tetrahedra of a soft body by the places they are at.
struct Near {
    low: DVec3,
    step: f64,
    n: [usize; 3],
    list: Vec<Vec<u32>>,
}

impl Near {
    fn new(j: &Jelly) -> Self {
        let (low, high) = j.bounds();
        let step = (j.cell * 1.2).max((high - low).max_element() / 60.0);
        let n = ((high - low) / step).ceil().max(DVec3::ONE);
        let n = [n.x as usize, n.y as usize, n.z as usize];
        let mut out = Near {
            low,
            step,
            n,
            list: vec![Vec::new(); n[0] * n[1] * n[2]],
        };
        for (k, t) in j.tetras.iter().enumerate() {
            let c = t.corner.map(|i| j.now[i as usize]);
            let a = out.place(c[0].min(c[1]).min(c[2]).min(c[3]));
            let b = out.place(c[0].max(c[1]).max(c[2]).max(c[3]));
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        out.list[x + n[0] * (y + n[1] * z)].push(k as u32);
                    }
                }
            }
        }
        out
    }

    fn place(&self, p: DVec3) -> [usize; 3] {
        let x = (p - self.low) / self.step;
        [0, 1, 2].map(|a| (x[a].max(0.0) as usize).min(self.n[a] - 1))
    }

    fn at(&self, p: DVec3) -> Option<&[u32]> {
        let high =
            self.low + DVec3::new(self.n[0] as f64, self.n[1] as f64, self.n[2] as f64) * self.step;
        if p.cmplt(self.low).any() || p.cmpgt(high).any() {
            return None;
        }
        let c = self.place(p);
        Some(&self.list[c[0] + self.n[0] * (c[1] + self.n[1] * c[2])])
    }
}

/// Everything soft in a world.
#[derive(Default)]
pub(crate) struct Softs {
    pub list: Vec<Option<Jelly>>,
}

impl Softs {
    pub fn new(of: &[Soft]) -> Self {
        Softs {
            list: of.iter().map(Jelly::new).collect(),
        }
    }

    /// Goes on by `time`; `frame` and the part of it that is over then, for what is led. Rigid
    /// bodies are pushed: they get their speed here, and go there with the world's own step.
    pub fn advance(
        &mut self,
        sim: &mut PhysicsWorld,
        of: &[Soft],
        time: f64,
        (frame, from, to): (usize, f64, f64),
    ) {
        if self.list.iter().all(Option::is_none) {
            return;
        }
        let (mut rigids, touches) = self.feel(sim, of, time);
        let count = (time * RATE).ceil().max(1.0) as usize;
        let short = time / count as f64;
        let pull = w(sim.gravity);
        for k in 0..count {
            let part = from + (to - from) * (k + 1) as f64 / count as f64;
            for (s, j) in of.iter().zip(&mut self.list) {
                let Some(j) = j else { continue };
                j.step(s, short, pull, k % 2 == 1);
                if let Some([a, b]) = s.led.get(frame..frame + 2) {
                    for i in &j.pins {
                        let p = j.start[*i as usize];
                        j.now[*i as usize] =
                            a.transform_point3(p).lerp(b.transform_point3(p), part);
                    }
                }
            }
            for g in &mut rigids {
                g.gone += g.lin * short;
                g.turned += g.ang * short;
            }
            for (i, list) in touches.iter().enumerate() {
                for t in list {
                    self.meet(i, t, &mut rigids, short);
                }
            }
            for (s, j) in of.iter().zip(&mut self.list) {
                if let Some(j) = j {
                    j.finish(s, short);
                }
            }
        }
        for (s, j) in of.iter().zip(&mut self.list) {
            if let (Some(gives), Some(j)) = (s.gives, j.as_mut()) {
                j.tetras.iter_mut().for_each(|t| t.yield_to(&j.now, gives));
            }
        }
        for g in rigids.iter().filter(|g| g.met && g.light > 0.0) {
            if let Some(b) = g.body.and_then(|b| sim.bodies.get_mut(b)) {
                b.set_linvel(v(g.lin), true);
                b.set_angvel(v(g.ang), true);
            }
        }
    }

    /// What every feeler could meet before it feels again.
    fn feel(&self, sim: &PhysicsWorld, of: &[Soft], time: f64) -> (Vec<Rigid>, Vec<Vec<Touch>>) {
        let mut rigids: Vec<Rigid> = Vec::new();
        let mut number: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        let mut out: Vec<Vec<Touch>> = Vec::with_capacity(self.list.len());
        let near: Vec<Option<Near>> = if self.list.len() > 1 {
            self.list
                .iter()
                .map(|j| j.as_ref().map(Near::new))
                .collect()
        } else {
            Vec::new()
        };
        for (me, j) in self.list.iter().enumerate() {
            let mut list = Vec::new();
            let Some(j) = j else {
                out.push(list);
                continue;
            };
            let at: Vec<DVec3> = j.feelers.iter().map(|f| f.at(&j.now)).collect();
            let fast = j.speed.iter().map(|v| v.length_squared());
            let fast = fast.fold(0.0f64, f64::max).sqrt() * time;
            let (low, high) = j.bounds();
            for (_, c) in sim.colliders.iter() {
                let Some(owner) = c.parent() else { continue };
                let Some(body) = sim.bodies.get(owner) else {
                    continue;
                };
                let place = *body.position() * c.position_wrt_parent().copied().unwrap_or_default();
                let own = speed(body, time);
                let reach = fast + (own.0.length() * time) + j.cell * 0.3;
                let around = c.shape().compute_aabb(&place);
                let (lo, hi) = (w(around.mins) - reach, w(around.maxs) + reach);
                if low.cmpgt(hi).any() || high.cmplt(lo).any() {
                    continue;
                }
                let friction = (c.friction() + of[me].friction) / 2.0;
                let mut with = None;
                for (k, p) in at.iter().enumerate() {
                    if p.cmplt(lo).any() || p.cmpgt(hi).any() {
                        continue;
                    }
                    let q = c.shape().project_point(&place, v(*p), false);
                    let to = w(q.point);
                    let way = if q.is_inside { to - *p } else { *p - to };
                    let far = way.length();
                    if far > reach && !q.is_inside || far < 1e-12 {
                        continue;
                    }
                    let i = *with.get_or_insert_with(|| {
                        *number.entry(owner.into_raw_parts()).or_insert_with(|| {
                            rigids.push(Rigid::new(owner, body, own));
                            rigids.len() - 1
                        })
                    });
                    list.push(Touch {
                        of: k,
                        at: to,
                        out: way / far,
                        friction,
                        with: With::Rigid(i),
                    });
                }
            }
            for (other, near) in near.iter().enumerate().filter(|(o, _)| *o != me) {
                let (Some(o), Some(near)) = (&self.list[other], near) else {
                    continue;
                };
                let Some(skin) = &o.skin else { continue };
                let friction = (of[other].friction + of[me].friction) / 2.0;
                for (k, p) in at.iter().enumerate() {
                    let Some(rest) = o.inside(*p, near) else {
                        continue;
                    };
                    let q = skin.project_local_point(v(rest), false);
                    let to = w(q.point);
                    let way = if q.is_inside { to - rest } else { rest - to };
                    if way.length() < 1e-12 || !q.is_inside && way.length() > o.cell {
                        continue;
                    }
                    let Some((tie, bent)) = o.surroundings(to) else {
                        continue;
                    };
                    // A plane turns with the inverse of what it is in.
                    let out = (bent.inverse().transpose() * way).normalize_or_zero();
                    if out == DVec3::ZERO || !out.is_finite() {
                        continue;
                    }
                    list.push(Touch {
                        of: k,
                        at: DVec3::ZERO,
                        out,
                        friction,
                        with: With::Soft(other, tie),
                    });
                }
            }
            out.push(list);
        }
        (rigids, out)
    }

    /// Keeps a feeler out of what it is near.
    fn meet(&mut self, me: usize, t: &Touch, rigids: &mut [Rigid], time: f64) {
        let Some(j) = self.list[me].as_ref() else {
            return;
        };
        let tie = j.feelers[t.of];
        let (p, was) = (tie.at(&j.now), tie.at(&j.before));
        let gap = j.cell * 0.01;
        let most = j.cell * PUSH * time;
        let mine = tie.light(&j.light);
        let (at, out, gone, theirs) = match &t.with {
            With::Rigid(i) => {
                let g = &rigids[*i];
                let arm = t.at - g.middle;
                let out = (t.out + g.turned.cross(t.out)).normalize();
                let turn = arm.cross(out);
                let light = g.light + turn.dot(g.turns * turn);
                let gone = (g.lin + g.ang.cross(arm)) * time;
                (t.at + g.gone + g.turned.cross(arm), out, gone, light)
            }
            With::Soft(o, tie) => {
                let Some(o) = self.list[*o].as_ref() else {
                    return;
                };
                let now = tie.at(&o.now);
                (now, t.out, now - tie.at(&o.before), tie.light(&o.light))
            }
        };
        let deep = gap - (p - at).dot(out);
        let all = mine + theirs;
        if deep <= 0.0 || all <= 0.0 {
            return;
        }
        // What it ran into just now is undone; what was in it before comes out gently.
        let ran = (gone - (p - was)).dot(out).max(0.0);
        let deep = deep.min(ran + most);
        let slid = (p - was) - gone;
        let slid = slid - out * slid.dot(out);
        let far = slid.length();
        let hold = if far > 1e-15 {
            slid * (-(t.friction * deep).min(far) / far)
        } else {
            DVec3::ZERO
        };
        let by = (out * deep + hold) / all;
        if let Some(j) = self.list[me].as_mut() {
            tie.push(&mut j.now, &j.light, by);
        }
        match &t.with {
            With::Rigid(i) => {
                let g = &mut rigids[*i];
                g.met = true;
                if g.light > 0.0 {
                    let arm = t.at - g.middle;
                    let (go, turn) = (by * g.light, g.turns * arm.cross(by));
                    g.gone -= go;
                    g.turned -= turn;
                    g.lin -= go / time;
                    g.ang -= turn / time;
                }
            }
            With::Soft(o, tie) => {
                if let Some(o) = self.list[*o].as_mut() {
                    tie.push(&mut o.now, &o.light, -by);
                }
            }
        }
    }
}

/// How fast a rigid body goes and turns, also one that is led.
fn speed(b: &r::RigidBody, time: f64) -> (DVec3, DVec3) {
    if !b.is_kinematic() {
        return (w(b.linvel()), w(b.angvel()));
    }
    let (a, z) = (super::place(b.position()), super::place(b.next_position()));
    let turn = z.turn * a.turn.inverse();
    let turn = if turn.w < 0.0 { -turn } else { turn };
    let ang = DVec3::new(turn.x, turn.y, turn.z) * (2.0 / time);
    ((z.at - a.at) / time, ang)
}

impl Rigid {
    fn new(of: r::RigidBodyHandle, b: &r::RigidBody, (lin, ang): (DVec3, DVec3)) -> Self {
        let m = b.mass_properties();
        let i = &m.effective_world_inv_inertia;
        let free = b.is_dynamic();
        // What is led turns about its origin, what is free about its middle.
        let middle = if free {
            m.world_com
        } else {
            b.position().translation
        };
        Rigid {
            body: Some(of),
            middle: w(middle),
            light: if free { m.effective_inv_mass.x } else { 0.0 },
            turns: if free {
                DMat3::from_cols(
                    DVec3::new(i.m11, i.m12, i.m13),
                    DVec3::new(i.m12, i.m22, i.m23),
                    DVec3::new(i.m13, i.m23, i.m33),
                )
            } else {
                DMat3::ZERO
            },
            lin,
            ang,
            gone: DVec3::ZERO,
            turned: DVec3::ZERO,
            met: false,
        }
    }
}

impl Jelly {
    /// The cell a place at the start is in, and how that is bent now.
    fn surroundings(&self, p: DVec3) -> Option<(Tie, DMat3)> {
        let x = (p - self.low) / self.cell;
        let c = [0, 1, 2].map(|a| (x[a].max(0.0) as usize).min(self.n[a] - 1));
        let i = c[0] + self.n[0] * (c[1] + self.n[1] * c[2]);
        let tie = Tie::new(self.cells[i]?, x, c);
        let mut bent = DMat3::ZERO;
        for t in &self.tetras[self.first[i] as usize..self.first[i + 1] as usize] {
            bent += t.bent(&self.now) * 0.2;
        }
        (bent.determinant() > 0.0).then_some((tie, bent))
    }
}

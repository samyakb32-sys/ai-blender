//! Water and other liquids: particles that carry the motion through a grid that keeps the
//! liquid from being squeezed (APIC, with solids and the free surface placed inside cells).
//!
//! Inside, lengths are grid cells and the grid starts at zero. Every sum runs in a fixed
//! order whatever the number of threads, so the same input gives the same motion.

use glam::{DVec3, Vec3};
use std::sync::Arc;

/// Particles a cell of liquid starts with.
const PER_CELL: usize = 8;
/// Liquid reaches this far around a particle.
const REACH: f32 = 0.7;
/// Half the thickness a wall has for the liquid if it is thinner than a cell.
const WALL: f32 = 0.75;
/// Cells a particle may cross in a step.
const STRIDE: f32 = 2.5;
/// Share of its missing volume that liquid gains in a second.
const SWELL: f64 = 6.0;
const MAX_STEPS: f32 = 12.0;

/// A surface the liquid cannot pass.
#[derive(Debug, Clone)]
pub struct Solid {
    pub triangles: Arc<Vec<[u32; 3]>>,
    /// Positions in the world at every frame, or once if it stands still.
    pub points: Vec<Vec<DVec3>>,
    /// The triangles enclose a volume, all facing out.
    pub closed: bool,
}

/// Where liquid is at the start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fill {
    Box(DVec3, DVec3),
    Ball(DVec3, f64),
    /// Foot, radius and height.
    Column(DVec3, f64, f64),
    /// Everything between two corners that could not flow away sideways or down: the inside
    /// of a cup, up to the height of the second corner.
    Within(DVec3, DVec3),
}

/// A round stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pour {
    pub at: DVec3,
    /// Metres per second.
    pub velocity: DVec3,
    pub radius: f64,
    /// First frame, and the frame it stops at.
    pub frames: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Liquid {
    pub min: DVec3,
    pub max: DVec3,
    /// Edge of a grid cell.
    pub cell: f64,
    pub fills: Vec<(Fill, DVec3)>,
    pub pours: Vec<Pour>,
    pub solids: Vec<Solid>,
    pub floor: Option<f64>,
    /// The sides hold the liquid in; otherwise what passes them is gone.
    pub walls: bool,
    pub gravity: DVec3,
    /// Square metres per second: water 1e-6, honey 1e-2.
    pub viscosity: f64,
    pub frames_per_second: f64,
}

/// A number at every place of a grid.
#[derive(Clone)]
pub(crate) struct Grid<T> {
    pub n: [usize; 3],
    pub v: Vec<T>,
}

impl<T: Copy> Grid<T> {
    pub fn new(n: [usize; 3], v: T) -> Self {
        Grid {
            n,
            v: vec![v; n[0] * n[1] * n[2]],
        }
    }
    pub fn i(&self, c: [usize; 3]) -> usize {
        c[0] + self.n[0] * (c[1] + self.n[1] * c[2])
    }
    pub fn step(&self, axis: usize) -> usize {
        [1, self.n[0], self.n[0] * self.n[1]][axis]
    }
    pub fn at(&self, i: usize) -> [usize; 3] {
        [
            i % self.n[0],
            i / self.n[0] % self.n[1],
            i / (self.n[0] * self.n[1]),
        ]
    }
}

/// The corner below a place, and how far it is towards the next.
pub(crate) fn split(x: f32, n: usize) -> (usize, f32) {
    let x = x.clamp(0.0, (n - 1) as f32);
    let i = (x as usize).min(n.saturating_sub(2));
    (i, x - i as f32)
}

impl Grid<f32> {
    /// Between the eight places around.
    pub fn sample(&self, x: Vec3) -> f32 {
        let ((i, a), (j, b), (k, c)) = (
            split(x.x, self.n[0]),
            split(x.y, self.n[1]),
            split(x.z, self.n[2]),
        );
        let at = self.i([i, j, k]);
        let (sy, sz) = (self.step(1), self.step(2));
        let row = |o: usize| self.v[at + o] * (1.0 - a) + self.v[at + o + 1] * a;
        (row(0) * (1.0 - b) + row(sy) * b) * (1.0 - c)
            + (row(sz) * (1.0 - b) + row(sz + sy) * b) * c
    }

    fn slope(&self, x: Vec3) -> Vec3 {
        let e = 0.25;
        let d = |a: Vec3| self.sample(x + a) - self.sample(x - a);
        Vec3::new(d(Vec3::X * e), d(Vec3::Y * e), d(Vec3::Z * e)).normalize_or_zero()
    }
}

/// Runs `f(first index, piece)` on equal pieces of a list, on every core.
pub(crate) fn pieces<T: Send>(list: &mut [T], unit: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get().min(8));
    let per = (list.len() / unit).div_ceil(threads).max(1) * unit;
    if threads == 1 || list.len() <= per {
        return f(0, list);
    }
    std::thread::scope(|s| {
        for (i, piece) in list.chunks_mut(per).enumerate() {
            let f = &f;
            s.spawn(move || f(i * per, piece));
        }
    });
}

pub(crate) fn half(axis: usize) -> Vec3 {
    let mut h = Vec3::splat(0.5);
    h[axis] = 0.0;
    h
}

#[derive(Clone, Copy)]
struct Particle {
    at: Vec3,
    v: Vec3,
    /// How the velocity changes around it.
    c: [Vec3; 3],
}

/// One direction of the velocity, on the faces of the cells across it.
struct Side {
    v: Grid<f32>,
    /// Which faces have a velocity.
    known: Grid<bool>,
    /// How much of the face is open.
    open: Grid<f32>,
}

/// How far the solids are from the corners of the grid, in cells.
#[derive(Clone)]
pub(crate) struct Walls {
    /// Below zero there is no room for liquid.
    pub room: Grid<f32>,
    /// To the true surface, below zero inside.
    pub near: Grid<f32>,
    /// The way to that surface.
    to: Grid<Vec3>,
    pub moves: Grid<[f32; 3]>,
}

pub struct Simulation<'a> {
    of: &'a Liquid,
    n: [usize; 3],
    still: Walls,
    walls: Walls,
    moving: Vec<&'a Solid>,
    sides: [Side; 3],
    particles: Vec<Particle>,
    /// The first particle of every cell, after a sort.
    first: Vec<u32>,
    /// From cell centres to the surface of the liquid, below zero inside.
    depth: Grid<f32>,
    pressure: Grid<f64>,
    /// Frames since the start.
    now: f64,
    started: usize,
    lost: usize,
    /// How far the front of every stream is behind the next layer.
    due: Vec<f32>,
}

/// Nearest place on a triangle.
fn nearest(p: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let sum = va + vb + vc;
    if sum <= 0.0 {
        return a;
    }
    a + ab * (vb / sum) + ac * (vc / sum)
}

/// A steady number from 0 to 1 for a place.
pub(crate) fn chance(a: usize, b: usize) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x9e37_79b1) ^ (b as u32).wrapping_mul(0x85eb_ca77);
    h = (h ^ h >> 15).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ h >> 12).wrapping_mul(0x297a_2d39);
    ((h ^ h >> 15) >> 8) as f32 / 16_777_216.0
}

impl Walls {
    /// How far a wall reaches into the grid.
    const BAND: f32 = 2.0;

    pub fn new(of: &Liquid, n: [usize; 3]) -> Self {
        let corners = n.map(|n| n + 1);
        let mut near = Grid::new(corners, Self::BAND);
        let mut to = Grid::new(corners, Vec3::ZERO);
        let floor = of.floor.map(|y| ((y - of.min.y) / of.cell) as f32);
        for i in 0..near.v.len() {
            let c = near.at(i).map(|c| c as f32);
            let mut d = Self::BAND;
            let mut wall = |by: f32, way: Vec3| {
                if by < d {
                    d = by;
                    to.v[i] = way * by;
                }
            };
            if let Some(y) = floor {
                wall(c[1] - y, Vec3::NEG_Y);
            }
            if of.walls {
                for (a, way) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
                    wall(c[a] - 1.0, -way);
                    if a != 1 {
                        wall(n[a] as f32 - 1.0 - c[a], way);
                    }
                }
            }
            near.v[i] = d;
        }
        Walls {
            room: near.clone(),
            near,
            to,
            moves: Grid::new(corners, [0.0; 3]),
        }
    }

    /// Adds a solid with its points `now` in the grid, and how fast they go.
    pub fn add(
        &mut self,
        triangles: &[[u32; 3]],
        closed: bool,
        now: &[Vec3],
        speed: Option<&[Vec3]>,
    ) {
        let n = self.near.n;
        let (sy, sz) = (self.near.step(1), self.near.step(2));
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in now {
            (lo, hi) = (lo.min(*p), hi.max(*p));
        }
        // Everything happens in the box around it.
        let from: [usize; 3] =
            [0, 1, 2].map(|a| (lo[a] - Self::BAND - 1.0).max(0.0).min(n[a] as f32) as usize);
        let to: [usize; 3] =
            [0, 1, 2].map(|a| (hi[a] + Self::BAND + 2.0).clamp(0.0, n[a] as f32) as usize);
        if (0..3).any(|a| from[a] >= to[a]) {
            return;
        }
        let size = [0, 1, 2].map(|a| to[a] - from[a]);
        // How often a line along x has passed the surface: odd is inside.
        let mut inside = Grid::new(size, false);
        if closed {
            let mut hits: Vec<Vec<f32>> = vec![Vec::new(); size[1] * size[2]];
            for t in triangles {
                let [a, b, c] = t.map(|i| now[i as usize]);
                // A little off the corners, so that no line runs along an edge.
                let off = |v: usize| v as f32 + 1.37e-4 + v as f32 * 1.1e-6;
                let span = |x: usize| {
                    let (l, h) = (a[x].min(b[x]).min(c[x]), a[x].max(b[x]).max(c[x]));
                    let l = (l - 1.0).max(from[x] as f32) as usize;
                    (l, ((h + 1.0).max(0.0) as usize).min(to[x]))
                };
                let ((y0, y1), (z0, z1)) = (span(1), span(2));
                for z in z0..z1 {
                    for y in y0..y1 {
                        let (py, pz) = (f64::from(off(y)), f64::from(off(z)));
                        let side = |p: Vec3, q: Vec3| {
                            let (p, q) = (p.as_dvec3(), q.as_dvec3());
                            (q.y - p.y) * (pz - p.z) - (q.z - p.z) * (py - p.y)
                        };
                        // The same edge gives the same sign to both of its triangles.
                        let edge = |p: Vec3, q: Vec3| {
                            if (p.y, p.z, p.x) <= (q.y, q.z, q.x) {
                                side(p, q)
                            } else {
                                -side(q, p)
                            }
                        };
                        let (u, v, w) = (edge(b, c), edge(c, a), edge(a, b));
                        let all =
                            (u > 0.0 && v > 0.0 && w > 0.0) || (u < 0.0 && v < 0.0 && w < 0.0);
                        if all {
                            let x = (f64::from(a.x) * u + f64::from(b.x) * v + f64::from(c.x) * w)
                                / (u + v + w);
                            hits[(y - from[1]) + size[1] * (z - from[2])].push(x as f32);
                        }
                    }
                }
            }
            for (line, hits) in hits.iter_mut().enumerate() {
                hits.sort_by(f32::total_cmp);
                for pair in hits.chunks_exact(2) {
                    let a = (pair[0].ceil().max(from[0] as f32) as usize).min(to[0]);
                    let b = ((pair[1].floor() + 1.0).max(0.0) as usize).min(to[0]);
                    for x in a..b {
                        inside.v[line * size[0] + x - from[0]] = true;
                    }
                }
            }
        }
        // Distance to the nearest triangle.
        let mut best: Grid<(f32, u32, Vec3)> = Grid::new(size, (f32::MAX, u32::MAX, Vec3::ZERO));
        let slab = size[0] * size[1];
        let threads = std::thread::available_parallelism().map_or(1, |t| t.get().min(8));
        let layers = size[2].div_ceil(threads);
        pieces(&mut best.v, slab * layers, |start, piece| {
            let z0 = start / slab + from[2];
            let z1 = z0 + piece.len() / slab;
            for (k, t) in triangles.iter().enumerate() {
                let t = t.map(|i| now[i as usize]);
                let span = |x: usize, l: usize, h: usize| {
                    let a = t[0][x].min(t[1][x]).min(t[2][x]) - Self::BAND;
                    let b = t[0][x].max(t[1][x]).max(t[2][x]) + Self::BAND;
                    (
                        a.ceil().max(l as f32) as usize,
                        ((b.floor() + 1.0).max(0.0) as usize).min(h),
                    )
                };
                let (zs, ys, xs) = (
                    span(2, z0, z1),
                    span(1, from[1], to[1]),
                    span(0, from[0], to[0]),
                );
                for z in zs.0..zs.1 {
                    for y in ys.0..ys.1 {
                        for x in xs.0..xs.1 {
                            let p = Vec3::new(x as f32, y as f32, z as f32);
                            let q = nearest(p, t);
                            let d = p.distance_squared(q);
                            let i = x - from[0] + size[0] * (y - from[1] + size[1] * (z - z0));
                            if d < piece[i].0 {
                                piece[i] = (d, k as u32, q);
                            }
                        }
                    }
                }
            }
        });
        for i in 0..best.v.len() {
            let (d, k, q) = best.v[i];
            let c = best.at(i);
            let g = self.near.i([0, 1, 2].map(|a| c[a] + from[a]));
            let within = inside.v[i];
            if k == u32::MAX || d >= Self::BAND * Self::BAND {
                if within {
                    self.near.v[g] = -Self::BAND;
                    self.room.v[g] = -Self::BAND;
                }
                continue;
            }
            let d = d.sqrt();
            // Thick enough if a corner of the grid lies inside just behind the surface.
            let thick = within && d > WALL
                || !within && closed && {
                    let p = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32);
                    let q = q - Vec3::new(from[0] as f32, from[1] as f32, from[2] as f32);
                    let way = if d > 1e-4 { (q - p) / d } else { Vec3::ZERO };
                    // Two cells behind, or a line of the grid could pass it.
                    let behind = (q + way * 2.0).round();
                    let ok = (0..3).all(|a| behind[a] >= 0.0 && behind[a] < size[a] as f32);
                    ok && d > 1e-4 && inside.v[inside.i([0, 1, 2].map(|a| behind[a] as usize))]
                };
            let (near, room) = match (within, thick) {
                (true, true) => (-d, -d),
                (true, false) => (-d, (d - WALL).min(-d)),
                (false, true) => (d, d),
                (false, false) => (d, d - WALL),
            };
            if near < self.near.v[g] {
                self.near.v[g] = near;
                let p = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32);
                self.to.v[g] = q - p - Vec3::new(from[0] as f32, from[1] as f32, from[2] as f32);
            }
            if room < self.room.v[g] {
                self.room.v[g] = room;
            }
            if let Some(speed) = speed.filter(|_| d < 1.8 || within) {
                let v = triangles[k as usize].map(|i| speed[i as usize]);
                self.moves.v[g] = ((v[0] + v[1] + v[2]) / 3.0).to_array();
            }
        }
        // Deep inside a thing that moves, it moves like its surface: spread it inwards.
        if speed.is_some() {
            for i in (0..inside.v.len()).filter(|i| inside.v[*i]) {
                let c = inside.at(i);
                let g = self.near.i([0, 1, 2].map(|a| c[a] + from[a]));
                if self.moves.v[g] == [0.0; 3] && g > sz + sy {
                    let before = [g - 1, g - sy, g - sz].into_iter();
                    let by = before.map(|g| self.moves.v[g]).find(|v| *v != [0.0; 3]);
                    self.moves.v[g] = by.unwrap_or_default();
                }
            }
        }
    }
}

impl<'a> Simulation<'a> {
    /// The number of cells along each side.
    pub fn cells(of: &Liquid) -> [usize; 3] {
        let n = ((of.max - of.min) / of.cell).ceil();
        [n.x, n.y, n.z].map(|n| (n as usize).max(4))
    }

    pub fn new(of: &'a Liquid) -> Self {
        let n = Self::cells(of);
        let mut still = Walls::new(of, n);
        let (fixed, moving): (Vec<_>, Vec<_>) = of.solids.iter().partition(|s| s.points.len() < 2);
        let side = |a: usize| {
            let mut n = n;
            n[a] += 1;
            Side {
                v: Grid::new(n, 0.0),
                known: Grid::new(n, false),
                open: Grid::new(n, 1.0),
            }
        };
        let to_grid = |p: &DVec3| ((*p - of.min) / of.cell).as_vec3();
        for s in fixed {
            let points: Vec<Vec3> = s.points.iter().flatten().map(to_grid).collect();
            still.add(&s.triangles, s.closed, &points, None);
        }
        let mut sim = Simulation {
            of,
            n,
            walls: still.clone(),
            still,
            moving,
            sides: [side(0), side(1), side(2)],
            particles: Vec::new(),
            first: Vec::new(),
            depth: Grid::new(n, 1.0),
            pressure: Grid::new(n, 0.0),
            now: 0.0,
            started: 0,
            lost: 0,
            due: vec![0.0; of.pours.len()],
        };
        sim.place_solids(0.0, 0.0);
        sim.measure_openings();
        sim.fill();
        sim.sort();
        sim
    }

    /// Particles so far, and how many of them left through the sides.
    pub fn count(&self) -> (usize, usize) {
        (self.started, self.lost)
    }

    /// Fastest particle, in metres per second.
    pub fn fastest(&self) -> f64 {
        f64::from(self.top_speed()) * self.of.cell
    }

    /// Mean speed of the particles, in metres per second.
    pub fn liveliness(&self) -> f64 {
        let sum: f64 = self.particles.iter().map(|p| f64::from(p.v.length())).sum();
        sum / self.particles.len().max(1) as f64 * self.of.cell
    }

    /// Where the particles are, in the world.
    pub fn particles(&self) -> impl Iterator<Item = DVec3> + '_ {
        self.particles
            .iter()
            .map(|p| self.of.min + p.at.as_dvec3() * self.of.cell)
    }

    fn top_speed(&self) -> f32 {
        let most = self.particles.iter().map(|p| p.v.length_squared());
        most.fold(0.0f32, f32::max).sqrt()
    }

    /// Moving solids as they are `now` (in frames) and as fast as they go until `then`.
    fn place_solids(&mut self, now: f64, then: f64) {
        if self.moving.is_empty() {
            return;
        }
        let of = self.of;
        self.walls.clone_from(&self.still);
        for s in &self.moving {
            let at = |t: f64| -> Vec<Vec3> {
                let last = s.points.len() - 1;
                let i = (t.max(0.0) as usize).min(last);
                let part = (t - i as f64).clamp(0.0, 1.0);
                let (a, b) = (&s.points[i], &s.points[(i + 1).min(last)]);
                let mix = a.iter().zip(b).map(|(a, b)| a.lerp(*b, part));
                mix.map(|p| ((p - of.min) / of.cell).as_vec3()).collect()
            };
            // The liquid makes room for where the solid will be.
            let (a, b) = (at(now), at(then));
            let time = ((then - now) / of.frames_per_second) as f32;
            let speed: Vec<Vec3> = if time > 0.0 {
                a.iter().zip(&b).map(|(a, b)| (*b - *a) / time).collect()
            } else {
                vec![Vec3::ZERO; a.len()]
            };
            self.walls.add(&s.triangles, s.closed, &b, Some(&speed));
        }
    }

    /// The open part of every face, from the room at its corners.
    fn measure_openings(&mut self) {
        let room = &self.walls.room;
        for (axis, side) in self.sides.iter_mut().enumerate() {
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            let (su, sw) = (room.step(u), room.step(w));
            let n = side.open.n;
            pieces(&mut side.open.v, n[0], |start, piece| {
                for (o, open) in piece.iter_mut().enumerate() {
                    let i = start + o;
                    let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                    let g = room.i(c);
                    let r = [
                        room.v[g],
                        room.v[g + su],
                        room.v[g + sw],
                        room.v[g + su + sw],
                    ];
                    *open = if r.iter().all(|r| *r > 0.0) {
                        1.0
                    } else if r.iter().all(|r| *r <= 0.0) {
                        0.0
                    } else {
                        let mut count = 0;
                        for k in 0..16 {
                            let (a, b) =
                                ((k % 4) as f32 / 4.0 + 0.125, (k / 4) as f32 / 4.0 + 0.125);
                            let low = r[0] * (1.0 - a) + r[1] * a;
                            let high = r[2] * (1.0 - a) + r[3] * a;
                            count += usize::from(low * (1.0 - b) + high * b > 0.0);
                        }
                        count as f32 / 16.0
                    };
                }
            });
        }
    }

    /// Cells of `Fill::Within`: no way out sideways or down without going up.
    fn held_in(&self, lo: Vec3, hi: Vec3) -> Vec<bool> {
        let n = self.n;
        let cells = Grid::new(n, false);
        let mut out = Grid::new(n, false);
        let from = [0, 1, 2].map(|a| (lo[a].floor() - 2.0).max(0.0) as usize);
        let to: [usize; 3] = [
            ((hi.x.ceil() + 2.0) as usize).min(n[0]),
            ((hi.y - 0.5).ceil().max(0.0) as usize).min(n[1]),
            ((hi.z.ceil() + 2.0) as usize).min(n[2]),
        ];
        let within = |c: [usize; 3]| (0..3).all(|a| c[a] >= from[a] && c[a] < to[a]);
        let mut queue = Vec::new();
        for i in 0..cells.v.len() {
            let c = cells.at(i);
            let edge = c[0] == from[0]
                || c[2] == from[2]
                || c[1] == from[1]
                || c[0] + 1 == to[0]
                || c[2] + 1 == to[2];
            if within(c) && edge {
                out.v[i] = true;
                queue.push(i);
            }
        }
        while let Some(i) = queue.pop() {
            let c = cells.at(i);
            for axis in 0..3 {
                for up in [false, true] {
                    let mut face = c;
                    face[axis] += usize::from(up);
                    let mut next = c;
                    if up {
                        next[axis] += 1;
                    } else if c[axis] == 0 {
                        continue;
                    } else {
                        next[axis] -= 1;
                    }
                    let open = &self.sides[axis].open;
                    if !within(next) || out.v[cells.i(next)] || open.v[open.i(face)] <= 0.0 {
                        continue;
                    }
                    let j = cells.i(next);
                    out.v[j] = true;
                    queue.push(j);
                }
            }
        }
        (0..cells.v.len())
            .map(|i| within(cells.at(i)) && !out.v[i])
            .collect()
    }

    fn fill(&mut self) {
        let of = self.of;
        let to_grid = |p: DVec3| ((p - of.min) / of.cell).as_vec3();
        let (long, per) = (|r: f64| (r / of.cell) as f32, 1.0 / of.cell);
        let mut taken = vec![false; self.depth.v.len() * PER_CELL];
        for (fill, velocity) in &of.fills {
            let v = (*velocity * per).as_vec3();
            let held = match fill {
                Fill::Within(a, b) => self.held_in(to_grid(*a), to_grid(*b)),
                _ => Vec::new(),
            };
            let (lo, hi);
            let hit: Box<dyn Fn(Vec3, usize) -> bool> = match *fill {
                Fill::Box(a, b) => {
                    (lo, hi) = (to_grid(a), to_grid(b));
                    Box::new(move |p, _| p.cmpge(lo).all() && p.cmplt(hi).all())
                }
                Fill::Ball(c, r) => {
                    let (c, r) = (to_grid(c), long(r));
                    (lo, hi) = (c - r, c + r);
                    Box::new(move |p, _| p.distance_squared(c) <= r * r)
                }
                Fill::Column(c, r, h) => {
                    let (c, r, h) = (to_grid(c), long(r), long(h));
                    (lo, hi) = (c - Vec3::new(r, 0.0, r), c + Vec3::new(r, h, r));
                    Box::new(move |p, _| {
                        let d = p - c;
                        d.y >= 0.0 && d.y < h && d.x * d.x + d.z * d.z <= r * r
                    })
                }
                Fill::Within(a, b) => {
                    (lo, hi) = (to_grid(a), to_grid(b));
                    Box::new(move |p, i| held[i] && p.y < hi.y)
                }
            };
            let from = [0, 1, 2].map(|a| lo[a].floor().max(0.0) as usize);
            let to = [0, 1, 2].map(|a| (hi[a].ceil().max(0.0) as usize).min(self.n[a]));
            for z in from[2]..to[2] {
                for y in from[1]..to[1] {
                    for x in from[0]..to[0] {
                        let i = self.depth.i([x, y, z]);
                        for k in 0..PER_CELL {
                            let spot = |a: usize| {
                                0.25 + 0.5 * (k >> a & 1) as f32
                                    + 0.2 * (chance(i * 8 + k, a) - 0.5)
                            };
                            let p = Vec3::new(
                                x as f32 + spot(0),
                                y as f32 + spot(1),
                                z as f32 + spot(2),
                            );
                            let slot = i * PER_CELL + k;
                            if !taken[slot] && hit(p, i) && self.walls.room.sample(p) > 0.0 {
                                taken[slot] = true;
                                self.particles.push(Particle {
                                    at: p,
                                    v,
                                    c: [Vec3::ZERO; 3],
                                });
                            }
                        }
                    }
                }
            }
        }
        self.started = self.particles.len();
    }

    /// Lets the streams bring what comes in `time` seconds from `now`.
    fn pour(&mut self, time: f32) {
        const APART: f32 = 0.5;
        let of = self.of;
        for (k, p) in of.pours.iter().enumerate() {
            if self.now < p.frames[0] || self.now >= p.frames[1] {
                continue;
            }
            let v = (p.velocity / of.cell).as_vec3();
            let (speed, r) = (v.length(), (p.radius / of.cell) as f32);
            let way = v / speed;
            let u = way.any_orthonormal_vector();
            let w = way.cross(u);
            let at = ((p.at - of.min) / of.cell).as_vec3();
            self.due[k] += speed * time;
            while self.due[k] >= 0.0 {
                let ahead = self.due[k];
                self.due[k] -= APART;
                let m = (r / APART).ceil() as i32;
                for a in -m..=m {
                    for b in -m..=m {
                        let seed = self.started + self.particles.len();
                        let off = |n| 0.1 * (chance(seed, n) - 0.5);
                        let (x, y) = (a as f32 * APART + off(0), b as f32 * APART + off(1));
                        if x * x + y * y > r * r && (a, b) != (0, 0) {
                            continue;
                        }
                        let p = at + u * x + w * y + way * (ahead + off(2));
                        let room = (0..3).all(|a| p[a] > 0.0 && p[a] < self.n[a] as f32);
                        if room && self.walls.room.sample(p) > 0.0 {
                            let c = [Vec3::ZERO; 3];
                            self.particles.push(Particle { at: p, v, c });
                            self.started += 1;
                        }
                    }
                }
            }
        }
    }

    fn cell_of(&self, p: Vec3) -> usize {
        let c = [0, 1, 2].map(|a| (p[a] as usize).min(self.n[a] - 1));
        c[0] + self.n[0] * (c[1] + self.n[1] * c[2])
    }

    /// Puts the particles in the order of their cells.
    fn sort(&mut self) {
        let mut first = vec![0u32; self.depth.v.len() + 1];
        let cells: Vec<u32> = self
            .particles
            .iter()
            .map(|p| self.cell_of(p.at) as u32)
            .collect();
        for c in &cells {
            first[*c as usize + 1] += 1;
        }
        for i in 1..first.len() {
            first[i] += first[i - 1];
        }
        let mut next = first.clone();
        let mut sorted = self.particles.clone();
        for (p, c) in self.particles.iter().zip(&cells) {
            sorted[next[*c as usize] as usize] = *p;
            next[*c as usize] += 1;
        }
        self.particles = sorted;
        self.first = first;
    }

    /// Particles in the cells of a row from `x0` to before `x1`.
    fn row(&self, x0: usize, x1: usize, y: usize, z: usize) -> &[Particle] {
        let i = self.n[0] * (y + self.n[1] * z);
        &self.particles[self.first[i + x0] as usize..self.first[i + x1] as usize]
    }

    /// Goes on by one frame.
    pub fn frame(&mut self) {
        let mut left = 1.0f64;
        let fps = self.of.frames_per_second;
        let g = (self.of.gravity / self.of.cell).as_vec3();
        let mut steps = 0.0f32;
        while left > 1e-9 {
            let rest = (left / fps) as f32;
            let mut speed = self.top_speed() + g.length() * rest * 0.5;
            for p in &self.of.pours {
                speed = speed.max((p.velocity / self.of.cell).length() as f32);
            }
            let count = (speed * rest / STRIDE)
                .ceil()
                .clamp(1.0, (MAX_STEPS - steps).max(1.0));
            let part = left / f64::from(count);
            self.step(part, g);
            left -= part;
            steps += 1.0;
        }
        self.now = self.now.round();
    }

    fn step(&mut self, frames: f64, gravity: Vec3) {
        let time = (frames / self.of.frames_per_second) as f32;
        if !self.moving.is_empty() {
            self.place_solids(self.now, self.now + frames);
            self.measure_openings();
        }
        self.pour(time);
        self.sort();
        self.onto_grid();
        self.measure_depth();
        for (a, side) in self.sides.iter_mut().enumerate() {
            let by = gravity[a] * time;
            if by != 0.0 {
                side.v.v.iter_mut().for_each(|v| *v += by);
            }
        }
        let thick = self.of.viscosity / (self.of.cell * self.of.cell) * f64::from(time);
        if thick > 1e-3 {
            self.spread();
            self.thicken(thick as f32);
        }
        self.keep_volume(time);
        self.spread();
        self.follow(time);
        self.now += frames;
    }

    /// Velocities of the faces from the particles around them.
    fn onto_grid(&mut self) {
        let mut sides = std::mem::replace(
            &mut self.sides,
            [0; 3].map(|_| Side {
                v: Grid::new([0; 3], 0.0),
                known: Grid::new([0; 3], false),
                open: Grid::new([0; 3], 0.0),
            }),
        );
        for (axis, side) in sides.iter_mut().enumerate() {
            let n = side.v.n;
            let slab = n[0] * n[1];
            let mut sums = vec![(0.0f32, 0.0f32); side.v.v.len()];
            let h = half(axis);
            pieces(&mut sums, slab, |start, piece| {
                let (z0, z1) = (start / slab, (start + piece.len()) / slab);
                for z in z0.saturating_sub(1)..(z1 + 1).min(self.n[2]) {
                    for p in self
                        .row(0, self.n[0], 0, z)
                        .iter()
                        .chain((1..self.n[1]).flat_map(|y| self.row(0, self.n[0], y, z)))
                    {
                        let x = p.at - h;
                        let (i, a) = split(x.x, n[0]);
                        let (j, b) = split(x.y, n[1]);
                        let (k, c) = split(x.z, n[2]);
                        for dz in 0..2 {
                            if k + dz < z0 || k + dz >= z1 {
                                continue;
                            }
                            let wz = if dz == 0 { 1.0 - c } else { c };
                            for dy in 0..2 {
                                let wy = wz * if dy == 0 { 1.0 - b } else { b };
                                let row = n[0] * (j + dy + n[1] * (k + dz - z0));
                                for dx in 0..2 {
                                    let w = wy * if dx == 0 { 1.0 - a } else { a };
                                    let to = Vec3::new(dx as f32 - a, dy as f32 - b, dz as f32 - c);
                                    let s = &mut piece[row + i + dx];
                                    s.0 += w * (p.v[axis] + p.c[axis].dot(to));
                                    s.1 += w;
                                }
                            }
                        }
                    }
                }
            });
            for (i, (sum, w)) in sums.into_iter().enumerate() {
                side.known.v[i] = w > 1e-4;
                side.v.v[i] = if w > 1e-4 { sum / w } else { 0.0 };
            }
        }
        self.sides = sides;
    }

    /// From the cell centres to the surface around the particles.
    fn measure_depth(&mut self) {
        let mut depth = std::mem::take(&mut self.depth.v);
        let n = self.n;
        let room = &self.walls.room;
        pieces(&mut depth, n[0], |start, piece| {
            for (o, d) in piece.iter_mut().enumerate() {
                let i = start + o;
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let at = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) + 0.5;
                let mut best = 2.25f32;
                for z in c[2].saturating_sub(1)..(c[2] + 2).min(n[2]) {
                    for y in c[1].saturating_sub(1)..(c[1] + 2).min(n[1]) {
                        for p in self.row(c[0].saturating_sub(1), (c[0] + 2).min(n[0]), y, z) {
                            best = best.min(p.at.distance_squared(at));
                        }
                    }
                }
                *d = best.sqrt() - REACH;
                // Liquid goes on into the walls it touches.
                if *d < 0.5 && *d > -0.3 && room.sample(at) < 0.0 {
                    *d = -0.3;
                }
            }
        });
        self.depth.v = depth;
    }

    /// Lets neighbouring velocities pull at each other (implicit, so any thickness is stable).
    fn thicken(&mut self, by: f32) {
        for (axis, side) in self.sides.iter_mut().enumerate() {
            let n = side.v.n;
            let steps = [0, 1, 2].map(|a| side.v.step(a));
            let moves = &self.walls.moves;
            let mut wet = Vec::new();
            for i in 0..side.v.v.len() {
                let c = side.v.at(i);
                if (0..3).any(|a| c[a] == 0 || c[a] + 1 >= n[a]) {
                    continue;
                }
                let b = self.depth.i(c);
                let a = b - self.depth.step(axis);
                if self.depth.v[a] < 0.0 || self.depth.v[b] < 0.0 {
                    wet.push(i);
                }
            }
            let start = side.v.v.clone();
            let mut is_wet = vec![false; start.len()];
            wet.iter().for_each(|i| is_wet[*i] = true);
            let wall = |i: usize| {
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                moves.v[moves.i(c)][axis]
            };
            for _ in 0..40 {
                let mut change = 0.0f32;
                for &i in &wet {
                    if side.open.v[i] <= 0.0 {
                        side.v.v[i] = wall(i);
                        continue;
                    }
                    let (mut sum, mut count) = (0.0, 0.0);
                    for s in steps {
                        for j in [i - s, i + s] {
                            // Nothing pulls at the free surface; walls hold the liquid.
                            if side.open.v[j] <= 0.0 {
                                sum += wall(j);
                                count += 1.0;
                            } else if is_wet[j] {
                                sum += side.v.v[j];
                                count += 1.0;
                            }
                        }
                    }
                    let new = (start[i] + by * sum) / (1.0 + by * count);
                    // Reaching a little beyond gets there sooner.
                    let new = side.v.v[i] + (new - side.v.v[i]) * 1.5;
                    change = change.max((new - side.v.v[i]).abs());
                    side.v.v[i] = new;
                }
                if change < 1e-2 {
                    break;
                }
            }
        }
    }

    /// Finds the pressure that keeps every cell as full as it is, and lets it push.
    fn keep_volume(&mut self, time: f32) {
        const NONE: u32 = u32::MAX;
        let n = self.n;
        let steps = [0, 1, 2].map(|a| self.depth.step(a));
        let mut number = vec![NONE; self.depth.v.len()];
        let mut cells: Vec<u32> = Vec::new();
        for (i, d) in self.depth.v.iter().enumerate() {
            let c = self.depth.at(i);
            let open = |axis: usize, up: usize| {
                let mut f = c;
                f[axis] += up;
                let open = &self.sides[axis].open;
                open.v[open.i(f)]
            };
            if *d < 0.0 && (0..3).any(|a| open(a, 0) > 0.0 || open(a, 1) > 0.0) {
                number[i] = cells.len() as u32;
                cells.push(i as u32);
            }
        }
        if cells.is_empty() {
            return;
        }
        // One row per cell: the diagonal and its links to the next cell along x, y and z.
        struct Row {
            diagonal: f64,
            up: [f64; 3],
            next: [u32; 3],
            before: [u32; 3],
        }
        let t = f64::from(time);
        let mut rows: Vec<Row> = Vec::with_capacity(cells.len());
        let mut wanted: Vec<f64> = Vec::with_capacity(cells.len());
        let moves = &self.walls.moves;
        let still = self.moving.is_empty();
        let surface = |a: f32, b: f32| f64::from((a / (a - b)).clamp(0.05, 1.0));
        for &i in &cells {
            let i = i as usize;
            let c = self.depth.at(i);
            let mut row = Row {
                diagonal: 0.0,
                up: [0.0; 3],
                next: [NONE; 3],
                before: [NONE; 3],
            };
            let mut out = 0.0;
            let open_all = |a: usize| {
                let mut next = c;
                next[a] += 1;
                let open = &self.sides[a].open;
                open.v[open.i(c)] >= 1.0 && open.v[open.i(next)] >= 1.0
            };
            for a in 0..3 {
                for up in 0..2 {
                    let mut face = c;
                    face[a] += up;
                    let side = &self.sides[a];
                    let f = side.v.i(face);
                    let open = f64::from(side.open.v[f]);
                    let sign = if up == 1 { 1.0 } else { -1.0 };
                    out += sign * open * f64::from(side.v.v[f]);
                    if !still && open < 1.0 {
                        out += sign * (1.0 - open) * f64::from(moves.v[moves.i(face)][a]);
                    }
                    if open <= 0.0 {
                        continue;
                    }
                    let w = open * t;
                    let edge = if up == 1 { c[a] + 1 == n[a] } else { c[a] == 0 };
                    if edge {
                        row.diagonal += w;
                        continue;
                    }
                    let j = if up == 1 { i + steps[a] } else { i - steps[a] };
                    let there = self.depth.v[j];
                    if there < 0.0 {
                        row.diagonal += w;
                        if up == 1 {
                            row.next[a] = number[j];
                            row.up[a] = -w;
                        } else {
                            row.before[a] = number[j];
                        }
                    } else {
                        row.diagonal += w / surface(self.depth.v[i], there);
                    }
                }
            }
            // Particles drift together and apart: the liquid swells or shrinks to have its
            // volume again. Only where it is liquid all around, or drops would count.
            let mut count = f64::from(self.first[i + 1] - self.first[i]);
            let deep = (0..3).all(|a| {
                c[a] > 0
                    && c[a] + 1 < n[a]
                    && [i - steps[a], i + steps[a]].iter().all(|j| {
                        count += f64::from(self.first[*j + 1] - self.first[*j]);
                        number[*j] != NONE
                    })
                    && open_all(a)
            });
            if deep {
                let over = count / (7 * PER_CELL) as f64 - 1.0;
                out -= over.clamp(-0.3, 0.3) * SWELL;
            }
            wanted.push(-out);
            rows.push(row);
        }
        let times = |x: &[f64], y: &mut [f64]| {
            let rows = &rows;
            pieces(y, 1024, |start, piece| {
                for (o, y) in piece.iter_mut().enumerate() {
                    let r = &rows[start + o];
                    let mut sum = r.diagonal * x[start + o];
                    for a in 0..3 {
                        if r.next[a] != NONE {
                            sum += r.up[a] * x[r.next[a] as usize];
                        }
                        if r.before[a] != NONE {
                            let b = r.before[a] as usize;
                            sum += rows[b].up[a] * x[b];
                        }
                    }
                    *y = sum;
                }
            });
        };
        // An incomplete factor of the rows makes the search short.
        let mut factor = vec![0.0f64; rows.len()];
        for (i, r) in rows.iter().enumerate() {
            let mut e = r.diagonal;
            for a in 0..3 {
                if r.before[a] != NONE {
                    let b = r.before[a] as usize;
                    let (l, f) = (rows[b].up[a], factor[b]);
                    let others: f64 = (0..3).filter(|o| *o != a).map(|o| rows[b].up[o]).sum();
                    e -= (l * f).powi(2) + 0.97 * l * others * f * f;
                }
            }
            if e < 0.25 * r.diagonal {
                e = r.diagonal;
            }
            factor[i] = if e > 0.0 { 1.0 / e.sqrt() } else { 0.0 };
        }
        let solve = |r: &[f64], z: &mut [f64]| {
            for i in 0..r.len() {
                let mut sum = r[i];
                for a in 0..3 {
                    let b = rows[i].before[a];
                    if b != NONE {
                        sum -= rows[b as usize].up[a] * factor[b as usize] * z[b as usize];
                    }
                }
                z[i] = sum * factor[i];
            }
            for i in (0..r.len()).rev() {
                let mut sum = z[i];
                for a in 0..3 {
                    let b = rows[i].next[a];
                    if b != NONE {
                        sum -= rows[i].up[a] * factor[i] * z[b as usize];
                    }
                }
                z[i] = sum * factor[i];
            }
        };
        let dot = |a: &[f64], b: &[f64]| -> f64 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
        let largest = |a: &[f64]| a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let mut x: Vec<f64> = cells.iter().map(|i| self.pressure.v[*i as usize]).collect();
        let mut ax = vec![0.0; x.len()];
        times(&x, &mut ax);
        let mut r: Vec<f64> = wanted.iter().zip(&ax).map(|(b, a)| b - a).collect();
        // A thousandth of a cell a frame: nothing anyone can see.
        let enough = (1e-3 * self.of.frames_per_second).max(1e-5 * largest(&wanted));
        let mut z = vec![0.0; x.len()];
        solve(&r, &mut z);
        let mut s = z.clone();
        let mut rho = dot(&r, &z);
        for _ in 0..200 {
            if largest(&r) <= enough || rho <= 0.0 {
                break;
            }
            times(&s, &mut ax);
            let alpha = rho / dot(&s, &ax);
            if !alpha.is_finite() {
                break;
            }
            for i in 0..x.len() {
                x[i] += alpha * s[i];
                r[i] -= alpha * ax[i];
            }
            solve(&r, &mut z);
            let new = dot(&r, &z);
            let beta = new / rho;
            rho = new;
            for i in 0..s.len() {
                s[i] = z[i] + beta * s[i];
            }
        }
        self.pressure.v.iter_mut().for_each(|p| *p = 0.0);
        for (i, x) in cells.iter().zip(&x) {
            self.pressure.v[*i as usize] = *x;
        }
        // Push.
        let (depth, pressure) = (&self.depth, &self.pressure);
        for (axis, side) in self.sides.iter_mut().enumerate() {
            let s = steps[axis];
            let Side { v, known, open } = side;
            for i in 0..v.v.len() {
                let c = [i % v.n[0], i / v.n[0] % v.n[1], i / (v.n[0] * v.n[1])];
                if open.v[i] <= 0.0 {
                    known.v[i] = false;
                    continue;
                }
                let (low, high) = (c[axis] > 0, c[axis] < n[axis]);
                let b = c[0] + n[0] * (c[1] + n[1] * c[2]);
                let (da, db) = (
                    if low { depth.v[b - s] } else { 0.5 },
                    if high { depth.v[b] } else { 0.5 },
                );
                if da >= 0.0 && db >= 0.0 {
                    known.v[i] = false;
                    continue;
                }
                let pa = if low { pressure.v[b - s] } else { 0.0 };
                let pb = if high { pressure.v[b] } else { 0.0 };
                let mut push = pb - pa;
                if low && high && (da < 0.0) != (db < 0.0) {
                    push /= if da < 0.0 {
                        surface(da, db)
                    } else {
                        surface(db, da)
                    };
                }
                v.v[i] -= (push * t) as f32;
                known.v[i] = true;
            }
        }
    }

    /// Carries the velocities on into the air and the walls around the liquid.
    fn spread(&mut self) {
        for side in &mut self.sides {
            let Side { v, known, .. } = side;
            let n = v.n;
            let steps = [0, 1, 2].map(|a| v.step(a));
            let mut edge: Vec<usize> = Vec::new();
            let mut seen = known.v.clone();
            let around = |i: usize| {
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                (0..6).filter_map(move |k| {
                    let (a, up) = (k / 2, k % 2 == 1);
                    match up {
                        true => (c[a] + 1 < n[a]).then(|| i + steps[a]),
                        false => (c[a] > 0).then(|| i - steps[a]),
                    }
                })
            };
            for i in 0..seen.len() {
                if !known.v[i] {
                    v.v[i] = 0.0;
                } else {
                    for j in around(i) {
                        if !seen[j] {
                            seen[j] = true;
                            edge.push(j);
                        }
                    }
                }
            }
            for _ in 0..4 {
                let new: Vec<f32> = edge
                    .iter()
                    .map(|&i| {
                        let (mut sum, mut count) = (0.0, 0.0);
                        for j in around(i).filter(|j| known.v[*j]) {
                            sum += v.v[j];
                            count += 1.0;
                        }
                        sum / f32::max(count, 1.0)
                    })
                    .collect();
                for (i, new) in edge.iter().zip(new) {
                    v.v[*i] = new;
                    known.v[*i] = true;
                }
                let mut next = Vec::new();
                for &i in &edge {
                    for j in around(i) {
                        if !seen[j] {
                            seen[j] = true;
                            next.push(j);
                        }
                    }
                }
                edge = next;
            }
        }
    }

    fn velocity(&self, p: Vec3) -> Vec3 {
        let one = |a: usize| self.sides[a].v.sample(p - half(a));
        Vec3::new(one(0), one(1), one(2))
    }

    /// Moves the particles with the grid and gives them its velocities.
    fn follow(&mut self, time: f32) {
        let mut list = std::mem::take(&mut self.particles);
        let sim = &*self;
        let still = self.moving.is_empty();
        let first = &self.first;
        let before = list.clone();
        let wall_speed = |p: Vec3| {
            if still {
                return Vec3::ZERO;
            }
            let m = &sim.walls.moves;
            let c = [0, 1, 2].map(|a| (p[a].round().max(0.0) as usize).min(m.n[a] - 1));
            Vec3::from_array(m.v[m.i(c)])
        };
        pieces(&mut list, 1, |start, piece| {
            for (o, p) in piece.iter_mut().enumerate() {
                // What the grid says here, and how that changes around.
                for a in 0..3 {
                    let g = &sim.sides[a].v;
                    let x = p.at - half(a);
                    let ((i, u), (j, v), (k, w)) =
                        (split(x.x, g.n[0]), split(x.y, g.n[1]), split(x.z, g.n[2]));
                    let at = g.i([i, j, k]);
                    let (sy, sz) = (g.step(1), g.step(2));
                    let q: [f32; 8] = std::array::from_fn(|c| {
                        g.v[at + (c & 1) + (c >> 1 & 1) * sy + (c >> 2) * sz]
                    });
                    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    let x = [
                        mix(q[0], q[1], u),
                        mix(q[2], q[3], u),
                        mix(q[4], q[5], u),
                        mix(q[6], q[7], u),
                    ];
                    let y = [mix(x[0], x[1], v), mix(x[2], x[3], v)];
                    p.v[a] = mix(y[0], y[1], w);
                    let dx = mix(
                        mix(q[1] - q[0], q[3] - q[2], v),
                        mix(q[5] - q[4], q[7] - q[6], v),
                        w,
                    );
                    p.c[a] = Vec3::new(dx, mix(x[1] - x[0], x[3] - x[2], w), y[1] - y[0]);
                }
                // Particles that crowd make room for each other.
                let c = [0, 1, 2].map(|a| (p.at[a] as usize).min(sim.n[a] - 1));
                let mut away = Vec3::ZERO;
                let me = start + o;
                let near = |a: usize| {
                    let low = p.at[a] - (c[a] as f32) < 0.5;
                    let l = if low { c[a].saturating_sub(1) } else { c[a] };
                    (l, (l + 2).min(sim.n[a]))
                };
                let (xs, ys, zs) = (near(0), near(1), near(2));
                for z in zs.0..zs.1 {
                    for y in ys.0..ys.1 {
                        let row = sim.n[0] * (y + sim.n[1] * z);
                        let (a, b) = (first[row + xs.0] as usize, first[row + xs.1] as usize);
                        for (j, q) in before[a..b].iter().enumerate() {
                            let d = p.at - q.at;
                            let l = d.length_squared();
                            if l < 0.16 && a + j != me {
                                let l = l.sqrt();
                                let way = if l > 1e-5 {
                                    d / l
                                } else {
                                    Vec3::new(chance(me, 1), chance(me, 2), chance(me, 3)) - 0.5
                                };
                                away += way * (0.4 - l);
                            }
                        }
                    }
                }
                let aside = p.at + (away * 0.25).clamp_length_max(0.1);
                if sim.walls.room.sample(aside) > 0.0 {
                    p.at = aside;
                }
                // In moves so short that no wall is jumped over.
                let count = (p.v.length() * time / 0.4).ceil().clamp(1.0, 40.0);
                let t = time / count;
                let room = &sim.walls.room;
                for _ in 0..count as usize {
                    let from = p.at;
                    let middle = p.at + sim.velocity(p.at) * (t * 0.5);
                    p.at += (sim.velocity(middle) * t).clamp_length_max(0.5);
                    for _ in 0..3 {
                        let left = room.sample(p.at);
                        if left >= 0.02 {
                            break;
                        }
                        let n = room.slope(p.at);
                        p.at += n * (0.03 - left).min(0.5);
                        let into = (p.v - wall_speed(p.at)).dot(n);
                        if into < 0.0 {
                            p.v -= n * into;
                        }
                    }
                    let passed = room.sample((from + p.at) * 0.5) < -0.1;
                    if (passed || room.sample(p.at) < 0.0) && room.sample(from) >= 0.0 {
                        p.at = from;
                    }
                }
            }
        });
        let n = Vec3::new(self.n[0] as f32, self.n[1] as f32, self.n[2] as f32);
        let all = list.len();
        list.retain(|p| p.at.is_finite() && p.at.cmpgt(Vec3::ZERO).all() && p.at.cmplt(n).all());
        self.lost += all - list.len();
        self.particles = list;
    }

    /// The liquid as a field on a grid of `finer` places per cell, below zero inside: where
    /// the grid starts, its cell and places, and the field.
    pub fn field(&mut self, finer: f64) -> (DVec3, f64, [usize; 3], Vec<f64>) {
        self.sort();
        let cell = 1.0 / finer as f32;
        const MARGIN: usize = 3;
        let n = self
            .n
            .map(|n| (n as f64 * finer).ceil() as usize + 1 + 2 * MARGIN);
        const R: f32 = 1.3;
        let mut raw = vec![1.0f32; n[0] * n[1] * n[2]];
        let sim = &*self;
        pieces(&mut raw, n[0], |start, piece| {
            for (o, v) in piece.iter_mut().enumerate() {
                let i = start + o;
                let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let x = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) - MARGIN as f32;
                let x = x * cell;
                let span = |a: usize| {
                    let l = (x[a] - R).max(0.0) as usize;
                    (
                        l,
                        ((x[a] + R).max(-1.0) + 1.0).min(sim.n[a] as f32) as usize,
                    )
                };
                let (xs, ys, zs) = (span(0), span(1), span(2));
                let (mut sum, mut weight) = (Vec3::ZERO, 0.0f32);
                for z in zs.0..zs.1 {
                    for y in ys.0..ys.1 {
                        if xs.0 >= xs.1 {
                            continue;
                        }
                        for p in sim.row(xs.0, xs.1, y, z) {
                            let d = 1.0 - p.at.distance_squared(x) / (R * R);
                            if d > 0.0 {
                                let w = d * d * d;
                                sum += (p.at - x) * w;
                                weight += w;
                            }
                        }
                    }
                }
                if weight > 0.0 {
                    *v = ((sum / weight).length() - 0.42).min(1.0);
                }
            }
        });
        // Soften it once along each axis.
        for a in 0..3 {
            let s = [1, n[0], n[0] * n[1]][a];
            let from = raw.clone();
            pieces(&mut raw, n[0], |start, piece| {
                for (o, v) in piece.iter_mut().enumerate() {
                    let i = start + o;
                    if i >= s && i + s < from.len() {
                        *v = 0.25 * from[i - s] + 0.5 * from[i] + 0.25 * from[i + s];
                    }
                }
            });
        }
        let lo = self.of.min - DVec3::splat(MARGIN as f64 * f64::from(cell) * self.of.cell);
        let values = raw.into_iter().map(f64::from).collect();
        (lo, f64::from(cell) * self.of.cell, n, values)
    }

    /// Moves points of the surface that nearly touch a solid onto it.
    pub fn touch(&self, points: &mut [DVec3]) {
        /// As far as the liquid keeps from a thin wall, and a bit.
        const NEAR: f32 = 1.2;
        const GAP: f32 = 0.03;
        let of = self.of;
        let Walls { near, to, .. } = &self.walls;
        pieces(points, 1, |_, piece| {
            for p in piece {
                let mut x = ((*p - of.min) / of.cell).as_vec3();
                let mut moved = false;
                for _ in 0..2 {
                    let at = [0, 1, 2].map(|a| split(x[a], near.n[a]));
                    // The surface as the corners around see it that are on the same side.
                    let (mut shift, mut far, mut weight) = (Vec3::ZERO, 0.0, 0.0);
                    for k in 0..8 {
                        let up = [k & 1, k >> 1 & 1, k >> 2];
                        let c = [0, 1, 2].map(|a| at[a].0 + up[a]);
                        let i = near.i(c);
                        let d = near.v[i];
                        if d <= 1e-3 || d >= Walls::BAND {
                            continue;
                        }
                        let way = to.v[i] / d;
                        let place = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) + to.v[i];
                        let left = way.dot(place - x);
                        if left < -0.05 {
                            continue;
                        }
                        let part = |a: usize| if up[a] == 1 { at[a].1 } else { 1.0 - at[a].1 };
                        let w = part(0) * part(1) * part(2);
                        shift += way * ((left - GAP) * w);
                        far += left * w;
                        weight += w;
                    }
                    if weight < 1e-3 || far / weight >= NEAR {
                        break;
                    }
                    x += shift / weight;
                    moved = true;
                }
                if moved {
                    *p = of.min + x.as_dvec3() * of.cell;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cup turned from its outline, 8 cm wide and 10 cm high, on y = 0.
    fn cup(wall: f64) -> (Arc<Vec<[u32; 3]>>, Vec<DVec3>) {
        let (r, h, n) = (0.04, 0.1, 40u32);
        let line = [
            (0.0, 0.0),
            (r, 0.0),
            (r, h),
            (r - wall, h),
            (r - wall, wall),
            (0.0, wall),
        ];
        let turn = |i: u32| f64::from(i) / f64::from(n) * std::f64::consts::TAU;
        let ring = |(r, h): (f64, f64)| {
            (0..n).map(move |i| DVec3::new(r * turn(i).cos(), h, -r * turn(i).sin()))
        };
        let points = line.into_iter().flat_map(ring).collect();
        let mut triangles = Vec::new();
        for k in 0..5 {
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b, c, d) = (k * n + i, k * n + j, (k + 1) * n + j, (k + 1) * n + i);
                triangles.extend((k != 0).then_some([a, b, c]));
                triangles.extend((k != 4).then_some([a, c, d]));
            }
        }
        (Arc::new(triangles), points)
    }

    fn around_cup(solids: Vec<Solid>) -> Liquid {
        Liquid {
            min: DVec3::new(-0.06, -0.02, -0.06),
            max: DVec3::new(0.06, 0.16, 0.06),
            cell: 0.18 / 60.0,
            fills: Vec::new(),
            pours: Vec::new(),
            solids,
            floor: None,
            walls: false,
            gravity: DVec3::NEG_Y * 9.81,
            viscosity: 1e-6,
            frames_per_second: 30.0,
        }
    }

    fn filled() -> (Fill, DVec3) {
        let (a, b) = (DVec3::new(-0.04, 0.0, -0.04), DVec3::new(0.04, 0.06, 0.04));
        (Fill::Within(a, b), DVec3::ZERO)
    }

    fn volume(sim: &mut Simulation) -> f64 {
        let (_, cell, _, v) = sim.field(1.5);
        v.iter().filter(|v| **v < 0.0).count() as f64 * cell.powi(3)
    }

    #[test]
    fn a_cup_holds_its_water() {
        // Walls of less than a cell and of more than one.
        for wall in [0.002, 0.008] {
            let (triangles, points) = cup(wall);
            let mut of = around_cup(vec![Solid {
                triangles,
                points: vec![points],
                closed: true,
            }]);
            of.fills = vec![filled()];
            let mut sim = Simulation::new(&of);
            let first = sim.count().0;
            assert!(first > 5000, "{first}");
            let before = volume(&mut sim);
            for _ in 0..45 {
                sim.frame();
            }
            assert_eq!(sim.count(), (first, 0));
            for p in sim.particles() {
                let r = p.x.hypot(p.z);
                assert!(r < 0.04 && p.y > 0.0 && p.y < 0.068, "{p}");
            }
            assert!(sim.liveliness() < 0.02, "{}", sim.liveliness());
            let after = volume(&mut sim);
            assert!((after / before - 1.0).abs() < 0.05, "{before} {after}");
        }
    }

    #[test]
    fn a_tipped_cup_pours_out_and_repeats_itself() {
        let run = || {
            let (triangles, points) = cup(0.004);
            let tip = |f: i32| {
                let turn = glam::DQuat::from_rotation_z(-f64::from(f) / 30.0 * 2.2);
                points.iter().map(|p| turn * *p).collect()
            };
            let mut of = around_cup(vec![Solid {
                triangles,
                points: (0..=30).map(tip).collect(),
                closed: true,
            }]);
            of.min = DVec3::new(-0.08, -0.12, -0.06);
            of.max.x = 0.16;
            of.fills = vec![filled()];
            let mut sim = Simulation::new(&of);
            assert!(sim.count().0 > 5000);
            for _ in 0..35 {
                sim.frame();
            }
            let low = sim.particles().filter(|p| p.y < -0.05).count();
            assert!(low + sim.count().1 > sim.count().0 / 3, "{low}");
            sim.particles().collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn a_stream_fills_a_tank_level() {
        let of = Liquid {
            min: DVec3::new(-0.05, -0.05, -0.05),
            max: DVec3::new(1.05, 1.0, 1.05),
            cell: 0.05,
            pours: vec![Pour {
                at: DVec3::new(0.3, 0.8, 0.5),
                velocity: DVec3::new(0.0, -2.0, 0.0),
                radius: 0.15,
                frames: [0.0, 30.0],
            }],
            floor: Some(0.0),
            walls: true,
            ..around_cup(Vec::new())
        };
        let mut sim = Simulation::new(&of);
        for _ in 0..240 {
            sim.frame();
        }
        // Two metres of a stream 0.15 m in radius, over a square metre.
        let expected = std::f64::consts::PI * 0.15 * 0.15 * 2.0;
        let v = volume(&mut sim);
        assert!((v / expected - 1.0).abs() < 0.12, "{v} {expected}");
        let mean = sim.particles().map(|p| p.y).sum::<f64>() / sim.count().0 as f64;
        assert!((mean - v / 2.0).abs() < 0.02, "{mean} {v}");
    }

    #[test]
    fn honey_is_slower_than_water() {
        let spread = |viscosity: f64| {
            let of = Liquid {
                min: DVec3::new(-0.5, -0.025, -0.5),
                max: DVec3::new(0.5, 0.4, 0.5),
                cell: 0.025,
                fills: vec![(Fill::Column(DVec3::ZERO, 0.12, 0.25), DVec3::ZERO)],
                floor: Some(0.0),
                viscosity,
                ..around_cup(Vec::new())
            };
            let mut sim = Simulation::new(&of);
            for _ in 0..12 {
                sim.frame();
            }
            let n = sim.particles().count() as f64;
            sim.particles().map(|p| p.x.hypot(p.z)).sum::<f64>() / n
        };
        let (water, honey) = (spread(1e-6), spread(0.05));
        assert!(water > honey * 1.5, "{water} {honey}");
    }
}

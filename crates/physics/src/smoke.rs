//! Smoke and fire: hot air on a grid that carries soot and flames (a stable-fluids solver with
//! MacCormack advection, solids, and swirls that the grid would lose put back).
//!
//! Inside, lengths are grid cells and the grid starts at zero. Every sum runs in a fixed
//! order whatever the number of threads, so the same input gives the same motion.

use crate::liquid::{chance, half, pieces, split, Grid, Liquid, Solid, Walls};
use crate::pressure::Pressure;
use glam::{DVec3, Vec3};

/// Cells the air may cross in a step.
const STRIDE: f32 = 6.0;
const MAX_STEPS: f32 = 8.0;
/// How much lighter the hottest gas is: times gravity, upwards.
const LIFT: f32 = 3.2;
/// Share of its heat that gas loses in a second.
const COOLING: f32 = 1.4;
/// Gas grows by this share of itself while it burns.
const GROWTH: f32 = 1.2;

#[derive(Debug, Clone)]
pub enum Shape {
    Ball(DVec3, f64),
    Box(DVec3, DVec3),
    /// All over the surface of a thing.
    Skin(Solid),
}

#[derive(Debug, Clone)]
pub struct Source {
    pub shape: Shape,
    /// How high the flames are, 0 for none.
    pub fire: f64,
    pub smoke: f64,
    /// Metres per second.
    pub velocity: DVec3,
    /// First frame, and the frame it stops at.
    pub frames: [f64; 2],
}

#[derive(Debug, Clone)]
pub struct Smoke {
    pub min: DVec3,
    pub max: DVec3,
    /// Edge of a grid cell.
    pub cell: f64,
    pub sources: Vec<Source>,
    pub solids: Vec<Solid>,
    pub floor: Option<f64>,
    pub gravity: DVec3,
    pub wind: DVec3,
    /// How fast it goes up, 1 is as hot gas does.
    pub rise: f64,
    /// 0 to 1.
    pub swirl: f64,
    /// Seconds a flame lasts.
    pub burn: f64,
    /// Seconds until half of the smoke is gone, or none.
    pub fade: Option<f64>,
    pub seed: u32,
    /// Frames that pass before frame 0.
    pub lead: f64,
    pub frames_per_second: f64,
}

/// What a cell has to do with its neighbours.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// The faces open to a neighbour in the grid: -x, +x, -y, +y, -z, +z.
    link: u8,
    /// Number of open faces, those at the border of the grid included. 0 inside a solid.
    open: u8,
}

pub struct Simulation<'a> {
    of: &'a Smoke,
    n: [usize; 3],
    frame: Liquid,
    still: Walls,
    walls: Walls,
    moving: Vec<&'a Solid>,
    cells: Vec<Cell>,
    v: [Grid<f32>; 3],
    soot: Grid<f32>,
    flame: Grid<f32>,
    heat: Grid<f32>,
    push: Vec<f32>,
    pressure: Pressure,
    now: f64,
}

/// Smooth noise from 0 to 1.
fn noise(p: Vec3, seed: u32) -> f32 {
    let c = p.floor();
    let f = p - c;
    let f = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let at = |x: f32, y: f32, z: f32| {
        let q = [c.x + x, c.y + y, c.z + z].map(|v| v as i32 as u32);
        let a = q[0].wrapping_mul(73_856_093) ^ q[1].wrapping_mul(19_349_663);
        chance((a ^ q[2].wrapping_mul(83_492_791)) as usize, seed as usize)
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let layer = |z: f32| {
        mix(
            mix(at(0.0, 0.0, z), at(1.0, 0.0, z), f.x),
            mix(at(0.0, 1.0, z), at(1.0, 1.0, z), f.x),
            f.y,
        )
    };
    mix(layer(0.0), layer(1.0), f.z)
}

fn place(c: [usize; 3]) -> Vec3 {
    Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32)
}

/// The velocity at a place, in cells per second.
fn flow(v: &[Grid<f32>; 3], x: Vec3) -> Vec3 {
    Vec3::new(
        v[0].sample(x - half(0)),
        v[1].sample(x - half(1)),
        v[2].sample(x - half(2)),
    )
}

/// Where the air at `x` was `dt` ago.
fn trace(v: &[Grid<f32>; 3], x: Vec3, dt: f32) -> Vec3 {
    let mid = x - flow(v, x) * (dt * 0.5);
    x - flow(v, mid) * dt
}

/// For values that sit at `at` from the corners of the cells: where the air there was `dt` ago.
fn paths(n: [usize; 3], v: &[Grid<f32>; 3], at: Vec3, dt: f32) -> Grid<Vec3> {
    let mut from = Grid::new(n, Vec3::ZERO);
    pieces(&mut from.v, n[0] * n[1], |start, piece| {
        for (k, out) in piece.iter_mut().enumerate() {
            let i = start + k;
            let c = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
            *out = trace(v, place(c) + at, dt) - at;
        }
    });
    from
}

/// `f` carried along `from` the places its air comes from. Air from outside brings `outside`.
fn carry(f: &Grid<f32>, from: &Grid<Vec3>, outside: f32) -> Grid<f32> {
    let slab = f.n[0] * f.n[1];
    let top = place(f.n) - Vec3::ONE;
    let gone = |x: Vec3| (x + 0.5).min_element() < 0.0 || (x - top - 0.5).max_element() > 0.0;
    let mut once = Grid::new(f.n, 0.0f32);
    pieces(&mut once.v, slab, |start, piece| {
        for (out, x) in piece.iter_mut().zip(&from.v[start..]) {
            *out = if gone(*x) { outside } else { f.sample(*x) };
        }
    });
    // What the way back loses, the way there lost too: add half of it.
    let mut out = Grid::new(f.n, 0.0f32);
    pieces(&mut out.v, slab, |start, piece| {
        for (k, out) in piece.iter_mut().enumerate() {
            let i = start + k;
            let x0 = from.v[i];
            // As far ahead as it came from behind.
            let x = place(f.at(i)) * 2.0 - x0;
            if gone(x0) || gone(x) {
                *out = once.v[i];
                continue;
            }
            let better = once.v[i] + 0.5 * (f.v[i] - once.sample(x));
            // Never beyond what was there.
            let c = [
                split(x0.x, f.n[0]).0,
                split(x0.y, f.n[1]).0,
                split(x0.z, f.n[2]).0,
            ];
            let c = f.i(c);
            let (sy, sz) = (f.step(1), f.step(2));
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for o in [0, 1, sy, sy + 1, sz, sz + 1, sz + sy, sz + sy + 1] {
                (lo, hi) = (lo.min(f.v[c + o]), hi.max(f.v[c + o]));
            }
            *out = better.clamp(lo, hi);
        }
    });
    out
}

impl<'a> Simulation<'a> {
    /// The number of cells along each side.
    pub fn cells(of: &Smoke) -> [usize; 3] {
        let size = (of.max - of.min) / of.cell;
        [size.x, size.y, size.z].map(|s| ((s - 1e-6).ceil() as usize).max(4))
    }

    pub fn new(of: &'a Smoke) -> Self {
        let n = Self::cells(of);
        let frame = Liquid {
            min: of.min,
            max: of.max,
            cell: of.cell,
            fills: Vec::new(),
            pours: Vec::new(),
            solids: Vec::new(),
            floor: of.floor,
            walls: false,
            gravity: of.gravity,
            viscosity: 0.0,
            density: 1.0,
            floats: None,
            frames_per_second: of.frames_per_second,
        };
        let mut still = Walls::new(&frame, n);
        let mut moving = Vec::new();
        for s in &of.solids {
            if s.points.len() > 1 {
                moving.push(s);
            } else {
                still.add(&s.triangles, s.closed, &grid(of, &s.points[0]), None, 0);
            }
        }
        let wind = (of.wind / of.cell).as_vec3();
        let side = |a: usize| {
            let mut m = n;
            m[a] += 1;
            Grid::new(m, wind[a])
        };
        let all = n[0] * n[1] * n[2];
        let mut sim = Simulation {
            of,
            n,
            frame,
            walls: still.clone(),
            still,
            moving,
            cells: vec![Cell::default(); all],
            v: [side(0), side(1), side(2)],
            soot: Grid::new(n, 0.0),
            flame: Grid::new(n, 0.0),
            heat: Grid::new(n, 0.0),
            push: vec![0.0; all],
            pressure: Pressure::new(n, vec![0.0; all], [0, 1, 2].map(|_| vec![0.0; all])),
            now: -of.lead,
        };
        sim.place_solids(-of.lead, 0.0);
        sim
    }

    /// Soot and flames of every cell, x fastest.
    pub fn fields(&self) -> (&[f32], &[f32]) {
        (&self.soot.v, &self.flame.v)
    }

    /// Solids where they are at frame `at`, `by` frames after the last step.
    fn place_solids(&mut self, at: f64, by: f64) {
        if !self.moving.is_empty() {
            self.walls = self.still.clone();
            let speed = self.of.frames_per_second as f32;
            for s in &self.moving {
                let last = s.points.len() - 1;
                let k = (at.max(0.0) as usize).min(last);
                let next = (k + 1).min(last);
                let t = if at < 0.0 {
                    0.0
                } else {
                    (at - k as f64).clamp(0.0, 1.0)
                };
                let (a, b) = (grid(self.of, &s.points[k]), grid(self.of, &s.points[next]));
                let now: Vec<Vec3> = a
                    .iter()
                    .zip(&b)
                    .map(|(a, b)| a.lerp(*b, t as f32))
                    .collect();
                let go = if at < 0.0 || by == 0.0 { 0.0 } else { speed };
                let v: Vec<Vec3> = a.iter().zip(&b).map(|(a, b)| (*b - *a) * go).collect();
                self.walls.add(&s.triangles, s.closed, &now, Some(&v), 0);
            }
        } else if by > 0.0 {
            return;
        }
        // A cell is solid if its middle is.
        let n = self.n;
        let room = &self.walls.room;
        let solid = |c: [usize; 3]| room.sample(place(c) + 0.5) < 0.0;
        let mut full = vec![false; self.cells.len()];
        let slab = n[0] * n[1];
        let g = &self.soot;
        pieces(&mut full, slab, |start, piece| {
            for (k, f) in piece.iter_mut().enumerate() {
                *f = solid(g.at(start + k));
            }
        });
        let step = [1, n[0], slab];
        pieces(&mut self.cells, slab, |start, piece| {
            for (k, cell) in piece.iter_mut().enumerate() {
                *cell = Cell::default();
                let i = start + k;
                if full[i] {
                    continue;
                }
                let c = g.at(i);
                for a in 0..3 {
                    for (side, edge) in [(0, 0), (1, n[a] - 1)] {
                        let bit = 1 << (a * 2 + side);
                        if c[a] == edge {
                            cell.open += 1;
                        } else if !full[if side == 0 { i - step[a] } else { i + step[a] }] {
                            cell.open += 1;
                            cell.link |= bit;
                        }
                    }
                }
            }
        });
        let next = |a: usize| {
            let bit = |c: &Cell| f32::from(c.link >> (a * 2 + 1) & 1);
            self.cells.iter().map(bit).collect()
        };
        let own = self.cells.iter().map(|c| f32::from(c.open)).collect();
        self.pressure = Pressure::new(n, own, [0, 1, 2].map(next));
        for (i, full) in full.iter().enumerate() {
            if *full {
                (self.soot.v[i], self.flame.v[i], self.heat.v[i]) = (0.0, 0.0, 0.0);
            }
        }
    }

    /// One frame of motion.
    pub fn frame(&mut self) {
        let fps = self.of.frames_per_second;
        let mut left = 1.0;
        let mut steps = 0.0;
        while left > 1e-9 {
            let fastest = self
                .v
                .iter()
                .flat_map(|g| g.v.iter())
                .fold(0.0f32, |m, v| m.max(v.abs()));
            let need = (fastest * (left / fps) as f32 / STRIDE).ceil().max(1.0);
            let by = left / f64::from(need.min(MAX_STEPS - steps).max(1.0));
            self.step(by);
            left -= by;
            steps += 1.0;
        }
        self.now = self.now.round();
    }

    /// Sources, forces, pressure and motion for a part of a frame.
    fn step(&mut self, by: f64) {
        let dt = (by / self.of.frames_per_second) as f32;
        self.now += by;
        self.place_solids(self.now, by);
        self.emit();
        self.forces(dt);
        self.project();
        let wind = (self.of.wind / self.of.cell).as_vec3();
        let new = [0, 1, 2].map(|a| {
            let v = &self.v[a];
            carry(v, &paths(v.n, &self.v, half(a), dt), wind[a])
        });
        let from = paths(self.n, &self.v, Vec3::splat(0.5), dt);
        for f in [&mut self.soot, &mut self.flame, &mut self.heat] {
            *f = carry(f, &from, 0.0);
        }
        self.v = new;
        // Flames burn down, and leave soot and warmth behind.
        let burn = dt / self.of.burn as f32;
        let cool = (-COOLING * dt).exp();
        let fade = self.of.fade.map_or(1.0, |f| 0.5f32.powf(dt / f as f32));
        for i in 0..self.soot.v.len() {
            let f = self.flame.v[i];
            let after = (f - burn).max(0.0);
            self.flame.v[i] = after;
            self.heat.v[i] = (self.heat.v[i] * cool).max(after);
            self.soot.v[i] *= fade;
        }
    }

    fn emit(&mut self) {
        let of = self.of;
        let n = self.n;
        let time = (self.now / of.frames_per_second) as f32;
        for (k, s) in of.sources.iter().enumerate() {
            if self.now < s.frames[0] || self.now > s.frames[1] {
                continue;
            }
            // How much each cell gets: 1 inside, 0 a cell outside.
            let mut share: Vec<(usize, f32)> = Vec::new();
            let mut around = |lo: Vec3, hi: Vec3, f: &dyn Fn(Vec3) -> f32| {
                let from = [0, 1, 2].map(|a| (lo[a] - 1.0).clamp(0.0, n[a] as f32) as usize);
                let to = [0, 1, 2].map(|a| (hi[a] + 2.0).clamp(0.0, n[a] as f32) as usize);
                for z in from[2]..to[2] {
                    for y in from[1]..to[1] {
                        for x in from[0]..to[0] {
                            let v = f(place([x, y, z]) + 0.5).clamp(0.0, 1.0);
                            if v > 0.0 {
                                share.push((x + n[0] * (y + n[1] * z), v));
                            }
                        }
                    }
                }
            };
            let put = |p: DVec3| ((p - of.min) / of.cell).as_vec3();
            match &s.shape {
                Shape::Ball(at, r) => {
                    let (at, r) = (put(*at), (r / of.cell) as f32);
                    around(at - r, at + r, &|x| r.max(0.6) + 0.5 - x.distance(at));
                }
                Shape::Box(a, b) => {
                    let (a, b) = (put(*a), put(*b));
                    around(a, b, &|x| 0.5 + (x - a).min(b - x).min_element());
                }
                Shape::Skin(solid) => {
                    let last = solid.points.len() - 1;
                    let points = grid(of, &solid.points[(self.now as usize).min(last)]);
                    let lo = points.iter().fold(Vec3::MAX, |a, p| a.min(*p)) - 1.0;
                    let hi = points.iter().fold(Vec3::MIN, |a, p| a.max(*p)) + 1.0;
                    let mut skin = Walls::new(&self.frame, n);
                    if self.frame.floor.is_some() {
                        // Only the thing itself, not the floor below it.
                        let mut air = self.frame.clone();
                        air.floor = None;
                        skin = Walls::new(&air, n);
                    }
                    skin.add(&solid.triangles, solid.closed, &points, None, 0);
                    around(lo, hi, &|x| 1.7 - skin.near.sample(x).abs());
                }
            }
            let speed = (s.velocity / of.cell).as_vec3();
            let seed = of.seed.wrapping_add(k as u32 * 977);
            // Tongues a few cells wide that come and go.
            let wide = 1.0 / 3.0;
            for (i, share) in share {
                if self.cells[i].open == 0 {
                    continue;
                }
                let c = self.soot.at(i);
                let x = place(c);
                let near = Vec3::new(x.x, x.y - time * 14.0 / wide * 0.3, x.z) * wide;
                let blot = noise(near + Vec3::Z * time * 2.0, seed);
                let share = share * (0.35 + 0.65 * (blot * 1.8 - 0.25).clamp(0.0, 1.0));
                let fire = s.fire as f32 * share;
                self.soot.v[i] = self.soot.v[i].max(s.smoke as f32 * share);
                self.flame.v[i] = self.flame.v[i].max(fire);
                self.heat.v[i] = self.heat.v[i].max(fire.max(0.12 * s.smoke as f32 * share));
                if speed != Vec3::ZERO {
                    for a in 0..3 {
                        for side in 0..2 {
                            let mut f = c;
                            f[a] += side;
                            let f = self.v[a].i(f);
                            self.v[a].v[f] += (speed[a] - self.v[a].v[f]) * share;
                        }
                    }
                }
            }
        }
    }

    /// Hot gas goes up, and swirls that the grid smooths away are kept turning.
    fn forces(&mut self, dt: f32) {
        let of = self.of;
        let n = self.n;
        let lift = (-of.gravity * of.rise / of.cell).as_vec3() * LIFT;
        let time = (self.now / of.frames_per_second) as f32;
        let slab = n[0] * n[1];
        let v = &self.v;
        let (heat, flame) = (&self.heat, &self.flame);
        // Curl in the middle of every cell.
        let mut curl = Grid::new(n, Vec3::ZERO);
        pieces(&mut curl.v, slab, |start, piece| {
            for (k, out) in piece.iter_mut().enumerate() {
                let x = place(heat.at(start + k)) + 0.5;
                let d = |a: Vec3| flow(v, x + a) - flow(v, x - a);
                let (dx, dy, dz) = (d(Vec3::X), d(Vec3::Y), d(Vec3::Z));
                *out = Vec3::new(dy.z - dz.y, dz.x - dx.z, dx.y - dy.x) * 0.5;
            }
        });
        let swirl = of.swirl as f32;
        let mut force = Grid::new(n, Vec3::ZERO);
        let curl = &curl;
        pieces(&mut force.v, slab, |start, piece| {
            for (k, out) in piece.iter_mut().enumerate() {
                let i = start + k;
                let c = heat.at(i);
                let (h, f) = (heat.v[i], flame.v[i]);
                *out = lift * h;
                if swirl <= 0.0 || (0..3).any(|a| c[a] == 0 || c[a] + 1 == n[a]) {
                    continue;
                }
                let step = [1, n[0], slab];
                let g =
                    [0, 1, 2].map(|a| curl.v[i + step[a]].length() - curl.v[i - step[a]].length());
                let to = Vec3::from_array(g).normalize_or_zero();
                *out += to.cross(curl.v[i]) * (swirl * 9.0);
                if f > 0.0 {
                    // Flames are never still.
                    let x = place(c) * 0.16;
                    let gust = |s: u32| noise(x - Vec3::Y * time * 3.0, of.seed ^ s) - 0.5;
                    let gust = Vec3::new(gust(11), gust(12) * 0.5, gust(13));
                    *out += gust * (swirl * 3.0 * lift.length() * f.min(1.0));
                }
            }
        });
        for a in 0..3 {
            let force = &force;
            let side = &mut self.v[a];
            let m = side.n;
            let slab = m[0] * m[1];
            pieces(&mut side.v, slab, |start, piece| {
                for (k, v) in piece.iter_mut().enumerate() {
                    let i = start + k;
                    let c = [i % m[0], i / m[0] % m[1], i / slab];
                    let at = |c: [usize; 3]| c[0] + n[0] * (c[1] + n[1] * c[2]);
                    let next = (c[a] < n[a]).then(|| force.v[at(c)][a]);
                    let mut b = c;
                    b[a] = c[a].saturating_sub(1);
                    let last = (c[a] > 0).then(|| force.v[at(b)][a]);
                    let sum = next.unwrap_or(0.0) + last.unwrap_or(0.0);
                    *v += dt * 0.5 * sum;
                }
            });
        }
    }

    /// Takes out what would squeeze the air, and keeps it out of the solids.
    fn project(&mut self) {
        let n = self.n;
        let slab = n[0] * n[1];
        let count = self.cells.len();
        // Faces of solids move as they do.
        for a in 0..3 {
            let (cells, moves) = (&self.cells, &self.walls.moves);
            let side = &mut self.v[a];
            let m = side.n;
            let slab = m[0] * m[1];
            pieces(&mut side.v, slab, |start, piece| {
                for (k, v) in piece.iter_mut().enumerate() {
                    let i = start + k;
                    let c = [i % m[0], i / m[0] % m[1], i / slab];
                    let at = |c: [usize; 3]| c[0] + n[0] * (c[1] + n[1] * c[2]);
                    let after = c[a] < n[a] && cells[at(c)].open == 0;
                    let before = c[a] > 0 && {
                        let mut b = c;
                        b[a] -= 1;
                        cells[at(b)].open == 0
                    };
                    if after || before {
                        *v = moves.v[moves.i(c)][a];
                    }
                }
            });
        }
        let grow = GROWTH / self.of.burn as f32;
        let (cells, v, flame) = (&self.cells, &self.v, &self.flame);
        let mut rest = vec![0.0f32; count];
        pieces(&mut rest, slab, |start, piece| {
            for (k, r) in piece.iter_mut().enumerate() {
                let i = start + k;
                if cells[i].open == 0 {
                    continue;
                }
                let c = flame.at(i);
                let mut out = 0.0;
                for (a, v) in v.iter().enumerate() {
                    let f = v.i(c);
                    out += v.v[f + v.step(a)] - v.v[f];
                }
                *r = grow * flame.v[i].min(1.0).powi(2) - out;
            }
        });
        // From the last pressure on.
        let mut push = std::mem::take(&mut self.push);
        self.pressure.solve(&mut push, &rest, 1e-5, 30);
        for a in 0..3 {
            let (cells, push) = (&self.cells, &push);
            let side = &mut self.v[a];
            let m = side.n;
            let slab = m[0] * m[1];
            pieces(&mut side.v, slab, |start, piece| {
                for (k, v) in piece.iter_mut().enumerate() {
                    let i = start + k;
                    let c = [i % m[0], i / m[0] % m[1], i / slab];
                    let at = |c: [usize; 3]| c[0] + n[0] * (c[1] + n[1] * c[2]);
                    let after = (c[a] < n[a]).then(|| at(c));
                    let before = (c[a] > 0).then(|| {
                        let mut b = c;
                        b[a] -= 1;
                        at(b)
                    });
                    let shut = |i: Option<usize>| i.is_some_and(|i| cells[i].open == 0);
                    if shut(after) || shut(before) {
                        continue;
                    }
                    let p = |i: Option<usize>| i.map_or(0.0, |i| push[i]);
                    *v -= p(after) - p(before);
                }
            });
        }
        self.push = push;
    }
}

/// Points in the world to places in the grid.
fn grid(of: &Smoke, points: &[DVec3]) -> Vec<Vec3> {
    let put = |p: &DVec3| ((*p - of.min) / of.cell).as_vec3();
    points.iter().map(put).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn column() -> Smoke {
        Smoke {
            min: DVec3::new(-0.5, 0.0, -0.5),
            max: DVec3::new(0.5, 2.0, 0.5),
            cell: 1.0 / 16.0,
            sources: vec![Source {
                shape: Shape::Ball(DVec3::new(0.0, 0.2, 0.0), 0.12),
                fire: 1.0,
                smoke: 1.0,
                velocity: DVec3::ZERO,
                frames: [0.0, 1e9],
            }],
            solids: Vec::new(),
            floor: Some(0.0),
            gravity: DVec3::NEG_Y * 9.81,
            wind: DVec3::ZERO,
            rise: 1.0,
            swirl: 0.3,
            burn: 0.5,
            fade: None,
            seed: 1,
            lead: 0.0,
            frames_per_second: 30.0,
        }
    }

    /// Total, and the middle of it in metres.
    fn middle(of: &Smoke, sim: &Simulation, v: &[f32]) -> (f64, DVec3) {
        let mut sum = 0.0;
        let mut at = DVec3::ZERO;
        for (i, v) in v.iter().enumerate() {
            let v = f64::from(*v);
            sum += v;
            at += (place(sim.soot.at(i)).as_dvec3() + 0.5) * v;
        }
        (sum * of.cell.powi(3), of.min + at / sum * of.cell)
    }

    fn run(of: &Smoke, frames: usize) -> Simulation<'_> {
        let mut sim = Simulation::new(of);
        for _ in 0..frames {
            sim.frame();
        }
        sim
    }

    #[test]
    fn hot_smoke_rises_and_the_wind_bends_it() {
        let of = column();
        let sim = run(&of, 20);
        let (soot, flame) = sim.fields();
        let (s, f) = (middle(&of, &sim, soot), middle(&of, &sim, flame));
        assert!(s.1.y > 0.6, "{s:?}");
        assert!(f.1.y > 0.2 && f.1.y < s.1.y, "flames stay low: {f:?}");
        assert!(s.1.x.abs() < 0.2 && s.1.z.abs() < 0.2, "{s:?}");
        let mut windy = column();
        windy.wind = DVec3::X * 1.0;
        let mut sim = run(&windy, 20);
        let w = middle(&windy, &sim, sim.fields().0);
        assert!(w.1.x > s.1.x + 0.15, "{w:?}");
        // The air is not squeezed where nothing burns.
        sim.project();
        let fastest = sim.v[1].v.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let mut most = 0.0f32;
        let (v, n) = (&sim.v, sim.n);
        for i in (0..sim.cells.len()).filter(|i| sim.flame.v[*i] == 0.0 && sim.cells[*i].open > 0) {
            let c = sim.soot.at(i);
            if (0..3).any(|a| c[a] == 0 || c[a] + 1 == n[a]) {
                continue;
            }
            let out: f32 = (0..3)
                .map(|a| v[a].v[v[a].i(c) + v[a].step(a)] - v[a].v[v[a].i(c)])
                .sum();
            most = most.max(out.abs());
        }
        assert!(most < fastest * 0.02, "{most} {fastest}");
    }

    #[test]
    fn a_lid_keeps_it_down_and_the_same_again_is_the_same() {
        let mut of = column();
        of.max = DVec3::new(0.5, 1.4, 0.5);
        let slab = |y: f64| {
            let c = |x: f64, z: f64| DVec3::new(x * 0.8, y, z * 0.8);
            Solid {
                triangles: Arc::new(vec![[0, 1, 2], [0, 2, 3]]),
                points: vec![vec![c(-1.0, -1.0), c(-1.0, 1.0), c(1.0, 1.0), c(1.0, -1.0)]],
                closed: false,
            }
        };
        of.solids = vec![slab(0.8)];
        let sim = run(&of, 25);
        let above: f32 = (0..sim.soot.v.len())
            .filter(|i| sim.soot.at(*i)[1] as f64 * of.cell > 0.9)
            .map(|i| sim.soot.v[i])
            .sum();
        assert_eq!(above, 0.0);
        assert!(middle(&of, &sim, sim.fields().0).1.y > 0.4);
        let again = run(&of, 25);
        assert!(sim.soot.v == again.soot.v && sim.flame.v == again.flame.v);
    }

    #[test]
    fn smoke_that_fades_is_half_gone_in_time() {
        let mut of = column();
        of.sources[0].fire = 0.0;
        of.sources[0].frames = [0.0, 5.0];
        of.rise = 0.0;
        of.swirl = 0.0;
        let total = |fade: Option<f64>| {
            let mut of = of.clone();
            of.fade = fade;
            let sim = run(&of, 35);
            middle(&of, &sim, sim.fields().0).0
        };
        let share = total(Some(1.0)) / total(None);
        assert!((share - 0.5).abs() < 0.06, "{share}");
    }
}

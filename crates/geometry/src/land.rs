//! Landscapes: ground that rises and that rivers cut into while it does (the stream power law,
//! solved as Braun and Willett do, over a drained surface), worn on by single drops of water and
//! by slopes that slide; dunes and canyons from formulas.

use crate::noise::{noise, random};
use crate::{Face, Mesh};
use glam::{DVec2, DVec3};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

mod water;
pub use water::{surface, Lake, River, Water};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mountains,
    Hills,
    Valley,
    Island,
    Dunes,
    Canyon,
}

/// A place made level: `at` in metres from the middle.
#[derive(Debug, Clone)]
pub struct Level {
    pub at: DVec2,
    pub radius: f64,
    /// What it is now on average, if not given.
    pub height: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Road {
    pub path: Vec<DVec2>,
    pub width: f64,
}

#[derive(Debug, Clone)]
pub struct Land {
    pub kind: Kind,
    /// Metres along x and z.
    pub size: [f64; 2],
    /// From the lowest ground (the sea, for an island) to the highest.
    pub height: f64,
    pub seed: u64,
    /// Cells along the longest side.
    pub detail: usize,
    /// 0: as it rose; 1: as rivers and rain leave it; up to 3.
    pub wear: f64,
    /// A valley with mountains at its far end, -z.
    pub closed: bool,
    /// Snow lies from here up.
    pub snow: Option<f64>,
    pub levels: Vec<Level>,
    pub lakes: Vec<Lake>,
    pub rivers: Vec<River>,
    pub roads: Vec<Road>,
}

/// The ground, and what lies in it.
#[derive(Debug, Clone)]
pub struct Shaped {
    pub field: Field,
    /// The middle of every road.
    pub ways: Vec<Vec<DVec3>>,
    /// Lakes, then rivers, in the order given.
    pub waters: Vec<Water>,
}

/// Heights on a grid, row after row along z.
#[derive(Debug, Clone)]
pub struct Field {
    /// Points along x and z.
    pub n: [usize; 2],
    pub cell: f64,
    pub h: Vec<f64>,
}

const AROUND: [(isize, isize); 8] = [
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

impl Field {
    fn new(n: [usize; 2], cell: f64) -> Field {
        let h = vec![0.0; n[0] * n[1]];
        Field { n, cell, h }
    }

    /// Metres from the middle.
    fn place(&self, i: usize) -> DVec2 {
        let (x, z) = (i % self.n[0], i / self.n[0]);
        let mid = |n: usize| (n - 1) as f64 / 2.0;
        DVec2::new(x as f64 - mid(self.n[0]), z as f64 - mid(self.n[1])) * self.cell
    }

    fn next_to(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let (x, z) = ((i % self.n[0]) as isize, (i / self.n[0]) as isize);
        AROUND.iter().filter_map(move |(dx, dz)| {
            let (x, z) = (x + dx, z + dz);
            let on = x >= 0 && z >= 0 && x < self.n[0] as isize && z < self.n[1] as isize;
            let far = if dx * dz == 0 {
                1.0
            } else {
                std::f64::consts::SQRT_2
            };
            on.then(|| (z as usize * self.n[0] + x as usize, far))
        })
    }

    /// The height at a place, in metres from the middle; that of the edge outside.
    pub fn at(&self, p: DVec2) -> f64 {
        let on = |v: f64, n: usize| {
            let v = (v / self.cell + (n - 1) as f64 / 2.0).clamp(0.0, (n - 1) as f64);
            let i = (v as usize).min(n - 2);
            (i, v - i as f64)
        };
        let ((x, u), (z, v)) = (on(p.x, self.n[0]), on(p.y, self.n[1]));
        let get = |x: usize, z: usize| self.h[z * self.n[0] + x];
        let row = |z| get(x, z) * (1.0 - u) + get(x + 1, z) * u;
        row(z) * (1.0 - v) + row(z + 1) * v
    }

    fn slope(&self, i: usize) -> DVec2 {
        let (x, z) = (i % self.n[0], i / self.n[0]);
        let get = |x: usize, z: usize| self.h[z * self.n[0] + x];
        let (a, b) = (x.saturating_sub(1), (x + 1).min(self.n[0] - 1));
        let (c, d) = (z.saturating_sub(1), (z + 1).min(self.n[1] - 1));
        DVec2::new(
            (get(b, z) - get(a, z)) / (b - a) as f64,
            (get(x, d) - get(x, c)) / (d - c) as f64,
        ) / self.cell
    }

    /// Places along a path every so many metres; bends are rounded, ends stay.
    fn winding(&self, path: &[DVec2], width: f64) -> Vec<DVec2> {
        let gap = (width * 0.5).max(self.cell * 0.5);
        let mut way: Vec<DVec2> = Vec::new();
        for w in path.windows(2) {
            let n = ((w[1] - w[0]).length() / gap).ceil().max(1.0) as usize;
            way.extend((0..n).map(|k| w[0].lerp(w[1], k as f64 / n as f64)));
        }
        way.extend(path.last());
        let last = way.len().saturating_sub(1);
        for _ in 0..12 {
            let old = way.clone();
            for k in 1..last {
                way[k] = (old[k - 1] + old[k] * 2.0 + old[k + 1]) / 4.0;
            }
        }
        way
    }

    /// The same ground on another grid.
    fn on(&self, n: [usize; 2], cell: f64) -> Field {
        let mut out = Field::new(n, cell);
        for i in 0..out.h.len() {
            let p = out.place(i);
            out.h[i] = self.at(p);
        }
        out
    }
}

/// Layers of noise, each half as large; about -1 to 1.
fn layers(p: DVec2, seed: u64, count: u32) -> f64 {
    let (mut sum, mut high, mut p) = (0.0, 0.5, p);
    for k in 0..count {
        sum += high * noise(DVec3::new(p.x, 0.37, p.y), seed + u64::from(k), None);
        high *= 0.5;
        p = DVec2::new(p.x * 1.6 - p.y * 1.2, p.x * 1.2 + p.y * 1.6);
    }
    sum * 1.4
}

fn step(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far a place is from the middle of a way, and how high that is there.
fn nearest(way: &[DVec3], p: DVec2) -> (f64, f64) {
    let mut best = (f64::MAX, 0.0);
    for w in way.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (pa, pb) = (DVec2::new(a.x, a.z), DVec2::new(b.x, b.z));
        let along = pb - pa;
        let t = (p - pa).dot(along) / along.length_squared().max(1e-12);
        let t = t.clamp(0.0, 1.0);
        let far = (p - pa - along * t).length();
        if far < best.0 {
            best = (far, a.y + (b.y - a.y) * t);
        }
    }
    best
}

/// Keeps an island's shore away from the edge of its ground.
fn rim(p: DVec2) -> f64 {
    1.2 * step(0.72, 1.0, p.x.abs().max(p.y.abs()))
}

impl Land {
    /// How fast the ground rises at a place, with sides from -1 to 1; not above 0 where it is as low
    /// as it gets and all water ends.
    fn rise(&self, p: DVec2) -> f64 {
        let wide = DVec2::new(
            self.size[0] / self.size[0].max(self.size[1]),
            self.size[1] / self.size[0].max(self.size[1]),
        );
        let q = p * wide;
        let bend = DVec2::new(
            layers(q * 1.4, self.seed, 3),
            layers(q * 1.4, self.seed + 9, 3),
        );
        let blocks = layers((q + bend * 0.25) * 1.9, self.seed + 20, 4);
        // Low at all edges, not in a straight line.
        let edge = {
            let e = (p.x.abs().powi(4) + p.y.abs().powi(4)).powf(0.25);
            1.0 - e + 0.16 * bend.x
        };
        match self.kind {
            Kind::Mountains => {
                let fine = layers(q * 4.2, self.seed + 21, 3);
                step(0.02, 0.3, edge) * (0.5 + 0.7 * blocks + 0.55 * fine).max(0.05)
            }
            Kind::Hills => {
                // Several, with low ground between them.
                let high = layers((q + bend * 0.2) * 2.7, self.seed + 21, 3);
                step(-0.22, 0.5, high)
            }
            Kind::Island => {
                let round = 0.80 - p.length() + 0.5 * bend.x + 0.25 * blocks - rim(p);
                let fine = layers(q * 3.6, self.seed + 21, 3);
                step(0.0, 0.6, round) * (0.6 + 0.6 * blocks + 0.7 * fine).max(0.08)
            }
            Kind::Valley => {
                let side = (q.x + 0.22 * (q.y * 3.0 + bend.x * 2.0).sin()).abs();
                let end = if self.closed {
                    -p.y - 0.35 + 0.25 * bend.x
                } else {
                    0.0
                };
                step(0.13, 0.75, side.max(end) + 0.1 * bend.y) * (0.75 + 0.6 * blocks).max(0.15)
            }
            Kind::Dunes | Kind::Canyon => 0.0,
        }
    }

    /// Heights in metres, the lowest ground at 0 (an island and the beds of lakes go on below it).
    pub fn shape(&self) -> Shaped {
        let long = self.size[0].max(self.size[1]);
        let grid = |detail: usize| {
            let cell = long / detail as f64;
            let n = |v: f64| ((v / cell).round() as usize).max(3) + 1;
            ([n(self.size[0]), n(self.size[1])], cell)
        };
        let (n, cell) = grid(self.detail);
        let unit = |f: &Field, i: usize| {
            let p = f.place(i);
            DVec2::new(p.x / self.size[0], p.y / self.size[1]) * 2.0
        };
        let mut f = Field::new(n, cell);
        match self.kind {
            Kind::Dunes => {
                for i in 0..f.h.len() {
                    f.h[i] = dune(f.place(i) / long, self.seed);
                }
            }
            Kind::Canyon => {
                for i in 0..f.h.len() {
                    f.h[i] = canyon(f.place(i) / long, self.seed);
                }
            }
            _ => {
                // Coarse to fine: large valleys first.
                let mut steps = vec![self.detail];
                while steps[0] > 110 {
                    steps.insert(0, steps[0] / 2);
                }
                let mut now: Option<Field> = None;
                for (k, detail) in steps.iter().enumerate() {
                    let (n, cell) = grid(*detail);
                    let mut g = match &now {
                        Some(f) => f.on(n, cell),
                        None => Field::new(n, cell),
                    };
                    let rise: Vec<f64> = (0..g.h.len()).map(|i| self.rise(unit(&g, i))).collect();
                    for (i, h) in g.h.iter_mut().enumerate() {
                        let fresh = random([i as i64, k as i64, 5], self.seed);
                        *h += if rise[i] > 0.0 { 0.004 * fresh } else { 0.0 };
                    }
                    let raw: Vec<f64> = (0..g.h.len())
                        .map(|i| {
                            let p = unit(&g, i);
                            let folds = 1.0 - layers(p * 2.6, self.seed + 40, 6).abs() * 1.6;
                            rise[i] * (0.35 + 0.65 * folds.max(0.0)) * 1.6
                        })
                        .collect();
                    let soft = match self.kind {
                        Kind::Hills => 0.02,
                        Kind::Island => 0.003,
                        _ => 0.0005,
                    };
                    let times = if k == 0 { 60 } else { 60 / (2 * k + 1) };
                    if self.wear > 0.0 {
                        rivers(&mut g, &rise, long, soft, times);
                        let part = self.wear.min(1.0);
                        if part < 1.0 && k + 1 == steps.len() {
                            for (h, r) in g.h.iter_mut().zip(&raw) {
                                *h = *h * part + r * (1.0 - part);
                            }
                        }
                    } else {
                        g.h = raw;
                    }
                    now = Some(g);
                }
                f = now.expect("there is always one step");
            }
        }
        // To metres.
        let top = f.h.iter().fold(f64::MIN, |a, b| a.max(*b));
        let low = f.h.iter().fold(f64::MAX, |a, b| a.min(*b));
        let by = self.height / (top - low).max(1e-9);
        f.h.iter_mut().for_each(|h| *h = (*h - low) * by);
        if self.wear > 0.0 {
            if matches!(self.kind, Kind::Mountains | Kind::Valley | Kind::Island) {
                // Broken rock on the steep parts.
                let before = f.clone();
                for i in 0..f.h.len() {
                    let p = f.place(i) / long;
                    let steep = step(0.25, 0.9, before.slope(i).length());
                    let folds = 1.0 - 2.0 * layers(p * 22.0, self.seed + 60, 4).abs();
                    f.h[i] += 0.035 * self.height * steep * folds;
                }
            }
            let much = match self.kind {
                Kind::Dunes | Kind::Canyon | Kind::Hills => 0.0,
                Kind::Island => 0.2,
                _ => 0.5,
            };
            drops(&mut f, much * self.wear, self.seed);
            let steepest: f64 = match self.kind {
                Kind::Dunes => 34.0,
                Kind::Canyon => 78.0,
                Kind::Hills => 35.0,
                _ => 52.0,
            };
            slides(&mut f, steepest.to_radians().tan(), 12);
            // Meadows are even.
            for _ in 0..3 {
                let old = f.clone();
                for i in 0..f.h.len() {
                    let steep = old.slope(i).length();
                    let (sum, n) = old
                        .next_to(i)
                        .fold((0.0, 0.0), |s, (k, _)| (s.0 + old.h[k], s.1 + 1.0));
                    f.h[i] += (sum / n - old.h[i]) * 0.6 * step(0.9, 0.3, steep);
                }
            }
        }
        let low = f.h.iter().fold(f64::MAX, |a, b| a.min(*b));
        if self.kind == Kind::Island {
            // A beach, and the sea floor beyond it.
            for i in 0..f.h.len() {
                let h = f.h[i] - low;
                let out = -self.rise_out(unit(&f, i));
                // The waterline lies where the land already rises, so it is a clear one.
                let wet = 0.02 * self.height;
                let y = h * 1.02 - wet - 0.33 * self.height * step(0.0, 0.5, out);
                // Below the water it gets deeper slowly at first: waves break there.
                let deep = (-y).max(0.0);
                f.h[i] = y.max(-deep * (0.35 + 0.65 * deep / (deep + 3.0)));
            }
        } else {
            f.h.iter_mut().for_each(|h| *h -= low);
        }
        // As high as asked for, whatever was worn off.
        let top = f.h.iter().fold(f64::MIN, |a, b| a.max(*b));
        if top > 0.0 {
            let by = self.height / top;
            f.h.iter_mut().filter(|h| **h > 0.0).for_each(|h| *h *= by);
        }
        self.flatten(&mut f);
        let waters = water::flood(&mut f, &self.lakes, &self.rivers, self.seed);
        let ways = self.pave(&mut f, &waters);
        Shaped {
            field: f,
            ways,
            waters,
        }
    }

    /// How far outside an island's shore a place is, as a number below 0.
    fn rise_out(&self, p: DVec2) -> f64 {
        let wide = DVec2::new(self.size[0], self.size[1]) / self.size[0].max(self.size[1]);
        let q = p * wide;
        let bend = DVec2::new(
            layers(q * 1.4, self.seed, 3),
            layers(q * 1.4, self.seed + 9, 3),
        );
        let blocks = layers((q + bend * 0.25) * 1.9, self.seed + 20, 4);
        0.83 - p.length() + 0.5 * bend.x + 0.25 * blocks - rim(p)
    }

    fn flatten(&self, f: &mut Field) {
        for l in &self.levels {
            let near = |f: &Field, i: usize| (f.place(i) - l.at).length();
            let height = l.height.unwrap_or_else(|| {
                let own: Vec<f64> = (0..f.h.len())
                    .filter(|i| near(f, *i) <= l.radius)
                    .map(|i| f.h[i])
                    .collect();
                if own.is_empty() {
                    f.at(l.at)
                } else {
                    own.iter().sum::<f64>() / own.len() as f64
                }
            });
            for i in 0..f.h.len() {
                // Down or up to the ground around, no steeper than a bank.
                let past = near(f, i) - l.radius;
                let wide = (1.5 * (f.h[i] - height).abs()).max(0.4 * l.radius);
                let keep = step(0.0, wide, past);
                f.h[i] = height + (f.h[i] - height) * keep;
            }
        }
    }

    fn pave(&self, f: &mut Field, waters: &[Water]) -> Vec<Vec<DVec3>> {
        let mut ways = Vec::new();
        for r in &self.roads {
            let way = self.road(f, r, waters);
            let half = r.width / 2.0 + f.cell * 0.75;
            for i in 0..f.h.len() {
                let best = nearest(&way, f.place(i));
                let wide = (1.5 * (f.h[i] - best.1).abs()).max(r.width * 0.75);
                let keep = step(0.0, wide, best.0 - half);
                f.h[i] = best.1 + (f.h[i] - best.1) * keep;
            }
            ways.push(way);
        }
        ways
    }

    /// The middle of a road, every so many metres, at heights that rise and fall gently.
    fn road(&self, f: &Field, r: &Road, waters: &[Water]) -> Vec<DVec3> {
        let way = f.winding(&r.path, r.width);
        let last = way.len().saturating_sub(1);
        // It crosses water on a dam.
        let dry: Vec<f64> = (way.iter())
            .map(|p| {
                let near = waters.iter().map(|w| w.off(*p));
                let wet = near.filter(|o| o.0 < r.width).map(|o| o.1 + 0.12 * r.width);
                wet.fold(f64::MIN, f64::max)
            })
            .collect();
        let mut y: Vec<f64> = (way.iter().zip(&dry))
            .map(|(p, d)| f.at(*p).max(*d))
            .collect();
        for _ in 0..200 {
            let old = y.clone();
            for k in 0..y.len() {
                let (a, b) = (old[k.saturating_sub(1)], old[(k + 1).min(last)]);
                y[k] = ((a + old[k] * 2.0 + b) / 4.0).max(dry[k]);
            }
        }
        let on = |(p, y): (&DVec2, &f64)| DVec3::new(p.x, *y, p.y);
        way.iter().zip(&y).map(on).collect()
    }

    /// The ground as a mesh in metres about its middle; a picture on it covers 10 of them.
    pub fn mesh(&self, shaped: &Shaped, colored: bool) -> Mesh {
        let f = &shaped.field;
        let [nx, nz] = f.n;
        let places: Vec<DVec2> = (0..f.h.len()).map(|i| f.place(i)).collect();
        let on = |(p, h): (&DVec2, &f64)| [p.x, *h, p.y];
        // From above, but on walls from their side, so that no picture is stretched much.
        let uvs = |corners: &[u32], wall: bool, [x, z]: [usize; 2]| -> Vec<[f32; 2]> {
            let at = |i: u32| DVec3::from_array(on((&places[i as usize], &f.h[i as usize])));
            let [a, b, c, d] = [0, 1, 2, 3].map(|k| at(corners[k]));
            // The way a wide piece looks decides between sides, so that they change seldom.
            let h = |x: usize, z: usize| at((z.min(nz - 1) * nx + x.min(nx - 1)) as u32);
            let long = h(x + 5, z) - h(x.saturating_sub(4), z);
            let deep = h(x, z + 5) - h(x, z.saturating_sub(4));
            let wide = deep.cross(long).abs();
            let own = (c - a).cross(d - b).normalize_or_zero().abs();
            let clear = own.x.max(own.z) > 1.7 * own.x.min(own.z);
            let side = if clear { own } else { wide };
            let from = |p: DVec3| match () {
                () if !wall || own.y > 0.68 => [p.x, p.z],
                () if side.x > side.z => [p.z, -p.y],
                () => [p.x, -p.y],
            };
            [a, b, c, d]
                .map(|p| from(p / 10.0).map(|v| v as f32))
                .to_vec()
        };
        let lies = self.lies(shaped);
        // The kind that most of a face is; where two meet the line is ragged.
        let tag = |corners: &[u32], x: usize, z: usize| {
            let share = |k: usize| corners.iter().map(|i| lies[*i as usize].1[k]).sum::<f64>();
            let most = (0..LIES.len()).max_by(|a, b| share(*a).total_cmp(&share(*b)))?;
            let toss = random([x as i64, 0, z as i64], self.seed + 5) - 0.5;
            let enough = if most == 0 { 2.9 } else { 2.0 };
            (share(most) > enough + 1.2 * toss).then(|| LIES[most].to_owned())
        };
        let mut faces = Vec::with_capacity((nx - 1) * (nz - 1));
        for z in 0..nz - 1 {
            for x in 0..nx - 1 {
                let i = (z * nx + x) as u32;
                let indices = vec![i, i + nx as u32, i + nx as u32 + 1, i + 1];
                let tag = tag(&indices, x, z);
                faces.push(Face {
                    uvs: uvs(&indices, tag.as_deref() == Some("rock"), [x, z]),
                    tag,
                    indices,
                });
            }
        }
        Mesh {
            positions: places.iter().zip(&f.h).map(on).collect(),
            faces,
            colors: if colored {
                lies.iter().map(|l| l.0).collect()
            } else {
                Vec::new()
            },
            smooth_deg: Some(180.0),
        }
    }

    /// What grows or lies on it: its colour, and how much of it is each of `LIES`.
    fn lies(&self, shaped: &Shaped) -> Vec<([f32; 3], [f64; 4])> {
        const PEBBLES: DVec3 = DVec3::new(0.2, 0.18, 0.145);
        let f = &shaped.field;
        const SAND: DVec3 = DVec3::new(0.56, 0.42, 0.25);
        const GRASS: DVec3 = DVec3::new(0.08, 0.115, 0.03);
        const DRY: DVec3 = DVec3::new(0.2, 0.18, 0.07);
        const WOOD: DVec3 = DVec3::new(0.04, 0.065, 0.02);
        const ROCK: DVec3 = DVec3::new(0.17, 0.155, 0.14);
        const DARK: DVec3 = DVec3::new(0.08, 0.075, 0.07);
        const SNOW: DVec3 = DVec3::new(0.85, 0.88, 0.93);
        const RED: DVec3 = DVec3::new(0.42, 0.16, 0.07);
        const PALE: DVec3 = DVec3::new(0.62, 0.40, 0.23);
        let long = self.size[0].max(self.size[1]);
        (0..f.h.len())
            .map(|i| {
                let (p, h) = (f.place(i), f.h[i]);
                let steep = f.slope(i).length();
                let part = h / self.height;
                let patch = layers(p / long * 9.0, self.seed + 80, 5);
                let fine = layers(p / long * 60.0, self.seed + 81, 3);
                let rock = ROCK.lerp(DARK, (0.5 + 0.8 * fine).clamp(0.0, 1.0));
                // One thing over the others.
                let mut share = [0.0; 4];
                let over = |share: &mut [f64; 4], k: usize, part: f64| {
                    share.iter_mut().for_each(|s| *s *= 1.0 - part);
                    if let Some(s) = share.get_mut(k) {
                        *s += part;
                    }
                };
                let c = match self.kind {
                    Kind::Dunes => SAND.lerp(PALE, (0.4 + 0.5 * patch).clamp(0.0, 1.0)),
                    Kind::Canyon => {
                        // Beds of stone, one over the other.
                        let bed = part * 26.0 + 0.7 * patch;
                        let one = random([bed.floor() as i64, 0, 3], self.seed);
                        let next = random([bed.floor() as i64 + 1, 0, 3], self.seed);
                        let t = one + (next - one) * step(0.75, 1.0, bed.fract());
                        let wall = RED.lerp(PALE, t);
                        let flat = SAND.lerp(DRY, (0.45 + 0.6 * patch).clamp(0.0, 1.0));
                        over(&mut share, 0, step(0.25, 0.6, steep));
                        flat.lerp(wall, step(0.25, 0.6, steep))
                    }
                    _ => {
                        let green = GRASS.lerp(DRY, step(0.1, 0.8, part + 0.5 * patch));
                        let green = green.lerp(WOOD, step(0.05, 0.35, patch) * 0.6);
                        let bare = match self.kind {
                            Kind::Hills => 0.9,
                            Kind::Island => 0.75,
                            _ => 0.5,
                        };
                        let bare = step(bare, bare + 0.3, steep + 0.25 * fine + 0.1 * part);
                        let high = step(0.55, 0.85, part + 0.15 * patch);
                        let high = match self.kind {
                            Kind::Hills => 0.0,
                            Kind::Island => high * 0.3,
                            _ => high,
                        };
                        over(&mut share, 0, bare.max(high * 0.8));
                        green.lerp(rock, bare.max(high * 0.8))
                    }
                };
                let c = match self.kind {
                    Kind::Island => {
                        let beach = 0.045 * self.height * (1.0 + 0.6 * patch);
                        let wet = step(0.012 * self.height, -0.005 * self.height, h);
                        let sand = SAND.lerp(SAND * 0.45, wet);
                        over(&mut share, 1, 1.0 - step(beach * 0.7, beach * 1.3, h));
                        sand.lerp(c, step(beach * 0.7, beach * 1.3, h))
                    }
                    _ => c,
                };
                let c = match self.snow {
                    Some(from) => {
                        let lies = step(-0.06, 0.06, (h - from) / self.height + 0.08 * patch);
                        // High up it lies on steeper ground too, but for walls.
                        let deep = step(0.0, 0.3, (h - from) / self.height);
                        let holds = 1.0 - step(0.75 + 0.75 * deep, 1.25 + deep, steep);
                        over(&mut share, 2, lies * holds);
                        c.lerp(SNOW, lies * holds)
                    }
                    None => c,
                };
                // Sand and pebbles by lakes and rivers, darker where they are wet.
                let shore = shaped.waters.iter().fold((0.0f64, 0.0f64), |s, w| {
                    let (d, level) = w.off(p);
                    let up = h - level;
                    let wide = w.strand() * (1.0 + 0.7 * patch);
                    if d > 3.0 * w.strand().max(f.cell) {
                        return s;
                    }
                    let bare = step(0.15 * wide, 0.04 * wide, up);
                    (s.0.max(bare), s.1.max(step(0.03 * wide, -0.01 * wide, up)))
                });
                let c = c.lerp(PEBBLES * (1.0 - 0.6 * shore.1), shore.0);
                over(&mut share, 3, shore.0);
                let c = (c * (1.0 + 0.25 * fine)).clamp(DVec3::ZERO, DVec3::ONE);
                (c.as_vec3().to_array(), share)
            })
            .collect()
    }
}

/// Tags of faces of a land. The rest has none: grass, or sand on dunes and in canyons.
pub const LIES: [&str; 4] = ["rock", "sand", "snow", "pebbles"];

/// Dunes as a wind towards +X piles them up: slow up, steep down.
fn dune(p: DVec2, seed: u64) -> f64 {
    let bend = layers(p * 3.0, seed, 3);
    let one = |across: f64, k: u64| {
        let v = p.x * across + 1.3 * layers(p * across * 0.28, seed + 7 * k, 2) + 0.6 * p.y;
        let high = (0.55 + 0.9 * layers(p * across * 0.35, seed + 31 * k, 2)).clamp(0.05, 1.0);
        let t = v.rem_euclid(1.0);
        let side = if t < 0.72 { t / 0.72 } else { (1.0 - t) / 0.28 };
        high * step(0.0, 1.0, side).powf(1.25)
    };
    one(5.0, 1) + 0.28 * one(13.0, 2) * (0.6 + bend).clamp(0.2, 1.0) + 0.5 * bend
}

/// High plains cut by gorges whose walls go down in steps.
fn canyon(p: DVec2, seed: u64) -> f64 {
    let bend = DVec2::new(layers(p * 2.2, seed, 4), layers(p * 2.2, seed + 9, 4));
    let q = p + bend * 0.22;
    let main = (q.x * 0.9 + 0.12 * (q.y * 7.0).sin()).abs();
    let side = layers(q * 2.6, seed + 20, 3).abs() * 0.55 + 0.03;
    let far = main.min(side) + 0.012 * layers(p * 24.0, seed + 30, 3);
    let up = ((far - 0.022) / 0.17).clamp(0.0, 1.0);
    // Hard beds stand as cliffs, soft ones as slopes.
    let beds = 5.0;
    let b = up.powf(0.8) * beds;
    let steps = (b.floor() + step(0.55, 0.9, b.fract()) * 0.8 + 0.2 * b.fract()) / beds;
    steps + 0.03 * layers(p * 7.0, seed + 50, 5) * up
}

/// Lets the ground rise by `rise` while rivers cut into it.
fn rivers(f: &mut Field, rise: &[f64], long: f64, soft: f64, times: usize) {
    const DT: f64 = 0.12;
    let count = f.h.len();
    let dx = f.cell / long;
    let mut order: Vec<u32> = Vec::with_capacity(count);
    let mut to = vec![u32::MAX; count];
    let mut full = vec![0.0f64; count];
    let mut area = vec![0.0f64; count];
    let mut far = vec![1.0f64; count];
    for _ in 0..times {
        // From the lowest places up: every place drains over one that came before it.
        order.clear();
        to.fill(u32::MAX);
        let mut seen = vec![0u8; count];
        // Heights are not below 0, so their bits are in order as they are.
        let mut heap: BinaryHeap<Reverse<(u64, u32)>> = BinaryHeap::with_capacity(count / 4);
        for i in 0..count {
            if rise[i] <= 0.0 {
                f.h[i] = 0.0;
                full[i] = 0.0;
                seen[i] = 1;
                heap.push(Reverse((0, i as u32)));
            }
        }
        if heap.is_empty() {
            let low = (0..count).min_by(|a, b| f.h[*a].total_cmp(&f.h[*b]));
            let low = low.unwrap_or(0);
            (full[low], seen[low]) = (f.h[low], 1);
            heap.push(Reverse((full[low].to_bits(), low as u32)));
        }
        while let Some(Reverse((_, i))) = heap.pop() {
            let i = i as usize;
            seen[i] = 2;
            order.push(i as u32);
            let mut best = (f64::MIN, u32::MAX, 1.0);
            for (n, d) in f.next_to(i) {
                match seen[n] {
                    2 => {
                        let down = (full[i] - full[n]) / d;
                        if down > best.0 {
                            best = (down, n as u32, d);
                        }
                    }
                    0 => {
                        seen[n] = 1;
                        full[n] = f.h[n].max(full[i] + 1e-9);
                        heap.push(Reverse((full[n].to_bits(), n as u32)));
                    }
                    _ => {}
                }
            }
            if rise[i] > 0.0 {
                (to[i], far[i]) = (best.1, best.2);
            }
        }
        area.fill(dx * dx);
        for i in order.iter().rev() {
            let i = *i as usize;
            if to[i] != u32::MAX {
                area[to[i] as usize] += area[i];
            }
        }
        for i in &order {
            let i = *i as usize;
            if to[i] == u32::MAX {
                continue;
            }
            let cut = DT * area[i].sqrt() / (dx * far[i]) * 1.6;
            let below = f.h[to[i] as usize];
            f.h[i] = ((f.h[i] + DT * rise[i] + cut * below) / (1.0 + cut)).max(0.0);
        }
        // Slopes creep, which rounds the ridges.
        let much = (soft * DT / (dx * dx)).min(40.0);
        let rounds = (much / 0.2).ceil().max(1.0);
        for _ in 0..rounds as usize {
            let old = f.h.clone();
            for i in 0..count {
                if rise[i] <= 0.0 {
                    continue;
                }
                let around = f.next_to(i).filter(|n| n.1 == 1.0);
                let by: f64 = around.map(|(n, _)| old[n] - old[i]).sum();
                f.h[i] = old[i] + much / rounds * by;
            }
        }
    }
}

/// Drops of rain that run down, take soil along where they are fast and leave it where they are
/// slow. `much` drops for each cell.
fn drops(f: &mut Field, much: f64, seed: u64) {
    let [nx, nz] = f.n;
    let count = (f.h.len() as f64 * much) as usize;
    let unit = f.cell;
    f.h.iter_mut().for_each(|h| *h /= unit);
    const WIDE: isize = 2;
    let brush: Vec<(isize, isize, f64)> = (-WIDE..=WIDE)
        .flat_map(|z| (-WIDE..=WIDE).map(move |x| (x, z)))
        .map(|(x, z)| {
            (
                x,
                z,
                (WIDE as f64 + 0.5 - (x as f64).hypot(z as f64)).max(0.0),
            )
        })
        .filter(|b| b.2 > 0.0)
        .collect();
    let all: f64 = brush.iter().map(|b| b.2).sum();
    for d in 0..count {
        let roll = |k: i64| random([d as i64, k, 77], seed);
        let mut p = DVec2::new(roll(0) * (nx - 1) as f64, roll(1) * (nz - 1) as f64);
        let (mut way, mut fast, mut water, mut soil) = (DVec2::ZERO, 1.0f64, 1.0f64, 0.0f64);
        for _ in 0..48 {
            let (x, z) = ((p.x as usize).min(nx - 2), (p.y as usize).min(nz - 2));
            let (u, v) = (p.x - x as f64, p.y - z as f64);
            let i = z * nx + x;
            let [a, b, c, e] = [f.h[i], f.h[i + 1], f.h[i + nx], f.h[i + nx + 1]];
            let down = DVec2::new(
                (b - a) * (1.0 - v) + (e - c) * v,
                (c - a) * (1.0 - u) + (e - b) * u,
            );
            let here = (a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + e * u) * v;
            way = way * 0.08 - down * 0.92;
            let Some(dir) = way.try_normalize() else {
                break;
            };
            way = dir;
            let next = p + dir;
            if next.x < 0.0
                || next.y < 0.0
                || next.x >= (nx - 1) as f64
                || next.y >= (nz - 1) as f64
            {
                break;
            }
            let (x2, z2) = (next.x as usize, next.y as usize);
            let (u2, v2) = (next.x - x2 as f64, next.y - z2 as f64);
            let j = z2 * nx + x2;
            let there = (f.h[j] * (1.0 - u2) + f.h[j + 1] * u2) * (1.0 - v2)
                + (f.h[j + nx] * (1.0 - u2) + f.h[j + nx + 1] * u2) * v2;
            let fall = there - here;
            let room = (-fall).max(0.01) * fast * water * 3.0;
            if soil > room || fall > 0.0 {
                let leave = if fall > 0.0 {
                    (fall * 0.5).min(soil).min(0.08)
                } else {
                    ((soil - room) * 0.3).min(0.08)
                };
                soil -= leave;
                f.h[i] += leave * (1.0 - u) * (1.0 - v);
                f.h[i + 1] += leave * u * (1.0 - v);
                f.h[i + nx] += leave * (1.0 - u) * v;
                f.h[i + nx + 1] += leave * u * v;
            } else {
                let take = ((room - soil) * 0.25).min(-fall);
                for (bx, bz, w) in &brush {
                    let (cx, cz) = (x as isize + bx, z as isize + bz);
                    if cx >= 0 && cz >= 0 && cx < nx as isize && cz < nz as isize {
                        f.h[cz as usize * nx + cx as usize] -= take * w / all;
                    }
                }
                soil += take;
            }
            fast = (fast * fast - fall * 4.0).max(0.0).sqrt().min(6.0);
            water *= 0.98;
            p = next;
        }
    }
    f.h.iter_mut().for_each(|h| *h *= unit);
}

/// What is steeper than loose ground stands comes down.
fn slides(f: &mut Field, steepest: f64, times: usize) {
    for _ in 0..times {
        let old = f.h.clone();
        for i in 0..old.len() {
            for (n, d) in f.next_to(i).collect::<Vec<_>>() {
                let over = old[i] - old[n] - steepest * d * f.cell;
                if over > 0.0 {
                    let moved = over * 0.12;
                    f.h[i] -= moved;
                    f.h[n] += moved;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 6] = [
        Kind::Mountains,
        Kind::Hills,
        Kind::Valley,
        Kind::Island,
        Kind::Dunes,
        Kind::Canyon,
    ];

    fn land(kind: Kind) -> Land {
        Land {
            kind,
            size: [300.0, 200.0],
            height: 60.0,
            seed: 4,
            detail: 96,
            wear: 1.0,
            closed: false,
            snow: None,
            levels: Vec::new(),
            lakes: Vec::new(),
            rivers: Vec::new(),
            roads: Vec::new(),
        }
    }

    #[test]
    fn every_kind_is_as_large_as_asked() {
        for kind in KINDS {
            for wear in [0.0, 0.5, 2.0] {
                let l = Land { wear, ..land(kind) };
                let shaped = l.shape();
                let f = &shaped.field;
                assert_eq!(f.n, [97, 65]);
                let top = f.h.iter().fold(f64::MIN, |a, b| a.max(*b));
                let low = f.h.iter().fold(f64::MAX, |a, b| a.min(*b));
                assert!((40.0..75.0).contains(&top), "{kind:?} {wear}: {top}");
                let sea = if kind == Kind::Island { -21.5 } else { -1e-9 };
                assert!(low >= sea && low < 1.0, "{kind:?} {wear}: {low}");
                let m = l.mesh(&shaped, true);
                assert_eq!(m.colors.len(), m.positions.len());
                assert!(m.faces[0].indices.len() == 4);
                assert_eq!(f.h, l.shape().field.h, "the same every time");
            }
        }
    }

    #[test]
    fn rivers_leave_no_holes() {
        // Nearly every place of worn mountains has a lower one beside it.
        let l = land(Kind::Mountains);
        let pits = |f: &Field| {
            let pit = |i: &usize| f.next_to(*i).all(|(n, _)| f.h[n] >= f.h[*i]);
            (0..f.h.len()).filter(|i| f.h[*i] > 3.0).filter(pit).count()
        };
        let raw = Land {
            wear: 0.0,
            ..l.clone()
        };
        let (worn, raw) = (pits(&l.shape().field), pits(&raw.shape().field));
        assert!(worn < 30, "{worn} {raw}");
    }

    #[test]
    fn building_ground_is_flat_and_roads_are_gentle() {
        let mut l = land(Kind::Hills);
        l.levels = vec![Level {
            at: DVec2::new(30.0, 20.0),
            radius: 25.0,
            height: Some(22.0),
        }];
        l.roads = vec![Road {
            path: vec![
                DVec2::new(-140.0, -60.0),
                DVec2::new(0.0, -70.0),
                DVec2::new(140.0, -30.0),
            ],
            width: 8.0,
        }];
        let Shaped { field: f, ways, .. } = l.shape();
        for (x, z) in [(30.0, 20.0), (45.0, 30.0), (12.0, 10.0)] {
            assert!((f.at(DVec2::new(x, z)) - 22.0).abs() < 1e-6);
        }
        let way = &ways[0];
        for w in way.windows(2) {
            let d = w[1] - w[0];
            assert!(d.y.abs() < 0.35 * d.x.hypot(d.z), "{w:?}");
            let side = DVec2::new(-d.z, d.x).normalize() * 3.0;
            let p = DVec2::new(w[0].x, w[0].z);
            assert!(
                (f.at(p + side) - f.at(p - side)).abs() < 0.3,
                "level across"
            );
            assert!(
                (f.at(p) - w[0].y).abs() < 0.25,
                "the ground is where the road is"
            );
        }
    }
    #[test]
    fn water_lies_between_its_shores_and_runs_down() {
        for kind in [Kind::Valley, Kind::Hills, Kind::Mountains] {
            let mut l = land(kind);
            let p = DVec2::new;
            l.lakes = vec![Lake {
                at: p(-20.0, 10.0),
                size: p(80.0, 60.0),
                depth: 5.0,
                level: None,
            }];
            l.rivers = vec![River {
                path: vec![p(100.0, -80.0), p(60.0, -20.0), p(-10.0, 5.0)],
                width: 9.0,
                depth: 1.5,
            }];
            l.roads = vec![Road {
                path: vec![p(90.0, 60.0), p(40.0, -90.0)],
                width: 6.0,
            }];
            let shaped = l.shape();
            let f = &shaped.field;
            let [Water::Lake { level, .. }, Water::River { way, .. }] = &shaped.waters[..] else {
                panic!("{kind:?}: {:?}", shaped.waters);
            };
            for w in way.windows(2) {
                assert!(w[1].y <= w[0].y + 1e-9, "{kind:?}: uphill at {w:?}");
            }
            let end = way.last().unwrap();
            assert!((end.y - level).abs() < 1e-9, "{kind:?}: {end} in {level}");
            let road = |q: DVec2| nearest(&shaped.ways[0], q).0 < 25.0;
            let (mut deepest, mut wet) = (0.0f64, 0);
            for i in 0..f.h.len() {
                let q = f.place(i);
                if road(q) {
                    continue;
                }
                let offs: Vec<(f64, f64)> = shaped.waters.iter().map(|w| w.off(q)).collect();
                if offs.iter().any(|o| o.0 < 0.0) {
                    let under = |o: &(f64, f64)| o.0 >= 0.0 || f.h[i] < o.1;
                    assert!(offs.iter().all(under), "{kind:?}: dry at {q}");
                    deepest = deepest.max(level - f.h[i]);
                    wet += 1;
                } else if let Some(o) = offs.iter().find(|o| o.0 < 4.0) {
                    assert!(f.h[i] > o.1, "{kind:?}: spills at {q}: {} {o:?}", f.h[i]);
                }
            }
            assert!((4.0..7.0).contains(&deepest), "{kind:?}: {deepest}");
            // About the ellipse of 80 by 60 m, and the river.
            assert!((300..900).contains(&wet), "{kind:?}: {wet}");
            for m in &shaped.ways[0] {
                let over = way.iter().any(|w| p(w.x - m.x, w.z - m.z).length() < 3.0);
                let y = nearest(way, p(m.x, m.z)).1;
                assert!(!over || m.y > y + 0.5, "{kind:?}: the road is under water");
            }
            let top = surface(f, &shaped.waters);
            assert_eq!(top.colors.len(), top.positions.len());
            for q in &top.positions {
                assert!(q[1] >= level - 1e-9, "{q:?}");
            }
            // Its picture goes on the way the river runs.
            let last = top.faces.last().unwrap();
            assert!(last.uvs[3][1] > last.uvs[0][1], "{:?}", last.uvs);
        }
    }
}

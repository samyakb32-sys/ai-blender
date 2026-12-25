//! What waves do where the water gets shallow: they turn towards the land, slow down, steepen,
//! break, and run up the beach. Every wave is followed by the time it still has to the land.

use crate::noise::{layered, random};
use crate::par;
use glam::{DVec2, DVec3};
use std::f64::consts::TAU;

const G: f64 = 9.81;
/// Points on each side of the grid the ground is looked up on.
const SIDE: usize = 360;
/// Depth where nothing is below.
const DEEP: f32 = 1e4;

/// How deep the water is around a place, and how far the land.
pub struct Shore {
    corner: DVec2,
    cell: f64,
    deep: Vec<f32>,
    /// Metres to the water's edge; below 0 on land.
    off: Vec<f32>,
    /// How fast it gets deeper near the edge.
    slope: f64,
}

/// Squares of distances to the nearest 0 of a row (Felzenszwalb and Huttenlocher's lower
/// envelope of parabolas).
fn nearest(row: &[f64], out: &mut [f64]) {
    let n = row.len();
    let (mut at, mut from) = (vec![0usize; n], vec![0.0; n + 1]);
    let mut k = 0;
    from[0] = f64::MIN;
    from[1] = f64::MAX;
    let bowl = |q: usize| row[q] + (q * q) as f64;
    for q in 1..n {
        let mut s;
        loop {
            let v = at[k];
            s = (bowl(q) - bowl(v)) / (2 * (q - v)) as f64;
            if s > from[k] || k == 0 {
                break;
            }
            k -= 1;
        }
        if s > from[k] {
            k += 1;
        }
        at[k] = q;
        from[k] = if k == 0 { f64::MIN } else { s };
        from[k + 1] = f64::MAX;
    }
    k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        while from[k + 1] < q as f64 {
            k += 1;
        }
        *o = (q as f64 - at[k] as f64).powi(2) + row[at[k]];
    }
}

/// Cells to the nearest one that is chosen.
fn distances(n: usize, chosen: impl Fn(usize) -> bool) -> Vec<f64> {
    const FAR: f64 = 1e9;
    let mut d: Vec<f64> = (0..n * n)
        .map(|i| if chosen(i) { 0.0 } else { FAR })
        .collect();
    let mut out = vec![0.0; n];
    for row in d.chunks_mut(n) {
        nearest(row, &mut out);
        row.copy_from_slice(&out);
    }
    for x in 0..n {
        let column: Vec<f64> = (0..n).map(|y| d[y * n + x]).collect();
        nearest(&column, &mut out);
        for (y, v) in out.iter().enumerate() {
            d[y * n + x] = v.sqrt();
        }
    }
    d
}

/// Where there is no ground the sea floor goes on from where it ends, deeper and deeper.
fn beyond(deep: &mut [f32], n: usize, cell: f64) {
    let mut from: Vec<usize> = (0..n * n)
        .map(|i| if deep[i] < DEEP { i } else { usize::MAX })
        .collect();
    let mut next: Vec<usize> = (0..n * n).filter(|i| from[*i] != usize::MAX).collect();
    while !next.is_empty() {
        let mut then = Vec::new();
        for i in next {
            let (x, y) = (i % n, i / n);
            let mut reach = |x: usize, y: usize| {
                let k = y.wrapping_mul(n).wrapping_add(x);
                if x < n && y < n && from[k] == usize::MAX {
                    from[k] = from[i];
                    then.push(k);
                }
            };
            reach(x + 1, y);
            reach(x.wrapping_sub(1), y);
            reach(x, y + 1);
            reach(x, y.wrapping_sub(1));
        }
        next = then;
    }
    for i in 0..n * n {
        let k = from[i];
        if k != usize::MAX && k != i {
            let far = ((i % n) as f64 - (k % n) as f64).hypot((i / n) as f64 - (k / n) as f64);
            deep[i] = (f64::from(deep[k].max(0.4)) + 0.1 * far * cell) as f32;
        }
    }
}

impl Shore {
    /// `ground` gives its height. `None` if no land comes out of the water there.
    pub fn new(
        center: DVec3,
        half: f64,
        ground: impl Fn(DVec2) -> Option<f64> + Sync,
    ) -> Option<Shore> {
        let n = SIDE;
        let corner = DVec2::new(center.x - half, center.z - half);
        let cell = 2.0 * half / (n - 1) as f64;
        let rows: Vec<Vec<f32>> = par::map(n, |y| {
            (0..n)
                .map(|x| {
                    let p = corner + DVec2::new(x as f64, y as f64) * cell;
                    ground(p).map_or(DEEP, |h| (center.y - h) as f32)
                })
                .collect()
        });
        let mut deep = rows.concat();
        beyond(&mut deep, n, cell);
        if !deep.iter().any(|d| *d < 0.0) || !deep.iter().any(|d| *d > 0.0) {
            return None;
        }
        let (land, sea) = (
            distances(n, |i| deep[i] <= 0.0),
            distances(n, |i| deep[i] > 0.0),
        );
        // The edge lies between two cells: half a cell from each.
        let mut off: Vec<f32> = (land.iter().zip(&sea))
            .map(|(l, s)| ((if *l > 0.0 { l - 0.5 } else { 0.5 - s }) * cell) as f32)
            .collect();
        // Steps of the grid must not show in the crests.
        for _ in 0..2 {
            let was = off.clone();
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let around: f32 = [-1i64, 0, 1]
                        .iter()
                        .flat_map(|b| [-1i64, 0, 1].map(|a| b * n as i64 + a))
                        .map(|by| was[((y * n + x) as i64 + by) as usize])
                        .sum();
                    off[y * n + x] = around / 9.0;
                }
            }
        }
        let mut slopes: Vec<f32> = (off.iter().zip(&deep))
            .filter(|(o, d)| (2.0..20.0).contains(*o) && **d > 0.0 && **d < DEEP)
            .map(|(o, d)| d / o)
            .collect();
        let slope = if slopes.is_empty() {
            0.1
        } else {
            let half = slopes.len() / 2;
            f64::from(*slopes.select_nth_unstable_by(half, f32::total_cmp).1)
        };
        Some(Shore {
            corner,
            cell,
            deep,
            off,
            slope: slope.clamp(0.015, 0.6),
        })
    }

    fn look(&self, of: &[f32], p: DVec2) -> Option<f64> {
        let q = (p - self.corner) / self.cell;
        let last = (SIDE - 1) as f64;
        if !(q.x >= 0.0 && q.y >= 0.0 && q.x < last && q.y < last) {
            return None;
        }
        let (x, y) = (q.x as usize, q.y as usize);
        let (u, v) = (q.x - x as f64, q.y - y as f64);
        let get = |x: usize, y: usize| f64::from(of[y * SIDE + x]);
        let low = get(x, y) * (1.0 - u) + get(x + 1, y) * u;
        let high = get(x, y + 1) * (1.0 - u) + get(x + 1, y + 1) * u;
        Some(low * (1.0 - v) + high * v)
    }

    /// How deep it is there.
    pub fn depth(&self, p: DVec2) -> f64 {
        self.look(&self.deep, p).unwrap_or(f64::from(DEEP))
    }
}

fn step(a: f64, b: f64, v: f64) -> f64 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The waves that break on a shore.
pub struct Surf {
    pub shore: Shore,
    /// Height of the waves that come in, their seconds, and after how many they repeat.
    high: f64,
    every: f64,
    round: Option<i64>,
    /// Where the waves of the open sea run to.
    way: DVec2,
    /// Metres that water runs up above the calm level.
    run: f64,
    seed: u64,
}

/// What stays the same at a place.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spot {
    pub depth: f64,
    /// Share of breaking waves in the motion there.
    share: f64,
    /// Waves until the land, and which way it is.
    waves: f64,
    to: DVec2,
    /// Height that comes in there, and depth with what runs up.
    comes: f64,
    room: f64,
    at: DVec2,
}

/// What breaking waves do at a place and a time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Breaking {
    pub by: DVec3,
    /// How white it is: 0 to 1.
    pub white: f64,
}

impl Surf {
    pub fn new(
        shore: Shore,
        high: f64,
        every: f64,
        repeats: Option<f64>,
        heading_deg: f64,
        seed: u64,
    ) -> Surf {
        let round = repeats.map(|t| (t / every).round().max(1.0));
        let every = match (repeats, round) {
            (Some(t), Some(n)) => t / n,
            _ => every,
        };
        let long = G * every * every / TAU;
        // Hunt's rule for waves on a slope.
        let run = (shore.slope * (high * long).sqrt()).clamp(0.12 * high, 0.45 * high);
        let turn = heading_deg.to_radians();
        Surf {
            shore,
            high,
            every,
            round: round.map(|n| n as i64),
            way: DVec2::new(turn.sin(), turn.cos()),
            run: run.max(0.03),
            seed,
        }
    }

    /// Depth from which waves of the open sea of this length go on as they are.
    fn needs(&self, length: f64) -> f64 {
        (0.3 * length + 0.05).min(2.2 * self.high + 0.3)
    }

    /// How much of a wave of the open sea is left there.
    pub fn left(&self, spot: &Spot, length: f64) -> f64 {
        step(0.0, 1.0, spot.depth / self.needs(length))
    }

    /// Seconds that a wave takes from there to the edge.
    fn until(&self, off: f64) -> f64 {
        let (b, h) = (self.shore.slope, self.run.max(0.1));
        let slow = (G * h).sqrt();
        if off < 0.0 {
            return off / (0.8 * slow);
        }
        let fast = (0.7 * G * self.every / TAU).max(slow * 1.01);
        let turn = (fast * fast / G - h) / b;
        let near = |s: f64| 2.0 / (G * b) * ((G * (b * s + h)).sqrt() - slow);
        near(off.min(turn)) + (off - turn).max(0.0) / fast
    }

    pub fn spot(&self, p: DVec2) -> Spot {
        let s = &self.shore;
        let Some(off) = s.look(&s.off, p) else {
            return Spot {
                depth: f64::from(DEEP),
                ..Spot::default()
            };
        };
        let depth = s.depth(p);
        let e = s.cell;
        let look = |q: DVec2| s.look(&s.off, q).unwrap_or(off);
        let to = -DVec2::new(
            look(p + DVec2::X * e) - look(p - DVec2::X * e),
            look(p + DVec2::Y * e) - look(p - DVec2::Y * e),
        )
        .normalize_or_zero();
        // Little arrives behind an island.
        let faces = step(-0.6, 0.6, to.dot(self.way));
        let comes = self.high * (0.25 + 0.75 * faces);
        let bend = layered(DVec3::new(p.x, 0.0, p.y) / 45.0, self.seed, 2, false, None);
        let dry = (1.0 + off.min(0.0) * s.slope / (1.6 * self.run)).max(0.0);
        Spot {
            depth,
            share: 1.0 - step(0.0, 1.0, depth / self.needs(1e9)),
            waves: self.until(off) / self.every + 0.35 * bend,
            to,
            comes,
            room: depth.max(0.0) + self.run * dry,
            at: p,
        }
    }

    /// Height of one wave there, as a share.
    fn one(&self, n: i64, at: DVec2) -> f64 {
        let n = self.round.map_or(n, |r| n.rem_euclid(r));
        let own = 0.7 + 0.4 * random([n, 3, 7], self.seed ^ 0x5bf);
        let q = DVec3::new(at.x / 26.0, n as f64 * 7.3, at.y / 26.0);
        (own + 0.4 * layered(q, self.seed ^ 0x77, 2, false, None)).clamp(0.25, 1.15)
    }

    pub fn at(&self, s: &Spot, t: f64) -> Breaking {
        if s.share <= 0.0 {
            return Breaking::default();
        }
        let when = t / self.every + s.waves;
        let (n, part) = (when.floor(), when.rem_euclid(1.0));
        let one = self.one(n as i64, s.at);
        // How far it is broken: a steep front with a slope of foam behind it.
        let comes = s.comes * s.share.sqrt();
        let broken = step(0.5, 0.95, comes * one / s.room.max(1e-3));
        // On the sand it ends in a thin tongue.
        let sand = 1.0 - step(0.0, 1.6 * self.run, s.depth);
        let rise = 0.3 - 0.23 * broken * (1.0 - sand);
        let shape = if part < 0.5 {
            step(0.5 - rise, 0.5, part)
        } else {
            let x = (part - 0.5) / 0.5;
            let fall = (1.0 - x) * (1.0 - x);
            fall * (1.0 + 2.0 * x) * (1.0 - broken) + fall * broken
        };
        let most = 0.72 * s.room;
        let of = |h: f64| h / (1.0 + (h / most.max(1e-6)).powi(4)).powf(0.25);
        let high = of(comes * one);
        let mean = of(comes * 0.9) * (0.4 - 0.15 * broken);
        let up = high * shape - mean;
        let lean = 0.5 * high * shape * (0.4 + 0.6 * broken);
        // Foam comes with the front and stays behind as it goes on.
        let since = (part - 0.5) * self.every;
        let front = step(-0.35, 0.0, since / (rise * self.every)).max(0.8 * sand * shape);
        let lasts = 0.4 * self.every;
        let (now, before) = if since >= 0.0 {
            (one * (-since / lasts).exp(), 0.0)
        } else {
            let last = self.one(n as i64 - 1, s.at) * (-(since + self.every) / lasts).exp();
            (one * front, last)
        };
        Breaking {
            by: DVec3::new(s.to.x * lean, up, s.to.y * lean),
            white: (1.7 * broken * now.max(before)).min(1.0) * step(0.0, 0.3, comes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A beach along x = 0 that rises to the right, one in twenty.
    fn beach() -> Surf {
        let shore = Shore::new(DVec3::ZERO, 60.0, |p| Some(p.x / 20.0)).unwrap();
        Surf::new(shore, 1.0, 6.0, None, 90.0, 1)
    }

    #[test]
    fn the_shore_is_where_the_ground_comes_out() {
        let s = beach();
        for x in [-40.0, -10.0, 10.0] {
            let p = DVec2::new(x, 3.0);
            let off = s.shore.look(&s.shore.off, p).unwrap();
            assert!((off + x).abs() < 0.4, "{off} at {x}");
            assert!((s.shore.depth(p) + x / 20.0).abs() < 1e-3);
        }
        assert!((s.shore.slope - 0.05).abs() < 0.01, "{}", s.shore.slope);
        assert!(Shore::new(DVec3::ZERO, 60.0, |_| Some(-3.0)).is_none());
    }

    #[test]
    fn waves_come_in_break_and_run_up() {
        let s = beach();
        let to = s.spot(DVec2::new(-20.0, 0.0)).to;
        assert!(to.x > 0.99, "towards the land: {to}");
        // The crest at two places, one nearer to the land than the other, comes there later.
        let top = |x: f64, from: f64| {
            let spot = s.spot(DVec2::new(x, 0.0));
            let times = (0..600).map(|i| from + f64::from(i) * 0.01);
            times
                .map(|t| (s.at(&spot, t).by.y, t))
                .fold((f64::MIN, 0.0), |a, b| if b.0 > a.0 { b } else { a })
        };
        let (_, first) = top(-24.0, 0.0);
        let (high, then) = top(-18.0, first);
        let speed = 6.0 / (then - first);
        assert!((1.5..5.0).contains(&speed), "{speed}");
        assert!((0.2..1.0).contains(&high), "{high}");
        // White where it breaks, not outside.
        let white = |x: f64| {
            let spot = s.spot(DVec2::new(x, 0.0));
            (0..60)
                .map(|i| s.at(&spot, f64::from(i) * 0.1).white)
                .fold(0.0, f64::max)
        };
        assert!(white(-8.0) > 0.7, "{}", white(-8.0));
        assert!(white(-50.0) < 0.05, "{}", white(-50.0));
        // The edge goes up and down the sand.
        let wet = |x: f64, t: f64| s.at(&s.spot(DVec2::new(x, 0.0)), t).by.y > x / 20.0;
        let edge = |t: f64| (-80..80).rev().find(|i| wet(f64::from(*i) * 0.1, t));
        let edges: Vec<i32> = (0..60).filter_map(|i| edge(f64::from(i) * 0.1)).collect();
        let (low, high) = (edges.iter().min().unwrap(), edges.iter().max().unwrap());
        assert!(high - low > 20 && *high > 5, "{low} {high}");
    }

    #[test]
    fn it_starts_again() {
        let shore = Shore::new(DVec3::ZERO, 60.0, |p| Some(p.x / 20.0)).unwrap();
        let s = Surf::new(shore, 1.0, 6.0, Some(20.0), 90.0, 1);
        for x in [-30.0, -9.0, -1.0] {
            let spot = s.spot(DVec2::new(x, 2.0));
            let (a, b) = (s.at(&spot, 1.3), s.at(&spot, 21.3));
            assert!((a.by - b.by).length() < 1e-6, "{a:?} {b:?}");
        }
    }
}

//! Waves that wind makes on open water: many long and short ones that run over each other, each
//! at the speed of its length (Pierson and Moskowitz's spectrum of a sea the wind has blown over
//! for long; Gerstner's motion of its surface).

use crate::noise::random;
use crate::{par, Face, Mesh};
use glam::DVec3;
use std::f64::consts::{PI, TAU};

const G: f64 = 9.81;
/// Steps of the spectrum, and directions in each.
const BANDS: usize = 44;
const WAYS: usize = 3;

/// What makes the waves.
#[derive(Debug, Clone)]
pub struct Weather {
    /// Metres per second, 10 m up.
    pub wind: f64,
    /// Where the waves run to: 0 is +Z, 90 is +X.
    pub heading_deg: f64,
    /// Metres from trough to crest of the higher waves; what the wind makes if not given.
    pub height: Option<f64>,
    /// How sharp crests are, 0 to 1.
    pub choppy: f64,
    pub seed: u64,
    /// Shortest wave.
    pub finest: f64,
    /// Everything comes back after so many seconds.
    pub period: Option<f64>,
}

/// Height of the higher waves (the mean of the highest third) that a wind makes in the end.
pub fn height_of(wind: f64) -> f64 {
    0.21 * wind * wind / G
}

/// Length of the waves with the most in them.
pub fn length_of(wind: f64) -> f64 {
    TAU * wind * wind / (0.877 * 0.877 * G)
}

#[derive(Debug, Clone, Copy)]
struct Wave {
    /// Radians per metre along x and z.
    k: [f64; 2],
    /// Radians per second.
    speed: f64,
    high: f64,
    phase: f64,
    length: f64,
}

impl Wave {
    /// How much of it a net with cells of this size can show.
    fn share(&self, cell: f64) -> f64 {
        let t = (self.length / cell.max(1e-9) - 3.0) / 3.0;
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
    fn way(&self) -> [f64; 2] {
        let long = self.k[0].hypot(self.k[1]);
        [self.k[0] / long, self.k[1] / long]
    }
}

pub struct Sea {
    waves: Vec<Wave>,
    choppy: f64,
}

impl Sea {
    pub fn new(w: &Weather) -> Sea {
        let peak = 0.877 * G / w.wind;
        let low = 0.62 * peak;
        // At least a little of the short ones, whatever the wind.
        let high = (TAU * G / w.finest).sqrt().max(peak * 3.0);
        let step = (high / low).ln() / BANDS as f64;
        let heading = w.heading_deg.to_radians();
        let mut waves = Vec::with_capacity(BANDS * WAYS);
        for b in 0..BANDS {
            for n in 0..WAYS {
                let roll = |what: i64| random([b as i64, n as i64, what], w.seed ^ 0x5ea);
                let at = low * (step * (b as f64 + (n as f64 + roll(0)) / WAYS as f64)).exp();
                let speed = match w.period {
                    Some(t) => (at * t / TAU).round().max(1.0) * TAU / t,
                    None => at,
                };
                let there = 0.0081 * G * G / at.powi(5) * (-1.25 * (peak / at).powi(4)).exp();
                let wide = at * step / WAYS as f64;
                // Long waves run with the wind, short ones also across it.
                let apart = 0.38 + 0.5 * (1.0 - (peak / at).min(1.0));
                let side = (n as f64 + roll(1)) / WAYS as f64 * 2.0 - 1.0;
                let turn = heading + apart * 1.5 * side * (0.6 + 0.4 * side.abs());
                let k = speed * speed / G;
                waves.push(Wave {
                    k: [k * turn.sin(), k * turn.cos()],
                    speed,
                    high: (2.0 * there * wide).sqrt(),
                    phase: TAU * roll(2),
                    length: TAU / k,
                });
            }
        }
        if let Some(h) = w.height {
            let by = h / height(&waves).max(1e-12);
            waves.iter_mut().for_each(|w| w.high *= by);
        }
        Sea {
            waves,
            choppy: w.choppy,
        }
    }

    /// Height of the higher waves, trough to crest.
    pub fn height(&self) -> f64 {
        height(&self.waves)
    }

    /// How far water that lies at `x`, `z` in a calm is from there after `t` seconds. Waves that
    /// cells of this size cannot show are left out.
    pub fn moved(&self, x: f64, z: f64, t: f64, cell: f64) -> DVec3 {
        let mut by = DVec3::ZERO;
        for w in &self.waves {
            let high = w.high * w.share(cell);
            if high == 0.0 {
                continue;
            }
            let (s, c) = (w.k[0] * x + w.k[1] * z - w.speed * t + w.phase).sin_cos();
            let way = w.way();
            by.y += high * c;
            by.x -= high * self.choppy * way[0] * s;
            by.z -= high * self.choppy * way[1] * s;
        }
        by
    }
}

fn height(waves: &[Wave]) -> f64 {
    4.0 * waves
        .iter()
        .map(|w| w.high * w.high / 2.0)
        .sum::<f64>()
        .sqrt()
}

/// Rings around a point whose cells grow with the distance, as things look smaller there.
#[derive(Debug, Clone)]
pub struct Rings {
    pub center: DVec3,
    /// Points on each ring.
    pub around: usize,
    /// Distances of the rings.
    pub far: Vec<f64>,
    grow: f64,
}

impl Rings {
    pub fn new(center: DVec3, around: usize, reach: f64) -> Rings {
        let grow = 1.0 + TAU / around as f64;
        let first = (reach * 0.1).min(0.4);
        let count = ((reach / first).ln() / grow.ln()).ceil() as usize;
        let mut far: Vec<f64> = (0..count).map(|i| first * grow.powi(i as i32)).collect();
        far.push(reach);
        Rings {
            center,
            around,
            far,
            grow,
        }
    }

    /// The middle, then ring after ring.
    pub fn count(&self) -> usize {
        1 + self.far.len() * self.around
    }

    fn cell(&self, ring: usize) -> f64 {
        self.far[ring] * (self.grow - 1.0)
    }

    fn at(&self, ring: usize, k: usize) -> [f64; 2] {
        let (s, c) = (TAU * k as f64 / self.around as f64).sin_cos();
        [
            self.center.x + self.far[ring] * s,
            self.center.z + self.far[ring] * c,
        ]
    }

    /// Calm water. A picture on it covers 10 metres.
    pub fn mesh(&self) -> Mesh {
        let n = self.around;
        let mut positions = Vec::with_capacity(self.count());
        positions.push(self.center.to_array());
        for ring in 0..self.far.len() {
            positions.extend((0..n).map(|k| {
                let [x, z] = self.at(ring, k);
                [x, self.center.y, z]
            }));
        }
        let mut faces = Vec::with_capacity(self.count());
        let mut add = |indices: Vec<u32>| {
            let uv = |i: &u32| {
                let p = positions[*i as usize];
                [
                    ((p[0] - self.center.x) / 10.0) as f32,
                    ((p[2] - self.center.z) / 10.0) as f32,
                ]
            };
            let uvs = indices.iter().map(uv).collect();
            faces.push(Face {
                indices,
                uvs,
                tag: None,
            });
        };
        let on = |ring: usize, k: usize| (1 + ring * n + k % n) as u32;
        for k in 0..n {
            add(vec![0, on(0, k), on(0, k + 1)]);
        }
        for r in 1..self.far.len() {
            for k in 0..n {
                add(vec![on(r - 1, k), on(r, k), on(r, k + 1), on(r - 1, k + 1)]);
            }
        }
        Mesh {
            positions,
            faces,
            smooth_deg: Some(180.0),
            ..Default::default()
        }
    }

    /// Where a point of a frame is, between those of the net: `ring` and `k` in parts of a cell.
    fn between(&self, frame: &[[f32; 3]], ring: f64, k: f64) -> DVec3 {
        let ring = ring.clamp(0.0, (self.far.len() - 1) as f64);
        let k = k.rem_euclid(self.around as f64);
        let (r, a) = ((ring as usize).min(self.far.len() - 2), k as usize);
        let (u, v) = (ring - r as f64, k - a as f64);
        let get = |r: usize, a: usize| {
            glam::Vec3::from_array(frame[1 + r * self.around + a % self.around]).as_dvec3()
        };
        let near = get(r, a).lerp(get(r, a + 1), v);
        near.lerp(get(r + 1, a).lerp(get(r + 1, a + 1), v), u)
    }
}

/// The net at each of some times.
#[derive(Debug, Clone, Default)]
pub struct Film {
    pub points: Vec<Vec<[f32; 3]>>,
    /// How much room each point of the surface has left, 1 in a calm; below 0 it folds over.
    room: Vec<Vec<f32>>,
}

/// `room` as well, for foam.
pub fn film(sea: &Sea, net: &Rings, times: &[f64], room: bool) -> Film {
    let n = net.around;
    let chop = sea.choppy;
    type Ring = Vec<(Vec<[f32; 3]>, Vec<f32>)>;
    let rings: Vec<Ring> = par::map(net.far.len(), |r| {
        let places: Vec<[f64; 2]> = (0..n).map(|k| net.at(r, k)).collect();
        let cell = net.cell(r);
        // Every wave at the start; turned on from there for each time.
        let waves: Vec<(&Wave, f32, Vec<[f32; 2]>)> = sea
            .waves
            .iter()
            .map(|w| (w, w.high * w.share(cell)))
            .filter(|w| w.1 > 0.0)
            .map(|(w, high)| {
                let turn = |p: &[f64; 2]| {
                    let (s, c) = (w.k[0] * p[0] + w.k[1] * p[1] + w.phase).sin_cos();
                    [s as f32, c as f32]
                };
                (w, high as f32, places.iter().map(turn).collect())
            })
            .collect();
        times
            .iter()
            .map(|t| {
                let mut by = vec![[0.0f32; 3]; n];
                let mut squeeze = vec![[0.0f32; 3]; if room { n } else { 0 }];
                for (w, high, at) in &waves {
                    let (s, c) = (w.speed * t).sin_cos();
                    let (s, c) = (s as f32, c as f32);
                    let way = w.way().map(|v| v as f32);
                    let side = way.map(|v| v * high * chop as f32);
                    for (b, a) in by.iter_mut().zip(at) {
                        let sin = a[0] * c - a[1] * s;
                        b[0] -= side[0] * sin;
                        b[1] += high * (a[1] * c + a[0] * s);
                        b[2] -= side[1] * sin;
                    }
                    let k = w.k.map(|v| v as f32);
                    let [xx, xz, zz] = [side[0] * k[0], side[0] * k[1], side[1] * k[1]];
                    for (b, a) in squeeze.iter_mut().zip(at) {
                        let cos = a[1] * c + a[0] * s;
                        b[0] += xx * cos;
                        b[1] += xz * cos;
                        b[2] += zz * cos;
                    }
                }
                let on = |(b, p): (&[f32; 3], &[f64; 2])| {
                    [
                        (p[0] + f64::from(b[0])) as f32,
                        (net.center.y + f64::from(b[1])) as f32,
                        (p[1] + f64::from(b[2])) as f32,
                    ]
                };
                let points = by.iter().zip(&places).map(on).collect();
                let left = |s: &[f32; 3]| (1.0 - s[0]) * (1.0 - s[2]) - s[1] * s[1];
                (points, squeeze.iter().map(left).collect())
            })
            .collect()
    });
    let mut out = Film::default();
    for (f, t) in times.iter().enumerate() {
        let c = net.center;
        let middle = c + sea.moved(c.x, c.z, *t, net.cell(0));
        let mut points = Vec::with_capacity(net.count());
        points.push(middle.as_vec3().to_array());
        points.extend(rings.iter().flat_map(|r| &r[f].0));
        out.points.push(points);
        out.room
            .push(rings.iter().flat_map(|r| &r[f].1).copied().collect());
    }
    out
}

/// White caps: flat patches that lie on the water where it broke, go with it and wear off.
pub struct Caps {
    /// Four corners for each patch at every frame; those that are not there are points.
    pub points: Vec<Vec<[f32; 3]>>,
}

/// Seconds that the longest lasting patch is there.
pub const LONGEST: f64 = 2.7;

/// Patches that start as one.
const CLUSTER: i64 = 14;

struct Patch {
    ring: f64,
    k: f64,
    born: usize,
    lasts: f64,
    corners: [[f64; 2]; 4],
}

impl Caps {
    /// `much` is 1 for as much as such a wind makes. `lead` frames are only for what is there at
    /// the start; `most` patches at once.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        film: &Film,
        net: &Rings,
        wind: f64,
        much: f64,
        per_second: f64,
        lead: usize,
        period: Option<usize>,
        most: usize,
        seed: u64,
    ) -> Caps {
        // Monahan and O'Muircheartaigh: the share of the sea that is white at a wind.
        let share = (3.84e-6 * wind.powf(3.41) * much).min(0.25);
        // Rings where a patch is worth it: neither under the feet nor at the horizon.
        let (near, last) = (2.0, 260.0f64.min(net.far[net.far.len() - 1] * 0.8));
        let ring = |r: f64| ((r / net.far[0]).ln() / net.grow.ln()).max(0.0) as usize;
        let rings = ring(near)..ring(last).clamp(ring(near) + 1, net.far.len() - 1);
        let n = net.around;
        // What counts as breaking: the tightest of all places at all times.
        let mut all: Vec<f32> = film
            .room
            .iter()
            .step_by((film.room.len() / 8).max(1))
            .flat_map(|f| &f[rings.start * n..rings.end * n])
            .copied()
            .collect();
        let rank = ((all.len() as f64 * share) as usize).min(all.len().saturating_sub(1));
        let limit = if all.is_empty() {
            f32::MIN
        } else {
            *all.select_nth_unstable_by(rank, f32::total_cmp).1
        };
        let mut slots: Vec<Option<Patch>> = Vec::new();
        let mut points = Vec::new();
        for (f, (frame, room)) in film.points.iter().zip(&film.room).enumerate() {
            let mut free = 0;
            for s in &mut slots {
                if s.as_ref()
                    .is_some_and(|p| (f - p.born) as f64 >= p.lasts * per_second)
                {
                    *s = None;
                }
            }
            let when = period.map_or(f, |p| f % p) as i64;
            for r in rings.clone() {
                for a in 0..n {
                    if room[r * n + a] > limit {
                        continue;
                    }
                    let id = (r * n + a) as i64;
                    // So many a second in every cell that breaks, large and small.
                    for one in 0..CLUSTER {
                        let roll =
                            |what: i64| random([id * CLUSTER + one, when, what], seed ^ 0xf0a3);
                        if roll(0) * per_second > 9.0 {
                            continue;
                        }
                        let size = 0.05 + 0.36 * roll(1).powi(3);
                        let turn = TAU * roll(2);
                        let corner = |c: i64| {
                            let a = turn + (c as f64 + 0.7 * roll(3 + c)) * PI / 2.0;
                            let long = size * (0.4 + 0.6 * roll(7 + c));
                            [long * a.cos(), long * a.sin()]
                        };
                        let patch = Patch {
                            ring: r as f64 + 1.6 * roll(11) - 0.3,
                            k: a as f64 + 1.6 * roll(12) - 0.3,
                            born: f,
                            lasts: 0.5 + (LONGEST - 0.5) * roll(13) * roll(14),
                            corners: [0, 1, 2, 3].map(corner),
                        };
                        while free < slots.len() && slots[free].is_some() {
                            free += 1;
                        }
                        if free < slots.len() {
                            slots[free] = Some(patch);
                        } else if slots.len() < most {
                            slots.push(Some(patch));
                        }
                    }
                }
            }
            if f < lead {
                continue;
            }
            let nowhere = net.center.as_vec3() - glam::Vec3::Y * 5.0;
            let mut shown = Vec::with_capacity(slots.len() * 4);
            for s in &slots {
                let Some(p) = s else {
                    shown.extend([nowhere.to_array(); 4]);
                    continue;
                };
                let age = (f - p.born) as f64 / per_second;
                let whole = (age / 0.15).min(1.0) * ((p.lasts - age) / p.lasts).max(0.0).sqrt();
                let lift = 0.02 * net.cell(p.ring as usize).min(1.0);
                shown.extend(p.corners.iter().map(|c| {
                    let on = net.between(frame, p.ring + c[0] * whole, p.k + c[1] * whole);
                    (on + DVec3::Y * lift).as_vec3().to_array()
                }));
            }
            points.push(shown);
        }
        let full = slots.len().max(1) * 4;
        for p in &mut points {
            let nowhere = net.center.as_vec3() - glam::Vec3::Y * 5.0;
            p.resize(full, nowhere.to_array());
        }
        Caps { points }
    }

    /// The faces, with the corners of the first frame.
    pub fn mesh(&self) -> Mesh {
        let first = self.points.first().map_or(&[][..], |p| p);
        Mesh {
            positions: first.iter().map(|p| p.map(f64::from)).collect(),
            faces: (0..first.len() as u32 / 4)
                .map(|i| Face {
                    indices: vec![i * 4, i * 4 + 1, i * 4 + 2, i * 4 + 3],
                    uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    tag: None,
                })
                .collect(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weather(wind: f64) -> Weather {
        Weather {
            wind,
            heading_deg: 90.0,
            height: None,
            choppy: 0.8,
            seed: 3,
            finest: 0.4,
            period: None,
        }
    }

    #[test]
    fn waves_are_as_high_as_the_wind_makes_them() {
        for wind in [3.0, 8.0, 15.0] {
            let h = Sea::new(&weather(wind)).height();
            assert!((h / height_of(wind) - 1.0).abs() < 0.12, "{wind}: {h}");
        }
        let given = Weather {
            height: Some(0.5),
            ..weather(8.0)
        };
        assert!((Sea::new(&given).height() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn the_net_is_where_the_water_is() {
        let sea = Sea::new(&weather(7.0));
        let net = Rings::new(DVec3::new(3.0, 1.0, -2.0), 64, 200.0);
        let film = film(&sea, &net, &[0.0, 1.3], true);
        assert_eq!(film.points[1].len(), net.count());
        assert_eq!(net.mesh().positions.len(), net.count());
        for (r, k) in [(0, 5), (20, 40), (net.far.len() - 1, 9)] {
            let [x, z] = net.at(r, k);
            let there = DVec3::new(x, 1.0, z) + sea.moved(x, z, 1.3, net.cell(r));
            let shown = glam::Vec3::from_array(film.points[1][1 + r * 64 + k]).as_dvec3();
            assert!((there - shown).length() < 2e-3, "{there} {shown}");
        }
        // Room as differences of the way it moves.
        let (r, k, e) = (30, 7, 1e-4);
        let [x, z] = net.at(r, k);
        let m = |x: f64, z: f64| sea.moved(x, z, 1.3, net.cell(r));
        let dx = (m(x + e, z) - m(x - e, z)) / (2.0 * e);
        let dz = (m(x, z + e) - m(x, z - e)) / (2.0 * e);
        let left = (1.0 + dx.x) * (1.0 + dz.z) - dx.z * dz.x;
        assert!((left - f64::from(film.room[1][r * 64 + k])).abs() < 1e-3);
    }

    #[test]
    fn a_period_brings_everything_back() {
        let w = Weather {
            period: Some(8.0),
            ..weather(6.0)
        };
        let sea = Sea::new(&w);
        let net = Rings::new(DVec3::ZERO, 96, 100.0);
        let times: Vec<f64> = (0..=330).map(|f| (f - 90) as f64 / 30.0).collect();
        let film = film(&sea, &net, &times, true);
        let near = |a: &[[f32; 3]], b: &[[f32; 3]]| {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-2)
        };
        assert!(near(&film.points[90], &film.points[330]));
        assert!(!near(&film.points[90], &film.points[130]));
        let caps = Caps::new(&film, &net, 12.0, 1.0, 30.0, 90, Some(240), 5000, 1);
        assert_eq!(caps.points.len(), 241);
        let sum = |f: usize| {
            let there = caps.points[f].iter().filter(|p| p[1] > -4.0);
            there.map(|p| f64::from(p[0] + p[2])).sum::<f64>()
        };
        assert!(sum(0) != 0.0 && (sum(0) - sum(240)).abs() < 0.1 * sum(0).abs().max(1.0));
    }

    #[test]
    fn waves_run_with_the_wind() {
        // Towards +X the pattern of a moment later lies further along x.
        let sea = Sea::new(&weather(8.0));
        let at = |x: f64, t: f64| sea.moved(x, 0.0, t, 2.0).y;
        let like = |by: f64| -> f64 {
            (0..400)
                .map(|x| at(x as f64, 0.0) * at(x as f64 + by, 0.5))
                .sum()
        };
        assert!(like(4.0) > like(-4.0));
    }
}

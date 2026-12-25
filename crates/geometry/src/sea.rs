//! Waves that wind makes on open water: many long and short ones that run over each other, each
//! at the speed of its length (Pierson and Moskowitz's spectrum of a sea the wind has blown over
//! for long; Gerstner's motion of its surface).

use crate::noise::{layered, random};
use crate::surf::Surf;
use crate::wake::{Moment, Wake};
use crate::{par, Face, Mesh};
use glam::{DVec2, DVec3};
use std::f64::consts::TAU;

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
    /// What they do near land.
    pub surf: Option<Surf>,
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
            surf: None,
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
        let surf = self.surf.as_ref().map(|s| (s, s.spot(DVec2::new(x, z))));
        for w in &self.waves {
            let left = surf
                .as_ref()
                .map_or(1.0, |(s, spot)| s.left(spot, w.length));
            let high = w.high * w.share(cell) * left;
            if high == 0.0 {
                continue;
            }
            let (s, c) = (w.k[0] * x + w.k[1] * z - w.speed * t + w.phase).sin_cos();
            let way = w.way();
            by.y += high * c;
            by.x -= high * self.choppy * way[0] * s;
            by.z -= high * self.choppy * way[1] * s;
        }
        if let Some((s, spot)) = &surf {
            by += s.at(spot, t).by;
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
}

/// Water that is clear near the top: the ground shows where it is shallow, less and less of its
/// red first. `ground`: its colour.
pub fn tint(depth: f64, ground: DVec3) -> [f32; 3] {
    const DEEP: DVec3 = DVec3::new(0.008, 0.055, 0.075);
    let through = |lost: f64| (-lost * depth.max(0.0)).exp();
    let left = DVec3::new(through(1.3), through(0.33), through(0.45));
    // Wet ground is darker.
    let c = ground * 0.6 * left + DEEP * (DVec3::ONE - left);
    c.as_vec3().to_array()
}

/// The net at each of some times.
#[derive(Debug, Clone, Default)]
pub struct Film {
    pub points: Vec<Vec<[f32; 3]>>,
    /// How much room each point of the surface has left, 1 in a calm; below 0 it folds over.
    room: Vec<Vec<f32>>,
    /// How white the surf and the wakes make each point, 0 to 1.
    white: Vec<Vec<f32>>,
}

/// `room` and `white` as well, for foam. The frames of the wakes are those of the times from the
/// `lead`th on.
pub fn film(
    sea: &Sea,
    net: &Rings,
    times: &[f64],
    foam: bool,
    wakes: &[Wake],
    lead: usize,
) -> Film {
    let room = foam;
    let boats: Vec<Vec<Moment>> = par::map(times.len(), |f| {
        wakes
            .iter()
            .map(|w| w.moment(f.saturating_sub(lead)))
            .collect()
    });
    let white = foam && (sea.surf.is_some() || !wakes.is_empty());
    let n = net.around;
    let chop = sea.choppy;
    type Ring = Vec<(Vec<[f32; 3]>, Vec<f32>, Vec<f32>)>;
    let rings: Vec<Ring> = par::map(net.far.len(), |r| {
        let places: Vec<[f64; 2]> = (0..n).map(|k| net.at(r, k)).collect();
        let cell = net.cell(r);
        let spots: Vec<_> = (sea.surf.iter())
            .flat_map(|s| places.iter().map(|p| s.spot(DVec2::from_array(*p))))
            .collect();
        // Every wave at the start; turned on from there for each time.
        let waves: Vec<(&Wave, f32, Vec<[f32; 2]>)> = sea
            .waves
            .iter()
            .map(|w| (w, w.high * w.share(cell)))
            .filter(|w| w.1 > 0.0)
            .map(|(w, high)| {
                let turn = |(i, p): (usize, &[f64; 2])| {
                    let (s, c) = (w.k[0] * p[0] + w.k[1] * p[1] + w.phase).sin_cos();
                    let surf = sea.surf.as_ref();
                    let left = surf.map_or(1.0, |s| s.left(&spots[i], w.length));
                    [(s * left) as f32, (c * left) as f32]
                };
                (
                    w,
                    high as f32,
                    places.iter().enumerate().map(turn).collect(),
                )
            })
            .collect();
        times
            .iter()
            .enumerate()
            .map(|(f, t)| {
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
                let mut whites = vec![0.0f32; if white { n } else { 0 }];
                if let Some(s) = &sea.surf {
                    for (i, spot) in spots.iter().enumerate() {
                        let here = s.at(spot, *t);
                        let add = here.by.as_vec3();
                        by[i] = [by[i][0] + add.x, by[i][1] + add.y, by[i][2] + add.z];
                        if let Some(w) = whites.get_mut(i) {
                            *w = here.white as f32;
                        }
                    }
                }
                for boat in &boats[f] {
                    for (i, p) in places.iter().enumerate() {
                        let p = DVec2::from_array(*p);
                        if !boat.reaches(p) {
                            continue;
                        }
                        let calm = spots
                            .get(i)
                            .map_or(1.0, |s| (s.depth / 1.5).clamp(0.0, 1.0));
                        by[i][1] += (boat.up(p, cell) * calm) as f32;
                        if let Some(w) = whites.get_mut(i) {
                            *w = w.max((boat.white(p) * calm) as f32);
                        }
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
                (points, squeeze.iter().map(left).collect(), whites)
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
        if white {
            let mut all = vec![0.0];
            all.extend(rings.iter().flat_map(|r| &r[f].2));
            out.white.push(all);
        }
    }
    out
}

/// A sheet of foam on the surf and the wakes: the water's own net a hair above it where it is
/// white, and below it everywhere else, so that the water itself cuts its ragged edge.
pub fn sheet(film: &Film, net: &Rings, water: &Mesh, seed: u64) -> Option<(Mesh, Film)> {
    if film.white.is_empty() {
        return None;
    }
    // How white it has to be at a place to show.
    let needs: Vec<f32> = par::map(water.positions.len(), |i| {
        let p = DVec3::from_array(water.positions[i]);
        let q = DVec3::new(p.x, 0.0, p.z);
        let n = 0.6 * layered(q / 1.9, seed ^ 0xf0, 2, false, None)
            + 0.7 * layered(q / 0.55, seed ^ 0xf1, 2, false, None);
        (0.42 + 0.5 * n).clamp(0.06, 0.95) as f32
    });
    let shows = |i: &u32| {
        film.white
            .iter()
            .any(|w| w[*i as usize] > needs[*i as usize])
    };
    let shown: Vec<bool> = par::map(needs.len(), |i| shows(&(i as u32)));
    let mut place = vec![u32::MAX; needs.len()];
    let mut kept: Vec<usize> = Vec::new();
    let mut faces = Vec::new();
    for f in &water.faces {
        if !f.indices.iter().any(|i| shown[*i as usize]) {
            continue;
        }
        let mut f = f.clone();
        for i in &mut f.indices {
            let at = *i as usize;
            if place[at] == u32::MAX {
                place[at] = kept.len() as u32;
                kept.push(at);
            }
            *i = place[at];
        }
        faces.push(f);
    }
    if faces.is_empty() {
        return None;
    }
    let points: Vec<Vec<[f32; 3]>> = par::map(film.points.len(), |f| {
        let on = |i: &usize| {
            let [x, y, z] = film.points[f][*i];
            let more = film.white[f][*i] - needs[*i];
            // Far cells are large: what lies on them has to clear them.
            let ring = i.saturating_sub(1) / net.around;
            let thick = 0.03 + 0.02 * net.cell(ring) as f32;
            [x, y + (more * 0.25).clamp(-0.25, thick), z]
        };
        kept.iter().map(on).collect()
    });
    let mesh = Mesh {
        positions: points[0].iter().map(|p| p.map(f64::from)).collect(),
        faces,
        smooth_deg: Some(180.0),
        ..Mesh::default()
    };
    let film = Film {
        points,
        ..Film::default()
    };
    Some((mesh, film))
}

/// Seconds after which foam that a crest left behind is gone.
pub const LONGEST: f64 = 3.0;

/// White caps: where crests are about to fold over they turn white, and the foam stays on the
/// water and wears off. `much` is 1 for as much as such a wind makes. True if there is any.
pub fn caps(film: &mut Film, net: &Rings, wind: f64, much: f64, per_second: f64) -> bool {
    // Monahan and O'Muircheartaigh: the share of the sea that is white at a wind.
    let share = (3.84e-6 * wind.powf(3.41) * much).min(0.25);
    let n = net.around;
    // Rings whose cells are small enough for it.
    let rings = net.far.len();
    let last = (0..rings).find(|r| net.cell(*r) > 4.0).unwrap_or(rings);
    let mut all: Vec<f32> = (film.room.iter())
        .step_by((film.room.len() / 8).max(1))
        .flat_map(|f| &f[n..(last * n).max(n)])
        .copied()
        .collect();
    if all.is_empty() || (all.len() as f64 * share) < 1.0 {
        return false;
    }
    // What counts as breaking: the tightest of all places at all times.
    let mut rank = |share: f64| {
        let at = ((all.len() as f64 * share) as usize).min(all.len() - 1);
        *all.select_nth_unstable_by(at, f32::total_cmp).1
    };
    let (full, none) = (rank(share * 0.3), rank((share * 1.6).min(0.5)));
    let wide = (none - full).max(1e-6);
    let stays = (-3.0 / (LONGEST * per_second)).exp() as f32;
    if film.white.is_empty() {
        film.white = vec![vec![0.0; net.count()]; film.points.len()];
    }
    let mut foam = vec![0.0f32; net.count()];
    for (room, white) in film.room.iter().zip(&mut film.white) {
        for i in 0..last * n {
            let now = ((none - room[i]) / wide).clamp(0.0, 1.0);
            foam[1 + i] = (foam[1 + i] * stays).max(now);
            white[1 + i] = white[1 + i].max(foam[1 + i]);
        }
    }
    true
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
        let film = film(&sea, &net, &[0.0, 1.3], true, &[], 0);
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
        let film = film(&sea, &net, &times, true, &[], 0);
        let near = |a: &[[f32; 3]], b: &[[f32; 3]]| {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-2)
        };
        assert!(near(&film.points[90], &film.points[330]));
        assert!(!near(&film.points[90], &film.points[130]));
        let mut film = film;
        assert!(caps(&mut film, &net, 12.0, 1.0, 30.0));
        let (mesh, foam) = sheet(&film, &net, &net.mesh(), 1).unwrap();
        assert!(mesh.faces.len() > 20 && mesh.faces.len() < net.mesh().faces.len());
        // White patches lie on the water, and one lasts for a while where it is.
        let high = |f: usize| {
            let up = foam.points[f].iter().zip(&foam.points[f + 1]);
            up.filter(|(a, b)| a[1] > b[1]).count()
        };
        assert!(high(100) > 0);
        for (a, b) in foam.points[90].iter().zip(&foam.points[330]) {
            assert!((a[1] - b[1]).abs() < 0.05, "it starts again: {a:?} {b:?}");
        }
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

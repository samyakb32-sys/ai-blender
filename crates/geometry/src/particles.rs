//! Many small things that fly on their own: sparks, rain, snow, confetti.
//!
//! They do not feel each other. Air drags them along, gravity pulls, and they bounce off,
//! stick to or end at what is in the way. A second run gives the same result: every number
//! by chance comes from the seed and the particle's own number.

use crate::noise::{noise, random};
use crate::{par, Face, Mesh};
use glam::{DQuat, DVec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Die,
    Bounce,
    Stick,
    Pass,
}

/// How they fly. Seconds and metres.
#[derive(Debug, Clone)]
pub struct Flight {
    /// New ones a second, and at the first moment.
    pub rate: f64,
    pub burst: usize,
    /// Seconds during which new ones start, counted from the first frame.
    pub start: [f64; 2],
    pub life: f64,
    /// Share by which some live shorter.
    pub vary: f64,
    pub velocity: DVec3,
    /// Speed away from the surface they start on.
    pub outward: f64,
    /// Largest speed added in a direction by chance.
    pub spread: f64,
    pub gravity: DVec3,
    /// How fast they take on the speed of the air, per second.
    pub drag: f64,
    pub wind: DVec3,
    /// Speed of the whirls in the air.
    pub swirl: f64,
    pub hit: Hit,
    /// Droplets thrown up where one dies at a surface.
    pub splash: usize,
    pub radius: f64,
    pub seed: u64,
    pub frames_per_second: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Particle {
    /// Its number: the same all its life, and no other has it.
    pub own: u64,
    pub at: DVec3,
    pub velocity: DVec3,
    pub age: f64,
    pub life: f64,
    pub flown: f64,
    /// It lies where it stuck.
    pub still: bool,
    /// It was thrown up where another ended.
    pub splashed: bool,
}

/// What a step did to a particle.
enum Fate {
    On,
    Gone,
    /// It ended at a surface with this way out.
    Hit(DVec3),
}

/// A particle, or none, in every slot. A slot is empty for two frames before its next particle:
/// one to be gone where the last was, one to be ready where the next starts.
pub struct Simulation<'a> {
    of: &'a Flight,
    pub slots: Vec<Option<Particle>>,
    /// For how many frames each slot has been empty, and those that are ready.
    empty: Vec<u8>,
    ready: Vec<usize>,
    most: usize,
    born: u64,
    /// Seconds since the first frame.
    now: f64,
    owed: f64,
    /// Some found no slot.
    pub full: bool,
}

/// Where a particle starts and the way out of the surface there: given its number.
pub type Start<'a> = dyn Fn(u64, f64) -> (DVec3, DVec3) + Sync + 'a;
/// The first thing met from one place to another at a time: share of the way, and the way out.
pub type Meets<'a> = dyn Fn(DVec3, DVec3) -> Option<(f64, DVec3)> + Sync + 'a;

/// Steps in a frame.
const STEPS: usize = 2;

impl<'a> Simulation<'a> {
    pub fn new(of: &'a Flight, begins: f64, most: usize) -> Self {
        Simulation {
            of,
            slots: Vec::new(),
            empty: Vec::new(),
            ready: Vec::new(),
            most,
            born: 0,
            now: begins,
            owed: 0.0,
            full: false,
        }
    }

    /// Those that start at once.
    pub fn burst(&mut self, start: &Start) {
        for _ in 0..self.of.burst {
            self.add(start, 0.0);
        }
    }

    fn chance(&self, own: u64, k: i64) -> f64 {
        random([own as i64, k, 77], self.of.seed)
    }

    /// A new one that has flown for `age` already.
    fn add(&mut self, start: &Start, age: f64) {
        let own = self.born;
        self.born += 1;
        let of = self.of;
        let life = of.life * (1.0 - of.vary * self.chance(own, 0));
        let (at, out) = start(own, self.now);
        // Evenly over a ball.
        let z = self.chance(own, 1) * 2.0 - 1.0;
        let turn = self.chance(own, 2) * std::f64::consts::TAU;
        let flat = (1.0 - z * z).max(0.0).sqrt();
        let way = DVec3::new(flat * turn.cos(), z, flat * turn.sin());
        let by = way * (of.spread * self.chance(own, 3).cbrt());
        let velocity = of.velocity + out * of.outward + by;
        let p = Particle {
            own,
            at: at + out * of.radius + velocity * age,
            velocity,
            age,
            life,
            flown: velocity.length() * age,
            still: false,
            splashed: false,
        };
        self.put(p);
    }

    /// Droplets that leave a surface at a place.
    fn splash(&mut self, at: DVec3, out: DVec3) {
        let (a, b) = out.any_orthonormal_pair();
        for _ in 0..self.of.splash {
            let own = self.born;
            self.born += 1;
            let turn = self.chance(own, 1) * std::f64::consts::TAU;
            let aside = 0.25 + 0.6 * self.chance(own, 2);
            let up = 0.7 + 0.9 * self.chance(own, 3);
            self.put(Particle {
                own,
                at,
                velocity: out * up + (a * turn.cos() + b * turn.sin()) * aside,
                age: 0.0,
                life: 0.15 + 0.15 * self.chance(own, 0),
                flown: 0.0,
                still: false,
                splashed: true,
            });
        }
    }

    fn put(&mut self, p: Particle) {
        match self.ready.pop() {
            Some(i) => {
                self.slots[i] = Some(p);
                self.empty[i] = 0;
            }
            None if self.slots.len() < self.most => {
                self.slots.push(Some(p));
                self.empty.push(0);
            }
            None => self.full = true,
        }
    }

    /// On to the next frame.
    pub fn frame(&mut self, start: &Start, meets: &Meets) {
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.is_none() && self.empty[i] < 2 {
                self.empty[i] += 1;
                if self.empty[i] == 2 {
                    self.ready.push(i);
                }
            }
        }
        let dt = 1.0 / self.of.frames_per_second / STEPS as f64;
        for _ in 0..STEPS {
            let (of, now) = (self.of, self.now);
            let chunks = self.slots.chunks_mut(256);
            let mut parts: Vec<_> = chunks.map(|c| (c, Vec::new())).collect();
            par::for_each(&mut parts, |(piece, hits)| {
                for slot in piece.iter_mut() {
                    let Some(p) = slot else { continue };
                    match step(of, p, now, dt, meets) {
                        Fate::On => {}
                        Fate::Gone => *slot = None,
                        Fate::Hit(out) => {
                            hits.push((p.at, out));
                            *slot = None;
                        }
                    }
                }
            });
            let hits: Vec<_> = parts.into_iter().flat_map(|p| p.1).collect();
            self.now += dt;
            for (at, out) in hits {
                self.splash(at, out);
            }
            // Those that started during the step.
            let on = (self.now.min(of.start[1]) - (self.now - dt).max(of.start[0])).max(0.0);
            self.owed += of.rate * on;
            let new = (self.owed + 1e-9).floor();
            self.owed -= new;
            for k in 0..new as usize {
                self.add(start, dt * (k as f64 + 0.5) / new);
            }
        }
    }
}

fn step(of: &Flight, p: &mut Particle, now: f64, dt: f64, meets: &Meets) -> Fate {
    p.age += dt;
    if p.age >= p.life {
        return Fate::Gone;
    }
    if p.still {
        return Fate::On;
    }
    let mut air = if p.splashed { DVec3::ZERO } else { of.wind };
    if of.swirl > 0.0 && !p.splashed {
        // Whirls about a metre wide, a little different for each.
        let q = p.at * 1.1 + DVec3::new(0.0, now * 0.6, (p.own % 97) as f64 * 0.013);
        air += DVec3::new(
            noise(q, of.seed + 1, None),
            noise(q, of.seed + 2, None) * 0.6,
            noise(q, of.seed + 3, None),
        ) * (of.swirl * 2.0);
    }
    // The drag exactly, as it may be strong; gravity over the step on top.
    let (drag, gravity) = if p.splashed {
        (0.5, DVec3::NEG_Y * 9.81)
    } else {
        (of.drag, of.gravity)
    };
    let (keep, pull) = if drag > 1e-6 {
        let keep = (-drag * dt).exp();
        (keep, (1.0 - keep) / drag)
    } else {
        (1.0, dt)
    };
    let old = p.velocity;
    p.velocity = air + (old - air) * keep + gravity * pull;
    let to = p.at + (old + p.velocity) * (0.5 * dt);
    if of.hit != Hit::Pass {
        let way = to - p.at;
        let far = way.length();
        let reach = if far > 0.0 {
            to + way * (of.radius / far)
        } else {
            to
        };
        if let Some((t, out)) = meets(p.at, reach) {
            let out = if way.dot(out) > 0.0 { -out } else { out };
            let there = p.at + (reach - p.at) * t + out * of.radius;
            p.flown += (there - p.at).length();
            p.at = there;
            match of.hit {
                Hit::Die if p.splashed || of.splash == 0 => return Fate::Gone,
                Hit::Die => return Fate::Hit(out),
                Hit::Stick => {
                    p.still = true;
                    p.velocity = DVec3::ZERO;
                }
                _ => {
                    let into = out * p.velocity.dot(out);
                    p.velocity = (p.velocity - into) * 0.7 - into * 0.45;
                    // Too slow to leave again.
                    if p.velocity.length() < of.gravity.length() * dt * 2.0 {
                        p.still = true;
                        p.velocity = DVec3::ZERO;
                    }
                }
            }
            return Fate::On;
        }
    }
    p.flown += (to - p.at).length();
    p.at = to;
    Fate::On
}

/// What each particle looks like.
#[derive(Debug, Clone)]
pub enum Look {
    /// A thin drop along its way, as long as it flies in this many seconds.
    Streak(f64),
    Ball,
    /// A ball of eight sides, for what is too small to see its shape.
    Speck,
    /// A flat square that tumbles.
    Flake,
    /// Copies of a mesh, one metre of it as long as this, that tumble.
    Copy(Box<Mesh>, f64),
}

const PHI: f64 = 1.618_033_988_749_895;
/// Corners of a regular 20-sided body, to be made of length 1.
const BALL: [[f64; 3]; 12] = [
    [-1.0, PHI, 0.0],
    [1.0, PHI, 0.0],
    [-1.0, -PHI, 0.0],
    [1.0, -PHI, 0.0],
    [0.0, -1.0, PHI],
    [0.0, 1.0, PHI],
    [0.0, -1.0, -PHI],
    [0.0, 1.0, -PHI],
    [PHI, 0.0, -1.0],
    [PHI, 0.0, 1.0],
    [-PHI, 0.0, -1.0],
    [-PHI, 0.0, 1.0],
];
const BALL_FACES: [[u32; 3]; 20] = [
    [0, 11, 5],
    [0, 5, 1],
    [0, 1, 7],
    [0, 7, 10],
    [0, 10, 11],
    [1, 5, 9],
    [5, 11, 4],
    [11, 10, 2],
    [10, 7, 6],
    [7, 1, 8],
    [3, 9, 4],
    [3, 4, 2],
    [3, 2, 6],
    [3, 6, 8],
    [3, 8, 9],
    [4, 9, 5],
    [2, 4, 11],
    [6, 2, 10],
    [8, 6, 7],
    [9, 8, 1],
];

/// The tag of every face, which says that the material's own light takes the mesh's colours.
pub const TAG: &str = "particle";

impl Look {
    /// Points of one particle, and how far along it each is: 0 behind, 1 in front.
    pub fn points(&self) -> Vec<f64> {
        match self {
            Look::Streak(_) => vec![0.0, 0.8, 0.8, 0.8, 1.0],
            Look::Ball => BALL.iter().map(|p| 0.5 + 0.5 * p[1] / PHI).collect(),
            Look::Speck => vec![0.5; 6],
            Look::Flake => vec![0.0, 0.0, 1.0, 1.0],
            Look::Copy(m, _) => vec![0.5; m.positions.len()],
        }
    }

    /// Faces of `count` particles one after the other, and the corners at no place yet.
    pub fn mesh(&self, count: usize) -> Mesh {
        let n = self.points().len();
        let one: Vec<Face> = match self {
            Look::Streak(_) => [
                [0, 2, 1],
                [0, 3, 2],
                [0, 1, 3],
                [4, 1, 2],
                [4, 2, 3],
                [4, 3, 1],
            ]
            .iter()
            .map(|f| face(f))
            .collect(),
            Look::Ball => BALL_FACES.iter().map(|f| face(f)).collect(),
            Look::Speck => (0..8)
                .map(|k| {
                    let [a, b, c] = [k & 1, 2 + (k >> 1 & 1), 4 + (k >> 2)];
                    let odd = (k & 1) + (k >> 1 & 1) + (k >> 2);
                    face(&if odd % 2 == 0 { [a, b, c] } else { [a, c, b] })
                })
                .collect(),
            Look::Flake => vec![Face {
                uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                ..face(&[0, 1, 2, 3])
            }],
            Look::Copy(m, _) => m
                .faces
                .iter()
                .map(|f| Face {
                    tag: Some(TAG.to_owned()),
                    ..f.clone()
                })
                .collect(),
        };
        let mut faces = Vec::with_capacity(one.len() * count);
        for k in 0..count {
            faces.extend(one.iter().map(|f| Face {
                indices: f.indices.iter().map(|i| i + (k * n) as u32).collect(),
                ..f.clone()
            }));
        }
        Mesh {
            positions: vec![[0.0; 3]; n * count],
            faces,
            colors: Vec::new(),
            smooth_deg: None,
        }
    }

    /// Where the points of a particle of this size are.
    pub fn place(&self, p: &Particle, size: f64, seed: u64, out: &mut Vec<[f32; 3]>) {
        let put = |v: DVec3| (p.at + v).as_vec3().to_array();
        match self {
            Look::Streak(time) => {
                let way = p.velocity.try_normalize().unwrap_or(DVec3::Y);
                // No longer than it has flown, and never shorter than wide.
                // What splashes is short: it is seen as drops.
                let time = if p.splashed { time * 0.3 } else { *time };
                let long = (p.velocity.length() * time).min(p.flown).max(size * 2.0);
                let (a, b) = way.any_orthonormal_pair();
                let ring = -way * (size.min(long * 0.2) * 1.5);
                out.push(put(-way * long));
                for k in 0..3 {
                    let (s, c) = (f64::from(k) * std::f64::consts::TAU / 3.0).sin_cos();
                    out.push(put(ring + (a * c + b * s) * size));
                }
                out.push(put(way * size * 0.5));
            }
            Look::Ball => {
                let r = size / (1.0 + PHI * PHI).sqrt();
                out.extend(BALL.iter().map(|c| put(DVec3::from_array(*c) * r)));
            }
            Look::Speck => out.extend((0..6).map(|k| {
                let mut v = DVec3::ZERO;
                v[k / 2] = if k % 2 == 0 { size } else { -size };
                put(v)
            })),
            Look::Flake => {
                let turn = tumble(p, seed);
                let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
                out.extend(corners.map(|[x, y]| put(turn * DVec3::new(x, y, 0.0) * size)));
            }
            Look::Copy(m, scale) => {
                let turn = tumble(p, seed);
                let at = |c: &[f64; 3]| put(turn * DVec3::from_array(*c) * (size * scale));
                out.extend(m.positions.iter().map(at));
            }
        }
    }
}

fn face(indices: &[u32]) -> Face {
    Face {
        indices: indices.to_vec(),
        uvs: Vec::new(),
        tag: Some(TAG.to_owned()),
    }
}

/// How a particle is turned: round an axis of its own, until it lies flat.
fn tumble(p: &Particle, seed: u64) -> DQuat {
    let r = |k: i64| random([p.own as i64, k, 78], seed);
    if p.still {
        let flat = DQuat::from_rotation_x(-std::f64::consts::FRAC_PI_2);
        return DQuat::from_rotation_y(r(0) * std::f64::consts::TAU) * flat;
    }
    let axis = DVec3::new(r(0) - 0.5, r(1) - 0.5, r(2) - 0.5)
        .try_normalize()
        .unwrap_or(DVec3::X);
    DQuat::from_axis_angle(
        axis,
        r(3) * std::f64::consts::TAU + p.age * (3.0 + 9.0 * r(4)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_are_closed_and_as_large_as_asked() {
        let p = Particle {
            own: 3,
            at: DVec3::new(1.0, 2.0, 3.0),
            velocity: DVec3::X * 10.0,
            age: 1.0,
            life: 2.0,
            flown: 10.0,
            still: false,
            splashed: false,
        };
        for look in [Look::Streak(0.05), Look::Ball, Look::Speck] {
            let mut m = look.mesh(1);
            let mut at = Vec::new();
            look.place(&p, 0.1, 0, &mut at);
            m.positions = at.iter().map(|p| p.map(f64::from)).collect();
            assert!(m.topology().closed_manifold, "{look:?}");
            assert!(m.volume() > 0.0, "{look:?}");
            let b = m.local_bounds();
            let size = b.max - b.min;
            assert!((0.13..0.21).contains(&size.y), "{size}");
            let long = if matches!(look, Look::Ball | Look::Speck) {
                0.2
            } else {
                0.55
            };
            assert!((size.x - long).abs() < 0.04, "{size}");
        }
    }

    fn plain() -> Flight {
        Flight {
            rate: 0.0,
            burst: 1,
            start: [0.0, 1e9],
            life: 100.0,
            vary: 0.0,
            velocity: DVec3::ZERO,
            outward: 0.0,
            spread: 0.0,
            gravity: DVec3::new(0.0, -10.0, 0.0),
            drag: 0.0,
            wind: DVec3::ZERO,
            swirl: 0.0,
            hit: Hit::Bounce,
            splash: 0,
            radius: 0.0,
            seed: 1,
            frames_per_second: 30.0,
        }
    }

    fn nothing(_: DVec3, _: DVec3) -> Option<(f64, DVec3)> {
        None
    }

    fn ground(a: DVec3, b: DVec3) -> Option<(f64, DVec3)> {
        (a.y > 0.0 && b.y <= 0.0).then(|| (a.y / (a.y - b.y), DVec3::Y))
    }

    fn run(of: &Flight, from: DVec3, frames: usize, meets: &Meets) -> Vec<Option<Particle>> {
        let start = |_: u64, _: f64| (from, DVec3::ZERO);
        let mut s = Simulation::new(of, 0.0, 10_000);
        s.burst(&start);
        for _ in 0..frames {
            s.frame(&start, meets);
        }
        s.slots
    }

    #[test]
    fn they_fall_as_they_should() {
        let p = run(&plain(), DVec3::Y * 20.0, 30, &nothing)[0].unwrap();
        assert!((p.at.y - 15.0).abs() < 1e-9, "{p:?}");
        // With drag they end up at a steady speed, carried by the wind.
        let of = Flight {
            drag: 5.0,
            wind: DVec3::X * 3.0,
            ..plain()
        };
        let p = run(&of, DVec3::ZERO, 90, &nothing)[0].unwrap();
        assert!((p.velocity - DVec3::new(3.0, -2.0, 0.0)).length() < 1e-3);
    }

    #[test]
    fn they_bounce_stick_or_end() {
        let bounced = run(&plain(), DVec3::Y, 300, &ground)[0].unwrap();
        assert!(bounced.still && bounced.at.y.abs() < 1e-6, "{bounced:?}");
        let of = |hit| Flight { hit, ..plain() };
        let stuck = run(&of(Hit::Stick), DVec3::Y, 60, &ground)[0].unwrap();
        assert!(stuck.still && stuck.at.y.abs() < 1e-9);
        assert!(run(&of(Hit::Die), DVec3::Y, 60, &ground)[0].is_none());
        assert!(run(&of(Hit::Pass), DVec3::Y, 60, &ground)[0].unwrap().at.y < -5.0);
    }

    #[test]
    fn drops_splash_once() {
        let of = Flight {
            hit: Hit::Die,
            splash: 4,
            ..plain()
        };
        // It lands after 13.4 frames.
        let there = |frames| {
            let slots = run(&of, DVec3::Y, frames, &ground);
            slots.into_iter().flatten().collect::<Vec<_>>()
        };
        assert!(there(13).iter().all(|p| !p.splashed));
        let up = there(15);
        assert_eq!(up.len(), 4);
        for p in &up {
            assert!(p.splashed && p.at.y > 0.0 && p.at.y < 0.2, "{p:?}");
        }
        assert!(there(30).is_empty());
    }

    #[test]
    fn as_many_start_as_asked_and_slots_rest_between() {
        let of = Flight {
            rate: 100.0,
            burst: 0,
            life: 0.5,
            ..plain()
        };
        let start = |_: u64, _: f64| (DVec3::ZERO, DVec3::ZERO);
        let mut s = Simulation::new(&of, 0.0, 10_000);
        let mut before: Vec<Option<u64>> = Vec::new();
        let mut last = before.clone();
        for _ in 0..90 {
            s.frame(&start, &nothing);
            for (old, new) in before.iter().zip(&s.slots) {
                if let (Some(a), Some(b)) = (old, new) {
                    assert_eq!(*a, b.own, "another one without a rest");
                }
            }
            for ((old, mid), new) in last.iter().zip(&before).zip(&s.slots) {
                assert!(old.is_none() || mid.is_some() || new.is_none());
            }
            last = before;
            before = s.slots.iter().map(|p| p.map(|p| p.own)).collect();
        }
        assert_eq!(s.born, 300);
        let alive = s.slots.iter().flatten().count();
        assert!((46..=52).contains(&alive), "{alive}");
        assert!(s.slots.len() < 64);
    }
}

//! Places to sit for birds of a flock, how they come down to them, sit there and leave.

use std::f64::consts::{PI, TAU};

use glam::{DQuat, DVec3};

use crate::flock::{Kind, Solid};
use crate::noise::random;

/// Where one sits and which way it looks.
#[derive(Debug, Clone, Copy)]
pub struct Seat {
    pub at: DVec3,
    pub yaw: f64,
    /// Room to walk on, and not a wire or the edge of a wall.
    pub flat: bool,
}

/// A flock that sits down for a while. Seconds from the first frame shown.
pub struct Rest {
    /// One for each of them, as far as there are any.
    pub seats: Vec<Seat>,
    /// When they begin to come down; none: they sit there already.
    pub from: Option<f64>,
    /// When they leave.
    pub until: Option<f64>,
    pub stance: Stance,
    /// How near what they flee may come.
    pub shy: f64,
}

/// How one stands, in metres and radians.
#[derive(Debug, Clone, Copy)]
pub struct Stance {
    /// Length of the legs, and where they are on the body.
    pub leg: f64,
    pub hip: DVec3,
    /// How far the nose points up.
    pub pitch: f64,
    /// Picks at the ground.
    pub picks: bool,
}

impl Stance {
    /// Of a ready-made kind of this size; none for those who do not sit.
    pub fn of(kind: Kind, size: f64) -> Option<Stance> {
        let (leg, y, z, pitch, picks) = match kind {
            Kind::Bird => (0.125, -0.060, 0.015, 24.0, true),
            Kind::Pigeon => (0.120, -0.060, 0.010, 20.0, true),
            Kind::Crow => (0.115, -0.045, 0.005, 20.0, true),
            Kind::Gull => (0.090, -0.035, 0.010, 8.0, false),
            Kind::Goose => (0.120, -0.045, 0.010, 14.0, true),
            Kind::Butterfly => (0.035, 0.0, 0.0, 12.0, false),
            Kind::Bat | Kind::Fish => return None,
        };
        Some(Stance {
            leg: leg * size,
            hip: DVec3::new(0.0, y, z) * size,
            pitch: f64::to_radians(pitch),
            picks,
        })
    }

    /// Where its middle is when its feet are there.
    pub fn over(&self, foot: DVec3, yaw: f64, pitch: f64) -> (DVec3, DQuat) {
        let turn = DQuat::from_rotation_y(yaw) * DQuat::from_rotation_x(-pitch);
        (foot + DVec3::Y * self.leg - turn * self.hip, turn)
    }
}

fn level(d: DVec3) -> DVec3 {
    DVec3::new(d.x, 0.0, d.z)
}

fn turned(yaw: f64) -> DVec3 {
    DVec3::new(yaw.sin(), 0.0, yaw.cos())
}

/// Seats for `many` of this size on the upper side of these triangles, near a place: within
/// `spread` of it, or as far as it takes. `all` is what stands about, which needs to leave room.
pub fn seats(
    on: &[[DVec3; 3]],
    all: Option<&Solid>,
    near: DVec3,
    (many, size, spread): (usize, f64, Option<f64>),
    seed: u64,
) -> Vec<Seat> {
    let rnd = |a: i64, b: i64| random([a, b, 77], seed);
    let own = Solid::new(on);
    let (mut lo, mut hi, mut far) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for q in on.iter().flatten() {
        (lo, hi) = (lo.min(q.y), hi.max(q.y));
        far = far.max(level(*q - near).length());
    }
    // What is flat and looks up, by its area.
    let mut sums = Vec::new();
    let mut sum = 0.0;
    for [a, b, c] in on {
        let n = (*b - *a).cross(*c - *a);
        if n.y > 0.6 * n.length() {
            sum += n.length();
        }
        sums.push(sum);
    }
    let down = |q: DVec3, up: f64, deep: f64| -> Option<DVec3> {
        let (t, _) = own.hit(q + DVec3::Y * up, DVec3::NEG_Y, up + deep)?;
        Some(q + DVec3::Y * (up - t))
    };
    let mut out: Vec<Seat> = Vec::new();
    let mut wide = spread.unwrap_or(size * (many as f64).sqrt().max(1.0));
    let mut n = 0i64;
    while out.len() < many {
        for _ in 0..(many * 60).max(600) {
            if out.len() == many {
                break;
            }
            n += 1;
            let q = if n % 2 == 0 && sum > 0.0 {
                let k = sums.partition_point(|s| *s <= rnd(n, 0) * sum);
                let [a, b, c] = on[k.min(on.len() - 1)];
                let (s, v) = (rnd(n, 1).sqrt(), rnd(n, 2));
                Some(a * (1.0 - s) + b * (s * (1.0 - v)) + c * (s * v))
            } else {
                let (s, c) = (rnd(n, 3) * TAU).sin_cos();
                let r = wide * rnd(n, 4).sqrt();
                let q = DVec3::new(near.x + r * c, hi, near.z + r * s);
                down(q, 0.01 * size, hi - lo + 0.02 * size)
            };
            let Some(mut q) = q.filter(|q| level(*q - near).length() <= wide) else {
                continue;
            };
            // Onto the ridge of what is thin.
            for k in 0..12 {
                let step = turned(f64::from(k) * 2.4) * size * 0.02;
                if let Some(h) = down(q + step, 0.06 * size, 0.06 * size) {
                    if h.y > q.y + 1e-4 * size {
                        q = h;
                    }
                }
            }
            if out.iter().any(|s| s.at.distance(q) < 0.42 * size) {
                continue;
            }
            let above = q + DVec3::Y * 0.03 * size;
            let roof = |s: &Solid| s.hit(above, DVec3::Y, 0.8 * size).is_some();
            if roof(&own) || all.is_some_and(roof) {
                continue;
            }
            // Across what is narrow.
            let edge = |yaw: f64| {
                [1.0, -1.0].map(|s| {
                    down(q + turned(yaw) * s * 0.20 * size, 0.1 * size, 0.1 * size).is_none()
                })
            };
            let thin = (0..8)
                .map(|k| f64::from(k) * PI / 8.0)
                .filter(|a| edge(*a) == [true, true])
                .collect::<Vec<_>>();
            let yaw = if thin.is_empty() {
                // Out over an edge, if there is one.
                let free = (0..16).map(|k| f64::from(k) * TAU / 16.0);
                let free: Vec<f64> = free.filter(|a| edge(*a)[0]).collect();
                let all = free.iter().map(|a| turned(*a)).sum::<DVec3>();
                if all.length() > 0.5 {
                    all.x.atan2(all.z) + (rnd(n, 5) - 0.5) * 0.8
                } else {
                    rnd(n, 5) * TAU
                }
            } else {
                // The middle of them: they are next to each other, but may go round the end.
                let twice = thin
                    .iter()
                    .map(|a| turned(2.0 * a))
                    .sum::<DVec3>()
                    .normalize_or(DVec3::Z);
                let a = twice.x.atan2(twice.z) / 2.0;
                let back = rnd(n, 5) < 0.2;
                a + if back { PI } else { 0.0 } + (rnd(n, 6) - 0.5) * 0.3
            };
            out.push(Seat {
                at: q,
                yaw,
                flat: thin.is_empty(),
            });
        }
        if spread.is_some() || wide > far {
            break;
        }
        wide *= 1.4;
    }
    out
}

/// The way down to a seat: a bow that begins as it flies and ends at rest.
#[derive(Debug, Clone, Copy)]
pub struct Landing {
    p: [DVec3; 4],
    pub long: f64,
}

impl Landing {
    pub fn new(from: DVec3, speed: DVec3, to: DVec3, size: f64) -> Landing {
        let d = to - from;
        let long = (1.75 * d.length() / speed.length().max(1e-6)).max(0.5);
        let mut lead = from + speed * long / 3.0;
        // Not below where it goes.
        lead.y = lead.y.max(to.y + 0.2 * size);
        let last = to - level(d).normalize_or_zero() * 0.5 * size + DVec3::Y * 0.7 * size;
        Landing {
            p: [from, lead, last, to],
            long,
        }
    }

    /// Place and speed after so many seconds.
    pub fn at(&self, t: f64) -> (DVec3, DVec3) {
        let s = (t / self.long).clamp(0.0, 1.0);
        let r = 1.0 - s;
        let [a, b, c, d] = self.p;
        let p = a * (r * r * r) + b * (3.0 * r * r * s) + c * (3.0 * r * s * s) + d * (s * s * s);
        let v = (b - a) * (r * r) + (c - b) * (2.0 * r * s) + (d - c) * (s * s);
        (p, v * 3.0 / self.long)
    }
}

/// What one does while it sits: turns now and then, and picks at the ground. Yaw and pitch.
pub fn idle(rest: &Stance, seat: &Seat, i: usize, t: f64, seed: u64) -> (f64, f64) {
    let rnd = |a: i64, b: i64| random([i as i64, a, 100 + b], seed);
    let soft = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let own = 2.2 + 3.0 * rnd(0, 0);
    let now = t / own + rnd(0, 1) * 7.0;
    let (k, part) = (now.floor() as i64, now.rem_euclid(1.0) * own);
    let far = if seat.flat { 1.6 } else { 0.25 };
    let to = |k: i64| (rnd(k, 2) - 0.5) * far;
    let yaw = seat.yaw + to(k - 1) + (to(k) - to(k - 1)) * soft(part / 0.25);
    let mut pitch = rest.pitch + 0.05 * (t * 1.7 + rnd(0, 3) * TAU).sin();
    if rest.picks && seat.flat && rnd(k, 4) < 0.6 {
        // Once or twice, after it has turned.
        let times = if rnd(k, 5) < 0.5 { 1.0 } else { 2.0 };
        let x = (part - 0.6) / 0.55;
        if x > 0.0 && x < times {
            pitch -= (0.9 + rest.pitch) * (PI * x.fract()).sin().powf(0.7);
        }
    }
    (yaw, pitch)
}

/// How a part lies when the wings are folded: its turn, size and how far it moves.
pub fn folded(kind: Kind, part: &str, size: f64) -> Option<(DQuat, DVec3, DVec3)> {
    let (name, side) = part.split_once('_')?;
    let over = side == "r";
    let (turn, scale, shift) = match (kind, name) {
        (Kind::Butterfly, "wing") => (
            DQuat::from_rotation_z(f64::to_radians(82.0)),
            DVec3::ONE,
            DVec3::ZERO,
        ),
        (_, "wing") => {
            // Out is back, the front edge is below, the upper side looks out.
            let lie = DQuat::from_mat3(&glam::DMat3::from_cols(
                DVec3::NEG_Z,
                DVec3::X,
                DVec3::NEG_Y,
            ));
            let lean = DQuat::from_rotation_y(0.08) * DQuat::from_rotation_z(0.62);
            (
                lean * lie,
                DVec3::new(0.62, 0.8, 0.80),
                DVec3::new(0.030, -0.030, 0.0) * size,
            )
        }
        (_, "tip") => (DQuat::IDENTITY, DVec3::ONE, DVec3::ZERO),
        _ => return None,
    };
    Some(if over {
        (
            DQuat::from_xyzw(turn.x, -turn.y, -turn.z, turn.w),
            scale,
            DVec3::new(-shift.x, shift.y, shift.z),
        )
    } else {
        (turn, scale, shift)
    })
}

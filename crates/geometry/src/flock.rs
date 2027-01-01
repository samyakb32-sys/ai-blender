//! Birds, bats, butterflies and fish that stay together: their bodies, and how they go about.
//!
//! Each keeps its distance from those next to it, goes the way they go and stays near them, as
//! in Reynolds' "boids"; they look ahead and turn away before they meet something.

use std::f64::consts::{PI, TAU};

use glam::{DMat3, DQuat, DVec3};

use crate::bvh::{Bvh, Tri};
use crate::noise::random;
use crate::roost::{idle, Landing, Rest, Seat, Stance};
use crate::{Face, Mesh};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bird,
    Pigeon,
    Crow,
    Gull,
    Goose,
    Bat,
    Butterfly,
    Fish,
}

/// How a kind moves.
#[derive(Debug, Clone, Copy)]
pub struct Habit {
    /// Across the wings; of a fish from nose to tail. Metres.
    pub size: f64,
    /// Metres a second.
    pub speed: f64,
    /// Distance to the next, in sizes.
    pub gap: f64,
    /// Hardest turn, metres a second squared, at `speed`.
    turn: f64,
    /// How much each goes its own way, 0..1.
    wander: f64,
    /// Beats of wings or tail in a second.
    beat: f64,
    /// Share of the time it glides.
    glide: f64,
    /// How far wings go up and down, and the outer part beyond, degrees.
    swing: [f64; 2],
    /// Where they stand when gliding.
    rest: [f64; 2],
    /// Steepest climb, degrees.
    climb: f64,
    /// Most it leans into a turn, degrees.
    lean: f64,
}

impl Habit {
    /// The same at another speed: turns are as wide as before.
    pub fn faster(mut self, speed: f64) -> Habit {
        self.turn *= (speed / self.speed).powi(2);
        self.speed = speed;
        self
    }
}

impl Habit {
    /// Turns twice as hard: to stay with something.
    pub fn nimble(mut self) -> Habit {
        self.turn *= 2.0;
        self
    }
}

impl Kind {
    pub fn habit(self) -> Habit {
        let h = |size, speed, gap, turn, wander, beat, glide| Habit {
            size,
            speed,
            gap,
            turn,
            wander,
            beat,
            glide,
            swing: [38.0, 26.0],
            rest: [9.0, -7.0],
            climb: 35.0,
            lean: 60.0,
        };
        match self {
            Kind::Bird => h(0.36, 11.0, 2.6, 26.0, 0.25, 6.5, 0.15),
            Kind::Pigeon => h(0.66, 12.0, 2.0, 20.0, 0.2, 5.0, 0.15),
            Kind::Crow => h(0.95, 9.0, 3.0, 12.0, 0.4, 3.2, 0.2),
            Kind::Gull => Habit {
                rest: [14.0, -16.0],
                ..h(1.35, 9.0, 2.8, 9.0, 0.5, 2.4, 0.55)
            },
            Kind::Goose => Habit {
                swing: [27.0, 20.0],
                lean: 35.0,
                climb: 18.0,
                ..h(1.6, 15.0, 1.25, 8.0, 0.1, 3.3, 0.0)
            },
            Kind::Bat => Habit {
                swing: [48.0, 34.0],
                ..h(0.3, 5.5, 4.0, 24.0, 0.8, 6.0, 0.0)
            },
            Kind::Butterfly => Habit {
                swing: [52.0, 0.0],
                rest: [25.0, 0.0],
                climb: 50.0,
                lean: 15.0,
                ..h(0.09, 1.1, 5.0, 6.0, 1.0, 5.5, 0.1)
            },
            Kind::Fish => Habit {
                swing: [20.0, 0.0],
                rest: [0.0, 0.0],
                climb: 25.0,
                lean: 12.0,
                ..h(0.22, 0.75, 1.3, 2.2, 0.25, 2.6, 0.1)
            },
        }
    }

    pub fn flies(self) -> bool {
        self != Kind::Fish
    }

    /// Colours of the different ones there are.
    pub fn colors(self) -> &'static [[f64; 3]] {
        match self {
            Kind::Bird => &[[0.022, 0.021, 0.026]],
            Kind::Pigeon => &[[0.16, 0.18, 0.22], [0.10, 0.11, 0.14], [0.62, 0.61, 0.60]],
            Kind::Crow => &[[0.009, 0.009, 0.012]],
            Kind::Gull => &[[0.30, 0.34, 0.38]],
            Kind::Goose => &[[0.13, 0.10, 0.075]],
            Kind::Bat => &[[0.035, 0.022, 0.016]],
            Kind::Butterfly => &[
                [0.85, 0.24, 0.02],
                [0.06, 0.22, 0.75],
                [0.85, 0.70, 0.10],
                [0.80, 0.80, 0.74],
            ],
            Kind::Fish => &[[0.10, 0.19, 0.26]],
        }
    }
}

/// A piece of a body and what it hangs on.
pub struct Part {
    pub name: &'static str,
    pub mesh: Mesh,
    /// The part before it that carries it; none for the body.
    pub on: Option<usize>,
    pub at: DVec3,
    /// How it moves: about which axis, and by how much of the first and the second angle.
    pub turns: (DVec3, f64, usize),
}

#[derive(Default)]
struct Build {
    m: Mesh,
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t)
}

fn soft(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Build {
    fn point(&mut self, p: [f64; 3], c: [f64; 3]) -> u32 {
        self.m.positions.push(p);
        self.m.colors.push(c.map(|v| v as f32));
        self.m.positions.len() as u32 - 1
    }

    fn face(&mut self, indices: Vec<u32>) {
        let uvs = vec![[0.0, 0.0]; indices.len()];
        let tag = None;
        self.m.faces.push(Face { indices, uvs, tag });
    }

    /// A round body along z: `[z, y, half width, half height]`, from behind to the front.
    fn round(&mut self, rings: &[[f64; 4]], color: impl Fn(DVec3, f64) -> [f64; 3]) {
        const N: usize = 12;
        let mut rows = Vec::new();
        for [z, y, w, h] in rings {
            let row: Vec<u32> = (0..N)
                .map(|k| {
                    let (s, c) = (k as f64 / N as f64 * TAU).sin_cos();
                    let p = DVec3::new(c * w, y + s * h, *z);
                    self.point(p.to_array(), color(p, s))
                })
                .collect();
            rows.push(row);
        }
        for r in rows.windows(2) {
            for k in 0..N {
                let j = (k + 1) % N;
                self.face(vec![r[0][k], r[0][j], r[1][j], r[1][k]]);
            }
        }
        self.face(rows[0].iter().rev().copied().collect());
        self.face(rows[rows.len() - 1].clone());
    }

    /// A thin round stick between two places.
    fn stick(&mut self, a: DVec3, b: DVec3, r: [f64; 2], color: [f64; 3]) {
        const N: usize = 5;
        let way = (b - a).normalize_or(DVec3::Y);
        let x = way.any_orthonormal_vector();
        let y = way.cross(x);
        let rows = [(a, r[0]), (b, r[1])].map(|(q, r)| {
            (0..N)
                .map(|k| {
                    let (s, c) = (k as f64 / N as f64 * TAU).sin_cos();
                    self.point((q + (x * c + y * s) * r).to_array(), color)
                })
                .collect::<Vec<u32>>()
        });
        for k in 0..N {
            let j = (k + 1) % N;
            self.face(vec![rows[0][k], rows[0][j], rows[1][j], rows[1][k]]);
        }
        self.face(rows[0].iter().rev().copied().collect());
        self.face(rows[1].clone());
    }

    /// A thin blade: `at(s, t)` is the middle of it and half its thickness, s from its root to
    /// its tip, t from the front edge to the back. `front`: seen from above it goes the way that
    /// needs its faces turned round.
    fn blade(
        &mut self,
        (n, m): (usize, usize),
        turned: bool,
        at: impl Fn(f64, f64) -> (DVec3, DVec3),
        color: impl Fn(f64, f64, bool) -> [f64; 3],
    ) {
        let mut side = |up: bool| -> Vec<Vec<u32>> {
            (0..=n)
                .map(|i| {
                    (0..=m)
                        .map(|j| {
                            let (s, t) = (i as f64 / n as f64, j as f64 / m as f64);
                            let (p, half) = at(s, t);
                            let p = if up { p + half } else { p - half };
                            self.point(p.to_array(), color(s, t, up))
                        })
                        .collect()
                })
                .collect()
        };
        let (top, low) = (side(true), side(false));
        let mut quad = |a: u32, b: u32, c: u32, d: u32| {
            self.face(if turned {
                vec![d, c, b, a]
            } else {
                vec![a, b, c, d]
            });
        };
        for i in 0..n {
            for j in 0..m {
                quad(top[i][j], top[i + 1][j], top[i + 1][j + 1], top[i][j + 1]);
                quad(low[i][j + 1], low[i + 1][j + 1], low[i + 1][j], low[i][j]);
            }
            quad(top[i + 1][0], top[i][0], low[i][0], low[i + 1][0]);
            quad(top[i][m], top[i + 1][m], low[i + 1][m], low[i][m]);
        }
        for j in 0..m {
            quad(top[0][j], top[0][j + 1], low[0][j + 1], low[0][j]);
            quad(top[n][j + 1], top[n][j], low[n][j], low[n][j + 1]);
        }
    }
}

/// Colours of a bird.
struct Plumage {
    back: [f64; 3],
    belly: [f64; 3],
    head: [f64; 3],
    beak: [f64; 3],
    tip: [f64; 3],
}

/// Shape of a bird, in shares of its wing span.
struct Shape {
    /// Length of the body without beak and tail, its thickness, and how far the neck reaches on.
    long: f64,
    thick: f64,
    neck: f64,
    beak: f64,
    tail: [f64; 2],
    /// Depth of the wing at its root, where it bends, and near its tip.
    chord: [f64; 3],
    /// How far the bend stands forward and the tip stands back.
    sweep: [f64; 2],
    fingers: bool,
}

fn bird(kind: Kind, color: [f64; 3]) -> Vec<Part> {
    let white = [0.78, 0.77, 0.74];
    let (look, s) = match kind {
        Kind::Gull => (
            Plumage {
                back: color,
                belly: white,
                head: white,
                beak: [0.75, 0.38, 0.03],
                tip: [0.02, 0.02, 0.022],
            },
            Shape {
                long: 0.26,
                thick: 0.05,
                neck: 0.03,
                beak: 0.035,
                tail: [0.10, 0.10],
                chord: [0.13, 0.12, 0.05],
                sweep: [0.05, 0.10],
                fingers: false,
            },
        ),
        Kind::Goose => (
            Plumage {
                back: color,
                belly: mix(color, white, 0.45),
                head: [0.018, 0.016, 0.016],
                beak: [0.02, 0.018, 0.018],
                tip: mix(color, [0.0; 3], 0.75),
            },
            Shape {
                long: 0.30,
                thick: 0.062,
                neck: 0.17,
                beak: 0.03,
                tail: [0.06, 0.09],
                chord: [0.18, 0.16, 0.08],
                sweep: [0.03, 0.05],
                fingers: true,
            },
        ),
        Kind::Crow => (
            Plumage {
                back: color,
                belly: color,
                head: color,
                beak: [0.014, 0.014, 0.016],
                tip: color,
            },
            Shape {
                long: 0.30,
                thick: 0.062,
                neck: 0.035,
                beak: 0.055,
                tail: [0.17, 0.15],
                chord: [0.22, 0.22, 0.13],
                sweep: [0.03, 0.02],
                fingers: true,
            },
        ),
        Kind::Pigeon => (
            Plumage {
                back: color,
                belly: mix(color, white, 0.15),
                head: mix(color, [0.03, 0.06, 0.07], 0.6),
                beak: [0.10, 0.08, 0.08],
                tip: mix(color, [0.01; 3], 0.75),
            },
            Shape {
                long: 0.32,
                thick: 0.085,
                neck: 0.03,
                beak: 0.03,
                tail: [0.15, 0.15],
                chord: [0.21, 0.20, 0.08],
                sweep: [0.05, 0.07],
                fingers: false,
            },
        ),
        _ => (
            Plumage {
                back: color,
                belly: mix(color, white, 0.06),
                head: color,
                beak: [0.35, 0.22, 0.04],
                tip: color,
            },
            Shape {
                long: 0.40,
                thick: 0.085,
                neck: 0.02,
                beak: 0.065,
                tail: [0.15, 0.13],
                chord: [0.22, 0.19, 0.06],
                sweep: [0.04, 0.08],
                fingers: false,
            },
        ),
    };
    let size = kind.habit().size;
    let mut b = Build::default();
    let (back, front) = (-s.long * 0.52, s.long * 0.34);
    let t = s.thick;
    let skull = t * if kind == Kind::Goose { 0.42 } else { 0.62 };
    let throat = t * if kind == Kind::Goose { 0.30 } else { 0.66 };
    let head = front + s.neck + skull * 1.1;
    let rings = [
        [back, 0.01, t * 0.18, t * 0.12],
        [back * 0.72, 0.006, t * 0.55, t * 0.50],
        [back * 0.3, 0.0, t * 0.92, t * 0.92],
        [s.long * 0.06, -0.002, t, t * 1.05],
        [front * 0.6, 0.002, t * 0.9, t * 0.95],
        [front, 0.01, throat * 1.1, throat * 1.1],
        [front + s.neck * 0.6, 0.014, throat * 0.95, throat],
        [head - skull * 0.9, 0.018, skull * 0.88, skull * 0.88],
        [head, 0.021, skull, skull],
        [head + skull * 0.75, 0.018, skull * 0.72, skull * 0.68],
        [head + skull * 1.12, 0.013, skull * 0.3, skull * 0.28],
    ]
    .map(|r| r.map(|v| v * size));
    let (from, to) = (front * 0.9 * size, (front + s.neck * 0.5 + 0.01) * size);
    b.round(&rings, |p, up| {
        let side = mix(look.belly, look.back, soft(-0.15, 0.45, up));
        let mut c = mix(side, look.head, soft(from, to, p.z));
        if kind == Kind::Goose && p.z > (head - skull * 1.2) * size && up < -0.2 {
            c = [0.7, 0.68, 0.64];
        }
        c
    });
    // The beak, its tip a little down.
    let root = head + skull * 0.95;
    let beak = [
        [root, 0.012, skull * 0.34, skull * 0.30],
        [root + s.beak * 0.6, 0.009, skull * 0.20, skull * 0.19],
        [root + s.beak, 0.003, skull * 0.05, skull * 0.05],
    ]
    .map(|r| r.map(|v| v * size));
    b.round(&beak, |_, _| look.beak);
    for x in [-1.0, 1.0] {
        let r = skull * 0.17;
        let eye = [-1.0, -0.5, 0.5, 1.0f64].map(|k| {
            let w = r * (1.02 - k * k).sqrt();
            [head + skull * 0.45 + k * r, 0.026, w, w].map(|v| v * size)
        });
        let first = b.m.positions.len();
        b.round(&eye, |_, _| [0.006, 0.005, 0.005]);
        for p in &mut b.m.positions[first..] {
            p[0] += x * skull * 0.80 * size;
        }
    }
    // The tail spreads like a fan.
    let pale = matches!(kind, Kind::Gull);
    b.blade(
        (4, 6),
        false,
        |i, j| {
            let a = (j - 0.5) * 2.0;
            let wide = t * 0.35 + (s.tail[1] * 0.5 - t * 0.35) * i.powf(0.8);
            let end = s.tail[0] * (1.0 - 0.18 * a * a);
            let z = back * 0.8 - (end + back.abs() * 0.2) * i;
            let y = 0.008 + 0.012 * (1.0 - a * a);
            (
                DVec3::new(a * wide, y, z) * size,
                DVec3::Y * size * (0.004 - 0.002 * i),
            )
        },
        |i, _, _| match kind {
            Kind::Goose if i > 0.3 => [0.02, 0.018, 0.018],
            Kind::Pigeon if i > 0.75 => look.tip,
            _ if pale => white,
            _ => look.back,
        },
    );
    let hinge = DVec3::new(t * 0.62, t * 0.42, s.long * 0.10) * size;
    let bend = 0.45;
    // Half the span, less where it begins.
    let arm = (0.5 - t * 0.62) * if s.fingers { 0.84 } else { 1.0 };
    // The joint lies in the wing, which is arched, not below it.
    let knee = 0.05 * s.chord[1] / 0.2 * 0.8;
    let sheet = |x: f64, outer: bool| -> Mesh {
        let mut b = Build::default();
        let (lo, hi) = if outer {
            (bend, 1.0)
        } else {
            (-0.14, bend + 0.05)
        };
        let at = |i: f64, j: f64| {
            let q = lo + (hi - lo) * i;
            let (edge, chord) = if q < bend {
                let k = (q / bend).max(0.0);
                (
                    s.sweep[0] * soft(0.0, 1.0, k),
                    s.chord[0] + (s.chord[1] - s.chord[0]) * k,
                )
            } else {
                let k = (q - bend) / (1.0 - bend);
                (
                    s.sweep[0] - (s.sweep[0] + s.sweep[1]) * k.powf(1.6),
                    s.chord[1] + (s.chord[2] - s.chord[1]) * k
                        - s.chord[2] * soft(0.75, 1.0, k) * if s.fingers { 0.15 } else { 0.75 },
                )
            };
            // Feathers end in a row of small bows.
            let bows = ((q * 17.0).fract() - 0.5).abs() * 0.035 * soft(0.5, 1.0, j);
            let z = s.chord[0] * 0.42 + edge - chord * (j - bows);
            let y = 0.05 * chord / 0.2 * (PI * j.powf(0.7)).sin();
            let y = y - if outer { knee } else { 0.0 };
            let thick = 0.05 * chord * (1.0 - j).powf(0.7) * (1.0 - 0.6 * q) + 0.0022;
            let out = q * arm - if outer { bend * arm } else { 0.0 };
            let z = z - if outer {
                s.chord[0] * 0.42 + s.sweep[0]
            } else {
                0.0
            };
            (
                DVec3::new(x * out, y, z) * size,
                DVec3::Y * size * thick * if outer { 0.9 } else { 1.0 },
            )
        };
        b.blade((if outer { 12 } else { 9 }, 6), x < 0.0, at, |i, j, up| {
            let q = lo + (hi - lo) * i;
            let under = mix(look.belly, look.back, 0.35);
            let mut c = if up { look.back } else { under };
            match kind {
                Kind::Gull => {
                    if j > 0.8 {
                        c = white;
                    }
                    c = mix(c, look.tip, soft(0.80, 0.86, q));
                }
                Kind::Goose => c = mix(c, look.tip, soft(0.35, 0.7, j)),
                Kind::Pigeon => {
                    let bar = (j - 0.55).abs() < 0.08 || (j - 0.82).abs() < 0.08;
                    if bar && q < 0.5 && up {
                        c = look.tip;
                    }
                    c = mix(c, look.tip, 0.8 * soft(0.75, 1.0, q));
                }
                _ => c = mix(c, c.map(|v| v * 1.9), 0.5 * soft(0.5, 1.0, j)),
            }
            c
        });
        if outer && s.fingers {
            for k in 0..5 {
                let a = (-0.25 + 0.24 * f64::from(k)) + 0.1;
                let long = (0.085 - 0.006 * f64::from(k)) * 1.1;
                let root = at(0.96, 0.1 + 0.2 * f64::from(k)).0 / size;
                let way = DVec3::new(x * a.cos(), 0.05, -a.sin());
                b.blade(
                    (3, 2),
                    x < 0.0,
                    |i, j| {
                        let w = 0.021 * (1.0 - 0.75 * i.powi(3));
                        let p = root
                            + way * long * (i * 1.25 - 0.25)
                            + DVec3::NEG_Z * (j - 0.5) * 2.0 * w;
                        (p * size, DVec3::Y * size * 0.0016)
                    },
                    |_, _, _| look.tip,
                );
            }
        }
        b.m
    };
    let elbow = DVec3::new(bend * arm, knee, s.chord[0] * 0.42 + s.sweep[0]) * size;
    wings(b.m, hinge, elbow, sheet)
}

/// A body with two wings of two parts each.
fn wings(body: Mesh, hinge: DVec3, elbow: DVec3, sheet: impl Fn(f64, bool) -> Mesh) -> Vec<Part> {
    let part = |name, mesh, on, at, turns| Part {
        name,
        mesh,
        on,
        at,
        turns,
    };
    let over = |v: DVec3| DVec3::new(-v.x, v.y, v.z);
    let z = DVec3::Z;
    vec![
        part("", body, None, DVec3::ZERO, (z, 0.0, 0)),
        part("wing_l", sheet(1.0, false), Some(0), hinge, (z, 1.0, 0)),
        part(
            "wing_r",
            sheet(-1.0, false),
            Some(0),
            over(hinge),
            (z, -1.0, 0),
        ),
        part("tip_l", sheet(1.0, true), Some(1), elbow, (z, 1.0, 1)),
        part(
            "tip_r",
            sheet(-1.0, true),
            Some(2),
            over(elbow),
            (z, -1.0, 1),
        ),
    ]
}

fn bat(color: [f64; 3]) -> Vec<Part> {
    let size = Kind::Bat.habit().size;
    let mut b = Build::default();
    let t = 0.055;
    let rings = [
        [-0.13, 0.0, 0.010, 0.008],
        [-0.09, 0.0, t * 0.7, t * 0.6],
        [-0.01, 0.0, t, t * 0.9],
        [0.06, 0.005, t * 0.9, t * 0.9],
        [0.09, 0.012, t * 0.7, t * 0.7],
        [0.125, 0.018, t * 0.72, t * 0.72],
        [0.155, 0.014, t * 0.45, t * 0.42],
        [0.172, 0.008, t * 0.18, t * 0.15],
    ]
    .map(|r| r.map(|v| v * size));
    b.round(&rings, |_, up| {
        mix(color.map(|v| v * 1.6), color, soft(-0.5, 0.5, up))
    });
    for x in [-1.0, 1.0] {
        b.blade(
            (4, 2),
            x < 0.0,
            |i, j| {
                let w = 0.022 * (1.0 - i * i * 0.85);
                let p = DVec3::new(
                    x * (0.026 + 0.012 * i + (j - 0.5) * 1.6 * w),
                    0.04 + 0.065 * i,
                    0.115 - (j - 0.5) * 0.4 * w,
                );
                (p * size, DVec3::new(0.0, 0.0, 0.004) * size)
            },
            |_, _, _| color.map(|v| v * 0.7),
        );
    }
    let hinge = DVec3::new(0.03, 0.02, 0.05) * size;
    let (bend, arm, root) = (0.40, 0.47, 0.09);
    let skin = color.map(|v| v * 0.75);
    let sheet = |x: f64, outer: bool| {
        let mut b = Build::default();
        let (lo, hi) = if outer {
            (bend, 1.0)
        } else {
            (-0.08, bend + 0.03)
        };
        b.blade(
            (if outer { 12 } else { 8 }, 5),
            x < 0.0,
            |i, j| {
                let q = lo + (hi - lo) * i;
                let edge = if q < bend {
                    0.06 * soft(0.0, 1.0, q / bend)
                } else {
                    0.06 - 0.17 * ((q - bend) / (1.0 - bend)).powi(2)
                };
                // The skin hangs in bows between the fingers.
                let bow = (q / bend.min(0.2) * PI).sin().abs();
                let end = -0.15 + 0.10 * q + 0.045 * bow;
                let front = root + edge;
                let back = (root + end).min(front - 0.004);
                let z = front + (back - front) * j - if outer { root + 0.06 } else { 0.0 };
                let out = (q - if outer { bend } else { 0.0 }) * arm;
                let y = 0.018 * (PI * j).sin() * bow;
                let thick = 0.0016 + 0.006 * (1.0 - j).powi(6);
                (DVec3::new(x * out, y, z) * size, DVec3::Y * thick * size)
            },
            |_, j, _| if j < 0.1 { color } else { skin },
        );
        b.m
    };
    let elbow = DVec3::new(bend * arm, 0.0, root + 0.06) * size;
    wings(b.m, hinge, elbow, sheet)
}

fn butterfly(color: [f64; 3]) -> Vec<Part> {
    let size = Kind::Butterfly.habit().size;
    let dark = [0.018, 0.014, 0.012];
    let mut b = Build::default();
    let rings = [
        [-0.22, -0.01, 0.006, 0.006],
        [-0.16, -0.005, 0.016, 0.016],
        [-0.05, 0.0, 0.016, 0.016],
        [-0.01, 0.0, 0.026, 0.028],
        [0.05, 0.0, 0.024, 0.026],
        [0.075, 0.0, 0.016, 0.016],
        [0.10, 0.0, 0.02, 0.02],
        [0.12, 0.0, 0.008, 0.008],
    ]
    .map(|r| r.map(|v| v * size));
    b.round(&rings, |_, _| dark);
    for x in [-1.0, 1.0] {
        b.blade(
            (4, 1),
            x < 0.0,
            |i, j| {
                let p = DVec3::new(
                    x * (0.008 + 0.055 * i) + (j - 0.5) * 0.005,
                    0.015 + 0.03 * i,
                    0.11 + 0.11 * i,
                );
                (p * size, DVec3::Y * 0.0025 * size)
            },
            |_, _, _| dark,
        );
    }
    // Two wings a side: round the root from angle to angle, so far out.
    let sheet = |x: f64| {
        let mut b = Build::default();
        for (from, to, rise, far) in [
            (-12.0, 58.0, 0.002, [0.38, 0.50]),
            (-82.0, 2.0, 0.0, [0.34, 0.33]),
        ] {
            b.blade(
                (8, 12),
                x < 0.0,
                |i, j| {
                    let a = (to + (from - to) * j) * PI / 180.0;
                    let round = (PI * (0.06 + 0.88 * j)).sin().powf(0.45);
                    let r =
                        (far[1] + (far[0] - far[1]) * j) * round * (1.0 + 0.02 * (j * 40.0).sin());
                    let p = DVec3::new(
                        x * a.cos() * r * i,
                        rise + 0.012 * (PI * i).sin(),
                        a.sin() * r * i,
                    );
                    (p * size, DVec3::Y * size * 0.0018)
                },
                |i, j, _| {
                    let rim = soft(0.76, 0.84, i);
                    let veins = (j * 6.0).fract();
                    let c = if veins < 0.09 {
                        mix(color, dark, 0.8)
                    } else {
                        color
                    };
                    let dot = i > 0.84 && i < 0.96 && (j * 12.0 + 0.5) as i32 % 2 == 0;
                    if dot {
                        [0.8, 0.78, 0.7]
                    } else {
                        mix(c, dark, rim.max(1.0 - soft(0.04, 0.16, i)))
                    }
                },
            );
        }
        b.m
    };
    let part = |name, mesh, on, at, side| Part {
        name,
        mesh,
        on,
        at,
        turns: (DVec3::Z, side, 0),
    };
    let at = DVec3::new(0.014, 0.012, 0.02) * size;
    let over = DVec3::new(-at.x, at.y, at.z);
    vec![
        part("", b.m, None, DVec3::ZERO, 0.0),
        part("wing_l", sheet(1.0), Some(0), at, 1.0),
        part("wing_r", sheet(-1.0), Some(0), over, -1.0),
    ]
}

fn fish(color: [f64; 3]) -> Vec<Part> {
    let size = Kind::Fish.habit().size;
    let pale = mix([0.74, 0.75, 0.75], color, 0.25);
    let paint = |p: DVec3, up: f64| {
        let base = mix(pale, color, soft(-0.1, 0.55, up));
        // A bright band along the side.
        let band = (1.0 - ((up - 0.28) / 0.16).abs()).clamp(0.0, 1.0);
        let shine = mix(color, [0.9, 0.85, 0.5], 0.55);
        mix(base, shine, if p.z < 0.3 * size { band } else { 0.0 })
    };
    let fin = |b: &mut Build, pts: [[f64; 2]; 4], x: f64| {
        // In the middle plane: root front, root back, tip back, tip front as [z, y].
        let c = mix(color, pale, 0.3);
        b.blade(
            (5, 4),
            false,
            |i, j| {
                let l = |a: [f64; 2], b: [f64; 2]| {
                    let t = j;
                    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
                };
                let (r, t) = (l(pts[0], pts[1]), l(pts[3], pts[2]));
                let q = [r[0] + (t[0] - r[0]) * i, r[1] + (t[1] - r[1]) * i];
                (
                    DVec3::new(x, q[1], q[0]) * size,
                    DVec3::X * size * (0.005 - 0.0035 * i),
                )
            },
            |i, _, _| mix(c, color, i * 0.6),
        );
    };
    let hinge = -0.10;
    let mut b = Build::default();
    let rings = [
        [hinge - 0.06, 0.0, 0.030, 0.075],
        [hinge, 0.0, 0.043, 0.105],
        [0.05, 0.0, 0.056, 0.13],
        [0.18, -0.002, 0.058, 0.13],
        [0.30, -0.006, 0.050, 0.105],
        [0.40, -0.012, 0.034, 0.068],
        [0.47, -0.016, 0.018, 0.032],
        [0.49, -0.017, 0.007, 0.012],
    ]
    .map(|r| r.map(|v| v * size));
    b.round(&rings, paint);
    fin(
        &mut b,
        [[0.16, 0.11], [-0.12, 0.085], [-0.15, 0.15], [0.02, 0.20]],
        0.0,
    );
    fin(
        &mut b,
        [[0.14, -0.11], [0.06, -0.11], [0.0, -0.18], [0.03, -0.19]],
        0.0,
    );
    for x in [-1.0, 1.0] {
        fin(
            &mut b,
            [[0.23, -0.03], [0.21, -0.06], [0.10, -0.08], [0.11, -0.03]],
            x * 0.06,
        );
        let eye = [-1.0, -0.6, 0.0, 0.6, 1.0f64].map(|k| {
            let w = 0.018 * (1.02 - k * k).sqrt();
            [0.37 + k * 0.018, 0.012, w * 0.5, w].map(|v| v * size)
        });
        let first = b.m.positions.len();
        b.round(&eye, |_, _| [0.006, 0.006, 0.007]);
        for p in &mut b.m.positions[first..] {
            p[0] += x * 0.036 * size;
        }
    }
    let mut r = Build::default();
    let rings = [
        [-0.30, 0.0, 0.006, 0.022],
        [-0.24, 0.0, 0.012, 0.030],
        [-0.14, 0.0, 0.026, 0.058],
        [-0.05, 0.0, 0.036, 0.088],
        [0.0, 0.0, 0.041, 0.101],
    ]
    .map(|r| r.map(|v| v * size));
    r.round(&rings, paint);
    fin(
        &mut r,
        [[-0.25, 0.022], [-0.28, 0.0], [-0.33, 0.0], [-0.41, 0.14]],
        0.0,
    );
    fin(
        &mut r,
        [[-0.28, 0.0], [-0.25, -0.022], [-0.41, -0.14], [-0.33, 0.0]],
        0.0,
    );
    fin(
        &mut r,
        [
            [-0.02, -0.075],
            [-0.14, -0.045],
            [-0.18, -0.10],
            [-0.10, -0.14],
        ],
        0.0,
    );
    vec![
        Part {
            name: "",
            mesh: b.m,
            on: None,
            at: DVec3::ZERO,
            turns: (DVec3::Y, 0.0, 0),
        },
        Part {
            name: "tail",
            mesh: r.m,
            on: Some(0),
            at: DVec3::new(0.0, 0.0, hinge * size),
            turns: (DVec3::Y, 1.0, 0),
        },
    ]
}

/// The body, facing +Z, as large as its habit says.
pub fn body(kind: Kind, color: [f64; 3]) -> Vec<Part> {
    match kind {
        Kind::Bat => bat(color),
        Kind::Butterfly => butterfly(color),
        Kind::Fish => fish(color),
        _ => bird(kind, color),
    }
}

/// Two thin legs with toes, which hang down from the body.
pub fn legs(kind: Kind) -> Vec<Part> {
    let size = kind.habit().size;
    let Some(s) = Stance::of(kind, size) else {
        return Vec::new();
    };
    let (color, wide, toe) = match kind {
        Kind::Pigeon => ([0.42, 0.10, 0.08], 0.035, 0.050),
        Kind::Crow => ([0.012, 0.012, 0.014], 0.030, 0.055),
        Kind::Gull => ([0.62, 0.36, 0.26], 0.025, 0.040),
        Kind::Goose => ([0.05, 0.045, 0.045], 0.032, 0.050),
        Kind::Butterfly => ([0.018, 0.014, 0.012], 0.010, 0.010),
        _ => ([0.28, 0.14, 0.07], 0.035, 0.060),
    };
    let leg = |x: f64| {
        let mut b = Build::default();
        let r = 0.0055 * size;
        let foot = DVec3::NEG_Y * (s.leg - r);
        b.stick(DVec3::ZERO, foot, [r * 2.2, r], color);
        for a in [-0.6, 0.0, 0.6, PI] {
            let way = DVec3::new(f64::sin(a) + 0.1 * x, 0.0, f64::cos(a));
            let long = toe * size * if a == PI { 0.6 } else { 1.0 };
            b.stick(
                foot,
                foot + way * long - DVec3::Y * r * 0.4,
                [r, r * 0.6],
                color,
            );
        }
        b.m
    };
    let part = |name, x: f64| Part {
        name,
        mesh: leg(x),
        on: Some(0),
        at: s.hip + DVec3::X * x * wide * size,
        turns: (DVec3::X, 0.0, 0),
    };
    vec![part("leg_l", 1.0), part("leg_r", -1.0)]
}

/// Where the flock as a whole wants to be.
pub enum Goal {
    /// About here, within a box of this size.
    Roam { at: DVec3, room: DVec3 },
    /// Along these places, evenly `step` metres apart.
    Path { points: Vec<DVec3>, step: f64 },
    /// At one place for every frame, such as a boat.
    Follow(Vec<DVec3>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Loose,
    V,
    Line,
}

/// What is in the way, as triangles.
pub struct Solid {
    tree: Bvh,
    normals: Vec<DVec3>,
}

impl Solid {
    pub fn new(all: &[[DVec3; 3]]) -> Solid {
        let tri = |t: &[DVec3; 3]| {
            let [a, b, c] = t.map(|v| v.as_vec3());
            Tri::new(a, b, c)
        };
        let normal = |[a, b, c]: &[DVec3; 3]| (*b - *a).cross(*c - *a).normalize_or_zero();
        Solid {
            tree: Bvh::new(&all.iter().map(tri).collect::<Vec<_>>()),
            normals: all.iter().map(normal).collect(),
        }
    }

    /// How far it is to the first triangle that way, and which it is.
    pub fn hit(&self, from: DVec3, way: DVec3, far: f64) -> Option<(f64, usize)> {
        let (from, way) = (from.as_vec3(), way.as_vec3());
        let hit = self.tree.trace(from, way, far as f32, false, |_| true)?;
        Some((f64::from(hit.t), hit.tri as usize))
    }
}

pub struct Flock<'a> {
    pub habit: Habit,
    /// False for a fish, whose tail goes from side to side.
    pub flies: bool,
    pub count: usize,
    pub order: Order,
    pub goal: Goal,
    /// What is in the way.
    pub solid: Option<&'a Solid>,
    /// What they keep away from, a place for every frame, and how far.
    pub fear: Vec<(Vec<DVec3>, f64)>,
    /// Where and when they sit.
    pub rest: Option<Rest>,
    pub frames: usize,
    pub fps: f64,
    pub seed: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct State {
    pub at: DVec3,
    pub turn: DQuat,
    /// Degrees: wings up, or the tail to the side; and their outer part beyond.
    pub swing: [f64; 2],
    /// How far the wings are folded, 0..1.
    pub fold: f64,
    /// How far the legs are out, 0..1, and how far they turn to hang down, radians.
    pub legs: [f64; 2],
}

/// What one of them is about.
#[derive(Debug, Clone, Copy)]
enum Now {
    Fly,
    /// On its way to its seat, since then.
    Come(f64),
    Land(f64, Landing),
    Sit,
    Leave(f64),
}

/// The flock in between two steps.
struct Crowd {
    at: Vec<DVec3>,
    speed: Vec<DVec3>,
    /// Where those go who are about to sit.
    aim: Vec<Option<DVec3>>,
    /// Who is in the air with the others.
    flies: Vec<bool>,
}

fn nth(all: &[DVec3], t: f64) -> DVec3 {
    let t = t.clamp(0.0, all.len() as f64 - 1.0);
    let k = (t as usize).min(all.len().saturating_sub(2));
    let b = all[(k + 1).min(all.len() - 1)];
    all[k].lerp(b, t - k as f64)
}

impl Flock<'_> {
    fn rand(&self, i: usize, k: i64) -> f64 {
        random([i as i64, k, 51], self.seed)
    }

    /// A slow wave of its own for everyone, -1..1.
    fn wave(&self, i: usize, k: i64, t: f64) -> f64 {
        let a = self.rand(i, k) * TAU;
        let f = 0.7 + 0.6 * self.rand(i, k + 1);
        0.6 * (t * f + a).sin() + 0.4 * (t * f * 2.17 + a * 3.0).sin()
    }

    /// Where the flock wants to be after `t` seconds, for those who keep in line at a place of
    /// the way, not only about it.
    fn goal(&self, t: f64) -> DVec3 {
        let v = self.habit.speed;
        match &self.goal {
            Goal::Follow(all) if t < 0.0 => {
                // It comes along already.
                let k = (all.len() - 1).min(10);
                all[0] + (all[k] - all[0]) * (t * self.fps / (k as f64).max(1.0))
            }
            Goal::Follow(all) => nth(all, t * self.fps),
            Goal::Path { points, step } => {
                let s = v * t / step;
                let last = points.len() - 1;
                if s < 0.0 {
                    points[0] + (points[0] - points[1]) * -s
                } else if s > last as f64 {
                    points[last] + (points[last] - points[last - 1]) * (s - last as f64)
                } else {
                    nth(points, s)
                }
            }
            Goal::Roam { at, room } => {
                let wide = room.x.min(room.z).max(1e-6);
                let a = self.rand(0, 90) * TAU;
                if self.order != Order::Loose {
                    let r = wide * 0.5;
                    let (s, c) = (a + v * t / r).sin_cos();
                    return *at + DVec3::new(r * c, 0.0, r * s);
                }
                // So fast that they can just keep up.
                let w = 0.8 * v / (wide * 0.32);
                let g = |f: f64, k: i64| (w * f * t + self.rand(1, k) * TAU).sin();
                *at + DVec3::new(
                    room.x * 0.32 * (0.8 * g(1.0, 91) + 0.2 * g(1.9, 92)),
                    room.y * 0.28 * g(0.73, 93),
                    room.z * 0.32 * (0.8 * g(0.81, 94) + 0.2 * g(1.7, 95)),
                )
            }
        }
    }

    /// The way ahead at a time, level.
    fn way(&self, t: f64) -> DVec3 {
        let d = self.goal(t + 0.2) - self.goal(t - 0.2);
        DVec3::new(d.x, 0.0, d.z).normalize_or(DVec3::Z)
    }

    /// The place of one that keeps in line: on the way where the first was a little earlier.
    fn slot(&self, i: usize, t: f64) -> DVec3 {
        let gap = self.habit.size * self.habit.gap;
        let row = i.div_ceil(2) as f64;
        let (behind, side) = match self.order {
            Order::V => (
                row * gap * 0.85,
                row * gap * if i % 2 == 1 { 1.0 } else { -1.0 },
            ),
            _ => (i as f64 * gap * 1.3, 0.0),
        };
        let then = t - behind / self.habit.speed;
        let right = self.way(then).cross(DVec3::Y);
        let own = DVec3::new(
            self.wave(i, 20, t),
            self.wave(i, 22, t),
            self.wave(i, 24, t),
        );
        self.goal(then) + right * side + own * gap * 0.10
    }

    /// How far it is free to go, up to `far`.
    fn free(&self, from: DVec3, way: DVec3, far: f64) -> Option<(f64, usize)> {
        self.solid?.hit(from, way, far)
    }

    /// The way nearest to the one it goes that is open.
    fn open(&self, from: DVec3, way: DVec3, far: f64) -> Option<DVec3> {
        let side = way.any_orthonormal_vector();
        let over = way.cross(side);
        let mut best = (0.0, None);
        for k in 1..60 {
            let (s, c) = (0.05 + 2.4 * f64::from(k) / 60.0).sin_cos();
            let (b, a) = (f64::from(k) * 2.399_963).sin_cos();
            let d = way * c + (side * a + over * b) * s;
            match self.free(from, d, far) {
                None => return Some(d),
                Some((t, _)) if t > best.0 => best = (t, Some(d)),
                _ => {}
            }
        }
        best.1
    }

    /// Where each one is in every frame.
    pub fn run(&self) -> Vec<Vec<State>> {
        let h = &self.habit;
        let n = self.count;
        let gap = h.gap * h.size;
        let per = (30.0 / self.fps).ceil().max(1.0) as usize;
        let dt = 1.0 / (self.fps * per as f64);
        let early = if matches!(self.goal, Goal::Roam { .. }) {
            4.0
        } else {
            1.5
        };
        let warm = (early * self.fps).round() as usize * per;
        let start = -(warm as f64) * dt;
        let ball = gap * (n as f64).cbrt() * 0.62;
        let flat = if self.flies { 0.45 } else { 0.6 };
        let margin = h.size * 0.6;
        let v = h.speed;

        let heading = self.way(start);
        let first = self.goal(start);
        let mut at: Vec<DVec3> = Vec::with_capacity(n);
        for i in 0..n {
            if self.order != Order::Loose {
                at.push(self.slot(i, start));
                continue;
            }
            let r = [0, 1, 2].map(|k| self.rand(i, k));
            let z = 1.0 - 2.0 * r[0];
            let (s, c) = (r[1] * TAU).sin_cos();
            let w = (1.0 - z * z).sqrt();
            let p = DVec3::new(w * c, z * flat, w * s) * ball * 1.2 * r[2].cbrt();
            // Not behind a wall: as far as one can see from the middle.
            let way = p.normalize_or(DVec3::X);
            let far = match self.free(first, way, p.length() + margin) {
                Some((t, _)) => (t - margin).max(0.0).min(p.length()),
                None => p.length(),
            };
            at.push(first + way * far);
        }
        let mut speed: Vec<DVec3> = (0..n).map(|_| heading * v).collect();
        let mut lean = vec![0.0f64; n];
        let mut beat: Vec<f64> = (0..n).map(|i| self.rand(i, 5) * TAU).collect();
        let mut works = vec![1.0f64; n];
        let rest = self.rest.as_ref();
        let seat = |i: usize| rest.and_then(|r| r.seats.get(i));
        let mut now = vec![Now::Fly; n];
        let mut fold = vec![0.0f64; n];
        // When each leaves, if it does.
        let mut leave: Vec<f64> = (0..n)
            .map(|i| {
                let late = self.rand(i, 60) * 0.7;
                rest.and_then(|r| r.until)
                    .map_or(f64::INFINITY, |u| u + late)
            })
            .collect();
        let sits = rest.is_some_and(|r| r.from.is_none());
        if sits {
            for i in 0..n {
                if let (Some(s), Some(r)) = (seat(i), rest) {
                    at[i] = r.stance.over(s.at, s.yaw, r.stance.pitch).0;
                    speed[i] = DVec3::ZERO;
                    now[i] = Now::Sit;
                    (works[i], fold[i]) = (0.0, 1.0);
                }
            }
        }
        // The way of the flock stands still while most of them sit.
        let waits = matches!(self.goal, Goal::Path { .. });
        let mut clock = if sits && waits { 0.0 } else { start };
        let mut out = Vec::with_capacity(self.frames);
        for step in 0..=warm + (self.frames - 1) * per {
            let t = start + step as f64 * dt;
            if step >= warm && (step - warm).is_multiple_of(per) {
                out.push(
                    (0..n)
                        .map(|i| {
                            let s = self.show(at[i], speed[i], lean[i], beat[i], works[i], t);
                            match (seat(i), rest) {
                                (Some(q), Some(r)) => {
                                    self.posed(s, i, (t, now[i], fold[i]), (q, &r.stance))
                                }
                                _ => s,
                            }
                        })
                        .collect(),
                );
            }
            if let Some(r) = rest {
                self.change(r, t, &mut now, &mut leave, (&mut at, &mut speed));
            }
            let down = now
                .iter()
                .filter(|w| !matches!(w, Now::Fly | Now::Leave(_)));
            if !waits || down.count() * 2 <= n {
                clock += dt;
            }
            let crowd = Crowd {
                aim: (0..n)
                    .map(|i| match (now[i], seat(i)) {
                        (Now::Come(_), Some(s)) => {
                            let d = s.at.distance(at[i]);
                            Some(s.at + DVec3::Y * 0.25 * d)
                        }
                        _ => None,
                    })
                    .collect(),
                flies: now
                    .iter()
                    .map(|w| !matches!(w, Now::Sit | Now::Land(..)))
                    .collect(),
                at,
                speed,
            };
            let pulls: Vec<(DVec3, f64)> = crate::par::map(n, |i| {
                if crowd.flies[i] {
                    self.pull(i, (t, clock), ball * 1.3, &crowd)
                } else {
                    (DVec3::ZERO, 1.0)
                }
            });
            (at, speed) = (crowd.at, crowd.speed);
            for (i, (mut pull, mut hurry)) in pulls.into_iter().enumerate() {
                // Up and away, quickly.
                let mut young = 1.0;
                match now[i] {
                    Now::Sit => {
                        fold[i] = (fold[i] + dt / 0.35).min(1.0);
                        works[i] *= (1.0 - 9.0 * dt).max(0.0);
                        lean[i] = 0.0;
                        continue;
                    }
                    Now::Land(since, way) => {
                        (at[i], speed[i]) = way.at(t + dt - since);
                        works[i] += (1.0 - works[i]) * (7.0 * dt).min(1.0);
                        beat[i] += TAU * h.beat * dt * 1.15;
                        lean[i] *= (1.0 - 4.0 * dt).max(0.0);
                        continue;
                    }
                    Now::Leave(since) => {
                        fold[i] = (fold[i] - dt / 0.18).max(0.0);
                        works[i] = 1.0;
                        young = ((t - since) / 1.2).clamp(0.0, 1.0);
                        hurry = hurry.max(1.5);
                    }
                    _ => {}
                }
                let most = h.turn * hurry;
                if pull.length() > most {
                    pull *= most / pull.length();
                }
                let old = speed[i];
                let mut new = old + pull * dt;
                // Neither too slow nor too fast, nor too steep.
                let fast = new.length().max(1e-9);
                let own = v * (1.0 + 0.10 * self.wave(i, 30, t));
                let wish = own * hurry.min(1.6);
                new *= (fast + (wish - fast) * (1.5 * dt).min(1.0))
                    .clamp(0.55 * v * young, 1.9 * v)
                    / fast;
                let climb = h.climb + (75.0 - h.climb).max(0.0) * (1.0 - young);
                let steep = climb.to_radians().sin() * new.length();
                if new.y.abs() > steep {
                    let flat = DVec3::new(new.x, 0.0, new.z).normalize_or(heading);
                    let level = (new.length_squared() - steep * steep).sqrt();
                    new = flat * level + DVec3::Y * steep * new.y.signum();
                }
                let (p, new) = self.step(at[i], new, dt, margin);
                // Leans as its turn asks for.
                let level = DVec3::new(new.x, 0.0, new.z).normalize_or(DVec3::Z);
                let aside = (new - old).dot(level.cross(DVec3::Y)) / dt;
                let limit = h.lean.to_radians();
                let want = (aside / 9.81 * if self.flies { 1.0 } else { 2.0 })
                    .atan()
                    .clamp(-limit, limit);
                lean[i] += (want - lean[i]) * (6.0 * dt).min(1.0);
                // Wings work when it climbs or hurries, else it may glide.
                let climbs = new.y / new.length().max(1e-9) > 0.12 || hurry > 1.1;
                let slow = (t * 0.45 * (0.8 + 0.4 * self.rand(i, 41)) + self.rand(i, 40) * 9.0)
                    .rem_euclid(1.0);
                let want = if slow < h.glide && !climbs { 0.0 } else { 1.0 };
                works[i] += (want - works[i]) * (7.0 * dt).min(1.0);
                let pace = if self.flies { 1.0 } else { new.length() / v };
                beat[i] +=
                    TAU * h.beat * dt * pace * (0.92 + 0.16 * self.rand(i, 42)) * hurry.sqrt();
                at[i] = p;
                speed[i] = new;
            }
        }
        out
    }

    /// Who comes down, lands, sits and leaves.
    fn change(
        &self,
        r: &Rest,
        t: f64,
        now: &mut [Now],
        leave: &mut [f64],
        (at, speed): (&mut [DVec3], &mut [DVec3]),
    ) {
        let h = &self.habit;
        let v = h.speed;
        let many = r.seats.len().min(self.count);
        let scare = |p: DVec3| {
            let near = self.fear.iter().map(|(places, _)| {
                let d = p - nth(places, t * self.fps);
                (d.length(), d)
            });
            near.min_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|a| a.0 < r.shy)
        };
        for i in 0..many {
            let seat = &r.seats[i];
            let sits = r.stance.over(seat.at, seat.yaw, r.stance.pitch).0;
            match now[i] {
                Now::Fly => {
                    let late = 1.6 * self.rand(i, 61);
                    let due = r.from.is_some_and(|f| t >= f + late);
                    if due && t + 1.5 < leave[i] {
                        now[i] = Now::Come(t);
                    }
                }
                Now::Come(since) => {
                    if t >= leave[i] || scare(seat.at).is_some() {
                        leave[i] = f64::NEG_INFINITY;
                        now[i] = Now::Fly;
                        continue;
                    }
                    let d = sits - at[i];
                    let far = (1.6 * v).max(1.2 * (v * v / h.turn * 1.6 + h.size));
                    let ahead = d.normalize_or_zero().dot(speed[i].normalize_or_zero());
                    // The longer it takes, the less it minds a tight turn or a long way.
                    let late = t - since;
                    if d.length() < far * (1.0 + 0.4 * late) && ahead > 0.3 - 0.2 * late {
                        let way = d.normalize_or(DVec3::NEG_Y);
                        let to = d.length() - 0.3 * h.size;
                        if self.free(at[i], way, to).is_none() {
                            now[i] = Now::Land(t, Landing::new(at[i], speed[i], sits, h.size));
                        }
                    }
                }
                Now::Land(since, way) => {
                    if t - since >= way.long {
                        (at[i], speed[i]) = (sits, DVec3::ZERO);
                        now[i] = Now::Sit;
                    }
                }
                Now::Sit => {
                    let fright = scare(at[i]);
                    if fright.is_some() {
                        // The others go when they see it go.
                        for j in 0..many {
                            let wave = at[j].distance(at[i]) / 14.0 + 0.3 * self.rand(j, 62);
                            if matches!(now[j], Now::Sit) {
                                leave[j] = leave[j].min(t + wave);
                            }
                        }
                    } else if t < leave[i] {
                        continue;
                    }
                    let away = fright.map_or(DVec3::ZERO, |f| f.1.normalize_or_zero());
                    let ahead = DVec3::new(seat.yaw.sin(), 0.0, seat.yaw.cos());
                    let side = self.rand(i, 63) * TAU;
                    let own = DVec3::new(side.cos(), 0.0, side.sin());
                    let way = ahead + away * 1.5 + own * 0.5;
                    let way = DVec3::new(way.x, 0.0, way.z).normalize_or(ahead);
                    speed[i] = (way * 0.45 + DVec3::Y * 0.5) * v * 0.6;
                    leave[i] = f64::NEG_INFINITY;
                    now[i] = Now::Leave(t);
                }
                Now::Leave(since) => {
                    if t - since > 1.5 {
                        now[i] = Now::Fly;
                    }
                }
            }
        }
    }

    /// As it lands, sits or leaves, in place of how it flies.
    fn posed(
        &self,
        s: State,
        i: usize,
        (t, now, fold): (f64, Now, f64),
        (seat, stance): (&Seat, &Stance),
    ) -> State {
        let yaw_of = |q: DQuat| {
            let z = q * DVec3::Z;
            z.x.atan2(z.z)
        };
        let (yaw, pitch) = idle(stance, seat, i, t, self.seed);
        // How much of it is the seat's, the way it looks, and how far the legs are out.
        let (much, yaw, pitch, legs) = match now {
            Now::Land(since, way) => {
                let x = (t - since) / way.long;
                let was = yaw_of(s.turn);
                let d = (yaw - was + PI).rem_euclid(TAU) - PI;
                let rear = 0.75 * soft(0.45, 0.75, x) * (1.0 - soft(0.9, 1.0, x));
                let pitch = pitch * soft(0.85, 1.0, x) + rear;
                (
                    soft(0.3, 0.7, x),
                    was + d * soft(0.6, 1.0, x),
                    pitch,
                    soft(0.4, 0.75, x),
                )
            }
            Now::Sit => (1.0, yaw, pitch, 1.0),
            Now::Leave(since) => {
                let x = soft(0.0, 0.4, t - since);
                (1.0 - x, yaw, pitch, 1.0 - soft(0.1, 0.7, t - since))
            }
            _ => (0.0, yaw, pitch, 0.0),
        };
        let mut out = s;
        if much > 0.0 {
            let (at, turn) = stance.over(seat.at, yaw, pitch);
            out.turn = s.turn.slerp(turn, much).normalize();
            if matches!(now, Now::Sit) {
                out.at = at;
            }
        }
        out.fold = soft(0.0, 1.0, fold);
        let nose = (out.turn * DVec3::Z).y.clamp(-1.0, 1.0).asin();
        out.legs = [legs, nose];
        out
    }

    /// What draws one of them where, and how hard it tries.
    fn pull(&self, i: usize, (t, clock): (f64, f64), ball: f64, all: &Crowd) -> (DVec3, f64) {
        let h = &self.habit;
        let (at, speed) = (&all.at, &all.speed);
        let aim = all.aim[i];
        let (p, me, v) = (at[i], speed[i], h.speed);
        let gap = h.gap * h.size;
        let mut pull = DVec3::ZERO;
        let mut hurry = 1.0f64;
        if self.order == Order::Loose || aim.is_some() {
            let far = gap * 3.2;
            let (mut ways, mut middle, mut sum) = (DVec3::ZERO, DVec3::ZERO, 0.0);
            for (j, q) in at.iter().enumerate() {
                let d = *q - p;
                let r = d.length();
                if j == i || r > far || !all.flies[j] {
                    continue;
                }
                if r < gap {
                    let away = if r > 1e-9 {
                        -d / r
                    } else {
                        DVec3::new((i % 2) as f64 - 0.5, 0.3, 0.1)
                    };
                    pull += away * h.turn * 1.8 * (gap / r.max(gap * 0.15) - 1.0);
                }
                let w = 1.0 - r / far;
                ways += speed[j] * w;
                middle += d * w;
                sum += w;
            }
            if let Some(to) = aim {
                let d = (to - p).normalize_or(DVec3::NEG_Y);
                pull = pull * 0.4 + (d * v - me) * 2.5;
            } else {
                if sum > 0.0 {
                    let like = if let Goal::Follow(_) = self.goal {
                        0.4
                    } else {
                        2.2
                    };
                    pull += (ways / sum - me) * like * (1.0 - 0.7 * h.wander);
                    pull += middle / sum / far * h.turn * 0.5;
                }
                // Some ahead, some behind: it draws out along its way, now more, now less.
                let long = match self.goal {
                    Goal::Follow(_) => 0.0,
                    _ => ball / v * (1.1 + 0.6 * (t * 0.5).sin()),
                };
                let goal = self.goal(clock + 0.3 + (self.rand(i, 50) * 2.0 - 1.0) * long);
                let d = goal - p;
                let r = d.length() / ball.max(1e-9);
                if let Goal::Follow(_) = self.goal {
                    // With it, and about it.
                    let with = (self.goal(clock + 0.2) - self.goal(clock - 0.2)) / 0.4;
                    let wish = with + d / ball.max(1e-9) * v;
                    pull += (wish.clamp_length_max(1.6 * v) - me) * 1.6;
                } else {
                    pull += (d.normalize_or_zero() * v - me * 0.4)
                        * (0.25 + 1.3 * (r - 0.5).clamp(0.0, 2.0));
                }
                if r > 1.5 {
                    hurry = (0.7 + r * 0.2).min(1.5);
                }
                let own = DVec3::new(
                    self.wave(i, 10, t * 1.6),
                    0.7 * self.wave(i, 12, t * 1.6),
                    self.wave(i, 14, t * 1.6),
                );
                pull += own * h.turn * 0.9 * h.wander;
            }
        } else {
            let (to, next) = (self.slot(i, clock), self.slot(i, clock + 0.1));
            let off = to - p;
            pull += off * 6.0 + ((next - to) / 0.1 - me) * 4.0;
            hurry = (next - to).length() / 0.1 / v;
            hurry = (hurry + off.dot(me.normalize_or_zero()) * 0.5 / gap).clamp(0.7, 1.5);
        }
        if let (Goal::Roam { at, room }, None) = (&self.goal, aim) {
            let d = p - *at;
            for k in 0..3 {
                let out = d[k].abs() - room[k] * 0.42;
                if out > 0.0 {
                    pull[k] -= d[k].signum() * h.turn * (out / (room[k] * 0.08)).min(2.0);
                }
            }
        }
        for (places, far) in &self.fear {
            let d = p - nth(places, t * self.fps);
            let r = d.length();
            // Those who come down let it come nearer.
            let calm = self.rest.as_ref().filter(|_| aim.is_some());
            let far = calm.map_or(*far, |c| c.shy.min(*far));
            if r < far {
                let near = 1.0 - r / far;
                pull += d.normalize_or(DVec3::Y) * h.turn * 5.0 * near.sqrt();
                hurry = hurry.max(1.0 + 0.9 * near.sqrt());
            }
        }
        // Something ahead comes before all else.
        let fast = me.length().max(1e-9);
        let way = me / fast;
        let far = (fast * fast / h.turn * 1.6).max(fast * 0.5) + h.size;
        if let Some((near, _)) = self.free(p, way, far) {
            if let Some(d) = self.open(p, way, far) {
                let most = h.turn * hurry;
                let pull = pull.clamp_length_max(most) * (near / far);
                let turn = (d * fast - me).normalize_or_zero();
                return (
                    pull + turn * most * 2.5,
                    hurry.max(1.0 + 1.5 * (1.0 - near / far)),
                );
            }
        }
        (pull, hurry)
    }

    /// One step on, never through anything: along it instead.
    fn step(&self, from: DVec3, speed: DVec3, dt: f64, margin: f64) -> (DVec3, DVec3) {
        let (mut p, mut v) = (from, speed);
        let Some(solid) = self.solid else {
            return (p + v * dt, v);
        };
        for side in [
            DVec3::NEG_Y,
            DVec3::Y,
            DVec3::X,
            DVec3::NEG_X,
            DVec3::Z,
            DVec3::NEG_Z,
        ] {
            if let Some((t, _)) = self.free(from, side, margin) {
                v -= side * (v.dot(side).max(0.0) + (margin - t) * 2.0);
            }
        }
        let mut left = dt;
        for _ in 0..3 {
            let long = v.length() * left;
            if long < 1e-12 {
                break;
            }
            let way = v / v.length();
            let close = margin * 0.25;
            let Some((t, tri)) = self.free(p, way, long + close) else {
                return (p + v * left, v);
            };
            let n = solid.normals[tri].normalize_or(-way);
            let n = if n.dot(way) > 0.0 { -n } else { n };
            let go = (t - close).clamp(0.0, long);
            p += way * go;
            left *= 1.0 - go / long;
            v -= n * v.dot(n) * 1.02;
        }
        (p, v)
    }

    fn show(&self, at: DVec3, v: DVec3, lean: f64, beat: f64, works: f64, t: f64) -> State {
        let h = &self.habit;
        let z = v.normalize_or(DVec3::Z);
        let x = DVec3::Y.cross(z).normalize_or(DVec3::X);
        let flat = DQuat::from_mat3(&DMat3::from_cols(x, z.cross(x), z));
        let (s, late) = (beat.sin(), (beat - 0.9).sin());
        let w = |k: usize, s: f64| h.rest[k] * (1.0 - works) + h.swing[k] * s * works;
        if self.flies {
            // The body rises as the wings go down.
            let lift = -beat.sin() * 0.022 * h.size * works;
            let up = if h.swing[1] == 0.0 { 18.0f64 } else { 0.0 };
            let beats = [
                w(0, s) + 6.0 * works,
                w(1, late) - 5.0 * works * (1.0 + s) * 0.5,
            ];
            State {
                at: at + DVec3::Y * lift,
                turn: (flat
                    * DQuat::from_rotation_z(lean)
                    * DQuat::from_rotation_x(-up.to_radians()))
                .normalize(),
                swing: beats,
                fold: 0.0,
                legs: [0.0; 2],
            }
        } else {
            let hard = (v.length() / h.speed).clamp(0.5, 1.5);
            let bend = h.swing[0] * (0.35 + 0.65 * works) * hard;
            let sway = -0.28 * bend * (beat - 0.6).sin();
            let drift = DVec3::Y * 0.01 * h.size * (t * 2.0 + beat * 0.1).sin();
            State {
                at: at + drift,
                turn: (flat
                    * DQuat::from_rotation_z(lean)
                    * DQuat::from_rotation_y(sway.to_radians()))
                .normalize(),
                swing: [bend * s, 0.0],
                fold: 0.0,
                legs: [0.0; 2],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Kind; 8] = [
        Kind::Bird,
        Kind::Pigeon,
        Kind::Crow,
        Kind::Gull,
        Kind::Goose,
        Kind::Bat,
        Kind::Butterfly,
        Kind::Fish,
    ];

    /// Six times the volume inside: more than nothing if its faces look outwards.
    fn volume(m: &Mesh) -> f64 {
        let p = |i: u32| DVec3::from_array(m.positions[i as usize]);
        m.faces
            .iter()
            .flat_map(|f| {
                (2..f.indices.len()).map(|k| [f.indices[0], f.indices[k - 1], f.indices[k]])
            })
            .map(|[a, b, c]| p(a).dot(p(b).cross(p(c))))
            .sum()
    }

    #[test]
    fn bodies_are_as_large_as_said_and_look_outwards() {
        for kind in ALL {
            let parts = body(kind, kind.colors()[0]);
            let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
            for part in &parts {
                let mut at = part.at;
                let mut on = part.on;
                while let Some(k) = on {
                    at += parts[k].at;
                    on = parts[k].on;
                }
                for p in &part.mesh.positions {
                    lo = lo.min(at + DVec3::from_array(*p));
                    hi = hi.max(at + DVec3::from_array(*p));
                }
                assert!(volume(&part.mesh) > 0.0, "{kind:?} {}", part.name);
                assert_eq!(part.mesh.colors.len(), part.mesh.positions.len());
            }
            let d = hi - lo;
            let long = if kind.flies() { d.x } else { d.z };
            let size = kind.habit().size;
            assert!((long / size - 1.0).abs() < 0.15, "{kind:?} {}", long / size);
            assert!((lo.x + hi.x).abs() < 1e-6 * size, "{kind:?} lopsided");
        }
    }

    fn flock(kind: Kind, count: usize, goal: Goal) -> Flock<'static> {
        Flock {
            habit: kind.habit(),
            flies: kind.flies(),
            count,
            order: Order::Loose,
            goal,
            solid: None,
            fear: Vec::new(),
            rest: None,
            frames: 240,
            fps: 30.0,
            seed: 3,
        }
    }

    #[test]
    fn they_stay_together_and_apart() {
        for kind in ALL {
            let h = kind.habit();
            let gap = h.size * h.gap;
            let room = DVec3::new(50.0, 20.0, 50.0) * gap;
            let all = flock(
                kind,
                60,
                Goal::Roam {
                    at: DVec3::ZERO,
                    room,
                },
            )
            .run();
            assert_eq!(all.len(), 240);
            let mut near = Vec::new();
            for f in all.iter().step_by(40) {
                let middle = f.iter().map(|s| s.at).sum::<DVec3>() / 60.0;
                let far = f.iter().map(|s| s.at.distance(middle)).fold(0.0, f64::max);
                assert!(far < 18.0 * gap, "{kind:?} {}", far / gap);
                for (i, a) in f.iter().enumerate() {
                    let others = f.iter().enumerate().filter(|(j, _)| *j != i);
                    near.push(
                        others
                            .map(|(_, b)| a.at.distance(b.at))
                            .fold(f64::MAX, f64::min),
                    );
                }
            }
            near.sort_by(f64::total_cmp);
            assert!(
                near[near.len() / 50] > 0.35 * gap,
                "{kind:?} {}",
                near[near.len() / 50] / gap
            );
            // Nobody stands still or jumps.
            for w in all.windows(2) {
                for (a, b) in w[0].iter().zip(&w[1]) {
                    let v = a.at.distance(b.at) * 30.0 / h.speed;
                    assert!((0.3..2.2).contains(&v), "{kind:?} {v}");
                }
            }
        }
    }

    #[test]
    fn geese_fly_in_a_v() {
        let points = (0..200)
            .map(|k| DVec3::new(0.0, 30.0, f64::from(k)))
            .collect();
        let mut f = flock(Kind::Goose, 9, Goal::Path { points, step: 1.0 });
        f.order = Order::V;
        let all = f.run();
        let last = &all[200];
        for (i, s) in last.iter().enumerate().skip(1) {
            let d = s.at - last[0].at;
            let row = i.div_ceil(2) as f64;
            assert!((d.z + row * 1.7).abs() < 0.8, "{i} {d}");
            assert!((d.x.abs() - row * 2.0).abs() < 0.8, "{i} {d}");
        }
    }
    #[test]
    fn a_tower_is_flown_round_and_not_through() {
        let v = |x: f64, y: f64, z: f64| DVec3::new(x * 4.0, y * 40.0, 60.0 + z * 4.0);
        let c = [
            v(-1., 0., -1.),
            v(1., 0., -1.),
            v(1., 0., 1.),
            v(-1., 0., 1.),
        ];
        let up = DVec3::Y * 40.0;
        let sides = (0..4).flat_map(|k| {
            let (a, b) = (c[k], c[(k + 1) % 4]);
            [[a, b, b + up], [a, b + up, a + up]]
        });
        let solid = Solid::new(&sides.collect::<Vec<_>>());
        let points = (0..140)
            .map(|k| DVec3::new(0.0, 15.0, f64::from(k)))
            .collect();
        let mut f = flock(Kind::Bird, 80, Goal::Path { points, step: 1.0 });
        f.solid = Some(&solid);
        let all = f.run();
        for f in &all {
            for s in f {
                let d = s.at - DVec3::new(0.0, 0.0, 60.0);
                assert!(d.x.abs() > 4.0 || d.z.abs() > 4.0, "{d}");
            }
        }
        let past = all[239].iter().filter(|s| s.at.z > 64.0).count();
        assert!(past > 70, "{past}");
    }
}

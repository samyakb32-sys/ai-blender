//! How a four-legged animal moves. First its body goes along the way, then each foot gets the
//! moments at which it stands and where; a foot that stands does not slide. The legs follow.
//!
//! The animal's own frame has its left at +X, up at +Y and looks along +Z. Its origin lies on
//! the ground between the feet.

use crate::stride::{bend, bend_arm, curve, turned, wrap, Ground, Limb};
use glam::{DQuat, DVec2, DVec3};
use std::f64::consts::{PI, TAU};

const GRAVITY: f64 = 9.81;
/// Moments the plan has per frame.
const FINE: usize = 6;

/// A leg as built: the four joints above the paw's, that of the paw last. In front these are
/// shoulder, elbow, wrist, paw; behind hip, knee, hock, foot.
pub type Leg = [DVec3; 4];

/// The animal as built.
#[derive(Debug, Clone)]
pub struct Beast {
    pub hips: DVec3,
    pub spine: DVec3,
    pub chest: DVec3,
    pub neck: DVec3,
    pub head: DVec3,
    /// Front left, front right, hind left, hind right.
    pub legs: [Leg; 4],
    /// Tops of the shoulder blades.
    pub blades: [DVec3; 2],
    /// Its joints from the root on.
    pub tail: Vec<DVec3>,
    /// How far skin and hair stand off each of its bones.
    pub thick: Vec<f64>,
    /// From its last joint to the end of its hair.
    pub end: f64,
    /// How much higher its trunk lies on the ground than its joints alone would tell.
    pub lift: f64,
    /// What each paw is like.
    pub soles: [Sole; 4],
}

/// Tilts of a paw a `Sole` knows, in radians apart.
pub const TILT: f64 = 0.15;

/// How far a paw's toes reach ahead of its joint, and how much higher the joint must be than on
/// a flat paw so that they stay above the ground, tilted 0, 1, 2 ... times `TILT`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sole {
    pub ahead: f64,
    pub higher: [f64; 11],
}

impl Sole {
    fn higher(&self, tilt: f64) -> f64 {
        let x = (tilt / TILT).clamp(0.0, 10.0);
        let i = (x as usize).min(9);
        mix(self.higher[i], self.higher[i + 1], x - i as f64)
    }
}

impl Beast {
    /// From the ground to the hip: the measure of all else.
    pub fn tall(&self) -> f64 {
        self.legs[2][0].y
    }
    fn back(&self) -> f64 {
        self.legs[0][0].z - self.legs[2][0].z
    }
    /// Hooves stand on long shanks, and their owners do not sit.
    pub fn hoofed(&self) -> bool {
        self.legs[0][2].y > 0.45 * self.legs[0][1].y
    }
    /// The speed at which it moves as others of another size do at `x`: the root of this share
    /// of gravity times height.
    pub fn speed(&self, x: f64) -> f64 {
        (x * GRAVITY * self.tall()).sqrt()
    }
    fn swiftness(&self, speed: f64) -> f64 {
        speed * speed / (GRAVITY * self.tall())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    Walk,
    Trot,
    Gallop,
}

#[derive(Debug, Clone)]
pub enum Act {
    Stand {
        seconds: f64,
    },
    Go {
        way: Vec<DVec3>,
        speed: f64,
        pace: Pace,
    },
    Jump {
        to: DVec3,
        height: f64,
    },
    Sit {
        seconds: f64,
    },
    Lie {
        seconds: f64,
    },
}

#[derive(Debug, Clone)]
pub struct Step {
    pub act: Act,
    pub face: Option<f64>,
    pub look: Option<DVec3>,
}

/// Turns of the joints from the pose it was built in, in the world but for that the animal then
/// looked along +Z.
#[derive(Debug, Clone)]
pub struct Pose {
    pub hips_at: DVec3,
    pub hips: DQuat,
    pub spine: DQuat,
    pub chest: DQuat,
    pub neck: DQuat,
    pub head: DQuat,
    pub tail: Vec<DQuat>,
    pub blades: [DQuat; 2],
    /// Upper, lower, shank and paw.
    pub legs: [[DQuat; 4]; 4],
    /// Where the toes are, and whether that foot stands: for tests.
    pub toes: [(DVec3, bool); 4],
}

pub struct Start {
    pub at: DVec2,
    pub yaw: f64,
    pub level: f64,
    /// Where the joints of the paws are, if it has been moving before.
    pub feet: Option<[DVec3; 4]>,
    pub frames_per_second: f64,
    pub clock: f64,
}

pub struct Moved {
    pub frames: Vec<Pose>,
    /// First and last frame of each step.
    pub spans: Vec<(usize, usize)>,
    pub at: DVec3,
    pub yaw: f64,
    pub ways: Vec<DVec2>,
    /// There was no ground under some of the feet.
    pub missed: bool,
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Nose down by an angle; a leg swings back by it.
fn pitched(a: f64) -> DQuat {
    DQuat::from_rotation_x(a)
}

/// How far a bone that should hang down points back.
fn lean(v: DVec3) -> f64 {
    (-v.z).atan2(-v.y)
}

fn spot(p: DVec2, y: f64) -> DVec3 {
    DVec3::new(p.x, y, p.y)
}

#[derive(Debug, Clone, Copy)]
struct Now {
    at: DVec2,
    yaw: f64,
    /// Of the ground under the shoulders and under the hips.
    levels: [f64; 2],
    speed: f64,
    /// Steps of the gait so far, one for each time that all feet have stepped.
    beat: f64,
    /// How much it goes at all, and of that trots and gallops.
    going: f64,
    trot: f64,
    gallop: f64,
    sit: f64,
    lie: f64,
    /// Above the ground, nose up, and crouched.
    rise: f64,
    tilt: f64,
    crouch: f64,
    look: DVec2,
}

#[derive(Debug, Clone, Copy)]
struct Swing {
    from: f64,
    to: f64,
    goal: DVec3,
    yaw: f64,
    lift: f64,
    /// How far the foot folds back on its way.
    fold: f64,
    jump: bool,
}

struct Plan<'a> {
    b: &'a Beast,
    dt: f64,
    ground: Option<&'a Ground<'a>>,
    now: Vec<Now>,
    /// Where each foot stood first, then its swings.
    first: [(DVec3, f64); 4],
    swings: [Vec<Swing>; 4],
    level: f64,
    /// Moments at which a jump is halfway: from then on it is the ground there that counts.
    jumps: Vec<usize>,
    missed: bool,
}

/// Shares of the gaits, and when in a beat each foot comes down: front left, front right, hind
/// left, hind right. A foot stands from then for `duty` of the beat.
fn falls(n: &Now) -> ([f64; 4], f64) {
    const WALK: [f64; 4] = [0.25, 0.75, 0.0, 0.5];
    const TROT: [f64; 4] = [0.5, 1.0, 0.0, 0.5];
    const GALLOP: [f64; 4] = [0.42, 0.56, 0.0, 0.13];
    let (t, g) = (n.trot * (1.0 - n.gallop), n.gallop);
    let w = 1.0 - t - g;
    let off = std::array::from_fn(|k| WALK[k] * w + TROT[k] * t + GALLOP[k] * g);
    (off, 0.64 * w + 0.45 * t + 0.29 * g)
}

impl Plan<'_> {
    fn last(&self) -> Now {
        self.now[self.now.len() - 1]
    }

    fn moments(&self, seconds: f64) -> usize {
        ((seconds / self.dt).round() as usize).max(1)
    }

    /// The posture's measures at a moment: heights and places of shoulders and hips.
    fn trunk(&self, n: &Now) -> [DVec3; 2] {
        let b = self.b;
        let (fore, aft) = (b.legs[0][0].z, b.hips.z);
        let y = b.hips.y;
        let mut s = DVec3::new(0.0, y, fore);
        let mut h = DVec3::new(0.0, y, aft);
        let long = fore - aft;
        // Sitting, the hips go down and forward.
        let down = 0.25 * y;
        let front = DVec3::new(0.0, 0.97 * y, fore - 0.05 * y);
        let deep = front.y - down;
        let sat = DVec3::new(
            0.0,
            down,
            front.z - (long * long - deep * deep).max(0.01 * long).sqrt(),
        );
        s = s.lerp(front, n.sit);
        h = h.lerp(sat, n.sit);
        let low = if b.hoofed() {
            [0.45, 0.33]
        } else {
            [0.485, 0.27]
        };
        s = s.lerp(DVec3::new(0.0, low[0] * y + b.lift, fore), n.lie);
        h = h.lerp(DVec3::new(0.0, low[1] * y + b.lift, aft), n.lie);
        [s, h]
    }

    /// Where a foot stands under the body, in the animal's own frame.
    fn home(&self, foot: usize, n: &Now) -> DVec3 {
        let b = self.b;
        let l = &b.legs[foot];
        let paw = l[3];
        let shank = (l[3] - l[2]).length();
        let [_, h] = self.trunk(&Now {
            sit: 1.0,
            lie: 0.0,
            ..*n
        });
        let (sat, lies) = if foot < 2 {
            let reach = if b.hoofed() {
                0.12
            } else {
                1.05 * (l[2] - l[1]).length() + shank
            };
            let out = if b.hoofed() { 1.0 } else { 0.9 };
            (paw, DVec3::new(paw.x * out, paw.y, l[1].z + reach))
        } else {
            let wide = DVec3::new(paw.x * 1.25, paw.y, h.z + 0.85 * shank + 0.03 * b.tall());
            let far = DVec3::new(paw.x * 1.4, paw.y, l[0].z + 0.95 * shank);
            (wide, far)
        };
        // Quick feet come down nearer to the middle.
        let narrow = 1.0 - 0.45 * n.going * (0.35 + 0.65 * n.gallop.max(n.trot));
        let stand = DVec3::new(paw.x * narrow, paw.y, paw.z);
        stand.lerp(sat, n.sit).lerp(lies, n.lie)
    }

    fn floor(&mut self, p: DVec2, near: f64) -> f64 {
        match self.ground {
            None => near,
            Some(g) => g(p, near).unwrap_or_else(|| {
                self.missed = true;
                near
            }),
        }
    }

    fn print(&mut self, foot: usize, n: &Now) -> (DVec3, f64) {
        let p = turned(n.yaw) * self.home(foot, n);
        let p = n.at + DVec2::new(p.x, p.z);
        let near = n.levels[usize::from(foot >= 2)];
        let y = self.floor(p, near);
        (spot(p, y), n.yaw)
    }

    fn hold(&mut self, count: usize) {
        let n = Now {
            speed: 0.0,
            ..self.last()
        };
        self.now.extend(std::iter::repeat_n(n, count));
    }

    /// Each foot steps to where it belongs at the end, one after the other.
    fn settle(&mut self, begin: usize, count: usize, lift: f64) {
        let n = self.last();
        for (k, foot) in [2, 0, 3, 1].into_iter().enumerate() {
            let (goal, yaw) = self.print(foot, &n);
            let was = self.swings[foot]
                .last()
                .map_or(self.first[foot].0, |s| s.goal);
            if (goal - was).length() < 0.02 * self.b.tall() {
                continue;
            }
            let (c, k) = (count as f64, k as f64);
            self.swings[foot].push(Swing {
                from: begin as f64 + c * 0.17 * k,
                to: begin as f64 + c * (0.17 * k + 0.45),
                goal,
                yaw,
                lift: lift * self.b.tall(),
                fold: 0.35,
                jump: false,
            });
        }
    }

    /// Turns where it stands, stepping.
    fn turn(&mut self, to: f64) {
        let n = self.last();
        let by = wrap(to - n.yaw);
        if by.abs() < 0.02 {
            return;
        }
        let begin = self.now.len() - 1;
        let beats = (by.abs() / 1.0).ceil();
        let count = self.moments(beats * 0.75 * (self.b.tall() / 0.5).sqrt().clamp(0.5, 1.6));
        for i in 1..=count {
            let t = i as f64 / count as f64;
            self.now.push(Now {
                yaw: n.yaw + by * smooth(t),
                beat: n.beat + beats * t,
                going: smooth((t * 6.0).min((1.0 - t) * 6.0)) * 0.5,
                speed: 0.0,
                ..n
            });
        }
        self.lay(begin);
        self.tread(begin);
    }

    /// Goes along ways, one after the other, without standing still between them.
    fn go(&mut self, legs: &[(Vec<DVec3>, f64, Pace)]) -> Vec<usize> {
        let b = self.b;
        let n = self.last();
        let tall = b.tall();
        let mut points = vec![spot(n.at, self.level)];
        let mut ends = Vec::new();
        for (way, ..) in legs {
            for q in way {
                let p = points[points.len() - 1];
                if DVec2::new(q.x - p.x, q.z - p.z).length() > 1e-3 * tall {
                    points.push(*q);
                }
            }
            ends.push(points.len() - 1);
        }
        let begin = self.now.len() - 1;
        if points.len() < 2 {
            return vec![begin; legs.len()];
        }
        let (line, at) = curve(&points, tall, 3.0);
        let ends: Vec<usize> = ends.iter().map(|e| at[*e] as usize).collect();
        // How fast at each point of the way: it takes a while to get there and to stop.
        let gap =
            |i: usize| DVec2::new(line[i + 1].x - line[i].x, line[i + 1].z - line[i].z).length();
        let which = |i: usize| ends.iter().position(|e| i < *e).unwrap_or(legs.len() - 1);
        let mut fast: Vec<f64> = (0..line.len()).map(|i| legs[which(i)].1).collect();
        let pull = 3.2;
        fast[0] = 0.0;
        let last = fast.len() - 1;
        fast[last] = 0.0;
        for i in 0..last {
            fast[i + 1] = fast[i + 1].min((fast[i].powi(2) + 2.0 * pull * gap(i)).sqrt());
        }
        for i in (0..last).rev() {
            fast[i] = fast[i].min((fast[i + 1].powi(2) + 2.0 * pull * gap(i)).sqrt());
        }
        let mut when = vec![0.0];
        for i in 0..last {
            let t = 2.0 * gap(i) / (fast[i] + fast[i + 1]).max(1e-9);
            when.push(when[i] + t);
        }
        let count = self.moments(when[last]);
        // Stepping off, the feet are quicker than the body, or the last one would stay behind.
        let early = self.moments((tall / GRAVITY).sqrt());
        let mut i = 0;
        let mut yaw = n.yaw;
        for k in 1..=count {
            let t = when[last] * k as f64 / count as f64;
            while i + 1 < last && when[i + 1] < t {
                i += 1;
            }
            let u = ((t - when[i]) / (when[i + 1] - when[i]).max(1e-12)).clamp(0.0, 1.0);
            // Even pull between two points.
            let (a, c) = (fast[i], fast[i + 1]);
            let speed = mix(a, c, u);
            let share = (a * u + (c - a) * u * u / 2.0) / ((a + c) / 2.0).max(1e-12);
            let p = line[i].lerp(line[i + 1], share);
            let way = line[i + 1] - line[i];
            if way.x.hypot(way.z) > 1e-9 {
                yaw += wrap(way.x.atan2(way.z) - yaw);
            }
            let x = b.swiftness(speed);
            let (trot, gallop) = match legs[which(i)].2 {
                Pace::Walk => (0.0, 0.0),
                Pace::Trot => (f64::from(x > 0.35), 0.0),
                Pace::Gallop => (f64::from(x > 0.35), f64::from(x > 1.3)),
            };
            // The longer the legs and the faster, the longer the strides.
            let stride = tall * 2.3 * x.max(0.02).powf(0.3);
            let before = self.last();
            self.level = p.y;
            self.now.push(Now {
                at: DVec2::new(p.x, p.z),
                yaw,
                levels: [p.y; 2],
                speed,
                beat: before.beat
                    + (before.speed + speed) / 2.0 * self.dt / stride
                    + if k <= early { 0.3 / early as f64 } else { 0.0 },
                going: smooth(x / 0.12),
                trot,
                gallop,
                ..n
            });
        }
        // The feet end what they are at once it stands.
        let (more, rate) = (0.55, 0.3 * (GRAVITY / tall).sqrt());
        let rest = self.moments(more / rate);
        for k in 1..=rest {
            let n = self.last();
            self.now.push(Now {
                speed: 0.0,
                beat: n.beat + more / rest as f64,
                going: n.going * (1.0 - smooth(k as f64 / rest as f64)),
                ..n
            });
        }
        let (reach, round) = (self.moments(0.35), self.moments(0.3));
        let part = &mut self.now[begin..];
        soften(part, reach, |n| &mut n.trot);
        soften(part, reach, |n| &mut n.gallop);
        soften(part, round, |n| &mut n.yaw);
        self.lay(begin);
        self.tread(begin);
        let mut ends: Vec<usize> = ends
            .iter()
            .map(|e| begin + (when[*e] / when[last].max(1e-12) * count as f64).round() as usize)
            .collect();
        if let Some(e) = ends.last_mut() {
            *e = self.now.len() - 1;
        }
        ends
    }

    /// Lets the feet follow what the body does from a moment on.
    fn tread(&mut self, begin: usize) {
        let last = self.now.len() - 1;
        let start = self.now[begin].beat;
        for foot in 0..4 {
            // Its own count of beats, whole when it comes down; never back.
            let mut own: Vec<(f64, f64)> = Vec::with_capacity(last - begin + 1);
            let mut most = f64::NEG_INFINITY;
            for n in &self.now[begin..=last] {
                let (off, duty) = falls(n);
                most = most.max(n.beat - start - off[foot]);
                own.push((most, duty));
            }
            let when = |down: f64, up: bool| -> f64 {
                let i = own.partition_point(|(u, d)| *u < down + if up { *d } else { 0.0 });
                (begin + i) as f64
            };
            let mut swings: Vec<(f64, f64, f64)> = Vec::new();
            let first = own[0].0.floor() as i64;
            let end = own[own.len() - 1].0;
            for n in first..=end.ceil() as i64 {
                let n = n as f64;
                // Up at the end of stand n, down at the next.
                let (up, down) = (when(n, true), when(n + 1.0, false));
                if up >= last as f64 || own[own.len() - 1].0 < n {
                    break;
                }
                let duty = own[((up as usize) - begin).min(own.len() - 1)].1;
                let gone = own[0].0 - n - duty;
                if gone > 0.45 * (1.0 - duty) {
                    continue;
                }
                swings.push((up, down.min(last as f64), n + 1.0));
            }
            // Too late for one more: the one before ends where all ends.
            if swings.len() > 1 {
                let (up, _, n) = swings[swings.len() - 1];
                let full = n - 1.0 + own[(up as usize - begin).min(own.len() - 1)].1;
                if end - full < 0.5 * (n - full) {
                    swings.pop();
                }
            }
            let many = swings.len();
            for (j, (up, down, n)) in swings.into_iter().enumerate() {
                let mid = if j + 1 == many {
                    last
                } else {
                    let i = own.partition_point(|(u, d)| *u < n + d / 2.0);
                    (begin + i).min(last)
                };
                let under = self.now[mid];
                let under = if mid == last {
                    Now {
                        going: 0.0,
                        ..under
                    }
                } else {
                    under
                };
                let (goal, yaw) = self.print(foot, &under);
                let over = self.now[((up + down) / 2.0) as usize];
                let quick = over.trot.max(over.gallop);
                let big = (self.b.swiftness(over.speed) / 0.2).sqrt().clamp(0.45, 1.0);
                let lift = mix(0.085, mix(0.13, 0.17, over.gallop), quick) * big;
                let fold = mix(0.75, mix(1.15, 1.45, over.gallop), quick) * big;
                self.swings[foot].push(Swing {
                    from: up,
                    to: down.max(up + 2.0),
                    goal,
                    yaw,
                    lift: lift * self.b.tall(),
                    fold,
                    jump: false,
                });
            }
        }
    }

    fn jump(&mut self, to: DVec3, height: f64) {
        let b = self.b;
        let tall = b.tall();
        let n = self.last();
        let goal = DVec2::new(to.x, to.z);
        let (up, far) = (to.y - self.level, (goal - n.at).length());
        let top = height.max(up + 0.15 * tall);
        let (v, t1) = ((2.0 * GRAVITY * top).sqrt(), (2.0 * top / GRAVITY).sqrt());
        let air = t1 + (2.0 * (top - up) / GRAVITY).sqrt();
        let (down, push, land) = (0.32, 0.16, 0.34);
        let speed = far / (air + push / 2.0 + land / 2.6);
        let begin = self.now.len() - 1;
        let marks = [down, push, air, land, 0.25];
        let mut from = [0.0; 6];
        for k in 0..5 {
            from[k + 1] = from[k] + marks[k];
        }
        let count = self.moments(from[5]);
        let steep = 0.44 * (v / speed.hypot(1.2 * (GRAVITY * tall).sqrt())).atan();
        for i in 1..=count {
            let t = i as f64 * self.dt;
            let part = |k: usize| ((t - from[k]) / marks[k]).clamp(0.0, 1.0);
            let flown = (t - from[2]).clamp(0.0, air);
            // Pushed off evenly, landed softly.
            let land_x = part(3);
            let gone = speed * push * part(1).powi(2) / 2.0
                + speed * flown
                + speed * land / 2.6 * (1.0 - (1.0 - land_x).powf(2.6));
            let high = v * flown - GRAVITY * flown * flown / 2.0;
            let climb = (v - GRAVITY * flown) / v;
            let tilt = if t < from[2] {
                steep * smooth(part(1))
            } else if t < from[3] {
                steep * climb.clamp(-1.0, 1.0)
            } else {
                -steep
                    * (1.0 - smooth(land_x * 1.4))
                    * f64::from(land_x < 1.0)
                    * ((v - GRAVITY * air) / v).abs().min(1.0)
            };
            let crouch = smooth(part(0)) * (1.0 - smooth(part(1) * 1.2))
                + 0.8
                    * (PI * (land_x * 0.85 + part(4) * 0.15)).sin().max(0.0)
                    * f64::from(t > from[3]);
            let share = if far > 1e-9 { gone / far } else { 0.0 };
            self.now.push(Now {
                at: n.at + (goal - n.at) * share.min(1.0),
                rise: high
                    .max(if t >= from[3] { up } else { f64::NEG_INFINITY })
                    .max(-1e9),
                tilt,
                crouch,
                speed: 0.0,
                going: 0.0,
                ..n
            });
        }
        // Heights count from the ground it stands on in the end.
        let len = self.now.len();
        let mid = from[2] + air / 2.0;
        for i in begin + 1..len {
            let t = (i - begin) as f64 * self.dt;
            if t >= mid {
                self.now[i].rise -= up;
                self.now[i].levels = [to.y; 2];
            }
        }
        self.jumps.push(begin + (mid / self.dt).ceil() as usize);
        self.level = to.y;
        let end = self.last();
        for foot in 0..4 {
            let front = foot < 2;
            let late = if foot % 2 == 0 { 0.0 } else { 0.03 };
            let lift_off = if front {
                from[1] + 0.03
            } else {
                from[2] - 0.01
            } + late;
            let touch = if front { from[3] } else { from[3] + 0.09 } + late;
            let (goal, yaw) = self.print(foot, &end);
            self.swings[foot].push(Swing {
                from: begin as f64 + lift_off / self.dt,
                to: begin as f64 + touch / self.dt,
                goal,
                yaw,
                lift: 0.12 * tall,
                fold: 1.0,
                jump: true,
            });
        }
    }

    /// Down to sit or lie, or up again.
    fn shift(&mut self, sit: f64, lie: f64) {
        let n = self.last();
        if (n.sit - sit).abs() < 1e-9 && (n.lie - lie).abs() < 1e-9 {
            return;
        }
        let begin = self.now.len() - 1;
        let big = (self.b.tall() / 0.5).sqrt().clamp(0.7, 1.6);
        let count = self.moments(0.95 * big);
        for i in 1..=count {
            let t = smooth(i as f64 / count as f64);
            self.now.push(Now {
                sit: mix(n.sit, sit, t),
                lie: mix(n.lie, lie, t),
                speed: 0.0,
                going: 0.0,
                ..n
            });
        }
        self.settle(begin, count, 0.05);
    }

    /// Finds the ground under shoulders and hips from a moment on, each from the one before: a
    /// hill may rise far above where it began.
    fn lay(&mut self, begin: usize) {
        if self.ground.is_none() {
            return;
        }
        let b = self.b;
        for i in begin + 1..self.now.len() {
            let n = self.now[i];
            for (k, z) in [b.legs[0][0].z, b.hips.z].into_iter().enumerate() {
                let ahead = turned(n.yaw) * DVec3::Z * z;
                let p = n.at + DVec2::new(ahead.x, ahead.z);
                self.now[i].levels[k] = self.floor(p, self.now[i - 1].levels[k]);
            }
        }
        let [a, c] = self.last().levels;
        self.level = (a + c) / 2.0;
    }

    /// Evens out the heights, but for those a jump leads to.
    fn even(&mut self) {
        let reach = self.moments(0.22);
        let mut from = 0;
        for to in self.jumps.iter().copied().chain([self.now.len()]) {
            if to > from {
                soften(&mut self.now[from..to], reach, |n| &mut n.levels[0]);
                soften(&mut self.now[from..to], reach, |n| &mut n.levels[1]);
            }
            from = to;
        }
    }
}

/// Rounds off what changes at once, within `reach` moments.
fn soften(now: &mut [Now], reach: usize, get: fn(&mut Now) -> &mut f64) {
    let n = now.len();
    for _ in 0..2 {
        let mut sums = Vec::with_capacity(n + 1);
        sums.push(0.0);
        for m in now.iter_mut() {
            let next = sums[sums.len() - 1] + *get(m);
            sums.push(next);
        }
        for (i, m) in now.iter_mut().enumerate() {
            let half = (reach / 2).min(i).min(n - 1 - i);
            *get(m) = (sums[i + half + 1] - sums[i - half]) / (2 * half + 1) as f64;
        }
    }
}

/// `None` if it takes more than `most` frames.
pub fn perform(
    b: &Beast,
    steps: &[Step],
    start: &Start,
    ground: Option<&Ground>,
    most: usize,
) -> Option<Moved> {
    let begin = Now {
        at: start.at,
        yaw: start.yaw,
        levels: [start.level; 2],
        speed: 0.0,
        beat: 0.0,
        going: 0.0,
        trot: 0.0,
        gallop: 0.0,
        sit: 0.0,
        lie: 0.0,
        rise: 0.0,
        tilt: 0.0,
        crouch: 0.0,
        look: DVec2::ZERO,
    };
    let mut plan = Plan {
        b,
        dt: 1.0 / start.frames_per_second / FINE as f64,
        ground,
        now: vec![begin],
        first: [(DVec3::ZERO, 0.0); 4],
        swings: Default::default(),
        level: start.level,
        jumps: Vec::new(),
        missed: false,
    };
    for foot in 0..4 {
        plan.first[foot] = plan.print(foot, &begin);
        if let Some(feet) = start.feet {
            let p = feet[foot];
            plan.first[foot].0 = DVec3::new(p.x, p.y - b.legs[foot][3].y, p.z);
        }
    }
    if start.feet.is_some() {
        // From whatever it did before to standing square.
        let far = (0..4).any(|k| {
            let home = plan.print(k, &begin).0;
            (home - plan.first[k].0).length() > 0.03 * b.tall()
        });
        if far && !matches!(steps[0].act, Act::Go { .. }) {
            let count = plan.moments(0.5);
            plan.hold(count);
            plan.settle(0, count, 0.05);
        }
    }

    let mut looks: Vec<(usize, usize, DVec3)> = Vec::new();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < steps.len() {
        let from = plan.now.len() - 1;
        let step = &steps[i];
        if !matches!(step.act, Act::Sit { .. } | Act::Lie { .. }) {
            plan.shift(0.0, 0.0);
        }
        if let Some(face) = step.face {
            plan.shift(0.0, 0.0);
            plan.turn(face);
        }
        let mut taken = 1;
        match &step.act {
            Act::Stand { seconds } => {
                let count = plan.moments(*seconds);
                plan.hold(count);
            }
            Act::Go { .. } => {
                let mut legs = Vec::new();
                for s in &steps[i..] {
                    let Act::Go { way, speed, pace } = &s.act else {
                        break;
                    };
                    legs.push((way.clone(), *speed, *pace));
                }
                taken = legs.len();
                // First it turns to where it goes, if that is not about ahead.
                let n = plan.last();
                let first = legs[0].0.iter().map(|q| DVec2::new(q.x, q.z) - n.at);
                let first = first.into_iter().find(|d| d.length() > 1e-3 * b.tall());
                if let Some(d) = first {
                    let to = d.x.atan2(d.y);
                    if wrap(to - n.yaw).abs() > 0.45 {
                        plan.turn(to);
                    }
                }
                let ends = plan.go(&legs);
                let mut a = from;
                for (k, e) in ends.iter().enumerate() {
                    if let Some(q) = steps[i + k].look {
                        looks.push((a, *e, q));
                    }
                    spans.push((a / FINE, e / FINE));
                    a = *e;
                }
            }
            Act::Jump { to, height } => {
                let d = DVec2::new(to.x, to.z) - plan.last().at;
                if d.length() > 0.3 * b.tall() {
                    plan.turn(d.x.atan2(d.y));
                }
                plan.jump(*to, *height);
            }
            Act::Sit { seconds } => {
                plan.shift(1.0, 0.0);
                let count = plan.moments(*seconds);
                plan.hold(count);
            }
            Act::Lie { seconds } => {
                plan.shift(0.0, 1.0);
                let count = plan.moments(*seconds);
                plan.hold(count);
            }
        }
        let to = plan.now.len() - 1;
        if !matches!(step.act, Act::Go { .. }) {
            if let Some(q) = step.look {
                looks.push((from, to, q));
            }
            spans.push((from / FINE, to / FINE));
        }
        if to / FINE > most {
            return None;
        }
        i += taken;
    }
    while !(plan.now.len() - 1).is_multiple_of(FINE) {
        plan.hold(1);
    }
    plan.even();
    for (a, e, q) in looks {
        let eye = b.head.y;
        for n in &mut plan.now[a..=e] {
            let d = turned(-n.yaw) * (q - spot(n.at, n.levels[0] + eye));
            let flat = (d.z - b.head.z).max(0.05 * b.tall());
            n.look = DVec2::new(
                d.x.atan2(d.z - b.head.z).clamp(-1.25, 1.25),
                (d.y / flat.hypot(d.x)).atan().clamp(-0.6, 0.7),
            );
        }
    }
    let reach = plan.moments(0.4);
    soften(&mut plan.now, reach, |n| &mut n.look.x);
    soften(&mut plan.now, reach, |n| &mut n.look.y);

    let end = plan.last();
    Some(Moved {
        frames: poses(&plan, start.clock),
        spans,
        at: spot(end.at, (end.levels[0] + end.levels[1]) / 2.0),
        yaw: end.yaw,
        ways: plan.now.iter().step_by(FINE).map(|n| n.at).collect(),
        missed: plan.missed,
    })
}

/// Where a foot is at a moment: its place on the ground, height above it, which way it points,
/// how far its shank folds and the paw hangs, and if it stands.
struct Footing {
    at: DVec3,
    /// How high it is above the ground.
    up: f64,
    yaw: f64,
    fold: f64,
    hang: f64,
    stands: bool,
    /// Moments since it came down, and until it leaves.
    until: f64,
}

fn footing(plan: &Plan, foot: usize, t: f64) -> Footing {
    let (mut at, mut yaw) = plan.first[foot];
    let mut until = f64::INFINITY;
    for s in &plan.swings[foot] {
        if t < s.from {
            until = s.from - t;
            break;
        }
        if t < s.to {
            let x = (t - s.from) / (s.to - s.from);
            // Away quickly, and on the ground without speed.
            let gone = smooth(x);
            let mut p = at.lerp(s.goal, gone);
            let over = (PI * x.powf(0.8)).sin().max(0.0).powf(1.3);
            if s.jump {
                let n = |m: f64| plan.now[(m.round() as usize).min(plan.now.len() - 1)];
                let (a, b, c) = (n(s.from), n(t), n(s.to));
                // Along with the body.
                let whole = (c.at - a.at).length();
                let gone = if whole > 1e-6 {
                    mix(gone, (b.at - a.at).length() / whole, 0.75)
                } else {
                    gone
                };
                p = at.lerp(s.goal, gone);
                p.y = mix(at.y, s.goal.y, smooth(x * 1.4))
                    .max(b.levels[0] + b.rise * smooth(x * 4.0) * smooth((1.0 - x) * 4.0));
            } else if s.goal.y > at.y {
                p.y = mix(at.y, s.goal.y, smooth(x * 1.8));
            } else {
                p.y = mix(at.y, s.goal.y, smooth(x * 1.8 - 0.8));
            }
            p.y += s.lift * over;
            let up = if s.jump { f64::INFINITY } else { s.lift * over };
            let bump = (PI * (x.powf(0.75))).sin().max(0.0);
            return Footing {
                at: p,
                up,
                yaw: yaw + wrap(s.yaw - yaw) * gone,
                fold: s.fold * bump,
                hang: s.fold
                    * (bump * 0.8 + 0.5 * (1.0 - smooth(x * 3.0)))
                    * (1.0 - smooth(x * 1.25)),
                stands: false,
                until: 0.0,
            };
        }
        (at, yaw) = (s.goal, s.yaw);
    }
    Footing {
        at,
        up: 0.0,
        yaw,
        fold: 0.0,
        hang: 0.0,
        stands: true,
        until,
    }
}

fn poses(plan: &Plan, clock: f64) -> Vec<Pose> {
    let b = plan.b;
    let tall = b.tall();
    let count = (plan.now.len() - 1) / FINE + 1;
    // Down as far as the legs need to reach the ground, shoulders and hips.
    let mut need = vec![[0.0f64; 2]; count];
    for (f, n) in need.iter_mut().enumerate() {
        for k in 0..2 {
            for _ in 0..3 {
                let p = pose(plan, f, clock, *n);
                let over = p.1[2 * k].max(p.1[2 * k + 1]);
                if over < 1e-4 * tall || n[k] > 0.16 * tall {
                    break;
                }
                n[k] += over * 1.15;
            }
        }
    }
    let wide = (plan.moments(0.06) / FINE).max(1);
    let soft: Vec<[f64; 2]> = (0..count)
        .map(|i| {
            // The most nearby, then a mean: never less than what is needed there.
            let span = |i: usize, w: usize| i.saturating_sub(w)..(i + w + 1).min(count);
            let most = |i: usize, k: usize| span(i, wide).map(|j| need[j][k]).fold(0.0, f64::max);
            let s = span(i, wide);
            let len = s.len() as f64;
            let mut sum = [0.0; 2];
            for j in s {
                sum[0] += most(j, 0) / len;
                sum[1] += most(j, 1) / len;
            }
            sum
        })
        .collect();
    (0..count)
        .map(|f| pose(plan, f, clock, soft[f]).0)
        .collect()
}

/// The posture at a frame, and by how much each leg is too short.
fn pose(plan: &Plan, frame: usize, clock: f64, lower: [f64; 2]) -> (Pose, [f64; 4]) {
    let b = plan.b;
    let tall = b.tall();
    let i = frame * FINE;
    let n = &plan.now[i];
    let time = clock + i as f64 * plan.dt;
    let beat = TAU * n.beat;
    let (t, g) = (n.trot * (1.0 - n.gallop) * n.going, n.gallop * n.going);
    let w = (n.going - t - g).max(0.0);
    let still = 1.0 - n.going;
    let bends = if b.hoofed() { 0.35 } else { 1.0 };

    // Up and down: walking each end rises over its standing leg, trotting all bounces twice, a
    // gallop rocks.
    let bob = |phase: f64| (2.0 * (beat - TAU * phase)).cos();
    let breath = (time * TAU * 0.33).sin();
    let mut up = [
        w * 0.012 * bob(0.07) + t * 0.028 * bob(0.98) + g * 0.055 * (beat - TAU * 0.10).cos(),
        w * 0.012 * bob(0.32) + t * 0.028 * bob(0.98) + g * 0.055 * (beat - TAU * 0.62).cos(),
    ];
    for (u, l) in up.iter_mut().zip(lower) {
        *u = (*u - 0.035 * g - 0.01 * t - 0.17 * n.crouch) * tall - l;
    }
    up[0] += breath * 0.003 * tall * still;
    let facing = turned(n.yaw);
    // Into the bend: shoulders ahead of the way, hips behind.
    let span = b.back() / 2.0;
    let off = (span / n.speed.max(0.3) / plan.dt).round().min(4000.0) as usize;
    let yaw = |k: usize| plan.now[k.min(plan.now.len() - 1)].yaw;
    let round = n.going * f64::from(n.speed > 0.3);
    let ahead = (wrap(yaw(i + off) - n.yaw) * round).clamp(-0.4, 0.4);
    let behind = (wrap(yaw(i.saturating_sub(off)) - n.yaw) * round).clamp(-0.4, 0.4);
    // Leans into it when quick.
    let rate = wrap(yaw(i + 1) - yaw(i.saturating_sub(1))) / (2.0 * plan.dt);
    let roll = -(n.speed * rate / GRAVITY).atan().clamp(-0.3, 0.3) * 0.55;
    let sway = w * 0.035 * (beat - TAU * 0.1).cos();

    let [s0, h0] = plan.trunk(n);
    let rise = DVec3::Y * n.rise;
    let shoulders = s0 + DVec3::Y * (up[0] + n.levels[0]);
    let hips = h0 + DVec3::Y * (up[1] + n.levels[1]);
    let line = shoulders - hips;
    // About its middle in a jump.
    let slope = (-line.y).atan2(line.z) - n.tilt;
    // Rounded when the feet gather below, stretched when they reach.
    let arch = bends * (g * 0.26 * (beat - TAU * 0.86).cos() + 0.16 * n.crouch)
        + n.sit * 0.30
        + n.lie * 0.05;
    let turn = |y: f64, x: f64, r: f64| {
        facing * DQuat::from_rotation_y(y) * pitched(x) * DQuat::from_rotation_z(r)
    };
    // Positive arch: the hips tuck under and the chest bows.
    let q_hips = turn(behind - sway, slope - arch, roll);
    let q_spine = turn((ahead + behind) / 2.0, slope, roll);
    let q_chest = turn(
        ahead + sway,
        slope + arch * if n.sit > 0.0 { 1.35 } else { 0.8 },
        roll,
    );
    let at = spot(n.at, 0.0);
    let rest = DVec3::new(0.0, b.hips.y, b.legs[0][0].z);
    let to_spine = q_hips * (b.spine - b.hips);
    let to_chest = to_spine + q_spine * (b.chest - b.spine);
    let to_front = to_chest + q_chest * (rest - b.chest);
    let mid = (shoulders + hips) / 2.0;
    let want = if n.tilt == 0.0 {
        // The hips where they should be, the rest shared.
        let off = facing * shoulders - (facing * hips + to_front);
        facing * hips + off * 0.5
    } else {
        facing * mid - to_front / 2.0
    };
    let hips_at = at + want + rise;
    let chest_at = hips_at + to_chest;

    // Head: it keeps level and looks.
    let nod = w * 0.045 * bob(0.07) + g * 0.09 * (beat - TAU * 0.35).cos() + t * 0.015 * bob(0.98);
    let idle = still * 0.05 * (time * 0.9).sin();
    let glance = still * 0.10 * (time * 0.53 + 1.0).sin() * f64::from(n.look == DVec2::ZERO);
    let low = if b.hoofed() { 0.16 } else { 0.30 };
    let head = turn(
        ahead * 1.6 + n.look.x + glance,
        nod - n.look.y + idle * 0.5 - 0.35 * n.tilt,
        0.0,
    );
    // A run carries the neck forward.
    let neck = turn(
        ahead * 1.2 + n.look.x * 0.5 + glance * 0.5,
        slope * 0.35 + nod + g * low + t * low * 0.35 + w * 0.10 - n.look.y * 0.4 - n.sit * 0.05
            + 0.25 * n.crouch,
        0.0,
    );

    let mut tail = Vec::with_capacity(b.tail.len());
    let mut joint_at = b
        .tail
        .first()
        .map_or(hips_at, |t| hips_at + q_hips * (*t - b.hips));
    // A stump of a tail does not reach the ground.
    let reach = match (b.tail.first(), b.tail.last()) {
        (Some(a), Some(z)) => a.distance(*z),
        _ => 0.0,
    };
    let lain = if reach > 0.25 * tall { n.lie } else { 0.0 };
    for i in 0..b.tail.len() {
        let k = i as f64;
        let thick = b.thick.get(i + 1).or(b.thick.last()).map_or(0.0, |t| *t);
        let ground = n.levels[1] + thick.max(0.03 * tall);
        // Paws wag, hooves let it hang and swish now and then.
        let (wide, fast) = if b.hoofed() {
            (0.05 + 0.12 * (time * 0.7).sin().powi(8), 5.0)
        } else {
            (mix(0.20, 0.07, n.going), mix(9.0, 5.0, n.going))
        };
        let side = wide * (time * fast - 0.55 * k).sin() * (0.4 + 0.25 * k);
        let wave = -g * 0.12 * (beat - 0.5 * k).cos() - t * 0.05 * (2.0 * beat - 0.5 * k).cos();
        // Raised as it runs, on the ground as it sits.
        let lift = -(g * 0.30 + t * 0.12) * if b.hoofed() { 1.2 } else { 1.0 };
        let mut pitch = slope * (1.0 - n.sit * 0.9) + lift + wave;
        let bone = match b.tail.get(i + 1) {
            Some(next) => *next - b.tail[i],
            None if i > 0 => (b.tail[i] - b.tail[i - 1]).normalize_or(DVec3::NEG_Z) * b.end,
            None => DVec3::ZERO,
        };
        // It lies on the ground rather than going through it.
        let long = bone.length();
        let built = (-bone.y).atan2(-bone.z);
        // The turn that has it point down by an angle.
        let drop = (joint_at.y - ground).clamp(-0.5 * long, long);
        let most = if long > 0.0 { (drop / long).asin() } else { PI };
        // Pitched by a, a bone that points back rises by a.
        pitch = pitch.max(built - most);
        // Lying down it sinks to the ground and curls round the paws.
        pitch = mix(pitch, built - most.min(0.75), lain);
        let curl = if b.hoofed() { 0.0 } else { 0.38 };
        let side = side * (1.0 - 0.8 * n.lie) - n.lie * curl * k;
        let q = facing * DQuat::from_rotation_y(behind + side) * pitched(pitch);
        joint_at += q * bone;
        tail.push(q);
    }

    let mut blades = [DQuat::IDENTITY; 2];
    let mut legs = [[DQuat::IDENTITY; 4]; 4];
    let mut toes = [(DVec3::ZERO, false); 4];
    let mut short = [0.0; 4];
    for foot in 0..4 {
        let front = foot < 2;
        let l = &b.legs[foot];
        let f = footing(plan, foot, i as f64);
        // The paw rolls over its toes before it leaves.
        let quick = n.trot.max(n.gallop);
        let roll_time = 0.10 / plan.dt * mix(1.0, 0.55, quick) * n.going.max(0.2);
        let heel = if f.until.is_finite() {
            smooth(1.0 - f.until / roll_time)
        } else {
            0.0
        };
        let hang = f.hang + heel * mix(0.45, 0.75, quick) * n.going;
        let q_foot = turned(f.yaw);
        let ball = DVec3::new(0.0, -l[3].y, l[3].y * 0.9);
        // Long toes tip less. Short ones stay where they are while the heel rises, pressed in a
        // little, until they are in the air.
        let sole = &b.soles[foot];
        let reach = sole.ahead / ball.z.max(1e-9);
        let long = smooth((reach - 3.0) / 1.5);
        let hang = hang * mix(1.0, 2.5 / reach.max(2.5), long);
        let pressed = (0.1 * b.tall() * (1.0 - long) - f.up).max(0.0);
        let toe = f.at + q_foot * DVec3::Z * ball.z;
        let q_paw = q_foot * pitched(hang);
        let mut joint = toe - q_paw * ball;
        joint.y = joint
            .y
            .max(f.at.y - f.up + l[3].y + sole.higher(hang) - pressed);
        toes[foot] = (toe, f.stands);

        // The top of the leg; the shoulder blade swings along with it.
        let base = if front {
            let hung = chest_at + q_chest * (b.blades[foot] - b.chest);
            let d = facing.inverse() * (joint - hung);
            let rest = lean(l[3] - b.blades[foot]);
            let swing = (lean(d) - rest).clamp(-0.9, 0.9) * 0.38 * (1.0 - n.lie);
            let q = facing * DQuat::from_rotation_y(ahead) * pitched(swing + 0.35 * slope * n.sit);
            blades[foot] = q;
            hung + q * (l[0] - b.blades[foot])
        } else {
            hips_at + q_hips * (l[0] - b.hips)
        };
        // The shank follows the slant of the whole leg, and folds as it swings.
        let d = facing.inverse() * (joint - base);
        let slant = lean(d) - lean(l[3] - l[0]);
        let bone = l[3] - l[2];
        let built = lean(bone);
        let mut a = slant.clamp(-1.0, 1.0) * if front { 0.95 } else { 0.6 }
            + f.fold
                * if front {
                    1.0
                } else if b.hoofed() {
                    0.5
                } else {
                    0.62
                };
        a += heel * n.going * if front { 0.10 } else { 0.22 };
        let flat = -PI / 2.0 + 0.10 - built;
        if front {
            let lying = if b.hoofed() { PI * 0.56 - built } else { flat };
            a = mix(a, lying, n.lie);
        } else {
            a = mix(a, flat, (n.sit + n.lie).min(1.0));
        }
        let q_shank = q_foot * pitched(a);
        let limb = Limb {
            top: l[0],
            middle: l[1],
            end: l[2],
        };
        let most = (l[1] - l[0]).length() + (l[2] - l[1]).length();
        let mut end = joint - q_shank * bone;
        let far = (end - base).length();
        // More upright, if that helps the leg to reach.
        let mut q_shank = q_shank;
        if far > most * 0.995 {
            for _ in 0..12 {
                let to = lean(q_foot.inverse() * (joint - base)) - built;
                a = mix(a, to, 0.35);
                q_shank = q_foot * pitched(a);
                end = joint - q_shank * bone;
                if (end - base).length() <= most * 0.995 {
                    break;
                }
            }
        }
        short[foot] = ((end - base).length() - most * 0.995).max(0.0);
        let knees = facing * DVec3::Z;
        let [q0, q1] = if front {
            bend_arm(&limb, base, end, -knees + DVec3::Y * 0.2)
        } else {
            let out = facing * DVec3::X * limb.top.x.signum() * 0.5 * (n.sit + n.lie);
            bend(&limb, base, end, knees + out)
        };
        let q_paw = if front && b.hoofed() {
            q_paw.slerp(q_foot * pitched(PI * 0.62), n.lie)
        } else {
            q_paw
        };
        legs[foot] = [q0, q1, q_shank, q_paw];
    }
    let p = Pose {
        hips_at,
        hips: q_hips,
        spine: q_spine,
        chest: q_chest,
        neck,
        head,
        tail,
        blades,
        legs,
        toes,
    };
    (p, short)
}

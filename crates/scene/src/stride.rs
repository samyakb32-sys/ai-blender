//! How a two-legged character moves: footsteps planned on the ground first, then the body
//! carried over them. A foot on the ground does not slide, whatever the way and the speed.
//!
//! The character's own frame has its left at +X, up at +Y and looks along +Z. Its origin lies on
//! the ground between the feet.

use glam::{DMat3, DQuat, DVec2, DVec3};
use std::f64::consts::{PI, TAU};

const GRAVITY: f64 = 9.81;
/// Moments the plan has per frame.
const FINE: usize = 8;

/// Shares of a leg or arm that bends in the middle, as it was built. Everything in the
/// character's own frame.
#[derive(Debug, Clone, Copy)]
pub struct Limb {
    pub top: DVec3,
    pub middle: DVec3,
    pub end: DVec3,
}

impl Limb {
    fn lengths(&self) -> (f64, f64) {
        (
            (self.middle - self.top).length(),
            (self.end - self.middle).length(),
        )
    }
}

#[derive(Debug, Clone)]
pub struct Body {
    pub hips: DVec3,
    /// Left and right.
    pub legs: [Limb; 2],
    pub arms: [Option<Limb>; 2],
    /// Distance from the ankle forward to the ball of the foot.
    pub ball: f64,
    pub head: Option<DVec3>,
}

impl Body {
    /// Length of a leg: the measure of all else.
    pub fn leg(&self) -> f64 {
        let [a, b] = self.legs.map(|l| l.lengths().0 + l.lengths().1);
        (a + b) / 2.0
    }
    /// Speeds scale so that small ones trip and tall ones stride.
    pub fn pace(&self) -> f64 {
        (self.leg() / 0.9).sqrt()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arms {
    Swing,
    Wave,
    Cheer,
    Carry,
}

#[derive(Debug, Clone)]
pub enum Act {
    Stand {
        seconds: f64,
    },
    Go {
        way: Vec<DVec3>,
        speed: f64,
        run: bool,
    },
    Jump {
        to: DVec3,
        height: f64,
    },
    Sit {
        seat: DVec3,
        seconds: f64,
    },
}

#[derive(Debug, Clone)]
pub struct Step {
    pub act: Act,
    /// Turn to look along this direction first.
    pub face: Option<f64>,
    pub look: Option<DVec3>,
    pub arms: Arms,
}

/// Where a foot stands: the point on the ground below the ankle.
#[derive(Debug, Clone, Copy)]
pub struct Print {
    pub at: DVec3,
    pub yaw: f64,
    /// The ground rises towards the toes by this angle.
    pub slope: f64,
}

/// One foot from one print to the next. Times in moments.
#[derive(Debug, Clone, Copy)]
struct Swing {
    from: f64,
    to: f64,
    print: Print,
    lift: f64,
    /// Heel up when it leaves, toes up when it lands, and heel up on the way.
    off: f64,
    on: f64,
    tuck: f64,
    /// In a jump both go along with the body.
    jump: bool,
}

/// Rotations from the pose it was built in, in the world but for that the character then
/// looked along +Z.
#[derive(Debug, Clone)]
pub struct Posture {
    pub hips_at: DVec3,
    pub hips: DQuat,
    pub chest: DQuat,
    pub head: DQuat,
    /// Upper and lower.
    pub legs: [[DQuat; 2]; 2],
    pub feet: [DQuat; 2],
    /// How far the toes bend up against the foot.
    pub toes: [f64; 2],
    pub arms: [[DQuat; 2]; 2],
    /// Where the ankles are wanted, for tests.
    pub ankles: [DVec3; 2],
}

pub struct Moved {
    pub frames: Vec<Posture>,
    /// First and last frame of each step.
    pub spans: Vec<(usize, usize)>,
    pub ends: Print,
    /// Where the body is over the ground, frame by frame.
    pub ways: Vec<DVec2>,
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The same angle within half a turn of 0.
pub fn wrap(a: f64) -> f64 {
    (a + PI).rem_euclid(TAU) - PI
}

pub fn turned(yaw: f64) -> DQuat {
    DQuat::from_rotation_y(yaw)
}

/// What holds at each moment.
#[derive(Debug, Clone, Copy)]
struct Now {
    at: DVec2,
    yaw: f64,
    /// Steps made.
    steps: f64,
    speed: f64,
    /// How much it walks at all, and how much of that is running.
    amount: f64,
    run: f64,
    /// Off the ground, and hips above where they are when standing.
    air: f64,
    rise: f64,
    bow: f64,
    /// Both arms forward.
    reach: f64,
    sit: f64,
    seat: DVec3,
    wave: f64,
    cheer: f64,
    carry: f64,
    look: DVec2,
}

/// The ground at a point, near a height.
pub type Ground<'a> = dyn Fn(DVec2, f64) -> Option<f64> + 'a;

struct Plan<'a> {
    body: &'a Body,
    leg: f64,
    dt: f64,
    ground: Option<&'a Ground<'a>>,
    now: Vec<Now>,
    /// Height of the ground along the way where nothing else tells it.
    level: f64,
    prints: [Print; 2],
    swings: [Vec<Swing>; 2],
    made: usize,
    missed: bool,
}

impl Plan<'_> {
    fn last(&self) -> Now {
        self.now[self.now.len() - 1]
    }

    fn moments(&self, seconds: f64) -> usize {
        ((seconds / self.dt).round() as usize).max(1)
    }

    fn print(&mut self, foot: usize, at: DVec2, yaw: f64, wide: f64, level: f64) -> Print {
        let side = self.body.legs[foot].end;
        let off = turned(yaw) * DVec3::new(side.x * wide, 0.0, side.z);
        let mut spot = at + DVec2::new(off.x, off.z);
        let (mut y, mut slope) = (level, 0.0);
        if let Some(ground) = self.ground {
            let ahead = turned(yaw) * DVec3::Z;
            let ahead = DVec2::new(ahead.x, ahead.z);
            let (ball, heel) = (self.body.ball, self.body.ball * 0.45);
            let near = self.prints[0].at.y.max(self.prints[1].at.y);
            // Not with the toes against the next stair: there is no way up from there.
            for _ in 0..4 {
                let up = |d: f64| ground(spot + ahead * (ball + d * self.leg), near);
                match (up(0.0), up(0.07)) {
                    (Some(a), Some(b)) if b - a > 0.05 * self.leg => {
                        spot -= ahead * 0.03 * self.leg;
                    }
                    _ => break,
                }
            }
            let mid = ground(spot, near);
            let (a, b) = (
                ground(spot + ahead * ball, near),
                ground(spot - ahead * heel, near),
            );
            match mid.or(a).or(b) {
                None => {
                    self.missed = true;
                    y = self.prints[foot].at.y;
                }
                Some(m) => {
                    let (a, b) = (a.unwrap_or(m), b.unwrap_or(m));
                    let tilt = (a - b) / (ball + heel);
                    let bent = (b + tilt * heel - m).abs();
                    // Even ground: the foot lies on it. An edge: it stands on the higher part.
                    if bent < 0.02 * self.leg && tilt.abs() < 0.8 {
                        (y, slope) = (m, tilt.atan());
                    } else {
                        y = m.max(a).max(b);
                    }
                }
            }
        }
        Print {
            at: DVec3::new(spot.x, y, spot.y),
            yaw,
            slope,
        }
    }

    /// Steps from moment `first` on, as many as `steps` rises by.
    fn tread(&mut self, first: usize, count: usize, level: &dyn Fn(f64) -> f64, still: bool) {
        let begin = self.now[first].steps;
        let last = self.now.len() - 1;
        let when = |now: &[Now], u: f64| -> f64 {
            let u = begin + u;
            let i = now[first..].partition_point(|n| n.steps < u) + first;
            if i <= first {
                return first as f64;
            }
            if i > last {
                return last as f64;
            }
            let (a, b) = (now[i - 1].steps, now[i].steps);
            (i - 1) as f64 + (u - a) / (b - a).max(1e-12)
        };
        for j in 0..count {
            let mid = when(&self.now, j as f64 + 0.5);
            let n = self.now[mid as usize];
            // The part of a double step in which a foot is on the ground.
            let duty = mix(0.62, 0.32, n.run);
            let half = 1.0 - duty;
            let foot = (self.made + j) % 2;
            let from = when(&self.now, (j as f64 + 0.5 - half).max(0.0));
            let to = when(&self.now, (j as f64 + 0.5 + half).min(count as f64));
            let (end, wide) = if j + 2 >= count {
                (last, 0.9)
            } else {
                let i = when(&self.now, j as f64 + 1.5).round() as usize;
                (i, mix(0.75, 0.4, self.now[i].run))
            };
            let over = self.now[end];
            let wide = if still { 1.0 } else { wide };
            let print = self.print(foot, over.at, over.yaw, wide, level(end as f64));
            let big = if still {
                0.3
            } else {
                (n.speed / (1.3 * self.body.pace())).clamp(0.35, 1.0)
            };
            let deg = |walk: f64, run: f64| (mix(walk, run, n.run) * big).to_radians();
            let slow = self.now[from as usize].speed / n.speed.max(1e-9);
            let mut swing = Swing {
                from,
                to,
                print,
                lift: self.leg * mix(0.055 * big.max(0.8), 0.24 * big, n.run),
                off: deg(38.0, 55.0) * slow.clamp(0.3, 1.0),
                on: deg(20.0, 6.0),
                tuck: deg(12.0, 70.0),
                jump: false,
            };
            self.clear(foot, &mut swing);
            self.prints[foot] = print;
            self.swings[foot].push(swing);
        }
        self.made += count;
        // Whole steps, so that the next begins with the other foot.
        let whole = begin + count as f64;
        if let Some(n) = self.now.last_mut() {
            n.steps = whole;
        }
    }

    /// Lifts a foot over what lies between its prints.
    fn clear(&self, foot: usize, s: &mut Swing) {
        let Some(ground) = self.ground else { return };
        let a = self.prints[foot].at;
        let b = s.print.at;
        for k in 1..12 {
            let x = f64::from(k) / 12.0;
            let time = way_back(x);
            let mut at = a.lerp(b, x);
            at.y = climb(a.y, b.y, time);
            let ahead = turned(s.print.yaw) * DVec3::Z * self.body.ball;
            for d in [0.0, 1.0] {
                let q = at + ahead * d;
                if let Some(y) = ground(DVec2::new(q.x, q.z), a.y.max(b.y)) {
                    // The part of the lift there is at that point of the way.
                    let share = rise(time).max(0.25);
                    s.lift = s.lift.max((y - at.y + 0.03 * self.leg) / share);
                }
            }
        }
        s.lift = s.lift.min(self.leg * 0.8);
    }

    fn hold(&mut self, count: usize) {
        let mut n = self.last();
        n.speed = 0.0;
        n.amount = 0.0;
        self.now.extend(std::iter::repeat_n(n, count));
    }

    fn turn(&mut self, to: f64) {
        let start = self.last();
        let by = wrap(to - start.yaw);
        if by.abs() < 0.05 {
            return;
        }
        let steps = ((by.abs() / 50f64.to_radians()).ceil() as usize).max(2);
        let count = self.moments(steps as f64 * 0.42 * self.body.pace());
        let first = self.now.len() - 1;
        for k in 1..=count {
            let x = k as f64 / count as f64;
            self.now.push(Now {
                yaw: start.yaw + by * smooth(x),
                steps: start.steps + x * steps as f64,
                amount: 0.35,
                run: 0.0,
                speed: 0.0,
                ..start
            });
        }
        let level = self.level;
        self.tread(first, steps, &|_| level, true);
    }

    /// Length of a step at a speed.
    fn stride(&self, speed: f64, run: f64) -> f64 {
        let v = speed / self.body.pace();
        let walk = (0.8 * (v / 1.35).sqrt()).min(1.0);
        let runs = 1.28 * (v / 3.2).powf(0.8);
        self.leg * mix(walk, runs, run).max(0.05)
    }

    /// Walks and runs that follow each other without a stop.
    fn go(&mut self, legs: &[(Vec<DVec3>, f64, bool)]) {
        let start = self.last();
        let mut through = vec![DVec3::new(start.at.x, self.level, start.at.y)];
        let mut marks = Vec::new();
        for (way, ..) in legs {
            for q in way {
                let p = through[through.len() - 1];
                if DVec2::new(q.x - p.x, q.z - p.z).length() > 1e-3 * self.leg {
                    through.push(*q);
                }
            }
            marks.push(through.len() - 1);
        }
        if through.len() < 2 {
            return;
        }
        let (line, at) = curve(&through, self.leg, 1.5);
        let ends: Vec<f64> = marks.iter().map(|m| at[*m]).collect();
        let mut long = vec![0.0];
        for w in line.windows(2) {
            let d = DVec2::new(w[1].x - w[0].x, w[1].z - w[0].z).length();
            long.push(long[long.len() - 1] + d);
        }
        let ends: Vec<f64> = ends
            .iter()
            .map(|e| long[(*e as usize).min(long.len() - 1)])
            .collect();
        let whole = long[long.len() - 1];
        let place = |s: f64| -> DVec3 {
            let i = long.partition_point(|l| *l <= s).clamp(1, long.len() - 1);
            let t = ((s - long[i - 1]) / (long[i] - long[i - 1]).max(1e-12)).clamp(0.0, 1.0);
            line[i - 1].lerp(line[i], t)
        };
        let size = self.leg;
        let heading = |s: f64| -> f64 {
            let e = 0.05 * size;
            let s = s.clamp(0.0, whole);
            let d = place((s + e).min(whole)) - place((s - e).max(0.0));
            d.x.atan2(d.z)
        };
        let ahead = heading(0.15 * self.leg);
        if wrap(ahead - start.yaw).abs() > 40f64.to_radians() {
            self.turn(ahead);
        }

        let first = self.now.len() - 1;
        let mut n = self.last();
        let begin = n.steps;
        let (mut s, mut v, mut leg) = (0.0, 0.0, 0);
        let mut trail = vec![0.0];
        let pace = self.body.pace();
        while s < whole - 1e-6 {
            while leg + 1 < legs.len() && s >= ends[leg] {
                leg += 1;
            }
            let (_, speed, run) = &legs[leg];
            let haste = (speed * 1.5).max(2.2 * pace);
            // Slow down for what comes, in time.
            let mut most = (1.2 * haste * (whole - s)).sqrt().max(0.12 * speed);
            for k in leg + 1..legs.len() {
                let next = legs[k].1;
                most = most.min((next * next + 1.2 * haste * (ends[k - 1] - s)).sqrt());
            }
            let want = speed.min(most);
            v += (want - v).clamp(-2.0 * haste * self.dt, haste * self.dt);
            v = v.max(0.03 * speed);
            s = (s + v * self.dt).min(whole);
            let runs = smooth((v / pace - 0.7) / 0.9) * f64::from(u8::from(*run));
            n.run += (runs - n.run) * (self.dt / 0.12).min(1.0);
            let brisk = v.max(0.7 * speed);
            n.steps += brisk / self.stride(brisk, n.run) * self.dt;
            n.speed = v;
            n.amount = smooth(v / (1.1 * pace).min(*speed));
            let q = place(s);
            n.at = DVec2::new(q.x, q.z);
            let to = heading(s + v * 0.15);
            n.yaw += wrap(to - n.yaw) * (self.dt / 0.12).min(1.0);
            self.now.push(n);
            trail.push(q.y);
        }
        let made = n.steps - begin;
        let count = (made.round() as usize).max(2);
        for m in &mut self.now[first + 1..] {
            m.steps = begin + (m.steps - begin) * count as f64 / made;
        }
        let last = trail.len() - 1;
        self.tread(
            first,
            count,
            &|t| trail[(t as usize).saturating_sub(first).min(last)],
            false,
        );
        self.level = trail[last];
        let end = self.now.len() - 1;
        self.now[end].speed = 0.0;
        self.now[end].amount = 0.0;
    }

    fn jump(&mut self, to: DVec3, height: f64) {
        let start = self.last();
        let goal = DVec2::new(to.x, to.z);
        let far = goal - start.at;
        if far.length() > 0.25 * self.leg {
            let yaw = far.x.atan2(far.y);
            if wrap(yaw - start.yaw).abs() > 0.2 {
                self.turn(yaw);
            }
        }
        let start = self.last();
        let before = self.prints;
        let prints = [0, 1].map(|f| self.print(f, goal, start.yaw, 1.0, to.y));
        let climb = (prints[0].at.y + prints[1].at.y - before[0].at.y - before[1].at.y) / 2.0;
        let height = height.max(climb + 0.1 * self.leg);
        let up = (2.0 * GRAVITY * height).sqrt();
        let flight = up / GRAVITY + (2.0 * (height - climb) / GRAVITY).sqrt();
        let pace = self.body.pace();
        let (crouch, push, land, rest) = (0.32 * pace, 0.15 * pace, 0.16 * pace, 0.42 * pace);
        let speed = far.length() / (push / 2.0 + flight + land / 2.0);
        let way = far.normalize_or_zero();
        let deep = 0.3 * self.leg;
        let first = self.now.len() - 1;
        let whole = crouch + push + flight + land + rest;
        let count = self.moments(whole);
        let off = first as f64 + (crouch + push) / self.dt;
        let on = off + flight / self.dt;
        for k in 1..=count {
            let t = k as f64 * self.dt;
            let mut n = Now {
                speed: 0.0,
                amount: 0.0,
                ..start
            };
            let deg = |d: f64| d.to_radians();
            let gone;
            if t < crouch {
                let x = smooth(t / crouch);
                n.rise = -deep * x;
                n.bow = deg(32.0) * x;
                n.reach = deg(-50.0) * x;
                gone = 0.0;
            } else if t < crouch + push {
                let x = (t - crouch) / push;
                n.rise = mix(-deep, 0.03 * self.leg, x * x * (2.0 - x));
                n.bow = deg(32.0) * (1.0 - x);
                n.reach = mix(deg(-50.0), deg(110.0), smooth(x));
                gone = speed * push * x * x / 2.0;
            } else if t < crouch + push + flight {
                let a = t - crouch - push;
                let x = a / flight;
                n.air = up * a - GRAVITY * a * a / 2.0 - climb * x;
                n.rise = mix(0.03, -0.05, x) * self.leg;
                n.bow = deg(18.0) * x;
                n.reach = mix(deg(110.0), deg(45.0), smooth(x));
                gone = speed * (push / 2.0 + a);
            } else {
                let a = t - crouch - push - flight;
                let x = (a / land).min(1.0);
                let back = smooth((a - land) / rest);
                n.rise = mix(-0.05 * self.leg, -deep * 0.85, x * (2.0 - x)) * (1.0 - back);
                n.bow = mix(deg(18.0), deg(30.0), smooth(x)) * (1.0 - back);
                n.reach = mix(deg(45.0), deg(15.0), smooth(x)) * (1.0 - back);
                gone = speed * (push / 2.0 + flight + land * (x - x * x / 2.0));
            }
            n.at = start.at + way * gone;
            self.now.push(n);
        }
        let end = self.now.len() - 1;
        self.now[end].at = goal;
        let tuck = 0.16 * self.leg * (height / (0.35 * self.leg)).min(1.4);
        for (f, print) in prints.into_iter().enumerate() {
            self.swings[f].push(Swing {
                from: off,
                to: on,
                print,
                lift: tuck,
                off: 42f64.to_radians(),
                on: -18f64.to_radians(),
                tuck: 0.0,
                jump: true,
            });
            self.prints[f] = print;
        }
        self.level = to.y;
    }

    fn sit(&mut self, seat: DVec3, seconds: f64) {
        self.shift(1.0, seat, 1.15);
        let count = self.moments(seconds);
        self.hold(count);
    }

    /// Down onto a seat, or up from it.
    fn shift(&mut self, to: f64, seat: DVec3, seconds: f64) {
        let start = self.last();
        let count = self.moments(seconds * self.body.pace());
        for k in 1..=count {
            let x = k as f64 / count as f64;
            self.now.push(Now {
                sit: mix(start.sit, to, smooth(x)),
                seat,
                bow: 38f64.to_radians() * (PI * x).sin().powi(2),
                speed: 0.0,
                amount: 0.0,
                ..start
            });
        }
        if let Some(n) = self.now.last_mut() {
            n.bow = 0.0;
        }
    }
}

/// A smooth way through points, and at which index of it each of them is. `wide`: how many leg
/// lengths before a sharp corner on the level the turn begins.
pub(crate) fn curve(points: &[DVec3], leg: f64, wide: f64) -> (Vec<DVec3>, Vec<f64>) {
    let flat = |a: DVec3, b: DVec3| DVec2::new(a.x - b.x, a.z - b.z).length();
    // Beside a sharp corner a long way would bulge by a step or more, off a stair or into a
    // wall: a point more keeps it straight up to there.
    let given = points;
    // How far from the corner: a turn on the level has room, one on a stair must be tight.
    let near = |i: usize| -> Option<f64> {
        (i > 0 && i + 1 < given.len()).then_some(())?;
        {
            let [a, b] = [given[i] - given[i - 1], given[i + 1] - given[i]]
                .map(|d| DVec2::new(d.x, d.z).normalize_or_zero());
            let stairs = |j: usize| (given[j + 1].y - given[j].y).abs() > 0.3 * leg;
            let climbs = stairs(i - 1) || stairs(i);
            (a.dot(b) < if climbs { 0.995 } else { 0.64 })
                .then_some(if climbs { 0.9 } else { wide } * leg)
        }
    };
    let mut points = vec![given[0]];
    let mut own = vec![true];
    for i in 0..given.len() - 1 {
        let (b, c) = (given[i], given[i + 1]);
        let long = flat(b, c);
        for (end, near) in [(false, near(i)), (true, near(i + 1))] {
            if let Some(near) = near.filter(|n| long > 3.0 * n) {
                let by = near / long;
                points.push(b.lerp(c, if end { 1.0 - by } else { by }));
                own.push(false);
            }
        }
        points.push(c);
        own.push(true);
    }
    let n = points.len();
    let mut out = vec![points[0]];
    let mut at = vec![0.0];
    for i in 0..n - 1 {
        let (b, c) = (points[i], points[i + 1]);
        // Centripetal: it does not loop at sharp corners.
        let a = if i > 0 { points[i - 1] } else { b * 2.0 - c };
        let d = if i + 2 < n {
            points[i + 2]
        } else {
            c * 2.0 - b
        };
        let gap = |p, q| flat(p, q).sqrt().max(1e-6);
        let (t1, t2) = (gap(a, b), gap(a, b) + gap(b, c));
        let t3 = t2 + gap(c, d);
        let count = ((flat(b, c) / (0.04 * leg)).ceil() as usize).clamp(4, 2000);
        for k in 1..=count {
            let x = k as f64 / count as f64;
            let t = mix(t1, t2, x);
            let on = |p: DVec3, q: DVec3, u: f64, v: f64| p.lerp(q, (t - u) / (v - u));
            let (p, q, r) = (on(a, b, 0.0, t1), on(b, c, t1, t2), on(c, d, t2, t3));
            let mut s = on(on(p, q, 0.0, t2), on(q, r, t1, t3), t1, t2);
            // Heights run straight from point to point.
            s.y = mix(b.y, c.y, x);
            out.push(if k == count { c } else { s });
        }
        if own[i + 1] {
            at.push((out.len() - 1) as f64);
        }
    }
    (out, at)
}

/// How high a foot is over its way.
fn rise(s: f64) -> f64 {
    (PI * s.clamp(0.0, 1.0).powf(0.8)).sin().max(0.0).powf(1.5)
}

/// The height of a swinging foot between two prints: up early, down late.
fn climb(a: f64, b: f64, x: f64) -> f64 {
    let x = if b > a { x * 1.7 } else { x * 1.7 - 0.7 };
    mix(a, b, smooth(x))
}

/// The time at which a swinging foot has made a part of its way.
fn way_back(x: f64) -> f64 {
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..20 {
        let m = (a + b) / 2.0;
        if smooth(m) < x {
            a = m;
        } else {
            b = m;
        }
    }
    a
}

/// Rounds off what changes at once, within `reach` moments either way.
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

struct Footing {
    base: DVec3,
    yaw: f64,
    pitch: f64,
    slope: f64,
    toes: f64,
    lift: f64,
}

/// A foot at a moment.
fn footing(first: Print, swings: &[Swing], t: f64, dt: f64) -> Footing {
    let i = swings.partition_point(|s| s.from <= t);
    let print = |i: usize| if i == 0 { first } else { swings[i - 1].print };
    if i > 0 && t < swings[i - 1].to {
        let s = swings[i - 1];
        let (a, b) = (print(i - 1), s.print);
        let x = (t - s.from) / (s.to - s.from).max(1e-9);
        let e = if s.jump { x } else { smooth(x) };
        let tip = (PI * x).sin() * (1.0 - x) * 2.0;
        let up = if s.jump {
            (PI * x).sin().powi(2)
        } else {
            rise(x)
        };
        return Footing {
            base: DVec3::new(
                mix(a.at.x, b.at.x, e),
                if s.jump {
                    mix(a.at.y, b.at.y, e)
                } else {
                    climb(a.at.y, b.at.y, x)
                },
                mix(a.at.z, b.at.z, e),
            ),
            yaw: a.yaw + wrap(b.yaw - a.yaw) * e,
            pitch: mix(s.off, -s.on, smooth(x)) + s.tuck * tip,
            slope: mix(a.slope, b.slope, e),
            toes: s.off.max(0.0) * (1.0 - smooth(x * 3.0))
                + (-s.on).max(0.0) * smooth(x * 3.0 - 2.0),
            lift: s.lift * up,
        };
    }
    let p = print(i);
    let mut pitch = 0.0;
    let begin = if i > 0 { swings[i - 1].to } else { -1e9 };
    let end = swings.get(i).map_or(1e18, |s| s.from);
    let long = (end - begin) * dt;
    if i > 0 {
        let down = (0.3 * long).min(0.13);
        let left = 1.0 - (t - begin) * dt / down.max(1e-9);
        pitch -= swings[i - 1].on * left.max(0.0).powi(2);
    }
    if let Some(next) = swings.get(i) {
        let up = (0.5 * long).min(0.3);
        // It leaves the ground turning, and goes on so in the air.
        let gone = 1.0 - (end - t) * dt / up.max(1e-9);
        pitch += next.off * gone.max(0.0).powf(1.6);
    }
    Footing {
        base: p.at,
        yaw: p.yaw,
        pitch,
        slope: p.slope,
        toes: pitch.max(0.0),
        lift: 0.0,
    }
}

/// The turn that takes one bone and its hinge to another.
pub(crate) fn carried(from: (DVec3, DVec3), to: (DVec3, DVec3)) -> DQuat {
    let frame = |(bone, hinge): (DVec3, DVec3)| {
        let x = bone.normalize_or(DVec3::NEG_Y);
        let y = (hinge - x * x.dot(hinge)).normalize_or(x.any_orthonormal_vector());
        DMat3::from_cols(x, y, x.cross(y))
    };
    DQuat::from_mat3(&(frame(to) * frame(from).transpose())).normalize()
}

/// The hinge of a limb as built: it bends forward (its lower half swings towards +Z).
fn hinge(bone: DVec3, toward: DVec3) -> DVec3 {
    let h = bone.normalize_or(DVec3::NEG_Y).cross(toward);
    if h.length() > 0.2 {
        h
    } else {
        bone.normalize_or(DVec3::NEG_Y).cross(DVec3::Y)
    }
}

/// Bends a leg so that it ends at a point; knees towards `ahead`.
pub fn bend(limb: &Limb, top: DVec3, end: DVec3, ahead: DVec3) -> [DQuat; 2] {
    // The knee was built to bend its shin back.
    bent(limb, top, end, ahead, DVec3::Z)
}

/// The same for an arm, whose elbow points back.
pub fn bend_arm(limb: &Limb, top: DVec3, end: DVec3, elbow: DVec3) -> [DQuat; 2] {
    bent(limb, top, end, elbow, DVec3::NEG_Z)
}

fn bent(limb: &Limb, top: DVec3, end: DVec3, ahead: DVec3, built: DVec3) -> [DQuat; 2] {
    let (a, b) = limb.lengths();
    let to = end - top;
    let far = to
        .length()
        .clamp((a - b).abs() + 1e-3 * (a + b), (a + b) * (1.0 - 1e-6));
    let to = to.normalize_or(DVec3::NEG_Y);
    let axis = to.cross(ahead).normalize_or(DVec3::NEG_X);
    let out = axis.cross(to);
    let c = ((a * a + far * far - b * b) / (2.0 * a * far)).clamp(-1.0, 1.0);
    let upper = to * c + out * (1.0 - c * c).max(0.0).sqrt();
    let lower = (to * far - upper * a).normalize_or(to);
    let (u, l) = (limb.middle - limb.top, limb.end - limb.middle);
    [
        carried((u, hinge(u, built)), (upper, axis)),
        carried((l, hinge(l, built)), (lower, axis)),
    ]
}

/// An arm in the frame of the chest: where the upper half points, which way the elbow bends
/// the lower one, and how far.
#[derive(Clone, Copy)]
struct Held {
    bone: DVec3,
    toward: DVec3,
    bend: f64,
}

impl Held {
    fn mix(self, o: Held, t: f64) -> Held {
        Held {
            bone: self.bone.lerp(o.bone, t).normalize_or(self.bone),
            toward: self.toward.lerp(o.toward, t).normalize_or(self.toward),
            bend: mix(self.bend, o.bend, t),
        }
    }

    fn pose(self, limb: &Limb) -> [DQuat; 2] {
        let bone = self.bone.normalize_or(DVec3::NEG_Y);
        let side = (self.toward - bone * bone.dot(self.toward))
            .normalize_or(bone.any_orthonormal_vector());
        let axis = bone.cross(side);
        let (s, c) = self.bend.sin_cos();
        let (u, l) = (limb.middle - limb.top, limb.end - limb.middle);
        [
            carried((u, hinge(u, DVec3::Z)), (bone, axis)),
            carried((l, hinge(l, DVec3::Z)), (bone * c + side * s, axis)),
        ]
    }
}

/// Hanging, swung forward by an angle and a little out.
fn hung(side: f64, forward: f64, out: f64, bend: f64, inward: f64) -> Held {
    let turn = DQuat::from_rotation_x(-forward) * DQuat::from_rotation_z(side * out);
    Held {
        bone: turn * DVec3::NEG_Y,
        toward: turn * DVec3::new(-side * inward, 0.0, 1.0),
        bend,
    }
}

pub struct Start {
    pub at: DVec2,
    pub yaw: f64,
    pub level: f64,
    /// Where the feet are, if not where they were built.
    pub feet: Option<[DVec3; 2]>,
    pub frames_per_second: f64,
    /// Seconds, for breathing on without a jump.
    pub clock: f64,
}

/// The frames from the start on, or `None` where they would be more than `most`.
pub fn perform(
    body: &Body,
    steps: &[Step],
    start: &Start,
    ground: Option<&Ground>,
    most: usize,
) -> Option<(Moved, bool)> {
    let leg = body.leg();
    let dt = 1.0 / (start.frames_per_second * FINE as f64);
    let still = Now {
        at: start.at,
        yaw: start.yaw,
        steps: 0.0,
        speed: 0.0,
        amount: 0.0,
        run: 0.0,
        air: 0.0,
        rise: 0.0,
        bow: 0.0,
        reach: 0.0,
        sit: 0.0,
        seat: DVec3::ZERO,
        wave: 0.0,
        cheer: 0.0,
        carry: 0.0,
        look: DVec2::ZERO,
    };
    let zero = Print {
        at: DVec3::new(start.at.x, start.level, start.at.y),
        yaw: start.yaw,
        slope: 0.0,
    };
    let mut plan = Plan {
        body,
        leg,
        dt,
        ground,
        now: vec![still],
        level: start.level,
        prints: [zero; 2],
        swings: [Vec::new(), Vec::new()],
        made: 0,
        missed: false,
    };
    let prints = [0, 1].map(|f| plan.print(f, start.at, start.yaw, 1.0, start.level));
    plan.prints = prints;
    if let Some(feet) = start.feet {
        for (p, f) in plan.prints.iter_mut().zip(feet) {
            (p.at.x, p.at.z) = (f.x, f.z);
        }
    }
    let first = plan.prints;

    let mut spans = Vec::new();
    let mut i = 0;
    let head = body.head.unwrap_or(body.hips * 1.8);
    while i < steps.len() {
        let begin = plan.now.len() - 1;
        if plan.last().sit > 0.0 && !matches!(steps[i].act, Act::Sit { .. }) {
            let seat = plan.last().seat;
            plan.shift(0.0, seat, 1.0);
        }
        if let Some(yaw) = steps[i].face {
            plan.turn(yaw);
        }
        let mut next = i + 1;
        let mut cuts = Vec::new();
        match &steps[i].act {
            Act::Stand { seconds } => {
                let n = plan.moments(*seconds);
                plan.hold(n);
            }
            Act::Go { .. } => {
                let mut legs = Vec::new();
                while let Some(Step {
                    act: Act::Go { way, speed, run },
                    ..
                }) = steps.get(i + legs.len())
                {
                    legs.push((way.clone(), *speed, *run));
                }
                next = i + legs.len();
                plan.go(&legs);
                // The moment each part of the way ends.
                let mut k = begin;
                for (way, ..) in &legs[..legs.len() - 1] {
                    let goal = way.last().map_or(DVec2::ZERO, |g| DVec2::new(g.x, g.z));
                    let near = |n: &Now| (n.at - goal).length();
                    let best = (k..plan.now.len())
                        .min_by(|a, b| near(&plan.now[*a]).total_cmp(&near(&plan.now[*b])));
                    k = best.unwrap_or(k);
                    cuts.push(k);
                }
            }
            Act::Jump { to, height } => plan.jump(*to, *height),
            Act::Sit { seat, seconds } => plan.sit(*seat, *seconds),
        }
        if plan.now.len() > most * FINE + 1 {
            return None;
        }
        cuts.push(plan.now.len() - 1);
        let mut from = begin;
        for (step, to) in steps[i..next].iter().zip(cuts) {
            for n in &mut plan.now[from + usize::from(from > 0)..=to] {
                match step.arms {
                    Arms::Swing => {}
                    Arms::Wave => n.wave = 1.0,
                    Arms::Cheer => n.cheer = 1.0,
                    Arms::Carry => n.carry = 1.0,
                }
                if let Some(look) = step.look {
                    let eye = DVec3::new(n.at.x, start.level + head.y, n.at.y);
                    let d = turned(-n.yaw) * (look - eye);
                    let side = d.x.atan2(d.z).clamp(-1.25, 1.25);
                    let down = (-d.y).atan2(DVec2::new(d.x, d.z).length());
                    n.look = DVec2::new(side, down.clamp(-0.7, 0.7));
                }
            }
            spans.push((from.div_ceil(FINE), to.div_ceil(FINE)));
            from = to;
        }
        // What the arms and head do holds for one step only.
        if let Some(n) = plan.now.last_mut() {
            (n.wave, n.cheer, n.carry, n.look) = (0.0, 0.0, 0.0, DVec2::ZERO);
        }
        i = next;
    }
    // To a whole frame.
    let rest = plan.now.len().wrapping_sub(1) % FINE;
    if rest > 0 {
        plan.hold(FINE - rest);
    }
    let quick = (0.36 / dt) as usize;
    for get in [
        (|n| &mut n.wave) as fn(&mut Now) -> &mut f64,
        |n| &mut n.cheer,
        |n| &mut n.carry,
        |n| &mut n.look.x,
        |n| &mut n.look.y,
        |n| &mut n.amount,
    ] {
        soften(&mut plan.now, quick, get);
    }
    let ends = Print {
        at: DVec3::new(plan.last().at.x, plan.level, plan.last().at.y),
        yaw: plan.last().yaw,
        slope: 0.0,
    };
    let frames = postures(&plan, first, start.clock);
    let ways = plan.now.iter().step_by(FINE).map(|n| n.at).collect();
    let moved = Moved {
        frames,
        spans,
        ends,
        ways,
    };
    Some((moved, plan.missed))
}

fn postures(plan: &Plan, first: [Print; 2], clock: f64) -> Vec<Posture> {
    let body = plan.body;
    let leg = plan.leg;
    let count = (plan.now.len() - 1) / FINE + 1;
    let feet: Vec<[Footing; 2]> = (0..count)
        .map(|f| {
            let t = (f * FINE) as f64;
            [0, 1].map(|k| footing(first[k], &plan.swings[k], t, plan.dt))
        })
        .collect();
    // The ground under the body: between the feet, rounded off.
    let under = |f: usize| (feet[f][0].base.y + feet[f][1].base.y) / 2.0;
    let round = (0.12 / (plan.dt * FINE as f64)).round() as usize;
    let level = |f: usize| {
        let half = round.min(f).min(count - 1 - f);
        (f - half..=f + half).map(under).sum::<f64>() / (2 * half + 1) as f64
    };

    let mut ankles = Vec::with_capacity(count);
    let mut turns = Vec::with_capacity(count);
    let mut hips = Vec::with_capacity(count);
    let mut drops = Vec::with_capacity(count);
    for (f, foot) in feet.iter().enumerate() {
        let n = plan.now[f * FINE];
        let time = clock + (f * FINE) as f64 * plan.dt;
        // The left foot swings in even steps.
        let side = (PI * n.steps).sin();
        let front = -(PI * n.steps).cos();
        let a = n.amount;
        let deg = |walk: f64, run: f64| (mix(walk, run, n.run) * a).to_radians();
        let idle = (1.0 - a) * (1.0 - n.sit);
        let ahead = plan.now[(f * FINE + FINE).min(plan.now.len() - 1)].yaw;
        let behind = plan.now[(f * FINE).saturating_sub(FINE)].yaw;
        let spin = wrap(ahead - behind) / (2.0 * FINE as f64 * plan.dt);
        // Into the curve.
        let lean = (n.speed * spin / GRAVITY).atan().clamp(-0.4, 0.4);
        let tilt = DQuat::from_rotation_z(-lean);
        let brisk = (n.speed / (1.35 * body.pace())).clamp(0.6, 1.5);
        let bow = n.bow + deg(2.5, 9.0) * brisk;
        let pelvis = tilt
            * DQuat::from_rotation_y(-front * deg(6.0, 8.0))
            * DQuat::from_rotation_z(-side * deg(4.0, 5.0))
            * DQuat::from_rotation_x(bow * 0.55 - 0.12 * n.sit);
        let breath = (TAU * time / 3.7).sin();
        let chest = tilt
            * DQuat::from_rotation_y(front * deg(5.0, 9.0))
            * DQuat::from_rotation_z(side * deg(1.5, 1.0))
            * DQuat::from_rotation_x(bow - 0.012 * breath * (1.0 - a) + 0.05 * n.sit);
        let yaw = turned(n.yaw);
        turns.push((yaw * pelvis, yaw * chest));

        let sway = -side * leg * mix(0.028, 0.012, n.run) * a
            + (TAU * time / 5.3).sin() * 0.008 * leg * idle;
        // Highest in the middle of a step when walking, lowest there when running.
        let bob = -(TAU * n.steps).cos() * leg * mix(0.018, -0.045, n.run) * a;
        let low = mix(0.012, 0.05, n.run) * a + 0.006;
        let stand = DVec3::new(n.at.x, level(f) + n.air, n.at.y)
            + yaw * DVec3::new(sway, 0.0, body.hips.z + 0.35 * leg * n.bow.sin() * -0.35)
            + DVec3::Y * (body.hips.y - low * leg + bob + n.rise);
        // Back first, then down.
        let back = smooth(n.sit * 1.25);
        let at = DVec3::new(
            mix(stand.x, n.seat.x, back),
            mix(stand.y, n.seat.y, n.sit),
            mix(stand.z, n.seat.z, back),
        );
        hips.push(at);

        let spots = [0, 1].map(|k| {
            let g = &foot[k];
            let high = body.legs[k].end.y;
            let (ball, heel) = (body.ball, body.ball * 0.45);
            let (s, c) = g.pitch.sin_cos();
            // Rolls over the ball, or over the heel.
            let off = if g.pitch > 0.0 {
                DVec3::new(0.0, high * c + ball * s, ball + high * s - ball * c)
            } else {
                DVec3::new(0.0, high * c - heel * s, -heel + high * s + heel * c)
            };
            let lie = turned(g.yaw) * DQuat::from_rotation_x(-g.slope);
            g.base + lie * off + DVec3::Y * (g.lift + n.air)
        });
        // No higher than the legs reach.
        let mut drop: f64 = 0.0;
        for (k, spot) in spots.iter().enumerate() {
            let (p, q) = body.legs[k].lengths();
            let most = (p + q) * 0.992;
            let top = at + yaw * pelvis * (body.legs[k].top - body.hips);
            let aside = DVec2::new(spot.x - top.x, spot.z - top.z).length();
            let reach = (most * most - aside * aside).max(0.0).sqrt();
            drop = drop.min(spot.y + reach - top.y);
        }
        drops.push(drop);
        ankles.push(spots);
    }
    // Go down in time for it, not all at once.
    let least = |f: usize| {
        let (a, b) = (f.saturating_sub(1), (f + 1).min(count - 1));
        drops[a..=b].iter().copied().fold(0.0, f64::min)
    };
    let eased = |f: usize| {
        let get = |d: i64| least((f as i64 + d).clamp(0, count as i64 - 1) as usize);
        (get(-1) + 2.0 * get(0) + get(1)) / 4.0
    };

    (0..count)
        .map(|f| {
            let n = plan.now[f * FINE];
            let time = clock + (f * FINE) as f64 * plan.dt;
            let (pelvis, chest) = turns[f];
            let at = hips[f] + DVec3::Y * eased(f).min(0.0).max(-leg);
            let mut legs = [[DQuat::IDENTITY; 2]; 2];
            let mut soles = [DQuat::IDENTITY; 2];
            for k in 0..2 {
                let g = &feet[f][k];
                let out = if k == 0 { 0.09 } else { -0.09 };
                let facing = n.yaw + wrap(g.yaw - n.yaw) * 0.5;
                let ahead = turned(facing) * DVec3::new(out, 0.0, 1.0);
                let top = at + pelvis * (body.legs[k].top - body.hips);
                legs[k] = bend(&body.legs[k], top, ankles[f][k], ahead);
                soles[k] = turned(g.yaw) * DQuat::from_rotation_x(g.pitch - g.slope);
            }
            let front = -(PI * n.steps).cos();
            let a = n.amount;
            let mut arms = [[DQuat::IDENTITY; 2]; 2];
            for (k, arm) in arms.iter_mut().enumerate() {
                let Some(limb) = &body.arms[k] else { continue };
                let side = if k == 0 { 1.0 } else { -1.0 };
                // Against the leg of its side.
                let to = -front * side;
                let brisk = (n.speed / (1.35 * body.pace())).clamp(0.6, 1.6);
                let walk = hung(
                    side,
                    (to * 21.0 * brisk + 2.0).to_radians() * a,
                    0.13,
                    (10.0 + a * (8.0 + 9.0 * to)).to_radians(),
                    0.1,
                );
                let run = hung(
                    side,
                    (to * 42.0 - 8.0).to_radians(),
                    0.16,
                    (88.0 + 14.0 * to).to_radians(),
                    0.35,
                );
                let mut held = walk.mix(run, n.run * a);
                if n.reach != 0.0 {
                    let up = hung(side, n.reach, 0.25, 0.45, 0.1);
                    held = held.mix(up, smooth(n.reach.abs() * 4.0));
                }
                if n.sit > 0.0 {
                    let lap = hung(side, 0.5, 0.16, 0.95, 0.25);
                    held = held.mix(lap, n.sit);
                }
                let beat = (TAU * time * 1.7).sin();
                if n.wave > 0.0 && k == 1 {
                    let wave = Held {
                        bone: DVec3::new(side * 0.86, 0.12, 0.3),
                        toward: DVec3::new(-side * 0.1, 1.0, 0.12),
                        bend: 1.42 + 0.42 * beat,
                    };
                    held = held.mix(wave, smooth(n.wave));
                }
                if n.cheer > 0.0 {
                    let up = Held {
                        bone: DVec3::new(side * 0.62, 0.75 + 0.12 * beat, 0.12),
                        toward: DVec3::new(-side * 0.5, 0.8, 0.2),
                        bend: 0.55 - 0.25 * beat,
                    };
                    held = held.mix(up, smooth(n.cheer));
                }
                if n.carry > 0.0 {
                    let load = hung(side, 0.35, 0.2, 1.3, 0.2);
                    held = held.mix(load, smooth(n.carry));
                }
                *arm = held.pose(limb).map(|q| chest * q);
            }
            // The head stays level and looks ahead.
            let yaw = turned(n.yaw);
            let level = yaw.slerp(chest, 0.2);
            let look = DQuat::from_rotation_y(n.look.x) * DQuat::from_rotation_x(n.look.y);
            Posture {
                hips_at: at,
                hips: pelvis,
                chest,
                head: level * look,
                legs,
                feet: soles,
                toes: [0, 1].map(|k| feet[f][k].toes),
                arms,
                ankles: ankles[f],
            }
        })
        .collect()
}

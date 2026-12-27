//! Cars in the streets of a `city`: each drives on along its lane, goes straight on or turns to
//! the near side at crossroads, keeps its distance and waits at red lights.

use glam::DVec2;

use super::city::{arms, way, Dice, Streets, LANE, STOP};

/// Metres between two points of a way.
const STEP: f64 = 0.5;
/// Seconds of green, yellow, and red for all.
const GREEN: f64 = 9.0;
const YELLOW: f64 = 2.5;
const CLEAR: f64 = 2.5;
/// Seconds driven before the first frame, so that they are spread as in real streets.
const BEFORE: f64 = 24.0;
/// How far a turn to the near side swings out, and one over the other lane at a corner.
const NEAR_TURN: f64 = 6.6;
const FAR_TURN: f64 = 9.0;

#[derive(Debug, Clone)]
pub struct Ride {
    /// Which of the cars asked for.
    pub car: usize,
    /// `[x, z]` every half metre.
    pub path: Vec<[f64; 2]>,
    /// Metres from the start of the path to the middle of the car, for every frame.
    pub gone: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Red,
    Yellow,
    Green,
}

/// For those who drive along x and those along z.
pub fn lights(seconds: f64) -> [Light; 2] {
    let half = GREEN + YELLOW + CLEAR;
    let t = (seconds + BEFORE).rem_euclid(2.0 * half);
    let of = |t: f64| match t {
        t if t < 0.0 => Light::Red,
        t if t < GREEN => Light::Green,
        t if t < GREEN + YELLOW => Light::Yellow,
        _ => Light::Red,
    };
    [of(t), of(t - half)]
}

/// The seconds from 0 on when a light changes.
pub fn changes(until: f64) -> Vec<f64> {
    let half = GREEN + YELLOW + CLEAR;
    let mut out = Vec::new();
    let mut k = 0.0;
    loop {
        for t in [0.0, GREEN, GREEN + YELLOW] {
            let at = k * half + t - BEFORE;
            if at > until {
                return out;
            }
            if at > 0.0 {
                out.push(at);
            }
        }
        k += 1.0;
    }
}

/// Where a car waits: how far along its way, and which light it looks at.
struct Halt {
    at: f64,
    axis: usize,
}

struct Way {
    points: Vec<DVec2>,
    /// The fastest it may go at each point.
    most: Vec<f64>,
    halts: Vec<Halt>,
}

impl Way {
    fn at(&self, s: f64) -> DVec2 {
        let k = (s / STEP).max(0.0);
        let i = (k as usize).min(self.points.len() - 2);
        let (a, b) = (self.points[i], self.points[i + 1]);
        a + (b - a) * (k - i as f64)
    }
}

/// A place in a street to start from: the crossroads behind, the way ahead, metres from there.
#[derive(Clone, Copy)]
struct Start {
    node: [usize; 2],
    d: usize,
    off: f64,
}

struct Net<'a> {
    s: &'a Streets,
}

impl Net<'_> {
    fn place(&self, [i, j]: [usize; 2]) -> DVec2 {
        DVec2::new(self.s.xs[i], self.s.zs[j])
    }

    fn next(&self, [i, j]: [usize; 2], d: usize) -> Option<[usize; 2]> {
        match d {
            0 => (i + 1 < self.s.xs.len()).then(|| [i + 1, j]),
            1 => (j + 1 < self.s.zs.len()).then(|| [i, j + 1]),
            2 => i.checked_sub(1).map(|i| [i, j]),
            _ => j.checked_sub(1).map(|j| [i, j]),
        }
    }

    /// Towards the pavement on the near side.
    fn side(&self, d: usize) -> DVec2 {
        let w = way(d);
        DVec2::new(-w.y, w.x) * if self.s.left { -1.0 } else { 1.0 }
    }

    /// The way of one car from its start on, this long at least.
    fn route(&self, from: Start, long: f64, half: f64, fast: f64, dice: &mut Dice) -> Way {
        // +x turned to its right, seen from above, is +z.
        let (near, far) = if self.s.left { (3, 1) } else { (1, 3) };
        let (mut node, mut d) = (from.node, from.d);
        let mut line = vec![self.place(node) + way(d) * from.off + self.side(d) * LANE];
        let mut sharp = vec![f64::INFINITY];
        let mut halts = Vec::new();
        let mut length = 0.0;
        while length < long {
            let to = self.next(node, d).expect("a street goes on there");
            let c = self.place(to);
            let count = arms(self.s, to[0], to[1]);
            let straight = self.next(to, d).is_some();
            let turn = |by: usize| self.next(to, (d + by) % 4).is_some();
            let by = if count == 2 {
                if turn(near) {
                    near
                } else {
                    far
                }
            } else if straight && (!turn(near) || dice.roll() < 0.68) {
                0
            } else {
                near
            };
            let lane = c + self.side(d) * LANE;
            let mut add = |p: DVec2, r: f64| {
                length += p.distance(*line.last().expect("has a start"));
                line.push(p);
                sharp.push(r);
                line.len() - 1
            };
            if count > 2 {
                halts.push(add(lane - way(d) * (STOP + half + 0.4), f64::INFINITY));
            }
            if by == 0 {
                add(lane + way(d) * STOP, f64::INFINITY);
            } else {
                let e = (d + by) % 4;
                // Where the middles of the two lanes meet.
                let meet = c + self.side(d) * LANE + self.side(e) * LANE;
                let r = if by == near { NEAR_TURN } else { FAR_TURN };
                let hub = meet - way(d) * r + way(e) * r;
                for i in 0..=16 {
                    let a = f64::from(i) / 16.0 * std::f64::consts::FRAC_PI_2;
                    add(hub - way(e) * r * a.cos() + way(d) * r * a.sin(), r);
                }
                d = e;
            }
            node = to;
        }
        // Points every half metre.
        let axis = |i: usize| {
            let w = line[i] - line[i - 1];
            usize::from(w.y.abs() > w.x.abs())
        };
        let mut out = Way {
            points: vec![line[0]],
            most: vec![fast],
            halts: Vec::new(),
        };
        let mut done = 0.0;
        for i in 1..line.len() {
            let piece = line[i].distance(line[i - 1]);
            let bend = sharp[i].min(sharp[i - 1]);
            let bend = if sharp[i - 1].is_infinite() {
                f64::INFINITY
            } else {
                bend
            };
            while (out.points.len() as f64) * STEP <= done + piece {
                let t = (out.points.len() as f64 * STEP - done) / piece;
                out.points.push(line[i - 1].lerp(line[i], t));
                out.most.push(fast.min((1.9 * bend).sqrt()));
            }
            done += piece;
            if halts.contains(&i) {
                out.halts.push(Halt {
                    at: done,
                    axis: axis(i),
                });
            }
        }
        for i in (1..out.most.len()).rev() {
            let v = (out.most[i].powi(2) + 2.0 * 1.6 * STEP).sqrt();
            out.most[i - 1] = out.most[i - 1].min(v);
        }
        out
    }
}

struct Car {
    way: Way,
    half: f64,
    s: f64,
    v: f64,
    /// Which of its halts comes next.
    halt: usize,
}

impl Car {
    /// Its tail, middle and nose.
    fn body(&self) -> [DVec2; 3] {
        let h = self.half * 0.9;
        [
            self.way.at(self.s - h),
            self.way.at(self.s),
            self.way.at(self.s + h),
        ]
    }
}

/// Lets cars of these lengths drive for so many frames after the first. There may be fewer rides
/// than cars, if the streets are full.
pub fn drive(streets: &Streets, lengths: &[f64], frames: usize, fps: f64, seed: u64) -> Vec<Ride> {
    let net = Net { s: streets };
    let mut dice = Dice::new(seed, 5);
    let mut starts = Vec::new();
    for i in 0..streets.xs.len() {
        for j in 0..streets.zs.len() {
            for d in 0..4 {
                let Some(to) = net.next([i, j], d) else {
                    continue;
                };
                let long = net.place([i, j]).distance(net.place(to));
                let n = ((long - 2.0 * STOP - 8.0) / 17.0).floor() as i32;
                for k in 0..=n.max(0) {
                    let off = STOP + 5.0 + f64::from(k) * 17.0;
                    starts.push((
                        dice.roll(),
                        Start {
                            node: [i, j],
                            d,
                            off,
                        },
                    ));
                }
            }
        }
    }
    starts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let before = (BEFORE * fps).round() as usize;
    let long = (before + frames) as f64 / fps * 14.0 + 80.0;
    let mut cars: Vec<Car> = (lengths.iter().zip(&starts))
        .map(|(length, (_, start))| {
            let half = length / 2.0;
            let fast = 10.5 + 2.6 * dice.roll();
            Car {
                way: net.route(*start, long, half, fast, &mut dice),
                half,
                s: 0.0,
                v: 6.0,
                halt: 0,
            }
        })
        .collect();
    let mut gone: Vec<Vec<f64>> = cars.iter().map(|c| vec![c.s]).collect();
    let dt = 1.0 / fps;
    for step in 0..before + frames {
        let now = lights((step as f64 - before as f64) / fps);
        let bodies: Vec<[DVec2; 3]> = cars.iter().map(Car::body).collect();
        let speeds: Vec<f64> = cars.iter().map(|c| c.v).collect();
        for (i, c) in cars.iter_mut().enumerate() {
            // What is in its way: how far, and how fast that goes.
            let mut ahead: Option<(f64, f64)> = None;
            let mut meet = |gap: f64, v: f64| {
                if ahead.is_none_or(|a| gap < a.0) {
                    ahead = Some((gap, v));
                }
            };
            let nose = c.s + c.half;
            let see = 14.0 + c.v * 3.2;
            for (j, b) in bodies.iter().enumerate() {
                if i == j || b[1].distance(bodies[i][1]) > see + 14.0 {
                    continue;
                }
                let from = (c.s / STEP) as usize + 1;
                let to = ((nose + see) / STEP) as usize;
                let on = |p: &DVec2| {
                    (from..to.min(c.way.points.len()))
                        .find(|k| c.way.points[*k].distance_squared(*p) < 1.5 * 1.5)
                        .map(|k| k as f64 * STEP)
                };
                if let Some(s) = b.iter().filter_map(on).min_by(f64::total_cmp) {
                    meet((s - nose).max(0.05), speeds[j]);
                }
            }
            while c.halt < c.way.halts.len() && c.way.halts[c.halt].at < c.s - 0.8 {
                c.halt += 1;
            }
            if let Some(h) = c.way.halts.get(c.halt) {
                let left = h.at - c.s;
                let stop = match now[h.axis] {
                    Light::Red => left > -0.8,
                    Light::Yellow => left > c.v * c.v / (2.0 * 3.2),
                    // Not into crossroads one cannot leave.
                    Light::Green => {
                        let room = 2.0 * STOP + 2.0 * c.half + 3.0;
                        left < 12.0 && ahead.is_some_and(|a| a.0 - left < room && a.1 < 1.5)
                    }
                };
                if stop && left < see {
                    let gap = left + 2.0;
                    if ahead.is_none_or(|a| gap < a.0) {
                        ahead = Some((gap.max(0.05), 0.0));
                    }
                }
            }
            let k = (c.s / STEP) as usize;
            let most = c.way.most[k.min(c.way.most.len() - 1)];
            // The intelligent driver model of Treiber, Hennecke and Helbing.
            let (pull, brake) = (1.7, 2.4);
            let mut a = pull * (1.0 - (c.v / most).powi(4)).max(-2.4);
            if let Some((gap, v)) = ahead {
                let want =
                    2.0 + (c.v * 1.1 + c.v * (c.v - v) / (2.0 * f64::sqrt(pull * brake))).max(0.0);
                a -= pull * (want / gap).powi(2);
            }
            c.v = (c.v + a.clamp(-7.5, pull) * dt).max(0.0);
            c.s += c.v * dt;
            gone[i].push(c.s);
        }
    }
    cars.into_iter()
        .zip(gone)
        .enumerate()
        .map(|(car, (c, gone))| Ride {
            car,
            path: c.way.points.iter().map(|p| p.to_array()).collect(),
            gone: gone[before..].to_vec(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streets(left: bool) -> Streets {
        Streets {
            xs: vec![-160.0, -60.0, 60.0, 160.0],
            zs: vec![-120.0, -40.0, 40.0, 120.0],
            left,
        }
    }

    /// Middle and direction of a car at one frame.
    fn stands(r: &Ride, f: usize) -> (DVec2, DVec2) {
        let at = |s: f64| {
            let i = ((s / STEP).max(0.0) as usize).min(r.path.len() - 2);
            let (a, b) = (
                DVec2::from_array(r.path[i]),
                DVec2::from_array(r.path[i + 1]),
            );
            a + (b - a) * (s / STEP - i as f64)
        };
        let s = r.gone[f];
        (at(s), (at(s + 1.3) - at(s - 1.3)).normalize())
    }

    #[test]
    fn they_never_touch_and_none_drives_through_red() {
        for (left, seed) in [(false, 1), (false, 2), (true, 3)] {
            let s = streets(left);
            let lengths: Vec<f64> = (0..70)
                .map(|i| if i % 12 == 5 { 11.0 } else { 4.5 })
                .collect();
            let rides = drive(&s, &lengths, 900, 30.0, seed);
            assert_eq!(rides.len(), 70);
            let mut far = 0.0;
            for f in (0..900).step_by(6) {
                let all: Vec<_> = rides.iter().map(|r| stands(r, f)).collect();
                for i in 0..all.len() {
                    for j in 0..i {
                        // Boxes 1.9 m wide, by the four directions that could part them.
                        let half = |k: usize| DVec2::new(lengths[k] / 2.0, 0.95);
                        let d = all[i].0 - all[j].0;
                        let apart = [all[i].1, all[i].1.perp(), all[j].1, all[j].1.perp()];
                        let free = apart.iter().any(|n| {
                            let reach = |k: usize| {
                                let (h, w) = (half(k), all[k].1);
                                h.x * w.dot(*n).abs() + h.y * w.perp().dot(*n).abs()
                            };
                            d.dot(*n).abs() > reach(i) + reach(j)
                        });
                        assert!(
                            free,
                            "cars {i} and {j} touch at frame {f} (seed {seed}) at {}",
                            all[i].0
                        );
                    }
                }
            }
            for r in &rides {
                far += r.gone[900] - r.gone[0];
                for f in 0..900 {
                    let (a, b) = (stands(r, f), stands(r, f + 1));
                    assert!(a.0.distance(b.0) < 0.5, "jumps at {f}");
                    // Whose nose passes the line does not see red.
                    let nose = |x: (DVec2, DVec2)| x.0 + x.1 * lengths[r.car] / 2.0;
                    let axis = usize::from(a.1.y.abs() > a.1.x.abs());
                    let (p, q) = (nose(a), nose(b));
                    let (u, v) = if axis == 0 { (p.x, q.x) } else { (p.y, q.y) };
                    let lines = if axis == 0 { &s.xs } else { &s.zs };
                    let sign = if axis == 0 {
                        a.1.x.signum()
                    } else {
                        a.1.y.signum()
                    };
                    let straight = a.1.x.abs().max(a.1.y.abs()) > 0.9999;
                    let i = lines.iter().position(|l| {
                        let line = l - sign * (STOP - 0.2);
                        (u - line) * sign < 0.0 && (v - line) * sign >= 0.0
                    });
                    if let (Some(i), true) = (i, straight) {
                        let other = if axis == 0 { &s.zs } else { &s.xs };
                        let w = if axis == 0 { a.0.y } else { a.0.x };
                        let j = (0..4)
                            .min_by(|x, y| (other[*x] - w).abs().total_cmp(&(other[*y] - w).abs()));
                        let j = j.unwrap();
                        let n = if axis == 0 {
                            arms(&s, i, j)
                        } else {
                            arms(&s, j, i)
                        };
                        let red = lights(f as f64 / 30.0)[axis] == Light::Red;
                        assert!(n < 3 || !red, "car {} drives through red at {f}", r.car);
                    }
                }
            }
            // Traffic flows: 30 s, waiting included.
            assert!(far / 70.0 > 65.0, "on average only {:.0} m", far / 70.0);
        }
    }

    #[test]
    fn streets_do_not_jam() {
        let rides = drive(&streets(false), &[4.6; 100], 5400, 30.0, 9);
        // In every one of three minutes everyone gets on.
        for m in 0..3 {
            let on = |r: &Ride| r.gone[(m + 1) * 1800] - r.gone[m * 1800];
            let least = rides.iter().map(on).fold(f64::MAX, f64::min);
            let all: f64 = rides.iter().map(on).sum();
            assert!(least > 25.0 && all / 100.0 > 120.0, "{m}: {least} {all}");
        }
    }

    #[test]
    fn lights_change_when_said() {
        let mut last = lights(0.0);
        let mut seen = Vec::new();
        for f in 1..3000 {
            let now = lights(f64::from(f) / 100.0);
            assert!(now[0] == Light::Red || now[1] == Light::Red);
            if now != last {
                seen.push(f64::from(f) / 100.0);
            }
            last = now;
        }
        let told = changes(29.99);
        assert_eq!(seen.len(), told.len(), "{seen:?} {told:?}");
        assert!(seen.iter().zip(&told).all(|(a, b)| (a - b).abs() < 0.02));
    }
}

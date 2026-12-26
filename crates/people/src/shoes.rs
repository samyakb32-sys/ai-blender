//! Shoes: an upper drawn from the edge of a sole up to the ankle, with cap, tongue and laces;
//! sandals of straps.

use crate::hair::ridge;
use crate::sheet::{mix, Sheet, Weights};
use crate::wear::Shoes;
use crate::{paint, step, Body, Look};
use engine3d_geometry::bvh::{Bvh, Tri};
use glam::{DVec2, DVec3};

/// Points around a shoe, from the middle of the heel over the outside to the toe and back.
const ROUND: usize = 96;
/// Rows from the sole up to the rim.
const ROWS: usize = 34;

/// The edge of a sole: ahead as a share of the length, aside in half widths of the ball.
const EDGE: [[f64; 2]; 16] = [
    [0.0, 0.0],
    [0.025, 0.36],
    [0.13, 0.64],
    [0.38, 0.72],
    [0.60, 0.95],
    [0.72, 1.0],
    [0.86, 0.84],
    [0.965, 0.42],
    [1.0, -0.06],
    [0.985, -0.50],
    [0.90, -0.86],
    [0.75, -0.97],
    [0.60, -0.88],
    [0.40, -0.60],
    [0.13, -0.62],
    [0.025, -0.36],
];

/// How much lower the rim of a low shoe is at the sides.
const DIP: f64 = 0.013;

struct Style {
    /// How high the edge of the sole stands at the toe and at the heel.
    sole: [f64; 2],
    /// How far the sole stands out.
    out: f64,
    /// Hollow under the arch, behind a heel.
    arch: f64,
    /// How far the front turns up.
    spring: f64,
    /// Room above the toes.
    toes: f64,
    /// How much longer and narrower than the foot the front is.
    point: f64,
    /// The rim above the ankle joint, and how thick it is.
    rim: f64,
    thick: f64,
    /// The tongue above the rim.
    tongue: f64,
    rows: usize,
}

fn style(kind: Shoes) -> Style {
    match kind {
        Shoes::Boots => Style {
            sole: [0.030, 0.036],
            out: 0.0045,
            arch: 0.013,
            spring: 0.010,
            toes: 0.043,
            point: 0.0,
            rim: 0.105,
            thick: 0.0035,
            tongue: 0.010,
            rows: 8,
        },
        Shoes::Formal => Style {
            sole: [0.015, 0.027],
            out: 0.0030,
            arch: 0.017,
            spring: 0.010,
            toes: 0.031,
            point: 1.0,
            rim: 0.004,
            thick: 0.0022,
            tongue: 0.008,
            rows: 4,
        },
        _ => Style {
            sole: [0.027, 0.036],
            out: 0.0040,
            arch: 0.0,
            spring: 0.013,
            toes: 0.036,
            point: 0.0,
            rim: 0.012,
            thick: 0.0050,
            tongue: 0.014,
            rows: 6,
        },
    }
}

/// A foot as a shoemaker measures it. Places are given ahead, up, and aside (outwards).
struct Foot {
    at: DVec3,
    ahead: DVec3,
    aside: DVec3,
    side: f64,
    heel: f64,
    long: f64,
    /// Middle and half width at the heel and at the ball.
    back: DVec2,
    ball: DVec2,
    /// How far up the joint of the ankle is, and where the toes bend.
    ankle: f64,
    bend: f64,
    /// The leg: the edges of the suit there.
    leg: Vec<[DVec3; 2]>,
    bones: [u8; 3],
    /// Everything finer goes with the length.
    scale: f64,
}

fn curve(p: [f64; 4], t: f64) -> f64 {
    let a = -0.5 * p[0] + 1.5 * p[1] - 1.5 * p[2] + 0.5 * p[3];
    let b = p[0] - 2.5 * p[1] + 2.0 * p[2] - 0.5 * p[3];
    ((a * t + b) * t + 0.5 * (p[2] - p[0])) * t + p[1]
}

impl Foot {
    fn new(b: &Body, side: &str) -> Self {
        let sign = if side == "l" { 1.0 } else { -1.0 };
        let (joint, toe) = (b.at(&format!("foot_{side}")), b.at(&format!("toe_{side}")));
        let ahead = DVec3::new(toe.x - joint.x, 0.0, toe.z - joint.z).normalize_or(DVec3::Z);
        let aside = DVec3::Y.cross(ahead) * sign;
        let at = DVec3::new(joint.x, 0.0, joint.z);
        let (suit, _) = b.sheet("suit", |_| true);
        let limbs = b.limbs();
        let local = |i: &u32| {
            let d = suit.points[*i as usize] - at;
            DVec3::new(d.dot(ahead), d.y, d.dot(aside))
        };
        let mine = |i: &u32| {
            let i = *i as usize;
            suit.points[i].x * sign > 0.0 && limbs(&suit.weights[i]).1 > 0.5
        };
        let faces = suit.faces.iter().filter(|f| f.iter().all(mine));
        let edges = faces.flat_map(|f| (0..f.len()).map(|k| [f[k], f[(k + 1) % f.len()]]));
        let leg: Vec<[DVec3; 2]> = edges.map(|e| [local(&e[0]), local(&e[1])]).collect();
        let low: Vec<DVec3> = leg.iter().map(|e| e[0]).filter(|p| p.y < joint.y).collect();
        let ends = |of: &[f64]| {
            let lo = of.iter().copied().fold(f64::MAX, f64::min);
            (lo, of.iter().copied().fold(f64::MIN, f64::max))
        };
        let (heel, tip) = ends(&low.iter().map(|p| p.x).collect::<Vec<_>>());
        let long = tip - heel;
        let across = |from: f64, to: f64| {
            let on = |p: &&DVec3| (from..to).contains(&((p.x - heel) / long));
            let (lo, hi) = ends(&low.iter().filter(on).map(|p| p.z).collect::<Vec<_>>());
            DVec2::new((lo + hi) / 2.0, (hi - lo) / 2.0)
        };
        let bone = |n: &str| {
            let n = format!("{n}_{side}");
            b.data.bones.iter().position(|b| *b == n).unwrap_or(0) as u8
        };
        Foot {
            at,
            ahead,
            aside,
            side: sign,
            heel,
            long,
            back: across(0.05, 0.25),
            ball: across(0.62, 0.80),
            ankle: joint.y,
            bend: (toe - joint).dot(ahead),
            leg,
            bones: [bone("knee"), bone("foot"), bone("toe")],
            scale: long / 0.27,
        }
    }

    fn world(&self, p: DVec3) -> DVec3 {
        self.at + self.ahead * p.x + DVec3::Y * p.y + self.aside * p.z
    }

    fn local(&self, p: DVec3) -> DVec3 {
        let d = p - self.at;
        DVec3::new(d.dot(self.ahead), p.y, d.dot(self.aside))
    }

    /// The share of the length a place is at.
    fn t(&self, ahead: f64) -> f64 {
        (ahead - self.heel) / self.long
    }

    /// The middle line.
    fn middle(&self, ahead: f64) -> f64 {
        self.back.x + (self.ball.x - self.back.x) * ((self.t(ahead) - 0.15) / 0.56)
    }

    fn weights(&self, p: DVec3) -> Weights {
        let k = self.scale;
        let up = step(self.ankle - 0.01 * k, self.ankle + 0.05 * k, p.y);
        let toe = step(self.bend - 0.022 * k, self.bend + 0.022 * k, p.x) * (1.0 - up);
        let [leg, foot, toes] = self.bones;
        let one = |b: u8, share: f64| (vec![(b, 1.0)], share);
        let of = [one(leg, up), one(foot, 1.0 - up - toe), one(toes, toe)];
        let of: Vec<(&Weights, f64)> = of
            .iter()
            .filter(|o| o.1 > 0.0)
            .map(|o| (&o.0, o.1))
            .collect();
        mix(&of)
    }

    /// The edge of the sole with `more` room around the foot.
    fn edge(&self, s: &Style, more: f64) -> Vec<DVec2> {
        let n = EDGE.len();
        let wide = self.ball.y + more;
        let place = |i: usize| {
            let x = i as f64 / ROUND as f64 * n as f64;
            let (k, u) = (x.floor() as usize, x.fract());
            let of = |c: usize| curve([n - 1, 0, 1, 2].map(|d| EDGE[(k + d) % n][c]), u);
            let (t, a) = (of(0), of(1));
            let front = step(0.62, 1.0, t) * s.point;
            let ahead =
                self.heel - more + t * (self.long + 2.0 * more) + front * 0.012 * self.scale;
            // The heel is as wide as the heel.
            let heel = (self.back.y + more) / (0.64 * wide);
            let by = heel + (1.0 - heel) * step(0.15, 0.6, t);
            DVec2::new(
                ahead,
                self.middle(ahead) + a * wide * by * (1.0 - 0.22 * front),
            )
        };
        (0..ROUND).map(place).collect()
    }

    /// The leg at some height: its middle, and how far it reaches each way round, from the heel
    /// over the outside.
    fn section(&self, y: f64) -> Section {
        let on = self.leg.iter().filter(|e| (e[0].y > y) != (e[1].y > y));
        let on = on.map(|[a, b]| {
            let p = a.lerp(*b, (y - a.y) / (b.y - a.y));
            DVec2::new(p.x, p.z)
        });
        let on: Vec<DVec2> = on.collect();
        let (lo, hi) = on.iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| {
            (lo.min(*p), hi.max(*p))
        });
        let mid = (lo + hi) / 2.0;
        let far = |i: usize| {
            let d = way(i as f64 / 48.0 * std::f64::consts::TAU);
            let of = on.iter().map(|p| *p - mid);
            // Not what lies further round: that is seen from there.
            let of = of.filter(|q| q.dot(d) > 0.82 * q.length());
            of.map(|q| q.length()).fold(0.0, f64::max)
        };
        let far: Vec<f64> = (0..48).map(far).collect();
        let soft = |i: usize| (0..5).map(|d| far[(i + 46 + d) % 48]).sum::<f64>() / 5.0;
        Section {
            mid,
            far: (0..48).map(soft).collect(),
        }
    }
}

struct Section {
    mid: DVec2,
    far: Vec<f64>,
}

impl Section {
    fn at(&self, angle: f64, room: f64) -> DVec2 {
        let x = angle.rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU * 48.0;
        let (k, u) = (x.floor() as usize, x.fract());
        let far = self.far[k % 48] * (1.0 - u) + self.far[(k + 1) % 48] * u;
        self.mid + way(angle) * (far + room)
    }

    /// The front of the leg.
    fn front(&self) -> f64 {
        self.at(std::f64::consts::PI, 0.0).x
    }
}

/// Backwards at 0, then over the outside.
fn way(angle: f64) -> DVec2 {
    DVec2::new(-angle.cos(), angle.sin())
}

/// A smooth curve that starts and ends at the ends of the row of points.
fn spline(of: &[DVec3], t: f64) -> DVec3 {
    let n = of.len() as isize;
    let at = |i: isize| {
        let (first, last) = (of[0], of[of.len() - 1]);
        if i < 0 {
            first * 2.0 - of[1]
        } else if i >= n {
            last * 2.0 - of[of.len() - 2]
        } else {
            of[i as usize]
        }
    };
    let x = t * (n - 1) as f64;
    let k = (x.floor() as isize).min(n - 2);
    let u = x - k as f64;
    let w = [
        (1.0 - u).powi(3) / 6.0,
        (3.0 * u.powi(3) - 6.0 * u * u + 4.0) / 6.0,
        (-3.0 * u.powi(3) + 3.0 * u * u + 3.0 * u + 1.0) / 6.0,
        u.powi(3) / 6.0,
    ];
    (0..4).map(|d| at(k + d - 1) * w[d as usize]).sum()
}

/// A tube of rings, the same way out on both feet.
fn rings(f: &Foot, rows: &[Vec<DVec3>]) -> Sheet {
    let mut s = Sheet::default();
    let n = rows[0].len() as u32;
    for p in rows.iter().flatten() {
        s.points.push(f.world(*p));
        s.weights.push(f.weights(*p));
    }
    for r in 0..rows.len() as u32 - 1 {
        for i in 0..n {
            let (a, b) = (r * n + i, r * n + (i + 1) % n);
            face(&mut s, f, vec![a, b, b + n, a + n]);
        }
    }
    s
}

fn face(s: &mut Sheet, f: &Foot, mut of: Vec<u32>) {
    if f.side > 0.0 {
        of.reverse();
    }
    s.uvs.push(vec![[0.0; 2]; of.len()]);
    s.paint.push([1.0; 3]);
    s.faces.push(of);
}

/// How high the edge of the sole is, and how much it turns up there.
fn deck(f: &Foot, s: &Style, ahead: f64) -> (f64, f64) {
    let (t, k) = (f.t(ahead), f.scale);
    let front = step(0.70, 1.06, t);
    let high = s.sole[1] + (s.sole[0] - s.sole[1]) * step(0.2, 0.7, t);
    (high * k, s.spring * k * front)
}

fn sole(f: &Foot, s: &Style, edge: &[DVec2], colors: [[f32; 3]; 2]) -> Sheet {
    let k = f.scale;
    let n = edge.len();
    let out: Vec<DVec2> = (0..n)
        .map(|i| {
            let d = edge[(i + 1) % n] - edge[(i + n - 1) % n];
            DVec2::new(-d.y, d.x).normalize_or_zero()
        })
        .collect();
    // Share of the height, and metres out.
    let ring = |up: f64, by: f64| -> Vec<DVec3> {
        let of = edge.iter().zip(&out).map(|(e, o)| {
            let (high, spring) = deck(f, s, e.x);
            let t = f.t(e.x);
            // A heel, and a hollow in front of it.
            let hollow = s.arch * k * step(0.27, 0.29, t) * step(0.66, 0.42, t);
            let p = *e + *o * by * k;
            let foot = (hollow * (1.0 - up)).min(high * 0.8);
            DVec3::new(p.x, up * high + spring + foot, p.y)
        });
        of.collect()
    };
    let b = s.out;
    let rows = [
        ring(0.0, b - 0.0045),
        ring(0.0, b - 0.0035),
        ring(0.08, b - 0.0008),
        ring(0.30, b),
        ring(0.62, b),
        ring(0.88, b - 0.0004),
        ring(0.97, b - 0.0014),
        ring(1.0, b - 0.0030),
        ring(0.96, b - 0.0085),
    ];
    let mut s = rings(f, &rows);
    // Underneath, from side to side.
    for i in 0..n / 2 {
        let (a, b) = (i as u32, i as u32 + 1);
        let (c, d) = ((n as u32 - b) % n as u32, (n as u32 - a) % n as u32);
        let mut of = vec![b, a, d, c];
        of.dedup();
        if of.first() == of.last() {
            of.pop();
        }
        if of.len() > 2 {
            face(&mut s, f, of);
        }
    }
    s.paint.fill(colors[0]);
    // A line round the edge.
    let line = ROUND * 4..ROUND * 5;
    s.paint[line].fill(colors[1]);
    s
}

struct Colors {
    upper: [f32; 3],
    trim: [f32; 3],
    tongue: [f32; 3],
    cap: [f32; 3],
    seam: [f32; 3],
    lace: [f32; 3],
    sole: [[f32; 3]; 2],
}

fn colors(kind: Shoes, look: &Look) -> Colors {
    let c = look.shoe_color;
    let light = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let by = |f: f64| paint(c.map(|v| v * f));
    let white = [0.78, 0.77, 0.73];
    match kind {
        Shoes::Boots => Colors {
            upper: by(1.0),
            trim: by(0.62),
            tongue: by(0.75),
            cap: by(0.92),
            seam: by(0.35),
            lace: [0.05, 0.035, 0.02],
            sole: [[0.035, 0.03, 0.026], [0.09, 0.07, 0.05]],
        },
        Shoes::Formal => Colors {
            upper: by(1.0),
            trim: by(0.9),
            tongue: by(0.8),
            cap: by(1.0),
            seam: by(0.35),
            lace: by(0.3),
            sole: [[0.02, 0.017, 0.015], [0.03, 0.025, 0.02]],
        },
        // Light shoes have grey trim, others a lighter one of their colour.
        _ if light > 0.45 => Colors {
            upper: by(1.0),
            trim: [0.20, 0.23, 0.29],
            tongue: by(0.72),
            cap: by(0.93),
            seam: by(0.45),
            lace: [0.82, 0.81, 0.78],
            sole: [white, [0.35, 0.37, 0.41]],
        },
        _ => Colors {
            upper: by(1.0),
            trim: paint(c.map(|v| v * 0.45)),
            tongue: by(0.6),
            cap: white,
            seam: paint(c.map(|v| v * 0.4 + 0.12)),
            lace: [0.82, 0.81, 0.78],
            sole: [white, by(1.0)],
        },
    }
}

/// Where the parts of an upper meet, in metres from each line; `p` as in [`Foot`].
struct Parts<'a> {
    f: &'a Foot,
    /// Where the opening for the laces ends, and the front of the leg.
    throat: f64,
    rim: f64,
}

impl Parts<'_> {
    fn beside(&self, p: DVec3) -> f64 {
        (p.z - self.f.middle(p.x)).abs()
    }
    /// Below 0 where the tongue shows.
    fn slot(&self, p: DVec3) -> f64 {
        let k = self.f.scale;
        let wide = 0.0085 * k + 0.05 * (self.throat - p.x).max(0.0);
        let ahead = p.x - self.throat;
        if p.x < self.f.bend - 0.115 * k {
            return 1.0;
        }
        (self.beside(p) - wide.min(0.013 * k)).max(ahead)
    }
    /// Below 0 on the band with the holes for the laces.
    fn stay(&self, p: DVec3) -> f64 {
        self.slot(p) - 0.0155 * self.f.scale
    }
    /// Below 0 on the cap over the toes.
    fn cap(&self, p: DVec3) -> f64 {
        let k = self.f.scale;
        let round = 6.0 * self.beside(p).powi(2) / k;
        self.f.heel + self.f.long - 0.050 * k - round - p.x
    }
    /// Below 0 on the piece round the heel.
    fn counter(&self, p: DVec3) -> f64 {
        let k = self.f.scale;
        p.x - self.f.heel - 0.050 * k + 0.55 * (p.y - 0.04 * k)
    }
}

fn upper(f: &Foot, s: &Style, kind: Shoes, edge: &[DVec2]) -> (Sheet, f64) {
    let k = f.scale;
    let rim = f.ankle + s.rim * k;
    let top_of = f.section(rim);
    let mid = top_of.mid;
    let room = 0.0045 * k;
    let ankle = f.ankle + 0.022 * k;
    let low_of = f.section(ankle);
    let tall = s.rim > 0.05;
    let front = top_of.front();
    let mut lines = Vec::with_capacity(ROUND);
    for (i, e) in edge.iter().enumerate() {
        let t = f.t(e.x);
        let (high, spring) = deck(f, s, e.x);
        let ground = high + spring;
        // The way round the leg: partly as seen from it, partly evenly.
        let even = i as f64 / ROUND as f64 * std::f64::consts::TAU;
        let seen = (e.y - mid.y).atan2(mid.x - e.x);
        let seen = seen.rem_euclid(std::f64::consts::TAU);
        let mut turn = seen - even;
        if turn > std::f64::consts::PI {
            turn -= std::f64::consts::TAU;
        } else if turn < -std::f64::consts::PI {
            turn += std::f64::consts::TAU;
        }
        let a = even + 0.55 * turn;
        let round = |of: &Section, y: f64| {
            let p = of.at(a, room);
            DVec3::new(p.x, y, p.y)
        };
        // Lower under the bones at the sides, higher behind; the tongue stands above the rim.
        let behind = a.cos().max(0.0).powi(3);
        let ahead = (-a.cos()).max(0.0);
        let dip = if tall { 0.0 } else { DIP * k };
        let top = rim - dip * (1.0 - behind - ahead.powi(4)).clamp(0.0, 1.0)
            + s.tongue * k * step(0.88, 0.975, ahead);
        let c = round(&top_of, top);
        let e3 = DVec3::new(e.x, ground - 0.004 * k, e.y);
        let way = DVec3::new(c.x - e.x, 0.0, c.z - e.y);
        let far = way.length();
        let way = way / far.max(1e-9);
        let out = way * -1.0;
        let fore = step(0.30, 0.78, t);
        let side = 0.55 * (top - ground).min(0.075 * k);
        let toes = s.toes * k * (1.0 - 0.10 * s.point);
        let up = side + (toes - side) * fore;
        let puff = (0.0035 - 0.001 * s.point) * k * (1.0 + behind);
        let e1 = e3 + out * puff + DVec3::Y * (0.5 * up + 0.004 * k);
        let inward = (0.34 * far).min(0.024 * k);
        let e2 = e3 + way * inward + DVec3::Y * (up + 0.004 * k);
        let mut line = vec![e3 - DVec3::Y * 0.004 * k, e3 + DVec3::Y * 0.004 * k, e1, e2];
        let end = if tall { round(&low_of, ankle) } else { c };
        // Over the instep, which is a little round.
        let to = end - DVec3::Y * if tall { 0.012 * k } else { 0.020 * k };
        for u in [0.36, 0.72] {
            let lift = 0.007 * k * fore * (std::f64::consts::PI * u).sin();
            line.push(e2.lerp(to, u) + DVec3::Y * lift);
        }
        if tall {
            line.push(end + DVec3::Y * 0.012 * k);
            for u in [0.35, 0.68] {
                let y = ankle + (top - ankle) * u;
                line.push(round(&f.section(y), y));
            }
        } else {
            // Padded below the rim.
            let pad = (s.thick - 0.002).max(0.0) * k * (1.0 - step(0.9, 0.97, ahead));
            line.push(end - DVec3::Y * 0.010 * k + DVec3::new(-a.cos(), 0.0, a.sin()) * pad);
        }
        line.push(c);
        lines.push(line);
    }
    let rows: Vec<Vec<DVec3>> = (0..=ROWS)
        .map(|r| {
            let t = r as f64 / ROWS as f64;
            lines.iter().map(|l| spline(l, t)).collect()
        })
        .collect();
    // Over the rim and down inside.
    let mut rows = rows;
    let outer = rows.len() * ROUND;
    for (inward, down) in [(0.45, -0.0006), (1.0, 0.0006), (1.0, 0.018)] {
        let of = rows[ROWS].iter().map(|p| {
            let way = DVec3::new(mid.x - p.x, 0.0, mid.y - p.z).normalize_or_zero();
            *p + (way * inward * s.thick * 0.6 - DVec3::Y * down) * k
        });
        rows.push(of.collect());
    }
    let mut sheet = rings(f, &rows);
    let throat = front + (f.bend - front) * if kind == Shoes::Formal { 0.62 } else { 0.86 };
    // Each piece of leather lies on or under the next.
    let parts = Parts { f, throat, rim };
    let normals = sheet.normals();
    for (p, n) in sheet.points.iter_mut().zip(&normals).take(outer) {
        let q = f.local(*p);
        let edge = |d: f64| step(0.0012 * k, -0.0012 * k, d);
        let mut by = -0.0026 * edge(parts.slot(q));
        if parts.slot(q) > 0.0 {
            by += 0.0011 * edge(parts.stay(q));
        }
        by += 0.0011 * edge(parts.cap(q)) + 0.0010 * edge(parts.counter(q));
        *p += *n * by * k;
    }
    (sheet, throat)
}

/// Rays down onto a sheet.
fn ground(s: &Sheet) -> Bvh {
    let mut tris = Vec::new();
    for f in &s.faces {
        let p = |k: usize| s.points[f[k] as usize].as_vec3();
        tris.extend((1..f.len() - 1).map(|k| Tri {
            v0: p(0),
            e1: p(k) - p(0),
            e2: p(k + 1) - p(0),
        }));
    }
    Bvh::new(&tris)
}

/// Laces from side to side and across each other, and a bow.
fn laces(s: &mut Sheet, f: &Foot, parts: &Parts, st: &Style, color: [f32; 3]) {
    let k = f.scale;
    let bvh = ground(s);
    let front = f.section(parts.rim).front();
    // Places along the opening: on the instep seen from above, on a leg from the front.
    let lay = |ahead: f64, y: f64, aside: f64, over: f64| -> Option<DVec3> {
        let from = f.world(DVec3::new(ahead, y, f.middle(ahead) + aside));
        let slope = (DVec3::Y * 0.8 + f.ahead * 0.6).normalize();
        let start = from + slope * 0.08 * k;
        let hit = bvh.trace(start.as_vec3(), (-slope).as_vec3(), 0.2, false, |_| true)?;
        Some(start - slope * (f64::from(hit.t) - over * k))
    };
    let (low, top) = (parts.throat - 0.006 * k, front + 0.004 * k);
    let n = st.rows;
    let high = |u: f64| {
        let (a, b) = (0.055 * k, parts.rim - 0.006 * k);
        (low + (top - low) * (u * 1.25).min(1.0), a + (b - a) * u)
    };
    let half = 0.0135 * k;
    let mut lace = |path: &[DVec3], wide: f64| {
        if path.len() < 3 {
            return;
        }
        let half = vec![wide * k; path.len()];
        let up = (DVec3::Y * 0.8 + f.ahead * 0.6).normalize();
        ridge(
            s,
            path,
            (&half, 0.7),
            [0.0; 2],
            |_| up,
            color,
            |p, _| f.weights(f.local(p)),
        );
    };
    for r in 0..n {
        let u = r as f64 / (n - 1).max(1) as f64;
        let next = (r + 1) as f64 / (n - 1).max(1) as f64;
        let line = |from: f64, to: f64, u0: f64, u1: f64, over: f64| -> Vec<DVec3> {
            let of = (0..=10).filter_map(|i| {
                let t = f64::from(i) / 10.0;
                let (x, y) = high(u0 + (u1 - u0) * t);
                let aside = from + (to - from) * t;
                // Tight across the opening, and into the holes at its ends.
                let end = (1.0 - (2.0 * t - 1.0).abs()).min(0.18) / 0.18;
                lay(x, y, aside, 0.0004 + over * end)
            });
            of.collect()
        };
        lace(&line(-half, half, u, u, 0.0012), 0.0019);
        if r + 1 < n {
            lace(&line(-half, half, u, next, 0.0020), 0.0019);
            lace(&line(half, -half, u, next, 0.0032), 0.0019);
        }
    }
    // The bow lies over the topmost hole.
    let (x, y) = high(1.0 - 0.35 / n as f64);
    for side in [-1.0, 1.0] {
        let mut ring = Vec::new();
        for i in 0..=16 {
            let a = f64::from(i) / 16.0 * std::f64::consts::TAU;
            let out = 0.5 - 0.5 * a.cos();
            let (aside, down) = (0.034 * out, 0.010 * a.sin() * out + 0.014 * out);
            let over = 0.0045 + 0.004 * out * (1.0 - out) * 4.0;
            ring.extend(lay(
                x + down * k,
                y - 0.5 * down * k,
                side * aside * k,
                over,
            ));
        }
        lace(&ring, 0.0017);
        let of = (0..=8).filter_map(|i| {
            let t = f64::from(i) / 8.0;
            let ahead = x + 0.034 * t * k;
            lay(
                ahead,
                y - 0.017 * t * k,
                side * (0.004 + 0.022 * t) * k,
                0.0042 - 0.0025 * t,
            )
        });
        let end: Vec<DVec3> = of.collect();
        lace(&end, 0.0017);
    }
    let of = (0..=4).filter_map(|i| lay(x, y, (f64::from(i) - 2.0) * 0.0022 * k, 0.0062));
    let knot: Vec<DVec3> = of.collect();
    lace(&knot, 0.0036);
}

/// A closed shoe.
fn shoe(f: &Foot, kind: Shoes, look: &Look) -> Sheet {
    let st = style(kind);
    let c = colors(kind, look);
    let edge = f.edge(&st, 0.003 * f.scale);
    let (mut s, throat) = upper(f, &st, kind, &edge);
    let k = f.scale;
    let parts = Parts {
        f,
        throat,
        rim: f.ankle + st.rim * k,
    };
    s.paint.fill(c.upper);
    let at = |p: DVec3| f.local(p);
    let seam = |d: f64| (d - 0.0017 * k).abs() - 0.0005 * k;
    s.dye(|_| c.cap, |p, _| parts.cap(at(p)));
    s.dye(|_| c.trim, |p, _| parts.counter(at(p)));
    s.dye(
        |old| if kind == Shoes::Sneakers { c.trim } else { old },
        |p, _| parts.stay(at(p)),
    );
    s.dye(|_| c.tongue, |p, _| parts.slot(at(p)));
    for d in [Parts::cap, Parts::counter, Parts::stay] {
        s.dye(
            |_| c.seam,
            |p, _| seam(d(&parts, at(p))).max(-parts.slot(at(p))),
        );
    }
    laces(&mut s, f, &parts, &st, c.lace);
    s.join(sole(f, &st, &edge, c.sole));
    s
}

/// A sole with straps over the bare foot.
fn sandal(b: &Body, f: &Foot, look: &Look) -> Sheet {
    let k = f.scale;
    let st = Style {
        sole: [0.017, 0.021],
        out: 0.003,
        arch: 0.0,
        spring: 0.004,
        ..style(Shoes::Sneakers)
    };
    let edge = f.edge(&st, 0.004 * k);
    let leather = paint(look.shoe_color);
    let edge_of = paint(look.shoe_color.map(|v| v * 0.45));
    let mut s = sole(f, &st, &edge, [edge_of, edge_of]);
    // The bed the foot lies on.
    let first = s.points.len() as u32;
    let n = edge.len() as u32;
    for e in &edge {
        let (high, spring) = deck(f, &st, e.x);
        let p = DVec3::new(e.x, high + spring - 0.0006 * k, e.y);
        s.points.push(f.world(p));
        s.weights.push(f.weights(p));
    }
    for i in 0..n / 2 {
        let mut of = vec![first + i, first + i + 1];
        of.extend([(n - i - 1) % n, (n - i) % n].map(|j| first + j));
        of.dedup();
        if of.first() == of.last() {
            of.pop();
        }
        if of.len() > 2 {
            face(&mut s, f, of);
            if let Some(c) = s.paint.last_mut() {
                *c = paint(look.shoe_color.map(|v| (v * 1.5 + 0.03).min(0.8)));
            }
        }
    }
    let limbs = b.limbs();
    let strap = |mid: &dyn Fn(DVec3) -> f64, half: f64| {
        let (mut t, _) = b.sheet("suit", |_| true);
        t.cut(|p, w| (limbs(w).1 - 0.5).min(p.x * f.side));
        t.cut(|p, _| f.ankle + 0.07 * k - p.y);
        t.split();
        t.smooth(2);
        t.split();
        t.cut(|p, _| {
            let q = f.local(p);
            (half * k - mid(q).abs()).min(q.y - 0.012 * k)
        });
        t.ease(2, |_, _| 0.0030 * k);
        t.paint.fill(leather);
        t.dye(
            |_| edge_of,
            |p, _| {
                let d = (mid(f.local(p)).abs() - (half - 0.0024) * k).abs();
                d - 0.0005 * k
            },
        );
        t.hem(0.0016 * k, 0.004 * k);
        t
    };
    let toes = |q: DVec3| q.x - f.bend + 0.012 * k + 0.12 * (q.z - f.middle(q.x));
    let ankle = |q: DVec3| q.y - f.ankle - 0.018 * k - 0.10 * q.x;
    let instep = |q: DVec3| q.x - f.bend * 0.52 - 0.35 * (q.y - f.ankle * 0.7);
    let behind = |q: DVec3| {
        let low = q.y - f.ankle - 0.018 * k;
        let mut far = q.z - f.back.x;
        if q.x > 0.0 || low > 0.0 {
            far = k;
        }
        far
    };
    s.join(strap(&behind, 0.007));
    s.join(strap(&toes, 0.015));
    s.join(strap(&instep, 0.010));
    s.join(strap(&ankle, 0.009));
    s
}

/// Below which height no skin shows.
pub(crate) fn hides(b: &Body, kind: Shoes) -> Option<f64> {
    if matches!(kind, Shoes::Barefoot | Shoes::Sandals) {
        return None;
    }
    let (f, rim) = (Foot::new(b, "l"), style(kind).rim);
    let dip = if rim > 0.05 { 0.0 } else { DIP };
    Some(f.ankle + (rim - dip - 0.018) * f.scale)
}

pub(crate) fn shoes(b: &Body, look: &Look) -> Option<Sheet> {
    let mut out = Sheet::default();
    for side in ["l", "r"] {
        let f = Foot::new(b, side);
        out.join(match look.shoes {
            Shoes::Barefoot => return None,
            Shoes::Sandals => sandal(b, &f, look),
            kind => shoe(&f, kind, look),
        });
    }
    Some(out)
}

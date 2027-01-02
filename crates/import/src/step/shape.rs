//! Curves and surfaces as STEP describes them, with the numbers that lie on them found back
//! from points.

use glam::{DVec2, DVec3, DVec4, Vec4Swizzles};
use std::f64::consts::{PI, TAU};

#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub o: DVec3,
    pub x: DVec3,
    pub y: DVec3,
    pub z: DVec3,
}

impl Frame {
    /// The frame at a point with this way up and, about, this way to the right.
    pub fn new(o: DVec3, z: Option<DVec3>, x: Option<DVec3>) -> Frame {
        let z = (z.unwrap_or(DVec3::Z).try_normalize()).unwrap_or(DVec3::Z);
        let flat = |x: DVec3| (x - z * x.dot(z)).try_normalize();
        let x = (x.and_then(flat))
            .or_else(|| flat(DVec3::X))
            .or_else(|| flat(DVec3::Y))
            .unwrap_or(DVec3::X);
        let y = z.cross(x);
        Frame { o, x, y, z }
    }

    pub fn local(&self, p: DVec3) -> DVec3 {
        let d = p - self.o;
        DVec3::new(d.dot(self.x), d.dot(self.y), d.dot(self.z))
    }

    pub fn out(&self, a: f64, b: f64, c: f64) -> DVec3 {
        self.o + self.x * a + self.y * b + self.z * c
    }
}

/// The highest degree read.
pub const DEGREE: usize = 25;
type Weights = [f64; DEGREE + 1];

/// The span of knots a number lies in.
fn span(knots: &[f64], degree: usize, t: f64) -> usize {
    let last = knots.len() - degree - 2;
    let k = knots.partition_point(|k| *k <= t);
    k.saturating_sub(1).clamp(degree, last)
}

/// How much each control point of a span counts, and how fast that changes.
fn weights(knots: &[f64], p: usize, s: usize, t: f64) -> (Weights, Weights) {
    let mut n = [0.0; DEGREE + 1];
    let mut before = n;
    n[0] = 1.0;
    for d in 1..=p {
        before = n;
        let mut saved = 0.0;
        for r in 0..d {
            let (hi, lo) = (knots[s + r + 1], knots[s + 1 + r - d]);
            let part = if hi > lo { n[r] / (hi - lo) } else { 0.0 };
            n[r] = saved + (hi - t) * part;
            saved = (t - lo) * part;
        }
        n[d] = saved;
    }
    let mut slope = [0.0; DEGREE + 1];
    for (r, v) in slope.iter_mut().enumerate().take(p + 1) {
        let one = |i: usize, own: f64| {
            let (hi, lo) = (knots[i + p], knots[i]);
            if hi > lo {
                own / (hi - lo)
            } else {
                0.0
            }
        };
        let i = s + r - p;
        let left = if r > 0 { one(i, before[r - 1]) } else { 0.0 };
        let right = if r < p { one(i + 1, before[r]) } else { 0.0 };
        *v = p as f64 * (left - right);
    }
    (n, slope)
}

/// A point with its weight and one way it changes, without the weight.
fn plain(a: DVec4, d: DVec4) -> (DVec3, DVec3) {
    let w = if a.w.abs() > 1e-300 { a.w } else { 1.0 };
    let p = a.xyz() / w;
    (p, (d.xyz() - p * d.w) / w)
}

/// Knots in full: each as often as it counts. None where they do not fit the points.
pub fn full_knots(values: &[f64], times: &[f64], degree: usize, points: usize) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for (v, n) in values.iter().zip(times) {
        if !(1.0..=(DEGREE + 1) as f64).contains(n) || out.last().is_some_and(|l| l > v) {
            return None;
        }
        out.extend(std::iter::repeat_n(*v, *n as usize));
    }
    let good = (1..=DEGREE).contains(&degree) && points > degree;
    (good && out.len() == points + degree + 1 && out[degree] < out[points]).then_some(out)
}

#[derive(Debug, Clone)]
pub struct Spline {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<DVec4>,
    closed: bool,
    seeds: Vec<(f64, DVec3)>,
}

/// Numbers spread over the spans of knots.
fn spread(knots: &[f64], degree: usize, each: usize) -> Vec<f64> {
    let (lo, hi) = (degree, knots.len() - degree - 1);
    let mut out = Vec::new();
    for w in knots[lo..=hi].windows(2).filter(|w| w[1] > w[0]) {
        out.extend((0..each).map(|k| w[0] + (w[1] - w[0]) * k as f64 / each as f64));
    }
    out.push(knots[hi]);
    out
}

impl Spline {
    /// `points` are not yet multiplied with their weights.
    pub fn new(degree: usize, knots: Vec<f64>, points: &[DVec3], w: &[f64]) -> Option<Spline> {
        let points: Vec<DVec4> = (points.iter().enumerate())
            .map(|(k, p)| {
                let w = w.get(k).copied().unwrap_or(1.0);
                (*p * w).extend(w)
            })
            .collect();
        if knots.len() != points.len() + degree + 1 {
            return None;
        }
        let mut s = Spline {
            degree,
            knots,
            points,
            closed: false,
            seeds: Vec::new(),
        };
        let all = spread(&s.knots, degree, (degree * 2).min(8));
        s.seeds = all.iter().map(|t| (*t, s.at(*t).0)).collect();
        let long: f64 = s.seeds.windows(2).map(|w| (w[1].1 - w[0].1).length()).sum();
        let (a, b) = (s.seeds[0].1, s.seeds[s.seeds.len() - 1].1);
        s.closed = (a - b).length() < long * 1e-6;
        Some(s)
    }

    fn at(&self, t: f64) -> (DVec3, DVec3) {
        let s = span(&self.knots, self.degree, t);
        let (n, d) = weights(&self.knots, self.degree, s, t);
        let (mut a, mut b) = (DVec4::ZERO, DVec4::ZERO);
        for r in 0..=self.degree {
            let p = self.points[s + r - self.degree];
            a += p * n[r];
            b += p * d[r];
        }
        plain(a, b)
    }
}

#[derive(Debug, Clone)]
pub enum Curve {
    Line { at: DVec3, dir: DVec3 },
    Oval { f: Frame, a: f64, b: f64 },
    Parabola { f: Frame, focal: f64 },
    Hyperbola { f: Frame, a: f64, b: f64 },
    Spline(Spline),
}

/// Angle between the pieces of something round, so that it stands off less than `tol`.
pub fn arc(r: f64, tol: f64) -> f64 {
    let c = 1.0 - tol / r.abs().max(1e-300);
    (2.0 * c.clamp(-1.0, 1.0).acos()).clamp(PI / 36.0, PI / 10.0)
}

impl Curve {
    /// The point, and how fast it moves.
    pub fn at(&self, t: f64) -> (DVec3, DVec3) {
        match self {
            Curve::Line { at, dir } => (*at + *dir * t, *dir),
            Curve::Oval { f, a, b } => {
                let (s, c) = t.sin_cos();
                let d = f.x * (-a * s) + f.y * (b * c);
                (f.out(a * c, b * s, 0.0), d)
            }
            Curve::Parabola { f, focal } => {
                let d = (f.x * t + f.y) * (2.0 * focal);
                (f.out(focal * t * t, 2.0 * focal * t, 0.0), d)
            }
            Curve::Hyperbola { f, a, b } => {
                let (s, c) = (t.sinh(), t.cosh());
                (f.out(a * c, b * s, 0.0), f.x * (a * s) + f.y * (b * c))
            }
            Curve::Spline(s) => {
                let (lo, hi) = (s.seeds[0].0, s.seeds[s.seeds.len() - 1].0);
                if s.closed && !(lo..=hi).contains(&t) {
                    return s.at(lo + (t - lo).rem_euclid(hi - lo));
                }
                s.at(t)
            }
        }
    }

    pub fn period(&self) -> Option<f64> {
        match self {
            Curve::Oval { .. } => Some(TAU),
            Curve::Spline(s) if s.closed => {
                let (a, b) = self.ends()?;
                Some(b - a)
            }
            _ => None,
        }
    }

    /// Where it begins and ends, for those that do.
    pub fn ends(&self) -> Option<(f64, f64)> {
        match self {
            Curve::Spline(s) => Some((s.seeds[0].0, s.seeds[s.seeds.len() - 1].0)),
            _ => None,
        }
    }

    /// Numbers along it with their points, to begin a search from.
    fn seeds(&self) -> Vec<(f64, DVec3)> {
        match self {
            Curve::Spline(s) => s.seeds.clone(),
            Curve::Oval { .. } => (0..32)
                .map(|k| f64::from(k) * TAU / 32.0)
                .map(|t| (t, self.at(t).0))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The number of the nearest point.
    pub fn find(&self, p: DVec3) -> f64 {
        match self {
            Curve::Line { at, dir } => (p - *at).dot(*dir) / dir.length_squared(),
            Curve::Oval { f, a, b } => {
                let q = f.local(p);
                (q.y / b).atan2(q.x / a)
            }
            Curve::Parabola { f, focal } => f.local(p).y / (2.0 * focal),
            Curve::Hyperbola { f, b, .. } => (f.local(p).y / b).asinh(),
            Curve::Spline(s) => {
                let same = |q: DVec3, d: DVec3| (q, d);
                search(self, &s.seeds, p, None, same)
            }
        }
    }

    /// Points from one number to another, close enough together.
    pub fn points(&self, from: f64, to: f64, tol: f64) -> Vec<DVec3> {
        let even = |n: f64| -> Vec<DVec3> {
            let n = n.clamp(1.0, 2000.0).ceil() as usize;
            (0..=n)
                .map(|k| self.at(from + (to - from) * k as f64 / n as f64).0)
                .collect()
        };
        match self {
            Curve::Line { .. } => even(1.0),
            Curve::Oval { a, b, .. } => even((to - from).abs() / arc(a.max(*b), tol) - 1e-6),
            _ => {
                let mut ts: Vec<f64> = match self {
                    Curve::Spline(s) => spread(&s.knots, s.degree, s.degree.clamp(1, 3))
                        .into_iter()
                        .filter(|t| *t > from.min(to) && *t < from.max(to))
                        .collect(),
                    _ => (1..4)
                        .map(|k| from + (to - from) * f64::from(k) / 4.0)
                        .collect(),
                };
                if from > to {
                    ts.reverse();
                }
                ts.insert(0, from);
                ts.push(to);
                let mut out = vec![self.at(from).0];
                for w in ts.windows(2) {
                    self.between(w[0], w[1], tol, 0, &mut out);
                    out.push(self.at(w[1]).0);
                }
                thin(out, tol)
            }
        }
    }

    fn between(&self, a: f64, b: f64, tol: f64, deep: usize, out: &mut Vec<DVec3>) {
        let mid = (a + b) / 2.0;
        let (p, q, m) = (self.at(a).0, self.at(b).0, self.at(mid).0);
        let bend = (m - p).angle_between(q - m);
        let off = (m - (p + q) / 2.0).length();
        if deep > 9 || !bend.is_finite() || bend < PI / 36.0 || off < tol && bend < PI / 10.0 {
            return;
        }
        self.between(a, mid, tol, deep + 1, out);
        out.push(m);
        self.between(mid, b, tol, deep + 1, out);
    }
}

/// Leaves out points between which the line hardly bends.
fn thin(points: Vec<DVec3>, tol: f64) -> Vec<DVec3> {
    let mut out: Vec<DVec3> = Vec::with_capacity(points.len());
    let n = points.len();
    let mut from = 0;
    for k in 0..n {
        let keep = k == 0 || k + 1 == n || {
            let (a, b) = (points[from], points[k + 1]);
            let along = (b - a).normalize_or_zero();
            let off = |p: &DVec3| ((*p - a) - along * (*p - a).dot(along)).length();
            let far = points[from + 1..=k].iter().map(off).fold(0.0, f64::max);
            let bend = (points[k] - a).angle_between(b - points[k]);
            far > tol * 0.5 || bend.is_nan() || bend > PI / 24.0
        };
        if keep {
            out.push(points[k]);
            from = k;
        }
    }
    out
}

/// The number whose point is nearest, after `view` of the curve and its slope.
fn search(
    c: &Curve,
    seeds: &[(f64, DVec3)],
    p: DVec3,
    hint: Option<f64>,
    view: impl Fn(DVec3, DVec3) -> (DVec3, DVec3),
) -> f64 {
    let (period, ends) = (c.period(), c.ends());
    let polish = |mut t: f64| {
        for _ in 0..40 {
            let (q, d) = c.at(t);
            let (q, d) = view(q, d);
            let long = d.length_squared();
            if long <= 0.0 {
                break;
            }
            let mut next = t - (q - p).dot(d) / long;
            if let (Some((a, b)), None) = (ends, period) {
                next = next.clamp(a, b);
            } else if let (Some((a, _)), Some(round)) = (ends, period) {
                next = a + (next - a).rem_euclid(round);
            }
            let moved = (next - t).abs();
            t = next;
            if moved * long.sqrt() < 1e-13 {
                break;
            }
        }
        let q = c.at(t);
        (t, (view(q.0, q.1).0 - p).length_squared())
    };
    let mut best = hint.map(polish);
    let size = seeds
        .iter()
        .map(|s| s.1.abs().max_element())
        .fold(0.0, f64::max);
    if best.is_some_and(|b| b.1.sqrt() < size * 1e-7) {
        return best.map_or(0.0, |b| b.0);
    }
    let mut near: Vec<(f64, f64)> = (seeds.iter())
        .map(|(t, q)| ((view(*q, DVec3::ZERO).0 - p).length_squared(), *t))
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, t) in near.iter().take(3) {
        let got = polish(*t);
        if best.is_none_or(|b| got.1 < b.1) {
            best = Some(got);
        }
    }
    best.map_or(0.0, |b| b.0)
}

/// A surface of control points.
#[derive(Debug, Clone)]
pub struct Sheet {
    degree: [usize; 2],
    knots: [Vec<f64>; 2],
    /// Row by row: the second number runs fastest.
    points: Vec<DVec4>,
    wide: usize,
    closed: [bool; 2],
    seeds: Vec<(DVec2, DVec3)>,
    poles: Vec<Pole>,
}

/// A point where all of one number meet.
#[derive(Debug, Clone, Copy)]
pub struct Pole {
    /// The number that does not matter there: 0 or 1.
    pub free: usize,
    /// The other one.
    pub value: f64,
    pub at: DVec3,
}

impl Sheet {
    pub fn new(
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        rows: &[Vec<DVec3>],
        w: &[Vec<f64>],
    ) -> Option<Sheet> {
        let wide = rows.first()?.len();
        let fits = knots[0].len() == rows.len() + degree[0] + 1
            && knots[1].len() == wide + degree[1] + 1
            && rows.iter().all(|r| r.len() == wide);
        if !fits {
            return None;
        }
        let mut points = Vec::with_capacity(rows.len() * wide);
        for (i, r) in rows.iter().enumerate() {
            for (j, p) in r.iter().enumerate() {
                let w = w.get(i).and_then(|r| r.get(j)).copied().unwrap_or(1.0);
                points.push((*p * w).extend(w));
            }
        }
        let mut s = Sheet {
            degree,
            knots,
            points,
            wide,
            closed: [false; 2],
            seeds: Vec::new(),
            poles: Vec::new(),
        };
        let all = |k: usize| {
            let spans = s.knots[k].len() - 2 * degree[k] - 1;
            let each = if spans > 40 {
                1
            } else {
                (degree[k] + 1).min(5)
            };
            spread(&s.knots[k], degree[k], each)
        };
        let (us, vs) = (all(0), all(1));
        let mut seeds = Vec::with_capacity(us.len() * vs.len());
        for u in &us {
            seeds.extend(vs.iter().map(|v| {
                let q = DVec2::new(*u, *v);
                (q, s.at(q).0)
            }));
        }
        s.seeds = seeds;
        let (lo, hi) = (s.seeds.iter()).fold((DVec3::MAX, DVec3::MIN), |(a, b), p| {
            (a.min(p.1), b.max(p.1))
        });
        let near = (hi - lo).length() * 1e-6;
        let (nu, nv) = (us.len(), vs.len());
        let get = |i: usize, j: usize| s.seeds[i * nv + j].1;
        let same = |a: DVec3, b: DVec3| (a - b).length() < near;
        s.closed = [
            (0..nv).all(|j| same(get(0, j), get(nu - 1, j))),
            (0..nu).all(|i| same(get(i, 0), get(i, nv - 1))),
        ];
        let mut poles = Vec::new();
        for (j, v) in [(0, vs[0]), (nv - 1, vs[nv - 1])] {
            if (1..nu).all(|i| same(get(i, j), get(0, j))) {
                let at = get(0, j);
                poles.push(Pole {
                    free: 0,
                    value: v,
                    at,
                });
            }
        }
        for (i, u) in [(0, us[0]), (nu - 1, us[nu - 1])] {
            if (1..nv).all(|j| same(get(i, j), get(i, 0))) {
                let at = get(i, 0);
                poles.push(Pole {
                    free: 1,
                    value: u,
                    at,
                });
            }
        }
        s.poles = poles;
        Some(s)
    }

    fn at(&self, q: DVec2) -> (DVec3, DVec3, DVec3) {
        let [p0, p1] = self.degree;
        let (i, j) = (span(&self.knots[0], p0, q.x), span(&self.knots[1], p1, q.y));
        let (a, da) = weights(&self.knots[0], p0, i, q.x);
        let (b, db) = weights(&self.knots[1], p1, j, q.y);
        let mut sum = [DVec4::ZERO; 3];
        for r in 0..=p0 {
            let row = (i + r - p0) * self.wide + j - p1;
            let (mut along, mut slope) = (DVec4::ZERO, DVec4::ZERO);
            for c in 0..=p1 {
                let p = self.points[row + c];
                along += p * b[c];
                slope += p * db[c];
            }
            sum[0] += along * a[r];
            sum[1] += along * da[r];
            sum[2] += slope * a[r];
        }
        let (p, du) = plain(sum[0], sum[1]);
        (p, du, plain(sum[0], sum[2]).1)
    }

    fn ends(&self, k: usize) -> (f64, f64) {
        let n = self.knots[k].len() - self.degree[k] - 1;
        (self.knots[k][self.degree[k]], self.knots[k][n])
    }

    fn find(&self, p: DVec3, hint: Option<DVec2>) -> DVec2 {
        let polish = |mut q: DVec2| {
            let mut best = (q, f64::MAX);
            for _ in 0..30 {
                let (s, du, dv) = self.at(q);
                let r = s - p;
                let off = r.length_squared();
                if off < best.1 {
                    best = (q, off);
                }
                let (a, b, c) = (du.length_squared(), du.dot(dv), dv.length_squared());
                let (e, f) = (-r.dot(du), -r.dot(dv));
                let det = a * c - b * b;
                let step = if det > 1e-12 * a * c && det > 0.0 {
                    DVec2::new((e * c - f * b) / det, (f * a - e * b) / det)
                } else if a >= c && a > 0.0 {
                    DVec2::new(e / a, 0.0)
                } else if c > 0.0 {
                    DVec2::new(0.0, f / c)
                } else {
                    break;
                };
                let mut next = q + step;
                for k in 0..2 {
                    let (lo, hi) = self.ends(k);
                    next[k] = if self.closed[k] {
                        lo + (next[k] - lo).rem_euclid(hi - lo)
                    } else {
                        next[k].clamp(lo, hi)
                    };
                }
                let moved = next - q;
                q = next;
                if moved.x.abs() * a.sqrt() + moved.y.abs() * c.sqrt() < 1e-13 {
                    break;
                }
            }
            let off = (self.at(q).0 - p).length_squared();
            if off <= best.1 {
                (q, off)
            } else {
                best
            }
        };
        let mut best = hint.map(polish);
        let (a, b) = (self.seeds[0].1, self.seeds[self.seeds.len() / 2].1);
        let size = (a - b).length() + self.seeds[1].1.distance(a);
        if let Some(b) = best.filter(|b| b.1.sqrt() < size * 1e-6) {
            return b.0;
        }
        let mut near: Vec<(f64, DVec2)> = (self.seeds.iter())
            .map(|(q, s)| ((*s - p).length_squared(), *q))
            .collect();
        let n = near.len().min(4);
        near.select_nth_unstable_by(n - 1, |a, b| a.0.total_cmp(&b.0));
        near[..n].sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, q) in &near[..n] {
            let got = polish(*q);
            if best.is_none_or(|b| got.1 < b.1) {
                best = Some(got);
            }
            if best.is_some_and(|b| b.1.sqrt() < size * 1e-6) {
                break;
            }
        }
        best.map_or(DVec2::ZERO, |b| b.0)
    }
}

/// A curve turned about an axis.
#[derive(Debug, Clone)]
pub struct Spun {
    f: Frame,
    curve: Curve,
    seeds: Vec<(f64, DVec3)>,
}

impl Spun {
    pub fn new(at: DVec3, axis: DVec3, curve: Curve) -> Spun {
        let f = Frame::new(at, Some(axis), None);
        let seeds = curve.seeds();
        Spun { f, curve, seeds }
    }

    /// Distance from the axis and height of a point, as one.
    fn flat(&self, p: DVec3) -> DVec3 {
        let q = self.f.local(p);
        DVec3::new(q.x.hypot(q.y), q.z, 0.0)
    }

    fn turn(&self, q: DVec3, u: f64) -> DVec3 {
        let (s, c) = u.sin_cos();
        DVec3::new(q.x * c - q.y * s, q.x * s + q.y * c, q.z)
    }

    fn find(&self, p: DVec3, hint: Option<DVec2>) -> DVec2 {
        let want = self.flat(p);
        let v = match &self.curve {
            Curve::Line { at, dir } => {
                let (a, d) = (self.f.local(*at), self.f.local(*dir + self.f.o));
                if d.z.abs() > 1e-9 * d.length() {
                    (want.y - a.z) / d.z
                } else {
                    // Out from the axis, in one plane.
                    let (b, c) = (a.x * d.x + a.y * d.y, a.x * a.x + a.y * a.y);
                    let l = d.x * d.x + d.y * d.y;
                    let root = (b * b - l * (c - want.x * want.x)).max(0.0).sqrt();
                    (root - b) / l
                }
            }
            c => {
                let view = |q: DVec3, d: DVec3| {
                    let (l, m) = (self.f.local(q), self.f.local(d + self.f.o));
                    let r = l.x.hypot(l.y);
                    let out = if r > 0.0 {
                        (l.x * m.x + l.y * m.y) / r
                    } else {
                        0.0
                    };
                    (DVec3::new(r, l.z, 0.0), DVec3::new(out, m.z, 0.0))
                };
                search(c, &self.seeds, want, hint.map(|h| h.y), view)
            }
        };
        let (a, b) = (self.f.local(p), self.f.local(self.curve.at(v).0));
        DVec2::new(a.y.atan2(a.x) - b.y.atan2(b.x), v)
    }

    fn poles(&self) -> Vec<Pole> {
        let out = |t: f64| self.flat(self.curve.at(t).0).x;
        let pole = |t: f64| Pole {
            free: 0,
            value: t,
            at: self.curve.at(t).0,
        };
        if let Curve::Line { at, dir } = &self.curve {
            let (a, d) = (self.f.local(*at), self.f.local(*dir + self.f.o));
            let l = d.x * d.x + d.y * d.y;
            let t = -(a.x * d.x + a.y * d.y) / l;
            let scale = a.length() + dir.length();
            return if t.is_finite() && out(t) < 1e-7 * scale {
                vec![pole(t)]
            } else {
                Vec::new()
            };
        }
        let size = (self.seeds.iter().map(|s| self.flat(s.1).x)).fold(0.0, f64::max);
        let n = self.seeds.len();
        let round = self.curve.period().is_some() && self.curve.ends().is_none();
        let mut found: Vec<Pole> = Vec::new();
        for k in 0..n {
            let t = self.seeds[k].0;
            let (mut a, mut b) = match (k, round) {
                (_, true) => (t - TAU / 32.0, t + TAU / 32.0),
                (0, _) => (t, self.seeds[1].0),
                _ => (self.seeds[k - 1].0, self.seeds[(k + 1).min(n - 1)].0),
            };
            if out(t) > out(a) || out(t) > out(b) {
                continue;
            }
            for _ in 0..80 {
                let (c, d) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
                if out(c) < out(d) {
                    b = d;
                } else {
                    a = c;
                }
            }
            let t = [a, b, t]
                .into_iter()
                .min_by(|x, y| out(*x).total_cmp(&out(*y)));
            let p = pole(t.unwrap_or(a));
            let new = |q: &Pole| (q.at - p.at).length() > size * 1e-5;
            if out(p.value) < size * 1e-6 && found.iter().all(new) {
                found.push(p);
            }
        }
        found
    }
}

#[derive(Debug, Clone)]
pub enum Surface {
    Plane(Frame),
    Cylinder(Frame, f64),
    /// Radius at its middle, and how much it grows per length along the axis.
    Cone(Frame, f64, f64),
    Ball(Frame, f64),
    Ring(Frame, f64, f64),
    Sheet(Box<Sheet>),
    Spun(Box<Spun>),
    Drawn(Curve, DVec3),
    /// So far along the normals of another.
    Off(Box<Surface>, f64),
}

impl Surface {
    /// The point, and how it moves with each of its two numbers.
    pub fn at(&self, q: DVec2) -> (DVec3, DVec3, DVec3) {
        let (s, c) = q.x.sin_cos();
        match self {
            Surface::Plane(f) => (f.out(q.x, q.y, 0.0), f.x, f.y),
            Surface::Cylinder(f, r) => (
                f.out(r * c, r * s, q.y),
                f.x * (-r * s) + f.y * (r * c),
                f.z,
            ),
            Surface::Cone(f, r, grow) => {
                let r = r + q.y * grow;
                let out = f.x * c + f.y * s;
                (
                    f.o + out * r + f.z * q.y,
                    (f.y * c - f.x * s) * r,
                    out * *grow + f.z,
                )
            }
            Surface::Ball(f, r) => {
                let (t, e) = q.y.sin_cos();
                let out = f.x * c + f.y * s;
                (
                    f.o + (out * e + f.z * t) * *r,
                    (f.y * c - f.x * s) * (r * e),
                    (f.z * e - out * t) * *r,
                )
            }
            Surface::Ring(f, big, small) => {
                let (t, e) = q.y.sin_cos();
                let out = f.x * c + f.y * s;
                let r = big + small * e;
                (
                    f.o + out * r + f.z * (small * t),
                    (f.y * c - f.x * s) * r,
                    (f.z * e - out * t) * *small,
                )
            }
            Surface::Sheet(s) => {
                // On over the end and from the beginning again.
                let turn = |k: usize| {
                    let (lo, hi) = s.ends(k);
                    if s.closed[k] && !(lo..=hi).contains(&q[k]) {
                        lo + (q[k] - lo).rem_euclid(hi - lo)
                    } else {
                        q[k]
                    }
                };
                s.at(DVec2::new(turn(0), turn(1)))
            }
            Surface::Spun(s) => {
                let (p, d) = s.curve.at(q.y);
                let p = s.turn(s.f.local(p), q.x);
                let d = s.turn(s.f.local(d + s.f.o), q.x);
                let out = |v: DVec3| s.f.x * v.x + s.f.y * v.y + s.f.z * v.z;
                (s.f.o + out(p), out(DVec3::new(-p.y, p.x, 0.0)), out(d))
            }
            Surface::Drawn(c, dir) => {
                let (p, d) = c.at(q.x);
                (p + *dir * q.y, d, *dir)
            }
            Surface::Off(s, by) => {
                let one = |q: DVec2| {
                    let (p, a, b) = s.at(q);
                    p + a.cross(b).normalize_or_zero() * *by
                };
                let (_, a, b) = s.at(q);
                let h = |d: DVec3| 1e-5 * by.abs().max(1e-6) / d.length().max(1e-9);
                let slope = |e: DVec2| (one(q + e) - one(q - e)) / (2.0 * e.length());
                let du = slope(DVec2::new(h(a), 0.0));
                (one(q), du, slope(DVec2::new(0.0, h(b))))
            }
        }
    }

    pub fn periods(&self) -> [Option<f64>; 2] {
        match self {
            Surface::Plane(_) => [None, None],
            Surface::Cylinder(..) | Surface::Cone(..) | Surface::Ball(..) => [Some(TAU), None],
            Surface::Ring(..) => [Some(TAU), Some(TAU)],
            Surface::Sheet(s) => [0, 1].map(|k| {
                let (a, b) = s.ends(k);
                s.closed[k].then_some(b - a)
            }),
            Surface::Spun(s) => [Some(TAU), s.curve.period()],
            Surface::Drawn(c, _) => [c.period(), None],
            Surface::Off(s, _) => s.periods(),
        }
    }

    pub fn poles(&self) -> Vec<Pole> {
        let pole = |value: f64, at: DVec3| Pole { free: 0, value, at };
        match self {
            Surface::Cone(f, r, grow) if grow.abs() > 1e-12 => {
                let v = -r / grow;
                vec![pole(v, f.o + f.z * v)]
            }
            Surface::Ball(f, r) => vec![
                pole(-PI / 2.0, f.o - f.z * *r),
                pole(PI / 2.0, f.o + f.z * *r),
            ],
            Surface::Ring(f, big, small) if small >= big => {
                let v = (-big / small).acos();
                let up = f.z * (small * v.sin());
                vec![pole(-v, f.o - up), pole(v, f.o + up)]
            }
            Surface::Sheet(s) => s.poles.clone(),
            Surface::Spun(s) => s.poles(),
            Surface::Off(s, _) => (s.poles().into_iter())
                .map(|p| {
                    let mut q = DVec2::ZERO;
                    q[1 - p.free] = p.value;
                    let at = self.at(q).0;
                    Pole { at, ..p }
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The two numbers of the nearest point.
    pub fn find(&self, p: DVec3, hint: Option<DVec2>) -> DVec2 {
        match self {
            Surface::Plane(f) => {
                let q = f.local(p);
                DVec2::new(q.x, q.y)
            }
            Surface::Cylinder(f, _) | Surface::Cone(f, ..) => {
                let q = f.local(p);
                DVec2::new(q.y.atan2(q.x), q.z)
            }
            Surface::Ball(f, _) => {
                let q = f.local(p);
                DVec2::new(q.y.atan2(q.x), q.z.atan2(q.x.hypot(q.y)))
            }
            Surface::Ring(f, big, _) => {
                let q = f.local(p);
                DVec2::new(q.y.atan2(q.x), q.z.atan2(q.x.hypot(q.y) - big))
            }
            Surface::Sheet(s) => s.find(p, hint),
            Surface::Spun(s) => s.find(p, hint),
            Surface::Drawn(c, dir) => {
                let l = dir.length_squared();
                let flat = |q: DVec3| q - *dir * (q.dot(*dir) / l);
                let u = match c {
                    Curve::Line { at, dir: d } => {
                        let d = flat(*d);
                        (flat(p) - flat(*at)).dot(d) / d.length_squared()
                    }
                    c => search(c, &c.seeds(), flat(p), hint.map(|h| h.x), |q, d| {
                        (flat(q), flat(d))
                    }),
                };
                DVec2::new(u, (p - c.at(u).0).dot(*dir) / l)
            }
            Surface::Off(s, _) => s.find(p, hint),
        }
    }

    /// How far each number may go between two points, in a part of the surface. `None` for a
    /// flat one.
    pub fn steps(&self, lo: DVec2, hi: DVec2, tol: f64) -> Option<DVec2> {
        let range = (hi - lo).max(DVec2::splat(1e-12));
        Some(match self {
            Surface::Plane(_) => return None,
            Surface::Cylinder(_, r) => DVec2::new(arc(*r, tol), range.y),
            Surface::Cone(_, r, grow) => {
                let most = (r + lo.y * grow).abs().max((r + hi.y * grow).abs());
                DVec2::new(arc(most, tol), range.y)
            }
            Surface::Ball(_, r) => DVec2::splat(arc(*r, tol)),
            Surface::Ring(_, big, small) => DVec2::new(arc(big + small, tol), arc(*small, tol)),
            _ => {
                const N: usize = 24;
                let mut out = range;
                for k in 0..2 {
                    for line in 0..5 {
                        let mut q = lo + range * (f64::from(line) + 0.5) / 5.0;
                        let (mut turn, mut long) = (0.0, 0.0);
                        let mut bent = 0.0;
                        let mut last: Option<(DVec3, DVec3, DVec3)> = None;
                        for i in 0..=N {
                            q[k] = lo[k] + range[k] * i as f64 / N as f64;
                            let (p, a, b) = self.at(q);
                            let way = if k == 0 { a } else { b };
                            let up = a.cross(b);
                            if let Some((at, before, was)) = last {
                                let t = was.angle_between(up);
                                bent += if t.is_finite() { t } else { 0.0 };
                                let t = before.angle_between(way);
                                turn += if t.is_finite() { t } else { 0.0 };
                                long += (p - at).length();
                            }
                            last = Some((p, way, up));
                        }
                        let turn = turn.max(bent);
                        if turn > 1e-4 {
                            let n = (turn / arc(long / turn, tol)).ceil();
                            out[k] = out[k].min(range[k] / n);
                        }
                    }
                }
                out
            }
        })
    }

    /// Bends two ways, so that points inside are needed.
    pub fn is_bulged(&self) -> bool {
        match self {
            Surface::Plane(_) | Surface::Cylinder(..) | Surface::Cone(..) => false,
            Surface::Drawn(..) => false,
            Surface::Off(s, _) => s.is_bulged(),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_found_back_and_slopes_are_right() {
        let f = Frame::new(
            DVec3::new(1.0, 2.0, 3.0),
            Some(DVec3::new(1.0, 1.0, 0.3)),
            None,
        );
        let pts: Vec<DVec3> = (0..6)
            .map(|k| DVec3::new(3.0 + f64::from(k % 3), 0.0, f64::from(k)))
            .collect();
        let knots = full_knots(&[0.0, 0.4, 1.0], &[4.0, 2.0, 4.0], 3, 6).unwrap();
        let w = [1.0, 2.0, 1.0, 0.5, 1.0, 1.0];
        let line = Curve::Spline(Spline::new(3, knots.clone(), &pts, &w).unwrap());
        let rows: Vec<Vec<DVec3>> = (0..4)
            .map(|i| {
                let i = f64::from(i);
                (0..6)
                    .map(|j| DVec3::new(i, f64::from(j), (i * 1.3 + f64::from(j)).sin()))
                    .collect()
            })
            .collect();
        let u = full_knots(&[0.0, 1.0], &[4.0, 4.0], 3, 4).unwrap();
        let sheet = Sheet::new([3, 3], [u, knots], &rows, &[]).unwrap();
        let all = [
            Surface::Plane(f),
            Surface::Cylinder(f, 2.0),
            Surface::Cone(f, 2.0, 0.5),
            Surface::Ball(f, 2.0),
            Surface::Ring(f, 3.0, 1.0),
            Surface::Sheet(Box::new(sheet.clone())),
            Surface::Spun(Box::new(Spun::new(DVec3::ZERO, DVec3::Z, line.clone()))),
            Surface::Drawn(line, DVec3::new(0.2, 1.0, 0.0)),
            Surface::Off(Box::new(Surface::Sheet(Box::new(sheet))), 0.05),
        ];
        for s in &all {
            for q in [DVec2::new(0.3, 0.7), DVec2::new(0.9, 0.1)] {
                let (p, du, dv) = s.at(q);
                let back = s.find(p, None);
                assert!((back - q).length() < 1e-5, "{s:?} {q} {back}");
                let h = 1e-6;
                let way = |e: DVec2| (s.at(q + e).0 - s.at(q - e).0) / (2.0 * h);
                assert!((way(DVec2::new(h, 0.0)) - du).length() < 1e-3, "{s:?}");
                assert!((way(DVec2::new(0.0, h)) - dv).length() < 1e-3, "{s:?}");
            }
        }
    }
}

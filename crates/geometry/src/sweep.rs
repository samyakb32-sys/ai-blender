//! Shapes swept from a few points: [`lathe`] spins an outline around +Y and [`tube`] runs a
//! round section along a path. Both pass a smooth curve through the points (cubics that
//! follow a circle exactly enough where the points lie on one); a point given twice in a row is a sharp corner, and a last point equal to
//! the first closes the curve.

use crate::{Face, Mesh};
use glam::{DVec2, DVec3};
use std::f64::consts::{FRAC_PI_2, TAU};

/// Why a sweep failed: the request field at fault, and what is wrong with it.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepError {
    pub field: &'static str,
    pub message: String,
}

fn fail<T>(field: &'static str, message: impl Into<String>) -> Result<T, SweepError> {
    Err(SweepError {
        field,
        message: message.into(),
    })
}

/// A curve point: position, and where it lies between the given points (2.5 = halfway from
/// point 2 to point 3, counting repeats).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) p: DVec3,
    pub(crate) at: f64,
}

pub(crate) struct Curve {
    pub(crate) samples: Vec<Sample>,
    pub(crate) closed: bool,
}

/// Curve through `points`. With `mirror_ends`, an end on the Y axis (x = 0) continues into
/// its mirror image, so a lathed end is round there instead of pointed.
pub(crate) fn curve(
    points: &[DVec3],
    smooth: bool,
    steps: u32,
    mirror_ends: bool,
) -> Option<Curve> {
    let size = points
        .iter()
        .fold(0.0f64, |m, p| m.max((*p - points[0]).abs().max_element()));
    let same = |a: DVec3, b: DVec3| (a - b).length() <= size * 1e-9;
    // Distinct points with their corner flag and first index.
    let mut pts: Vec<(DVec3, bool, usize)> = Vec::new();
    let closes = points.len() > 3 && same(points[0], points[points.len() - 1]);
    let given = &points[..points.len() - closes as usize];
    for (i, &p) in given.iter().enumerate() {
        match pts.last_mut() {
            Some(l) if same(l.0, p) => l.1 = true,
            _ => pts.push((p, !smooth, i)),
        }
    }
    if closes && pts.len() > 1 && same(pts[0].0, pts[pts.len() - 1].0) {
        pts.pop();
        pts[0].1 = true;
    }
    let closed = closes && pts.len() > 2;
    let n = pts.len();
    if n < 2 {
        return None;
    }
    // Direction at each point: that of the circle through it and its two neighbours where they
    // are about equally far. None at a corner or a free end.
    let mut tangents: Vec<Option<DVec3>> = (0..n)
        .map(|i| {
            let (p, corner, _) = pts[i];
            let flip = |q: DVec3| DVec3::new(-q.x, q.y, q.z);
            let on_axis = mirror_ends && p.x == 0.0;
            let (before, after) = match i {
                _ if corner => return None,
                _ if closed => (pts[(i + n - 1) % n].0, pts[(i + 1) % n].0),
                0 if on_axis => (flip(pts[1].0), pts[1].0),
                _ if i == n - 1 && on_axis => (pts[i - 1].0, flip(pts[i - 1].0)),
                _ if i == 0 || i == n - 1 => return None,
                _ => (pts[i - 1].0, pts[i + 1].0),
            };
            let (a, b) = (p - before, after - p);
            let (la, lb) = (a.length(), b.length());
            // A span much longer than its neighbour keeps its own direction, so a short step
            // beside a flat floor rounds the corner instead of bending the floor.
            let s = ((la.max(lb) / la.min(lb) - 1.5) / 1.5).clamp(0.0, 1.0);
            let keep = |l: f64, other: f64| if l < other { 1.0 - s } else { 1.0 };
            let mut t = a * (keep(la, lb) / (la * la)) + b * (keep(lb, la) / (lb * lb));
            // Three points in a row at one height (or x, or z) stay there, up to the last of
            // them: a cable that lies on the floor does not dip into it where it lifts off.
            let far = |k: isize| {
                let j = i as isize + k;
                let ok = closed || (0..n as isize).contains(&j);
                ok.then(|| pts[j.rem_euclid(n as isize) as usize].0)
            };
            let flat = |q: Option<DVec3>, r: Option<DVec3>, d: usize| {
                let level =
                    |q: Option<DVec3>| q.is_some_and(|q| (q[d] - p[d]).abs() <= size * 1e-9);
                level(q) && level(r)
            };
            if n > 3 {
                let (mut either, mut both) = (t, t);
                for d in 0..3 {
                    match (flat(far(1), far(2), d), flat(far(-1), far(-2), d)) {
                        (true, true) => (either[d], both[d]) = (0.0, 0.0),
                        (true, _) | (_, true) => either[d] = 0.0,
                        _ => {}
                    }
                }
                // Two straight runs that meet at an angle leave no direction: round it.
                let gone = either.length() < 1e-9 / la.max(lb);
                t = if gone { both } else { either };
            }
            (t.length() > 1e-9 / la.max(lb)).then(|| t.normalize())
        })
        .collect();
    // Next to such a level run, come down (or leave) gently enough not to pass its height.
    for i in 0..n {
        let Some(mut t) = tangents[i] else { continue };
        for step in [1, n - 1] {
            let j = (i + step) % n;
            if !closed && i.abs_diff(j) != 1 {
                continue;
            }
            let Some(run) = tangents[j] else { continue };
            let gap = pts[j].0 - pts[i].0;
            let len = gap.length();
            let toward = if step == 1 { 1.0 } else { -1.0 };
            for d in 0..3 {
                // A cubic arriving level stays on its side up to a slope of 3 gaps a span.
                let most = 2.4 * gap[d].abs() / len;
                if run[d] == 0.0 && gap[d] != 0.0 && t[d] * toward * gap[d].signum() > most {
                    t[d] = most * t[d].signum();
                }
            }
        }
        tangents[i] = Some(t.normalize());
    }
    let mut samples = Vec::new();
    let spans = if closed { n } else { n - 1 };
    for i in 0..spans {
        let j = (i + 1) % n;
        let (p1, _, i1) = pts[i];
        let p2 = pts[j].0;
        let i2 = if j == 0 { given.len() } else { pts[j].2 };
        let chord = p2 - p1;
        let len = chord.length();
        let along = chord / len;
        // A free end or corner takes the other end's direction mirrored, which makes the
        // span an arc; two of them make it straight.
        let mirrored = |t: DVec3| along * (2.0 * t.dot(along)) - t;
        let (t1, t2) = match (tangents[i], tangents[j]) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, mirrored(a)),
            (None, Some(b)) => (mirrored(b), b),
            (None, None) => (along, along),
        };
        let straight = tangents[i].is_none() && tangents[j].is_none();
        let k = if straight { 1 } else { steps.max(1) };
        // The speed that makes a cubic follow a circle leaving the chord at this angle.
        let speed = |t: DVec3| t * (2.0 * len / (1.0 + t.dot(along).max(0.0)));
        let (m1, m2) = (speed(t1), speed(t2));
        for s in 0..k {
            let t = s as f64 / k as f64;
            let (t2, t3) = (t * t, t * t * t);
            let p = p1 * (2.0 * t3 - 3.0 * t2 + 1.0)
                + m1 * (t3 - 2.0 * t2 + t)
                + p2 * (3.0 * t2 - 2.0 * t3)
                + m2 * (t3 - t2);
            samples.push(Sample {
                p: if s == 0 { p1 } else { p },
                at: i1 as f64 + (i2 - i1) as f64 * t,
            });
        }
    }
    if !closed {
        let (p, _, i) = pts[n - 1];
        samples.push(Sample { p, at: i as f64 });
    }
    Some(Curve { samples, closed })
}

/// Smooth closed curve through the points of a flat outline; a repeated point is a corner.
pub fn outline(points: &[DVec2], steps: u32) -> Option<Vec<DVec2>> {
    let mut pts: Vec<DVec3> = points.iter().map(|p| p.extend(0.0)).collect();
    if let Some(&first) = pts.first() {
        if pts.last() != Some(&first) {
            pts.push(first);
        }
    }
    let c = curve(&pts, true, steps, false)?;
    c.closed
        .then(|| c.samples.iter().map(|s| s.p.truncate()).collect())
}

/// The same for a line with two ends.
pub(crate) fn outline_open(points: &[DVec2], steps: u32) -> Option<Vec<DVec2>> {
    let pts: Vec<DVec3> = points.iter().map(|p| p.extend(0.0)).collect();
    let c = curve(&pts, true, steps, false)?;
    (!c.closed).then(|| c.samples.iter().map(|s| s.p.truncate()).collect())
}

fn left(d: DVec2) -> DVec2 {
    DVec2::new(-d.y, d.x)
}

fn segment_distance(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-300)).clamp(0.0, 1.0);
    (p - a - ab * t).length()
}

/// Index of the first segment that properly crosses a later one.
pub(crate) fn crossing(line: &[DVec2], closed: bool) -> Option<usize> {
    let n = line.len();
    let segs = if closed { n } else { n - 1 };
    let seg = |i: usize| (line[i], line[(i + 1) % n]);
    for i in 0..segs {
        let (a, b) = seg(i);
        let (lo, hi) = (a.min(b), a.max(b));
        for j in i + 2..segs {
            if closed && i == 0 && j == segs - 1 {
                continue;
            }
            let (c, d) = seg(j);
            if c.min(d).cmpgt(hi).any() || c.max(d).cmplt(lo).any() {
                continue;
            }
            let side = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
            if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
                return Some(i);
            }
        }
    }
    None
}

/// Spin `profile` (`[radius, height]` points, bottom to top) around +Y in `segments` steps.
///
/// Without `wall` the outline bounds a solid: ends off the axis get flat caps tagged `top`
/// and `bottom`, the rest is `side`; an outline that closes makes a ring. With `wall` the
/// outline is the outside of a shell that thick, open where the outline ends off the axis,
/// tagged `outside`, `inside` and `rim`.
pub fn lathe(
    profile: &[[f64; 2]],
    wall: Option<f64>,
    smooth: bool,
    steps: u32,
    segments: u32,
) -> Result<Mesh, SweepError> {
    if let Some(i) = profile.iter().position(|p| p[0] < 0.0) {
        return fail(
            "profile",
            format!("point {i} has a negative radius; points are [radius, height]"),
        );
    }
    let mut points: Vec<DVec3> = profile
        .iter()
        .map(|p| DVec3::new(p[0], p[1], 0.0))
        .collect();
    let down = points.len() > 1 && points[points.len() - 1].y < points[0].y;
    if down {
        points.reverse();
    }
    let Some(c) = (points.len() > 1)
        .then(|| curve(&points, smooth, steps, true))
        .flatten()
    else {
        return fail("profile", "give at least two different points");
    };
    let point = |at: f64| {
        let i = at.round() as usize;
        if down {
            profile.len() - 1 - i.min(profile.len() - 1)
        } else {
            i
        }
    };
    let mut line: Vec<DVec2> = c
        .samples
        .iter()
        .map(|s| DVec2::new(s.p.x.max(0.0), s.p.y))
        .collect();
    let last = line.len() - 1;
    for (i, s) in c.samples.iter().enumerate() {
        if line[i].x == 0.0 && (c.closed || (i != 0 && i != last)) {
            return fail(
                "profile",
                format!(
                    "the outline touches the axis near point {}; only its two ends may",
                    point(s.at)
                ),
            );
        }
    }
    if let Some(i) = crossing(&line, c.closed) {
        return fail(
            "profile",
            format!(
                "the outline crosses itself near point {}",
                point(c.samples[i].at)
            ),
        );
    }
    let mut closed = c.closed;
    // Tag of the strip from each outline vertex to the next.
    let mut tags = vec!["side"; line.len()];
    if let Some(wall) = wall {
        if closed || (line[0].x == 0.0 && line[last].x == 0.0) {
            return fail(
                "wall",
                "the outline is closed, so a wall would leave no opening; end it off the axis",
            );
        }
        let inner = match offset(&line, wall) {
            Some(i) => i,
            None => return fail("wall", format!("wall ({wall}) leaves no room inside")),
        };
        tags = vec!["outside"; last];
        tags.push("rim");
        tags.extend(vec!["inside"; inner.len() - 1]);
        tags.push("rim");
        let ends_on_axis = line[last].x == 0.0;
        closed = line[0].x > 0.0 && !ends_on_axis;
        let turn = inner.len();
        line.extend(inner.into_iter().rev());
        if ends_on_axis {
            // Start from the axis: the outside backwards, the rim, then the inside.
            let n = line.len();
            line.rotate_left(n - turn);
            tags.rotate_left(n - turn);
        }
        if crossing(&line, closed).is_some() {
            return fail(
                "wall",
                format!("wall ({wall}) is too thick: the inside would cross the outline"),
            );
        }
    }
    let mut m = spin(&line, &tags, closed, segments.max(3) as usize);
    if m.volume() < 0.0 {
        for f in &mut m.faces {
            f.indices.reverse();
            f.uvs.reverse();
        }
    }
    for fi in 0..m.faces.len() {
        if m.faces[fi].tag.is_none() {
            let up = m.face_normal(fi).y > 0.0;
            m.faces[fi].tag = Some(if up { "top" } else { "bottom" }.into());
        }
    }
    Ok(m)
}

/// `line` moved `by` to its left (inwards for an outline drawn upwards), without the parts
/// that would come closer than that to another part of the line.
fn offset(line: &[DVec2], by: f64) -> Option<Vec<DVec2>> {
    let n = line.len();
    let dir = |a: DVec2, b: DVec2| (b - a).normalize_or_zero();
    let mirrored = |p: DVec2| DVec2::new(-p.x, p.y);
    let moved = |i: usize| {
        let p = line[i];
        let din = match i {
            0 if p.x == 0.0 => dir(mirrored(line[1]), p),
            0 => dir(p, line[1]),
            _ => dir(line[i - 1], p),
        };
        let dout = if i + 1 < n {
            dir(p, line[i + 1])
        } else if p.x == 0.0 {
            dir(p, mirrored(line[i - 1]))
        } else {
            din
        };
        let m = (left(din) + left(dout)).normalize_or_zero();
        p + m * by / m.dot(left(dout)).max(0.25)
    };
    let mut out: Vec<DVec2> = Vec::new();
    for i in 0..n {
        let mut q = moved(i);
        let on_axis = line[i].x == 0.0;
        if on_axis {
            q.x = 0.0;
        }
        let clear = line
            .windows(2)
            .all(|w| segment_distance(q, w[0], w[1]) >= by * (1.0 - 1e-6));
        if clear && (on_axis || q.x > by * 1e-3) {
            out.push(q);
        }
    }
    // An end on the axis that was trimmed away: close it flat.
    if line[0].x == 0.0 && out.first()?.x > 0.0 {
        out.insert(0, DVec2::new(0.0, out[0].y));
    }
    if line[n - 1].x == 0.0 && out.last()?.x > 0.0 {
        out.push(DVec2::new(0.0, out[out.len() - 1].y));
    }
    if out.len() < 2 {
        return None;
    }
    // Open ends finish level with the outline's, so a rim is flat and the height is as drawn.
    if line[n - 1].x > 0.0 {
        level_end(&mut out, line[n - 1].y, dir(line[n - 2], line[n - 1]));
    }
    if line[0].x > 0.0 {
        out.reverse();
        level_end(&mut out, line[0].y, dir(line[1], line[0]));
        out.reverse();
    }
    (out.len() >= 2).then_some(out)
}

/// Cut or lengthen the end of `line` to height `y`. `d` is the direction it ends in; one that
/// is nearly level keeps its square end.
fn level_end(line: &mut Vec<DVec2>, y: f64, d: DVec2) {
    if d.y.abs() < 0.35 {
        return;
    }
    let past = |q: DVec2| (q.y - y) * d.y.signum() > 0.0;
    let mut keep = line.len();
    while keep > 0 && past(line[keep - 1]) {
        keep -= 1;
    }
    if keep == 0 {
        return;
    }
    let (a, d) = match line.get(keep) {
        Some(&b) => (line[keep - 1], b - line[keep - 1]),
        None => (line[keep - 1], d),
    };
    let q = a + d * ((y - a.y) / d.y);
    if q.x > 0.0 {
        line.truncate(keep);
        if (q - a).length() > 1e-12 {
            line.push(q);
        }
    }
}

/// Rows of vertices joined into strips: a row is a ring of `n` vertices or a single one.
struct Rows {
    mesh: Mesh,
    /// First vertex of the row, and whether it is a ring.
    rows: Vec<(u32, bool)>,
    n: usize,
}

impl Rows {
    fn new(n: usize) -> Rows {
        Rows {
            mesh: Mesh {
                positions: Vec::new(),
                faces: Vec::new(),
                colors: Vec::new(),
                smooth_deg: None,
            },
            rows: Vec::new(),
            n,
        }
    }

    fn point(&mut self, p: DVec3) {
        self.rows.push((self.mesh.positions.len() as u32, false));
        self.mesh.positions.push(p.to_array());
    }

    fn ring(&mut self, p: impl Fn(f64) -> DVec3) {
        self.rows.push((self.mesh.positions.len() as u32, true));
        for i in 0..self.n {
            let a = TAU * i as f64 / self.n as f64;
            self.mesh.positions.push(p(a).to_array());
        }
    }

    /// Faces between rows `a` and `b`, at texture heights `va` and `vb`.
    fn strip(&mut self, a: usize, b: usize, va: f64, vb: f64, tag: &str) {
        let ((a, ra), (b, rb)) = (self.rows[a], self.rows[b]);
        let (va, vb) = (va as f32, vb as f32);
        for i in 0..self.n {
            let j = ((i + 1) % self.n) as u32;
            let (u0, u1) = (i as f32 / self.n as f32, (i + 1) as f32 / self.n as f32);
            let um = (u0 + u1) * 0.5;
            let i = i as u32;
            let (indices, uvs) = match (ra, rb) {
                (true, true) => (
                    vec![a + i, a + j, b + j, b + i],
                    vec![[u0, va], [u1, va], [u1, vb], [u0, vb]],
                ),
                (true, false) => (vec![a + i, a + j, b], vec![[u0, va], [u1, va], [um, vb]]),
                (false, true) => (vec![a, b + j, b + i], vec![[um, va], [u1, vb], [u0, vb]]),
                (false, false) => return,
            };
            self.mesh.faces.push(Face {
                indices,
                uvs,
                tag: Some(tag.to_owned()),
            });
        }
    }

    /// Flat face filling ring `row`, facing along the rows or, with `back`, against them.
    fn cap(&mut self, row: usize, back: bool, tag: Option<&str>) {
        let (first, ring) = self.rows[row];
        if !ring {
            return;
        }
        let order = |k: usize| if back { self.n - 1 - k } else { k };
        self.mesh.faces.push(Face {
            indices: (0..self.n).map(|k| first + order(k) as u32).collect(),
            uvs: (0..self.n)
                .map(|k| {
                    let (s, c) = (TAU * order(k) as f64 / self.n as f64).sin_cos();
                    [0.5 + 0.5 * c as f32, 0.5 - 0.5 * s as f32]
                })
                .collect(),
            tag: tag.map(str::to_owned),
        });
    }
}

/// Distance along a polyline at each vertex, as texture heights from 1 down to 0 (plus the
/// closing step's end when `closed`).
fn heights(len: impl Fn(usize) -> f64, steps: usize) -> Vec<f64> {
    let mut at = vec![0.0];
    for k in 0..steps {
        at.push(at[k] + len(k));
    }
    let total = at[steps].max(1e-300);
    at.iter().map(|d| 1.0 - d / total).collect()
}

fn spin(line: &[DVec2], tags: &[&str], closed: bool, n: usize) -> Mesh {
    let mut r = Rows::new(n);
    for p in line {
        if p.x == 0.0 {
            r.point(DVec3::new(0.0, p.y, 0.0));
        } else {
            r.ring(|a| DVec3::new(p.x * a.cos(), p.y, -p.x * a.sin()));
        }
    }
    let k = line.len();
    let steps = if closed { k } else { k - 1 };
    let v = heights(|i| (line[(i + 1) % k] - line[i]).length(), steps);
    if !closed {
        r.cap(0, true, None);
    }
    for i in 0..steps {
        r.strip(i, (i + 1) % k, v[i], v[i + 1], tags[i]);
    }
    if !closed {
        r.cap(k - 1, false, None);
    }
    r.mesh
}

/// A stuffed cushion of full `size`, centred at the origin: thickest in the middle, thin at
/// its seam, which runs round it at half height. `square` goes from 0 (round or oval from
/// above) to 1 (sharp corners). Tagged `top` and `bottom`, textured from above.
pub fn cushion(size: DVec3, square: f64) -> Mesh {
    const AROUND: usize = 96;
    const HALF: usize = 14;
    let h = size * 0.5;
    let n = 2.0 / (1.0 - 0.9 * square.clamp(0.0, 1.0));
    let mut r = Rows::new(AROUND);
    for j in 0..=2 * HALF {
        let a = FRAC_PI_2 * (j as f64 / HALF as f64 - 1.0);
        if j == 0 || j == 2 * HALF {
            r.point(DVec3::Y * h.y * a.sin());
            continue;
        }
        r.ring(|t| {
            let (x, z) = (t.cos(), -t.sin());
            let k = a.cos() / (x.abs().powf(n) + z.abs().powf(n)).powf(1.0 / n);
            DVec3::new(x * k, a.sin(), z * k) * h
        });
    }
    for j in 0..2 * HALF {
        let tag = if j < HALF { "bottom" } else { "top" };
        r.strip(j, j + 1, 0.0, 0.0, tag);
    }
    let mut m = r.mesh;
    for f in &mut m.faces {
        let uv = |i: &u32| {
            let p = m.positions[*i as usize];
            [(p[0] / size.x + 0.5) as f32, (p[2] / size.z + 0.5) as f32]
        };
        f.uvs = f.indices.iter().map(uv).collect();
    }
    m
}

/// A tube, and the given point nearest to where it folds into itself, if it does.
#[derive(Debug)]
pub struct Tube {
    pub mesh: Mesh,
    pub folds_at: Option<usize>,
}

/// Round tube of `sides` along the curve through `path`, with a radius for every point.
/// Tagged `side`, and `start` and `end` for the ends: half balls when `round` (reaching a
/// radius past the path), else flat. An end of radius 0 is a point.
pub fn tube(
    path: &[[f64; 3]],
    radii: &[f64],
    smooth: bool,
    steps: u32,
    sides: u32,
    round: bool,
) -> Result<Tube, SweepError> {
    let points: Vec<DVec3> = path.iter().map(|p| DVec3::from_array(*p)).collect();
    let Some(c) = (points.len() > 1)
        .then(|| curve(&points, smooth, steps, false))
        .flatten()
    else {
        return fail("path", "give at least two different points");
    };
    let k = c.samples.len();
    let spans = if c.closed { k } else { k - 1 };
    let at = |i: usize| c.samples[i % k].p;
    // Radii follow the same kind of curve, but never pass beyond the two they lie between.
    let last = radii.len() - 1;
    let radius: Vec<f64> = c
        .samples
        .iter()
        .map(|s| {
            let i = (s.at.floor() as usize).min(last);
            let t = s.at - i as f64;
            let (a, b) = (radii[i], radii[(i + 1).min(last)]);
            if !smooth {
                return a + (b - a) * t;
            }
            let before = if i > 0 { radii[i - 1] } else { a };
            let after = radii[(i + 2).min(last)];
            let (m1, m2) = ((b - before) * 0.5, (after - a) * 0.5);
            let (t2, t3) = (t * t, t * t * t);
            let r = a * (2.0 * t3 - 3.0 * t2 + 1.0)
                + m1 * (t3 - 2.0 * t2 + t)
                + b * (3.0 * t2 - 2.0 * t3)
                + m2 * (t3 - t2);
            r.clamp(a.min(b), a.max(b))
        })
        .collect();
    for (i, r) in radius.iter().enumerate() {
        if *r <= 0.0 && (c.closed || (i != 0 && i != k - 1)) {
            return fail(
                "radius",
                format!(
                    "the radius is 0 near point {}; only the two ends may be points",
                    c.samples[i].at.round()
                ),
            );
        }
    }
    let dirs: Vec<DVec3> = (0..spans)
        .map(|i| (at(i + 1) - at(i)).normalize_or_zero())
        .collect();
    let din = |i: usize| match i {
        0 if c.closed => dirs[spans - 1],
        0 => dirs[0],
        _ => dirs[i - 1],
    };
    let dout = |i: usize| dirs[i.min(spans - 1)];
    let mut tangents = Vec::with_capacity(k);
    for i in 0..k {
        let t = din(i) + dout(i);
        if t.length() < 0.05 {
            return fail(
                "path",
                format!(
                    "the path doubles back on itself at point {}",
                    c.samples[i].at.round()
                ),
            );
        }
        tangents.push(t.normalize());
    }
    // Rotation-minimising frames (double reflection), so the section does not twist.
    let carry = |i: usize, j: usize, n: DVec3| {
        let v = at(j) - at(i);
        let c1 = v.length_squared().max(1e-300);
        let n = n - v * (2.0 / c1 * v.dot(n));
        let t = tangents[i] - v * (2.0 / c1 * v.dot(tangents[i]));
        let v = tangents[j] - t;
        let c2 = v.length_squared();
        let n = if c2 > 1e-24 {
            n - v * (2.0 / c2 * v.dot(n))
        } else {
            n
        };
        (n - tangents[j] * n.dot(tangents[j])).normalize()
    };
    let mut normals = vec![tangents[0].any_orthonormal_vector()];
    for i in 1..k {
        normals.push(carry(i - 1, i, normals[i - 1]));
    }
    if c.closed {
        // Spread the leftover turn over the loop so the ends meet.
        let end = carry(k - 1, 0, normals[k - 1]);
        let turn = f64::atan2(tangents[0].dot(end.cross(normals[0])), end.dot(normals[0]));
        for i in 0..k {
            let q = glam::DQuat::from_axis_angle(tangents[i], turn * i as f64 / k as f64);
            normals[i] = q * normals[i];
        }
    }
    let n = sides.max(3) as usize;
    let mut r = Rows::new(n);
    let section = |i: usize, a: f64| {
        let (nn, b) = (normals[i], tangents[i].cross(normals[i]));
        nn * a.cos() + b * a.sin()
    };
    // Half balls: rings from the pole towards the path.
    let caps = (n as u32).div_ceil(4).max(2) as usize;
    let ball = |r: &mut Rows, i: usize, sign: f64, j: usize| {
        let (s, co) = (FRAC_PI_2 * j as f64 / caps as f64).sin_cos();
        let c = at(i) + tangents[i] * (sign * radius[i] * co);
        if j == 0 {
            r.point(c);
        } else {
            r.ring(|a| c + section(i, a) * (radius[i] * s));
        }
    };
    let rounded = |i: usize| round && !c.closed && radius[i] > 0.0;
    if rounded(0) {
        (0..caps).for_each(|j| ball(&mut r, 0, -1.0, j));
    }
    let first = r.rows.len();
    for i in 0..k {
        if radius[i] == 0.0 {
            r.point(at(i));
            continue;
        }
        // At a bend the section lies in the bisecting plane, stretched to keep its width.
        let bend = (dout(i) - din(i)).normalize_or_zero();
        let stretch = (1.0 / tangents[i].dot(dout(i)).max(0.4)) - 1.0;
        r.ring(|a| {
            let o = section(i, a) * radius[i];
            at(i) + o + bend * (o.dot(bend) * stretch)
        });
    }
    let end = r.rows.len();
    if rounded(k - 1) {
        (0..caps).rev().for_each(|j| ball(&mut r, k - 1, 1.0, j));
    }
    let v = heights(|i| (at(i + 1) - at(i)).length(), spans);
    for j in 1..=first {
        r.strip(j - 1, j, 1.0, 1.0, "start");
    }
    let mut folds_at = None;
    for i in 0..spans {
        let (a, b) = (first + i, first + (i + 1) % k);
        r.strip(a, b, v[i], v[i + 1], "side");
        let ((ra, ring_a), (rb, ring_b)) = (r.rows[a], r.rows[b]);
        let pos = |v: u32| DVec3::from_array(r.mesh.positions[v as usize]);
        if folds_at.is_none()
            && ring_a
            && ring_b
            && (0..n as u32).any(|s| (pos(rb + s) - pos(ra + s)).dot(dirs[i]) < 0.0)
        {
            folds_at = Some(c.samples[i].at.round() as usize);
        }
    }
    for j in end..r.rows.len() {
        r.strip(j - 1, j, 0.0, 0.0, "end");
    }
    if !c.closed {
        if !rounded(0) {
            r.cap(0, true, Some("start"));
        }
        if !rounded(k - 1) {
            r.cap(r.rows.len() - 1, false, Some("end"));
        }
    }
    Ok(Tube {
        mesh: r.mesh,
        folds_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn solid(m: &Mesh) -> f64 {
        let t = m.topology();
        assert!(t.closed_manifold, "{t:?}");
        m.volume()
    }

    fn near(a: f64, b: f64, rel: f64) {
        assert!((a - b).abs() <= rel * b.abs(), "{a} is not close to {b}");
    }

    #[test]
    fn straight_outlines_match_cylinders_and_cones() {
        let m = lathe(&[[0.5, 0.0], [0.5, 1.0]], None, false, 8, 96).unwrap();
        near(solid(&m), PI * 0.25, 0.002);
        assert_eq!(m.tags(), ["bottom", "side", "top"]);
        let top = m.faces.iter().position(|f| f.tag.as_deref() == Some("top"));
        assert!(m.face_normal(top.unwrap()).y > 0.99);
        let m = lathe(&[[0.5, 0.0], [0.0, 1.0]], None, false, 8, 96).unwrap();
        near(solid(&m), PI * 0.25 / 3.0, 0.002);
        // Drawn from the top down it is the same shape, and still faces outwards.
        let m = lathe(&[[0.0, 1.0], [0.5, 0.0]], None, false, 8, 96).unwrap();
        near(solid(&m), PI * 0.25 / 3.0, 0.002);
    }

    #[test]
    fn smooth_ends_on_the_axis_are_round() {
        // Five points of a half circle give a ball, not a spindle.
        let p: Vec<[f64; 2]> = (0..5)
            .map(|i| {
                let a = PI * i as f64 / 4.0 - FRAC_PI_2;
                [if i % 4 == 0 { 0.0 } else { a.cos() }, a.sin()]
            })
            .collect();
        let m = lathe(&p, None, true, 12, 96).unwrap();
        near(solid(&m), 4.0 / 3.0 * PI, 0.005);
        for v in &m.positions {
            near(DVec3::from_array(*v).length(), 1.0, 0.001);
        }
    }

    #[test]
    fn a_small_rounded_corner_leaves_the_floor_flat() {
        let mug = [
            [0.0, 0.0],
            [0.05, 0.0],
            [0.06, 0.01],
            [0.062, 0.06],
            [0.06, 0.13],
        ];
        let m = lathe(&mug, Some(0.006), true, 8, 48).unwrap();
        assert!(m.local_bounds().min.y > -1e-12, "{:?}", m.local_bounds());
    }

    #[test]
    fn a_floor_run_never_dips() {
        let p = [
            [0.0, 0.3, 0.0],
            [0.05, 0.1, 0.0],
            [0.15, 0.0, 0.0],
            [0.6, 0.0, 0.2],
            [1.2, 0.0, 0.0],
            [1.3, 0.05, 0.0],
        ];
        // A steep fall that ends close above the floor.
        let steep = [
            [0.0, 0.08, 0.0],
            [0.0, 0.03, 0.05],
            [0.0, 0.007, 0.1],
            [0.0, 0.0008, 0.17],
            [0.0, 0.0, 0.25],
            [0.0, 0.0, 0.4],
            [0.0, 0.0, 0.6],
        ];
        for q in curve(&steep.map(DVec3::from_array), true, 32, false)
            .unwrap()
            .samples
        {
            assert!(q.p.y > -1e-12, "{q:?}");
        }
        let points: Vec<DVec3> = p.iter().map(|q| DVec3::from_array(*q)).collect();
        let c = curve(&points, true, 16, false).unwrap();
        for s in &c.samples {
            assert!(s.p.y > -1e-12, "{s:?}");
        }
    }

    #[test]
    fn rims_are_level_and_heights_as_drawn() {
        for p in [
            vec![[0.09, 0.0], [0.07, 0.05], [0.05, 0.1]],
            vec![[0.0, 0.0], [0.05, 0.01], [0.07, 0.05], [0.12, 0.09]],
            vec![[0.05, 0.0], [0.08, 0.05], [0.06, 0.1]],
        ] {
            let m = lathe(&p, Some(0.004), true, 8, 48).unwrap();
            solid(&m);
            let b = m.local_bounds();
            assert!(
                b.min.y > -1e-4 && (b.max.y - p[p.len() - 1][1]).abs() < 1e-9,
                "{b:?}"
            );
            for (i, f) in m.faces.iter().enumerate() {
                if f.tag.as_deref() == Some("rim") {
                    let y = m.face_normal(i).y;
                    assert!(y.abs() > 0.999, "{p:?}: {y}");
                }
            }
        }
    }

    #[test]
    fn cushions_have_their_size() {
        let ball = cushion(DVec3::splat(2.0), 0.0);
        near(solid(&ball), 4.0 / 3.0 * PI, 0.01);
        let size = DVec3::new(0.5, 0.15, 0.4);
        let mut last = 0.0;
        for q in [0.0, 0.6, 1.0] {
            let m = cushion(size, q);
            let v = solid(&m);
            assert!(v > last && v < size.x * size.y * size.z);
            last = v;
            let b = m.local_bounds();
            assert!((b.max - b.min - size).abs().max_element() < 1e-9);
            assert!((b.max + b.min).abs().max_element() < 1e-9);
        }
        assert_eq!(cushion(size, 0.6).tags(), ["bottom", "top"]);
    }

    #[test]
    fn walls_hollow_a_shape_out() {
        // A cup: flat floor, sharp corner, straight side.
        let cup = [[0.0, 0.0], [0.5, 0.0], [0.5, 0.0], [0.5, 1.0], [0.5, 1.0]];
        let m = lathe(&cup, Some(0.1), true, 8, 96).unwrap();
        near(solid(&m), PI * (0.25 - 0.16 * 0.9), 0.002);
        assert_eq!(m.tags(), ["inside", "outside", "rim"]);
        assert_eq!(m.topology().genus, Some(0));
        // A lamp shade is open at both ends: one hole through it.
        let m = lathe(&[[0.5, 0.0], [0.5, 1.0]], Some(0.1), true, 8, 96).unwrap();
        near(solid(&m), PI * (0.25 - 0.16), 0.002);
        assert_eq!(m.topology().genus, Some(1));
        // A bell: on the axis at the top.
        let m = lathe(
            &[[0.5, 0.0], [0.4, 0.4], [0.0, 0.6]],
            Some(0.02),
            true,
            8,
            48,
        )
        .unwrap();
        assert!(solid(&m) > 0.0 && m.topology().genus == Some(0));
        // Every inside point keeps the wall's distance from the outside, tight bends included.
        let vase = [[0.0, 0.0], [0.3, 0.02], [0.4, 0.4], [0.12, 0.8], [0.2, 1.0]];
        let m = lathe(&vase, Some(0.03), true, 10, 48).unwrap();
        solid(&m);
        assert_eq!(
            lathe(&vase, Some(0.5), true, 8, 48).unwrap_err().field,
            "wall"
        );
    }

    #[test]
    fn a_closed_outline_is_a_ring() {
        let p = [[1.2, 0.0], [1.0, 0.2], [0.8, 0.0], [1.0, -0.2], [1.2, 0.0]];
        let m = lathe(&p, None, true, 12, 96).unwrap();
        near(solid(&m), 2.0 * PI * PI * 0.04, 0.01);
        assert_eq!(m.topology().genus, Some(1));
    }

    #[test]
    fn bad_outlines_say_where() {
        let e = lathe(&[[0.0, 0.0], [-1.0, 1.0]], None, true, 8, 8).unwrap_err();
        assert!(e.message.contains("point 1"), "{e:?}");
        let e = lathe(&[[1.0, 0.0], [0.0, 1.0], [1.0, 2.0]], None, true, 8, 8).unwrap_err();
        assert!(e.message.contains("axis near point 1"), "{e:?}");
        let x = [[1.0, 0.0], [2.0, 1.0], [2.0, 0.0], [1.0, 1.0]];
        let e = lathe(&x, None, false, 8, 8).unwrap_err();
        assert!(e.message.contains("crosses itself"), "{e:?}");
        assert!(lathe(&[[1.0, 0.0]], None, true, 8, 8).is_err());
        assert!(lathe(&[[1.0, 0.0], [1.0, 0.0]], None, true, 8, 8).is_err());
    }

    #[test]
    fn tubes_measure_right() {
        let line = [[0.0, 0.0, 0.0], [0.0, 0.0, 2.0]];
        let flat = tube(&line, &[0.1, 0.1], true, 8, 64, false).unwrap();
        near(solid(&flat.mesh), PI * 0.01 * 2.0, 0.003);
        assert_eq!(flat.mesh.tags(), ["end", "side", "start"]);
        let round = tube(&line, &[0.1, 0.1], true, 8, 64, true).unwrap();
        near(
            solid(&round.mesh),
            PI * 0.02 + 4.0 / 3.0 * PI * 0.001,
            0.005,
        );
        near(round.mesh.local_bounds().max.z, 2.1, 1e-9);
        let spike = tube(&line, &[0.1, 0.0], false, 8, 64, true).unwrap();
        near(
            solid(&spike.mesh),
            PI * 0.02 / 3.0 + 2.0 / 3.0 * PI * 0.001,
            0.005,
        );
    }

    #[test]
    fn three_points_make_an_arc() {
        let arc = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]];
        let t = tube(&arc, &[0.05; 3], true, 16, 32, false).unwrap();
        near(solid(&t.mesh), PI * PI * 0.0025, 0.01);
        for v in &t.mesh.positions {
            let p = DVec3::from_array(*v);
            let r = (p.truncate().length() - 1.0).hypot(p.z);
            assert!(r < 0.052, "{p} is {r} from the arc");
        }
    }

    #[test]
    fn a_sharp_bend_keeps_its_width() {
        let l = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        let t = tube(&l, &[0.1; 3], false, 8, 64, false).unwrap();
        near(solid(&t.mesh), PI * 0.01 * 2.0, 0.003);
        assert_eq!(t.folds_at, None);
    }

    #[test]
    fn closed_paths_make_rings_without_a_twist_or_seam() {
        // A wavy loop, which leaves a turn to spread out.
        let p: Vec<[f64; 3]> = (0..=12)
            .map(|i| {
                let a = TAU * (i % 12) as f64 / 12.0;
                [a.cos(), 0.3 * (2.0 * a).sin(), a.sin()]
            })
            .collect();
        let t = tube(&p, &[0.1; 13], true, 8, 16, true).unwrap();
        assert_eq!(t.folds_at, None);
        solid(&t.mesh);
        assert_eq!(t.mesh.topology().genus, Some(1));
        // Quads stay close to rectangular, also where the loop closes.
        for f in &t.mesh.faces {
            let p = |k: usize| DVec3::from_array(t.mesh.positions[f.indices[k] as usize]);
            let c = (p(1) - p(0)).normalize().dot((p(3) - p(0)).normalize());
            assert!(c.abs() < 0.5, "skewed face {c}");
        }
    }

    #[test]
    fn folds_and_bad_paths_are_reported() {
        let hairpin = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.1, 0.0],
            [0.0, 0.1, 0.0],
        ];
        let t = tube(&hairpin, &[0.2; 4], true, 8, 16, true).unwrap();
        assert!(matches!(t.folds_at, Some(1 | 2)), "{:?}", t.folds_at);
        let back = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
        assert!(tube(&back, &[0.1; 3], false, 8, 16, true).is_err());
        let l = [[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
        let e = tube(&l, &[0.1, 0.0, 0.1], true, 8, 16, true).unwrap_err();
        assert_eq!(e.field, "radius");
    }
}

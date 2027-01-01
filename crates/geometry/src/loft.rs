//! One surface through several outlines: hulls, bottles, car bodies, handles.

use crate::sweep::{crossing, outline, outline_open};
use crate::{Face, Mesh};
use glam::{DQuat, DVec2, DVec3};

/// What an outline is before it stands anywhere.
pub enum Shape<'a> {
    /// Full width and height; `round` from 0, a rectangle, to 1, an ellipse.
    Size { size: DVec2, round: f64 },
    /// Corner points.
    Points(&'a [[f64; 2]]),
}

pub struct Section<'a> {
    pub at: DVec3,
    pub shape: Shape<'a>,
    /// What the outline faces; along the way when left out.
    pub facing: Option<DVec3>,
    pub turn_deg: f64,
    /// An edge goes round here.
    pub sharp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cap {
    Flat,
    Round,
    Open,
}

pub struct Loft<'a> {
    pub sections: Vec<Section<'a>>,
    /// Ring: the last outline joins the first.
    pub closed: bool,
    /// The outlines are lines, not loops: a sheet.
    pub sheet: bool,
    pub smooth_outline: bool,
    pub up: Option<DVec3>,
    /// Rows between two sections.
    pub steps: usize,
    /// Points around, where the outlines do not tell.
    pub sides: usize,
    pub start: Cap,
    pub end: Cap,
}

/// What is wrong with a request, and with which part of it.
#[derive(Debug, Clone, PartialEq)]
pub struct LoftError {
    pub field: String,
    pub message: String,
}

fn fail<T>(field: impl Into<String>, message: impl Into<String>) -> Result<T, LoftError> {
    Err(LoftError {
        field: field.into(),
        message: message.into(),
    })
}

/// A rounded rectangle around the middle, from its right counter-clockwise, `n` points (a
/// multiple of 8): every outline of this kind has its corners at the same places.
fn rounded(size: DVec2, round: f64, n: usize) -> Vec<DVec2> {
    let half = size / 2.0;
    let arc = half * round;
    let straight = half - arc;
    // Up from the right to the corner's middle, then left to the top.
    let quarter = n / 4;
    let point = |k: usize| -> DVec2 {
        let t = k as f64 / quarter as f64;
        let bow = |a: f64| straight + arc * DVec2::new(a.cos(), a.sin());
        let eighth = std::f64::consts::FRAC_PI_4;
        // The part of each half that is straight, by its length.
        let (flat, side) = if t <= 0.5 {
            (straight.y, t * 2.0)
        } else {
            (straight.x, (1.0 - t) * 2.0)
        };
        let bent = (arc.x + arc.y) / 2.0 * eighth;
        let all = flat + bent;
        if all <= 0.0 {
            return DVec2::ZERO;
        }
        let s = side * all;
        let (along, angle) = if s < flat {
            (s, 0.0)
        } else {
            (flat, (s - flat) / bent.max(1e-300) * eighth)
        };
        match (t <= 0.5, s < flat) {
            (true, true) => DVec2::new(half.x, along),
            (true, false) => bow(angle),
            (false, true) => DVec2::new(along, half.y),
            (false, false) => bow(2.0 * eighth - angle),
        }
    };
    let first: Vec<DVec2> = (0..quarter).map(point).collect();
    let mut all = Vec::with_capacity(n);
    for turn in 0..4 {
        for (k, p) in first.iter().enumerate() {
            // The other quarters are mirrored, and so are walked backwards every other time.
            let q = if turn % 2 == 1 {
                point(quarter - k)
            } else {
                *p
            };
            all.push(match turn {
                0 => q,
                1 => DVec2::new(-q.x, q.y),
                2 => -q,
                _ => DVec2::new(q.x, -q.y),
            });
        }
    }
    all
}

/// `n` points evenly along a line or loop; its own corners keep their place.
fn again(line: &[DVec2], n: usize, sheet: bool) -> Vec<DVec2> {
    let m = line.len();
    let pieces = if sheet { m - 1 } else { m };
    // A loop starts where a ray to the right from its middle leaves it.
    let (mut first, mut part) = (0, 0.0);
    if !sheet {
        let (lo, hi) = bounds(line);
        let middle = (lo + hi) / 2.0;
        let mut far = f64::NEG_INFINITY;
        for i in 0..m {
            let (a, b) = (line[i] - middle, line[(i + 1) % m] - middle);
            if (a.y <= 0.0) != (b.y <= 0.0) {
                let t = a.y / (a.y - b.y);
                let x = a.x + (b.x - a.x) * t;
                if x > far {
                    (far, first, part) = (x, i, t);
                }
            }
        }
    }
    let mut ring: Vec<DVec2> = vec![line[first].lerp(line[(first + 1) % m], part)];
    ring.extend((1..=pieces).map(|k| line[(first + k) % m]));
    if !sheet {
        ring.push(ring[0]);
    } else {
        ring = line.to_vec();
    }
    let mut along = vec![0.0];
    for w in ring.windows(2) {
        along.push(along[along.len() - 1] + w[0].distance(w[1]));
    }
    let total = along[along.len() - 1].max(1e-300);
    let gaps = if sheet { n - 1 } else { n };
    let mut i = 0;
    let mut out: Vec<DVec2> = (0..n)
        .map(|k| {
            let s = total * k as f64 / gaps as f64;
            while i + 2 < along.len() && along[i + 1] < s {
                i += 1;
            }
            let t = (s - along[i]) / (along[i + 1] - along[i]).max(1e-300);
            ring[i].lerp(ring[i + 1], t.clamp(0.0, 1.0))
        })
        .collect();
    let mut taken = vec![false; n];
    for (p, s) in ring.iter().zip(&along) {
        let k = (s / total * gaps as f64).round() as usize % n.max(1);
        if !std::mem::replace(&mut taken[k], true) {
            out[k] = *p;
        }
    }
    out
}

fn bounds(line: &[DVec2]) -> (DVec2, DVec2) {
    let none = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    line.iter()
        .fold(none, |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

fn area(line: &[DVec2]) -> f64 {
    let n = line.len();
    let all = (0..n).map(|i| line[i].perp_dot(line[(i + 1) % n]));
    all.sum::<f64>() / 2.0
}

/// How fast a value changes at each place, coming and going. `tame` lets it not swing beyond its
/// neighbours (Fritsch and Carlson 1980).
fn slopes(u: &[f64], v: &[f64], sharp: &[bool], ring: Option<f64>, tame: bool) -> Vec<[f64; 2]> {
    let n = v.len();
    let pieces = if ring.is_some() { n } else { n - 1 };
    let wide = |i: usize| match ring {
        Some(all) if i == n - 1 => all - u[i],
        _ => u[i + 1] - u[i],
    };
    let rise = |i: usize| (v[(i + 1) % n] - v[i]) / wide(i);
    let through = |i: usize| -> Option<f64> {
        if sharp[i] || (ring.is_none() && (i == 0 || i == n - 1)) {
            return None;
        }
        let before = (i + n - 1) % n;
        let (h, k, s, t) = (wide(before), wide(i), rise(before), rise(i));
        Some(if !tame {
            (s * k + t * h) / (h + k)
        } else if s * t <= 0.0 {
            0.0
        } else {
            let (a, b) = (2.0 * k + h, k + 2.0 * h);
            (a + b) / (a / s + b / t)
        })
    };
    let known: Vec<Option<f64>> = (0..n).map(through).collect();
    // Where it starts or ends, it does so without a bend.
    let free = |s: f64, other: Option<f64>| {
        let d = other.map_or(s, |o| 1.5 * s - 0.5 * o);
        if tame && d * s <= 0.0 {
            0.0
        } else {
            d
        }
    };
    (0..n)
        .map(|i| match known[i] {
            Some(d) => [d, d],
            None => {
                let before = (i + n - 1) % n;
                let come = if i > 0 || ring.is_some() {
                    free(rise(before), known[before])
                } else {
                    0.0
                };
                let go = if i < pieces {
                    free(rise(i), known[(i + 1) % n])
                } else {
                    0.0
                };
                [come, go]
            }
        })
        .collect()
}

/// Values at the places between, `steps` to a piece, the last one included when it is no ring.
fn between(
    u: &[f64],
    v: &[f64],
    sharp: &[bool],
    ring: Option<f64>,
    steps: usize,
    tame: bool,
) -> Vec<f64> {
    let n = v.len();
    let d = slopes(u, v, sharp, ring, tame);
    let pieces = if ring.is_some() { n } else { n - 1 };
    let mut out = Vec::with_capacity(pieces * steps + 1);
    for i in 0..pieces {
        let next = (i + 1) % n;
        let h = if next == 0 {
            ring.unwrap_or(0.0)
        } else {
            u[next]
        } - u[i];
        for k in 0..steps {
            let t = k as f64 / steps as f64;
            let (a, b) = (1.0 - t, t);
            out.push(
                v[i] * a * a * (1.0 + 2.0 * t)
                    + v[next] * b * b * (3.0 - 2.0 * t)
                    + h * a * b * (d[i][1] * a - d[next][0] * b),
            );
        }
    }
    if ring.is_none() {
        out.push(v[n - 1]);
    }
    out
}

/// Turns `up` along with the way, as little as can be.
fn carried(up: DVec3, from: DVec3, to: DVec3) -> DVec3 {
    let u = DQuat::from_rotation_arc(from, to) * up;
    (u - to * u.dot(to)).normalize_or(to.any_orthonormal_vector())
}

/// The surface, and the section near which it folds into itself, if it does.
pub fn loft(o: &Loft) -> Result<(Mesh, Option<usize>), LoftError> {
    let count = o.sections.len();
    // The outlines, all with as many points.
    let mut lines: Vec<Option<Vec<DVec2>>> = Vec::new();
    for (i, s) in o.sections.iter().enumerate() {
        let Shape::Points(points) = &s.shape else {
            lines.push(None);
            continue;
        };
        let field = format!("sections/{i}/outline");
        let mut line: Vec<DVec2> = points.iter().map(|p| DVec2::from_array(*p)).collect();
        if o.smooth_outline {
            let bent = if o.sheet {
                outline_open(&line, 6)
            } else {
                outline(&line, 6)
            };
            line = bent.unwrap_or_default();
        } else {
            line.dedup();
            if !o.sheet && line.len() > 1 && line[0] == line[line.len() - 1] {
                line.pop();
            }
        }
        if o.sheet {
            if line.len() < 2 {
                return fail(field, "give at least two different points");
            }
        } else {
            let all = area(&line);
            if line.len() < 3 || all.abs() < 1e-18 {
                return fail(field, "give at least three points around an area");
            }
            if let Some(k) = crossing(&line, true) {
                let m = format!(
                    "the outline crosses itself near [{}, {}]",
                    line[k].x, line[k].y
                );
                return fail(field, m);
            }
            if all < 0.0 {
                // The first point stays the first, as it meets the first of the others.
                line[1..].reverse();
            }
        }
        lines.push(Some(line));
    }
    let given: Vec<usize> = lines.iter().flatten().map(Vec::len).collect();
    let same = given.len() == count && given.iter().all(|n| *n == given[0]);
    let n = if same {
        given[0]
    } else {
        let most = given.iter().copied().max().unwrap_or(0).max(o.sides);
        most.div_ceil(8).max(1) * 8
    };
    let lines: Vec<Vec<DVec2>> = o
        .sections
        .iter()
        .zip(lines)
        .map(|(s, line)| match (&s.shape, line) {
            (Shape::Size { size, round }, _) => rounded(*size, *round, n),
            (_, Some(line)) if same => line,
            (_, line) => again(&line.unwrap_or_default(), n, o.sheet),
        })
        .collect();

    // Where each one looks: along the way, or as told.
    let at: Vec<DVec3> = o.sections.iter().map(|s| s.at).collect();
    let straight = {
        let d = (at[count - 1] - at[0]).normalize_or_zero();
        let wide = at.iter().map(|p| (*p - at[0]).length()).fold(0.0, f64::max);
        let off = |p: &DVec3| (*p - at[0] - d * (*p - at[0]).dot(d)).length();
        d != DVec3::ZERO && at.iter().all(|p| off(p) < 1e-6 * wide)
    };
    let sharp: Vec<bool> = o.sections.iter().map(|s| s.sharp).collect();
    let mut faces = Vec::with_capacity(count);
    for (i, s) in o.sections.iter().enumerate() {
        let step = |a: usize, b: usize| at[b % count] - at[a % count];
        let along = match s.facing {
            Some(f) => f.normalize_or_zero(),
            None if !o.closed && i == 0 => step(0, 1).normalize_or_zero(),
            None if !o.closed && i == count - 1 => step(i - 1, i).normalize_or_zero(),
            None => {
                let (a, b) = (step(i + count - 1, i), step(i, i + 1));
                // As the curve through them goes.
                let (h, k) = (a.length().max(1e-300), b.length().max(1e-300));
                (a * (k / h) + b * (h / k)).normalize_or_zero()
            }
        };
        if along == DVec3::ZERO {
            let m = "where this section looks is open: it stands where its neighbour does, or the way turns back here";
            return fail(format!("sections/{i}/at"), format!("{m}; give `facing`"));
        }
        faces.push(along);
    }
    // At the ends the way sets off as the curve does, not straight to the next one.
    if !o.closed && count > 2 && !straight {
        for (end, next) in [(0, 1), (count - 1, count - 2)] {
            if o.sections[end].facing.is_none() && !sharp[next] {
                let d = (at[1] - at[0]).normalize_or_zero();
                let d = if end == 0 {
                    d
                } else {
                    (at[end] - at[next]).normalize_or_zero()
                };
                let bent = (1.5 * d - 0.5 * faces[next]).normalize_or_zero();
                if bent.dot(d) > 0.3 {
                    faces[end] = bent;
                }
            }
        }
    }
    let up = match o.up {
        Some(u) => u.normalize_or_zero(),
        None if faces[0].y.abs() > 0.75 => DVec3::Z,
        None => DVec3::Y,
    };

    // How far apart they are, for the pace of the curves: the way of their points on average.
    let stand = |i: usize, up: DVec3| -> (DVec3, DVec3) {
        let t = faces[i];
        let u = (up - t * t.dot(up)).normalize_or(t.any_orthonormal_vector());
        (t.cross(u), u)
    };
    let mut ups = vec![up - faces[0] * up.dot(faces[0])];
    if ups[0].length() < 0.03 {
        return fail(
            "up",
            "the first section faces along `up`, which leaves open how it stands",
        );
    }
    ups[0] = ups[0].normalize();
    for i in 1..count {
        let next = match o.up {
            Some(u) => {
                let v = u - faces[i] * u.dot(faces[i]);
                if v.length() < 0.03 {
                    let m =
                        format!("section {i} faces along `up`, which leaves open how it stands");
                    return fail("up", m);
                }
                v.normalize()
            }
            None => carried(ups[i - 1], faces[i - 1], faces[i]),
        };
        ups.push(next);
    }
    let turns: Vec<f64> = o.sections.iter().map(|s| s.turn_deg.to_radians()).collect();
    let placed: Vec<Vec<DVec3>> = (0..count)
        .map(|i| {
            let (right, up) = stand(i, ups[i]);
            let (s, c) = turns[i].sin_cos();
            let put = |q: &DVec2| at[i] + right * (q.x * c - q.y * s) + up * (q.x * s + q.y * c);
            lines[i].iter().map(put).collect()
        })
        .collect();
    let apart = |a: usize, b: usize| {
        let all = placed[a].iter().zip(&placed[b]);
        let most = all.map(|(p, q)| p.distance(*q)).sum::<f64>() / n as f64;
        most.max(at[a].distance(at[b]))
    };
    let mut u = vec![0.0];
    for i in 1..count {
        let d = apart(i - 1, i);
        if d < 1e-9 {
            let m = "this section is the same as the one before";
            return fail(format!("sections/{i}"), m);
        }
        u.push(u[i - 1] + d);
    }
    let ring = o.closed.then(|| u[count - 1] + apart(count - 1, 0));
    let steps = o.steps.max(1);
    let run = |v: &[f64], tame: bool| between(&u, v, &sharp, ring, steps, tame);
    let three = |v: &[DVec3], tame: bool| -> Vec<DVec3> {
        let [x, y, z] = [0, 1, 2].map(|k| run(&v.iter().map(|p| p[k]).collect::<Vec<_>>(), tame));
        (0..x.len()).map(|i| DVec3::new(x[i], y[i], z[i])).collect()
    };
    let middles = three(&at, straight);
    let looks: Vec<DVec3> = three(&faces, false)
        .into_iter()
        .zip(0..)
        .map(|(d, i): (DVec3, usize)| d.normalize_or(faces[(i / steps).min(count - 1)]))
        .collect();
    let rows = middles.len();
    let mut stands = vec![ups[0]];
    for r in 1..rows {
        stands.push(match o.up {
            Some(_) => {
                let v = up - looks[r] * up.dot(looks[r]);
                v.normalize_or(carried(stands[r - 1], looks[r - 1], looks[r]))
            }
            None => carried(stands[r - 1], looks[r - 1], looks[r]),
        });
    }
    // Round a ring it may come back turned: that is spread along the way.
    if o.closed && o.up.is_none() {
        let back = carried(stands[rows - 1], looks[rows - 1], looks[0]);
        let off = looks[0].dot(back.cross(ups[0])).atan2(back.dot(ups[0]));
        for (r, s) in stands.iter_mut().enumerate() {
            *s = DQuat::from_axis_angle(looks[r], off * r as f64 / rows as f64) * *s;
        }
    }
    let turning = match ring {
        None => run(&turns, true),
        // The first one again at the end, by so many whole turns as bring it nearest.
        Some(all) => {
            let (first, last, whole) = (turns[0], turns[count - 1], std::f64::consts::TAU);
            let mut turns = turns.clone();
            turns.push(first + ((last - first) / whole).round() * whole);
            let (mut u, mut sharp) = (u.clone(), sharp.clone());
            u.push(all);
            sharp.push(sharp[0]);
            between(&u, &turns, &sharp, None, steps, true)
        }
    };
    let mut columns: Vec<[Vec<f64>; 2]> = Vec::with_capacity(n);
    for j in 0..n {
        columns.push([0, 1].map(|k| run(&lines.iter().map(|l| l[j][k]).collect::<Vec<_>>(), true)));
    }

    let mut m = Mesh::default();
    let mut row_at = |line: &[DVec2], r: usize, shift: f64| -> Vec<u32> {
        let (t, up) = (looks[r], stands[r]);
        let right = t.cross(up);
        let (s, c) = turning[r].sin_cos();
        let (lo, hi) = bounds(line);
        let middle = middles[r] + t * shift;
        // A section without size is one point.
        if (hi - lo).max_element() <= 0.0 {
            let (x, y) = (line[0].x, line[0].y);
            let p = middle + right * (x * c - y * s) + up * (x * s + y * c);
            m.positions.push(p.to_array());
            return vec![m.positions.len() as u32 - 1; line.len()];
        }
        line.iter()
            .map(|q| {
                let p = middle + right * (q.x * c - q.y * s) + up * (q.x * s + q.y * c);
                m.positions.push(p.to_array());
                m.positions.len() as u32 - 1
            })
            .collect()
    };
    let line_at = |r: usize| -> Vec<DVec2> {
        columns
            .iter()
            .map(|c| DVec2::new(c[0][r], c[1][r]))
            .collect()
    };
    // Rows of points with the way along them, and what the faces after them are called.
    let mut all: Vec<(Vec<u32>, f64, &str)> = Vec::new();
    let mark = |r: usize| {
        let (i, t) = (r / steps, (r % steps) as f64 / steps as f64);
        let next = u.get(i + 1).copied().or(ring).unwrap_or(u[count - 1]);
        u[i] + (next - u[i]) * t
    };
    let dome = |line: &[DVec2]| -> Vec<(Vec<DVec2>, f64)> {
        let (lo, hi) = bounds(line);
        let (middle, deep) = ((lo + hi) / 2.0, (hi - lo).min_element() / 2.0);
        const N: usize = 10;
        let at = |k: usize| std::f64::consts::FRAC_PI_2 * k as f64 / N as f64;
        (1..=N)
            .map(|k| {
                let c = if k == N { 0.0 } else { at(k).cos() };
                let small = line.iter().map(|q| middle + (*q - middle) * c);
                (small.collect(), deep * at(k).sin())
            })
            .collect()
    };
    let (first, last) = (line_at(0), line_at(rows - 1));
    let solid = !o.sheet && !o.closed;
    if solid && o.start == Cap::Round {
        for (line, deep) in dome(&first).into_iter().rev() {
            all.push((row_at(&line, 0, -deep), -deep, "start"));
        }
    }
    let begin = all.len();
    for r in 0..rows {
        all.push((row_at(&line_at(r), r, 0.0), mark(r), "side"));
    }
    let finish = all.len() - 1;
    if solid && o.end == Cap::Round {
        all[finish].2 = "end";
        for (line, deep) in dome(&last) {
            all.push((row_at(&line, rows - 1, deep), mark(rows - 1) + deep, "end"));
        }
    }
    // Pictures are laid on in metres, as wide as the outlines are on average.
    let wide = {
        let mut sums = vec![0.0; n + 1];
        for line in &lines {
            for j in 0..n {
                let d = if o.sheet && j == n - 1 {
                    0.0
                } else {
                    line[j].distance(line[(j + 1) % n])
                };
                sums[j + 1] += d / count as f64;
            }
        }
        for j in 0..n {
            sums[j + 1] += sums[j];
        }
        sums
    };
    let across = if o.sheet { n - 1 } else { n };
    let strips = if o.closed { all.len() } else { all.len() - 1 };
    for r in 0..strips {
        let (a, b) = (&all[r], &all[(r + 1) % all.len()]);
        let (va, vb) = (
            a.1 as f32,
            if r + 1 == all.len() {
                ring.unwrap_or(0.0)
            } else {
                b.1
            } as f32,
        );
        for j in 0..across {
            let k = (j + 1) % n;
            let (ua, ub) = (wide[j] as f32, wide[j + 1] as f32);
            let corners = [
                (a.0[k], [ub, va]),
                (a.0[j], [ua, va]),
                (b.0[j], [ua, vb]),
                (b.0[k], [ub, vb]),
            ];
            let mut indices: Vec<u32> = Vec::with_capacity(4);
            let mut uvs = Vec::with_capacity(4);
            for (v, uv) in corners {
                if !indices.contains(&v) {
                    indices.push(v);
                    uvs.push(uv);
                }
            }
            if indices.len() > 2 {
                m.faces.push(Face {
                    indices,
                    uvs,
                    tag: Some(a.2.into()),
                });
            }
        }
    }
    if solid {
        let sides = m.faces.len();
        let single = |row: &[u32]| row.iter().all(|v| *v == row[0]);
        let uv = |line: &[DVec2], j: usize| [line[j].x as f32, line[j].y as f32];
        if o.start != Cap::Round && !single(&all[begin].0) {
            m.faces.push(Face {
                indices: all[begin].0.clone(),
                uvs: (0..n).map(|j| uv(&first, j)).collect(),
                tag: Some("start".into()),
            });
        }
        if o.end != Cap::Round && !single(&all[finish].0) {
            m.faces.push(Face {
                indices: all[finish].0.iter().rev().copied().collect(),
                uvs: (0..n).rev().map(|j| uv(&last, j)).collect(),
                tag: Some("end".into()),
            });
        }
        outside(&mut m);
        let kept = |f: &Face| match f.tag.as_deref() {
            Some("start") => o.start != Cap::Open,
            Some("end") => o.end != Cap::Open,
            _ => true,
        };
        if m.faces.len() > sides {
            m.faces.retain(kept);
        }
    } else if !o.sheet {
        outside(&mut m);
    }

    // Rows that look along the way must not step back anywhere.
    let free = |i: usize| o.sections[i].facing.is_none();
    let mut folds = None;
    for r in 0..rows - 1 {
        let near = r / steps;
        if folds.is_none() && free(near) && free((near + 1) % count) {
            let (a, b) = (&all[begin + r].0, &all[begin + r + 1].0);
            let p = |v: u32| DVec3::from_array(m.positions[v as usize]);
            if (0..n).any(|j| (p(b[j]) - p(a[j])).dot(looks[r] + looks[r + 1]) < 0.0) {
                folds = Some(near);
            }
        }
    }
    Ok((m, folds))
}

/// Turns the faces round if they show inwards.
fn outside(m: &mut Mesh) {
    let Some(o) = m.positions.first().map(|p| DVec3::from_array(*p)) else {
        return;
    };
    let p = |v: u32| DVec3::from_array(m.positions[v as usize]) - o;
    let part = |f: &Face| -> f64 {
        let a = p(f.indices[0]);
        let fan = f.indices[1..].windows(2);
        fan.map(|w| a.dot(p(w[0]).cross(p(w[1])))).sum()
    };
    if m.faces.iter().map(part).sum::<f64>() < 0.0 {
        for f in &mut m.faces {
            f.indices.reverse();
            f.uvs.reverse();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn part(at: [f64; 3], size: [f64; 2], round: f64) -> Section<'static> {
        Section {
            at: DVec3::from_array(at),
            shape: Shape::Size {
                size: DVec2::from_array(size),
                round,
            },
            facing: None,
            turn_deg: 0.0,
            sharp: false,
        }
    }

    fn plain(sections: Vec<Section>) -> Loft {
        Loft {
            sections,
            closed: false,
            sheet: false,
            smooth_outline: false,
            up: None,
            steps: 12,
            sides: 64,
            start: Cap::Flat,
            end: Cap::Flat,
        }
    }

    fn volume(m: &Mesh) -> f64 {
        let p = |v: u32| DVec3::from_array(m.positions[v as usize]);
        let of = |f: &Face| -> f64 {
            let fan = f.indices[1..].windows(2);
            fan.map(|w| p(f.indices[0]).dot(p(w[0]).cross(p(w[1]))) / 6.0)
                .sum()
        };
        m.faces.iter().map(of).sum()
    }

    /// Every edge once each way: closed, with all faces showing the same side.
    fn tight(m: &Mesh) -> bool {
        let mut seen = std::collections::BTreeMap::new();
        for f in &m.faces {
            for (k, a) in f.indices.iter().enumerate() {
                let b = f.indices[(k + 1) % f.indices.len()];
                *seen.entry((*a, b)).or_insert(0) += 1;
            }
        }
        seen.iter()
            .all(|((a, b), n)| *n == 1 && seen.get(&(*b, *a)) == Some(&1))
    }

    fn close(a: f64, b: f64, off: f64) {
        assert!((a - b).abs() <= off * b.abs(), "{a} and {b}");
    }

    #[test]
    fn round_and_square_sections_have_their_size() {
        for (round, area) in [
            (1.0, PI / 2.0),
            (0.0, 2.0),
            (0.5, 2.0 - (1.0 - PI / 4.0) * 0.5),
        ] {
            let (m, folds) = loft(&plain(vec![
                part([0.0; 3], [2.0, 1.0], round),
                part([0.0, 3.0, 0.0], [2.0, 1.0], round),
            ]))
            .unwrap();
            assert!(tight(&m) && folds.is_none());
            close(volume(&m), area * 3.0, 0.01);
            // Width goes along X and height along Z on the way up.
            let wide = m.positions.iter().map(|p| p[0]).fold(0.0, f64::max);
            close(wide, 1.0, 1e-9);
        }
    }

    #[test]
    fn nothing_swings_beyond_the_sections() {
        let ring = |y: f64, d: f64| part([0.0, y, 0.0], [d, d], 1.0);
        let all = vec![
            ring(0.0, 0.08),
            ring(0.15, 0.08),
            ring(0.2, 0.03),
            ring(0.3, 0.03),
        ];
        let (m, _) = loft(&plain(all)).unwrap();
        for p in &m.positions {
            let r = p[0].hypot(p[2]);
            assert!(
                r < 0.04 + 1e-9 && r > 0.015 - 1e-9 && (0.0..=0.3).contains(&p[1]),
                "{p:?}"
            );
            assert!(p[1] > 0.15 || r > 0.04 - 1e-9, "{p:?}");
        }
    }

    #[test]
    fn a_tip_and_a_dome_close_it() {
        let mut o = plain(vec![
            part([0.0; 3], [0.0, 0.0], 1.0),
            part([1.0, 0.0, 0.0], [1.0, 1.0], 1.0),
            part([3.0, 0.0, 0.0], [1.0, 1.0], 1.0),
        ]);
        o.end = Cap::Round;
        let (m, _) = loft(&o).unwrap();
        assert!(tight(&m));
        let far = m.positions.iter().map(|p| p[0]).fold(0.0, f64::max);
        close(far, 3.5, 1e-9);
        assert!(!m.faces.iter().any(|f| f.tag.as_deref() == Some("start")));
        o.end = Cap::Open;
        assert!(!tight(&loft(&o).unwrap().0));
    }

    #[test]
    fn a_ring_closes_and_a_vessel_has_an_inside() {
        let at = |i: usize| f64::from(i as u32) * PI / 4.0;
        let all =
            (0..8).map(|i| part([2.0 * at(i).cos(), 0.0, 2.0 * at(i).sin()], [0.5, 0.5], 1.0));
        let mut o = plain(all.collect());
        o.closed = true;
        let (m, folds) = loft(&o).unwrap();
        assert!(tight(&m) && folds.is_none());
        close(volume(&m), 4.0 * PI * PI / 16.0, 0.03);

        // Up on the outside, down on the inside, all of them level.
        let cup = [(0.0, 1.0), (1.0, 1.0), (1.0, 0.9), (0.1, 0.9)];
        let mut o = plain(
            cup.iter()
                .map(|(y, d)| part([0.0, *y, 0.0], [*d, *d], 1.0))
                .collect(),
        );
        for s in &mut o.sections {
            (s.facing, s.sharp) = (Some(DVec3::Y), true);
        }
        let (m, _) = loft(&o).unwrap();
        assert!(tight(&m));
        close(volume(&m), PI / 4.0 * (1.0 - 0.81 * 0.9), 0.01);
    }

    #[test]
    fn outlines_meet_point_by_point_or_by_their_length() {
        const A: [[f64; 2]; 4] = [[1.0, 0.5], [-1.0, 0.5], [-1.0, -0.5], [1.0, -0.5]];
        const B: [[f64; 2]; 5] = [
            [1.0, 0.5],
            [-1.0, 0.5],
            [-1.0, -0.5],
            [0.0, -0.5],
            [1.0, -0.5],
        ];
        let cut = |points: &'static [[f64; 2]], z: f64| Section {
            shape: Shape::Points(points),
            ..part([0.0, 0.0, z], [0.0, 0.0], 0.0)
        };
        let (m, _) = loft(&plain(vec![cut(&A, 0.0), cut(&A, -2.0)])).unwrap();
        assert_eq!(m.positions.len(), 4 * 13);
        close(volume(&m), 4.0, 1e-9);
        let (m, _) = loft(&plain(vec![cut(&A, 0.0), cut(&B, -2.0)])).unwrap();
        assert!(tight(&m));
        close(volume(&m), 4.0, 0.01);
        let round = part([0.0, 0.0, -2.0], [1.0, 1.0], 1.0);
        assert!(tight(&loft(&plain(vec![cut(&B, 0.0), round])).unwrap().0));

        let mut o = plain(vec![cut(&A, 0.0), cut(&A, 0.0)]);
        assert_eq!(loft(&o).unwrap_err().field, "sections/0/at");
        o.sections[0].facing = Some(DVec3::Z);
        o.sections[1].facing = Some(DVec3::Z);
        assert_eq!(loft(&o).unwrap_err().field, "sections/1");
    }

    #[test]
    fn a_handle_bends_from_level_to_upright() {
        let way = [
            [0.0, 0.0, 0.0],
            [0.04, 0.0, 0.0],
            [0.05, 0.05, 0.0],
            [0.04, 0.1, 0.0],
            [0.0, 0.1, 0.0],
        ];
        let (m, folds) = loft(&plain(way.map(|p| part(p, [0.012, 0.008], 1.0)).into())).unwrap();
        assert!(tight(&m) && folds.is_none(), "{folds:?}");
        // The wide side stays across the bend.
        let deep = m.positions.iter().map(|p| p[2]).fold(0.0, f64::max);
        close(deep, 0.006, 0.01);
    }
}

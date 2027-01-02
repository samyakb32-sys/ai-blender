//! Curves for geometry nodes, as the points they are drawn with.

use super::super::mesh::edge;
use super::fields::{along, flat};
use super::geo::{
    of3, steps, Attr, Lines, Net, On, ACROSS, AHEAD, MATERIAL, RADIUS, SMOOTH, TILT, UV, V,
};
use engine3d_geometry::extrude;
use glam::{DMat3, DQuat, DVec2, DVec3};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

pub fn one(p: Vec<DVec3>, closed: bool) -> Lines {
    Lines {
        n: vec![p.len()],
        closed: vec![closed],
        p,
        ..Lines::default()
    }
}

/// Between which points a place is, so far along a line from `a` to before `b`.
pub fn at_length(
    p: &[DVec3],
    (a, b): (usize, usize),
    closed: bool,
    far: f64,
) -> ((usize, usize), f64) {
    let mut left = far;
    let all = steps((a, b), closed);
    for (k, (i, j)) in all.iter().enumerate() {
        let long = p[*i].distance(p[*j]);
        if left <= long || k + 1 == all.len() {
            let t = if long > 0.0 { left / long } else { 0.0 };
            return ((*i, *j), t.clamp(0.0, 1.0));
        }
        left -= long;
    }
    ((a, a), 0.0)
}

/// Points evenly along each line that is chosen: how many, by its number and its length.
pub fn resampled(l: &Lines, many: &dyn Fn(usize, f64) -> Option<usize>) -> Lines {
    let g = super::Geo {
        lines: l.clone(),
        ..Default::default()
    };
    let (_, long) = along(&g);
    let (mut n, mut of, mut points) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        of.push(i as u32);
        let Some(k) = many(i, long[i]) else {
            n.push(b - a);
            points.extend((a..b).map(|k| (k as u32, k as u32, 0.0)));
            continue;
        };
        let k = k.clamp(1, 1_000_000);
        n.push(k);
        let parts = if l.closed[i] { k } else { k.max(2) - 1 };
        // Along once, not from the start for each.
        let all = steps((a, b), l.closed[i]);
        let (mut s, mut before) = (0, 0.0);
        for j in 0..k {
            let far = long[i] * j as f64 / parts as f64;
            let Some(mut now) = all.get(s).copied() else {
                points.push((a as u32, a as u32, 0.0));
                continue;
            };
            let mut d = l.p[now.0].distance(l.p[now.1]);
            while before + d < far && s + 1 < all.len() {
                before += d;
                s += 1;
                now = all[s];
                d = l.p[now.0].distance(l.p[now.1]);
            }
            let t = if d > 0.0 { (far - before) / d } else { 0.0 };
            points.push((now.0 as u32, now.1 as u32, t.clamp(0.0, 1.0)));
        }
    }
    l.made_of(n, &of, &points)
}

/// `cuts` more points between each two.
pub fn subdivided(l: &Lines, cuts: &dyn Fn(usize) -> usize) -> Lines {
    let (mut n, mut points) = (Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let before = points.len();
        for (p, q) in steps((a, b), l.closed[i]) {
            let c = cuts(p).min(10_000) + 1;
            points.extend((0..c).map(|k| (p as u32, q as u32, k as f64 / c as f64)));
        }
        if !l.closed[i] && b > a {
            points.push((b as u32 - 1, b as u32 - 1, 0.0));
        }
        n.push(points.len() - before);
    }
    let of: Vec<u32> = (0..l.n.len() as u32).collect();
    l.made_of(n, &of, &points)
}

pub fn reversed(l: &Lines, which: &dyn Fn(usize) -> bool) -> Lines {
    let mut points = Vec::new();
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let on = |k: usize| (k as u32, k as u32, 0.0);
        if which(i) {
            points.extend((a..b).rev().map(on));
        } else {
            points.extend((a..b).map(on));
        }
    }
    let of: Vec<u32> = (0..l.n.len() as u32).collect();
    l.made_of(l.n.clone(), &of, &points)
}

/// Only some of the lines.
pub fn kept(l: &Lines, which: &dyn Fn(usize) -> bool) -> Lines {
    let (mut n, mut of, mut points) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate().filter(|s| which(s.0)) {
        n.push(b - a);
        of.push(i as u32);
        points.extend((a..b).map(|k| (k as u32, k as u32, 0.0)));
    }
    l.made_of(n, &of, &points)
}

/// Without some of the points; lines without any are gone.
pub fn without(l: &Lines, which: &dyn Fn(usize) -> bool) -> Lines {
    let (mut n, mut of, mut points) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let before = points.len();
        let left = (a..b).filter(|k| !which(*k));
        points.extend(left.map(|k| (k as u32, k as u32, 0.0)));
        if points.len() > before {
            n.push(points.len() - before);
            of.push(i as u32);
        }
    }
    l.made_of(n, &of, &points)
}

/// Only the part from one length to another of each. `None`: all of it.
pub fn trimmed(l: &Lines, part: &dyn Fn(usize, f64) -> Option<(f64, f64)>) -> Lines {
    let g = super::Geo {
        lines: l.clone(),
        ..Default::default()
    };
    let (far, long) = along(&g);
    let (mut n, mut points, mut closed) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let before = points.len();
        let whole = |points: &mut Vec<(u32, u32, f64)>| {
            points.extend((a..b).map(|k| (k as u32, k as u32, 0.0)));
        };
        let cut = part(i, long[i]);
        closed.push(l.closed[i] && cut.is_none());
        match cut {
            None => whole(&mut points),
            Some((from, to)) => {
                let (from, to) = (from.clamp(0.0, long[i]), to.clamp(0.0, long[i]));
                let end = |far: f64| {
                    let ((p, q), t) = at_length(&l.p, (a, b), l.closed[i], far);
                    (p as u32, q as u32, t)
                };
                let small = 1e-9 * long[i].max(1e-9);
                let mut inside = |from: f64, to: f64| {
                    let on = |k: &usize| far[*k] > from + small && far[*k] < to - small;
                    points.extend((a..b).filter(on).map(|k| (k as u32, k as u32, 0.0)));
                };
                if from <= to {
                    let (s, e) = (end(from), end(to));
                    inside(from, to);
                    points.insert(before, s);
                    if to > from {
                        points.push(e);
                    }
                } else if l.closed[i] {
                    // Over where it closes.
                    let (s, e) = (end(from), end(to));
                    inside(from, f64::INFINITY);
                    inside(f64::NEG_INFINITY, to);
                    points.insert(before, s);
                    points.push(e);
                } else {
                    points.push(end(to));
                }
            }
        }
        n.push(points.len() - before);
    }
    let of: Vec<u32> = (0..l.n.len() as u32).collect();
    let mut out = l.made_of(n, &of, &points);
    out.closed = closed;
    out
}

/// Corners rounded off: by a radius at each point, with so many parts.
pub fn rounded(
    l: &Lines,
    radius: &dyn Fn(usize) -> f64,
    parts: &dyn Fn(usize) -> Option<usize>,
    limit: bool,
) -> Lines {
    let (mut n, mut points, mut places) = (Vec::new(), Vec::new(), Vec::new());
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        let (before, m) = (points.len(), b - a);
        let ring = |k: usize, by: usize| a + (k - a + by) % m;
        // How far along its sides each corner needs.
        let need = |k: usize| -> f64 {
            if m < 3 || !l.closed[i] && (k == a || k + 1 == b) {
                return 0.0;
            }
            let (p, q, r) = (l.p[ring(k, m - 1)], l.p[k], l.p[ring(k, 1)]);
            let (x, y) = ((p - q).normalize_or_zero(), (r - q).normalize_or_zero());
            let half = x.angle_between(y) / 2.0;
            match half > 1e-6 && half < TAU / 4.0 - 1e-6 {
                true => radius(k).max(0.0) / half.tan(),
                false => 0.0,
            }
        };
        let want: Vec<f64> = (a..b).map(need).collect();
        for k in a..b {
            let d = want[k - a];
            let (p, q, r) = (ring(k, m - 1), k, ring(k, 1));
            let mut share = 1.0f64;
            if limit && d > 0.0 {
                for o in [p, r] {
                    let (long, both) = (l.p[q].distance(l.p[o]), d + want[o - a]);
                    if both > long {
                        share = share.min(long / both);
                    }
                }
            }
            let d = d * share;
            if d <= 0.0 {
                points.push((k as u32, k as u32, 0.0));
                places.push(l.p[k]);
                continue;
            }
            let (x, y) = (
                (l.p[p] - l.p[q]).normalize_or_zero(),
                (l.p[r] - l.p[q]).normalize_or_zero(),
            );
            let (from, to) = (l.p[q] + x * d, l.p[q] + y * d);
            let half = x.angle_between(y) / 2.0;
            let mid = l.p[q] + (x + y).normalize_or_zero() * d / half.cos();
            let turn = (to - mid).angle_between(from - mid);
            let about = (from - mid).cross(to - mid).normalize_or_zero();
            let parts = parts(k).unwrap_or(12).clamp(1, 1000);
            for s in 0..=parts {
                let by = DQuat::from_axis_angle(
                    if about == DVec3::ZERO {
                        DVec3::Z
                    } else {
                        about
                    },
                    turn * s as f64 / parts as f64,
                );
                points.push((k as u32, k as u32, 0.0));
                places.push(mid + by * (from - mid));
            }
        }
        n.push(points.len() - before);
    }
    let of: Vec<u32> = (0..l.n.len() as u32).collect();
    let mut out = l.made_of(n, &of, &points);
    out.p = places;
    out
}

/// Around an axis, so many points.
pub fn circle(r: f64, n: usize) -> Lines {
    let at = |i: usize| (DVec2::from_angle(TAU * i as f64 / n as f64) * r).extend(0.0);
    one((0..n).map(at).collect(), true)
}

/// The middle and the radius of the circle through three points, and its normal.
pub fn through(a: DVec3, b: DVec3, c: DVec3) -> Option<(DVec3, f64, DVec3)> {
    let (x, y) = (b - a, c - a);
    let n = x.cross(y);
    let all = n.length_squared();
    (all > 1e-18).then(|| {
        let to = (n.cross(x) * y.length_squared() + y.cross(n) * x.length_squared()) / (2.0 * all);
        (a + to, to.length(), n.normalize())
    })
}

pub fn bent(four: [DVec3; 4], n: usize) -> Lines {
    let [a, b, c, d] = four;
    let at = |i: usize| {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
    };
    told(one((0..=n).map(at).collect(), false), b - a, d - c)
}

/// With the ways in which the line starts and ends.
fn told(mut l: Lines, first: DVec3, last: DVec3) -> Lines {
    let mut v = vec![V::ZERO; l.p.len()];
    (v[0], v[l.p.len() - 1]) = (of3(first), of3(last));
    l.attrs.insert(
        AHEAD.into(),
        Attr {
            on: On::Point,
            v,
            yes: false,
        },
    );
    l
}

/// With the way ahead, and if asked the one across, at every point. They go with the points from
/// then on.
pub fn marked(l: &Lines, both: bool) -> Lines {
    let (ahead, across) = l.ways();
    let mut l = l.clone();
    let mut put = |name: &str, v: Vec<DVec3>| {
        let v = v.into_iter().map(of3).collect();
        l.attrs.insert(
            name.into(),
            Attr {
                on: On::Point,
                v,
                yes: false,
            },
        );
    };
    put(AHEAD, ahead);
    if both {
        put(ACROSS, across);
    }
    l
}

pub fn bent_once([a, b, c]: [DVec3; 3], n: usize) -> Lines {
    let at = |i: usize| {
        a.lerp(b, i as f64 / n as f64)
            .lerp(b.lerp(c, i as f64 / n as f64), i as f64 / n as f64)
    };
    one((0..=n).map(at).collect(), false)
}

pub fn spiral(n: usize, turns: f64, (from, to): (f64, f64), high: f64, back: bool) -> Lines {
    let many = ((n as f64 * turns.abs()).round() as usize).clamp(1, 1_000_000);
    let at = |i: usize| {
        let t = i as f64 / many as f64;
        let a = TAU * turns * t * if back { 1.0 } else { -1.0 };
        let r = from + (to - from) * t;
        DVec3::new(r * a.cos(), r * a.sin(), high * t)
    };
    one((0..=many).map(at).collect(), false)
}

/// Joins edges end to end into lines.
pub fn of_edges(net: &Net, which: &[bool]) -> Lines {
    let (edges, _) = net.edges();
    let chosen: Vec<_> = edges
        .iter()
        .zip(which)
        .filter(|e| *e.1)
        .map(|e| *e.0)
        .collect();
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for e in &chosen {
        next.entry(e.0).or_default().push(e.1);
        next.entry(e.1).or_default().push(e.0);
    }
    let mut gone = HashSet::new();
    let mut of = Lines::default();
    let mut points = Vec::new();
    let mut walk = |from: u32, to: u32, gone: &mut HashSet<(u32, u32)>, ring: bool| {
        if !gone.insert(edge(from, to)) {
            return;
        }
        let mut row = vec![from, to];
        loop {
            let (now, all) = (row[row.len() - 1], &next[&row[row.len() - 1]]);
            if all.len() != 2 {
                break;
            }
            match all.iter().find(|q| !gone.contains(&edge(now, **q))) {
                Some(q) => {
                    gone.insert(edge(now, *q));
                    row.push(*q);
                }
                None => break,
            }
        }
        let closed = ring && row.len() > 3 && row[0] == row[row.len() - 1];
        if closed {
            row.pop();
        }
        of.n.push(row.len());
        of.closed.push(closed);
        points.extend(row);
    };
    // First those with an end or a fork, then rings.
    for e in &chosen {
        for (a, b) in [(e.0, e.1), (e.1, e.0)] {
            if next[&a].len() != 2 {
                walk(a, b, &mut gone, false);
            }
        }
    }
    for e in &chosen {
        walk(e.0, e.1, &mut gone, true);
    }
    of.p = points.iter().map(|i| net.p[*i as usize]).collect();
    for (name, a) in &net.attrs {
        if a.on == On::Point {
            let v = points.iter().map(|i| a.v[*i as usize]).collect();
            of.attrs.insert(name.clone(), Attr { v, ..a.clone() });
        }
    }
    of
}

/// A profile drawn along each line. Without one: edges.
pub fn tubes(l: &Lines, shape: Option<&Lines>, scale: Option<&[V]>, caps: bool) -> Net {
    let Some(shape) = shape else {
        let mut wires = Vec::new();
        for i in 0..l.n.len() {
            wires.extend(l.steps(i).iter().map(|s| edge(s.0 as u32, s.1 as u32)));
        }
        let points = l
            .attrs
            .iter()
            .filter(|a| a.1.on == On::Point && a.0 != AHEAD);
        return Net {
            p: l.p.clone(),
            wires,
            attrs: points.map(|(n, a)| (n.clone(), a.clone())).collect(),
            ..Net::default()
        };
    };
    let (ahead, across) = l.ways();
    let (far, long) = along(&super::Geo {
        lines: l.clone(),
        ..Default::default()
    });
    let (wide, round) = along(&super::Geo {
        lines: shape.clone(),
        ..Default::default()
    });
    let (mut out, mut wires) = (Net::default(), Vec::new());
    let (mut uv, mut smooth, mut material) = (Vec::new(), Vec::new(), Vec::new());
    // For each point the one of the line and the one of the profile.
    let mut from: Vec<(u32, u32)> = Vec::new();
    let colors = l.attrs.get(MATERIAL);
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        for (j, (c, d)) in shape.spans().into_iter().enumerate() {
            let (n, m) = (b - a, d - c);
            let start = out.p.len() as u32;
            for k in a..b {
                let t = scale.map_or(1.0, |s| super::at(s, k).x);
                let f = DMat3::from_cols(across[k], ahead[k].cross(across[k]), ahead[k]);
                for q in c..d {
                    // One point is a line of edges along the whole.
                    out.p.push(l.p[k] + f * (shape.p[q] * t));
                    from.push((k as u32, q as u32));
                }
            }
            let rows = steps((0, n), l.closed[i]);
            let sides = steps((0, m), shape.closed[j]);
            let at = |k: usize, q: usize| start + (k * m + q) as u32;
            if sides.is_empty() {
                wires.extend(rows.iter().map(|r| edge(at(r.0, 0), at(r.1, 0))));
            }
            if rows.is_empty() {
                wires.extend(sides.iter().map(|s| edge(at(0, s.0), at(0, s.1))));
            }
            let own = colors.map_or(V::ZERO, |m| super::at(&m.v, i));
            let u = |k: usize, next: bool| match next && k == 0 {
                true => 1.0,
                false => far[a + k] / long[i].max(1e-12),
            };
            let v = |q: usize, next: bool| match next && q == 0 {
                true => 1.0,
                false => wide[c + q] / round[j].max(1e-12),
            };
            for r in &rows {
                for s in &sides {
                    out.faces
                        .push(vec![at(r.0, s.0), at(r.0, s.1), at(r.1, s.1), at(r.1, s.0)]);
                    for (x, y) in [
                        (u(r.0, false), v(s.0, false)),
                        (u(r.0, false), v(s.1, true)),
                        (u(r.1, true), v(s.1, true)),
                        (u(r.1, true), v(s.0, false)),
                    ] {
                        uv.push(V::new(y, x, 0.0, 0.0));
                    }
                    smooth.push(V::ONE);
                    material.push(own);
                }
            }
            if caps && shape.closed[j] && !l.closed[i] && m > 2 && n > 0 {
                let first: Vec<u32> = (0..m).rev().map(|q| at(0, q)).collect();
                let last: Vec<u32> = (0..m).map(|q| at(n - 1, q)).collect();
                for f in [first, last] {
                    uv.extend(f.iter().map(|p| {
                        let q = from[*p as usize].1 as usize;
                        of3(flat(shape.p[q]).extend(0.0))
                    }));
                    out.faces.push(f);
                    smooth.push(V::ZERO);
                    material.push(own);
                }
            }
        }
    }
    out.wires = wires;
    let put = |on, v, yes| Attr { on, v, yes };
    out.attrs.insert(UV.into(), put(On::Corner, uv, false));
    out.attrs.insert(SMOOTH.into(), put(On::Face, smooth, true));
    out.attrs
        .insert(MATERIAL.into(), put(On::Face, material, false));
    for (l, first) in [(shape, false), (l, true)] {
        for (name, a) in &l.attrs {
            if [MATERIAL, RADIUS, TILT].contains(&name.as_str()) {
                continue;
            }
            let v = l.carried(&a.v, a.on, On::Point, a.yes);
            let pick = |p: &(u32, u32)| super::at(&v, if first { p.0 } else { p.1 } as usize);
            let v = from.iter().map(pick).collect();
            out.attrs.insert(name.clone(), put(On::Point, v, a.yes));
        }
    }
    out
}

/// Flat shapes with holes from lines that close, seen from above. With `plain` each is one face
/// where it has no holes.
pub fn filled(l: &Lines, plain: bool) -> Net {
    let mut out = Net::default();
    let mut all = Vec::new();
    for (i, (a, b)) in l.spans().into_iter().enumerate() {
        if b - a > 2 && l.closed[i] || b - a > 2 {
            let line = extrude::tidy(l.p[a..b].iter().map(|p| flat(*p)).collect());
            if line.len() > 2 {
                all.push(line);
            }
        }
    }
    for r in extrude::regions(all) {
        if plain && r.holes.is_empty() {
            let start = out.p.len() as u32;
            let mut line = r.outer.clone();
            if extrude::area2(&line) < 0.0 {
                line.reverse();
            }
            out.p.extend(line.iter().map(|p| p.extend(0.0)));
            out.faces.push((start..out.p.len() as u32).collect());
            continue;
        }
        let Ok(made) = extrude::extrude(&[r], 1.0, None) else {
            continue;
        };
        let front = made
            .faces
            .iter()
            .filter(|f| f.tag.as_deref() == Some("front"));
        let mut name: HashMap<u32, u32> = HashMap::new();
        for f in front {
            let get = |i: &u32| {
                *name.entry(*i).or_insert_with(|| {
                    let p = made.positions[*i as usize];
                    out.p.push(DVec3::new(p[0], p[1], 0.0));
                    out.p.len() as u32 - 1
                })
            };
            out.faces.push(f.indices.iter().map(get).collect());
        }
    }
    out
}

/// Which way things on a line look: ahead along it, sideways across.
pub fn turns(ahead: &[DVec3], across: &[DVec3]) -> Vec<V> {
    ahead
        .iter()
        .zip(across)
        .map(|(t, n)| {
            let m = DMat3::from_cols(*n, t.cross(*n), *t);
            V::from(DQuat::from_mat3(&m))
        })
        .collect()
}

//! Brushes that work a surface like clay: strokes laid onto it, and patterns all over it. The mesh
//! gets finer where they go.

use crate::modify::{self, nearest, Skin};
use crate::noise::{layered, noise, random};
use crate::path::Course;
use crate::{Face, Mesh};
use glam::DVec3;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brush {
    Clay,
    Crease,
    Inflate,
    Flatten,
    Smooth,
    Pinch,
    Scales,
    Pores,
    Wrinkles,
    Cracks,
    Dents,
    Lumps,
}

impl Brush {
    pub fn is_pattern(self) -> bool {
        use Brush::*;
        matches!(self, Scales | Pores | Wrinkles | Cracks | Dents | Lumps)
    }
}

pub struct Work {
    pub brush: Brush,
    /// Half the width of a stroke.
    pub size: f64,
    /// How far out (in, below 0) it goes at most.
    pub height: f64,
    /// 0 to 1, of what evens out or draws together.
    pub strength: f64,
    /// Size of one scale, pore or fold.
    pub grain: f64,
    /// Strokes get thin at both ends.
    pub taper: bool,
    /// Longest side of a triangle where the brush goes.
    pub fine: f64,
    pub seed: u64,
}

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// Stroke, point, and how far that is from the surface.
    Far(usize, usize, f64),
    /// More triangles than allowed.
    TooFine,
    TooLong,
}

/// The new points of a mesh, in order: between which two they came about, and how far along.
pub type Born = Vec<(u32, u32, f64)>;

/// A spot of a stroke on the surface.
#[derive(Clone, Copy)]
struct Spot {
    p: DVec3,
    normal: DVec3,
    /// Width there, against the full one.
    wide: f64,
    /// Metres from the start.
    along: f64,
    first: bool,
    last: bool,
}

/// Width of a thin end, against the middle.
const THIN: f64 = 0.12;
/// Most spots of all strokes.
const MAX_SPOTS: usize = 200_000;

/// Lays strokes onto the surface. No point may be farther from it than `reach`.
fn lay(m: &Mesh, paths: &[Vec<[f64; 3]>], w: &Work, reach: f64) -> Result<Vec<Spot>, Trouble> {
    let skin = Skin::new(m);
    let mut out = Vec::new();
    for (k, path) in paths.iter().enumerate() {
        for (i, p) in path.iter().enumerate() {
            let p = DVec3::from_array(*p);
            let d = skin
                .nearest(p, f64::INFINITY)
                .map_or(0.0, |s| s.0.distance(p));
            if d > reach {
                return Err(Trouble::Far(k, i, d));
            }
        }
        let course = Course::new(path, true, 16).filter(|c| c.length() > w.size * 1e-3);
        let way: Vec<DVec3> = match &course {
            None => path[..1].iter().map(|p| DVec3::from_array(*p)).collect(),
            Some(c) => {
                let n = (c.length() / (w.size * 0.25)).ceil().max(2.0);
                if n > MAX_SPOTS as f64 {
                    return Err(Trouble::TooLong);
                }
                (0..=n as usize)
                    .map(|i| c.at(c.length() * i as f64 / n))
                    .collect()
            }
        };
        if out.len() + way.len() > MAX_SPOTS {
            return Err(Trouble::TooLong);
        }
        let onto = |way: &[DVec3]| -> Vec<(DVec3, DVec3)> {
            let near = way.iter().filter_map(|p| skin.nearest(*p, f64::INFINITY));
            near.collect()
        };
        // Where facets meet it would stumble.
        let mut on = onto(&way);
        for _ in 0..3 {
            let mut even: Vec<DVec3> = on.iter().map(|s| s.0).collect();
            for _ in 0..2 {
                let old = even.clone();
                for i in 1..even.len().saturating_sub(1) {
                    even[i] = (old[i - 1] + old[i] * 2.0 + old[i + 1]) / 4.0;
                }
            }
            on = onto(&even);
        }
        let n = on.len();
        let mut along = 0.0;
        let total: f64 = on.windows(2).map(|p| p[0].0.distance(p[1].0)).sum();
        let closed = course.as_ref().is_some_and(Course::closed);
        for (i, (p, _)) in on.iter().enumerate() {
            if i > 0 {
                along += p.distance(on[i - 1].0);
            }
            // One facet's way of looking is not that of the surface.
            let from = i.saturating_sub(6);
            let near = on[from..(i + 7).min(n)].iter().enumerate();
            let normal: DVec3 = near
                .map(|(k, s)| s.1 * (7.0 - (k + from).abs_diff(i) as f64))
                .sum();
            let end = along.min(total - along) / (total * 0.3).max(w.size * 0.5);
            let thin = w.taper && !closed && total > w.size;
            out.push(Spot {
                p: *p,
                normal: normal.try_normalize().unwrap_or(on[i].1),
                wide: if thin {
                    THIN + (1.0 - THIN) * step(0.0, 1.0, end)
                } else {
                    1.0
                },
                along,
                first: i == 0,
                last: i + 1 == n,
            });
        }
    }
    Ok(out)
}

fn step(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where a point is, seen from the nearest stroke.
struct Seen {
    /// The spot of the stroke right by it.
    foot: DVec3,
    normal: DVec3,
    /// The way of the stroke, or zero for a dab.
    way: DVec3,
    wide: f64,
    along: f64,
    /// Of the full width there: 0 on the line, 1 at its border.
    off: f64,
    spot: usize,
}

/// How much of the brush a point gets, and where it is seen from its stroke.
type Hit = (f64, Option<Seen>);

struct Lines<'a> {
    spots: &'a [Spot],
    cells: HashMap<[i64; 3], Vec<u32>>,
    size: f64,
}

fn cell(p: DVec3, size: f64) -> [i64; 3] {
    (p / size).floor().to_array().map(|v| v as i64)
}

impl<'a> Lines<'a> {
    fn new(spots: &'a [Spot], size: f64) -> Lines<'a> {
        let mut cells: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for (i, s) in spots.iter().enumerate() {
            cells.entry(cell(s.p, size)).or_default().push(i as u32);
        }
        Lines { spots, cells, size }
    }

    fn around(&self, lo: DVec3, hi: DVec3) -> impl Iterator<Item = usize> + '_ {
        let (a, b) = (cell(lo, self.size), cell(hi, self.size));
        let count = (0..3).map(|k| (b[k] - a[k] + 1) as f64).product::<f64>();
        let few = count <= self.spots.len() as f64;
        let all = (!few).then_some(0..self.spots.len());
        let own = few.then(|| {
            (a[0]..=b[0])
                .flat_map(move |x| {
                    (a[1]..=b[1]).flat_map(move |y| (a[2]..=b[2]).map(move |z| [x, y, z]))
                })
                .filter_map(|c| self.cells.get(&c))
                .flatten()
                .map(|i| *i as usize)
        });
        all.into_iter().flatten().chain(own.into_iter().flatten())
    }

    /// Whether the brush touches this triangle.
    fn touches(&self, t: [DVec3; 3]) -> bool {
        let r = DVec3::splat(self.size);
        let (lo, hi) = (t[0].min(t[1]).min(t[2]) - r, t[0].max(t[1]).max(t[2]) + r);
        // Spots lie a quarter of the size apart.
        let r2 = (self.size * 1.02).powi(2);
        self.around(lo, hi)
            .any(|i| nearest(self.spots[i].p, t).distance_squared(self.spots[i].p) <= r2)
    }

    fn see(&self, p: DVec3) -> Option<Seen> {
        let r = DVec3::splat(self.size);
        let d2 = |i: usize| self.spots[i].p.distance_squared(p);
        let best = self
            .around(p - r, p + r)
            .min_by(|a, b| d2(*a).total_cmp(&d2(*b)).then(a.cmp(b)))?;
        let s = &self.spots[best];
        let mut seen = Seen {
            foot: s.p,
            normal: s.normal,
            way: DVec3::ZERO,
            wide: s.wide,
            along: s.along,
            off: d2(best).sqrt(),
            spot: best,
        };
        let before = (!s.first).then(|| best - 1);
        let after = (!s.last).then_some(best);
        for i in [before, after].into_iter().flatten() {
            let (a, b) = (&self.spots[i], &self.spots[i + 1]);
            let d = b.p - a.p;
            if d.length_squared() == 0.0 {
                continue;
            }
            let t = ((p - a.p).dot(d) / d.length_squared()).clamp(0.0, 1.0);
            let foot = a.p + d * t;
            if seen.way == DVec3::ZERO {
                seen.way = d.normalize();
            }
            if foot.distance(p) < seen.off {
                seen = Seen {
                    foot,
                    normal: a.normal.lerp(b.normal, t).normalize_or(a.normal),
                    way: d.normalize(),
                    wide: a.wide + (b.wide - a.wide) * t,
                    along: a.along + (b.along - a.along) * t,
                    off: foot.distance(p),
                    spot: best,
                };
            }
        }
        seen.off /= self.size * seen.wide;
        (seen.off < 1.0).then_some(seen)
    }
}

/// Splits triangles where the brush goes until no side is longer than `fine`.
fn refine(
    m: &mut Mesh,
    free: &mut Vec<bool>,
    near: Option<&(dyn Fn([DVec3; 3]) -> bool + Sync)>,
    (fine, most): (f64, usize),
    born: &mut Born,
) -> Result<(), Trouble> {
    // A flat face of a low-poly thing stays flat.
    let round = m.smooth_deg.is_none_or(|d| d > 0.0);
    // Which triangles are known to be out of reach.
    let mut done = vec![false; m.faces.len()];
    for _ in 0..64 {
        let at = |i: u32| DVec3::from_array(m.positions[i as usize]);
        let sides = |f: &Face| [0, 1, 2].map(|k| (f.indices[k], f.indices[(k + 1) % 3]));
        let long = |(a, b): (u32, u32)| at(a).distance(at(b));
        let mut split: HashMap<(u32, u32), u32> = HashMap::new();
        let key = |(a, b): (u32, u32)| (a.min(b), a.max(b));
        let wanted: Vec<bool> = crate::par::map(m.faces.len(), |i| {
            let f = &m.faces[i];
            free[i]
                && !done[i]
                && sides(f).into_iter().any(|e| long(e) > fine)
                && near.is_none_or(|near| near([0, 1, 2].map(|k| at(f.indices[k]))))
        });
        for (i, f) in m.faces.iter().enumerate() {
            if !wanted[i] {
                done[i] = true;
                continue;
            }
            let l = sides(f).map(long);
            let most = l[0].max(l[1]).max(l[2]);
            for (e, l) in sides(f).into_iter().zip(l) {
                if l > fine && l >= most * 0.6 {
                    split.insert(key(e), u32::MAX);
                }
            }
        }
        if split.is_empty() {
            return Ok(());
        }
        // Where a side is cut, the longest is too, or slivers come about.
        loop {
            let mut more = Vec::new();
            for f in &m.faces {
                let s = sides(f);
                if s.iter().any(|e| split.contains_key(&key(*e))) {
                    let l = s.map(long);
                    let k = (0..3).fold(0, |a, k| if l[k] > l[a] { k } else { a });
                    let cut = (0..3).filter(|k| split.contains_key(&key(s[*k])));
                    let longest = cut.map(|k| l[k]).fold(0.0, f64::max);
                    if l[k] > longest * 1.2 {
                        more.push(key(s[k]));
                    }
                }
            }
            if more.is_empty() {
                break;
            }
            split.extend(more.into_iter().map(|e| (e, u32::MAX)));
        }
        if m.faces.len() + split.len() * 2 > most {
            return Err(Trouble::TooFine);
        }
        let normals = if round {
            modify::normals(m)
        } else {
            Vec::new()
        };
        let mut sharp = vec![!round; m.positions.len()];
        if round {
            for (i, f) in m.faces.iter().enumerate() {
                let n = m.face_normal(i);
                for k in &f.indices {
                    sharp[*k as usize] |= n.dot(normals[*k as usize]) < 0.82;
                }
            }
        }
        let mut order: Vec<(u32, u32)> = split.keys().copied().collect();
        order.sort_unstable();
        for e in order {
            let (a, b) = (e.0 as usize, e.1 as usize);
            let (p, q) = (at_of(m, a), at_of(m, b));
            let mut mid = (p + q) * 0.5;
            if !sharp[a] && !sharp[b] {
                // The middle of the curve that leaves both ends along the surface.
                let d = q - p;
                let by = (normals[b] * d.dot(normals[b]) - normals[a] * d.dot(normals[a])) / 8.0;
                mid += by.clamp_length_max(d.length() * 0.1);
            }
            m.positions.push(mid.to_array());
            if !m.colors.is_empty() {
                let (a, b) = (m.colors[a], m.colors[b]);
                m.colors.push([0, 1, 2].map(|k| (a[k] + b[k]) * 0.5));
            }
            split.insert(e, m.positions.len() as u32 - 1);
            born.push((e.0, e.1, 0.5));
        }
        divide(m, free, &mut done, &split);
    }
    Ok(())
}

/// Cuts the triangles at the points put into their sides.
fn divide(
    m: &mut Mesh,
    free: &mut Vec<bool>,
    done: &mut Vec<bool>,
    split: &HashMap<(u32, u32), u32>,
) {
    let old = std::mem::take(&mut m.faces);
    let (old_free, old_done) = (std::mem::take(free), std::mem::take(done));
    for (i, f) in old.into_iter().enumerate() {
        let side = |k: usize| (f.indices[k], f.indices[(k + 1) % 3]);
        let mids = [0, 1, 2].map(|k| {
            let (a, b) = side(k);
            split.get(&(a.min(b), a.max(b))).copied()
        });
        let pieces = cut(m, f, mids);
        let whole = pieces.len() == 1;
        for p in pieces {
            m.faces.push(p);
            free.push(old_free[i]);
            done.push(whole && old_done[i]);
        }
    }
}

/// Gives the mesh sides right along the strokes, so that a fold there is clean.
fn follow(m: &mut Mesh, free: &mut Vec<bool>, lines: &Lines, fine: f64, born: &mut Born) {
    // How far each point near a line lies to the side of it.
    let place = |p: [f64; 3]| {
        let p = DVec3::from_array(p);
        let s = lines.see(p)?;
        let d = p - s.foot;
        let side = d.dot(s.normal.cross(s.way));
        // Beyond the ends there is nothing to either side.
        (s.way != DVec3::ZERO && d.dot(s.way).abs() < fine * 0.1).then_some((side, s.foot))
    };
    let mut may = vec![true; m.positions.len()];
    for (f, open) in m.faces.iter().zip(free.iter()) {
        for i in &f.indices {
            may[*i as usize] &= open;
        }
    }
    let mut side: Vec<Option<f64>> = vec![None; m.positions.len()];
    let seen = crate::par::map(m.positions.len(), |i| place(m.positions[i]));
    for (i, s) in seen.into_iter().enumerate() {
        let Some((s, foot)) = s else { continue };
        side[i] = Some(s);
        if s.abs() < fine * 0.22 && may[i] {
            // Onto the line, but not out of the surface.
            m.positions[i] = foot.to_array();
            side[i] = Some(0.0);
        }
    }
    let mut split: HashMap<(u32, u32), u32> = HashMap::new();
    for i in 0..m.faces.len() {
        for k in 0..3 {
            let f = &m.faces[i].indices;
            let (a, b) = (f[k].min(f[(k + 1) % 3]), f[k].max(f[(k + 1) % 3]));
            let (Some(x), Some(y)) = (side[a as usize], side[b as usize]) else {
                continue;
            };
            let (p, q) = (at_of(m, a as usize), at_of(m, b as usize));
            let near = x.abs().max(y.abs()) < p.distance(q);
            if x * y >= 0.0 || !near || split.contains_key(&(a, b)) {
                continue;
            }
            let t = x / (x - y);
            m.positions.push(p.lerp(q, t).to_array());
            if !m.colors.is_empty() {
                let (a, b) = (m.colors[a as usize], m.colors[b as usize]);
                m.colors
                    .push([0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t as f32));
            }
            split.insert((a, b), m.positions.len() as u32 - 1);
            born.push((a, b, t));
        }
    }
    let mut done = vec![true; m.faces.len()];
    divide(m, free, &mut done, &split);
}

fn at_of(m: &Mesh, i: usize) -> DVec3 {
    DVec3::from_array(m.positions[i])
}

/// The pieces of a triangle some of whose sides have a point in the middle.
fn cut(m: &Mesh, f: Face, mids: [Option<u32>; 3]) -> Vec<Face> {
    let count = mids.iter().flatten().count();
    if count == 0 {
        return vec![f];
    }
    let has_uv = f.uvs.len() == 3;
    // Corners 0 to 2, then the middles of sides 0 to 2.
    let point = |k: usize| {
        if k < 3 {
            f.indices[k]
        } else {
            mids[k - 3].unwrap_or(0)
        }
    };
    let uv = |k: usize| {
        if k < 3 {
            return f.uvs[k];
        }
        let (a, b) = (f.uvs[k - 3], f.uvs[(k - 2) % 3]);
        [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
    };
    let make = |t: [usize; 3]| Face {
        indices: t.map(point).to_vec(),
        uvs: if has_uv {
            t.map(uv).to_vec()
        } else {
            Vec::new()
        },
        tag: f.tag.clone(),
    };
    let first = (0..3)
        .find(|k| match count {
            1 => mids[*k].is_some(),
            // The side that stays whole.
            2 => mids[*k].is_none(),
            _ => true,
        })
        .unwrap_or(0);
    let [a, b, c] = [first, (first + 1) % 3, (first + 2) % 3];
    let (ab, bc, ca) = (a + 3, b + 3, c + 3);
    match count {
        1 => vec![make([a, ab, c]), make([ab, b, c])],
        2 => {
            let far = |x: usize, y: usize| {
                at_of(m, point(x) as usize).distance_squared(at_of(m, point(y) as usize))
            };
            let tip = make([bc, c, ca]);
            if far(a, bc) <= far(b, ca) {
                vec![tip, make([a, b, bc]), make([a, bc, ca])]
            } else {
                vec![tip, make([a, b, ca]), make([b, bc, ca])]
            }
        }
        _ => vec![
            make([a, ab, ca]),
            make([ab, b, bc]),
            make([ca, bc, c]),
            make([ab, bc, ca]),
        ],
    }
}

/// Distances to the nearest and second nearest of loosely strewn seeds, one in each unit cube,
/// and a number of the nearest.
fn cells(p: DVec3, seed: u64) -> (f64, f64, f64) {
    let base = p.floor();
    let (mut one, mut two, mut who) = (f64::MAX, f64::MAX, [0; 3]);
    for k in 0..27 {
        let c = base + DVec3::new((k % 3) as f64, (k / 3 % 3) as f64, (k / 9) as f64) - 1.0;
        let i = c.to_array().map(|v| v as i64);
        let jitter = DVec3::new(
            random(i, seed),
            random(i, seed ^ 0x5bd1),
            random(i, seed ^ 0x9e37),
        );
        let d = (c + 0.15 + jitter * 0.7).distance(p);
        if d < one {
            (two, one, who) = (one, d, i);
        } else if d < two {
            two = d;
        }
    }
    (one, two, random(who, seed ^ 0x51ed))
}

/// How far out a pattern stands at a point, 0 to 1 or 0 to -1 (of its height).
fn relief(w: &Work, p: DVec3, seen: Option<&Seen>) -> f64 {
    let q = p / w.grain;
    let s = w.seed;
    match w.brush {
        Brush::Scales => {
            let (one, two, who) = cells(q, s);
            step(0.0, 0.3, two - one) * (0.55 + 0.2 * who + 0.25 * (1.0 - one).max(0.0))
        }
        Brush::Pores => {
            let (one, _, who) = cells(q, s);
            -(1.0 - step(0.05, 0.25 + 0.15 * who, one)) * (0.4 + 0.6 * who)
        }
        Brush::Cracks => {
            let bent = DVec3::new(
                noise(q * 1.7, s ^ 1, None),
                noise(q * 1.7, s ^ 2, None),
                noise(q * 1.7, s ^ 3, None),
            );
            let (one, two, who) = cells(q + bent * 0.25, s);
            -(1.0 - step(0.0, 0.12, two - one)) + 0.25 * who
        }
        Brush::Dents => {
            let (one, _, _) = cells(q, s);
            (one / 0.8).powi(2).min(1.0) - 1.0
        }
        Brush::Lumps => layered(q, s, 3, false, None).clamp(-1.0, 1.0),
        _ => {
            // Folds: along a stroke they run with it.
            let q = match seen {
                Some(v) if v.way != DVec3::ZERO => {
                    let side = v.normal.cross(v.way).dot(p - v.foot);
                    DVec3::new(side, v.along * 0.15, 0.0) / w.grain
                }
                _ => q,
            };
            let bent = DVec3::splat(noise(q * 0.6, s ^ 7, None) * 0.8);
            let v = layered(q + bent, s, 2, false, None).abs();
            -(1.0 - step(0.0, 0.3, v))
        }
    }
}

/// Cuts a mesh of triangles finer where `near` says so: no side there is longer than `fine`.
/// `free` tells which faces may be cut; `most` is how many there may be.
pub fn finer(
    m: &mut Mesh,
    mut free: Vec<bool>,
    near: &(dyn Fn([DVec3; 3]) -> bool + Sync),
    fine: f64,
    most: usize,
) -> Result<(), Trouble> {
    refine(m, &mut free, Some(near), (fine, most), &mut Born::new())
}

/// Works the strokes into the mesh, or the brush all over it if there are none. `free` tells
/// which faces may change; `most` is how many triangles there may be.
pub fn work(
    source: &Mesh,
    paths: Option<&[Vec<[f64; 3]>]>,
    w: &Work,
    free: Option<&dyn Fn(usize) -> bool>,
    most: usize,
) -> Result<(Mesh, Born), Trouble> {
    let b = source.local_bounds();
    let reach = (w.size * 4.0).max((b.max - b.min).max_element() * 0.25);
    let spots = match paths {
        Some(paths) => Some(lay(source, paths, w, reach)?),
        None => None,
    };
    let lines = spots.as_ref().map(|s| Lines::new(s, w.size));
    let lines = lines.as_ref();
    // Which faces may change goes along as their tag's first letter.
    let mut m = source.clone();
    if free.is_some() {
        for (i, f) in m.faces.iter_mut().enumerate() {
            let mark = if free.is_some_and(|y| y(i)) { 'y' } else { 'n' };
            f.tag = Some(format!(
                "{mark}{}",
                f.tag.as_ref().map_or(String::new(), |t| format!("t{t}"))
            ));
        }
    }
    m = modify::triangulated(&m);
    let mut open = vec![true; m.faces.len()];
    if free.is_some() {
        for (f, open) in m.faces.iter_mut().zip(&mut open) {
            let t = f.tag.take().unwrap_or_default();
            *open = t.starts_with('y');
            f.tag = t[1..].strip_prefix('t').map(str::to_owned);
        }
    }
    let mut born = Born::new();
    let touched = lines.map(|l| |t: [DVec3; 3]| l.touches(t));
    let touched = (touched.as_ref()).map(|t| t as &(dyn Fn([DVec3; 3]) -> bool + Sync));
    refine(&mut m, &mut open, touched, (w.fine, most), &mut born)?;
    // Once more, on what is rounder now.
    let spots = match paths {
        Some(paths) => Some(lay(&m, paths, w, f64::INFINITY)?),
        None => None,
    };
    let lines = spots.as_ref().map(|s| Lines::new(s, w.size));
    let lines = lines.as_ref();
    if let (Brush::Crease, Some(lines)) = (w.brush, lines) {
        follow(&mut m, &mut open, lines, w.fine, &mut born);
    }
    let mut may = vec![true; m.positions.len()];
    for (f, open) in m.faces.iter().zip(&open) {
        for i in &f.indices {
            may[*i as usize] &= open;
        }
    }
    let normals = modify::normals(&m);
    let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from_array(*p)).collect();
    // What the brush does to each point, by how much of it.
    let seen: Vec<Option<Hit>> = {
        let mut out: Vec<(usize, Option<Hit>)> = (0..at.len()).map(|i| (i, None)).collect();
        crate::par::for_each(&mut out, |(i, v)| {
            if !may[*i] {
                return;
            }
            let Some(lines) = lines else {
                *v = Some((1.0, None));
                return;
            };
            if let Some(s) = lines.see(at[*i]) {
                // Not the other side of a thin thing.
                let front = step(-0.2, 0.3, normals[*i].dot(s.normal));
                if front > 0.0 {
                    *v = Some((front, Some(s)));
                }
            }
        });
        out.into_iter().map(|v| v.1).collect()
    };
    let dome = |u: f64| (1.0 - u * u).powi(2);
    let off = |s: &Option<Seen>| s.as_ref().map_or(0.0, |s| s.off);
    match w.brush {
        Brush::Smooth => {
            let around = neighbours(&m);
            let rounds = (w.strength * 30.0).ceil().max(1.0) as usize;
            let mut now = at.clone();
            for _ in 0..rounds {
                let old = now.clone();
                for (i, v) in seen.iter().enumerate() {
                    let Some((front, s)) = v else { continue };
                    let near = &around[i];
                    if !near.is_empty() {
                        let mean = near.iter().map(|j| old[*j as usize]).sum::<DVec3>()
                            / near.len() as f64;
                        now[i] = old[i].lerp(mean, 0.5 * front * dome(off(s)));
                    }
                }
            }
            for (p, q) in m.positions.iter_mut().zip(now) {
                *p = q.to_array();
            }
        }
        Brush::Flatten => {
            let planes = planes(spots.as_deref().unwrap_or_default(), &at, &normals, &seen);
            for (i, v) in seen.iter().enumerate() {
                let Some((front, Some(s))) = v else { continue };
                let (c, n) = planes[s.spot];
                let by = (at[i] - c).dot(n) * w.strength * front * (1.0 - step(0.5, 1.0, s.off));
                m.positions[i] = (at[i] - n * by).to_array();
            }
        }
        _ => {
            for (i, v) in seen.iter().enumerate() {
                let Some((front, s)) = v else { continue };
                let u = off(s);
                // Nothing at all at the thin ends.
                let wide = s.as_ref().map_or(1.0, |s| (s.wide - THIN) / (1.0 - THIN));
                let out = s.as_ref().map_or(normals[i], |s| s.normal);
                // Towards the line, along the surface.
                let inward = s.as_ref().map_or(DVec3::ZERO, |s| {
                    let d = s.foot - at[i];
                    d - s.normal * d.dot(s.normal)
                });
                let by = match w.brush {
                    Brush::Clay => {
                        let dab = s.as_ref().is_some_and(|s| s.way == DVec3::ZERO);
                        let shape = if dab {
                            dome(u)
                        } else {
                            1.0 - step(0.25, 1.0, u)
                        };
                        out * w.height * wide * shape
                    }
                    Brush::Crease => {
                        let sharp = (1.0 - u).powi(2);
                        out * w.height * wide * sharp + inward * 0.35 * sharp
                    }
                    Brush::Inflate => normals[i] * w.height * wide * dome(u),
                    Brush::Pinch => inward * w.strength * dome(u) * 0.8,
                    _ => {
                        let soft = 1.0 - step(0.55, 1.0, u);
                        normals[i] * w.height * relief(w, at[i], s.as_ref()) * soft
                    }
                };
                m.positions[i] = (at[i] + by * *front).to_array();
            }
        }
    }
    m.smooth_deg = match m.smooth_deg {
        Some(0.0) => Some(0.0),
        d => Some(d.unwrap_or(40.0).max(80.0)),
    };
    Ok((m, born))
}

fn neighbours(m: &Mesh) -> Vec<Vec<u32>> {
    let mut around: Vec<Vec<u32>> = vec![Vec::new(); m.positions.len()];
    let mut border = around.clone();
    for ((a, b), faces) in crate::select::edge_faces(m) {
        for (a, b) in [(a, b), (b, a)] {
            around[a as usize].push(b);
            if faces.len() != 2 {
                border[a as usize].push(b);
            }
        }
    }
    for (a, b) in around.iter_mut().zip(border) {
        if !b.is_empty() {
            *a = b;
        }
    }
    around
}

/// The mean plane of what lies round each spot of the strokes.
fn planes(
    spots: &[Spot],
    at: &[DVec3],
    normals: &[DVec3],
    seen: &[Option<Hit>],
) -> Vec<(DVec3, DVec3)> {
    let mut sums = vec![(DVec3::ZERO, DVec3::ZERO, 0.0); spots.len()];
    for (i, v) in seen.iter().enumerate() {
        if let Some((front, Some(s))) = v {
            let k = front * (1.0 - s.off * s.off);
            let sum = &mut sums[s.spot];
            sum.0 += at[i] * k;
            sum.1 += normals[i] * k;
            sum.2 += k;
        }
    }
    // Up to four spots before and after, of the same stroke.
    let start = |i: usize| (0..4).fold(i, |k, _| if spots[k].first { k } else { k - 1 });
    let end = |i: usize| (0..4).fold(i, |k, _| if spots[k].last { k } else { k + 1 });
    (0..spots.len())
        .map(|i| {
            let (lo, hi) = (start(i), end(i));
            let (mut c, mut n, mut k) = (DVec3::ZERO, DVec3::ZERO, 0.0);
            for s in &sums[lo..=hi] {
                c += s.0;
                n += s.1;
                k += s.2;
            }
            if k > 0.0 {
                (c / k, n.normalize_or(spots[i].normal))
            } else {
                (spots[i].p, spots[i].normal)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brush(brush: Brush, size: f64, height: f64) -> Work {
        Work {
            brush,
            size,
            height,
            strength: 1.0,
            grain: 0.1,
            taper: false,
            fine: size / 7.0,
            seed: 1,
        }
    }

    fn ball() -> Mesh {
        Mesh::uv_sphere(0.5, 32, 16)
    }

    /// Farthest and nearest distance from the middle.
    fn span(m: &Mesh) -> (f64, f64) {
        let d = m.positions.iter().map(|p| DVec3::from_array(*p).length());
        d.fold((0.0, f64::MAX), |(a, b), d| (a.max(d), b.min(d)))
    }

    #[test]
    fn strokes_build_up_and_dig_in() {
        let path = [vec![[-0.3, 0.1, 0.4], [0.0, 0.1, 0.5], [0.3, 0.1, 0.4]]];
        for (kind, height, out, deep) in [
            (Brush::Clay, 0.05, 0.55, 0.5),
            (Brush::Clay, -0.05, 0.501, 0.45),
            (Brush::Crease, -0.05, 0.501, 0.45),
            (Brush::Crease, 0.05, 0.55, 0.5),
            (Brush::Inflate, 0.05, 0.55, 0.5),
        ] {
            let m = work(
                &ball(),
                Some(&path),
                &brush(kind, 0.1, height),
                None,
                100_000,
            )
            .unwrap();
            let m = m.0;
            let t = m.topology();
            assert_eq!((t.boundary_edges, t.closed_manifold), (0, true), "{kind:?}");
            let (far, near) = span(&m);
            assert!((far - out).abs() < 0.006, "{kind:?} {height}: out to {far}");
            assert!(
                (near - deep).abs() < 0.007,
                "{kind:?} {height}: in to {near}"
            );
            // The far side is as it was.
            let back = |m: &Mesh| m.positions.iter().filter(|p| p[2] < -0.1).count();
            assert_eq!(back(&m), back(&ball()), "{kind:?}");
        }
    }

    #[test]
    fn a_ball_gets_rounder_as_it_gets_finer() {
        let w = Work {
            fine: 0.03,
            ..brush(Brush::Inflate, 0.1, 0.0)
        };
        let m = work(&ball(), None, &w, None, 100_000).unwrap().0;
        // Middles of triangles lie 0.0052 deep in the coarse one.
        let deep = |m: &Mesh| {
            let mid = |f: &Face| {
                let sum: DVec3 = f.indices.iter().map(|i| at_of(m, *i as usize)).sum();
                sum.length() / f.indices.len() as f64
            };
            m.faces.iter().map(mid).fold(f64::MAX, f64::min)
        };
        assert!(deep(&ball()) < 0.496 && deep(&m) > 0.4965, "{}", deep(&m));
        let long = m.faces.iter().flat_map(|f| {
            let p = [0, 1, 2].map(|k| at_of(&m, f.indices[k] as usize));
            [
                p[0].distance(p[1]),
                p[1].distance(p[2]),
                p[2].distance(p[0]),
            ]
        });
        assert!(long.fold(0.0, f64::max) < 0.031);
    }

    #[test]
    fn flat_things_stay_flat_and_only_picked_faces_change() {
        let cube = Mesh::cuboid([1.0; 3]);
        let front = |i: usize| cube.face_normal(i).z > 0.5;
        let w = Work {
            fine: 0.03,
            ..brush(Brush::Lumps, 0.1, 0.02)
        };
        let m = work(&cube, None, &w, Some(&front), 100_000).unwrap().0;
        let mut rough = 0;
        for p in &m.positions {
            let off = p.map(|v| (v.abs() - 0.5).abs() < 1e-12);
            let on = off.iter().filter(|v| **v).count();
            rough += usize::from(on == 0);
            assert!(on > 0 || p[2] > 0.4, "{p:?} has left its face");
        }
        assert!(rough > 500, "{rough}");
        assert_eq!(m.topology().boundary_edges, 0);
        assert_eq!(m.tags(), cube.tags());
    }

    #[test]
    fn flattening_and_smoothing_even_out() {
        let w = Work {
            fine: 0.02,
            ..brush(Brush::Lumps, 0.1, 0.03)
        };
        let rough = work(&ball(), None, &w, None, 200_000).unwrap().0;
        let uneven = |m: &Mesh| {
            let near = m.positions.iter().map(|p| DVec3::from_array(*p));
            let near: Vec<DVec3> = near
                .filter(|p| p.truncate().length() < 0.08 && p.z > 0.0)
                .collect();
            let mean = near.iter().map(|p| p.z).sum::<f64>() / near.len() as f64;
            (near.iter().map(|p| (p.z - mean).powi(2)).sum::<f64>() / near.len() as f64).sqrt()
        };
        let before = uneven(&rough);
        for kind in [Brush::Flatten, Brush::Smooth] {
            let dab = [vec![[0.0, 0.0, 0.5]]];
            let m = work(&rough, Some(&dab), &brush(kind, 0.2, 0.0), None, 400_000)
                .unwrap()
                .0;
            assert!(
                uneven(&m) < 0.55 * before,
                "{kind:?}: {} of {before}",
                uneven(&m)
            );
        }
    }

    #[test]
    fn says_what_does_not_work() {
        let w = brush(Brush::Clay, 0.05, 0.01);
        let far = [vec![[0.0, 0.0, 0.5], [0.0, 0.0, 3.0]]];
        let e = work(&ball(), Some(&far), &w, None, 100_000);
        assert!(
            matches!(e, Err(Trouble::Far(0, 1, d)) if (d - 2.5).abs() < 0.01),
            "{e:?}"
        );
        let e = work(&ball(), None, &w, None, 5_000);
        assert!(matches!(e, Err(Trouble::TooFine)), "{e:?}");
    }
}

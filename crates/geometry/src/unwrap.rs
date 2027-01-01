//! Lays a surface out flat: it is cut into islands along seams, each island is spread out with
//! as little stretching as can be, and all get a place of their own in the picture.

use crate::bake::covers;
use crate::select::{edge_faces, Edge};
use crate::triangulate::triangulate_polygon;
use crate::Mesh;
use glam::{DMat2, DMat3, DVec2, DVec3};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashSet};
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

/// Where to cut, and how much stretching is let through.
#[derive(Debug, Clone)]
pub struct Seams {
    /// Cut here.
    pub at: BTreeSet<Edge>,
    /// Cut where the surface turns by more than this many degrees.
    pub angle_deg: f64,
    /// Cut again where a place comes out larger or smaller than it is by more than this.
    pub stretch: f64,
}

/// One part of a layout: faces that hang together in the picture.
#[derive(Debug, Clone)]
pub struct Island {
    pub faces: Vec<u32>,
    /// Its box in the picture, 0 to 1, y down.
    pub min: DVec2,
    pub max: DVec2,
    /// The mean of the ways it looks (shorter the more it bends), and its size in square metres.
    pub normal: DVec3,
    pub area: f64,
    /// Its outline, each edge once.
    pub outline: Vec<[DVec2; 2]>,
    /// Edges inside it at which the surface turns by more than 29 degrees.
    pub folds: Vec<[DVec2; 2]>,
}

/// A layout as it is: its islands from the largest on, how many metres wide the picture is, and
/// how many times larger or smaller than that a place comes out at worst (but for a fiftieth of
/// the area).
#[derive(Debug, Clone)]
pub struct Layout {
    pub islands: Vec<Island>,
    pub metres: f64,
    pub stretch: f64,
}

/// The mesh laid out, the largest island first.
pub fn islands(mesh: &Mesh, seams: &Seams) -> Mesh {
    let mut todo = parts(mesh, seams);
    let mut done: Vec<Spread> = Vec::new();
    let try_out =
        |faces: Vec<u32>| spread(mesh, &faces, seams.stretch).ok_or_else(|| split(mesh, &faces));
    while !todo.is_empty() {
        // Largest first, several at a time; in which order they are done does not matter.
        todo.sort_by_key(|f| std::cmp::Reverse(f.len()));
        let work: Vec<Mutex<Option<Vec<u32>>>> = (std::mem::take(&mut todo)
            .into_iter()
            .map(|f| Mutex::new(Some(f))))
        .collect();
        let at = AtomicUsize::new(0);
        let run = || {
            let mut own = Vec::new();
            while let Some(w) = work.get(at.fetch_add(1, Relaxed)) {
                let faces = w.lock().ok().and_then(|mut w| w.take());
                own.extend(faces.map(try_out));
            }
            own
        };
        let some = std::thread::available_parallelism().map_or(1, |n| n.get());
        let some = some.min(work.len()).min(mesh.faces.len() / 2000 + 1);
        let next: Vec<Result<Spread, Vec<Vec<u32>>>> = if some < 2 {
            run()
        } else {
            std::thread::scope(|s| {
                let all: Vec<_> = (0..some).map(|_| s.spawn(run)).collect();
                all.into_iter()
                    .flat_map(|t| t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                    .collect()
            })
        };
        for part in next {
            match part {
                Ok(s) => done.push(s),
                Err(pieces) => todo.extend(pieces),
            }
        }
    }
    done.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.faces.cmp(&b.faces)));
    let size: Vec<DVec2> = done.iter().map(|s| s.size).collect();
    let (at, scale) = crate::bake::pack(&size);
    let mut out = mesh.clone();
    for f in &mut out.faces {
        f.uvs = vec![[0.0; 2]; f.indices.len()];
    }
    for (s, at) in done.into_iter().zip(at) {
        for (f, uv) in s.faces.iter().zip(&s.corners) {
            let there = |p: &DVec2| (at + *p * scale).as_vec2().to_array();
            out.faces[*f as usize].uvs = uv.iter().map(there).collect();
        }
    }
    out
}

/// What a mesh's texture coordinates are, however they came about. `None` without any.
pub fn layout(mesh: &Mesh) -> Option<Layout> {
    let uv = |f: u32, k: usize| {
        let q = &mesh.faces[f as usize].uvs;
        q.get(k % q.len().max(1))
            .map(|p| DVec2::from(p.map(f64::from)))
    };
    let mut near: BTreeMap<Edge, Vec<(u32, usize)>> = BTreeMap::new();
    for f in 0..mesh.faces.len() as u32 {
        let face = &mesh.faces[f as usize];
        if face.uvs.len() == face.indices.len() && face.indices.len() > 2 {
            for (e, k) in edges(mesh, f) {
                near.entry(e).or_default().push((f, k));
            }
        }
    }
    // Where an edge lies, from its lower point to its higher one.
    let lies = |(f, k): (u32, usize), e: Edge| -> Option<[DVec2; 2]> {
        let (a, b) = (uv(f, k)?, uv(f, k + 1)?);
        let first = mesh.faces[f as usize].indices[k] == e.0;
        Some(if first { [a, b] } else { [b, a] })
    };
    let together = |a: Option<[DVec2; 2]>, b: Option<[DVec2; 2]>| match (a, b) {
        (Some(a), Some(b)) => (0..2).all(|i| a[i].distance_squared(b[i]) < 1e-12),
        _ => false,
    };
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let all: BTreeSet<u32> = near.values().flatten().map(|x| x.0).collect();
    let mut out = Vec::new();
    let mut sizes = Vec::new();
    for i in &all {
        if !seen.insert(*i) {
            continue;
        }
        let mut faces = vec![*i];
        let (mut outline, mut folds) = (Vec::new(), Vec::new());
        let mut k = 0;
        while let Some(&f) = faces.get(k) {
            k += 1;
            for (e, c) in edges(mesh, f) {
                let own = lies((f, c), e);
                let mut alone = true;
                for other in &near[&e] {
                    if other.0 != f && together(own, lies(*other, e)) {
                        alone = false;
                        let turn = facing(mesh, f).angle_between(facing(mesh, other.0));
                        if f < other.0 && turn > 0.5 {
                            folds.extend(own);
                        }
                        if seen.insert(other.0) {
                            faces.push(other.0);
                        }
                    }
                }
                if alone {
                    outline.extend(own);
                }
            }
        }
        faces.sort_unstable();
        let (mut min, mut max) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        let (mut normal, mut area) = (DVec3::ZERO, 0.0);
        for f in &faces {
            let n = mesh.faces[*f as usize].uvs.len();
            for p in (0..n).filter_map(|k| uv(*f, k)) {
                (min, max) = (min.min(p), max.max(p));
            }
            let own = facing(mesh, *f);
            normal += own;
            area += own.length();
            let o = uv(*f, 0)?;
            for k in 1..n - 1 {
                let (a, b) = (uv(*f, k)? - o, uv(*f, k + 1)? - o);
                let q = &mesh.faces[*f as usize].indices;
                let (p, r) = (point(mesh, q[k]), point(mesh, q[k + 1]));
                let c = point(mesh, q[0]);
                let (p, r) = (p - c, r - c);
                let long = p.length();
                if long > 0.0 && p.cross(r).length() > 1e-14 * (long * long + r.length_squared()) {
                    let from = DMat2::from_cols(
                        DVec2::new(long, 0.0),
                        DVec2::new(p.dot(r) / long, p.cross(r).length() / long),
                    );
                    let (big, small) = sides(DMat2::from_cols(a, b) * from.inverse());
                    sizes.push((big, small, from.determinant()));
                }
            }
        }
        out.push(Island {
            faces,
            min,
            max,
            normal: normal / area.max(1e-300),
            area,
            outline,
            folds,
        });
    }
    let total: f64 = sizes.iter().map(|s| s.2).sum();
    let flat: f64 = sizes.iter().map(|s| s.0 * s.1 * s.2).sum();
    if out.is_empty() || total <= 0.0 || flat <= 0.0 {
        return None;
    }
    let scale = (flat / total).sqrt();
    let off = |s: &(f64, f64, f64)| ((s.0 / scale).max(scale / s.1.max(1e-9 * scale)), s.2);
    out.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.faces.cmp(&b.faces)));
    Some(Layout {
        islands: out,
        metres: 1.0 / scale,
        stretch: at_worst(sizes.iter().map(off).collect()),
    })
}

/// What to call the islands: by the tag most of each has, by the way it looks, or by both.
pub fn names(mesh: &Mesh, layout: &Layout) -> Vec<String> {
    let look = |i: &Island| {
        let k = i.normal.abs().max_position();
        let ways = [["left", "right"], ["bottom", "top"], ["back", "front"]];
        match i.normal.length() < 0.3 {
            true => "around",
            false => ways[k][usize::from(i.normal[k] > 0.0)],
        }
    };
    let tag = |i: &Island| {
        let mut tags: BTreeMap<&str, f64> = BTreeMap::new();
        for f in &i.faces {
            if let Some(t) = &mesh.faces[*f as usize].tag {
                *tags.entry(t).or_default() += facing(mesh, *f).length();
            }
        }
        let most = tags.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
        (most.1 > i.area * 0.6).then(|| most.0.to_owned())
    };
    let tags: Vec<Option<String>> = layout.islands.iter().map(tag).collect();
    let mut count: BTreeMap<&String, u32> = BTreeMap::new();
    for t in tags.iter().flatten() {
        *count.entry(t).or_default() += 1;
    }
    let mut used: BTreeMap<String, u32> = BTreeMap::new();
    let one = |(i, t): (&Island, &Option<String>)| {
        let name = match t {
            Some(t) if count[t] > 1 && t != look(i) => format!("{t}_{}", look(i)),
            Some(t) => t.clone(),
            None => look(i).to_owned(),
        };
        let n = used.entry(name.clone()).or_default();
        *n += 1;
        match *n {
            1 => name,
            n => format!("{name}_{n}"),
        }
    };
    layout.islands.iter().zip(&tags).map(one).collect()
}

/// The most and the least a map stretches.
fn sides(j: DMat2) -> (f64, f64) {
    let det = j.determinant().abs();
    let half = (j.x_axis.length_squared() + j.y_axis.length_squared()) * 0.5;
    let more = (half * half - det * det).max(0.0).sqrt();
    let big = (half + more).sqrt();
    (big, det / big.max(1e-300))
}

/// The largest of these numbers but for those that make up a fiftieth of the area.
fn at_worst(mut all: Vec<(f64, f64)>) -> f64 {
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut left = all.iter().map(|w| w.1).sum::<f64>() * 0.02;
    let worst = all.iter().find(|w| {
        left -= w.1;
        left < 0.0
    });
    worst.map_or(1.0, |w| w.0)
}

fn point(m: &Mesh, i: u32) -> DVec3 {
    DVec3::from_array(m.positions[i as usize])
}

/// Normal times area.
fn facing(m: &Mesh, f: u32) -> DVec3 {
    let q = &m.faces[f as usize].indices;
    let o = q.first().map_or(DVec3::ZERO, |i| point(m, *i));
    let side = |k: usize| (point(m, q[k]) - o).cross(point(m, q[k + 1]) - o) * 0.5;
    (1..q.len().saturating_sub(1)).map(side).sum()
}

fn edges(m: &Mesh, f: u32) -> impl Iterator<Item = (Edge, usize)> + '_ {
    let q = &m.faces[f as usize].indices;
    (0..q.len()).map(move |k| {
        let (a, b) = (q[k], q[(k + 1) % q.len()]);
        ((a.min(b), a.max(b)), k)
    })
}

/// Faces that hang together without a seam between them.
fn parts(m: &Mesh, seams: &Seams) -> Vec<Vec<u32>> {
    let near = edge_faces(m);
    let turn: Vec<DVec3> = (0..m.faces.len() as u32)
        .map(|f| facing(m, f).normalize_or_zero())
        .collect();
    let least = seams.angle_deg.to_radians().cos() - 1e-9;
    let mut seen = vec![false; m.faces.len()];
    let mut out = Vec::new();
    for i in 0..m.faces.len() {
        if seen[i] || m.faces[i].indices.len() < 3 {
            continue;
        }
        seen[i] = true;
        let mut part = vec![i as u32];
        let mut k = 0;
        while let Some(&f) = part.get(k) {
            k += 1;
            for (e, _) in edges(m, f) {
                let both = &near[&e];
                if both.len() != 2 || seams.at.contains(&e) {
                    continue;
                }
                let g = both[usize::from(both[0] == f)];
                let (a, b) = (turn[f as usize], turn[g as usize]);
                // What has no area looks no way.
                let flat = a.dot(b) >= least || a == DVec3::ZERO || b == DVec3::ZERO;
                if flat && !seen[g as usize] {
                    seen[g as usize] = true;
                    part.push(g);
                }
            }
        }
        part.sort_unstable();
        out.push(part);
    }
    out
}

#[derive(PartialEq)]
struct Next(f64, u32, u32);
impl Eq for Next {}
impl Ord for Next {
    fn cmp(&self, o: &Next) -> Ordering {
        o.0.total_cmp(&self.0)
            .then((o.1, o.2).cmp(&(self.1, self.2)))
    }
}
impl PartialOrd for Next {
    fn partial_cmp(&self, o: &Next) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// The faces next to each face of a part: place in the part, the edge between.
fn beside(m: &Mesh, faces: &[u32]) -> Vec<Vec<(u32, Edge)>> {
    let mut near: BTreeMap<Edge, Vec<u32>> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() {
        for (e, _) in edges(m, *f) {
            near.entry(e).or_default().push(i as u32);
        }
    }
    let mut out = vec![Vec::new(); faces.len()];
    for (e, f) in near {
        if let [a, b] = f[..] {
            if a != b {
                out[a as usize].push((b, e));
                out[b as usize].push((a, e));
            }
        }
    }
    out
}

fn middle(m: &Mesh, f: u32) -> DVec3 {
    let q = &m.faces[f as usize].indices;
    q.iter().map(|i| point(m, *i)).sum::<DVec3>() / q.len().max(1) as f64
}

/// What lies on either side of a plane through the middle: the one after which the pieces look
/// one way most. Along a plane the seam comes out straight.
fn split(m: &Mesh, faces: &[u32]) -> Vec<Vec<u32>> {
    if faces.len() < 2 {
        return Vec::new();
    }
    let turn: Vec<DVec3> = faces.iter().map(|f| facing(m, *f)).collect();
    let mid: Vec<DVec3> = faces.iter().map(|f| middle(m, *f)).collect();
    let area: f64 = turn.iter().map(|t| t.length()).sum();
    let even = faces.len() as f64;
    let weight = |t: &DVec3| t.length() / area.max(1e-300) + 1e-9 / even;
    let heart = turn
        .iter()
        .zip(&mid)
        .map(|(t, p)| *p * weight(t))
        .sum::<DVec3>();
    let wide = mid.iter().map(|p| p.distance(heart)).fold(1e-300, f64::max);
    let mut spread = DMat3::ZERO;
    for (t, p) in turn.iter().zip(&mid) {
        let d = (*p - heart) / wide;
        spread += DMat3::from_cols(d * d.x, d * d.y, d * d.z) * weight(t);
    }
    // The way it is longest.
    let mut long = DVec3::new(0.6, 0.5, 0.7);
    for _ in 0..50 {
        long = (spread * long).normalize_or(long);
    }
    let cut = |way: DVec3| -> Vec<bool> {
        let side = |(t, p): (&DVec3, &DVec3)| {
            let d = (*p - heart).dot(way);
            if d.abs() > 1e-6 * wide {
                d > 0.0
            } else {
                t.dot(way) > 0.0
            }
        };
        turn.iter().zip(&mid).map(side).collect()
    };
    let score = |side: &[bool]| {
        let mut sum = [DVec3::ZERO; 2];
        for (s, t) in side.iter().zip(&turn) {
            sum[usize::from(*s)] += *t;
        }
        (sum[0].length() + sum[1].length()) / area.max(1e-300)
    };
    let mut best: Option<(f64, Vec<bool>)> = None;
    for way in [DVec3::Z, DVec3::Y, DVec3::X, long] {
        let side = cut(way);
        if side.iter().all(|s| *s == side[0]) {
            continue;
        }
        let good = score(&side);
        if best.as_ref().is_none_or(|b| good > b.0 + 0.02) {
            best = Some((good, side));
        }
    }
    let mut side = best.map_or_else(|| (0..faces.len()).map(|i| i % 2 == 0).collect(), |b| b.1);
    // Teeth along the seam go to where most of their border is.
    let near = beside(m, faces);
    for _ in 0..3 {
        let old = side.clone();
        for (i, list) in near.iter().enumerate() {
            let other = list.iter().filter(|(g, _)| old[*g as usize] != old[i]);
            let long = |x: &(u32, Edge)| point(m, x.1 .0).distance(point(m, x.1 .1));
            let all: f64 = list.iter().map(long).sum();
            if other.map(long).sum::<f64>() > all * 0.6 {
                side[i] = !old[i];
            }
        }
    }
    let mut seen = vec![false; faces.len()];
    let mut out = Vec::new();
    for i in 0..faces.len() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let mut piece = vec![i as u32];
        let mut k = 0;
        while let Some(f) = piece.get(k).map(|f| *f as usize) {
            k += 1;
            for (g, _) in &near[f] {
                if side[*g as usize] == side[f] && !std::mem::replace(&mut seen[*g as usize], true)
                {
                    piece.push(*g);
                }
            }
        }
        piece.sort_unstable();
        out.push(piece.into_iter().map(|f| faces[f as usize]).collect());
    }
    if out.len() == 1 {
        // The smoothing undid it.
        let rest = faces.len() / 2;
        return vec![faces[..rest].to_vec(), faces[rest..].to_vec()];
    }
    out
}

/// A part laid out flat, in metres, its box beginning at 0.
struct Spread {
    faces: Vec<u32>,
    corners: Vec<Vec<DVec2>>,
    size: DVec2,
    area: f64,
}

/// A triangle: its corners as points of the layout, their places as if it lay alone, and the
/// weights of its sides (each opposite its corner).
struct Tri {
    v: [u32; 3],
    p: [DVec2; 3],
    w: [f64; 3],
}

/// Lays a part out, or `None` if it has to be cut again.
fn spread(m: &Mesh, faces: &[u32], most: f64) -> Option<Spread> {
    let near = beside(m, faces);
    let sum: DVec3 = faces.iter().map(|f| facing(m, *f)).sum();
    let areas: Vec<f64> = faces.iter().map(|f| facing(m, *f).length()).collect();
    let area: f64 = areas.iter().sum();
    let normal = sum.normalize_or(DVec3::Y);
    // Grown from the face in the middle that looks as the whole does, or forwards.
    let aim = if sum.length() > area * 0.1 {
        normal
    } else {
        DVec3::Z
    };
    let mid: Vec<DVec3> = faces.iter().map(|f| middle(m, *f)).collect();
    let heart = mid.iter().zip(&areas).map(|(p, a)| *p * *a).sum::<DVec3>() / area.max(1e-300);
    let wide = mid.iter().map(|p| p.distance(heart)).fold(1e-300, f64::max);
    let good = |i: usize| {
        facing(m, faces[i]).normalize_or_zero().dot(aim) - 0.5 * mid[i].distance(heart) / wide
    };
    let first = (0..faces.len()).max_by(|a, b| good(*a).total_cmp(&good(*b)).then(b.cmp(a)))?;

    // A tree of faces from there. The edges it does not cross are cuts, as far as they lead
    // from one border to another.
    let mut tree: HashSet<Edge> = HashSet::new();
    let mut order: Vec<(u32, Option<Edge>)> = Vec::new();
    let mut seen = vec![false; faces.len()];
    let mut line = BinaryHeap::from([Next(0.0, first as u32, u32::MAX)]);
    let mut from: BTreeMap<u32, (f64, Edge)> = BTreeMap::new();
    while let Some(Next(d, f, _)) = line.pop() {
        if std::mem::replace(&mut seen[f as usize], true) {
            continue;
        }
        let over = from.get(&f).map(|x| x.1);
        tree.extend(over);
        order.push((f, over));
        for (g, e) in &near[f as usize] {
            // Slightly farther on one side, so that ways round a thing that are as long meet
            // along a straight line.
            let slant = (mid[*g as usize] - heart).dot(DVec3::new(0.8, 0.36, 0.48)) / wide;
            let step = mid[f as usize].distance(mid[*g as usize]) * (1.0 - 0.02 * slant);
            let d = d + step;
            if !seen[*g as usize] && from.get(g).is_none_or(|x| d < x.0) {
                from.insert(*g, (d, *e));
                line.push(Next(d, *g, 0));
            }
        }
    }
    if order.len() < faces.len() {
        return None;
    }
    let inner: BTreeSet<Edge> = near.iter().flatten().map(|x| x.1).collect();
    let mut cuts: BTreeSet<Edge> = inner
        .iter()
        .filter(|e| !tree.contains(e))
        .copied()
        .collect();
    let mut ends: BTreeMap<u32, u32> = BTreeMap::new();
    let border: BTreeSet<Edge> = (faces.iter().flat_map(|f| edges(m, *f)))
        .map(|x| x.0)
        .filter(|e| !inner.contains(e))
        .collect();
    for (a, b) in cuts.iter().chain(&border) {
        *ends.entry(*a).or_default() += 1;
        *ends.entry(*b).or_default() += 1;
    }
    let mut at: BTreeMap<u32, Vec<Edge>> = BTreeMap::new();
    for e in &cuts {
        at.entry(e.0).or_default().push(*e);
        at.entry(e.1).or_default().push(*e);
    }
    // Cuts that end somewhere inside are not needed, but for those that end at a point: the
    // tip of a cone, the corner of a box.
    let mut round: BTreeMap<u32, f64> = BTreeMap::new();
    for f in faces {
        let q = &m.faces[*f as usize].indices;
        for k in 0..q.len() {
            let at = |i: usize| point(m, q[i % q.len()]);
            let (a, b) = (at(k + 1) - at(k), at(k + q.len() - 1) - at(k));
            let turn = a.angle_between(b);
            *round.entry(q[k]).or_default() += if turn.is_finite() { turn } else { 0.0 };
        }
    }
    let pointed = |v: &u32| (round[v] - TAU).abs() > 0.35;
    let mut loose: Vec<u32> = ends.iter().filter(|x| *x.1 == 1).map(|x| *x.0).collect();
    loose.retain(|v| !pointed(v));
    while let Some(v) = loose.pop() {
        let Some(e) = at.get(&v).and_then(|l| l.iter().find(|e| cuts.contains(e))) else {
            continue;
        };
        let (e, other) = (*e, if e.0 == v { e.1 } else { e.0 });
        cuts.remove(&e);
        for v in [v, other] {
            *ends.entry(v).or_default() -= 1;
        }
        if ends[&other] == 1 && !pointed(&other) {
            loose.push(other);
        }
    }
    if cuts.is_empty() && border.is_empty() {
        // Closed all around.
        return None;
    }

    // Corners that stay together are one point.
    let start: Vec<usize> = faces
        .iter()
        .scan(0, |n, f| {
            let at = *n;
            *n += m.faces[*f as usize].indices.len();
            Some(at)
        })
        .collect();
    let total = start.last()? + m.faces[*faces.last()? as usize].indices.len();
    let mut same: Vec<u32> = (0..total as u32).collect();
    fn root(same: &mut [u32], mut i: u32) -> u32 {
        while same[i as usize] != i {
            same[i as usize] = same[same[i as usize] as usize];
            i = same[i as usize];
        }
        i
    }
    let corner = |f: u32, v: u32| {
        let q = &m.faces[faces[f as usize] as usize].indices;
        q.iter()
            .position(|x| *x == v)
            .map(|k| (start[f as usize] + k) as u32)
    };
    for (f, list) in near.iter().enumerate() {
        for (g, e) in list {
            if cuts.contains(e) {
                continue;
            }
            for v in [e.0, e.1] {
                let (a, b) = (corner(f as u32, v)?, corner(*g, v)?);
                let (a, b) = (root(&mut same, a), root(&mut same, b));
                same[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut number = vec![u32::MAX; total];
    let mut points = 0u32;
    let id: Vec<u32> = (0..total as u32)
        .map(|i| {
            let r = root(&mut same, i) as usize;
            if number[r] == u32::MAX {
                number[r] = points;
                points += 1;
            }
            number[r]
        })
        .collect();

    // First place: every face turned over the edge by which it was reached.
    let mut place: Vec<Option<DVec2>> = vec![None; points as usize];
    let mut tris: Vec<Tri> = Vec::new();
    for (f, over) in &order {
        let q = &m.faces[faces[*f as usize] as usize].indices;
        let n = facing(m, faces[*f as usize]).normalize_or(normal);
        let x = n.any_orthonormal_vector();
        // Seen from outside, y down.
        let y = x.cross(n);
        let own: Vec<DVec2> = q
            .iter()
            .map(|i| {
                let p = point(m, *i) - mid[*f as usize];
                DVec2::new(p.dot(x), p.dot(y))
            })
            .collect();
        let known = over.and_then(|e| {
            let at = |v: u32| q.iter().position(|x| *x == v);
            let (a, b) = (at(e.0)?, at(e.1)?);
            let there = |k: usize| place[id[start[*f as usize] + k] as usize];
            Some((own[a], own[b], there(a)?, there(b)?))
        });
        let (turn, from, to) = match known {
            Some((a, b, pa, pb)) => {
                let (d, e) = (
                    (b - a).normalize_or(DVec2::X),
                    (pb - pa).normalize_or(DVec2::X),
                );
                let r = DVec2::new(d.dot(e), d.perp_dot(e));
                (
                    DMat2::from_cols(r, r.perp()),
                    (a + b) * 0.5,
                    (pa + pb) * 0.5,
                )
            }
            None => (DMat2::IDENTITY, DVec2::ZERO, DVec2::ZERO),
        };
        for (k, p) in own.iter().enumerate() {
            place[id[start[*f as usize] + k] as usize].get_or_insert(turn * (*p - from) + to);
        }
        let solid: Vec<DVec3> = q.iter().map(|i| point(m, *i)).collect();
        for t in triangulate_polygon(&solid, n) {
            let v = t.map(|k| id[start[*f as usize] + k as usize]);
            let p = t.map(|k| solid[k as usize]);
            let (a, b, c) = (p[1] - p[0], p[2] - p[0], p[2] - p[1]);
            let twice = a.cross(b).length();
            if twice <= 1e-14 * (a.length_squared() + b.length_squared()) || v[0] == v[1] {
                continue;
            }
            let long = a.length();
            let flat = [
                DVec2::ZERO,
                DVec2::new(long, 0.0),
                // Turned the same way as the picture: clockwise there is outside here.
                DVec2::new(a.dot(b) / long, -twice / long),
            ];
            let w = [a.dot(b), -a.dot(c), b.dot(c)].map(|v| (v / twice).clamp(0.02, 50.0));
            tris.push(Tri { v, p: flat, w });
        }
    }
    let mut place: Vec<DVec2> = place.into_iter().map(Option::unwrap_or_default).collect();
    // What can be seen whole from one side begins as it looks from there: no folds.
    let whole = |f: &u32| facing(m, *f).dot(normal) >= facing(m, *f).length() * 0.15;
    if cuts.is_empty() && faces.iter().all(whole) {
        let x = normal.any_orthonormal_vector();
        let y = x.cross(normal);
        for (f, s) in faces.iter().zip(&start) {
            for (k, i) in m.faces[*f as usize].indices.iter().enumerate() {
                let p = point(m, *i) - heart;
                place[id[s + k] as usize] = DVec2::new(p.dot(x), p.dot(y));
            }
        }
    }
    // Is it good enough? How far it is stretched, and what of it lies the wrong way up.
    let judge = |place: &[DVec2]| {
        let mut worst: Vec<(f64, f64)> = Vec::new();
        let mut turned = 0.0;
        for t in &tris {
            let [a, b, c] = t.v.map(|v| place[v as usize]);
            let from = DMat2::from_cols(t.p[1], t.p[2]);
            let j = DMat2::from_cols(b - a, c - a) * from.inverse();
            let (big, small) = sides(j);
            let own = from.determinant().abs();
            if j.determinant() <= 1e-3 && tris.len() > 1 {
                turned += own;
            }
            worst.push((big.max(1.0 / small.max(1e-9)), own));
        }
        (at_worst(worst), turned)
    };
    // Now and then a sliver turns over; that does not show.
    let folded = area * 2.0 * 1e-3;
    relax(&tris, &mut place);
    let (stretch, turned) = judge(&place);
    if turned > folded {
        return None;
    }
    if stretch > most && faces.len() > 1 {
        return None;
    }
    let level = upright(m, faces, &tris, &place, &id, &start, aim);
    place.iter_mut().for_each(|p| *p = level * *p);
    let lo = place.iter().fold(DVec2::INFINITY, |a, p| a.min(*p));
    let hi = place.iter().fold(DVec2::NEG_INFINITY, |a, p| a.max(*p));
    let corners: Vec<Vec<DVec2>> = faces
        .iter()
        .zip(&start)
        .map(|(f, s)| {
            let n = m.faces[*f as usize].indices.len();
            (0..n).map(|k| place[id[s + k] as usize] - lo).collect()
        })
        .collect();
    // It must not lie over itself. Few faces need no fine grid.
    if faces.len() > 1 {
        let side = (24.0 * (faces.len() as f64).sqrt())
            .clamp(48.0, 512.0)
            .ceil();
        let cell = ((hi - lo).max_element() / side).max(1e-300);
        let wide = side as usize + 2;
        let mut taken = vec![false; wide * wide];
        let (mut over, mut all) = (0usize, 0usize);
        for q in &corners {
            covers(q, cell, |[x, y]| {
                let at =
                    (y.max(0) as usize).min(wide - 1) * wide + (x.max(0) as usize).min(wide - 1);
                if std::mem::replace(&mut taken[at], true) {
                    over += 1;
                } else {
                    all += 1;
                }
            });
        }
        if over * 500 > all + all.min(500) {
            return None;
        }
    }
    Some(Spread {
        faces: faces.to_vec(),
        corners,
        size: hi - lo,
        area,
    })
}

/// Moves the points until every triangle is as near to its own shape as its neighbours let it.
fn relax(tris: &[Tri], place: &mut [DVec2]) {
    let n = place.len();
    // Sums of the weights around every point, and the pairs of points with a weight between.
    let mut pairs: BTreeMap<(u32, u32), f64> = BTreeMap::new();
    let mut all = vec![0.0; n];
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t.v[(k + 1) % 3], t.v[(k + 2) % 3]);
            *pairs.entry((a.min(b), a.max(b))).or_default() += t.w[k];
            all[a as usize] += t.w[k];
            all[b as usize] += t.w[k];
        }
    }
    let pairs: Vec<(usize, usize, f64)> = pairs
        .into_iter()
        .map(|((a, b), w)| (a as usize, b as usize, w))
        .collect();
    let apply = |x: &[DVec2], out: &mut [DVec2]| {
        for i in 0..n {
            out[i] = x[i] * all[i];
        }
        for (a, b, w) in &pairs {
            out[*a] -= x[*b] * *w;
            out[*b] -= x[*a] * *w;
        }
    };
    let dot = |a: &[DVec2], b: &[DVec2]| a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum::<f64>();
    let size: f64 = tris.iter().map(|t| t.p[2].length_squared()).sum::<f64>();
    let mut want = vec![DVec2::ZERO; n];
    let (mut r, mut q) = (want.clone(), want.clone());
    let mut before = f64::INFINITY;
    // Large parts creep on for long, with little to show for it.
    let least = if tris.len() > 5000 { 0.99 } else { 0.999 };
    for _ in 0..60 {
        want.fill(DVec2::ZERO);
        let mut off = 0.0;
        for t in tris {
            let u = t.v.map(|v| place[v as usize]);
            let mut turn = DVec2::ZERO;
            for k in 0..3 {
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                let (own, now) = (t.p[b] - t.p[a], u[b] - u[a]);
                turn += DVec2::new(own.dot(now), own.perp_dot(now)) * t.w[k];
            }
            let turn = turn.normalize_or(DVec2::X);
            for k in 0..3 {
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                let d = turn.rotate(t.p[b] - t.p[a]) * t.w[k];
                off += (turn.rotate(t.p[b] - t.p[a]) - (u[b] - u[a])).length_squared() * t.w[k];
                want[t.v[b] as usize] += d;
                want[t.v[a] as usize] -= d;
            }
        }
        if off > before * least {
            break;
        }
        before = off;
        // Conjugate gradients, from where the points are.
        apply(place, &mut q);
        for i in 0..n {
            r[i] = want[i] - q[i];
        }
        let even = |r: &[DVec2]| -> Vec<DVec2> {
            r.iter().zip(&all).map(|(r, w)| *r / w.max(1e-12)).collect()
        };
        let mut z = even(&r);
        let mut d = z.clone();
        let mut rz = dot(&r, &z);
        if rz <= 1e-12 * size {
            break;
        }
        let goal = rz * 1e-4;
        for _ in 0..80 {
            apply(&d, &mut q);
            let along = dot(&d, &q);
            if along <= 0.0 {
                break;
            }
            let by = rz / along;
            for i in 0..n {
                place[i] += d[i] * by;
                r[i] -= q[i] * by;
            }
            z = even(&r);
            let now = dot(&r, &z);
            if now <= goal {
                break;
            }
            let keep = now / rz;
            rz = now;
            for i in 0..n {
                d[i] = z[i] + d[i] * keep;
            }
        }
    }
}

/// Turns a part so that what is up is up in the picture; one that lies flat as seen from above
/// with -Z up, from below with +Z up. If there is no clear up, so that it takes little room.
fn upright(
    m: &Mesh,
    faces: &[u32],
    tris: &[Tri],
    place: &[DVec2],
    id: &[u32],
    start: &[usize],
    normal: DVec3,
) -> DMat2 {
    let mut solid = vec![DVec3::ZERO; place.len()];
    for (f, s) in faces.iter().zip(start) {
        for (k, v) in m.faces[*f as usize].indices.iter().enumerate() {
            solid[id[s + k] as usize] = point(m, *v);
        }
    }
    let ways = if normal.y.abs() > 0.8 {
        [DVec3::NEG_Z * normal.y.signum(), DVec3::Y]
    } else {
        [DVec3::Y, DVec3::NEG_Z]
    };
    // Which way in the picture something rises, by area; 1 if everywhere the same.
    let rises = |up: DVec3, only: &dyn Fn(DVec3) -> bool| {
        let (mut sum, mut all) = (DVec2::ZERO, 0.0);
        for t in tris {
            let [a, b, c] = t.v.map(|v| place[v as usize]);
            let [p, q, r] = t.v.map(|v| solid[v as usize]);
            if !only((q - p).cross(r - p).normalize_or_zero()) {
                continue;
            }
            let [p, q, r] = [p, q, r].map(|p| p.dot(up));
            let j = DMat2::from_cols(b - a, c - a);
            let area = j.determinant().abs();
            if area > 0.0 {
                sum += j.inverse().transpose() * DVec2::new(q - p, r - p) * area;
                all += area;
            }
        }
        sum / f64::max(all, 1e-300)
    };
    let to_top = |s: DVec2| {
        // To (0, -1).
        let s = s.normalize();
        DMat2::from_cols(DVec2::new(-s.y, -s.x), DVec2::new(s.x, -s.y))
    };
    if let Some(s) = ways
        .map(|up| rises(up, &|_| true))
        .into_iter()
        .find(|s| s.length() > 0.6)
    {
        return to_top(s);
    }
    // Along one of its edges, or somewhere between.
    let quarter = std::f64::consts::FRAC_PI_2;
    let edges = tris.iter().take(100).flat_map(|t| {
        let [a, b, c] = t.v.map(|v| place[v as usize]);
        [b - a, c - b, a - c].map(|d| (-d.to_angle()).rem_euclid(quarter))
    });
    let steps = (0..30).map(|k| f64::from(k) * quarter / 30.0);
    // How far all edges go across and down: least where most of them are level or upright.
    let askew = |turn: f64| -> f64 {
        let t = DMat2::from_angle(turn);
        let far = |t2: &Tri| {
            let [a, b, c] = t2.v.map(|v| place[v as usize]);
            let one = |d: DVec2| (t * d).abs().element_sum();
            one(b - a) + one(c - b) + one(a - c)
        };
        tris.iter().map(far).sum()
    };
    let mut best = (f64::INFINITY, 0.0);
    for turn in edges.chain(steps) {
        let r = askew(turn);
        if r < best.0 * (1.0 - 1e-6) {
            best = (r, turn);
        }
    }
    // Of the four ways round, the one in which what looks forwards stands, or else the most.
    let mut s = rises(ways[0], &|n| n.z > 0.9);
    if s == DVec2::ZERO {
        s = rises(ways[0], &|_| true);
    }
    let stands = |k: &i32| {
        DMat2::from_angle(best.1 + f64::from(*k) * quarter)
            .mul_vec2(s)
            .y
    };
    let k = (0..4).min_by(|a, b| stands(a).total_cmp(&stands(b)));
    DMat2::from_angle(best.1 + f64::from(k.unwrap_or(0)) * quarter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seams() -> Seams {
        Seams {
            at: BTreeSet::new(),
            angle_deg: 66.0,
            stretch: 1.5,
        }
    }

    /// Every place of the surface has its own place in the picture, at one size.
    fn sound(m: &Mesh, most: f64) -> Layout {
        let l = layout(m).unwrap();
        assert!(l.stretch < most, "stretch {}", l.stretch);
        let mut taken = HashSet::new();
        let (mut over, mut all) = (0, 0);
        for f in &m.faces {
            let q: Vec<DVec2> = f.uvs.iter().map(|p| p.map(f64::from).into()).collect();
            assert!(q
                .iter()
                .all(|p| p.min_element() >= 0.0 && p.max_element() <= 1.0));
            covers(&q, 1.0 / 700.0, |c| {
                all += 1;
                over += i32::from(!taken.insert(c));
            });
        }
        assert!(over * 200 <= all, "{over} of {all} twice");
        l
    }

    #[test]
    fn a_box_gives_six_sides_each_upright() {
        let m = islands(&Mesh::cuboid([3.0, 2.0, 1.0]), &seams());
        let l = sound(&m, 1.001);
        assert_eq!(l.islands.len(), 6);
        for i in &l.islands {
            let s = (i.max - i.min) * l.metres;
            let want = if i.normal.x.abs() > 0.5 {
                [1.0, 2.0]
            } else if i.normal.y.abs() > 0.5 {
                [3.0, 1.0]
            } else {
                [3.0, 2.0]
            };
            assert!(s.distance(want.into()) < 1e-3, "{s} {want:?}");
            assert_eq!(i.outline.len(), 4);
        }
        // Up is up: the higher point has the smaller v.
        for f in &m.faces {
            for (a, p) in f.indices.iter().zip(&f.uvs) {
                for (b, q) in f.indices.iter().zip(&f.uvs) {
                    if m.positions[*a as usize][1] > m.positions[*b as usize][1] + 0.1 {
                        assert!(p[1] < q[1]);
                    }
                }
            }
        }
    }

    #[test]
    fn round_things_are_cut_where_they_have_to_be() {
        let can = islands(&Mesh::cylinder_rings(0.5, 2.0, 32, 4), &seams());
        let l = sound(&can, 1.01);
        assert_eq!(l.islands.len(), 3);
        let side = (l.islands[0].max - l.islands[0].min) * l.metres;
        assert!(
            (side.x - 3.13).abs() < 0.03 && (side.y - 2.0).abs() < 0.01,
            "{side}"
        );
        let ball = sound(&islands(&Mesh::uv_sphere(1.0, 48, 24), &seams()), 1.6);
        assert!(
            (2..=8).contains(&ball.islands.len()),
            "{}",
            ball.islands.len()
        );
        let ring = sound(&islands(&Mesh::torus(1.0, 0.3, 48, 24), &seams()), 1.6);
        assert!(
            (1..=8).contains(&ring.islands.len()),
            "{}",
            ring.islands.len()
        );
    }

    #[test]
    fn a_cone_is_cut_to_its_tip() {
        let mut m = Mesh::cylinder(0.5, 1.0, 32);
        // A fan of triangles to a point.
        m.positions.push([0.0, 1.0, 0.0]);
        let tip = m.positions.len() as u32 - 1;
        m.faces.clear();
        for i in 0..32u32 {
            let low = |k: u32| {
                let a = TAU * f64::from(k % 32) / 32.0;
                (0..64u32)
                    .find(|v| {
                        let p = m.positions[*v as usize];
                        p[1] < 0.0
                            && (p[0] - 0.5 * a.cos()).abs() + (p[2] + 0.5 * a.sin()).abs() < 1e-9
                    })
                    .unwrap()
            };
            m.faces.push(crate::Face {
                indices: vec![low(i), low(i + 1), tip],
                uvs: Vec::new(),
                tag: None,
            });
        }
        let l = sound(&islands(&m, &seams()), 1.01);
        assert_eq!(l.islands.len(), 1);
    }

    #[test]
    fn seams_say_where_to_cut() {
        let m = Mesh::cuboid([1.0; 3]);
        let only = Seams {
            at: crate::select::parallel(&m, DVec3::Y),
            angle_deg: 180.0,
            stretch: 1.5,
        };
        // The four walls come apart; top and bottom hang on some of them.
        let l = sound(&islands(&m, &only), 1.001);
        assert!(l.islands.len() < 6, "{}", l.islands.len());
        // A cube with no seam named unfolds into a cross all the same.
        let l = sound(
            &islands(
                &m,
                &Seams {
                    at: BTreeSet::new(),
                    ..only
                },
            ),
            1.001,
        );
        assert_eq!(l.islands.len(), 1);
        assert_eq!(l.islands[0].outline.len(), 14);
    }
}

//! A smooth tube from one place on a mesh to another: handles, tunnels through it, necks
//! between bodies.

use crate::cut::lines;
use crate::extrude::{area2, fill};
use crate::modify::{borders, compact, nearest};
use crate::{triangulate_polygon, Face, Mesh};
use glam::{DQuat, DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet};

/// Where a bridge starts or ends.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// These faces make way; they are one patch without holes.
    Faces(BTreeSet<usize>),
    /// The opening nearest to this place.
    Opening(DVec3),
    /// A round hole of this radius, cut where the surface is nearest to this place.
    Round(DVec3, f64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bridge {
    /// Places its middle goes through on the way.
    pub path: Vec<DVec3>,
    /// How far it goes on straight out of the surface before it turns; None fits the ends.
    pub bow: Option<f64>,
    /// Size halfway, as part of that at the ends.
    pub middle: f64,
    /// Radius of the curve in which the surface goes over into the tube, whose outside it is.
    pub soft: f64,
}

/// What is wrong, and with which end, if it is one.
pub type Wrong = (Option<usize>, String);

const ROUND: usize = 24;
const SOFT_ROWS: usize = 6;
const MOST_ROWS: usize = 96;

fn at(m: &Mesh, i: u32) -> DVec3 {
    DVec3::from_array(m.positions[i as usize])
}

/// Middle of a line, and the way a lid over it faces.
fn lid(m: &Mesh, line: &[u32]) -> (DVec3, DVec3) {
    let n = line.len();
    let mid = line.iter().map(|i| at(m, *i)).sum::<DVec3>() / n as f64;
    let normal: DVec3 = (0..n)
        .map(|k| (at(m, line[k]) - mid).cross(at(m, line[(k + 1) % n]) - mid))
        .sum();
    (mid, normal.normalize_or_zero())
}

/// Turns edges between two triangles until none is longer than it need be (Delaunay).
fn even(all: &mut [[u32; 3]], at: &[DVec2]) {
    let p = |i: u32| at[i as usize];
    let flat = |t: [u32; 3]| (p(t[1]) - p(t[0])).perp_dot(p(t[2]) - p(t[0]));
    for _ in 0..all.len() * 4 {
        let mut by: BTreeMap<(u32, u32), (usize, u32)> = BTreeMap::new();
        for (i, t) in all.iter().enumerate() {
            for k in 0..3 {
                by.insert((t[k], t[(k + 1) % 3]), (i, t[(k + 2) % 3]));
            }
        }
        let mut done = BTreeSet::new();
        for (&(a, b), &(i, c)) in &by {
            let Some(&(j, d)) = by.get(&(b, a)) else {
                continue;
            };
            if a > b || done.contains(&i) || done.contains(&j) {
                continue;
            }
            let wide = |c: u32| (p(a) - p(c)).angle_to(p(b) - p(c)).abs();
            let new = [[c, a, d], [d, b, c]];
            if wide(c) + wide(d) > std::f64::consts::PI + 1e-6 && new.iter().all(|t| flat(*t) > 0.0)
            {
                (all[i], all[j]) = (new[0], new[1]);
                done.extend([i, j]);
            }
        }
        if done.is_empty() {
            break;
        }
    }
}

/// Cuts a round hole. Leaves the faces that made way in `gone`, adds those around it.
fn hole(
    m: &mut Mesh,
    place: DVec3,
    radius: f64,
    gone: &mut BTreeSet<usize>,
) -> Result<Vec<u32>, String> {
    let corners = |m: &Mesh, i: usize| -> Vec<DVec3> {
        m.faces[i].indices.iter().map(|i| at(m, *i)).collect()
    };
    let mut best = (f64::MAX, DVec3::ZERO, 0);
    for i in (0..m.faces.len()).filter(|i| !gone.contains(i)) {
        let p = corners(m, i);
        for t in triangulate_polygon(&p, m.face_normal(i)) {
            let q = nearest(place, t.map(|k| p[k as usize]));
            let d = q.distance_squared(place);
            if d < best.0 {
                best = (d, q, i);
            }
        }
    }
    let (_, mid, seed) = best;
    let mut normal = m.face_normal(seed);
    // What the surface around faces, not just the one facet.
    let close: DVec3 = (0..m.faces.len())
        .filter(|&i| corners(m, i).iter().any(|p| p.distance(mid) < radius))
        .map(|i| m.face_normal(i))
        .filter(|n| n.dot(normal) > 0.3)
        .sum();
    normal = (close + normal * 1e-3).normalize_or(normal);
    let (u, v) = normal.any_orthonormal_pair();
    let flat = |p: DVec3| DVec2::new((p - mid).dot(u), (p - mid).dot(v));
    let mut beside: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (i, f) in m.faces.iter().enumerate() {
        for k in 0..f.indices.len() {
            let (a, b) = (f.indices[k], f.indices[(k + 1) % f.indices.len()]);
            beside.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    // All faces a little wider disc touches; where the surface is too small for that, a
    // disc hardly wider.
    let spread = |wide: f64| -> Result<(BTreeSet<usize>, Vec<u32>), String> {
        let mut set = BTreeSet::from([seed]);
        let mut todo = vec![seed];
        while let Some(i) = todo.pop() {
            if m.face_normal(i).dot(normal) < 0.2 {
                return Err("the surface turns away within that radius: take a smaller one".into());
            }
            let f = &m.faces[i].indices;
            for k in 0..f.len() {
                let (a, b) = (f[k], f[(k + 1) % f.len()]);
                let (p, q) = (flat(at(m, a)), flat(at(m, b)));
                let t = (-p.dot(q - p) / (q - p).length_squared().max(1e-300)).clamp(0.0, 1.0);
                if (p + (q - p) * t).length() >= wide {
                    continue;
                }
                let sides = &beside[&(a.min(b), a.max(b))];
                if sides.len() != 2 {
                    return Err("the mesh has an edge within that radius".into());
                }
                for &s in sides {
                    if set.insert(s) {
                        todo.push(s);
                    }
                }
            }
        }
        let mut all = lines(borders(m, &set).into_iter().map(|e| (e.0, e.1)));
        if all.len() != 1 || !set.is_disjoint(gone) {
            return Err("there is no room for it: take a smaller radius".into());
        }
        Ok((set, all.swap_remove(0)))
    };
    let (set, rim) = spread(radius * 1.15).or_else(|_| spread(radius * 1.02))?;
    let edge: Vec<DVec2> = rim.iter().map(|i| flat(at(m, *i))).collect();
    let uv_of: BTreeMap<u32, [f32; 2]> = (set.iter().map(|i| &m.faces[*i]))
        .filter(|f| f.uvs.len() == f.indices.len())
        .flat_map(|f| f.indices.iter().copied().zip(f.uvs.iter().copied()))
        .collect();
    let has_uvs = rim.iter().all(|i| uv_of.contains_key(i));
    let (tag, first) = (m.faces[seed].tag.clone(), m.positions.len() as u32);
    let (mut ring, mut uvs) = (Vec::new(), Vec::new());
    for k in 0..ROUND {
        let a = k as f64 / ROUND as f64 * std::f64::consts::TAU;
        let q = DVec2::new(a.cos(), a.sin()) * radius;
        // On the surface that was there.
        let mut best = (f64::MIN, mid + u * q.x + v * q.y, [0.0; 2]);
        for &i in &set {
            let (p, f) = (corners(m, i), &m.faces[i]);
            for t in triangulate_polygon(&p, m.face_normal(i)) {
                let c = t.map(|k| flat(p[k as usize]));
                let all = (c[1] - c[0]).perp_dot(c[2] - c[0]);
                let w = [0, 1, 2].map(|k| {
                    let (a, b) = (c[(k + 1) % 3], c[(k + 2) % 3]);
                    (a - q).perp_dot(b - q) / all
                });
                let least = w[0].min(w[1]).min(w[2]);
                if all.abs() > 1e-300 && least > best.0 {
                    let on = (0..3).map(|k| p[t[k] as usize] * w[k]).sum();
                    let mut uv = [0.0; 2];
                    if has_uvs && f.uvs.len() == p.len() {
                        for (k, t) in t.iter().enumerate() {
                            for (to, from) in uv.iter_mut().zip(f.uvs[*t as usize]) {
                                *to += from * w[k] as f32;
                            }
                        }
                    }
                    best = (least, on, uv);
                }
            }
        }
        ring.push(best.1);
        uvs.push(best.2);
    }
    let inner: Vec<DVec2> = ring.iter().rev().map(|p| flat(*p)).collect();
    if area2(&edge) <= 0.0 {
        return Err("the surface is too folded there".into());
    }
    let mut ids = rim.clone();
    ids.extend((0..ROUND as u32).rev().map(|k| first + k));
    let mut corner: Vec<[f32; 2]> = Vec::new();
    if has_uvs {
        corner.extend(rim.iter().map(|i| uv_of[i]));
        corner.extend(uvs.iter().rev());
    }
    let mut round = fill(&edge, std::slice::from_ref(&inner));
    let flats: Vec<DVec2> = edge.iter().chain(&inner).copied().collect();
    even(&mut round, &flats);
    for t in round {
        m.faces.push(Face {
            indices: t.map(|i| ids[i as usize]).to_vec(),
            uvs: if has_uvs {
                t.map(|i| corner[i as usize]).to_vec()
            } else {
                Vec::new()
            },
            tag: tag.clone(),
        });
    }
    if let Some(c) = m.colors.get(rim[0] as usize).copied() {
        m.colors.resize(m.positions.len() + ROUND, c);
    }
    m.positions.extend(ring.iter().map(|p| p.to_array()));
    gone.extend(set);
    Ok((first..first + ROUND as u32).collect())
}

/// The middle of the tube: places close together, how far along they are, and which way its
/// own axes look there.
struct Way {
    places: Vec<(f64, DVec3, DQuat)>,
}

impl Way {
    fn new(stops: &[DVec3], out: DVec3, into: DVec3, ends: [f64; 2]) -> Way {
        const FINE: usize = 64;
        let n = stops.len();
        let heading = |i: usize, long: f64| match i {
            0 => out * long * ends[0],
            i if i == n - 1 => into * long * ends[1],
            i => (stops[i + 1] - stops[i - 1]).normalize_or(out) * long,
        };
        let mut all: Vec<(DVec3, DVec3)> = Vec::new();
        for i in 0..n - 1 {
            let (a, b) = (stops[i], stops[i + 1]);
            let long = a.distance(b);
            let (ta, tb) = (heading(i, long), heading(i + 1, long));
            for k in usize::from(i > 0)..=FINE {
                let t = k as f64 / FINE as f64;
                let (t2, t3) = (t * t, t * t * t);
                let p = a * (2.0 * t3 - 3.0 * t2 + 1.0)
                    + ta * (t3 - 2.0 * t2 + t)
                    + b * (3.0 * t2 - 2.0 * t3)
                    + tb * (t3 - t2);
                let way = a * (6.0 * t2 - 6.0 * t)
                    + ta * (3.0 * t2 - 4.0 * t + 1.0)
                    + b * (6.0 * t - 6.0 * t2)
                    + tb * (3.0 * t2 - 2.0 * t);
                all.push((p, way.normalize_or_zero()));
            }
        }
        let mut turn = DQuat::from_rotation_arc(DVec3::Z, out);
        let (mut far, mut last) = (0.0, all[0].0);
        let mut places = Vec::with_capacity(all.len());
        for (p, way) in all {
            let now = turn * DVec3::Z;
            if way != DVec3::ZERO {
                turn = (DQuat::from_rotation_arc(now, way) * turn).normalize();
            }
            far += p.distance(last);
            last = p;
            places.push((far, p, turn));
        }
        Way { places }
    }

    fn long(&self) -> f64 {
        self.places[self.places.len() - 1].0
    }

    fn turned_deg(&self) -> f64 {
        let ways = self.places.iter().map(|p| p.2 * DVec3::Z);
        let pairs = ways.clone().zip(ways.skip(1));
        pairs.map(|(a, b)| a.angle_between(b).to_degrees()).sum()
    }

    fn at(&self, far: f64) -> (DVec3, DQuat) {
        let i = self.places.partition_point(|p| p.0 < far);
        let i = i.clamp(1, self.places.len() - 1);
        let (a, b) = (&self.places[i - 1], &self.places[i]);
        let t = ((far - a.0) / (b.0 - a.0).max(1e-300)).clamp(0.0, 1.0);
        (a.1.lerp(b.1, t), a.2.slerp(b.2, t))
    }
}

/// An outline in the axes of the tube: across, and along it. `share`: how far round each is.
struct Outline {
    points: Vec<DVec3>,
    share: Vec<f64>,
    radius: f64,
}

impl Outline {
    fn new(points: Vec<DVec3>) -> Outline {
        let n = points.len();
        let mut share = vec![0.0];
        for i in 0..n {
            share.push(share[i] + points[i].distance(points[(i + 1) % n]));
        }
        let all = share.pop().unwrap_or(1.0).max(1e-300);
        share.iter_mut().for_each(|s| *s /= all);
        let radius = points.iter().map(|p| p.truncate().length()).sum::<f64>() / n as f64;
        Outline {
            points,
            share,
            radius,
        }
    }

    fn at(&self, share: f64) -> DVec3 {
        let (n, s) = (self.points.len(), share.rem_euclid(1.0));
        let i = self.share.partition_point(|x| *x <= s) - 1;
        let end = self.share.get(i + 1).copied().unwrap_or(1.0);
        let t = (s - self.share[i]) / (end - self.share[i]).max(1e-300);
        self.points[i].lerp(self.points[(i + 1) % n], t)
    }

    /// Begins with the point `k`.
    fn from(&self, k: usize) -> Outline {
        let mut points = self.points.clone();
        points.rotate_left(k);
        Outline::new(points)
    }
}

/// Joins two places of a mesh by a tube, tagged `bridge`, closed all round.
pub fn bridge(m: &Mesh, ends: &[End; 2], how: &Bridge) -> Result<Mesh, Wrong> {
    let mut out = m.clone();
    let mut gone = BTreeSet::new();
    for (i, e) in ends.iter().enumerate() {
        let End::Faces(f) = e else { continue };
        if f.is_empty() {
            return Err((Some(i), "no face is chosen".into()));
        }
        if !gone.is_disjoint(f) {
            return Err((Some(i), "both ends are the same faces".into()));
        }
        gone.extend(f);
    }
    let open = {
        let all = (0..m.faces.len()).collect();
        lines(borders(m, &all).into_iter().map(|e| (e.1, e.0)))
    };
    let mut rims: Vec<Vec<u32>> = Vec::new();
    for (i, e) in ends.iter().enumerate() {
        let bad = |text: &str| (Some(i), text.to_owned());
        rims.push(match e {
            End::Faces(f) => {
                let mut all = lines(borders(m, f).into_iter().map(|e| (e.0, e.1)));
                if all.len() != 1 {
                    let text = format!(
                        "the faces must be one patch without holes, these have {} outlines",
                        all.len()
                    );
                    return Err(bad(&text));
                }
                all.swap_remove(0)
            }
            End::Opening(p) => {
                let far = |l: &Vec<u32>| lid(m, l).0.distance(*p);
                let near = open.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
                let Some(line) = near else {
                    return Err(bad("the mesh has no opening: give a `radius` to cut one"));
                };
                if rims.contains(line) {
                    return Err(bad("both ends are nearest to the same opening"));
                }
                line.clone()
            }
            End::Round(p, r) => hole(&mut out, *p, *r, &mut gone).map_err(|e| (Some(i), e))?,
        });
    }
    let (a, na) = lid(&out, &rims[0]);
    let (b, nb) = lid(&out, &rims[1]);
    let apart = a.distance(b);
    if apart < 1e-9 || na == DVec3::ZERO || nb == DVec3::ZERO {
        return Err((None, "the two ends lie in one place".into()));
    }
    let mut stops = vec![a];
    stops.extend(&how.path);
    stops.push(b);
    if stops.windows(2).any(|s| s[0].distance(s[1]) < apart * 1e-6) {
        return Err((None, "two places on the path are the same".into()));
    }
    // Ends that look at each other need no bow, those that look the same way a wide one.
    let fit = if how.path.is_empty() {
        1.0 + (1.0 + na.dot(nb)) / 2.0
    } else {
        1.0
    };
    let bow = how.bow.unwrap_or(fit);
    // Ends that look away from each other have the mesh between them: a tunnel through it.
    let behind = |n: DVec3, from: DVec3, to: DVec3| n.dot((to - from).normalize_or_zero()) < -0.5;
    let tunnel =
        na.dot(nb) < 0.0 && behind(na, a, stops[1]) && behind(nb, b, stops[stops.len() - 2]);
    let out_of = if tunnel { -1.0 } else { 1.0 };
    let way = Way::new(&stops, na * out_of, nb * -out_of, [bow; 2]);
    let long = way.long();
    let first = way.at(0.0);
    let last = way.at(long);
    let local = |ids: &[u32], (mid, turn): (DVec3, DQuat)| {
        let back = turn.inverse();
        Outline::new(ids.iter().map(|i| back * (at(&out, *i) - mid)).collect())
    };
    let ids_a = rims[0].clone();
    let mut ids_b = rims[1].clone();
    ids_b.reverse();
    let (mut oa, mut ob) = (local(&ids_a, first), local(&ids_b, last));
    let least = oa.radius.min(ob.radius);
    if how.soft >= least * 0.95 || how.soft * 2.0 >= long {
        let text = format!(
            "`soft` must be less than the radius of the ends, {least:.4}, and half the length, {:.4}",
            long / 2.0
        );
        return Err((None, text));
    }
    // Begin where the two fit best, so that it does not wring.
    let (n, k) = (oa.points.len(), ob.points.len());
    let size = ob.radius / oa.radius;
    let off = |o: &Outline| -> f64 {
        (0..48)
            .map(|i| {
                let s = f64::from(i) / 48.0;
                let (p, q) = (oa.at(s).truncate() * size, o.at(s).truncate());
                p.distance_squared(q)
            })
            .sum()
    };
    let begin = (0..k).min_by(|x, y| off(&ob.from(*x)).total_cmp(&off(&ob.from(*y))));
    let begin = begin.unwrap_or(0);
    ob = ob.from(begin);
    ids_b.rotate_left(begin);
    let count = n.max(k);
    let around: Vec<(DVec3, DVec3, f64)> = (0..count)
        .map(|i| {
            let s = if n >= k { oa.share[i] } else { ob.share[i] };
            let p = if n == count { oa.points[i] } else { oa.at(s) };
            let q = if k == count { ob.points[i] } else { ob.at(s) };
            (p, q, s)
        })
        .collect();
    oa.points.clear();
    // Rows: close together where the surface curves over, and where the tube does.
    let rows = (way.turned_deg() / 8.0).max(if how.middle == 1.0 { 1.0 } else { 12.0 });
    let rows = (rows.ceil() as usize).min(MOST_ROWS);
    let r = how.soft;
    let curve = |k: usize| {
        // The first hardly leaves the surface, which then is shaded as if it went on.
        let part = if k == 0 {
            0.02
        } else {
            k as f64 / SOFT_ROWS as f64
        };
        let a = part * std::f64::consts::FRAC_PI_2;
        r * (1.0 - a.cos())
    };
    let soft: Vec<f64> = (0..=SOFT_ROWS).filter(|_| r > 0.0).map(curve).collect();
    let mut fars = soft.clone();
    fars.extend((1..rows).map(|i| r + (long - 2.0 * r) * i as f64 / rows as f64));
    fars.extend(soft.iter().rev().map(|x| long - x));
    let step = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    // How much of the rim's own unevenness is left, and how much narrower it is.
    let fade = r.max(least);
    let narrow = |x: f64, radius: f64| {
        let e = r - (r * r - (r - x).max(0.0).powi(2)).max(0.0).sqrt();
        1.0 - (r - e) / radius
    };
    let white = out.colors.get(ids_a[0] as usize).copied();
    let mut rings: Vec<(Vec<u32>, f64)> = Vec::new();
    for far in fars {
        let (mid, turn) = way.at(far);
        let s = far / long;
        let t = step(s);
        let waist = 1.0 + (how.middle - 1.0) * step(s / 0.4) * step((1.0 - s) / 0.4);
        let (ra, rb) = (narrow(far, oa.radius), narrow(long - far, ob.radius));
        let scale = (ra + (rb - ra) * t) * waist;
        let (wa, wb) = (1.0 - far / fade, 1.0 - (long - far) / fade);
        let start = out.positions.len() as u32;
        for (p, q, _) in &around {
            let across = p.truncate().lerp(q.truncate(), t) * scale;
            let along = p.z * wa.max(0.0).powi(2) + q.z * wb.max(0.0).powi(2);
            let at = mid + turn * across.extend(along);
            out.positions.push(at.to_array());
        }
        rings.push(((start..start + count as u32).collect(), far));
    }
    if let Some(c) = white {
        out.colors.resize(out.positions.len(), c);
    }
    let round = std::f64::consts::TAU * oa.radius;
    let shares: Vec<f64> = around.iter().map(|a| a.2).collect();
    let mut all = vec![(ids_a, 0.0, oa.share)];
    all.extend(rings.into_iter().map(|(r, far)| (r, far, shares.clone())));
    all.push((ids_b, long, ob.share));
    let mut faces: Vec<Face> = Vec::new();
    for pair in all.windows(2) {
        let [(low, x, sl), (high, y, sh)] = pair else {
            continue;
        };
        let (vl, vh) = ((x / round) as f32, (y / round) as f32);
        let uv = |s: &[f64], i: usize, v: f32| [s.get(i).copied().unwrap_or(1.0) as f32, v];
        let mut add = |indices: Vec<u32>, uvs: Vec<[f32; 2]>| {
            faces.push(Face {
                indices,
                uvs,
                tag: Some("bridge".into()),
            });
        };
        let (n, k) = (low.len(), high.len());
        let (mut i, mut j) = (0, 0);
        while i < n || j < k {
            let (p, q) = (low[i % n], high[j % k]);
            let (up, uq) = (uv(sl, i, vl), uv(sh, j, vh));
            let ahead = |s: &[f64], i: usize| s.get(i + 1).copied().unwrap_or(1.0);
            if n == k {
                let (p2, q2) = (low[(i + 1) % n], high[(j + 1) % k]);
                add(
                    vec![p, p2, q2, q],
                    vec![up, uv(sl, i + 1, vl), uv(sh, j + 1, vh), uq],
                );
                (i, j) = (i + 1, j + 1);
            } else if j >= k || (i < n && ahead(sl, i) <= ahead(sh, j)) {
                add(
                    vec![p, low[(i + 1) % n], q],
                    vec![up, uv(sl, i + 1, vl), uq],
                );
                i += 1;
            } else {
                add(
                    vec![p, high[(j + 1) % k], q],
                    vec![up, uv(sh, j + 1, vh), uq],
                );
                j += 1;
            }
        }
    }
    let mut i = 0;
    out.faces.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    out.faces.extend(faces);
    compact(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Bridge = Bridge {
        path: Vec::new(),
        bow: None,
        middle: 1.0,
        soft: 0.0,
    };

    fn closed(m: &Mesh) {
        let all = (0..m.faces.len()).collect();
        assert_eq!(borders(m, &all), vec![]);
        assert!(m.faces.iter().all(|f| f.uvs.len() == f.indices.len()));
    }

    fn two() -> Mesh {
        let mut m = Mesh::cuboid([1.0; 3]);
        let n = m.positions.len() as u32;
        for p in m.positions.clone() {
            m.positions.push([p[0] + 3.0, p[1], p[2]]);
        }
        for mut f in m.faces.clone() {
            f.indices.iter_mut().for_each(|i| *i += n);
            m.faces.push(f);
        }
        m
    }

    fn facing(m: &Mesh, way: DVec3, x: std::ops::Range<f64>) -> End {
        let on = |i: &usize| {
            let mid = at(m, m.faces[*i].indices[0]).x;
            m.face_normal(*i).dot(way) > 0.9 && x.contains(&mid)
        };
        End::Faces((0..m.faces.len()).filter(on).collect())
    }

    #[test]
    fn two_boxes_become_a_bar() {
        let m = two();
        let ends = [
            facing(&m, DVec3::X, 0.0..1.0),
            facing(&m, -DVec3::X, 2.0..3.0),
        ];
        let out = bridge(&m, &ends, &PLAIN).unwrap();
        closed(&out);
        assert!((out.volume() - 4.0).abs() < 1e-9, "{}", out.volume());
        let thin = Bridge {
            middle: 0.5,
            ..PLAIN
        };
        let v = bridge(&m, &ends, &thin).unwrap().volume();
        assert!((2.6..3.6).contains(&v), "{v}");
        // The same from openings, and a soft start.
        let mut open = m.clone();
        let [End::Faces(a), End::Faces(b)] = &ends else {
            unreachable!()
        };
        let mut i = 0;
        open.faces.retain(|_| {
            i += 1;
            !a.contains(&(i - 1)) && !b.contains(&(i - 1))
        });
        let spots = [
            End::Opening(DVec3::new(0.6, 0.0, 0.0)),
            End::Opening(DVec3::new(2.0, 0.0, 0.0)),
        ];
        let out = bridge(&open, &spots, &PLAIN).unwrap();
        closed(&out);
        assert!((out.volume() - 4.0).abs() < 1e-9);
        let soft = Bridge { soft: 0.2, ..PLAIN };
        let out = bridge(&open, &spots, &soft).unwrap();
        closed(&out);
        assert!((2.5..3.5).contains(&out.volume()));
        assert!(bridge(&open, &[spots[0].clone(), spots[0].clone()], &PLAIN).is_err());
        assert_eq!(bridge(&m, &spots, &PLAIN).unwrap_err().0, Some(0));
    }

    #[test]
    fn a_handle_grows_out_of_a_ball() {
        let m = Mesh::uv_sphere(1.0, 48, 24);
        let ends = [0.5, -0.5].map(|y| End::Round(DVec3::new(1.0, y, 0.0), 0.12));
        let how = Bridge {
            soft: 0.04,
            ..PLAIN
        };
        let out = bridge(&m, &ends, &how).unwrap();
        closed(&out);
        // A ring hangs on it: one hole through the whole.
        let edges: usize = out.faces.iter().map(|f| f.indices.len()).sum::<usize>() / 2;
        let euler = out.positions.len() as i64 - edges as i64 + out.faces.len() as i64;
        assert_eq!(euler, 0);
        let b = out.local_bounds();
        assert!((1.2..1.8).contains(&b.max.x), "{b:?}");
        // As thick halfway as said: 0.08 in radius.
        let high = out.positions.iter().filter(|p| p[0] > 1.1);
        let wide = high.map(|p| p[2].abs()).fold(0.0, f64::max);
        assert!((wide - 0.08).abs() < 0.002, "{wide}");
        assert!(out.volume() > m.volume());
        let far = Bridge {
            path: vec![DVec3::new(2.5, 0.0, 0.0)],
            ..PLAIN
        };
        let b = bridge(&m, &ends, &far).unwrap().local_bounds();
        assert!((b.max.x - 2.62).abs() < 0.02, "{b:?}");
        let wide = [End::Round(DVec3::X, 3.0), ends[1].clone()];
        assert_eq!(bridge(&m, &wide, &PLAIN).unwrap_err().0, Some(0));
        // A hole right through a box: both ends inwards.
        let box_ = Mesh::cuboid([1.0; 3]);
        let ends = [1.0, -1.0].map(|x| End::Round(DVec3::X * x, 0.2));
        let out = bridge(&box_, &ends, &PLAIN).unwrap();
        closed(&out);
        let round = 12.0 * 0.04 * (std::f64::consts::TAU / 24.0).sin();
        assert!(
            (out.volume() - 1.0 + round).abs() < 1e-9,
            "{}",
            out.volume()
        );
    }
}

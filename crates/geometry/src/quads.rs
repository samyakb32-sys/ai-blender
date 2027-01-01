//! A new skin of four-sided faces that run along the form, all about the same size.
//!
//! Two fields are smoothed over the surface: which way the sides of the squares go, and where
//! their corners lie. Points that belong to the same corner are then drawn together one edge at
//! a time, which cannot tear the surface, and the triangles left are joined in pairs.

use crate::modify::{self, Skin};
use crate::{Face, Mesh};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Edge = (u32, u32);

fn edge(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

/// How free a point is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Tie {
    Free,
    /// Slides along a hard edge or a border.
    Line,
    Fixed,
}

/// Triangles that know which are at each point.
struct Net {
    at: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    tags: Vec<u32>,
    /// Empty for those that are gone.
    of: Vec<Vec<u32>>,
    hard: BTreeSet<Edge>,
    tie: Vec<Tie>,
}

impl Net {
    fn index(&mut self) {
        self.of = vec![Vec::new(); self.at.len()];
        for (t, c) in self.tris.iter().enumerate() {
            c.iter().for_each(|i| self.of[*i as usize].push(t as u32));
        }
    }

    fn around(&self, v: u32) -> Vec<u32> {
        let all = self.of[v as usize].iter();
        let mut out: Vec<u32> = all
            .flat_map(|t| self.tris[*t as usize])
            .filter(|i| *i != v)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn sharing(&self, a: u32, b: u32) -> Vec<u32> {
        let has = |t: &&u32| self.tris[**t as usize].contains(&b);
        self.of[a as usize].iter().filter(has).copied().collect()
    }

    fn cross(&self, [a, b, c]: [u32; 3]) -> DVec3 {
        let [a, b, c] = [a, b, c].map(|i| self.at[i as usize]);
        (b - a).cross(c - a)
    }

    fn normals(&self) -> Vec<DVec3> {
        let mut out = vec![DVec3::ZERO; self.at.len()];
        for t in &self.tris {
            let n = self.cross(*t);
            t.iter().for_each(|i| out[*i as usize] += n);
        }
        out.into_iter()
            .map(|n| n.try_normalize().unwrap_or(DVec3::Y))
            .collect()
    }

    fn edges(&self) -> Vec<Edge> {
        let sides = |t: &[u32; 3]| [0, 1, 2].map(|k| edge(t[k], t[(k + 1) % 3]));
        let mut out: Vec<Edge> = self.tris.iter().flat_map(sides).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Which points a hard edge passes, and where several meet or one turns.
    fn tie(&mut self) {
        let mut ways: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (a, b) in &self.hard {
            ways.entry(*a).or_default().push(*b);
            ways.entry(*b).or_default().push(*a);
        }
        self.tie = vec![Tie::Free; self.at.len()];
        for (v, to) in ways {
            let at = self.at[v as usize];
            let way = |i: u32| (self.at[i as usize] - at).normalize_or_zero();
            self.tie[v as usize] = match to[..] {
                [a, b] if way(a).dot(way(b)) < -0.6 => Tie::Line,
                _ => Tie::Fixed,
            };
        }
    }

    /// Halves every edge longer than `most` until there is none.
    fn refine(&mut self, most: f64) {
        for _ in 0..40 {
            let mut mid: HashMap<Edge, u32> = HashMap::new();
            for (a, b) in self.edges() {
                let (p, q) = (self.at[a as usize], self.at[b as usize]);
                if p.distance(q) > most {
                    mid.insert((a, b), self.at.len() as u32);
                    self.at.push((p + q) * 0.5);
                    if self.hard.remove(&(a, b)) {
                        let m = self.at.len() as u32 - 1;
                        self.hard.extend([edge(a, m), edge(m, b)]);
                    }
                }
            }
            if mid.is_empty() {
                break;
            }
            let (tris, tags) = (
                std::mem::take(&mut self.tris),
                std::mem::take(&mut self.tags),
            );
            for (t, tag) in tris.into_iter().zip(tags) {
                let m = [0, 1, 2].map(|k| mid.get(&edge(t[k], t[(k + 1) % 3])).copied());
                let new: Vec<[u32; 3]> = match m {
                    [None, None, None] => vec![t],
                    [Some(x), Some(y), Some(z)] => {
                        vec![[t[0], x, z], [x, t[1], y], [z, y, t[2]], [x, y, z]]
                    }
                    _ => {
                        // Turned so that the first side is cut, and the last is not.
                        let k = (0..3)
                            .find(|k| m[*k].is_some() && m[(k + 2) % 3].is_none())
                            .unwrap_or(0);
                        let [a, b, c] = [0, 1, 2].map(|i| t[(k + i) % 3]);
                        let x = m[k].unwrap_or(a);
                        match m[(k + 1) % 3] {
                            None => vec![[a, x, c], [x, b, c]],
                            Some(y) => vec![[x, b, y], [a, x, y], [a, y, c]],
                        }
                    }
                };
                self.tags.extend(new.iter().map(|_| tag));
                self.tris.extend(new);
            }
            self.index();
            self.round_off();
        }
    }

    /// Turns edges where the surface is flat, so that no triangle is thinner than it must be.
    fn round_off(&mut self) {
        let wide = |p: DVec3, a: DVec3, b: DVec3| (a - p).angle_between(b - p);
        for _ in 0..3 {
            let turned = self.turn(|n, [a, b, c, d]| {
                let [p, q, r, s] = [a, b, c, d].map(|i| n.at[i as usize]);
                let flat = n.cross([a, b, c]).normalize_or_zero();
                let other = n.cross([b, a, d]).normalize_or_zero();
                flat.dot(other) > 0.99 && wide(r, p, q) + wide(s, p, q) > 3.2
            });
            if turned == 0 {
                break;
            }
        }
    }

    /// Turns each edge a-b between c and d that `want` says, unless that would fold something.
    fn turn(&mut self, want: impl Fn(&Net, [u32; 4]) -> bool) -> usize {
        let mut count = 0;
        for (a, b) in self.edges() {
            if self.hard.contains(&(a, b)) {
                continue;
            }
            let both = self.sharing(a, b);
            let [s, t] = both[..] else { continue };
            let far = |t: u32| {
                let c = self.tris[t as usize];
                let k = c.iter().position(|i| *i != a && *i != b).unwrap_or(0);
                (c[k], c[(k + 1) % 3] == a)
            };
            let ((mut c, first), (mut d, _)) = (far(s), far(t));
            let (mut s, mut t) = (s, t);
            if !first {
                (s, t, c, d) = (t, s, d, c);
            }
            if c == d || !self.sharing(c, d).is_empty() || !want(self, [a, b, c, d]) {
                continue;
            }
            let was = (self.cross([a, b, c]).normalize_or_zero()
                + self.cross([b, a, d]).normalize_or_zero())
            .normalize_or_zero();
            let new = [[a, d, c], [d, b, c]];
            let small = self.at[c as usize].distance_squared(self.at[d as usize]) * 0.05;
            if new.iter().any(|n| {
                let n = self.cross(*n);
                n.length() < small || n.normalize_or_zero().dot(was) < 0.5
            }) {
                continue;
            }
            self.tris[s as usize] = new[0];
            self.tris[t as usize] = new[1];
            self.of[a as usize].retain(|x| *x != t);
            self.of[b as usize].retain(|x| *x != s);
            self.of[c as usize].push(t);
            self.of[d as usize].push(s);
            count += 1;
        }
        count
    }

    /// Draws `a` into `b`, if nothing tears or folds by it.
    fn join(&mut self, a: u32, b: u32, ways: &[DVec3]) -> bool {
        if self.tie[a as usize] > self.tie[b as usize] || self.tie[a as usize] == Tie::Fixed {
            return false;
        }
        let hard = self.hard.contains(&edge(a, b));
        if self.tie[a as usize] == Tie::Line && !hard {
            return false;
        }
        let gone = self.sharing(a, b);
        let (na, nb) = (self.around(a), self.around(b));
        let shared: Vec<u32> = na.iter().filter(|i| nb.contains(i)).copied().collect();
        if gone.is_empty() || shared.len() != gone.len() {
            return false;
        }
        // The last triangles of something small stay. At a border there is one point more.
        let few = |c: &u32| {
            let n = self.of[*c as usize].len();
            n < 2 || (n <= 3 && self.around(*c).len() == n)
        };
        if shared.iter().any(few) {
            return false;
        }
        // One inside of a triangle only leaves it empty.
        let inside = na.len() == 3 && self.of[a as usize].len() == 3;
        for t in &self.of[a as usize] {
            if inside || gone.contains(t) {
                continue;
            }
            let was = self.tris[*t as usize];
            let new = was.map(|i| if i == a { b } else { i });
            let n = self.cross(new);
            let side = ways[b as usize] + ways[a as usize] + self.cross(was).normalize_or_zero();
            let long = (0..3)
                .map(|k| {
                    self.at[new[k] as usize].distance_squared(self.at[new[(k + 1) % 3] as usize])
                })
                .fold(0.0, f64::max);
            if n.length() < long * 0.02 || n.normalize_or_zero().dot(side.normalize_or_zero()) < 0.2
            {
                return false;
            }
        }
        if self.tie[a as usize] == Tie::Line {
            for c in &na {
                if self.hard.remove(&edge(a, *c)) && *c != b {
                    self.hard.insert(edge(b, *c));
                }
            }
        }
        for t in std::mem::take(&mut self.of[a as usize]) {
            if gone.contains(&t) {
                for i in self.tris[t as usize] {
                    self.of[i as usize].retain(|x| *x != t);
                }
                self.tris[t as usize] = [u32::MAX; 3];
            } else {
                for i in &mut self.tris[t as usize] {
                    if *i == a {
                        *i = b;
                    }
                }
                self.of[b as usize].push(t);
            }
        }
        true
    }

    fn tidy(&mut self) {
        let live: Vec<bool> = self.tris.iter().map(|t| t[0] != u32::MAX).collect();
        let mut k = live.iter();
        self.tags.retain(|_| *k.next().unwrap_or(&false));
        self.tris.retain(|t| t[0] != u32::MAX);
        self.index();
    }
}

/// One size of the surface's points, for the fields to settle on: the next has half as many.
#[derive(Default)]
struct Level {
    at: Vec<DVec3>,
    way: Vec<DVec3>,
    area: Vec<f64>,
    near: Vec<Vec<(u32, f64)>>,
    /// Along a hard edge, and through which place.
    held: Vec<Option<(DVec3, DVec3, bool)>>,
    /// Which point of the next level each went into.
    up: Vec<u32>,
}

impl Level {
    fn of(net: &Net, ways: &[DVec3]) -> Level {
        let n = net.at.len();
        let mut area = vec![0.0; n];
        for t in &net.tris {
            let a = net.cross(*t).length() / 6.0;
            t.iter().for_each(|i| area[*i as usize] += a);
        }
        let mut near = vec![Vec::new(); n];
        for (a, b) in net.edges() {
            near[a as usize].push((b, 1.0));
            near[b as usize].push((a, 1.0));
        }
        let mut held = vec![None; n];
        for (a, b) in &net.hard {
            let (p, q) = (net.at[*a as usize], net.at[*b as usize]);
            for (v, at) in [(*a as usize, p), (*b as usize, q)] {
                let way = (q - p) - ways[v] * (q - p).dot(ways[v]);
                if let Some(way) = way.try_normalize() {
                    held[v] = Some((way, at, net.tie[v] == Tie::Fixed));
                }
            }
        }
        Level {
            at: net.at.clone(),
            way: ways.to_vec(),
            area,
            near,
            held,
            up: Vec::new(),
        }
    }

    /// Joins neighbours in pairs.
    fn halved(&mut self) -> Level {
        let n = self.at.len();
        let mut pairs: Vec<(f64, u32, u32)> = Vec::new();
        for (i, near) in self.near.iter().enumerate() {
            for (j, _) in near.iter().filter(|(j, _)| *j as usize > i) {
                let j = *j as usize;
                let (a, b) = (self.area[i], self.area[j]);
                let alike = if a > b { b / a } else { a / b };
                pairs.push((self.way[i].dot(self.way[j]) * alike, i as u32, j as u32));
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        self.up = vec![u32::MAX; n];
        let mut next = Level::default();
        let mut add = |me: &mut Level, of: &[usize]| {
            let k = next.at.len() as u32;
            let area: f64 = of.iter().map(|i| me.area[*i]).sum();
            let mean = |f: &dyn Fn(usize) -> DVec3| -> DVec3 {
                let all = of.iter().map(|i| f(*i) * me.area[*i].max(1e-300));
                all.sum::<DVec3>() / area.max(1e-300)
            };
            next.at.push(mean(&|i| me.at[i]));
            let way = mean(&|i| me.way[i])
                .try_normalize()
                .unwrap_or(me.way[of[0]]);
            next.way.push(way);
            next.area.push(area);
            let held = of.iter().filter_map(|i| me.held[*i]);
            let held = held.reduce(|a, b| if b.2 && !a.2 { b } else { a });
            next.held.push(held);
            of.iter().for_each(|i| me.up[*i] = k);
        };
        for (_, a, b) in pairs {
            let (a, b) = (a as usize, b as usize);
            if self.up[a] == u32::MAX && self.up[b] == u32::MAX {
                add(self, &[a, b]);
            }
        }
        for i in 0..n {
            if self.up[i] == u32::MAX {
                add(self, &[i]);
            }
        }
        let mut near: Vec<BTreeMap<u32, f64>> = vec![BTreeMap::new(); next.at.len()];
        for (i, all) in self.near.iter().enumerate() {
            let a = self.up[i];
            for (j, w) in all {
                let b = self.up[*j as usize];
                if a != b {
                    *near[a as usize].entry(b).or_default() += w;
                }
            }
        }
        next.near = near.into_iter().map(|n| n.into_iter().collect()).collect();
        next
    }

    /// Turns each way like those beside it, a quarter turn being the same.
    fn settle_ways(&self, q: &mut [DVec3]) {
        for i in 0..q.len() {
            let n = self.way[i];
            let (mut sum, mut weight) = (q[i], 0.0);
            for (j, w) in &self.near[i] {
                let j = *j as usize;
                let (a, b) = alike(sum, n, q[j], self.way[j]);
                let new = a * weight + b * *w;
                let new = new - n * n.dot(new);
                if let Some(new) = new.try_normalize() {
                    sum = new;
                    weight += w;
                }
            }
            if let Some((way, _, _)) = self.held[i] {
                sum = alike(way, n, sum, n).0;
                sum = (sum - n * n.dot(sum)).normalize_or(sum);
            }
            q[i] = sum;
        }
    }

    /// Moves each corner to where those beside it have theirs, a step of `long` being the same.
    fn settle_places(&self, q: &[DVec3], p: &mut [DVec3], long: f64) {
        for i in 0..p.len() {
            let (v, n) = (self.at[i], self.way[i]);
            let (mut sum, mut weight) = (p[i], 0.0);
            for (j, w) in &self.near[i] {
                let j = *j as usize;
                let here = (v, n, q[i], sum);
                let there = (self.at[j], self.way[j], q[j], p[j]);
                let (a, b) = same_corner(here, there, long);
                sum = (a * weight + b * *w) / (weight + w);
                sum -= n * n.dot(sum - v);
                weight += w;
            }
            match self.held[i] {
                Some((_, at, true)) => sum = at,
                Some((way, at, false)) => sum = at + way * way.dot(sum - at),
                None => {}
            }
            p[i] = corner(sum, q[i], n, v, long);
        }
    }
}

/// Two directions on two surfaces, each turned by quarters until they go the same way.
fn alike(a: DVec3, n: DVec3, b: DVec3, m: DVec3) -> (DVec3, DVec3) {
    let (ours, theirs) = ([a, n.cross(a)], [b, m.cross(b)]);
    let mut best = (-1.0, ours[0], theirs[0]);
    for x in ours {
        for y in theirs {
            let d = x.dot(y);
            if d.abs() > best.0 {
                best = (d.abs(), x, if d < 0.0 { -y } else { y });
            }
        }
    }
    (best.1, best.2)
}

/// The corner of the squares through `p` that is nearest to `v`.
fn corner(p: DVec3, q: DVec3, n: DVec3, v: DVec3, long: f64) -> DVec3 {
    let (t, d) = (n.cross(q), v - p);
    p + q * ((q.dot(d) / long).round() * long) + t * ((t.dot(d) / long).round() * long)
}

type Place = (DVec3, DVec3, DVec3, DVec3);

/// Of the corners of both near the middle between them, the two that are nearest.
fn same_corner(a: Place, b: Place, long: f64) -> (DVec3, DVec3) {
    let (v0, n0, v1, n1) = (a.0, a.1, b.0, b.1);
    let c = n0.dot(n1);
    let k = 1.0 / (1.0 - c * c + 1e-4);
    let (x, y) = (n0.dot(v1 - v0), n1.dot(v0 - v1));
    // Where both planes meet, nearest to the middle.
    let (l0, l1) = (2.0 * (x - c * y) * k, 2.0 * (y - c * x) * k);
    let mid = (v0 + v1) * 0.5 + (n0 * l0 + n1 * l1) * 0.25;
    let four = |(_, n, q, p): Place| {
        let (t, d) = (n.cross(q), mid - p);
        let (i, j) = ((q.dot(d) / long).floor(), (t.dot(d) / long).floor());
        [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
            .map(|(x, y)| p + q * ((i + x) * long) + t * ((j + y) * long))
    };
    let mut best = (f64::INFINITY, a.3, b.3);
    let theirs = four(b);
    for p in four(a) {
        for q in theirs {
            let d = p.distance_squared(q);
            if d < best.0 {
                best = (d, p, q);
            }
        }
    }
    (best.1, best.2)
}

/// Ways and corners for every point.
fn fields(net: &Net, ways: &[DVec3], long: f64) -> (Vec<DVec3>, Vec<DVec3>) {
    let mut levels = vec![Level::of(net, ways)];
    while let Some(last) = levels.last_mut() {
        let n = last.at.len();
        let next = last.halved();
        if n <= 1 || next.at.len() * 20 > n * 19 {
            break;
        }
        levels.push(next);
    }
    let mut q: Vec<DVec3> = Vec::new();
    for (k, l) in levels.iter().enumerate().rev() {
        q = if k + 1 == levels.len() {
            let one = |n: &DVec3| n.any_orthonormal_vector();
            l.way.iter().map(one).collect()
        } else {
            let down = |i: usize| {
                let (q, n) = (q[l.up[i] as usize], l.way[i]);
                (q - n * n.dot(q)).normalize_or(n.any_orthonormal_vector())
            };
            (0..l.at.len()).map(down).collect()
        };
        (0..8).for_each(|_| l.settle_ways(&mut q));
    }
    // The ways of every level again, as the places need them.
    let mut all = vec![q];
    for l in &levels[..levels.len() - 1] {
        let fine = &all[all.len() - 1];
        let n = l.up.iter().max().map_or(0, |m| *m as usize + 1);
        let mut up: Vec<Option<DVec3>> = vec![None; n];
        for (i, k) in l.up.iter().enumerate() {
            up[*k as usize].get_or_insert(fine[i]);
        }
        let next = &levels[all.len()];
        let flat = |(q, n): (Option<DVec3>, &DVec3)| {
            let q = q.unwrap_or_default();
            (q - *n * n.dot(q)).normalize_or(n.any_orthonormal_vector())
        };
        let mut up: Vec<DVec3> = up.into_iter().zip(&next.way).map(flat).collect();
        next.settle_ways(&mut up);
        all.push(up);
    }
    let mut p: Vec<DVec3> = Vec::new();
    for (k, l) in levels.iter().enumerate().rev() {
        p = if k + 1 == levels.len() {
            l.at.clone()
        } else {
            let down = |i: usize| {
                let p = p[l.up[i] as usize];
                p - l.way[i] * l.way[i].dot(p - l.at[i])
            };
            (0..l.at.len()).map(down).collect()
        };
        (0..8).for_each(|_| l.settle_places(&all[k], &mut p, long));
    }
    (all.swap_remove(0), p)
}

/// Hard edges: borders, sharp bends, and where a tag ends. Short ones amid something smooth,
/// as in a rough scan, do not count.
fn hard(net: &Net, crease_deg: f64, long: f64) -> BTreeSet<Edge> {
    let least = crease_deg.to_radians().cos();
    let way = |t: u32| net.cross(net.tris[t as usize]).normalize_or_zero();
    let mut out: BTreeMap<Edge, bool> = BTreeMap::new();
    for (a, b) in net.edges() {
        let must = match net.sharing(a, b)[..] {
            [s, t] if net.tags[s as usize] == net.tags[t as usize] => {
                if way(s).dot(way(t)) >= least {
                    continue;
                }
                false
            }
            _ => true,
        };
        out.insert((a, b), must);
    }
    // Which hang together, and how long that is.
    let mut to: HashMap<u32, Vec<u32>> = HashMap::new();
    for (a, b) in out.keys() {
        to.entry(*a).or_default().push(*b);
        to.entry(*b).or_default().push(*a);
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut drop: HashSet<u32> = HashSet::new();
    for start in out.keys().map(|e| e.0) {
        if !seen.insert(start) {
            continue;
        }
        let (mut open, mut group) = (vec![start], Vec::new());
        let (mut sum, mut keep) = (0.0, false);
        while let Some(v) = open.pop() {
            group.push(v);
            for w in &to[&v] {
                sum += net.at[v as usize].distance(net.at[*w as usize]) * 0.5;
                keep |= out[&edge(v, *w)];
                if seen.insert(*w) {
                    open.push(*w);
                }
            }
        }
        if !keep && sum < long * 3.0 {
            drop.extend(group);
        }
    }
    out.into_keys().filter(|e| !drop.contains(&e.0)).collect()
}

/// How far from a square the two triangles at an edge are together: 0 for one, 1 and more for
/// none at all.
fn off_square(at: &[DVec3], four: [u32; 4]) -> f64 {
    let p = four.map(|i| at[i as usize]);
    let mut worst: f64 = 0.0;
    let way = |k: usize| (p[(k + 1) % 4] - p[k]).cross(p[(k + 3) % 4] - p[k]);
    let whole = (way(0) + way(2)).normalize_or_zero();
    for k in 0..4 {
        let (a, b) = (p[(k + 1) % 4] - p[k], p[(k + 3) % 4] - p[k]);
        let turn = a.angle_between(b).to_degrees();
        let turn = if way(k).dot(whole) < 0.0 {
            360.0 - turn
        } else {
            turn
        };
        worst = worst.max((turn - 90.0).abs() / 90.0);
    }
    worst
}

/// Joins triangles in pairs, the best first. Returns faces of three or four, with their tags.
fn paired(net: &Net) -> Vec<(Vec<u32>, u32)> {
    const MOST: f64 = 0.75;
    let mut all: Vec<(f64, [u32; 2], [u32; 4])> = Vec::new();
    for (a, b) in net.edges() {
        if net.hard.contains(&(a, b)) {
            continue;
        }
        let [s, t] = net.sharing(a, b)[..] else {
            continue;
        };
        let far = |t: u32| {
            let c = net.tris[t as usize];
            let k = c.iter().position(|i| *i != a && *i != b).unwrap_or(0);
            (c[k], c[(k + 1) % 3] == a)
        };
        let ((c, first), (d, _)) = (far(s), far(t));
        let four = if first { [a, d, b, c] } else { [a, c, b, d] };
        let off = off_square(&net.at, four);
        if off < MOST {
            all.push((off, [s, t], four));
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let n = net.tris.len();
    let mut by = vec![Vec::new(); n];
    for (k, (_, two, _)) in all.iter().enumerate() {
        two.iter().for_each(|t| by[*t as usize].push(k));
    }
    let mut with = vec![usize::MAX; n];
    for (k, (_, [s, t], _)) in all.iter().enumerate() {
        let (s, t) = (*s as usize, *t as usize);
        if with[s] == usize::MAX && with[t] == usize::MAX {
            (with[s], with[t]) = (k, k);
        }
    }
    // Two left over that others lie between: the pairs on the way change partners.
    for s in 0..n {
        if with[s] != usize::MAX {
            continue;
        }
        let mut from: HashMap<usize, (usize, usize)> = HashMap::new();
        let (mut ring, mut end) = (vec![s], None);
        for _ in 0..6 {
            let mut next = Vec::new();
            for t in ring {
                for k in &by[t] {
                    let two = all[*k].1.map(|t| t as usize);
                    let o = if two[0] == t { two[1] } else { two[0] };
                    if o == s || from.contains_key(&o) {
                        continue;
                    }
                    from.insert(o, (t, *k));
                    if with[o] == usize::MAX {
                        end = end.or(Some(o));
                        continue;
                    }
                    let two = all[with[o]].1.map(|t| t as usize);
                    let mate = if two[0] == o { two[1] } else { two[0] };
                    if mate != s && !from.contains_key(&mate) {
                        from.insert(mate, (o, with[o]));
                        next.push(mate);
                    }
                }
            }
            if end.is_some() {
                break;
            }
            ring = next;
        }
        let mut o = match end {
            Some(o) => o,
            None => continue,
        };
        // Back along the way, taking every other edge.
        loop {
            let (t, k) = from[&o];
            (with[o], with[t]) = (k, k);
            if t == s {
                break;
            }
            o = from[&t].0;
        }
    }
    let mut out = Vec::new();
    for (t, k) in with.iter().enumerate() {
        let tag = net.tags[t];
        match *k {
            usize::MAX => out.push((net.tris[t].to_vec(), tag)),
            k if all[k].1[0] as usize == t => out.push((all[k].2.to_vec(), tag)),
            _ => {}
        }
    }
    out
}

/// A new skin of about `count` quads that run along the form. Edges sharper than `crease_deg`,
/// borders and the borders of tags stay where they are. `None`: there is no surface.
pub fn quads(m: &Mesh, count: usize, crease_deg: f64) -> Option<Mesh> {
    let b = m.local_bounds();
    if b.is_empty() {
        return None;
    }
    let size = (b.max - b.min).length();
    let whole = modify::triangulated(&modify::weld(m, size * 1e-7));
    let mut names: Vec<Option<String>> = Vec::new();
    let mut net = Net {
        at: whole
            .positions
            .iter()
            .map(|p| DVec3::from_array(*p))
            .collect(),
        tris: Vec::new(),
        tags: Vec::new(),
        of: Vec::new(),
        hard: BTreeSet::new(),
        tie: Vec::new(),
    };
    for f in &whole.faces {
        let k = names.iter().position(|n| *n == f.tag).unwrap_or_else(|| {
            names.push(f.tag.clone());
            names.len() - 1
        });
        net.tris.push([f.indices[0], f.indices[1], f.indices[2]]);
        net.tags.push(k as u32);
    }
    net.index();
    let area: f64 = net.tris.iter().map(|t| net.cross(*t).length() * 0.5).sum();
    if area.is_nan() || area <= 0.0 {
        return None;
    }
    // Every face is cut into four at the end, which leaves quads only.
    let long = 2.0 * (area / count.max(1) as f64).sqrt();
    net.hard = hard(&net, crease_deg, long);
    let lines: Vec<[DVec3; 2]> = net
        .hard
        .iter()
        .map(|(a, b)| [net.at[*a as usize], net.at[*b as usize]])
        .collect();
    let (skin, lines) = (Skin::new(&whole), Skin::of_lines(&lines));
    net.round_off();
    net.refine(long * 0.4);
    net.tie();
    let ways = net.normals();
    let (_, place) = fields(&net, &ways, long);

    // Points of one corner become one: each goes into the one beside it that is nearest to it.
    let off: Vec<f64> = (0..net.at.len())
        .map(|i| net.at[i].distance(place[i]))
        .collect();
    let mut order: Vec<u32> = (0..net.at.len() as u32).collect();
    order.sort_by(|a, b| off[*b as usize].total_cmp(&off[*a as usize]).then(a.cmp(b)));
    for round in 0..24 {
        let mut joined = 0;
        for &a in &order {
            if net.of[a as usize].is_empty() {
                continue;
            }
            let mut to: Vec<(f64, u32)> = (net.around(a).into_iter())
                .filter(|b| {
                    let apart = place[a as usize].distance(place[*b as usize]);
                    let better = off[*b as usize] < off[a as usize]
                        || net.tie[*b as usize] > net.tie[a as usize]
                        || round > 6;
                    apart < long * 0.5 && better
                })
                .map(|b| {
                    (
                        off[b as usize] - f64::from(net.tie[b as usize] as u8) * long,
                        b,
                    )
                })
                .collect();
            to.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            if to.iter().any(|(_, b)| net.join(a, *b, &ways)) {
                joined += 1;
            }
        }
        if joined == 0 && round > 6 {
            break;
        }
    }
    // On to the corners themselves, as far as nothing folds by it.
    for _ in 0..3 {
        for i in 0..net.at.len() {
            let p = match net.tie[i] {
                _ if net.of[i].is_empty() => continue,
                Tie::Fixed => continue,
                Tie::Line => lines.nearest(place[i], f64::INFINITY),
                Tie::Free => skin.facing(place[i], ways[i]),
            };
            let Some((p, _)) = p else { continue };
            let was = net.at[i];
            let fits = |net: &Net| {
                net.of[i].iter().all(|t| {
                    let t = net.tris[*t as usize];
                    let side: DVec3 = t.iter().map(|i| ways[*i as usize]).sum();
                    let n = net.cross(t).normalize_or_zero();
                    n.dot(side.normalize_or_zero()) > 0.25
                })
            };
            let before = fits(&net);
            for by in [1.0, 0.5, 0.25, 0.0] {
                net.at[i] = was.lerp(p, by);
                if !before || fits(&net) {
                    break;
                }
            }
        }
    }
    net.tidy();
    for _ in 0..12 {
        // What is still too close together, and points inside of a triangle.
        for a in 0..net.at.len() as u32 {
            let all = net.around(a).len();
            let inside =
                net.tie[a as usize] == Tie::Free && all == 3 && net.of[a as usize].len() == 3;
            let mut to: Vec<(f64, u32)> = (net.around(a).into_iter())
                .map(|b| (net.at[a as usize].distance(net.at[b as usize]), b))
                .filter(|b| inside || b.0 < long * 0.45)
                .collect();
            to.sort_by(|a, b| a.0.total_cmp(&b.0));
            let _ = to.iter().any(|(_, b)| net.join(a, *b, &ways));
        }
        net.tidy();
        let turned = net.turn(|n, [a, b, c, d]| {
            let far = |a: u32, b: u32| n.at[a as usize].distance(n.at[b as usize]);
            far(a, b) > far(c, d) * 1.1
        });
        if turned == 0 {
            break;
        }
    }
    let mut faces = paired(&net);
    single(&net, &mut faces);
    let (faces, mut at, hard) = cut(&net, &faces);
    net.hard = hard;
    relax(&mut at, &faces, &net, &skin, &lines, &ways);

    let mut out = Mesh {
        positions: at.iter().map(|p| p.to_array()).collect(),
        faces: (faces.into_iter())
            .map(|(four, tag)| Face {
                indices: four.to_vec(),
                uvs: Vec::new(),
                tag: names[tag as usize].clone(),
            })
            .collect(),
        colors: Vec::new(),
        smooth_deg: m.smooth_deg,
    };
    modify::compact(&mut out);
    if !m.colors.is_empty() {
        let mix = modify::mixes(&out, m);
        let all: Vec<[f64; 3]> = m.colors.iter().map(|c| c.map(f64::from)).collect();
        let one = |x: &Option<modify::Mix>| modify::blend(&all, x).map(|v| v as f32);
        out.colors = mix.iter().map(one).collect();
    }
    Some(out)
}

/// Two faces that meet at two sides, with a point between that no other has, become one.
fn single(net: &Net, faces: &mut Vec<(Vec<u32>, u32)>) {
    loop {
        let mut of: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (k, (f, _)) in faces.iter().enumerate() {
            f.iter().for_each(|i| of.entry(*i).or_default().push(k));
        }
        let mut done: HashSet<usize> = HashSet::new();
        for (v, two) in of {
            let [s, t] = two[..] else { continue };
            if net.tie[v as usize] != Tie::Free || done.contains(&s) || done.contains(&t) {
                continue;
            }
            // Each from the point on.
            let from = |k: usize| {
                let f = &faces[k].0;
                let at = f.iter().position(|i| *i == v).unwrap_or(0);
                (1..f.len())
                    .map(|i| f[(at + i) % f.len()])
                    .collect::<Vec<u32>>()
            };
            let (a, b) = (from(s), from(t));
            if a[0] != b[b.len() - 1] || b[0] != a[a.len() - 1] {
                continue;
            }
            let mut new = a;
            new.extend(&b[1..b.len() - 1]);
            let different: HashSet<u32> = new.iter().copied().collect();
            if new.len() < 3 || different.len() < new.len() {
                continue;
            }
            faces[s].0 = new;
            faces[t].0.clear();
            done.extend([s, t]);
        }
        if done.is_empty() {
            return;
        }
        faces.retain(|f| !f.0.is_empty());
    }
}

type Quads = Vec<([u32; 4], u32)>;

/// Cuts each face from its middle to the middles of its sides.
fn cut(net: &Net, faces: &[(Vec<u32>, u32)]) -> (Quads, Vec<DVec3>, BTreeSet<Edge>) {
    let mut at = net.at.clone();
    let mut mid: HashMap<Edge, u32> = HashMap::new();
    let mut hard = BTreeSet::new();
    let mut out = Vec::with_capacity(faces.len() * 4);
    for (f, tag) in faces {
        let n = f.len();
        let sum: DVec3 = f.iter().map(|i| net.at[*i as usize]).sum();
        let c = at.len() as u32;
        at.push(sum / n as f64);
        let sides: Vec<u32> = (0..n)
            .map(|k| {
                let (a, b) = (f[k], f[(k + 1) % n]);
                *mid.entry(edge(a, b)).or_insert_with(|| {
                    let m = at.len() as u32;
                    at.push((net.at[a as usize] + net.at[b as usize]) * 0.5);
                    if net.hard.contains(&edge(a, b)) {
                        hard.extend([edge(a, m), edge(b, m)]);
                    }
                    m
                })
            })
            .collect();
        for k in 0..n {
            out.push(([f[k], sides[k], c, sides[(k + n - 1) % n]], *tag));
        }
    }
    (out, at, hard)
}

/// Evens the faces out, on the surface and along the hard edges.
fn relax(at: &mut [DVec3], faces: &Quads, net: &Net, skin: &Skin, lines: &Skin, ways: &[DVec3]) {
    let n = at.len();
    let (mut near, mut along) = (vec![Vec::new(); n], vec![Vec::new(); n]);
    let mut seen: HashSet<Edge> = HashSet::new();
    for (f, _) in faces {
        for k in 0..4 {
            let (a, b) = (f[k], f[(k + 1) % 4]);
            if seen.insert(edge(a, b)) {
                near[a as usize].push(b);
                near[b as usize].push(a);
                if net.hard.contains(&edge(a, b)) {
                    along[a as usize].push(b);
                    along[b as usize].push(a);
                }
            }
        }
    }
    // Where the surface looks at each: of the old one, as new faces may lie folded at first.
    let mut way = ways.to_vec();
    way.resize(n, DVec3::ZERO);
    for (f, _) in faces {
        // A corner, and what was put between corners.
        let w = way[f[0] as usize];
        for i in &f[1..] {
            if *i as usize >= ways.len() {
                way[*i as usize] += w;
            }
        }
    }
    for round in 0..10 {
        let old = at.to_vec();
        let new = crate::par::map(n, |i| {
            let p = old[i];
            let fixed = net.tie.get(i) == Some(&Tie::Fixed);
            let list = if along[i].is_empty() {
                &near[i]
            } else {
                &along[i]
            };
            if fixed || list.is_empty() || (!along[i].is_empty() && list.len() != 2) {
                return (p, way[i]);
            }
            let mean = list.iter().map(|j| old[*j as usize]).sum::<DVec3>() / list.len() as f64;
            let by = if round == 0 { 0.0 } else { 0.5 };
            if along[i].is_empty() {
                let w = way[i].normalize_or_zero();
                let step = (mean - p) - w * w.dot(mean - p);
                let to = p + step * by;
                skin.facing(to, w).unwrap_or((to, w))
            } else {
                let to = p.lerp(mean, by);
                let to = lines.nearest(to, f64::INFINITY).map_or(to, |f| f.0);
                (to, way[i])
            }
        });
        for (i, (p, w)) in new.into_iter().enumerate() {
            (at[i], way[i]) = (p, w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looked_at(m: &Mesh) -> (usize, f64, f64) {
        assert!(m.faces.iter().all(|f| f.indices.len() == 4));
        let mut valence = vec![0; m.positions.len()];
        for f in &m.faces {
            f.indices.iter().for_each(|i| valence[*i as usize] += 1);
        }
        let four = valence.iter().filter(|v| **v == 4).count();
        let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from_array(*p)).collect();
        let off: f64 = (m.faces.iter())
            .map(|f| off_square(&at, [0, 1, 2, 3].map(|k| f.indices[k])))
            .sum();
        (
            m.faces.len(),
            four as f64 / valence.len() as f64,
            off / m.faces.len() as f64,
        )
    }

    #[test]
    fn a_ball_gets_even_squares() {
        let ball = Mesh::uv_sphere(1.0, 64, 32);
        for count in [500, 2000, 6000] {
            let q = quads(&ball, count, 40.0).unwrap();
            let (n, four, off) = looked_at(&q);
            let t = q.topology();
            assert!(t.closed_manifold, "{t:?}");
            assert!(
                n as f64 > count as f64 * 0.7 && (n as f64) < count as f64 * 1.4,
                "{n}"
            );
            assert!(four > 0.9 && off < 0.15, "{four} {off}");
            assert!((q.volume() - ball.volume()).abs() < 0.06);
        }
    }

    #[test]
    fn a_box_keeps_its_edges() {
        let q = quads(&Mesh::cuboid([2.0, 1.0, 1.0]), 1000, 40.0).unwrap();
        let (_, four, off) = looked_at(&q);
        assert!((q.volume() - 2.0).abs() < 1e-6, "{}", q.volume());
        assert!(q.topology().closed_manifold && four > 0.9 && off < 0.1);
        let top = q.faces.iter().filter(|f| f.tag.as_deref() == Some("top"));
        let y = |i: &u32| q.positions[*i as usize][1];
        assert!(top.clone().count() > 50);
        assert!(top
            .flat_map(|f| &f.indices)
            .all(|i| (y(i) - 0.5).abs() < 1e-9));
    }

    #[test]
    fn an_open_sheet_keeps_its_border() {
        let q = quads(&Mesh::plane([3.0, 1.0], 1), 300, 40.0).unwrap();
        let b = q.local_bounds();
        assert!((b.max - b.min - DVec3::new(3.0, 0.0, 1.0)).length() < 1e-9);
        let (n, _, off) = looked_at(&q);
        assert!(off < 0.05 && (200..450).contains(&n));
    }
}

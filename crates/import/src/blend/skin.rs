//! Blender's Skin modifier: a tube of four sides round lines, with one smooth piece where more
//! than two of them meet. Written from what it was seen to make.

use super::mesh::{edge, Edge};
use super::nodes::hull;
use glam::{DQuat, DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What is known of a point of the lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thick {
    pub size: DVec2,
    pub root: bool,
}

/// The sides and the lie of a square across a line.
#[derive(Clone, Copy)]
struct Lie {
    x: DVec3,
    y: DVec3,
}

impl Lie {
    fn new(way: DVec3) -> Self {
        if way.x == 0.0 && way.y == 0.0 {
            return Lie {
                x: DVec3::X,
                y: DVec3::Y,
            };
        }
        let x = DVec3::Z.cross(way).normalize_or(DVec3::X);
        Lie { x, y: way.cross(x) }
    }

    fn turned(self, by: DQuat) -> Self {
        Lie {
            x: by * self.x,
            y: by * self.y,
        }
    }
}

struct Line {
    from: usize,
    to: usize,
    way: DVec3,
    lie: Lie,
    /// The squares along it, those of its ends included if they have one.
    rings: Vec<[u32; 4]>,
}

#[derive(Default)]
struct Made {
    p: Vec<DVec3>,
    faces: Vec<Vec<u32>>,
}

impl Made {
    fn ring(&mut self, at: DVec3, lie: Lie, size: DVec2) -> [u32; 4] {
        let (x, y) = (lie.x * size.x, lie.y * size.y);
        [x - y, -x - y, y - x, x + y].map(|d| {
            self.p.push(at + d);
            self.p.len() as u32 - 1
        })
    }

    fn of(&self, r: [u32; 4]) -> [DVec3; 4] {
        r.map(|i| self.p[i as usize])
    }

    fn middle(&self, r: [u32; 4]) -> DVec3 {
        self.of(r).iter().sum::<DVec3>() / 4.0
    }

    /// Four sides between two squares, whichever corners are nearest to each other.
    fn bridge(&mut self, a: [u32; 4], b: [u32; 4]) {
        let (p, q) = (self.of(a), self.of(b));
        let turns = [false, true].into_iter().flat_map(|back| {
            (0..4usize).map(move |k| {
                [0, 1, 2, 3].map(|i: usize| if back { (k + 4 - i) % 4 } else { (k + i) % 4 })
            })
        });
        let long = |t: &[usize; 4]| (0..4).map(|i| p[i].distance_squared(q[t[i]])).sum::<f64>();
        let Some(t) = turns.min_by(|s, t| long(s).total_cmp(&long(t))) else {
            return;
        };
        let middle = (self.middle(a) + self.middle(b)) / 2.0;
        let mut sides: Vec<Vec<u32>> = (0..4)
            .map(|i| (i, (i + 1) % 4))
            .map(|(i, j)| vec![a[i], a[j], b[t[j]], b[t[i]]])
            .collect();
        let out = |f: &Vec<u32>| {
            let c: [DVec3; 4] = [0, 1, 2, 3].map(|i| self.p[f[i] as usize]);
            let n = (c[2] - c[0]).cross(c[3] - c[1]);
            n.dot(c.iter().sum::<DVec3>() / 4.0 - middle)
        };
        if sides.iter().map(out).sum::<f64>() < 0.0 {
            sides.iter_mut().for_each(|f| f.reverse());
        }
        self.faces.extend(sides);
    }

    /// Closes a square, seen from where the line goes on.
    fn cap(&mut self, r: [u32; 4], way: DVec3) {
        let p = self.of(r);
        let mut f = r.to_vec();
        if (p[2] - p[0]).cross(p[3] - p[1]).dot(way) < 0.0 {
            f.reverse();
        }
        self.faces.push(f);
    }

    /// One piece round squares that meet, with a hole at each.
    fn joint(&mut self, rings: &mut [&mut [u32; 4]], at: DVec3, near: f64, soft: f64) {
        self.merge(rings, near);
        let all: BTreeSet<u32> = rings.iter().flat_map(|r| r.iter().copied()).collect();
        let all: Vec<u32> = all.into_iter().collect();
        let p: Vec<DVec3> = all.iter().map(|i| self.p[*i as usize]).collect();
        let Some(net) = hull(&p) else {
            rings
                .iter()
                .for_each(|r| self.cap(**r, at - self.middle(**r)));
            return;
        };
        let name: HashMap<[u64; 3], u32> = (all.iter().zip(&p).rev())
            .map(|(i, p)| (p.to_array().map(f64::to_bits), *i))
            .collect();
        let of = |i: &u32| name[&net.p[*i as usize].to_array().map(f64::to_bits)];
        let faces: Vec<Vec<u32>> = net
            .faces
            .iter()
            .map(|f| f.iter().map(of).collect())
            .collect();
        let within = |f: &Vec<u32>, r: &[u32; 4]| f.iter().all(|i| r.contains(i));
        // A square that is not one side of the piece goes into it, closed.
        let open: Vec<bool> = rings
            .iter()
            .map(|r| faces.iter().filter(|f| within(f, r)).count() == corners(r) - 2)
            .collect();
        for (r, open) in rings.iter().zip(&open) {
            if !open {
                self.cap(**r, at - self.middle(**r));
            }
        }
        let keeps: BTreeSet<u32> = (rings.iter().zip(&open))
            .filter(|(_, open)| **open)
            .flat_map(|(r, _)| r.iter().copied())
            .collect();
        // What only a closed square has is there a second time.
        let mut second: BTreeMap<u32, u32> = BTreeMap::new();
        let mut new: Vec<Vec<u32>> = Vec::new();
        for f in faces {
            if rings.iter().zip(&open).any(|(r, o)| *o && within(&f, r)) {
                continue;
            }
            let own = |i: u32| {
                if keeps.contains(&i) {
                    return i;
                }
                *second.entry(i).or_insert_with(|| {
                    self.p.push(self.p[i as usize]);
                    self.p.len() as u32 - 1
                })
            };
            new.push(f.into_iter().map(own).collect());
        }
        let new = squared(&self.p, even(&self.p, new));
        if soft > 0.0 {
            self.soften(&new, rings, soft);
        }
        self.faces.extend(new);
    }

    /// Corners of different squares that nearly touch become one.
    fn merge(&mut self, rings: &mut [&mut [u32; 4]], near: f64) {
        for i in 1..rings.len() {
            let (before, after) = rings.split_at_mut(i);
            for k in after[0].iter_mut() {
                let here = self.p[*k as usize];
                let others = before.iter().flat_map(|r| r.iter().copied());
                let far = |j: u32| self.p[j as usize].distance(here);
                let Some(j) = others.min_by(|a, b| far(*a).total_cmp(&far(*b))) else {
                    continue;
                };
                // Two that are at the very same place stay two.
                if j != *k && far(j) < near && far(j) > 1e-6 {
                    self.p[j as usize] = (self.p[j as usize] + here) / 2.0;
                    *k = j;
                }
            }
        }
    }

    fn soften(&mut self, new: &[Vec<u32>], rings: &[&mut [u32; 4]], much: f64) {
        let mut next: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for f in new {
            for (i, a) in f.iter().enumerate() {
                let b = f[(i + 1) % f.len()];
                next.entry(*a).or_default().insert(b);
                next.entry(b).or_default().insert(*a);
            }
        }
        let own: BTreeSet<u32> = rings.iter().flat_map(|r| r.iter().copied()).collect();
        let go = |(i, all): (&u32, &BTreeSet<u32>)| {
            let n = all.len() as f64;
            let mean = all.iter().map(|j| self.p[*j as usize]).sum::<DVec3>() / n;
            let p = self.p[*i as usize];
            (*i, p + (mean - p) * (much * n / (2.0 * n + 2.0)))
        };
        let to: Vec<(u32, DVec3)> = next.iter().filter(|n| own.contains(n.0)).map(go).collect();
        for (i, p) in to {
            self.p[i as usize] = p;
        }
    }
}

fn corners(r: &[u32; 4]) -> usize {
    r.iter().collect::<BTreeSet<_>>().len()
}

/// Cuts flat places into triangles that are as even as they can be.
fn even(p: &[DVec3], mut faces: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let at = |i: u32| p[i as usize];
    let angle = |a: u32, b: u32, c: u32| (at(a) - at(b)).angle_between(at(c) - at(b));
    for _ in 0..50 {
        let mut by: BTreeMap<Edge, Vec<usize>> = BTreeMap::new();
        for (k, f) in faces.iter().enumerate() {
            for i in 0..3 {
                by.entry(edge(f[i], f[(i + 1) % 3])).or_default().push(k);
            }
        }
        let better = by.iter().find_map(|(e, k)| {
            let [a, b] = k[..] else {
                return None;
            };
            let i = faces[a].iter().position(|i| *i != e.0 && *i != e.1)?;
            let t = *faces[b].iter().find(|i| **i != e.0 && **i != e.1)?;
            let (s, u, v) = (faces[a][i], faces[a][(i + 1) % 3], faces[a][(i + 2) % 3]);
            let n = (at(u) - at(s)).cross(at(v) - at(s)).normalize_or_zero();
            let flat = (at(t) - at(s)).dot(n).abs() < 1e-4 * at(s).distance(at(t));
            let wide = angle(u, s, v) + angle(v, t, u) > std::f64::consts::PI + 1e-4;
            (flat && wide && !by.contains_key(&edge(s, t)))
                .then(|| (a, b, vec![s, u, t], vec![s, t, v]))
        });
        let Some((a, b, f, g)) = better else {
            break;
        };
        (faces[a], faces[b]) = (f, g);
    }
    faces
}

/// Pairs of triangles that are nearly flat together become one face of four.
fn squared(p: &[DVec3], faces: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
    let at = |i: u32| p[i as usize];
    let normal = |f: &[u32]| {
        (at(f[1]) - at(f[0]))
            .cross(at(f[2]) - at(f[0]))
            .normalize_or_zero()
    };
    let mut by: BTreeMap<Edge, Vec<usize>> = BTreeMap::new();
    for (k, f) in faces.iter().enumerate() {
        for i in 0..3 {
            by.entry(edge(f[i], f[(i + 1) % 3])).or_default().push(k);
        }
    }
    // How far from a right angle its corners are.
    let askew = |a: usize, b: usize, e: &Edge| {
        let tip = |f: &[u32]| f.iter().copied().find(|i| *i != e.0 && *i != e.1);
        let (Some(s), Some(t)) = (tip(&faces[a]), tip(&faces[b])) else {
            return 1.0;
        };
        let f = [s, e.0, t, e.1].map(at);
        let way = |i: usize, j: usize| (f[j] - f[i]).normalize_or_zero();
        let all = (0..4).map(|i| way(i, (i + 1) % 4).dot(way(i, (i + 3) % 4)).abs());
        all.fold(0.0, f64::max)
    };
    let mut pairs: Vec<(f64, usize, usize, Edge)> = by
        .iter()
        .filter(|(_, k)| k.len() == 2)
        .map(|(e, k)| {
            (
                1.0 - normal(&faces[k[0]]).dot(normal(&faces[k[1]])) + 0.01 * askew(k[0], k[1], e),
                k[0],
                k[1],
                *e,
            )
        })
        .filter(|w| w.0 < 0.04)
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.3.cmp(&b.3)));
    let mut used = vec![false; faces.len()];
    let mut out = Vec::new();
    for (_, a, b, e) in pairs {
        if used[a] || used[b] {
            continue;
        }
        let tip = |f: &[u32]| f.iter().copied().find(|i| *i != e.0 && *i != e.1);
        let (Some(s), Some(t)) = (tip(&faces[a]), tip(&faces[b])) else {
            continue;
        };
        let Some(k) = faces[a].iter().position(|i| *i == s) else {
            continue;
        };
        let f = vec![s, faces[a][(k + 1) % 3], t, faces[a][(k + 2) % 3]];
        // Only if it bulges nowhere inwards.
        let n = normal(&faces[a]);
        let turn = |i: usize| {
            let (a, b, c) = (at(f[i]), at(f[(i + 1) % 4]), at(f[(i + 2) % 4]));
            (b - a).cross(c - b).dot(n) > 0.0
        };
        if (0..4).all(turn) {
            (used[a], used[b]) = (true, true);
            out.push(f);
        }
    }
    out.extend((faces.into_iter().zip(used)).filter(|f| !f.1).map(|f| f.0));
    out
}

/// More squares along a line than this are not made.
const MOST: f64 = 400.0;

/// The points and faces of the tubes. `soft`: how much they are rounded off where lines meet.
pub fn tubes(
    p: &[DVec3],
    edges: &[Edge],
    thick: &[Thick],
    soft: f64,
) -> (Vec<DVec3>, Vec<Vec<u32>>) {
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); p.len()];
    for (k, e) in edges.iter().enumerate() {
        at[e.0 as usize].push(k);
        at[e.1 as usize].push(k);
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut done: Vec<Option<usize>> = vec![None; edges.len()];
    // The line that comes to a point first.
    let mut into: Vec<Option<usize>> = vec![None; p.len()];
    let mut seen = vec![false; p.len()];
    let first = (0..p.len()).filter(|i| thick[*i].root);
    let first: Vec<usize> = first.chain(0..p.len()).collect();
    for root in first {
        if std::mem::replace(&mut seen[root], true) {
            continue;
        }
        let mut next: Vec<(usize, usize)> = at[root].iter().map(|e| (*e, root)).collect();
        while let Some((e, from)) = next.pop() {
            if done[e].is_some() {
                continue;
            }
            let to = (edges[e].0 + edges[e].1) as usize - from;
            let way = (p[to] - p[from]).normalize_or(DVec3::Z);
            let lie = match into[from] {
                Some(l) if at[from].len() == 2 && from != root => {
                    let l: &Line = &lines[l];
                    l.lie.turned(DQuat::from_rotation_arc(l.way, way))
                }
                _ => Lie::new(way),
            };
            done[e] = Some(lines.len());
            into[to].get_or_insert(lines.len());
            seen[to] = true;
            lines.push(Line {
                from,
                to,
                way,
                lie,
                rings: Vec::new(),
            });
            next.extend(at[to].iter().map(|e| (*e, to)));
        }
    }
    let mut made = Made::default();
    let mut ends: Vec<Option<[u32; 4]>> = vec![None; p.len()];
    for (i, all) in at.iter().enumerate() {
        let size = thick[i].size;
        let of = |k: usize| done[all[k]].map(|l| &lines[l]);
        ends[i] = match all.len() {
            0 => {
                let up = DVec3::Z * size.max_element();
                let lie = Lie::new(DVec3::Z);
                let (a, b) = (
                    made.ring(p[i] - up, lie, size),
                    made.ring(p[i] + up, lie, size),
                );
                made.bridge(a, b);
                made.cap(a, -DVec3::Z);
                made.cap(b, DVec3::Z);
                None
            }
            1 => of(0).map(|l| {
                let r = made.ring(p[i], l.lie, size);
                made.cap(r, if l.from == i { -l.way } else { l.way });
                r
            }),
            2 => match (into[i].map(|l| &lines[l]), of(0), of(1)) {
                (Some(l), Some(a), Some(b)) => {
                    let other = if std::ptr::eq(l, a) { b } else { a };
                    let on = if other.from == i {
                        other.way
                    } else {
                        -other.way
                    };
                    let half = DQuat::from_rotation_arc(l.way, on);
                    let half = DQuat::IDENTITY.slerp(half, 0.5);
                    Some(made.ring(p[i], l.lie.turned(half), size))
                }
                _ => None,
            },
            _ => None,
        };
    }
    for l in &mut lines {
        let (a, b) = (thick[l.from].size, thick[l.to].size);
        let (ra, rb) = ((a.x + a.y) / 2.0, (b.x + b.y) / 2.0);
        let (pa, pb) = (p[l.from], p[l.to]);
        let free = [l.from, l.to].iter().any(|i| at[*i].len() > 2);
        let n = (pa.distance(pb) / (ra + rb).max(1e-6) + 1e-6).floor();
        let n = n.clamp(f64::from(u8::from(free)), MOST);
        // Counted from the end that the file names first.
        let back = l.from > l.to;
        let bow = (ra + rb) / (2.0 * if back { rb } else { ra }).max(1e-9);
        l.rings.extend(ends[l.from]);
        if ends[l.from].is_none() && at[l.from].len() == 2 {
            l.rings.push(made.ring(pa + l.way * ra, l.lie, a));
        }
        for k in 1..=n as usize {
            let t = k as f64 / (n + 1.0);
            let t = match back {
                true => 1.0 - (1.0 - t).powf(bow),
                false => t.powf(bow),
            };
            l.rings.push(made.ring(pa.lerp(pb, t), l.lie, a.lerp(b, t)));
        }
        l.rings.extend(ends[l.to]);
    }
    for (i, all) in at.iter().enumerate() {
        if ends[i].is_some() || all.is_empty() {
            continue;
        }
        let which: Vec<(usize, usize)> = all
            .iter()
            .filter_map(|e| done[*e])
            .map(|l| match lines[l].from == i {
                true => (l, 0),
                false => (l, lines[l].rings.len() - 1),
            })
            .collect();
        let mut rings: Vec<[u32; 4]> = which.iter().map(|(l, k)| lines[*l].rings[*k]).collect();
        // Only two: they stay as they are.
        let near = match all.len() {
            2 => 0.0,
            _ => (thick[i].size.x + thick[i].size.y) / 2.0,
        };
        made.joint(&mut rings.iter_mut().collect::<Vec<_>>(), p[i], near, soft);
        for ((l, k), r) in which.into_iter().zip(rings) {
            lines[l].rings[k] = r;
        }
    }
    for l in &lines {
        l.rings.windows(2).for_each(|w| made.bridge(w[0], w[1]));
    }
    (made.p, made.faces)
}

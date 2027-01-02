//! Meshes for geometry nodes: ready-made ones, what changes them, and what finds places on them.

use super::super::mesh::{edge, Edge};
use super::geo::{of3, Attr, Geo, Net, On, Part, NEW, UV, V};
use super::Ctx;
use engine3d_geometry::triangulate_polygon;
use glam::{DVec2, DVec3};
use std::collections::{BTreeSet, HashMap};
use std::f64::consts::{PI, TAU};

/// A number for each point, and how many pieces there are: points of one piece hang together.
pub fn islands(net: &Net) -> (Vec<u32>, usize) {
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    let mut up: Vec<u32> = (0..net.p.len() as u32).collect();
    let sides = net.faces.iter().flat_map(|f| {
        let n = f.len();
        (1..n).map(|i| (f[i - 1], f[i]))
    });
    for (a, b) in sides.chain(net.wires.iter().copied()) {
        let (a, b) = (root(&mut up, a), root(&mut up, b));
        up[a.max(b) as usize] = a.min(b);
    }
    let mut names = HashMap::new();
    let of = (0..up.len() as u32)
        .map(|i| {
            let n = names.len() as u32;
            *names.entry(root(&mut up, i)).or_insert(n)
        })
        .collect();
    (of, names.len())
}

/// The box around everything, its copies too if they are asked for.
pub fn bounds(g: &Geo, copies: bool) -> Option<(DVec3, DVec3)> {
    let mut b = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    let mut add = |p: DVec3| b = (b.0.min(p), b.1.max(p));
    for p in g.net.p.iter().chain(&g.cloud.p) {
        add(*p);
    }
    let thick = g.lines.attrs.get(super::geo::RADIUS);
    for (i, p) in g.lines.p.iter().enumerate() {
        let r = thick.and_then(|t| t.v.get(i)).map_or(0.0, |v| v.x);
        add(*p - r);
        add(*p + r);
    }
    if copies {
        g.leaves(glam::DMat4::IDENTITY, 0, &mut |g, m| {
            for p in g.net.p.iter().chain(&g.lines.p).chain(&g.cloud.p) {
                add(m.transform_point3(*p));
            }
        });
    }
    (b.0.x <= b.1.x).then_some(b)
}

/// For each point, edge or face those next to it.
pub fn next_to(c: &Ctx) -> Vec<Vec<u32>> {
    let mut next = vec![Vec::new(); c.n];
    let g = &c.geo;
    let mut pair = |a: usize, b: usize| {
        next[a].push(b as u32);
        next[b].push(a as u32);
    };
    match (c.part, c.on) {
        (Part::Lines, On::Point) => {
            for i in 0..g.lines.n.len() {
                g.lines.steps(i).iter().for_each(|s| pair(s.0, s.1));
            }
        }
        (Part::Net, On::Point) => {
            for e in g.net.edges().0 {
                pair(e.0 as usize, e.1 as usize);
            }
        }
        (Part::Net, on @ (On::Edge | On::Face)) => {
            let mut at: HashMap<u64, Vec<usize>> = HashMap::new();
            if on == On::Edge {
                for (i, e) in g.net.edges().0.iter().enumerate() {
                    at.entry(e.0.into()).or_default().push(i);
                    at.entry(e.1.into()).or_default().push(i);
                }
            } else {
                for (i, f) in g.net.faces.iter().enumerate() {
                    for (k, a) in f.iter().enumerate() {
                        let e = edge(*a, f[(k + 1) % f.len()]);
                        let key = u64::from(e.0) << 32 | u64::from(e.1);
                        at.entry(key).or_default().push(i);
                    }
                }
            }
            for all in at.values() {
                for (k, a) in all.iter().enumerate() {
                    all[k + 1..].iter().for_each(|b| pair(*a, *b));
                }
            }
        }
        _ => {}
    }
    next.iter_mut().for_each(|n| n.sort_unstable());
    next
}

/// A place on a face that was hit.
pub struct Hit {
    pub at: DVec3,
    pub far: f64,
    pub face: usize,
    pub corners: [usize; 3],
    pub mix: [f64; 3],
}

struct Item {
    of: usize,
    p: [DVec3; 3],
    /// Its corners among those of the mesh.
    corners: [usize; 3],
}

struct Twig {
    low: DVec3,
    high: DVec3,
    /// A range of items, or the two below it.
    from: usize,
    to: usize,
    leaf: bool,
}

/// Finds the nearest of many points, edges or faces.
pub struct Finder {
    items: Vec<Item>,
    twigs: Vec<Twig>,
}

impl Finder {
    fn new(mut items: Vec<Item>) -> Finder {
        let mut twigs = Vec::new();
        if !items.is_empty() {
            let n = items.len();
            grow(&mut items, 0, n, &mut twigs);
        }
        Finder { items, twigs }
    }

    pub fn points(p: Vec<DVec3>) -> Finder {
        let one = |(of, p)| Item {
            of,
            p: [p; 3],
            corners: [of; 3],
        };
        Finder::new(p.into_iter().enumerate().map(one).collect())
    }

    pub fn edges(net: &Net) -> Finder {
        let (edges, _) = net.edges();
        let one = |(of, e): (usize, &Edge)| {
            let (a, b) = (net.p[e.0 as usize], net.p[e.1 as usize]);
            Item {
                of,
                p: [a, b, b],
                corners: [of; 3],
            }
        };
        Finder::new(edges.iter().enumerate().map(one).collect())
    }

    pub fn faces(net: &Net) -> Finder {
        let mut items = Vec::new();
        let mut c = 0;
        for (of, f) in net.faces.iter().enumerate() {
            let p: Vec<DVec3> = f.iter().map(|i| net.p[*i as usize]).collect();
            for t in triangulate_polygon(&p, net.wide(f).normalize_or_zero()) {
                items.push(Item {
                    of,
                    p: t.map(|i| p[i as usize]),
                    corners: t.map(|i| c + i as usize),
                });
            }
            c += f.len();
        }
        Finder::new(items)
    }

    fn find(&self, p: DVec3, but: Option<usize>) -> Option<(usize, DVec3)> {
        let mut best = (f64::MAX, usize::MAX, DVec3::ZERO);
        let mut open = Vec::new();
        if !self.twigs.is_empty() {
            open.push((0.0, self.twigs.len() - 1));
        }
        let off = |t: &Twig| (p.clamp(t.low, t.high) - p).length_squared();
        while let Some((far, t)) = open.pop() {
            if far > best.0 {
                continue;
            }
            let t = &self.twigs[t];
            if t.leaf {
                for (i, item) in self.items[t.from..t.to].iter().enumerate() {
                    if but == Some(item.of) {
                        continue;
                    }
                    let q = engine3d_geometry::modify::nearest(p, item.p);
                    let d = q.distance_squared(p);
                    let same = best.1 != usize::MAX && d == best.0;
                    if d < best.0 || same && item.of < self.items[best.1].of {
                        best = (d, t.from + i, q);
                    }
                }
                continue;
            }
            let (a, b) = (off(&self.twigs[t.from]), off(&self.twigs[t.to]));
            if a < b {
                open.extend([(b, t.to), (a, t.from)]);
            } else {
                open.extend([(a, t.from), (b, t.to)]);
            }
        }
        (best.1 != usize::MAX).then_some((best.1, best.2))
    }

    /// Which is nearest, and where on it.
    pub fn nearest(&self, p: DVec3) -> Option<(usize, DVec3)> {
        let (i, q) = self.find(p, None)?;
        Some((self.items[i].of, q))
    }

    pub fn nearest_but(&self, p: DVec3, but: usize) -> Option<(usize, DVec3)> {
        let (i, q) = self.find(p, Some(but))?;
        Some((self.items[i].of, q))
    }

    fn hit(&self, i: usize, at: DVec3, far: f64) -> Hit {
        let item = &self.items[i];
        let [a, b, c] = item.p;
        let n = (b - a).cross(c - a);
        let all = n.length_squared().max(1e-300);
        let v = (at - a).cross(c - a).dot(n) / all;
        let w = (b - a).cross(at - a).dot(n) / all;
        Hit {
            at,
            far,
            face: item.of,
            corners: item.corners,
            mix: [1.0 - v - w, v, w],
        }
    }

    pub fn on_face(&self, p: DVec3) -> Option<Hit> {
        let (i, q) = self.find(p, None)?;
        Some(self.hit(i, q, p.distance(q)))
    }

    pub fn ray(&self, from: DVec3, way: DVec3, most: f64) -> Option<Hit> {
        if self.twigs.is_empty() || way == DVec3::ZERO {
            return None;
        }
        let mut best = (most, usize::MAX);
        let mut open = vec![self.twigs.len() - 1];
        let small = way.recip();
        while let Some(t) = open.pop() {
            let t = &self.twigs[t];
            let (a, b) = ((t.low - from) * small, (t.high - from) * small);
            // Where it runs along a side it is not a number, which min and max leave out.
            let (mut near, mut far) = (0.0f64, best.0);
            for k in 0..3 {
                near = near.max(a[k].min(b[k]));
                far = far.min(a[k].max(b[k]));
            }
            if near > far * (1.0 + 1e-12) + 1e-12 {
                continue;
            }
            if !t.leaf {
                open.extend([t.from, t.to]);
                continue;
            }
            for (i, item) in self.items[t.from..t.to].iter().enumerate() {
                let [a, b, c] = item.p;
                let (e, f) = (b - a, c - a);
                let h = way.cross(f);
                let d = e.dot(h);
                if d.abs() < 1e-300 {
                    continue;
                }
                let s = from - a;
                let u = s.dot(h) / d;
                let q = s.cross(e);
                let v = way.dot(q) / d;
                let far = f.dot(q) / d;
                let inside = u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9;
                if inside && far >= 0.0 && far <= best.0 {
                    best = (far, t.from + i);
                }
            }
        }
        (best.1 != usize::MAX).then(|| self.hit(best.1, from + way * best.0, best.0))
    }
}

fn grow(items: &mut [Item], from: usize, to: usize, twigs: &mut Vec<Twig>) -> usize {
    let part = &mut items[from..to];
    let (mut low, mut high) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for p in part.iter().flat_map(|i| &i.p) {
        (low, high) = (low.min(*p), high.max(*p));
    }
    let twig = |from, to, leaf| Twig {
        low,
        high,
        from,
        to,
        leaf,
    };
    if to - from <= 6 {
        twigs.push(twig(from, to, true));
        return twigs.len() - 1;
    }
    let wide = high - low;
    let k = (0..3).fold(0, |a, b| if wide[b] > wide[a] { b } else { a });
    let mid = part.len() / 2;
    let key = |i: &Item| i.p[0][k] + i.p[1][k] + i.p[2][k];
    part.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
    let a = grow(items, from, from + mid, twigs);
    let b = grow(items, from + mid, to, twigs);
    twigs.push(twig(a, b, false));
    twigs.len() - 1
}

fn bare(p: Vec<DVec3>, faces: Vec<Vec<u32>>) -> Net {
    Net {
        p,
        faces,
        ..Net::default()
    }
}

/// Gives corners their places on a picture.
fn with_uv(mut net: Net, uv: Vec<DVec2>) -> Net {
    let v = uv.into_iter().map(|p| of3(p.extend(0.0))).collect();
    let (on, yes) = (On::Corner, false);
    net.attrs.insert(UV.into(), Attr { on, v, yes });
    net
}

fn mark(net: &mut Net, on: On, name: &str, v: impl Iterator<Item = bool>) {
    let v = v.map(|b| V::splat(f64::from(u8::from(b)))).collect();
    net.attrs.insert(name.into(), Attr { on, v, yes: true });
}

/// Flat, `nx` by `ny` points.
pub fn grid(size: DVec2, nx: usize, ny: usize) -> Net {
    if nx == 0 || ny == 0 {
        return Net::default();
    }
    let part = |i: usize, n: usize| {
        if n > 1 {
            i as f64 / (n - 1) as f64
        } else {
            0.5
        }
    };
    let mut p = Vec::new();
    for x in 0..nx {
        for y in 0..ny {
            let q = DVec2::new(part(x, nx), part(y, ny));
            p.push(((q - 0.5) * size).extend(0.0));
        }
    }
    let (mut faces, mut uv) = (Vec::new(), Vec::new());
    for x in 0..nx - 1 {
        for y in 0..ny - 1 {
            let at = |x: usize, y: usize| (x * ny + y) as u32;
            faces.push(vec![at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)]);
            uv.extend(
                [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)]
                    .map(|(x, y)| DVec2::new(part(x, nx), part(y, ny))),
            );
        }
    }
    let mut net = bare(p, faces);
    if nx == 1 || ny == 1 {
        net.wires = (1..(nx * ny) as u32).map(|i| (i - 1, i)).collect();
    }
    with_uv(net, uv)
}

/// A box with points along its edges.
pub fn cuboid(size: DVec3, n: [usize; 3]) -> Net {
    let n = n.map(|n| n.clamp(1, 1000));
    if n.contains(&1) {
        // Flat.
        let flat = n.iter().position(|n| *n == 1).unwrap_or(0);
        let (a, b) = [(1, 2), (0, 2), (0, 1)][flat];
        let mut g = grid(DVec2::new(size[a], size[b]), n[a], n[b]);
        for p in &mut g.p {
            let q = *p;
            *p = DVec3::ZERO;
            (p[a], p[b]) = (q.x, q.y);
        }
        return g;
    }
    let mut at: HashMap<[usize; 3], u32> = HashMap::new();
    let mut p = Vec::new();
    for z in 0..n[2] {
        for y in 0..n[1] {
            for x in 0..n[0] {
                let c = [x, y, z];
                if (0..3).any(|k| c[k] == 0 || c[k] == n[k] - 1) {
                    at.insert(c, p.len() as u32);
                    let q = [0, 1, 2].map(|k| c[k] as f64 / (n[k] - 1) as f64 - 0.5);
                    p.push(DVec3::from_array(q) * size);
                }
            }
        }
    }
    let (mut faces, mut uv) = (Vec::new(), Vec::new());
    // Each side: which axis it faces, which way, and the two along it.
    let sides = [
        (2, false, 1, 0, [0.125, 0.5]),
        (1, false, 0, 2, [0.375, 0.0]),
        (2, true, 0, 1, [0.625, 0.5]),
        (1, true, 2, 0, [0.375, 0.5]),
        (0, false, 2, 1, [0.375, 0.25]),
        (0, true, 1, 2, [0.375, 0.75]),
    ];
    for (k, far, a, b, off) in sides {
        let (slow, fast) = (a.max(b), a.min(b));
        for u in 0..n[slow] - 1 {
            for v in 0..n[fast] - 1 {
                let (i, j) = if a == slow { (u, v) } else { (v, u) };
                let get = |(i, j): (usize, usize)| {
                    let mut c = [0; 3];
                    c[k] = if far { n[k] - 1 } else { 0 };
                    (c[a], c[b]) = (i, j);
                    at[&c]
                };
                let four = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
                faces.push(four.map(get).to_vec());
                uv.extend(four.map(|(i, j)| {
                    let q = DVec2::new(i as f64 / (n[a] - 1) as f64, j as f64 / (n[b] - 1) as f64);
                    q * 0.25 + DVec2::from_array(off)
                }));
            }
        }
    }
    with_uv(bare(p, faces), uv)
}

fn around(i: usize, n: usize) -> DVec2 {
    DVec2::from_angle(TAU * i as f64 / n as f64)
}

/// `fill`: 0 open, 1 one face, 2 triangles to the middle.
pub fn circle(r: f64, n: usize, fill: i64) -> Net {
    if n < 3 {
        return Net::default();
    }
    let mut p: Vec<DVec3> = (0..n).map(|i| (around(i, n) * r).extend(0.0)).collect();
    let m = n as u32;
    let ring = (0..m).map(|i| (i, (i + 1) % m));
    match fill {
        0 => {
            let mut net = bare(p, Vec::new());
            net.wires = ring.map(|(a, b)| edge(a, b)).collect();
            net
        }
        1 => bare(p, vec![(0..m).collect()]),
        _ => {
            p.push(DVec3::ZERO);
            bare(p, ring.map(|(a, b)| vec![m, a, b]).collect())
        }
    }
}

/// A cone, or a cylinder where both ends are as wide. Its marks are `Top`, `Side`, `Bottom`.
/// The first number of `n`: around, the second along the side, the third in the ends.
pub fn cone(low: f64, high: f64, deep: f64, n: [usize; 3], fill: i64) -> Net {
    let [n, side, inner] = n;
    if n < 3 || side < 1 || inner < 1 {
        return Net::default();
    }
    if low == 0.0 && high == 0.0 {
        let p = [1.0, 0.0].map(|z| DVec3::new(0.0, 0.0, z * deep)).to_vec();
        let mut net = bare(p, Vec::new());
        net.wires = vec![(0, 1)];
        return net;
    }
    let inner = if fill == 0 { 1 } else { inner };
    let m = n as u32;
    // Rings from the middle of the top to the middle of the bottom; those of no width are
    // one point.
    let mut rings: Vec<(f64, f64, i32)> = Vec::new();
    if high > 0.0 {
        let first = usize::from(fill != 2);
        for i in first..inner {
            rings.push((high * i as f64 / inner as f64, deep, 1));
        }
    }
    for i in 0..=side {
        let t = i as f64 / side as f64;
        rings.push((high + (low - high) * t, deep - deep * t, 0));
    }
    if low > 0.0 {
        let last = usize::from(fill != 2);
        for i in (last..inner).rev() {
            rings.push((low * i as f64 / inner as f64, 0.0, -1));
        }
    }
    let (mut p, mut start) = (Vec::new(), Vec::new());
    for (r, z, _) in &rings {
        start.push((p.len() as u32, *r == 0.0));
        let many = if *r == 0.0 { 1 } else { n };
        p.extend((0..many).map(|i| (around(i, n) * *r).extend(*z)));
    }
    let (mut faces, mut uv, mut part) = (Vec::new(), Vec::new(), Vec::new());
    let disc = |r: f64, i: usize, wide: f64, x: f64| {
        DVec2::new(x, 0.25) + around(i, n) * 0.225 * (r / wide.max(1e-12))
    };
    let first = rings[0];
    if fill != 0 && first.0 > 0.0 {
        faces.push((0..m).collect());
        uv.extend((0..n).map(|i| disc(first.0, i, high, 0.25)));
        part.push(1);
    }
    for (k, pair) in rings.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let what = if a.2 == 1 {
            1
        } else if b.2 == -1 {
            -1
        } else {
            0
        };
        if fill == 0 && what != 0 {
            continue;
        }
        let ((i, tip), (j, end)) = (start[k], start[k + 1]);
        for s in 0..m {
            let t = (s + 1) % m;
            let all = [
                (i + s, a, s),
                (j + s, b, s),
                (j + t, b, s + 1),
                (i + t, a, s + 1),
            ];
            let mut f = Vec::new();
            for (at, (v, r, s)) in all.into_iter().enumerate() {
                // At a tip there is one point for all.
                let v = match (at == 0 || at == 3, tip, end) {
                    (true, true, _) if at == 3 => continue,
                    (true, true, _) => i,
                    (false, _, true) if at == 2 => continue,
                    (false, _, true) => j,
                    _ => v,
                };
                f.push(v);
                let x = s as usize;
                uv.push(match what {
                    1 => disc(r.0, x, high, 0.25),
                    -1 => disc(r.0, x, low, 0.75),
                    _ => {
                        let up = if deep.abs() > 0.0 { r.1 / deep } else { 0.0 };
                        DVec2::new(x as f64 / n as f64, 0.5 + 0.5 * up)
                    }
                });
            }
            faces.push(f);
            part.push(what);
        }
    }
    let last = rings[rings.len() - 1];
    if fill != 0 && last.0 > 0.0 {
        let s = start[start.len() - 1].0;
        faces.push((0..m).rev().map(|i| s + i).collect());
        uv.extend((0..n).rev().map(|i| disc(last.0, i, low, 0.75)));
        part.push(-1);
    }
    let mut net = with_uv(bare(p, faces), uv);
    mark(&mut net, On::Face, "Top", part.iter().map(|p| *p == 1));
    mark(&mut net, On::Face, "Side", part.iter().map(|p| *p == 0));
    mark(&mut net, On::Face, "Bottom", part.iter().map(|p| *p == -1));
    net
}

pub fn globe(r: f64, n: usize, rings: usize) -> Net {
    if n < 3 || rings < 2 {
        return Net::default();
    }
    let m = n as u32;
    let mut p = vec![DVec3::Z * r];
    for k in 1..rings {
        let (s, c) = (PI * k as f64 / rings as f64).sin_cos();
        p.extend((0..n).map(|i| (around(i + 1, n) * s).extend(c) * r));
    }
    p.push(DVec3::NEG_Z * r);
    let last = p.len() as u32 - 1;
    let (mut faces, mut uv) = (Vec::new(), Vec::new());
    let on = |i: f64, k: usize| DVec2::new(i / n as f64, 1.0 - k as f64 / rings as f64);
    for i in 0..m {
        let (x, j) = (f64::from(i), (i + 1) % m);
        faces.push(vec![0, 1 + i, 1 + j]);
        uv.extend([on(x + 0.5, 0), on(x, 1), on(x + 1.0, 1)]);
    }
    for k in 1..rings - 1 {
        let (a, b) = (1 + (k as u32 - 1) * m, 1 + k as u32 * m);
        for i in 0..m {
            let (x, j) = (f64::from(i), (i + 1) % m);
            faces.push(vec![a + i, b + i, b + j, a + j]);
            uv.extend([on(x, k), on(x, k + 1), on(x + 1.0, k + 1), on(x + 1.0, k)]);
        }
    }
    let a = last - m;
    for i in 0..m {
        let (x, j) = (f64::from(i), (i + 1) % m);
        faces.push(vec![last, a + j, a + i]);
        uv.extend([on(x + 0.5, rings), on(x + 1.0, rings - 1), on(x, rings - 1)]);
    }
    with_uv(bare(p, faces), uv)
}

/// A ball of triangles all about as large.
pub fn ball(r: f64, rounds: usize) -> Net {
    if rounds == 0 {
        return Net::default();
    }
    // Twenty faces: a tip, five points, five more, a tip.
    let (z, wide) = (1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt());
    let mut p = vec![DVec3::NEG_Z];
    let ring = |off: f64, z: f64| {
        (0..5).map(move |i| (DVec2::from_angle(TAU * (off - f64::from(i)) / 5.0) * wide).extend(z))
    };
    p.extend(ring(-0.5, -z));
    p.extend(ring(-1.0, z));
    p.push(DVec3::Z);
    let mut faces = Vec::new();
    // Five at the lower tip, ten between that stand on a tip or on a side, five at the upper.
    faces.push(vec![0, 1, 2]);
    faces.push(vec![1, 0, 5]);
    faces.extend((2..5).map(|i| vec![0, i, i + 1]));
    let up = |i: u32| 6 + (i + 4) % 5;
    faces.push(vec![1, 5, 10]);
    faces.extend((2..6).map(|i| vec![i, i - 1, up(i - 1)]));
    faces.extend((1..6).map(|i| vec![i, up(i + 4), up(i)]));
    faces.push(vec![6, 10, 11]);
    faces.extend((7..11).map(|i| vec![i, i - 1, 11]));
    // Every edge in as many parts, drawn straight and then pushed out to the ball.
    let n = 1usize << (rounds.min(9) - 1);
    let amid = |p: &[DVec3], f: [u32; 3], w: [usize; 3]| {
        let all = f.iter().zip(w).map(|(i, w)| p[*i as usize] * w as f64);
        all.sum::<DVec3>().normalize()
    };
    let mut between: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for f in &faces {
        for (a, b) in [(f[2], f[0]), (f[0], f[1]), (f[1], f[2])] {
            if !between.contains_key(&(a, b)) {
                let first = p.len() as u32;
                p.extend(
                    (1..n)
                        .map(|k| amid(&p, [a, b, a], [n - k, k, 0]))
                        .collect::<Vec<_>>(),
                );
                let all: Vec<u32> = (first..p.len() as u32).collect();
                between.insert((b, a), all.iter().rev().copied().collect());
                between.insert((a, b), all);
            }
        }
    }
    let mut made: Vec<Vec<u32>> = Vec::new();
    if n > 1 {
        let corner =
            |f: &Vec<u32>| vec![f[0], between[&(f[0], f[1])][0], between[&(f[0], f[2])][0]];
        made.extend(faces.iter().map(corner));
        for f in faces.iter().rev() {
            let f = [f[0], f[1], f[2]];
            // Rows from the last corner to the side opposite of it.
            let mut rows = vec![vec![f[2]]];
            for r in 1..n {
                let mut row = vec![between[&(f[2], f[0])][r - 1]];
                for j in 1..r {
                    p.push(amid(&p, f, [r - j, j, n - r]));
                    row.push(p.len() as u32 - 1);
                }
                row.push(between[&(f[2], f[1])][r - 1]);
                rows.push(row);
            }
            let side = &between[&(f[0], f[1])];
            rows.push([&[f[0]], &side[..], &[f[1]]].concat());
            made.extend((1..n).map(|r| vec![rows[r][0], rows[r][1], rows[r - 1][0]]));
            for two in rows[1..].windows(2) {
                let (up, low) = (&two[0], &two[1]);
                for k in 1..up.len() {
                    made.push(vec![up[k - 1], low[k], up[k]]);
                    made.push(vec![low[k], low[k + 1], up[k]]);
                }
            }
        }
        faces = made;
    }
    let mut uv = Vec::new();
    for f in &faces {
        let u = |i: u32| {
            let q = p[i as usize];
            (q.truncate().length() > 1e-9).then(|| q.y.atan2(q.x) / TAU + 0.5)
        };
        let first = f.iter().find_map(|i| u(*i)).unwrap_or(0.5);
        uv.extend(f.iter().map(|i| {
            let x = u(*i).unwrap_or(first);
            DVec2::new(
                x - (x - first).round(),
                p[*i as usize].z.clamp(-1.0, 1.0).asin() / PI + 0.5,
            )
        }));
    }
    p.iter_mut().for_each(|p| *p *= r);
    with_uv(bare(p, faces), uv)
}

/// Splits every edge in the middle and every face around its middle, and moves nothing.
pub fn subdivided(net: &Net) -> Net {
    let (edges, at) = net.edges();
    let (n, m) = (net.p.len() as u32, edges.len() as u32);
    let mut p = net.p.clone();
    p.extend(
        edges
            .iter()
            .map(|e| (net.p[e.0 as usize] + net.p[e.1 as usize]) / 2.0),
    );
    // Faces with three corners get three middle edges, others a middle point.
    let (mut faces, mut of) = (Vec::new(), Vec::new());
    let mut mids = Vec::new();
    // For every new corner the old ones it is the middle of.
    let mut corners: Vec<Vec<u32>> = Vec::new();
    let mut c = 0u32;
    for (i, f) in net.faces.iter().enumerate() {
        let k = f.len() as u32;
        let mid = |s: u32| n + at[&edge(f[(s % k) as usize], f[((s + 1) % k) as usize])];
        let own = |s: u32| vec![c + s % k];
        let half = |s: u32| vec![c + s % k, c + (s + 1) % k];
        if k == 3 {
            for s in 0..3 {
                faces.push(vec![f[s as usize], mid(s), mid(s + 2)]);
                corners.extend([own(s), half(s), half(s + 2)]);
                of.push(i as u32);
            }
            faces.push(vec![mid(0), mid(1), mid(2)]);
            corners.extend([half(0), half(1), half(2)]);
            of.push(i as u32);
        } else {
            let middle = n + m + mids.len() as u32;
            mids.push(i);
            p.push(net.middle(f));
            for s in 0..k {
                faces.push(vec![f[s as usize], mid(s), middle, mid(s + k - 1)]);
                corners.extend([own(s), half(s), (c..c + k).collect(), half(s + k - 1)]);
                of.push(i as u32);
            }
        }
        c += k;
    }
    let mut out = bare(p, faces);
    let wires = net.wires.iter().flat_map(|e| {
        let e = edge(e.0, e.1);
        let m = n + at[&e];
        [edge(e.0, m), edge(e.1, m)]
    });
    out.wires = wires.collect();
    for (name, a) in &net.attrs {
        let get = |i: u32| a.v.get(i as usize).copied().unwrap_or(V::ZERO);
        let yes = |v: V| {
            if a.yes {
                V::splat(f64::from(u8::from(v.x > 1.0 - 1e-9)))
            } else {
                v
            }
        };
        let mean = |all: &[u32]| all.iter().map(|i| get(*i)).sum::<V>() / all.len().max(1) as f64;
        let v: Vec<V> = match a.on {
            On::Point => {
                let old = a.v.iter().copied();
                let e = edges.iter().map(|e| yes((get(e.0) + get(e.1)) / 2.0));
                let f = mids.iter().map(|i| yes(mean(&net.faces[*i])));
                old.chain(e).chain(f).collect()
            }
            On::Face => of.iter().map(|i| get(*i)).collect(),
            On::Corner => corners.iter().map(|c| yes(mean(c))).collect(),
            _ => {
                // Halves of an edge are as it was, new ones within a face are nothing.
                let old = |e: &Edge| {
                    let i = e.1.wrapping_sub(n);
                    if e.0 < n && i < m {
                        get(i)
                    } else {
                        V::ZERO
                    }
                };
                out.edges().0.iter().map(old).collect()
            }
        };
        out.attrs.insert(name.clone(), Attr { v, ..a.clone() });
    }
    out
}

/// What is pulled out of a mesh.
pub struct Pull<'p> {
    pub which: &'p [bool],
    /// Where each goes: per face if `each`, else per point.
    pub by: &'p dyn Fn(usize) -> DVec3,
    pub each: bool,
}

/// Pulls faces out, with new ones along their border.
pub fn extruded(net: &Net, pull: &Pull) -> Net {
    let (n, which) = (net.p.len() as u32, pull.which);
    // New points, as the old ones they are from.
    let mut points: Vec<u32> = (0..n).collect();
    let mut moved: Vec<DVec3> = Vec::new();
    let mut new: HashMap<(usize, u32), u32> = HashMap::new();
    let mut at: HashMap<Edge, usize> = HashMap::new();
    for (f, _) in net.faces.iter().zip(which).filter(|f| *f.1) {
        for (k, a) in f.iter().enumerate() {
            *at.entry(edge(*a, f[(k + 1) % f.len()])).or_default() += 1;
        }
    }
    let (mut faces, mut of, mut corners) = (Vec::new(), Vec::new(), Vec::new());
    let (mut walls, mut wall_of, mut wall_corners) = (Vec::new(), Vec::new(), Vec::new());
    let mut c = 0u32;
    for (i, f) in net.faces.iter().enumerate() {
        let k = f.len() as u32;
        corners.extend(c..c + k);
        of.push(i as u32);
        if !which[i] {
            faces.push(f.clone());
            c += k;
            continue;
        }
        let key = if pull.each { i } else { usize::MAX };
        let top: Vec<u32> = f
            .iter()
            .map(|p| {
                *new.entry((key, *p)).or_insert_with(|| {
                    points.push(*p);
                    moved.push((pull.by)(if pull.each { i } else { *p as usize }));
                    points.len() as u32 - 1
                })
            })
            .collect();
        for s in 0..k {
            let t = (s + 1) % k;
            let (a, b) = (f[s as usize], f[t as usize]);
            if pull.each || at[&edge(a, b)] == 1 {
                walls.push(vec![a, b, top[t as usize], top[s as usize]]);
                wall_of.push(i as u32);
                wall_corners.extend([c + s, c + t, c + t, c + s]);
            }
        }
        faces.push(top);
        c += k;
    }
    let first = faces.len();
    faces.extend(walls);
    of.extend(wall_of);
    corners.extend(wall_corners);
    let mut out = net.made_of(&points, faces, (&of, &corners), net.wires.clone());
    for (p, by) in out.p[n as usize..].iter_mut().zip(&moved) {
        *p += *by;
    }
    mark(
        &mut out,
        On::Face,
        "Top",
        (0..of.len()).map(|i| i < first && which[i]),
    );
    mark(
        &mut out,
        On::Face,
        "Side",
        (0..of.len()).map(|i| i >= first),
    );
    // Points that nothing holds any more.
    let mut used = vec![false; out.p.len()];
    let all = out.faces.iter().flatten();
    all.for_each(|p| used[*p as usize] = true);
    for w in &out.wires {
        used[w.0 as usize] = true;
        used[w.1 as usize] = true;
    }
    let was: BTreeSet<u32> = net.faces.iter().flatten().copied().collect();
    let keep = |i: usize| used[i] || !was.contains(&(i as u32));
    if (0..out.p.len()).all(keep) {
        return out;
    }
    out.kept(&keep, &|_| true, &|_| true)
}

/// Pulls edges out into faces. `by` for each point.
pub fn drawn_edges(net: &Net, which: &[bool], by: &dyn Fn(usize) -> DVec3) -> Net {
    let (edges, _) = net.edges();
    let n = net.p.len() as u32;
    let mut points: Vec<u32> = (0..n).collect();
    let mut new: HashMap<u32, u32> = HashMap::new();
    // Which way round a face has it: the new one goes the other way.
    let mut ways: HashMap<Edge, (bool, u32, [u32; 2])> = HashMap::new();
    let mut c = 0;
    for (i, f) in net.faces.iter().enumerate() {
        let k = f.len();
        for (s, a) in f.iter().enumerate() {
            let b = f[(s + 1) % k];
            let own = [c + s as u32, c + ((s + 1) % k) as u32];
            ways.entry(edge(*a, b)).or_insert((*a < b, i as u32, own));
        }
        c += k as u32;
    }
    let mut faces = net.faces.clone();
    let mut of: Vec<u32> = (0..faces.len() as u32).collect();
    let mut corners: Vec<u32> = (0..c).collect();
    let old = faces.len();
    for (e, _) in edges.iter().zip(which).filter(|e| *e.1) {
        let [a, b] = [e.0, e.1].map(|p| {
            *new.entry(p).or_insert_with(|| {
                points.push(p);
                points.len() as u32 - 1
            })
        });
        let (same, from, own) = ways.get(e).copied().unwrap_or((false, NEW, [NEW; 2]));
        let own = if same { own } else { [own[1], own[0]] };
        if same {
            faces.push(vec![e.1, e.0, a, b]);
            corners.extend([own[1], own[0], own[0], own[1]]);
        } else {
            faces.push(vec![e.0, e.1, b, a]);
            corners.extend([own[0], own[1], own[1], own[0]]);
        }
        of.push(from);
    }
    let bare = bare(Vec::new(), faces);
    let (_, used) = bare.edges();
    let wires = net
        .wires
        .iter()
        .filter(|w| !used.contains_key(&edge(w.0, w.1)));
    let wires = wires.copied().collect();
    let mut out = net.made_of(&points, bare.faces, (&of, &corners), wires);
    for (k, from) in points.iter().enumerate().skip(n as usize) {
        out.p[k] += by(*from as usize);
    }
    let many = out.faces.len();
    let top: BTreeSet<Edge> = edges
        .iter()
        .zip(which)
        .filter(|e| *e.1)
        .map(|(e, _)| edge(new[&e.0], new[&e.1]))
        .collect();
    let (all, _) = out.edges();
    mark(
        &mut out,
        On::Edge,
        "Top",
        all.iter().map(|e| top.contains(e)),
    );
    mark(&mut out, On::Face, "Side", (0..many).map(|i| i >= old));
    out
}

/// Pulls points out into edges.
pub fn drawn_points(net: &Net, which: &[bool], by: &dyn Fn(usize) -> DVec3) -> Net {
    let n = net.p.len() as u32;
    let from = (0..n).filter(|i| which[*i as usize]);
    let from: Vec<u32> = from.collect();
    let points: Vec<u32> = (0..n).chain(from.iter().copied()).collect();
    let mut wires = net.wires.clone();
    wires.extend(from.iter().enumerate().map(|(k, i)| (*i, n + k as u32)));
    let of: Vec<u32> = (0..net.faces.len() as u32).collect();
    let corners: Vec<u32> = (0..net.corners() as u32).collect();
    let mut out = net.made_of(&points, net.faces.clone(), (&of, &corners), wires);
    for (k, i) in from.iter().enumerate() {
        out.p[n as usize + k] += by(*i as usize);
    }
    let (many, all) = (out.p.len(), out.edges().0);
    mark(
        &mut out,
        On::Point,
        "Top",
        (0..many).map(|i| i >= n as usize),
    );
    let new = |e: &Edge| e.1 >= n;
    mark(&mut out, On::Edge, "Side", all.iter().map(new));
    out
}

/// Faces looking the other way.
pub fn flipped(net: &Net, which: &dyn Fn(usize) -> bool) -> Net {
    let (mut faces, mut corners) = (Vec::new(), Vec::new());
    let mut c = 0u32;
    for (i, f) in net.faces.iter().enumerate() {
        let k = f.len() as u32;
        let turn = which(i);
        // The first corner stays the first.
        let all = (0..k).map(|s| if turn { (k - s) % k } else { s });
        let all: Vec<u32> = all.collect();
        faces.push(all.iter().map(|s| f[*s as usize]).collect());
        corners.extend(all.iter().map(|s| c + s));
        c += k;
    }
    let points: Vec<u32> = (0..net.p.len() as u32).collect();
    let of: Vec<u32> = (0..net.faces.len() as u32).collect();
    net.made_of(&points, faces, (&of, &corners), net.wires.clone())
}

pub fn triangulated(net: &Net, which: &dyn Fn(usize) -> bool) -> Net {
    let (mut faces, mut of, mut corners) = (Vec::new(), Vec::new(), Vec::new());
    let mut c = 0u32;
    for (i, f) in net.faces.iter().enumerate() {
        if f.len() > 3 && which(i) {
            let p: Vec<DVec3> = f.iter().map(|i| net.p[*i as usize]).collect();
            let all = match f.len() {
                // The shorter way across.
                4 if p[1].distance(p[3]) < p[0].distance(p[2]) => vec![[0, 1, 3], [1, 2, 3]],
                _ => triangulate_polygon(&p, net.wide(f).normalize_or_zero()),
            };
            for t in all {
                faces.push(t.map(|k| f[k as usize]).to_vec());
                corners.extend(t.map(|k| c + k));
                of.push(i as u32);
            }
        } else {
            faces.push(f.clone());
            corners.extend(c..c + f.len() as u32);
            of.push(i as u32);
        }
        c += f.len() as u32;
    }
    let points: Vec<u32> = (0..net.p.len() as u32).collect();
    net.made_of(&points, faces, (&of, &corners), net.wires.clone())
}

/// Where points lie that are joined: in the middle of all.
pub fn amid(p: &[DVec3], to: &[u32]) -> Vec<DVec3> {
    let mut all = vec![(DVec3::ZERO, 0.0); p.len()];
    for (q, t) in p.iter().zip(to) {
        all[*t as usize].0 += *q;
        all[*t as usize].1 += 1.0;
    }
    let all = all.iter().zip(p);
    all.map(|((s, n), p)| if *n > 1.0 { *s / *n } else { *p })
        .collect()
}

/// Joins points: each goes to the one that `to` names, which has to name itself.
pub fn joined(net: &Net, to: &[u32]) -> Net {
    let (mut points, mut new) = (Vec::new(), vec![NEW; to.len()]);
    for (i, t) in to.iter().enumerate() {
        if *t as usize == i {
            new[i] = points.len() as u32;
            points.push(i as u32);
        }
    }
    let now = |i: u32| new[to[i as usize] as usize];
    let (mut faces, mut of, mut corners) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen = BTreeSet::new();
    let mut c = 0u32;
    for (i, f) in net.faces.iter().enumerate() {
        let all: Vec<u32> = f.iter().map(|p| now(*p)).collect();
        let k = all.len();
        let keep: Vec<usize> = (0..k).filter(|s| all[*s] != all[(s + 1) % k]).collect();
        let g: Vec<u32> = keep.iter().map(|s| all[*s]).collect();
        let mut name = g.clone();
        name.sort_unstable();
        if g.len() > 2 && seen.insert(name) {
            faces.push(g);
            of.push(i as u32);
            corners.extend(keep.iter().map(|s| c + *s as u32));
        }
        c += k as u32;
    }
    let bare = bare(Vec::new(), faces);
    let (_, used) = bare.edges();
    let wires: BTreeSet<Edge> = net
        .edges()
        .0
        .iter()
        .map(|w| edge(now(w.0), now(w.1)))
        .filter(|e| e.0 != e.1 && !used.contains_key(e))
        .collect();
    let wires = wires.into_iter().collect();
    net.made_of(&points, bare.faces, (&of, &corners), wires)
}

/// For points closer than `near` the first of them.
pub fn close(p: &[DVec3], near: f64, which: &dyn Fn(usize) -> bool) -> Vec<u32> {
    let size = near.max(1e-9);
    let cell = |p: DVec3| (p / size).floor().as_i64vec3().to_array();
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut to: Vec<u32> = (0..p.len() as u32).collect();
    for i in 0..p.len() {
        if !which(i) {
            continue;
        }
        let c = cell(p[i]);
        let mut best = (near * near * (1.0 + 1e-9), NEW);
        for k in 0..27 {
            let d = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let c = [0, 1, 2].map(|a| c[a] + d[a]);
            for j in grid.get(&c).into_iter().flatten() {
                let far = p[*j as usize].distance_squared(p[i]);
                if far <= best.0 {
                    best = (far, *j);
                }
            }
        }
        if best.1 == NEW {
            grid.entry(c).or_default().push(i as u32);
        } else {
            to[i] = best.1;
        }
    }
    to
}

/// Cuts the mesh open along edges.
pub fn split(net: &Net, which: &[bool]) -> Net {
    let (_, at) = net.edges();
    let cut = |a: u32, b: u32| which[at[&edge(a, b)] as usize];
    let mut c = Vec::new();
    for f in &net.faces {
        c.push(c.last().copied().unwrap_or(0) + f.len());
    }
    let start = |i: usize| if i == 0 { 0 } else { c[i - 1] };
    // Corners at a point stay together across edges that are not cut.
    let mut up: Vec<usize> = (0..net.corners()).collect();
    fn root(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let mut sides: HashMap<Edge, [usize; 2]> = HashMap::new();
    for (i, f) in net.faces.iter().enumerate() {
        for (k, a) in f.iter().enumerate() {
            let b = f[(k + 1) % f.len()];
            if cut(*a, b) {
                continue;
            }
            let (x, y) = (start(i) + k, start(i) + (k + 1) % f.len());
            let ends = if *a < b { [x, y] } else { [y, x] };
            match sides.get(&edge(*a, b)) {
                None => {
                    sides.insert(edge(*a, b), ends);
                }
                Some(other) => {
                    for (p, q) in other.iter().zip(ends) {
                        let (p, q) = (root(&mut up, *p), root(&mut up, q));
                        up[p.max(q)] = p.min(q);
                    }
                }
            }
        }
    }
    let mut points: Vec<u32> = (0..net.p.len() as u32).collect();
    let mut name: HashMap<usize, u32> = HashMap::new();
    let mut taken = vec![false; net.p.len()];
    // Loose edges keep the points they have.
    for w in &net.wires {
        taken[w.0 as usize] = true;
        taken[w.1 as usize] = true;
    }
    let mut faces = Vec::new();
    for (i, f) in net.faces.iter().enumerate() {
        let one = |(k, p): (usize, &u32)| {
            let r = root(&mut up, start(i) + k);
            *name.entry(r).or_insert_with(|| {
                if !std::mem::replace(&mut taken[*p as usize], true) {
                    return *p;
                }
                points.push(*p);
                points.len() as u32 - 1
            })
        };
        faces.push(f.iter().enumerate().map(one).collect());
    }
    let of: Vec<u32> = (0..net.faces.len() as u32).collect();
    let corners: Vec<u32> = (0..net.corners() as u32).collect();
    net.made_of(&points, faces, (&of, &corners), net.wires.clone())
}

/// A face for each point and a point for each face. At the border, without `keep`, there is
/// none.
pub fn dual(net: &Net, keep: bool) -> Net {
    let mut around: Vec<Vec<(u32, u32, u32)>> = vec![Vec::new(); net.p.len()];
    for (i, f) in net.faces.iter().enumerate() {
        let k = f.len();
        for (s, p) in f.iter().enumerate() {
            around[*p as usize].push((f[(s + 1) % k], f[(s + k - 1) % k], i as u32));
        }
    }
    let mut p: Vec<DVec3> = net.faces.iter().map(|f| net.middle(f)).collect();
    let mut mids: HashMap<Edge, u32> = HashMap::new();
    let mut faces = Vec::new();
    for (i, all) in around.iter().enumerate() {
        if all.is_empty() {
            continue;
        }
        // From the one that none comes before, or from any.
        let open = all.iter().find(|a| !all.iter().any(|b| b.1 == a.0));
        let first = open.unwrap_or(&all[0]);
        let mut row = vec![first.2];
        let mut now = *first;
        while row.len() < all.len() {
            match all.iter().find(|a| a.0 == now.1) {
                Some(next) if next.2 != first.2 => {
                    row.push(next.2);
                    now = *next;
                }
                _ => break,
            }
        }
        if open.is_some() {
            if !keep {
                continue;
            }
            let mut mid = |q: u32| {
                *mids.entry(edge(i as u32, q)).or_insert_with(|| {
                    p.push((net.p[i] + net.p[q as usize]) / 2.0);
                    p.len() as u32 - 1
                })
            };
            let (a, b) = (mid(first.0), mid(now.1));
            row.insert(0, a);
            row.push(b);
            p.push(net.p[i]);
            row.push(p.len() as u32 - 1);
        }
        if row.len() > 2 {
            faces.push(row);
        }
    }
    bare(p, faces)
}

/// The smallest solid without hollows around points.
pub fn hull(p: &[DVec3]) -> Option<Net> {
    let (mut low, mut high) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for q in p {
        (low, high) = (low.min(*q), high.max(*q));
    }
    let near = (high - low).max_element() * 1e-9;
    let far = |f: &dyn Fn(DVec3) -> f64| {
        let all = (0..p.len()).max_by(|a, b| f(p[*a]).total_cmp(&f(p[*b])))?;
        (f(p[all]) > near).then_some(all)
    };
    let a = (0..p.len()).min_by(|a, b| p[*a].x.total_cmp(&p[*b].x))?;
    let b = far(&|q| q.distance(p[a]))?;
    let way = (p[b] - p[a]).normalize();
    let c = far(&|q| (q - p[a]).cross(way).length())?;
    let n = (p[b] - p[a]).cross(p[c] - p[a]).normalize();
    let d = far(&|q| (q - p[a]).dot(n).abs())?;
    let (b, c) = match (p[d] - p[a]).dot(n) > 0.0 {
        true => (c, b),
        false => (b, c),
    };
    struct Side {
        f: [usize; 3],
        n: DVec3,
        out: Vec<usize>,
    }
    let side = |f: [usize; 3]| {
        let n = (p[f[1]] - p[f[0]]).cross(p[f[2]] - p[f[0]]);
        Side {
            f,
            n: n.normalize_or_zero(),
            out: Vec::new(),
        }
    };
    let above = |s: &Side, i: usize| (p[i] - p[s.f[0]]).dot(s.n);
    let mut sides: Vec<Side> = [[a, b, c], [a, c, d], [c, b, d], [b, a, d]]
        .into_iter()
        .map(side)
        .collect();
    let give = |sides: &mut [Side], all: Vec<usize>| {
        for i in all {
            if let Some(s) = sides.iter_mut().find(|s| above(s, i) > near) {
                s.out.push(i);
            }
        }
    };
    give(&mut sides, (0..p.len()).collect());
    while let Some(k) = sides.iter().position(|s| !s.out.is_empty()) {
        let s = &sides[k];
        let top = s
            .out
            .iter()
            .max_by(|a, b| above(s, **a).total_cmp(&above(s, **b)));
        let top = *top?;
        let (seen, rest): (Vec<Side>, Vec<Side>) =
            sides.into_iter().partition(|s| above(s, top) > near);
        let all: BTreeSet<(usize, usize)> = seen
            .iter()
            .flat_map(|s| [0, 1, 2].map(|i| (s.f[i], s.f[(i + 1) % 3])))
            .collect();
        let rim = all.iter().filter(|e| !all.contains(&(e.1, e.0)));
        let mut new: Vec<Side> = rim.map(|e| side([e.0, e.1, top])).collect();
        let left = seen.into_iter().flat_map(|s| s.out);
        give(&mut new, left.filter(|i| *i != top).collect());
        sides = rest;
        sides.extend(new);
    }
    let mut name = HashMap::new();
    let mut out = Net::default();
    for s in &sides {
        let f = s.f.map(|i| {
            *name.entry(i).or_insert_with(|| {
                out.p.push(p[i]);
                out.p.len() as u32 - 1
            })
        });
        out.faces.push(f.to_vec());
    }
    Some(out)
}

/// Faces that hang together, or edges that do, as groups of the points they have.
pub fn pieces(net: &Net, which: &[bool], on: On) -> Vec<(Vec<usize>, BTreeSet<u32>)> {
    let edges: Vec<Vec<u32>> = match on {
        On::Edge => net.edges().0.iter().map(|e| vec![e.0, e.1]).collect(),
        _ => net.faces.clone(),
    };
    let chosen = edges.iter().zip(which).filter(|e| *e.1);
    let part = Net {
        p: net.p.clone(),
        faces: chosen.map(|e| e.0.clone()).collect(),
        ..Net::default()
    };
    let (of, _) = islands(&part);
    let mut all: std::collections::BTreeMap<u32, (Vec<usize>, BTreeSet<u32>)> = Default::default();
    for (i, e) in edges.iter().enumerate().filter(|e| which[e.0]) {
        let Some(first) = e.first() else { continue };
        let one = all.entry(of[*first as usize]).or_default();
        one.0.push(i);
        one.1.extend(e);
    }
    all.into_values().collect()
}

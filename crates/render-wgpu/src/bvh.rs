//! Bounding volume hierarchy over world-space triangles, for light rays on the CPU.
//!
//! Binary, binned surface-area heuristic, built on several threads. Rays are single
//! precision, like the vertices the GPU draws.

use glam::Vec3;

/// A triangle as Möller-Trumbore wants it: one corner and two edges.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tri {
    pub v0: Vec3,
    pub e1: Vec3,
    pub e2: Vec3,
}

impl Tri {
    fn bounds(&self) -> (Vec3, Vec3) {
        let (b, c) = (self.v0 + self.e1, self.v0 + self.e2);
        (self.v0.min(b).min(c), self.v0.max(b).max(c))
    }
}

/// `count == 0`: inner node, children at `first` and `first + 1`; else a leaf holding
/// `order[first..first + count]`.
#[derive(Debug, Clone, Copy)]
struct Node {
    min: Vec3,
    first: u32,
    max: Vec3,
    count: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub t: f32,
    pub tri: u32,
    /// Barycentric weights of the second and third corner.
    pub u: f32,
    pub v: f32,
}

pub struct Bvh {
    nodes: Vec<Node>,
    /// Triangles in leaf order, and the index each had in the input.
    tris: Vec<Tri>,
    order: Vec<u32>,
}

const BINS: usize = 12;
const LEAF: usize = 4;
/// Subtrees up to this many triangles are built by one thread.
const TASK: usize = 8192;

/// One triangle during the build.
#[derive(Clone, Copy)]
struct Item {
    min: Vec3,
    max: Vec3,
    id: u32,
}

impl Item {
    fn center2(&self) -> Vec3 {
        self.min + self.max
    }
}

fn area(min: Vec3, max: Vec3) -> f32 {
    let d = (max - min).max(Vec3::ZERO);
    d.x * d.y + d.y * d.z + d.z * d.x
}

fn enclose(items: &[Item]) -> (Vec3, Vec3) {
    items.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), i| (lo.min(i.min), hi.max(i.max)),
    )
}

/// Reorder `items` and return where the second half starts, or `None` for a leaf.
fn split(items: &mut [Item]) -> Option<usize> {
    if items.len() <= LEAF {
        return None;
    }
    let (lo, hi) = items.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), i| (lo.min(i.center2()), hi.max(i.center2())),
    );
    let ext = hi - lo;
    let axis = if ext.x >= ext.y && ext.x >= ext.z {
        0
    } else if ext.y >= ext.z {
        1
    } else {
        2
    };
    let half = items.len() / 2;
    // All centres in one spot (or not finite): any halving will do.
    if ext[axis].is_nan() || ext[axis] <= 0.0 {
        return Some(half);
    }
    let k = BINS as f32 / ext[axis];
    let bin = |i: &Item| (((i.center2()[axis] - lo[axis]) * k) as usize).min(BINS - 1);
    let empty = (
        Vec3::splat(f32::INFINITY),
        Vec3::splat(f32::NEG_INFINITY),
        0usize,
    );
    let mut bins = [empty; BINS];
    for i in items.iter() {
        let b = &mut bins[bin(i)];
        *b = (b.0.min(i.min), b.1.max(i.max), b.2 + 1);
    }
    let join =
        |a: (Vec3, Vec3, usize), b: (Vec3, Vec3, usize)| (a.0.min(b.0), a.1.max(b.1), a.2 + b.2);
    let mut right = [0.0f32; BINS];
    let mut acc = empty;
    for b in (1..BINS).rev() {
        acc = join(acc, bins[b]);
        right[b] = area(acc.0, acc.1) * acc.2 as f32;
    }
    let mut best = (f32::INFINITY, 0);
    let mut acc = empty;
    for b in 1..BINS {
        acc = join(acc, bins[b - 1]);
        let cost = area(acc.0, acc.1) * acc.2 as f32 + right[b];
        if acc.2 > 0 && acc.2 < items.len() && cost < best.0 {
            best = (cost, b);
        }
    }
    if best.1 == 0 {
        return Some(half);
    }
    let mut mid = 0;
    for i in 0..items.len() {
        if bin(&items[i]) < best.1 {
            items.swap(i, mid);
            mid += 1;
        }
    }
    Some(mid)
}

/// Build the subtree of `items` (which start at `offset` in the final order) into `nodes`,
/// its root being the existing node `at`. Subtrees of at most `defer` triangles are left
/// for later and listed in `tasks` as (node, start, length).
fn build(
    nodes: &mut Vec<Node>,
    at: usize,
    items: &mut [Item],
    offset: usize,
    defer: usize,
    tasks: &mut Vec<(usize, usize, usize)>,
) {
    let mut stack = vec![(at, 0, items.len())];
    while let Some((at, start, len)) = stack.pop() {
        if len <= defer {
            tasks.push((at, start, len));
            continue;
        }
        let part = &mut items[start..start + len];
        let (min, max) = enclose(part);
        let mut node = Node {
            min,
            max,
            first: (offset + start) as u32,
            count: len as u32,
        };
        if let Some(mid) = split(part) {
            let first = nodes.len();
            node.first = first as u32;
            node.count = 0;
            nodes.extend([node; 2]);
            stack.push((first, start, mid));
            stack.push((first + 1, start + mid, len - mid));
        }
        nodes[at] = node;
    }
}

impl Bvh {
    pub fn new(input: &[Tri]) -> Bvh {
        let mut items: Vec<Item> = input
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (min, max) = t.bounds();
                Item {
                    min,
                    max,
                    id: i as u32,
                }
            })
            .collect();
        let empty = Node {
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
            first: 0,
            count: 0,
        };
        let mut nodes = vec![empty];
        if items.is_empty() {
            return Bvh {
                nodes: Vec::new(),
                tris: Vec::new(),
                order: Vec::new(),
            };
        }
        // The top of the tree here, then its subtrees in parallel, then join them.
        let mut tasks = Vec::new();
        build(&mut nodes, 0, &mut items, 0, TASK, &mut tasks);
        tasks.sort_by_key(|t| t.1);
        let mut jobs = Vec::with_capacity(tasks.len());
        let mut rest = &mut items[..];
        for &(at, start, len) in &tasks {
            let (part, tail) = std::mem::take(&mut rest).split_at_mut(len);
            rest = tail;
            jobs.push((at, start, part, Vec::new()));
        }
        crate::par::for_each(&mut jobs, |(_, start, part, out)| {
            out.push(empty);
            build(out, 0, part, *start, 0, &mut Vec::new());
        });
        for (at, _, _, sub) in jobs {
            // Node 0 replaces the placeholder; the others go to the end.
            let shift = nodes.len() as u32 - 1;
            for (i, mut n) in sub.into_iter().enumerate() {
                if n.count == 0 {
                    n.first += shift;
                }
                if i == 0 {
                    nodes[at] = n;
                } else {
                    nodes.push(n);
                }
            }
        }
        Bvh {
            nodes,
            tris: items.iter().map(|i| input[i.id as usize]).collect(),
            order: items.iter().map(|i| i.id).collect(),
        }
    }

    /// The nearest triangle along the ray closer than `max`, among those `accept` takes
    /// (called with a candidate hit). With `any`, the first one found.
    pub fn trace(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        accept: impl Fn(&Hit) -> bool,
    ) -> Option<Hit> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = dir.recip();
        let mut best: Option<Hit> = None;
        let mut limit = max;
        // Entry distance into a box, or infinity.
        let enter = |n: &Node, limit: f32| {
            let a = (n.min - org) * inv;
            let b = (n.max - org) * inv;
            let near = a.min(b).max_element().max(0.0);
            let far = a.max(b).min_element();
            if near <= far * 1.000_001 && near < limit {
                near
            } else {
                f32::INFINITY
            }
        };
        let mut stack = [(0u32, 0.0f32); 96];
        let mut top = 0;
        let mut at = 0u32;
        if enter(&self.nodes[0], limit) == f32::INFINITY {
            return None;
        }
        loop {
            let n = &self.nodes[at as usize];
            if n.count > 0 {
                for i in n.first..n.first + n.count {
                    let t = &self.tris[i as usize];
                    let p = dir.cross(t.e2);
                    let det = t.e1.dot(p);
                    if det == 0.0 {
                        continue;
                    }
                    let f = 1.0 / det;
                    let s = org - t.v0;
                    let u = f * s.dot(p);
                    if !(0.0..=1.0).contains(&u) {
                        continue;
                    }
                    let q = s.cross(t.e1);
                    let v = f * dir.dot(q);
                    if v < 0.0 || u + v > 1.0 {
                        continue;
                    }
                    let d = f * t.e2.dot(q);
                    if d > 0.0 && d < limit {
                        let hit = Hit {
                            t: d,
                            tri: self.order[i as usize],
                            u,
                            v,
                        };
                        if accept(&hit) {
                            if any {
                                return Some(hit);
                            }
                            limit = d;
                            best = Some(hit);
                        }
                    }
                }
            } else {
                let (mut a, mut b) = (n.first, n.first + 1);
                let mut da = enter(&self.nodes[a as usize], limit);
                let mut db = enter(&self.nodes[b as usize], limit);
                if db < da {
                    std::mem::swap(&mut a, &mut b);
                    std::mem::swap(&mut da, &mut db);
                }
                if da < f32::INFINITY {
                    if db < f32::INFINITY && top < stack.len() {
                        stack[top] = (b, db);
                        top += 1;
                    }
                    at = a;
                    continue;
                }
            }
            loop {
                if top == 0 {
                    return best;
                }
                top -= 1;
                if stack[top].1 < limit {
                    at = stack[top].0;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Small deterministic generator, 0 to 1.
    fn rng(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 8) as f32 / (1 << 24) as f32
    }

    #[test]
    fn finds_the_same_hits_as_testing_every_triangle() {
        let mut s = 7;
        let mut v = |k: f32| Vec3::new(rng(&mut s), rng(&mut s), rng(&mut s)) * k - k * 0.5;
        // Enough triangles for several parallel subtrees.
        let tris: Vec<Tri> = (0..20_000)
            .map(|_| Tri {
                v0: v(10.0),
                e1: v(0.8),
                e2: v(0.8),
            })
            .collect();
        let bvh = Bvh::new(&tris);
        let mut hits = 0;
        for _ in 0..60 {
            let (org, dir) = (v(12.0), v(2.0).normalize());
            let slow = tris
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let one = Bvh::new(std::slice::from_ref(t));
                    one.trace(org, dir, 100.0, false, |_| true)
                        .map(|h| (h.t, i as u32))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let fast = bvh.trace(org, dir, 100.0, false, |_| true);
            assert_eq!(fast.map(|h| (h.t, h.tri)), slow);
            let any = bvh.trace(org, dir, 100.0, true, |_| true);
            assert_eq!(any.is_some(), slow.is_some());
            hits += slow.is_some() as u32;
        }
        assert!(hits > 20, "{hits}");
    }

    #[test]
    fn copes_with_no_triangles_and_with_identical_ones() {
        assert!(Bvh::new(&[])
            .trace(Vec3::ZERO, Vec3::X, 1.0, false, |_| true)
            .is_none());
        let t = Tri {
            v0: Vec3::new(1.0, -1.0, -1.0),
            e1: Vec3::Y * 4.0,
            e2: Vec3::Z * 4.0,
        };
        let bvh = Bvh::new(&vec![t; 1000]);
        let h = bvh.trace(Vec3::ZERO, Vec3::X, 9.0, false, |_| true);
        assert_eq!(h.map(|h| h.t), Some(1.0));
    }
}

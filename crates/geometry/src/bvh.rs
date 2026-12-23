//! Bounding volume hierarchy over world-space triangles, for light rays on the CPU.
//!
//! Binned surface-area heuristic, built as a binary tree on several threads and then
//! flattened to four children per node, so that a ray tests four boxes or triangles at
//! once. Rays are single precision, like the vertices the GPU draws.

use glam::{Vec3, Vec4};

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

/// Four boxes, one coordinate per vector. Unused ones are inside out: no ray meets them.
struct Wide {
    min: [Vec4; 3],
    max: [Vec4; 3],
    /// Index of a node, or of a leaf with [`IS_LEAF`] set.
    child: [u32; 4],
}

const IS_LEAF: u32 = 1 << 31;

impl Default for Wide {
    fn default() -> Wide {
        Wide {
            min: [Vec4::INFINITY; 3],
            max: [Vec4::NEG_INFINITY; 3],
            child: [IS_LEAF; 4],
        }
    }
}

/// Up to four triangles, one coordinate per vector, and the index each had in the input.
/// Unused ones have no area: no ray meets them.
struct Leaf {
    v0: [Vec4; 3],
    e1: [Vec4; 3],
    e2: [Vec4; 3],
    id: [u32; 4],
}

pub struct Bvh {
    nodes: Vec<Wide>,
    leaves: Vec<Leaf>,
}

/// Four vectors, one coordinate each per result.
fn turned(v: [Vec3; 4]) -> [Vec4; 3] {
    [0, 1, 2].map(|k| Vec4::from_array(v.map(|v| v[k])))
}

fn cross(a: [Vec4; 3], b: [Vec4; 3]) -> [Vec4; 3] {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

fn dot(a: [Vec4; 3], b: [Vec4; 3]) -> Vec4 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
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
                leaves: Vec::new(),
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
        Bvh::flatten(&nodes, &items, input)
    }

    fn flatten(binary: &[Node], items: &[Item], input: &[Tri]) -> Bvh {
        let mut out = Bvh {
            nodes: Vec::with_capacity(binary.len() / 4 + 1),
            leaves: Vec::with_capacity(binary.len() / 2 + 1),
        };
        // A place in `nodes` and the binary node it stands for.
        let mut stack = vec![(0, 0u32)];
        out.nodes.push(Wide::default());
        while let Some((at, root)) = stack.pop() {
            let mut kids = vec![root];
            // Open the biggest until there are four.
            while kids.len() < 4 {
                let inner = kids.iter().enumerate();
                let inner = inner.filter(|(_, k)| binary[**k as usize].count == 0);
                let size = |k: u32| area(binary[k as usize].min, binary[k as usize].max);
                let Some((i, _)) = inner.max_by(|a, b| size(*a.1).total_cmp(&size(*b.1))) else {
                    break;
                };
                let first = binary[kids[i] as usize].first;
                kids[i] = first;
                kids.push(first + 1);
            }
            let (mut min, mut max) = ([Vec3::INFINITY; 4], [Vec3::NEG_INFINITY; 4]);
            for (i, &k) in kids.iter().enumerate() {
                let n = &binary[k as usize];
                (min[i], max[i]) = (n.min, n.max);
                let child = if n.count == 0 {
                    let to = out.nodes.len();
                    out.nodes.push(Wide::default());
                    stack.push((to, k));
                    to as u32
                } else {
                    let (mut t, mut id) = ([Tri::default(); LEAF], [0; LEAF]);
                    let of = &items[n.first as usize..(n.first + n.count) as usize];
                    for (j, item) in of.iter().enumerate() {
                        (t[j], id[j]) = (input[item.id as usize], item.id);
                    }
                    out.leaves.push(Leaf {
                        v0: turned(t.map(|t| t.v0)),
                        e1: turned(t.map(|t| t.e1)),
                        e2: turned(t.map(|t| t.e2)),
                        id,
                    });
                    IS_LEAF | (out.leaves.len() - 1) as u32
                };
                out.nodes[at].child[i] = child;
            }
            (out.nodes[at].min, out.nodes[at].max) = (turned(min), turned(max));
        }
        out
    }

    /// The nearest triangle along the ray no further than `max`, among those `accept` takes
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
        // No component is zero: that would make 0 * infinity of a ray along a box's side.
        let safe = |d: f32| {
            if d.abs() < 1e-30 {
                1e-30f32.copysign(d)
            } else {
                d
            }
        };
        let inv = [0, 1, 2].map(|k| Vec4::splat(1.0 / safe(dir[k])));
        let from = [0, 1, 2].map(|k| Vec4::splat(org[k]));
        let along = [0, 1, 2].map(|k| Vec4::splat(dir[k]));
        let (zero, one) = (Vec4::ZERO, Vec4::ONE);
        let mut best: Option<Hit> = None;
        let mut limit = max;
        let mut stack = [(0u32, 0.0f32); 192];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (at, near) = stack[top];
            if near > limit {
                continue;
            }
            if at & IS_LEAF != 0 {
                let l = &self.leaves[(at & !IS_LEAF) as usize];
                let p = cross(along, l.e2);
                let f = dot(l.e1, p).recip();
                let s = [0, 1, 2].map(|k| from[k] - l.v0[k]);
                let u = f * dot(s, p);
                let q = cross(s, l.e1);
                let v = f * dot(along, q);
                let d = f * dot(l.e2, q);
                // Without area `f` is infinite and these are not numbers: no hit.
                let met = u.cmpge(zero)
                    & u.cmple(one)
                    & v.cmpge(zero)
                    & (u + v).cmple(one)
                    & d.cmpgt(zero)
                    & d.cmple(Vec4::splat(limit));
                let mut lanes = met.bitmask();
                while lanes != 0 {
                    let i = lanes.trailing_zeros() as usize;
                    lanes &= lanes - 1;
                    // Of two at the same distance the one listed first, whatever the tree.
                    let tie = || best.is_some_and(|b| b.tri < l.id[i]);
                    if d[i] > limit || d[i] == limit && tie() {
                        continue;
                    }
                    let hit = Hit {
                        t: d[i],
                        tri: l.id[i],
                        u: u[i],
                        v: v[i],
                    };
                    if accept(&hit) {
                        if any {
                            return Some(hit);
                        }
                        limit = d[i];
                        best = Some(hit);
                    }
                }
                continue;
            }
            let n = &self.nodes[at as usize];
            let a = [0, 1, 2].map(|k| (n.min[k] - from[k]) * inv[k]);
            let b = [0, 1, 2].map(|k| (n.max[k] - from[k]) * inv[k]);
            let near = a[0].min(b[0]).max(a[1].min(b[1])).max(a[2].min(b[2]));
            let near = near.max(zero);
            let far = a[0].max(b[0]).min(a[1].max(b[1])).min(a[2].max(b[2]));
            let met = near.cmple(far * 1.000_001) & near.cmple(Vec4::splat(limit));
            // Nearest on top.
            let first = top;
            let mut lanes = met.bitmask();
            while lanes != 0 {
                let i = lanes.trailing_zeros() as usize;
                lanes &= lanes - 1;
                if top == stack.len() {
                    break;
                }
                let mut j = top;
                while j > first && stack[j - 1].1 < near[i] {
                    stack[j] = stack[j - 1];
                    j -= 1;
                }
                stack[j] = (n.child[i], near[i]);
                top += 1;
            }
        }
        best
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

    /// A glass: long thin triangles that share edges, walls close together.
    fn tumbler() -> Vec<Tri> {
        let at = |r: f32, y: f32, k: usize| {
            let (s, c) = (k as f32 * std::f32::consts::TAU / 256.0).sin_cos();
            Vec3::new(r * c, y, r * s)
        };
        let rings = [
            (0.0313, 0.002),
            (0.0365, 0.119),
            (0.0346, 0.119),
            (0.0299, 0.0115),
        ];
        let mut tris = Vec::new();
        for w in rings.windows(2) {
            for k in 0..256 {
                let [a, b] = [at(w[0].0, w[0].1, k), at(w[0].0, w[0].1, k + 1)];
                let [c, d] = [at(w[1].0, w[1].1, k), at(w[1].0, w[1].1, k + 1)];
                for [p, q, r] in [[a, b, c], [b, d, c]] {
                    tris.push(Tri {
                        v0: p,
                        e1: q - p,
                        e2: r - p,
                    });
                }
            }
        }
        tris
    }

    #[test]
    fn ties_and_shared_edges_do_not_depend_on_the_tree() {
        // Twice the same glass: every hit is a tie.
        let one = tumbler();
        let two: Vec<Tri> = one.iter().chain(&one).copied().collect();
        let (one, two) = (Bvh::new(&one), Bvh::new(&two));
        let mut s = 3;
        let mut v = |k: f32| Vec3::new(rng(&mut s) - 0.5, rng(&mut s), rng(&mut s) - 0.5) * k;
        let mut hits = 0;
        for _ in 0..4000 {
            let (org, to) = (v(0.4), v(0.08));
            let dir = (to - org).normalize();
            let hit = |b: &Bvh| {
                b.trace(org, dir, f32::INFINITY, false, |_| true)
                    .map(|h| (h.t, h.tri))
            };
            assert_eq!(hit(&one), hit(&two));
            hits += hit(&one).is_some() as u32;
        }
        assert!(hits > 2000, "{hits}");
    }
}

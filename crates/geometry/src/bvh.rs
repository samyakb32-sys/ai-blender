//! Bounding volume hierarchy over world-space triangles, for light rays on the CPU.
//!
//! Binned surface-area heuristic, built as a binary tree on several threads and then
//! flattened to eight children per node, so that a ray tests eight boxes or four triangles at
//! once. Rays are single precision, like the vertices the GPU draws.

use std::collections::BinaryHeap;
use std::sync::Arc;

use glam::{Affine3A, Vec3, Vec4};

/// A triangle as Möller-Trumbore wants it: one corner and two edges.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tri {
    pub v0: Vec3,
    pub e1: Vec3,
    pub e2: Vec3,
}

impl Tri {
    pub fn new(a: Vec3, b: Vec3, c: Vec3) -> Tri {
        Tri {
            v0: a,
            e1: b - a,
            e2: c - a,
        }
    }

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

/// Children of a node.
const WIDE: usize = 8;

/// Eight boxes, one coordinate per row. Unused ones are inside out: no ray meets them.
#[repr(align(64))]
struct Wide {
    /// Least and greatest.
    sides: [[[f32; WIDE]; 3]; 2],
    /// Index of a node, or of a leaf with [`IS_LEAF`] set.
    child: [u32; WIDE],
}

const IS_LEAF: u32 = 1 << 31;

impl Default for Wide {
    fn default() -> Wide {
        Wide {
            sides: [[[f32::INFINITY; WIDE]; 3], [[f32::NEG_INFINITY; WIDE]; 3]],
            child: [IS_LEAF; WIDE],
        }
    }
}

/// Up to four triangles, one coordinate per vector, and the index each had in the input.
/// Unused ones have no area: no ray meets them.
struct Leaf {
    v0: [Vec4; 3],
    e1: [Vec4; 3],
    e2: [Vec4; 3],
    /// [`UNUSED`] where there is none.
    id: [u32; 4],
}

const UNUSED: u32 = u32::MAX;

pub struct Bvh {
    nodes: Vec<Wide>,
    leaves: Vec<Leaf>,
    /// Surface of all boxes when it was built.
    built: f32,
}

impl Leaf {
    fn new(t: [Tri; LEAF], id: [u32; LEAF]) -> Leaf {
        Leaf {
            v0: turned(t.map(|t| t.v0)),
            e1: turned(t.map(|t| t.e1)),
            e2: turned(t.map(|t| t.e2)),
            id,
        }
    }
}

/// Four vectors, one coordinate each per result.
fn turned(v: [Vec3; 4]) -> [Vec4; 3] {
    [0, 1, 2].map(|k| Vec4::from_array(v.map(|v| v[k])))
}

fn rows(v: [Vec3; WIDE]) -> [[f32; WIDE]; 3] {
    [0, 1, 2].map(|k| v.map(|v| v[k]))
}

#[inline(always)]
fn cross(a: [Vec4; 3], b: [Vec4; 3]) -> [Vec4; 3] {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

#[inline(always)]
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
fn split(items: &mut [Item], leaf: usize) -> Option<usize> {
    if items.len() <= leaf {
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
/// for later and listed in `tasks` as (node, start, length). Leaves hold up to `leaf` of them.
fn build(
    nodes: &mut Vec<Node>,
    at: usize,
    items: &mut [Item],
    offset: usize,
    (defer, leaf): (usize, usize),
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
        if let Some(mid) = split(part, leaf) {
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

/// The binary tree with eight children per node, and the surface of all its boxes; `leaf` puts
/// what a leaf holds away and tells where.
fn widen(binary: &[Node], mut leaf: impl FnMut(&Node) -> u32) -> (Vec<Wide>, f32) {
    let mut nodes = Vec::with_capacity(binary.len() / 8 + 1);
    let mut sum = 0.0;
    // A place in `nodes` and the binary node it stands for.
    let mut stack = vec![(0, 0u32)];
    nodes.push(Wide::default());
    while let Some((at, root)) = stack.pop() {
        let mut kids = vec![root];
        // Open the biggest until there are enough.
        while kids.len() < WIDE {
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
        let (mut min, mut max) = ([Vec3::INFINITY; WIDE], [Vec3::NEG_INFINITY; WIDE]);
        for (i, &k) in kids.iter().enumerate() {
            let n = &binary[k as usize];
            (min[i], max[i]) = (n.min, n.max);
            sum += area(n.min, n.max);
            nodes[at].child[i] = if n.count == 0 {
                let to = nodes.len();
                nodes.push(Wide::default());
                stack.push((to, k));
                to as u32
            } else {
                IS_LEAF | leaf(n)
            };
        }
        nodes[at].sides = [rows(min), rows(max)];
    }
    (nodes, sum)
}

/// A ray as boxes want it.
struct Way {
    from: [f32; 3],
    inv: [f32; 3],
    /// Per axis: 1 when it runs backwards, so that it meets the far side of a box first.
    back: [usize; 3],
}

impl Way {
    #[inline(always)]
    fn new(org: Vec3, dir: Vec3) -> Way {
        // No component is zero: that would make 0 * infinity of a ray along a box's side.
        let safe = |d: f32| {
            if d.abs() < 1e-30 {
                1e-30f32.copysign(d)
            } else {
                d
            }
        };
        Way {
            from: org.to_array(),
            inv: [0, 1, 2].map(|k| 1.0 / safe(dir[k])),
            back: [0, 1, 2].map(|k| usize::from(safe(dir[k]).is_sign_negative())),
        }
    }
}

/// Room for what is still to be looked at: a node or leaf, and where the ray meets its box.
type Stack = [(u32, f32); 192];

/// Which of eight boxes the ray meets before `limit`, one bit each, and where.
type Met = (u32, [f32; WIDE]);

impl Wide {
    /// Puts the children the ray meets on the stack, the nearest on top unless `any` will do.
    #[inline(always)]
    fn open(&self, (mut lanes, near): Met, any: bool, stack: &mut Stack, top: &mut usize) {
        let first = *top;
        while lanes != 0 {
            let i = lanes.trailing_zeros() as usize;
            lanes &= lanes - 1;
            if *top == stack.len() {
                break;
            }
            let mut j = *top;
            while !any && j > first && stack[j - 1].1 < near[i & (WIDE - 1)] {
                stack[j] = stack[j - 1];
                j -= 1;
            }
            stack[j] = (self.child[i & (WIDE - 1)], near[i & (WIDE - 1)]);
            *top += 1;
        }
    }

    /// On any processor.
    #[inline(always)]
    fn met(&self, way: &Way, limit: f32) -> Met {
        let mut near = [0.0f32; WIDE];
        let mut far = [limit; WIDE];
        for k in 0..3 {
            let (a, b) = (
                &self.sides[way.back[k] & 1][k],
                &self.sides[(way.back[k] ^ 1) & 1][k],
            );
            for i in 0..WIDE {
                let t = (a[i] - way.from[k]) * way.inv[k];
                near[i] = if near[i] > t { near[i] } else { t };
                let t = (b[i] - way.from[k]) * way.inv[k] * 1.000_001;
                far[i] = if far[i] < t { far[i] } else { t };
            }
        }
        let bit = |i: usize| u32::from(near[i] <= far[i]) << i;
        ((0..WIDE).map(bit).sum(), near)
    }

    /// The same where there is AVX2.
    #[cfg(target_arch = "x86_64")]
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn met_at_once(&self, way: &Way, limit: f32) -> Met {
        use std::arch::x86_64::*;
        let row = |v: &[f32; WIDE]| {
            let [a, b, c, d, e, f, g, h] = *v;
            _mm256_setr_ps(a, b, c, d, e, f, g, h)
        };
        let side = |k: usize, far: usize| {
            let from = _mm256_set1_ps(way.from[k]);
            let to = row(&self.sides[(way.back[k] ^ far) & 1][k]);
            _mm256_mul_ps(_mm256_sub_ps(to, from), _mm256_set1_ps(way.inv[k]))
        };
        let near = _mm256_max_ps(
            _mm256_max_ps(side(0, 0), side(1, 0)),
            _mm256_max_ps(side(2, 0), _mm256_setzero_ps()),
        );
        let far = _mm256_min_ps(_mm256_min_ps(side(0, 1), side(1, 1)), side(2, 1));
        let far = _mm256_mul_ps(far, _mm256_set1_ps(1.000_001));
        let far = _mm256_min_ps(far, _mm256_set1_ps(limit));
        let met = _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_LE_OQ>(near, far));
        let (a, b) = (
            _mm256_castps256_ps128(near),
            _mm256_extractf128_ps::<1>(near),
        );
        let [a, b] = [a, b].map(|v| Vec4::from(v).to_array());
        let near = [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
        (met as u32, near)
    }
}

/// Whether eight numbers can be worked on at once.
#[cfg(target_arch = "x86_64")]
fn at_once() -> bool {
    is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
}

/// One mesh in one place: the tree of the mesh, how to get into its space, and the number of
/// its first triangle among all.
pub struct Copy {
    pub tree: Arc<Bvh>,
    pub into: Affine3A,
    pub first: u32,
    /// Which thing it is, for [`Grove::trace_but`].
    pub what: u32,
    /// Its box in the world.
    pub min: Vec3,
    pub max: Vec3,
}

/// Trees of meshes that stand in many places, each kept once, and a tree of all other triangles,
/// under one tree of the boxes of the first and of branches of the second.
pub struct Grove {
    pub loose: Arc<Bvh>,
    /// Nodes and leaves of `loose` that come after the copies in the numbers at the ends of `top`.
    branches: Vec<u32>,
    copies: Vec<Copy>,
    /// Empty when there are no copies.
    top: Vec<Wide>,
}

impl Grove {
    pub fn new(loose: Arc<Bvh>, copies: Vec<Copy>) -> Grove {
        let mut items: Vec<Item> = copies
            .iter()
            .enumerate()
            .map(|(i, c)| {
                // Rays go astray a little on their way into the mesh's own space.
                let more = (c.min.abs().max(c.max.abs())) * 1e-6;
                Item {
                    min: c.min - more,
                    max: c.max + more,
                    id: i as u32,
                }
            })
            .collect();
        let mut top = Vec::new();
        let mut branches = Vec::new();
        if !items.is_empty() {
            for (child, (min, max)) in loose.branches((copies.len() * 2).clamp(64, 4096)) {
                let id = (copies.len() + branches.len()) as u32;
                items.push(Item { min, max, id });
                branches.push(child);
            }
            let mut nodes = vec![Node {
                min: Vec3::ZERO,
                max: Vec3::ZERO,
                first: 0,
                count: 0,
            }];
            build(&mut nodes, 0, &mut items, 0, (0, 1), &mut Vec::new());
            top = widen(&nodes, |n| items[n.first as usize].id).0;
        }
        Grove {
            loose,
            branches,
            copies,
            top,
        }
    }

    /// See [`Bvh::trace`].
    pub fn trace(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        accept: impl Fn(&Hit) -> bool,
    ) -> Option<Hit> {
        self.trace_but(org, dir, max, any, accept, &[])
    }

    /// The same where `plain` says of some [`Copy::what`] that all hits are fine, which need
    /// not be asked about one by one.
    pub fn trace_but(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        accept: impl Fn(&Hit) -> bool,
        plain: &[bool],
    ) -> Option<Hit> {
        #[cfg(target_arch = "x86_64")]
        if at_once() {
            // SAFETY: it needs what was just looked for.
            #[allow(unsafe_code)]
            return unsafe { self.trace_at_once(org, dir, max, any, (accept, plain)) };
        }
        self.trace_with(org, dir, max, any, (accept, plain), Wide::met)
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn trace_at_once(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        accept: (impl Fn(&Hit) -> bool, &[bool]),
    ) -> Option<Hit> {
        self.trace_with(org, dir, max, any, accept, |n, w, l| n.met_at_once(w, l))
    }

    #[inline(always)]
    fn trace_with(
        &self,
        org: Vec3,
        dir: Vec3,
        max: f32,
        any: bool,
        (accept, plain): (impl Fn(&Hit) -> bool, &[bool]),
        boxes: impl Fn(&Wide, &Way, f32) -> Met,
    ) -> Option<Hit> {
        let mut stack: Stack = [(0, 0.0); 192];
        let way = Way::new(org, dir);
        if self.top.is_empty() {
            return self
                .loose
                .trace_with(&mut stack, 0, 0, (&way, dir), max, any, accept, boxes);
        }
        let mut best: Option<Hit> = None;
        let mut limit = max;
        // `stack` starts with the root.
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let (at, near) = stack[top];
            if near > limit {
                continue;
            }
            if at & IS_LEAF == 0 {
                let n = &self.top[at as usize];
                n.open(boxes(n, &way, limit), any, &mut stack, &mut top);
                continue;
            }
            let at = (at & !IS_LEAF) as usize;
            // The rest of the list is free for the tree in there.
            let Some(c) = self.copies.get(at) else {
                let from = self.branches[at - self.copies.len()];
                let own = (&way, dir);
                let met = (self.loose)
                    .trace_with(&mut stack, top, from, own, limit, any, &accept, &boxes);
                if let Some(h) = met {
                    if any {
                        return met;
                    }
                    if h.t < limit || best.is_none_or(|b| h.tri < b.tri) {
                        limit = h.t;
                        best = met;
                    }
                }
                continue;
            };
            let (o, d) = (c.into.transform_point3(org), c.into.transform_vector3(dir));
            let own = |h: &Hit| Hit {
                tri: h.tri + c.first,
                ..*h
            };
            let all = plain.get(c.what as usize) == Some(&true);
            let own_hits = |h: &Hit| all || accept(&own(h));
            let met = c.tree.trace_with(
                &mut stack,
                top,
                0,
                (&Way::new(o, d), d),
                limit,
                any,
                own_hits,
                &boxes,
            );
            let Some(h) = met else {
                continue;
            };
            let h = own(&h);
            if any {
                return Some(h);
            }
            if h.t < limit || best.is_none_or(|b| h.tri < b.tri) {
                limit = h.t;
                best = Some(h);
            }
        }
        best
    }
}

impl Bvh {
    pub fn new(input: &[Tri]) -> Bvh {
        Bvh::of(input, 0..input.len() as u32)
    }

    /// Of some of the triangles only.
    pub fn of(input: &[Tri], which: impl Iterator<Item = u32>) -> Bvh {
        let mut items: Vec<Item> = which
            .map(|id| {
                let (min, max) = input[id as usize].bounds();
                Item { min, max, id }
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
                built: 0.0,
            };
        }
        // The top of the tree here, then its subtrees in parallel, then join them.
        let mut tasks = Vec::new();
        build(&mut nodes, 0, &mut items, 0, (TASK, LEAF), &mut tasks);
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
            build(out, 0, part, *start, (0, LEAF), &mut Vec::new());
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
            nodes: Vec::new(),
            leaves: Vec::with_capacity(binary.len() / 2 + 1),
            built: 0.0,
        };
        (out.nodes, out.built) = widen(binary, |n| {
            let (mut t, mut id) = ([Tri::default(); LEAF], [UNUSED; LEAF]);
            let of = &items[n.first as usize..(n.first + n.count) as usize];
            for (j, item) in of.iter().enumerate() {
                (t[j], id[j]) = (input[item.id as usize], item.id);
            }
            out.leaves.push(Leaf::new(t, id));
            (out.leaves.len() - 1) as u32
        });
        out
    }

    /// The same tree with its triangles where they are now: far quicker than a new one when
    /// few have moved. `None` when its boxes have grown so much that a new one is better.
    /// Rays meet the same triangles either way.
    pub fn moved(mut self, input: &[Tri]) -> Option<Bvh> {
        const GROWN: f32 = 1.1;
        let mut parts: Vec<&mut [Leaf]> = self.leaves.chunks_mut(4096).collect();
        crate::par::for_each(&mut parts, |part| {
            for l in part.iter_mut() {
                let of = |id: u32| input.get(id as usize).copied().unwrap_or_default();
                *l = Leaf::new(l.id.map(of), l.id);
            }
        });
        let nowhere = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        let mut boxes = vec![nowhere; self.nodes.len()];
        let mut sum = 0.0;
        // Every node comes after the one above it.
        for at in (0..self.nodes.len()).rev() {
            let n = &mut self.nodes[at];
            let (mut min, mut max) = ([Vec3::INFINITY; WIDE], [Vec3::NEG_INFINITY; WIDE]);
            for i in 0..WIDE {
                // Those of no use have no box.
                if n.sides[0][0][i] > n.sides[1][0][i] {
                    continue;
                }
                let c = n.child[i];
                let (lo, hi) = if c & IS_LEAF == 0 {
                    boxes[c as usize]
                } else {
                    let ids = self.leaves[(c & !IS_LEAF) as usize].id;
                    let of = ids.iter().filter(|id| **id != UNUSED);
                    of.fold(nowhere, |(lo, hi), id| {
                        let (a, b) = input[*id as usize].bounds();
                        (lo.min(a), hi.max(b))
                    })
                };
                (min[i], max[i]) = (lo, hi);
                sum += area(lo, hi);
                boxes[at] = (boxes[at].0.min(lo), boxes[at].1.max(hi));
            }
            n.sides = [rows(min), rows(max)];
        }
        (sum <= self.built * GROWN).then_some(self)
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
        let mut stack = [(0, 0.0); 192];
        let way = (&Way::new(org, dir), dir);
        self.trace_with(&mut stack, 0, 0, way, max, any, accept, Wide::met)
    }

    /// Some `many` nodes and leaves that hold all there is between them, the large ones opened
    /// first, and their boxes.
    fn branches(&self, many: usize) -> Vec<(u32, (Vec3, Vec3))> {
        let mut done = Vec::new();
        if self.nodes.is_empty() {
            return done;
        }
        // The size as a number that sorts the same, and which of `boxes` it is.
        let mut open = BinaryHeap::from([(u32::MAX, 0)]);
        let nowhere = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        let mut boxes = vec![(0, nowhere)];
        while done.len() + open.len() < many {
            let Some((_, k)) = open.pop() else {
                break;
            };
            let n = &self.nodes[boxes[k].0 as usize];
            for (i, &child) in n.child.iter().enumerate() {
                let [min, max] = [0, 1].map(|s| Vec3::from_array(n.sides[s].map(|row| row[i])));
                // Those of no use have no box.
                if min.x > max.x {
                    continue;
                }
                if child & IS_LEAF != 0 {
                    done.push((child, (min, max)));
                } else {
                    open.push((area(min, max).to_bits(), boxes.len()));
                    boxes.push((child, (min, max)));
                }
            }
        }
        done.extend(open.into_iter().map(|(_, k)| boxes[k]));
        done
    }

    /// The same with a list that is there already, of which the first `kept` stay, and from a
    /// node or leaf on.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn trace_with(
        &self,
        stack: &mut Stack,
        kept: usize,
        from: u32,
        (way, dir): (&Way, Vec3),
        max: f32,
        any: bool,
        accept: impl Fn(&Hit) -> bool,
        boxes: impl Fn(&Wide, &Way, f32) -> Met,
    ) -> Option<Hit> {
        if self.nodes.is_empty() || kept == stack.len() {
            return None;
        }
        let org = way.from.map(Vec4::splat);
        let along = [0, 1, 2].map(|k| Vec4::splat(dir[k]));
        let (zero, one) = (Vec4::ZERO, Vec4::ONE);
        let mut best: Option<Hit> = None;
        let mut limit = max;
        stack[kept] = (from, 0.0);
        let mut top = kept + 1;
        while top > kept {
            top -= 1;
            let (at, near) = stack[top];
            if near > limit {
                continue;
            }
            if at & IS_LEAF != 0 {
                let l = &self.leaves[(at & !IS_LEAF) as usize];
                let p = cross(along, l.e2);
                let f = dot(l.e1, p).recip();
                let s = [0, 1, 2].map(|k| org[k] - l.v0[k]);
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
            n.open(boxes(n, way, limit), any, stack, &mut top);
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
    fn eight_boxes_at_once_give_what_one_by_one_gives() {
        let mut s = 11;
        let mut v = |k: f32| Vec3::new(rng(&mut s), rng(&mut s), rng(&mut s)) * k - k * 0.5;
        let tris: Vec<Tri> = (0..5000)
            .map(|_| Tri {
                v0: v(10.0),
                e1: v(0.8),
                e2: v(0.8),
            })
            .collect();
        let tree = Bvh::new(&tris);
        let mut met = 0;
        for i in 0..2000 {
            // Some along an axis, and some that start inside boxes.
            let mut dir = v(2.0);
            if i % 5 == 0 {
                dir = Vec3::ZERO.with_y(dir.y);
            }
            let way = Way::new(v(if i % 2 == 0 { 14.0 } else { 6.0 }), dir.normalize());
            for n in &tree.nodes {
                let limit = if i % 3 == 0 { 2.0 } else { 100.0 };
                let plain = n.met(&way, limit);
                met += plain.0.count_ones();
                #[cfg(target_arch = "x86_64")]
                if at_once() {
                    // SAFETY: it needs what was just looked for.
                    #[allow(unsafe_code)]
                    let quick = unsafe { n.met_at_once(&way, limit) };
                    assert_eq!(plain.0, quick.0);
                    for k in (0..WIDE).filter(|k| plain.0 >> k & 1 == 1) {
                        assert_eq!(plain.1[k], quick.1[k]);
                    }
                }
            }
        }
        assert!(met > 1000, "{met}");
    }

    #[test]
    fn moved_triangles_are_found_where_they_are() {
        let mut seed = 5;
        let mut p = |k: f32| Vec3::new(rng(&mut seed), rng(&mut seed), rng(&mut seed)) * k;
        let mut tris: Vec<Tri> = (0..3000)
            .map(|_| Tri {
                v0: p(10.0),
                e1: p(0.6),
                e2: p(0.6),
            })
            .collect();
        let old = Bvh::new(&tris);
        for t in &mut tris[100..130] {
            t.v0 += p(0.8);
        }
        let moved = old.moved(&tris).expect("little has moved");
        let new = Bvh::new(&tris);
        let mut met = 0;
        for _ in 0..3000 {
            let (org, dir) = (p(10.0), (p(2.0) - Vec3::ONE).normalize());
            let of = |b: &Bvh| {
                let h = b.trace(org, dir, f32::INFINITY, false, |_| true);
                h.map(|h| (h.tri, h.t.to_bits()))
            };
            assert_eq!(of(&moved), of(&new));
            met += usize::from((100..130).contains(&of(&new).map_or(0, |h| h.0)));
        }
        assert!(met > 10, "{met}");
        // All over the place: a new tree is better.
        for t in &mut tris {
            t.v0 = p(10.0);
        }
        assert!(moved.moved(&tris).is_none());
    }

    #[test]
    fn copies_of_a_mesh_are_met_like_triangles_of_their_own() {
        let mut seed = 9;
        let mut p = |k: f32| Vec3::new(rng(&mut seed), rng(&mut seed), rng(&mut seed)) * k;
        let mut tri = |k: f32| Tri {
            v0: p(k),
            e1: p(0.4),
            e2: p(0.4),
        };
        let mesh: Vec<Tri> = (0..200).map(|_| tri(1.0)).collect();
        let mut all: Vec<Tri> = (0..300).map(|_| tri(12.0)).collect();
        let loose = Arc::new(Bvh::new(&all));
        let tree = Arc::new(Bvh::new(&mesh));
        let mut copies = Vec::new();
        for i in 0..40 {
            let turn = glam::Quat::from_rotation_y(i as f32) * glam::Quat::from_rotation_x(0.3);
            // One in three as in a mirror.
            let scale = Vec3::new(if i % 3 == 0 { -1.5 } else { 1.0 }, 1.2, 0.7);
            let place = Affine3A::from_scale_rotation_translation(scale, turn, p(12.0));
            let first = all.len() as u32;
            all.extend(mesh.iter().map(|t| Tri {
                v0: place.transform_point3(t.v0),
                e1: place.transform_vector3(t.e1),
                e2: place.transform_vector3(t.e2),
            }));
            let boxes = all[first as usize..].iter().map(Tri::bounds);
            let (min, max) = boxes.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |a, b| {
                (a.0.min(b.0), a.1.max(b.1))
            });
            copies.push(Copy {
                tree: tree.clone(),
                into: place.inverse(),
                first,
                what: 0,
                min,
                max,
            });
        }
        let grove = Grove::new(loose, copies);
        let flat = Bvh::new(&all);
        let (mut met, mut off) = (0, 0);
        for _ in 0..4000 {
            let (org, dir) = (p(12.0), (p(2.0) - Vec3::ONE).normalize());
            let even = |h: &Hit| !h.tri.is_multiple_of(5);
            let a = grove.trace(org, dir, 9.0, false, even);
            let b = flat.trace(org, dir, 9.0, false, even);
            met += usize::from(b.is_some_and(|b| b.tri >= 300));
            // Rays along an edge may fall to either side of it.
            let same = match (a, b) {
                (Some(a), Some(b)) => a.tri == b.tri && (a.t - b.t).abs() < 1e-4,
                (a, b) => a.is_none() && b.is_none(),
            };
            off += usize::from(!same);
            let any = grove.trace(org, dir, 9.0, true, even);
            assert_eq!(any.is_some(), a.is_some());
        }
        assert!(met > 300 && off < 4, "{met} {off}");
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

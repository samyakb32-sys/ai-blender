//! The pressure that keeps air from being squeezed: conjugate gradients, with a multigrid
//! cycle to spread what is found out over the whole grid at once.
//!
//! The coarser grids sum up the equations of 2 x 2 x 2 cells, so walls stay where they are.
//! Every sum runs in a fixed order whatever the number of threads.

use crate::liquid::pieces;

/// Share of a Jacobi step taken.
const EASE: f32 = 0.8;
/// Cells below which one thread is faster.
const SMALL: usize = 6_000;

struct Level {
    n: [usize; 3],
    /// Row of each cell: its own factor (0: no cell), and how it hangs on the next cell along
    /// x, y and z.
    own: Vec<f32>,
    next: [Vec<f32>; 3],
    x: Vec<f32>,
    b: Vec<f32>,
    r: Vec<f32>,
}

fn each<T: Send>(list: &mut [T], slab: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if list.len() < SMALL {
        f(0, list);
    } else {
        pieces(list, slab, f);
    }
}

impl Level {
    fn new(n: [usize; 3], own: Vec<f32>, next: [Vec<f32>; 3]) -> Self {
        let zero = || vec![0.0f32; own.len()];
        let (x, b, r) = (zero(), zero(), zero());
        Level {
            n,
            own,
            next,
            x,
            b,
            r,
        }
    }

    fn slab(&self) -> usize {
        self.n[0] * self.n[1]
    }

    /// `f(cell, what its neighbours give)` for every cell.
    fn rows(&self, x: &[f32], out: &mut [f32], f: impl Fn(usize, f32) -> f32 + Sync) {
        let slab = self.slab();
        let step = [1, self.n[0], slab];
        let [a, b, c] = &self.next;
        each(out, slab, |start, piece| {
            for (k, o) in piece.iter_mut().enumerate() {
                let i = start + k;
                if self.own[i] <= 0.0 {
                    *o = 0.0;
                    continue;
                }
                let mut s = 0.0;
                for (next, step) in [(a, step[0]), (b, step[1]), (c, step[2])] {
                    if next[i] != 0.0 {
                        s += next[i] * x[i + step];
                    }
                    if i >= step && next[i - step] != 0.0 {
                        s += next[i - step] * x[i - step];
                    }
                }
                *o = f(i, s);
            }
        });
    }

    /// The grid with cells twice as wide.
    fn coarser(&self) -> Level {
        let n = self.n;
        let m = n.map(|n| n.div_ceil(2));
        let count = m[0] * m[1] * m[2];
        let up = |i: usize| {
            let c = [i % n[0] / 2, i / n[0] % n[1] / 2, i / self.slab() / 2];
            c[0] + m[0] * (c[1] + m[1] * c[2])
        };
        let mut own = vec![0.0f32; count];
        let mut next = [0, 1, 2].map(|_| vec![0.0f32; count]);
        let step = [1, n[0], self.slab()];
        for (i, v) in self.own.iter().enumerate().filter(|(_, v)| **v > 0.0) {
            let to = up(i);
            // Half, as the middles are twice as far apart.
            own[to] += 0.5 * v;
            for a in 0..3 {
                let w = self.next[a][i];
                if w != 0.0 {
                    let other = up(i + step[a]);
                    if other == to {
                        own[to] -= w;
                    } else {
                        next[a][to] += 0.5 * w;
                    }
                }
            }
        }
        // A cell that hangs on nothing.
        own.iter_mut()
            .for_each(|v| *v = if *v < 1e-3 { 0.0 } else { *v });
        Level::new(m, own, next)
    }

    /// Jacobi steps from `x` towards the solution.
    fn smooth(&mut self, times: usize) {
        for _ in 0..times {
            let mut out = std::mem::take(&mut self.r);
            let (x, b) = (&self.x, &self.b);
            self.rows(x, &mut out, |i, s| {
                (1.0 - EASE) * x[i] + EASE * (b[i] + s) / self.own[i]
            });
            self.r = std::mem::replace(&mut self.x, out);
        }
    }
}

/// Sum of the products, the same on any number of threads.
pub fn dot(a: &[f32], b: &[f32], slab: usize) -> f64 {
    let mut sums = vec![0.0f64; a.len().div_ceil(slab)];
    let sum = |start: usize, piece: &mut [f64]| {
        for (k, s) in piece.iter_mut().enumerate() {
            let r = (start + k) * slab..((start + k + 1) * slab).min(a.len());
            // Eight sums side by side.
            let mut part = [0.0f32; 8];
            for (a, b) in a[r.clone()].chunks(8).zip(b[r].chunks(8)) {
                for ((p, a), b) in part.iter_mut().zip(a).zip(b) {
                    *p += a * b;
                }
            }
            *s = part.iter().map(|p| f64::from(*p)).sum();
        }
    };
    if a.len() < SMALL * 8 {
        sum(0, &mut sums);
    } else {
        pieces(&mut sums, 1, sum);
    }
    sums.iter().sum()
}

pub struct Pressure {
    levels: Vec<Level>,
    way: Vec<f32>,
    other: Vec<f32>,
}

impl Pressure {
    /// `own`: the open faces of each cell. `next`: 1 where the next cell along x, y or z is
    /// open too.
    pub fn new(n: [usize; 3], own: Vec<f32>, next: [Vec<f32>; 3]) -> Self {
        let count = own.len();
        let mut levels = vec![Level::new(n, own, next)];
        while let Some(l) = levels.last().filter(|l| l.own.len() > 100) {
            let next = l.coarser();
            levels.push(next);
        }
        Pressure {
            levels,
            way: vec![0.0; count],
            other: vec![0.0; count],
        }
    }

    /// About the solution for `b` of level `k`, into its `x`.
    fn cycle(&mut self, k: usize) {
        let (fine, coarse) = self.levels[k..].split_at_mut(1);
        let l = &mut fine[0];
        l.x.fill(0.0);
        if coarse.is_empty() {
            l.smooth(30);
            return;
        }
        l.smooth(2);
        let mut r = std::mem::take(&mut l.r);
        let (x, b) = (&l.x, &l.b);
        l.rows(x, &mut r, |i, s| b[i] + s - l.own[i] * x[i]);
        l.r = r;
        let (n, slab) = (l.n, l.slab());
        let c = &mut coarse[0];
        let (m, mut below) = (c.n, std::mem::take(&mut c.b));
        // Two layers of the fine grid make one of the coarse.
        each(&mut below, c.slab(), |start, piece| {
            piece.fill(0.0);
            let z = start / (m[0] * m[1]);
            let layers = piece.len() / (m[0] * m[1]);
            for i in z * 2 * slab..((z + layers) * 2 * slab).min(l.r.len()) {
                let to = [i % n[0] / 2, i / n[0] % n[1] / 2, i / slab / 2];
                piece[to[0] + m[0] * (to[1] + m[1] * (to[2] - z))] += l.r[i];
            }
        });
        c.b = below;
        self.cycle(k + 1);
        let (fine, coarse) = self.levels[k..].split_at_mut(1);
        let (l, c) = (&mut fine[0], &coarse[0]);
        let own = &l.own;
        each(&mut l.x, slab, |start, piece| {
            for (k, x) in piece.iter_mut().enumerate() {
                let i = start + k;
                if own[i] > 0.0 {
                    let to = [i % n[0] / 2, i / n[0] % n[1] / 2, i / slab / 2];
                    *x += c.x[to[0] + m[0] * (to[1] + m[1] * to[2])];
                }
            }
        });
        l.smooth(2);
    }

    /// Improves `x` until the square of what is left of `rest` is below `share` of it.
    pub fn solve(&mut self, x: &mut [f32], rest: &[f32], share: f64, most: usize) -> usize {
        let slab = self.levels[0].slab();
        let goal = dot(rest, rest, slab) * share;
        if goal <= 0.0 {
            x.fill(0.0);
            return 0;
        }
        let mut left = vec![0.0f32; rest.len()];
        {
            let l = &self.levels[0];
            for (x, own) in x.iter_mut().zip(&l.own) {
                if *own <= 0.0 {
                    *x = 0.0;
                }
            }
            let x = &*x;
            l.rows(x, &mut left, |i, s| rest[i] + s - l.own[i] * x[i]);
        }
        let mut size = 0.0;
        for k in 0..most {
            if dot(&left, &left, slab) <= goal {
                return k;
            }
            self.levels[0].b.copy_from_slice(&left);
            self.cycle(0);
            let l = &self.levels[0];
            let next = dot(&left, &l.x, slab);
            let b = if k == 0 { 0.0 } else { (next / size) as f32 };
            size = next;
            each(&mut self.way, slab, |start, piece| {
                for (w, z) in piece.iter_mut().zip(&l.x[start..]) {
                    *w = z + b * *w;
                }
            });
            let way = &self.way;
            l.rows(way, &mut self.other, |i, s| l.own[i] * way[i] - s);
            let steep = dot(way, &self.other, slab);
            if steep <= 0.0 || !steep.is_finite() {
                return k;
            }
            let a = (size / steep) as f32;
            each(x, slab, |start, piece| {
                for (x, w) in piece.iter_mut().zip(&way[start..]) {
                    *x += a * w;
                }
            });
            let other = &self.other;
            each(&mut left, slab, |start, piece| {
                for (r, o) in piece.iter_mut().zip(&other[start..]) {
                    *r -= a * o;
                }
            });
        }
        most
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wall_and_an_open_top_take_few_rounds() {
        let n = [40, 60, 33];
        let count = n[0] * n[1] * n[2];
        let at = |i: usize| [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
        // Closed all around but at the top, with a shelf across most of it.
        let full = |c: [usize; 3]| c[1] == 30 && c[0] > 5;
        let step = [1, n[0], n[0] * n[1]];
        let mut own = vec![0.0f32; count];
        let mut next = [0, 1, 2].map(|_| vec![0.0f32; count]);
        for i in (0..count).filter(|i| !full(at(*i))) {
            let c = at(i);
            for a in 0..3 {
                if c[a] + 1 < n[a] && !full(at(i + step[a])) {
                    next[a][i] = 1.0;
                    own[i] += 1.0;
                }
                if c[a] > 0 && !full(at(i - step[a])) {
                    own[i] += 1.0;
                }
            }
            own[i] += f32::from(u8::from(c[1] == n[1] - 1));
        }
        let mut b = vec![0.0f32; count];
        for i in 0..count {
            if own[i] > 0.0 && (at(i)[1] == 3 || i % 97 == 0) {
                b[i] = 1.0 - (i % 7) as f32 * 0.4;
            }
        }
        let mut p = Pressure::new(n, own, next);
        let mut x = vec![0.0f32; count];
        let rounds = p.solve(&mut x, &b, 1e-8, 60);
        assert!(rounds < 30, "{rounds}");
        // It is the solution.
        let l = &p.levels[0];
        let mut left = vec![0.0f32; count];
        l.rows(&x, &mut left, |i, s| b[i] + s - l.own[i] * x[i]);
        let (left, all) = (dot(&left, &left, 2400), dot(&b, &b, 2400));
        assert!(left < all * 1e-7, "{left} {all}");
        // Starting from it there is nothing left to do.
        assert!(p.solve(&mut x, &b, 1e-6, 60) == 0);
    }
}

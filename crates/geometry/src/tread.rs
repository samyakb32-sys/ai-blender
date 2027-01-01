//! Ground that gives way under what goes over it: how far it is pressed, cell by cell, and
//! what is pushed up beside.

use crate::{Face, Mesh};
use std::collections::HashMap;

/// A cell of the ground, counted along x and z.
pub type Cell = (i32, i32);

const NONE: u32 = u32::MAX;

/// What the ground is made of.
#[derive(Debug, Clone, Copy)]
pub struct Soil {
    /// How deep it lies, metres.
    pub depth: f64,
    /// The share of what is pressed away that comes up beside.
    pub rim: f64,
    /// How far beside, metres.
    pub reach: f64,
    /// The steepest it stands, height by length.
    pub slope: f64,
}

/// The cells near where something goes. Metres above the ground as it lay.
pub struct Ground {
    pub cell: f64,
    from: Cell,
    size: (i32, i32),
    /// Where each cell of the rectangle stands in the lists.
    slots: Vec<u32>,
    pub cells: Vec<Cell>,
    pub off: Vec<f32>,
    /// Which cells of the lists were ever touched.
    pub changed: Vec<bool>,
    ring: Vec<(Cell, f32)>,
    soil: Soil,
    /// For the step at hand: what presses on a cell.
    under: Vec<f32>,
}

impl Ground {
    /// Cells as far round the touched ones as the ground moves. `None` if they are too many.
    pub fn new(touched: &[Cell], cell: f64, soil: Soil, most: usize) -> Option<Ground> {
        let r = (soil.reach / cell).ceil().clamp(1.0, 24.0) as i32;
        let wide = r + 4;
        let first = *touched.first()?;
        let (lo, hi) = touched.iter().fold((first, first), |(a, b), c| {
            ((a.0.min(c.0), a.1.min(c.1)), (b.0.max(c.0), b.1.max(c.1)))
        });
        let from = (lo.0 - wide, lo.1 - wide);
        let size = (hi.0 - lo.0 + 1 + 2 * wide, hi.1 - lo.1 + 1 + 2 * wide);
        if size.0 as usize * size.1 as usize > most {
            return None;
        }
        let (w, h) = (size.0 as usize, size.1 as usize);
        // Grown along one axis, then the other.
        let mut near = vec![false; w * h];
        for c in touched {
            let (x, z) = ((c.0 - from.0) as usize, (c.1 - from.1) as usize);
            near[z * w + x] = true;
        }
        let grow = |near: &[bool], step: usize, run: usize, lines: usize, next: usize| {
            let mut out = vec![false; near.len()];
            for l in 0..lines {
                let mut since = i32::MAX / 2;
                for k in 0..run {
                    let i = l * next + k * step;
                    since = if near[i] { 0 } else { since + 1 };
                    out[i] |= since <= wide;
                }
                since = i32::MAX / 2;
                for k in (0..run).rev() {
                    let i = l * next + k * step;
                    since = if near[i] { 0 } else { since + 1 };
                    out[i] |= since <= wide;
                }
            }
            out
        };
        let near = grow(&near, 1, w, h, w);
        let near = grow(&near, w, h, w, 1);
        let mut slots = vec![NONE; w * h];
        let mut cells = Vec::new();
        for (i, n) in near.iter().enumerate() {
            if *n {
                slots[i] = cells.len() as u32;
                cells.push((from.0 + (i % w) as i32, from.1 + (i / w) as i32));
            }
        }
        let mut ring = Vec::new();
        for z in -r..=r {
            for x in -r..=r {
                let d = f64::from(x * x + z * z).sqrt() * cell / soil.reach.max(cell);
                if d <= 1.0 && (x, z) != (0, 0) {
                    ring.push(((x, z), (-3.0 * d * d).exp() as f32));
                }
            }
        }
        let n = cells.len();
        Some(Ground {
            cell,
            from,
            size,
            slots,
            cells,
            off: vec![0.0; n],
            changed: vec![false; n],
            ring,
            soil,
            under: vec![f32::INFINITY; n],
        })
    }

    pub fn slot(&self, c: Cell) -> Option<usize> {
        let (x, z) = (c.0 - self.from.0, c.1 - self.from.1);
        if x < 0 || z < 0 || x >= self.size.0 || z >= self.size.1 {
            return None;
        }
        let s = self.slots[(z * self.size.0 + x) as usize];
        (s != NONE).then_some(s as usize)
    }

    /// Something stands this high above the ground as it lay, cell by cell (below 0: in it).
    pub fn press(&mut self, lows: &[(usize, f32)]) {
        let floor = -self.soil.depth as f32;
        for (i, low) in lows {
            self.under[*i] = self.under[*i].min(low.max(floor));
        }
        let mut moved = Vec::new();
        for (i, _) in lows {
            let gone = self.off[*i] - self.under[*i];
            if gone > 1e-5 {
                self.off[*i] = self.under[*i];
                self.changed[*i] = true;
                moved.push((*i, gone));
            }
        }
        let mut stirred: Vec<usize> = moved.iter().map(|m| m.0).collect();
        for (i, gone) in moved {
            if self.soil.rim <= 0.0 {
                break;
            }
            // Only where nothing stands.
            let c = self.cells[i];
            let free: Vec<(usize, f32)> = (self.ring.iter())
                .filter_map(|((x, z), w)| Some((self.slot((c.0 + x, c.1 + z))?, *w)))
                .filter(|(k, _)| self.under[*k] == f32::INFINITY)
                .collect();
            let all: f32 = free.iter().map(|f| f.1).sum();
            if all <= 0.0 {
                continue;
            }
            // Deep inside there is no way out: it is packed down instead.
            let whole: f32 = self.ring.iter().map(|r| r.1).sum();
            let by = gone * self.soil.rim as f32 * (all / whole * 2.0).min(1.0) / all;
            for (k, w) in free {
                self.off[k] += by * w;
                self.changed[k] = true;
                stirred.push(k);
            }
        }
        stirred.sort_unstable();
        stirred.dedup();
        self.settle(stirred);
        for (i, _) in lows {
            self.under[*i] = f32::INFINITY;
        }
    }

    /// What is too steep slides down.
    fn settle(&mut self, mut at: Vec<usize>) {
        let most = (self.soil.slope * self.cell) as f32;
        for _ in 0..8 {
            let mut next = Vec::new();
            for &i in &at {
                let c = self.cells[i];
                for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let Some(k) = self.slot((c.0 + x, c.1 + z)) else {
                        continue;
                    };
                    let (hi, lo) = if self.off[i] > self.off[k] {
                        (i, k)
                    } else {
                        (k, i)
                    };
                    let over = self.off[hi] - self.off[lo] - most;
                    if over <= 1e-4 || self.under[lo] < f32::INFINITY {
                        continue;
                    }
                    self.off[hi] -= over * 0.25;
                    self.off[lo] += over * 0.25;
                    self.changed[hi] = true;
                    self.changed[lo] = true;
                    next.extend([hi, lo]);
                }
            }
            if next.is_empty() {
                break;
            }
            next.sort_unstable();
            next.dedup();
            at = next;
        }
    }

    /// The four cells round a place and how much each counts.
    pub fn round(&self, x: f64, z: f64) -> [(usize, f32); 4] {
        let (x, z) = (x / self.cell - 0.5, z / self.cell - 0.5);
        let (i, k) = (x.floor(), z.floor());
        let (u, v) = ((x - i) as f32, (z - k) as f32);
        let c = (i as i32, k as i32);
        let at = |a, b, w| (self.slot((c.0 + a, c.1 + b)).unwrap_or(usize::MAX), w);
        [
            at(0, 0, (1.0 - u) * (1.0 - v)),
            at(1, 0, u * (1.0 - v)),
            at(0, 1, (1.0 - u) * v),
            at(1, 1, u * v),
        ]
    }

    /// How far the ground has moved there.
    pub fn at(&self, round: &[(usize, f32); 4]) -> f32 {
        let each = round.iter();
        each.map(|(i, w)| self.off.get(*i).map_or(0.0, |o| o * w))
            .sum()
    }
}

impl Ground {
    /// How far every cell has moved, its edges rounded a little.
    pub fn soft(&self) -> Vec<f32> {
        crate::par::map(self.cells.len(), |i| {
            let c = self.cells[i];
            let mut sum = 4.0 * self.off[i];
            for (x, z, w) in [
                (1, 0, 2.0),
                (-1, 0, 2.0),
                (0, 1, 2.0),
                (0, -1, 2.0),
                (1, 1, 1.0),
                (1, -1, 1.0),
                (-1, 1, 1.0),
                (-1, -1, 1.0),
            ] {
                sum += w * self.slot((c.0 + x, c.1 + z)).map_or(0.0, |k| self.off[k]);
            }
            sum / 16.0
        })
    }
}

/// Which cells were changed, for asking about triangles.
pub struct Near {
    from: Cell,
    size: (i32, i32),
    /// How many there are up to each column and row.
    sums: Vec<u32>,
    cell: f64,
}

impl Near {
    pub fn new(g: &Ground) -> Near {
        let (w, h) = (g.size.0 as usize, g.size.1 as usize);
        let mut sums = vec![0u32; (w + 1) * (h + 1)];
        for z in 0..h {
            let mut line = 0;
            for x in 0..w {
                let s = g.slots[z * w + x];
                line += u32::from(s != NONE && g.changed[s as usize]);
                sums[(z + 1) * (w + 1) + x + 1] = sums[z * (w + 1) + x + 1] + line;
            }
        }
        Near {
            from: g.from,
            size: g.size,
            sums,
            cell: g.cell,
        }
    }

    /// Whether one of them is in the rectangle round these points, or next to it.
    pub fn touches(&self, points: [[f64; 2]; 3]) -> bool {
        let [lo, hi] = [0, 1].map(|end| {
            [0, 1].map(|k| {
                let v = points.map(|p| p[k]);
                let (v, by) = if end == 0 {
                    (v[0].min(v[1]).min(v[2]), -1.0)
                } else {
                    (v[0].max(v[1]).max(v[2]), 2.0)
                };
                let (from, size) = if k == 0 {
                    (self.from.0, self.size.0)
                } else {
                    (self.from.1, self.size.1)
                };
                ((v / self.cell).floor() + by - f64::from(from)).clamp(0.0, f64::from(size))
                    as usize
            })
        });
        let at = |x: usize, z: usize| self.sums[z * (self.size.0 as usize + 1) + x];
        at(hi[0], hi[1]) + at(lo[0], lo[1]) > at(lo[0], hi[1]) + at(hi[0], lo[1])
    }
}

/// A thin layer where cells were touched, with a smooth edge. `when` is the step of the
/// first touch. Gives the mesh at height 0 and the step every point comes up.
pub fn layer(g: &Ground, when: &[u32]) -> (Mesh, Vec<u32>) {
    let on = |c: Cell| {
        g.slot(c)
            .map_or(0.0, |s| f32::from(u8::from(when[s] != NONE)))
    };
    // The corners are the middles of the cells.
    let full: Vec<f32> = crate::par::map(g.cells.len(), |i| {
        let c = g.cells[i];
        let mut sum = 0.0;
        for z in -1..=1 {
            for x in -1..=1 {
                sum += on((c.0 + x, c.1 + z))
                    * [2.0, 1.0][(x != 0) as usize]
                    * [2.0, 1.0][(z != 0) as usize];
            }
        }
        sum / 16.0 - 0.45
    });
    let first = |i: usize| {
        let c = g.cells[i];
        let near = (-1..=1).flat_map(|z| (-1..=1).map(move |x| (c.0 + x, c.1 + z)));
        let near = near.filter_map(|c| g.slot(c)).map(|s| when[s]);
        if when[i] != NONE {
            when[i]
        } else {
            near.min().unwrap_or(NONE)
        }
    };
    let mut mesh = Mesh {
        positions: Vec::new(),
        faces: Vec::new(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    let mut times = Vec::new();
    let mut ends: HashMap<(usize, usize), u32> = HashMap::new();
    let mut point = |mesh: &mut Mesh, a: usize, b: usize| {
        *ends.entry((a.min(b), a.max(b))).or_insert_with(|| {
            let t = if a == b {
                0.0
            } else {
                f64::from(full[a] / (full[a] - full[b]))
            };
            let mid = |c: Cell| [c.0, c.1].map(|v| (f64::from(v) + 0.5) * g.cell);
            let (p, q) = (mid(g.cells[a]), mid(g.cells[b]));
            let at = [0, 1].map(|k| p[k] + (q[k] - p[k]) * t);
            mesh.positions.push([at[0], 0.0, at[1]]);
            times.push(first(if full[a] > 0.0 { a } else { b }));
            mesh.positions.len() as u32 - 1
        })
    };
    for (i, c) in g.cells.iter().enumerate() {
        let others = [(0, 1), (1, 1), (1, 0)].map(|(x, z)| g.slot((c.0 + x, c.1 + z)));
        let [Some(a), Some(b), Some(d)] = others else {
            continue;
        };
        for t in [[i, a, b], [i, b, d]] {
            let mut ring = Vec::new();
            for k in 0..3 {
                let (p, q) = (t[k], t[(k + 1) % 3]);
                if full[p] > 0.0 {
                    ring.push(point(&mut mesh, p, p));
                }
                if (full[p] > 0.0) != (full[q] > 0.0) {
                    ring.push(point(&mut mesh, p, q));
                }
            }
            if ring.len() >= 3 {
                let uv = |i: &u32| {
                    let p = mesh.positions[*i as usize];
                    [p[0] as f32, p[2] as f32]
                };
                let uvs = ring.iter().map(uv).collect();
                mesh.faces.push(Face {
                    indices: ring,
                    uvs,
                    tag: None,
                });
            }
        }
    }
    (mesh, times)
}

/// The cells under triangles, each with the lowest of them there.
pub fn lows(triangles: impl Iterator<Item = [[f64; 3]; 3]>, cell: f64) -> Vec<(Cell, f32)> {
    let mut out: HashMap<Cell, f32> = HashMap::new();
    let mut put = |c: Cell, y: f64| {
        let low = out.entry(c).or_insert(f32::INFINITY);
        *low = low.min(y as f32);
    };
    for t in triangles {
        let of = |v: f64| (v / cell).floor() as i32;
        for p in t {
            put((of(p[0]), of(p[2])), p[1]);
        }
        let [a, b, c] = t;
        let whole = (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
        if whole.abs() < 1e-14 {
            continue;
        }
        let range = |k: usize| {
            let (lo, hi) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            (lo / cell - 0.5).ceil() as i32..=(hi / cell - 0.5).floor() as i32
        };
        for z in range(2) {
            for x in range(0) {
                let p = [x, z].map(|v| (f64::from(v) + 0.5) * cell);
                let side = |u: [f64; 3], v: [f64; 3]| {
                    ((v[0] - u[0]) * (p[1] - u[2]) - (v[2] - u[2]) * (p[0] - u[0])) / whole
                };
                let w = [side(b, c), side(c, a), side(a, b)];
                if w.iter().all(|w| *w >= 0.0) {
                    put((x, z), w[0] * a[1] + w[1] * b[1] + w[2] * c[1]);
                }
            }
        }
    }
    let mut out: Vec<(Cell, f32)> = out.into_iter().collect();
    out.sort_unstable_by_key(|o| o.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNOW: Soil = Soil {
        depth: 0.1,
        rim: 0.5,
        reach: 0.06,
        slope: 2.0,
    };

    #[test]
    fn a_block_leaves_a_hole_and_a_rim() {
        let q = |x: f64, z: f64| [x, -0.5, z];
        let tris = [
            [q(0.0, 0.0), q(0.2, 0.0), q(0.2, 0.2)],
            [q(0.0, 0.0), q(0.2, 0.2), q(0.0, 0.2)],
        ];
        let low = lows(tris.into_iter(), 0.02);
        let cells: Vec<Cell> = low.iter().map(|l| l.0).collect();
        assert!((100..=121).contains(&cells.len()), "{}", cells.len());
        let mut g = Ground::new(&cells, 0.02, SNOW, 1 << 20).unwrap();
        let low: Vec<(usize, f32)> = low.iter().map(|l| (g.slot(l.0).unwrap(), l.1)).collect();
        g.press(&low);
        // No deeper than it lies.
        assert!((g.at(&g.round(0.1, 0.1)) + 0.1).abs() < 1e-5);
        assert!(g.at(&g.round(-0.03, 0.1)) > 0.0, "a rim");
        assert_eq!(g.at(&g.round(5.0, 5.0)), 0.0);
        let near = Near::new(&g);
        assert!(near.touches([[-9.0, -9.0], [9.0, -9.0], [9.0, 9.0]]));
        assert!(!near.touches([[3.0, 3.0], [4.0, 3.0], [4.0, 4.0]]));

        let when: Vec<u32> = (0..g.cells.len())
            .map(|i| if g.off[i] <= -0.1 { 7 } else { NONE })
            .collect();
        let (m, t) = layer(&g, &when);
        assert!(t.iter().all(|t| *t == 7));
        let area: f64 = (0..m.faces.len()).map(|i| m.face_normal(i).y).sum();
        assert!(area > 0.0, "it faces up");
        let b = m.local_bounds();
        assert!((b.max.x - b.min.x - 0.2).abs() < 0.03, "{b:?}");
    }
}

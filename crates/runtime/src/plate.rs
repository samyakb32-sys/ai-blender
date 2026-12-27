//! The pixels of layers: cutting out, softening, outlining, placing and mixing.

use engine3d_geometry::par;
use engine3d_protocol::Blend;

/// Colour as it is stored in a picture (0..1), times how much of it is there, and that.
pub type Px = [f32; 4];

const NONE: Px = [0.0; 4];

/// A picture as files have it.
#[derive(Clone)]
pub struct Pic {
    pub w: usize,
    pub h: usize,
    /// RGBA, the colour not multiplied.
    pub rgba: Vec<u8>,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// `f` with the number of every item, side by side.
fn each<T: Send>(items: &mut [T], f: impl Fn(usize, &mut T) + Sync) {
    let some = (items.len() / 256).max(1);
    let mut parts: Vec<(usize, &mut [T])> = items.chunks_mut(some).enumerate().collect();
    par::for_each(&mut parts, |(c, part)| {
        for (k, v) in part.iter_mut().enumerate() {
            f(*c * some + k, v);
        }
    });
}

/// Rows worked on side by side.
fn rows(w: usize, h: usize, f: impl Fn(usize, &mut Vec<Px>) + Sync) -> Vec<Px> {
    let of = |y| {
        let mut row = Vec::with_capacity(w);
        f(y, &mut row);
        row
    };
    par::map(h, of).concat()
}

/// Pixels at most two away from pixel `i` that are `meant`, and how much each counts.
fn around(
    i: usize,
    w: usize,
    h: usize,
    meant: impl Fn(usize) -> bool,
) -> impl Iterator<Item = (usize, f32)> {
    let (x, y) = (i % w, i / w);
    let rows = y.saturating_sub(2)..(y + 3).min(h);
    let all = rows.flat_map(move |b| (x.saturating_sub(2)..(x + 3).min(w)).map(move |a| (a, b)));
    all.filter(move |(a, b)| (*a, *b) != (x, y) && meant(b * w + a))
        .map(move |(a, b)| {
            let far = (x.abs_diff(a).pow(2) + y.abs_diff(b).pow(2)) as f32;
            (b * w + a, 1.0 / (far * far))
        })
}

impl Pic {
    /// From RGB or RGBA pixels.
    pub fn new(w: usize, h: usize, pixels: Vec<u8>) -> Self {
        let rgba = if pixels.len() == w * h * 4 {
            pixels
        } else {
            let rgb = pixels.as_chunks::<3>().0.iter();
            rgb.flat_map(|c| [c[0], c[1], c[2], 255]).collect()
        };
        Self { w, h, rgba }
    }

    fn px(&self) -> &[[u8; 4]] {
        self.rgba.as_chunks::<4>().0
    }

    fn px_mut(&mut self) -> &mut [[u8; 4]] {
        self.rgba.as_chunks_mut::<4>().0
    }

    pub fn solid(&self) -> bool {
        self.px().iter().all(|p| p[3] == 255)
    }

    /// Without the shares `[left, top, right, bottom]` of it; one pixel stays at least.
    pub fn cropped(&self, by: [f64; 4]) -> Self {
        let cut = |n: usize, a: f64, b: f64| {
            let from = ((n as f64 * a).round() as usize).min(n - 1);
            let to = n.saturating_sub((n as f64 * b).round() as usize);
            from..to.max(from + 1)
        };
        let (xs, ys) = (cut(self.w, by[0], by[2]), cut(self.h, by[1], by[3]));
        if xs.len() == self.w && ys.len() == self.h {
            return self.clone();
        }
        let (w, h) = (xs.len(), ys.len());
        let row = |y: usize| &self.rgba[(y * self.w + xs.start) * 4..(y * self.w + xs.end) * 4];
        let rgba = ys.flat_map(|y| row(y).iter().copied()).collect();
        Self { w, h, rgba }
    }

    /// Halved until it is less than twice as large as it needs to be.
    pub fn fitting(mut self, w: f64, h: f64) -> Self {
        while self.w as f64 >= 2.0 * w && self.h as f64 >= 2.0 * h && self.w.min(self.h) > 1 {
            let (nw, nh) = (self.w / 2, self.h / 2);
            let from = self.px();
            let half = |y: usize| {
                let mut row = Vec::with_capacity(nw * 4);
                for x in 0..nw {
                    let at = |i: usize, j: usize| from[(y * 2 + j) * self.w + x * 2 + i];
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    let there: u32 = four.iter().map(|p| u32::from(p[3])).sum();
                    let sum = |k: usize| -> u32 {
                        let one = |p: &[u8; 4]| u32::from(p[k]) * u32::from(p[3]);
                        four.iter().map(one).sum()
                    };
                    for k in 0..3 {
                        row.push(((sum(k) + there / 2) / there.max(1)) as u8);
                    }
                    row.push(((there + 2) / 4) as u8);
                }
                row
            };
            let rgba = par::map(nh, half).concat();
            self = Self { w: nw, h: nh, rgba };
        }
        self
    }

    /// The usual colour at its rim.
    pub fn rim(&self) -> [f32; 3] {
        let (w, h) = (self.w, self.h);
        let ends = (0..w).flat_map(|x| [x, (h - 1) * w + x]);
        let sides = (0..h).flat_map(|y| [y * w, y * w + w - 1]);
        let all: Vec<[u8; 4]> = ends.chain(sides).map(|i| self.px()[i]).collect();
        let mut seen: Vec<_> = all.iter().filter(|p| p[3] > 200).collect();
        if seen.is_empty() {
            seen = all.iter().collect();
        }
        [0, 1, 2].map(|k| {
            let mut v: Vec<u8> = seen.iter().map(|p| p[k]).collect();
            v.sort_unstable();
            f32::from(v[v.len() / 2]) / 255.0
        })
    }

    /// Takes the colour `key` out. `strength`: how far from it counts; `spill`: how much of its
    /// light is taken off the rest.
    pub fn key_out(&mut self, key: [f32; 3], strength: f32, spill: f32) {
        let l = luma(key);
        let (ku, kv) = (key[2] - l, key[0] - l);
        let far = ku.hypot(kv);
        if far < 0.08 {
            self.plain_out(key, strength);
            return;
        }
        let (ku, kv) = (ku / far, kv / far);
        let gone = 1.0 - 0.9 * strength;
        let keep = gone * 0.25;
        each(self.px_mut(), |_, p| {
            let c = [0, 1, 2].map(|k| f32::from(p[k]) / 255.0);
            let y = luma(c);
            let (u, v) = (c[2] - y, c[0] - y);
            let (along, across) = (u * ku + v * kv, (u * kv - v * ku).abs());
            // In a shadow on the screen there is less of everything.
            let lit = (y / l.max(1e-3)).min(1.0);
            let like = (along - across) / far / lit.max(0.25);
            let a = 1.0 - smooth(keep, gone, like);
            // What is left without the share of the screen.
            let mut c = c;
            if a > 0.0 && a < 1.0 {
                for (v, k) in c.iter_mut().zip(key) {
                    *v = ((*v - (1.0 - a) * k * lit) / a).clamp(0.0, 1.0);
                }
            }
            let y = luma(c);
            let (u, v) = (c[2] - y, c[0] - y);
            let (along, across) = (u * ku + v * kv, (u * kv - v * ku).abs());
            let off = (along - 0.5 * across).max(0.0) * spill;
            if off > 0.0 {
                let (u, v) = (u - off * ku, v - off * kv);
                let (r, b) = (y + v, y + u);
                c = [r, (y - 0.299 * r - 0.114 * b) / 0.587, b];
            }
            for (to, v) in p.iter_mut().zip(c) {
                *to = (v * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            p[3] = (f32::from(p[3]) * a).round() as u8;
        });
    }

    /// Takes a white, black or grey background out: only what hangs together with the rim, so
    /// that white parts of the thing itself stay.
    fn plain_out(&mut self, key: [f32; 3], strength: f32) {
        let (w, h) = (self.w, self.h);
        let near = 0.01 + 0.08 * strength;
        let there = |p: &[u8; 4]| {
            let off = |k: usize| (f32::from(p[k]) / 255.0 - key[k]).abs();
            smooth(near, near * 4.0, off(0).max(off(1)).max(off(2)))
        };
        let part: Vec<f32> = self.px().iter().map(there).collect();
        let mut out = vec![false; w * h];
        let ends = (0..w).flat_map(|x| [x, (h - 1) * w + x]);
        let mut todo: Vec<usize> = ends
            .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]))
            .collect();
        while let Some(i) = todo.pop() {
            if out[i] || part[i] > 0.5 {
                continue;
            }
            out[i] = true;
            let (x, y) = (i % w, i / w);
            let next = [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then(|| i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then(|| i + w),
            ];
            todo.extend(next.into_iter().flatten());
        }
        let rim = |i: usize| {
            let (x, y) = (i % w, i / w);
            let ys = y.saturating_sub(2)..(y + 3).min(h);
            ys.into_iter().any(|j| {
                let xs = x.saturating_sub(2)..(x + 3).min(w);
                xs.into_iter().any(|i| out[j * w + i])
            })
        };
        each(self.px_mut(), |i, p| {
            let a = if out[i] || rim(i) { part[i] } else { 1.0 };
            if a > 0.0 && a < 1.0 {
                for (v, k) in p.iter_mut().zip(key) {
                    let c = (f32::from(*v) / 255.0 - (1.0 - a) * k) / a;
                    *v = (c * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
            p[3] = (f32::from(p[3]) * a).round() as u8;
        });
    }

    /// Leaves as much of each pixel as `part` says. Where that is not all of it, the colour is
    /// that of whole pixels close by, not of what was next to them.
    pub fn cut_out(&mut self, part: &[f32]) {
        let (w, h) = (self.w, self.h);
        let from = self.px().to_vec();
        // Whole, but right beside what goes: there may be a little of that in it.
        let beside = |i: usize| {
            let (x, y) = (i % w, i / w);
            (x > 0 && part[i - 1] < 0.005)
                || (x + 1 < w && part[i + 1] < 0.005)
                || (y > 0 && part[i - w] < 0.005)
                || (y + 1 < h && part[i + w] < 0.005)
        };
        each(self.px_mut(), |i, p| {
            let a = part[i];
            let mut own = f32::from(p[3]);
            if a > 0.0 && (a < 0.995 || beside(i)) {
                let near = around(i, w, h, |j| part[j] >= 0.995 && !beside(j));
                let (mut sum, mut solid, mut n) = ([0.0f32; 3], 0.0, 0.0);
                for (j, much) in near {
                    let c = from[j].map(f32::from);
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += v * c[3] * much;
                    }
                    solid += c[3] * much;
                    n += much;
                }
                if solid > 0.0 {
                    for (v, s) in p.iter_mut().zip(sum) {
                        *v = (s / solid).round() as u8;
                    }
                }
                if n > 0.0 {
                    own = solid / n;
                }
            }
            p[3] = (own * a).round() as u8;
        });
    }

    /// Where nothing but ground is seen (`some` is how much of each pixel is a thing), what
    /// `other` has there.
    pub fn on_ground_as(&mut self, other: &Pic, some: &[f32]) {
        if (self.w, self.h) != (other.w, other.h) {
            return;
        }
        let from = other.px();
        each(self.px_mut(), |i, p| {
            if some[i] <= 0.0 {
                *p = from[i];
            }
        });
    }

    /// Makes shadows on nothing darker (`much` > 1) or lighter, and colours them. `some` is how
    /// much of each pixel is a thing.
    pub fn shade(&mut self, some: &[f32], much: f32, color: Option<[f32; 3]>) {
        let (w, h) = (self.w, self.h);
        let from = self.px().to_vec();
        each(self.px_mut(), |i, p| {
            let free = 1.0 - some[i];
            let a = f32::from(p[3]) / 255.0;
            if free <= 0.0 || a <= 0.0 {
                return;
            }
            let dark = if some[i] > 0.0 {
                // Half a thing: the shadow is that beside it.
                let (mut sum, mut n) = (0.0, 0.0);
                for (j, much) in around(i, w, h, |j| some[j] <= 0.0) {
                    sum += f32::from(from[j][3]) / 255.0 * much;
                    n += much;
                }
                sum / f32::max(n, 1e-6)
            } else {
                a
            };
            // Right beside a thing it may be a little of that: a shadow is black.
            if some[i] <= 0.0 && p[..3].iter().any(|v| *v > 40) {
                return;
            }
            let new = 1.0 - (1.0 - dark).powf(much);
            let all = (a + free * (new - dark)).clamp(0.0, 1.0);
            // What a shadow holds itself is next to nothing.
            let part = free * new / all.max(1e-6);
            let own = match (some[i] > 0.0, color) {
                (true, _) => a / all.max(1e-6),
                (_, None) => 1.0,
                (_, Some(_)) => 0.0,
            };
            for (v, c) in p.iter_mut().zip(color.unwrap_or_default()) {
                *v = (f32::from(*v) * own + c * 255.0 * part).min(255.0).round() as u8;
            }
            p[3] = (all * 255.0).round() as u8;
        });
    }

    /// How much is seen where this lies as a mask: its white, or its solid parts if some are not.
    pub fn as_mask(&self, w: usize, h: usize) -> Vec<f32> {
        let solid = self.solid();
        let one = |p: &[u8; 4]| -> Px {
            let v = if solid {
                luma([0, 1, 2].map(|k| f32::from(p[k]) / 255.0))
            } else {
                f32::from(p[3]) / 255.0
            };
            [v; 4]
        };
        let small = self.clone().fitting(w as f64, h as f64);
        let mut from = Plate::of(small.w, small.h, small.px().iter().map(one).collect());
        let (kx, ky) = (w as f64 / small.w as f64, h as f64 / small.h as f64);
        from.ready(1.0 / kx.min(ky));
        let at = Place {
            mid: [w as f64 / 2.0, h as f64 / 2.0],
            by: [kx, ky],
            turn: 0.0,
        };
        let out = rows(w, h, |y, row| {
            row.extend((0..w).map(|x| from.at(&at, x as f64 + 0.5, y as f64 + 0.5)));
        });
        out.iter().map(|p| p[3]).collect()
    }
}

/// How a layer lies in the picture.
#[derive(Clone, Copy)]
pub struct Place {
    /// Its middle, in pixels of the picture.
    pub mid: [f64; 2],
    /// Pixels of the picture for one of its own, across and down; negative for a mirrored one.
    pub by: [f64; 2],
    /// Clockwise, in radians.
    pub turn: f64,
}

/// A layer ready to be placed.
#[derive(Clone)]
pub struct Plate {
    pub w: usize,
    pub h: usize,
    pub px: Vec<Px>,
    /// Pixels added on every side, of which its size and middle know nothing.
    pub pad: usize,
    /// Itself at a half, a quarter...
    small: Vec<(usize, usize, Vec<Px>)>,
}

impl Plate {
    pub fn of(w: usize, h: usize, px: Vec<Px>) -> Self {
        Self {
            w,
            h,
            px,
            pad: 0,
            small: vec![],
        }
    }

    pub fn from_pic(p: &Pic) -> Self {
        let one = |c: &[u8; 4]| {
            let a = f32::from(c[3]) / 255.0;
            let v = |k: usize| f32::from(c[k]) / 255.0 * a;
            [v(0), v(1), v(2), a]
        };
        Self::of(p.w, p.h, p.px().iter().map(one).collect())
    }

    pub fn solid(&self) -> bool {
        self.px.iter().all(|p| p[3] > 0.998)
    }

    /// With `n` more empty pixels on every side.
    fn padded(&self, n: usize) -> Self {
        let (w, h) = (self.w + 2 * n, self.h + 2 * n);
        let px = rows(w, h, |y, row| {
            row.resize(w, NONE);
            if let Some(y) = y.checked_sub(n).filter(|y| *y < self.h) {
                row[n..n + self.w].copy_from_slice(&self.px[y * self.w..(y + 1) * self.w]);
            }
        });
        Self {
            pad: self.pad + n,
            ..Self::of(w, h, px)
        }
    }

    /// Out of focus by `sigma` pixels. With `keep` a picture without holes keeps its edges.
    pub fn blurred(self, sigma: f64, keep: bool) -> Self {
        let mut out = if keep && self.solid() {
            self
        } else {
            self.padded((sigma * 3.0).ceil() as usize)
        };
        soften(&mut out.px, out.w, out.h, sigma);
        out
    }

    /// Leaves as much of each pixel as `part` says, which knows nothing of the added ones.
    pub fn masked(&mut self, part: impl Fn(usize, usize) -> f32 + Sync) {
        let (w, h, pad) = (self.w, self.h, self.pad);
        each(&mut self.px, |i, p| {
            let (x, y) = (i % w, i / w);
            let inside = (pad..w - pad).contains(&x) && (pad..h - pad).contains(&y);
            let a = if inside { part(x - pad, y - pad) } else { 0.0 };
            *p = p.map(|v| v * a);
        });
    }

    /// With a line of `width` pixels around what is there.
    pub fn outlined(self, width: f64, color: [f32; 3]) -> Self {
        let mut out = self.padded(width.ceil() as usize + 2);
        let near = nearest(&out.px, out.w, out.h);
        let line = |d: &f32| {
            let a = (width as f32 + 0.5 - d.sqrt()).clamp(0.0, 1.0);
            [color[0] * a, color[1] * a, color[2] * a, a]
        };
        let mut around: Vec<Px> = near.iter().map(line).collect();
        soften(&mut around, out.w, out.h, 0.6);
        for (p, l) in out.px.iter_mut().zip(around) {
            let under = 1.0 - p[3];
            for (v, l) in p.iter_mut().zip(l) {
                *v += l * under;
            }
        }
        out
    }

    /// Its shape in one colour, soft.
    pub fn shadow(&self, sigma: f64, color: [f32; 3]) -> Self {
        let mut out = self.padded((sigma * 3.0).ceil() as usize + 1);
        for p in &mut out.px {
            let a = p[3];
            *p = [color[0] * a, color[1] * a, color[2] * a, a];
        }
        soften(&mut out.px, out.w, out.h, sigma);
        out
    }

    /// Makes what is needed to show it `less` times smaller.
    pub fn ready(&mut self, less: f64) {
        let levels = less.max(1.0).log2().floor() as usize;
        while self.small.len() < levels.min(14) {
            let (w, h, from) = match self.small.last() {
                Some((w, h, p)) => (*w, *h, p),
                None => (self.w, self.h, &self.px),
            };
            let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
            let px = rows(nw, nh, |y, row| {
                for x in 0..nw {
                    let at = |i: usize, j: usize| {
                        from[(y * 2 + j).min(h - 1) * w + (x * 2 + i).min(w - 1)]
                    };
                    let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                    row.push([0, 1, 2, 3].map(|k| four.iter().map(|p| p[k]).sum::<f32>() / 4.0));
                }
            });
            self.small.push((nw, nh, px));
        }
    }

    /// What is seen of it at a point of the picture.
    fn at(&self, p: &Place, x: f64, y: f64) -> Px {
        let (dx, dy) = (x - p.mid[0], y - p.mid[1]);
        let (sin, cos) = p.turn.sin_cos();
        let (dx, dy) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let u = dx / p.by[0] + self.w as f64 / 2.0;
        let v = dy / p.by[1] + self.h as f64 / 2.0;
        // Clean edges: how much of this pixel lies inside.
        let edge = |u: f64, n: usize, by: f64| (u.min(n as f64 - u) * by.abs() + 0.5).min(1.0);
        let inside = edge(u, self.w, p.by[0]).max(0.0) * edge(v, self.h, p.by[1]).max(0.0);
        if inside <= 0.0 {
            return NONE;
        }
        let less = 1.0 / p.by[0].abs().min(p.by[1].abs());
        let level = (less.max(1.0).log2().floor() as usize).min(self.small.len());
        let (w, h, px) = match level {
            0 => (self.w, self.h, &self.px),
            n => {
                let s = &self.small[n - 1];
                (s.0, s.1, &s.2)
            }
        };
        let by = 1.0 / f64::from(1u32 << level);
        let read = |u: f64, v: f64| -> Px {
            let u = (u * by - 0.5).clamp(0.0, (w - 1) as f64);
            let v = (v * by - 0.5).clamp(0.0, (h - 1) as f64);
            let (i, j) = (u as usize, v as usize);
            let (fu, fv) = ((u - i as f64) as f32, (v - j as f64) as f32);
            let get = |i: usize, j: usize| &px[j.min(h - 1) * w + i.min(w - 1)];
            // Nothing is mixed where it lies on the pixels.
            if fu < 1e-4 && fv < 1e-4 {
                return *get(i, j);
            }
            let (a, b, c, d) = (get(i, j), get(i + 1, j), get(i, j + 1), get(i + 1, j + 1));
            [0, 1, 2, 3].map(|k| {
                let top = a[k] + (b[k] - a[k]) * fu;
                let low = c[k] + (d[k] - c[k]) * fu;
                top + (low - top) * fv
            })
        };
        let c = if less * by > 1.01 {
            // A pixel of the picture covers one to two of these.
            let o = 0.25;
            let mut sum = NONE;
            for (a, b) in [(-o, -o), (o, -o), (-o, o), (o, o)] {
                let (a, b) = (a * cos + b * sin, b * cos - a * sin);
                let one = read(u + a / p.by[0], v + b / p.by[1]);
                for (s, v) in sum.iter_mut().zip(one) {
                    *s += v / 4.0;
                }
            }
            sum
        } else {
            read(u, v)
        };
        c.map(|v| v * inside as f32)
    }

    /// Lays it on `onto`, `w` pixels wide.
    pub fn draw(&self, onto: &mut [Px], w: usize, p: &Place, much: f32, blend: Blend) {
        let h = onto.len() / w;
        let (sin, cos) = p.turn.sin_cos();
        let (a, b) = (
            self.w as f64 / 2.0 * p.by[0].abs(),
            self.h as f64 / 2.0 * p.by[1].abs(),
        );
        let reach = [
            a * cos.abs() + b * sin.abs() + 1.0,
            a * sin.abs() + b * cos.abs() + 1.0,
        ];
        let span = |k: usize, n: usize| {
            let from = (p.mid[k] - reach[k]).floor().clamp(0.0, n as f64) as usize;
            let to = (p.mid[k] + reach[k]).ceil().clamp(0.0, n as f64) as usize;
            from..to
        };
        let (xs, ys) = (span(0, w), span(1, h));
        if xs.is_empty() || ys.is_empty() || much <= 0.0 {
            return;
        }
        let mut lines: Vec<&mut [Px]> = onto.chunks_exact_mut(w).skip(ys.start).collect();
        lines.truncate(ys.len());
        each(&mut lines, |j, line| {
            let y = (ys.start + j) as f64 + 0.5;
            for x in xs.clone() {
                let c = self.at(p, x as f64 + 0.5, y);
                if c[3] > 0.0 {
                    line[x] = mixed(blend, line[x], c.map(|v| v * much));
                }
            }
        });
    }
}

/// `over` laid on `under`.
fn mixed(blend: Blend, under: Px, over: Px) -> Px {
    let (a, b) = (over[3], under[3]);
    let mut out = NONE;
    out[3] = a + b * (1.0 - a);
    if blend == Blend::Normal || b <= 0.0 {
        for k in 0..3 {
            out[k] = over[k] + under[k] * (1.0 - a);
        }
        return out;
    }
    let s = [0, 1, 2].map(|k| over[k] / a);
    let d = [0, 1, 2].map(|k| under[k] / b);
    let m = blended(blend, d, s);
    for k in 0..3 {
        out[k] = over[k] * (1.0 - b) + under[k] * (1.0 - a) + a * b * m[k];
    }
    out
}

/// The colour `s` makes of `d`, as the W3C's compositing rules have it.
fn blended(blend: Blend, d: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    let hard = |d: f32, s: f32| {
        if s <= 0.5 {
            2.0 * d * s
        } else {
            1.0 - 2.0 * (1.0 - d) * (1.0 - s)
        }
    };
    if blend == Blend::Color {
        let l = luma(d) - luma(s);
        let c = s.map(|v| v + l);
        let l = luma(c);
        let (lo, hi) = c
            .iter()
            .fold((f32::MAX, f32::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
        return c.map(|v| {
            let v = if lo < 0.0 {
                l + (v - l) * l / (l - lo)
            } else {
                v
            };
            if hi > 1.0 {
                l + (v - l) * (1.0 - l) / (hi - l)
            } else {
                v
            }
        });
    }
    [0, 1, 2].map(|k| {
        let (d, s) = (d[k], s[k]);
        match blend {
            Blend::Multiply => d * s,
            Blend::Screen => d + s - d * s,
            Blend::Overlay => hard(s, d),
            Blend::HardLight => hard(d, s),
            Blend::SoftLight if s <= 0.5 => d - (1.0 - 2.0 * s) * d * (1.0 - d),
            Blend::SoftLight => {
                let up = if d <= 0.25 {
                    ((16.0 * d - 12.0) * d + 4.0) * d
                } else {
                    d.sqrt()
                };
                d + (2.0 * s - 1.0) * (up - d)
            }
            Blend::Darken => d.min(s),
            Blend::Lighten => d.max(s),
            Blend::Add => (d + s).min(1.0),
            Blend::Difference => (d - s).abs(),
            Blend::Normal | Blend::Color => s,
        }
    })
}

/// A Gaussian blur, near enough: three running means each way. Beyond its edges the picture goes
/// on as it ends.
pub fn soften(px: &mut Vec<Px>, w: usize, h: usize, sigma: f64) {
    if sigma < 0.15 {
        return;
    }
    // Each is a third as wide, in squares. The pixel after the last whole one counts in part.
    let wide = sigma * sigma / 3.0;
    let r = ((0.25 + 3.0 * wide).sqrt() - 0.5).floor();
    let part = (2.0 * r + 1.0) * (wide - r * (r + 1.0) / 3.0) / (2.0 * ((r + 1.0).powi(2) - wide));
    let long = 2.0 * r + 1.0 + 2.0 * part;
    let (r, part) = (r as usize, part as f32);
    let line =
        |v: &mut Vec<Px>| {
            let n = v.len();
            for _ in 0..3 {
                let at = |i: isize| v[i.clamp(0, n as isize - 1) as usize];
                let mut sum = NONE.map(f64::from);
                let mut add = |c: Px, by: f64| {
                    for (s, v) in sum.iter_mut().zip(c) {
                        *s += f64::from(v) * by;
                    }
                    sum
                };
                for i in -(r as isize)..=r as isize {
                    add(at(i), 1.0);
                }
                let all = 1.0 / long;
                let mut out = Vec::with_capacity(n);
                for i in 0..n as isize {
                    let now = add(NONE, 1.0);
                    let (a, b) = (at(i - r as isize - 1), at(i + r as isize + 1));
                    out.push([0, 1, 2, 3].map(|k| {
                        ((now[k] + f64::from((a[k] + b[k]) * part)) * all).max(0.0) as f32
                    }));
                    add(b, 1.0);
                    add(at(i - r as isize), -1.0);
                }
                *v = out;
            }
        };
    // Along the rows, and then along the columns of the picture turned on its side.
    let mut turned = |w: usize, h: usize| {
        let done = par::map(h, |y| {
            let mut row = px[y * w..(y + 1) * w].to_vec();
            line(&mut row);
            row
        });
        *px = par::map(w, |x| done.iter().map(|r| r[x]).collect::<Vec<Px>>()).concat();
    };
    turned(w, h);
    turned(h, w);
}

/// The square of the distance from each pixel to the nearest one that is there.
fn nearest(px: &[Px], w: usize, h: usize) -> Vec<f32> {
    let far = (w * w + h * h) as f32 * 4.0;
    let line = |f: &[f32]| -> Vec<f32> {
        // The lowest of the parabolas that stand over the pixels (Felzenszwalb, Huttenlocher).
        let n = f.len();
        let (mut at, mut from) = (vec![0usize; n], vec![f32::MIN; n + 1]);
        let mut k = 0;
        from[1] = f32::MAX;
        let cross = |p: usize, q: usize| {
            let (a, b) = (p as f32, q as f32);
            ((f[q] + b * b) - (f[p] + a * a)) / (2.0 * (b - a))
        };
        for q in 1..n {
            let mut s = cross(at[k], q);
            while k > 0 && s <= from[k] {
                k -= 1;
                s = cross(at[k], q);
            }
            k += 1;
            at[k] = q;
            from[k] = s;
            from[k + 1] = f32::MAX;
        }
        let mut k = 0;
        let of = |q: usize| {
            while from[k + 1] < q as f32 {
                k += 1;
            }
            (q as f32 - at[k] as f32).powi(2) + f[at[k]]
        };
        (0..n).map(of).collect()
    };
    let seed = |p: &Px| if p[3] >= 0.5 { 0.0 } else { far };
    let done = par::map(h, |y| {
        let row: Vec<f32> = px[y * w..(y + 1) * w].iter().map(seed).collect();
        line(&row)
    });
    let columns = par::map(w, |x| {
        line(&done.iter().map(|r| r[x]).collect::<Vec<f32>>())
    });
    par::map(h, |y| columns.iter().map(|c| c[y]).collect::<Vec<f32>>()).concat()
}

/// How far a point is outside (or, negative, inside) a box with round corners about 0.
pub fn outside(x: f32, y: f32, half: [f32; 2], round: f32) -> f32 {
    let (a, b) = (x.abs() - half[0] + round, y.abs() - half[1] + round);
    a.max(0.0).hypot(b.max(0.0)) + a.max(b).min(0.0) - round
}

/// Pixels for a file. `dots`: with fine noise that keeps slow changes from showing steps.
pub fn finished(px: &[Px], w: usize, dots: bool) -> Vec<u8> {
    let rows = par::map(px.len() / w, |y| {
        let mut row = Vec::with_capacity(w * 4);
        for (x, p) in px[y * w..(y + 1) * w].iter().enumerate() {
            let a = p[3].clamp(0.0, 1.0);
            let off = if dots {
                let v = (x as u32 ^ y as u32) & 7;
                let v = (v & 1) << 5
                    | (y as u32 & 1) << 4
                    | (v & 2) << 2
                    | (y as u32 & 2) << 1
                    | (v & 4) >> 1
                    | (y as u32 & 4) >> 2;
                (v as f32 + 0.5) / 64.0 * 0.98 + 0.01
            } else {
                0.5
            };
            let whole = if a > 0.0 { 1.0 / a } else { 0.0 };
            let level = |v: &f32| (v * whole * 255.0 + off).clamp(0.0, 255.0) as u8;
            row.extend(p[..3].iter().map(level));
            row.push((a * 255.0 + 0.5) as u8);
        }
        row
    });
    rows.concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_keeps_as_much_and_is_as_wide_as_told() {
        for sigma in [0.4, 0.7, 2.0, 5.3] {
            let (w, h) = (81, 61);
            let mut px = vec![NONE; w * h];
            px[30 * w + 40] = [1.0; 4];
            soften(&mut px, w, h, sigma);
            let all: f64 = px.iter().map(|p| f64::from(p[0])).sum();
            let far = |i: usize| (i % w) as f64 - 40.0;
            let wide = px.iter().enumerate();
            let wide: f64 = wide.map(|(i, p)| f64::from(p[0]) * far(i).powi(2)).sum();
            assert!((all - 1.0).abs() < 1e-3, "{sigma} {all}");
            assert!(
                (wide.sqrt() / sigma - 1.0).abs() < 0.001,
                "{sigma} {}",
                wide.sqrt()
            );
        }
        let mut same = vec![[0.3; 4]; 50];
        soften(&mut same, 10, 5, 4.0);
        assert!(same.iter().all(|p| (p[1] - 0.3).abs() < 1e-5));
    }

    #[test]
    fn distances_are_the_true_ones() {
        let (w, h) = (23, 17);
        let there = [(3usize, 4usize), (20, 2), (11, 15)];
        let mut px = vec![NONE; w * h];
        for (x, y) in there {
            px[y * w + x] = [1.0; 4];
        }
        for (i, d) in nearest(&px, w, h).iter().enumerate() {
            let far = |(x, y): &(usize, usize)| x.abs_diff(i % w).pow(2) + y.abs_diff(i / w).pow(2);
            let true_one = there.iter().map(far).min().unwrap_or(0);
            assert!((d - true_one as f32).abs() < 1e-3);
        }
    }

    #[test]
    fn a_picture_made_smaller_keeps_its_colour() {
        // Fine black and white stripes become grey, however small.
        let rgb = (0..128 * 128).flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }; 3]);
        let mut p = Plate::from_pic(&Pic::new(128, 128, rgb.collect()));
        for n in [100.0, 64.0, 50.0, 9.0] {
            p.ready(128.0 / n);
            let mut onto = vec![NONE; 128 * 128];
            let place = Place {
                mid: [64.0; 2],
                by: [n / 128.0; 2],
                turn: 0.3,
            };
            p.draw(&mut onto, 128, &place, 1.0, Blend::Normal);
            let all = onto.iter().map(|p| f64::from(p[3])).sum::<f64>();
            let white = onto.iter().map(|p| f64::from(p[0])).sum::<f64>();
            assert!((all / (n * n) - 1.0).abs() < 0.02, "{n} {all}");
            assert!((white / all - 0.5).abs() < 0.01, "{n} {}", white / all);
        }
    }
}

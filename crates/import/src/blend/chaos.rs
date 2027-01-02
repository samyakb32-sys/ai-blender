//! Patterns that look random and are the same every time: gradient noise (Perlin 2002) with its
//! layers (Musgrave), cells (Worley 1996) and bricks. Written from the papers; which numbers are
//! hashed with what was found by comparing values with those Blender gives.

const MOST: u32 = 0xffff_ffff;

/// The last steps of Bob Jenkins' lookup3, which is in the public domain.
fn stir(mut a: u32, mut b: u32, mut c: u32) -> u32 {
    let step = |x: &mut u32, y: u32, k: u32| *x = (*x ^ y).wrapping_sub(y.rotate_left(k));
    step(&mut c, b, 14);
    step(&mut a, c, 11);
    step(&mut b, a, 25);
    step(&mut c, b, 16);
    step(&mut a, c, 4);
    step(&mut b, a, 14);
    step(&mut c, b, 24);
    c
}

pub fn hash(k: &[u32]) -> u32 {
    let start = 0xdead_beef_u32
        .wrapping_add((k.len() as u32) << 2)
        .wrapping_add(13);
    let (mut a, mut b, mut c) = (start, start, start);
    let at = |i: usize| k.get(i).copied().unwrap_or(0);
    (a, b, c) = (
        a.wrapping_add(at(0)),
        b.wrapping_add(at(1)),
        c.wrapping_add(at(2)),
    );
    if k.len() > 3 {
        for (x, y, z) in [(4, 6, 8), (16, 19, 4)] {
            a = a.wrapping_sub(c) ^ c.rotate_left(x);
            c = c.wrapping_add(b);
            b = b.wrapping_sub(a) ^ a.rotate_left(y);
            a = a.wrapping_add(c);
            c = c.wrapping_sub(b) ^ b.rotate_left(z);
            b = b.wrapping_add(a);
        }
        a = a.wrapping_add(at(3));
    }
    stir(a, b, c)
}

/// 0 to 1, from up to four numbers.
pub fn random(k: &[f64]) -> f64 {
    let mut bits = [0; 4];
    for (b, v) in bits.iter_mut().zip(k) {
        *b = (*v as f32).to_bits();
    }
    f64::from(hash(&bits[..k.len()])) / f64::from(MOST)
}

/// The same from up to four whole numbers.
pub fn random_whole(k: &[u32]) -> f64 {
    f64::from(hash(k)) / f64::from(MOST)
}

/// Several numbers from several (Jarzynski and Olano 2020).
fn pcg(mut v: [u32; 4], n: usize) -> [f64; 4] {
    for k in &mut v[..n] {
        *k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    }
    let mix = |v: &mut [u32; 4]| match n {
        2 => {
            v[0] = v[0].wrapping_add(v[1].wrapping_mul(1_664_525));
            v[1] = v[1].wrapping_add(v[0].wrapping_mul(1_664_525));
        }
        3 => {
            for k in 0..3 {
                v[k] = v[k].wrapping_add(v[(k + 1) % 3].wrapping_mul(v[(k + 2) % 3]));
            }
        }
        _ => {
            for (k, a, b) in [(0, 1, 3), (1, 2, 0), (2, 0, 1), (3, 1, 2)] {
                v[k] = v[k].wrapping_add(v[a].wrapping_mul(v[b]));
            }
        }
    };
    let fold = |v: &mut [u32; 4]| v.iter_mut().for_each(|k| *k ^= (*k as i32 >> 16) as u32);
    mix(&mut v);
    fold(&mut v);
    mix(&mut v);
    v.map(|k| f64::from(k & 0x7fff_ffff) / f64::from(0x7fff_ffff))
}

fn ease(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// -1 to 1, smooth; `n` of the numbers of `p` count.
pub fn wavy(p: &[f64; 4], n: usize) -> f64 {
    let low = p.map(f64::floor);
    let mut sum = 0.0;
    for corner in 0..1usize << n {
        let (mut share, mut k, mut d) = (1.0, [0u32; 4], [0.0; 4]);
        for i in 0..n {
            let up = corner >> i & 1;
            let f = p[i] - low[i];
            share *= if up == 1 { ease(f) } else { 1.0 - ease(f) };
            k[i] = (low[i] as i64 + up as i64) as u32;
            d[i] = f - up as f64;
        }
        if share == 0.0 {
            continue;
        }
        let h = hash(&k[..n]);
        let sign = |bit: u32, v: f64| if h & bit != 0 { -v } else { v };
        sum += share
            * match n {
                1 => {
                    let g = f64::from(1 + (h & 7));
                    sign(8, g) * d[0]
                }
                2 => {
                    let (u, v) = if h & 7 < 4 {
                        (d[0], d[1])
                    } else {
                        (d[1], d[0])
                    };
                    sign(1, u) + 2.0 * sign(2, v)
                }
                3 => {
                    let h = h & 15;
                    let u = if h < 8 { d[0] } else { d[1] };
                    let v = match h {
                        0..=3 => d[1],
                        12 | 14 => d[0],
                        _ => d[2],
                    };
                    sign(1, u) + sign(2, v)
                }
                _ => {
                    let h = h & 31;
                    let u = if h < 24 { d[0] } else { d[1] };
                    let v = if h < 16 { d[1] } else { d[2] };
                    let w = if h < 8 { d[2] } else { d[3] };
                    sign(1, u) + sign(2, v) + sign(4, w)
                }
            };
    }
    sum * [0.25, 0.6616, 0.982, 0.8344][n - 1]
}

/// How layers of noise are put together.
#[derive(Clone, Copy, Debug)]
pub struct Layers {
    /// As files number them: 0 product, 1 sum, 2 hybrid, 3 ridges, 4 uneven ground.
    pub kind: i64,
    pub detail: f64,
    pub rough: f64,
    pub finer: f64,
    pub offset: f64,
    pub gain: f64,
    pub normal: bool,
}

pub fn layers(p: &[f64; 4], n: usize, l: &Layers) -> f64 {
    layers_by(l, |k| wavy(&p.map(|v| v * k), n))
}

/// The same of any noise, which is told how much finer it should be.
pub fn layers_by(l: &Layers, at: impl Fn(f64) -> f64) -> f64 {
    let whole = l.detail.floor();
    let rest = l.detail - whole;
    let (mut fine, mut loud) = (1.0, 1.0);
    let rounds = whole as usize;
    match l.kind {
        0 => {
            let mut all = 1.0;
            for _ in 0..=rounds {
                all *= loud * at(fine) + 1.0;
                (loud, fine) = (loud * l.rough, fine * l.finer);
            }
            if rest > 0.0 {
                all *= rest * loud * at(fine) + 1.0;
            }
            all
        }
        2 => {
            let (mut all, mut weight) = (0.0, 1.0f64);
            for k in 0..=rounds + 1 {
                let part = if k <= rounds { 1.0 } else { rest };
                if part == 0.0 || weight <= 0.001 {
                    break;
                }
                weight = weight.min(1.0);
                let signal = (at(fine) + l.offset) * loud;
                all += part * weight * signal;
                weight *= l.gain * signal;
                (loud, fine) = (loud * l.rough, fine * l.finer);
            }
            all
        }
        3 => {
            let ridge = |v: f64| (l.offset - v.abs()).powi(2);
            let mut signal = ridge(at(1.0));
            let mut all = signal;
            for _ in 1..=rounds {
                (loud, fine) = (loud * l.rough, fine * l.finer);
                signal = ridge(at(fine)) * (signal * l.gain).clamp(0.0, 1.0);
                all += signal * loud;
            }
            all
        }
        4 => {
            let mut all = l.offset + at(1.0);
            for k in 1..=rounds + 1 {
                (loud, fine) = (loud * l.rough, fine * l.finer);
                let part = if k <= rounds { 1.0 } else { rest };
                if part > 0.0 {
                    all += part * (at(fine) + l.offset) * loud * all;
                }
            }
            all
        }
        _ => {
            let (mut all, mut most) = (0.0, 0.0);
            for _ in 0..=rounds {
                all += at(fine) * loud;
                most += loud;
                (loud, fine) = (loud * l.rough, fine * l.finer);
            }
            let more = all + if rest > 0.0 { at(fine) * loud } else { 0.0 };
            if l.normal {
                let (a, b) = (0.5 * all / most + 0.5, 0.5 * more / (most + loud) + 0.5);
                a + (b - a) * rest
            } else {
                all + (more - all) * rest
            }
        }
    }
}

/// Far enough away that another noise does not look the same.
pub fn away(p: &[f64; 4], n: usize, seed: f64) -> [f64; 4] {
    let mut q = *p;
    for (k, v) in q.iter_mut().enumerate().take(n) {
        // One number alone is hashed without its place.
        *v += 100.0
            + 100.0
                * match n {
                    1 => random(&[seed]),
                    _ => random(&[seed, k as f64]),
                };
    }
    q
}

#[derive(Clone, Copy, Debug)]
pub struct Cells {
    pub n: usize,
    /// 0 nearest, 1 second nearest, 2 nearest and soft, 3 to the border, 4 size of a ball.
    pub what: i64,
    /// 0 straight, 1 along the axes, 2 the longest of them, 3 in between.
    pub far: i64,
    pub detail: f64,
    pub rough: f64,
    pub finer: f64,
    pub soft: f64,
    pub power: f64,
    pub random: f64,
    pub normal: bool,
    /// How cells are numbered since Blender 5.
    pub new: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Cell {
    pub far: f64,
    pub color: [f64; 3],
    pub at: [f64; 4],
}

impl Cells {
    fn length(&self, d: &[f64; 4]) -> f64 {
        let d = d[..self.n].iter().map(|v| v.abs());
        match self.far {
            _ if self.n == 1 => d.sum(),
            1 => d.sum(),
            2 => d.fold(0.0, f64::max),
            3 => d
                .map(|v| v.powf(self.power))
                .sum::<f64>()
                .powf(1.0 / self.power),
            _ => d.map(|v| v * v).sum::<f64>().sqrt(),
        }
    }

    /// The point of a cell, within the cell.
    fn point(&self, c: &[i64; 4]) -> [f64; 4] {
        let f = c.map(|v| v as f64);
        let r = match (self.new, self.n) {
            (true, n @ 2..) => pcg(c.map(|v| v as u32), n),
            (_, 1) => [random(&f[..1]), 0.0, 0.0, 0.0],
            (_, 2) => [random(&f[..2]), random(&[f[0], f[1], 1.0]), 0.0, 0.0],
            (_, 3) => {
                let more = |k: f64| random(&[f[0], f[1], f[2], k]);
                [random(&f[..3]), more(1.0), more(2.0), 0.0]
            }
            _ => [
                random(&f),
                random(&[f[3], f[0], f[1], f[2]]),
                random(&[f[2], f[3], f[0], f[1]]),
                random(&[f[1], f[2], f[3], f[0]]),
            ],
        };
        r.map(|v| v * self.random)
    }

    fn color(&self, c: &[i64; 4]) -> [f64; 3] {
        let f = c.map(|v| v as f64);
        if self.new && self.n > 1 {
            let [a, b, c, _] = match self.n {
                2 => pcg([c[0] as u32, c[1] as u32, 0, 0], 3),
                n => pcg(c.map(|v| v as u32), n),
            };
            return [a, b, c];
        }
        match self.n {
            4 => [
                random(&f),
                random(&[f[2], f[0], f[3], f[1]]),
                random(&[f[3], f[2], f[1], f[0]]),
            ],
            n => [0, 1, 2].map(|k| {
                let mut all = f;
                all[n] = k as f64;
                random(&all[..if k == 0 { n } else { n + 1 }])
            }),
        }
    }

    /// Three numbers by chance for a place itself.
    pub fn chance(&self, p: &[f64; 4]) -> [f64; 3] {
        let f = &p[..self.n];
        match self.n {
            4 => [
                random(p),
                random(&[p[2], p[0], p[3], p[1]]),
                random(&[p[3], p[2], p[1], p[0]]),
            ],
            n => [0, 1, 2].map(|k| {
                let mut all = [0.0; 4];
                all[..n].copy_from_slice(f);
                all[n] = k as f64;
                random(&all[..if k == 0 { n } else { n + 1 }])
            }),
        }
    }

    /// Every cell up to `reach` away: which, and from `p` to its point.
    fn near(&self, p: &[f64; 4], reach: i64, mut to: impl FnMut(&[i64; 4], [f64; 4])) {
        let low = p.map(f64::floor);
        let wide = 2 * reach + 1;
        for mut k in 0..wide.pow(self.n as u32) {
            let (mut c, mut d) = ([0i64; 4], [0.0; 4]);
            for i in 0..self.n {
                c[i] = low[i] as i64 + k % wide - reach;
                k /= wide;
            }
            let own = self.point(&c);
            for i in 0..self.n {
                d[i] = c[i] as f64 + own[i] - p[i];
            }
            to(&c, d);
        }
    }

    fn once(&self, p: &[f64; 4]) -> Cell {
        let place = |d: &[f64; 4]| {
            let mut q = *d;
            (0..self.n).for_each(|i| q[i] += p[i]);
            q
        };
        match self.what {
            2 if self.soft > 0.0 => {
                let mut r = Cell::default();
                let mut first = true;
                self.near(p, 2, |c, d| {
                    let l = self.length(&d);
                    let h = (0.5 + 0.5 * (r.far - l) / self.soft).clamp(0.0, 1.0);
                    let h = if first { 1.0 } else { h * h * (3.0 - 2.0 * h) };
                    first = false;
                    let less = self.soft * h * (1.0 - h);
                    r.far += (l - r.far) * h - less;
                    let less = less / (1.0 + 3.0 * self.soft);
                    let (color, at) = (self.color(c), place(&d));
                    for (r, v) in r.color.iter_mut().zip(color) {
                        *r += (v - *r) * h - less;
                    }
                    for (r, v) in r.at.iter_mut().zip(at) {
                        *r += (v - *r) * h - less;
                    }
                });
                r
            }
            3 => {
                let (mut own, mut best) = ([0.0; 4], f64::MAX);
                let dot =
                    |a: &[f64; 4], b: &[f64; 4]| (0..self.n).map(|i| a[i] * b[i]).sum::<f64>();
                self.near(p, 1, |_, d| {
                    if dot(&d, &d) < best {
                        (own, best) = (d, dot(&d, &d));
                    }
                });
                let mut far = f64::MAX;
                self.near(p, 1, |_, d| {
                    let (mut way, mut mid) = (d, d);
                    for i in 0..self.n {
                        way[i] -= own[i];
                        mid[i] = (d[i] + own[i]) / 2.0;
                    }
                    let long = dot(&way, &way);
                    if long > 0.0001 {
                        far = far.min(dot(&mid, &way) / long.sqrt());
                    }
                });
                Cell {
                    far,
                    ..Cell::default()
                }
            }
            4 => {
                let straight = Cells { far: 0, ..*self };
                let (mut own, mut best, mut next) = ([0; 4], f64::MAX, [0.0; 4]);
                straight.near(p, 1, |c, d| {
                    let l = straight.length(&d);
                    if l < best {
                        (own, best, next) = (*c, l, place(&d));
                    }
                });
                let mut far = f64::MAX;
                let middle = own.map(|v| v as f64 + 0.5);
                straight.near(&middle, 1, |c, d| {
                    if *c != own {
                        let mut way = [0.0; 4];
                        (0..self.n).for_each(|i| way[i] = middle[i] + d[i] - next[i]);
                        far = far.min(straight.length(&way));
                    }
                });
                Cell {
                    far: far / 2.0,
                    ..Cell::default()
                }
            }
            what => {
                let none = (f64::MAX, [0; 4], [0.0; 4]);
                let (mut a, mut b) = (none, none);
                self.near(p, if what == 1 { 2 } else { 1 }, |c, d| {
                    let l = self.length(&d);
                    if l < a.0 {
                        (b, a) = (a, (l, *c, d));
                    } else if l < b.0 {
                        b = (l, *c, d);
                    }
                });
                let (far, c, d) = if what == 1 { b } else { a };
                Cell {
                    far,
                    color: self.color(&c),
                    at: place(&d),
                }
            }
        }
    }

    pub fn at(&self, p: &[f64; 4]) -> Cell {
        let edge = self.what == 3;
        let (mut all, mut most) = (Cell::default(), 0.0);
        if edge {
            all.far = 8.0;
        }
        let (mut loud, mut fine) = (1.0, 1.0);
        let plain = self.detail == 0.0 || self.rough == 0.0 || self.what == 4;
        for k in 0..=self.detail.ceil() as usize {
            let one = self.once(&p.map(|v| v * fine));
            if plain {
                (all, most) = (one, 1.0);
                break;
            }
            let part = (self.detail - k as f64 + 1.0).min(1.0);
            let to = |a: f64, b: f64, by: f64| a + (b - a) * by;
            if edge {
                let low = all.far.min(one.far / fine);
                all.far = to(all.far, to(all.far, low, loud), part);
                most = to(most, to(most, (0.5 + 0.5 * self.random) / fine, loud), part);
            } else {
                most += loud * part;
                all.far += one.far * loud * part;
                for (a, o) in all.color.iter_mut().zip(one.color) {
                    *a += o * loud * part;
                }
                for (a, o) in all.at.iter_mut().zip(one.at) {
                    *a = to(*a, to(*a, o / fine, loud), part);
                }
            }
            (loud, fine) = (loud * self.rough, fine * self.finer);
        }
        if self.normal && self.what != 4 {
            let most_far = if edge {
                if plain {
                    0.5 + 0.5 * self.random
                } else {
                    most
                }
            } else {
                let wide = self.length(&[0.5 + 0.5 * self.random; 4]);
                most * wide * if self.what == 1 { 2.0 } else { 1.0 }
            };
            all.far /= most_far;
            if !edge {
                all.color = all.color.map(|c| c / most);
            }
        }
        all
    }
}

/// A number from 0 to 1 for a brick.
pub fn brick(row: i64, number: i64) -> f64 {
    let n = ((row << 16) as u32).wrapping_add(number as u32 & 0xffff);
    let n = n.wrapping_add(1013) & 0x7fff_ffff;
    let n = n >> 13 ^ n;
    let more = n
        .wrapping_mul(n)
        .wrapping_mul(60493)
        .wrapping_add(19_990_303);
    let n = n.wrapping_mul(more).wrapping_add(1_376_312_589) & 0x7fff_ffff;
    f64::from(n) / f64::from(0x7fff_ffff)
}

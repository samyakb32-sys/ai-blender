//! Follows points through the pictures of a film: corners that are easy to find again, looked
//! for from picture to picture (Lucas and Kanade), then compared with how each looked at first,
//! so that small errors do not add up.

use engine3d_geometry::par;
use glam::{dvec2, DMat2, DVec2};

/// A picture in shades of grey, 0 to 1.
#[derive(Clone)]
pub struct Grey {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

/// Where one point was, in pixels from the top left corner, in pictures that follow one another.
#[derive(Clone, Debug)]
pub struct Trail {
    pub first: usize,
    pub at: Vec<DVec2>,
}

impl Trail {
    pub fn seen(&self, frame: usize) -> Option<DVec2> {
        self.at.get(frame.checked_sub(self.first)?).copied()
    }
}

/// Half the side of the square that is compared from picture to picture.
const NEAR: isize = 7;
/// The same for the comparison with the first look.
const LOOK: isize = 8;
const SIDE: usize = (2 * LOOK + 1) as usize;
/// How many points are followed at a time.
const GOAL: usize = 640;

impl Grey {
    fn at(&self, x: isize, y: isize) -> f32 {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let y = y.clamp(0, self.h as isize - 1) as usize;
        self.px[y * self.w + x]
    }

    /// Between the pixels. The middle of the first one is at 0.5.
    fn between(&self, p: DVec2) -> f32 {
        let (x, y) = (p.x - 0.5, p.y - 0.5);
        let (fx, fy) = (x.floor(), y.floor());
        let (u, v) = ((x - fx) as f32, (y - fy) as f32);
        let (i, j) = (fx as isize, fy as isize);
        let top = self.at(i, j) * (1.0 - u) + self.at(i + 1, j) * u;
        let low = self.at(i, j + 1) * (1.0 - u) + self.at(i + 1, j + 1) * u;
        top * (1.0 - v) + low * v
    }

    /// Half as large.
    fn half(&self) -> Self {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let rows = par::map(h, |y| {
            let y = 2 * y as isize;
            let column = |x: isize| {
                let s = |k: isize| self.at(x, y + k);
                (s(-1) + 3.0 * s(0) + 3.0 * s(1) + s(2)) / 8.0
            };
            (0..w as isize)
                .map(|x| {
                    let x = 2 * x;
                    (column(x - 1) + 3.0 * column(x) + 3.0 * column(x + 1) + column(x + 2)) / 8.0
                })
                .collect::<Vec<f32>>()
        });
        Self {
            w,
            h,
            px: rows.concat(),
        }
    }

    fn slope(&self, p: DVec2) -> [f32; 2] {
        let d = |v: DVec2| (self.between(p + v) - self.between(p - v)) / 2.0;
        [d(DVec2::X), d(DVec2::Y)]
    }
}

/// A picture and ever smaller ones of it.
struct Tower(Vec<Grey>);

impl Tower {
    fn new(g: Grey) -> Self {
        let mut all = vec![g];
        while all.len() < 6 && all[all.len() - 1].w.min(all[all.len() - 1].h) >= 48 {
            all.push(all[all.len() - 1].half());
        }
        Self(all)
    }

    fn holds(&self, p: DVec2, rim: f64) -> bool {
        let (w, h) = (self.0[0].w as f64, self.0[0].h as f64);
        p.x >= rim && p.y >= rim && p.x <= w - rim && p.y <= h - rim
    }
}

/// Where what is at `p` in `a` is in `b`, looked for near `guess`.
fn found(a: &Tower, b: &Tower, p: DVec2, guess: DVec2) -> Option<DVec2> {
    const N: usize = ((2 * NEAR + 1) * (2 * NEAR + 1)) as usize;
    let mut off = guess - p;
    for level in (0..a.0.len()).rev() {
        let by = 1.0 / (1u32 << level) as f64;
        let (a, b, p) = (&a.0[level], &b.0[level], p * by);
        let mut here = [[0f32; 3]; N];
        let (mut xx, mut xy, mut yy, mut mean) = (0.0, 0.0, 0.0, 0.0);
        let square = || (-NEAR..=NEAR).flat_map(|y| (-NEAR..=NEAR).map(move |x| (x, y)));
        for (to, (x, y)) in here.iter_mut().zip(square()) {
            let q = p + dvec2(x as f64, y as f64);
            let [gx, gy] = a.slope(q);
            *to = [a.between(q), gx, gy];
            xx += f64::from(gx * gx);
            xy += f64::from(gx * gy);
            yy += f64::from(gy * gy);
            mean += f64::from(to[0]);
        }
        let det = xx * yy - xy * xy;
        if det < 1e-10 {
            // Nothing to see at this size: what the smaller pictures said stays.
            if level == 0 {
                return None;
            }
            continue;
        }
        mean /= N as f64;
        let mut d = off * by;
        for _ in 0..24 {
            let mut there = [0f32; N];
            for (to, (x, y)) in there.iter_mut().zip(square()) {
                *to = b.between(p + d + dvec2(x as f64, y as f64));
            }
            let other = there.iter().map(|v| f64::from(*v)).sum::<f64>() / N as f64;
            let (mut u, mut v) = (0.0, 0.0);
            for (h, t) in here.iter().zip(there) {
                let e = f64::from(h[0]) - mean - (f64::from(t) - other);
                u += e * f64::from(h[1]);
                v += e * f64::from(h[2]);
            }
            let step = dvec2(yy * u - xy * v, xx * v - xy * u) / det;
            if !step.is_finite() || step.length() > 8.0 * NEAR as f64 {
                return None;
            }
            d += step;
            if step.length() < 0.01 {
                break;
            }
        }
        off = d / by;
    }
    let q = p + off;
    b.holds(q, 2.0).then_some(q)
}

/// How a place looked: brightness about its mean, and what is needed to find it again though it
/// be turned, nearer or seen from the side.
#[derive(Clone)]
struct Look {
    px: Vec<f32>,
    /// By how much each of six numbers changes for each pixel.
    push: Vec<[f64; 6]>,
}

impl Look {
    fn new(g: &Grey, p: DVec2) -> Option<Self> {
        let mut px = Vec::with_capacity(SIDE * SIDE);
        let mut slopes = Vec::with_capacity(SIDE * SIDE);
        for (x, y) in square() {
            let q = p + dvec2(x, y);
            px.push(g.between(q));
            let [gx, gy] = g.slope(q).map(f64::from);
            slopes.push([gx, gy, gx * x, gy * x, gx * y, gy * y]);
        }
        let size = even(&mut px)?;
        let mut m = [[0.0; 6]; 6];
        for s in &mut slopes {
            for v in s.iter_mut() {
                *v /= size;
            }
            for (row, a) in m.iter_mut().zip(*s) {
                for (to, b) in row.iter_mut().zip(*s) {
                    *to += a * b;
                }
            }
        }
        for (k, row) in m.iter_mut().enumerate() {
            row[k] += 1e-6 * (1.0 + row[k]);
        }
        let back = crate::sums::inverse(m)?;
        let push = slopes.iter().map(|s| {
            std::array::from_fn(|k| back[k].iter().zip(s).map(|(a, b)| a * b).sum::<f64>())
        });
        Some(Self {
            px,
            push: push.collect(),
        })
    }

    /// Where it is exactly, from close by; how it lies there; how alike it is, up to 1.
    fn refined(&self, g: &Grey, mut p: DVec2, mut lie: DMat2) -> Option<(DVec2, DMat2, f64)> {
        let mut alike = 0.0;
        for round in 0..16 {
            let mut now: Vec<f32> = square()
                .map(|(x, y)| g.between(p + lie * dvec2(x, y)))
                .collect();
            even(&mut now)?;
            alike = now
                .iter()
                .zip(&self.px)
                .map(|(a, b)| f64::from(a * b))
                .sum();
            if round == 15 {
                break;
            }
            let mut d = [0.0; 6];
            for ((n, t), push) in now.iter().zip(&self.px).zip(&self.push) {
                let e = f64::from(n - t);
                for (to, v) in d.iter_mut().zip(push) {
                    *to += e * v;
                }
            }
            // The first look moved by that; so this one is moved back.
            let by = DMat2::from_cols(dvec2(1.0 + d[2], d[3]), dvec2(d[4], 1.0 + d[5]));
            if by.determinant() < 0.2 {
                return None;
            }
            let back = by.inverse();
            p += lie * (back * -dvec2(d[0], d[1]));
            lie *= back;
            if d[0].hypot(d[1]) < 0.003 {
                break;
            }
        }
        let size = lie.determinant();
        (p.is_finite() && (0.2..5.0).contains(&size)).then_some((p, lie, alike))
    }
}

fn square() -> impl Iterator<Item = (f64, f64)> {
    (-LOOK..=LOOK).flat_map(|y| (-LOOK..=LOOK).map(move |x| (x as f64, y as f64)))
}

/// About 0, and all squares together 1; how large they were. `None` if there is nothing to see.
fn even(px: &mut [f32]) -> Option<f64> {
    let mean = px.iter().sum::<f32>() / px.len() as f32;
    let all: f32 = px.iter().map(|v| (v - mean).powi(2)).sum();
    let size = all.sqrt();
    if size < 0.02 {
        return None;
    }
    px.iter_mut().for_each(|v| *v = (*v - mean) / size);
    Some(f64::from(size))
}

/// Good places to follow, the best first, none near those that are followed already.
fn corners(g: &Grey, taken: &[DVec2], want: usize) -> Vec<DVec2> {
    let (w, h) = (g.w as isize, g.h as isize);
    let slopes = par::map(g.h, |y| {
        let y = y as isize;
        (0..w)
            .map(|x| {
                let gx = g.at(x + 1, y) - g.at(x - 1, y);
                let gy = g.at(x, y + 1) - g.at(x, y - 1);
                [gx * gx, gx * gy, gy * gy]
            })
            .collect::<Vec<[f32; 3]>>()
    });
    const R: isize = 4;
    let rim = LOOK + 3;
    if w <= 2 * rim || h <= 2 * rim {
        return Vec::new();
    }
    // The smaller of the two ways in which it differs from what is beside it.
    let good = par::map(g.h, |y| {
        let y = y as isize;
        if y < rim || y >= h - rim {
            return vec![0.0; w as usize];
        }
        let columns: Vec<[f32; 3]> = (0..w as usize)
            .map(|x| {
                (y - R..=y + R).fold([0.0; 3], |s, j| {
                    let v = slopes[j as usize][x];
                    [s[0] + v[0], s[1] + v[1], s[2] + v[2]]
                })
            })
            .collect();
        (0..w)
            .map(|x| {
                if x < rim || x >= w - rim {
                    return 0.0;
                }
                let [a, b, c] = columns[(x - R) as usize..=(x + R) as usize]
                    .iter()
                    .fold([0.0; 3], |s, v| [s[0] + v[0], s[1] + v[1], s[2] + v[2]]);
                (a + c) / 2.0 - ((a - c).powi(2) / 4.0 + b * b).sqrt()
            })
            .collect::<Vec<f32>>()
    });
    let most = good.iter().flatten().fold(0f32, |m, v| m.max(*v));
    let least = (most * 0.002).max(0.002);
    let mut all = Vec::new();
    for y in rim..h - rim {
        for x in rim..w - rim {
            let v = good[y as usize][x as usize];
            let top = |i: isize, j: isize| good[(y + j) as usize][(x + i) as usize] <= v;
            if v > least && (-1..=1).all(|j| (-1..=1).all(|i| top(i, j))) {
                all.push((v, x, y));
            }
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.2, a.1).cmp(&(b.2, b.1))));
    // As evenly spread as there are good places: each square gets its best ones first.
    let apart = ((w * h) as f64 / GOAL as f64).sqrt() * 0.45;
    let cell = apart.max(4.0);
    let across = (g.w as f64 / cell) as usize + 1;
    let place = |p: DVec2| ((p.x / cell) as usize, (p.y / cell) as usize);
    let mut full: Vec<Vec<DVec2>> = vec![Vec::new(); across * ((g.h as f64 / cell) as usize + 1)];
    for p in taken {
        let (i, j) = place(*p);
        if let Some(c) = full.get_mut(j * across + i) {
            c.push(*p);
        }
    }
    // Large squares take turns, so that a rich wall does not leave the plain floor without any.
    let part = apart / 0.45 * 2.5;
    let parts = (g.w as f64 / part) as usize + 1;
    let square = |p: DVec2| (p.y / part) as usize * parts + (p.x / part) as usize;
    let mut turns: Vec<(usize, Vec<DVec2>)> =
        vec![(0, Vec::new()); parts * ((g.h as f64 / part) as usize + 1)];
    for p in taken {
        if let Some(t) = turns.get_mut(square(*p)) {
            t.0 += 1;
        }
    }
    for (_, x, y) in all.into_iter().rev() {
        let p = dvec2(x as f64 + 0.5, y as f64 + 0.5);
        turns[square(p)].1.push(p);
    }
    let mut out = Vec::new();
    let mut round = 0;
    while out.len() < want && turns.iter().any(|t| !t.1.is_empty()) {
        for (has, left) in &mut turns {
            while *has <= round && out.len() < want {
                let Some(p) = left.pop() else { break };
                let (i, j) = place(p);
                let near = (j.saturating_sub(1)..=j + 1).any(|j| {
                    (i.saturating_sub(1)..=(i + 1).min(across - 1)).any(|i| {
                        full.get(j * across + i)
                            .is_some_and(|c| c.iter().any(|q| q.distance(p) < cell))
                    })
                });
                if !near {
                    full[j * across + i].push(p);
                    out.push(p);
                    *has += 1;
                }
            }
        }
        round += 1;
    }
    out
}

struct Live {
    trail: Trail,
    look: Option<Look>,
    lie: DMat2,
    speed: DVec2,
}

/// Follows points through `count` pictures, all of one size.
pub fn follow<E>(
    count: usize,
    mut picture: impl FnMut(usize) -> Result<Grey, E>,
) -> Result<Vec<Trail>, E> {
    let mut done = Vec::new();
    let mut live: Vec<Live> = Vec::new();
    let mut before: Option<Tower> = None;
    for frame in 0..count {
        let now = Tower::new(picture(frame)?);
        if let Some(before) = &before {
            // What most points did is a better guess for the new ones than nothing.
            let mut moved: Vec<DVec2> = live.iter().map(|l| l.speed).collect();
            let usual = middle(&mut moved);
            let next = par::map(live.len(), |i| {
                let l = &live[i];
                let p = *l.trail.at.last()?;
                let speed = if l.trail.at.len() > 1 { l.speed } else { usual };
                let q = [p + speed, p]
                    .into_iter()
                    .find_map(|guess| {
                        let q = found(before, &now, p, guess)?;
                        // Looked for backwards it must be where it came from.
                        let back = found(&now, before, q, p + (q - p) * 0.0)?;
                        (back.distance(p) < 0.6).then_some(q)
                    })
                    .filter(|q| now.holds(*q, 3.0))?;
                // How it looked at first says where it is exactly.
                let fine = l.look.as_ref().and_then(|k| {
                    let (r, lie, alike) = k.refined(&now.0[0], q, l.lie)?;
                    (alike > 0.85 && r.distance(q) < 1.5).then_some((r, lie))
                });
                Some((q, fine))
            });
            let mut still = Vec::with_capacity(live.len());
            for (mut l, next) in live.into_iter().zip(next) {
                let Some((q, fine)) = next else {
                    done.push(l.trail);
                    continue;
                };
                let at = match fine {
                    Some((r, lie)) => {
                        l.lie = lie;
                        r
                    }
                    None => {
                        // It looks too different by now: from here on it is compared with this.
                        l.look = Look::new(&now.0[0], q);
                        l.lie = DMat2::IDENTITY;
                        q
                    }
                };
                l.speed = at - l.trail.at[l.trail.at.len() - 1];
                l.trail.at.push(at);
                still.push(l);
            }
            live = apart(still, &mut done);
        }
        if frame + 1 < count && (frame % 5 == 0 || live.len() < GOAL / 2) && live.len() < GOAL {
            let taken: Vec<DVec2> = live
                .iter()
                .map(|l| l.trail.at[l.trail.at.len() - 1])
                .collect();
            let new = corners(&now.0[0], &taken, GOAL - live.len());
            live.extend(new.into_iter().map(|p| Live {
                trail: Trail {
                    first: frame,
                    at: vec![p],
                },
                look: Look::new(&now.0[0], p),
                lie: DMat2::IDENTITY,
                speed: DVec2::ZERO,
            }));
        }
        before = Some(now);
    }
    done.extend(live.into_iter().map(|l| l.trail));
    done.retain(|t| t.at.len() >= 3);
    Ok(done)
}

/// Points that have run into one another are one: the older stays.
fn apart(mut live: Vec<Live>, done: &mut Vec<Trail>) -> Vec<Live> {
    live.sort_by_key(|l| l.trail.first);
    let mut seen: std::collections::HashMap<(i64, i64), Vec<DVec2>> = Default::default();
    let mut out = Vec::with_capacity(live.len());
    for l in live {
        let p = l.trail.at[l.trail.at.len() - 1];
        let (i, j) = ((p.x / 4.0) as i64, (p.y / 4.0) as i64);
        let near = (i - 1..=i + 1).any(|i| {
            (j - 1..=j + 1).any(|j| {
                seen.get(&(i, j))
                    .is_some_and(|c| c.iter().any(|q| q.distance(p) < 3.0))
            })
        });
        if near {
            done.push(l.trail);
            continue;
        }
        seen.entry((i, j)).or_default().push(p);
        out.push(l);
    }
    out
}

fn middle(all: &mut [DVec2]) -> DVec2 {
    if all.is_empty() {
        return DVec2::ZERO;
    }
    let k = all.len() / 2;
    all.sort_by(|a, b| a.x.total_cmp(&b.x));
    let x = all[k].x;
    all.sort_by(|a, b| a.y.total_cmp(&b.y));
    dvec2(x, all[k].y)
}

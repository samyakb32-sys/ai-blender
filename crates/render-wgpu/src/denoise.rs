//! Takes the noise out of traced pictures.
//!
//! Every pixel becomes a mean of those around it that look alike: their small surroundings
//! differ no more than noise explains, and so do the colour and slope of the surface
//! (non-local means with features, Rousselle et al. 2013). Light is filtered apart from the
//! surface's colour, so pictures on things stay sharp. The samples come in two halves; how
//! much a pixel of one half counts is decided by the other, so noise cannot vouch for itself.

use glam::Vec3;

use crate::par;
use crate::shine::paths::{blurred, Known, Picture};

/// Pixels looked at to each side, and compared around each.
const REACH: isize = 7;
const AROUND: usize = 2;
/// Differences beyond noise that still count as alike: of light, as a share of its noise; of
/// surface colour and of the direction it faces.
const LIGHT: f32 = 0.6;
const COLOR: f32 = 0.06;
const FACING: f32 = 0.2;
/// Where no path met anything, this share of what counts has to be from where some did.
const FILLED: f32 = 0.02;
/// Rows done at a time.
const BAND: usize = 16;

/// The picture without its noise, before tone mapping. `None` where nothing was met.
pub fn clean(p: &Picture) -> Vec<Option<Vec3>> {
    let [w, h] = p.size;
    let known: Vec<Known> = par::map(p.pixels.len(), |i| p.pixels[i].known());
    let tint = tints(&known, w, h);
    let all = w * h;
    let mut light: [Vec<Vec3>; 2] = [0, 1].map(|k| par::map(all, |i| known[i].light[k] / tint[i]));
    let off = par::map(all, |i| known[i].off / (tint[i] * tint[i]));
    // Points spread evenly are less far off than chance would have them: by how much, the two
    // halves tell.
    let apart = par::map(all, |i| (light[0][i] - light[1][i]).length_squared() * 0.5);
    let apart = blurred(&apart, w, h, 4);
    let meant = blurred(&par::map(all, |i| off[i].element_sum()), w, h, 4);
    let mut off = par::map(all, |i| {
        off[i] * (apart[i] / meant[i].max(1e-12)).clamp(0.02, 2.0)
    });
    calm(&mut light, &mut off, w, h);
    let smooth = [0, 1, 2].map(|c| blurred(&par::map(all, |i| off[i][c]), w, h, 1));
    let off = par::map(all, |i| {
        off[i].max(Vec3::from_array([0, 1, 2].map(|c| smooth[c][i])) * 0.7)
    });
    let sheets = Sheets::new(&known, &light, &off, [w, h]);
    let bands = par::map(h.div_ceil(BAND), |b| {
        band(&sheets, b * BAND..((b + 1) * BAND).min(h))
    });
    let mut out = par::map(all, |i| bands[i / (BAND * w)][i % (BAND * w)]);
    if let Some(over) = spread(p, &known, &tint, &out) {
        for (c, more) in out.iter_mut().zip(over) {
            *c = c.map(|c| c + more);
        }
    }
    par::map(all, |i| out[i].map(|c| c * tint[i]))
}

fn sqrt(v: Vec3) -> Vec3 {
    Vec3::from_array(v.to_array().map(f32::sqrt))
}

/// How far two colours or directions are apart beyond what chance explains.
fn gap(a: Vec3, b: Vec3, off: Vec3, width: f32) -> f32 {
    let d = a - b;
    let d = (d * d - off).max(Vec3::ZERO).element_sum();
    d / (width * width + off.element_sum() * 0.5)
}

/// Colours of the surfaces. Seen through glass they are as noisy as the light: a mean of
/// those around then, as light is multiplied by them in the end.
fn tints(known: &[Known], w: usize, h: usize) -> Vec<Vec3> {
    const LEAST: Vec3 = Vec3::splat(0.03);
    const R: usize = 4;
    par::map(h, |y| {
        let one = |x: usize| {
            let k = &known[y * w + x];
            let own = k.albedo.max(LEAST);
            let noise = if k.empty {
                // Next to blurred things it may have missed them only by chance.
                let near = |i: usize| i.saturating_sub(R)..i + R + 1;
                near(y)
                    .step_by(R)
                    .flat_map(|b| near(x).step_by(R).map(move |a| (a, b)))
                    .filter(|(a, b)| *a < w && *b < h)
                    .map(|(a, b)| known[b * w + a].albedo_off.element_sum())
                    .fold(0.0, f32::max)
            } else {
                k.albedo_off.element_sum()
            };
            // By a hundredth of a step of grey: nothing to gain.
            let share = (noise / 1e-4 - 0.5).clamp(0.0, 1.0);
            if share == 0.0 {
                return own;
            }
            let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
            for b in y.saturating_sub(R)..(y + R + 1).min(h) {
                for q in &known[b * w + x.saturating_sub(R)..b * w + (x + R + 1).min(w)] {
                    let c = gap(
                        sqrt(k.albedo),
                        sqrt(q.albedo),
                        k.albedo_off + q.albedo_off,
                        COLOR,
                    );
                    let f = gap(k.normal, q.normal, k.normal_off + q.normal_off, FACING);
                    let g = (-c.max(f)).exp();
                    sum += q.albedo * g;
                    weight += g;
                }
            }
            own.lerp((sum / weight).max(LEAST), share)
        };
        (0..w).map(one).collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Light that came in a few far too bright paths, shared out over the surface around each: as dots
/// it would only be noise, and without it things lit by a small bright spot would be too dark.
/// `clean`: the other light, without its noise.
fn spread(
    p: &Picture,
    known: &[Known],
    tint: &[Vec3],
    clean: &[Option<Vec3>],
) -> Option<Vec<Vec3>> {
    let [w, h] = p.size;
    if known.iter().all(|k| k.over == Vec3::ZERO) {
        return None;
    }
    /// What there is to tell surfaces apart by.
    #[derive(Clone, Copy, Default)]
    struct Place {
        normal: Vec3,
        at: Vec3,
        /// How far from its plane another place may be to count as the same surface.
        thick: f32,
        /// How bright it is, as a power of e.
        bright: f32,
        /// One surface, not an edge between two.
        whole: bool,
    }
    let eye = p.eye.as_vec3();
    let places = par::map(w * h, |i| {
        let k = &known[i];
        let light = clean[i].unwrap_or(Vec3::ZERO).element_sum() / 3.0;
        Place {
            normal: k.normal.normalize_or_zero(),
            at: k.at,
            thick: (0.01 * k.at.distance(eye)).max(1e-9),
            bright: (light + 0.02).ln(),
            whole: !k.empty && k.normal.length() > 0.95,
        }
    });
    // The mean of what `like` says of those around, `step` apart.
    let around = |light: &[Vec3], i: usize, step: usize, like: &dyn Fn(&Place) -> f32| {
        let (x, y) = (i % w, i / w);
        let (mut sum, mut weight) = (Vec3::ZERO, 0.0);
        for (b, up) in [1.0, 4.0, 6.0, 4.0, 1.0].into_iter().enumerate() {
            let v = y + b * step;
            if v < 2 * step || v >= h + 2 * step {
                continue;
            }
            for (a, side) in [1.0, 4.0, 6.0, 4.0, 1.0].into_iter().enumerate() {
                let u = x + a * step;
                if u < 2 * step || u >= w + 2 * step {
                    continue;
                }
                let j = (v - 2 * step) * w + u - 2 * step;
                if places[j].whole {
                    let g = up * side * like(&places[j]);
                    sum += light[j] * g;
                    weight += g;
                }
            }
        }
        (weight > 0.0).then(|| sum / weight)
    };
    let mut light = par::map(w * h, |i| known[i].over / tint[i]);
    // Each round looks twice as far (Dammertz et al. 2010).
    for step in [1, 2, 4, 8, 16] {
        light = par::map(w * h, |i| {
            let p = &places[i];
            if !p.whole {
                return light[i];
            }
            let like = |q: &Place| {
                let off = (q.at - p.at).dot(p.normal) / p.thick;
                let (off, step) = (off * off, q.bright - p.bright);
                p.normal.dot(q.normal).max(0.0).powi(8) * (-off - step * step).exp()
            };
            around(&light, i, step, &like).unwrap_or(light[i])
        });
    }
    // Edges are as what is beside them.
    Some(par::map(w * h, |i| {
        if places[i].whole {
            return light[i];
        }
        around(&light, i, 1, &|_| 1.0).unwrap_or(Vec3::ZERO)
    }))
}

/// Single pixels far brighter than all around them are chance finds: to the level of those.
fn calm(light: &mut [Vec<Vec3>; 2], off: &mut [Vec3], w: usize, h: usize) {
    let mean = par::map(w * h, |i| (light[0][i] + light[1][i]).element_sum() / 6.0);
    let less = |i: usize, off: Vec3| {
        let (x, y) = (i % w, i / w);
        let mut most = 0.0f32;
        for b in y.saturating_sub(1)..(y + 2).min(h) {
            for a in x.saturating_sub(1)..(x + 2).min(w) {
                if (a, b) != (x, y) {
                    most = most.max(mean[b * w + a]);
                }
            }
        }
        let limit = most * 1.5 + 0.02;
        let unsure = off.element_sum() / 3.0 > (0.15 * mean[i]).powi(2);
        (mean[i] > limit && unsure).then(|| limit / mean[i])
    };
    let [a, b] = light;
    let rows = a.chunks_mut(w).zip(b.chunks_mut(w)).zip(off.chunks_mut(w));
    let mut rows: Vec<_> = rows.enumerate().collect();
    par::for_each(&mut rows, |(y, ((a, b), off))| {
        for x in 0..w {
            if let Some(k) = less(*y * w + x, off[x]) {
                a[x] *= k;
                b[x] *= k;
                off[x] *= k * k;
            }
        }
    });
}

/// One number per pixel for each of three channels.
type Planes = [Vec<f32>; 3];

fn planes(w: usize, h: usize, of: impl Fn(usize) -> Vec3 + Sync) -> Planes {
    let mut out = [0, 1, 2].map(|_| vec![0.0; w * h]);
    let [a, b, c] = &mut out;
    let rows = a.chunks_mut(w).zip(b.chunks_mut(w)).zip(c.chunks_mut(w));
    let mut rows: Vec<_> = rows.enumerate().collect();
    par::for_each(&mut rows, |(y, ((a, b), c))| {
        for x in 0..w {
            let v = of(*y * w + x);
            (a[x], b[x], c[x]) = (v.x, v.y, v.z);
        }
    });
    out
}

/// What is compared, laid out so that many pixels are done at once.
struct Sheets<'a> {
    w: usize,
    h: usize,
    /// Roots of the surfaces' colours and where they face, and how far off each is.
    paint: Planes,
    paint_off: Planes,
    normal: Planes,
    normal_off: Planes,
    /// 1 where something was met.
    solid: Vec<f32>,
    light: [Planes; 2],
    off: Planes,
    whole: &'a [Vec<Vec3>; 2],
}

impl<'a> Sheets<'a> {
    fn new(
        known: &[Known],
        light: &'a [Vec<Vec3>; 2],
        off: &[Vec3],
        [w, h]: [usize; 2],
    ) -> Sheets<'a> {
        Sheets {
            w,
            h,
            paint: planes(w, h, |i| sqrt(known[i].albedo)),
            paint_off: planes(w, h, |i| known[i].albedo_off),
            normal: planes(w, h, |i| known[i].normal),
            normal_off: planes(w, h, |i| known[i].normal_off),
            solid: known.iter().map(|k| f32::from(!k.empty)).collect(),
            light: [0, 1].map(|k| planes(w, h, |i| light[k][i])),
            off: planes(w, h, |i| off[i]),
            whole: light,
        }
    }
}

/// The three channels of `n` pixels from `from` on.
fn piece(p: &Planes, from: usize, n: usize) -> [&[f32]; 3] {
    [0, 1, 2].map(|c| &p[c][from..from + n])
}

/// [`gap`] of the pixels from `i` on to those from `j` on.
#[inline(always)]
fn gaps(out: &mut [f32], (v, off): (&Planes, &Planes), i: usize, j: usize, width: f32) {
    let n = out.len();
    let [a0, a1, a2] = piece(v, i, n);
    let [b0, b1, b2] = piece(v, j, n);
    let [p0, p1, p2] = piece(off, i, n);
    let [q0, q1, q2] = piece(off, j, n);
    for x in 0..n {
        let o = [p0[x] + q0[x], p1[x] + q1[x], p2[x] + q2[x]];
        let d = [a0[x] - b0[x], a1[x] - b1[x], a2[x] - b2[x]];
        let beyond = |k: usize| most(d[k] * d[k] - o[k], 0.0);
        let all = o[0] + o[1] + o[2];
        out[x] = (beyond(0) + beyond(1) + beyond(2)) / (width * width + all * 0.5);
    }
}

/// How far apart the light is of the pixels from `i` on and those from `j` on, beyond noise.
#[inline(always)]
fn lights(out: &mut [f32], light: &Planes, off: &Planes, i: usize, j: usize) {
    let n = out.len();
    let [a0, a1, a2] = piece(light, i, n);
    let [b0, b1, b2] = piece(light, j, n);
    let [p0, p1, p2] = piece(off, i, n);
    let [q0, q1, q2] = piece(off, j, n);
    let one = |a: f32, b: f32, p: f32, q: f32| {
        let d = a - b;
        (d * d - (p + least(p, q))) / (1e-5 + (p + q) * (LIGHT * LIGHT))
    };
    for x in 0..n {
        let d = one(a0[x], b0[x], p0[x], q0[x])
            + one(a1[x], b1[x], p1[x], q1[x])
            + one(a2[x], b2[x], p2[x], q2[x]);
        out[x] = least(d / 3.0, NEVER);
    }
}

// As the processor does it, for numbers that are numbers.
#[inline(always)]
fn most(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

#[inline(always)]
fn least(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

/// e to the power of `-d`, for `d` from 0 to 12: to seven digits or so, without branches.
#[inline(always)]
fn fade(d: f32) -> f32 {
    /// Adding this leaves the whole part in the last digits.
    const SHIFT: f32 = 12_582_912.0;
    let y = d * -std::f32::consts::LOG2_E;
    let whole = y + SHIFT;
    let r = (y - (whole - SHIFT)) * std::f32::consts::LN_2;
    let p = 1.0
        + r * (1.0
            + r * (0.5 + r * (1.0 / 6.0 + r * (1.0 / 24.0 + r * (1.0 / 120.0 + r / 720.0)))));
    let two = (whole.to_bits() << 23).wrapping_add(1.0f32.to_bits());
    p * f32::from_bits(two)
}

/// Stands for "not alike at all".
const NEVER: f32 = 60.0;

fn band(s: &Sheets, rows: std::ops::Range<usize>) -> Vec<Option<Vec3>> {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2")]
        fn wide(s: &Sheets, rows: std::ops::Range<usize>) -> Vec<Option<Vec3>> {
            band_of(s, rows)
        }
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: this processor has what the function is compiled for. Its steps are the
            // same, eight numbers at a time.
            #[allow(unsafe_code)]
            return unsafe { wide(s, rows) };
        }
    }
    band_of(s, rows)
}

#[inline(always)]
fn band_of(s: &Sheets, rows: std::ops::Range<usize>) -> Vec<Option<Vec3>> {
    let (w, h) = (s.w, s.h);
    let from = rows.start.saturating_sub(AROUND);
    let to = (rows.end + AROUND).min(h);
    let n = rows.len() * w;
    let none = || [0, 1, 2].map(|_| vec![0.0f32; n]);
    let mut sum = [none(), none()];
    let mut weight = [vec![0.0f32; n], vec![0.0f32; n]];
    // How much of it is from where something was met.
    let mut solid = vec![0.0f32; n];
    let mut far = vec![0.0f32; w];
    let mut lines = vec![0.0f32; (to - from) * w];
    let mut column = vec![0.0f32; w];
    let mut other = vec![0.0f32; n];
    let mut face = vec![0.0f32; w];
    for dy in -REACH..=REACH {
        for dx in -REACH..=REACH {
            if dx * dx + dy * dy > REACH * REACH + 2 {
                continue;
            }
            // The pixels of a row whose partner is in the picture, and the first partner.
            let left = (-dx).max(0) as usize;
            let right = w.saturating_sub(dx.max(0) as usize);
            if left >= right {
                continue;
            }
            let across = right - left;
            let partner = |y: usize| {
                let b = y as isize + dy;
                let inside = b >= 0 && b < h as isize;
                inside.then(|| b as usize * w + (left as isize + dx) as usize)
            };
            // How far apart the surfaces are.
            for y in rows.clone() {
                let Some(j) = partner(y) else { continue };
                let i = y * w + left;
                let at = (y - rows.start) * w + left;
                let other = &mut other[at..at + across];
                let face = &mut face[..across];
                gaps(other, (&s.paint, &s.paint_off), i, j, COLOR);
                gaps(face, (&s.normal, &s.normal_off), i, j, FACING);
                let (a, b) = (&s.solid[i..i + across], &s.solid[j..j + across]);
                for x in 0..across {
                    // Where nothing was met on either side they are alike.
                    let met = most(a[x], b[x]);
                    other[x] = most(other[x], face[x]) * met;
                }
            }
            for half in 0..2 {
                let judge = &s.light[1 - half];
                for y in from..to {
                    far.fill(0.0);
                    if let Some(j) = partner(y) {
                        lights(&mut far[left..right], judge, &s.off, y * w + left, j);
                    }
                    let at = (y - from) * w;
                    blurred_row(&far, &mut lines[at..at + w]);
                }
                for y in rows.clone() {
                    let Some(j) = partner(y) else { continue };
                    let (a, b) = (y.saturating_sub(AROUND).max(from), (y + AROUND + 1).min(to));
                    column.fill(0.0);
                    for l in lines[(a - from) * w..(b - from) * w].chunks_exact(w) {
                        column.iter_mut().zip(l).for_each(|(c, v)| *c += v);
                    }
                    let k = 1.0 / (b - a) as f32;
                    let at = (y - rows.start) * w + left;
                    let [r, g, b] = &mut sum[half];
                    let (r, g, b) = (
                        &mut r[at..at + across],
                        &mut g[at..at + across],
                        &mut b[at..at + across],
                    );
                    let weight = &mut weight[half][at..at + across];
                    let solid = &mut solid[at..at + across];
                    let (column, other) = (&column[left..right], &other[at..at + across]);
                    let [lr, lg, lb] = piece(&s.light[half], j, across);
                    let there = &s.solid[j..j + across];
                    for x in 0..across {
                        let d = most(most(column[x] * k, other[x]), 0.0);
                        let c = if d < 12.0 { fade(least(d, 12.0)) } else { 0.0 };
                        r[x] += lr[x] * c;
                        g[x] += lg[x] * c;
                        b[x] += lb[x] * c;
                        weight[x] += c;
                        solid[x] += there[x] * c;
                    }
                }
            }
        }
    }
    (0..n)
        .map(|at| {
            let i = rows.start * w + at;
            let one = |half: usize| {
                if weight[half][at] > 0.0 {
                    Vec3::from_array([0, 1, 2].map(|c| sum[half][c][at])) / weight[half][at]
                } else {
                    s.whole[half][i]
                }
            };
            // Nothing met, but by chance: what is all around was.
            let all = weight[0][at] + weight[1][at];
            let there = s.solid[i] > 0.0 || solid[at] > FILLED * all.max(1.0);
            there.then(|| (one(0) + one(1)) * 0.5)
        })
        .collect()
}

/// Means of [`AROUND`] to each side along a row.
#[inline(always)]
fn blurred_row(v: &[f32], out: &mut [f32]) {
    const N: usize = 2 * AROUND + 1;
    let w = v.len();
    for x in (0..w.min(AROUND)).chain(w.saturating_sub(AROUND).max(AROUND)..w) {
        let near = &v[x.saturating_sub(AROUND)..(x + AROUND + 1).min(w)];
        out[x] = near.iter().sum::<f32>() / near.len() as f32;
    }
    if w >= N {
        let out = &mut out[AROUND..w - AROUND];
        let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|k| &v[k..k + w - N + 1]);
        for x in 0..w - N + 1 {
            out[x] = (a[x] + b[x] + c[x] + d[x] + e[x]) * (1.0 / N as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shine::paths::tests::noisy;

    #[test]
    fn far_too_bright_paths_are_shared_out() {
        let light = |much: f32| -> Vec<f32> {
            let p = crate::shine::paths::tests::flash([101, 101], 0.5, much);
            clean(&p).iter().map(|c| c.unwrap().x).collect()
        };
        assert!(light(0.0).iter().all(|c| (c - 0.5).abs() < 1e-3));
        let lit = light(400.0);
        // Nothing of it is lost (the picture's border turns some back), and no dot is left.
        let more: f32 = lit.iter().map(|c| c - 0.5).sum();
        assert!((more - 100.0).abs() < 12.0, "{more}");
        let most = lit.iter().fold(0.0f32, |a, c| a.max(*c));
        assert!(most < 0.55, "{most}");
    }

    #[test]
    fn fading_is_what_it_should_be() {
        for i in 0..12_000 {
            let d = i as f32 / 1000.0;
            let off = fade(d) / (-d).exp() - 1.0;
            assert!(off.abs() < 1e-5, "{d}: {off}");
        }
    }

    /// Noise goes, an edge in the surface's colour and one in the light stay.
    #[test]
    fn noise_goes_and_edges_stay() {
        let (w, h) = (48, 32);
        let truth = |x: usize, y: usize| {
            let paint = if x < 24 { 0.8 } else { 0.2 };
            let light = if y < 16 { 1.0 } else { 0.25 };
            (paint, light)
        };
        let p = noisy([w, h], 32, truth);
        let clean = clean(&p);
        let known: Vec<Vec3> = (p.pixels.iter())
            .map(|p| (p.known().light[0] + p.known().light[1]) * 0.5)
            .collect();
        let off = |v: &dyn Fn(usize) -> Vec3| {
            let sum: f32 = (0..w * h)
                .map(|i| {
                    let (paint, light) = truth(i % w, i / w);
                    (v(i).x / (paint * light) - 1.0).powi(2)
                })
                .sum();
            (sum / (w * h) as f32).sqrt()
        };
        let before = off(&|i| known[i]);
        let after = off(&|i| clean[i].unwrap());
        assert!(before > 0.1, "{before}");
        assert!(after < before * 0.5, "{before} to {after}");
    }
}

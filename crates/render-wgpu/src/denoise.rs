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
    let known: Vec<Known> = p.pixels.iter().map(|p| p.known()).collect();
    let tint = tints(&known, w, h);
    let mut light: [Vec<Vec3>; 2] = [0, 1].map(|i| {
        known
            .iter()
            .zip(&tint)
            .map(|(k, t)| k.light[i] / *t)
            .collect()
    });
    let mut off: Vec<Vec3> = known
        .iter()
        .zip(&tint)
        .map(|(k, t)| k.off / (*t * *t))
        .collect();
    // Points spread evenly are less far off than chance would have them: by how much, the two
    // halves tell.
    let apart: Vec<f32> = (light[0].iter().zip(&light[1]))
        .map(|(a, b)| (*a - *b).length_squared() * 0.5)
        .collect();
    let apart = blurred(&apart, w, h, 4);
    let meant = blurred(
        &off.iter().map(|v| v.element_sum()).collect::<Vec<_>>(),
        w,
        h,
        4,
    );
    for (v, (a, m)) in off.iter_mut().zip(apart.iter().zip(&meant)) {
        *v *= (a / m.max(1e-12)).clamp(0.02, 2.0);
    }
    calm(&mut light, &mut off, w, h);
    let smooth = [0, 1, 2].map(|c| {
        let v: Vec<f32> = off.iter().map(|v| v[c]).collect();
        blurred(&v, w, h, 1)
    });
    let off: Vec<Vec3> = (0..w * h)
        .map(|i| off[i].max(Vec3::from_array([0, 1, 2].map(|c| smooth[c][i])) * 0.7))
        .collect();
    let bands = par::map(h.div_ceil(BAND), |b| {
        let rows = b * BAND..((b + 1) * BAND).min(h);
        band(&known, &light, &off, [w, h], rows)
    });
    let light = bands.into_iter().flatten();
    (light.zip(&tint)).map(|(c, t)| c.map(|c| c * *t)).collect()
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

/// Single pixels far brighter than all around them are chance finds: to the level of those.
fn calm(light: &mut [Vec<Vec3>; 2], off: &mut [Vec3], w: usize, h: usize) {
    let mean: Vec<f32> = (light[0].iter().zip(&light[1]))
        .map(|(a, b)| (*a + *b).element_sum() / 6.0)
        .collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut most = 0.0f32;
            for b in y.saturating_sub(1)..(y + 2).min(h) {
                for a in x.saturating_sub(1)..(x + 2).min(w) {
                    if (a, b) != (x, y) {
                        most = most.max(mean[b * w + a]);
                    }
                }
            }
            let limit = most * 1.5 + 0.02;
            let unsure = off[i].element_sum() / 3.0 > (0.15 * mean[i]).powi(2);
            if mean[i] > limit && unsure {
                let k = limit / mean[i];
                light[0][i] *= k;
                light[1][i] *= k;
                off[i] *= k * k;
            }
        }
    }
}

fn band(
    known: &[Known],
    light: &[Vec<Vec3>; 2],
    off: &[Vec3],
    [w, h]: [usize; 2],
    rows: std::ops::Range<usize>,
) -> Vec<Option<Vec3>> {
    let from = rows.start.saturating_sub(AROUND);
    let to = (rows.end + AROUND).min(h);
    let n = rows.len() * w;
    let mut sum = [vec![Vec3::ZERO; n], vec![Vec3::ZERO; n]];
    let mut weight = [vec![0.0f32; n], vec![0.0f32; n]];
    // How much of it is from where something was met.
    let mut solid = vec![0.0f32; n];
    let mut far = vec![0.0f32; (to - from) * w];
    let mut column = vec![0.0f32; w];
    let mut other = vec![0.0f32; n];
    /// Stands for "not alike at all".
    const NEVER: f32 = 60.0;
    for dy in -REACH..=REACH {
        for dx in -REACH..=REACH {
            if dx * dx + dy * dy > REACH * REACH + 2 {
                continue;
            }
            let place = |x: usize, y: usize| {
                let (a, b) = (x as isize + dx, y as isize + dy);
                let inside = a >= 0 && b >= 0 && a < w as isize && b < h as isize;
                inside.then(|| b as usize * w + a as usize)
            };
            // How far apart the surfaces are.
            for y in rows.clone() {
                for x in 0..w {
                    let i = y * w + x;
                    let k = &known[i];
                    other[(y - rows.start) * w + x] = match place(x, y).map(|j| &known[j]) {
                        Some(q) if q.empty && k.empty => 0.0,
                        Some(q) => {
                            let c = gap(
                                sqrt(k.albedo),
                                sqrt(q.albedo),
                                k.albedo_off + q.albedo_off,
                                COLOR,
                            );
                            let f = gap(k.normal, q.normal, k.normal_off + q.normal_off, FACING);
                            c.max(f)
                        }
                        None => NEVER,
                    };
                }
            }
            for half in 0..2 {
                let judge = &light[1 - half];
                for y in from..to {
                    let row = &mut far[(y - from) * w..(y - from + 1) * w];
                    for (x, f) in row.iter_mut().enumerate() {
                        let i = y * w + x;
                        *f = match place(x, y) {
                            Some(j) => {
                                let (a, b) = (off[i], off[j]);
                                let d = judge[i] - judge[j];
                                let d = d * d - (a + a.min(b));
                                let d = d / (Vec3::splat(1e-5) + (a + b) * (LIGHT * LIGHT));
                                (d.element_sum() / 3.0).min(NEVER)
                            }
                            None => 0.0,
                        };
                    }
                }
                // Means over the small surroundings: rows first, then down the columns.
                column.fill(0.0);
                let mut lines = Vec::with_capacity(to - from);
                for y in from..to {
                    let row = &far[(y - from) * w..(y - from + 1) * w];
                    lines.push(blurred_row(row, AROUND));
                }
                for y in rows.clone() {
                    let (a, b) = (y.saturating_sub(AROUND).max(from), (y + AROUND + 1).min(to));
                    column.fill(0.0);
                    for l in &lines[a - from..b - from] {
                        column.iter_mut().zip(l).for_each(|(c, v)| *c += v);
                    }
                    let k = 1.0 / (b - a) as f32;
                    for (x, c) in column.iter().enumerate() {
                        let at = (y - rows.start) * w + x;
                        let d = (c * k).max(other[at]).max(0.0);
                        if d < 12.0 {
                            if let Some(j) = place(x, y) {
                                let g = (-d).exp();
                                sum[half][at] += light[half][j] * g;
                                weight[half][at] += g;
                                if !known[j].empty {
                                    solid[at] += g;
                                }
                            }
                        }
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
                    sum[half][at] / weight[half][at]
                } else {
                    light[half][i]
                }
            };
            // Nothing met, but by chance: what is all around was.
            let all = weight[0][at] + weight[1][at];
            let there = !known[i].empty || solid[at] > FILLED * all.max(1.0);
            there.then(|| (one(0) + one(1)) * 0.5)
        })
        .collect()
}

fn blurred_row(v: &[f32], r: usize) -> Vec<f32> {
    let w = v.len();
    let mut sum: f32 = v[..r.min(w)].iter().sum();
    (0..w)
        .map(|x| {
            if x + r < w {
                sum += v[x + r];
            }
            if x > r {
                sum -= v[x - r - 1];
            }
            sum / ((x + r).min(w - 1) + 1 - x.saturating_sub(r)) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shine::paths::tests::noisy;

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

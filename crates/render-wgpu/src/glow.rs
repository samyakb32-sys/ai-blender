//! Glow: a soft halo around bright emissive objects, added to the finished colour image.
//!
//! The halo comes from the emissive colour of the materials, which the 8-bit image has
//! already clipped, wherever the object is visible. It is blurred at three widths (a tight
//! core, a halo and a faint veil) that scale with the image, at half resolution, and added
//! in linear light so that it never clips. Object IDs and depth are untouched.

use engine3d_runtime::Tonemap;
use glam::{Mat3, Vec3};

use crate::output::{srgb_level, srgb_lut, Readback};

/// Width (Gaussian sigma, as a fraction of the image height) and strength of each layer.
const LAYERS: [(f32, f32); 3] = [(0.004, 0.35), (0.014, 0.25), (0.05, 0.12)];

/// Brightest emission the halo follows, so a very bright light does not wash out the picture.
const MAX_EMISSION: f32 = 16.0;

/// The brightness (peak channel, exposed) a tone mapper shows as each 8-bit level: its grey
/// curve in shader.wgsl, inverted.
fn exposed_lut(tonemap: Tonemap) -> Vec<f32> {
    srgb_lut()
        .into_iter()
        .map(|shown| exposed(tonemap, shown))
        .collect()
}

/// What a tone mapper shows (linear) for a grey of brightness `x`.
pub fn shown(tonemap: Tonemap, x: f32) -> f32 {
    match tonemap {
        Tonemap::Standard => x.min(1.0),
        Tonemap::Wide => engine3d_runtime::wide(x),
        Tonemap::Aces => (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14),
        Tonemap::Neutral => {
            if x < 0.08 {
                return 6.25 * x * x;
            }
            let (x, start, d) = (x - 0.04, 0.76, 0.24);
            if x < start {
                x
            } else {
                1.0 - d * d / (x + d - start)
            }
        }
        Tonemap::Agx => {
            // `agx` in shader.wgsl; a grey stays as it is when the channels are mixed.
            let x = x.max(1e-10).log2() + 2.834804;
            let (sign, reach, bend) = if x < 0.0 {
                (-1.0, 0.90087, 1.694996)
            } else {
                (1.0, 0.125124, 1.397062)
            };
            let u = 0.036154 * x.abs();
            let y: f32 = 0.90087 + sign * u / (1.0 + (u / reach).powf(bend)).powf(1.0 / bend);
            y.max(0.0).powf(19.092594).min(1.0)
        }
    }
}

/// What a tone mapper shows (linear) for a colour: `tone_mapped` in shader.wgsl.
pub fn displayed(tonemap: Tonemap, c: Vec3) -> Vec3 {
    let c = c.max(Vec3::ZERO);
    let each = |c: Vec3| Vec3::from_array(c.to_array().map(|x| shown(tonemap, x)));
    let out = match tonemap {
        Tonemap::Standard | Tonemap::Aces | Tonemap::Wide => each(c),
        Tonemap::Neutral => {
            let (start, desat) = (0.76, 0.15);
            let x = c.min_element();
            let c = c - if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
            let peak = c.max_element();
            if peak < start {
                c
            } else {
                let d = 1.0 - start;
                let new = 1.0 - d * d / (peak + d - start);
                let g = 1.0 - 1.0 / (desat * (peak - new) + 1.0);
                (c * (new / peak)).lerp(Vec3::splat(new), g)
            }
        }
        Tonemap::Agx => {
            let inset = Mat3::from_cols_array(&[
                0.550072, 0.130886, 0.097774, 0.350751, 0.742883, 0.194801, 0.099177, 0.126231,
                0.707425,
            ]);
            let outset = Mat3::from_cols_array(&[
                1.934331, -0.268404, -0.198292, -0.781215, 1.336024, -0.286134, -0.153116,
                -0.067620, 1.484426,
            ]);
            outset * each(inset * c)
        }
    };
    out.clamp(Vec3::ZERO, Vec3::ONE)
}

/// The inverse of [`shown`]. The curves rise; the top stands for everything above.
pub fn exposed(tonemap: Tonemap, level: f32) -> f32 {
    let (mut lo, mut hi) = (0.0, MAX_EMISSION);
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        if shown(tonemap, mid) < level {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

/// Emitted light on a grid of half the output resolution.
pub struct Source {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[f32; 3]>,
}

/// Brightness that shows as nearly white: AgX still tells brighter colours apart there.
fn white(tonemap: Tonemap) -> f32 {
    match tonemap {
        Tonemap::Aces => 2.0,
        Tonemap::Neutral | Tonemap::Standard | Tonemap::Wide => 1.0,
        Tonemap::Agx => 4.0,
    }
}

/// As [`source`], from the light of a finished picture: that of blurred lamps is spread already.
pub fn spread(light: &[Option<glam::Vec3>], rw: usize, tonemap: Tonemap) -> Option<Source> {
    let rh = light.len() / rw;
    let (w, h) = (rw.div_ceil(2), rh.div_ceil(2));
    let white = white(tonemap);
    let mut rgb = vec![[0.0f32; 3]; w * h];
    let mut any = false;
    for (i, c) in light.iter().enumerate() {
        let Some(c) = c.filter(|c| c.max_element() > white) else {
            continue;
        };
        let peak = c.max_element();
        let c = c * ((peak.min(MAX_EMISSION) - white) / peak) * 0.25;
        let out = &mut rgb[(i / rw / 2) * w + (i % rw) / 2];
        out.iter_mut().zip(c.to_array()).for_each(|(o, c)| *o += c);
        any = true;
    }
    any.then_some(Source { w, h, rgb })
}

/// Collect the emission of the visible glowing objects. `ss` is the supersampling factor of
/// `r`, `halo` the emissive colour per object ID. `None` when nothing in view glows.
pub fn source(
    r: &Readback,
    ss: u32,
    halo: &[[f32; 3]],
    veil: Option<&crate::volume::Seen>,
    tonemap: Tonemap,
) -> Option<Source> {
    let f = (ss * 2) as usize;
    let (rw, rh) = (r.w as usize, r.h as usize);
    let (w, h) = (rw.div_ceil(f), rh.div_ceil(f));
    let exposed = exposed_lut(tonemap);
    let white = white(tonemap);
    let mut rgb = vec![[0.0f32; 3]; w * h];
    let mut any = false;
    for (i, &id) in r.ids.iter().enumerate() {
        let Some(e) = halo.get(id as usize) else {
            continue;
        };
        let peak = e[0].max(e[1]).max(e[2]);
        if peak <= white {
            continue;
        }
        // The emission here: an emissive texture may be darker than the material's colour.
        let c = &r.color[i * 4..i * 4 + 3];
        let here = exposed[c[0].max(c[1]).max(c[2]) as usize].min(peak);
        // What exceeds white, relative to the peak.
        let excess = (here - white).max(0.0) / peak;
        if excess == 0.0 {
            continue;
        }
        let out = &mut rgb[(i / rw / f) * w + (i % rw) / f];
        for (o, e) in out.iter_mut().zip(e) {
            *o += e * excess;
        }
        any = true;
    }
    let n = 1.0 / (f * f) as f32;
    rgb.iter_mut().flatten().for_each(|v| *v *= n);
    // And from flames.
    if let Some(v) = veil {
        for (i, out) in rgb.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            let j = (y * f + f / 2).min(rh - 1) * rw + (x * f + f / 2).min(rw - 1);
            let at = |k: usize, n: usize| (k as f32 + 0.5) / n as f32;
            let c = v.at(at(x, w), at(y, h), r.depth[j].abs());
            let peak = c[0].max(c[1]).max(c[2]);
            if peak > white {
                let excess = (peak.min(MAX_EMISSION) - white) / peak;
                for (o, c) in out.iter_mut().zip(c) {
                    *o += c * excess;
                }
                any = true;
            }
        }
    }
    any.then_some(Source { w, h, rgb })
}

/// Two of them as one.
pub fn together(a: Option<Source>, b: Option<Source>) -> Option<Source> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            for (a, b) in a.rgb.iter_mut().flatten().zip(b.rgb.iter().flatten()) {
                *a += b;
            }
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// Add the halo to an output-size image.
pub fn apply(r: &mut Readback, src: &Source) {
    let (w, h) = (src.w, src.h);
    let mut sum = vec![[0.0f32; 3]; w * h];
    for (sigma, strength) in LAYERS {
        let layer = blur(&src.rgb, w, h, sigma * r.h as f32 * 0.5);
        for (s, l) in sum.iter_mut().zip(&layer) {
            for c in 0..3 {
                s[c] += l[c] * strength;
            }
        }
    }
    add(r, &sum, w, h);
}

/// Add light at half the resolution to an output-size image, so that it never clips.
pub fn add(r: &mut Readback, sum: &[[f32; 3]], w: usize, h: usize) {
    let lut = srgb_lut();
    let width = r.w as usize;
    let mut rows: Vec<_> = r.color.chunks_mut(width * 4).enumerate().collect();
    engine3d_geometry::par::for_each(&mut rows, |(y, color)| {
        let y = *y;
        let (y0, y1, ty) = grid(y, h);
        for x in 0..width {
            let (x0, x1, tx) = grid(x, w);
            let (a, b) = (&sum[y0 * w + x0], &sum[y0 * w + x1]);
            let (c, d) = (&sum[y1 * w + x0], &sum[y1 * w + x1]);
            let i = x * 4;
            // Fixed noise of half a level hides the steps of a faint, wide gradient.
            let noise = 52.982_918 * (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract();
            let noise = noise.fract();
            for k in 0..3 {
                let top = a[k] + (b[k] - a[k]) * tx;
                let bottom = c[k] + (d[k] - c[k]) * tx;
                let g = top + (bottom - top) * ty;
                if g > 1e-5 {
                    let base = lut[color[i + k] as usize];
                    let v = 1.0 - (1.0 - base) * (-g).exp();
                    // Never darker than it was.
                    let level = (srgb_level(v) + noise) as u8;
                    color[i + k] = level.max(color[i + k]);
                }
            }
        }
    });
}

/// The two half-resolution cells around output pixel `x`, and the weight of the second.
fn grid(x: usize, n: usize) -> (usize, usize, f32) {
    let p = ((x as f32 + 0.5) * 0.5 - 0.5).max(0.0);
    let i = (p as usize).min(n - 1);
    (i, (i + 1).min(n - 1), p - i as f32)
}

/// Gaussian blur with standard deviation `sigma` in cells; light leaving the image is lost.
fn blur(src: &[[f32; 3]], w: usize, h: usize, sigma: f32) -> Vec<[f32; 3]> {
    let reach = (sigma * 3.0).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=reach)
        .map(|i| (-0.5 * (i as f32 / sigma.max(1e-3)).powi(2)).exp())
        .collect();
    let total = kernel[0] + 2.0 * kernel[1..].iter().sum::<f32>();
    kernel.iter_mut().for_each(|k| *k /= total);
    // Each pass blurs along rows and transposes, so two passes do both directions. Light is
    // spread out from the cells that have any: usually few.
    let pass = |src: &[[f32; 3]], w: usize, h: usize| {
        let mut out = vec![[0.0f32; 3]; w * h];
        let mut row = vec![[0.0f32; 3]; w];
        for y in 0..h {
            row.fill([0.0; 3]);
            let mut any = false;
            for (x, s) in src[y * w..(y + 1) * w].iter().enumerate() {
                if *s == [0.0; 3] {
                    continue;
                }
                any = true;
                let first = x.saturating_sub(reach);
                let last = (x + reach).min(w - 1);
                for (i, o) in row[first..=last].iter_mut().enumerate() {
                    let k = kernel[(first + i).abs_diff(x)];
                    for c in 0..3 {
                        o[c] += s[c] * k;
                    }
                }
            }
            if any {
                for (x, v) in row.iter().enumerate() {
                    out[x * h + y] = *v;
                }
            }
        }
        out
    };
    pass(&pass(src, w, h), h, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dark image with one glowing pixel block, object 1, in the middle.
    fn dot(w: u32, h: u32) -> Readback {
        let n = (w * h) as usize;
        let mut r = Readback {
            layers: Vec::new(),
            w,
            h,
            color: [10, 10, 10, 255].repeat(n),
            ids: vec![0; n],
            depth: vec![0.0; n],
        };
        for y in h / 2 - 2..h / 2 + 2 {
            for x in w / 2 - 2..w / 2 + 2 {
                let i = (y * w + x) as usize;
                r.ids[i] = 1;
                r.color[i * 4..i * 4 + 3].fill(255);
            }
        }
        r
    }

    #[test]
    fn halo_fades_with_distance_and_keeps_the_emitters_hue() {
        let mut r = dot(128, 128);
        let (ids, before) = (r.ids.clone(), r.color.clone());
        let src = source(&r, 1, &[[0.0; 3], [8.0, 4.0, 1.0]], None, Tonemap::Aces).unwrap();
        apply(&mut r, &src);
        assert_eq!(r.ids, ids);
        assert!(r.color.iter().zip(&before).all(|(a, b)| a >= b));
        let red = |x: usize| r.color[(64 * 128 + x) * 4] as i32;
        assert!(
            red(68) > red(72) && red(72) > red(80) && red(80) > 10,
            "{} {} {}",
            red(68),
            red(72),
            red(80)
        );
        let i = (64 * 128 + 69) * 4;
        assert!(r.color[i] > r.color[i + 1] && r.color[i + 1] > r.color[i + 2]);
    }

    #[test]
    fn blur_keeps_the_light_and_nothing_glows_without_a_source() {
        let mut src = vec![[0.0f32; 3]; 64 * 48];
        src[24 * 64 + 30] = [1.0, 2.0, 0.0];
        let out = blur(&src, 64, 48, 4.0);
        let sum = out
            .iter()
            .fold([0.0; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
        assert!(
            (sum[0] - 1.0).abs() < 1e-3 && (sum[1] - 2.0).abs() < 1e-3,
            "{sum:?}"
        );
        // Nothing brighter than display white: no halo. Nor where a bright emitter's texture
        // is dark.
        assert!(source(&dot(32, 32), 1, &[[1.0; 3]; 2], None, Tonemap::Neutral).is_none());
        let mut dim = dot(32, 32);
        dim.color.fill(120);
        assert!(source(&dim, 1, &[[0.0; 3], [8.0; 3]], None, Tonemap::Agx).is_none());
    }
}

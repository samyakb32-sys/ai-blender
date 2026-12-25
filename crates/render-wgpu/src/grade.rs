//! Colour grading of a finished picture: exposure, contrast, colours, vignette, grain and lens
//! faults. The last thing done to it, at output size, on the CPU.

use engine3d_runtime::{Grade, Tonemap};

use crate::glow::{exposed, shown};
use crate::output::{srgb_level, srgb_lut, Readback};
use crate::par;

/// Darker below the middle and brighter above it, without cutting anything off.
fn contrast(x: f32, k: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x < 0.5 {
        0.5 * (2.0 * x).powf(k)
    } else {
        1.0 - 0.5 * (2.0 * (1.0 - x)).powf(k)
    }
}

fn luma(c: [f32; 3]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}

/// Noise of a pixel, -1..1 and mostly near 0.
fn grain(x: usize, y: usize, frame: i64) -> f32 {
    let mut h = (x as u64)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add((y as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f))
        .wrapping_add((frame as u64).wrapping_mul(0x1656_67b1_9e37_79f9));
    h = (h ^ (h >> 31)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    let part = |k: u32| ((h >> k) & 0xffff) as f32 / 65535.0;
    part(0) + part(16) - 1.0
}

/// Gains per channel that make white warmer (or colder) and more magenta (or greener), as
/// bright as before.
fn white(warmth: f32, tint: f32) -> [f32; 3] {
    let g = [
        1.0 + 0.32 * warmth + 0.1 * tint,
        1.0 + 0.02 * warmth - 0.18 * tint,
        1.0 - 0.42 * warmth + 0.1 * tint,
    ];
    let l = luma(g);
    g.map(|v| v / l)
}

pub fn apply(r: &mut Readback, g: &Grade, tonemap: Tonemap, frame: i64) {
    let (w, h) = (r.w as usize, r.h as usize);
    let f = |v: f64| v as f32;
    // What needs neighbours: colours that spread towards the edges, and crisper detail.
    if g.fringe > 0.0 || g.sharpen > 0.0 {
        let from = std::mem::take(&mut r.color);
        let at = |x: f32, y: f32, k: usize| {
            let (x, y) = (
                (x - 0.5).clamp(0.0, (w - 1) as f32),
                (y - 0.5).clamp(0.0, (h - 1) as f32),
            );
            let (i, j) = (x as usize, y as usize);
            let (u, v) = (x - i as f32, y - j as f32);
            let p = |i: usize, j: usize| f32::from(from[(j.min(h - 1) * w + i.min(w - 1)) * 4 + k]);
            let row = |j| p(i, j) * (1.0 - u) + p(i + 1, j) * u;
            row(j) * (1.0 - v) + row(j + 1) * v
        };
        let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
        let rows = par::map(h, |y| {
            let mut row = from[y * w * 4..(y + 1) * w * 4].to_vec();
            for (x, px) in row.chunks_exact_mut(4).enumerate() {
                let (px_, py) = (x as f32 + 0.5, y as f32 + 0.5);
                for (k, out) in px.iter_mut().take(3).enumerate() {
                    // Red a little larger, blue a little smaller.
                    let s = 1.0 + (k as f32 - 1.0) * 0.012 * f(g.fringe);
                    let (u, v) = (cx + (px_ - cx) * s, cy + (py - cy) * s);
                    let c = at(u, v, k);
                    let mut near = 0.0;
                    if g.sharpen > 0.0 {
                        for (a, b) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                            near += at(u + a, v + b, k) * 0.25;
                        }
                        near = (c - near) * f(g.sharpen) * 1.5;
                    }
                    *out = (c + near).round().clamp(0.0, 255.0) as u8;
                }
            }
            row
        });
        r.color = rows.concat();
    }
    let lut = srgb_lut();
    let gain = white(f(g.warmth), f(g.tint));
    let push = 2f32.powf(f(g.exposure));
    // One table per channel for what depends on its own level only.
    let tables = gain.map(|gain| {
        let of = |i: usize| {
            let c = if push * gain == 1.0 {
                lut[i]
            } else {
                shown(tonemap, exposed(tonemap, lut[i]) * push * gain)
            };
            let c = srgb_level(c) / 255.0;
            if g.contrast == 1.0 {
                c
            } else {
                contrast(c, f(g.contrast))
            }
        };
        (0..256).map(of).collect::<Vec<f32>>()
    });
    let [low, high] = [g.shadows, g.highlights].map(|c| c.map(|c| c.map(|v| v as f32)));
    let from = &r.color;
    let rows = par::map(h, |y| {
        let mut row = from[y * w * 4..(y + 1) * w * 4].to_vec();
        for (x, px) in row.chunks_exact_mut(4).enumerate() {
            let mut c = [0, 1, 2].map(|k| tables[k][px[k] as usize]);
            let l = luma(c);
            c = c.map(|v| l + (v - l) * f(g.saturation));
            // Tints for the dark and the bright parts, as bright as before.
            for (tint, share) in [(low, 1.0 - l), (high, l)] {
                if let Some(t) = tint {
                    let own = luma(t);
                    let share = share * share;
                    for (c, t) in c.iter_mut().zip(t) {
                        *c += (t - own) * share * 0.35;
                    }
                }
            }
            if g.vignette > 0.0 {
                let u = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
                let v = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
                let d = (u * u + v * v) * 0.5;
                let k = 1.0 - f(g.vignette) * 0.85 * d * d.sqrt();
                c = c.map(|c| c * k);
            }
            if g.grain > 0.0 {
                // Strongest in the middle tones, as in film.
                let k = f(g.grain) * 0.11 * (0.3 + 2.8 * l * (1.0 - l));
                let n = grain(x, y, frame) * k;
                c = c.map(|c| c + n);
            }
            for (p, c) in px.iter_mut().zip(c) {
                *p = (c * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        row
    });
    r.color = rows.concat();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_keeps_ends_and_middle() {
        for k in [0.5, 1.0, 2.0] {
            for x in [0.0, 0.5, 1.0] {
                assert!((contrast(x, k) - x).abs() < 1e-6);
            }
        }
        assert!(contrast(0.25, 1.5) < 0.25 && contrast(0.75, 1.5) > 0.75);
    }

    #[test]
    fn white_balance_keeps_brightness() {
        for (a, b) in [(1.0, 0.0), (-1.0, 0.5), (0.3, -1.0)] {
            assert!((luma(white(a, b)) - 1.0).abs() < 1e-5);
        }
    }
}

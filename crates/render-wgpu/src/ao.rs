//! Screen-space ambient occlusion on the read-back depth: darkens creases, inside corners
//! and the floor where objects touch it ("contact shadows").
//!
//! It runs on the CPU, after readback and before downsampling, so it needs no extra GPU
//! pass and behaves the same on every adapter. Per pixel: rebuild the view-space position
//! from the linear depth, estimate the normal from neighbouring depths, then sample a
//! disc of nearby pixels (12 taps on a per-pixel rotated spiral). A sample occludes in
//! proportion to how far it lies above the surface (cosine to the normal), fading out with
//! distance over `radius`. A depth-aware 5x5 blur removes the 4x4 rotation pattern, and
//! the result scales the colour in linear space. Only `color` changes: `object_id` and
//! `depth` stay exact.
//!
//! The same taps give an approximate one-bounce indirect light ("bounce"): each tap that
//! lies above the surface and faces it sends its own (already lit) colour back, weighted by
//! both cosines and the same distance falloff. The sum is tinted by the receiving object's
//! diffuse colour (from its material, by object ID) and added in linear space. Only what is
//! on screen can bounce, so light from hidden or off-screen surfaces is missing.

use std::sync::Arc;

use crate::output::Readback;

/// Camera and scale for one view.
#[derive(Debug, Clone)]
pub struct AoParams {
    /// tan(vertical fov / 2).
    pub tan_v: f32,
    /// Width / height.
    pub aspect: f32,
    /// World-space reach in metres: occluders further than this have no effect.
    pub radius: f32,
    /// Darken by occlusion (the `ao` option).
    pub occlusion: bool,
    /// Diffuse colour per object ID (0: the floor): enables bounced light.
    pub albedo: Option<Arc<Vec<[f32; 3]>>>,
}

const TAPS: usize = 12;
/// Scale of bounced light.
const BOUNCE: f32 = 6.0;
/// How dark a fully enclosed point gets (0 none, 1 black).
const STRENGTH: f32 = 3.0;

/// `f(0..n)` computed on up to 8 threads in contiguous chunks.
fn par_map<T: Send + Copy + Default>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); n];
    let threads = std::thread::available_parallelism()
        .map_or(1, |t| t.get())
        .clamp(1, 8);
    let chunk = n.div_ceil(threads).max(1);
    std::thread::scope(|sc| {
        for (ci, part) in out.chunks_mut(chunk).enumerate() {
            let f = &f;
            sc.spawn(move || {
                for (k, v) in part.iter_mut().enumerate() {
                    *v = f(ci * chunk + k);
                }
            });
        }
    });
    out
}

/// The scale of contact shadows for a scene of this bounding radius.
pub fn radius_for(scene_radius: f64) -> f32 {
    (scene_radius * 0.25).clamp(0.005, 50.0) as f32
}

/// Darken `rb.color` by ambient occlusion. Depths: > 0 objects, < 0 the floor (its
/// magnitude is the depth), 0 background, which is left as is.
pub fn apply(rb: &mut Readback, p: &AoParams) {
    let (w, h) = (rb.w as usize, rb.h as usize);
    if w < 3 || h < 3 || p.radius <= 0.0 {
        return;
    }
    let tan_h = p.tan_v * p.aspect;
    let depth = |i: usize| rb.depth[i].abs();
    let valid = |i: usize| {
        let d = rb.depth[i];
        d != 0.0 && d.is_finite()
    };
    // View space: camera looks down -z.
    let pos: Vec<[f32; 3]> = par_map(w * h, |i| {
        let d = depth(i);
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        [
            (2.0 * x / w as f32 - 1.0) * tan_h * d,
            (1.0 - 2.0 * y / h as f32) * p.tan_v * d,
            -d,
        ]
    });
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

    // Normals from the neighbour whose depth is closer on each axis, so silhouettes do not
    // bend them.
    let normals: Vec<[f32; 3]> = par_map(w * h, |i| {
        if !valid(i) {
            return [0.0; 3];
        }
        let (x, y) = (i % w, i / w);
        let c = pos[i];
        let pick = |a: Option<usize>, b: Option<usize>, sign: f32| {
            let da = a
                .filter(|&j| valid(j))
                .map(|j| (sub(pos[j], c), (pos[j][2] - c[2]).abs()));
            let db = b
                .filter(|&j| valid(j))
                .map(|j| (sub(c, pos[j]), (pos[j][2] - c[2]).abs()));
            let v = match (da, db) {
                (Some(a), Some(b)) => {
                    if a.1 <= b.1 {
                        a.0
                    } else {
                        b.0
                    }
                }
                (Some(a), None) => a.0,
                (None, Some(b)) => b.0,
                (None, None) => [0.0; 3],
            };
            [v[0] * sign, v[1] * sign, v[2] * sign]
        };
        let dx = pick((x + 1 < w).then(|| i + 1), (x > 0).then(|| i - 1), 1.0);
        // Image rows go down; flip so dy points up in view space.
        let dy = pick((y > 0).then(|| i - w), (y + 1 < h).then(|| i + w), 1.0);
        let n = [
            dx[1] * dy[2] - dx[2] * dy[1],
            dx[2] * dy[0] - dx[0] * dy[2],
            dx[0] * dy[1] - dx[1] * dy[0],
        ];
        let len = dot(n, n).sqrt();
        if len < 1e-12 {
            return [0.0, 0.0, 1.0];
        }
        let mut n = [n[0] / len, n[1] / len, n[2] / len];
        // Face the camera (the origin).
        if dot(n, c) > 0.0 {
            n = [-n[0], -n[1], -n[2]];
        }
        n
    });

    let r2 = p.radius * p.radius;
    let max_px = 0.12 * h as f32;
    // Tap offsets for the 16 rotations of the 4x4 interleave: unit spiral, sqrt-spaced.
    let taps: Vec<[(f32, f32); TAPS]> = (0..16)
        .map(|r| {
            let rot = r as f32 * (std::f32::consts::TAU / 16.0);
            std::array::from_fn(|k| {
                let t = ((k as f32 + 0.5) / TAPS as f32).sqrt();
                let a = rot + k as f32 * 2.399_963;
                (a.cos() * t, a.sin() * t)
            })
        })
        .collect();
    let lut: Vec<f32> = (0..256)
        .map(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let bounce = p.albedo.is_some();
    let bias = 0.01 * p.radius;
    // Per pixel: occlusion factor, then incoming bounced light (linear RGB).
    const NONE: [f32; 4] = [1.0, 0.0, 0.0, 0.0];
    let occlusion = |i: usize| -> [f32; 4] {
        if !valid(i) {
            return NONE;
        }
        let d = depth(i);
        let px = p.radius / (d * p.tan_v) * (h as f32 * 0.5);
        if px < 1.0 {
            return NONE;
        }
        let px = px.min(max_px);
        let (x, y) = (i % w, i / w);
        let (c, n) = (pos[i], normals[i]);
        let mut sum = 0.0;
        let mut light = [0.0f32; 3];
        for &(ox, oy) in &taps[(x & 3) * 4 + (y & 3)] {
            let qx = x as f32 + ox * px;
            let qy = y as f32 + oy * px;
            if qx < 0.0 || qy < 0.0 || qx >= w as f32 || qy >= h as f32 {
                continue;
            }
            let j = qy as usize * w + qx as usize;
            if j == i || !valid(j) {
                continue;
            }
            let v = sub(pos[j], c);
            let vv = dot(v, v);
            if vv >= r2 || vv < 1e-12 {
                continue;
            }
            let cos = (dot(v, n) - bias) / vv.sqrt();
            if cos > 0.0 {
                let fall = 1.0 - vv / r2;
                sum += cos * fall;
                if bounce {
                    // The tap's surface must face back toward this point.
                    let cos_j = -dot(v, normals[j]) / vv.sqrt();
                    if cos_j > 0.0 {
                        let wt = cos * cos_j * fall;
                        for (ch, l) in light.iter_mut().enumerate() {
                            *l += wt * lut[rb.color[j * 4 + ch] as usize];
                        }
                    }
                }
            }
        }
        let ao = if p.occlusion {
            (1.0 - STRENGTH * sum / TAPS as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let k = BOUNCE / TAPS as f32;
        [ao, light[0] * k, light[1] * k, light[2] * k]
    };
    let raw = par_map(w * h, occlusion);

    // Depth-aware 5x5 blur, then scale linear colour and add bounced light.
    let to_srgb = |l: f32| -> u8 {
        let c = if l <= 0.0031308 {
            l * 12.92
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    let blurred = par_map(w * h, |i| {
        if !valid(i) {
            return NONE;
        }
        let (x, y) = (i % w, i / w);
        let d = depth(i);
        let (mut acc, mut wsum) = ([0.0f32; 4], 0.0);
        for yy in y.saturating_sub(2)..(y + 3).min(h) {
            for xx in x.saturating_sub(2)..(x + 3).min(w) {
                let j = yy * w + xx;
                if !valid(j) {
                    continue;
                }
                let rel = (depth(j) - d).abs() / (0.02 * d + 1e-6);
                let wt = 1.0 / (1.0 + rel * rel);
                for (a, r) in acc.iter_mut().zip(raw[j]) {
                    *a += r * wt;
                }
                wsum += wt;
            }
        }
        if wsum > 0.0 {
            acc.map(|a| a / wsum)
        } else {
            NONE
        }
    });
    for (i, px) in blurred.iter().enumerate() {
        let ao = px[0];
        let lit = px[1] + px[2] + px[3] > 1e-4;
        if ao >= 0.999 && !lit {
            continue;
        }
        let alb = p
            .albedo
            .as_ref()
            .and_then(|a| a.get((rb.ids[i] & 0xffff) as usize).copied())
            .unwrap_or([0.0; 3]);
        for ch in 0..3 {
            let k = i * 4 + ch;
            rb.color[k] = to_srgb(lut[rb.color[k] as usize] * ao + alb[ch] * px[ch + 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box standing on a floor, seen from the front: the floor next to the box darkens,
    /// open floor and the box's flat face do not.
    #[test]
    fn floor_darkens_at_the_contact_only() {
        let (w, h) = (64usize, 64usize);
        let tan_v = 0.5f32;
        // Floor plane y = -1 below the camera, wall (box front) at z = -5 for x in -1..1.
        let mut depth = vec![0f32; w * h];
        for py in 0..h {
            for px in 0..w {
                let sx = (2.0 * (px as f32 + 0.5) / w as f32 - 1.0) * tan_v;
                let sy = (1.0 - 2.0 * (py as f32 + 0.5) / h as f32) * tan_v;
                let mut d = 0.0;
                if sy < 0.0 {
                    let t = -1.0 / sy; // floor hit distance along -z
                    if t < 40.0 {
                        d = -t;
                    }
                }
                let tw = 5.0;
                if (sx * tw).abs() < 1.0 && sy * tw > -1.0 && sy * tw < 1.0 && (d == 0.0 || tw < -d)
                {
                    d = tw;
                }
                depth[py * w + px] = d;
            }
        }
        let mut rb = Readback {
            w: w as u32,
            h: h as u32,
            color: vec![200; w * h * 4],
            ids: vec![0; w * h],
            depth,
        };
        apply(
            &mut rb,
            &AoParams {
                tan_v,
                aspect: 1.0,
                radius: 1.0,
                occlusion: true,
                albedo: None,
            },
        );
        let at = |px: usize, py: usize| rb.color[(py * w + px) * 4];
        // Bottom of the wall is at sy = -0.2 -> row (1 + 0.2/0.5)/2 * 64 = 44.8.
        let contact = at(32, 45);
        let open_floor = at(4, 60);
        let wall_mid = at(32, 32);
        assert!(contact < 185, "floor at the contact {contact}");
        assert!(open_floor >= 198, "open floor {open_floor}");
        assert!(wall_mid >= 198, "flat wall {wall_mid}");
        // Background untouched.
        assert_eq!(at(4, 4), 200);
    }
}
